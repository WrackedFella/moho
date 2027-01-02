//! A game asks whether a character would fit somewhere and how far a straight path is clear,
//! using only the public API (ADR-0051 rule 4). The answers follow the rules the character's
//! own movement follows.
//!
//! The tick loop is fixed: `move_character`, then `PhysicsWorld::step`. The questions read the
//! world as the last step left it.

use glam::Vec3;
use moho_physics::{
    CharacterBody, CharacterCommand, CharacterHandle, CharacterSpawn, CharacterState, HitTag, Hull,
    HullShape, Lean, LooseShape, LooseSpawn, LooseState, MoveSettings, PhysicsWorld, Push, Stance,
    Stature, UnknownCharacter,
};
use moho_render_api::{WorldMesh, WorldMeshId};
use proptest::prelude::*;

const DT: f32 = 1.0 / 60.0;
const FLOOR_TAG: HitTag = HitTag(1);
const WALL_TAG: HitTag = HitTag(7);
/// The hull radius of every body here.
const RADIUS: f32 = 0.3;
/// The gap the slide keeps between a hull and what it touches, metres.
const SKIN: f32 = 0.0115;
/// How far two answers that should agree may differ, metres.
const NEAR: f32 = 1e-3;
/// The test map's push: an 80 kg walker pushing with at most 600 N, shoving up to 1 kg.
const PUSH: Push = Push {
    mass: 80.0,
    max_force: 600.0,
    shove_mass: 1.0,
};

/// Searchlight-like tuning.
fn settings(push: Option<Push>) -> MoveSettings {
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
        push,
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

/// The same capsule with no other stature.
fn standing_body() -> CharacterBody {
    CharacterBody {
        crouched: None,
        ..crouching_body()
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
    mesh(
        vec![
            [low.x, low.y, low.z],
            [high.x, low.y, low.z],
            [high.x, high.y, low.z],
            [low.x, high.y, low.z],
            [low.x, low.y, high.z],
            [high.x, low.y, high.z],
            [high.x, high.y, high.z],
            [low.x, high.y, high.z],
        ],
        vec![
            0, 2, 1, 0, 3, 2, 4, 5, 6, 4, 6, 7, 3, 7, 6, 3, 6, 2, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6,
            5, 0, 1, 5, 0, 5, 4,
        ],
    )
}

/// A wall 10 cm thick across the floor, its near face at `z`. Thin, so a hull placed in it
/// crosses its faces.
fn wall_at(z: f32) -> WorldMesh {
    block(Vec3::new(-39.0, 0.0, z), Vec3::new(39.0, 4.0, z + 0.1))
}

/// A slab from `height` to `height + 0.5` over the region around the origin.
fn ceiling_at(height: f32) -> WorldMesh {
    block(
        Vec3::new(-5.0, height, -5.0),
        Vec3::new(5.0, height + 0.5, 5.0),
    )
}

fn world_with(meshes: &[WorldMesh]) -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(0), &floor(), FLOOR_TAG);
    for (index, mesh) in meshes.iter().enumerate() {
        world.set_world_mesh(WorldMeshId(index as u64 + 1), mesh, WALL_TAG);
    }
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

/// One tick for one character: its move, then the world's step.
fn tick(
    world: &mut PhysicsWorld,
    handle: CharacterHandle,
    command: &CharacterCommand,
    settings: &MoveSettings,
) {
    world
        .move_character(handle, command, settings, DT)
        .expect("the character is live");
    world.step(DT);
}

fn settle(world: &mut PhysicsWorld, handles: &[CharacterHandle]) {
    for _ in 0..60 {
        for &handle in handles {
            tick(world, handle, &CharacterCommand::default(), &settings(None));
        }
    }
}

/// A character of `body` settled on the floor at `at` (x and z), in a world of `meshes`.
fn scene(meshes: &[WorldMesh], body: CharacterBody, at: Vec3) -> (PhysicsWorld, CharacterHandle) {
    let mut world = world_with(meshes);
    let handle = world.add_character(spawn(body, Vec3::new(at.x, 1.2, at.z)));
    settle(&mut world, &[handle]);
    (world, handle)
}

/// Where the character's feet are, whatever its stance.
fn feet_of(world: &PhysicsWorld, handle: CharacterHandle, body: &CharacterBody) -> Vec3 {
    let state = state(world, handle);
    state.position - Vec3::Y * body.centre_above_feet(state.stance)
}

fn forward() -> CharacterCommand {
    CharacterCommand {
        forward: 1.0,
        ..CharacterCommand::default()
    }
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

#[track_caller]
fn assert_near(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= NEAR,
        "{what}: {actual} is not within {NEAR} of {expected}"
    );
}

#[test]
fn a_stance_fits_only_where_the_headroom_holds_its_hull() {
    let spot = Vec3::ZERO;
    // Headroom, body, stance asked, whether it fits. The standing hull is 1.83 m tall and the
    // crouched one 1.1 m, both a skin above the feet.
    let rows = [
        (2.5, crouching_body(), Stance::Stand, true),
        (1.5, crouching_body(), Stance::Stand, false),
        (1.5, crouching_body(), Stance::Crouch, true),
        (1.5, crouching_body(), Stance::Prone, true),
        (2.5, standing_body(), Stance::Crouch, true),
        (1.5, standing_body(), Stance::Crouch, false),
    ];

    for (headroom, body, stance, fits) in rows {
        let (world, handle) = scene(&[ceiling_at(headroom)], body, Vec3::new(-20.0, 0.0, 0.0));

        let answer = world.character_fits(handle, stance, spot, &settings(None));

        assert_eq!(
            answer,
            Ok(fits),
            "{headroom} m of headroom, {stance:?} (a body without the stature falls back)"
        );
    }
}

#[test]
fn the_level_and_other_characters_block_the_fit_and_the_character_itself_does_not() {
    let body = crouching_body();
    let mut world = world_with(&[wall_at(5.0)]);
    let asked = world.add_character(spawn(body, Vec3::new(-20.0, 1.2, 0.0)));
    let other = world.add_character(spawn(body, Vec3::new(20.0, 1.2, 0.0)));
    settle(&mut world, &[asked, other]);
    let own_feet = feet_of(&world, asked, &body);
    let other_feet = feet_of(&world, other, &body);
    let fits = |feet: Vec3| world.character_fits(asked, Stance::Stand, feet, &settings(None));

    let open = fits(Vec3::ZERO);
    let in_the_wall = fits(Vec3::new(0.0, 0.0, 5.05));
    let on_the_other = fits(other_feet);
    let against_the_other = fits(other_feet + Vec3::new(0.4, 0.0, 0.0));
    let beside_the_other = fits(other_feet + Vec3::new(1.0, 0.0, 0.0));
    let on_itself = fits(own_feet);
    let beside_itself = fits(own_feet + Vec3::new(0.1, 0.0, 0.0));

    assert_eq!(open, Ok(true), "open floor");
    assert_eq!(in_the_wall, Ok(false), "a place in the level");
    assert_eq!(on_the_other, Ok(false), "where another character stands");
    assert_eq!(
        against_the_other,
        Ok(false),
        "overlapping another character"
    );
    assert_eq!(beside_the_other, Ok(true), "clear of another character");
    assert_eq!(
        on_itself,
        Ok(true),
        "where the asked character itself stands"
    );
    assert_eq!(
        beside_itself,
        Ok(true),
        "overlapping the asked character itself"
    );
}

#[test]
fn a_loose_object_blocks_the_fit_only_when_it_would_stop_the_character() {
    let body = crouching_body();
    let mut world = world_with(&[]);
    // At the shove mass, just over it, and far over it, 0.6 m cubes on the floor.
    let at_shove = Vec3::new(0.0, 0.0, 10.0);
    let just_over = Vec3::new(10.0, 0.0, 10.0);
    let heavy = Vec3::new(-10.0, 0.0, 10.0);
    for (mass, spot) in [(1.0, at_shove), (1.01, just_over), (10.0, heavy)] {
        world.spawn_loose(&cube(mass, 0.6, spot.x, spot.z));
    }
    let asked = world.add_character(spawn(body, Vec3::new(0.0, 1.2, -20.0)));
    settle(&mut world, &[asked]);
    let fits = |spot: Vec3, settings: &MoveSettings| {
        world.character_fits(asked, Stance::Stand, spot, settings)
    };

    let without_push = [
        fits(at_shove, &settings(None)),
        fits(just_over, &settings(None)),
        fits(heavy, &settings(None)),
    ];
    let with_push = [
        fits(at_shove, &settings(Some(PUSH))),
        fits(just_over, &settings(Some(PUSH))),
        fits(heavy, &settings(Some(PUSH))),
    ];

    assert_eq!(
        without_push,
        [Ok(true), Ok(true), Ok(true)],
        "a walker without push settings walks through every crate"
    );
    assert_eq!(
        with_push,
        [Ok(true), Ok(false), Ok(false)],
        "a crate at the shove mass is shoved aside; heavier ones stop the walker"
    );
}

#[test]
fn the_reach_to_a_wall_is_as_far_as_walking_into_it_gets() {
    let body = crouching_body();
    let (mut world, handle) = scene(&[wall_at(2.0)], body, Vec3::ZERO);
    let start = feet_of(&world, handle, &body);
    let path = Vec3::new(0.0, 0.0, 3.0);
    let standing = world.character_reach(handle, Stance::Stand, start, path, &settings(None));
    let crouched = world.character_reach(handle, Stance::Crouch, start, path, &settings(None));

    for _ in 0..120 {
        tick(&mut world, handle, &forward(), &settings(None));
    }

    let walked = feet_of(&world, handle, &body).z - start.z;
    assert_near(
        standing.expect("the character is live"),
        walked,
        "standing reach against the walk",
    );
    assert_near(
        crouched.expect("the character is live"),
        walked,
        "crouched reach against the walk, the same radius",
    );
    assert_near(
        walked,
        2.0 - start.z - RADIUS - SKIN,
        "the walk stops a skin short of the wall",
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn a_level_path_on_open_floor_is_clear_from_wherever_a_walk_ends(
        ticks in 1_usize..90,
        ahead in -1.0_f32..=1.0,
        aside in -1.0_f32..=1.0,
        turn in -0.1_f32..0.1,
        heading in 0.0_f32..std::f32::consts::TAU,
        crouched in any::<bool>(),
    ) {
        let body = crouching_body();
        let (mut world, handle) = scene(&[], body, Vec3::ZERO);
        let walk = CharacterCommand {
            forward: ahead,
            right: aside,
            yaw_delta: turn,
            ..CharacterCommand::default()
        };
        for _ in 0..ticks {
            tick(&mut world, handle, &walk, &settings(None));
        }
        let feet = feet_of(&world, handle, &body);
        let path = Vec3::new(heading.sin(), 0.0, heading.cos()) * 2.0;
        let stance = if crouched { Stance::Crouch } else { Stance::Stand };

        let reach = world.character_reach(handle, stance, feet, path, &settings(None));

        let reach = reach.expect("the character is live");
        prop_assert!(
            (reach - 2.0).abs() <= NEAR,
            "{stance:?} from {feet} along {path}: reaches {reach}, not 2"
        );
    }
}

#[test]
fn a_path_that_starts_inside_something_reaches_nothing() {
    let body = crouching_body();
    let (world, handle) = scene(&[wall_at(5.0)], body, Vec3::new(-20.0, 0.0, 0.0));
    let in_the_wall = Vec3::new(0.0, 0.0, 5.05);
    let reach = |feet: Vec3, path: Vec3| {
        world.character_reach(handle, Stance::Stand, feet, path, &settings(None))
    };

    let along_it = reach(in_the_wall, Vec3::new(2.0, 0.0, 0.0));
    let out_the_front = reach(in_the_wall, Vec3::new(0.0, 0.0, -2.0));
    let out_the_back = reach(in_the_wall, Vec3::new(0.0, 0.0, 2.0));
    let from_open_floor = reach(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0));

    assert_eq!(along_it, Ok(0.0), "along the wall it stands in");
    assert_eq!(out_the_front, Ok(0.0), "out the near face");
    assert_eq!(out_the_back, Ok(0.0), "out the far face");
    let control = from_open_floor.expect("the character is live");
    assert_near(control, 2.0, "the same path from open floor is clear");
}

/// Runs a scripted walk and returns the character and loose states after every tick, and what
/// the game was told when it asked: `(fits, reach, path length)` in the order asked.
type Run = (Vec<CharacterState>, Vec<LooseState>, Vec<(bool, f32, f32)>);

/// 240 ticks of walking, turning, jumping and crouching through a world with a wall and a
/// crate, with `push` set. Every tick, if `ask`, the game asks a run of questions first.
fn scripted_run(ask: bool) -> Run {
    let body = crouching_body();
    let tuning = settings(Some(PUSH));
    let mut world = world_with(&[wall_at(8.0)]);
    let crate_id = world.spawn_loose(&cube(10.0, 0.6, 1.0, 3.0));
    let handle = world.add_character(spawn(body, Vec3::new(0.0, 1.2, 0.0)));
    let mut states = Vec::new();
    let mut crates = Vec::new();
    let mut answers = Vec::new();
    for step in 0..240_u32 {
        if ask {
            let feet = feet_of(&world, handle, &body);
            for stance in [Stance::Stand, Stance::Crouch, Stance::Prone] {
                for spot in [
                    feet,
                    feet + Vec3::new(0.0, 0.0, 1.0),
                    feet + Vec3::new(0.5, 0.0, 0.0),
                    Vec3::new(0.0, 0.0, 8.05),
                ] {
                    let fits = world
                        .character_fits(handle, stance, spot, &tuning)
                        .expect("the character is live");
                    let reach = world
                        .character_reach(handle, stance, spot, Vec3::new(0.0, 0.0, 30.0), &tuning)
                        .expect("the character is live");
                    answers.push((fits, reach, 30.0));
                }
                let drop = world
                    .character_reach(handle, stance, feet, Vec3::new(0.0, -2.0, 0.0), &tuning)
                    .expect("the character is live");
                answers.push((true, drop, 2.0));
            }
        }
        let command = CharacterCommand {
            forward: if step % 90 < 70 { 1.0 } else { 0.0 },
            right: if step % 110 < 20 { 0.5 } else { 0.0 },
            yaw_delta: if step % 40 < 10 { 0.03 } else { -0.01 },
            jump: step % 70 == 5,
            stance: if (60..120).contains(&step) {
                Stance::Crouch
            } else {
                Stance::Stand
            },
            ..CharacterCommand::default()
        };
        tick(&mut world, handle, &command, &tuning);
        states.push(state(&world, handle));
        crates.push(world.loose(crate_id).expect("the crate is live"));
    }
    (states, crates, answers)
}

#[test]
fn a_run_with_questions_in_every_tick_matches_one_without_bit_for_bit() {
    let (quiet, quiet_crates, _) = scripted_run(false);

    let (asked, asked_crates, answers) = scripted_run(true);

    assert_eq!(quiet.len(), asked.len(), "tick counts");
    for (tick, (a, b)) in quiet.iter().zip(&asked).enumerate() {
        let bits = |position: Vec3| position.to_array().map(f32::to_bits);
        assert_eq!(bits(a.position), bits(b.position), "tick {tick}: position");
        assert_eq!(a, b, "tick {tick}: the character");
    }
    assert_eq!(quiet_crates, asked_crates, "the crate went the same way");
    assert!(
        answers.iter().any(|&(fits, ..)| fits),
        "the run asked about places that fit"
    );
    assert!(
        answers.iter().any(|&(fits, ..)| !fits),
        "the run asked about places that do not fit"
    );
    assert!(
        answers
            .iter()
            .any(|&(_, reach, length)| reach > 0.0 && reach < length),
        "the run asked about paths that something stops part of the way"
    );
    assert!(
        answers
            .iter()
            .any(|&(_, reach, length)| (reach - length).abs() <= NEAR),
        "the run asked about clear paths"
    );
}

#[test]
fn a_path_straight_down_measures_the_drop() {
    let body = crouching_body();
    let (world, handle) = scene(&[], body, Vec3::new(-20.0, 0.0, 0.0));
    let down = |from: Vec3, depth: f32, stance: Stance| {
        world.character_reach(
            handle,
            stance,
            from,
            Vec3::new(0.0, -depth, 0.0),
            &settings(None),
        )
    };

    let to_the_floor = down(Vec3::new(0.0, 3.0, 0.0), 5.0, Stance::Stand);
    let crouched_to_the_floor = down(Vec3::new(5.0, 3.0, 0.0), 5.0, Stance::Crouch);
    let short_of_the_floor = down(Vec3::new(0.0, 3.0, 0.0), 2.0, Stance::Stand);
    let from_higher = down(Vec3::new(0.0, 10.0, 0.0), 20.0, Stance::Stand);

    assert_near(
        to_the_floor.expect("the character is live"),
        3.0,
        "a 3 m drop, asked over 5 m",
    );
    assert_near(
        crouched_to_the_floor.expect("the character is live"),
        3.0,
        "the drop does not depend on the stance",
    );
    assert_near(
        short_of_the_floor.expect("the character is live"),
        2.0,
        "a path that ends in the air is clear",
    );
    assert_near(
        from_higher.expect("the character is live"),
        10.0,
        "a 10 m drop, asked over 20 m",
    );
}

#[test]
fn a_path_is_blocked_by_the_same_loose_objects_as_a_fit() {
    let body = crouching_body();
    let mut world = world_with(&[]);
    // A 0.6 m cube, its near face 2.7 m along the path, for each mass.
    let at_shove = Vec3::new(0.0, 0.0, 3.0);
    let just_over = Vec3::new(10.0, 0.0, 3.0);
    let heavy = Vec3::new(-10.0, 0.0, 3.0);
    for (mass, spot) in [(1.0, at_shove), (1.01, just_over), (10.0, heavy)] {
        world.spawn_loose(&cube(mass, 0.6, spot.x, spot.z));
    }
    let asked = world.add_character(spawn(body, Vec3::new(0.0, 1.2, -20.0)));
    settle(&mut world, &[asked]);
    let path = Vec3::new(0.0, 0.0, 5.0);
    let reach = |from_x: f32, settings: &MoveSettings| {
        world
            .character_reach(
                asked,
                Stance::Stand,
                Vec3::new(from_x, 0.0, 0.0),
                path,
                settings,
            )
            .expect("the character is live")
    };
    let stopped_at = 2.7 - RADIUS - SKIN;

    let without_push = [
        reach(at_shove.x, &settings(None)),
        reach(just_over.x, &settings(None)),
        reach(heavy.x, &settings(None)),
    ];
    let shoved_aside = reach(at_shove.x, &settings(Some(PUSH)));
    let stopped_by_just_over = reach(just_over.x, &settings(Some(PUSH)));
    let stopped_by_heavy = reach(heavy.x, &settings(Some(PUSH)));

    for (reach, what) in without_push
        .into_iter()
        .zip(["shove mass", "just over", "heavy"])
    {
        assert_near(reach, 5.0, &format!("{what}, without push settings"));
    }
    assert_near(
        shoved_aside,
        5.0,
        "a crate at the shove mass is shoved aside",
    );
    assert_near(
        stopped_by_just_over,
        stopped_at,
        "a crate just over the shove mass",
    );
    assert_near(stopped_by_heavy, stopped_at, "a heavy crate");
}

#[test]
fn a_place_or_path_that_is_not_finite_fits_nowhere_and_reaches_nothing() {
    let body = crouching_body();
    let (world, handle) = scene(&[], body, Vec3::new(-20.0, 0.0, 0.0));
    let fits = |feet: Vec3| world.character_fits(handle, Stance::Stand, feet, &settings(None));
    let reach = |feet: Vec3, path: Vec3| {
        world.character_reach(handle, Stance::Stand, feet, path, &settings(None))
    };
    let ahead = Vec3::new(0.0, 0.0, 2.0);
    let not_finite = [
        Vec3::new(f32::NAN, 0.0, 0.0),
        Vec3::new(0.0, f32::INFINITY, 0.0),
        Vec3::new(0.0, 0.0, f32::NEG_INFINITY),
    ];

    assert_eq!(fits(Vec3::ZERO), Ok(true), "a finite place on open floor");
    assert_near(
        reach(Vec3::ZERO, ahead).expect("the character is live"),
        2.0,
        "a finite path on open floor",
    );
    for bad in not_finite {
        assert_eq!(fits(bad), Ok(false), "fits at {bad}");
        assert_eq!(reach(bad, ahead), Ok(0.0), "reach from {bad}");
        assert_eq!(reach(Vec3::ZERO, bad), Ok(0.0), "reach along {bad}");
    }
    assert_eq!(
        reach(Vec3::ZERO, Vec3::ZERO),
        Ok(0.0),
        "a path of no length reaches nothing"
    );
}

#[test]
fn asking_about_a_removed_character_is_an_error() {
    let body = crouching_body();
    let (mut world, gone) = scene(&[], body, Vec3::ZERO);
    let kept = world.add_character(spawn(body, Vec3::new(-20.0, 1.2, 0.0)));
    settle(&mut world, &[kept]);
    world
        .remove_character(gone)
        .expect("the character was live");
    let ahead = Vec3::new(0.0, 0.0, 2.0);

    let fits = world.character_fits(gone, Stance::Stand, Vec3::ZERO, &settings(None));
    let reach = world.character_reach(gone, Stance::Stand, Vec3::ZERO, ahead, &settings(None));

    assert_eq!(fits, Err(UnknownCharacter));
    assert_eq!(reach, Err(UnknownCharacter));
    assert_eq!(
        world.character_fits(kept, Stance::Stand, Vec3::ZERO, &settings(None)),
        Ok(true),
        "another character still answers"
    );
}

/// The crouching body that can also lie prone: a 1.8 m capsule along the facing.
fn proning_body() -> CharacterBody {
    CharacterBody {
        prone: Some(Stature {
            hull: Hull {
                shape: HullShape::Capsule,
                radius: RADIUS,
                length: 1.8,
            },
            eye_height: 0.3,
        }),
        ..crouching_body()
    }
}

#[test]
fn feet_exactly_on_the_floor_fit_and_the_level_path_along_it_is_clear() {
    let body = crouching_body();
    let (world, handle) = scene(&[], body, Vec3::new(-20.0, 0.0, 0.0));
    let feet = Vec3::new(3.0, 0.0, -2.0);
    let path = Vec3::new(2.0, 0.0, 0.0);

    let fits = world.character_fits(handle, Stance::Stand, feet, &settings(None));
    let standing = world.character_reach(handle, Stance::Stand, feet, path, &settings(None));
    let crouched = world.character_reach(handle, Stance::Crouch, feet, path, &settings(None));

    assert_eq!(fits, Ok(true), "feet on the floor fit");
    assert_near(standing.expect("live"), 2.0, "standing along the floor");
    assert_near(crouched.expect("live"), 2.0, "crouched along the floor");
}

#[test]
fn a_huge_path_reaches_a_number_never_nan() {
    let body = crouching_body();
    let (world, handle) = scene(&[], body, Vec3::new(-20.0, 0.0, 0.0));
    let paths = [
        Vec3::new(1e30, 0.0, 0.0),
        Vec3::new(3e19, 4e19, 0.0),
        Vec3::new(-3e19, 0.0, 4e19),
        Vec3::new(f32::MAX, f32::MAX, f32::MAX),
    ];

    for path in paths {
        let reach = world
            .character_reach(
                handle,
                Stance::Stand,
                Vec3::new(0.0, 5.0, 0.0),
                path,
                &settings(None),
            )
            .expect("live");

        assert!(
            reach.is_finite() && reach >= 1e6,
            "{path}: open air is clear for a long way, got {reach}"
        );
    }
}

#[test]
fn a_path_of_tiny_length_on_open_floor_reaches_its_length() {
    let body = crouching_body();
    let (world, handle) = scene(&[], body, Vec3::new(-20.0, 0.0, 0.0));

    for tiny in [1e-20_f32, 1e-30, f32::MIN_POSITIVE, 1e-6] {
        let reach = world
            .character_reach(
                handle,
                Stance::Stand,
                Vec3::ZERO,
                Vec3::new(tiny, 0.0, 0.0),
                &settings(None),
            )
            .expect("live");

        assert!(!reach.is_nan(), "{tiny}: got NaN");
        assert!(
            (reach - tiny).abs() <= tiny * 1e-6,
            "{tiny}: open floor is clear, so the whole length, got {reach}"
        );
    }
}

#[test]
fn a_prone_query_follows_the_lying_hull_and_a_missing_stance_falls_back() {
    let spot = Vec3::ZERO;
    let low = ceiling_at(0.7);
    let (world, handle) = scene(
        std::slice::from_ref(&low),
        proning_body(),
        Vec3::new(-20.0, 0.0, 0.0),
    );
    let (plain, plain_handle) = scene(
        std::slice::from_ref(&low),
        CharacterBody::default(),
        Vec3::new(-20.0, 0.0, 0.0),
    );
    let fits = |stance| world.character_fits(handle, stance, spot, &settings(None));
    let plain_fits = |stance| plain.character_fits(plain_handle, stance, spot, &settings(None));

    let prone = fits(Stance::Prone);
    let crouched = fits(Stance::Crouch);
    let standing = fits(Stance::Stand);
    let plain_prone = plain_fits(Stance::Prone);
    let plain_crouched = plain_fits(Stance::Crouch);

    assert_eq!(prone, Ok(true), "a 0.6 m lying hull fits under 0.7 m");
    assert_eq!(crouched, Ok(false), "the 1.1 m crouched hull does not");
    assert_eq!(standing, Ok(false), "nor the standing one");
    assert_eq!(
        plain_prone,
        Ok(false),
        "a body with no prone or crouch stands"
    );
    assert_eq!(plain_crouched, Ok(false), "a body with no crouch stands");
}

#[test]
fn a_prone_hull_lies_along_the_facing() {
    // Low blocks 0.6 m ahead and 0.6 m behind, inside the lying hull's 0.9 m half length and
    // outside the crouched hull's 0.3 m radius.
    let ahead = block(Vec3::new(-1.0, 0.0, 0.6), Vec3::new(1.0, 0.5, 1.0));
    let beside = block(Vec3::new(10.6, 0.0, -1.0), Vec3::new(11.0, 0.5, 1.0));
    let (world, handle) = scene(&[ahead, beside], proning_body(), Vec3::new(-20.0, 0.0, 0.0));
    let fits = |stance, spot| world.character_fits(handle, stance, spot, &settings(None));

    let prone_along = fits(Stance::Prone, Vec3::ZERO);
    let crouched_along = fits(Stance::Crouch, Vec3::ZERO);
    let prone_across = fits(Stance::Prone, Vec3::new(10.0, 0.0, 0.0));

    assert_eq!(
        prone_along,
        Ok(false),
        "the lying hull reaches the block ahead"
    );
    assert_eq!(crouched_along, Ok(true), "the crouched hull does not");
    assert_eq!(
        prone_across,
        Ok(true),
        "the lying hull is only 0.3 m wide either side"
    );
}

#[test]
fn a_path_up_into_a_ceiling_reaches_the_clearance_less_a_skin() {
    let head = SKIN + 1.83;
    let (world, handle) = scene(
        &[ceiling_at(head + 0.5)],
        crouching_body(),
        Vec3::new(-20.0, 0.0, 0.0),
    );

    let up = world.character_reach(
        handle,
        Stance::Stand,
        Vec3::ZERO,
        Vec3::new(0.0, 3.0, 0.0),
        &settings(None),
    );

    assert_near(
        up.expect("live"),
        0.5 - SKIN,
        "up to a skin under the ceiling",
    );
}
