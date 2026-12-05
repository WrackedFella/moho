use moho_physics::CharacterCommand;

use crate::input::InventoryCommand;
use crate::sim::*;
use crate::test_support::{
    DT, LOAD_TICKS, arena_with, arena_with_controls, flat_floor, long_floor, mag, rifle_from,
    test_config, with_round_defs, world_with,
};

pub(super) fn rifle_with(rounds: u32) -> Firearm {
    rifle_from(mag(30, rounds))
}

pub(super) fn part_of(volume: &HitVolume) -> BodyPart {
    match SurfaceTag::try_from(volume.tag).expect("a body volume carries a body tag") {
        SurfaceTag::Part { part, .. } | SurfaceTag::Player(part) => part,
        other @ (SurfaceTag::World | SurfaceTag::Control(_)) => {
            panic!("not a body part: {other:?}")
        }
    }
}
pub(super) fn empty_rig(slots: u32) -> Rig {
    Rig::new(
        ItemId::new("test_rig"),
        &crate::test_support::rig_spec(slots),
    )
}

pub(super) fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

pub(super) fn pull() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    }
}

pub(super) fn reload() -> SearchlightCommand {
    SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    }
}

pub(super) fn check() -> SearchlightCommand {
    SearchlightCommand {
        check: true,
        ..SearchlightCommand::default()
    }
}

pub(super) fn arena_sim(rifle: Firearm, spares: Vec<Magazine>) -> SearchlightSim {
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], test_config(rifle, spares))
}

/// Ticks once per command in `script`, draining feedback after each tick.
pub(super) fn run(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Vec<Feedback>> {
    script
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            sim.drain_feedback()
        })
        .collect()
}

pub(super) fn fired_on(ticks: &[Vec<Feedback>]) -> Vec<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|(_, fb)| fb.contains(&Feedback::Fired))
        .map(|(i, _)| i)
        .collect()
}

/// Where the enemy of a loot sim stands, and so lies once dead: 1.5 m ahead of the player.
pub(super) const BODY_AT: Vec3 = Vec3::new(0.0, 0.0, 1.5);

pub(super) fn two_magazines() -> Remains {
    Remains {
        carried: vec![Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 30))],
        ..Remains::default()
    }
}

pub(super) fn rag() -> Item {
    Item::Other(ItemId::new("rag"))
}

/// Tuning where enemies stay put and see nothing, and each leaves `remains`.
pub(super) fn loot_config(remains: Remains) -> SimConfig {
    let mut config = test_config(rifle_with(30), vec![]);
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    config.enemy_remains = remains;
    config
}

pub(super) fn loot_arena(boxes: &[(Vec3, Vec3)]) -> Arc<Arena> {
    arena_with(boxes, Vec3::ZERO, &[BODY_AT], &[Vec3::new(0.0, 0.0, 10.0)])
}

/// A sim with its one enemy standing 1.5 m ahead of the player, who faces +Z.
pub(super) fn loot_sim(config: SimConfig, boxes: &[(Vec3, Vec3)]) -> SearchlightSim {
    let mut sim = SearchlightSim::start(loot_arena(boxes), config);
    sim.tick(&idle(), DT);
    sim.drain_feedback();
    sim
}

/// Like [`loot_sim`], with the enemy dead and its body lying where it stood.
pub(super) fn sim_with_a_body(config: SimConfig, boxes: &[(Vec3, Vec3)]) -> SearchlightSim {
    let mut sim = loot_sim(config, boxes);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.drain_feedback();
    sim
}

/// Tilts the view down so the use ray passes 0.3 m over the body's floor point.
pub(super) fn look_down_at_the_body(sim: &mut SearchlightSim) {
    let pitch = (sim.eye_height() - 0.3).atan2(BODY_AT.z);
    sim.tick(&turning(0.0, -pitch), DT);
    sim.drain_feedback();
}

pub(super) fn turning(yaw_delta: f32, pitch_delta: f32) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta,
            pitch_delta,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

pub(super) fn using() -> SearchlightCommand {
    SearchlightCommand {
        use_pressed: true,
        ..SearchlightCommand::default()
    }
}

pub(super) fn asking(command: InventoryCommand) -> SearchlightCommand {
    SearchlightCommand {
        inventory: Some(command),
        ..SearchlightCommand::default()
    }
}

pub(super) fn taking_the_first_item() -> SearchlightCommand {
    asking(InventoryCommand::Move {
        from: Source::BodyCarried(0),
        to: Place::Inventory,
    })
}

pub(super) fn backing_away() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: -1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

pub(super) fn restart_now() -> SearchlightCommand {
    SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    }
}

pub(super) fn opened(feedback: &[Feedback]) -> bool {
    feedback
        .iter()
        .any(|feedback| matches!(feedback, Feedback::SearchOpened { .. }))
}

/// Presses use on the first tick and then idles, up to `cap` ticks, until a tick reports the
/// screen opening. Returns that tick's index and all the feedback up to it, drained.
pub(super) fn search(sim: &mut SearchlightSim, cap: usize) -> (Option<usize>, Vec<Feedback>) {
    let mut all = Vec::new();
    for tick in 0..cap {
        let command = if tick == 0 { using() } else { idle() };
        sim.tick(&command, DT);
        let feedback = sim.drain_feedback();
        let done = opened(&feedback);
        all.extend(feedback);
        if done {
            return (Some(tick), all);
        }
    }
    (None, all)
}

/// A sim whose search of the body finished and whose screen is open.
pub(super) fn looting_sim(config: SimConfig) -> SearchlightSim {
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    let (done, _) = search(&mut sim, 30);
    assert!(done.is_some(), "the search never finished");
    assert_eq!(sim.looting(), Some(0));
    sim
}

/// Ticks that settle any lean: twice the blend time.
pub(super) const SETTLE_TICKS: usize = 30;

pub(super) fn leaning(side: Option<LeanSide>) -> SearchlightCommand {
    SearchlightCommand {
        lean: side,
        ..SearchlightCommand::default()
    }
}

pub(super) fn walking(side: Option<LeanSide>) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        lean: side,
        ..SearchlightCommand::default()
    }
}

pub(super) fn hold(sim: &mut SearchlightSim, command: &SearchlightCommand, ticks: usize) {
    for _ in 0..ticks {
        sim.tick(command, DT);
    }
}

pub(super) fn standing_eye(sim: &SearchlightSim) -> Vec3 {
    let player = sim.player();
    player.eye_position()
}

pub(super) fn open_sim() -> SearchlightSim {
    arena_sim(rifle_with(5), vec![])
}

pub(super) fn gear_def(
    kind: searchlight_rules::ItemKind,
    stats: Vec<searchlight_rules::ItemStat>,
) -> searchlight_rules::ItemDef {
    searchlight_rules::ItemDef {
        class: searchlight_rules::ItemClass::Gear,
        kind,
        stats,
        ..crate::test_support::weighing(0.0)
    }
}

pub(super) fn capacity_stat(verb: Verb) -> Vec<searchlight_rules::ItemStat> {
    vec![searchlight_rules::ItemStat {
        stat: Stat::CarryCapacity,
        verb,
    }]
}

pub(super) fn rig_def(slots: u32, capacity: Option<Verb>) -> searchlight_rules::ItemDef {
    gear_def(
        searchlight_rules::ItemKind::Rig(crate::test_support::rig_spec(slots)),
        capacity.map(capacity_stat).unwrap_or_default(),
    )
}

pub(super) fn pack_def(capacity: Option<Verb>) -> searchlight_rules::ItemDef {
    gear_def(
        searchlight_rules::ItemKind::Backpack(searchlight_rules::BackpackSpec {}),
        capacity.map(capacity_stat).unwrap_or_default(),
    )
}

pub(super) fn wearing(from: usize) -> SearchlightCommand {
    asking(InventoryCommand::Wear { from })
}

pub(super) fn slotting_inventory_item(index: usize) -> SearchlightCommand {
    asking(InventoryCommand::Move {
        from: Source::Inventory(index),
        to: Place::MagazineSlots,
    })
}

/// `config` with `inventory` carried, and definitions for the gear the wear tests name: the
/// 5-slot `rig_five`, and the backpacks `pack_big` and `pack_frame`.
pub(super) fn with_gear_to_wear(mut config: SimConfig, inventory: Vec<Item>) -> SimConfig {
    let items = &mut config.carry.items;
    items.insert(ItemId::new("rig_five"), rig_def(5, None));
    items.insert(ItemId::new("pack_big"), pack_def(None));
    items.insert(ItemId::new("pack_frame"), pack_def(Some(Verb::Scale(1.2))));
    items.insert(ItemId::new("test_rig"), rig_def(1, None));
    config.loadout = config.loadout.with_inventory(inventory);
    config
}

pub(super) fn sim_wearing(spares: Vec<Magazine>, inventory: Vec<Item>) -> SearchlightSim {
    let config = with_gear_to_wear(test_config(rifle_with(10), spares), inventory);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

pub(super) fn rig_item(id: &str) -> Item {
    Item::Rig(ItemId::new(id))
}

/// A sim over a flat floor with `boxes` as walls and `controls` as next-wave posts, the
/// player at the origin facing +Z and no enemies.
pub(super) fn control_sim(boxes: &[(Vec3, Vec3)], controls: &[(Vec3, Vec3)]) -> SearchlightSim {
    let arena = arena_with_controls(boxes, Vec3::ZERO, &[], &[], controls);
    SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
}

/// Like [`control_sim`] with a dummy standing on `dummy`.
pub(super) fn control_sim_with_dummy(controls: &[(Vec3, Vec3)], dummy: Vec3) -> SearchlightSim {
    let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], controls);
    let arena = Arc::new(Arena {
        dummy_spawns: vec![dummy],
        ..(*arena).clone()
    });
    SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
}

/// A post 0.6 m wide and 2 m tall whose near face is `distance` m in front of the origin.
pub(super) fn post_at(distance: f32) -> (Vec3, Vec3) {
    (
        Vec3::new(-0.3, 0.0, distance),
        Vec3::new(0.3, 2.0, distance + 0.4),
    )
}

/// A post just behind the player at the origin.
pub(super) fn post_behind() -> (Vec3, Vec3) {
    (Vec3::new(-0.3, 0.0, -1.4), Vec3::new(0.3, 2.0, -1.0))
}

/// The eight corners of `volume` in the body frame.
pub(super) fn volume_corners(volume: &HitVolume) -> Vec<Vec3> {
    let half = volume.half_extents;
    [-1.0, 1.0]
        .into_iter()
        .flat_map(|sx| {
            [-1.0, 1.0].into_iter().flat_map(move |sy| {
                [-1.0, 1.0]
                    .into_iter()
                    .map(move |sz| Vec3::new(sx * half.x, sy * half.y, sz * half.z))
            })
        })
        .map(|local| volume.offset + volume.rotation * local)
        .collect()
}

/// What a ray cast from 3 m in front of the player at the body-frame point `centre`, straight
/// at it, strikes first.
pub(super) fn struck_at(sim: &SearchlightSim, centre: Vec3) -> Option<SurfaceTag> {
    let state = sim.player();
    let facing = Quat::from_rotation_y(state.yaw);
    let aim = state.position + facing * centre;
    let forward = facing * Vec3::Z;
    resolve_shot(
        &sim.world,
        ShotRay {
            origin: aim + forward * 3.0,
            direction: -forward,
            range: 10.0,
            ignore: None,
        },
    )
    .map(|strike| strike.tag)
}

/// Ticks `sim` for `ticks` ticks holding `side` with god mode on, and returns all feedback.
pub(super) fn run_leaning(
    sim: &mut SearchlightSim,
    side: Option<LeanSide>,
    ticks: usize,
) -> Vec<Feedback> {
    let command = SearchlightCommand {
        lean: side,
        god_mode: true,
        ..SearchlightCommand::default()
    };
    let mut feedback = Vec::new();
    for _ in 0..ticks {
        sim.tick(&command, DT);
        feedback.extend(sim.drain_feedback());
    }
    feedback
}

pub(super) fn enemy_fired_count(feedback: &[Feedback]) -> usize {
    feedback
        .iter()
        .filter(|fb| matches!(fb, Feedback::EnemyFired { .. }))
        .count()
}

pub(super) fn parts_hit(feedback: &[Feedback]) -> Vec<BodyPart> {
    feedback
        .iter()
        .filter_map(|fb| match fb {
            Feedback::PlayerHit { part, .. } => Some(*part),
            _ => None,
        })
        .collect()
}

/// The player's volume for `part` among six in [`BodyPart::ALL`] order or any other.
pub(super) fn volume_of(volumes: &[HitVolume; 6], part: BodyPart) -> HitVolume {
    *volumes
        .iter()
        .find(|v| v.tag == SurfaceTag::Player(part).into())
        .expect("the player has a volume for every part")
}

/// The body-frame heights of the hip band the lean opens in `volumes`: from the lower of the
/// legs' tops and the torso's lowest bottom corner, up to the highest point of the torso's
/// and arms' bottom edges.
pub(super) fn hip_band(volumes: &[HitVolume; 6]) -> (f32, f32) {
    let bottom_corners = |part| {
        let v = volume_of(volumes, part);
        [-1.0, 1.0].into_iter().flat_map(move |sx| {
            [-1.0, 1.0].into_iter().map(move |sz| {
                let local = Vec3::new(
                    sx * v.half_extents.x,
                    -v.half_extents.y,
                    sz * v.half_extents.z,
                );
                (v.offset + v.rotation * local).y
            })
        })
    };
    let leg_top = |part| {
        let v = volume_of(volumes, part);
        v.offset.y + v.half_extents.y
    };
    let torso = bottom_corners(BodyPart::Torso);
    let arms = bottom_corners(BodyPart::LeftArm).chain(bottom_corners(BodyPart::RightArm));
    let lowest_torso = bottom_corners(BodyPart::Torso).fold(f32::INFINITY, f32::min);
    let low = leg_top(BodyPart::LeftLeg)
        .min(leg_top(BodyPart::RightLeg))
        .min(lowest_torso);
    let high = torso.chain(arms).fold(f32::NEG_INFINITY, f32::max);
    (low, high)
}

/// How far `sim`'s player gets over the next 60 ticks of walking forward.
pub(super) fn walked(sim: &mut SearchlightSim) -> f32 {
    let start = sim.player().position;
    hold(sim, &walking(None), 60);
    let end = sim.player().position;
    Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
}

pub(super) fn movement_speed(sim: &SearchlightSim, source: SourceLabel) -> Vec<Verb> {
    explain(Stat::MovementSpeed, &sim.stat_contributions())
        .into_iter()
        .filter(|c| c.source == source)
        .map(|c| c.verb)
        .collect()
}

/// Holding `forward` and `right` input, with `sprint` held or not and `lean` held.
pub(super) fn moving(
    forward: f32,
    right: f32,
    lean: Option<LeanSide>,
    sprint: bool,
) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward,
            right,
            ..CharacterCommand::default()
        },
        lean,
        sprint,
        ..SearchlightCommand::default()
    }
}

/// How far `sim`'s player gets over `ticks` ticks of `command`.
pub(super) fn covered(sim: &mut SearchlightSim, command: &SearchlightCommand, ticks: usize) -> f32 {
    let start = sim.player().position;
    hold(sim, command, ticks);
    let end = sim.player().position;
    Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
}

pub(super) fn ground_speed(sim: &SearchlightSim) -> f32 {
    let velocity = sim.player().velocity;
    Vec2::new(velocity.x, velocity.z).length()
}

/// Ticks of a stand-or-crouch leg: 0.3 s at 60 Hz, as shipped.
pub(super) const CROUCH_TICKS: usize = 18;

/// Height of the standing eye above the floor, in metres.
pub(super) const STANDING_EYE: f32 = 1.63;

/// Height of the crouched eye above the floor, in metres.
pub(super) const CROUCHED_EYE: f32 = 1.05;

/// How far the eye may sit from a stated height and still be there, in metres.
pub(super) const EYE_TOLERANCE: f32 = 0.01;

/// The test tuning with the shipped crouch leg.
pub(super) fn crouching_config() -> SimConfig {
    let mut config = test_config(rifle_with(30), vec![]);
    config.move_settings.crouch_ticks = u16::try_from(CROUCH_TICKS).expect("a short leg");
    config
}

pub(super) fn crouch_press() -> SearchlightCommand {
    SearchlightCommand {
        crouch: true,
        ..SearchlightCommand::default()
    }
}

/// A standing player on `world` who has landed and come to rest.
pub(super) fn settled_on(world: PhysicsWorld) -> SearchlightSim {
    let mut sim = SearchlightSim::new(world, Vec3::ZERO, &[], crouching_config());
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim
}

/// A player on `world` who has pressed crouch and come to rest crouched.
pub(super) fn crouched_on(world: PhysicsWorld) -> SearchlightSim {
    let mut sim = settled_on(world);
    sim.tick(&crouch_press(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "pressing crouch never crouched the player"
    );
    sim
}

/// Ticks of a crouch-or-prone leg: 0.7 s at 60 Hz, as shipped.
pub(super) const PRONE_TICKS: usize = 42;

pub(super) const PRONE_EYE: f32 = 0.35;

/// The test tuning with the shipped crouch and prone legs.
pub(super) fn prone_config() -> SimConfig {
    let mut config = crouching_config();
    config.move_settings.prone_ticks = u16::try_from(PRONE_TICKS).expect("a short leg");
    config
}

pub(super) fn prone_press() -> SearchlightCommand {
    SearchlightCommand {
        prone: true,
        ..SearchlightCommand::default()
    }
}

/// A standing player on `world`, on the prone tuning, who has landed and come to rest.
pub(super) fn settled_for_prone_on(world: PhysicsWorld) -> SearchlightSim {
    let mut sim = SearchlightSim::new(world, Vec3::ZERO, &[], prone_config());
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim
}

/// A player on `world` who has pressed prone and come to rest lying down.
pub(super) fn prone_on(world: PhysicsWorld) -> SearchlightSim {
    let mut sim = settled_for_prone_on(world);
    sim.tick(&prone_press(), DT);
    hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
        "pressing prone never laid the player down"
    );
    sim
}

/// A floor and a slab 1.2 m above it, over the ground from 2 to 5 m ahead of the spawn.
pub(super) fn overhang_world() -> PhysicsWorld {
    world_with(&[
        (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
        (Vec3::new(-3.0, 1.2, 2.0), Vec3::new(3.0, 2.5, 5.0)),
    ])
}

/// Walks `sim`'s player forward until it stands at least as far as `z` along the floor.
pub(super) fn walk_to(sim: &mut SearchlightSim, z: f32) {
    for _ in 0..600 {
        if sim.player().position.z >= z {
            return;
        }
        sim.tick(&walking(None), DT);
    }
    panic!(
        "the player never reached z = {z}, it is at {:?}",
        sim.player().position
    );
}

/// A crouched player under the middle of the overhang, who has pressed crouch there and been
/// refused.
pub(super) fn refused_under_the_overhang() -> SearchlightSim {
    const UNDERSIDE: f32 = 1.2;
    let mut sim = crouched_on(overhang_world());
    walk_to(&mut sim, 3.5);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    sim.tick(&crouch_press(), DT);
    let mut highest = sim.player_eye().y;
    for _ in 0..(CROUCH_TICKS + 60) {
        sim.tick(&idle(), DT);
        highest = highest.max(sim.player_eye().y);
    }

    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "the player stood up into the overhang"
    );
    assert!(
        highest < UNDERSIDE,
        "the eye rose to {highest} m, into the 1.2 m overhang"
    );
    sim
}

/// A floor and a slab 0.6 m above it, over the ground from 2 to 5 m ahead of the spawn.
pub(super) fn gap_world() -> PhysicsWorld {
    world_with(&[
        (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0)),
        (Vec3::new(-3.0, 0.6, 2.0), Vec3::new(3.0, 2.5, 5.0)),
    ])
}

/// Walks `sim`'s player forward until it is at least as far as `z` along the floor, at
/// whatever pace its stance gives.
pub(super) fn crawl_to(sim: &mut SearchlightSim, z: f32) {
    for _ in 0..1500 {
        if sim.player().position.z >= z {
            return;
        }
        sim.tick(&walking(None), DT);
    }
    panic!(
        "the player never reached z = {z}, it is at {:?}",
        sim.player().position
    );
}

/// A prone player under the middle of the gap, who has pressed `press` there and been
/// refused.
pub(super) fn refused_under_the_gap(press: &SearchlightCommand) -> SearchlightSim {
    const UNDERSIDE: f32 = 0.6;
    let mut sim = prone_on(gap_world());
    crawl_to(&mut sim, 3.5);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    sim.tick(press, DT);
    let mut highest = sim.player_eye().y;
    for _ in 0..(CROUCH_TICKS + PRONE_TICKS + 60) {
        sim.tick(&idle(), DT);
        highest = highest.max(sim.player_eye().y);
    }

    let state = sim.player();
    assert_eq!(
        (state.stance, state.from),
        (moho_physics::Stance::Prone, moho_physics::Stance::Prone),
        "the player rose into the gap"
    );
    assert!(
        highest < UNDERSIDE,
        "the eye rose to {highest} m, into the 0.6 m gap"
    );
    sim
}

pub(super) fn prone_turn_per_tick() -> f32 {
    crate::tuning::SHIPPED_STANCE.prone_turn_rate * DT
}

/// [`scene_aiming_at`] on the prone tuning.
pub(super) fn prone_scene_aiming_at(boxes: &[(Vec3, Vec3)], aim_at: BodyPart) -> SearchlightSim {
    let enemy = Vec3::new(0.0, 0.0, 8.0);
    let toward_crate = enemy + Vec3::new(0.0, 0.0, -0.3);
    let arena = arena_with(boxes, Vec3::ZERO, &[enemy], &[toward_crate]);
    let mut config = prone_config();
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = aim_at;
    SearchlightSim::with_start(arena, config, Start::Empty)
}

/// What a ray from 3 m ahead of the player, straight at `above_feet` (in the body's facing
/// frame, measured from the feet on a floor at y = 0), strikes first.
pub(super) fn struck_from_the_feet(sim: &SearchlightSim, above_feet: Vec3) -> Option<SurfaceTag> {
    let state = sim.player();
    let facing = Quat::from_rotation_y(state.yaw);
    let feet = Vec3::new(state.position.x, 0.0, state.position.z);
    let forward = facing * Vec3::Z;
    resolve_shot(
        &sim.world,
        ShotRay {
            origin: feet + facing * above_feet + forward * 3.0,
            direction: -forward,
            range: 10.0,
            ignore: None,
        },
    )
    .map(|strike| strike.tag)
}

/// `sim`'s player turned `yaw` radians and left to settle. A prone player turns at most the
/// prone rate a tick, so the turn is spread over as many ticks as it takes.
pub(super) fn turned(mut sim: SearchlightSim, yaw: f32) -> SearchlightSim {
    let lying = sim.player().stance == moho_physics::Stance::Prone;
    let cap = prone_turn_per_tick();
    let ticks = if lying {
        (yaw.abs() / cap).ceil() as usize
    } else {
        1
    };
    let step = yaw / ticks.max(1) as f32;
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: step,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    hold(&mut sim, &turn, ticks.max(1));
    hold(&mut sim, &idle(), 2);
    sim
}

/// What a ray straight down onto `above_feet` (in the body's facing frame, measured from the
/// feet on a floor at y = 0) from 3 m over it strikes first.
pub(super) fn struck_from_above(sim: &SearchlightSim, above_feet: Vec3) -> Option<SurfaceTag> {
    let state = sim.player();
    let facing = Quat::from_rotation_y(state.yaw);
    let feet = Vec3::new(state.position.x, 0.0, state.position.z);
    resolve_shot(
        &sim.world,
        ShotRay {
            origin: feet + facing * above_feet + Vec3::Y * 3.0,
            direction: Vec3::NEG_Y,
            range: 10.0,
            ignore: None,
        },
    )
    .map(|strike| strike.tag)
}

pub(super) const L: usize = LOAD_TICKS as usize;

pub(super) fn loading(magazine: Source, from: usize) -> SearchlightCommand {
    asking(InventoryCommand::Load { magazine, from })
}

/// A sim on a flat floor knowing the test rounds, carrying `inventory`.
pub(super) fn loading_sim(
    rifle: Firearm,
    spares: Vec<Magazine>,
    inventory: Vec<Item>,
) -> SearchlightSim {
    let mut config = with_round_defs(test_config(rifle, spares));
    config.loadout = config.loadout.with_inventory(inventory);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

pub(super) fn idle_for(sim: &mut SearchlightSim, ticks: usize) {
    run(sim, &vec![idle(); ticks]);
}

pub(super) fn magazine_at(sim: &SearchlightSim, index: usize) -> &Magazine {
    match &sim.loadout().inventory()[index] {
        Item::Magazine(magazine) => magazine,
        other => panic!("expected a magazine at {index}, got {other:?}"),
    }
}

/// The rounds in the box at inventory `index`, or `None` when it holds no box.
pub(super) fn boxed_in(sim: &SearchlightSim, index: usize) -> Option<u32> {
    match sim.loadout().inventory().get(index) {
        Some(Item::AmmoBox(held)) => Some(held.count()),
        _ => None,
    }
}

pub(super) fn bandage() -> Item {
    Item::Other(ItemId::new("bandage"))
}

pub(super) fn sim_rounds(sim: &SearchlightSim) -> (bool, u32) {
    (sim.rifle().is_chambered(), sim.rifle().magazine().rounds())
}

/// The hit volume of dummy 0's `part`, in the body frame.
pub(super) fn dummy_volume(part: BodyPart) -> HitVolume {
    let tag = SurfaceTag::Part { target: 0, part };
    dummy_hit_volumes(0)
        .into_iter()
        .find(|v| v.tag == tag.into())
        .expect("a volume per part")
}

/// A sim on a long floor, the player at the origin facing +Z and one dummy `distance`
/// metres ahead; the player's eye is level with the centre of the dummy's `part`.
pub(super) fn dummy_ahead(distance: f32, part: BodyPart, mut config: SimConfig) -> SearchlightSim {
    crate::test_support::set_eye_above_centre(&mut config, dummy_volume(part).offset.y);
    SearchlightSim::new(
        long_floor(),
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, distance)],
        config,
    )
}

/// Ticks `ticks` times, `first` on the first and nothing pressed after, with `first`'s host
/// levels on every tick; returns each tick's feedback.
pub(super) fn fire_and_wait(
    sim: &mut SearchlightSim,
    first: SearchlightCommand,
    ticks: usize,
) -> Vec<Vec<Feedback>> {
    let rest = SearchlightCommand {
        fire: false,
        ..first
    };
    let mut script = vec![first];
    script.extend(std::iter::repeat_n(rest, ticks - 1));
    run(sim, &script)
}

/// A pull with the gravity of rounds off, so a round arrives at the speed it left at.
pub(super) fn pull_without_gravity() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        round_gravity: GravityScale::new(0.0).expect("a valid scale"),
        ..idle()
    }
}
