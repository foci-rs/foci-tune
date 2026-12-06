//! Two-point stroke patterns proposed from the stepper's kinematics.

use serde::{Deserialize, Serialize};

use crate::bed::BedLimits;

/// Longest stroke proposed, as toolhead path length in mm.
const DEFAULT_STROKE_MM: f64 = 200.0;
/// Shortest stroke worth proposing. Below it the probe finds too few clean edges.
const MIN_STROKE_MM: f64 = 50.0;
/// Distance every pattern point keeps from the axis limits, in mm.
pub const MARGIN_MM: f64 = 10.0;
const MIN_LENGTH_MM: f64 = 1.0;

/// A stroke between two bed points; strokes run start to end and back.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct Pattern {
    /// Start point `(x, y)` in mm.
    pub start: (f64, f64),
    /// End point `(x, y)` in mm.
    pub end: (f64, f64),
}

/// Why a pattern could not be proposed or accepted.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PatternError {
    /// Only cartesian and corexy have a known isolating direction.
    #[error("kinematics `{0}` has no known isolating direction")]
    UnsupportedKinematics(String),
    /// Only `stepper_x` and `stepper_y` have a known isolating direction.
    #[error("stepper `{0}` has no known isolating direction")]
    UnsupportedStepper(String),
    /// The axis limits minus the margins leave no room for the shortest stroke.
    #[error(
        "the bed leaves less than {MIN_STROKE_MM} mm for a stroke inside the {MARGIN_MM} mm margins"
    )]
    BedTooSmall,
    /// A point lies outside the axis limits minus the margin.
    #[error("pattern lies outside the bed limits minus the {MARGIN_MM} mm margin")]
    OutsideLimits,
    /// Start and end are closer than 1 mm, so there is no stroke direction.
    #[error("pattern is shorter than {MIN_LENGTH_MM} mm")]
    ZeroLength,
}

/// Proposes a centred stroke of up to 200 mm along the stepper's isolating direction, shortened
/// to fit inside the axis limits minus the margins.
///
/// A corexy diagonal moves both axes by the same distance, so the usable travel of the smaller
/// axis sets its length. A cartesian stroke runs along the stepper's own axis only.
///
/// # Errors
/// Refuses other kinematics or steppers, and beds that leave less than 50 mm for a stroke.
pub fn propose_pattern(
    kinematics: &str,
    stepper: &str,
    limits: &BedLimits,
) -> Result<Pattern, PatternError> {
    let corexy = match kinematics {
        "corexy" => true,
        "cartesian" => false,
        other => return Err(PatternError::UnsupportedKinematics(other.to_owned())),
    };
    if stepper != "stepper_x" && stepper != "stepper_y" {
        return Err(PatternError::UnsupportedStepper(stepper.to_owned()));
    }
    let centre = |(lo, hi): (f64, f64)| (lo + hi) / 2.0;
    let usable = |(lo, hi): (f64, f64)| (hi - lo - 2.0 * MARGIN_MM).floor();
    let (cx, cy) = (centre(limits.x), centre(limits.y));
    let (tx, ty) = (usable(limits.x), usable(limits.y));
    let (delta, stroke_per_delta) = match (corexy, stepper) {
        (true, _) => (
            tx.min(ty)
                .min((DEFAULT_STROKE_MM / std::f64::consts::SQRT_2).floor()),
            std::f64::consts::SQRT_2,
        ),
        (false, "stepper_x") if ty >= 0.0 => (tx.min(DEFAULT_STROKE_MM), 1.0),
        (false, "stepper_y") if tx >= 0.0 => (ty.min(DEFAULT_STROKE_MM), 1.0),
        (false, _) => return Err(PatternError::BedTooSmall),
    };
    if delta * stroke_per_delta < MIN_STROKE_MM {
        return Err(PatternError::BedTooSmall);
    }
    let h = delta / 2.0;
    let pattern = match (stepper, corexy) {
        ("stepper_x", true) => Pattern {
            start: (cx - h, cy - h),
            end: (cx + h, cy + h),
        },
        ("stepper_y", true) => Pattern {
            start: (cx - h, cy + h),
            end: (cx + h, cy - h),
        },
        ("stepper_x", false) => Pattern {
            start: (cx - h, cy),
            end: (cx + h, cy),
        },
        _ => Pattern {
            start: (cx, cy - h),
            end: (cx, cy + h),
        },
    };
    validate_pattern(&pattern, limits)?;
    Ok(pattern)
}

/// Checks both points against the axis limits shrunk by the 10 mm margin.
///
/// # Errors
/// [`PatternError::OutsideLimits`] when any coordinate falls outside, or is not finite;
/// [`PatternError::ZeroLength`] when start and end are closer than 1 mm.
pub fn validate_pattern(p: &Pattern, limits: &BedLimits) -> Result<(), PatternError> {
    let inside = |v: f64, (lo, hi): (f64, f64)| v >= lo + MARGIN_MM && v <= hi - MARGIN_MM;
    let ok = [p.start, p.end]
        .iter()
        .all(|&(x, y)| inside(x, limits.x) && inside(y, limits.y));
    if !ok {
        return Err(PatternError::OutsideLimits);
    }
    if (p.end.0 - p.start.0).hypot(p.end.1 - p.start.1) < MIN_LENGTH_MM {
        return Err(PatternError::ZeroLength);
    }
    Ok(())
}

/// Clamps a point to the axis limits minus the margin.
pub fn clamp_point(point: (f64, f64), limits: &BedLimits) -> (f64, f64) {
    let clamp = |v: f64, (lo, hi): (f64, f64)| (lo + MARGIN_MM).max(v).min(hi - MARGIN_MM);
    (clamp(point.0, limits.x), clamp(point.1, limits.y))
}

/// Why the service would refuse the pattern, naming the broken limit; `None` when it is valid.
///
/// The verdict is [`validate_pattern`]'s; this only words it.
pub fn pattern_problem(p: &Pattern, limits: &BedLimits) -> Option<String> {
    match validate_pattern(p, limits) {
        Ok(()) => None,
        Err(PatternError::ZeroLength) => {
            Some(format!("the pattern is shorter than {MIN_LENGTH_MM} mm"))
        }
        Err(_) => {
            let checks = [
                ("start X", p.start.0, limits.x),
                ("start Y", p.start.1, limits.y),
                ("end X", p.end.0, limits.x),
                ("end Y", p.end.1, limits.y),
            ];
            checks.iter().find_map(|&(name, v, (lo, hi))| {
                let (min, max) = (lo + MARGIN_MM, hi - MARGIN_MM);
                (!(v >= min && v <= max)).then(|| {
                    format!(
                        "{name} {v} is outside {min}..{max} mm (bed limits minus the {MARGIN_MM} mm margin)"
                    )
                })
            })
        }
    }
}

/// Whether both points lie inside the axis limits minus the margin, however short the stroke.
pub fn pattern_inside(p: &Pattern, limits: &BedLimits) -> bool {
    !matches!(
        validate_pattern(p, limits),
        Err(PatternError::OutsideLimits)
    )
}

/// A stroke along X through the bed centre, up to 100 mm and shortened to stay inside the
/// margins.
pub fn fallback_pattern(limits: &BedLimits) -> Pattern {
    let cx = (limits.x.0 + limits.x.1) / 2.0;
    let cy = (limits.y.0 + limits.y.1) / 2.0;
    Pattern {
        start: clamp_point((cx - 50.0, cy), limits),
        end: clamp_point((cx + 50.0, cy), limits),
    }
}

/// How far from the isolating direction a path may stray, in mm: whole-number rounding.
const PATH_ROUNDING_TOLERANCE_MM: f64 = 1.0;

/// The stepper a pattern is checked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct IsolationStepper {
    /// Klipper stepper name, such as `stepper_x`.
    pub name: String,
    /// Printer kinematics, such as `corexy`.
    pub kinematics: String,
}

/// What [`pattern_isolation`] checks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct IsolationInput {
    /// The pattern as typed.
    pub pattern: Pattern,
    /// The stepper under test.
    pub stepper: IsolationStepper,
    /// Names of the other steppers on the board.
    pub others: Vec<String>,
    /// The bed limits the fix must stay inside, when known.
    #[cfg_attr(feature = "wasm", tsify(type = "BedLimits | null"))]
    pub limits: Option<BedLimits>,
}

/// Whether a pattern moves only the tested stepper, and the nearest pattern that does.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct Isolation {
    /// Whether the path isolates the stepper.
    pub ok: bool,
    /// What is wrong, in plain words; empty when the path is fine.
    pub message: String,
    /// The path turned about its middle onto the direction that moves only the tested motor.
    pub snapped: Pattern,
    /// Button text for applying `snapped`; empty when the path is fine.
    pub snap_label: String,
}

/// Rounds half up, as JavaScript's `Math.round` does.
fn round_half_up(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// Formats to one decimal, rounding exact ties up as JavaScript's `toFixed` does.
fn one_decimal(v: f64) -> String {
    let quarter_odd = (v * 4.0).fract() == 0.0 && (v * 2.0).fract() != 0.0;
    if quarter_odd {
        format!("{:.1}", (v * 10.0).ceil() / 10.0)
    } else {
        format!("{v:.1}")
    }
}

fn sign(v: f64) -> f64 {
    if v < 0.0 { -1.0 } else { 1.0 }
}

/// Whether a stroke pattern moves only the tested stepper, the way the engine's "other motor
/// moved" check needs: on a corexy the stepper's own diagonal, on a cartesian its own axis, to
/// within a millimetre. Other kinematics and steppers are not checked.
pub fn pattern_isolation(input: &IsolationInput) -> Isolation {
    let IsolationInput {
        pattern,
        stepper,
        others,
        limits,
    } = input;
    let unchecked = Isolation {
        ok: true,
        message: String::new(),
        snapped: *pattern,
        snap_label: String::new(),
    };
    let axis = match stepper.name.as_str() {
        "stepper_x" => 'x',
        "stepper_y" => 'y',
        _ => return unchecked,
    };
    let corexy = stepper.kinematics == "corexy";
    if !corexy && stepper.kinematics != "cartesian" {
        return unchecked;
    }
    let dx = pattern.end.0 - pattern.start.0;
    let dy = pattern.end.1 - pattern.start.1;
    let other = match (corexy, axis) {
        (true, 'x') => (dx - dy).abs(),
        (true, _) => (dx + dy).abs(),
        (false, 'x') => dy.abs(),
        (false, _) => dx.abs(),
    };
    if other <= PATH_ROUNDING_TOLERANCE_MM {
        return unchecked;
    }

    let length = dx.hypot(dy);
    let dir = match (corexy, axis) {
        (true, 'x') => (sign(dx + dy), sign(dx + dy)),
        (true, _) => (sign(dx - dy), -sign(dx - dy)),
        (false, 'x') => (sign(dx), 0.0),
        (false, _) => (0.0, sign(dy)),
    };
    let centre = (
        round_half_up((pattern.start.0 + pattern.end.0) / 2.0),
        round_half_up((pattern.start.1 + pattern.end.1) / 2.0),
    );
    let place = |half: f64| -> Option<Pattern> {
        let (mut cx, mut cy) = centre;
        if let Some(limits) = limits {
            let shift = |c: f64, step: f64, (lo, hi): (f64, f64)| -> Option<f64> {
                let (a, b) = (c - half * step, c + half * step);
                let min = lo + MARGIN_MM - a.min(b);
                let max = hi - MARGIN_MM - a.max(b);
                (min <= max).then(|| min.max(0.0).min(max))
            };
            cx += shift(cx, dir.0, limits.x)?;
            cy += shift(cy, dir.1, limits.y)?;
        }
        Some(Pattern {
            start: (cx - dir.0 * half, cy - dir.1 * half),
            end: (cx + dir.0 * half, cy + dir.1 * half),
        })
    };
    let reach = if corexy {
        std::f64::consts::SQRT_2
    } else {
        1.0
    };
    let mut half = round_half_up(length / (2.0 * reach)).max(1.0);
    let mut snapped = place(half);
    while snapped.is_none() && half > 1.0 {
        half -= 1.0;
        snapped = place(half);
    }
    let snapped = snapped.unwrap_or(*pattern);
    let who = match others.as_slice() {
        [only] => only.as_str(),
        _ => "The other motor",
    };
    let (prefix, place_name) = if corexy {
        (
            "on",
            format!("the diagonal that moves only {}", stepper.name),
        )
    } else {
        ("along", format!("the {} axis", axis.to_ascii_uppercase()))
    };
    Isolation {
        ok: false,
        message: format!(
            "This path is not {prefix} {place_name}. {who} would move {} mm, and the run would be rejected.",
            one_decimal(other)
        ),
        snapped,
        snap_label: "Fix the path".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIMITS: BedLimits = BedLimits {
        x: (0.0, 300.0),
        y: (0.0, 250.0),
    };

    fn pattern(sx: f64, sy: f64, ex: f64, ey: f64) -> Pattern {
        Pattern {
            start: (sx, sy),
            end: (ex, ey),
        }
    }

    #[test]
    fn a_valid_pattern_has_no_problem() {
        assert_eq!(
            pattern_problem(&pattern(100.0, 100.0, 200.0, 200.0), &LIMITS),
            None
        );
    }

    #[test]
    fn the_problem_names_the_limit_a_point_breaks() {
        let typed = pattern(1.0, 100.0, 200.0, 200.0);

        assert_eq!(
            pattern_problem(&typed, &LIMITS).as_deref(),
            Some("start X 1 is outside 10..290 mm (bed limits minus the 10 mm margin)")
        );
    }

    #[test]
    fn the_problem_names_the_first_broken_limit_in_start_then_end_order() {
        let both = pattern(100.0, 245.0, 295.0, 100.0);

        assert_eq!(
            pattern_problem(&both, &LIMITS).as_deref(),
            Some("start Y 245 is outside 10..240 mm (bed limits minus the 10 mm margin)")
        );
    }

    #[test]
    fn a_pattern_under_a_millimetre_is_too_short() {
        let short = pattern(100.0, 100.0, 100.5, 100.0);

        assert_eq!(
            pattern_problem(&short, &LIMITS).as_deref(),
            Some("the pattern is shorter than 1 mm")
        );
    }

    #[test]
    fn a_point_is_clamped_to_the_limits_minus_the_margin() {
        assert_eq!(clamp_point((-5.0, 400.0), &LIMITS), (10.0, 240.0));
        assert_eq!(clamp_point((50.0, 60.0), &LIMITS), (50.0, 60.0));
    }

    #[test]
    fn a_pattern_on_the_margin_is_inside() {
        assert!(pattern_inside(&pattern(10.0, 10.0, 290.0, 240.0), &LIMITS));
    }

    #[test]
    fn a_pattern_past_the_margin_is_not_inside() {
        assert!(!pattern_inside(&pattern(9.9, 10.0, 290.0, 240.0), &LIMITS));
        assert!(!pattern_inside(&pattern(10.0, 10.0, 290.0, 240.1), &LIMITS));
    }

    fn bed(max: f64) -> BedLimits {
        BedLimits {
            x: (0.0, max),
            y: (0.0, max),
        }
    }

    #[test]
    fn the_fallback_on_a_large_bed_is_100_mm_along_x_through_the_centre() {
        assert_eq!(
            fallback_pattern(&bed(300.0)),
            pattern(100.0, 150.0, 200.0, 150.0)
        );
    }

    #[test]
    fn the_fallback_on_a_small_bed_shortens_to_stay_inside_the_margin() {
        let small = bed(70.0);
        let fallback = fallback_pattern(&small);

        assert_eq!(fallback, pattern(10.0, 35.0, 60.0, 35.0));
        assert_eq!(validate_pattern(&fallback, &small), Ok(()));
    }

    const ISOLATION_LIMITS: BedLimits = BedLimits {
        x: (0.0, 301.0),
        y: (0.0, 308.0),
    };

    fn stepper(name: &str, kinematics: &str) -> IsolationStepper {
        IsolationStepper {
            name: name.to_owned(),
            kinematics: kinematics.to_owned(),
        }
    }

    fn check_with(
        pattern: Pattern,
        stepper: IsolationStepper,
        others: &[&str],
        limits: Option<BedLimits>,
    ) -> Isolation {
        pattern_isolation(&IsolationInput {
            pattern,
            stepper,
            others: others.iter().map(|s| (*s).to_owned()).collect(),
            limits,
        })
    }

    fn check(pattern: Pattern) -> Isolation {
        check_with(
            pattern,
            stepper("stepper_x", "corexy"),
            &["stepper_y"],
            Some(ISOLATION_LIMITS),
        )
    }

    fn check_y(pattern: Pattern) -> Isolation {
        check_with(
            pattern,
            stepper("stepper_y", "corexy"),
            &["stepper_x"],
            Some(ISOLATION_LIMITS),
        )
    }

    fn check_cartesian(pattern: Pattern, name: &str, others: &[&str]) -> Isolation {
        check_with(
            pattern,
            stepper(name, "cartesian"),
            others,
            Some(ISOLATION_LIMITS),
        )
    }

    fn delta(p: &Pattern) -> (f64, f64) {
        (p.end.0 - p.start.0, p.end.1 - p.start.1)
    }

    fn length(p: &Pattern) -> f64 {
        let (dx, dy) = delta(p);
        dx.hypot(dy)
    }

    fn middle(p: &Pattern) -> (f64, f64) {
        ((p.start.0 + p.end.0) / 2.0, (p.start.1 + p.end.1) / 2.0)
    }

    #[test]
    fn the_proposed_corexy_diagonals_isolate_their_stepper() {
        assert!(check(pattern(100.5, 104.0, 200.5, 204.0)).ok);
        assert!(check_y(pattern(100.5, 204.0, 200.5, 104.0)).ok);
    }

    #[test]
    fn a_path_off_the_diagonal_says_which_motor_would_move_and_by_how_much() {
        let result = check(pattern(22.7, 18.7, 262.2, 273.7));

        assert!(!result.ok);
        assert_eq!(
            result.message,
            "This path is not on the diagonal that moves only stepper_x. stepper_y would move \
             15.5 mm, and the run would be rejected."
        );
        assert_eq!(result.snap_label, "Fix the path");
    }

    #[test]
    fn only_a_millimetre_of_whole_number_rounding_is_tolerated() {
        assert!(check(pattern(100.0, 100.0, 200.0, 201.0)).ok);
        assert!(!check(pattern(100.0, 100.0, 200.0, 202.0)).ok);
        assert!(!check(pattern(100.0, 100.0, 200.0, 130.0)).ok);
    }

    #[test]
    fn a_path_nine_millimetres_off_the_diagonal_is_flagged_however_long_the_stroke() {
        let result = check(pattern(30.0, 21.0, 270.0, 270.0));

        assert!(!result.ok);
        assert!(result.message.contains("stepper_y would move 9.0 mm"));
    }

    #[test]
    fn with_no_other_stepper_on_the_board_the_message_says_the_other_motor() {
        let result = check_with(
            pattern(22.7, 18.7, 262.2, 273.7),
            stepper("stepper_x", "corexy"),
            &[],
            Some(ISOLATION_LIMITS),
        );

        assert!(
            result
                .message
                .contains("The other motor would move 15.5 mm")
        );
    }

    #[test]
    fn a_cartesian_stepper_must_run_along_its_own_axis() {
        assert!(
            check_cartesian(
                pattern(100.0, 150.0, 200.0, 150.0),
                "stepper_x",
                &["stepper_y"]
            )
            .ok
        );

        let bad = check_cartesian(
            pattern(100.0, 150.0, 200.0, 170.0),
            "stepper_x",
            &["stepper_y"],
        );

        assert!(!bad.ok);
        assert_eq!(
            bad.message,
            "This path is not along the X axis. stepper_y would move 20.0 mm, and the run would \
             be rejected."
        );
    }

    #[test]
    fn other_kinematics_and_steppers_are_not_checked() {
        let off = pattern(22.7, 18.7, 262.2, 273.7);

        let delta_printer = check_with(off, stepper("stepper_x", "delta"), &[], None);
        let extruder = check_with(off, stepper("extruder", "corexy"), &[], None);

        assert!(delta_printer.ok && extruder.ok);
        assert_eq!(delta_printer.snapped, off);
        assert_eq!(delta_printer.message, "");
    }

    #[test]
    fn the_fix_rotates_the_path_about_its_middle_keeps_its_length_and_lands_on_the_diagonal() {
        let off = pattern(22.7, 18.7, 262.2, 273.7);
        let fixed = check(off).snapped;

        assert!(check(fixed).ok);
        assert!((length(&fixed) - length(&off)).abs() < 2.0);
        assert!((middle(&fixed).0 - middle(&off).0).abs() < 1.0);
        assert!((middle(&fixed).1 - middle(&off).1).abs() < 1.0);
        assert_eq!(delta(&fixed).0, delta(&fixed).1);
        assert_eq!(pattern_problem(&fixed, &ISOLATION_LIMITS), None);
    }

    #[test]
    fn the_fix_is_exactly_45_degrees_on_a_corexy_and_exactly_on_the_axis_on_a_cartesian() {
        let ex = check(pattern(22.7, 18.7, 262.2, 273.7)).snapped;
        assert_eq!(delta(&ex).0.abs(), delta(&ex).1.abs());
        assert_eq!(delta(&ex).0, delta(&ex).1);

        let ey = check_y(pattern(100.0, 200.0, 200.0, 90.0)).snapped;
        assert_eq!(delta(&ey).0, -delta(&ey).1);

        let ax = check_cartesian(
            pattern(100.0, 150.0, 200.0, 170.0),
            "stepper_x",
            &["stepper_y"],
        )
        .snapped;
        assert_eq!(delta(&ax).1, 0.0);

        let ay = check_cartesian(
            pattern(100.0, 150.0, 120.0, 250.0),
            "stepper_y",
            &["stepper_x"],
        )
        .snapped;
        assert_eq!(delta(&ay).0, 0.0);
    }

    #[test]
    fn the_fix_gives_whole_millimetre_coordinates() {
        let fixed = check(pattern(22.7, 18.7, 262.2, 273.7)).snapped;

        for v in [fixed.start.0, fixed.start.1, fixed.end.0, fixed.end.1] {
            assert_eq!(v, v.trunc());
        }
    }

    #[test]
    fn the_fix_shifts_the_path_back_inside_the_margin_when_rotating_would_leave_it() {
        let off = pattern(200.0, 100.0, 280.0, 240.0);
        let fixed = check(off).snapped;

        assert!(check(fixed).ok);
        assert_eq!(pattern_problem(&fixed, &ISOLATION_LIMITS), None);
        assert!((length(&fixed) - length(&off)).abs() < 2.0);
    }

    #[test]
    fn the_fix_shortens_the_path_only_when_it_cannot_fit_at_its_length() {
        let off = pattern(10.0, 298.0, 291.0, 10.0);
        let fixed = check(off).snapped;

        assert!(check(fixed).ok);
        assert_eq!(pattern_problem(&fixed, &ISOLATION_LIMITS), None);
        assert!(length(&fixed) < length(&off));
    }

    #[test]
    fn the_fix_follows_the_direction_the_path_already_goes() {
        let back = check(pattern(250.0, 250.0, 50.0, 40.0)).snapped;
        assert!(back.end.0 < back.start.0);
        assert!(back.end.1 < back.start.1);

        let anti = check_y(pattern(100.0, 200.0, 200.0, 90.0)).snapped;
        assert!(anti.end.0 > anti.start.0);
        assert!(anti.end.1 < anti.start.1);
    }
}
