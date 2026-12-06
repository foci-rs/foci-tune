//! The foci-tune rules as WebAssembly functions for the web UI.

use foci_tune_rules::ladder::LadderAxis;
use foci_tune_rules::ladder_preview::{self, LadderPreview};
use foci_tune_rules::rungs::DEFAULT_OCTAVE_DIVISIONS;
use serde::Serialize;
use tsify::{Ts, Tsify};
use wasm_bindgen::JsError;
use wasm_bindgen::prelude::wasm_bindgen;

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
