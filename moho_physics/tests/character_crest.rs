//! A walker holding forward keeps moving over a slight crest in the ground mesh, whatever its
//! starting phase along the walk, using only the public API.
//!
//! The ground is level up to a crest line, then falls away by half a degree. The crest runs
//! obliquely to the walk, so each start crosses it at a different point of its edge.

use glam::Vec3;
use moho_physics::{
    CharacterBody, CharacterCommand, CharacterSpawn, HitTag, Hull, HullShape, Lean, MoveSettings,
    PhysicsWorld, Stature,
};
use moho_render_api::{WorldMesh, WorldMeshId};

const DT: f32 = 1.0 / 60.0;
const GROUND_TAG: HitTag = HitTag(1);
const MAX_SPEED: f32 = 5.0;
/// How far the ground falls away past the crest, degrees.
const FALL_DEGREES: f32 = 0.5;
/// The crest line's angle to the x axis for the capsule, degrees; the walk heads along +z.
///
/// The window where the snapped normal bites is narrow for each hull, so each hull's crest
/// orientation is chosen where it reproduces on the unfixed slide.
const CAPSULE_CREST_DEGREES: f32 = 75.0;
/// The crest line's angle to the x axis for the round cylinder, degrees.
const CYLINDER_CREST_DEGREES: f32 = 60.0;
/// Starting phases tried per hull.
const PHASES: usize = 400;
/// Ticks walked from each start.
const WALK_TICKS: usize = 90;
/// The walk starts this far before the crest, metres, plus its phase.
const RUN_UP: f32 = 2.0;
/// The ground past the crest, metres.
const RUN_OUT: f32 = 20.0;
/// The rounding of the round cylinder's edges, metres.
const ROUNDING: f32 = 0.1;

/// Searchlight-like tuning.
fn settings() -> MoveSettings {
    MoveSettings {
        max_speed: MAX_SPEED,
        ground_accel: 80.0,
        friction: 10.0,
        stop_speed: 1.0,
        air_accel: 20.0,
        air_speed_cap: 1.0,
        gravity: Some(18.0),
        jump_speed: 6.5,
        max_velocity: 90.0,
        autohop: false,
        crouch_ticks: 12,
        prone_ticks: 20,
        lean_ticks: 6,
        push: None,
    }
}

fn body(shape: HullShape) -> CharacterBody {
    CharacterBody {
        standing: Stature {
            hull: Hull {
                shape,
                radius: 0.3,
                length: 1.83,
            },
            eye_height: 1.63,
        },
        crouched: None,
        prone: None,
        lean: Lean::default(),
    }
}

/// Level ground up to a crest line through the origin, then falling away by [`FALL_DEGREES`].
fn crested_ground(crest_degrees: f32) -> WorldMesh {
    let drop = RUN_OUT * FALL_DEGREES.to_radians().tan();
    let (sin, cos) = crest_degrees.to_radians().sin_cos();
    let along = Vec3::new(cos, 0.0, sin);
    let away = Vec3::new(-sin, 0.0, cos);
    let at = |length: f32, distance: f32, height: f32| {
        let point = along * length + away * distance;
        [point.x, height, point.z]
    };
    let positions = vec![
        at(-40.0, -40.0, 0.0),
        at(40.0, -40.0, 0.0),
        at(40.0, 0.0, 0.0),
        at(-40.0, 0.0, 0.0),
        at(40.0, RUN_OUT, -drop),
        at(-40.0, RUN_OUT, -drop),
    ];
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[0.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        vec![0, 2, 1, 0, 3, 2, 3, 4, 2, 3, 5, 4],
    )
    .expect("the fixed crest mesh is well formed")
}

/// Walks one hull across the crest from `phase` metres before the nominal start, and reports
/// the first tick that moved it less than a tenth of a full stride, with how far it moved.
fn first_stall(body: CharacterBody, crest_degrees: f32, phase: f32) -> Option<(usize, f32)> {
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(0), &crested_ground(crest_degrees), GROUND_TAG);
    let handle = world.add_character(CharacterSpawn {
        position: Vec3::new(0.0, 1.2, -RUN_UP - phase),
        yaw: 0.0,
        pitch: 0.0,
        body,
    });
    let idle = CharacterCommand::default();
    for _ in 0..60 {
        world
            .move_character(handle, &idle, &settings(), DT)
            .expect("the character is live");
        world.step(DT);
    }
    let walk = CharacterCommand {
        forward: 1.0,
        ..CharacterCommand::default()
    };
    let least = MAX_SPEED * DT / 10.0;
    let mut before = world.character(handle).expect("live").position;
    for tick in 0..WALK_TICKS {
        world
            .move_character(handle, &walk, &settings(), DT)
            .expect("the character is live");
        world.step(DT);
        let after = world.character(handle).expect("live").position;
        let moved = (after - before).length();
        if moved < least {
            return Some((tick, moved));
        }
        before = after;
    }
    None
}

/// Walks [`PHASES`] starts spread evenly over three strides, each a different offset of the
/// walk's ticks against the crest, and fails naming the first that stalls.
fn assert_never_stalls(body: CharacterBody, crest_degrees: f32, hull: &str) {
    let stride = MAX_SPEED * DT;
    let stalls: Vec<String> = (0..PHASES)
        .filter_map(|index| {
            let phase = 3.0 * stride * index as f32 / PHASES as f32;
            first_stall(body, crest_degrees, phase).map(|(tick, moved)| {
                format!("phase {index} (+{phase:.5} m) at tick {tick}: moved {moved} m")
            })
        })
        .collect();

    assert!(
        stalls.is_empty(),
        "the {hull} stalled on {} of {PHASES} walks over the crest; first: {}",
        stalls.len(),
        stalls.first().map_or("none", String::as_str)
    );
}

#[test]
fn a_capsule_keeps_moving_over_a_slight_crest() {
    assert_never_stalls(body(HullShape::Capsule), CAPSULE_CREST_DEGREES, "capsule");
}

#[test]
fn a_round_cylinder_keeps_moving_over_a_slight_crest() {
    assert_never_stalls(
        body(HullShape::RoundCylinder { rounding: ROUNDING }),
        CYLINDER_CREST_DEGREES,
        "round cylinder",
    );
}
