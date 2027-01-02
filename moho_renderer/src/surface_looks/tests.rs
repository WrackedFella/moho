use super::*;
use crate::pipeline::main_shader_source;
use moho_render_api::{SurfaceLook, SurfaceTexture};
use std::collections::BTreeMap;

fn image(red: u8) -> Arc<Rgba8Image> {
    Arc::new(Rgba8Image::new([2, 2], vec![[red, 0, 0, 255]; 4]).expect("2x2 image"))
}

fn with_texture(colour: [f32; 3], red: u8, metres: f32) -> SurfaceLook {
    let mut look = SurfaceLook::new(colour);
    look.texture = Some(SurfaceTexture::new(image(red), metres));
    look
}

fn shader_module() -> naga::Module {
    let source = main_shader_source();
    naga::front::wgsl::parse_str(&source)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)))
}

/// The value of the `u32` constant `name` the shader declares.
fn shader_const(module: &naga::Module, name: &str) -> u32 {
    let (_, constant) = module
        .constants
        .iter()
        .find(|(_, c)| c.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the shader declares const {name}"));
    match module.global_expressions[constant.init] {
        naga::Expression::Literal(naga::Literal::U32(value)) => value,
        ref other => panic!("{name} is {other:?}, not a u32 literal"),
    }
}

#[test]
fn each_textured_look_gets_its_own_layer_and_repeats_every_metres_given() {
    let looks = SurfaceLooks::new(BTreeMap::from([
        ("a_plain".to_string(), SurfaceLook::new([0.1, 0.2, 0.3])),
        ("b_four".to_string(), with_texture([0.4, 0.5, 0.6], 10, 4.0)),
        ("c_half".to_string(), with_texture([0.7, 0.8, 0.9], 20, 0.5)),
    ]))
    .expect("a valid set");

    let rows = rows(&looks);
    let layers = layers(&looks);

    assert_eq!(rows.len(), 3, "one row a look, in name order");
    assert_eq!(rows[0].colour, [0.1, 0.2, 0.3]);
    assert_eq!(rows[1].colour, [0.4, 0.5, 0.6]);
    assert_eq!(rows[2].colour, [0.7, 0.8, 0.9]);
    assert_eq!(rows[0].layer, NO_LAYER, "no texture, no layer");
    assert_eq!(layers.len(), 2, "a layer for each textured look only");
    assert_ne!(rows[1].layer, rows[2].layer, "each look has its own layer");
    assert_eq!(layers[rows[1].layer as usize], image(10));
    assert_eq!(layers[rows[2].layer as usize], image(20));
    assert_eq!(rows[1].per_metre, 0.25, "a 4 m texture repeats every 4 m");
    assert_eq!(
        rows[2].per_metre, 2.0,
        "a 0.5 m texture repeats every 0.5 m"
    );
}

#[test]
fn a_set_without_room_for_its_textures_keeps_every_look_and_colour_in_place() {
    let looks = SurfaceLooks::new(BTreeMap::from([
        ("a_plain".to_string(), SurfaceLook::new([0.1, 0.2, 0.3])),
        ("b_four".to_string(), with_texture([0.4, 0.5, 0.6], 10, 4.0)),
        ("c_half".to_string(), with_texture([0.7, 0.8, 0.9], 20, 0.5)),
    ]))
    .expect("a valid set");

    let untextured = rows_without_textures(&looks);

    let textured = rows(&looks);
    assert_eq!(untextured.len(), textured.len(), "one row a look");
    for (index, (bare, full)) in untextured.iter().zip(&textured).enumerate() {
        assert_eq!(bare.colour, full.colour, "look {index} keeps its colour");
        assert_eq!(bare.layer, NO_LAYER, "look {index} samples no texture");
        assert!(
            bare.per_metre.is_finite() && bare.per_metre > 0.0,
            "look {index} has a usable scale"
        );
    }
    assert_eq!(untextured[1].colour, [0.4, 0.5, 0.6]);
    assert_eq!(untextured[2].colour, [0.7, 0.8, 0.9]);
}

#[test]
fn a_look_row_has_the_layout_the_shader_reads() {
    let module = shader_module();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, t)| t.name.as_deref() == Some("SurfaceLook"))
        .expect("the shader declares the struct SurfaceLook");
    let naga::TypeInner::Struct { members, span } = &ty.inner else {
        panic!("SurfaceLook is {:?}, not a struct", ty.inner);
    };

    let offset_of = |name: &str| {
        members
            .iter()
            .find(|m| m.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("SurfaceLook has a member {name}"))
            .offset as usize
    };

    assert_eq!(*span as usize, std::mem::size_of::<LookRow>());
    assert_eq!(std::mem::size_of::<LookRow>(), 32, "32 bytes a look");
    assert_eq!(offset_of("colour"), std::mem::offset_of!(LookRow, colour));
    assert_eq!(offset_of("layer"), std::mem::offset_of!(LookRow, layer));
    assert_eq!(
        offset_of("per_metre"),
        std::mem::offset_of!(LookRow, per_metre)
    );
}

#[test]
fn the_shader_finds_the_look_where_the_instance_carries_it() {
    let module = shader_module();
    let source = main_shader_source();

    let carried = object_type_with_look(0x0003, 0x0102);

    assert_eq!(shader_const(&module, "LOOK_SHIFT"), LOOK_SHIFT);
    assert_eq!(shader_const(&module, "NO_LAYER"), NO_LAYER);
    assert!(
        source.contains("object_type >> LOOK_SHIFT"),
        "the fragment stage reads the look index from the bits above LOOK_SHIFT"
    );
    assert_eq!(
        carried >> LOOK_SHIFT,
        0x0102,
        "the look index is in the high bits"
    );
    assert_eq!(
        carried & ((1 << LOOK_SHIFT) - 1),
        0x0003,
        "the object type is left in the low bits"
    );
}

#[test]
fn the_highest_look_keeps_every_low_bit_of_the_object_type_and_look_zero_changes_nothing() {
    let low_bits = (1u32 << LOOK_SHIFT) - 1;

    for object_type in [0x0000, 0x0001, 0x00ff, 0x0100, 0x01ff, low_bits] {
        let carried = object_type_with_look(object_type, 255);

        assert_eq!(carried & low_bits, object_type, "{object_type:#x} survives");
        assert_eq!(
            carried >> LOOK_SHIFT,
            255,
            "{object_type:#x} carries look 255"
        );
        assert_eq!(
            object_type_with_look(object_type, 0),
            object_type,
            "look 0 leaves {object_type:#x} alone"
        );
    }
}

fn row_bytes(rows: &[LookRow]) -> &[u8] {
    bytemuck::cast_slice::<_, u8>(rows)
}

#[test]
fn an_empty_set_has_no_rows_with_or_without_textures() {
    let looks = SurfaceLooks::default();

    assert!(rows_without_textures(&looks).is_empty());
    assert!(rows(&looks).is_empty());
}

#[test]
fn a_set_with_no_textured_looks_has_the_same_rows_without_textures() {
    let looks = SurfaceLooks::new(BTreeMap::from([
        ("a".to_string(), SurfaceLook::new([0.1, 0.2, 0.3])),
        ("b".to_string(), SurfaceLook::new([0.4, 0.5, 0.6])),
    ]))
    .expect("a valid set");

    let bare = rows_without_textures(&looks);

    assert_eq!(row_bytes(&bare), row_bytes(&rows(&looks)));
}

#[test]
fn a_full_set_of_textured_looks_keeps_all_256_colours_in_name_order_without_layers() {
    let looks = SurfaceLooks::new(
        (0..SurfaceLooks::MAX_LOOKS)
            .map(|i| {
                let shade = i as f32 / 256.0;
                (
                    format!("look_{i:03}"),
                    with_texture([shade, 0.5, 0.25], 7, 1.0),
                )
            })
            .collect(),
    )
    .expect("a full set is valid");

    let bare = rows_without_textures(&looks);

    assert_eq!(bare.len(), 256);
    for (i, row) in bare.iter().enumerate() {
        assert_eq!(row.layer, NO_LAYER, "look {i} has no layer");
        assert_eq!(row.colour, [i as f32 / 256.0, 0.5, 0.25], "look {i}");
    }
}

#[test]
fn the_fallback_of_a_textured_set_has_as_many_rows_and_no_layer_in_any() {
    let looks = SurfaceLooks::new(BTreeMap::from([
        ("a".to_string(), with_texture([0.1, 0.2, 0.3], 1, 2.0)),
        ("b".to_string(), SurfaceLook::new([0.4, 0.5, 0.6])),
        ("c".to_string(), with_texture([0.7, 0.8, 0.9], 2, 3.0)),
    ]))
    .expect("a valid set");

    let bare = rows_without_textures(&looks);

    assert_eq!(bare.len(), rows(&looks).len());
    let layers_in_bytes: Vec<u32> = bytemuck::cast_slice::<LookRow, u32>(&bare)
        .chunks(8)
        .map(|row| row[3])
        .collect();
    assert_eq!(layers_in_bytes, vec![NO_LAYER; 3]);
}
