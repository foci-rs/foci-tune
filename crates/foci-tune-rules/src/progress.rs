//! How far along a run is and how long a set of runs takes.

use serde::{Deserialize, Serialize};

/// The run states in order, as the run reports them.
const RUN_STEPS: [&str; 8] = [
    "preparing",
    "writing_gains",
    "baseline",
    "recording",
    "moving",
    "draining",
    "verifying",
    "analyzing",
];
const MOVING_AT: usize = 4;
const BEFORE_SHARE: f64 = 0.1;
const AFTER_SHARE: f64 = 0.1;

/// Number of states a run goes through, the length of the progress scale.
pub const RUN_STEP_COUNT: usize = RUN_STEPS.len();

/// How far along a run is.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[cfg_attr(feature = "wasm", tsify(missing_as_null))]
#[serde(rename_all = "camelCase")]
pub struct RunProgress {
    /// 0 to 1 along the whole run.
    pub fraction: f64,
    /// One-based place among the run states.
    pub step: u32,
    /// Predicted seconds left of the motion; none outside it or without a prediction.
    pub seconds_left: Option<f64>,
}

/// How far along a run in `state` is, none for a state outside the progress scale. The quick
/// stages before the motion fill the first tenth and the last three the final tenth; the motion
/// fills the rest as the predicted script time elapses, held short of the end until the run
/// leaves it. `moving_started_ms` is when the run entered the motion, `now_ms` the time now.
pub fn run_progress(
    state: &str,
    moving_started_ms: Option<f64>,
    predicted_s: Option<f64>,
    now_ms: f64,
) -> Option<RunProgress> {
    let index = RUN_STEPS.iter().position(|s| *s == state)?;
    let step = u32::try_from(index + 1).ok()?;
    let idle = |fraction| RunProgress {
        fraction,
        step,
        seconds_left: None,
    };
    if index < MOVING_AT {
        return Some(idle(index as f64 * BEFORE_SHARE / MOVING_AT as f64));
    }
    if index > MOVING_AT {
        let after = RUN_STEPS.len() - MOVING_AT - 1;
        let done = (index - MOVING_AT - 1) as f64;
        return Some(idle(1.0 - AFTER_SHARE + done * AFTER_SHARE / after as f64));
    }
    let (Some(started), Some(predicted)) = (moving_started_ms, predicted_s.filter(|p| *p > 0.0))
    else {
        return Some(idle(BEFORE_SHARE));
    };
    let elapsed_s = ((now_ms - started) / 1000.0).max(0.0);
    let share = (elapsed_s / predicted).min(0.99);
    Some(RunProgress {
        fraction: BEFORE_SHARE + (1.0 - BEFORE_SHARE - AFTER_SHARE) * share,
        step,
        seconds_left: Some((predicted - elapsed_s).round().max(0.0)),
    })
}

/// Mean recorded run time of earlier runs, given as `(started, ended)` unix milliseconds, times
/// `run_count`, in seconds; none without a run that ended after it started.
pub fn expected_duration_seconds(runs_ms: &[(f64, f64)], run_count: usize) -> Option<f64> {
    let durations: Vec<f64> = runs_ms
        .iter()
        .filter(|(started, ended)| ended >= started)
        .map(|(started, ended)| ended - started)
        .collect();
    if durations.is_empty() {
        return None;
    }
    let mean = durations.iter().sum::<f64>() / durations.len() as f64;
    Some(mean / 1000.0 * run_count as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_steps_before_the_motion_fill_the_first_tenth() {
        let at = |state| run_progress(state, None, Some(40.0), 0.0).unwrap().fraction;
        assert_eq!(at("preparing"), 0.0);
        assert!((at("recording") - 0.075).abs() < 1e-12);
    }

    #[test]
    fn the_motion_fills_its_share_as_the_predicted_time_elapses() {
        let at = |now_ms| run_progress("moving", Some(10_000.0), Some(40.0), now_ms).unwrap();
        assert!((at(10_000.0).fraction - 0.1).abs() < 1e-12);
        assert!((at(30_000.0).fraction - 0.5).abs() < 1e-12);
        assert_eq!(at(30_000.0).seconds_left, Some(20.0));
        assert!(at(60_000.0).fraction < 0.9);
        assert_eq!(at(60_000.0).seconds_left, Some(0.0));
        assert_eq!(at(30_000.0).step, 5);
    }

    #[test]
    fn the_motion_holds_without_a_prediction_or_a_start_time() {
        let held = run_progress("moving", Some(10_000.0), None, 50_000.0).unwrap();
        assert_eq!(held.fraction, 0.1);
        assert_eq!(held.seconds_left, None);
        let unstarted = run_progress("moving", None, Some(40.0), 50_000.0).unwrap();
        assert_eq!(unstarted.fraction, 0.1);
    }

    #[test]
    fn the_stages_after_the_motion_fill_the_last_tenth() {
        let at = |state| run_progress(state, None, Some(40.0), 0.0).map(|p| p.fraction);
        assert!((at("draining").unwrap() - 0.9).abs() < 1e-12);
        assert!((at("analyzing").unwrap() - 0.9667).abs() < 1e-3);
        assert_eq!(at("killing"), None);
    }

    #[test]
    fn expected_duration_scales_the_mean_run_time_by_the_run_count() {
        let runs = [(0.0, 10_000.0), (1000.0, 21_000.0)];
        assert_eq!(expected_duration_seconds(&runs, 4), Some(60.0));
    }

    #[test]
    fn expected_duration_ignores_runs_that_end_before_they_start() {
        let runs = [(5000.0, 1000.0), (0.0, 10_000.0)];
        assert_eq!(expected_duration_seconds(&runs, 2), Some(20.0));
    }

    #[test]
    fn expected_duration_is_absent_without_a_recorded_run() {
        assert_eq!(expected_duration_seconds(&[], 4), None);
    }
}
