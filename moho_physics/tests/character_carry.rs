//! A game carries a character along a path of its own by putting a velocity in the tick's
//! command, using only the public API (ADR-0051).
//!
//! The tick loop is fixed: queue the tick's effects, `move_character`, then
//! `PhysicsWorld::step`. The game's move lives on the test's side, as a tick index and a path.

use glam::Vec3;
use moho_physics::{
    CharacterBody, CharacterCommand, CharacterEffect, CharacterHandle, CharacterRecord,
    CharacterSpawn, CharacterState, HitTag, Hull, HullShape, Impact, Lean, MoveSettings,
    PhysicsWorld, Stance, Stature,
};
use moho_render_api::{WorldMesh, WorldMeshId};
use proptest::prelude::*;

const DT: f32 = 1.0 / 60.0;
const FLOOR_TAG: HitTag = HitTag(1);
const WALL_TAG: HitTag = HitTag(7);
/// The hull radius of every body here.
const RADIUS: f32 = 0.3;
/// How far the test lets the float sums of a path drift from the ideal, metres.
const NEAR: f32 = 1e-3;

/// Searchlight-like tuning; gravity, friction and acceleration all act on an uncarried tick.
fn settings() -> MoveSettings {
    MoveSettings {
        max_speed: 5.0,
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

/// The searchlight-sized capsule that can also crouch to a 1.1 m capsule.
fn crouching_body() -> CharacterBody {
    let capsule = |length, eye_height| Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: RADIUS,
            length,
        },
        eye_height,
    };
    CharacterBody {
        standing: capsule(1.83, 1.63),
        crouched: Some(capsule(1.1, 0.95)),
        prone: None,
        lean: Lean::default(),
    }
}

fn mesh(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> WorldMesh {
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[0.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        indices,
    )
    .expect("the fixed test meshes are well formed")
}

/// A level floor at y = 0, 80 m on a side.
fn floor() -> WorldMesh {
    mesh(
        vec![
            [-40.0, 0.0, -40.0],
            [40.0, 0.0, -40.0],
            [40.0, 0.0, 40.0],
            [-40.0, 0.0, 40.0],
        ],
        vec![0, 2, 1, 0, 3, 2],
    )
}

/// A closed box from `low` to `high`.
fn block(low: Vec3, high: Vec3) -> WorldMesh {
    let corner = |x: f32, y: f32, z: f32| [x, y, z];
    mesh(
        vec![
            corner(low.x, low.y, low.z),
            corner(high.x, low.y, low.z),
            corner(high.x, high.y, low.z),
            corner(low.x, high.y, low.z),
            corner(low.x, low.y, high.z),
            corner(high.x, low.y, high.z),
            corner(high.x, high.y, high.z),
            corner(low.x, high.y, high.z),
        ],
        vec![
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 3, 7, 6, 3, 6, 2, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6,
            5, 0, 1, 5, 0, 5, 4,
        ],
    )
}

fn world_with_floor() -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(0), &floor(), FLOOR_TAG);
    world
}

fn spawn(body: CharacterBody, position: Vec3) -> CharacterSpawn {
    CharacterSpawn {
        position,
        yaw: 0.0,
        pitch: 0.0,
        body,
    }
}

fn state(world: &PhysicsWorld, handle: CharacterHandle) -> CharacterState {
    world.character(handle).expect("the character is live")
}

fn carrying(velocity: Vec3) -> CharacterCommand {
    CharacterCommand {
        carry: Some(velocity),
        ..CharacterCommand::default()
    }
}

/// One tick for one character: its move, then the world's step.
fn tick(
    world: &mut PhysicsWorld,
    handle: CharacterHandle,
    command: &CharacterCommand,
) -> Vec<Impact> {
    let impacts = world
        .move_character(handle, command, &settings(), DT)
        .expect("the character is live");
    world.step(DT);
    impacts
}

/// A world with a floor and a character settled on it at the origin.
fn standing_world() -> (PhysicsWorld, CharacterHandle) {
    let mut world = world_with_floor();
    let handle = world.add_character(Vec3::new(0.0, 1.2, 0.0));
    for _ in 0..60 {
        tick(&mut world, handle, &CharacterCommand::default());
    }
    assert!(
        state(&world, handle).grounded,
        "the setup stands on the floor"
    );
    (world, handle)
}

/// A world with no geometry and a character hanging in it at `position`.
fn open_air(position: Vec3) -> (PhysicsWorld, CharacterHandle) {
    let mut world = PhysicsWorld::new();
    let handle = world.add_character(position);
    (world, handle)
}

#[track_caller]
fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32, what: &str) {
    assert!(
        actual.distance(expected) <= tolerance,
        "{what}: {actual} is not within {tolerance} of {expected}"
    );
}

#[test]
fn a_character_carried_at_no_speed_holds_still_under_every_input_and_still_looks_around() {
    let start = Vec3::new(0.0, 3.2, 0.0);
    let (mut world, handle) = open_air(start);
    world.set_world_mesh(WorldMeshId(0), &floor(), FLOOR_TAG);
    let everything_held = CharacterCommand {
        forward: 1.0,
        right: 1.0,
        jump: true,
        yaw_delta: 0.01,
        pitch_delta: 0.002,
        lean: 1.0,
        carry: Some(Vec3::ZERO),
        ..CharacterCommand::default()
    };

    for step in 0..600 {
        tick(&mut world, handle, &everything_held);

        let after = state(&world, handle);
        assert_eq!(after.position, start, "tick {step}: the character moved");
        assert_eq!(after.velocity, Vec3::ZERO, "tick {step}: it gained a speed");
        if step >= 6 {
            assert_eq!(after.lean, 1.0, "tick {step}: the lean did not run");
        }
        if step == 9 {
            assert!(
                (after.yaw - 0.1).abs() < 1e-4 && (after.pitch - 0.02).abs() < 1e-4,
                "tick 9: the view is at yaw {} pitch {}, not the 0.1 and 0.02 turned",
                after.yaw,
                after.pitch
            );
        }
    }

    let after = state(&world, handle);
    assert!(
        (after.pitch - 1.2).abs() < 1e-3,
        "the view looked up to {}, not the 1.2 asked over 10 s",
        after.pitch
    );
}

#[test]
fn a_carried_character_rises_at_the_speed_it_is_given() {
    let (mut world, handle) = standing_world();
    let start = state(&world, handle);
    let up = Vec3::new(0.0, 1.5, 0.0);

    for step in 0..60 {
        tick(&mut world, handle, &carrying(up));

        let after = state(&world, handle);
        assert_near(
            after.position,
            start.position + up * (DT * (step + 1) as f32),
            NEAR,
            &format!("tick {step}"),
        );
    }

    let after = state(&world, handle);
    assert_near(
        after.position,
        start.position + Vec3::new(0.0, 1.5, 0.0),
        NEAR,
        "after 1 s",
    );
    assert_near(
        after.velocity,
        up,
        1e-4,
        "the carried speed is the character's",
    );
    assert!(!after.grounded, "a character 1.5 m up stands on nothing");
}

#[test]
fn a_carry_forward_faster_than_up_leaves_the_floor_on_its_first_tick() {
    let (mut world, handle) = standing_world();
    let start = state(&world, handle).position;
    let path = Vec3::new(0.0, 3.4, 8.0);

    for step in 0..30 {
        tick(&mut world, handle, &carrying(path));

        let after = state(&world, handle);
        assert_near(
            after.position,
            start + path * (DT * (step + 1) as f32),
            NEAR,
            &format!("tick {step}"),
        );
        assert!(!after.grounded, "tick {step}: the floor pulled it back");
    }
}

/// Carries a character 30 m/s along +Z for 30 ticks, and returns the impacts it took, each
/// tick's position having stayed short of `furthest_z`.
fn carry_into_the_way(
    world: &mut PhysicsWorld,
    handle: CharacterHandle,
    furthest_z: f32,
) -> Vec<Impact> {
    let mut impacts = Vec::new();
    for step in 0..30 {
        impacts.extend(tick(world, handle, &carrying(Vec3::new(0.0, 0.0, 30.0))));

        let z = state(world, handle).position.z;
        assert!(
            z <= furthest_z + NEAR,
            "tick {step}: the character is at z={z}, through what stops it at {furthest_z}"
        );
    }
    let z = state(world, handle).position.z;
    assert!(
        z >= furthest_z - 0.1,
        "the character stopped at z={z}, short of what stops it at {furthest_z}"
    );
    impacts
}

fn faces_back_along_the_carry(impacts: &[Impact]) -> Vec<&Impact> {
    impacts.iter().filter(|hit| hit.normal.z < -0.5).collect()
}

#[test]
fn a_carried_character_stops_at_what_it_meets_and_reports_it() {
    // A wall 10 cm thick, its near face at z = 5.
    let (mut world, handle) = standing_world();
    let wall = block(Vec3::new(-5.0, 0.0, 5.0), Vec3::new(5.0, 6.0, 5.1));
    world.set_world_mesh(WorldMeshId(1), &wall, WALL_TAG);

    let impacts = carry_into_the_way(&mut world, handle, 5.0 - RADIUS);

    let hits = faces_back_along_the_carry(&impacts);
    assert!(
        hits.iter()
            .any(|hit| world.collider_tag(hit.collider) == Some(WALL_TAG)),
        "no impact names the wall: {impacts:?}"
    );
    let speed = state(&world, handle).velocity.z;
    assert!(speed.abs() < 0.1, "the wall left it {speed} m/s into it");
}

#[test]
fn a_carried_character_stops_at_what_it_meets_and_reports_it_another_character() {
    let (mut world, handle) = standing_world();
    let other = world.add_character(Vec3::new(0.0, 1.2, 5.0));
    for _ in 0..60 {
        tick(&mut world, other, &CharacterCommand::default());
    }
    let other_before = state(&world, other);

    let impacts = carry_into_the_way(&mut world, handle, 5.0 - 2.0 * RADIUS);

    let hits = faces_back_along_the_carry(&impacts);
    assert!(
        hits.iter()
            .any(|hit| world.collider_tag(hit.collider).is_none()),
        "no impact names the other character's hull: {impacts:?}"
    );
    let speed = state(&world, handle).velocity.z;
    assert!(speed.abs() < 0.1, "the other left it {speed} m/s into it");
    assert_eq!(state(&world, other), other_before, "the other was moved");
}

/// A low block across the floor at z in [2, 3], `height` tall.
fn low_block_world(height: f32) -> (PhysicsWorld, CharacterHandle) {
    let (mut world, handle) = standing_world();
    let block = block(Vec3::new(-5.0, 0.0, 2.0), Vec3::new(5.0, height, 3.0));
    world.set_world_mesh(WorldMeshId(1), &block, WALL_TAG);
    (world, handle)
}

#[test]
fn a_carry_into_a_low_step_stops_against_it_without_stepping_up() {
    let (mut world, handle) = low_block_world(0.3);
    let rest = state(&world, handle).position.y;

    for step in 0..60 {
        tick(&mut world, handle, &carrying(Vec3::new(0.0, 0.0, 4.0)));

        let after = state(&world, handle);
        // The slide's close-in may lower it by up to 5 cm; a step-up would raise it 0.3 m.
        let rise = after.position.y - rest;
        assert!(
            (-0.05..=NEAR).contains(&rise),
            "tick {step}: the step moved it {rise} m up"
        );
        assert!(
            after.position.z <= 2.0 - RADIUS + NEAR,
            "tick {step}: it is at z={}, on or through the step",
            after.position.z
        );
    }

    let z = state(&world, handle).position.z;
    assert!(
        z >= 2.0 - RADIUS - 0.1,
        "it stopped at z={z}, short of the step"
    );
}

#[test]
fn a_carry_level_off_a_drop_keeps_the_feet_on_the_path() {
    // The floor ends at z = 2; 0.2 m below it lies a second floor.
    let mut world = PhysicsWorld::new();
    let upper = block(Vec3::new(-5.0, -1.0, -5.0), Vec3::new(5.0, 0.0, 2.0));
    let lower = block(Vec3::new(-5.0, -1.2, -5.0), Vec3::new(5.0, -0.2, 8.0));
    world.set_world_mesh(WorldMeshId(0), &upper, FLOOR_TAG);
    world.set_world_mesh(WorldMeshId(1), &lower, FLOOR_TAG);
    let handle = world.add_character(Vec3::new(0.0, 1.2, 0.0));
    for _ in 0..60 {
        tick(&mut world, handle, &CharacterCommand::default());
    }
    let start = state(&world, handle).position;
    let path = Vec3::new(0.0, 0.0, 3.0);

    for step in 0..60 {
        tick(&mut world, handle, &carrying(path));

        let after = state(&world, handle);
        let ideal = start + path * (DT * (step + 1) as f32);
        // The hull's rounded base rolls 7 cm over the lip as the slide closes in on the floor; a
        // snap down the whole 0.2 m drop must fail.
        let drift = after.position.y - ideal.y;
        assert!(
            (-0.1..=NEAR).contains(&drift),
            "tick {step}: the feet are {drift} m off the path"
        );
        assert_near(
            after.position.with_y(ideal.y),
            ideal,
            NEAR,
            &format!("tick {step}"),
        );
    }
}

#[test]
fn a_character_handed_back_in_the_air_falls_with_the_speed_it_had() {
    let (mut world, handle) = open_air(Vec3::new(0.0, 50.0, 0.0));
    let carried = Vec3::new(3.0, 2.0, 0.0);
    let jump_held = CharacterCommand {
        jump: true,
        ..CharacterCommand::default()
    };
    for _ in 0..10 {
        tick(
            &mut world,
            handle,
            &CharacterCommand {
                carry: Some(carried),
                ..jump_held
            },
        );
    }
    let before = state(&world, handle);
    assert_near(
        before.velocity,
        carried,
        1e-4,
        "the carried speed is its own",
    );

    tick(&mut world, handle, &jump_held);

    let after = state(&world, handle);
    assert_near(
        after.velocity,
        Vec3::new(3.0, 2.0 - 18.0 * DT, 0.0),
        1e-3,
        "one tick after the hand-back",
    );
    assert_near(
        after.position - before.position,
        Vec3::new(3.0 * DT, (2.0 - 9.0 * DT) * DT, 0.0),
        1e-4,
        "the tick's move",
    );
    for _ in 0..20 {
        tick(&mut world, handle, &jump_held);
    }
    let later = state(&world, handle);
    assert_near(
        later.velocity,
        Vec3::new(3.0, 2.0 - 18.0 * 21.0 * DT, 0.0),
        1e-2,
        "21 ticks after the hand-back",
    );
}

#[test]
fn a_jump_held_through_a_carry_does_not_jump_at_its_end() {
    let (mut world, handle) = standing_world();
    let rest = state(&world, handle).position.y;
    let along = Vec3::new(2.0, 0.0, 0.0);
    let jump_held = CharacterCommand {
        jump: true,
        ..CharacterCommand::default()
    };
    for step in 0..30 {
        tick(
            &mut world,
            handle,
            &CharacterCommand {
                carry: Some(along),
                ..jump_held
            },
        );

        let after = state(&world, handle);
        assert!(
            (after.position.y - rest).abs() < NEAR,
            "carried tick {step}: the character jumped to y={}",
            after.position.y
        );
    }
    let carried = state(&world, handle);
    assert!(
        carried.grounded,
        "a character carried over the floor still reports it"
    );
    assert!(carried.jump_held, "the held jump was not recorded");

    tick(&mut world, handle, &jump_held);

    let walked = state(&world, handle);
    assert!(walked.grounded, "the character left the floor");
    assert_near(
        walked.velocity,
        Vec3::new(2.0 * (1.0 - 10.0 * DT), 0.0, 0.0),
        1e-3,
        "the first walked tick keeps the speed, less friction",
    );
    for step in 0..5 {
        tick(&mut world, handle, &jump_held);

        let after = state(&world, handle);
        assert!(
            (after.position.y - rest).abs() < NEAR && after.velocity.y.abs() < NEAR,
            "walked tick {step}: the held jump fired, y={} vy={}",
            after.position.y,
            after.velocity.y
        );
    }
}

#[test]
fn a_stance_change_while_carried_keeps_the_feet_on_the_path_and_the_eye_continuous() {
    let body = crouching_body();
    let mut world = PhysicsWorld::new();
    let handle = world.add_character(spawn(body, Vec3::new(0.0, 10.0, 0.0)));
    let feet_of = |at: &CharacterState| at.position - Vec3::Y * body.centre_above_feet(at.stance);
    let first = state(&world, handle);
    let start_feet = feet_of(&first);
    let path = Vec3::new(0.0, 1.0, 1.0);
    let mut eye_height = first.eye_position().y;
    let mut crouched = false;

    for step in 0..40 {
        let before = state(&world, handle);
        let target = start_feet + path * (DT * (step + 1) as f32);
        let command = CharacterCommand {
            stance: if step < 20 {
                Stance::Crouch
            } else {
                Stance::Stand
            },
            carry: Some((target - feet_of(&before)) / DT),
            ..CharacterCommand::default()
        };

        tick(&mut world, handle, &command);

        let after = state(&world, handle);
        assert_near(
            feet_of(&after),
            target,
            NEAR,
            &format!("tick {step}: the feet"),
        );
        let eye = after.eye_position().y;
        let leg = (1.63 - 0.95) / 12.0;
        assert!(
            (eye - eye_height).abs() <= path.y * DT + leg + NEAR,
            "tick {step}: the eye went from {eye_height} to {eye}"
        );
        eye_height = eye;
        crouched |= after.stance == Stance::Crouch;
    }

    assert!(crouched, "the character never crouched");
    assert_eq!(state(&world, handle).stance, Stance::Stand);
}

#[test]
fn a_queued_knockback_does_not_move_a_carried_character() {
    let start = Vec3::new(0.0, 20.0, 0.0);
    let (mut world, handle) = open_air(start);

    for step in 0..20 {
        if step == 3 || step == 9 {
            world
                .queue_effect(
                    handle,
                    CharacterEffect::AddVelocity(Vec3::new(0.0, 30.0, 30.0)),
                )
                .expect("the character is live");
        }
        if step == 6 || step == 9 {
            world
                .queue_effect(
                    handle,
                    CharacterEffect::SetVelocity(Vec3::new(10.0, 10.0, 10.0)),
                )
                .expect("the character is live");
        }

        tick(&mut world, handle, &carrying(Vec3::ZERO));

        let after = state(&world, handle);
        assert_eq!(after.position, start, "tick {step}: the knockback moved it");
        assert_eq!(
            after.velocity,
            Vec3::ZERO,
            "tick {step}: it kept the knockback"
        );
    }
}

#[test]
fn a_character_carried_down_onto_the_floor_reports_grounded() {
    let mut world = world_with_floor();
    let handle = world.add_character(Vec3::new(0.0, 3.0, 0.0));
    let rest = {
        let (settled, at) = standing_world();
        state(&settled, at).position.y
    };
    let down = Vec3::new(0.0, -3.0, 0.0);

    for _ in 0..10 {
        tick(&mut world, handle, &carrying(down));
    }

    let after = state(&world, handle);
    assert_near(
        after.position,
        Vec3::new(0.0, 3.0 - 0.5, 0.0),
        NEAR,
        "10 ticks down, as carried and not as dropped",
    );
    assert!(!after.grounded, "a character 1.3 m up stands on nothing");
    for step in 10..45 {
        tick(&mut world, handle, &carrying(down));

        let after = state(&world, handle);
        assert!(
            after.position.y >= rest - NEAR,
            "tick {step}: the character went through the floor to y={}",
            after.position.y
        );
    }
    let after = state(&world, handle);
    assert!(
        after.grounded,
        "the character arrived and does not report the floor"
    );
    assert!(
        (after.position.y - rest).abs() < 1e-2,
        "the character ended at y={}, not the standing {rest}",
        after.position.y
    );
}

proptest! {
    #[test]
    fn a_carry_ignores_gravity_friction_and_acceleration(
        tuning in (
            0.0f32..30.0,
            0.0f32..200.0,
            0.0f32..30.0,
            0.0f32..10.0,
            0.0f32..100.0,
            0.0f32..30.0,
            proptest::option::of(0.0f32..60.0),
            0.0f32..20.0,
        ),
        carry in (-12.0f32..12.0, -12.0f32..12.0, -12.0f32..12.0),
        wish in (-1.0f32..1.0, -1.0f32..1.0, any::<bool>()),
        on_the_floor in any::<bool>(),
    ) {
        let (max_speed, ground_accel, friction, stop_speed, air_accel, air_speed_cap, gravity, jump_speed) = tuning;
        let settings = MoveSettings {
            max_speed,
            ground_accel,
            friction,
            stop_speed,
            air_accel,
            air_speed_cap,
            gravity,
            jump_speed,
            ..settings()
        };
        // From the floor, a carry only goes level or up, as a vault or a ladder does.
        let carry = Vec3::new(carry.0, if on_the_floor { carry.1.abs() } else { carry.1 }, carry.2);
        let (mut world, handle) = if on_the_floor {
            standing_world()
        } else {
            open_air(Vec3::new(0.0, 50.0, 0.0))
        };
        let start = state(&world, handle).position;
        let command = CharacterCommand {
            forward: wish.0,
            right: wish.1,
            jump: wish.2,
            carry: Some(carry),
            ..CharacterCommand::default()
        };

        for step in 0..20 {
            world.move_character(handle, &command, &settings, DT).expect("the character is live");
            world.step(DT);

            let after = state(&world, handle);
            let ideal = start + carry * (DT * (step + 1) as f32);
            prop_assert!(
                after.position.distance(ideal) <= NEAR,
                "tick {}: at {} and not {}", step, after.position, ideal
            );
            prop_assert!(
                after.velocity.distance(carry) <= 1e-3,
                "tick {}: at {} m/s and not {}", step, after.velocity, carry
            );
        }
    }
}

#[test]
fn a_carry_that_is_not_finite_is_reset_and_one_too_fast_is_clamped() {
    let (mut world, handle) = open_air(Vec3::new(0.0, 50.0, 0.0));
    let start = state(&world, handle).position;

    tick(
        &mut world,
        handle,
        &carrying(Vec3::new(f32::NAN, 1.0, f32::INFINITY)),
    );

    let reset = state(&world, handle);
    assert_near(
        reset.velocity,
        Vec3::new(0.0, 1.0, 0.0),
        1e-4,
        "a non-finite carry",
    );
    assert_near(
        reset.position,
        start + Vec3::new(0.0, DT, 0.0),
        1e-4,
        "its move",
    );

    tick(&mut world, handle, &carrying(Vec3::new(0.0, 500.0, 0.0)));

    let clamped = state(&world, handle);
    assert_near(
        clamped.velocity,
        Vec3::new(0.0, 90.0, 0.0),
        1e-3,
        "a carry of 500 m/s",
    );
    assert_near(
        clamped.position,
        reset.position + Vec3::new(0.0, 90.0 * DT, 0.0),
        1e-3,
        "its move",
    );
}

#[test]
fn a_teleport_applies_before_the_carry() {
    let (mut world, handle) = standing_world();
    let there = Vec3::new(5.0, 10.0, 5.0);
    world
        .queue_effect(
            handle,
            CharacterEffect::Teleport {
                position: there,
                keep_velocity: false,
            },
        )
        .expect("the character is live");

    tick(&mut world, handle, &carrying(Vec3::new(0.0, 1.0, 0.0)));

    let after = state(&world, handle);
    assert_near(
        after.position,
        there + Vec3::new(0.0, DT, 0.0),
        1e-4,
        "the carried move",
    );
    assert_near(
        after.velocity,
        Vec3::new(0.0, 1.0, 0.0),
        1e-4,
        "the carried speed",
    );
    assert!(!after.grounded, "a teleported character is in the air");
}

/// Ticks a vault lasts carried, and how many walked ticks follow it.
const VAULT_TICKS: usize = 42;
const AFTER_TICKS: usize = 20;
/// Where the vault's path starts, on the floor before the block.
const VAULT_FROM: Vec3 = Vec3::new(0.0, 0.0, -1.0);
/// Where the vault's path ends, beyond the block.
const VAULT_LENGTH: f32 = 3.0;
const VAULT_HEIGHT: f32 = 2.0;

/// The world a vault runs in: a floor and a 1 m block.
fn vault_geometry() -> PhysicsWorld {
    let mut world = world_with_floor();
    let block = block(Vec3::new(-3.0, 0.0, 0.0), Vec3::new(3.0, 1.0, 0.6));
    world.set_world_mesh(WorldMeshId(1), &block, WALL_TAG);
    world
}

/// The feet of the vault after `tick` ticks of it: an arc over the block.
fn vault_feet(tick: usize) -> Vec3 {
    let along = tick as f32 / VAULT_TICKS as f32;
    VAULT_FROM
        + Vec3::new(
            0.0,
            VAULT_HEIGHT * 4.0 * along * (1.0 - along),
            VAULT_LENGTH * along,
        )
}

/// The game's command for tick `t` of a vault that crouches part of the way: carried to the
/// next point of the arc, then walked.
fn vault_command(t: usize, at: &CharacterState, body: &CharacterBody) -> CharacterCommand {
    let feet = at.position - Vec3::Y * body.centre_above_feet(at.stance);
    CharacterCommand {
        stance: if (10..30).contains(&t) {
            Stance::Crouch
        } else {
            Stance::Stand
        },
        carry: (t < VAULT_TICKS).then(|| (vault_feet(t + 1) - feet) / DT),
        ..CharacterCommand::default()
    }
}

fn encoded(state: &CharacterState) -> Vec<u8> {
    postcard::to_allocvec(state).expect("a state serialises")
}

#[test]
fn a_vault_restored_at_any_tick_plays_on_bit_for_bit() {
    let body = crouching_body();
    let mut world = vault_geometry();
    let handle = world.add_character(spawn(body, Vec3::new(0.0, 1.2, -1.0)));
    for _ in 0..60 {
        tick(&mut world, handle, &CharacterCommand::default());
    }
    let mut records: Vec<Vec<u8>> = Vec::new();
    let mut reference: Vec<CharacterState> = Vec::new();
    for t in 0..VAULT_TICKS + AFTER_TICKS {
        let record = world
            .character_record(handle)
            .expect("the character is live");
        records.push(postcard::to_allocvec(&record).expect("a record serialises"));
        let command = vault_command(t, &record.state, &body);
        tick(&mut world, handle, &command);
        reference.push(state(&world, handle));
    }
    let highest = reference
        .iter()
        .map(|s| s.position.y)
        .fold(f32::MIN, f32::max);
    assert!(
        highest > 2.5,
        "the vault never went over the block, highest centre {highest}"
    );
    assert!(
        reference.iter().any(|s| s.stance == Stance::Crouch),
        "the vault never crouched"
    );
    let end = reference[VAULT_TICKS - 1].position;
    assert!(end.z > VAULT_FROM.z + 2.9, "the vault ended at z={}", end.z);

    for (saved_at, bytes) in records.iter().enumerate() {
        let record: CharacterRecord = postcard::from_bytes(bytes).expect("the record reads back");
        let mut restored = vault_geometry();
        let handle = restored.restore_character(&record, body);

        for (t, expected) in reference.iter().enumerate().skip(saved_at) {
            let command = vault_command(t, &state(&restored, handle), &body);
            tick(&mut restored, handle, &command);

            assert_eq!(
                encoded(&state(&restored, handle)),
                encoded(expected),
                "saved before tick {saved_at}: tick {t} differs from the run without the save"
            );
        }
    }
}

#[test]
fn a_crouch_asked_on_the_first_carried_tick_keeps_the_feet_on_the_path() {
    let body = crouching_body();
    let mut world = world_with_floor();
    let handle = world.add_character(spawn(body, Vec3::new(0.0, 1.2, 0.0)));
    for _ in 0..60 {
        tick(&mut world, handle, &CharacterCommand::default());
    }
    let feet_of = |at: &CharacterState| at.position - Vec3::Y * body.centre_above_feet(at.stance);
    let first = state(&world, handle);
    assert!(first.grounded, "the setup stands on the floor");
    let start_feet = feet_of(&first);
    let path = Vec3::new(0.0, 1.5, 0.0);
    let leg = (1.63 - 0.95) / 12.0;
    let mut eye_height = first.eye_position().y;

    for step in 0..30 {
        let before = state(&world, handle);
        let target = start_feet + path * (DT * (step + 1) as f32);
        let command = CharacterCommand {
            stance: Stance::Crouch,
            carry: Some((target - feet_of(&before)) / DT),
            ..CharacterCommand::default()
        };

        tick(&mut world, handle, &command);

        let after = state(&world, handle);
        assert_near(
            feet_of(&after),
            target,
            NEAR,
            &format!("tick {step}: the feet"),
        );
        let eye = after.eye_position().y;
        assert!(
            (eye - eye_height).abs() <= path.y * DT + leg + NEAR,
            "tick {step}: the eye went from {eye_height} to {eye}"
        );
        eye_height = eye;
    }

    assert_eq!(state(&world, handle).stance, Stance::Crouch);
}

#[test]
fn a_character_on_the_floor_carried_at_no_speed_stays_and_reports_the_floor() {
    let (mut world, handle) = standing_world();
    let rest = state(&world, handle).position;
    let everything_held = CharacterCommand {
        forward: 1.0,
        right: 1.0,
        jump: true,
        carry: Some(Vec3::ZERO),
        ..CharacterCommand::default()
    };

    for step in 0..120 {
        tick(&mut world, handle, &everything_held);

        let after = state(&world, handle);
        let rise = after.position.y - rest.y;
        assert!(
            (-0.05..=NEAR).contains(&rise),
            "tick {step}: it moved {rise} m up"
        );
        assert!(
            (after.position.x - rest.x).abs() < NEAR && (after.position.z - rest.z).abs() < NEAR,
            "tick {step}: it slid to {}",
            after.position
        );
        assert_eq!(after.velocity, Vec3::ZERO, "tick {step}: it gained a speed");
        assert!(after.grounded, "tick {step}: the floor is not reported");
    }
}

#[test]
fn a_handed_back_character_in_the_air_accelerates_from_its_carried_speed_and_does_not_jump() {
    let (mut world, handle) = open_air(Vec3::new(0.0, 50.0, 0.0));
    let held = CharacterCommand {
        jump: true,
        ..CharacterCommand::default()
    };
    tick(&mut world, handle, &held);
    for _ in 0..5 {
        tick(
            &mut world,
            handle,
            &CharacterCommand {
                carry: Some(Vec3::new(3.0, 2.0, 0.0)),
                ..held
            },
        );
    }

    tick(
        &mut world,
        handle,
        &CharacterCommand {
            forward: 1.0,
            ..held
        },
    );

    let after = state(&world, handle);
    assert_near(
        after.velocity,
        Vec3::new(3.0, 2.0 - 18.0 * DT, 20.0 * DT),
        1e-3,
        "the first free tick: gravity's two halves, and air acceleration along the wish",
    );
}

/// Settle an airborne character in `then`, want `first` for `lead` ticks, then carry it wanting
/// `then` again, checking on every carried tick that the feet keep the path and the eye moves no
/// faster than a leg moves it. Returns the carried tick on which the hull took `then`.
#[track_caller]
fn carried_reversal(first: Stance, lead: usize, then: Stance) -> usize {
    let body = crouching_body();
    let feet_of = |at: &CharacterState| at.position - Vec3::Y * body.centre_above_feet(at.stance);
    let wanting = |stance| CharacterCommand {
        stance,
        ..CharacterCommand::default()
    };
    let mut world = PhysicsWorld::new();
    let handle = world.add_character(spawn(body, Vec3::new(0.0, 30.0, 0.0)));
    for _ in 0..20 {
        tick(&mut world, handle, &wanting(then));
    }
    for _ in 0..lead {
        tick(&mut world, handle, &wanting(first));
    }
    let start_feet = feet_of(&state(&world, handle));
    let path = Vec3::new(0.0, 1.0, 1.0);
    let leg = (1.63 - 0.95) / 12.0;
    let mut taken = None;

    for step in 0..40 {
        let before = state(&world, handle);
        let target = start_feet + path * (DT * (step + 1) as f32);
        let command = CharacterCommand {
            carry: Some((target - feet_of(&before)) / DT),
            ..wanting(then)
        };

        tick(&mut world, handle, &command);

        let after = state(&world, handle);
        assert_near(
            feet_of(&after),
            target,
            NEAR,
            &format!("{lead} ticks in the air, carried tick {step}: the feet"),
        );
        let (from, to) = (before.eye_position().y, after.eye_position().y);
        assert!(
            (to - from).abs() <= path.y * DT + leg + NEAR,
            "{lead} ticks in the air, carried tick {step}: the eye went from {from} to {to}"
        );
        if taken.is_none() && after.stance == then {
            taken = Some(step);
        }
    }

    taken.expect("the character took the wanted stance")
}

#[test]
fn a_stance_leg_begun_in_the_air_finishes_before_a_carried_character_reverses_it() {
    for (first, then) in [
        (Stance::Crouch, Stance::Stand),
        (Stance::Stand, Stance::Crouch),
    ] {
        for lead in 1..=12 {
            let taken = carried_reversal(first, lead, then);

            assert_eq!(
                taken,
                12 - lead,
                "{first:?} for {lead} ticks, then {then:?}"
            );
        }
    }
}

#[test]
fn a_stance_leg_begun_on_a_carried_tick_reverses_at_once() {
    let body = crouching_body();
    let mut world = PhysicsWorld::new();
    let handle = world.add_character(spawn(body, Vec3::new(0.0, 10.0, 0.0)));
    let held = |stance| CharacterCommand {
        stance,
        ..carrying(Vec3::ZERO)
    };
    for _ in 0..3 {
        tick(&mut world, handle, &held(Stance::Crouch));
    }
    assert_eq!(state(&world, handle).stance, Stance::Crouch);

    tick(&mut world, handle, &held(Stance::Stand));

    assert_eq!(state(&world, handle).stance, Stance::Stand);
}
