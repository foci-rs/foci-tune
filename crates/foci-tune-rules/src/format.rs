//! Number formatting that matches what the web UI showed when it formatted in JavaScript.

/// Rounds half up, as JavaScript's `Math.round` does.
pub(crate) fn round_half_up(v: f64) -> f64 {
    (v + 0.5).floor()
}

/// Formats a number as JavaScript's `String(n)` does for the values these texts show: no
/// exponent notation, so it matches only between 1e-6 and 1e21.
pub(crate) fn js_number(v: f64) -> String {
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

/// Formats to `digits` decimals as JavaScript's `toFixed` does below 1e21: the stored value is
/// rounded, and an exact tie goes away from zero where Rust's formatting would go to even.
pub(crate) fn to_fixed(v: f64, digits: usize) -> String {
    if !v.is_finite() {
        return js_number(v);
    }
    let v = if v == 0.0 { 0.0 } else { v };
    let scale = 10f64.powi(i32::try_from(digits).unwrap_or(i32::MAX));
    let doubled = v * 2.0 * scale;
    let exact_tie =
        doubled.fract() == 0.0 && doubled % 2.0 != 0.0 && v.mul_add(2.0 * scale, -doubled) == 0.0;
    if !exact_tie {
        return format!("{v:.digits$}");
    }
    let away = v + v.signum() / (2.0 * scale);
    format!("{away:.digits$}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn to_fixed_rounds_an_exact_tie_away_from_zero() {
        assert_eq!(to_fixed(0.25, 1), "0.3");
        assert_eq!(to_fixed(-0.25, 1), "-0.3");
        assert_eq!(to_fixed(0.0625, 3), "0.063");
        assert_eq!(to_fixed(2.5, 0), "3");
        assert_eq!(to_fixed(-2.5, 0), "-3");
    }

    #[test]
    fn to_fixed_rounds_the_stored_value_not_the_typed_one() {
        assert_eq!(to_fixed(1.005, 2), "1.00");
        assert_eq!(to_fixed(0.15, 1), "0.1");
        assert_eq!(to_fixed(3.285_156_25, 3), "3.285");
    }

    #[test]
    fn to_fixed_drops_the_sign_of_negative_zero_but_keeps_it_for_a_small_negative() {
        assert_eq!(to_fixed(-0.0, 1), "0.0");
        assert_eq!(to_fixed(-0.04, 1), "-0.0");
    }

    #[test]
    fn non_finite_numbers_are_spelled_as_javascript_spells_them() {
        assert_eq!(to_fixed(f64::NAN, 1), "NaN");
        assert_eq!(to_fixed(f64::INFINITY, 0), "Infinity");
        assert_eq!(js_number(f64::NEG_INFINITY), "-Infinity");
        assert_eq!(js_number(-0.0), "0");
        assert_eq!(js_number(1.5), "1.5");
    }
}
