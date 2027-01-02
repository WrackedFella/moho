//! What a set of surface looks accepts, and how its looks are found.

use moho_render_api::{Rgba8Image, SurfaceLook, SurfaceLookError, SurfaceLooks, SurfaceTexture};
use std::collections::BTreeMap;
use std::sync::Arc;

fn textured(size: [u32; 2], metres: f32) -> SurfaceLook {
    let pixels = vec![[128; 4]; (size[0] * size[1]) as usize];
    let image = Rgba8Image::new(size, pixels).expect("as many pixels as the size says");
    let mut look = SurfaceLook::new([1.0; 3]);
    look.texture = Some(SurfaceTexture::new(Arc::new(image), metres));
    look
}

fn set<const N: usize>(looks: [(&str, SurfaceLook); N]) -> Result<SurfaceLooks, SurfaceLookError> {
    let looks = looks.map(|(name, look)| (name.to_owned(), look));
    SurfaceLooks::new(BTreeMap::from(looks))
}

#[test]
fn each_name_finds_its_own_look() {
    let looks = [
        ("rock", SurfaceLook::new([0.5; 3])),
        ("grass", textured([4, 4], 2.0)),
        ("sand", SurfaceLook::new([0.9; 3])),
    ];

    let made = set(looks.clone()).expect("valid looks");

    for (name, look) in looks {
        let index = made.index_of(name).expect("the name is in the set");
        assert_eq!(made.iter().nth(index as usize), Some(&look), "{name}");
    }
    assert_eq!(made.index_of("Grass"), None, "names are matched exactly");
}

#[test]
fn textures_of_different_sizes_are_refused_naming_both_surfaces() {
    let made = set([
        ("grass", textured([4, 4], 2.0)),
        ("mud", SurfaceLook::new([0.2; 3])),
        ("rock", textured([8, 8], 2.0)),
    ]);

    let expected = SurfaceLookError::MixedTextureSizes {
        name: "rock".to_owned(),
        side: 8,
        other: "grass".to_owned(),
        other_side: 4,
    };
    assert_eq!(made, Err(expected.clone()));
    let message = expected.to_string();
    for part in ["rock", "8", "grass", "4"] {
        assert!(message.contains(part), "{message}");
    }
}

#[test]
fn a_texture_that_is_not_a_power_of_two_square_is_refused() {
    for size in [[4, 8], [8, 4], [6, 6]] {
        let made = set([("rock", textured(size, 2.0))]);

        let name = "rock".to_owned();
        assert_eq!(made, Err(SurfaceLookError::BadTextureSize { name, size }));
    }
    assert!(set([("rock", textured([1, 1], 2.0))]).is_ok());
}

#[test]
fn a_texture_must_cover_a_positive_finite_distance() {
    for metres in [0.0, -1.0, f32::INFINITY, f32::NAN] {
        let made = set([("rock", textured([4, 4], metres))]);

        assert!(
            matches!(&made, Err(SurfaceLookError::BadMetres { name, .. }) if name == "rock"),
            "{metres}: {made:?}"
        );
    }
}

#[test]
fn a_colour_must_be_finite_and_not_negative() {
    for bad in [-0.1, f32::NAN, f32::INFINITY] {
        for channel in 0..3 {
            let mut colour = [0.0; 3];
            colour[channel] = bad;

            let made = set([("rock", SurfaceLook::new(colour))]);

            let name = "rock".to_owned();
            assert_eq!(
                made,
                Err(SurfaceLookError::BadColour { name }),
                "{colour:?}"
            );
        }
    }
    assert!(set([("rock", SurfaceLook::new([0.0, 0.0, 2.0]))]).is_ok());
}

#[test]
fn a_set_holds_as_many_looks_as_a_texture_array_has_layers() {
    let looks = |count: usize| {
        let look = |i| (format!("surface {i}"), SurfaceLook::new([1.0; 3]));
        SurfaceLooks::new((0..count).map(look).collect())
    };

    assert!(looks(SurfaceLooks::MAX_LOOKS).is_ok());
    assert_eq!(
        looks(257),
        Err(SurfaceLookError::TooManyLooks { count: 257 })
    );
}
