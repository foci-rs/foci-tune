//! Position units and the motion regime that converts them to millimetres.

use serde::{Deserialize, Serialize};

/// TMC4671 position units per motor revolution, independent of encoder resolution.
pub const POSITION_UNITS_PER_REV: f64 = 65536.0;

/// Converts position units to micrometres of travel at a motor rotation distance.
pub fn position_um(units: i32, motor_rotation_distance_mm: f64) -> f64 {
    f64::from(units) * motor_rotation_distance_mm / POSITION_UNITS_PER_REV * 1000.0
}

/// Size of an encoder count of `quantum_units` position units, in micrometres of travel.
pub fn quantum_um(quantum_units: f64, motor_rotation_distance_mm: f64) -> f64 {
    quantum_units * motor_rotation_distance_mm / POSITION_UNITS_PER_REV * 1000.0
}

/// Motion regime of one channel.
#[derive(Debug, Clone, PartialEq)]
pub struct Regime {
    /// Linear travel per motor revolution, with any gear ratio already folded in.
    pub motor_rotation_distance_mm: f64,
    /// Encoder counts per motor revolution.
    pub encoder_counts_per_rev: u32,
    /// PWM frequency in Hz.
    pub pwm_hz: u32,
    /// MCU clock frequency in Hz.
    pub clock_freq: u32,
}

impl Regime {
    /// Converts position units to micrometres of travel.
    pub fn position_um(&self, units: i32) -> f64 {
        position_um(units, self.motor_rotation_distance_mm)
    }

    /// Size of one encoder count in position units.
    pub fn quantum_units(&self) -> f64 {
        POSITION_UNITS_PER_REV / f64::from(self.encoder_counts_per_rev)
    }

    /// Size of one encoder count in micrometres of travel.
    pub fn quantum_um(&self) -> f64 {
        quantum_um(self.quantum_units(), self.motor_rotation_distance_mm)
    }
}

/// The constants live samples need.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LiveRegime {
    /// MCU clock frequency in Hz.
    pub clock_freq: f64,
    /// Linear travel per motor revolution, in millimetres.
    pub motor_rotation_distance_mm: f64,
}

/// The constants live samples need: the batch's clock when known, else the run's record.
///
/// # Errors
///
/// A sentence saying which constant is unknown.
pub fn live_regime(
    batch_clock: f64,
    run_clock: Option<f64>,
    run_rotation_distance_mm: Option<f64>,
    stepper_rotation_distance_mm: Option<f64>,
) -> Result<LiveRegime, String> {
    let clock_freq = if batch_clock > 0.0 {
        batch_clock
    } else {
        run_clock.unwrap_or(0.0)
    };
    let distance = run_rotation_distance_mm
        .or(stepper_rotation_distance_mm)
        .unwrap_or(0.0);
    if clock_freq <= 0.0 {
        return Err("the board's clock frequency is unknown".to_owned());
    }
    if distance.is_nan() || distance <= 0.0 {
        return Err("the motor rotation distance is unknown".to_owned());
    }
    Ok(LiveRegime {
        clock_freq,
        motor_rotation_distance_mm: distance,
    })
}

/// One batch of raw live samples of a channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct LiveSamples {
    /// MCU timer ticks.
    pub ticks: Vec<u32>,
    /// Actual position in position units.
    pub tmc_position: Vec<i32>,
    /// Position error in position units.
    pub position_error: Vec<i32>,
}

/// The last sample of the batch before, from which velocity continues.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LiveCursor {
    /// MCU timer ticks.
    pub tick: u32,
    /// Actual position in position units.
    pub position: i32,
}

/// Live samples converted to plot units.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[cfg_attr(feature = "wasm", tsify(missing_as_null))]
pub struct LiveConverted {
    /// Seconds since the first tick of the live trace.
    pub t_s: Vec<f64>,
    /// Position error in micrometres.
    pub position_error_um: Vec<f64>,
    /// Velocity in mm/s; none where no time has passed since the sample before.
    #[cfg_attr(feature = "wasm", tsify(type = "(number | null)[]"))]
    pub velocity_mm_s: Vec<Option<f64>>,
}

/// Converts a batch of live samples. `first_tick` is the trace's first tick and `previous` the
/// last sample before the batch, none for the first batch. Tick and position differences wrap
/// as the counters do.
pub fn convert_live_samples(
    samples: &LiveSamples,
    regime: &LiveRegime,
    first_tick: u32,
    previous: Option<LiveCursor>,
) -> LiveConverted {
    let mut out = LiveConverted {
        t_s: Vec::with_capacity(samples.ticks.len()),
        position_error_um: Vec::with_capacity(samples.ticks.len()),
        velocity_mm_s: Vec::with_capacity(samples.ticks.len()),
    };
    let mut before = previous;
    for ((&tick, &position), &error) in samples
        .ticks
        .iter()
        .zip(&samples.tmc_position)
        .zip(&samples.position_error)
    {
        let (t_s, error_um, velocity) =
            convert_live_sample(regime, first_tick, before, tick, position, error);
        out.t_s.push(t_s);
        out.position_error_um.push(error_um);
        out.velocity_mm_s.push(velocity);
        before = Some(LiveCursor { tick, position });
    }
    out
}

/// One live sample as seconds, micrometres of position error and mm/s, the last none when no
/// time has passed since `previous`.
pub fn convert_live_sample(
    regime: &LiveRegime,
    first_tick: u32,
    previous: Option<LiveCursor>,
    tick: u32,
    position: i32,
    position_error: i32,
) -> (f64, f64, Option<f64>) {
    let distance = regime.motor_rotation_distance_mm;
    let t_s = f64::from(tick.wrapping_sub(first_tick)) / regime.clock_freq;
    let velocity = previous.and_then(|p| {
        let dt = f64::from(tick.wrapping_sub(p.tick)) / regime.clock_freq;
        (dt > 0.0).then(|| position_um(position.wrapping_sub(p.position), distance) / 1000.0 / dt)
    });
    (t_s, position_um(position_error, distance), velocity)
}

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

    fn regime(clock_freq: f64, motor_rotation_distance_mm: f64) -> LiveRegime {
        LiveRegime {
            clock_freq,
            motor_rotation_distance_mm,
        }
    }

    #[test]
    fn quantum_um_scales_position_units_by_the_rotation_distance() {
        assert!((quantum_um(16.0, 40.0) - 9.765_625).abs() < 1e-9);
    }

    #[test]
    fn live_regime_prefers_the_batch_clock() {
        let outcome = live_regime(260e6, None, None, Some(40.0));
        assert_eq!(outcome, Ok(regime(260e6, 40.0)));
    }

    #[test]
    fn live_regime_falls_back_to_the_run_regime() {
        let outcome = live_regime(0.0, Some(170e6), Some(32.0), Some(40.0));
        assert_eq!(outcome, Ok(regime(170e6, 32.0)));
    }

    #[test]
    fn live_regime_refuses_an_unknown_clock_or_distance() {
        assert_eq!(
            live_regime(0.0, None, None, Some(40.0)),
            Err("the board's clock frequency is unknown".to_owned())
        );
        assert_eq!(
            live_regime(1e6, None, None, None),
            Err("the motor rotation distance is unknown".to_owned())
        );
    }

    #[test]
    fn live_samples_use_the_batch_clock_and_the_rotation_distance() {
        let batch = convert_live_samples(
            &LiveSamples {
                ticks: vec![5000, 6000],
                tmc_position: vec![0, 1000],
                position_error: vec![1000, 0],
            },
            &regime(1_000_000.0, 65.536),
            5000,
            None,
        );
        assert_eq!(batch.t_s, vec![0.0, 0.001]);
        assert_eq!(batch.position_error_um, vec![1000.0, 0.0]);
        assert_eq!(batch.velocity_mm_s[0], None);
        assert!((batch.velocity_mm_s[1].unwrap() - 1000.0).abs() < 1e-9);
    }

    #[test]
    fn live_velocity_continues_across_batches() {
        let batch = convert_live_samples(
            &LiveSamples {
                ticks: vec![2000],
                tmc_position: vec![3000],
                position_error: vec![0],
            },
            &regime(1000.0, 65.536),
            0,
            Some(LiveCursor {
                tick: 1000,
                position: 1000,
            }),
        );
        assert_eq!(batch.t_s, vec![2.0]);
        assert_eq!(batch.velocity_mm_s, vec![Some(2.0)]);
    }

    #[test]
    fn live_time_and_displacement_survive_counter_wraparound() {
        let batch = convert_live_samples(
            &LiveSamples {
                ticks: vec![u32::MAX - 499, 500],
                tmc_position: vec![i32::MAX - 499, i32::MIN + 500],
                position_error: vec![0, 0],
            },
            &regime(1000.0, 65.536),
            u32::MAX - 499,
            None,
        );
        assert_eq!(batch.t_s, vec![0.0, 1.0]);
        assert_eq!(batch.velocity_mm_s, vec![None, Some(1.0)]);
    }

    #[test]
    fn live_velocity_is_absent_when_no_time_has_passed() {
        let batch = convert_live_samples(
            &LiveSamples {
                ticks: vec![1000],
                tmc_position: vec![50],
                position_error: vec![0],
            },
            &regime(1000.0, 65.536),
            0,
            Some(LiveCursor {
                tick: 1000,
                position: 0,
            }),
        );
        assert_eq!(batch.velocity_mm_s, vec![None]);
    }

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
