//! Position-error watchdog: the rule that decides when a following error is a fault, and the
//! loop that applies it to a live frame broadcast.

use bytes::Bytes;
use foci_tune_analysis::protocol::{Frame, decode_frame};
use foci_tune_analysis::units::POSITION_UNITS_PER_REV;
use tokio::sync::broadcast::{self, error::RecvError};

/// Default position-error limit in micrometres.
pub const DEFAULT_MAX_POSITION_ERROR_UM: f64 = 2000.0;
/// Largest position-error limit that may be configured, in micrometres.
pub const MAX_POSITION_ERROR_UM: f64 = 5000.0;
/// Consecutive over-limit frames that make a trip.
pub const TRIP_FRAMES: u32 = 5;

/// A position-error fault: a run of over-limit frames.
#[derive(Debug, Clone, PartialEq)]
pub struct PositionTrip {
    /// Largest absolute error in the run, in micrometres.
    pub error_um: f64,
    /// The limit that was exceeded, in micrometres.
    pub limit_um: f64,
    /// Number of consecutive over-limit frames at the trip.
    pub frames: u32,
}

/// Counts consecutive frames whose absolute error exceeds a limit.
#[derive(Debug, Clone)]
pub struct PositionWatch {
    limit_um: f64,
    run: u32,
    peak_um: f64,
    tripped: bool,
}

impl PositionWatch {
    /// Creates a watch that trips when [`TRIP_FRAMES`] consecutive frames exceed `limit_um`.
    pub fn new(limit_um: f64) -> Self {
        Self {
            limit_um,
            run: 0,
            peak_um: 0.0,
            tripped: false,
        }
    }

    /// Feeds one error sample in micrometres; returns the trip once, when the run is complete.
    pub fn push(&mut self, error_um: f64) -> Option<PositionTrip> {
        if self.tripped {
            return None;
        }
        let magnitude = error_um.abs();
        if magnitude > self.limit_um {
            self.run += 1;
            self.peak_um = self.peak_um.max(magnitude);
        } else {
            self.run = 0;
            self.peak_um = 0.0;
        }
        if self.run >= TRIP_FRAMES {
            self.tripped = true;
            return Some(PositionTrip {
                error_um: self.peak_um,
                limit_um: self.limit_um,
                frames: self.run,
            });
        }
        None
    }

    /// Restarts the run after frames were lost, so a run never spans a gap.
    pub fn gap(&mut self) {
        self.run = 0;
        self.peak_um = 0.0;
    }
}

/// Converts a position error in protocol units to micrometres.
pub fn position_error_um(units: i32, rotation_distance_mm: f64) -> f64 {
    f64::from(units) * rotation_distance_mm / POSITION_UNITS_PER_REV * 1000.0
}

/// Watches the critical frames of one serial and channel and returns on the first trip.
///
/// Calls `on_lag` with the number of skipped frames and restarts the run when the receiver
/// lags. Never returns if the sender closes.
pub async fn watch_frames(
    mut rx: broadcast::Receiver<(String, Bytes)>,
    serial: &str,
    channel: u8,
    rotation_distance_mm: f64,
    limit_um: f64,
    mut on_lag: impl FnMut(u64),
) -> PositionTrip {
    let mut watch = PositionWatch::new(limit_um);
    loop {
        match rx.recv().await {
            Ok((sender, bytes)) => {
                if sender != serial {
                    continue;
                }
                if let Ok(Frame::Critical(header, critical)) = decode_frame(&bytes)
                    && header.source_index == channel
                {
                    let error = position_error_um(critical.position_error, rotation_distance_mm);
                    if let Some(trip) = watch.push(error) {
                        return trip;
                    }
                }
            }
            Err(RecvError::Lagged(n)) => {
                on_lag(n);
                watch.gap();
            }
            Err(RecvError::Closed) => std::future::pending::<()>().await,
        }
    }
}
