//! Pure analysis routines for FOCI tuning: no I/O, no async.

pub mod fit;
pub mod probe;
pub mod protocol;
pub mod psd;
pub mod recommend;
pub mod signals;
pub mod standstill;
pub mod tracking;
pub mod verdict;

pub use foci_tune_rules::{ladder, rungs, units};
