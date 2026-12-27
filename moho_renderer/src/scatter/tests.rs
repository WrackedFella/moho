use super::*;

#[test]
fn fade_band_refuses_start_not_below_end_and_non_finite() {
    let refused = [
        (60.0, 60.0),
        (60.0, 40.0),
        (-1.0, 5.0),
        (f32::NAN, 60.0),
        (40.0, f32::NAN),
        (0.0, f32::INFINITY),
        (f32::NEG_INFINITY, 60.0),
    ];

    for (start, end) in refused {
        assert!(
            FadeBand::new(start, end).is_err(),
            "{start}..{end} must be refused"
        );
    }
}

#[test]
fn fade_band_accepts_a_start_of_zero_and_keeps_its_ends() {
    let from_zero = FadeBand::new(0.0, 1.0).expect("0 <= start < end is valid");
    let typical = FadeBand::new(40.0, 60.0).expect("40..60 is valid");

    assert_eq!((from_zero.start(), from_zero.end()), (0.0, 1.0));
    assert_eq!((typical.start(), typical.end()), (40.0, 60.0));
}
