//! The ladder a prepare form will run, as the operator sees it before starting.

use serde::{Deserialize, Serialize};

use crate::ladder::LadderAxis;
use crate::rungs::{RungNote, SEED_VELOCITY_I_RAW, SeedRefused, rung_values_in, seed_from};

/// A ladder step that will be run.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LadderGain {
    /// Rung exponent: the seed times `2^(step / divisions)`.
    pub step: i32,
    /// Unrounded gain.
    pub shown: f64,
    /// Gain as written to the stepper.
    pub raw: i32,
}

/// A ladder step that will not be run, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct LeftOutStep {
    /// Rung exponent.
    pub step: i32,
    /// Unrounded gain.
    pub shown: f64,
    /// Why the step is left out, as a sentence fragment following the gain.
    pub reason: String,
}

/// The gains a ladder will try and the steps it leaves out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct LadderPreview {
    /// Written value of the seed itself, whether or not the range includes it.
    pub seed_raw: i32,
    /// Steps that will be run, in step order.
    pub gains: Vec<LadderGain>,
    /// Steps left out, in step order.
    pub left: Vec<LeftOutStep>,
}

/// The ladder the service builds from a typed seed: the seed times `2^(step / divisions)` for
/// every step in `lower..=upper`, rounded to the written value. Steps whose gain cannot be
/// written, rounds to zero or repeats an earlier step's gain are left out with the reason. A zero
/// velocity I seed stands in as [`SEED_VELOCITY_I_RAW`].
///
/// # Errors
///
/// Returns the sentence the prepare form shows when the service would refuse the seed.
pub fn preview_ladder(
    axis: LadderAxis,
    seed: f64,
    lower: i32,
    upper: i32,
    divisions: u32,
) -> Result<LadderPreview, String> {
    let seed_raw = seed_from(axis, seed).map_err(|refused| match refused {
        SeedRefused::OutOfRange(_) => format!("{seed} is outside what the stepper accepts."),
        SeedRefused::Zero | SeedRefused::RoundsToZero => refused.to_string(),
    })?;
    let mut preview = LadderPreview {
        seed_raw: if seed_raw == 0 {
            SEED_VELOCITY_I_RAW as i32
        } else {
            seed_raw
        },
        gains: Vec::new(),
        left: Vec::new(),
    };
    for step in lower..=upper {
        let rung = rung_values_in(axis, seed_raw, divisions, step, step);
        let (shown, reason) = match (rung.values.first(), rung.notes.first()) {
            (Some(value), _) => match preview.gains.iter().find(|g| g.raw == value.raw) {
                Some(kept) => (
                    value.shown,
                    format!("is the same gain as step {}", kept.step),
                ),
                None => {
                    preview.gains.push(LadderGain {
                        step,
                        shown: value.shown,
                        raw: value.raw,
                    });
                    continue;
                }
            },
            (None, Some(RungNote::OutOfRange(shown))) => {
                (*shown, "is outside what the stepper accepts".to_owned())
            }
            (None, Some(RungNote::RoundedToZero(shown))) => (*shown, "rounds to zero".to_owned()),
            (None, Some(RungNote::Merged { .. }) | None) => {
                unreachable!("a one-step ladder has one value or one note, never a merge")
            }
        };
        preview.left.push(LeftOutStep {
            step,
            shown,
            reason,
        });
    }
    Ok(preview)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preview(axis: LadderAxis, seed: f64, lower: i32, upper: i32) -> LadderPreview {
        preview_ladder(axis, seed, lower, upper, 3).expect("a valid seed")
    }

    fn steps_and_raws(p: &LadderPreview) -> Vec<(i32, i32)> {
        p.gains.iter().map(|g| (g.step, g.raw)).collect()
    }

    #[test]
    fn a_p_ladder_is_the_seed_times_two_to_the_k_over_three_rounded() {
        let p = preview(LadderAxis::VelocityP, 1000.0, -3, 3);

        assert_eq!(
            steps_and_raws(&p),
            [
                (-3, 500),
                (-2, 630),
                (-1, 794),
                (0, 1000),
                (1, 1260),
                (2, 1587),
                (3, 2000)
            ]
        );
    }

    #[test]
    fn a_step_whose_gain_cannot_be_written_is_left_out_with_its_reason() {
        let p = preview(LadderAxis::VelocityP, 30000.0, 0, 3);

        let left: Vec<i32> = p.left.iter().map(|l| l.step).collect();
        assert_eq!(p.gains.iter().map(|g| g.step).collect::<Vec<_>>(), [0]);
        assert_eq!(left, [1, 2, 3]);
        assert_eq!(p.left[0].reason, "is outside what the stepper accepts");
    }

    #[test]
    fn steps_that_round_to_the_same_gain_keep_the_first_and_name_it() {
        let p = preview(LadderAxis::VelocityP, 4.0, -2, -1);

        assert_eq!(steps_and_raws(&p), [(-2, 3)]);
        assert_eq!(p.left.len(), 1);
        assert_eq!(p.left[0].step, -1);
        assert_eq!(p.left[0].reason, "is the same gain as step -2");
    }

    #[test]
    fn a_gain_that_rounds_to_zero_is_left_out() {
        let p = preview(LadderAxis::VelocityP, 1.0, -4, -4);

        assert!(p.left.iter().any(|l| l.reason == "rounds to zero"));
    }

    #[test]
    fn a_zero_velocity_i_seed_stands_in_as_the_default_raw_seed_of_400() {
        let p = preview(LadderAxis::VelocityI, 0.0, 0, 0);

        assert_eq!(p.gains[0].raw, 400);
        assert_eq!(p.seed_raw, 400);
    }

    #[test]
    fn a_refused_seed_is_a_problem_with_a_sentence() {
        let cases = [
            (
                LadderAxis::VelocityP,
                0.0,
                "The seed can't be zero. Use a value above zero, or the live value.",
            ),
            (
                LadderAxis::PositionP,
                0.0,
                "The seed can't be zero. Use a value above zero, or the live value.",
            ),
            (
                LadderAxis::VelocityP,
                0.2,
                "The seed is too small: it rounds to zero when written to the stepper. \
                 Use a larger value.",
            ),
            (
                LadderAxis::VelocityP,
                40000.0,
                "40000 is outside what the stepper accepts.",
            ),
        ];

        for (axis, seed, problem) in cases {
            assert_eq!(
                preview_ladder(axis, seed, -3, 3, 3),
                Err(problem.to_owned()),
                "{axis:?} seed {seed}"
            );
        }
    }

    #[test]
    fn a_finer_division_spaces_the_same_steps_closer() {
        let p = preview_ladder(LadderAxis::VelocityP, 1000.0, -3, 3, 6).expect("a valid seed");

        let raws: Vec<i32> = p.gains.iter().map(|g| g.raw).collect();
        assert_eq!(raws, [707, 794, 891, 1000, 1122, 1260, 1414]);
    }

    #[test]
    fn the_seed_raw_is_reported_when_the_range_leaves_it_out() {
        let p = preview(LadderAxis::VelocityP, 841.0, 1, 3);

        assert_eq!(p.seed_raw, 841);
        assert!(p.gains.iter().all(|g| g.raw != 841));
    }
}
