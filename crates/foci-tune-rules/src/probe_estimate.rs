//! Estimates of a probe run before it is sent: toggle spacing, cruise, edge count, and the
//! defaults the setup form derives from them.

use serde::{Deserialize, Serialize};

use crate::pattern::Pattern;
use crate::stimulus::{
    MAX_STROKES, MIN_PROBE_EDGES, MIN_TOGGLE_SPACING_S, path_to_stepper_ratio, segment_travel_mm,
    toggle_spacing_s, toggles_apart, velocity_raise_for,
};

/// Edge count from which the ensemble damping estimate is steady enough to compare runs.
pub const PROBE_STEADY_EDGES: usize = 40;
// The gain toggles run when Klipper parses them, not in step with the motion, so they lose
// their spacing below about 150 ms.
/// Time of each pass in which no clean edge lands: the reversal and the toggle lag.
const PROBE_DEAD_S: f64 = 0.26;
/// Toggle spacing at and below which no edge was recorded clean.
const PROBE_NO_YIELD_SPACING_S: f64 = 0.105;
/// Toggle spacing from which every toggle away from the reversals gave a clean edge.
const PROBE_FULL_YIELD_SPACING_S: f64 = 0.15;
const ESTIMATE_TOLERANCE: f64 = 1e-9;
/// Share of a stroke that must be cruise for a speed to be measured on it.
const MIN_CRUISE_SHARE: f64 = 0.5;
const NO_CRUISE_WARNING: &str = "No speed has enough cruise at this acceleration.";

/// The cruise a stroke leaves at a speed.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct Cruise {
    /// Distance travelled at the requested speed once the stroke has accelerated and before it
    /// brakes.
    pub cruise_mm: f64,
    /// `cruise_mm` as a share of the stroke.
    pub share: f64,
    /// Less than half of the stroke is cruise.
    pub short: bool,
}

/// The probe's predicted time between gain toggles.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct ToggleSpacing {
    /// Time between gain toggles, in seconds.
    pub spacing_s: f64,
    /// The stepper speed the probe runs at.
    pub speed_mm_s: f64,
    /// The fewest segments at which the gain changes are far enough apart to give clean step
    /// responses.
    pub clean_segments: f64,
    /// The service accepts the spacing.
    pub ok: bool,
}

/// A probe setup without its stroke count.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct ProbeToggleInput {
    /// The stroke pattern.
    pub pattern: Pattern,
    /// Printer kinematics, such as `corexy`.
    pub kinematics: String,
    /// Requested stepper speed. The run raises the velocity limit to reach it.
    pub speed_mm_s: f64,
    /// Segments between gain toggles.
    pub segments_between_toggles: f64,
}

/// A probe setup, as the edge estimate reads it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ProbeEdgeInput {
    /// Pattern, kinematics, speed and segments.
    #[serde(flatten)]
    pub toggles: ProbeToggleInput,
    /// Number of strokes.
    pub strokes: f64,
}

/// How the edge estimate compares with what the test needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "lowercase")]
pub enum ProbeEdgeTone {
    /// At least [`PROBE_STEADY_EDGES`].
    Ok,
    /// Enough to run, short of [`PROBE_STEADY_EDGES`].
    Caution,
    /// Below [`MIN_PROBE_EDGES`].
    Warning,
}

/// The edge estimate as a note for the operator.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct ProbeEdgeHint {
    /// How the estimate compares with what the test needs.
    pub tone: ProbeEdgeTone,
    /// The estimated edge count.
    pub edges: f64,
    /// The note, with a suggestion when short.
    pub text: String,
}

/// A probe setup without its speed, and the toolhead acceleration.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[serde(rename_all = "camelCase")]
pub struct ProbeSpeedContext {
    /// The stroke pattern.
    pub pattern: Pattern,
    /// Printer kinematics, such as `corexy`.
    pub kinematics: String,
    /// Segments between gain toggles.
    pub segments_between_toggles: f64,
    /// Number of strokes.
    pub strokes: f64,
    /// Toolhead acceleration Klipper reported, in mm/s^2; 0 while unknown.
    pub max_accel: f64,
}

/// The probe speed derived from the tracking speeds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
#[cfg_attr(feature = "wasm", tsify(missing_as_null))]
pub struct ProbeSpeedChoice {
    /// The chosen stepper speed in mm/s; 0 when there was none to choose from.
    pub speed: f64,
    /// Why the choice falls short, when it does.
    pub warning: Option<String>,
}

fn stroke_length_mm(p: &Pattern) -> f64 {
    (p.end.0 - p.start.0).hypot(p.end.1 - p.start.1)
}

/// Formats a number as JavaScript's `String(n)` does for the values these texts show.
fn js_number(v: f64) -> String {
    if v.is_nan() {
        "NaN".to_owned()
    } else if v.is_infinite() {
        if v > 0.0 { "Infinity" } else { "-Infinity" }.to_owned()
    } else if v == 0.0 {
        "0".to_owned()
    } else {
        format!("{v}")
    }
}

/// Formats to no decimals, rounding exact ties away from zero as JavaScript's `toFixed` does.
fn to_fixed_0(v: f64) -> String {
    if v.is_finite() {
        format!("{:.0}", v.round())
    } else {
        js_number(v)
    }
}

struct EdgeModel {
    per_stroke: f64,
    spacing: ToggleSpacing,
    ratio: f64,
    travel_mm: f64,
    yield_fraction: f64,
}

fn edge_model(input: &ProbeToggleInput) -> Option<EdgeModel> {
    let ratio = path_to_stepper_ratio(&input.kinematics)?;
    let spacing = probe_toggle_spacing(input)?;
    let travel_mm = segment_travel(&input.pattern, &input.kinematics)?;
    let pass_s = stroke_length_mm(&input.pattern) / ratio / spacing.speed_mm_s;
    let band = PROBE_FULL_YIELD_SPACING_S - PROBE_NO_YIELD_SPACING_S;
    let yield_fraction = ((spacing.spacing_s - PROBE_NO_YIELD_SPACING_S) / band).clamp(0.0, 1.0);
    let per_stroke = if spacing.ok {
        (pass_s - PROBE_DEAD_S).max(0.0) / spacing.spacing_s * yield_fraction
    } else {
        0.0
    };
    Some(EdgeModel {
        per_stroke,
        spacing,
        ratio,
        travel_mm,
        yield_fraction,
    })
}

fn floor_edges(v: f64) -> f64 {
    (v + ESTIMATE_TOLERANCE).floor().max(0.0)
}

fn edge_suggestion(m: &EdgeModel, input: &ProbeEdgeInput) -> String {
    let speed = m.spacing.speed_mm_s;
    if m.yield_fraction == 0.0 {
        let segments =
            (PROBE_FULL_YIELD_SPACING_S * speed / m.travel_mm - ESTIMATE_TOLERANCE).ceil();
        return format!(
            "Gain changes {} ms apart rarely give clean step responses. Raise Moves between gain \
             changes to {} or more.",
            to_fixed_0(m.spacing.spacing_s * 1000.0),
            js_number(segments)
        );
    }
    let pass_s = PROBE_STEADY_EDGES as f64 * m.spacing.spacing_s
        / (input.strokes * m.yield_fraction)
        + PROBE_DEAD_S;
    let length_mm = (pass_s * speed * m.ratio / 10.0).ceil() * 10.0;
    let length = js_number(length_mm);
    if m.per_stroke > 0.0 {
        let strokes = (PROBE_STEADY_EDGES as f64 / m.per_stroke - ESTIMATE_TOLERANCE).ceil();
        if strokes <= MAX_STROKES as f64 {
            return format!(
                "Use {} strokes (about {}), or lengthen the pattern to about {length} mm.",
                js_number(strokes),
                js_number(floor_edges(m.per_stroke * strokes))
            );
        }
    }
    format!("Lengthen the pattern to about {length} mm.")
}

/// Stepper travel of one stroke segment as the composer cuts it, in mm; `None` for other
/// kinematics.
fn segment_travel(p: &Pattern, kinematics: &str) -> Option<f64> {
    let ratio = path_to_stepper_ratio(kinematics)?;
    Some(segment_travel_mm(p, stroke_length_mm(p), ratio))
}

/// The cruise a stroke leaves at a stepper speed and the toolhead acceleration. It is the
/// stroke length minus the distance to accelerate and brake, never below zero. `None` for
/// other kinematics, a non-positive speed or acceleration, or an empty stroke.
pub fn cruise_at_speed(
    p: &Pattern,
    kinematics: &str,
    speed_mm_s: f64,
    max_accel: f64,
) -> Option<Cruise> {
    let ratio = path_to_stepper_ratio(kinematics)?;
    let length = stroke_length_mm(p);
    let defined = speed_mm_s > 0.0 && max_accel > 0.0 && length > 0.0;
    if !defined {
        return None;
    }
    let path_speed = speed_mm_s * ratio;
    let cruise_mm = (length - path_speed * path_speed / max_accel).max(0.0);
    let share = cruise_mm / length;
    Some(Cruise {
        cruise_mm,
        share,
        short: share < MIN_CRUISE_SHARE,
    })
}

/// Whether a run at these stepper speeds is sent above the toolhead's velocity limit, so the
/// engine raises it; false while the limit is not known.
pub fn needs_velocity_raise(speeds_mm_s: &[f64], kinematics: &str, max_velocity: f64) -> bool {
    let Some(ratio) = path_to_stepper_ratio(kinematics) else {
        return false;
    };
    let limit_known = max_velocity > 0.0;
    if !limit_known {
        return false;
    }
    let finite: Vec<f64> = speeds_mm_s
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    velocity_raise_for(&finite, ratio, max_velocity).is_some()
}

/// The probe's predicted time between gain toggles; `None` when the inputs leave it undefined.
pub fn probe_toggle_spacing(input: &ProbeToggleInput) -> Option<ToggleSpacing> {
    let travel = segment_travel(&input.pattern, &input.kinematics)?;
    let (speed, segments) = (input.speed_mm_s, input.segments_between_toggles);
    let defined = travel > 0.0 && speed > 0.0 && segments >= 1.0;
    if !defined {
        return None;
    }
    let clean = PROBE_FULL_YIELD_SPACING_S.max(MIN_TOGGLE_SPACING_S) * speed / travel;
    Some(ToggleSpacing {
        spacing_s: toggle_spacing_s(travel, segments, speed),
        speed_mm_s: speed,
        clean_segments: (clean - ESTIMATE_TOLERANCE).ceil().max(1.0),
        ok: toggles_apart(travel, segments, speed).is_ok(),
    })
}

/// Why the probe's edge detector would find no edges at this spacing; `None` when it is far
/// enough.
pub fn toggle_spacing_problem(s: &ToggleSpacing) -> Option<String> {
    if s.ok {
        return None;
    }
    Some(format!(
        "At {} mm/s gain changes are {} ms apart; the fit needs at least {} ms and about {} ms \
         gives clean step responses: use {} or more moves between gain changes",
        to_fixed_0(s.speed_mm_s),
        to_fixed_0(s.spacing_s * 1000.0),
        to_fixed_0(MIN_TOGGLE_SPACING_S * 1000.0),
        to_fixed_0(PROBE_FULL_YIELD_SPACING_S * 1000.0),
        js_number(s.clean_segments),
    ))
}

/// Conservative estimate of the probe edges a run will locate; `None` for other kinematics.
pub fn expected_probe_edges(input: &ProbeEdgeInput) -> Option<f64> {
    let m = edge_model(&input.toggles)?;
    Some(floor_edges(m.per_stroke * input.strokes.max(0.0)))
}

/// The fewest strokes whose expected edges reach [`PROBE_STEADY_EDGES`]; `None` when none up
/// to [`MAX_STROKES`] do.
pub fn suggested_probe_strokes(input: &ProbeToggleInput) -> Option<usize> {
    let m = edge_model(input)?;
    if !m.spacing.ok || m.per_stroke <= 0.0 {
        return None;
    }
    let strokes = (PROBE_STEADY_EDGES as f64 / m.per_stroke - ESTIMATE_TOLERANCE).ceil();
    (strokes <= MAX_STROKES as f64).then_some(strokes as usize)
}

/// The edge estimate as a note; `None` when there is no estimate to give.
pub fn probe_edge_hint(input: &ProbeEdgeInput) -> Option<ProbeEdgeHint> {
    let m = edge_model(&input.toggles)?;
    if !m.spacing.ok {
        return None;
    }
    let n = floor_edges(m.per_stroke * input.strokes.max(0.0));
    let count = js_number(n);
    if n >= PROBE_STEADY_EDGES as f64 {
        return Some(ProbeEdgeHint {
            tone: ProbeEdgeTone::Ok,
            edges: n,
            text: format!(
                "This setup should record about {count} step responses. The test needs at least \
                 {MIN_PROBE_EDGES}; {PROBE_STEADY_EDGES} or more gives a steadier damping result."
            ),
        });
    }
    let suggestion = edge_suggestion(&m, input);
    if n >= MIN_PROBE_EDGES as f64 {
        return Some(ProbeEdgeHint {
            tone: ProbeEdgeTone::Caution,
            edges: n,
            text: format!(
                "This setup should record about {count} step responses. That is enough to run, \
                 but {PROBE_STEADY_EDGES} or more gives a steadier damping result. {suggestion}"
            ),
        });
    }
    Some(ProbeEdgeHint {
        tone: ProbeEdgeTone::Warning,
        edges: n,
        text: format!(
            "This setup should record only about {count} step responses, and the test needs \
             {MIN_PROBE_EDGES}. Its result probably can't be compared with other runs. \
             {suggestion}"
        ),
    })
}

/// The fastest speed whose toggle spacing is valid and whose edge estimate reaches
/// [`MIN_PROBE_EDGES`], among the speeds that leave enough cruise. When every speed is short on
/// cruise it keeps the choice it would make without that check and adds a cruise warning.
pub fn default_probe_speed(speeds: &[f64], context: &ProbeSpeedContext) -> ProbeSpeedChoice {
    let mut fastest_first: Vec<f64> = speeds.iter().copied().filter(|v| v.is_finite()).collect();
    fastest_first.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    if fastest_first.is_empty() {
        return ProbeSpeedChoice {
            speed: 0.0,
            warning: Some("No tracking speed to derive the probe speed from".to_owned()),
        };
    }
    let toggles_at = |speed_mm_s: f64| ProbeToggleInput {
        pattern: context.pattern,
        kinematics: context.kinematics.clone(),
        speed_mm_s,
        segments_between_toggles: context.segments_between_toggles,
    };
    let spacing_ok = |speed: f64| probe_toggle_spacing(&toggles_at(speed)).is_some_and(|s| s.ok);
    let edges = |speed: f64| {
        expected_probe_edges(&ProbeEdgeInput {
            toggles: toggles_at(speed),
            strokes: context.strokes,
        })
        .unwrap_or(0.0)
    };
    let cruises = |speed: f64| {
        cruise_at_speed(
            &context.pattern,
            &context.kinematics,
            speed,
            context.max_accel,
        )
        .is_none_or(|c| !c.short)
    };
    let choose = |candidates: &[f64]| -> ProbeSpeedChoice {
        let valid: Vec<f64> = candidates
            .iter()
            .copied()
            .filter(|&s| spacing_ok(s))
            .collect();
        if let Some(&enough) = valid.iter().find(|&&s| edges(s) >= MIN_PROBE_EDGES as f64) {
            return ProbeSpeedChoice {
                speed: enough,
                warning: None,
            };
        }
        let Some(&fastest) = valid.first() else {
            return ProbeSpeedChoice {
                speed: candidates[0],
                warning: Some(
                    "No speed leaves enough time between gain changes for the probe fit. Raise \
                     Moves between gain changes."
                        .to_owned(),
                ),
            };
        };
        ProbeSpeedChoice {
            speed: fastest,
            warning: Some(format!(
                "No speed gives the probe enough step responses: about {} at {} mm/s, and it \
                 needs {MIN_PROBE_EDGES}. Add strokes or lengthen the pattern.",
                js_number(edges(fastest)),
                js_number(fastest),
            )),
        }
    };
    let cruising: Vec<f64> = fastest_first
        .iter()
        .copied()
        .filter(|&s| cruises(s))
        .collect();
    if !cruising.is_empty() {
        return choose(&cruising);
    }
    let fallback = choose(&fastest_first);
    let warning = match fallback.warning {
        Some(w) => format!("{NO_CRUISE_WARNING} {w}"),
        None => NO_CRUISE_WARNING.to_owned(),
    };
    ProbeSpeedChoice {
        speed: fallback.speed,
        warning: Some(warning),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stimulus::StimulusError;

    fn pattern(start: (f64, f64), end: (f64, f64)) -> Pattern {
        Pattern { start, end }
    }

    fn toggles(p: Pattern, kinematics: &str, speed: f64, segments: f64) -> ProbeToggleInput {
        ProbeToggleInput {
            pattern: p,
            kinematics: kinematics.to_owned(),
            speed_mm_s: speed,
            segments_between_toggles: segments,
        }
    }

    fn close(actual: f64, expected: f64, digits: i32) -> bool {
        (actual - expected).abs() < 10f64.powi(-digits) / 2.0
    }

    #[test]
    fn a_141_mm_per_axis_corexy_stroke_at_3000_mm_s2_leaves_this_cruise() {
        let p = pattern((10.0, 10.0), (151.0, 151.0));
        for (speed, mm, share, short) in [
            (100.0, 197.7, 0.99, false),
            (400.0, 172.7, 0.87, false),
            (800.0, 92.7, 0.47, true),
            (1200.0, 0.0, 0.0, true),
        ] {
            let c = cruise_at_speed(&p, "corexy", speed, 3000.0).expect("cruise");
            assert!(close(c.cruise_mm, mm, 1), "{speed}: {c:?}");
            assert!(close(c.share, share, 2), "{speed}: {c:?}");
            assert_eq!(c.short, short, "{speed}");
        }
    }

    #[test]
    fn no_cruise_without_acceleration_for_other_kinematics_or_without_a_speed() {
        let p = pattern((10.0, 10.0), (151.0, 151.0));
        assert_eq!(cruise_at_speed(&p, "corexy", 400.0, 0.0), None);
        assert_eq!(cruise_at_speed(&p, "delta", 400.0, 3000.0), None);
        assert_eq!(cruise_at_speed(&p, "corexy", 0.0, 3000.0), None);
    }

    #[test]
    fn a_velocity_raise_is_needed_when_the_highest_path_speed_is_above_the_limit() {
        assert!(needs_velocity_raise(&[100.0, 800.0], "corexy", 500.0));
        assert!(!needs_velocity_raise(&[100.0, 800.0], "corexy", 600.0));
        assert!(!needs_velocity_raise(&[500.0], "cartesian", 500.0));
        assert!(!needs_velocity_raise(&[100.0, 800.0], "corexy", 0.0));
    }

    const DIAGONAL: Pattern = Pattern {
        start: (100.5, 100.5),
        end: (200.5, 200.5),
    };
    const ALONG_X: Pattern = Pattern {
        start: (100.5, 150.5),
        end: (200.5, 150.5),
    };

    fn at(speed: f64, segments: f64) -> ToggleSpacing {
        probe_toggle_spacing(&toggles(DIAGONAL, "corexy", speed, segments)).expect("spacing")
    }

    #[test]
    fn a_corexy_diagonal_segment_is_10_mm_of_stepper_travel_a_cartesian_one_5_mm() {
        assert!(close(segment_travel(&DIAGONAL, "corexy").unwrap(), 10.0, 9));
        assert!(close(
            segment_travel(&ALONG_X, "cartesian").unwrap(),
            5.0,
            9
        ));
        assert_eq!(segment_travel(&DIAGONAL, "delta"), None);
    }

    #[test]
    fn corexy_toggles_with_3_segments_are_this_far_apart() {
        for (speed, ms, ok) in [
            (50.0, 600.0, true),
            (195.0, 153.8, true),
            (400.0, 75.0, false),
            (600.0, 50.0, false),
        ] {
            let s = at(speed, 3.0);
            assert!(close(s.spacing_s * 1000.0, ms, 1), "{speed}: {s:?}");
            assert_eq!(s.ok, ok, "{speed}");
        }
        let min_segments = |speed: f64| match toggles_apart(10.0, 3.0, speed) {
            Err(StimulusError::TogglesTooClose { min_segments, .. }) => min_segments,
            other => panic!("{other:?}"),
        };
        assert_eq!(min_segments(400.0), 4);
        assert_eq!(min_segments(600.0), 6);
    }

    #[test]
    fn cartesian_toggles_at_the_same_speed_come_twice_as_often() {
        let s = probe_toggle_spacing(&toggles(ALONG_X, "cartesian", 400.0, 3.0)).unwrap();
        assert!(close(s.spacing_s * 1000.0, 37.5, 6), "{s:?}");
    }

    #[test]
    fn the_advised_count_is_one_the_step_response_estimate_accepts() {
        let advised = at(400.0, 3.0).clean_segments;
        assert_eq!(advised, 6.0);
        let spacing = at(400.0, advised);
        assert!(spacing.ok);
        assert!(spacing.spacing_s >= 0.15 - 1e-9);
    }

    #[test]
    fn exactly_the_minimum_spacing_passes_just_below_it_does_not() {
        assert!(at(400.0, 4.0).ok);
        assert!(!at(401.0, 4.0).ok);
        assert!(matches!(
            toggles_apart(10.0, 4.0, 401.0),
            Err(StimulusError::TogglesTooClose {
                min_segments: 5,
                ..
            })
        ));
    }

    #[test]
    fn the_spacing_uses_the_requested_speed_because_the_run_raises_the_velocity_limit() {
        let s = probe_toggle_spacing(&toggles(ALONG_X, "cartesian", 700.0, 10.0)).unwrap();
        assert_eq!(s.speed_mm_s, 700.0);
        assert!(close(s.spacing_s, 50.0 / 700.0, 9));
        assert!(!s.ok);
    }

    #[test]
    fn a_fractional_segment_count_is_estimated_as_typed() {
        let s = at(195.0, 2.5);
        assert!(close(s.spacing_s, 25.0 / 195.0, 9), "{s:?}");
        assert!(s.ok);
    }

    #[test]
    fn the_spacing_problem_names_the_spacing_the_minimum_and_the_segments_to_use() {
        let problem = toggle_spacing_problem(&at(400.0, 3.0)).expect("problem");
        assert_eq!(
            problem,
            "At 400 mm/s gain changes are 75 ms apart; the fit needs at least 100 ms and about \
             150 ms gives clean step responses: use 6 or more moves between gain changes"
        );
        assert_eq!(toggle_spacing_problem(&at(195.0, 3.0)), None);
    }

    fn diag_from(reach: f64, from: f64) -> Pattern {
        pattern((from, from), (from + reach, from + reach))
    }

    fn diag(reach: f64) -> Pattern {
        diag_from(reach, 50.0)
    }

    const RECORDED: Pattern = Pattern {
        start: (100.5, 104.0),
        end: (200.5, 204.0),
    };

    fn edge_input(
        speed: f64,
        segments: f64,
        p: Pattern,
        strokes: f64,
        kinematics: &str,
    ) -> ProbeEdgeInput {
        ProbeEdgeInput {
            toggles: toggles(p, kinematics, speed, segments),
            strokes,
        }
    }

    fn edges(speed: f64, segments: f64, p: Pattern) -> f64 {
        edges_with(speed, segments, p, 8.0, "corexy").expect("estimate")
    }

    fn edges_with(
        speed: f64,
        segments: f64,
        p: Pattern,
        strokes: f64,
        kinematics: &str,
    ) -> Option<f64> {
        expected_probe_edges(&edge_input(speed, segments, p, strokes, kinematics))
    }

    #[test]
    fn the_edge_estimate_is_never_above_the_fewest_recorded_edges_and_at_most_7_below() {
        let cases: [(f64, f64, Pattern, &[f64]); 8] = [
            (195.0, 3.0, RECORDED, &[40.0, 41.0, 42.0, 41.0, 41.0]),
            (400.0, 6.0, RECORDED, &[19.0]),
            (400.0, 5.0, RECORDED, &[8.0]),
            (400.0, 5.0, diag(200.0), &[22.0]),
            (600.0, 6.0, diag(200.0), &[6.0]),
            (600.0, 10.0, diag(200.0), &[19.0]),
            (600.0, 10.0, diag_from(260.0, 20.0), &[29.0]),
            (
                500.0 * std::f64::consts::SQRT_2,
                10.0,
                diag_from(260.0, 20.0),
                &[23.0],
            ),
        ];
        for (speed, segments, p, seen) in cases {
            let fewest = seen.iter().copied().fold(f64::INFINITY, f64::min);
            let estimate = edges(speed, segments, p);
            assert!(estimate <= fewest, "{speed}/{segments}: {estimate}");
            assert!(estimate >= fewest - 7.0, "{speed}/{segments}: {estimate}");
        }
    }

    #[test]
    fn the_195_mm_s_reference_reproduces_within_3_of_every_recorded_run() {
        assert!(edges(195.0, 3.0, RECORDED) >= 39.0);
    }

    #[test]
    fn more_strokes_or_a_longer_pattern_never_lowers_the_estimate() {
        let by_strokes: Vec<f64> = [1.0, 4.0, 8.0, 16.0, 32.0, 50.0]
            .iter()
            .map(|&n| edges_with(400.0, 6.0, diag(100.0), n, "corexy").unwrap())
            .collect();
        let by_span: Vec<f64> = [50.0, 100.0, 150.0, 200.0, 250.0]
            .iter()
            .map(|&r| edges(400.0, 6.0, diag(r)))
            .collect();
        for series in [&by_strokes, &by_span] {
            assert!(series.windows(2).all(|w| w[1] >= w[0]), "{series:?}");
        }
        assert!(by_strokes[5] > by_strokes[0]);
        assert!(by_span[4] > by_span[0]);
    }

    #[test]
    fn toggles_closer_than_the_minimum_spacing_give_no_edges() {
        assert_eq!(edges(400.0, 3.0, RECORDED), 0.0);
    }

    #[test]
    fn a_pass_shorter_than_the_dead_time_gives_no_edges() {
        assert_eq!(edges(600.0, 10.0, diag(40.0)), 0.0);
    }

    #[test]
    fn six_hundred_mm_s_on_260_mm_reaches_the_pass_threshold_6_segments_do_not() {
        assert!(edges(600.0, 10.0, diag_from(260.0, 20.0)) >= 20.0);
        assert!(edges(600.0, 6.0, diag(200.0)) < 20.0);
    }

    #[test]
    fn cartesian_needs_twice_the_segments_for_the_corexy_diagonal_estimate() {
        let along_x = pattern((50.0, 150.0), (250.0, 150.0));
        assert_eq!(
            edges_with(195.0, 6.0, along_x, 8.0, "cartesian"),
            Some(edges(195.0, 3.0, diag(100.0)))
        );
        assert_eq!(edges_with(195.0, 3.0, along_x, 8.0, "cartesian"), Some(0.0));
    }

    #[test]
    fn unknown_kinematics_give_no_edge_estimate() {
        assert_eq!(edges_with(195.0, 3.0, RECORDED, 8.0, "delta"), None);
    }

    fn hint(speed: f64, segments: f64, reach: f64, strokes: f64) -> Option<ProbeEdgeHint> {
        probe_edge_hint(&edge_input(speed, segments, diag(reach), strokes, "corexy"))
    }

    #[test]
    fn forty_or_more_edges_is_a_neutral_note() {
        let h = hint(195.0, 3.0, 100.0, 10.0).unwrap();
        assert_eq!(h.tone, ProbeEdgeTone::Ok);
        assert_eq!(h.edges, 49.0);
        assert_eq!(
            h.text,
            "This setup should record about 49 step responses. The test needs at least 20; 40 \
             or more gives a steadier damping result."
        );
    }

    #[test]
    fn the_default_probe_parameters_on_a_100_mm_diagonal_need_no_caution() {
        assert_eq!(
            hint(195.0, 3.0, 100.0, 9.0).unwrap().tone,
            ProbeEdgeTone::Ok
        );
    }

    #[test]
    fn the_suggested_strokes_are_the_fewest_that_clear_the_steady_estimate_bar() {
        for (speed, segments, reach) in [
            (195.0, 3.0, 100.0),
            (195.0, 3.0, 150.0),
            (400.0, 6.0, 150.0),
            (195.0, 3.0, 70.0),
        ] {
            let input = toggles(diag(reach), "corexy", speed, segments);
            let strokes = suggested_probe_strokes(&input).unwrap() as f64;
            let with = |strokes| {
                probe_edge_hint(&ProbeEdgeInput {
                    toggles: input.clone(),
                    strokes,
                })
            };
            assert_eq!(with(strokes).unwrap().tone, ProbeEdgeTone::Ok);
            assert_ne!(with(strokes - 1.0).map(|h| h.tone), Some(ProbeEdgeTone::Ok));
        }
    }

    #[test]
    fn no_strokes_are_suggested_when_the_toggles_are_too_close_or_the_pattern_is_too_short() {
        assert_eq!(
            suggested_probe_strokes(&toggles(diag(100.0), "corexy", 195.0, 1.0)),
            None
        );
        assert_eq!(
            suggested_probe_strokes(&toggles(diag(5.0), "corexy", 195.0, 3.0)),
            None
        );
    }

    #[test]
    fn between_20_and_39_edges_is_a_caution_naming_the_strokes_that_reach_40() {
        let h = hint(400.0, 6.0, 150.0, 8.0).unwrap();
        assert_eq!(h.tone, ProbeEdgeTone::Caution);
        assert!(h.text.contains("about 26 step responses"), "{}", h.text);
        assert!(h.text.contains("enough to run"), "{}", h.text);
        assert!(h.text.contains("Use 13 strokes"), "{}", h.text);
    }

    #[test]
    fn below_20_edges_is_a_warning_with_the_strokes_and_the_pattern_length_that_reach_40() {
        let h = hint(400.0, 6.0, 100.0, 8.0).unwrap();
        assert_eq!(h.tone, ProbeEdgeTone::Warning);
        assert_eq!(
            h.text,
            "This setup should record only about 12 step responses, and the test needs 20. Its \
             result probably can't be compared with other runs. Use 25 strokes (about 40), or \
             lengthen the pattern to about 290 mm."
        );
    }

    #[test]
    fn when_50_strokes_cannot_reach_40_only_the_pattern_length_is_offered() {
        let h = hint(600.0, 10.0, 60.0, 8.0).unwrap();
        assert_eq!(h.tone, ProbeEdgeTone::Warning);
        assert!(!h.text.contains("strokes (about"), "{}", h.text);
        assert!(h.text.contains("Lengthen the pattern"), "{}", h.text);
    }

    #[test]
    fn toggles_in_the_low_yield_spacing_band_ask_for_more_segments() {
        let h = hint(600.0, 6.0, 200.0, 8.0).unwrap();
        assert!(h.text.contains("about 0 step responses"), "{}", h.text);
        assert!(
            h.text
                .contains("Raise Moves between gain changes to 9 or more"),
            "{}",
            h.text
        );
    }

    #[test]
    fn no_hint_when_the_spacing_rule_already_blocks_the_run() {
        assert_eq!(hint(400.0, 3.0, 100.0, 8.0), None);
    }

    #[test]
    fn zero_strokes_suggest_an_unbounded_pattern_length_as_the_web_ui_wrote_it() {
        let h = hint(195.0, 3.0, 100.0, 0.0).unwrap();
        assert!(
            h.text
                .ends_with("lengthen the pattern to about Infinity mm."),
            "{}",
            h.text
        );
    }

    const MIN_EDGES: f64 = MIN_PROBE_EDGES as f64;

    fn context() -> ProbeSpeedContext {
        ProbeSpeedContext {
            pattern: RECORDED,
            kinematics: "corexy".to_owned(),
            segments_between_toggles: 6.0,
            strokes: 20.0,
            max_accel: 0.0,
        }
    }

    fn context_edges(ctx: &ProbeSpeedContext, speed: f64) -> f64 {
        edges_with(
            speed,
            ctx.segments_between_toggles,
            ctx.pattern,
            ctx.strokes,
            &ctx.kinematics,
        )
        .unwrap()
    }

    fn choice(speed: f64, warning: Option<&str>) -> ProbeSpeedChoice {
        ProbeSpeedChoice {
            speed,
            warning: warning.map(str::to_owned),
        }
    }

    #[test]
    fn the_default_probe_speed_is_the_fastest_that_reaches_the_edge_minimum() {
        let ctx = context();
        assert!(context_edges(&ctx, 400.0) >= MIN_EDGES);
        assert_eq!(
            default_probe_speed(&[195.0, 400.0, 100.0], &ctx),
            choice(400.0, None)
        );
    }

    #[test]
    fn the_default_probe_speed_skips_a_faster_speed_short_of_the_minimum() {
        let ctx = ProbeSpeedContext {
            strokes: 12.0,
            ..context()
        };
        assert!(context_edges(&ctx, 400.0) < MIN_EDGES);
        assert!(context_edges(&ctx, 195.0) >= MIN_EDGES);
        assert_eq!(
            default_probe_speed(&[400.0, 195.0], &ctx),
            choice(195.0, None)
        );
    }

    #[test]
    fn the_default_probe_speed_falls_back_to_the_fastest_valid_speed_with_a_warning() {
        let ctx = ProbeSpeedContext {
            strokes: 8.0,
            ..context()
        };
        let result = default_probe_speed(&[400.0], &ctx);
        assert_eq!(result.speed, 400.0);
        assert_eq!(
            result.warning.as_deref(),
            Some(
                "No speed gives the probe enough step responses: about 12 at 400 mm/s, and it \
                 needs 20. Add strokes or lengthen the pattern."
            )
        );
    }

    #[test]
    fn the_default_probe_speed_ignores_speeds_whose_toggles_are_too_close() {
        let ctx = ProbeSpeedContext {
            segments_between_toggles: 3.0,
            strokes: 40.0,
            ..context()
        };
        assert_eq!(default_probe_speed(&[600.0, 195.0], &ctx).speed, 195.0);
    }

    #[test]
    fn the_default_probe_speed_warns_and_keeps_the_fastest_when_no_spacing_is_valid() {
        let ctx = ProbeSpeedContext {
            segments_between_toggles: 1.0,
            ..context()
        };
        assert_eq!(
            default_probe_speed(&[300.0, 600.0], &ctx),
            choice(
                600.0,
                Some(
                    "No speed leaves enough time between gain changes for the probe fit. Raise \
                     Moves between gain changes."
                )
            )
        );
    }

    #[test]
    fn the_default_probe_speed_judges_a_speed_above_max_velocity_at_the_requested_speed() {
        let ctx = ProbeSpeedContext {
            strokes: 40.0,
            ..context()
        };
        assert!(context_edges(&ctx, 600.0) < MIN_EDGES);
        assert!(context_edges(&ctx, 300.0 * std::f64::consts::SQRT_2) >= MIN_EDGES);
        assert_eq!(default_probe_speed(&[600.0, 195.0], &ctx).speed, 195.0);
    }

    fn slow_accel() -> ProbeSpeedContext {
        ProbeSpeedContext {
            pattern: pattern((10.0, 10.0), (151.0, 151.0)),
            segments_between_toggles: 12.0,
            strokes: 40.0,
            max_accel: 1000.0,
            ..context()
        }
    }

    #[test]
    fn the_default_probe_speed_skips_a_speed_that_cannot_cruise() {
        let ctx = slow_accel();
        let unknown_accel = ProbeSpeedContext {
            max_accel: 0.0,
            ..slow_accel()
        };
        assert!(context_edges(&ctx, 600.0) >= MIN_EDGES);
        assert_eq!(
            default_probe_speed(&[300.0, 600.0], &unknown_accel).speed,
            600.0
        );
        assert_eq!(
            default_probe_speed(&[300.0, 600.0], &ctx),
            choice(300.0, None)
        );
    }

    #[test]
    fn the_default_probe_speed_warns_about_cruise_when_every_speed_is_short() {
        let ctx = slow_accel();
        let unknown_accel = ProbeSpeedContext {
            max_accel: 0.0,
            ..slow_accel()
        };
        assert!(context_edges(&ctx, 800.0) >= MIN_EDGES);
        assert_eq!(
            default_probe_speed(&[600.0, 800.0], &unknown_accel),
            choice(800.0, None)
        );
        assert_eq!(
            default_probe_speed(&[600.0, 800.0], &ctx),
            choice(800.0, Some(NO_CRUISE_WARNING))
        );
    }

    #[test]
    fn the_default_probe_speed_warns_when_there_is_no_speed_to_choose_from() {
        assert_eq!(
            default_probe_speed(&[], &context()),
            choice(
                0.0,
                Some("No tracking speed to derive the probe speed from")
            )
        );
    }
}
