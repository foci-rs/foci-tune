//! Gain and ladder checks the prepare form shows before a ladder is posted.

use serde::{Deserialize, Serialize};

use crate::format::{js_number, round_half_up, to_fixed};
use crate::ladder::{
    LadderAxis, PID_GAIN_MAX_RAW, default_values, is_writable_raw, median, to_raw,
};
use crate::rungs::seed_rung_raw;

const P_GAIN_DIVISOR: f64 = 256.0;

/// Most values a ladder may list.
pub const MAX_LADDER_VALUES: usize = 20;
/// Most repeats per ladder value.
pub const MAX_LADDER_REPEATS: usize = 10;
/// Most runs one ladder may queue, values times repeats.
pub const MAX_LADDER_RUNS: usize = 60;

/// A ladder request whose value list or repeat count the service refuses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LadderSizeError {
    /// No values or no repeats.
    #[error("a ladder needs at least one value and one repeat")]
    Empty,
    /// The value list or the repeat count exceeds its ceiling.
    #[error("{parameter} must be at most {max}")]
    TooLarge {
        /// `values` or `repeats`.
        parameter: &'static str,
        /// The ceiling.
        max: usize,
    },
    /// Values times repeats exceeds [`MAX_LADDER_RUNS`].
    #[error("a ladder queues at most {max} runs; this one would queue {runs}")]
    TooManyRuns {
        /// Runs the ladder would queue.
        runs: usize,
        /// The ceiling.
        max: usize,
    },
}

/// Checks a ladder request's size: at least one value and one repeat, at most
/// [`MAX_LADDER_VALUES`] values, [`MAX_LADDER_REPEATS`] repeats and [`MAX_LADDER_RUNS`] runs.
///
/// # Errors
///
/// Returns the first [`LadderSizeError`] in that order.
pub fn check_ladder_size(values: usize, repeats: usize) -> Result<(), LadderSizeError> {
    if values == 0 || repeats == 0 {
        return Err(LadderSizeError::Empty);
    }
    if values > MAX_LADDER_VALUES {
        return Err(LadderSizeError::TooLarge {
            parameter: "values",
            max: MAX_LADDER_VALUES,
        });
    }
    if repeats > MAX_LADDER_REPEATS {
        return Err(LadderSizeError::TooLarge {
            parameter: "repeats",
            max: MAX_LADDER_REPEATS,
        });
    }
    let runs = values * repeats;
    if runs > MAX_LADDER_RUNS {
        return Err(LadderSizeError::TooManyRuns {
            runs,
            max: MAX_LADDER_RUNS,
        });
    }
    Ok(())
}

/// Why the service would refuse a ladder of `values` values and `repeats` repeats as typed, as a
/// sentence; `None` when it would not. Repeats that are not a whole number are refused before
/// [`check_ladder_size`].
pub fn ladder_size_problem(values: usize, repeats: f64) -> Option<String> {
    if !(repeats.is_finite() && repeats.fract() == 0.0 && repeats >= 0.0) {
        return Some("repeats must be a whole number of at least 1".to_owned());
    }
    check_ladder_size(values, repeats as usize)
        .err()
        .map(|e| e.to_string())
}

/// The ladder fields as the operator typed them.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LadderFieldInput {
    /// Comma-separated gains.
    pub text: String,
    /// Runs per value, as typed.
    pub repeats: f64,
    /// Damping below which the sweep stops.
    pub floor: f64,
    /// Damping below which a value is marked marginal.
    pub marginal: f64,
}

/// One problem sentence per ladder field; `None` where the field is fine.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[cfg_attr(feature = "wasm", tsify(missing_as_null))]
pub struct LadderFieldErrors {
    /// Problem with the value list.
    pub values: Option<String>,
    /// Problem with the runs per value or the total number of runs.
    pub runs: Option<String>,
    /// Problem with the damping thresholds.
    pub thresholds: Option<String>,
}

/// The current gains of a stepper's outer loops, as the run request carries them.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct OuterGains {
    /// Raw velocity P gain.
    pub velocity_p: i32,
    /// Raw velocity I gain.
    pub velocity_i: i32,
    /// Raw position P gain.
    pub position_p: i32,
}

/// One ladder run as the ladder plot sees it.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[cfg_attr(feature = "wasm", tsify(missing_as_null))]
pub struct LadderEntry {
    /// The gain the run used; `None` for a run outside the ladder.
    pub value: Option<f64>,
    /// The run's headline damping.
    pub metric: Option<f64>,
    /// Finished `done` with a metric; anything else cannot be assessed.
    pub assessable: bool,
}

/// The median damping of one ladder value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[cfg_attr(feature = "wasm", tsify(missing_as_null))]
pub struct LadderMedian {
    /// The gain.
    pub value: f64,
    /// Median over the first repeats; `None` until every repeat has finished and when any
    /// of them cannot be assessed.
    pub median: Option<f64>,
    /// A repeat was not `done` or has no metric.
    pub unassessable: bool,
}

/// What is wrong with the ladder fields, as sentences for the fields they belong to. The value
/// list is split on commas, each value checked against the raw gain range, the runs per value
/// against [`MAX_LADDER_REPEATS`] and the total against [`MAX_LADDER_RUNS`]. The thresholds are
/// checked only when `probe` is set, since only probe ladders have a stop rule.
pub fn ladder_field_errors(input: &LadderFieldInput, probe: bool) -> LadderFieldErrors {
    let mut errors = LadderFieldErrors {
        values: None,
        runs: None,
        thresholds: None,
    };
    let parts: Vec<&str> = input
        .text
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .collect();
    let mut values: Vec<f64> = Vec::new();
    if parts.is_empty() {
        errors.values = Some("Enter at least one value, separated by commas.".to_owned());
    } else {
        for part in parts {
            match part.parse::<f64>() {
                Ok(v) if v.is_finite() => values.push(v),
                _ => {
                    errors.values = Some(format!("\"{part}\" is not a number."));
                    break;
                }
            }
        }
    }
    if errors.values.is_none() && values.len() > MAX_LADDER_VALUES {
        errors.values = Some(format!("Use at most {MAX_LADDER_VALUES} values."));
    }
    if errors.values.is_none()
        && let Some(v) = values.iter().find(|v| to_raw(**v).is_err())
    {
        errors.values = Some(format!(
            "{v} is outside the allowed range of 0 to {PID_GAIN_MAX_RAW} (raw)."
        ));
    }
    let repeats = input.repeats;
    if !(repeats.is_finite()
        && repeats.fract() == 0.0
        && (1.0..=MAX_LADDER_REPEATS as f64).contains(&repeats))
    {
        errors.runs = Some(format!(
            "Runs per value must be a whole number from 1 to {MAX_LADDER_REPEATS}."
        ));
    } else {
        let runs = values.len() * repeats as usize;
        if runs > MAX_LADDER_RUNS {
            errors.runs = Some(format!(
                "A sweep queues at most {MAX_LADDER_RUNS} runs; this one would queue {runs}."
            ));
        }
    }
    if probe && !(input.floor.is_finite() && input.marginal.is_finite()) {
        errors.thresholds =
            Some("Stop below damping and Mark as marginal below must be numbers.".to_owned());
    }
    errors
}

/// The first of `values` that rounds outside the raw gain range, as the sentence the ladder
/// request refuses it with.
pub fn raw_gain_problem(values: &[f64]) -> Option<String> {
    values.iter().find_map(|&v| match to_raw(v) {
        Ok(_) => None,
        Err(crate::ladder::LadderError::OutOfRange { raw, .. }) => Some(format!(
            "{v} rounds to raw {raw}, outside 0..={PID_GAIN_MAX_RAW}"
        )),
    })
}

/// Why the run request refuses its gain `name` at `raw`, as the run endpoint says it; `None`
/// when [`is_writable_raw`] accepts it. A value that is not a whole number is refused with the
/// same sentence.
pub fn run_gain_problem(name: &str, raw: f64) -> Option<String> {
    let whole = raw.is_finite() && raw.fract() == 0.0;
    // `as` saturates, and a saturated value is outside the writable range.
    let writable = whole && is_writable_raw(raw as i32);
    (!writable).then(|| {
        format!(
            "{name} {} is outside 0..={PID_GAIN_MAX_RAW}",
            js_number(raw)
        )
    })
}

/// The shown gains a ladder on `axis` starts with, from the stepper's current gains; see
/// [`default_values`].
pub fn default_ladder_values(axis: LadderAxis, gains: &OuterGains) -> Vec<f64> {
    let current = match axis {
        LadderAxis::VelocityP => gains.velocity_p,
        LadderAxis::VelocityI => gains.velocity_i,
        LadderAxis::PositionP => gains.position_p,
    };
    default_values(axis, current)
        .into_iter()
        .map(|v| v.shown)
        .collect()
}

/// The median metric per ladder value over its first `repeats` runs in run order, ascending by
/// value, as the ladder stop rule takes it: none until every repeat has finished, and none,
/// marked unassessable, when any of them was not `done` or has no metric.
pub fn ladder_medians(entries: &[LadderEntry], repeats: usize) -> Vec<LadderMedian> {
    let mut groups: Vec<(f64, Vec<&LadderEntry>)> = Vec::new();
    for entry in entries {
        let Some(value) = entry.value else { continue };
        match groups.iter_mut().find(|(v, _)| *v == value) {
            Some((_, group)) => group.push(entry),
            None => groups.push((value, vec![entry])),
        }
    }
    groups.sort_by(|a, b| a.0.total_cmp(&b.0));
    groups
        .into_iter()
        .map(|(value, group)| {
            let first = &group[..group.len().min(repeats)];
            let unassessable = first.iter().any(|e| !e.assessable || e.metric.is_none());
            let complete = first.len() >= repeats && !unassessable;
            let metrics: Vec<f64> = first.iter().filter_map(|e| e.metric).collect();
            LadderMedian {
                value,
                median: complete.then(|| median(&metrics)),
                unassessable,
            }
        })
        .collect()
}

/// Runs one gain makes over `repeats`: each repeat is a recording at each of the `speed_count`
/// test speeds, a probe and a standstill.
pub fn gain_runs(repeats: usize, speed_count: usize) -> usize {
    repeats * (speed_count + 2)
}

/// How many runs a ladder step makes, as the service counts them: [`gain_runs`] for every rung,
/// plus one repeat's set when the seed's own gain is among `rung_raws`, for the drift check.
pub fn step_runs(
    axis: LadderAxis,
    seed_raw: i32,
    rung_raws: &[i32],
    repeats: usize,
    speed_count: usize,
) -> usize {
    let seed_in_ladder = seed_rung_raw(axis, seed_raw).is_some_and(|raw| rung_raws.contains(&raw));
    rung_raws.len() * gain_runs(repeats, speed_count)
        + if seed_in_ladder {
            gain_runs(1, speed_count)
        } else {
            0
        }
}

/// How much `step` steps change the gain, in percent, when an octave is split into `divisions`:
/// `2^(step / divisions) - 1`, rounded half up.
pub fn step_percent(step: i32, divisions: u32) -> i32 {
    round_half_up((2f64.powf(f64::from(step) / f64::from(divisions)) - 1.0) * 100.0) as i32
}

/// Why a gain typed for the final choice cannot be used, as a sentence; `None` when it can.
pub fn manual_problem(value: f64) -> Option<&'static str> {
    if !value.is_finite() {
        return Some("Enter a number.");
    }
    if value <= 0.0 {
        return Some("The gain must be above zero.");
    }
    if !(1..=PID_GAIN_MAX_RAW).contains(&(value.round() as i32)) {
        return Some("That gain is outside what the stepper accepts.");
    }
    None
}

/// A raw P gain in the units the controller displays it in: the raw value over 256, to three
/// decimals with ties rounded away from zero.
pub fn p_gain(raw: f64) -> String {
    to_fixed(raw / P_GAIN_DIVISOR, 3)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ladder_preview::preview_ladder;

    fn input(text: &str, repeats: f64) -> LadderFieldInput {
        LadderFieldInput {
            text: text.to_owned(),
            repeats,
            floor: 0.05,
            marginal: 0.08,
        }
    }

    fn list(count: usize) -> String {
        (0..count)
            .map(|i| (100 + i).to_string())
            .collect::<Vec<_>>()
            .join(", ")
    }

    #[test]
    fn a_valid_sweep_has_no_errors() {
        let errors = ladder_field_errors(&input("100, 120", 2.0), true);

        assert_eq!(
            errors,
            LadderFieldErrors {
                values: None,
                runs: None,
                thresholds: None
            }
        );
    }

    #[test]
    fn an_empty_or_malformed_value_list_is_an_error_on_the_values_field() {
        assert_eq!(
            ladder_field_errors(&input("  ", 2.0), true)
                .values
                .as_deref(),
            Some("Enter at least one value, separated by commas.")
        );
        assert_eq!(
            ladder_field_errors(&input("100, abc", 2.0), true)
                .values
                .as_deref(),
            Some("\"abc\" is not a number.")
        );
    }

    #[test]
    fn too_many_values_or_a_value_outside_the_range_belong_to_the_values_field() {
        assert_eq!(
            ladder_field_errors(&input(&list(21), 2.0), true)
                .values
                .as_deref(),
            Some("Use at most 20 values.")
        );
        assert_eq!(
            ladder_field_errors(&input("100, 70000", 2.0), true)
                .values
                .as_deref(),
            Some("70000 is outside the allowed range of 0 to 32767 (raw).")
        );
    }

    #[test]
    fn runs_per_value_and_the_total_are_errors_on_the_runs_field() {
        let per_value = Some("Runs per value must be a whole number from 1 to 10.");
        assert_eq!(
            ladder_field_errors(&input("100, 120", 0.0), true)
                .runs
                .as_deref(),
            per_value
        );
        assert_eq!(
            ladder_field_errors(&input("100, 120", 11.0), true)
                .runs
                .as_deref(),
            per_value
        );
        assert_eq!(
            ladder_field_errors(&input("100, 120", 1.5), true)
                .runs
                .as_deref(),
            per_value
        );
        assert_eq!(
            ladder_field_errors(&input(&list(10), 7.0), true)
                .runs
                .as_deref(),
            Some("A sweep queues at most 60 runs; this one would queue 70.")
        );
    }

    #[test]
    fn non_numeric_thresholds_are_errors_only_for_sweeps_with_a_stop_rule() {
        let mut typed = input("100, 120", 2.0);
        typed.floor = f64::NAN;

        assert_eq!(
            ladder_field_errors(&typed, true).thresholds.as_deref(),
            Some("Stop below damping and Mark as marginal below must be numbers.")
        );
        assert_eq!(ladder_field_errors(&typed, false).thresholds, None);
    }

    #[test]
    fn a_value_outside_the_raw_range_is_refused_with_the_value_shown() {
        assert_eq!(
            raw_gain_problem(&[800.0, 40000.0]).as_deref(),
            Some("40000 rounds to raw 40000, outside 0..=32767")
        );
        assert_eq!(raw_gain_problem(&[800.0, 32767.4]), None);
    }

    #[test]
    fn default_values_start_from_the_gain_of_the_axis() {
        let gains = OuterGains {
            velocity_p: 841,
            velocity_i: 412,
            position_p: 10,
        };

        assert_eq!(
            default_ladder_values(LadderAxis::VelocityP, &gains),
            [641.0, 741.0, 941.0, 1041.0, 1141.0, 1241.0]
        );
        assert_eq!(
            default_ladder_values(LadderAxis::PositionP, &gains),
            [10.0, 30.0, 50.0, 70.0, 90.0]
        );
        assert_eq!(
            default_ladder_values(LadderAxis::VelocityI, &gains),
            [200.0, 400.0, 600.0, 800.0]
        );
    }

    #[test]
    fn default_values_omit_rungs_outside_the_raw_range() {
        let gains = OuterGains {
            velocity_p: 32500,
            velocity_i: 0,
            position_p: 0,
        };

        assert_eq!(
            default_ladder_values(LadderAxis::VelocityP, &gains),
            [32300.0, 32400.0, 32600.0, 32700.0]
        );
    }

    fn entry(value: f64, metric: Option<f64>, assessable: bool) -> LadderEntry {
        LadderEntry {
            value: Some(value),
            metric,
            assessable,
        }
    }

    #[test]
    fn a_not_comparable_repeat_makes_the_value_unassessable() {
        let medians = ladder_medians(
            &[
                entry(100.0, Some(0.2), true),
                entry(200.0, Some(0.3), true),
                entry(100.0, Some(0.25), false),
                entry(200.0, Some(0.1), true),
            ],
            2,
        );

        assert_eq!(
            medians,
            [
                LadderMedian {
                    value: 100.0,
                    median: None,
                    unassessable: true
                },
                LadderMedian {
                    value: 200.0,
                    median: Some(0.2),
                    unassessable: false
                },
            ]
        );
    }

    #[test]
    fn only_the_first_repeats_count_in_run_order() {
        let medians = ladder_medians(
            &[
                entry(100.0, Some(0.2), true),
                entry(100.0, Some(0.4), true),
                entry(100.0, None, false),
            ],
            2,
        );

        assert_eq!(
            medians,
            [LadderMedian {
                value: 100.0,
                median: Some(0.30000000000000004),
                unassessable: false
            }]
        );
    }

    #[test]
    fn a_value_short_of_its_repeats_has_no_median_yet() {
        let medians = ladder_medians(&[entry(100.0, Some(0.2), true)], 3);

        assert_eq!(medians[0].median, None);
        assert!(!medians[0].unassessable);
    }

    fn raws(lower: i32, upper: i32) -> Vec<i32> {
        preview_ladder(LadderAxis::VelocityP, 841.0, lower, upper, 3)
            .expect("a valid seed")
            .gains
            .iter()
            .map(|g| g.raw)
            .collect()
    }

    #[test]
    fn one_gain_runs_a_recording_per_speed_a_probe_and_a_standstill_per_repeat() {
        assert_eq!(gain_runs(3, 3), 3 * 5);
    }

    #[test]
    fn step_runs_are_gains_times_repeats_times_a_recording_per_speed_plus_two() {
        assert_eq!(
            step_runs(LadderAxis::VelocityP, 841, &raws(1, 3), 3, 3),
            3 * 3 * 5
        );
    }

    #[test]
    fn step_runs_add_a_set_when_the_seed_is_in_the_ladder_for_the_drift_check() {
        assert_eq!(
            step_runs(LadderAxis::VelocityP, 841, &raws(-3, 3), 3, 3),
            7 * 3 * 5 + 5
        );
    }

    #[test]
    fn step_runs_match_the_service_count_for_the_default_ladder() {
        assert_eq!(
            step_runs(LadderAxis::VelocityP, 841, &raws(-3, 3), 3, 3),
            110
        );
    }

    #[test]
    fn a_zero_velocity_i_seed_counts_the_stand_in_seed_as_in_the_ladder() {
        assert_eq!(
            step_runs(LadderAxis::VelocityI, 0, &[400, 504], 2, 2),
            2 * 2 * 4 + 4
        );
    }

    #[test]
    fn a_ladder_without_values_or_repeats_is_empty() {
        assert_eq!(check_ladder_size(0, 2), Err(LadderSizeError::Empty));
        assert_eq!(check_ladder_size(3, 0), Err(LadderSizeError::Empty));
        assert_eq!(
            LadderSizeError::Empty.to_string(),
            "a ladder needs at least one value and one repeat"
        );
    }

    #[test]
    fn a_ladder_over_a_ceiling_names_the_parameter_and_its_ceiling() {
        let too_many_values = check_ladder_size(MAX_LADDER_VALUES + 1, 1);
        let too_many_repeats = check_ladder_size(1, MAX_LADDER_REPEATS + 1);

        assert_eq!(
            too_many_values.map_err(|e| e.to_string()),
            Err("values must be at most 20".to_owned())
        );
        assert_eq!(
            too_many_repeats.map_err(|e| e.to_string()),
            Err("repeats must be at most 10".to_owned())
        );
    }

    #[test]
    fn a_ladder_over_the_run_ceiling_names_its_run_count() {
        let size = check_ladder_size(MAX_LADDER_VALUES, 4);

        assert_eq!(
            size,
            Err(LadderSizeError::TooManyRuns {
                runs: 80,
                max: MAX_LADDER_RUNS
            })
        );
        assert_eq!(
            size.map_err(|e| e.to_string()),
            Err("a ladder queues at most 60 runs; this one would queue 80".to_owned())
        );
    }

    #[test]
    fn a_typed_ladder_size_refuses_repeats_that_are_not_a_whole_number() {
        assert_eq!(
            ladder_size_problem(2, 1.5),
            Some("repeats must be a whole number of at least 1".to_owned())
        );
        assert_eq!(
            ladder_size_problem(2, -1.0),
            Some("repeats must be a whole number of at least 1".to_owned())
        );
        assert_eq!(
            ladder_size_problem(2, 0.0),
            Some("a ladder needs at least one value and one repeat".to_owned())
        );
        assert_eq!(ladder_size_problem(20, 3.0), None);
    }

    #[test]
    fn a_run_gain_inside_the_raw_range_has_no_problem() {
        assert_eq!(run_gain_problem("gains.velocity_p", 0.0), None);
        assert_eq!(run_gain_problem("gains.velocity_p", 32767.0), None);
    }

    #[test]
    fn a_run_gain_outside_the_raw_range_is_refused_as_the_run_request_refuses_it() {
        assert_eq!(
            run_gain_problem("gains.velocity_p", 40000.0),
            Some("gains.velocity_p 40000 is outside 0..=32767".to_owned())
        );
        assert_eq!(
            run_gain_problem("gains.position_p", -1.0),
            Some("gains.position_p -1 is outside 0..=32767".to_owned())
        );
    }

    #[test]
    fn a_run_gain_that_is_not_a_whole_number_is_refused() {
        assert_eq!(
            run_gain_problem("gains.velocity_i", 1.5),
            Some("gains.velocity_i 1.5 is outside 0..=32767".to_owned())
        );
        assert!(run_gain_problem("gains.velocity_i", f64::NAN).is_some());
    }

    #[test]
    fn the_offered_divisions_are_12_19_26_and_41_percent_apart() {
        let steps: Vec<i32> = [6, 4, 3, 2]
            .into_iter()
            .map(|d| step_percent(1, d))
            .collect();

        assert_eq!(steps, [12, 19, 26, 41]);
    }

    #[test]
    fn several_steps_compound_and_steps_down_are_negative() {
        assert_eq!(step_percent(3, 3), 100);
        assert_eq!(step_percent(-3, 3), -50);
        assert_eq!(step_percent(-1, 3), -21);
        assert_eq!(step_percent(0, 3), 0);
    }

    #[test]
    fn a_step_percent_tie_rounds_up_as_the_step_list_always_showed_it() {
        assert_eq!(step_percent(-9, 3), -87);
    }

    #[test]
    fn a_typed_gain_is_refused_with_a_sentence_or_accepted() {
        let cases = [
            (1060.0, None),
            (800.4, None),
            (50.0, None),
            (0.0, Some("The gain must be above zero.")),
            (-5.0, Some("The gain must be above zero.")),
            (
                40000.0,
                Some("That gain is outside what the stepper accepts."),
            ),
            (
                100000.0,
                Some("That gain is outside what the stepper accepts."),
            ),
            (f64::NAN, Some("Enter a number.")),
        ];

        for (value, problem) in cases {
            assert_eq!(manual_problem(value), problem, "gain {value}");
        }
    }

    #[test]
    fn a_p_gain_is_the_raw_value_over_256_to_three_decimals() {
        assert_eq!(p_gain(841.0), "3.285");
        assert_eq!(p_gain(256.0), "1.000");
    }

    #[test]
    fn a_p_gain_tie_rounds_up_as_the_display_always_did() {
        assert_eq!(p_gain(16.0), "0.063");
    }
}
