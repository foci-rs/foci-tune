//! Feedforward-step probe: edge location, ensemble response and per-signal fits.

use std::sync::OnceLock;

use rayon::prelude::*;
use rayon::{ThreadPool, ThreadPoolBuilder};
use serde::{Deserialize, Serialize};

use crate::fit::{DampedFit, FitError, fit_damped, fit_damped_edge};
use crate::ladder::median;
use crate::psd::{Psd, moving_mean_detrend, welch_peak_hz, welch_psd};
use crate::signals::{ChannelSeries, sample_period_s};

/// Samples before an edge used for the flatness check and the baseline.
pub const PRE: usize = 15;
/// Samples from an edge onward kept as the response.
pub const POST: usize = 60;
/// Half-open sample range of the response passed to the damping fit.
pub const FIT_RANGE: (usize, usize) = (2, 55);

const PSD_FS_HZ: f64 = 1000.0;
const PSD_BAND_HZ: (f64, f64) = (60.0, 490.0);
/// Damped frequencies a fit may report, in Hz. The lower bound sits below the torque PSD band
/// because rings at the lowest gains of a sweep fall under 60 Hz; the fit window still holds
/// more than two cycles there, and a response with no ring fits far below it.
pub(crate) const FIT_BAND_HZ: (f64, f64) = (40.0, 490.0);
const DETREND_WINDOW: usize = 25;

fn span(xs: &[i32]) -> i64 {
    let max = xs.iter().copied().max().unwrap_or(0);
    let min = xs.iter().copied().min().unwrap_or(0);
    i64::from(max) - i64::from(min)
}

/// Indices of clean feedforward steps: a 5-50% same-sign jump with the `PRE` samples
/// before and the `POST` samples from the edge each flat within 2% of their level.
pub fn locate_edges(ff_offset: &[i32]) -> Vec<usize> {
    let Some(last) = ff_offset.len().checked_sub(POST + 2) else {
        return Vec::new();
    };
    (PRE + 2..last)
        .filter(|&i| {
            let (a, b) = (ff_offset[i - 1], ff_offset[i]);
            if a == 0 || b == 0 || (a > 0) != (b > 0) {
                return false;
            }
            let (a, b) = (f64::from(a), f64::from(b));
            let jump = ((b - a) / a).abs();
            0.05 < jump
                && jump < 0.5
                && span(&ff_offset[i - PRE..i]) as f64 <= 0.02 * a.abs()
                && span(&ff_offset[i..i + POST]) as f64 <= 0.02 * b.abs()
        })
        .collect()
}

/// Ensemble-mean step response of one signal.
#[derive(Debug, Clone, PartialEq)]
pub struct Ensemble {
    /// Mean normalised response, `POST` samples long; empty with no usable edges.
    pub mean: Vec<f64>,
    /// Standard error of the mean at its largest sample; NaN with fewer than two edges.
    pub stderr_at_peak: f64,
    /// Number of edges averaged.
    pub edges: usize,
}

/// Baselined, step-normalised response of `signal` at each usable edge, in edge order.
///
/// Each response is `(x - mean(x[i-PRE..i])) / (ff[i] - ff[i-1])` over `x[i..i+POST]`;
/// edges whose window does not fit inside both slices are skipped.
pub fn edge_responses(signal: &[f64], ff_offset: &[i32], edges: &[usize]) -> Vec<Vec<f64>> {
    let len = signal.len().min(ff_offset.len());
    edges
        .iter()
        .filter(|&&i| i >= PRE && i + POST <= len)
        .map(|&i| {
            let step = f64::from(ff_offset[i]) - f64::from(ff_offset[i - 1]);
            let base = signal[i - PRE..i].iter().sum::<f64>() / PRE as f64;
            signal[i..i + POST]
                .iter()
                .map(|x| (x - base) / step)
                .collect()
        })
        .collect()
}

/// Averages the [`edge_responses`] of `signal` over `edges`.
pub fn ensemble(signal: &[f64], ff_offset: &[i32], edges: &[usize]) -> Ensemble {
    let responses = edge_responses(signal, ff_offset, edges);
    let n = responses.len();
    if n == 0 {
        return Ensemble {
            mean: Vec::new(),
            stderr_at_peak: f64::NAN,
            edges: 0,
        };
    }
    let mean: Vec<f64> = (0..POST)
        .map(|k| responses.iter().map(|r| r[k]).sum::<f64>() / n as f64)
        .collect();
    let peak = mean
        .iter()
        .enumerate()
        .filter(|(_, v)| !v.is_nan())
        .max_by(|(_, x), (_, y)| x.total_cmp(y))
        .map(|(k, _)| k);
    let stderr_at_peak = match peak {
        Some(k) if n > 1 => {
            let var = responses
                .iter()
                .map(|r| (r[k] - mean[k]).powi(2))
                .sum::<f64>()
                / (n - 1) as f64;
            (var / n as f64).sqrt()
        }
        _ => f64::NAN,
    };
    Ensemble {
        mean,
        stderr_at_peak,
        edges: n,
    }
}

/// Fewest admissible per-edge fits that make a damping assessment.
pub const MIN_FITTED_EDGES: usize = 12;
/// Largest scaled MAD of the per-edge damped frequency, as a fraction of its median, at which
/// the fits still follow a ring and not noise.
pub const MAX_RELATIVE_HZ_SPREAD: f64 = 0.15;

const MAD_TO_SIGMA: f64 = 1.4826;

/// Largest ratio between neighbouring sorted ring frequencies that still belongs to one mode.
pub const MODE_GAP_RATIO: f64 = 1.25;

/// One ring mode: edges whose fitted frequencies sit together.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RingMode {
    /// Median damped frequency of the mode's edges, in Hz.
    pub damped_hz: f64,
    /// Median damping ratio of the mode's edges. An edge whose ring does not decay counts as
    /// zero, so this is never negative.
    pub zeta: f64,
    /// Scaled median absolute deviation of the mode's damped frequency, in Hz.
    pub hz_spread: f64,
    /// Edges in the mode.
    pub fitted: usize,
}

/// Damping assessed from independent per-edge fits.
///
/// `zeta`, `damped_hz` and `hz_spread` describe the least damped mode, since that is the ring
/// closest to instability.
#[derive(Debug, Clone, PartialEq)]
pub struct EdgeDamping {
    /// Damping ratio of the least damped mode.
    pub zeta: f64,
    /// Damped frequency of the least damped mode, in Hz.
    pub damped_hz: f64,
    /// Scaled median absolute deviation of the least damped mode's frequency, in Hz.
    pub hz_spread: f64,
    /// Edges whose fit was admissible.
    pub fitted: usize,
    /// Edge responses offered to the fit.
    pub edges: usize,
    /// Every mode with at least [`MIN_FITTED_EDGES`] edges, by ascending frequency.
    pub modes: Vec<RingMode>,
}

/// Reasons a per-edge damping assessment is withheld.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EdgeDampingError {
    /// Too few edges produced an admissible fit.
    #[error("{fitted} of {edges} edges fitted, fewer than {MIN_FITTED_EDGES}")]
    TooFewFits {
        /// Edges whose fit was admissible.
        fitted: usize,
        /// Edge responses offered to the fit.
        edges: usize,
    },
    /// The fits are spread over modes that each hold too few edges to assess.
    #[error("no ring mode has {MIN_FITTED_EDGES} step responses; the largest has {largest}")]
    NoFullMode {
        /// Edges in the largest mode.
        largest: usize,
    },
    /// The fitted frequencies scatter too widely to come from a ring.
    #[error(
        "ring frequency spread {hz_spread:.1} Hz exceeds {:.0}% of {damped_hz:.1} Hz",
        MAX_RELATIVE_HZ_SPREAD * 100.0
    )]
    Incoherent {
        /// Scaled MAD of the per-edge damped frequency, in Hz.
        hz_spread: f64,
        /// Median damped frequency over the fitted edges, in Hz.
        damped_hz: f64,
    },
}

/// Threads for the edge fits: every core but one, so the host's other work keeps a core, and
/// at least one.
fn worker_threads(available: usize) -> usize {
    available.saturating_sub(1).max(1)
}

fn fit_pool() -> Option<&'static ThreadPool> {
    static POOL: OnceLock<Option<ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let available = std::thread::available_parallelism().map_or(1, usize::from);
        ThreadPoolBuilder::new()
            .num_threads(worker_threads(available))
            .thread_name(|i| format!("edge-fit-{i}"))
            .build()
            .ok()
    })
    .as_ref()
}

/// Fits each edge response on its own and reports the damping ratio of each ring mode.
///
/// Averaging edges whose ring frequency differs decoheres the mean and inflates the fitted
/// damping, so the fit is done per edge. Edges are grouped into modes where the sorted ring
/// frequencies jump by more than [`MODE_GAP_RATIO`]; groups of fewer than [`MIN_FITTED_EDGES`]
/// edges are set aside as strays. Within a mode, fits whose frequencies scatter widely follow
/// noise, and the damping is withheld. An edge that rings without decaying counts as zero
/// damping and toward the fitted-edge minimum.
///
/// # Errors
///
/// [`EdgeDampingError::TooFewFits`] with fewer than [`MIN_FITTED_EDGES`] admissible fits;
/// [`EdgeDampingError::Incoherent`] when the scaled MAD of a mode's damped frequencies exceeds
/// [`MAX_RELATIVE_HZ_SPREAD`] of its median;
/// [`EdgeDampingError::NoFullMode`] when no group reaches [`MIN_FITTED_EDGES`].
pub fn edge_damping(responses: &[Vec<f64>], dt_s: f64) -> Result<EdgeDamping, EdgeDampingError> {
    let fit_one = |r: &Vec<f64>| fit_damped_edge(r, dt_s).ok();
    let fits: Vec<DampedFit> = match fit_pool() {
        Some(pool) => pool.install(|| responses.par_iter().filter_map(fit_one).collect()),
        None => responses.iter().filter_map(fit_one).collect(),
    };
    let (fitted, edges) = (fits.len(), responses.len());
    if fitted < MIN_FITTED_EDGES {
        return Err(EdgeDampingError::TooFewFits { fitted, edges });
    }
    let mut by_hz: Vec<&DampedFit> = fits.iter().collect();
    by_hz.sort_by(|a, b| a.damped_hz.total_cmp(&b.damped_hz));
    let mut groups: Vec<Vec<&DampedFit>> = Vec::new();
    for fit in by_hz {
        match groups.last_mut() {
            Some(group) if fit.damped_hz <= group[group.len() - 1].damped_hz * MODE_GAP_RATIO => {
                group.push(fit);
            }
            _ => groups.push(vec![fit]),
        }
    }
    let mut modes = Vec::new();
    for group in groups.iter().filter(|g| g.len() >= MIN_FITTED_EDGES) {
        let mode = ring_mode(group);
        if mode.hz_spread > MAX_RELATIVE_HZ_SPREAD * mode.damped_hz {
            return Err(EdgeDampingError::Incoherent {
                hz_spread: mode.hz_spread,
                damped_hz: mode.damped_hz,
            });
        }
        modes.push(mode);
    }
    let Some(worst) = modes.iter().min_by(|a, b| a.zeta.total_cmp(&b.zeta)) else {
        let largest = groups.iter().map(Vec::len).max().unwrap_or(0);
        return Err(EdgeDampingError::NoFullMode { largest });
    };
    Ok(EdgeDamping {
        zeta: worst.zeta,
        damped_hz: worst.damped_hz,
        hz_spread: worst.hz_spread,
        fitted,
        edges,
        modes: modes.clone(),
    })
}

fn ring_mode(fits: &[&DampedFit]) -> RingMode {
    let hz: Vec<f64> = fits.iter().map(|f| f.damped_hz).collect();
    let zeta: Vec<f64> = fits.iter().map(|f| f.zeta).collect();
    let damped_hz = median(&hz);
    let deviations: Vec<f64> = hz.iter().map(|h| (h - damped_hz).abs()).collect();
    RingMode {
        damped_hz,
        zeta: median(&zeta).max(0.0),
        hz_spread: MAD_TO_SIGMA * median(&deviations),
        fitted: fits.len(),
    }
}

/// Probe results for one channel.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeMetrics {
    /// Per-edge damping of the velocity response: the gated headline. [`Self::velocity`] is
    /// the ensemble fit kept for display.
    pub damping: Result<EdgeDamping, EdgeDampingError>,
    /// Damping fit of the velocity ensemble response.
    pub velocity: Result<DampedFit, FitError>,
    /// Damping fit of the target-torque response.
    pub torque: Result<DampedFit, FitError>,
    /// Damping fit of the position-error response.
    pub position_error: Result<DampedFit, FitError>,
    /// Number of feedforward edges found.
    pub edges: usize,
    /// Standard error at the peak of the velocity ensemble.
    pub stderr_at_peak: f64,
    /// Peak of the detrended torque Welch PSD within 60-490 Hz; NaN when too short.
    pub torque_psd_peak_hz: f64,
}

/// The three ensemble responses of one channel and their sample period.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeEnsembles {
    /// Median sample period in seconds.
    pub dt_s: f64,
    /// Velocity response.
    pub velocity: Ensemble,
    /// Target-torque response.
    pub torque: Ensemble,
    /// Position-error response.
    pub position_error: Ensemble,
}

/// Locates feedforward edges in `s` and averages the velocity, torque and position-error
/// responses over them.
pub fn probe_ensembles(s: &ChannelSeries) -> ProbeEnsembles {
    ensembles_at(s, &locate_edges(&s.ff_offset))
}

fn ensembles_at(s: &ChannelSeries, edges: &[usize]) -> ProbeEnsembles {
    let torque: Vec<f64> = s.torque.iter().map(|&v| f64::from(v)).collect();
    ProbeEnsembles {
        dt_s: sample_period_s(&s.t_s),
        velocity: ensemble(&s.velocity_mm_s, &s.ff_offset, edges),
        torque: ensemble(&torque, &s.ff_offset, edges),
        position_error: ensemble(&s.position_error_um, &s.ff_offset, edges),
    }
}

fn detrended_torque(s: &ChannelSeries) -> Vec<f64> {
    let torque: Vec<f64> = s.torque.iter().map(|&v| f64::from(v)).collect();
    moving_mean_detrend(&torque, DETREND_WINDOW)
}

/// Welch spectrum of the detrended torque, the spectrum whose in-band peak
/// [`ProbeMetrics::torque_psd_peak_hz`] reports; `None` when too short.
pub fn torque_psd(s: &ChannelSeries) -> Option<Psd> {
    welch_psd(&detrended_torque(s), PSD_FS_HZ)
}

/// Locates feedforward edges in `s` and fits the velocity, torque and position-error
/// ensembles, plus the torque PSD peak.
pub fn probe_metrics(s: &ChannelSeries) -> ProbeMetrics {
    let edges = locate_edges(&s.ff_offset);
    let e = ensembles_at(s, &edges);
    let responses = edge_responses(&s.velocity_mm_s, &s.ff_offset, &edges);
    ProbeMetrics {
        damping: edge_damping(&responses, e.dt_s),
        velocity: fit_damped(&e.velocity.mean, e.dt_s),
        torque: fit_damped(&e.torque.mean, e.dt_s),
        position_error: fit_damped(&e.position_error.mean, e.dt_s),
        edges: e.velocity.edges,
        stderr_at_peak: e.velocity.stderr_at_peak,
        torque_psd_peak_hz: welch_peak_hz(&detrended_torque(s), PSD_FS_HZ, PSD_BAND_HZ),
    }
}

#[cfg(test)]
mod tests {
    use super::worker_threads;

    #[test]
    fn the_fit_pool_leaves_one_core_free_and_never_has_none() {
        assert_eq!(worker_threads(8), 7);
        assert_eq!(worker_threads(4), 3);
        assert_eq!(worker_threads(2), 1);
        assert_eq!(worker_threads(1), 1);
        assert_eq!(worker_threads(0), 1);
    }
}
