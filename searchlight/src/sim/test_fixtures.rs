//! Helpers that the per-system test modules of `sim` share.

use moho_physics::CharacterCommand;

use super::*;
use crate::input::InventoryCommand;
use crate::test_support::{
    DT, LOAD_TICKS, arena_with, arena_with_controls, carrying, flat_floor, long_floor, mag,
    rifle_from, test_config, with_round_defs,
};

pub(super) fn rifle_with(rounds: u32) -> Firearm {
    rifle_from(mag(30, rounds))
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

/// A sim over a flat floor with `boxes` as walls and `controls` as next-wave posts, the
/// player at the origin facing +Z and no enemies.
pub(super) fn control_sim(boxes: &[(Vec3, Vec3)], controls: &[(Vec3, Vec3)]) -> SearchlightSim {
    let arena = arena_with_controls(boxes, Vec3::ZERO, &[], &[], controls);
    SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
}

/// A post 0.6 m wide and 2 m tall whose near face is `distance` m in front of the origin.
pub(super) fn post_at(distance: f32) -> (Vec3, Vec3) {
    (
        Vec3::new(-0.3, 0.0, distance),
        Vec3::new(0.3, 2.0, distance + 0.4),
    )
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

pub(super) fn hit(feedback: &[Feedback]) -> bool {
    feedback
        .iter()
        .any(|fb| matches!(fb, Feedback::Hit { target: 0, .. }))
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

/// Where the enemy of a loot sim stands, and so lies once dead: 1.5 m ahead of the player.
pub(super) const BODY_AT: Vec3 = Vec3::new(0.0, 0.0, 1.5);

pub(super) fn two_magazines() -> Remains {
    Remains {
        carried: vec![Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 30))],
        ..Remains::default()
    }
}

pub(super) fn rag() -> Item {
    Item::Other(Piece::new(ItemId::new("rag")))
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

/// A sim whose player opened the body and whose screen is open.
pub(super) fn looting_sim(config: SimConfig) -> SearchlightSim {
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    let (done, _) = search(&mut sim, 30);
    assert!(done.is_some(), "the body never opened");
    assert_eq!(sim.looting(), Some(0));
    sim
}

/// Where a second enemy stands, facing the player and out of the body's way.
const KILLER_AT: Vec3 = Vec3::new(-6.0, 0.0, 6.0);

/// A sim with a body at [`BODY_AT`] and a living enemy that shoots the player on sight
/// after a long reaction, for `damage` a shot.
pub(super) fn sim_with_a_body_and_a_shooter(damage: u32) -> SearchlightSim {
    let mut config = test_config(rifle_with(30), vec![]);
    config.enemy.patrol_speed = 0.0;
    config.enemy.reaction_ticks = 60;
    config.enemy.damage = damage;
    config.enemy_remains = two_magazines();
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[BODY_AT, KILLER_AT],
        &[Vec3::new(-3.0, 0.0, 3.0)],
    );
    let mut sim = SearchlightSim::start(arena, config);
    sim.tick(&idle(), DT);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.drain_feedback();
    sim
}

/// The index, counted from the sim's start, of the tick on which the shooter kills a player
/// who does nothing.
pub(super) fn death_tick() -> usize {
    let mut sim = sim_with_a_body_and_a_shooter(100);
    (0..300)
        .find(|_| {
            sim.tick(&idle(), DT);
            sim.drain_feedback().contains(&Feedback::PlayerDied)
        })
        .expect("the shooter never killed the player")
}

/// A sim on open ground whose player carries `kg` against 30 kg of capacity.
pub(super) fn load_sim(kg: f32) -> SearchlightSim {
    let config = carrying(test_config(rifle_with(5), vec![]), kg);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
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
    Item::Rig(Piece::new(ItemId::new(id)))
}

pub(super) fn held_model() -> Arc<moho_level::Model> {
    let path = crate::assets_root().join(crate::body::PLAYER_BODY);
    Arc::new(moho_level::load_model(&path).expect("the placeholder player body loads"))
}

pub(super) fn base_clip(sim: &SearchlightSim, model: &moho_level::Model) -> String {
    let animator = sim.player_animator().expect("the sim has a player body");
    model.clips()[animator.base().clip()]
        .name()
        .expect("the clip is named")
        .to_owned()
}

pub(super) fn walk_forward() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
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

/// A sim on a flat floor with the shipped start kit and the definitions of `gives`, as the
/// proving ground launches with them.
pub(super) fn taking_sim(gives: &[&str]) -> SearchlightSim {
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content");
    let gives: Vec<ItemId> = gives.iter().map(|id| ItemId::new(*id)).collect();
    let config = crate::tuning::shipped_with_gives(
        &roots,
        crate::kit::START_KIT_ID,
        crate::kit::ENEMY_KIT_ID,
        &gives,
    )
    .expect("the shipped content and the gives load");
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

/// Takes one of each of `items`, as using each one's post once does.
pub(super) fn take(sim: &mut SearchlightSim, items: &[&str]) {
    for item in items {
        sim.give(&ItemId::new(*item), std::num::NonZeroU32::MIN);
    }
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
    Item::Other(Piece::new(ItemId::new("bandage")))
}

/// Ticks of a stand-or-crouch leg: 0.3 s at 60 Hz, as shipped.
pub(super) const CROUCH_TICKS: usize = 18;

/// Height of the standing eye above the floor, in metres.
pub(super) const STANDING_EYE: f32 = 1.63;

/// Height of the crouched eye above the floor, in metres.
pub(super) const CROUCHED_EYE: f32 = 1.05;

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

/// A command that holds sprint and forward, with a crouch press when `crouch`.
pub(super) fn sprinting(crouch: bool) -> SearchlightCommand {
    SearchlightCommand {
        crouch,
        ..moving(1.0, 0.0, None, true)
    }
}

pub(super) fn jump_held() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

/// Every hit in `ticks`: its tick, part and point.
pub(super) fn hits_in(ticks: &[Vec<Feedback>]) -> Vec<(usize, BodyPart, Vec3)> {
    ticks
        .iter()
        .enumerate()
        .flat_map(|(tick, feedback)| {
            feedback.iter().filter_map(move |fb| match fb {
                Feedback::Hit { part, point, .. } => Some((tick, *part, *point)),
                _ => None,
            })
        })
        .collect()
}
