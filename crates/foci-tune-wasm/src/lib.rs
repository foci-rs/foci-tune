//! The foci-tune rules as WebAssembly functions for the web UI.

use foci_tune_rules::bed::{self, AxisTravel, BedLimits};
use foci_tune_rules::gains::{
    self, LadderEntry, LadderFieldErrors, LadderFieldInput, LadderMedian, OuterGains,
};
use foci_tune_rules::ladder::LadderAxis;
use foci_tune_rules::ladder_preview::{self, LadderPreview};
use foci_tune_rules::pattern::{self, Isolation, IsolationInput, Pattern};
use foci_tune_rules::probe_estimate::{
    self, ProbeEdgeInput, ProbeSpeedChoice, ProbeSpeedContext, ProbeToggleInput, ToggleSpacing,
};
use foci_tune_rules::progress::{self, RUN_STEP_COUNT};
use foci_tune_rules::rungs::{
    self, DEFAULT_OCTAVE_DIVISIONS, Extension, ExtensionRung, SEED_VELOCITY_I_RAW,
};
use foci_tune_rules::stimulus::{MAX_SPEEDS, MIN_PROBE_EDGES};
use foci_tune_rules::units::{self, LiveConverted, LiveCursor, LiveRegime, LiveSamples};
use serde::{Deserialize, Serialize};
use tsify::{Ts, Tsify};
use wasm_bindgen::prelude::wasm_bindgen;
use wasm_bindgen::{JsError, JsValue};

/// A ladder preview, or the sentence explaining why the seed cannot start one.
#[derive(Serialize, Tsify)]
#[serde(untagged)]
pub enum LadderPreviewOutcome {
    /// The ladder the service would build.
    Preview(LadderPreview),
    /// The seed is refused.
    Problem {
        /// Why, as a sentence.
        problem: String,
    },
}

/// The gains a ladder will try from `seed`, with the steps left out; see
/// [`ladder_preview::preview_ladder`]. `divisions` defaults to a third of an octave.
///
/// # Errors
///
/// Throws when `axis` is not a ladder axis.
#[wasm_bindgen(js_name = previewLadder)]
pub fn preview_ladder(
    axis: Ts<LadderAxis>,
    seed: f64,
    lower: i32,
    upper: i32,
    divisions: Option<u32>,
) -> Result<Ts<LadderPreviewOutcome>, JsError> {
    let divisions = divisions.unwrap_or(DEFAULT_OCTAVE_DIVISIONS);
    let outcome =
        match ladder_preview::preview_ladder(axis.to_rust()?, seed, lower, upper, divisions) {
            Ok(preview) => LadderPreviewOutcome::Preview(preview),
            Err(problem) => LadderPreviewOutcome::Problem { problem },
        };
    Ok(Ts::from_rust(&outcome)?)
}

/// The rung an extension adds, or the sentence explaining why the ladder cannot be extended.
#[derive(Serialize, Tsify)]
#[serde(untagged)]
pub enum ExtensionRungOutcome {
    /// The rung the service would add.
    Rung(ExtensionRung),
    /// The extension is refused.
    Problem {
        /// Why, as a sentence.
        problem: String,
    },
}

/// The rung one exponent beyond the ladder's end in direction `ext`; see
/// [`rungs::extension_rung`]. `measured_raws` are the raw values of the ladder's rungs.
///
/// # Errors
///
/// Throws when `axis` is not a ladder axis, `ext` not a direction or `measured_raws` not a list
/// of numbers.
#[wasm_bindgen(js_name = extensionRung)]
pub fn extension_rung(
    axis: Ts<LadderAxis>,
    seed_raw: i32,
    divisions: u32,
    lower_k: i32,
    upper_k: i32,
    ext: Ts<Extension>,
    measured_raws: Ts<RawList>,
) -> Result<Ts<ExtensionRungOutcome>, JsError> {
    let outcome = match rungs::extension_rung(
        axis.to_rust()?,
        seed_raw,
        divisions,
        lower_k,
        upper_k,
        ext.to_rust()?,
        &measured_raws.to_rust()?.0,
    ) {
        Ok(rung) => ExtensionRungOutcome::Rung(rung),
        Err(refused) => ExtensionRungOutcome::Problem {
            problem: refused.to_string(),
        },
    };
    Ok(Ts::from_rust(&outcome)?)
}

/// A list of raw gains.
#[derive(Serialize, Deserialize, Tsify)]
#[serde(transparent)]
pub struct RawList(Vec<i32>);

/// A list of numbers.
#[derive(Serialize, Deserialize, Tsify)]
#[serde(transparent)]
pub struct NumberList(Vec<f64>);

/// The raw velocity I seed that stands in for a zero one.
#[wasm_bindgen(js_name = seedVelocityIRaw)]
pub fn seed_velocity_i_raw() -> f64 {
    SEED_VELOCITY_I_RAW
}

/// What is wrong with the ladder fields; see [`gains::ladder_field_errors`].
///
/// # Errors
///
/// Throws when `input` is not a ladder input.
#[wasm_bindgen(js_name = ladderFieldErrors)]
pub fn ladder_field_errors(
    input: Ts<LadderFieldInput>,
    probe: bool,
) -> Result<Ts<LadderFieldErrors>, JsError> {
    Ok(Ts::from_rust(&gains::ladder_field_errors(
        &input.to_rust()?,
        probe,
    ))?)
}

/// Why the service would refuse a ladder of this size, else null; see
/// [`gains::ladder_size_problem`].
#[wasm_bindgen(js_name = ladderSizeProblem, unchecked_return_type = "string | null")]
pub fn ladder_size_problem(values: usize, repeats: f64) -> JsValue {
    text_or_null(gains::ladder_size_problem(values, repeats))
}

/// Why the run request refuses its gain `name` at `raw`, else null; see
/// [`gains::run_gain_problem`].
#[wasm_bindgen(js_name = runGainProblem, unchecked_return_type = "string | null")]
pub fn run_gain_problem(name: &str, raw: f64) -> JsValue {
    text_or_null(gains::run_gain_problem(name, raw))
}

/// The sentence refusing the first value outside the raw gain range, else null; see
/// [`gains::raw_gain_problem`].
///
/// # Errors
///
/// Throws when `values` is not a list of numbers.
#[wasm_bindgen(js_name = ladderRawProblem, unchecked_return_type = "string | null")]
pub fn ladder_raw_problem(values: Ts<NumberList>) -> Result<JsValue, JsError> {
    Ok(text_or_null(gains::raw_gain_problem(&values.to_rust()?.0)))
}

/// The gains a ladder on `axis` ("velocity_p", "velocity_i" or "position_p") starts with; see
/// [`gains::default_ladder_values`].
///
/// # Errors
///
/// Throws when `axis` is not a ladder axis or `gains` is not the three outer gains.
#[wasm_bindgen(js_name = defaultLadderValues)]
pub fn default_ladder_values(axis: &str, gains: Ts<OuterGains>) -> Result<Ts<NumberList>, JsError> {
    let axis = LadderAxis::from_request_name(axis)
        .ok_or_else(|| JsError::new(&format!("unknown ladder axis {axis}")))?;
    let values = NumberList(gains::default_ladder_values(axis, &gains.to_rust()?));
    Ok(Ts::from_rust(&values)?)
}

/// The median metric per ladder value; see [`gains::ladder_medians`].
///
/// # Errors
///
/// Throws when `entries` are not ladder entries.
#[wasm_bindgen(js_name = ladderMedians)]
pub fn ladder_medians(
    entries: Ts<LadderEntries>,
    repeats: usize,
) -> Result<Ts<LadderMedians>, JsError> {
    let medians = gains::ladder_medians(&entries.to_rust()?.0, repeats);
    Ok(Ts::from_rust(&LadderMedians(medians))?)
}

/// Ladder runs as the ladder plot sees them.
#[derive(Deserialize, Tsify)]
#[serde(transparent)]
pub struct LadderEntries(Vec<LadderEntry>);

/// The median per ladder value.
#[derive(Serialize, Tsify)]
#[serde(transparent)]
#[tsify(missing_as_null)]
pub struct LadderMedians(Vec<LadderMedian>);

/// Runs one gain makes over `repeats`; see [`gains::gain_runs`].
#[wasm_bindgen(js_name = gainRuns)]
pub fn gain_runs(repeats: usize, speed_count: usize) -> usize {
    gains::gain_runs(repeats, speed_count)
}

/// How many runs a ladder step makes, as the service counts them; see [`gains::step_runs`].
///
/// # Errors
///
/// Throws when `axis` is not a ladder axis or `rung_raws` is not a list of numbers.
#[wasm_bindgen(js_name = stepRuns)]
pub fn step_runs(
    axis: Ts<LadderAxis>,
    seed_raw: i32,
    rung_raws: Ts<RawList>,
    repeats: usize,
    speed_count: usize,
) -> Result<usize, JsError> {
    Ok(gains::step_runs(
        axis.to_rust()?,
        seed_raw,
        &rung_raws.to_rust()?.0,
        repeats,
        speed_count,
    ))
}

/// How much `step` steps change the gain, in percent; see [`gains::step_percent`].
#[wasm_bindgen(js_name = stepPercent)]
pub fn step_percent(step: i32, divisions: u32) -> i32 {
    gains::step_percent(step, divisions)
}

/// Why a typed gain cannot be used, else null; see [`gains::manual_problem`].
#[wasm_bindgen(js_name = manualProblem, unchecked_return_type = "string | null")]
pub fn manual_problem(value: f64) -> JsValue {
    text_or_null(gains::manual_problem(value))
}

/// A raw P gain as the controller displays it.
#[wasm_bindgen(js_name = pGain)]
pub fn p_gain(raw: f64) -> String {
    gains::p_gain(raw)
}

/// Distance every pattern point keeps from the axis limits, in mm.
#[wasm_bindgen(js_name = patternMarginMm)]
pub fn pattern_margin_mm() -> f64 {
    pattern::MARGIN_MM
}

/// A point `[x, y]` in mm.
#[derive(Serialize, Deserialize, Tsify)]
#[serde(transparent)]
pub struct Point((f64, f64));

/// Steppers' travel, as the bed is derived from it.
#[derive(Deserialize, Tsify)]
#[serde(transparent)]
pub struct AxisTravels(Vec<AxisTravel>);

/// Widest X and Y limits over the steppers, or null when an axis has none; see
/// [`bed::bed_limits`].
///
/// # Errors
///
/// Throws when `steppers` are not stepper travels.
#[wasm_bindgen(js_name = bedLimits, unchecked_return_type = "BedLimits | null")]
pub fn bed_limits(steppers: Ts<AxisTravels>) -> Result<JsValue, JsError> {
    match bed::bed_limits(steppers.to_rust()?.0) {
        Some(limits) => Ok(Ts::from_rust(&limits)?.into()),
        None => Ok(JsValue::NULL),
    }
}

/// A point clamped to the limits minus the margin; see [`pattern::clamp_point`].
///
/// # Errors
///
/// Throws when `point` is not a point or `limits` are not bed limits.
#[wasm_bindgen(js_name = clampPoint)]
pub fn clamp_point(point: Ts<Point>, limits: Ts<BedLimits>) -> Result<Ts<Point>, JsError> {
    let clamped = pattern::clamp_point(point.to_rust()?.0, &limits.to_rust()?);
    Ok(Ts::from_rust(&Point(clamped))?)
}

/// Why the service would refuse the pattern, else null; see [`pattern::pattern_problem`].
///
/// # Errors
///
/// Throws when `p` is not a pattern or `limits` are not bed limits.
#[wasm_bindgen(js_name = patternProblem, unchecked_return_type = "string | null")]
pub fn pattern_problem(p: Ts<Pattern>, limits: Ts<BedLimits>) -> Result<JsValue, JsError> {
    Ok(text_or_null(pattern::pattern_problem(
        &p.to_rust()?,
        &limits.to_rust()?,
    )))
}

/// A stroke along X through the bed centre, shortened to fit; see [`pattern::fallback_pattern`].
///
/// # Errors
///
/// Throws when `limits` are not bed limits.
#[wasm_bindgen(js_name = fallbackPattern)]
pub fn fallback_pattern(limits: Ts<BedLimits>) -> Result<Ts<Pattern>, JsError> {
    Ok(Ts::from_rust(&pattern::fallback_pattern(
        &limits.to_rust()?,
    ))?)
}

/// Whether a pattern moves only the tested stepper, and the fix if not; see
/// [`pattern::pattern_isolation`].
///
/// # Errors
///
/// Throws when `input` is not an isolation input.
#[wasm_bindgen(js_name = patternIsolation)]
pub fn pattern_isolation(input: Ts<IsolationInput>) -> Result<Ts<Isolation>, JsError> {
    Ok(Ts::from_rust(&pattern::pattern_isolation(
        &input.to_rust()?,
    ))?)
}

/// Most speeds a tracking run may ask for.
#[wasm_bindgen(js_name = maxTrackingSpeeds)]
pub fn max_tracking_speeds() -> usize {
    MAX_SPEEDS
}

/// Probe runs need at least this many located edges.
#[wasm_bindgen(js_name = probeMinEdges)]
pub fn probe_min_edges() -> usize {
    MIN_PROBE_EDGES
}

/// The cruise a stroke leaves at a stepper speed and the toolhead acceleration, or null; see
/// [`probe_estimate::cruise_at_speed`].
///
/// # Errors
///
/// Throws when `p` is not a pattern.
#[wasm_bindgen(js_name = cruiseAtSpeed, unchecked_return_type = "Cruise | null")]
pub fn cruise_at_speed(
    p: Ts<Pattern>,
    kinematics: &str,
    speed_mm_s: f64,
    max_accel: f64,
) -> Result<JsValue, JsError> {
    let cruise = probe_estimate::cruise_at_speed(&p.to_rust()?, kinematics, speed_mm_s, max_accel);
    or_null(cruise.as_ref())
}

/// Whether a run at these stepper speeds is sent above the toolhead's velocity limit; see
/// [`probe_estimate::needs_velocity_raise`].
///
/// # Errors
///
/// Throws when `speeds_mm_s` is not a list of numbers.
#[wasm_bindgen(js_name = needsVelocityRaise)]
pub fn needs_velocity_raise(
    speeds_mm_s: Ts<NumberList>,
    kinematics: &str,
    max_velocity: f64,
) -> Result<bool, JsError> {
    Ok(probe_estimate::needs_velocity_raise(
        &speeds_mm_s.to_rust()?.0,
        kinematics,
        max_velocity,
    ))
}

/// The probe's predicted time between gain toggles, or null; see
/// [`probe_estimate::probe_toggle_spacing`].
///
/// # Errors
///
/// Throws when `p` is not a pattern.
#[wasm_bindgen(js_name = probeToggleSpacing, unchecked_return_type = "ToggleSpacing | null")]
pub fn probe_toggle_spacing(
    p: Ts<Pattern>,
    kinematics: &str,
    speed_mm_s: f64,
    segments: f64,
) -> Result<JsValue, JsError> {
    let spacing = probe_estimate::probe_toggle_spacing(&ProbeToggleInput {
        pattern: p.to_rust()?,
        kinematics: kinematics.to_owned(),
        speed_mm_s,
        segments_between_toggles: segments,
    });
    or_null(spacing.as_ref())
}

/// Why the probe's edge detector would find no edges at this spacing, else null; see
/// [`probe_estimate::toggle_spacing_problem`].
///
/// # Errors
///
/// Throws when `s` is not a toggle spacing.
#[wasm_bindgen(js_name = toggleSpacingProblem, unchecked_return_type = "string | null")]
pub fn toggle_spacing_problem(s: Ts<ToggleSpacing>) -> Result<JsValue, JsError> {
    Ok(text_or_null(probe_estimate::toggle_spacing_problem(
        &s.to_rust()?,
    )))
}

/// The fewest strokes whose expected edges reach the steady-estimate bar, or null; see
/// [`probe_estimate::suggested_probe_strokes`].
///
/// # Errors
///
/// Throws when `input` is not a probe setup.
#[wasm_bindgen(js_name = suggestedProbeStrokes, unchecked_return_type = "number | null")]
pub fn suggested_probe_strokes(input: Ts<ProbeToggleInput>) -> Result<JsValue, JsError> {
    Ok(probe_estimate::suggested_probe_strokes(&input.to_rust()?)
        .map_or(JsValue::NULL, |n| JsValue::from_f64(n as f64)))
}

/// The probe edge estimate as a note, or null; see [`probe_estimate::probe_edge_hint`].
///
/// # Errors
///
/// Throws when `input` is not a probe setup.
#[wasm_bindgen(js_name = probeEdgeHint, unchecked_return_type = "ProbeEdgeHint | null")]
pub fn probe_edge_hint(input: Ts<ProbeEdgeInput>) -> Result<JsValue, JsError> {
    or_null(probe_estimate::probe_edge_hint(&input.to_rust()?).as_ref())
}

/// The probe speed derived from the tracking speeds; see
/// [`probe_estimate::default_probe_speed`].
///
/// # Errors
///
/// Throws when `speeds` is not a list of numbers or `context` is not a probe setup.
#[wasm_bindgen(js_name = defaultProbeSpeed)]
pub fn default_probe_speed(
    speeds: Ts<NumberList>,
    context: Ts<ProbeSpeedContext>,
) -> Result<Ts<ProbeSpeedChoice>, JsError> {
    Ok(Ts::from_rust(&probe_estimate::default_probe_speed(
        &speeds.to_rust()?.0,
        &context.to_rust()?,
    ))?)
}

/// The constants live samples need, or the sentence naming the one that is unknown.
#[derive(Serialize, Tsify)]
#[serde(untagged)]
pub enum LiveRegimeOutcome {
    /// The constants.
    Regime {
        /// The constants.
        regime: LiveRegime,
    },
    /// Why live samples cannot be converted.
    Problem {
        /// Why, as a sentence.
        problem: String,
    },
}

/// Pairs of run start and end times in unix milliseconds.
#[derive(Deserialize, Tsify)]
#[serde(transparent)]
pub struct RunTimes(Vec<(f64, f64)>);

/// Size of one encoder count in micrometres of travel; see [`units::quantum_um`].
#[wasm_bindgen(js_name = quantumUm)]
pub fn quantum_um(quantum_units: f64, rotation_distance_mm: f64) -> f64 {
    units::quantum_um(quantum_units, rotation_distance_mm)
}

/// The constants live samples need, or the sentence naming the one that is unknown; see
/// [`units::live_regime`].
///
/// # Errors
///
/// Throws when the outcome cannot be passed to the page.
#[wasm_bindgen(js_name = liveRegime)]
pub fn live_regime(
    batch_clock: f64,
    run_clock: Option<f64>,
    run_rotation_distance_mm: Option<f64>,
    stepper_rotation_distance_mm: Option<f64>,
) -> Result<Ts<LiveRegimeOutcome>, JsError> {
    let outcome = match units::live_regime(
        batch_clock,
        run_clock,
        run_rotation_distance_mm,
        stepper_rotation_distance_mm,
    ) {
        Ok(regime) => LiveRegimeOutcome::Regime { regime },
        Err(problem) => LiveRegimeOutcome::Problem { problem },
    };
    Ok(Ts::from_rust(&outcome)?)
}

/// One batch of live samples in plot units, the arithmetic of `appendLive`; see
/// [`units::convert_live_samples`]. `previous` is the last sample before the batch, null for the
/// first.
///
/// # Errors
///
/// Throws when the samples or the cursor are malformed.
#[wasm_bindgen(js_name = convertLiveSamples)]
pub fn convert_live_samples(
    samples: Ts<LiveSamples>,
    regime: Ts<LiveRegime>,
    first_tick: u32,
    previous: Option<Ts<LiveCursor>>,
) -> Result<Ts<LiveConverted>, JsError> {
    let previous = previous.map(|p| p.to_rust()).transpose()?;
    let converted = units::convert_live_samples(
        &samples.to_rust()?,
        &regime.to_rust()?,
        first_tick,
        previous,
    );
    Ok(Ts::from_rust(&converted)?)
}

/// Number of states a run goes through.
#[wasm_bindgen(js_name = runStepCount)]
pub fn run_step_count() -> usize {
    RUN_STEP_COUNT
}

/// How far along a run is, or null for a state outside the scale; see [`progress::run_progress`].
///
/// # Errors
///
/// Throws when the progress cannot be passed to the page.
#[wasm_bindgen(js_name = runProgress, unchecked_return_type = "RunProgress | null")]
pub fn run_progress(
    state: &str,
    moving_started_ms: Option<f64>,
    predicted_s: Option<f64>,
    now_ms: f64,
) -> Result<JsValue, JsError> {
    or_null(progress::run_progress(state, moving_started_ms, predicted_s, now_ms).as_ref())
}

/// The mean recorded run time times `run_count` in seconds, or null without a recorded run; see
/// [`progress::expected_duration_seconds`].
///
/// # Errors
///
/// Throws when `runs_ms` is not a list of start and end times.
#[wasm_bindgen(js_name = expectedDurationSeconds, unchecked_return_type = "number | null")]
pub fn expected_duration_seconds(
    runs_ms: Ts<RunTimes>,
    run_count: usize,
) -> Result<JsValue, JsError> {
    Ok(
        progress::expected_duration_seconds(&runs_ms.to_rust()?.0, run_count)
            .map_or(JsValue::NULL, JsValue::from_f64),
    )
}

fn or_null<T: Tsify + Serialize>(value: Option<&T>) -> Result<JsValue, JsError> {
    match value {
        Some(v) => Ok(Ts::from_rust(v)?.into()),
        None => Ok(JsValue::NULL),
    }
}

fn text_or_null<S: AsRef<str>>(text: Option<S>) -> JsValue {
    text.map_or(JsValue::NULL, |t| JsValue::from_str(t.as_ref()))
}
