//! Shared builders for the crate's tests: small hand-made worlds and tuning values.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::{Arc, Mutex};

use glam::{Quat, Vec3};
use moho_core::assets::AssetRoots;
use moho_input::Action;
use moho_input::action_map::ActionMap;
use moho_input::bindings::Input;
use moho_level::{LevelMarker, NavMesh};
use moho_physics::{MoveSettings, PhysicsWorld};
use moho_render_api::{WorldMesh, WorldMeshId};
use searchlight_rules::prelude::*;
use serde_json::{Value, json};

use crate::arena::{Arena, ArenaControl, nav_profile};
use crate::assets_root;
use crate::brain::EnemyTuning;
use crate::control::ControlAction;
use crate::input::{SearchlightAction, SearchlightCommand};
use crate::mode::ArenaMode;
use crate::sim::{CarryConfig, Feedback, SearchlightSim, SimConfig, Start};
use crate::tag::SurfaceTag;
use crate::tuning::SHIPPED_BODY;
use crate::wave::WaveTuning;

pub(crate) const DT: f32 = 1.0 / 60.0;

/// The stride speed, in metres per second, each forward gait clip of the placeholder mannequin is
/// keyed to, slowest first: the one place the tests read the numbers from. The mannequin generator
/// keys the clips to the same speeds, the jog and the run to the speeds the player jogs and
/// sprints at.
pub(crate) const KEYED_STRIDES: [(HeldClip, &str, f32); 4] = [
    (HeldClip::Walk, "rifle_walk", 1.9),
    (HeldClip::JogSlow, "rifle_jog_slow", 3.75),
    (HeldClip::Jog, "rifle_jog", crate::tuning::SHIPPED_JOG_SPEED),
    (
        HeldClip::Run,
        "rifle_run",
        crate::tuning::SHIPPED_SPRINT_SPEED,
    ),
];

/// The placeholder body at `name` with its clip `clip` played `factor` times slower, so its stride
/// speed is `factor` times smaller.
pub(crate) fn model_with_clip_stretched(name: &str, clip: &str, factor: f32) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let mut gltf = Gltf::parse(&bytes);
    gltf.stretch_clip_time(clip, factor);
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, gltf.pack()).expect("temp body");
    moho_level::load_model(&path).expect("the edited body loads")
}

/// The placeholder body at `name` with every animation called `clip` taken out, so the body lacks
/// that clip. A body that never had it comes back unchanged.
pub(crate) fn model_without_clip(name: &str, clips: &[&str]) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        json["animations"]
            .as_array_mut()
            .expect("animations")
            .retain(|animation| {
                !clips
                    .iter()
                    .any(|clip| animation["name"].as_str() == Some(clip))
            });
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, edited).expect("temp body");
    moho_level::load_model(&path).expect("the edited body loads")
}

/// What `test_round` flies with: the shipped 5.56 mm ball.
pub(crate) const TEST_BALLISTICS: Ballistics = Ballistics {
    muzzle_velocity: 940.0,
    drag: 1.0,
};

/// Ticks a helper waits for a round to land or end before giving up; a round in the shipped
/// arena lives well under a second.
const FLIGHT_TICK_CAP: usize = 600;

/// A closed axis-aligned box with outward-facing triangles.
pub(crate) fn box_mesh(min: Vec3, max: Vec3) -> WorldMesh {
    let positions = vec![
        [min.x, min.y, min.z],
        [max.x, min.y, min.z],
        [max.x, max.y, min.z],
        [min.x, max.y, min.z],
        [min.x, min.y, max.z],
        [max.x, min.y, max.z],
        [max.x, max.y, max.z],
        [min.x, max.y, max.z],
    ];
    let indices = vec![
        0, 3, 2, 0, 2, 1, // -z
        4, 5, 6, 4, 6, 7, // +z
        0, 4, 7, 0, 7, 3, // -x
        1, 2, 6, 1, 6, 5, // +x
        0, 1, 5, 0, 5, 4, // -y
        3, 7, 6, 3, 6, 2, // +y
    ];
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; 8],
        vec![1.0; 8],
        vec![[0.0; 3]; 8],
        vec![1.0; 8],
        vec![0; 8],
        indices,
    )
    .expect("a box has matching channels and whole triangles")
}

/// A world holding one `World`-tagged box per `(min, max)` pair, stepped once.
pub(crate) fn world_with(boxes: &[(Vec3, Vec3)]) -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    for (id, &(min, max)) in boxes.iter().enumerate() {
        world.set_world_mesh(
            WorldMeshId(id as u64),
            &box_mesh(min, max),
            SurfaceTag::World.into(),
        );
    }
    world.step(DT);
    world
}

/// A floor whose top is at y = 0, spanning x and z in [-10, 10], walled in 4 m high.
pub(crate) fn room() -> PhysicsWorld {
    world_with(&[
        (Vec3::new(-12.0, -1.0, -12.0), Vec3::new(12.0, 0.0, 12.0)),
        (Vec3::new(-11.0, 0.0, -11.0), Vec3::new(-10.0, 4.0, 11.0)),
        (Vec3::new(10.0, 0.0, -11.0), Vec3::new(11.0, 4.0, 11.0)),
        (Vec3::new(-11.0, 0.0, -11.0), Vec3::new(11.0, 4.0, -10.0)),
        (Vec3::new(-11.0, 0.0, 10.0), Vec3::new(11.0, 4.0, 11.0)),
    ])
}

/// A floor only, top at y = 0.
pub(crate) fn flat_floor() -> PhysicsWorld {
    world_with(&[(Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0))])
}

/// A rig section with `slots` magazine slots of the `test` kind, the kind of every test magazine.
pub(crate) fn rig_spec(slots: u32) -> RigSpec {
    RigSpec {
        magazine_slots: BTreeMap::from([(SlotKind::new("test"), slots)]),
    }
}

/// A magazine of the `test` well holding `rounds` of `test_round`.
pub(crate) fn mag(capacity: u32, rounds: u32) -> Magazine {
    let spec = MagazineSpec {
        well: MagazineWell::new("test"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity,
    };
    Magazine::filled(
        ItemId::new("test_mag"),
        &spec,
        &ItemId::new("test_round"),
        rounds,
    )
    .expect("test rounds fit the capacity")
}

/// A magazine of a well the `test` rifle does not take.
pub(crate) fn foreign_mag(capacity: u32, rounds: u32) -> Magazine {
    let spec = MagazineSpec {
        well: MagazineWell::new("foreign"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity,
    };
    Magazine::filled(
        ItemId::new("foreign_mag"),
        &spec,
        &ItemId::new("test_round"),
        rounds,
    )
    .expect("test rounds fit the capacity")
}

/// A rifle taking the `test` well, loaded from `magazine`.
pub(crate) fn rifle_from(magazine: Magazine) -> Firearm {
    Firearm::loaded(MagazineWell::new("test"), magazine).expect("test magazines fit the test well")
}

pub(crate) fn test_move_settings() -> MoveSettings {
    MoveSettings {
        max_speed: 4.0,
        ground_accel: 40.0,
        friction: 4.0,
        stop_speed: 1.0,
        air_accel: 10.0,
        air_speed_cap: 0.8,
        gravity: None,
        jump_speed: 8.0,
        max_velocity: 90.0,
        autohop: false,
        crouch_ticks: 0,
        prone_ticks: 0,
        lean_ticks: 0,
    }
}

pub(crate) fn test_profile() -> BodyProfile {
    BodyProfile {
        max_health: 100,
        head_status: 50,
        arm_status: 60,
        leg_status: 60,
    }
}

/// Tuning with a 3-tick cooldown, 10-tick reload, 30 damage and the given rifle, with
/// `spares` stowed in order on a rig that has one slot per spare.
pub(crate) fn test_config(rifle: Firearm, spares: Vec<Magazine>) -> SimConfig {
    let slots = u32::try_from(spares.len()).expect("a handful of test spares");
    let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(slots));
    for spare in spares {
        rig.stow(spare).expect("the rig has a slot per spare");
    }
    SimConfig {
        move_settings: test_move_settings(),
        sprint_speed: 7.0,
        backpedal_speed: 2.3,
        gravity: 18.0,
        character_body: SHIPPED_BODY,
        rounds: BTreeMap::from([(
            ItemId::new("test_round"),
            RoundStats {
                ballistics: TEST_BALLISTICS,
                damage: 30,
            },
        )]),
        weapons: BTreeMap::new(),
        cooldown_ticks: 3,
        reload_ticks: 10,
        charge_ticks: 0,
        muzzle_velocity_factor: VelocityFactor::default(),
        muzzle: MuzzleOffset::new(0.10, 0.29, 0.87)
            .expect("the shipped placeholder offset is in range"),
        convergence: Convergence {
            min: 1.0,
            fallback: 100.0,
        },
        body: test_profile(),
        loadout: Loadout::new(rifle, rig),
        enemy: enemy_tuning(),
        enemy_aim_at: BodyPart::Torso,
        lean: LeanTuning {
            shift: 0.35,
            roll: 12.0_f32.to_radians(),
            prone_shift: 0.2,
            prone_roll: 6.0_f32.to_radians(),
            blend_seconds: 0.25,
            speed_factor: 0.5,
        },
        stance: crate::tuning::SHIPPED_STANCE,
        held_body: crate::tuning::SHIPPED_HELD_BODY,
        accuracy: AccuracyTuning {
            walk_spread: 0.03,
            settle_seconds: 0.35,
            per_shot: 0.015,
            fire_cap: 0.03,
            total_cap: 0.05,
            kick_per_shot: 0.02,
            kick_cap: 0.05,
            standing_cone_scale: 1.0,
            crouched_cone_scale: 0.7,
            prone_cone_scale: 0.5,
        },
        load_ticks: LOAD_TICKS,
        search_ticks: SEARCH_TICKS,
        search_reach: SEARCH_REACH,
        body_radius: BODY_RADIUS,
        enemy_remains: Remains::default(),
        grade_remains: BTreeMap::new(),
        carry: CarryConfig {
            player: test_player(),
            items: test_items(),
            weapon: ItemId::new("test_rifle"),
        },
    }
}

/// The test player: 30 kg of carry capacity (10 strength at 3 kg each), slowed to 0.7 of walking
/// speed from 60% of capacity, unable to sprint from 80% and to move at 100%.
pub(crate) fn test_player() -> PlayerDef {
    PlayerDef {
        strength: 10.0,
        carry_capacity_per_strength: 3.0,
        movement_speed: 1.0,
        stamina_pool: 5.0,
        recovery_per_second: 1.0,
        restart_fraction: 0.25,
        slowed_scale: 0.7,
        thresholds: LoadThresholds {
            slowed: 0.6,
            no_sprint: 0.8,
            cannot_move: 1.0,
        },
    }
}

/// A plain item weighing `kg`.
pub(crate) fn weighing(kg: f32) -> ItemDef {
    ItemDef {
        name: "Test item".to_owned(),
        class: ItemClass::Tool,
        size: Size {
            width: 1,
            height: 1,
        },
        lifecycle: Lifecycle::Unchanging,
        weight: kg,
        kind: ItemKind::Plain,
        stats: Vec::new(),
    }
}

/// Weightless definitions of every item id the tests carry, plus `ballast`, which `carrying`
/// weighs.
pub(crate) fn test_items() -> BTreeMap<ItemId, ItemDef> {
    [
        "test_rifle",
        "test_mag",
        "foreign_mag",
        "test_round",
        "test_rig",
        "body_rig",
        "backpack_small",
        "backpack_large",
        "rig_assault",
        "bandage",
        "rag",
        "ballast",
    ]
    .into_iter()
    .map(|name| (ItemId::new(name), named(name, weighing(0.0))))
    .collect()
}

/// `def` shown under `name`.
pub(crate) fn named(name: &str, def: ItemDef) -> ItemDef {
    ItemDef {
        name: name.to_owned(),
        ..def
    }
}

/// `config` with the player carrying `kg` of ballast in the inventory, against 30 kg of capacity.
pub(crate) fn carrying(mut config: SimConfig, kg: f32) -> SimConfig {
    config
        .carry
        .items
        .insert(ItemId::new("ballast"), named("ballast", weighing(kg)));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Other(ItemId::new("ballast"))]);
    config
}

/// Ticks one round takes to load in the test config.
pub(crate) const LOAD_TICKS: u32 = 3;

/// Rounds in a full box of the test rounds.
pub(crate) const TEST_BOX_SIZE: u32 = 20;

/// A round section of `caliber`, with boxes of `box_size`, as data writes it.
pub(crate) fn round_spec(caliber: &str, box_size: u32) -> RoundSpec {
    serde_json::from_value(json!({
        "caliber": caliber, "muzzle_velocity": 940.0, "drag": 0.0, "damage": 30,
        "box_size": box_size
    }))
    .expect("a round section names its box size")
}

/// A round item definition of `caliber` doing `damage`, weightless, with boxes of
/// [`TEST_BOX_SIZE`].
pub(crate) fn round_def(caliber: &str, damage: u32) -> ItemDef {
    ItemDef {
        class: ItemClass::Consumable,
        kind: ItemKind::Round(RoundSpec {
            damage,
            ..round_spec(caliber, TEST_BOX_SIZE)
        }),
        ..weighing(0.0)
    }
}

/// A box of `count` of the round item `round`.
pub(crate) fn ammo_box(round: &str, count: u32) -> Item {
    Item::AmmoBox(
        AmmoBox::new(
            ItemId::new(round),
            count,
            &round_spec("test", TEST_BOX_SIZE),
        )
        .expect("the test box is neither empty nor over a full box"),
    )
}

/// `config` knowing the rounds a load test names: the `test` caliber `test_round` (30 damage)
/// and `test_round_ap` (55), neither slowed by drag, and `test_round_other` of another caliber,
/// each defined as a round item.
pub(crate) fn with_round_defs(mut config: SimConfig) -> SimConfig {
    let stats = |damage| RoundStats {
        ballistics: Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        },
        damage,
    };
    config.rounds.insert(ItemId::new("test_round"), stats(30));
    config
        .rounds
        .insert(ItemId::new("test_round_ap"), stats(55));
    for (name, caliber, damage) in [
        ("test_round", "test", 30),
        ("test_round_ap", "test", 55),
        ("test_round_other", "other", 30),
    ] {
        config
            .carry
            .items
            .insert(ItemId::new(name), round_def(caliber, damage));
    }
    config
}

/// The spec of the `test_mag` item: a 30-round magazine of the `test` well and caliber.
pub(crate) fn test_mag_spec() -> MagazineSpec {
    MagazineSpec {
        well: MagazineWell::new("test"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 30,
    }
}

/// Rounds in a full box of `test_round_ap` once [`with_giveable_defs`] defines it: not the
/// [`TEST_BOX_SIZE`] of the other test rounds.
pub(crate) const AP_BOX_SIZE: u32 = 15;

/// A full box of `test_round_ap` as a spawner gives it.
pub(crate) fn full_ap_box() -> Item {
    Item::AmmoBox(
        AmmoBox::new(
            ItemId::new("test_round_ap"),
            AP_BOX_SIZE,
            &round_spec("test", AP_BOX_SIZE),
        )
        .expect("a full box is neither empty nor over a full box"),
    )
}

/// An empty magazine item as a spawner gives it.
pub(crate) fn empty_mag() -> Magazine {
    Magazine::empty(ItemId::new("test_mag"), &test_mag_spec())
}

/// `config` that defines what a spawner of the test items hands out: `test_mag` as a magazine,
/// the rounds of [`with_round_defs`] and the plain `bandage`.
pub(crate) fn with_giveable_defs(config: SimConfig) -> SimConfig {
    let mut config = with_round_defs(config);
    config.carry.items.insert(
        ItemId::new("test_round_ap"),
        ItemDef {
            kind: ItemKind::Round(RoundSpec {
                damage: 55,
                ..round_spec("test", AP_BOX_SIZE)
            }),
            ..round_def("test", 55)
        },
    );
    config.carry.items.insert(
        ItemId::new("test_mag"),
        ItemDef {
            class: ItemClass::Tool,
            kind: ItemKind::Magazine(test_mag_spec()),
            ..weighing(0.0)
        },
    );
    config
}

/// `arena` with the action of control `i` set to `actions[i]`.
///
/// # Panics
/// If `actions` is not one per control.
pub(crate) fn with_actions(arena: Arc<Arena>, actions: &[ControlAction]) -> Arc<Arena> {
    let mut arena = Arc::unwrap_or_clone(arena);
    assert_eq!(
        arena.controls.len(),
        actions.len(),
        "one action per control"
    );
    for (control, action) in arena.controls.iter_mut().zip(actions) {
        control.action = action.clone();
    }
    Arc::new(arena)
}

/// A control action giving `count` of `item`.
pub(crate) fn giving(item: &str, count: u32) -> ControlAction {
    ControlAction::Give {
        item: ItemId::new(item),
        count: std::num::NonZeroU32::new(count).expect("a test count is positive"),
    }
}

/// Ticks a search takes in the test config.
pub(crate) const SEARCH_TICKS: u32 = 6;
/// How far from the eye a body can be searched in the test config, in metres: the eye is 1.63 m
/// over the floor, so a body lying 1.5 m away is 2.2 m from it.
pub(crate) const SEARCH_REACH: f32 = 3.0;
/// How close to the use ray a body must lie in the test config, in metres.
pub(crate) const BODY_RADIUS: f32 = 0.8;

/// Puts `config`'s eye `height` m above the capsule centre, the frame hit volumes are posed in.
pub(crate) fn set_eye_above_centre(config: &mut SimConfig, height: f32) {
    let standing = &mut config.character_body.standing;
    standing.eye_height = height + standing.hull.length / 2.0;
}

/// Puts `config`'s muzzle on the eye's axis, 0.87 m ahead, for tests of something other than
/// where the gun sits: a level shot stays level and a round's speed and damage do not depend on a
/// climb to the crosshair.
pub(crate) fn muzzle_on_the_eye_axis(config: &mut SimConfig) {
    config.muzzle = MuzzleOffset::new(0.0, 0.0, 0.87).expect("a muzzle on the axis is in range");
}

pub(crate) fn set_round_damage(config: &mut SimConfig, damage: u32) {
    config
        .rounds
        .get_mut(&ItemId::new("test_round"))
        .expect("the test config has the test round")
        .damage = damage;
}

/// Enemy tuning with a 3-tick reaction (so the first shot is on tick 2), a 4-tick cooldown,
/// 10 damage, no aim error and a fast turn.
pub(crate) fn enemy_tuning() -> EnemyTuning {
    EnemyTuning {
        sight_range: 30.0,
        view_half_angle: 60.0_f32.to_radians(),
        reaction_ticks: 3,
        cooldown_ticks: 4,
        damage: 10,
        aim_error: 0.0,
        turn_rate: 6.0,
        patrol_speed: 0.5,
        arrive_radius: 0.5,
        fire_cone: 0.1,
        cover_range: 15.0,
        cover_ticks: 240,
        cover_stall_ticks: 60,
        chase_ticks: 600,
        cover_hide_height: 0.9,
        near_miss_radius: 1.5,
        lift_range: 10.0,
        hearing_range: 20.0,
        wake_min_ticks: 6,
        wake_max_ticks: 30,
        seed: 7,
    }
}

/// A floor 60 m wide and from 30 m behind the origin to 400 m ahead of it, top at y = 0: room
/// for a dummy hundreds of metres down the range.
pub(crate) fn long_floor() -> PhysicsWorld {
    world_with(&[(Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0))])
}

/// An arena of a 60 m square floor (top at y = 0) plus one `World` box per `(min, max)` pair,
/// with the given spawns and patrol route and no dummies.
pub(crate) fn arena_with(
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
) -> Arc<Arena> {
    arena_on(60.0, boxes, player, enemies, route)
}

/// [`arena_with`] on a square floor `floor_size` metres across, centred on the origin.
pub(crate) fn arena_on(
    floor_size: f32,
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
) -> Arc<Arena> {
    build_arena(floor_size, boxes, player, enemies, route, &[])
}

/// Like [`arena_with`], plus one next-wave control per `(min, max)` box in `controls`, in
/// order, so control `i` is the `i`th box.
pub(crate) fn arena_with_controls(
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
    controls: &[(Vec3, Vec3)],
) -> Arc<Arena> {
    build_arena(60.0, boxes, player, enemies, route, controls)
}

fn build_arena(
    floor_size: f32,
    boxes: &[(Vec3, Vec3)],
    player: Vec3,
    enemies: &[Vec3],
    route: &[Vec3],
    controls: &[(Vec3, Vec3)],
) -> Arc<Arena> {
    let half = floor_size / 2.0;
    let floor = (Vec3::new(-half, -1.0, -half), Vec3::new(half, 0.0, half));
    let meshes: Vec<WorldMesh> = std::iter::once(&floor)
        .chain(boxes)
        .map(|&(min, max)| box_mesh(min, max))
        .collect();
    let controls: Vec<ArenaControl> = controls
        .iter()
        .map(|&(min, max)| ArenaControl {
            action: ControlAction::NextWave,
            mesh: box_mesh(min, max),
        })
        .collect();
    let solids: Vec<WorldMesh> = meshes
        .iter()
        .cloned()
        .chain(controls.iter().map(|control| control.mesh.clone()))
        .collect();
    let nav = Arc::new(NavMesh::build(&solids, nav_profile()).expect("box worlds build a navmesh"));
    Arc::new(Arena {
        controls,
        material_names: vec![None; meshes.len()],
        meshes,
        nav,
        nav_fallback: false,
        player_spawn: player,
        dummy_spawns: Vec::new(),
        enemy_spawns: enemies.to_vec(),
        route: route.to_vec(),
        covers: Vec::new(),
        menu_cameras: Vec::new(),
    })
}

/// A sim over `arena` that starts with no enemy and then stands one group for each
/// `(marker, grades)` pair, in order, as the waves do.
///
/// # Panics
/// If a group has no room at its marker.
pub(crate) fn sim_with_groups(
    arena: Arc<Arena>,
    config: SimConfig,
    groups: &[(usize, &[Grade])],
) -> SearchlightSim {
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    for &(marker, grades) in groups {
        sim.spawn_group(marker, grades)
            .unwrap_or_else(|error| panic!("the group at marker {marker} has room: {error}"));
    }
    sim
}

/// Waves of experienced enemies that open with `first_size` enemies, grow by one and score 100
/// a kill.
pub(crate) fn wave_tuning(first_size: u32) -> WaveTuning {
    WaveTuning::new(first_size, 1, 100)
        .expect("a positive first wave and growth are valid")
        .with_mix(GradeMix::only(Grade::Experienced))
}

/// The command for every tick after `first`: nothing pressed, `first`'s host levels kept.
fn follow_up(first: &SearchlightCommand) -> SearchlightCommand {
    SearchlightCommand {
        god_mode: first.god_mode,
        forced_grade: first.forced_grade,
        simple: first.simple,
        round_gravity: first.round_gravity,
        load_ticks: first.load_ticks,
        ..SearchlightCommand::default()
    }
}

/// Ticks `sim` once with `first`, then on with nothing pressed until a tick reports a
/// [`Feedback::Hit`] or the cap runs out. Returns all feedback in order, drained.
pub(crate) fn run_until_hit(sim: &mut SearchlightSim, first: &SearchlightCommand) -> Vec<Feedback> {
    let rest = follow_up(first);
    let mut all = Vec::new();
    let mut command = first;
    for _ in 0..FLIGHT_TICK_CAP {
        sim.tick(command, DT);
        let tick = sim.drain_feedback();
        let hit = tick.iter().any(|fb| matches!(fb, Feedback::Hit { .. }));
        all.extend(tick);
        if hit {
            break;
        }
        command = &rest;
    }
    all
}

/// Ticks `sim` once with `first`, then on with nothing pressed until no round is in flight, so
/// a later hit or miss cannot pass unseen. Returns all feedback in order, drained.
///
/// # Panics
/// If a round is still in flight when the cap runs out.
pub(crate) fn run_until_settled(
    sim: &mut SearchlightSim,
    first: &SearchlightCommand,
) -> Vec<Feedback> {
    let rest = follow_up(first);
    let mut all = Vec::new();
    let mut command = first;
    for _ in 0..FLIGHT_TICK_CAP {
        sim.tick(command, DT);
        all.extend(sim.drain_feedback());
        if sim.rounds_in_flight().is_empty() {
            return all;
        }
        command = &rest;
    }
    panic!("a round was still in flight after {FLIGHT_TICK_CAP} ticks");
}

/// The full body, with its head, that enemies are drawn as: `body::BODY` from the committed
/// assets.
pub(crate) fn enemy_body_model() -> Arc<moho_level::Model> {
    let path = assets_root().join(crate::body::BODY);
    Arc::new(moho_level::load_model(&path).expect("the placeholder full body loads"))
}

/// The asset roots every test uses: the committed placeholders alone, never a named folder.
pub(crate) fn placeholder_assets() -> AssetRoots {
    AssetRoots::placeholders(&assets_root()).expect("the committed placeholder folder exists")
}

/// Collects what `tracing` writes while `run` executes.
pub(crate) fn logged(run: impl FnOnce()) -> String {
    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log sink").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let buffer = Arc::new(Mutex::new(Vec::new()));
    let writer = Arc::clone(&buffer);
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || Sink(Arc::clone(&writer)))
        .with_ansi(false)
        .finish();
    tracing::subscriber::with_default(subscriber, run);
    let bytes = buffer.lock().expect("log sink").clone();
    String::from_utf8(bytes).expect("log output is utf-8")
}

/// The glTF binary `bytes` with its JSON chunk edited by `edit`; the BIN chunk is kept.
pub(crate) fn edit_glb_json(bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    fn word(bytes: &[u8], at: usize) -> usize {
        let word: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
        u32::from_le_bytes(word) as usize
    }
    let json_len = word(bytes, 12);
    let mut json: serde_json::Value =
        serde_json::from_slice(&bytes[20..20 + json_len]).expect("JSON chunk");
    let bin_at = 20 + json_len;
    let bin_len = word(bytes, bin_at);
    let bin = &bytes[bin_at + 8..bin_at + 8 + bin_len];

    edit(&mut json);

    let mut json = serde_json::to_vec(&json).expect("JSON serializes");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(u32::try_from(total).expect("small file").to_le_bytes());
    out.extend(u32::try_from(json.len()).expect("small file").to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend(u32::try_from(bin.len()).expect("small file").to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

/// A level marker named `name` at `position`, with no properties.
pub(crate) fn level_marker(name: &str, position: Vec3) -> LevelMarker {
    LevelMarker {
        name: name.to_owned(),
        position,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
        properties: BTreeMap::new(),
    }
}

/// A `searchlight_level` node with a `mode` extra of `value`, which levels ignore.
pub(crate) fn mode_marker(value: &str) -> LevelMarker {
    let mut marker = level_marker("searchlight_level", Vec3::ZERO);
    marker
        .properties
        .insert("mode".to_owned(), value.to_owned());
    marker
}

/// The wave and score of a mode that runs waves.
pub(crate) trait WaveScore {
    fn wave(&self) -> u32;
    fn score(&self) -> u32;
}

impl WaveScore for ArenaMode {
    fn wave(&self) -> u32 {
        self.tally().expect("this mode runs waves").wave
    }

    fn score(&self) -> u32 {
        self.tally().expect("this mode runs waves").score
    }
}

/// A glTF binary split into its JSON and BIN chunks, so a test can edit either.
pub(crate) struct Gltf {
    pub(crate) json: Value,
    pub(crate) bin: Vec<u8>,
}

fn word(bytes: &[u8], at: usize) -> usize {
    let word: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
    u32::from_le_bytes(word) as usize
}

impl Gltf {
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let json_len = word(bytes, 12);
        let json = serde_json::from_slice(&bytes[20..20 + json_len]).expect("JSON chunk");
        let bin_at = 20 + json_len;
        let bin_len = word(bytes, bin_at);
        let bin = bytes[bin_at + 8..bin_at + 8 + bin_len].to_vec();
        Self { json, bin }
    }

    pub(crate) fn pack(&self) -> Vec<u8> {
        let mut json = serde_json::to_vec(&self.json).expect("JSON serializes");
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + self.bin.len();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(total).expect("small file").to_le_bytes());
        out.extend(u32::try_from(json.len()).expect("small file").to_le_bytes());
        out.extend(b"JSON");
        out.extend(json);
        out.extend(
            u32::try_from(self.bin.len())
                .expect("small file")
                .to_le_bytes(),
        );
        out.extend(b"BIN\0");
        out.extend(&self.bin);
        out
    }

    pub(crate) fn node(&self, name: &str) -> usize {
        self.json["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["name"] == name)
            .unwrap_or_else(|| panic!("fixture has no node {name}"))
    }

    /// Rewrites the floats of every distinct accessor on the `side` (`input` or `output`) of the
    /// samplers of animation `clip`: `edit` gets them and how many floats make one key.
    fn edit_clip_floats(&mut self, clip: &str, side: &str, edit: impl Fn(&mut Vec<f32>, usize)) {
        let animation = self.json["animations"]
            .as_array()
            .expect("animations")
            .iter()
            .find(|animation| animation["name"] == clip)
            .unwrap_or_else(|| panic!("fixture has no clip {clip}"));
        let mut accessors: Vec<usize> = animation["samplers"]
            .as_array()
            .expect("samplers")
            .iter()
            .map(|sampler| sampler[side].as_u64().expect("accessor") as usize)
            .collect();
        accessors.sort_unstable();
        accessors.dedup();
        for accessor in accessors {
            let description = &self.json["accessors"][accessor];
            let count = description["count"].as_u64().expect("count") as usize;
            let per_key = match description["type"].as_str().expect("type") {
                "SCALAR" => 1,
                "VEC3" => 3,
                "VEC4" => 4,
                other => panic!("accessor type {other}"),
            };
            let view = description["bufferView"].as_u64().expect("bufferView") as usize;
            let start = self.json["bufferViews"][view]["byteOffset"]
                .as_u64()
                .unwrap_or(0) as usize
                + description["byteOffset"].as_u64().unwrap_or(0) as usize;
            let bytes = &mut self.bin[start..start + count * per_key * 4];
            let mut floats: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|word| f32::from_le_bytes(*word))
                .collect();
            edit(&mut floats, per_key);
            for (word, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
                *word = value.to_le_bytes();
            }
        }
    }

    /// Plays animation `clip` `factor` times slower (a factor under 1 plays it faster): every
    /// key time is multiplied by it.
    pub(crate) fn stretch_clip_time(&mut self, clip: &str, factor: f32) {
        self.edit_clip_floats(clip, "input", |times, _| {
            for time in times {
                *time *= factor;
            }
        });
        let animation = self.json["animations"]
            .as_array()
            .expect("animations")
            .iter()
            .find(|animation| animation["name"] == clip)
            .expect("the clip was found a moment ago")
            .clone();
        for sampler in animation["samplers"].as_array().expect("samplers") {
            let accessor = sampler["input"].as_u64().expect("input") as usize;
            for bound in ["min", "max"] {
                if let Some(value) = self.json["accessors"][accessor][bound][0].as_f64() {
                    self.json["accessors"][accessor][bound] = json!([value * f64::from(factor)]);
                }
            }
        }
    }

    /// Plays animation `clip` backwards: the keys of every channel in the opposite order.
    pub(crate) fn reverse_clip(&mut self, clip: &str) {
        self.edit_clip_floats(clip, "output", |values, per_key| {
            let mut keys: Vec<Vec<f32>> = values.chunks(per_key).map(<[f32]>::to_vec).collect();
            keys.reverse();
            *values = keys.concat();
        });
    }

    /// A copy of animation `from` called `to`, which replaces any animation of that name.
    pub(crate) fn copy_clip(&mut self, from: &str, to: &str) {
        let animations = self.json["animations"].as_array_mut().expect("animations");
        let mut copy = animations
            .iter()
            .find(|animation| animation["name"] == from)
            .unwrap_or_else(|| panic!("fixture has no clip {from}"))
            .clone();
        animations.retain(|animation| animation["name"] != to);
        copy["name"] = json!(to);
        animations.push(copy);
    }

    pub(crate) fn rename_node(&mut self, from: &str, to: &str) {
        let node = self.node(from);
        self.json["nodes"][node]["name"] = json!(to);
    }

    pub(crate) fn push_child(&mut self, parent: usize, child: usize) {
        let node = self.json["nodes"][parent]
            .as_object_mut()
            .expect("node object");
        node.entry("children")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("children")
            .push(json!(child));
    }
}

/// Presses the first default binding of `action` on `map`.
pub(crate) fn press(map: &mut ActionMap<SearchlightAction>, action: SearchlightAction) {
    match action.default_bindings()[0].input {
        Input::Key(key) => map.key(key, true),
        Input::Mouse(button) => map.mouse_button(button, true),
        Input::Pad(_) => panic!("the first default binding of {action:?} is a pad input"),
    }
}
