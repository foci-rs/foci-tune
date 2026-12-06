//! FOCI tuning service: Moonraker and trace interfaces, the run engine, the store, the HTTP
//! API with its event stream, and archive verification.

pub mod api;
pub mod assets;
pub mod capture;
pub mod config_block;
#[cfg(debug_assertions)]
pub mod devfake;
pub mod discovery;
pub mod engine;
pub mod export;
pub mod live;
pub mod model;
pub mod moonraker;
pub mod run_analysis;
pub mod server;
pub mod setup;
pub mod steppers;
pub mod store;
pub mod trace;
pub mod tune;
pub mod verify;
pub mod verify_run;
pub mod watchdog;
pub mod ws;

pub use foci_tune_rules::{pattern, stimulus};
