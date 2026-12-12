use core::f64::consts::TAU;

use foci_tune_analysis::fit::fit_damped;
use foci_tune_analysis::probe::{
    EdgeDampingError, MAX_RELATIVE_HZ_SPREAD, POST, edge_damping, probe_metrics,
};
use foci_tune_analysis::signals::ChannelSeries;

const DT: f64 = 1e-3;

fn response(hz: f64, zeta: f64) -> Vec<f64> {
    let w = TAU * hz / (1.0 - zeta * zeta).sqrt();
    let wd = TAU * hz;
    (0..POST)
        .map(|k| {
            let t = k as f64 * DT;
            0.5 * (-zeta * w * t).exp() * (wd * t + 1.3).cos() + 0.25 * (-t / 0.0045).exp()
        })
        .collect()
}

fn ramp(from: f64, to: f64, n: usize) -> Vec<f64> {
    (0..n)
        .map(|k| from + (to - from) * k as f64 / (n - 1) as f64)
        .collect()
}

fn synthetic_probe_series_with_gaps(hz_per_edge: &[Option<f64>], zeta: f64) -> ChannelSeries {
    let ff_offset: Vec<i32> = (0..=hz_per_edge.len())
        .flat_map(|b| std::iter::repeat_n(if b % 2 == 0 { 1000 } else { 1300 }, 100))
        .collect();
    let n = ff_offset.len();
    let mut velocity: Vec<f64> = ff_offset.iter().map(|&v| 0.01 * f64::from(v)).collect();
    for (e, hz) in hz_per_edge.iter().enumerate() {
        let i = 100 * (e + 1);
        let step = f64::from(ff_offset[i] - ff_offset[i - 1]);
        let ring = hz.map(|hz| response(hz, zeta));
        for k in 0..POST.min(n - i) {
            velocity[i + k] += match &ring {
                Some(r) => step * r[k],
                None => step * 0.1 * (-(k as f64 * DT) / 0.01).exp(),
            };
        }
    }
    ChannelSeries {
        t_s: (0..n).map(|k| k as f64 * DT).collect(),
        velocity_mm_s: velocity,
        torque: vec![0; n],
        position_error_um: vec![0.0; n],
        ff_offset,
        ..ChannelSeries::default()
    }
}

fn synthetic_probe_series(hz_per_edge: &[f64], zeta: f64) -> ChannelSeries {
    let hz: Vec<Option<f64>> = hz_per_edge.iter().map(|&h| Some(h)).collect();
    synthetic_probe_series_with_gaps(&hz, zeta)
}

#[test]
fn coherent_edges_recover_the_edge_zeta() {
    let responses: Vec<Vec<f64>> = ramp(150.0, 154.0, 33)
        .iter()
        .map(|&hz| response(hz, 0.034))
        .collect();

    let d = edge_damping(&responses, DT).expect("33 coherent edges assess");

    assert!((d.zeta - 0.034).abs() < 0.003, "{d:?}");
    assert!((d.damped_hz - 152.0).abs() < 1.0, "{d:?}");
    assert!(d.hz_spread < 2.0, "{d:?}");
    assert_eq!((d.fitted, d.edges), (33, 33));
}

#[test]
fn frequency_drift_across_edges_recovers_the_edge_zeta_where_the_ensemble_fit_is_wrong() {
    let responses: Vec<Vec<f64>> = ramp(147.0, 173.0, 33)
        .iter()
        .map(|&hz| response(hz, 0.034))
        .collect();
    let mean: Vec<f64> = (0..POST)
        .map(|k| responses.iter().map(|r| r[k]).sum::<f64>() / 33.0)
        .collect();

    let ensemble = fit_damped(&mean, DT);
    let d = edge_damping(&responses, DT).expect("a 6% frequency spread assesses");

    // The decohered mean either over-reports damping or does not fit at all.
    assert!(
        !ensemble.as_ref().is_ok_and(|f| f.zeta <= 0.05),
        "{ensemble:?}"
    );
    assert!((d.zeta - 0.034).abs() < 0.003, "{d:?}");
    assert!(d.hz_spread > 6.0, "{d:?}");
}

#[test]
fn two_ring_frequencies_at_one_damping_assess_to_that_damping() {
    let mut responses: Vec<Vec<f64>> = ramp(160.0, 174.0, 33)
        .iter()
        .map(|&hz| response(hz, 0.03))
        .collect();
    responses.extend((0..11).map(|_| response(195.0, 0.03)));

    let d = edge_damping(&responses, DT).expect("a quarter of the edges ringing higher assesses");

    assert!((d.zeta - 0.03).abs() < 0.003, "{d:?}");
    assert!((d.damped_hz - 169.0).abs() < 2.0, "{d:?}");
    assert!(d.hz_spread > 3.0, "{d:?}");
    assert_eq!((d.fitted, d.edges), (44, 44));
}

fn two_modes(low: (f64, f64, usize), high: (f64, f64, usize)) -> Vec<Vec<f64>> {
    let ring = |(hz, zeta, n): (f64, f64, usize)| -> Vec<Vec<f64>> {
        ramp(hz - 2.0, hz + 2.0, n)
            .iter()
            .map(|&h| response(h, zeta))
            .collect()
    };
    let mut all = ring(low);
    all.extend(ring(high));
    all
}

#[test]
fn separate_ring_modes_are_each_assessed_and_the_lower_damped_one_is_the_headline() {
    let responses = two_modes((75.0, 0.05, 22), (215.0, 0.035, 45));

    let d = edge_damping(&responses, DT).expect("two coherent modes assess");

    assert!((d.zeta - 0.035).abs() < 0.003, "{d:?}");
    assert!((d.damped_hz - 215.0).abs() < 3.0, "{d:?}");
    assert_eq!(d.modes.len(), 2, "{d:?}");
    assert!((d.modes[0].damped_hz - 75.0).abs() < 3.0, "{d:?}");
    assert!((d.modes[0].zeta - 0.05).abs() < 0.004, "{d:?}");
    assert_eq!((d.modes[0].fitted, d.modes[1].fitted), (22, 45));
    assert_eq!((d.fitted, d.edges), (67, 67));
}

#[test]
fn a_poorly_damped_minority_mode_still_sets_the_headline() {
    let responses = two_modes((75.0, 0.02, 14), (215.0, 0.06, 45));

    let d = edge_damping(&responses, DT).expect("two coherent modes assess");

    assert!((d.zeta - 0.02).abs() < 0.003, "{d:?}");
    assert!((d.damped_hz - 75.0).abs() < 3.0, "{d:?}");
}

#[test]
fn a_few_stray_edges_at_another_frequency_do_not_form_a_mode() {
    let responses = two_modes((150.0, 0.034, 33), (320.0, 0.034, 5));

    let d = edge_damping(&responses, DT).expect("the stray edges are set aside");

    assert_eq!(d.modes.len(), 1, "{d:?}");
    assert!((d.damped_hz - 150.0).abs() < 3.0, "{d:?}");
}

#[test]
fn edges_split_across_modes_too_small_to_assess_say_so_not_a_spread() {
    let responses = two_modes((100.0, 0.034, 8), (250.0, 0.034, 8));

    let d = edge_damping(&responses, DT);

    assert_eq!(d, Err(EdgeDampingError::NoFullMode { largest: 8 }), "{d:?}");
    assert_eq!(
        d.unwrap_err().to_string(),
        "no ring mode has 12 step responses; the largest has 8"
    );
}

#[test]
fn a_ring_below_the_old_sixty_hertz_bound_assesses() {
    let responses: Vec<Vec<f64>> = ramp(48.0, 52.0, 33)
        .iter()
        .map(|&hz| response(hz, 0.05))
        .collect();

    let d = edge_damping(&responses, DT).expect("a 50 Hz ring is a ring");

    assert!((d.zeta - 0.05).abs() < 0.005, "{d:?}");
    assert!((d.damped_hz - 50.0).abs() < 2.0, "{d:?}");
}

#[test]
fn a_response_with_no_ring_at_all_gets_no_damping() {
    let flat: Vec<Vec<f64>> = (0..33)
        .map(|_| {
            (0..POST)
                .map(|k| 0.25 * (-(k as f64 * DT) / 0.0045).exp())
                .collect()
        })
        .collect();

    let d = edge_damping(&flat, DT);

    assert!(
        matches!(d, Err(EdgeDampingError::TooFewFits { .. })),
        "{d:?}"
    );
}

#[test]
fn frequencies_scattered_beyond_the_relative_limit_are_unassessable() {
    let responses: Vec<Vec<f64>> = ramp(110.0, 230.0, 33)
        .iter()
        .map(|&hz| response(hz, 0.034))
        .collect();

    let d = edge_damping(&responses, DT);

    assert!(
        matches!(
            d,
            Err(EdgeDampingError::Incoherent { hz_spread, damped_hz })
                if hz_spread > MAX_RELATIVE_HZ_SPREAD * damped_hz
                    && (damped_hz - 170.0).abs() < 5.0
        ),
        "{d:?}"
    );
}

#[test]
fn the_incoherent_reason_names_the_spread_and_the_relative_limit() {
    let reason = EdgeDampingError::Incoherent {
        hz_spread: 36.7,
        damped_hz: 175.8,
    }
    .to_string();

    assert_eq!(
        reason,
        "ring frequency spread 36.7 Hz exceeds 15% of 175.8 Hz"
    );
}

#[test]
fn twelve_fitted_edges_is_the_minimum() {
    let twelve: Vec<Vec<f64>> = (0..12).map(|_| response(152.0, 0.034)).collect();
    assert!(edge_damping(&twelve, DT).is_ok());

    let eleven = &twelve[..11];
    assert_eq!(
        edge_damping(eleven, DT),
        Err(EdgeDampingError::TooFewFits {
            fitted: 11,
            edges: 11
        })
    );
}

#[test]
fn inadmissible_edge_fits_do_not_count() {
    let pure_exp: Vec<f64> = (0..POST)
        .map(|k| 0.1 * (-(k as f64 * DT) / 0.01).exp())
        .collect();
    let mut responses: Vec<Vec<f64>> = (0..12).map(|_| response(152.0, 0.034)).collect();
    responses.extend((0..5).map(|_| pure_exp.clone()));

    let d = edge_damping(&responses, DT).expect("12 admissible fits assess");
    assert_eq!((d.fitted, d.edges), (12, 17));
    assert!((d.zeta - 0.034).abs() < 0.003, "{d:?}");

    let mut short = responses.clone();
    short.remove(0);
    assert_eq!(
        edge_damping(&short, DT),
        Err(EdgeDampingError::TooFewFits {
            fitted: 11,
            edges: 16
        })
    );
}

#[test]
fn a_run_of_edges_that_do_not_decay_is_assessed_at_zero_damping() {
    let responses: Vec<Vec<f64>> = (0..14).map(|_| response(152.0, -0.003)).collect();

    let d = edge_damping(&responses, DT).expect("a ring that does not decay is still a ring");

    assert_eq!((d.fitted, d.edges), (14, 14));
    assert_eq!(d.zeta, 0.0);
    assert!((d.damped_hz - 152.0).abs() < 1.0, "{d:?}");
}

#[test]
fn edges_that_do_not_decay_count_toward_the_minimum_and_lower_the_median() {
    let mut responses: Vec<Vec<f64>> = (0..8).map(|_| response(152.0, 0.04)).collect();
    responses.extend((0..8).map(|_| response(152.0, -0.003)));

    let d = edge_damping(&responses, DT).expect("16 ringing edges assess");

    assert_eq!((d.fitted, d.edges), (16, 16));
    assert!((d.zeta - 0.02).abs() < 0.004, "{d:?}");
}

#[test]
fn headline_is_the_median_not_the_mean() {
    let mut responses: Vec<Vec<f64>> = (0..12).map(|_| response(152.0, 0.034)).collect();
    responses.push(response(152.0, 0.3));

    let d = edge_damping(&responses, DT).unwrap();

    assert!((d.zeta - 0.034).abs() < 0.003, "{d:?}");
}

#[test]
fn one_outlier_frequency_does_not_trip_the_spread_limit() {
    let mut responses: Vec<Vec<f64>> = (0..20).map(|_| response(152.0, 0.034)).collect();
    responses.push(response(246.0, 0.034));

    let d = edge_damping(&responses, DT).unwrap();

    assert!(d.hz_spread < 1.0, "{d:?}");
    assert!((d.damped_hz - 152.0).abs() < 1.0, "{d:?}");
    assert_eq!(d.fitted, 21);
}

#[test]
fn no_edges_and_nan_edges_do_not_panic() {
    assert_eq!(
        edge_damping(&[], DT),
        Err(EdgeDampingError::TooFewFits {
            fitted: 0,
            edges: 0
        })
    );
    let nan = vec![vec![f64::NAN; POST]; 13];
    assert_eq!(
        edge_damping(&nan, DT),
        Err(EdgeDampingError::TooFewFits {
            fitted: 0,
            edges: 13
        })
    );
}

#[test]
fn probe_metrics_reports_damping_from_the_velocity_edges() {
    let s = synthetic_probe_series(&ramp(150.0, 154.0, 14), 0.034);

    let m = probe_metrics(&s);

    assert_eq!(m.edges, 14);
    let d = m.damping.expect("14 coherent edges assess");
    assert_eq!(d.fitted, 14);
    assert!((d.zeta - 0.034).abs() < 0.003, "{d:?}");
}

#[test]
fn probe_metrics_counts_only_admissible_edges_of_a_verifiable_run() {
    // `None` edges carry a pure exponential instead of a ring, so their fits are
    // inadmissible.
    let mut hz: Vec<Option<f64>> = vec![Some(152.0); 12];
    hz.extend(std::iter::repeat_n(None, 8));
    let m = probe_metrics(&synthetic_probe_series_with_gaps(&hz, 0.034));
    assert_eq!(m.edges, 20);
    let d = m.damping.expect("12 admissible fits among 20 edges assess");
    assert_eq!((d.fitted, d.edges), (12, 20));

    hz[11] = None;
    let m = probe_metrics(&synthetic_probe_series_with_gaps(&hz, 0.034));
    assert_eq!(m.edges, 20);
    assert_eq!(
        m.damping,
        Err(EdgeDampingError::TooFewFits {
            fitted: 11,
            edges: 20
        })
    );
}
