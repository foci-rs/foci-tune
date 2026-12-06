//! Axis travel limits for the bed.

use serde::{Deserialize, Serialize};

/// Axis travel limits for the bed, from the X and Y steppers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BedLimits {
    /// X `(min, max)` in mm.
    pub x: (f64, f64),
    /// Y `(min, max)` in mm.
    pub y: (f64, f64),
}
