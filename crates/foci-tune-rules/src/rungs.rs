//! Seed validation and geometric (third-octave) rung values.

use serde::{Deserialize, Serialize};

use crate::ladder::{LadderAxis, LadderError, LadderValue, to_raw};

/// Raw value that seeds the velocity I ladder when the live gain is zero.
pub const SEED_VELOCITY_I_RAW: f64 = 400.0;
/// Divisions of an octave between neighbouring rungs unless the operator picks another: the
/// rungs are a third of an octave apart.
pub const DEFAULT_OCTAVE_DIVISIONS: u32 = 3;
/// Default lowest rung exponent: the seed times `2^(k/3)`.
pub const DEFAULT_LOWER_K: i32 = -3;
/// Default highest rung exponent.
pub const DEFAULT_UPPER_K: i32 = 3;

/// A displayed seed that cannot start a ladder.
#[derive(Debug, Clone, Copy, PartialEq, thiserror::Error)]
pub enum SeedRefused {
    /// A zero seed would scale to zero at every rung.
    #[error("The seed can't be zero. Use a value above zero, or the live value.")]
    Zero,
    /// The seed is nonzero but its raw value rounds to zero.
    #[error(
        "The seed is too small: it rounds to zero when written to the stepper. Use a larger value."
    )]
    RoundsToZero,
    /// The seed converts outside the writable range.
    #[error(transparent)]
    OutOfRange(LadderError),
}

/// Why a rung is absent from [`Rungs::values`].
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum RungNote {
    /// The shown value converts outside the writable range.
    OutOfRange(f64),
    /// The shown value rounds to a raw value of zero.
    RoundedToZero(f64),
    /// The shown value rounds to the raw value of an earlier rung.
    Merged {
        /// Omitted rung, in the axis' display unit.
        shown: f64,
        /// Kept rung with the same raw value.
        into: f64,
    },
}

/// Ascending rung values and the reasons any rung was left out.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rungs {
    /// Writable rungs, ascending by raw value.
    pub values: Vec<LadderValue>,
    /// One note per omitted rung.
    pub notes: Vec<RungNote>,
}

/// Converts a typed seed into a validated raw seed.
///
/// A velocity I seed of exactly zero is the live-zero case and returns `0`.
///
/// # Errors
///
/// Returns [`SeedRefused`] for a zero or zero-rounding seed, or one outside the writable range.
pub fn seed_from(axis: LadderAxis, shown: f64) -> Result<i32, SeedRefused> {
    let is_velocity_i = axis == LadderAxis::VelocityI;
    if shown == 0.0 {
        return if is_velocity_i {
            Ok(0)
        } else {
            Err(SeedRefused::Zero)
        };
    }
    let raw = to_raw(shown).map_err(SeedRefused::OutOfRange)?.raw;
    if raw == 0 {
        Err(SeedRefused::RoundsToZero)
    } else {
        Ok(raw)
    }
}

/// The written gain of the rung at `k = 0`, the seed's own gain; none when it cannot be written.
pub fn seed_rung_raw(axis: LadderAxis, seed_raw: i32) -> Option<i32> {
    rung_values(axis, seed_raw, 0, 0)
        .values
        .first()
        .map(|v| v.raw)
}

/// Third-octave rung values `seed * 2^(k/3)` for `k` in `lower_k..=upper_k`.
///
/// `seed_raw` must come from [`seed_from`]. A zero velocity I seed stands in as
/// [`SEED_VELOCITY_I_RAW`]. Rungs that fall outside the writable range, round to zero, or
/// repeat an earlier raw value are omitted and noted.
pub fn rung_values(axis: LadderAxis, seed_raw: i32, lower_k: i32, upper_k: i32) -> Rungs {
    rung_values_in(axis, seed_raw, DEFAULT_OCTAVE_DIVISIONS, lower_k, upper_k)
}

/// Like [`rung_values`] with the rungs `1 / divisions` of an octave apart: the seed times
/// `2^(k/divisions)`. `divisions` must be at least one.
pub fn rung_values_in(
    axis: LadderAxis,
    seed_raw: i32,
    divisions: u32,
    lower_k: i32,
    upper_k: i32,
) -> Rungs {
    let base = match axis {
        LadderAxis::VelocityI if seed_raw == 0 => SEED_VELOCITY_I_RAW,
        LadderAxis::VelocityP | LadderAxis::PositionP | LadderAxis::VelocityI => {
            f64::from(seed_raw)
        }
    };
    let mut rungs = Rungs {
        values: Vec::new(),
        notes: Vec::new(),
    };
    for k in lower_k..=upper_k {
        let shown = base * 2f64.powf(f64::from(k) / f64::from(divisions));
        let Ok(value) = to_raw(shown) else {
            rungs.notes.push(RungNote::OutOfRange(shown));
            continue;
        };
        if value.raw == 0 {
            rungs.notes.push(RungNote::RoundedToZero(shown));
        } else if let Some(kept) = rungs.values.iter().find(|v| v.raw == value.raw) {
            rungs.notes.push(RungNote::Merged {
                shown,
                into: kept.shown,
            });
        } else {
            rungs.values.push(value);
        }
    }
    rungs
}

/// Direction in which extending the ladder may find a better gain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub enum Extension {
    /// The best rung is the lowest of the ladder.
    Below,
    /// The best rung is the highest of the ladder.
    Above,
}

/// The rung an extension adds.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ExtensionRung {
    /// Rung exponent: one below the ladder's lower end or one above its upper end.
    pub k: i32,
    /// Unrounded gain.
    pub shown: f64,
    /// Gain as written to the stepper.
    pub raw: i32,
}

/// Why the ladder cannot be extended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum ExtensionRefused {
    /// The next gain cannot be written, or rounds to zero.
    #[error(
        "The next gain is outside what the stepper accepts, so the ladder can't be extended that way."
    )]
    OutOfRange,
    /// The next gain rounds to a raw value already measured.
    #[error(
        "The next gain would be the same as one already measured, so the ladder can't be extended that way."
    )]
    RepeatsMeasured,
}

/// The rung one exponent beyond the ladder's `lower_k` or `upper_k` end, as [`rung_values_in`]
/// computes it. `measured_raws` are the raw values of the ladder's rungs.
///
/// # Errors
///
/// Returns [`ExtensionRefused`] when the rung cannot be written or repeats a measured raw value.
pub fn extension_rung(
    axis: LadderAxis,
    seed_raw: i32,
    divisions: u32,
    lower_k: i32,
    upper_k: i32,
    ext: Extension,
    measured_raws: &[i32],
) -> Result<ExtensionRung, ExtensionRefused> {
    let k = match ext {
        Extension::Below => lower_k - 1,
        Extension::Above => upper_k + 1,
    };
    let value = rung_values_in(axis, seed_raw, divisions, k, k)
        .values
        .first()
        .copied()
        .ok_or(ExtensionRefused::OutOfRange)?;
    if measured_raws.contains(&value.raw) {
        return Err(ExtensionRefused::RepeatsMeasured);
    }
    Ok(ExtensionRung {
        k,
        shown: value.shown,
        raw: value.raw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_extension_above_is_the_next_exponent_past_the_upper_end() {
        let rung = extension_rung(LadderAxis::VelocityP, 1000, 3, -3, 3, Extension::Above, &[]);

        assert_eq!(
            rung,
            Ok(ExtensionRung {
                k: 4,
                shown: 1000.0 * 2f64.powf(4.0 / 3.0),
                raw: 2520
            })
        );
    }

    #[test]
    fn an_extension_below_of_a_zero_velocity_i_seed_starts_from_the_stand_in_seed() {
        let rung = extension_rung(LadderAxis::VelocityI, 0, 3, -3, 3, Extension::Below, &[]);

        assert_eq!(rung.map(|r| (r.k, r.raw)), Ok((-4, 159)));
    }

    #[test]
    fn an_extension_whose_gain_cannot_be_written_is_refused() {
        let rung = extension_rung(
            LadderAxis::VelocityP,
            20000,
            3,
            -3,
            2,
            Extension::Above,
            &[],
        );

        assert_eq!(rung, Err(ExtensionRefused::OutOfRange));
        assert_eq!(
            ExtensionRefused::OutOfRange.to_string(),
            "The next gain is outside what the stepper accepts, so the ladder can't be extended \
             that way."
        );
    }

    #[test]
    fn an_extension_that_repeats_a_measured_gain_is_refused() {
        let rung = extension_rung(
            LadderAxis::VelocityP,
            4,
            3,
            -1,
            1,
            Extension::Below,
            &[3, 4, 5],
        );

        assert_eq!(rung, Err(ExtensionRefused::RepeatsMeasured));
        assert_eq!(
            ExtensionRefused::RepeatsMeasured.to_string(),
            "The next gain would be the same as one already measured, so the ladder can't be \
             extended that way."
        );
    }
}
