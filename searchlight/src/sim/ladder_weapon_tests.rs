//! The player's hands and body on a ladder: the rifle goes away and comes back, the weapon keys
//! do nothing, Space pushes off, a hit costs health, a death falls, and a climb restored halfway
//! plays on.
//!
//! The ladder and the tower are those of `ladder_tests`: the front face is the plane z = 5, the
//! climb line z = 4.45, and a player at the bottom stands 1.1 m from the rungs facing them. The
//! rifle takes [`DRAW`] ticks to draw.

use std::f32::consts::PI;

use moho_physics::first_person_view;

use super::readout::WeaponReadout;
use super::test_fixtures::*;
use super::*;
use crate::input::InventoryCommand;
use crate::ladder::Ladder;
use crate::test_support::{
    DT, TEST_CHECK_TICKS, ammo_box, arena_with, flat_floor, mag, named, test_config, test_look_at,
    weighing, with_ladders, with_round_defs,
};

const FOOT: Vec3 = Vec3::new(0.0, 0.0, 5.0);
const OUT: Vec3 = Vec3::NEG_Z;
const CLEAR: f32 = 4.0;
const AT_BOTTOM: Vec3 = Vec3::new(0.0, 0.0, 3.9);
/// Ticks getting on takes at most, with room to spare.
const GET_ON_TICKS: usize = 180;
/// Ticks a climb to the top takes at most.
const CLIMB_TICKS: usize = 600;
/// Ticks the test rifle takes to draw.
const DRAW: u32 = 12;
/// The push off a ladder, in metres a second.
const PUSH_SPEED: f32 = 3.0;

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
        check_ticks: TEST_CHECK_TICKS,
        check_look_at: test_look_at(),
        muzzle_velocity_factor: VelocityFactor::default(),
        muzzle: MuzzleOffset::new(0.0, 0.0, 0.87).expect("a muzzle in range"),
    }
}

/// A rifle of [`DRAW`] ticks to draw in the primary slot, a pistol in the sidearm slot and a
/// spare magazine on the rig.
fn config() -> SimConfig {
    let rifle = ItemId::new("test_rifle");
    let pistol = ItemId::new("test_pistol");
    let mut config = test_config(rifle_with(30).with_item(rifle.clone()), vec![mag(30, 30)]);
    config.weapons.insert(rifle, rifle_def());
    let pistol_def = FirearmDef {
        slot: WeaponSlotKind::Sidearm,
        draw_ticks: 4,
        ..rifle_def()
    };
    config.carry.items.insert(
        pistol.clone(),
        ItemDef {
            class: ItemClass::Weapon,
            kind: ItemKind::Weapon(pistol_def.clone()),
            ..named("Pistol", weighing(0.0))
        },
    );
    config.weapons.insert(pistol.clone(), pistol_def);
    config.loadout = config.loadout.with_sidearm(rifle_with(5).with_item(pistol));
    config
}

fn tower() -> (Vec3, Vec3) {
    (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, CLEAR, 9.0))
}

/// A settled sim with the tall ladder at [`FOOT`] and the player at the bottom of it.
fn at_the_bottom_with(config: SimConfig) -> SearchlightSim {
    let ladder = Ladder::new(FOOT, OUT, CLEAR).expect("a tall level ladder");
    let arena = with_ladders(arena_with(&[tower()], AT_BOTTOM, &[], &[]), &[ladder]);
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim
}

fn feet(sim: &SearchlightSim) -> Vec3 {
    feet_of(sim.character_body(), &sim.player())
}

fn climbing(forward: f32) -> SearchlightCommand {
    moving(forward, 0.0, None, false)
}

/// Ticks `sim` on `command` until `done`.
///
/// # Panics
/// If `done` is still false after `limit` ticks, saying what `what` waited for.
fn until(
    sim: &mut SearchlightSim,
    command: &SearchlightCommand,
    limit: usize,
    what: &str,
    done: impl Fn(&SearchlightSim) -> bool,
) {
    for _ in 0..limit {
        sim.tick(command, DT);
        if done(sim) {
            return;
        }
    }
    panic!("{what}: not within {limit} ticks, feet at {:?}", feet(sim));
}

/// Presses use at the foot and lets the getting on finish.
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

/// A player with the rifle in hand who has just got on the ladder at its foot, with no feedback
/// pending.
fn on_the_ladder_with(config: SimConfig) -> SearchlightSim {
    let mut sim = at_the_bottom_with(config);
    get_on(&mut sim);
    sim.drain_feedback();
    sim
}

fn on_the_ladder() -> SearchlightSim {
    on_the_ladder_with(config())
}

/// Climbs `sim` until its feet are `height` up the ladder.
fn climb_to(sim: &mut SearchlightSim, height: f32) {
    until(sim, &climbing(1.0), CLIMB_TICKS, "climbing", |s| {
        feet(s).y >= height
    });
}

/// A player on the ladder who has climbed to 2 m and stopped there.
fn halfway_up() -> SearchlightSim {
    let mut sim = on_the_ladder();
    climb_to(&mut sim, 2.0);
    hold(&mut sim, &idle(), 10);
    assert_eq!(sim.on_ladder(), Some(0), "the player left while climbing");
    sim
}

/// Turns the player `yaw` and `pitch` and lets the turn settle.
fn looking(mut sim: SearchlightSim, yaw: f32, pitch: f32) -> SearchlightSim {
    sim.tick(&turning(yaw, pitch), DT);
    hold(&mut sim, &idle(), 2);
    sim
}

fn assert_near(actual: f32, expected: f32, tolerance: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= tolerance,
        "{what}: {actual}, not {expected} within {tolerance}"
    );
}

/// One way off the ladder: plays `sim` up to and including the tick it leaves on.
type Leave = fn(&mut SearchlightSim);

fn step_off_the_top(sim: &mut SearchlightSim) {
    until(
        sim,
        &climbing(1.0),
        CLIMB_TICKS,
        "stepping off the top",
        |s| s.on_ladder().is_none(),
    );
}

fn step_off_the_bottom(sim: &mut SearchlightSim) {
    climb_to(sim, 1.0);
    until(
        sim,
        &climbing(-1.0),
        CLIMB_TICKS,
        "stepping off the bottom",
        |s| s.on_ladder().is_none(),
    );
}

fn let_go(sim: &mut SearchlightSim) {
    climb_to(sim, 1.0);
    sim.tick(&using(), DT);
}

/// Whether `feedback` holds anything the weapon says: a shot, a dry click, a finished draw or
/// reload or a magazine check.
fn weapon_spoke(feedback: &[Feedback]) -> bool {
    feedback.iter().any(|item| {
        matches!(
            item,
            Feedback::Fired
                | Feedback::Dry
                | Feedback::Drawn
                | Feedback::ReloadDone
                | Feedback::MagazineCheck(_)
        )
    })
}

#[test]
fn leaving_a_ladder_draws_the_rifle_for_its_full_draw_time() {
    let ways: [(&str, Leave); 3] = [
        ("stepping off at the top", step_off_the_top),
        ("stepping off at the bottom", step_off_the_bottom),
        ("letting go", let_go),
    ];

    for (way, leave) in ways {
        let mut sim = on_the_ladder();
        let away = sim.weapon_readout();

        leave(&mut sim);
        let leaving = sim.drain_feedback();
        let in_hand = sim.weapon_readout();
        let ticks = run(&mut sim, &vec![pull(); DRAW as usize + 6]);

        assert_eq!(away, WeaponReadout::empty(), "{way}: the rifle was in hand");
        assert_eq!(sim.on_ladder(), None, "{way}: still on the ladder");
        assert_eq!(
            in_hand.slot,
            Some(WeaponSlot::Primary),
            "{way}: the rifle is not being drawn"
        );
        assert!(!weapon_spoke(&leaving), "{way}: {leaving:?}");
        assert_eq!(
            fired_on(&ticks).first(),
            Some(&(DRAW as usize - 1)),
            "{way}: the first shot is a full draw after leaving"
        );
        assert_eq!(
            ticks
                .iter()
                .position(|feedback| feedback.contains(&Feedback::Drawn)),
            Some(DRAW as usize - 1),
            "{way}: the draw ends on the tick of the first shot"
        );
    }
}

#[test]
fn weapon_keys_do_nothing_on_a_ladder() {
    let inventory = vec![
        Item::Magazine(mag(30, 0)),
        ammo_box("test_round", 10),
        Item::Magazine(mag(30, 20)),
    ];
    let keys: [(&str, SearchlightCommand); 7] = [
        ("fire", pull()),
        (
            "fire held",
            SearchlightCommand {
                fire: true,
                fire_held: true,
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
        (
            "the sidearm key",
            SearchlightCommand {
                switch: Some(WeaponSlot::Sidearm),
                ..idle()
            },
        ),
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
                from: Source::Inventory(2),
            }),
        ),
    ];

    for (what, command) in keys {
        let mut config = with_round_defs(config());
        config.loadout = config.loadout.with_inventory(inventory.clone());
        let mut sim = on_the_ladder_with(config);
        let before = sim.loadout().clone();
        let carry = sim.chosen_carry();

        let ticks = run(&mut sim, &vec![command; 20]);

        assert_eq!(sim.on_ladder(), Some(0), "{what}: left the ladder");
        assert!(
            !ticks.iter().any(|feedback| weapon_spoke(feedback)),
            "{what}: {ticks:?}"
        );
        assert_eq!(sim.loadout(), &before, "{what}: the gear changed");
        assert!(!sim.is_reloading(), "{what}: a reload started");
        assert!(sim.check_view().is_none(), "{what}: a check started");
        assert_eq!(sim.loading(), None, "{what}: a magazine load started");
        assert_eq!(sim.chosen_carry(), carry, "{what}: the carry changed");
        assert_eq!(
            sim.weapon_readout(),
            WeaponReadout::empty(),
            "{what}: the weapon came out"
        );
    }
}

#[test]
fn space_leaves_along_the_view() {
    let mut sim = looking(halfway_up(), PI + 0.5, -0.4);
    let state = sim.player();
    let view = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
    let along = Vec3::new(view.x, 0.0, view.z).normalize();
    let before = feet(&sim);

    sim.tick(&jump_held(), DT);
    let left_with = sim.player().velocity;
    hold(&mut sim, &idle(), 10);

    let level = Vec3::new(left_with.x, 0.0, left_with.z);
    assert_eq!(sim.on_ladder(), None, "Space did not leave the ladder");
    assert_near(level.length(), PUSH_SPEED, 0.1, "the push's level speed");
    assert!(
        level.normalize().dot(along) > 0.999,
        "the push {level:?} is not along the view {along:?}"
    );
    let moved = feet(&sim) - before;
    assert!(
        Vec3::new(moved.x, 0.0, moved.z).dot(along) > 0.3,
        "the player did not keep the push: moved {moved:?}"
    );
    assert!(moved.y < -0.01, "the player did not fall: moved {moved:?}");
}

#[test]
fn a_hit_costs_health_and_keeps_the_climb() {
    let mut sim = halfway_up();
    let health = sim.player_body().health();
    let before = feet(&sim);

    sim.player_body.hit(BodyPart::Torso, 30);
    hold(&mut sim, &idle(), 30);
    let held_still = feet(&sim);
    hold(&mut sim, &climbing(1.0), 30);

    assert_eq!(sim.player_body().health(), health - 30);
    assert!(!sim.player_body().is_dead());
    assert_eq!(sim.on_ladder(), Some(0), "the hit knocked the player off");
    assert!(
        held_still.distance(before) < 0.01,
        "the hit moved the player from {before:?} to {held_still:?}"
    );
    assert!(
        feet(&sim).y > held_still.y + 0.5,
        "the climb did not go on after the hit: {held_still:?} to {:?}",
        feet(&sim)
    );
    assert_eq!(
        sim.weapon_readout(),
        WeaponReadout::empty(),
        "the hit brought the rifle out"
    );
}

#[test]
fn a_player_killed_on_a_ladder_falls_to_the_floor() {
    let mut sim = halfway_up();
    let start = feet(&sim).y;

    sim.kill_player();
    sim.tick(&idle(), DT);
    let mut height = feet(&sim).y;
    for tick in 0..240 {
        sim.tick(&idle(), DT);
        assert!(
            feet(&sim).y <= height + 1e-3,
            "rose from {height} to {} on tick {tick}",
            feet(&sim).y
        );
        height = feet(&sim).y;
    }

    assert!(start > 1.5, "the player never climbed");
    assert!(sim.player_body().is_dead());
    assert_eq!(sim.on_ladder(), None, "the dead player hangs on the ladder");
    assert!(sim.player().grounded, "the body never reached the floor");
    assert_near(feet(&sim).y, 0.0, 0.05, "the body's height");
}

#[test]
fn a_player_killed_in_mid_jump_lands() {
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config());
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.tick(&jump_held(), DT);
    hold(&mut sim, &idle(), 5);
    assert!(
        !sim.player().grounded && feet(&sim).y > 0.1,
        "the player is not in the air: {:?}",
        feet(&sim)
    );

    sim.kill_player();
    hold(&mut sim, &idle(), 240);

    assert!(sim.player_body().is_dead());
    assert!(sim.player().grounded, "the body hangs in the air");
    assert_near(feet(&sim).y, 0.0, 0.05, "the body's height");
}

#[test]
fn a_climb_restored_halfway_plays_on_the_same() {
    let mut played = halfway_up();
    let record = played
        .world
        .character_record(played.player)
        .expect("the player is in the world");
    let mut restored = at_the_bottom_with(config());
    restored
        .world
        .remove_character(restored.player)
        .expect("the sim has its player");
    restored.player = restored.world.restore_character(&record, restored.body);
    restored.ladder = played.ladder;
    let start = feet(&played).y;
    played.drain_feedback();
    restored.drain_feedback();
    let climb_and_pull = SearchlightCommand {
        fire: true,
        ..climbing(1.0)
    };

    assert_eq!(restored.on_ladder(), Some(0), "not on the ladder");
    assert_eq!(restored.player(), played.player(), "not on the same rung");
    for tick in 0..120 {
        played.tick(&climb_and_pull, DT);
        restored.tick(&climb_and_pull, DT);

        assert_eq!(restored.player(), played.player(), "tick {tick}");
        assert_eq!(restored.on_ladder(), played.on_ladder(), "tick {tick}");
    }

    assert_eq!(restored.on_ladder(), Some(0));
    assert!(
        feet(&restored).y > start + 1.0,
        "holding W did not climb on: {start} to {}",
        feet(&restored).y
    );
    assert!(
        !weapon_spoke(&restored.drain_feedback()),
        "the restored climber fired"
    );
}

#[test]
fn getting_on_mid_reload_keeps_the_finished_stages() {
    let mut sim = at_the_bottom_with(config());
    let old = sim.rifle().magazine().cloned().expect("a magazine");
    run(&mut sim, &[reload(), idle(), idle(), idle(), idle()]);
    assert_eq!(sim.rifle().magazine(), None, "the remove stage is not done");
    assert!(sim.is_reloading(), "the reload is not under way");

    get_on(&mut sim);

    assert!(!sim.is_reloading(), "the reload runs on a ladder");
    assert_eq!(sim.rifle().magazine(), None, "the remove was undone");
    assert_eq!(
        sim.loadout().inventory(),
        [Item::Magazine(old)],
        "the old magazine is stowed"
    );
    assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
}

#[test]
fn getting_on_stops_a_magazine_load() {
    let mut config = with_round_defs(config());
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = at_the_bottom_with(config);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);
    let loaded = magazine_at(&sim, 0).rounds();
    assert_eq!(sim.loading(), Some(Source::Inventory(0)), "no load runs");
    assert!(
        (1..10).contains(&loaded),
        "the load is not part way: {loaded} rounds"
    );

    sim.tick(&using(), DT);
    idle_for(&mut sim, 1);
    let at_get_on = (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1));
    idle_for(&mut sim, GET_ON_TICKS);

    assert_eq!(sim.on_ladder(), Some(0));
    assert_eq!(sim.loading(), None, "the load runs on a ladder");
    assert_eq!(
        (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1)),
        at_get_on,
        "rounds went in on the ladder"
    );
}

#[test]
fn a_magazine_load_asked_on_a_ladder_never_starts() {
    let mut config = with_round_defs(config());
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = on_the_ladder_with(config);
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);

    assert_eq!(sim.loading(), None, "the load started on the ladder");
    idle_for(&mut sim, 5 * L);
    assert_eq!(sim.loadout(), &before, "rounds went in on the ladder");
}

/// A sim at the foot of the ladder whose rifle is lowered, on the ladder when `mounted`.
fn lowered(mounted: bool) -> SearchlightSim {
    let mut sim = at_the_bottom_with(config());
    let lower = SearchlightCommand {
        low_ready: Some(CarryRequest::Lower),
        ..idle()
    };
    sim.tick(&lower, DT);
    hold(&mut sim, &idle(), 5);
    if mounted {
        get_on(&mut sim);
    }
    sim
}

#[test]
fn aiming_on_a_ladder_raises_nothing_but_on_the_floor_it_does() {
    let aiming = SearchlightCommand {
        aiming: true,
        ..idle()
    };
    let mut floor = lowered(false);
    let mut ladder = lowered(true);
    let (floor_before, ladder_before) = (floor.carry_pose(), ladder.carry_pose());

    hold(&mut floor, &aiming, 10);
    hold(&mut ladder, &aiming, 10);

    assert_ne!(floor.carry_pose(), floor_before, "aiming raises nothing");
    assert_eq!(
        ladder.carry_pose(),
        ladder_before,
        "aiming raised the rifle"
    );
}

#[test]
fn space_facing_the_rungs_leaves_clipped_by_the_wall_and_falls() {
    let mut sim = halfway_up();
    let wall = 5.0 - CAPSULE_RADIUS;

    sim.tick(&jump_held(), DT);
    let mut nearest = sim.player().position.z;
    for _ in 0..240 {
        sim.tick(&idle(), DT);
        nearest = nearest.max(sim.player().position.z);
    }

    assert_eq!(sim.on_ladder(), None, "Space did not leave");
    assert!(
        nearest <= wall + 0.01,
        "the push tunnelled into the wall: centre at z {nearest}, wall at {wall}"
    );
    assert!(sim.player().grounded, "the player never reached the floor");
    assert_near(feet(&sim).y, 0.0, 0.05, "the floor");
}

/// Ticks a pull each tick from `sim` and returns the index of the first shot and of `Drawn`.
fn first_shot_and_draw(sim: &mut SearchlightSim, ticks: usize) -> (Option<usize>, Option<usize>) {
    let feedback = run(sim, &vec![pull(); ticks]);
    (
        fired_on(&feedback).first().copied(),
        feedback
            .iter()
            .position(|tick| tick.contains(&Feedback::Drawn)),
    )
}

#[test]
fn pushing_off_takes_the_rifle_out_for_its_full_draw_time() {
    let mut sim = looking(halfway_up(), PI, 0.0);

    sim.tick(&jump_held(), DT);
    let leaving = sim.drain_feedback();
    let in_hand = sim.weapon_readout();
    let (fired, drawn) = first_shot_and_draw(&mut sim, DRAW as usize + 6);

    assert_eq!(sim.on_ladder(), None, "the push did not leave");
    assert_eq!(in_hand.slot, Some(WeaponSlot::Primary), "no rifle in hand");
    assert!(!weapon_spoke(&leaving), "{leaving:?}");
    assert_eq!(fired, Some(DRAW as usize - 1));
    assert_eq!(drawn, Some(DRAW as usize - 1));
}

fn jump_and_use() -> SearchlightCommand {
    SearchlightCommand {
        use_pressed: true,
        ..jump_held()
    }
}

#[test]
fn a_space_held_from_before_mounting_is_no_push_until_pressed_again() {
    let mut sim = at_the_bottom_with(config());
    // Space held through a jump and the landing, so it is down, and not a press, at the mount.
    hold(&mut sim, &jump_held(), 90);
    assert!(sim.player().grounded, "the player never landed");

    sim.tick(&jump_and_use(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "the press did not mount");
    for tick in 0..GET_ON_TICKS + 60 {
        sim.tick(&jump_held(), DT);
        assert_eq!(
            sim.on_ladder(),
            Some(0),
            "the held Space pushed on tick {tick}"
        );
    }
    sim.tick(&idle(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "releasing Space left");
    sim.tick(&jump_held(), DT);

    assert_eq!(sim.on_ladder(), None, "a fresh press did not push off");
}

#[test]
fn a_space_pressed_while_getting_on_is_ignored_and_never_a_push_when_held_on() {
    let mut sim = at_the_bottom_with(config());

    sim.tick(&using(), DT);
    sim.tick(&jump_held(), DT);
    assert_eq!(sim.on_ladder(), Some(0), "the press left while getting on");
    for tick in 0..GET_ON_TICKS + 60 {
        sim.tick(&jump_held(), DT);
        assert_eq!(
            sim.on_ladder(),
            Some(0),
            "the held Space pushed on tick {tick}"
        );
    }
}

#[test]
fn getting_on_cuts_a_check_or_a_part_drawn_weapon_and_the_draw_runs_in_full() {
    let checking = SearchlightCommand {
        check: true,
        ..idle()
    };
    let switching = SearchlightCommand {
        switch: Some(WeaponSlot::Sidearm),
        ..idle()
    };
    let cases = [("a check", checking, DRAW), ("a draw", switching, 4)];

    for (what, start, draw) in cases {
        let mut sim = at_the_bottom_with(config());
        sim.tick(&start, DT);
        sim.tick(&idle(), DT);
        sim.drain_feedback();

        sim.tick(&using(), DT);
        hold(&mut sim, &idle(), GET_ON_TICKS);
        let_go(&mut sim);
        let climbed = sim.drain_feedback();
        let (fired, drawn) = first_shot_and_draw(&mut sim, draw as usize + 6);

        assert_eq!(sim.on_ladder(), None, "{what}: still on the ladder");
        assert!(!weapon_spoke(&climbed), "{what}: {climbed:?}");
        assert_eq!(fired, Some(draw as usize - 1), "{what}: the first shot");
        assert_eq!(drawn, Some(draw as usize - 1), "{what}: the draw ends");
        assert!(sim.check_view().is_none(), "{what}: still checking");
        assert!(!sim.is_drawing(), "{what}: still drawing");
    }
}

#[test]
fn a_player_killed_on_a_ladder_has_the_rifle_and_the_spawn_after_a_restart() {
    let mut sim = halfway_up();

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);
    hold(&mut sim, &idle(), SETTLE_TICKS);

    assert!(!sim.player_body().is_dead());
    assert_eq!(sim.on_ladder(), None, "still on the ladder");
    assert_eq!(
        sim.weapon_readout().slot,
        Some(WeaponSlot::Primary),
        "the rifle is still away"
    );
    assert!(
        feet(&sim).distance(AT_BOTTOM) < 0.05,
        "not at the spawn: {:?}",
        feet(&sim)
    );
}
