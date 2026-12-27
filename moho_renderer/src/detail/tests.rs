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
fn zoom_is_the_ratio_of_field_of_view_tangents() {
    let zoom_4x = zoom(REFERENCE_FOV, fov_zoomed_by(4.0));
    let zoom_2x = zoom(REFERENCE_FOV, fov_zoomed_by(2.0));

    assert!((zoom_4x - 4.0).abs() < 1e-3, "4x gave {zoom_4x}");
    assert!((zoom_2x - 2.0).abs() < 1e-3, "2x gave {zoom_2x}");
}

#[test]
fn a_wider_view_than_reference_is_zoom_one() {
    for fov in [REFERENCE_FOV, 1.5] {
        let factor = zoom(REFERENCE_FOV, fov);

        assert_eq!(factor, 1.0, "fov {fov}");
    }
}

#[test]
fn a_non_finite_or_non_positive_field_of_view_is_zoom_one() {
    for fov in [0.0, -0.5, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let factor = zoom(REFERENCE_FOV, fov);

        assert_eq!(factor, 1.0, "fov {fov}");
    }
}

#[test]
fn a_non_finite_or_non_positive_reference_is_zoom_one() {
    for reference in [0.0, -1.0, f32::NAN, f32::INFINITY] {
        let factor = zoom(reference, 0.2);

        assert_eq!(factor, 1.0, "reference {reference}");
    }
}

#[test]
fn a_tiny_field_of_view_zooms_no_more_than_the_maximum() {
    for fov in [1e-6, 1e-30, f32::MIN_POSITIVE] {
        let factor = zoom(REFERENCE_FOV, fov);

        assert_eq!(factor, MAX_ZOOM, "fov {fov}");
    }
}

#[test]
fn a_zoom_inside_the_maximum_is_not_clamped() {
    let factor = zoom(REFERENCE_FOV, fov_zoomed_by(63.0));

    assert!((factor - 63.0).abs() < 0.1, "63x gave {factor}");
}

#[test]
fn the_maximum_zoom_is_64() {
    assert_eq!(MAX_ZOOM, 64.0);
}
