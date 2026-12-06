//! Axis travel limits for the bed.

use serde::{Deserialize, Serialize};

/// Axis travel limits for the bed, from the X and Y steppers.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct BedLimits {
    /// X `(min, max)` in mm.
    pub x: (f64, f64),
    /// Y `(min, max)` in mm.
    pub y: (f64, f64),
}

/// One stepper's travel on an axis, as the bed is derived from it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "wasm", derive(tsify::Tsify))]
pub struct AxisTravel {
    /// The axis the stepper moves: `x` or `y`; other axes do not count towards the bed.
    pub axis: char,
    /// Lowest position in mm.
    pub position_min: f64,
    /// Highest position in mm.
    pub position_max: f64,
}

/// Widest X and Y limits over the steppers; `None` when either axis has no stepper.
pub fn bed_limits(steppers: impl IntoIterator<Item = AxisTravel> + Clone) -> Option<BedLimits> {
    let span = |axis: char| {
        steppers
            .clone()
            .into_iter()
            .filter(|s| s.axis == axis)
            .map(|s| (s.position_min, s.position_max))
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
    };
    Some(BedLimits {
        x: span('x')?,
        y: span('y')?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn travel(axis: char, position_min: f64, position_max: f64) -> AxisTravel {
        AxisTravel {
            axis,
            position_min,
            position_max,
        }
    }

    #[test]
    fn two_steppers_give_one_span_per_axis() {
        let limits = bed_limits([travel('x', 0.0, 300.0), travel('y', -5.0, 250.0)]).unwrap();

        assert_eq!(limits.x, (0.0, 300.0));
        assert_eq!(limits.y, (-5.0, 250.0));
    }

    #[test]
    fn several_steppers_on_an_axis_give_the_widest_span() {
        let limits = bed_limits([
            travel('x', 10.0, 200.0),
            travel('x', 0.0, 150.0),
            travel('y', 0.0, 100.0),
        ])
        .unwrap();

        assert_eq!(limits.x, (0.0, 200.0));
    }

    #[test]
    fn a_missing_axis_gives_no_bed() {
        assert_eq!(bed_limits([travel('x', 0.0, 300.0)]), None);
        assert_eq!(
            bed_limits([travel('y', 0.0, 300.0), travel('z', 0.0, 9.0)]),
            None
        );
    }
}
