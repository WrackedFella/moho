//! The weapon on a ladder: put away on getting on, drawn again on leaving, deaf to every weapon
//! key meanwhile; and what else happens to a player on one: pushing off, being shot, dying, and
//! a climb restored halfway.
//!
//! The ladders stand against a tower whose front face is the plane z = 5, facing -Z: its foot is
//! (0, 0, 5) and its climb line is z = 4.45. A player at the bottom stands in front of it looking
//! along +Z. The rifle takes [`DRAW`] ticks to draw.

use std::f32::consts::PI;

use moho_physics::first_person_view;

use super::test_fixtures::*;
use super::*;
use crate::input::InventoryCommand;
use crate::ladder::Ladder;
use crate::test_support::{
    DT, ammo_box, arena_with, flat_floor, mag, named, test_config, weighing, with_ladders,
    with_round_defs,
};

const FOOT: Vec3 = Vec3::new(0.0, 0.0, 5.0);
const OUT: Vec3 = Vec3::NEG_Z;
const CLEAR: f32 = 4.0;
/// A player at the foot of the ladder, 1.1 m from the rungs and facing them.
const AT_BOTTOM: Vec3 = Vec3::new(0.0, 0.0, 3.9);
/// Ticks getting on takes at most, with room to spare.
const GET_ON_TICKS: usize = 180;
/// Ticks a climb to the top takes at most.
const CLIMB_TICKS: usize = 600;
/// Ticks the rifle takes to draw.
const DRAW: u32 = 6;
/// Metres a second a push off the ladder leaves at.
const PUSH_SPEED: f32 = 3.0;

fn ladder() -> Ladder {
    Ladder::new(FOOT, OUT, CLEAR).expect("a tall level ladder")
}

/// The tower the ladder leans on: a block whose front face is z = 5.
fn tower() -> (Vec3, Vec3) {
    (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, CLEAR, 9.0))
}

fn rifle_def() -> FirearmDef {
    FirearmDef {
        slot: WeaponSlotKind::LongGun,
        draw_ticks: DRAW,
        one_handed: false,
        well: MagazineWell::new("test"),
        fire: FireBehaviour::SemiAuto,
        cooldown_ticks: 3,
        remove_ticks: 4,
        seat_ticks: 6,
        charge_ticks: 0,
        check_ticks: crate::test_support::TEST_CHECK_TICKS,
        check_look_at: crate::test_support::test_look_at(),
        muzzle_velocity_factor: VelocityFactor::default(),
        muzzle: MuzzleOffset::new(0.0, 0.0, 0.87).expect("a muzzle in range"),
    }
}

/// A loaded rifle that takes [`DRAW`] ticks to draw, with one spare magazine on the rig.
fn config() -> SimConfig {
    let item = ItemId::new("test_rifle");
    let mut config = test_config(rifle_with(30).with_item(item.clone()), vec![mag(30, 30)]);
    config.weapons.insert(item, rifle_def());
    config
}

/// A pistol of item `test_pistol` with a magazine of 9 rounds of 15: one is chambered.
fn a_pistol() -> Firearm {
    let spec = MagazineSpec {
        well: MagazineWell::new("pistol"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 15,
    };
    let magazine = Magazine::filled(
        ItemId::new("pistol_mag"),
        &spec,
        &ItemId::new("test_round"),
        9,
    )
    .expect("the rounds fit the magazine");
    Firearm::loaded(MagazineWell::new("pistol"), magazine)
        .expect("the magazine is of the gun's well")
        .with_item(ItemId::new("test_pistol"))
}

/// `config` with a pistol in the sidearm slot and a spare magazine of the rifle in the inventory.
fn with_a_pistol_and_a_bagged_magazine(mut config: SimConfig) -> SimConfig {
    let def = FirearmDef {
        slot: WeaponSlotKind::Sidearm,
        draw_ticks: 3,
        one_handed: true,
        well: MagazineWell::new("pistol"),
        ..rifle_def()
    };
    let item = ItemDef {
        class: ItemClass::Weapon,
        kind: ItemKind::Weapon(def.clone()),
        ..named("Pistol", weighing(0.0))
    };
    config.carry.items.insert(ItemId::new("test_pistol"), item);
    config.carry.items.insert(
        ItemId::new("pistol_mag"),
        named("Pistol magazine", weighing(0.0)),
    );
    config.weapons.insert(ItemId::new("test_pistol"), def);
    config.loadout = config
        .loadout
        .clone()
        .with_sidearm(a_pistol())
        .with_inventory(vec![Item::Magazine(mag(30, 30))]);
    config
}

fn arena() -> Arc<crate::arena::Arena> {
    with_ladders(arena_with(&[tower()], AT_BOTTOM, &[], &[]), &[ladder()])
}

/// A sim on the tower's arena with no enemy, the player on the floor point `AT_BOTTOM` and settled.
fn ladder_sim_with(config: SimConfig) -> SearchlightSim {
    let mut sim = SearchlightSim::with_start(arena(), config, Start::Empty);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim
}

fn ladder_sim() -> SearchlightSim {
    ladder_sim_with(config())
}

/// The point the player's feet stand on.
fn feet(sim: &SearchlightSim) -> Vec3 {
    feet_of(sim.character_body(), &sim.player())
}

fn climbing(forward: f32) -> SearchlightCommand {
    moving(forward, 0.0, None, false)
}

/// `command` with the trigger going down, and held, this tick.
fn firing(command: SearchlightCommand) -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        fire_held: true,
        ..command
    }
}

fn switching(slot: WeaponSlot) -> SearchlightCommand {
    SearchlightCommand {
        switch: Some(slot),
        ..idle()
    }
}

/// Presses use once, asserting the press put the player on the ladder, and lets the getting on
/// finish.
fn get_on(sim: &mut SearchlightSim) {
    sim.tick(&using(), DT);
    assert_eq!(
        sim.on_ladder(),
        Some(0),
        "the use press did not put the player on the ladder"
    );
    hold(sim, &idle(), GET_ON_TICKS);
    assert_eq!(sim.on_ladder(), Some(0), "the player left while getting on");
}

/// Ticks `sim` on `command` until `done`, returning the ticks it took.
///
/// # Panics
/// If `done` is still false after `limit` ticks, saying what `what` waited for.
fn until(
    sim: &mut SearchlightSim,
    command: &SearchlightCommand,
    limit: usize,
    what: &str,
    done: impl Fn(&SearchlightSim) -> bool,
) -> usize {
    for tick in 1..=limit {
        sim.tick(command, DT);
        if done(sim) {
            return tick;
        }
    }
    panic!("{what}: not within {limit} ticks, feet at {:?}", feet(sim));
}

/// A player on the ladder who has climbed to 2 m and stopped there.
fn halfway_up_with(config: SimConfig) -> SearchlightSim {
    let mut sim = ladder_sim_with(config);
    get_on(&mut sim);
    until(
        &mut sim,
        &climbing(1.0),
        CLIMB_TICKS,
        "climbing to 2 m",
        |s| feet(s).y >= 2.0,
    );
    hold(&mut sim, &idle(), 10);
    assert_eq!(sim.on_ladder(), Some(0), "the player left while climbing");
    sim
}

fn halfway_up() -> SearchlightSim {
    halfway_up_with(config())
}

/// Every tick's feedback from the one on which `sim`'s player left the ladder, index 0, for
/// `after` ticks more. Each tick holds the trigger, `leaving` until the ladder is left and
/// nothing else after. Checks the weapon is away and unfired until the tick of leaving, and that
/// it reads `on_the_floor` on that tick, as it did before it went.
fn after_leaving(
    sim: &mut SearchlightSim,
    leaving: SearchlightCommand,
    after: usize,
    on_the_floor: &WeaponReadout,
) -> Vec<Vec<Feedback>> {
    sim.drain_feedback();
    let mut log = Vec::new();
    for waited in 0..=CLIMB_TICKS {
        assert!(sim.is_away(), "the weapon was in hand on the ladder");
        assert_eq!(
            sim.weapon_readout(),
            WeaponReadout::empty(),
            "a weapon panel row shows on the ladder"
        );
        sim.tick(&firing(leaving), DT);
        let feedback = sim.drain_feedback();
        if sim.on_ladder().is_none() {
            assert_eq!(
                sim.weapon_readout(),
                *on_the_floor,
                "the weapon came back changed"
            );
            log.push(feedback);
            break;
        }
        assert!(
            !feedback.contains(&Feedback::Fired),
            "a shot left the ladder on tick {waited}"
        );
        assert!(waited < CLIMB_TICKS, "the player never left the ladder");
    }
    for _ in 0..after {
        sim.tick(&firing(idle()), DT);
        log.push(sim.drain_feedback());
    }
    assert_eq!(
        sim.loadout().held_slot(),
        WeaponSlot::Primary,
        "another weapon came back"
    );
    assert!(!sim.is_away(), "the weapon never came back");
    assert_eq!(
        log.iter()
            .filter(|fb| fb.contains(&Feedback::Drawn))
            .count(),
        1,
        "drawn not once: {log:?}"
    );
    log
}

/// The tick, counted from the one the ladder was left on, each of `log`'s ticks a given feedback
/// was made on.
fn ticks_with(log: &[Vec<Feedback>], wanted: &Feedback) -> Vec<usize> {
    log.iter()
        .enumerate()
        .filter(|(_, feedback)| feedback.contains(wanted))
        .map(|(tick, _)| tick)
        .collect()
}

#[test]
fn leaving_a_ladder_draws_the_rifle_for_its_full_draw_time() {
    let ways = [
        ("stepping off at the top", climbing(1.0)),
        ("stepping off at the bottom", climbing(-1.0)),
        ("letting go", using()),
    ];
    let on_the_floor = ladder_sim().weapon_readout();

    for (way, leaving) in ways {
        let mut sim = halfway_up();
        assert!(sim.is_away(), "{way}: the weapon is in hand on the ladder");

        let log = after_leaving(&mut sim, leaving, DRAW as usize + 6, &on_the_floor);

        assert_eq!(
            ticks_with(&log, &Feedback::Drawn),
            [DRAW as usize],
            "{way}: the rifle is drawn after its draw time"
        );
        assert_eq!(
            ticks_with(&log, &Feedback::Fired).first().copied(),
            Some(DRAW as usize),
            "{way}: the first shot, with the trigger held from the start"
        );
    }
}

#[test]
fn a_rifle_comes_back_with_its_load_magazine_and_name() {
    let mut sim = ladder_sim();
    let before = sim.weapon_readout();
    let spare = sim.rig().slots().to_vec();
    get_on(&mut sim);
    assert!(sim.is_away(), "getting on did not put the weapon away");
    hold(&mut sim, &firing(idle()), 20);

    sim.tick(&using(), DT);
    hold(&mut sim, &idle(), DRAW as usize + 2);

    assert_eq!(sim.weapon_readout(), before);
    assert_eq!(sim.rig().slots(), spare);
}

#[test]
fn weapon_keys_do_nothing_on_a_ladder() {
    let keys = [
        ("fire", firing(idle())),
        (
            "fire pressed",
            SearchlightCommand {
                fire: true,
                ..idle()
            },
        ),
        ("reload", reload()),
        (
            "check",
            SearchlightCommand {
                check: true,
                ..idle()
            },
        ),
        ("the primary key", switching(WeaponSlot::Primary)),
        ("the secondary key", switching(WeaponSlot::Secondary)),
        ("the sidearm key", switching(WeaponSlot::Sidearm)),
        (
            "low ready",
            SearchlightCommand {
                low_ready: Some(CarryRequest::Lower),
                ..idle()
            },
        ),
        (
            "a hand reload from the bag",
            asking(InventoryCommand::HandReload {
                from: Source::Inventory(0),
            }),
        ),
    ];

    for (key, command) in keys {
        let mut sim = ladder_sim_with(with_a_pistol_and_a_bagged_magazine(config()));
        get_on(&mut sim);
        assert!(
            sim.is_away(),
            "{key}: getting on did not put the weapon away"
        );
        let rifle = sim.rifle().clone();
        let bag = sim.loadout().inventory().to_vec();
        let rig = sim.rig().slots().to_vec();
        let carry = sim.chosen_carry();
        sim.drain_feedback();

        hold(&mut sim, &command, 40);

        assert_eq!(sim.on_ladder(), Some(0), "{key}: let go");
        assert!(sim.is_away(), "{key}: the weapon came out");
        assert_eq!(
            sim.weapon_readout(),
            WeaponReadout::empty(),
            "{key}: the weapon shows"
        );
        assert_eq!(sim.drain_feedback(), [], "{key}: something happened");
        assert_eq!(*sim.rifle(), rifle, "{key}: the rifle changed");
        assert_eq!(sim.loadout().inventory(), bag, "{key}: the bag changed");
        assert_eq!(sim.rig().slots(), rig, "{key}: the rig changed");
        assert_eq!(sim.chosen_carry(), carry, "{key}: the carry changed");
        assert!(!sim.is_reloading(), "{key}: a reload started");
        assert!(sim.check_view().is_none(), "{key}: a check started");
    }
}

#[test]
fn a_magazine_load_request_does_not_start_a_load_on_a_ladder() {
    let mut config = with_round_defs(config());
    config.loadout = config
        .loadout
        .clone()
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = ladder_sim_with(config);
    get_on(&mut sim);
    let bag = sim.loadout().inventory().to_vec();
    sim.drain_feedback();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 4 * L);

    assert_eq!(sim.on_ladder(), Some(0), "the player is on the ladder");
    assert_eq!(sim.loading(), None, "a load started");
    assert_eq!(sim.loadout().inventory(), bag, "the bag changed");
    assert_eq!(magazine_at(&sim, 0).rounds(), 0, "a round went in");
    assert_eq!(boxed_in(&sim, 1), Some(10), "a round left the box");
}

#[test]
fn getting_on_mid_reload_keeps_the_finished_stages() {
    let mut sim = ladder_sim();
    sim.tick(&reload(), DT);
    until(&mut sim, &idle(), 10, "the old magazine coming out", |s| {
        s.rifle().magazine().is_none()
    });
    let bag = sim.loadout().inventory().to_vec();
    let rig = sim.rig().slots().to_vec();
    assert!(sim.is_reloading(), "the reload is still under way");
    assert!(!bag.is_empty(), "the old magazine went to the bag");

    sim.tick(&using(), DT);
    hold(&mut sim, &idle(), 40);

    assert_eq!(sim.on_ladder(), Some(0), "the player is on the ladder");
    assert!(sim.is_away(), "the weapon is put away");
    assert!(!sim.is_reloading(), "the reload went on");
    assert!(sim.reload_view().is_none(), "a reload is still shown");
    assert_eq!(
        sim.rifle().magazine(),
        None,
        "the finished stage was undone"
    );
    assert_eq!(sim.loadout().inventory(), bag, "the stowed magazine moved");
    assert_eq!(sim.rig().slots(), rig, "the spare magazine moved");

    sim.tick(&using(), DT);
    hold(&mut sim, &idle(), DRAW as usize + 2);
    sim.tick(&reload(), DT);
    hold(&mut sim, &idle(), 40);

    assert_eq!(sim.on_ladder(), None, "the player let go");
    assert_eq!(
        sim.rifle().magazine(),
        Some(&mag(30, 30)),
        "the next reload seats the spare from where it stopped"
    );
}

#[test]
fn getting_on_stops_a_magazine_load() {
    let mut config = with_round_defs(config());
    config.loadout = config
        .loadout
        .clone()
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = ladder_sim_with(config);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);
    let loaded = magazine_at(&sim, 0).rounds();
    let boxed = boxed_in(&sim, 1);
    assert!(sim.loading().is_some(), "the load is under way");
    assert!(loaded > 0, "no round went in before getting on");

    sim.tick(&using(), DT);
    let at_the_press = (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1));
    idle_for(&mut sim, 4 * L);

    assert_eq!(sim.on_ladder(), Some(0), "the player is on the ladder");
    assert_eq!(sim.loading(), None, "the load went on");
    assert_eq!(
        (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1)),
        at_the_press,
        "rounds went in on the ladder"
    );
    assert!(at_the_press.0 >= loaded, "the rounds loaded were taken out");
    assert!(at_the_press.1 <= boxed, "the box was refilled");
}

#[test]
fn space_leaves_along_the_view() {
    let views = [
        ("facing away, level", PI, 0.0),
        ("facing away and aside", PI + 0.7, 0.0),
        ("looking up", PI, 0.6),
        ("looking down", PI - 0.9, -0.6),
    ];

    for (view, yaw, pitch) in views {
        let mut sim = halfway_up();
        sim.tick(&turning(yaw, pitch), DT);
        hold(&mut sim, &idle(), 2);
        let state = sim.player();
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        let along = Vec3::new(forward.x, 0.0, forward.z).normalize();
        let from = state.position;

        sim.tick(&jump_held(), DT);

        let velocity = sim.player().velocity;
        let level = Vec3::new(velocity.x, 0.0, velocity.z);
        assert_eq!(sim.on_ladder(), None, "{view}: still on the ladder");
        assert!(
            (level.length() - PUSH_SPEED).abs() < 0.15,
            "{view}: left at {} m/s, not {PUSH_SPEED}",
            level.length()
        );
        assert!(
            level.normalize().dot(along) > 0.999,
            "{view}: left along {level:?}, not {along:?}"
        );
        assert!(
            velocity.y.abs() < 0.35,
            "{view}: the push is not level: {velocity:?}"
        );

        hold(&mut sim, &idle(), 10);

        let moved = sim.player().position - from;
        let moved_level = Vec3::new(moved.x, 0.0, moved.z);
        assert!(
            moved_level.length() > 0.3,
            "{view}: the push did not carry on: {moved:?}"
        );
        assert!(
            moved_level.normalize().dot(along) > 0.99,
            "{view}: drifted along {moved_level:?}, not {along:?}"
        );
        assert_eq!(sim.on_ladder(), None, "{view}: caught by the ladder again");
        hold(&mut sim, &idle(), 300);
        assert!(sim.player().grounded, "{view}: never came down");
        assert!(feet(&sim).y.abs() < 0.05, "{view}: not on the floor");
    }
}

#[test]
fn space_facing_the_rungs_stops_at_the_wall_and_drops() {
    let mut sim = halfway_up();
    let start = feet(&sim).y;

    sim.tick(&jump_held(), DT);

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    for tick in 0..300 {
        sim.tick(&idle(), DT);
        assert!(
            sim.player().position.z < 5.0,
            "tick {tick}: the player went into the wall: {:?}",
            sim.player().position
        );
    }
    assert!(start > 1.5, "the player never climbed");
    assert!(sim.player().grounded, "never came down");
    assert!(feet(&sim).y.abs() < 0.05, "not on the floor");
}

/// A sim with a shooter 8 m behind the player that waits `reaction` ticks before it fires for
/// `damage` a shot.
fn shooter_sim(damage: u32, reaction: u32) -> SearchlightSim {
    let mut config = config();
    config.enemy.patrol_speed = 0.0;
    config.enemy.reaction_ticks = reaction;
    config.enemy.damage = damage;
    let arena = with_ladders(
        arena_with(
            &[tower()],
            AT_BOTTOM,
            &[Vec3::new(0.0, 0.0, -8.0)],
            &[Vec3::ZERO],
        ),
        &[ladder()],
    );
    let mut sim = SearchlightSim::start(arena, config);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim
}

/// Gets `sim`'s player up to 2 m on the ladder, asserting it is there.
fn climb_halfway(sim: &mut SearchlightSim) {
    get_on(sim);
    until(sim, &climbing(1.0), CLIMB_TICKS, "climbing to 2 m", |s| {
        feet(s).y >= 2.0
    });
    sim.drain_feedback();
}

/// Ticks `sim` idle until `wanted` is made, returning the ticks it took.
fn until_feedback(sim: &mut SearchlightSim, wanted: impl Fn(&Feedback) -> bool) -> usize {
    for tick in 1..=1500 {
        sim.tick(&idle(), DT);
        if sim.drain_feedback().iter().any(&wanted) {
            return tick;
        }
    }
    panic!("the feedback never came");
}

#[test]
fn a_hit_costs_health_and_keeps_the_climb() {
    let mut sim = shooter_sim(10, 600);
    climb_halfway(&mut sim);
    let before = sim.player_body().health();
    let height = feet(&sim).y;

    until_feedback(&mut sim, |fb| matches!(fb, Feedback::PlayerHit { .. }));
    hold(&mut sim, &idle(), 6);

    let health = sim.player_body().health();
    assert!(health < before, "the round cost nothing: {health}");
    assert!(health > 0, "the player died of it");
    assert_eq!(sim.on_ladder(), Some(0), "the hit knocked the player off");
    assert!(
        (feet(&sim).y - height).abs() < 0.05,
        "the hit moved the player on the ladder"
    );
    assert!(sim.is_away(), "the hit brought the weapon out");
}

#[test]
fn a_player_killed_on_a_ladder_falls_to_the_floor() {
    let mut sim = shooter_sim(100, 600);
    climb_halfway(&mut sim);
    let height = feet(&sim).y;

    until_feedback(&mut sim, |fb| *fb == Feedback::PlayerDied);
    hold(&mut sim, &idle(), 300);

    assert!(height > 1.5, "the player never climbed: {height}");
    assert!(sim.player_body().is_dead(), "the player lives");
    assert_eq!(sim.on_ladder(), None, "the body hangs on the ladder");
    assert!(sim.player().grounded, "the body never came down");
    assert!(
        feet(&sim).y.abs() < 0.05,
        "the body is not on the floor: {:?}",
        feet(&sim)
    );
}

#[test]
fn a_player_killed_in_mid_jump_lands() {
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config());
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.tick(&jump_held(), DT);
    until(&mut sim, &idle(), 30, "leaving the ground", |s| {
        !s.player().grounded && feet(s).y > 0.2
    });

    sim.kill_player();
    hold(&mut sim, &idle(), 300);

    assert!(sim.player_body().is_dead(), "the player lives");
    assert!(sim.player().grounded, "the body hangs in the air");
    assert!(
        feet(&sim).y.abs() < 0.05,
        "not on the floor: {:?}",
        feet(&sim)
    );
}

#[test]
fn a_climb_restored_halfway_plays_on_the_same() {
    let mut original = halfway_up();
    original.tick(&turning(0.4, 0.3), DT);
    hold(&mut original, &idle(), 2);
    assert!(original.is_away(), "the climb put the weapon away");
    assert!(
        original.player().yaw.abs() > 0.1 && original.player().pitch.abs() > 0.1,
        "the view to save is not turned: {:?}",
        original.player()
    );
    let record = original
        .world
        .character_record(original.player)
        .expect("the player is in the world");
    let mut restored = SearchlightSim::with_start(arena(), config(), Start::Empty);
    restored
        .world
        .remove_character(restored.player)
        .expect("the fresh sim's player is in its world");
    restored.player = restored.world.restore_character(&record, restored.body);
    restored
        .world
        .set_hit_volumes(restored.player, &restored.upright_volumes)
        .expect("the player was restored a moment ago");
    restored.ladder = original.ladder;
    restored.weapon = Weapon::Away;
    original.drain_feedback();
    restored.drain_feedback();
    let command = firing(climbing(1.0));
    let view = |sim: &SearchlightSim| (sim.player().yaw, sim.player().pitch);
    assert_eq!(
        view(&restored),
        view(&original),
        "the view before the climb"
    );

    let mut left_at = None;
    let mut fired = Vec::new();
    for tick in 0..CLIMB_TICKS {
        original.tick(&command, DT);
        restored.tick(&command, DT);

        assert_eq!(view(&restored), view(&original), "tick {tick}: the view");
        assert_eq!(
            restored.weapon_readout(),
            original.weapon_readout(),
            "tick {tick}: the weapon panel"
        );
        assert_eq!(
            restored.is_away(),
            original.is_away(),
            "tick {tick}: the weapon away"
        );
        let happened = original.drain_feedback();
        assert_eq!(
            restored.drain_feedback(),
            happened,
            "tick {tick}: what happened"
        );
        if happened.contains(&Feedback::Fired) {
            fired.push(tick);
        }
        assert_eq!(
            restored.on_ladder(),
            original.on_ladder(),
            "tick {tick}: the ladder"
        );
        assert!(
            restored
                .player()
                .position
                .distance(original.player().position)
                < 1e-3,
            "tick {tick}: at {:?}, not {:?}",
            restored.player().position,
            original.player().position
        );
        if left_at.is_none() && original.on_ladder().is_none() {
            left_at = Some(tick);
        }
        if left_at.is_some_and(|left| tick >= left + DRAW as usize + 3) {
            break;
        }
    }

    let left = left_at.expect("the climb never ended");
    assert_eq!(
        fired.first().copied(),
        Some(left + DRAW as usize),
        "the rifle fired once it was drawn, and not before"
    );
}

#[test]
fn a_weapon_with_no_draw_time_is_ready_on_the_tick_of_leaving() {
    let mut config = config();
    config.weapons.insert(
        ItemId::new("test_rifle"),
        FirearmDef {
            draw_ticks: 0,
            ..rifle_def()
        },
    );
    let mut sim = halfway_up_with(config);
    sim.drain_feedback();

    sim.tick(&firing(using()), DT);
    let mut log = vec![sim.drain_feedback()];
    log.extend(pulling_for(&mut sim, 3));

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert_eq!(ticks_with(&log, &Feedback::Drawn), [0], "{log:?}");
    assert_eq!(
        log[0].iter().filter(|fb| **fb == Feedback::Drawn).count(),
        1,
        "{log:?}"
    );
    assert!(!sim.is_away(), "the rifle is still away");
    assert_eq!(fired_on(&log).first().copied(), Some(1), "{log:?}");
}

/// Ticks the trigger held on `sim` for `ticks` ticks and returns each tick's feedback.
fn pulling_for(sim: &mut SearchlightSim, ticks: usize) -> Vec<Vec<Feedback>> {
    (0..ticks)
        .map(|_| {
            sim.tick(&firing(idle()), DT);
            sim.drain_feedback()
        })
        .collect()
}

#[test]
fn a_restart_after_dying_on_a_ladder_brings_the_rifle_back() {
    let on_the_floor = ladder_sim().weapon_readout();
    let mut sim = halfway_up();
    assert!(sim.is_away(), "the climb put the weapon away");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);
    sim.drain_feedback();

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert!(!sim.is_away(), "the rifle is still away");
    assert_eq!(sim.weapon_readout(), on_the_floor);
    let log = pulling_for(&mut sim, DRAW as usize + 2);
    assert!(
        !fired_on(&log).is_empty(),
        "the rifle never fired after the restart: {log:?}"
    );
}

#[test]
fn a_return_to_a_checkpoint_draws_the_rifle_from_the_tick_of_return() {
    let on_the_floor = ladder_sim().weapon_readout();
    let mut sim = halfway_up();
    sim.drain_feedback();

    sim.return_player_to(Vec3::new(0.0, 0.0, 2.0), 0.0, 0.0);
    let log = pulling_for(&mut sim, DRAW as usize + 4);

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert!(!sim.is_away(), "the rifle is still away");
    assert_eq!(ticks_with(&log, &Feedback::Drawn).len(), 1, "{log:?}");
    assert!(
        !fired_on(&log).is_empty(),
        "the rifle never fired after the return: {log:?}"
    );
    assert_eq!(
        sim.weapon_readout().name,
        on_the_floor.name,
        "the rifle that came back"
    );
}

#[test]
fn space_held_since_getting_on_does_not_push_until_pressed_afresh() {
    let mut sim = ladder_sim();
    sim.tick(&using(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "not on the ladder");

    hold(&mut sim, &jump_held(), GET_ON_TICKS + 60);

    assert_eq!(sim.on_ladder(), Some(0), "a held Space pushed off");
    hold(&mut sim, &idle(), 2);
    sim.tick(&jump_held(), DT);
    assert_eq!(sim.on_ladder(), None, "a fresh Space did not push off");
}

#[test]
fn getting_on_mid_draw_draws_the_weapon_for_its_full_time_on_leaving() {
    let mut sim = ladder_sim_with(with_a_pistol_and_a_bagged_magazine(config()));
    sim.tick(&switching(WeaponSlot::Sidearm), DT);
    assert!(sim.is_drawing(), "the pistol is not being drawn");
    sim.tick(&using(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "not on the ladder");
    assert!(sim.is_away(), "the pistol is not away");
    hold(&mut sim, &idle(), GET_ON_TICKS);
    sim.drain_feedback();

    sim.tick(&firing(using()), DT);
    let mut log = vec![sim.drain_feedback()];
    log.extend(pulling_for(&mut sim, 8));

    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert_eq!(sim.loadout().held_slot(), WeaponSlot::Sidearm);
    assert_eq!(
        ticks_with(&log, &Feedback::Drawn),
        [3],
        "the pistol's whole draw time after leaving: {log:?}"
    );
    assert_eq!(fired_on(&log).first().copied(), Some(3), "{log:?}");
}

#[test]
fn space_with_crouch_or_use_pushes_off_and_the_rifle_is_drawn_after() {
    let presses = [
        (
            "crouch",
            SearchlightCommand {
                crouch: true,
                ..jump_held()
            },
        ),
        (
            "use",
            SearchlightCommand {
                use_pressed: true,
                ..jump_held()
            },
        ),
    ];

    for (key, press) in presses {
        let mut sim = halfway_up();
        sim.tick(&turning(PI, 0.0), DT);
        hold(&mut sim, &idle(), 2);
        sim.drain_feedback();

        sim.tick(&firing(press), DT);

        let velocity = sim.player().velocity;
        let level = Vec3::new(velocity.x, 0.0, velocity.z).length();
        assert_eq!(sim.on_ladder(), None, "{key}: still on the ladder");
        assert!(
            (level - PUSH_SPEED).abs() < 0.15,
            "{key}: the push lost to the press, leaving at {level} m/s"
        );
        assert!(sim.is_standing(), "{key}: the press crouched the player");
        let mut log = vec![sim.drain_feedback()];
        log.extend(pulling_for(&mut sim, DRAW as usize + 2));
        assert_eq!(
            ticks_with(&log, &Feedback::Drawn),
            [DRAW as usize],
            "{key}: {log:?}"
        );
    }
}
