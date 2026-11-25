use foci_tune_analysis::ladder::{LadderAxis, PID_GAIN_MAX_RAW};
use foci_tune_analysis::rungs::{
    DEFAULT_LOWER_K, DEFAULT_OCTAVE_DIVISIONS, DEFAULT_UPPER_K, RungNote, SEED_VELOCITY_I_RAW,
    SeedRefused, rung_values, rung_values_in, seed_from,
};

fn raws(r: &foci_tune_analysis::rungs::Rungs) -> Vec<i32> {
    r.values.iter().map(|v| v.raw).collect()
}

#[test]
fn seven_third_octave_rungs() {
    let r = rung_values(LadderAxis::VelocityP, 840, DEFAULT_LOWER_K, DEFAULT_UPPER_K);

    assert_eq!(raws(&r), [420, 529, 667, 840, 1058, 1333, 1680]);
    assert!(r.notes.is_empty());
}

#[test]
fn seed_from_refuses_zero_and_rounds_to_zero() {
    for axis in [LadderAxis::VelocityP, LadderAxis::PositionP] {
        assert_eq!(seed_from(axis, 0.0), Err(SeedRefused::Zero));
        assert_eq!(seed_from(axis, 0.4), Err(SeedRefused::RoundsToZero));
        assert_eq!(seed_from(axis, 840.0), Ok(840));
    }
    assert_eq!(seed_from(LadderAxis::VelocityI, 0.0), Ok(0));
    assert_eq!(
        seed_from(LadderAxis::VelocityI, 0.0001),
        Err(SeedRefused::RoundsToZero)
    );
}

#[test]
fn seed_from_refuses_out_of_range() {
    assert!(matches!(
        seed_from(LadderAxis::VelocityP, 40000.0),
        Err(SeedRefused::OutOfRange(_))
    ));
}

#[test]
fn velocity_i_zero_seed_starts_from_the_default_raw_seed() {
    let r = rung_values(LadderAxis::VelocityI, 0, DEFAULT_LOWER_K, DEFAULT_UPPER_K);

    let shown: Vec<f64> = r.values.iter().map(|v| v.shown).collect();
    let expected: Vec<f64> = (DEFAULT_LOWER_K..=DEFAULT_UPPER_K)
        .map(|k| SEED_VELOCITY_I_RAW * 2f64.powf(f64::from(k) / 3.0))
        .collect();
    assert_eq!(shown.len(), 7);
    for (s, e) in shown.iter().zip(&expected) {
        assert!((s - e).abs() < 1e-9, "{s} vs {e}");
    }
}

#[test]
fn rungs_over_range_are_omitted_and_noted() {
    let r = rung_values(
        LadderAxis::VelocityP,
        30000,
        DEFAULT_LOWER_K,
        DEFAULT_UPPER_K,
    );

    assert!(r.values.iter().all(|v| v.raw <= PID_GAIN_MAX_RAW));
    assert_eq!(r.values.len(), 4);
    let over = r
        .notes
        .iter()
        .filter(|n| matches!(n, RungNote::OutOfRange(_)))
        .count();
    assert_eq!(over, 3);
}

#[test]
fn rounding_duplicates_merge_and_zero_rungs_are_omitted() {
    let r = rung_values(LadderAxis::VelocityP, 2, DEFAULT_LOWER_K, DEFAULT_UPPER_K);
    let got = raws(&r);
    assert!(got.windows(2).all(|w| w[0] < w[1]), "{got:?}");
    assert!(r.notes.iter().any(|n| matches!(n, RungNote::Merged { .. })));

    let r = rung_values(LadderAxis::VelocityP, 1, -6, DEFAULT_UPPER_K);
    assert!(r.values.iter().all(|v| v.raw >= 1));
    assert!(
        r.notes
            .iter()
            .any(|n| matches!(n, RungNote::RoundedToZero(_)))
    );
}

#[test]
fn k_range_is_editable() {
    let r = rung_values(LadderAxis::VelocityP, 840, -1, 5);

    assert_eq!(r.values.len(), 7);
    let first = r.values[0].shown / 840.0;
    let last = r.values[6].shown / 840.0;
    assert!((first - 0.7937).abs() < 1e-3);
    assert!((last - 3.1748).abs() < 1e-3);
}

#[test]
fn the_default_division_is_the_third_octave() {
    assert_eq!(DEFAULT_OCTAVE_DIVISIONS, 3);
    let default = rung_values(LadderAxis::VelocityP, 840, -3, 3);
    let explicit = rung_values_in(LadderAxis::VelocityP, 840, 3, -3, 3);
    assert_eq!(raws(&default), raws(&explicit));
}

#[test]
fn a_finer_division_spaces_the_same_number_of_steps_closer() {
    let sixth = rung_values_in(LadderAxis::VelocityP, 1000, 6, -3, 3);

    assert_eq!(raws(&sixth), [707, 794, 891, 1000, 1122, 1260, 1414]);
}

#[test]
fn a_coarser_division_reaches_further() {
    let half = rung_values_in(LadderAxis::VelocityP, 1000, 2, -2, 2);

    assert_eq!(raws(&half), [500, 707, 1000, 1414, 2000]);
}

#[test]
fn the_velocity_i_ladder_follows_the_division_in_raw_values() {
    let r = rung_values_in(LadderAxis::VelocityI, 0, 6, 6, 6);

    assert!((r.values[0].shown - SEED_VELOCITY_I_RAW * 2.0).abs() < 1e-9);
}
