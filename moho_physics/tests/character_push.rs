//! A walker that walks into a loose object pushes it, using only the public API (ADR-0022,
//! carrying ADR-0014 rule 5).
//!
//! The tick loop is fixed: `move_character` for each walker in creation order, then
//! `PhysicsWorld::step`.

use glam::Vec3;
use moho_physics::{
    CharacterCommand, CharacterHandle, CharacterState, HitTag, Impact, LooseId, LooseShape,
    LooseSpawn, LooseState, MoveSettings, PhysicsWorld, Push,
};
use moho_render_api::{WorldMesh, WorldMeshId};

const DT: f32 = 1.0 / 60.0;
/// The walker's top speed, m/s.
const WALK_SPEED: f32 = 5.0;
/// The test map's push: an 80 kg walker pushing with at most 600 N, shoving up to 1 kg.
const PUSH: Push = Push {
    mass: 80.0,
    max_force: 600.0,
    shove_mass: 1.0,
};

/// Searchlight-like tuning with a 5 m/s top speed.
fn settings(push: Option<Push>) -> MoveSettings {
    MoveSettings {
        max_speed: WALK_SPEED,
        ground_accel: 80.0,
        friction: 10.0,
        stop_speed: 1.0,
        air_accel: 20.0,
        air_speed_cap: 1.0,
        gravity: Some(18.0),
        jump_speed: 6.5,
        max_velocity: 90.0,
        autohop: false,
        crouch_ticks: 0,
        prone_ticks: 0,
        lean_ticks: 0,
        push,
    }
}

/// A level floor at y = 0, 80 m on a side.
fn floor() -> WorldMesh {
    let positions = vec![
        [-40.0, 0.0, -40.0],
        [40.0, 0.0, -40.0],
        [40.0, 0.0, 40.0],
        [-40.0, 0.0, 40.0],
    ];
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[0.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        vec![0, 2, 1, 0, 3, 2],
    )
    .expect("the floor is a well formed mesh")
}

fn world_with_floor() -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(0), &floor(), HitTag(1));
    world
}

/// A cube of side `side` resting on the floor at `x`, `z`.
fn cube(mass: f32, side: f32, x: f32, z: f32) -> LooseSpawn {
    LooseSpawn {
        position: Vec3::new(x, side / 2.0, z),
        ..LooseSpawn::new(
            LooseShape::Box {
                half_extents: Vec3::splat(side / 2.0),
            },
            mass,
        )
    }
}

/// A 0.2 kg can standing on the floor at `x`, `z`.
fn can(x: f32, z: f32) -> LooseSpawn {
    const HALF_HEIGHT: f32 = 0.06;
    LooseSpawn {
        position: Vec3::new(x, HALF_HEIGHT, z),
        ..LooseSpawn::new(
            LooseShape::Cylinder {
                half_height: HALF_HEIGHT,
                radius: 0.035,
            },
            0.2,
        )
    }
}

fn forward() -> CharacterCommand {
    CharacterCommand {
        forward: 1.0,
        ..CharacterCommand::default()
    }
}

/// One tick for one walker: its move, then the world's step.
fn tick(
    world: &mut PhysicsWorld,
    walker: CharacterHandle,
    command: &CharacterCommand,
    push: Option<Push>,
) -> Vec<Impact> {
    let impacts = world
        .move_character(walker, command, &settings(push), DT)
        .expect("the walker is live");
    world.step(DT);
    impacts
}

/// A world with a walker standing at the origin facing +Z, and `loose` dropped in, all settled
/// for one second.
fn scene(loose: &[LooseSpawn]) -> (PhysicsWorld, CharacterHandle, Vec<LooseId>) {
    let mut world = world_with_floor();
    let ids = loose.iter().map(|spawn| world.spawn_loose(spawn)).collect();
    let walker = world.add_character(Vec3::new(0.0, 1.2, 0.0));
    for _ in 0..60 {
        tick(&mut world, walker, &CharacterCommand::default(), None);
    }
    (world, walker, ids)
}

fn walker_state(world: &PhysicsWorld, walker: CharacterHandle) -> CharacterState {
    world.character(walker).expect("the walker is live")
}

fn loose_state(world: &PhysicsWorld, id: LooseId) -> LooseState {
    world.loose(id).expect("the object is live")
}

fn horizontal_speed(velocity: Vec3) -> f32 {
    Vec3::new(velocity.x, 0.0, velocity.z).length()
}

#[test]
fn a_walker_shoves_a_light_box_no_faster_than_itself() {
    let (mut world, walker, ids) = scene(&[cube(10.0, 0.6, 0.0, 1.5)]);
    let start = loose_state(&world, ids[0]).position;

    for step in 0..60 {
        tick(&mut world, walker, &forward(), Some(PUSH));

        let along = loose_state(&world, ids[0]).linear_velocity.z;
        assert!(
            along <= WALK_SPEED + 1e-3,
            "tick {step}: the box moves at {along} m/s along the walk, faster than the walker's {WALK_SPEED}"
        );
    }

    let moved = loose_state(&world, ids[0]).position.z - start.z;
    assert!(moved >= 0.5, "the box moved {moved} m along the walk");
}

#[test]
fn a_heavy_box_stays_and_stops_the_walker() {
    let (mut world, walker, ids) = scene(&[cube(500.0, 0.6, 0.0, 1.5)]);
    let start = loose_state(&world, ids[0]).position;

    for _ in 0..60 {
        tick(&mut world, walker, &forward(), Some(PUSH));
    }

    let displaced = loose_state(&world, ids[0]).position.distance(start);
    assert!(displaced < 1e-3, "the box was displaced {displaced} m");
    let after = walker_state(&world, walker);
    assert!(
        after.velocity.z < 0.1,
        "the walker still moves at {} m/s along the walk",
        after.velocity.z
    );
    assert!(
        after.position.z < 1.0,
        "the walker stopped short of the box's face at 1.2, z={}",
        after.position.z
    );
}

#[test]
fn a_walker_kicks_a_can_aside_and_keeps_its_speed() {
    let (mut control, control_walker, _) = scene(&[]);
    let (mut world, walker, ids) = scene(&[can(0.1, 1.5)]);

    for step in 0..60 {
        tick(&mut control, control_walker, &forward(), Some(PUSH));
        tick(&mut world, walker, &forward(), Some(PUSH));

        let free = horizontal_speed(walker_state(&control, control_walker).velocity);
        let kicking = horizontal_speed(walker_state(&world, walker).velocity);
        assert!(
            kicking >= 0.9 * free,
            "tick {step}: the walker keeps {kicking} m/s of the unobstructed {free}"
        );
    }

    let aside = loose_state(&world, ids[0]).position.x.abs();
    assert!(
        aside >= 0.3,
        "the can ended {aside} m from the walker's path line"
    );
}

#[test]
fn a_walker_without_push_passes_through() {
    let (mut control, control_walker, _) = scene(&[]);
    let (mut world, walker, ids) = scene(&[cube(10.0, 0.6, 0.0, 1.5)]);
    let start = loose_state(&world, ids[0]).position;

    for step in 0..60 {
        tick(&mut control, control_walker, &forward(), None);
        tick(&mut world, walker, &forward(), None);

        assert_eq!(
            walker_state(&world, walker).position,
            walker_state(&control, control_walker).position,
            "tick {step}: the box changed the walker's path"
        );
    }

    let end = loose_state(&world, ids[0]);
    assert!(
        walker_state(&world, walker).position.z > 2.0,
        "the walker is past the box"
    );
    assert!(
        end.position.distance(start) < 1e-3,
        "the box moved {} m",
        end.position.distance(start)
    );
}

#[test]
fn a_standing_walker_clears_a_can_dropped_on_it() {
    let (mut world, walker, _) = scene(&[]);
    let before = walker_state(&world, walker).position;
    let id = world.spawn_loose(&LooseSpawn {
        position: Vec3::new(0.1, 0.5, 0.0),
        ..can(0.1, 0.0)
    });

    for _ in 0..120 {
        tick(&mut world, walker, &CharacterCommand::default(), Some(PUSH));
    }

    let can = loose_state(&world, id).position;
    let from_axis = Vec3::new(can.x - before.x, 0.0, can.z - before.z).length();
    assert!(
        from_axis >= 0.33,
        "the can is {from_axis} m from the axis, still inside the 0.3 m hull"
    );
    let after = walker_state(&world, walker).position;
    assert!(
        after.distance(before) < 1e-3,
        "the can moved the standing walker by {} m",
        after.distance(before)
    );
}

#[test]
fn impacts_on_loose_objects_are_still_reported() {
    let (mut control, control_walker, _) = scene(&[]);
    let (mut world, walker, _) = scene(&[cube(500.0, 0.6, 0.0, 1.5)]);
    let mut control_hits = Vec::new();
    let mut hits = Vec::new();

    for _ in 0..60 {
        control_hits.extend(tick(&mut control, control_walker, &forward(), Some(PUSH)));
        hits.extend(tick(&mut world, walker, &forward(), Some(PUSH)));
    }

    assert!(
        control_hits.iter().all(|impact| impact.speed < 0.5),
        "an open floor reports no hard impact: {control_hits:?}"
    );
    let bump = hits
        .iter()
        .find(|impact| impact.speed >= 0.5)
        .expect("the walker's bump into the box is reported");
    assert!(
        bump.normal.z < -0.5,
        "the normal faces the walker, back along the walk: {bump:?}"
    );
}

/// What a tick leaves behind: each walker, then each loose object by ascending id.
type Snapshot = (Vec<CharacterState>, Vec<LooseState>);

/// Two walkers, a box and three cans, 600 scripted ticks; every tick's snapshot, and the
/// objects' spawn positions.
fn crowd() -> (Vec<Snapshot>, Vec<Vec3>) {
    let spawns = [
        cube(10.0, 0.6, -1.0, 2.0),
        can(-0.9, 3.5),
        can(1.1, 2.5),
        can(0.0, 5.0),
    ];
    let mut world = world_with_floor();
    for spawn in &spawns {
        world.spawn_loose(spawn);
    }
    let walkers = [
        world.add_character(Vec3::new(-1.0, 1.2, 0.0)),
        world.add_character(Vec3::new(1.0, 1.2, 0.0)),
    ];

    let mut snapshots = Vec::new();
    for step in 0..600_usize {
        for (index, &walker) in walkers.iter().enumerate() {
            let turn = 0.01 * (index + 1) as f32;
            // Straight at the objects first, then steering about so the run keeps moving.
            let steering = step >= 150;
            let command = CharacterCommand {
                forward: 1.0,
                right: if steering && step % 150 < 30 {
                    0.3
                } else {
                    0.0
                },
                yaw_delta: match (steering, (step / 100) % 2) {
                    (false, _) => 0.0,
                    (true, 0) => turn,
                    (true, _) => -turn,
                },
                ..CharacterCommand::default()
            };
            world
                .move_character(walker, &command, &settings(Some(PUSH)), DT)
                .expect("the walker is live");
        }
        world.step(DT);
        snapshots.push((
            walkers.iter().map(|&w| walker_state(&world, w)).collect(),
            world.loose_states().map(|(_, state)| state).collect(),
        ));
    }
    (snapshots, spawns.iter().map(|s| s.position).collect())
}

#[test]
fn shoves_replay_identically() {
    let (first, spawned) = crowd();
    let (second, _) = crowd();

    for (step, (a, b)) in first.iter().zip(&second).enumerate() {
        assert_eq!(a, b, "tick {step}: the two runs differ");
    }
    assert_eq!(first.len(), 600);
    let last = &first[first.len() - 1].1;
    let pushed = last
        .iter()
        .zip(&spawned)
        .filter(|(state, spawn)| {
            Vec3::new(state.position.x - spawn.x, 0.0, state.position.z - spawn.z).length() >= 0.1
        })
        .count();
    assert!(
        pushed >= 1,
        "the script pushed none of the four objects: {last:?}"
    );
}
