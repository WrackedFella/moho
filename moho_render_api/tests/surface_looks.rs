//! A set of surface looks finds each look by name and refuses a bad look whole, naming it.

use moho_render_api::{Rgba8Image, SurfaceLook, SurfaceLookError, SurfaceLooks, SurfaceTexture};
use std::collections::BTreeMap;
use std::sync::Arc;

fn image(side: u32) -> Arc<Rgba8Image> {
    let pixels = vec![[255, 255, 255, 255]; (side * side) as usize];
    Arc::new(Rgba8Image::new([side, side], pixels).expect("square image"))
}

fn textured(colour: [f32; 3], side: u32, metres: f32) -> SurfaceLook {
    let mut look = SurfaceLook::new(colour);
    look.texture = Some(SurfaceTexture::new(image(side), metres));
    look
}

fn set(entries: Vec<(&str, SurfaceLook)>) -> Result<SurfaceLooks, SurfaceLookError> {
    SurfaceLooks::new(
        entries
            .into_iter()
            .map(|(name, look)| (name.to_string(), look))
            .collect::<BTreeMap<_, _>>(),
    )
}

#[test]
fn each_name_finds_its_own_look() {
    let grass = [0.1, 0.6, 0.1];
    let rock = [0.4, 0.4, 0.4];
    let sand = [0.8, 0.7, 0.4];

    let looks = set(vec![
        ("sand", SurfaceLook::new(sand)),
        ("rock", textured(rock, 4, 2.0)),
        ("grass", SurfaceLook::new(grass)),
    ])
    .expect("a valid set");

    let colours: Vec<[f32; 3]> = looks.iter().map(|look| look.colour).collect();
    let colour_of = |name: &str| {
        let index = looks.index_of(name).expect("the name has a look");
        colours[index as usize]
    };
    assert_eq!(colours, vec![grass, rock, sand], "looks come in name order");
    assert_eq!(colour_of("grass"), grass);
    assert_eq!(colour_of("rock"), rock);
    assert_eq!(colour_of("sand"), sand);
    assert_eq!(looks.index_of("moss"), None, "a name with no look has none");
    assert_eq!(looks.index_of("Grass"), None, "names are case sensitive");
}

#[test]
fn textures_of_different_sizes_are_refused_naming_both_surfaces() {
    let result = set(vec![
        ("grass", textured([1.0; 3], 4, 4.0)),
        ("rock", textured([1.0; 3], 8, 4.0)),
    ]);

    let Err(SurfaceLookError::MixedTextureSizes {
        name,
        side,
        other,
        other_side,
        ..
    }) = result
    else {
        panic!("expected MixedTextureSizes, got {result:?}");
    };
    let mut named = [(name, side), (other, other_side)];
    named.sort();
    assert_eq!(
        named,
        [("grass".to_string(), 4), ("rock".to_string(), 8)],
        "both surfaces and their sides are named"
    );
}

#[test]
fn a_texture_that_is_not_a_power_of_two_square_is_refused() {
    let not_square = SurfaceTexture::new(
        Arc::new(Rgba8Image::new([4, 2], vec![[0; 4]; 8]).expect("4x2")),
        4.0,
    );
    let mut wide = SurfaceLook::new([1.0; 3]);
    wide.texture = Some(not_square);

    for (name, look, size) in [
        ("odd", textured([1.0; 3], 3, 4.0), [3, 3]),
        ("wide", wide, [4, 2]),
    ] {
        let result = set(vec![("fine", textured([1.0; 3], 4, 4.0)), (name, look)]);

        assert_eq!(
            result.expect_err("refused"),
            SurfaceLookError::BadTextureSize {
                name: name.to_string(),
                size
            }
        );
    }
    set(vec![("fine", textured([1.0; 3], 4, 4.0))]).expect("a power-of-two square is accepted");
}

#[test]
fn a_texture_must_cover_a_positive_finite_distance() {
    for metres in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        let result = set(vec![
            ("fine", textured([1.0; 3], 4, 4.0)),
            ("bad", textured([1.0; 3], 4, metres)),
        ]);

        let Err(SurfaceLookError::BadMetres { name, .. }) = result else {
            panic!("metres {metres} should be refused, got {result:?}");
        };
        assert_eq!(name, "bad");
    }
    set(vec![("tiny", textured([1.0; 3], 4, f32::MIN_POSITIVE))])
        .expect("any distance above zero is accepted");
}

#[test]
fn a_colour_must_be_finite_and_not_negative() {
    let bad = [
        [f32::NAN, 0.0, 0.0],
        [0.0, f32::INFINITY, 0.0],
        [0.0, 0.0, -0.001],
        [f32::NEG_INFINITY, 0.0, 0.0],
    ];

    for colour in bad {
        let result = set(vec![
            ("fine", SurfaceLook::new([0.5; 3])),
            ("bad", SurfaceLook::new(colour)),
        ]);

        assert_eq!(
            result.expect_err("refused"),
            SurfaceLookError::BadColour {
                name: "bad".to_string()
            },
            "colour {colour:?}"
        );
    }
    set(vec![
        ("black", SurfaceLook::new([0.0; 3])),
        ("bright", SurfaceLook::new([4.0, 2.0, 1.0])),
    ])
    .expect("black and values above one are accepted");
}

#[test]
fn a_set_holds_as_many_looks_as_a_texture_array_has_layers() {
    let looks_named = |count: usize| -> BTreeMap<String, SurfaceLook> {
        (0..count)
            .map(|i| (format!("look{i:04}"), SurfaceLook::new([0.5; 3])))
            .collect()
    };

    let full = SurfaceLooks::new(looks_named(SurfaceLooks::MAX_LOOKS));
    let over = SurfaceLooks::new(looks_named(SurfaceLooks::MAX_LOOKS + 1));

    assert_eq!(SurfaceLooks::MAX_LOOKS, 256);
    assert_eq!(full.expect("a full set").iter().count(), 256);
    assert_eq!(
        over.expect_err("one too many"),
        SurfaceLookError::TooManyLooks { count: 257 }
    );
}
