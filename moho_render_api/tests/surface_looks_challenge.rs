//! Edge cases of a set of surface looks found after the first round of tests.

use moho_render_api::{Rgba8Image, SurfaceLook, SurfaceLookError, SurfaceLooks, SurfaceTexture};
use std::collections::BTreeMap;
use std::sync::Arc;

fn textured(metres: f32) -> SurfaceLook {
    let image = Rgba8Image::new([2, 2], vec![[255; 4]; 4]).expect("2x2 image");
    let mut look = SurfaceLook::new([1.0; 3]);
    look.texture = Some(SurfaceTexture::new(Arc::new(image), metres));
    look
}

#[test]
fn a_texture_whose_repeats_a_metre_overflow_is_refused_naming_the_look() {
    let tiny = f32::from_bits(1);
    assert!(
        tiny.is_finite() && tiny > 0.0,
        "the distance is itself valid"
    );
    assert!((1.0 / tiny).is_infinite(), "but its reciprocal overflows");
    let looks = BTreeMap::from([
        ("fine".to_string(), textured(4.0)),
        ("tiny".to_string(), textured(tiny)),
    ]);

    let result = SurfaceLooks::new(looks);

    let Err(SurfaceLookError::BadMetres { name, .. }) = result else {
        panic!("expected BadMetres, got {result:?}");
    };
    assert_eq!(name, "tiny");
}

#[test]
fn the_smallest_distance_whose_reciprocal_is_finite_is_accepted() {
    let smallest = f32::MIN_POSITIVE / 2.0;
    assert!((1.0 / smallest).is_finite(), "the reciprocal fits");

    let result = SurfaceLooks::new(BTreeMap::from([("tiny".to_string(), textured(smallest))]));

    assert!(result.is_ok(), "{result:?}");
}
