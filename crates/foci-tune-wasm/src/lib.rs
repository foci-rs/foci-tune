//! The foci-tune rules as WebAssembly functions for the web UI.

use foci_tune_rules::gains::{
    self, LadderEntry, LadderFieldErrors, LadderFieldInput, LadderMedian, OuterGains,
};
use foci_tune_rules::ladder::{LadderAxis, PID_GAIN_MAX_RAW};
use foci_tune_rules::ladder_preview::{self, LadderPreview};
use foci_tune_rules::rungs::{DEFAULT_OCTAVE_DIVISIONS, SEED_VELOCITY_I_RAW};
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

/// A list of numbers.
#[derive(Serialize, Deserialize, Tsify)]
#[serde(transparent)]
pub struct NumberList(Vec<f64>);

/// Largest raw gain the stepper accepts.
#[wasm_bindgen(js_name = pidGainMaxRaw)]
pub fn pid_gain_max_raw() -> i32 {
    PID_GAIN_MAX_RAW
}

/// Most values a ladder may list.
#[wasm_bindgen(js_name = maxLadderValues)]
pub fn max_ladder_values() -> usize {
    gains::MAX_LADDER_VALUES
}

/// Most repeats per ladder value.
#[wasm_bindgen(js_name = maxLadderRepeats)]
pub fn max_ladder_repeats() -> usize {
    gains::MAX_LADDER_REPEATS
}

/// Most runs one ladder may queue.
#[wasm_bindgen(js_name = maxLadderRuns)]
pub fn max_ladder_runs() -> usize {
    gains::MAX_LADDER_RUNS
}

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

/// How many runs a ladder step makes; see [`gains::planned_runs`].
///
/// # Errors
///
/// Throws when `preview` is not a ladder preview.
#[wasm_bindgen(js_name = plannedRuns)]
pub fn planned_runs(
    preview: Ts<LadderPreview>,
    repeats: usize,
    speed_count: usize,
) -> Result<usize, JsError> {
    Ok(gains::planned_runs(
        &preview.to_rust()?,
        repeats,
        speed_count,
    ))
}

/// How much one step changes the gain, in percent.
#[wasm_bindgen(js_name = stepPercent)]
pub fn step_percent(divisions: u32) -> i32 {
    gains::step_percent(divisions)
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

fn text_or_null<S: AsRef<str>>(text: Option<S>) -> JsValue {
    text.map_or(JsValue::NULL, |t| JsValue::from_str(t.as_ref()))
}
