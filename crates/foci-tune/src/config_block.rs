//! The `[foci <stepper>]` block an operator pastes into `printer.cfg` to keep a run's values.

use std::fmt::Write;

use crate::model::{Filters, Gains, Run};

const COMMENT_COLUMN: usize = 25;

fn line(out: &mut String, key: &str, value: impl std::fmt::Display, comment: Option<String>) {
    let entry = format!("{key}: {value}");
    match comment {
        Some(c) => writeln!(out, "{entry:<COMMENT_COLUMN$}# {c}"),
        None => writeln!(out, "{entry}"),
    }
    .expect("writing to a String cannot fail");
}

fn q8_8(raw: i32) -> String {
    format!("{:.3} Q8.8", f64::from(raw) / 256.0)
}

/// Renders the block: raw values, with the P gains in Q8.8 in trailing comments.
pub fn render(stepper: &str, gains: &Gains, filters: &Filters) -> String {
    let mut out = format!("[foci {stepper}]\n");
    line(
        &mut out,
        "pid_velocity_p",
        gains.velocity_p,
        Some(q8_8(gains.velocity_p)),
    );
    line(&mut out, "pid_velocity_i", gains.velocity_i, None);
    line(
        &mut out,
        "pid_position_p",
        gains.position_p,
        Some(q8_8(gains.position_p)),
    );
    line(&mut out, "pid_position_i", gains.position_i, None);
    line(&mut out, "velocity_filter_hz", filters.velocity_hz, None);
    line(&mut out, "torque_filter_hz", filters.torque_hz, None);
    line(&mut out, "position_filter_hz", filters.position_hz, None);
    line(&mut out, "flux_filter_hz", filters.flux_hz, None);
    out
}

/// The block for the gains and filters a run wrote.
pub fn for_run(run: &Run) -> String {
    render(
        &run.request.stepper,
        &run.request.gains,
        &run.request.filters,
    )
}
