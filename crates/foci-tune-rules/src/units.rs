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
fn convert_live_sample(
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
}
