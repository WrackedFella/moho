//! How the shader lays a texture on a surface: the shader's own `look_weights` and
//! `look_position`, run on the CPU.

#[path = "support/wgsl_eval.rs"]
mod wgsl_eval;

use glam::Vec3;
use proptest::prelude::*;
use wgsl_eval::{Value, WgslEval};

/// The main shader, parsed once: a property test calls it for every case.
fn shader() -> &'static WgslEval {
    static SHADER: std::sync::OnceLock<WgslEval> = std::sync::OnceLock::new();
    SHADER.get_or_init(|| WgslEval::parse(&moho_renderer::pipeline::main_shader_source()))
}

/// The share of the x, y and z projections for `normal`.
fn weights(eval: &WgslEval, normal: Vec3) -> [f32; 3] {
    let value = eval.call("look_weights", &[Value::floats(&normal.to_array())]);
    value
        .as_floats()
        .try_into()
        .expect("look_weights gives three")
}

/// Where world position `p` falls on the plane of projection `axis`, in metres.
fn position(eval: &WgslEval, axis: u32, p: Vec3) -> [f32; 2] {
    let value = eval.call(
        "look_position",
        &[Value::Uint(axis), Value::floats(&p.to_array())],
    );
    value
        .as_floats()
        .try_into()
        .expect("look_position gives two")
}

/// The projection that carries most of `normal`.
fn dominant_axis(eval: &WgslEval, normal: Vec3) -> u32 {
    let w = weights(eval, normal);
    let mut best = 0;
    for axis in 1..3 {
        if w[axis] > w[best] {
            best = axis;
        }
    }
    best as u32
}

/// Where a step of `step` from `from` moves the texture position on `axis`.
fn moved(eval: &WgslEval, axis: u32, from: Vec3, step: Vec3) -> [f32; 2] {
    let (a, b) = (
        position(eval, axis, from),
        position(eval, axis, from + step),
    );
    [b[0] - a[0], b[1] - a[1]]
}

fn assert_close(actual: &[f32], expected: &[f32], context: &str) {
    for (a, e) in actual.iter().zip(expected) {
        assert!(
            (a - e).abs() < 1e-4,
            "{context}: {actual:?} is not {expected:?}"
        );
    }
}

fn unit_normal() -> impl Strategy<Value = Vec3> {
    (-1.0f32..1.0, -1.0f32..1.0, -1.0f32..1.0)
        .prop_filter("not near zero", |(x, y, z)| x * x + y * y + z * z > 0.05)
        .prop_map(|(x, y, z)| Vec3::new(x, y, z).normalize())
}

#[test]
fn a_texture_is_laid_from_world_position_and_no_mesh_coordinates() {
    let eval = shader();
    let p = Vec3::new(3.0, -2.0, 5.0);
    let shift = Vec3::new(-7.0, 11.0, 13.0);

    let by_axis = [0, 1, 2].map(|axis| position(eval, axis, p));

    assert_eq!(
        eval.arity("look_position"),
        2,
        "an axis and a world position, nothing else"
    );
    assert_eq!(
        by_axis,
        [[5.0, 2.0], [3.0, 5.0], [3.0, 2.0]],
        "x: (z, -y), y: (x, z), z: (x, -y)"
    );
    for axis in 0..3 {
        let here = position(eval, axis, p);
        let there = position(eval, axis, p + shift);
        let origin = position(eval, axis, Vec3::ZERO);
        let shifted = position(eval, axis, shift);
        assert_close(
            &[there[0] - here[0], there[1] - here[1]],
            &[shifted[0] - origin[0], shifted[1] - origin[1]],
            "a world-space move moves the texture the same from any point, so two meshes agree",
        );
    }
}

proptest! {
    #[test]
    fn points_one_texture_apart_on_a_floor_fall_on_the_same_place(
        x in -500.0f32..500.0,
        y in -500.0f32..500.0,
        z in -500.0f32..500.0,
        metres in 0.5f32..16.0,
        repeats in 1i32..8,
        along_x in any::<bool>(),
    ) {
        let eval = shader();
        let floor = Vec3::Y;
        let axis = dominant_axis(eval,floor);
        let from = Vec3::new(x, y, z);
        let along = if along_x { Vec3::X } else { Vec3::Z };

        let step = moved(eval,axis, from, along * metres * repeats as f32);

        let in_texture = [step[0] / metres, step[1] / metres];
        for component in in_texture {
            prop_assert!((component - component.round()).abs() < 1e-3, "{in_texture:?}");
        }
        prop_assert!(
            (in_texture[0].abs() + in_texture[1].abs() - repeats as f32).abs() < 1e-3,
            "the texture repeated {repeats} times along the floor, moved {in_texture:?}"
        );
    }
}

#[test]
fn a_floor_and_a_wall_in_each_direction_read_one_undistorted_projection() {
    let eval = shader();
    let faces = [
        (Vec3::Y, [0.0, 1.0, 0.0], 1),
        (Vec3::NEG_Y, [0.0, 1.0, 0.0], 1),
        (Vec3::X, [1.0, 0.0, 0.0], 0),
        (Vec3::NEG_X, [1.0, 0.0, 0.0], 0),
        (Vec3::Z, [0.0, 0.0, 1.0], 2),
        (Vec3::NEG_Z, [0.0, 0.0, 1.0], 2),
    ];

    for (normal, expected, axis) in faces {
        let in_plane = [Vec3::X, Vec3::Y, Vec3::Z]
            .into_iter()
            .filter(|e| e.dot(normal) == 0.0)
            .collect::<Vec<_>>();
        let from = Vec3::new(1.5, -2.5, 4.0);

        let w = weights(eval, normal);
        let (a, b) = (
            moved(eval, axis, from, in_plane[0]),
            moved(eval, axis, from, in_plane[1]),
        );

        assert_close(&w, &expected, &format!("weights of {normal:?}"));
        assert_eq!(dominant_axis(eval, normal), axis, "{normal:?}");
        assert_close(
            &[a[0] * a[0] + a[1] * a[1]],
            &[1.0],
            "a metre along the face is a metre of texture",
        );
        assert_close(
            &[b[0] * b[0] + b[1] * b[1]],
            &[1.0],
            "and along the other direction",
        );
        assert_close(
            &[a[0] * b[0] + a[1] * b[1]],
            &[0.0],
            "the two directions stay at right angles",
        );
    }
}

#[test]
fn floor_turns_into_wall_between_thirty_and_sixty_degrees() {
    let eval = shader();
    let tilted = |degrees: f32| {
        let (sin, cos) = degrees.to_radians().sin_cos();
        weights(eval, Vec3::new(sin, cos, 0.0))
    };

    let floor: Vec<[f32; 3]> = [0.0, 15.0, 29.9].map(tilted).to_vec();
    let wall: Vec<[f32; 3]> = [60.1, 75.0, 90.0].map(tilted).to_vec();
    let between: Vec<[f32; 3]> = [32.0, 40.0, 45.0, 50.0, 58.0].map(tilted).to_vec();

    for w in floor {
        assert_close(
            &w,
            &[0.0, 1.0, 0.0],
            "under thirty degrees reads the floor alone",
        );
    }
    for w in wall {
        assert_close(
            &w,
            &[1.0, 0.0, 0.0],
            "over sixty degrees reads the wall alone",
        );
    }
    for pair in between.windows(2) {
        assert!(pair[1][0] > pair[0][0], "the wall share grows: {pair:?}");
        assert!(pair[1][1] < pair[0][1], "the floor share shrinks: {pair:?}");
    }
    assert!(
        between.iter().all(|w| w[0] > 0.0 && w[1] > 0.0),
        "both are read in between"
    );
    assert_close(
        &between[2][..2],
        &[0.5, 0.5],
        "at forty-five degrees they share evenly",
    );
}

proptest! {
    #[test]
    fn the_projections_always_share_out_to_one(normal in unit_normal()) {
        let eval = shader();

        let w = weights(eval,normal);

        prop_assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{w:?} for {normal:?}");
        prop_assert!(w.iter().all(|share| *share >= 0.0), "{w:?} for {normal:?}");
    }

    #[test]
    fn a_texture_is_never_stretched_past_root_three(normal in unit_normal()) {
        let eval = shader();
        let axis = dominant_axis(eval,normal);
        let helper = if normal.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let first = normal.cross(helper).normalize();
        let second = normal.cross(first);

        let (a, b) = (
            moved(eval,axis, Vec3::ZERO, first),
            moved(eval,axis, Vec3::ZERO, second),
        );

        // The smallest singular value of the 2x2 map from the surface to the texture.
        let (aa, ab, bb) = (
            a[0] * a[0] + a[1] * a[1],
            a[0] * b[0] + a[1] * b[1],
            b[0] * b[0] + b[1] * b[1],
        );
        let (trace, det) = (aa + bb, aa * bb - ab * ab);
        let smallest = ((trace - (trace * trace - 4.0 * det).max(0.0).sqrt()) / 2.0).max(0.0).sqrt();
        let stretch = 1.0 / smallest;
        prop_assert!(stretch <= 3.0f32.sqrt() + 1e-3, "stretched {stretch} times for {normal:?}");
    }
}

#[test]
fn walls_show_the_texture_upright() {
    let eval = shader();
    let walls = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Z,
        Vec3::NEG_Z,
        Vec3::new(20f32.to_radians().cos(), 20f32.to_radians().sin(), 0.0),
        Vec3::new(0.0, 20f32.to_radians().sin(), -20f32.to_radians().cos()),
    ];

    for wall in walls {
        let axis = dominant_axis(eval, wall);
        let sideways = if axis == 0 { Vec3::Z } else { Vec3::X };

        let up = moved(eval, axis, Vec3::new(1.0, 2.0, 3.0), Vec3::Y);
        let across = moved(eval, axis, Vec3::new(1.0, 2.0, 3.0), sideways);

        assert_ne!(axis, 1, "a wall is not read from above: {wall:?}");
        assert_close(
            &up,
            &[0.0, -1.0],
            "up the wall is up the texture, with no sideways drift",
        );
        assert_close(
            &across,
            &[1.0, 0.0],
            "along the wall runs along the texture, with no height drift",
        );
    }
}

#[test]
fn the_evaluator_runs_the_maths_the_shader_uses() {
    let eval = WgslEval::parse(
        "fn weights(normal: vec3<f32>) -> vec3<f32> {
            let facing = max(abs(normal) - vec3<f32>(0.5), vec3<f32>(0.0));
            let squared = facing * facing;
            return squared / (squared.x + squared.y + squared.z);
        }
        fn pick(axis: u32, p: vec3<f32>) -> vec2<f32> {
            var out = vec2<f32>(p.x, p.z);
            out = vec2<f32>(p.x, -p.y);
            return select(out, p.zy, axis == 0u);
        }",
    );

    let weights = eval.call("weights", &[Value::floats(&[0.0, -1.0, 0.0])]);

    assert_eq!(weights.as_floats(), &[0.0, 1.0, 0.0]);
    let even = eval.call("weights", &[Value::floats(&[0.6, 0.6, 0.529])]);
    assert!(even.as_floats().iter().all(|w| *w > 0.0), "{even:?}");
    let p = Value::floats(&[1.0, 2.0, 3.0]);
    let on_x = eval.call("pick", &[Value::Uint(0), p.clone()]);
    let on_y = eval.call("pick", &[Value::Uint(1), p]);
    assert_eq!(on_x.as_floats(), &[3.0, 2.0], "select takes the swizzle");
    assert_eq!(
        on_y.as_floats(),
        &[1.0, -2.0],
        "select takes the stored local"
    );
}

#[test]
#[should_panic(expected = "Sin")]
fn the_evaluator_panics_naming_what_it_cannot_run() {
    let eval = WgslEval::parse("fn f(x: f32) -> f32 { return sin(x); }");

    eval.call("f", &[Value::floats(&[1.0])]);
}

/// The texture position `look_uv` gives, in repeats.
fn uv(eval: &WgslEval, axis: u32, p: Vec3, per_metre: f32) -> [f32; 2] {
    let value = eval.call(
        "look_uv",
        &[
            Value::Uint(axis),
            Value::floats(&p.to_array()),
            Value::floats(&[per_metre]),
        ],
    );
    value.as_floats().try_into().expect("look_uv gives two")
}

#[test]
fn a_look_covering_four_metres_repeats_once_every_four_metres_on_a_floor() {
    let eval = shader();
    let floor = dominant_axis(eval, Vec3::Y);
    let per_metre = 0.25;
    let from = Vec3::new(3.0, 1.0, 5.0);

    let start = uv(eval, floor, from, per_metre);
    let along_x = uv(eval, floor, from + Vec3::new(4.0, 0.0, 0.0), per_metre);
    let along_z = uv(eval, floor, from + Vec3::new(0.0, 0.0, 4.0), per_metre);
    let eight_metres = uv(eval, floor, Vec3::new(8.0, 0.0, 0.0), per_metre);

    assert_eq!(
        [along_x[0] - start[0], along_x[1] - start[1]],
        [1.0, 0.0],
        "four metres along x is exactly one repeat"
    );
    assert_eq!(
        [along_z[0] - start[0], along_z[1] - start[1]],
        [0.0, 1.0],
        "four metres along z is exactly one repeat"
    );
    assert_eq!(eight_metres, [2.0, 0.0], "per_metre multiplies the metres");
}
