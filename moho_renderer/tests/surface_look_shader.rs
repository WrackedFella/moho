//! Where a surface look's texture lies, worked out by the shader's own functions.

#[path = "support/wgsl_eval.rs"]
mod wgsl_eval;

use glam::{Vec2, Vec3};
use proptest::prelude::*;
use std::sync::LazyLock;
use wgsl_eval::{Value, call};

static MAIN: LazyLock<naga::Module> = LazyLock::new(|| {
    naga::front::wgsl::parse_str(&moho_renderer::pipeline::main_shader_source())
        .expect("the main shader parses")
});

fn position(axis: u32, p: Vec3) -> Vec2 {
    let args = [Value::U32(axis), Value::F32(p.to_array().to_vec())];
    Vec2::from_slice(call(&MAIN, "look_position", &args).floats())
}

fn weights(normal: Vec3) -> Vec3 {
    let args = [Value::F32(normal.to_array().to_vec())];
    Vec3::from_slice(call(&MAIN, "look_weights", &args).floats())
}

/// A surface tilted `degrees` from flat towards +z.
fn slope(degrees: f32) -> Vec3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    Vec3::new(0.0, cos, sin)
}

fn unit() -> impl Strategy<Value = Vec3> {
    (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
        .prop_map(|(x, y, z)| Vec3::new(x, y, z))
        .prop_filter("long enough to normalise", |v| v.length() > 0.1)
        .prop_map(Vec3::normalize)
}

proptest! {
    #[test]
    fn points_one_texture_apart_on_a_floor_fall_on_the_same_place(
        x in -500.0f32..500.0, z in -500.0f32..500.0, y in -50.0f32..50.0,
    ) {
        let here = position(1, Vec3::new(x, y, z)) / 4.0;
        let along_x = position(1, Vec3::new(x + 4.0, y, z)) / 4.0;
        let along_z = position(1, Vec3::new(x, y, z + 4.0)) / 4.0;

        prop_assert!((along_x - here).abs_diff_eq(Vec2::X, 1e-3), "{here} {along_x}");
        prop_assert!((along_z - here).abs_diff_eq(Vec2::Y, 1e-3), "{here} {along_z}");
    }

    #[test]
    fn the_projections_always_share_out_to_one(normal in unit()) {
        let w = weights(normal);

        prop_assert!((w.element_sum() - 1.0).abs() < 1e-4 && w.min_element() >= 0.0, "{w}");
    }

    #[test]
    fn a_texture_is_never_stretched_past_root_three(normal in unit()) {
        let w = weights(normal);

        for axis in 0..3 {
            prop_assert!(w[axis] == 0.0 || normal[axis].abs() > 0.5);
        }
        let main = normal.abs().max_element();
        prop_assert!(1.0 / main <= 3.0f32.sqrt() + 1e-4);
    }
}

#[test]
fn a_floor_and_a_wall_in_each_direction_read_one_undistorted_projection() {
    for axis in 0..3u32 {
        let normal = Vec3::AXES[axis as usize];

        for facing in [normal, -normal] {
            assert_eq!(weights(facing), normal, "facing {facing}");
        }
        for along in Vec3::AXES.into_iter().filter(|a| *a != normal) {
            let metres = position(axis, along) - position(axis, Vec3::ZERO);
            assert_eq!(metres.length(), 1.0, "axis {axis} along {along}");
        }
    }
}

#[test]
fn floor_turns_into_wall_between_thirty_and_sixty_degrees() {
    assert_eq!(weights(slope(29.0)), Vec3::Y);
    assert_eq!(weights(slope(61.0)), Vec3::Z);
    assert!(weights(slope(45.0)).abs_diff_eq(Vec3::new(0.0, 0.5, 0.5), 1e-3));
    let wall: Vec<f32> = (29..=61).map(|d| weights(slope(d as f32)).z).collect();
    assert!(wall.windows(2).all(|w| w[0] <= w[1]), "{wall:?}");
    assert!(
        wall.windows(2).all(|w| w[1] - w[0] < 0.08),
        "no step: {wall:?}"
    );
}

#[test]
fn walls_show_the_texture_upright() {
    for axis in [0, 2] {
        let down = position(axis, Vec3::NEG_Y) - position(axis, Vec3::ZERO);
        assert_eq!(down, Vec2::Y, "axis {axis}");
    }
}

#[test]
fn a_texture_is_laid_from_world_position_and_no_mesh_coordinates() {
    let (_, shade) = MAIN
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("shade_surface"))
        .expect("the surface entry points share shade_surface");
    let naga::TypeInner::Struct { members, .. } = &MAIN.types[shade.arguments[0].ty].inner else {
        panic!("shade_surface takes the vertex output");
    };

    let read: std::collections::BTreeSet<_> = shade
        .expressions
        .iter()
        .filter_map(|(_, e)| match e {
            naga::Expression::AccessIndex { base, index } => matches!(
                shade.expressions[*base],
                naga::Expression::FunctionArgument(0)
            )
            .then(|| members[*index as usize].name.as_deref()),
            _ => None,
        })
        .flatten()
        .collect();

    assert_eq!(read, ["normal", "object_type", "world_pos"].into());
}
