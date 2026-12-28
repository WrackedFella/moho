use std::f32::consts::FRAC_PI_2;

use moho_physics::CharacterCommand;

use super::test_fixtures::*;
use super::*;
use crate::tag::SurfaceTag;
use crate::test_support::{
    DT, arena_on, arena_with, arena_with_controls, flat_floor, mag, rifle_from, room,
    run_until_hit, run_until_settled, set_round_damage, test_config,
};

#[test]
fn player_starts_at_the_arena_spawn() {
    let spawn = Vec3::new(3.0, 0.0, -2.0);

    let sim = SearchlightSim::new(flat_floor(), spawn, &[], test_config(rifle_with(5), vec![]));

    let at = sim.player().position;
    assert!(
        (at.x - spawn.x).abs() < 1e-3 && (at.z - spawn.z).abs() < 1e-3,
        "{at:?}"
    );
    assert!((at.y - (spawn.y + stand_height())).abs() < 1e-3, "{at:?}");
}

#[test]
fn the_configured_gravity_reaches_the_world() {
    let mut config = test_config(rifle_with(5), vec![]);
    config.gravity = 20.32;

    let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    assert_eq!(sim.world.gravity(), 20.32);
}

#[test]
fn player_cannot_walk_out_of_the_arena() {
    for turns in 0..4 {
        let yaw = FRAC_PI_2 * turns as f32;
        let mut sim =
            SearchlightSim::new(room(), Vec3::ZERO, &[], test_config(rifle_with(5), vec![]));
        let walk = |yaw_delta| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                yaw_delta,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };

        sim.tick(&walk(yaw), DT);
        for _ in 0..480 {
            sim.tick(&walk(0.0), DT);
        }

        let at = sim.player().position;
        assert!(
            at.x.abs() <= 10.0 && at.z.abs() <= 10.0,
            "turn {turns}: left the room at {at:?}"
        );
        let heading = Vec3::new(yaw.sin(), 0.0, yaw.cos());
        assert!(
            at.dot(heading) > 8.0,
            "turn {turns}: never reached the wall, at {at:?}"
        );
    }
}

/// Like [`control_sim`] with a dummy standing on `dummy`.
fn control_sim_with_dummy(controls: &[(Vec3, Vec3)], dummy: Vec3) -> SearchlightSim {
    let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], controls);
    let arena = Arc::new(Arena {
        dummy_spawns: vec![dummy],
        ..(*arena).clone()
    });
    SearchlightSim::with_start(arena, test_config(rifle_with(30), vec![]), Start::Empty)
}

/// A post just behind the player at the origin.
fn post_behind() -> (Vec3, Vec3) {
    (Vec3::new(-0.3, 0.0, -1.4), Vec3::new(0.3, 2.0, -1.0))
}

#[test]
fn a_control_in_view_and_reach_is_found() {
    let mut sim = control_sim(&[], &[post_behind(), post_at(1.0)]);

    sim.tick(&idle(), DT);

    assert_eq!(sim.control_in_reach(), Some(1));
}

#[test]
fn a_control_out_of_view_is_not_found() {
    let mut sim = control_sim(&[], &[post_at(1.0)]);
    let mut looking_up = control_sim(&[], &[post_at(1.0)]);
    sim.tick(&idle(), DT);
    let in_view = sim.control_in_reach();

    sim.tick(&turning(std::f32::consts::PI, 0.0), DT);
    looking_up.tick(&turning(0.0, 1.0), DT);

    assert_eq!(in_view, Some(0));
    assert_eq!(sim.control_in_reach(), None, "facing away");
    assert_eq!(looking_up.control_in_reach(), None, "looking over it");
}

#[test]
fn a_control_beyond_reach_is_not_found() {
    let mut near = control_sim(&[], &[post_at(1.9)]);
    let mut far = control_sim(&[], &[post_at(2.1)]);

    near.tick(&idle(), DT);
    far.tick(&idle(), DT);

    assert_eq!(near.control_in_reach(), Some(0));
    assert_eq!(far.control_in_reach(), None);
}

#[test]
fn a_control_behind_a_wall_is_not_found() {
    let wall = (Vec3::new(-2.0, 0.0, 0.8), Vec3::new(2.0, 4.0, 0.9));
    let mut open = control_sim(&[], &[post_at(1.2)]);
    let mut walled = control_sim(&[wall], &[post_at(1.2)]);

    open.tick(&idle(), DT);
    walled.tick(&idle(), DT);

    assert_eq!(open.control_in_reach(), Some(0));
    assert_eq!(walled.control_in_reach(), None);
}

#[test]
fn a_body_in_front_of_a_control_blocks_it() {
    let mut open = control_sim(&[], &[post_at(1.6)]);
    let mut blocked = control_sim_with_dummy(&[post_at(1.6)], Vec3::new(0.0, 0.0, 1.0));
    open.tick(&idle(), DT);
    blocked.tick(&idle(), DT);

    assert_eq!(open.control_in_reach(), Some(0));
    assert_eq!(blocked.control_in_reach(), None);
}

#[test]
fn a_dead_player_finds_no_control() {
    let mut sim = control_sim(&[], &[post_at(1.0)]);
    sim.tick(&idle(), DT);
    let alive = sim.control_in_reach();

    sim.kill_player();
    sim.tick(&idle(), DT);

    assert_eq!(alive, Some(0));
    assert_eq!(sim.control_in_reach(), None);
}

#[test]
fn a_shot_at_a_control_damages_nothing() {
    let behind_the_post = Vec3::new(0.0, 0.0, 4.0);
    let mut open = control_sim_with_dummy(&[], behind_the_post);
    let mut shielded = control_sim_with_dummy(&[post_at(1.0)], behind_the_post);
    let health = shielded.dummy_body(0).expect("a dummy stands").health();
    let player_health = shielded.player_body().health();

    let open_feedback = run_until_hit(&mut open, &pull());
    let shielded_feedback = run_until_settled(&mut shielded, &pull());

    let is_hit = |feedback: &Feedback| matches!(feedback, Feedback::Hit { .. });
    assert!(
        open_feedback.iter().any(is_hit),
        "the dummy is shootable without the post: {open_feedback:?}"
    );
    assert!(shielded_feedback.contains(&Feedback::Fired));
    assert!(
        !shielded_feedback.iter().any(is_hit),
        "{shielded_feedback:?}"
    );
    assert_eq!(
        shielded.dummy_body(0).expect("a dummy stands").health(),
        health
    );
    assert_eq!(shielded.player_body().health(), player_health);
    assert_eq!(shielded.kills(), 0);
}

#[test]
fn an_unknown_dummy_has_no_body() {
    let sim = arena_sim(rifle_with(5), vec![]);

    assert!(sim.dummy_body(0).is_none());
}

#[test]
fn drained_feedback_is_not_reported_again() {
    let mut sim = arena_sim(rifle_with(5), vec![]);
    sim.tick(&pull(), DT);

    let pending = sim.pending_feedback().to_vec();
    let drained = sim.drain_feedback();

    assert_eq!(pending, [Feedback::Fired]);
    assert_eq!(drained, pending);
    assert!(sim.pending_feedback().is_empty());
}

/// The player at the origin facing +Z behind a 3 m wall across z in [0.6, 0.9] whose corner
/// edge is at x = -0.44 (the wall runs off toward +X), the lean already settled toward
/// `side`, and then an enemy 8 m ahead and 3 m to the right, facing the player and
/// aiming at `aim_at`. Seen from the enemy, a point on the player's line of x -0.35 or
/// further right clears the corner and one at x -0.12 or further left is behind the wall.
fn corner_duel(side: Option<LeanSide>, aim_at: BodyPart) -> SearchlightSim {
    let mut sim = corner_scene(aim_at);
    hold(&mut sim, &leaning(side), SETTLE_TICKS);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
    sim
}

/// [`corner_duel`]'s scene before the player moves and with the enemy not yet spawned.
fn corner_scene(aim_at: BodyPart) -> SearchlightSim {
    let wall = (Vec3::new(-0.44, 0.0, 0.6), Vec3::new(6.0, 3.0, 0.9));
    let enemy = Vec3::new(-3.0, 0.0, 8.0);
    let toward_player = enemy + Vec3::new(0.1, 0.0, -0.28);
    let arena = arena_with(&[wall], Vec3::ZERO, &[enemy], &[toward_player]);
    let mut config = test_config(rifle_with(30), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = aim_at;
    SearchlightSim::with_start(arena, config, Start::Empty)
}

#[test]
fn an_upright_player_behind_a_corner_is_unseen() {
    let mut sim = corner_scene(BodyPart::Torso);
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    hold(&mut sim, &leaning(None), SETTLE_TICKS);
    assert_eq!(sim.player_lean().amount(), 0.0, "the lean never released");
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");

    let feedback = run_leaning(&mut sim, None, 60);

    assert_eq!(enemy_fired_count(&feedback), 0, "{feedback:?}");
    assert!(parts_hit(&feedback).is_empty(), "{feedback:?}");
}

#[test]
fn leaning_past_the_corner_is_seen() {
    let mut sim = corner_duel(Some(LeanSide::Right), BodyPart::LeftLeg);

    let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 60);

    assert!(
        enemy_fired_count(&feedback) >= 1,
        "the enemy never saw the player lean out: {feedback:?}"
    );
}

#[test]
fn enemy_shots_at_hidden_parts_strike_the_wall() {
    // `None`: the shot is fired but strikes the wall, never the player.
    let cases = [
        (BodyPart::Head, Some(BodyPart::Head)),
        (BodyPart::RightArm, Some(BodyPart::RightArm)),
        (BodyPart::LeftLeg, None),
        (BodyPart::RightLeg, None),
        (BodyPart::LeftArm, None),
    ];
    for (aim_at, outcome) in cases {
        let mut sim = corner_duel(Some(LeanSide::Right), aim_at);

        let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 30);

        assert!(
            enemy_fired_count(&feedback) >= 1,
            "{aim_at:?}: the enemy never fired: {feedback:?}"
        );
        let hits = parts_hit(&feedback);
        match outcome {
            Some(part) => {
                assert!(!hits.is_empty(), "{aim_at:?}: no shot landed: {feedback:?}");
                assert!(
                    hits.iter().all(|&struck| struck == part),
                    "{aim_at:?}: struck {hits:?}, expected only {part:?}"
                );
            }
            None => assert!(
                hits.is_empty(),
                "{aim_at:?}: a shot reached the player past the wall: {hits:?}"
            ),
        }
    }
}

/// `(min, max)` of the box `turn` carries the box `(min, max)` to; `turn` is a quarter or
/// half turn about +Y, so the result stays axis aligned.
fn turned_box(turn: Quat, (min, max): (Vec3, Vec3)) -> (Vec3, Vec3) {
    let a = turn * min;
    let b = turn * max;
    (a.min(b), a.max(b))
}

/// [`corner_scene`] turned `yaw` radians about the player, who is turned to face along the
/// turned scene's +Z. The enemy is not spawned.
fn turned_corner_scene(yaw: f32, aim_at: BodyPart) -> SearchlightSim {
    let turn = Quat::from_rotation_y(yaw);
    let wall = turned_box(turn, (Vec3::new(-0.44, 0.0, 0.6), Vec3::new(6.0, 3.0, 0.9)));
    let enemy = turn * Vec3::new(-3.0, 0.0, 8.0);
    let toward_player = turn * Vec3::new(-2.9, 0.0, 7.72);
    let arena = arena_with(&[wall], Vec3::ZERO, &[enemy], &[toward_player]);
    let mut config = test_config(rifle_with(30), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = aim_at;
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    let face = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: yaw,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&face, DT);
    let facing = Quat::from_rotation_y(sim.player().yaw) * Vec3::Z;
    assert!(
        facing.distance(turn * Vec3::Z) < 1e-3,
        "the player faces {facing:?}, not {:?}",
        turn * Vec3::Z
    );
    sim
}

const TURNS: [f32; 2] = [FRAC_PI_2, std::f32::consts::PI];

#[test]
fn an_upright_player_behind_a_turned_corner_is_unseen() {
    for yaw in TURNS {
        let mut sim = turned_corner_scene(yaw, BodyPart::Torso);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        hold(&mut sim, &leaning(None), SETTLE_TICKS);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let feedback = run_leaning(&mut sim, None, 60);

        assert_eq!(enemy_fired_count(&feedback), 0, "yaw {yaw}: {feedback:?}");
        assert!(parts_hit(&feedback).is_empty(), "yaw {yaw}: {feedback:?}");
    }
}

#[test]
fn leaning_past_a_turned_corner_is_seen() {
    for yaw in TURNS {
        let mut sim = turned_corner_scene(yaw, BodyPart::LeftLeg);
        hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 60);

        assert!(
            enemy_fired_count(&feedback) >= 1,
            "yaw {yaw}: the enemy never saw the player lean out: {feedback:?}"
        );
    }
}

#[test]
fn enemy_shots_past_a_turned_corner_hit_only_the_exposed_part() {
    let cases = [
        (BodyPart::Head, Some(BodyPart::Head)),
        (BodyPart::LeftArm, None),
    ];
    for yaw in TURNS {
        for (aim_at, outcome) in cases {
            let mut sim = turned_corner_scene(yaw, aim_at);
            hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");

            let feedback = run_leaning(&mut sim, Some(LeanSide::Right), 30);

            assert!(
                enemy_fired_count(&feedback) >= 1,
                "yaw {yaw}, {aim_at:?}: the enemy never fired: {feedback:?}"
            );
            let hits = parts_hit(&feedback);
            match outcome {
                Some(part) => assert!(
                    !hits.is_empty() && hits.iter().all(|&struck| struck == part),
                    "yaw {yaw}, {aim_at:?}: struck {hits:?}, expected only {part:?}"
                ),
                None => assert!(
                    hits.is_empty(),
                    "yaw {yaw}, {aim_at:?}: a shot reached the player: {hits:?}"
                ),
            }
        }
    }
}

#[test]
fn the_line_an_enemy_fires_on_strikes_the_exposed_part_or_the_wall() {
    let wall = SurfaceTag::World;
    let cases = [
        (BodyPart::Head, SurfaceTag::Player(BodyPart::Head)),
        (BodyPart::RightArm, SurfaceTag::Player(BodyPart::RightArm)),
        (BodyPart::LeftLeg, wall),
        (BodyPart::RightLeg, wall),
        (BodyPart::LeftArm, wall),
    ];
    for yaw in [0.0, FRAC_PI_2, std::f32::consts::PI] {
        for (aim_at, expected) in cases {
            let mut sim = turned_corner_scene(yaw, aim_at);
            hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
            sim.spawn_enemy(0, Grade::Experienced)
                .expect("the marker is free");
            let handle = sim.targets[sim.dummy_count]
                .handle
                .expect("the enemy spawned");
            let eye = sim.enemy_state(0).expect("alive").eye_position();

            let strike = resolve_shot(
                &sim.world,
                ShotRay {
                    origin: eye,
                    direction: sim.player_aim_point() - eye,
                    range: 30.0,
                    ignore: Some(handle),
                },
            );

            assert_eq!(
                strike.map(|strike| strike.tag),
                Some(expected),
                "yaw {yaw}, aiming at {aim_at:?}"
            );
        }
    }
}

fn first_enemy_claim(sim: &SearchlightSim) -> Option<usize> {
    sim.targets[sim.dummy_count]
        .enemy
        .expect("the target is an enemy")
        .brain
        .claim()
}

/// The player at the origin facing +Z, a cover point 10 m ahead of the player and an enemy
/// beside it, and a 3 m post across z in [2, 2.2] and x in [-0.35, -0.14]. Seen from the
/// cover point, the post hides an eye leaned fully right (x -0.35) but neither an upright
/// eye (x 0) nor a right arm leaned fully right (x -0.55), the part the enemies aim at.
/// The enemy is put under fire while the player holds `side`; returns the cover point it
/// then claims.
fn cover_claimed_while(side: Option<LeanSide>) -> Option<usize> {
    let post = (Vec3::new(-0.35, 0.0, 2.0), Vec3::new(-0.14, 3.0, 2.2));
    let enemy = Vec3::new(4.0, 0.0, 10.0);
    let mut arena = (*arena_with(&[post], Vec3::ZERO, &[enemy], &[enemy])).clone();
    arena.covers = vec![Vec3::new(0.0, 0.0, 10.0)];
    let mut config = test_config(rifle_with(30), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = BodyPart::RightArm;
    let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::Empty);
    hold(&mut sim, &leaning(side), SETTLE_TICKS);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
    let from = sim.player().position;
    sim.apply_player_hit(0, BodyPart::Head, 1, from, from);

    sim.tick(&leaning(side), DT);

    first_enemy_claim(&sim)
}

#[test]
fn cover_hides_from_the_leaned_eye() {
    let upright = cover_claimed_while(None);
    let leaned = cover_claimed_while(Some(LeanSide::Right));

    assert_eq!(upright, None, "the post leaves an upright eye a view");
    assert_eq!(leaned, Some(0), "the post hides the leaned eye");
}

/// The same fight, built afresh: enemies with aim error and a player firing off line.
fn replay_fight() -> (SearchlightSim, Vec<SearchlightCommand>) {
    let arena = arena_on(
        100.0,
        &[],
        Vec3::new(0.0, 0.0, -20.0),
        &[Vec3::new(0.0, 0.0, 20.0)],
        &[Vec3::new(0.0, 0.0, 16.0)],
    );
    let mut config = test_config(rifle_with(30), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.body = BodyProfile {
        max_health: 1_000_000,
        head_status: 1_000_000,
        arm_status: 1_000_000,
        leg_status: 1_000_000,
    };
    config.enemy.aim_error = 0.03;
    config.enemy.sight_range = 60.0;
    config.enemy.seed = 5;
    config.enemy.damage = 1;
    // The fight replays enemy fire and hits; a kick would lift the player's shots off the
    // enemy and leave too few hits to compare.
    config.accuracy.kick_per_shot = 0.0;
    let yaw = [0.004_f32, -0.008, 0.008, -0.004];
    let script = (0..150)
        .map(|tick| SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: if tick % 4 == 0 {
                    yaw[(tick / 4) % 4]
                } else {
                    0.0
                },
                ..CharacterCommand::default()
            },
            fire: tick % 4 == 0,
            ..idle()
        })
        .collect();
    (SearchlightSim::start(arena, config), script)
}

#[test]
fn a_fight_with_rounds_in_flight_replays_every_feedback_tick_for_tick() {
    let (mut first, script) = replay_fight();
    let (mut second, _) = replay_fight();

    let once = run(&mut first, &script);
    let twice = run(&mut second, &script);

    let hits = hits_in(&once);
    assert!(hits.len() >= 3, "too few hits to mean anything: {hits:?}");
    assert!(
        once.iter()
            .flatten()
            .any(|fb| matches!(fb, Feedback::PlayerHit { .. })),
        "no enemy ever hit the player"
    );
    assert!(
        hits.iter().all(|&(_, _, point)| point != Vec3::ZERO),
        "{hits:?}"
    );
    assert_eq!(once, twice);
}

use crate::input::InventoryCommand;
use crate::mode::ArenaMode;
use crate::test_support::{SEARCH_TICKS, wave_tuning};

use crate::test_support::{carrying, weighing};

/// How far `sim`'s player gets over the next 60 ticks of walking forward.
fn walked(sim: &mut SearchlightSim) -> f32 {
    let start = sim.player().position;
    hold(sim, &walking(None), 60);
    let end = sim.player().position;
    Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
}

#[test]
fn the_sim_reports_the_load_state_for_each_outline_row() {
    let expected = [
        (15.0, LoadState::Fine),
        (20.0, LoadState::Slowed),
        (25.0, LoadState::NoSprint),
        (30.0, LoadState::CannotMove),
    ];

    for (kg, state) in expected {
        let mut sim = load_sim(kg);
        sim.tick(&idle(), DT);

        assert_eq!(sim.load_kg(), kg);
        assert_eq!(sim.stat(Stat::CarryCapacity), 30.0);
        assert_eq!(sim.load_state(), state, "{kg} kg of 30");
    }
}

#[test]
fn a_slowed_player_covers_less_ground() {
    let mut free = load_sim(0.0);
    let fine = walked(&mut free);
    for kg in [20.0, 25.0] {
        let mut sim = load_sim(kg);

        let slowed = walked(&mut sim);

        assert!(fine > 1.0, "the unloaded player barely moved: {fine}");
        assert!(slowed < fine * 0.8, "{kg} kg: {slowed} m vs {fine} m");
        assert!(slowed > fine * 0.6, "{kg} kg: {slowed} m vs {fine} m");
        assert_eq!(
            sim.max_speed(),
            4.0,
            "the walking speed itself is unchanged"
        );
    }
}

#[test]
fn a_player_below_the_slowed_threshold_walks_at_full_speed() {
    let mut free = load_sim(0.0);
    let mut light = load_sim(15.0);

    let fine = walked(&mut free);
    let loaded = walked(&mut light);

    assert!((fine - loaded).abs() < 1e-3, "{loaded} m vs {fine} m");
}

#[test]
fn a_red_player_does_not_move() {
    let mut sim = load_sim(30.0);

    let moved = walked(&mut sim);

    assert!(moved < 0.01, "a player at 30 of 30 kg moved {moved} m");
}

#[test]
fn a_slowed_player_lists_load_among_the_movement_speed_contributions() {
    let mut slowed = load_sim(20.0);
    let mut fine = load_sim(15.0);
    slowed.tick(&idle(), DT);
    fine.tick(&idle(), DT);

    assert_eq!(
        movement_speed(&slowed, SourceLabel::Load),
        [Verb::Scale(0.7)]
    );
    assert_eq!(movement_speed(&fine, SourceLabel::Load), []);
    assert!((slowed.stat(Stat::MovementSpeed) - 0.7).abs() < 1e-5);
    assert_eq!(fine.stat(Stat::MovementSpeed), 1.0);
}

#[test]
fn a_held_lean_is_a_stance_scale_on_movement_speed() {
    let mut leaning_sim = load_sim(0.0);
    let mut upright = load_sim(0.0);
    leaning_sim.tick(&walking(Some(LeanSide::Left)), DT);
    upright.tick(&walking(None), DT);

    assert_eq!(
        movement_speed(&leaning_sim, SourceLabel::Stance),
        [Verb::Scale(0.5)]
    );
    assert_eq!(movement_speed(&upright, SourceLabel::Stance), []);
}

#[test]
fn a_slowed_leaning_player_moves_at_both_scales_multiplied() {
    let mut sim = load_sim(20.0);

    sim.tick(&walking(Some(LeanSide::Left)), DT);

    assert!((sim.stat(Stat::MovementSpeed) - 0.35).abs() < 1e-5);
}

#[test]
fn moving_items_off_the_player_below_slowed_restores_full_speed() {
    let heavy = |kg_a: f32, kg_b: f32| {
        let mut config = carrying(loot_config(Remains::default()), 0.0);
        config
            .carry
            .items
            .insert(ItemId::new("crate_a"), weighing(kg_a));
        config
            .carry
            .items
            .insert(ItemId::new("crate_b"), weighing(kg_b));
        config.loadout = config.loadout.with_inventory(vec![
            Item::Other(Piece::new(ItemId::new("crate_a"))),
            Item::Other(Piece::new(ItemId::new("crate_b"))),
        ]);
        looting_sim(config)
    };
    let walked_back = |sim: &mut SearchlightSim| {
        let start = sim.player().position;
        hold(sim, &backing_away(), 60);
        let end = sim.player().position;
        Vec3::new(end.x - start.x, 0.0, end.z - start.z).length()
    };
    let into_the_body = asking(InventoryCommand::Move {
        from: Source::Inventory(0),
        to: Place::Body,
    });
    let mut lightened = heavy(15.0, 10.0);
    let mut still_loaded = heavy(15.0, 10.0);
    let mut unloaded = heavy(0.0, 0.0);

    lightened.tick(&into_the_body, DT);
    lightened.tick(&idle(), DT);
    still_loaded.tick(&idle(), DT);
    unloaded.tick(&idle(), DT);
    let state_before = still_loaded.load_state();
    let state_after = lightened.load_state();
    let after = walked_back(&mut lightened);
    let before = walked_back(&mut still_loaded);
    let free = walked_back(&mut unloaded);

    assert_eq!(state_before, LoadState::NoSprint);
    assert_eq!(state_after, LoadState::Fine);
    assert!(before < free * 0.8, "{before} m vs {free} m");
    assert!((after - free).abs() < 1e-3, "{after} m vs {free} m");
}

#[test]
fn taking_a_heavy_item_from_a_body_slows_the_player() {
    let mut config = loot_config(Remains {
        carried: vec![Item::Other(Piece::new(ItemId::new("loot")))],
        ..Remains::default()
    });
    config
        .carry
        .items
        .insert(ItemId::new("loot"), weighing(20.0));
    let mut sim = looting_sim(config);
    sim.tick(&idle(), DT);
    let before = sim.load_state();

    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);

    assert_eq!(before, LoadState::Fine);
    assert_eq!(sim.load_kg(), 20.0);
    assert_eq!(sim.load_state(), LoadState::Slowed);
}

/// A magazine of the `body_mag` item holding `rounds` of `bullet`.
fn body_mag(rounds: u32) -> Magazine {
    let spec = searchlight_rules::MagazineSpec {
        well: searchlight_rules::MagazineWell::new("test"),
        caliber: searchlight_rules::Caliber::new("test"),
        slot: searchlight_rules::SlotKind::new("test"),
        capacity: 30,
    };
    Magazine::filled(
        ItemId::new("body_mag"),
        &spec,
        &ItemId::new("bullet"),
        rounds,
    )
    .expect("the rounds fit the magazine")
}

/// Remains of 9.6 kg: a 0.5 kg backpack, a 4 kg `loot` item, 10 loose rounds of 0.02 kg
/// (0.2), a 1 kg rig holding a 0.3 kg magazine of 10 rounds (1.5 in all) and a 3 kg rifle
/// whose 0.3 kg magazine holds 5 rounds, one chambered (3.4 in all).
fn weighed_remains_config() -> SimConfig {
    let mut rig = Rig::new(ItemId::new("body_rig"), &crate::test_support::rig_spec(1));
    rig.stow(body_mag(10)).expect("the rig has a slot");
    let mut config = loot_config(Remains {
        rig: Some(rig),
        backpack: Some(Piece::new(ItemId::new("backpack_small"))),
        carried: vec![
            Item::Other(Piece::new(ItemId::new("loot"))),
            crate::test_support::ammo_box("bullet", 10),
            Item::Weapon(crate::test_support::rifle_from(body_mag(5))),
        ],
    });
    let items = &mut config.carry.items;
    items.insert(ItemId::new("loot"), weighing(4.0));
    items.insert(ItemId::new("backpack_small"), weighing(0.5));
    items.insert(ItemId::new("bullet"), weighing(0.02));
    items.insert(ItemId::new("body_mag"), weighing(0.3));
    items.insert(ItemId::new("body_rig"), weighing(1.0));
    items.insert(ItemId::new("test_rifle"), weighing(3.0));
    config
}

#[test]
fn looted_weight_is_the_remains_weight() {
    let mut sim = looting_sim(weighed_remains_config());
    sim.tick(&idle(), DT);
    let before = sim.looted_weight().expect("a body is open");
    let load_before = sim.load_kg();

    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);

    let after = sim.looted_weight().expect("the body is still open");
    assert!((before - 9.6).abs() < 1e-4, "{before} kg");
    assert!(
        (after - 5.6).abs() < 1e-4,
        "{after} kg after taking the 4 kg item"
    );
    assert!(
        (sim.load_kg() - load_before - 4.0).abs() < 1e-4,
        "the player's load rose by what the body lost"
    );
}

#[test]
fn looted_weight_is_none_until_a_body_is_open() {
    let mut sim = sim_with_a_body(weighed_remains_config(), &[]);
    look_down_at_the_body(&mut sim);
    let unsearched = sim.looted_weight();

    let (done, _) = search(&mut sim, 30);

    assert!(done.is_some(), "the search never finished");
    assert_eq!(unsearched, None);
    assert!(sim.looted_weight().is_some());
}

#[test]
fn a_dead_enemy_keeps_its_grade() {
    let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
    let mut sim = SearchlightSim::with_start(
        arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
        test_config(rifle_with(10), vec![]),
        Start::Empty,
    );
    sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
    sim.spawn_enemy(1, Grade::Novice).expect("a free marker");

    sim.kill_enemy(0);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let grade_of = |number: u16| sim.bodies().get(&number).map(|body| body.grade);
    assert_eq!(grade_of(0), Some(Some(Grade::Veteran)));
    assert_eq!(grade_of(1), Some(Some(Grade::Novice)));
}

#[test]
fn a_dead_target_that_was_no_enemy_leaves_a_body_with_no_grade() {
    let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
    let mut sim = SearchlightSim::with_start(
        arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
        test_config(rifle_with(10), vec![]),
        Start::Empty,
    );
    sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
    sim.spawn_enemy(1, Grade::Veteran).expect("a free marker");
    sim.targets[sim.dummy_count + 1].enemy = None;

    sim.kill_enemy(0);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let grade_of = |number: u16| sim.bodies().get(&number).map(|body| body.grade);
    assert_eq!(grade_of(0), Some(Some(Grade::Veteran)));
    assert_eq!(grade_of(1), Some(None));
}

#[test]
fn a_player_who_looted_a_heavy_item_restarts_at_the_start_kit_load() {
    let mut config = loot_config(Remains {
        carried: vec![Item::Other(Piece::new(ItemId::new("loot")))],
        ..Remains::default()
    });
    config
        .carry
        .items
        .insert(ItemId::new("loot"), weighing(20.0));
    let mut sim = looting_sim(config);
    sim.tick(&taking_the_first_item(), DT);
    sim.tick(&idle(), DT);
    let slowed = sim.load_state();

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);

    assert_eq!(slowed, LoadState::Slowed);
    assert_eq!(sim.load_kg(), 0.0);
    assert_eq!(sim.load_state(), LoadState::Fine);
    assert_eq!(movement_speed(&sim, SourceLabel::Load), []);
}

#[test]
fn a_dead_enemy_leaves_a_body_at_its_floor_point() {
    let markers = [BODY_AT, Vec3::new(4.0, 0.0, 6.0)];
    let arena = arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 10.0)]);
    let config = loot_config(two_magazines());
    let mut sim = SearchlightSim::start(arena, config.clone());
    sim.tick(&idle(), DT);
    assert!(sim.bodies().is_empty(), "nothing has died yet");

    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let numbers: Vec<u16> = sim.bodies().keys().copied().collect();
    assert_eq!(numbers, [0, 1]);
    for (number, marker) in markers.iter().enumerate() {
        let body = &sim.bodies()[&u16::try_from(number).unwrap()];
        assert!(
            body.point.distance(*marker) < 0.05,
            "body {number} lies at {} not at {marker}",
            body.point
        );
        assert_eq!(body.remains, config.enemy_remains);
        assert!(!body.searched);
    }
}

#[test]
fn a_finished_search_opens_the_bodys_two_magazines() {
    let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut sim);

    let (opened_on, feedback) = search(&mut sim, 30);

    let tick = opened_on.expect("the search never finished");
    let ticks = usize::try_from(SEARCH_TICKS).unwrap();
    assert!(
        (ticks - 1..=ticks + 1).contains(&tick),
        "the search finished on tick {tick}, not after about {ticks}"
    );
    assert!(feedback.contains(&Feedback::SearchOpened { body: 0 }));
    assert_eq!(sim.looting(), Some(0));
    let carried = &sim.bodies()[&0].remains.carried;
    assert_eq!(carried.len(), 2, "{carried:?}");
    assert!(
        carried
            .iter()
            .all(|item| matches!(item, Item::Magazine(m) if m.rounds() == 30)),
        "{carried:?}"
    );
    assert!(sim.bodies()[&0].searched);
}

#[test]
fn use_on_a_living_enemy_starts_no_search() {
    let mut dead = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut living = loot_sim(loot_config(two_magazines()), &[]);
    look_down_at_the_body(&mut dead);
    look_down_at_the_body(&mut living);

    let (dead_opened, _) = search(&mut dead, 30);
    let (living_opened, feedback) = search(&mut living, 30);

    assert!(
        dead_opened.is_some(),
        "a dead enemy in the same place is searched"
    );
    assert_eq!(living_opened, None);
    assert!(
        !feedback.contains(&Feedback::SearchCancelled),
        "no search was started to cancel"
    );
    assert_eq!(living.looting(), None);
    assert_eq!(living.enemies_alive(), 1);
    assert!(living.bodies().is_empty());
}

#[test]
fn leaving_reach_cancels_the_search() {
    let mut config = loot_config(two_magazines());
    config.search_ticks = 90;
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    assert_eq!(sim.body_in_view(), Some(0), "the body starts in view");

    let mut feedback = Vec::new();
    sim.tick(&using(), DT);
    feedback.extend(sim.drain_feedback());
    for _ in 0..60 {
        sim.tick(&backing_away(), DT);
        feedback.extend(sim.drain_feedback());
    }
    for _ in 0..100 {
        sim.tick(&idle(), DT);
        feedback.extend(sim.drain_feedback());
    }

    let cancelled = feedback
        .iter()
        .filter(|feedback| **feedback == Feedback::SearchCancelled)
        .count();
    assert_eq!(cancelled, 1, "{feedback:?}");
    assert!(!opened(&feedback), "{feedback:?}");
    assert_eq!(sim.looting(), None);
}

#[test]
fn using_a_searched_body_again_opens_it_the_same_tick() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.drain_feedback();
    assert_eq!(sim.looting(), None);

    sim.tick(&using(), DT);

    assert_eq!(
        sim.drain_feedback(),
        [Feedback::SearchOpened { body: 0 }],
        "opened on the very tick of the press"
    );
    assert_eq!(sim.looting(), Some(0));
}

/// Where a second enemy stands, facing the player and out of the body's way.
const KILLER_AT: Vec3 = Vec3::new(-6.0, 0.0, 6.0);

/// A sim with a body at [`BODY_AT`] and a living enemy that shoots the player on sight
/// after a long reaction, for `damage` a shot. Searches take `search_ticks`.
fn sim_with_a_body_and_a_shooter(damage: u32, search_ticks: u32) -> SearchlightSim {
    let mut config = test_config(rifle_with(30), vec![]);
    config.enemy.patrol_speed = 0.0;
    config.enemy.reaction_ticks = 60;
    config.enemy.damage = damage;
    config.enemy_remains = two_magazines();
    config.search_ticks = search_ticks;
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
fn death_tick() -> usize {
    let mut sim = sim_with_a_body_and_a_shooter(100, SEARCH_TICKS);
    (0..300)
        .find(|_| {
            sim.tick(&idle(), DT);
            sim.drain_feedback().contains(&Feedback::PlayerDied)
        })
        .expect("the shooter never killed the player")
}

#[test]
fn a_move_queued_on_the_tick_the_player_dies_is_not_applied() {
    let death = death_tick();
    let mut sim = sim_with_a_body_and_a_shooter(100, 2);
    look_down_at_the_body(&mut sim);
    let (opened_on, _) = search(&mut sim, 30);
    let elapsed = 1 + opened_on.expect("the search never finished") + 1;
    assert!(elapsed < death, "the screen opens after the death tick");
    for _ in elapsed..death {
        sim.tick(&idle(), DT);
    }
    assert_eq!(sim.looting(), Some(0), "the screen is still open");
    assert!(!sim.player_body().is_dead());
    sim.drain_feedback();

    sim.tick(&taking_the_first_item(), DT);

    assert!(sim.drain_feedback().contains(&Feedback::PlayerDied));
    assert_eq!(sim.loadout().inventory().len(), 0, "{:?}", sim.loadout());
    assert_eq!(sim.bodies()[&0].remains, two_magazines());
}

/// Presses use so a `search_ticks` search would finish on tick `finish` of a sim whose
/// shooter does `damage` a shot, and returns each tick's feedback up to and including it.
fn feedback_of_a_search_finishing_on(
    finish: usize,
    damage: u32,
    search_ticks: u32,
) -> Vec<Vec<Feedback>> {
    let mut sim = sim_with_a_body_and_a_shooter(damage, search_ticks);
    look_down_at_the_body(&mut sim);
    let press = finish - usize::try_from(search_ticks).unwrap();
    (1..=finish)
        .map(|tick| {
            let command = if tick == press { using() } else { idle() };
            sim.tick(&command, DT);
            sim.drain_feedback()
        })
        .collect()
}

#[test]
fn a_search_finishing_on_the_tick_the_player_dies_opens_nothing() {
    let death = death_tick();
    let ticks = 20;
    // The same schedule against a shooter that cannot kill finishes the search on `death`.
    let control = feedback_of_a_search_finishing_on(death, 1, ticks);
    let last = control.last().expect("the schedule has ticks");
    assert!(opened(last), "the schedule misses the finish: {control:?}");

    let lethal = feedback_of_a_search_finishing_on(death, 100, ticks);

    let last = lethal.last().expect("the schedule has ticks");
    assert!(last.contains(&Feedback::PlayerDied), "{lethal:?}");
    assert!(!opened(last), "{lethal:?}");
    assert!(
        !last.contains(&Feedback::SearchCancelled),
        "death ends the search without a word: {lethal:?}"
    );
}

#[test]
fn restart_removes_bodies_and_restores_the_kit_and_inventory() {
    let mut config = loot_config(two_magazines());
    config.loadout = config
        .loadout
        .clone()
        .with_backpack(ItemId::new("backpack_small"))
        .with_inventory(vec![rag()]);
    let start = config.loadout.clone();
    let mut sim = looting_sim(config);
    sim.tick(&taking_the_first_item(), DT);
    assert_eq!(sim.loadout().inventory().len(), 2, "a magazine was taken");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);

    assert!(sim.bodies().is_empty(), "{:?}", sim.bodies());
    assert_eq!(sim.looting(), None);
    assert_eq!(sim.loadout(), &start);
    assert_eq!(sim.enemies_alive(), 1, "the enemy stands again");
}

#[test]
fn a_move_from_the_body_being_looted_applies_on_the_tick() {
    let mut sim = looting_sim(loot_config(two_magazines()));

    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.loadout().inventory().len(), 1);
    assert!(matches!(sim.loadout().inventory()[0], Item::Magazine(_)));
    assert_eq!(sim.bodies()[&0].remains.carried.len(), 1);
}

#[test]
fn a_move_from_a_body_not_being_looted_is_refused() {
    let mut config = loot_config(two_magazines());
    config.loadout = config.loadout.clone().with_inventory(vec![rag()]);
    let mut sim = sim_with_a_body(config, &[]);
    assert!(sim.bodies().contains_key(&0), "the enemy left a body");
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.tick(&taking_the_first_item(), DT);
    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(0),
            to: Place::Body,
        }),
        DT,
    );

    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.bodies()[&0], body);
}

#[test]
fn a_move_from_a_body_out_of_reach_is_refused() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    for _ in 0..90 {
        sim.tick(&backing_away(), DT);
    }
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.bodies()[&0], body);
}

#[test]
fn looted_out_of_reach_is_true_only_while_a_body_screen_is_open_beyond_reach() {
    let mut in_reach = looting_sim(loot_config(two_magazines()));
    let mut closed = looting_sim(loot_config(two_magazines()));
    let mut beyond = looting_sim(loot_config(two_magazines()));
    let before_any_search = sim_with_a_body(loot_config(two_magazines()), &[]);
    in_reach.tick(&idle(), DT);
    closed.tick(&asking(InventoryCommand::Close), DT);
    for _ in 0..90 {
        closed.tick(&backing_away(), DT);
        beyond.tick(&backing_away(), DT);
    }

    assert_eq!(beyond.looting(), Some(0), "the screen stays open");
    assert_eq!(closed.looting(), None);
    assert!(!in_reach.looted_out_of_reach(), "open and in reach");
    assert!(!before_any_search.looted_out_of_reach(), "no screen yet");
    assert!(!closed.looted_out_of_reach(), "closed, then out of reach");
    assert!(beyond.looted_out_of_reach(), "open and out of reach");
}

#[test]
fn close_ends_the_looting() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.looting(), None);
    assert_eq!(sim.loadout(), &loadout, "a closed screen moves nothing");
    assert_eq!(sim.bodies()[&0], body);
}

#[test]
fn a_body_behind_a_wall_is_not_in_view() {
    let wall = (Vec3::new(-3.0, 0.0, 0.7), Vec3::new(3.0, 4.0, 0.8));
    let mut open = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut walled = sim_with_a_body(loot_config(two_magazines()), &[wall]);
    look_down_at_the_body(&mut open);
    look_down_at_the_body(&mut walled);

    let (opened_behind_the_wall, _) = search(&mut walled, 30);

    assert_eq!(open.body_in_view(), Some(0));
    assert_eq!(walled.body_in_view(), None);
    assert_eq!(opened_behind_the_wall, None);
    assert_eq!(walled.looting(), None);
}

#[test]
fn a_control_in_reach_keeps_the_use_over_a_body_in_view() {
    // The body lies 1 m ahead; the ray, 40 degrees down, passes 0.6 m from its point and
    // reaches the post 0.1 m after its closest approach, so the post does not hide the body
    // by being nearer: only the control's priority keeps the search from starting.
    let near = Vec3::new(0.0, 0.0, 1.0);
    let post = (Vec3::new(-0.3, 0.0, 1.45), Vec3::new(0.3, 1.0, 1.9));
    let route = [Vec3::new(0.0, 0.0, 10.0)];
    let pitch = -40.0_f32.to_radians();
    let with_post = arena_with_controls(&[], Vec3::ZERO, &[near], &route, &[post]);
    let mut mode = ArenaMode::new(with_post, loot_config(two_magazines()), wave_tuning(1));
    mode.sim_mut().kill_enemy(0);
    mode.tick(&idle(), DT);
    mode.tick(&turning(0.0, pitch), DT);
    assert_eq!(
        mode.sim().body_in_view(),
        Some(0),
        "the post does not hide the body"
    );
    assert_eq!(mode.sim().control_in_reach(), Some(0));
    assert_eq!(mode.tally().map(|tally| tally.wave), Some(1));

    mode.tick(&using(), DT);
    let mut feedback = mode.drain_feedback();
    for _ in 0..20 {
        mode.tick(&idle(), DT);
        feedback.extend(mode.drain_feedback());
    }

    assert_eq!(
        mode.tally().map(|tally| tally.wave),
        Some(2),
        "the control's action fired"
    );
    assert!(!opened(&feedback), "{feedback:?}");
    assert_eq!(mode.sim().looting(), None);
}

#[test]
fn a_body_in_line_but_beyond_search_reach_is_not_in_view() {
    let mut short = loot_config(two_magazines());
    short.search_reach = 1.0;
    let mut near = sim_with_a_body(loot_config(two_magazines()), &[]);
    let mut far = sim_with_a_body(short, &[]);
    look_down_at_the_body(&mut near);
    look_down_at_the_body(&mut far);

    let (opened_far, _) = search(&mut far, 30);

    assert_eq!(
        near.body_in_view(),
        Some(0),
        "dead on the ray and within the default reach"
    );
    assert_eq!(far.body_in_view(), None);
    assert_eq!(opened_far, None);
    assert_eq!(far.looting(), None);
}

#[test]
fn a_body_looked_at_just_short_of_its_point_is_in_view() {
    let mut sim = sim_with_a_body(loot_config(two_magazines()), &[]);
    let pitch = sim.eye_height().atan2(BODY_AT.z - 0.3);

    sim.tick(&turning(0.0, -pitch), DT);
    sim.drain_feedback();
    let (opened_on, _) = search(&mut sim, 30);

    assert_eq!(
        sim.body_in_view(),
        Some(0),
        "the floor ahead of it is not a wall"
    );
    assert!(opened_on.is_some(), "the search never finished");
}

#[test]
fn a_search_opens_exactly_search_ticks_after_the_press() {
    for ticks in [1_u32, 2, 6, 10] {
        let mut config = loot_config(two_magazines());
        config.search_ticks = ticks;
        let mut sim = sim_with_a_body(config, &[]);
        look_down_at_the_body(&mut sim);

        let (opened_on, _) = search(&mut sim, 30);

        assert_eq!(
            opened_on,
            Some(usize::try_from(ticks).unwrap()),
            "{ticks} ticks"
        );
    }
}

/// A sim looking at a body whose search takes `ticks`.
fn sim_to_search_for(ticks: u32) -> SearchlightSim {
    let mut config = loot_config(two_magazines());
    config.search_ticks = ticks;
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim
}

#[test]
fn search_progress_counts_from_the_press() {
    let mut sim = sim_to_search_for(10);
    assert_eq!(sim.search_progress(), None, "no search before the press");

    sim.tick(&using(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 0,
            total: 10
        })
    );

    for elapsed in 1..=3 {
        sim.tick(&idle(), DT);
        assert_eq!(
            sim.search_progress(),
            Some(SearchProgress { elapsed, total: 10 })
        );
    }
}

#[test]
fn changing_search_ticks_mid_search_keeps_the_started_total() {
    let mut sim = sim_to_search_for(10);
    sim.tick(&using(), DT);
    sim.tick(&idle(), DT);

    sim.origin.1.search_ticks = 40;
    sim.tick(&idle(), DT);

    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 2,
            total: 10
        })
    );
}

#[test]
fn a_one_tick_search_shows_progress_after_the_press_and_opens_the_next_tick() {
    let mut sim = sim_to_search_for(1);

    sim.tick(&using(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 0,
            total: 1
        })
    );
    assert_eq!(sim.looting(), None);

    sim.tick(&idle(), DT);

    assert_eq!(sim.search_progress(), None);
    assert_eq!(sim.looting(), Some(0));
}

#[test]
fn pressing_use_again_mid_search_does_not_reset_the_progress() {
    let mut sim = sim_to_search_for(10);
    sim.tick(&using(), DT);
    sim.tick(&idle(), DT);
    sim.tick(&idle(), DT);

    sim.tick(&using(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 3,
            total: 10
        })
    );

    sim.tick(&idle(), DT);
    assert_eq!(
        sim.search_progress(),
        Some(SearchProgress {
            elapsed: 4,
            total: 10
        })
    );
}

#[test]
fn a_cancelled_search_has_no_progress() {
    let mut sim = sim_to_search_for(90);
    sim.tick(&using(), DT);
    assert!(sim.search_progress().is_some());

    for _ in 0..60 {
        sim.tick(&backing_away(), DT);
    }

    assert_eq!(sim.search_progress(), None);
}

#[test]
fn reopening_a_searched_body_has_no_progress() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    sim.tick(&asking(InventoryCommand::Close), DT);

    sim.tick(&using(), DT);

    assert_eq!(sim.looting(), Some(0));
    assert_eq!(sim.search_progress(), None);
}

#[test]
fn an_inventory_move_applies_with_no_body_being_looted() {
    let mut config = test_config(rifle_with(30), vec![]);
    config.loadout = Loadout::new(rifle_with(30), empty_rig(2))
        .with_inventory(vec![rag(), Item::Magazine(mag(30, 30))]);
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    sim.tick(
        &asking(InventoryCommand::Move {
            from: Source::Inventory(1),
            to: Place::MagazineSlots,
        }),
        DT,
    );

    assert_eq!(sim.rig().slots(), [Some(mag(30, 30)), None]);
    assert_eq!(sim.loadout().inventory(), [rag()]);
}

#[test]
fn a_dying_player_ends_the_looting_and_moves_nothing() {
    let mut sim = looting_sim(loot_config(two_magazines()));
    let (loadout, body) = (sim.loadout().clone(), sim.bodies()[&0].clone());

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&taking_the_first_item(), DT);

    assert_eq!(sim.looting(), None);
    assert!(sim.player_body().is_dead(), "no restart was asked for");
    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.bodies()[&0], body);
}

mod waves {
    use super::*;
    use crate::test_support::arena_with;

    /// The test tuning with the eye 0.715 m above the centre, where the standing volumes
    /// were posed to be shot level.
    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
        crate::test_support::set_eye_above_centre(&mut config, 0.715);
        config
    }

    fn idle() -> SearchlightCommand {
        SearchlightCommand::default()
    }

    fn pull() -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    fn restart() -> SearchlightCommand {
        SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        }
    }

    /// A far waypoint straight ahead of the markers, so enemies face away from the player.
    const AHEAD: Vec3 = Vec3::new(0.0, 0.0, 40.0);

    fn empty_sim(markers: &[Vec3]) -> SearchlightSim {
        SearchlightSim::with_start(
            arena_with(&[], Vec3::ZERO, markers, &[AHEAD]),
            config(),
            Start::Empty,
        )
    }

    fn hits(feedback: Vec<Feedback>) -> Vec<u16> {
        feedback
            .into_iter()
            .filter_map(|feedback| match feedback {
                Feedback::Hit { target, .. } => Some(target),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn spawn_enemy_places_an_enemy_at_the_marker() {
        let mut sim = empty_sim(&[Vec3::new(5.0, 0.0, 10.0), Vec3::new(-5.0, 0.0, 10.0)]);
        assert_eq!(sim.enemy_count(), 0);

        let spawned = sim.spawn_enemy(1, Grade::Experienced);

        assert_eq!(spawned, Ok(()));
        assert_eq!(sim.enemy_count(), 1);
        assert_eq!(sim.enemies_alive(), 1);
        let state = sim.enemy_state(0).expect("the enemy spawned");
        assert!((state.position.x + 5.0).abs() < 1e-3, "{state:?}");
        assert!((state.position.z - 10.0).abs() < 1e-3, "{state:?}");
        assert!(
            (state.position.y - stand_height()).abs() < 1e-3,
            "{state:?}"
        );
    }

    #[test]
    fn a_spawned_enemy_faces_its_nearest_waypoint_and_walks_it() {
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -10.0),
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(10.0, 0.0, 10.0), AHEAD],
        );
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let spawned = sim.enemy_state(0).expect("the enemy spawned");
        for _ in 0..30 {
            sim.tick(&idle(), DT);
        }

        let walked = sim.enemy_state(0).expect("the enemy is alive");
        assert!((spawned.yaw - FRAC_PI_2).abs() < 1e-3, "{spawned:?}");
        assert!(walked.position.x > 0.5, "{walked:?}");
    }

    #[test]
    fn a_spawned_enemy_takes_the_next_target_number_after_the_dummies() {
        let mut arena =
            (*arena_with(&[], Vec3::ZERO, &[Vec3::new(0.0, 0.0, 10.0)], &[AHEAD])).clone();
        arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0), Vec3::new(-4.0, 0.0, 4.0)];
        let mut sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let feedback = run_until_hit(&mut sim, &pull());

        assert_eq!(hits(feedback), [2]);
    }

    #[test]
    fn a_respawned_enemy_takes_a_new_target_number_and_the_dead_keep_theirs() {
        let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        assert_eq!(sim.enemies_alive(), 0);
        sim.drain_feedback();

        let respawned = sim.spawn_enemy(0, Grade::Experienced);
        let feedback = run_until_hit(&mut sim, &pull());

        assert_eq!(respawned, Ok(()));
        assert_eq!(sim.enemy_count(), 2);
        assert!(sim.enemy_state(0).is_none());
        assert!(sim.enemy_state(1).is_some());
        assert_eq!(hits(feedback), [1]);
    }

    #[test]
    fn an_occupied_marker_is_not_free() {
        let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0), Vec3::new(0.0, 0.0, 20.0)]);
        let before = sim.free_enemy_spawns();

        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");
        let while_occupied = sim.free_enemy_spawns();
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        let after_death = sim.free_enemy_spawns();

        assert_eq!(before, [0, 1]);
        assert_eq!(while_occupied, [1]);
        assert_eq!(after_death, [0, 1]);
    }

    #[test]
    fn a_marker_within_a_capsule_width_of_a_character_is_not_free() {
        let mut arena = (*arena_with(
            &[],
            Vec3::ZERO,
            &[
                Vec3::new(0.55, 0.0, 0.0),
                Vec3::new(0.9, 0.0, 0.0),
                Vec3::new(-8.0, 0.0, 4.0),
                Vec3::new(-8.5, 0.0, 4.0),
                Vec3::new(-8.0, 5.0, 4.0),
            ],
            &[AHEAD],
        ))
        .clone();
        arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0)];
        let sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);

        let free = sim.free_enemy_spawns();

        // 0.55 m from the player and 0.0 and 0.5 m from the dummy are touching; 0.9 m is not,
        // and a marker high above the dummy still counts as on it.
        assert_eq!(free, [1]);
    }

    #[test]
    fn spawn_enemy_refuses_an_occupied_or_unknown_marker() {
        let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);

        let unknown = sim.spawn_enemy(1, Grade::Experienced);
        let first = sim.spawn_enemy(0, Grade::Experienced);
        let occupied = sim.spawn_enemy(0, Grade::Experienced);

        assert_eq!(unknown, Err(SpawnError::UnknownMarker { marker: 1 }));
        assert_eq!(first, Ok(()));
        assert_eq!(occupied, Err(SpawnError::OccupiedMarker { marker: 0 }));
        assert_eq!(sim.enemy_count(), 1);
    }

    #[test]
    fn with_start_at_markers_matches_start() {
        let arena = arena_with(
            &[],
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)],
            &[AHEAD],
        );

        let with = SearchlightSim::with_start(arena.clone(), config(), Start::AtMarkers);
        let plain = SearchlightSim::start(arena, config());

        assert_eq!(with.enemy_count(), 2);
        assert_eq!(with.enemies_alive(), 2);
        assert_eq!(with.enemy_state(1), plain.enemy_state(1));
        assert_eq!(with.free_enemy_spawns(), plain.free_enemy_spawns());
        assert_eq!(with.kills(), 0);
    }

    #[test]
    fn kills_counts_player_kills_and_resets_on_restart() {
        let mut sim = empty_sim(&[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)]);
        sim.spawn_enemy(0, Grade::Experienced).expect("free");
        sim.spawn_enemy(1, Grade::Experienced).expect("free");
        let none = sim.kills();

        sim.kill_enemy(0);
        let one = sim.kills();
        sim.kill_enemy(1);
        let two = sim.kills();
        sim.tick(&idle(), DT);
        let after_removal = sim.kills();
        sim.kill_player();
        sim.tick(&restart(), DT);

        assert_eq!((none, one, two, after_removal), (0, 1, 2, 2));
        assert_eq!(sim.kills(), 0);
        assert_eq!(sim.enemy_count(), 0);
        assert_eq!(sim.enemies_alive(), 0);
    }

    #[test]
    fn an_empty_start_survives_restart() {
        let mut sim = empty_sim(&[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)]);
        sim.spawn_enemy(0, Grade::Experienced).expect("free");
        sim.kill_player();

        sim.tick(&restart(), DT);

        assert!(!sim.player_body().is_dead());
        assert_eq!(sim.enemy_count(), 0);
        assert_eq!(sim.free_enemy_spawns(), [0, 1]);
        assert_eq!(sim.spawn_enemy(0, Grade::Experienced), Ok(()));
        assert_eq!(sim.enemy_count(), 1);
    }

    #[test]
    fn a_restart_of_an_at_markers_sim_brings_the_enemies_back() {
        let arena = arena_with(&[], Vec3::ZERO, &[Vec3::new(0.0, 0.0, 10.0)], &[AHEAD]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::AtMarkers);
        sim.kill_enemy(0);
        sim.tick(&idle(), DT);
        assert_eq!(sim.enemies_alive(), 0);
        sim.kill_player();

        sim.tick(&restart(), DT);

        assert_eq!(sim.enemies_alive(), 1);
        assert_eq!(sim.kills(), 0);
    }

    #[test]
    fn a_hit_on_a_dummy_is_not_a_kill() {
        let mut arena = (*arena_with(&[], Vec3::ZERO, &[], &[])).clone();
        arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 10.0)];
        let mut config = config();
        set_round_damage(&mut config, 1_000);
        let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::AtMarkers);

        let feedback = run_until_hit(&mut sim, &pull());

        assert_eq!(hits(feedback), [0]);
        assert!(sim.dummy_body(0).expect("a dummy").is_dead());
        assert_eq!(sim.kills(), 0);
    }

    #[test]
    fn a_non_lethal_hit_on_an_enemy_is_not_a_kill_and_the_lethal_one_is() {
        let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
        sim.spawn_enemy(0, Grade::Experienced).expect("free");
        // The 3-tick cooldown allows the second pull on tick 3; each round lands the tick
        // after its pull, and two 30-damage head hits kill.
        let mut kills_after = Vec::new();
        for tick in 0..5 {
            sim.tick(
                &if tick == 0 || tick == 3 {
                    pull()
                } else {
                    idle()
                },
                DT,
            );
            kills_after.push(sim.kills());
            if tick == 0 {
                assert!(!sim.enemy_body(0).expect("an enemy").is_dead());
                assert_eq!(sim.enemies_alive(), 1);
            }
        }

        assert_eq!(kills_after, [0, 0, 0, 0, 1]);
        assert_eq!(sim.enemies_alive(), 0);
        assert_eq!(sim.enemy_count(), 1);
    }

    #[test]
    fn a_dead_enemy_is_counted_once_however_long_it_lies() {
        let mut sim = empty_sim(&[Vec3::new(0.0, 0.0, 10.0)]);
        sim.spawn_enemy(0, Grade::Experienced).expect("free");

        sim.kill_enemy(0);
        for _ in 0..5 {
            sim.tick(&idle(), DT);
        }

        assert_eq!(sim.kills(), 1);
    }
}

fn slotting_inventory_item(index: usize) -> SearchlightCommand {
    asking(InventoryCommand::Move {
        from: Source::Inventory(index),
        to: Place::MagazineSlots,
    })
}

#[test]
fn a_dead_enemys_remains_follow_its_grade() {
    let veteran_remains = Remains {
        rig: Some(Rig::new(
            ItemId::new("rig_five"),
            &crate::test_support::rig_spec(5),
        )),
        ..Remains::default()
    };
    let default_remains = Remains {
        rig: Some(Rig::new(
            ItemId::new("test_rig"),
            &crate::test_support::rig_spec(3),
        )),
        ..Remains::default()
    };
    let mut config = test_config(rifle_with(10), vec![]);
    config.enemy_remains = default_remains.clone();
    config
        .grade_remains
        .insert(Grade::Veteran, veteran_remains.clone());
    let markers = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(-5.0, 0.0, 5.0)];
    let mut sim = SearchlightSim::with_start(
        arena_with(&[], Vec3::ZERO, &markers, &[Vec3::new(0.0, 0.0, 40.0)]),
        config,
        Start::Empty,
    );
    sim.spawn_enemy(0, Grade::Veteran).expect("a free marker");
    sim.spawn_enemy(1, Grade::Rookie).expect("a free marker");

    sim.kill_enemy(0);
    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let remains_of = |number: u16| sim.bodies().get(&number).map(|body| body.remains.clone());
    assert_eq!(remains_of(0), Some(veteran_remains), "the veteran's body");
    assert_eq!(remains_of(1), Some(default_remains), "the rookie's body");
}

#[test]
fn reload_right_after_a_rig_swap_does_not_start() {
    let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
    let mut script = vec![wearing(0), reload(), pull()];
    script.extend([idle(); 12]);

    let ticks = run(&mut sim, &script);

    assert_eq!(ticks[1], [], "no reload begins on an empty rig");
    assert_eq!(ticks[2], [Feedback::Fired], "the pull is not blocked");
    assert!(ticks[3..].iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
    assert_eq!(sim.rig().slots(), [None, None, None, None, None]);
    assert_eq!(
        sim.loadout().inventory(),
        [rig_item("test_rig"), Item::Magazine(mag(30, 30))],
        "the full magazine is still in the inventory"
    );
}

#[test]
fn reload_after_slotting_a_magazine_in_the_new_rig_takes_it() {
    let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
    let mut script = vec![wearing(0), slotting_inventory_item(1), reload()];
    script.extend([idle(); 10]);

    let ticks = run(&mut sim, &script);

    assert!(ticks[..12].iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(ticks[12], [Feedback::ReloadDone]);
    assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
    assert_eq!(
        sim.rig().slots(),
        [None, None, None, None, None],
        "the slot the new magazine left stays free"
    );
    assert_eq!(
        sim.loadout().inventory(),
        [rig_item("test_rig"), Item::Magazine(mag(30, 9))],
        "the spent magazine went to the end of the inventory"
    );
}

#[test]
fn wearing_a_rig_mid_reload_ends_it_and_the_rifle_keeps_its_magazine() {
    let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
    let mut script = vec![reload(), idle(), wearing(0), pull()];
    script.extend([idle(); 12]);

    let ticks = run(&mut sim, &script);

    assert_eq!(
        ticks[3],
        [Feedback::Fired],
        "the reload stopped, so the pull fires"
    );
    assert!(
        ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
        "{ticks:?}"
    );
    assert_eq!(
        sim.rifle().magazine(),
        Some(&mag(30, 8)),
        "the rifle's own magazine, one round chambered and one spent"
    );
    assert_eq!(sim.rig().slots(), [None, None, None, None, None]);
    assert_eq!(
        sim.loadout().inventory(),
        [rig_item("test_rig"), Item::Magazine(mag(30, 30))]
    );
}

#[test]
fn wearing_a_backpack_mid_reload_lets_it_finish() {
    let mut sim = sim_wearing(
        vec![mag(30, 30)],
        vec![Item::Other(Piece::new(ItemId::new("pack_big")))],
    );
    let mut script = vec![reload(), idle(), wearing(0)];
    script.extend([idle(); 8]);

    let ticks = run(&mut sim, &script);

    assert!(ticks[..10].iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(ticks[10], [Feedback::ReloadDone]);
    assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
    assert_eq!(sim.rig().slots(), [None]);
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 9)))
    );
    assert_eq!(sim.loadout().backpack(), Some(&ItemId::new("pack_big")));
}

#[test]
fn a_reload_pressed_on_the_tick_of_a_rig_wear_does_not_happen() {
    let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
    let rifle_before = sim.rifle().clone();
    let reload_and_wear = SearchlightCommand {
        reload: true,
        inventory: Some(InventoryCommand::Wear { from: 0 }),
        ..SearchlightCommand::default()
    };
    let mut script = vec![reload_and_wear];
    script.extend([idle(); 14]);

    let ticks = run(&mut sim, &script);

    assert!(ticks.iter().all(Vec::is_empty), "{ticks:?}");
    assert_eq!(sim.rifle(), &rifle_before);
    assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
    assert_eq!(
        sim.loadout().inventory(),
        [rig_item("test_rig"), Item::Magazine(mag(30, 30))]
    );
}

#[test]
fn a_wear_on_the_tick_the_player_dies_is_not_applied() {
    let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);
    let loadout = sim.loadout().clone();

    sim.kill_player();
    sim.tick(&wearing(0), DT);
    sim.tick(&wearing(0), DT);

    assert!(sim.player_body().is_dead());
    assert_eq!(sim.loadout(), &loadout);
    assert_eq!(sim.rig().item(), &ItemId::new("test_rig"));
}

#[test]
fn a_rig_wear_does_not_cut_a_shot_cooldown() {
    let mut sim = sim_wearing(vec![mag(30, 30)], vec![rig_item("rig_five")]);

    let ticks = run(&mut sim, &[pull(), wearing(0), pull(), pull()]);

    assert_eq!(ticks[0], [Feedback::Fired]);
    assert_eq!(ticks[2], [], "the 3-tick cooldown is still running");
    assert_eq!(ticks[3], [Feedback::Fired], "and ends on its own tick");
    assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
}

#[test]
fn a_refused_wear_mid_reload_changes_nothing_and_the_reload_finishes() {
    let inventory = || {
        vec![
            Item::Other(Piece::new(ItemId::new("bandage"))),
            rig_item("rig_five"),
        ]
    };
    for from in [0, 5] {
        let mut control = sim_wearing(vec![mag(30, 30)], inventory());
        let mut sim = sim_wearing(vec![mag(30, 30)], inventory());
        let mut wear_script = vec![reload(), idle(), wearing(from)];
        wear_script.extend([idle(); 8]);
        let mut control_script = vec![reload(), idle(), idle()];
        control_script.extend([idle(); 8]);

        let ticks = run(&mut sim, &wear_script);
        run(&mut control, &control_script);

        assert!(ticks[..10].iter().all(Vec::is_empty), "{from}: {ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone], "{from}");
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)), "{from}");
        assert_eq!(sim.loadout(), control.loadout(), "{from}");
        let mut expected = inventory();
        expected.push(Item::Magazine(mag(30, 9)));
        assert_eq!(sim.loadout().inventory(), expected, "{from}");
    }
}

#[test]
fn a_wear_while_looting_is_ignored() {
    let config = with_gear_to_wear(
        loot_config(two_magazines()),
        vec![
            rig_item("rig_five"),
            Item::Other(Piece::new(ItemId::new("pack_big"))),
        ],
    );
    let mut sim = looting_sim(config);
    let before = sim.loadout().clone();

    sim.tick(&wearing(0), DT);
    sim.tick(&wearing(1), DT);

    assert_eq!(sim.looting(), Some(0), "the loot screen stays open");
    assert_eq!(sim.loadout(), &before);

    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.tick(&wearing(0), DT);

    assert_eq!(sim.looting(), None);
    assert_eq!(sim.rig().item(), &ItemId::new("rig_five"));
    assert_eq!(sim.loadout().inventory()[0], rig_item("test_rig"));
}

#[test]
fn a_wear_while_searching_is_ignored() {
    let config = with_gear_to_wear(loot_config(two_magazines()), vec![rig_item("rig_five")]);
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim.tick(&using(), DT);
    assert_eq!(sim.searching(), Some(0), "the search has begun");
    let before = sim.loadout().clone();

    sim.tick(&wearing(0), DT);

    assert_eq!(sim.searching(), Some(0), "the search goes on");
    assert_eq!(sim.loadout(), &before);
}

#[test]
fn a_backpack_swap_changes_resolved_capacity_on_the_next_tick() {
    let mut config = with_gear_to_wear(
        test_config(rifle_with(10), vec![]),
        vec![Item::Other(Piece::new(ItemId::new("pack_big")))],
    );
    config.carry.items.insert(
        ItemId::new("backpack_small"),
        pack_def(Some(Verb::Add(10.0))),
    );
    config
        .carry
        .items
        .insert(ItemId::new("pack_big"), pack_def(Some(Verb::Add(15.0))));
    config.loadout = config.loadout.with_backpack(ItemId::new("backpack_small"));
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    assert_eq!(sim.carry_sheet().capacity, 40.0);

    sim.tick(&wearing(0), DT);
    let on_the_wear_tick = sim.carry_sheet().capacity;
    sim.tick(&idle(), DT);

    assert_eq!(on_the_wear_tick, 45.0);
    assert_eq!(sim.carry_sheet().capacity, 45.0);
    assert_eq!(sim.stat(Stat::CarryCapacity), 45.0);
    assert_eq!(
        sim.loadout().inventory(),
        [Item::Other(Piece::new(ItemId::new("backpack_small")))]
    );
}

#[test]
fn a_rig_swap_changes_resolved_capacity_through_the_rigs_stats() {
    let mut config = with_gear_to_wear(
        test_config(rifle_with(10), vec![]),
        vec![rig_item("rig_five")],
    );
    config
        .carry
        .items
        .insert(ItemId::new("test_rig"), rig_def(0, Some(Verb::Add(2.0))));
    config
        .carry
        .items
        .insert(ItemId::new("rig_five"), rig_def(5, Some(Verb::Add(5.0))));
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    assert_eq!(sim.carry_sheet().capacity, 32.0);

    sim.tick(&wearing(0), DT);

    assert_eq!(sim.carry_sheet().capacity, 35.0);
}

use crate::test_support::{ammo_box, with_round_defs};

#[test]
fn loading_from_a_box_of_ten_takes_ten_load_steps_and_the_box_is_gone() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 10 * L - 1);
    let before_the_last = (magazine_at(&sim, 0).rounds(), boxed_in(&sim, 1));
    idle_for(&mut sim, 1);

    assert_eq!(
        before_the_last,
        (9, Some(1)),
        "nine steps in, one round left"
    );
    assert_eq!(magazine_at(&sim, 0).rounds(), 10);
    assert_eq!(sim.loadout().inventory().len(), 1, "the empty box is gone");
    idle_for(&mut sim, 3 * L);
    assert_eq!(magazine_at(&sim, 0).rounds(), 10, "the load has ended");
}

#[test]
fn one_round_loads_every_load_ticks() {
    for load_ticks in [1_u32, 5] {
        let ticks = load_ticks as usize;
        let mut config = with_round_defs(test_config(rifle_with(10), vec![]));
        config.load_ticks = load_ticks;
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, ticks - 1);
        let early = magazine_at(&sim, 0).rounds();
        idle_for(&mut sim, 1);
        let first = magazine_at(&sim, 0).rounds();
        idle_for(&mut sim, ticks);
        let second = magazine_at(&sim, 0).rounds();

        assert_eq!(
            (early, first, second),
            (0, 1, 2),
            "{load_ticks} ticks a round"
        );
    }
}

#[test]
fn at_1500_ms_four_rounds_take_six_seconds() {
    // 1500 ms a round is 90 ticks at 60 Hz, so four rounds are 360 ticks.
    let slow = |command: SearchlightCommand| SearchlightCommand {
        load_ticks: Some(90),
        ..command
    };
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );

    sim.tick(&slow(loading(Source::Inventory(0), 1)), DT);
    for _ in 0..359 {
        sim.tick(&slow(idle()), DT);
    }
    let just_before = magazine_at(&sim, 0).rounds();
    sim.tick(&slow(idle()), DT);
    let at_six_seconds = magazine_at(&sim, 0).rounds();
    for _ in 0..89 {
        sim.tick(&slow(idle()), DT);
    }
    let before_the_fifth = magazine_at(&sim, 0).rounds();
    sim.tick(&slow(idle()), DT);

    assert_eq!(just_before, 3, "three rounds in just short of six seconds");
    assert_eq!(at_six_seconds, 4, "the fourth round at six seconds");
    assert_eq!(before_the_fifth, 4);
    assert_eq!(magazine_at(&sim, 0).rounds(), 5);
}

/// The rounds in the magazine after a load started under `start_ticks` has run `after` more
/// ticks, each under `ticks_at(index)` from index 1.
fn rounds_after(
    start_ticks: Option<u32>,
    after: usize,
    ticks_at: impl Fn(usize) -> Option<u32>,
) -> u32 {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );
    sim.tick(
        &SearchlightCommand {
            load_ticks: start_ticks,
            ..loading(Source::Inventory(0), 1)
        },
        DT,
    );
    for index in 1..=after {
        let command = SearchlightCommand {
            load_ticks: ticks_at(index),
            ..idle()
        };
        sim.tick(&command, DT);
    }
    magazine_at(&sim, 0).rounds()
}

#[test]
fn a_load_time_changed_mid_load_leaves_the_round_in_flight_and_times_the_next() {
    // The load starts under 90 ticks; every tick after it carries 30.
    let slow_then_quick = |_index: usize| Some(30);

    let checkpoints =
        [89, 90, 119, 120, 150].map(|idle| rounds_after(Some(90), idle, slow_then_quick));

    assert_eq!(
        checkpoints,
        [0, 1, 1, 2, 3],
        "the first round lands on its 90-tick schedule, then 30 ticks a round"
    );
}

#[test]
fn the_longest_and_shortest_load_times_set_the_pace() {
    let at = |ticks: u32, idle: usize| rounds_after(Some(ticks), idle, |_| Some(ticks));

    assert_eq!([at(120, 239), at(120, 240)], [1, 2], "2000 ms a round");
    assert_eq!([at(15, 59), at(15, 60)], [3, 4], "250 ms a round");
}

#[test]
fn a_command_carrying_no_load_ticks_loads_at_the_configs_pace() {
    let at = |idle: usize| rounds_after(None, idle, |_| None);

    assert_eq!([at(L - 1), at(L)], [0, 1]);
}

#[test]
fn closing_the_screen_after_four_load_steps_keeps_four_loaded_and_six_boxed() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 4 * L);
    sim.tick(&asking(InventoryCommand::Close), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(magazine_at(&sim, 0).rounds(), 4);
    assert_eq!(boxed_in(&sim, 1), Some(6));
}

#[test]
fn five_ball_then_five_ap_loaded_fire_ap_first() {
    let mut sim = loading_sim(
        rifle_with(0),
        vec![mag(30, 0)],
        vec![ammo_box("test_round", 5), ammo_box("test_round_ap", 5)],
    );

    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    idle_for(&mut sim, 5 * L);
    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    idle_for(&mut sim, 5 * L);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 12);

    assert_eq!(
        sim.loadout().inventory(),
        [Item::Magazine(mag(30, 0))],
        "both boxes were emptied, and the reload stowed the rifle's spent magazine"
    );
    let mut chambered = Vec::new();
    let mut fired = 0;
    for _ in 0..10 {
        chambered.push(sim.rifle().chamber().cloned());
        let ticks = run(&mut sim, &[pull(), idle(), idle()]);
        fired += fired_on(&ticks).len();
    }
    let ball = Some(ItemId::new("test_round"));
    let ap = Some(ItemId::new("test_round_ap"));
    assert_eq!(fired, 10);
    assert_eq!(
        chambered[..5],
        [ap.clone(), ap.clone(), ap.clone(), ap.clone(), ap]
    );
    assert_eq!(
        chambered[5..],
        [ball.clone(), ball.clone(), ball.clone(), ball.clone(), ball]
    );
    assert_eq!(sim.rifle().chamber(), None);
}

#[test]
fn a_ball_and_an_ap_hit_report_each_profiles_damage() {
    for (round, damage) in [("test_round", 30), ("test_round_ap", 55)] {
        let mut config = with_round_defs(test_config(rifle_with(0), vec![mag(30, 0)]));
        config.loadout = config.loadout.with_inventory(vec![ammo_box(round, 3)]);
        let mut sim = dummy_ahead(10.0, BodyPart::Torso, config);
        sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
        idle_for(&mut sim, 3 * L);
        sim.tick(&reload(), DT);
        idle_for(&mut sim, 12);
        sim.drain_feedback();

        let ticks = fire_and_wait(&mut sim, pull_without_gravity(), 60);

        let damages: Vec<u32> = ticks
            .iter()
            .flatten()
            .filter_map(|feedback| match feedback {
                Feedback::Hit { report, .. } => Some(report.damage),
                _ => None,
            })
            .collect();
        assert_eq!(damages, [damage], "a hit by {round}");
    }
}

#[test]
fn a_move_while_loading_moves_and_the_load_keeps_running() {
    // Each command leaves the magazine and box in place, so the load carries on.
    let cases = [
        (
            "a move",
            bandage(),
            asking(InventoryCommand::Move {
                from: Source::Inventory(2),
                to: Place::Inventory,
            }),
            bandage(),
        ),
        (
            "a wear",
            rig_item("rig_five"),
            wearing(2),
            rig_item("test_rig"),
        ),
    ];
    for (label, last, command, last_after) in cases {
        let config = with_round_defs(with_gear_to_wear(
            test_config(rifle_with(10), vec![]),
            vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10), last],
        ));
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);
        sim.tick(&command, DT);
        idle_for(&mut sim, 3 * L);

        assert_eq!(
            sim.loadout().inventory(),
            [
                Item::Magazine(mag(30, 4)),
                ammo_box("test_round", 6),
                last_after
            ],
            "{label} applies, and a round goes in every {L} ticks: four in 4 * {L} + 2 ticks"
        );
        assert_eq!(sim.loading(), Some(Source::Inventory(0)), "{label}");
    }
}

#[test]
fn a_second_load_while_loading_ends_the_first() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![
            Item::Magazine(mag(30, 0)),
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round", 20),
        ],
    );

    sim.tick(&loading(Source::Inventory(0), 2), DT);
    idle_for(&mut sim, L);
    sim.tick(&loading(Source::Inventory(1), 2), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(magazine_at(&sim, 0).rounds(), 1, "the first stopped");
    assert_eq!(magazine_at(&sim, 1).rounds(), 3, "the second loads on");
    assert_eq!(boxed_in(&sim, 2), Some(16));
}

#[test]
fn a_load_while_looting_is_refused() {
    let mut config = with_round_defs(loot_config(two_magazines()));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = looting_sim(config);
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);
    let while_looting = sim.loadout().clone();
    sim.tick(&asking(InventoryCommand::Close), DT);
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);

    assert_eq!(while_looting, before, "nothing loads on the loot screen");
    assert_eq!(sim.looting(), None);
    assert_eq!(magazine_at(&sim, 0).rounds(), 2, "the gear screen loads");
    assert_eq!(boxed_in(&sim, 1), Some(8));
}

#[test]
fn a_load_while_searching_is_refused() {
    let mut config = with_round_defs(loot_config(two_magazines()));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    let mut sim = sim_with_a_body(config, &[]);
    look_down_at_the_body(&mut sim);
    sim.tick(&using(), DT);
    assert_eq!(sim.searching(), Some(0), "the search has begun");
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);

    assert_eq!(sim.searching(), Some(0), "the search goes on");
    assert_eq!(sim.loadout(), &before);
}

#[test]
fn a_refused_load_changes_nothing_and_starts_no_load() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![
            Item::Magazine(mag(30, 0)),
            ammo_box("test_round_other", 5),
            ammo_box("test_round", 10),
        ],
    );
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, 2 * L);
    let after_the_refusal = sim.loadout().clone();
    sim.tick(&loading(Source::Inventory(0), 2), DT);
    idle_for(&mut sim, 2 * L);

    assert_eq!(after_the_refusal, before, "another caliber loads nothing");
    assert_eq!(
        magazine_at(&sim, 0).rounds(),
        2,
        "a load of the right caliber goes on"
    );
    assert_eq!(boxed_in(&sim, 1), Some(5));
    assert_eq!(boxed_in(&sim, 2), Some(8));
}

#[test]
fn a_load_from_a_box_of_another_caliber_loads_nothing_and_ends() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round_other", 5)],
    );
    let before = sim.loadout().clone();

    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);
    let ended = sim.loading();
    idle_for(&mut sim, 2 * L);

    assert_eq!(ended, None, "the first step refused and ended the load");
    assert_eq!(sim.loading(), None);
    assert_eq!(sim.loadout(), &before);
}

#[test]
fn a_reload_that_swaps_the_loading_slot_magazine_ends_the_load() {
    let mut sim = loading_sim(
        rifle_with(5),
        vec![mag(30, 0)],
        vec![ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 6 * L);

    let loaded = sim.rifle().magazine().unwrap().rounds();
    assert_eq!(
        sim.rig().slots(),
        [None],
        "the magazine being loaded went into the rifle, leaving its slot free"
    );
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 4))),
        "the rifle's old magazine went to the inventory and was not loaded into"
    );
    assert_eq!(sim.loading(), None, "the reload ended the load");
    assert_eq!(
        boxed_in(&sim, 0),
        Some(10 - loaded),
        "every round that left the box is in the magazine the reload put in the rifle"
    );
    assert!(loaded >= 1, "some rounds went in before the swap");
}

#[test]
fn a_reload_from_slot_one_ends_a_load_on_slot_one() {
    use crate::test_support::foreign_mag;

    // Slot 0 holds a magazine the rifle cannot take, so the reload takes slot 1.
    let mut sim = loading_sim(
        rifle_with(5),
        vec![foreign_mag(30, 0), mag(30, 0)],
        vec![ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::MagazineSlot(1), 0), DT);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 6 * L);

    let loaded = sim.rifle().magazine().unwrap().rounds();
    assert_eq!(sim.loading(), None);
    assert_eq!(
        sim.rig().slots(),
        [Some(foreign_mag(30, 0)), None],
        "the magazine from slot 1 went into the rifle, leaving the slot free"
    );
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 4))),
        "the old rifle magazine went to the inventory and was not loaded into"
    );
    assert_eq!(boxed_in(&sim, 0), Some(10 - loaded));
}

#[test]
fn a_reload_from_slot_one_leaves_a_load_on_slot_zero_going() {
    use crate::test_support::foreign_mag;

    let mut sim = loading_sim(
        rifle_with(5),
        vec![foreign_mag(30, 0), mag(30, 0)],
        vec![ammo_box("test_round", 10)],
    );

    sim.tick(&loading(Source::MagazineSlot(0), 0), DT);
    sim.tick(&reload(), DT);
    idle_for(&mut sim, 6 * L);

    assert_eq!(sim.loading(), Some(Source::MagazineSlot(0)));
    assert_eq!(
        sim.rig().slots(),
        [Some(foreign_mag(30, 6)), None],
        "slot 0 kept loading through the reload from slot 1"
    );
    assert_eq!(
        sim.loadout().inventory().last(),
        Some(&Item::Magazine(mag(30, 4)))
    );
    assert_eq!(boxed_in(&sim, 0), Some(4));
}

#[test]
fn death_ends_a_load_and_a_restart_does_not_resume_it() {
    let mut sim = loading_sim(
        rifle_with(10),
        vec![],
        vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)],
    );
    let start = sim.loadout().clone();
    sim.tick(&loading(Source::Inventory(0), 1), DT);
    idle_for(&mut sim, L);
    assert_eq!(magazine_at(&sim, 0).rounds(), 1, "the load was under way");

    sim.kill_player();
    sim.tick(&idle(), DT);
    sim.tick(&restart_now(), DT);
    idle_for(&mut sim, 3 * L);

    assert_eq!(sim.loadout(), &start, "the restart kit is not loaded into");
}

/// The player at the origin behind a 1.4 m crate across z from 2 to 3 m, and an enemy 8 m
/// ahead of the player facing the crate, not yet spawned.
fn crate_scene() -> SearchlightSim {
    let crate_box = (Vec3::new(-1.5, 0.0, 2.0), Vec3::new(1.5, 1.4, 3.0));
    scene_aiming_at(&[crate_box], BodyPart::Torso)
}

/// [`crate_scene`] with `boxes` for cover and the enemy aiming at `aim_at`.
fn scene_aiming_at(boxes: &[(Vec3, Vec3)], aim_at: BodyPart) -> SearchlightSim {
    let enemy = Vec3::new(0.0, 0.0, 8.0);
    let toward_crate = enemy + Vec3::new(0.0, 0.0, -0.3);
    let arena = arena_with(boxes, Vec3::ZERO, &[enemy], &[toward_crate]);
    let mut config = crouching_config();
    config.enemy.patrol_speed = 0.0;
    config.enemy_aim_at = aim_at;
    SearchlightSim::with_start(arena, config, Start::Empty)
}

/// Crouches `sim`'s player, lets it settle and spawns the enemy.
fn crouch_then_spawn_the_enemy(sim: &mut SearchlightSim) {
    hold(sim, &idle(), SETTLE_TICKS);
    sim.tick(&crouch_press(), DT);
    hold(sim, &idle(), SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Crouch,
        "pressing crouch never crouched the player"
    );
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
}

#[test]
fn a_crouched_player_behind_a_1_4_m_crate_is_unseen() {
    let mut behind = crate_scene();
    let mut in_the_open = scene_aiming_at(&[], BodyPart::Torso);
    crouch_then_spawn_the_enemy(&mut behind);
    crouch_then_spawn_the_enemy(&mut in_the_open);

    let hidden = run_leaning(&mut behind, None, 90);
    let exposed = run_leaning(&mut in_the_open, None, 90);

    assert_eq!(enemy_fired_count(&hidden), 0, "{hidden:?}");
    assert!(parts_hit(&hidden).is_empty(), "{hidden:?}");
    assert!(
        enemy_fired_count(&exposed) >= 1,
        "with no crate the enemy never saw the crouched player: {exposed:?}"
    );
}

#[test]
fn an_enemy_aims_at_a_crouched_players_posed_part_in_the_open() {
    for aim_at in [BodyPart::Head, BodyPart::Torso] {
        let mut sim = scene_aiming_at(&[], aim_at);
        crouch_then_spawn_the_enemy(&mut sim);

        let feedback = run_leaning(&mut sim, None, 90);

        let parts = parts_hit(&feedback);
        assert!(!parts.is_empty(), "{aim_at:?}: no shot hit: {feedback:?}");
        assert!(
            parts.iter().all(|&part| part == aim_at),
            "{aim_at:?}: the shots struck {parts:?}"
        );
    }
}

/// Lays `sim`'s player down, lets it settle and spawns the enemy.
fn lie_down_then_spawn_the_enemy(sim: &mut SearchlightSim) {
    lie_down(sim);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
}

/// Lays `sim`'s player down and lets it settle.
fn lie_down(sim: &mut SearchlightSim) {
    hold(sim, &idle(), SETTLE_TICKS);
    sim.tick(&prone_press(), DT);
    hold(sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
    assert_eq!(
        sim.player().stance,
        moho_physics::Stance::Prone,
        "pressing prone never laid the player down"
    );
}

#[test]
fn a_prone_player_behind_a_1_4_m_crate_is_unseen() {
    let crate_box = (Vec3::new(-1.5, 0.0, 2.0), Vec3::new(1.5, 1.4, 3.0));
    let mut behind = prone_scene_aiming_at(&[crate_box], BodyPart::Torso);
    let mut in_the_open = prone_scene_aiming_at(&[], BodyPart::Torso);
    lie_down_then_spawn_the_enemy(&mut behind);
    lie_down_then_spawn_the_enemy(&mut in_the_open);

    let hidden = run_leaning(&mut behind, None, 90);
    let exposed = run_leaning(&mut in_the_open, None, 90);

    assert_eq!(enemy_fired_count(&hidden), 0, "{hidden:?}");
    assert!(parts_hit(&hidden).is_empty(), "{hidden:?}");
    assert!(
        enemy_fired_count(&exposed) >= 1,
        "with no crate the enemy never saw the prone player: {exposed:?}"
    );
}

#[test]
fn an_enemy_hits_a_prone_player_in_the_open() {
    let mut facing = prone_scene_aiming_at(&[], BodyPart::Torso);
    lie_down_then_spawn_the_enemy(&mut facing);

    let feedback = run_leaning(&mut facing, None, 90);

    assert!(
        !parts_hit(&feedback).is_empty(),
        "no shot hit the prone player facing the enemy: {feedback:?}"
    );
    // Side-on, no part shields another from the enemy.
    for aim_at in [BodyPart::Head, BodyPart::Torso] {
        let mut sim = prone_scene_aiming_at(&[], aim_at);
        // The prone turn takes many ticks, so the enemy appears once the player faces side-on.
        lie_down(&mut sim);
        let mut sim = turned(sim, FRAC_PI_2);
        sim.spawn_enemy(0, Grade::Experienced)
            .expect("the marker is free");

        let feedback = run_leaning(&mut sim, None, 90);

        let parts = parts_hit(&feedback);
        assert!(!parts.is_empty(), "{aim_at:?}: no shot hit: {feedback:?}");
        assert!(
            parts.iter().all(|&part| part == aim_at),
            "{aim_at:?}: the shots struck {parts:?}"
        );
    }
}

#[test]
fn a_standing_player_behind_a_1_4_m_crate_is_seen() {
    let mut sim = crate_scene();
    hold(&mut sim, &idle(), SETTLE_TICKS);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");

    let feedback = run_leaning(&mut sim, None, 90);

    assert!(
        enemy_fired_count(&feedback) >= 1,
        "the enemy never saw the standing player: {feedback:?}"
    );
}

use crate::test_support::{TEST_BOX_SIZE, empty_mag, with_giveable_defs};
use std::num::NonZeroU32;

fn giving_sim(inventory: Vec<Item>) -> SearchlightSim {
    let mut config = with_giveable_defs(test_config(rifle_with(10), vec![]));
    config.loadout = config.loadout.with_inventory(inventory);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

fn count_of(count: u32) -> NonZeroU32 {
    NonZeroU32::new(count).expect("a test count is positive")
}

#[test]
fn a_given_magazine_holds_no_rounds() {
    let mut sim = giving_sim(vec![]);

    sim.give(&ItemId::new("test_mag"), count_of(1));

    let inventory = sim.loadout().inventory();
    assert_eq!(inventory.len(), 1);
    let Item::Magazine(magazine) = &inventory[0] else {
        panic!("a magazine spawner gives a magazine: {inventory:?}");
    };
    assert_eq!(magazine.rounds(), 0);
    assert_eq!(magazine.capacity(), 30);
    assert_eq!(magazine.item(), &ItemId::new("test_mag"));
    assert_eq!(inventory, [Item::Magazine(empty_mag())]);
}

#[test]
fn a_given_round_box_holds_box_size_rounds() {
    let mut sim = giving_sim(vec![]);

    sim.give(&ItemId::new("test_round_ap"), count_of(1));

    let inventory = sim.loadout().inventory();
    let [Item::AmmoBox(full)] = inventory else {
        panic!("a round spawner gives one box: {inventory:?}");
    };
    assert_eq!(full.count(), 15);
    assert_eq!(full.round(), &ItemId::new("test_round_ap"));
    assert_eq!(inventory, [crate::test_support::full_ap_box()]);
}

#[test]
fn a_given_count_counts_items_not_rounds() {
    let mut sim = giving_sim(vec![]);

    sim.give(&ItemId::new("test_mag"), count_of(3));
    sim.give(&ItemId::new("test_round"), count_of(2));
    sim.give(&ItemId::new("bandage"), count_of(2));

    assert_eq!(
        sim.loadout().inventory(),
        [
            Item::Magazine(empty_mag()),
            Item::Magazine(empty_mag()),
            Item::Magazine(empty_mag()),
            ammo_box("test_round", TEST_BOX_SIZE),
            ammo_box("test_round", TEST_BOX_SIZE),
            Item::Other(Piece::new(ItemId::new("bandage"))),
            Item::Other(Piece::new(ItemId::new("bandage"))),
        ]
    );
}

#[test]
fn a_given_item_goes_after_what_is_carried_and_leaves_the_rest_as_it_was() {
    let carried = vec![
        Item::Other(Piece::new(ItemId::new("ballast"))),
        ammo_box("test_round", 7),
    ];
    let mut sim = giving_sim(carried.clone());
    let rifle = sim.loadout().rifle().clone();

    sim.give(&ItemId::new("test_round"), count_of(1));

    let mut expected = carried;
    expected.push(ammo_box("test_round", TEST_BOX_SIZE));
    assert_eq!(sim.loadout().inventory(), expected);
    assert_eq!(sim.loadout().rifle(), &rifle);
}

#[test]
fn giving_reports_the_item_and_count_once() {
    let mut sim = giving_sim(vec![]);
    sim.drain_feedback();

    sim.give(&ItemId::new("test_round"), count_of(2));

    assert_eq!(
        sim.drain_feedback(),
        [Feedback::Given {
            item: ItemId::new("test_round"),
            count: count_of(2),
        }]
    );
}

fn rifle_slots(sim: &SearchlightSim) -> usize {
    let rig = sim.rig();
    (0..rig.slots().len())
        .filter(|&slot| rig.slot_kind(slot) == Some(&SlotKind::new("rifle")))
        .count()
}

#[test]
fn wearing_a_taken_assault_rig_gives_five_rifle_slots() {
    let mut sim = taking_sim(&["rig_assault"]);
    let before = rifle_slots(&sim);
    take(&mut sim, &["rig_assault"]);

    sim.tick(&wearing(0), DT);

    assert_eq!(before, 3, "the chest rig the start kit wears");
    assert_eq!(sim.rig().item(), &ItemId::new("rig_assault"));
    assert_eq!(rifle_slots(&sim), 5);
    assert_eq!(
        sim.loadout().inventory().first(),
        Some(&Item::Rig(Piece::new(ItemId::new("rig_chest")))),
        "the chest rig took the assault rig's place in the inventory"
    );
}

#[test]
fn wearing_a_taken_backpack_raises_carry_capacity() {
    let mut sim = taking_sim(&["backpack_large"]);
    let before = sim.carry_sheet().capacity;
    take(&mut sim, &["backpack_large"]);

    sim.tick(&wearing(0), DT);

    assert_eq!(
        sim.loadout().backpack(),
        Some(&ItemId::new("backpack_large"))
    );
    assert_eq!(
        sim.loadout().inventory(),
        [Item::Other(Piece::new(ItemId::new("backpack_small")))],
        "the small backpack took the large one's place"
    );
    let after = sim.carry_sheet().capacity;
    assert!(after > before, "capacity {before} kg then {after} kg");
}

#[test]
fn using_the_ap_post_twice_adds_two_full_boxes() {
    let mut sim = taking_sim(&["round_rifle_ap"]);
    let ap = ItemId::new("round_rifle_ap");

    take(&mut sim, &["round_rifle_ap"]);
    take(&mut sim, &["round_rifle_ap"]);

    let boxes: Vec<(&ItemId, u32)> = sim
        .loadout()
        .inventory()
        .iter()
        .map(|item| match item {
            Item::AmmoBox(held) => (held.round(), held.count()),
            other => panic!("a take of rounds gives a box: {other:?}"),
        })
        .collect();
    assert_eq!(boxes, [(&ap, 20), (&ap, 20)]);
}
