use super::*;

const REFERENCE_FOV: f32 = 1.0;

/// The vertical field of view whose tangent is `1 / factor` of the reference's.
fn fov_zoomed_by(factor: f32) -> f32 {
    2.0 * ((REFERENCE_FOV / 2.0).tan() / factor).atan()
}

fn band(start: f32, end: f32) -> FadeBand {
    FadeBand::new(start, end).expect("a valid band")
}

#[test]
fn reach_scales_both_ends_by_zoom() {
    let scaled = reach(band(40.0, 60.0), 4.0);

    assert_eq!(scaled.start(), 160.0);
    assert_eq!(scaled.end(), 240.0);
}

#[test]
fn reach_at_zoom_one_leaves_the_band_alone() {
    let scaled = reach(band(40.0, 60.0), 1.0);

    assert_eq!(scaled, band(40.0, 60.0));
}

#[test]
fn zoom_is_the_ratio_of_field_of_view_tangents() {
    let zoom_4x = zoom(REFERENCE_FOV, fov_zoomed_by(4.0));
    let zoom_2x = zoom(REFERENCE_FOV, fov_zoomed_by(2.0));

    assert!((zoom_4x - 4.0).abs() < 1e-3, "4x gave {zoom_4x}");
    assert!((zoom_2x - 2.0).abs() < 1e-3, "2x gave {zoom_2x}");
}

#[test]
fn the_reference_view_is_zoom_one() {
    assert_eq!(zoom(REFERENCE_FOV, REFERENCE_FOV), 1.0);
}

#[test]
fn a_wider_view_than_reference_is_zoom_one() {
    let zoom_wide = zoom(REFERENCE_FOV, 1.5);

    assert_eq!(zoom_wide, 1.0);
}
