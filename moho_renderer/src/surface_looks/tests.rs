use super::*;
use moho_render_api::{SurfaceLook, SurfaceTexture};
use std::collections::BTreeMap;
use std::sync::Arc;

fn main_shader() -> naga::Module {
    naga::front::wgsl::parse_str(&crate::pipeline::main_shader_source()).expect("it parses")
}

fn u32_constant(module: &naga::Module, name: &str) -> u32 {
    let (_, constant) = module
        .constants
        .iter()
        .find(|(_, c)| c.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no constant {name}"));
    match module.global_expressions[constant.init] {
        naga::Expression::Literal(naga::Literal::U32(value)) => value,
        ref other => panic!("{name} is {other:?}"),
    }
}

fn textured(shade: u8, metres: f32) -> SurfaceLook {
    let image = Rgba8Image::new([1, 1], vec![[shade; 4]]).expect("one pixel");
    let mut look = SurfaceLook::new([0.5, 1.0, 2.0]);
    look.texture = Some(SurfaceTexture::new(Arc::new(image), metres));
    look
}

#[test]
fn each_textured_look_gets_its_own_layer_and_repeats_every_metres_given() {
    let looks = SurfaceLooks::new(BTreeMap::from([
        ("a".to_owned(), textured(10, 4.0)),
        ("b".to_owned(), SurfaceLook::new([1.0, 0.0, 0.0])),
        ("c".to_owned(), textured(30, 0.5)),
    ]))
    .expect("valid looks");

    let (rows, layers) = rows_and_layers(&looks);

    let seen: Vec<_> = rows.iter().map(|r| (r.layer, r.tiles_per_metre)).collect();
    assert_eq!(seen, [(0, 0.25), (NO_LAYER, 0.0), (1, 2.0)]);
    assert_eq!(rows[0].colour, [0.5, 1.0, 2.0]);
    let shades: Vec<_> = layers.iter().map(|image| image.pixels()[0][0]).collect();
    assert_eq!(shades, [10, 30]);
}

#[test]
fn a_look_row_has_the_layout_the_shader_reads() {
    let module = main_shader();
    let (_, ty) = module
        .types
        .iter()
        .find(|(_, ty)| ty.name.as_deref() == Some("SurfaceLook"))
        .expect("the shader declares SurfaceLook");
    let naga::TypeInner::Struct { members, span } = &ty.inner else {
        panic!("SurfaceLook is not a struct");
    };

    let offsets: Vec<_> = members
        .iter()
        .map(|m| (m.name.as_deref().unwrap_or_default(), m.offset as usize))
        .collect();

    assert_eq!(*span as usize, size_of::<SurfaceLookGpu>());
    assert_eq!(
        offsets,
        [
            ("colour", std::mem::offset_of!(SurfaceLookGpu, colour)),
            (
                "tiles_per_metre",
                std::mem::offset_of!(SurfaceLookGpu, tiles_per_metre)
            ),
            ("layer", std::mem::offset_of!(SurfaceLookGpu, layer)),
        ]
    );
}

#[test]
fn the_shader_finds_the_look_where_the_instance_carries_it() {
    let module = main_shader();
    assert_eq!(u32_constant(&module, "LOOK_SHIFT"), LOOK_SHIFT);
    assert_eq!(u32_constant(&module, "NO_LAYER"), NO_LAYER);

    let mut instance: InstanceGpu = bytemuck::Zeroable::zeroed();
    instance.object_type = crate::gpu_types::OBJECT_FADES;
    let marked = with_look(instance, SurfaceLooks::MAX_LOOKS as u32 - 1);

    assert_eq!(marked.object_type >> LOOK_SHIFT, 255);
    assert_eq!(marked.object_type & 0xffff, instance.object_type);
}
