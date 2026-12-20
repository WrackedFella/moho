use std::f32::consts::FRAC_PI_2;

use super::*;
use crate::test_support::{DT, arena_with, enemy_body_model, mag, rifle_from, test_config};

/// The player's spot far from the walker, which is too far off its route to notice.
const FAR_PLAYER: Vec3 = Vec3::new(0.0, 0.0, -20.0);
/// An enemy whose only waypoint is ten metres to +X, so it walks that way, facing +X.
const WALKER: Vec3 = Vec3::new(3.0, 0.0, 4.0);
const WALKER_GOAL: Vec3 = Vec3::new(13.0, 0.0, 4.0);

fn config() -> SimConfig {
    test_config(rifle_from(mag(30, 30)), vec![])
}

/// A config whose enemies are too short-sighted to ever notice the player.
fn unaware() -> SimConfig {
    let mut config = config();
    config.enemy.sight_range = 0.5;
    config
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn god_mode() -> SearchlightCommand {
    SearchlightCommand {
        god_mode: true,
        ..SearchlightCommand::default()
    }
}

fn restart() -> SearchlightCommand {
    SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    }
}

fn walker_arena() -> Arc<Arena> {
    arena_with(&[], FAR_PLAYER, &[WALKER], &[WALKER_GOAL])
}

fn with_body(arena: Arc<Arena>, config: SimConfig) -> (SearchlightSim, Arc<moho_level::Model>) {
    let model = enemy_body_model();
    let sim = SearchlightSim::start(arena, config).with_enemy_body(
        Arc::clone(&model),
        crate::test_support::measured_gaits(&model),
    );
    (sim, model)
}

fn tick_n(sim: &mut SearchlightSim, command: &SearchlightCommand, ticks: usize) {
    for _ in 0..ticks {
        sim.tick(command, DT);
    }
}

fn animator_of(sim: &SearchlightSim, index: usize) -> &Animator {
    sim.enemy_animator(index)
        .unwrap_or_else(|| panic!("enemy {index} has an animator"))
}

fn clip_of(model: &moho_level::Model, animator: &Animator) -> String {
    model.clips()[animator.base().clip()]
        .name()
        .expect("the clip is named")
        .to_owned()
}

fn idle_duration(model: &moho_level::Model) -> f32 {
    let clip = model.clip("rifle_idle").expect("the body has rifle_idle");
    model.clips()[clip].duration()
}

/// Where enemy number `number` starts its idle: its number times 0.618 clips in, wrapped.
fn phase(number: u16, duration: f32) -> f32 {
    (f32::from(number) * 0.618 * duration).rem_euclid(duration)
}

fn flat_speed(sim: &SearchlightSim, index: usize) -> f32 {
    let velocity = sim.enemy_state(index).expect("the enemy lives").velocity;
    Vec2::new(velocity.x, velocity.z).length()
}

#[test]
fn a_patrolling_enemy_plays_rifle_walk_and_a_still_one_rifle_idle() {
    let (mut walker, model) = with_body(walker_arena(), unaware());
    let duel = arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    );
    let (mut standing, _) = with_body(duel, config());
    assert_eq!(clip_of(&model, animator_of(&walker, 0)), "rifle_idle");
    assert_eq!(clip_of(&model, animator_of(&standing, 0)), "rifle_idle");

    let mut switched = false;
    for _ in 0..60 {
        walker.tick(&idle(), DT);
        if clip_of(&model, animator_of(&walker, 0)) == "rifle_walk" {
            switched = true;
            break;
        }
    }
    assert!(
        switched,
        "the patrolling enemy never switched to rifle_walk"
    );
    tick_n(&mut walker, &idle(), 30);
    tick_n(&mut standing, &god_mode(), 30);

    let walking = animator_of(&walker, 0);
    assert_eq!(clip_of(&model, walking), "rifle_walk");
    assert_eq!(walking.base().playback(), Playback::Loop);
    assert!(
        walking.base().time() > 0.3,
        "the walk plays on and is not restarted every tick: {}",
        walking.base().time()
    );
    assert!(flat_speed(&standing, 0) < 0.1, "the engaged enemy stands");
    let still = animator_of(&standing, 0);
    assert_eq!(clip_of(&model, still), "rifle_idle");
    assert_eq!(still.base().playback(), Playback::Loop);
}

/// A low wall that stops a ray to the hide height but not a level shot, and the point behind it
/// as the player at the origin sees it: cover four metres from the enemy at ten metres.
const COVER_WALL: (Vec3, Vec3) = (Vec3::new(0.5, 0.0, 9.0), Vec3::new(9.0, 1.2, 9.2));
const COVER_POINT: Vec3 = Vec3::new(4.0, 0.0, 10.0);

#[test]
fn an_enemy_running_to_cover_plays_the_band_clip_at_its_stride_rate() {
    let mut arena = (*arena_with(
        &[COVER_WALL],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    ))
    .clone();
    arena.covers = vec![COVER_POINT];
    let mut config = config();
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.enemy.damage = 1;
    config.body.max_health = 1_000_000;
    let (mut sim, model) = with_body(Arc::new(arena), config);
    let pull = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    let mut running = Vec::new();

    sim.tick(&pull, DT);
    for _ in 0..240 {
        sim.tick(&idle(), DT);
        let speed = flat_speed(&sim, 0);
        if speed > 3.9 {
            let animator = animator_of(&sim, 0);
            running.push((speed, clip_of(&model, animator), animator.base().speed()));
        }
    }

    assert!(
        running.len() >= 5,
        "the enemy hit by the player never ran at its top speed: {running:?}"
    );
    let stride = crate::body::stride_speed(&model, "rifle_jog_slow")
        .expect("the placeholder body strides rifle_jog_slow");
    for (speed, clip, rate) in running {
        assert_eq!(clip, "rifle_jog_slow", "at {speed} m/s");
        assert!(
            (rate - speed / stride).abs() < 0.02,
            "at {speed} m/s the enemy plays at {rate}, its stride calls for {}",
            speed / stride
        );
    }
}

/// A player on a 4 m ledge, ten metres in front of an enemy that walks towards it.
fn ledge_arena() -> Arc<Arena> {
    arena_with(
        &[(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 4.0, 1.0))],
        Vec3::new(0.0, 4.0, 0.0),
        &[Vec3::new(0.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, -6.0)],
    )
}

#[test]
fn an_enemy_that_sees_the_player_on_a_ledge_pitches_its_aim_chain_up() {
    let (mut sim, _) = with_body(ledge_arena(), config());
    let mut fired = false;

    for _ in 0..40 {
        sim.tick(&god_mode(), DT);
        fired |= sim
            .drain_feedback()
            .iter()
            .any(|feedback| matches!(feedback, Feedback::EnemyFired { .. }));
    }

    assert!(fired, "the enemy must see the player on the ledge");
    let state = sim.enemy_state(0).expect("the enemy lives");
    let aim = sim.player_aim_point();
    let eye = state.eye_position();
    let wanted = atan2(aim.y - eye.y, flat_distance(eye, aim));
    assert!(wanted > 0.2, "the ledge is above the enemy: {wanted}");
    assert!(
        (state.pitch - wanted).abs() < 0.01,
        "the enemy aims at the player: pitch {} for {wanted}",
        state.pitch
    );
    let chain = animator_of(&sim, 0).aim_pitch();
    let expected = body_pitch(state.pitch, sim.held_body_tuning());
    assert!(chain > 0.2, "the aim chain tilts up: {chain}");
    assert!(
        (chain - expected).abs() < 1e-5,
        "the chain follows the state's pitch: {chain} for {expected}"
    );
}

#[test]
fn a_killed_enemy_leaves_a_body_playing_death_once_at_its_yaw() {
    // Spawns facing +X beside its first waypoint, then turns towards +Z for the second.
    let arena = arena_with(
        &[],
        FAR_PLAYER,
        &[Vec3::new(11.0, 0.0, 4.0)],
        &[WALKER_GOAL, Vec3::new(13.0, 0.0, 14.0)],
    );
    let (mut sim, model) = with_body(arena, unaware());
    let spawn_yaw = sim.enemy_state(0).expect("the enemy lives").yaw;
    let mut yaw = spawn_yaw;
    for _ in 0..600 {
        sim.tick(&idle(), DT);
        yaw = sim.enemy_state(0).expect("the enemy lives").yaw;
        if (0.3..1.0).contains(&yaw) {
            break;
        }
    }
    assert!((0.3..1.0).contains(&yaw), "the enemy never turned: {yaw}");
    assert!((spawn_yaw - FRAC_PI_2).abs() < 0.01, "{spawn_yaw}");

    sim.kill_enemy(0);
    sim.tick(&idle(), DT);

    let body = &sim.bodies()[&0];
    let one_turn = unaware().enemy.turn_rate * DT;
    assert!(
        (body.yaw - yaw).abs() <= one_turn + 1e-3,
        "the body lies at {}, the enemy faced {yaw}",
        body.yaw
    );
    assert!(
        (body.yaw - spawn_yaw).abs() > 0.5,
        "the body lies at its spawn yaw {}",
        body.yaw
    );
    let dying = body.animator.as_ref().expect("a body plays its death");
    assert_eq!(clip_of(&model, dying), "death");
    assert_eq!(dying.base().playback(), Playback::Once);
    assert!(
        dying.base().time() < 2.0 * DT,
        "the death starts when the enemy dies: {}",
        dying.base().time()
    );
    assert!(
        sim.enemy_animator(0).is_none(),
        "a dead enemy plays nothing"
    );
    let start = dying.pose(&model);
    let duration = model.clips()[dying.base().clip()].duration();
    assert!(duration > 0.2, "{duration}");

    let mut ended = false;
    for _ in 0..600 {
        sim.tick(&idle(), DT);
        let animator = sim.bodies()[&0].animator.as_ref().expect("still a body");
        if animator.base().is_finished(&model) {
            ended = true;
            break;
        }
    }
    assert!(ended, "the death never ended");
    let last = sim.bodies()[&0]
        .animator
        .as_ref()
        .expect("a body")
        .pose(&model);
    tick_n(&mut sim, &idle(), 30);

    let held = sim.bodies()[&0].animator.as_ref().expect("a body");
    assert_eq!(held.base().playback(), Playback::Once);
    assert_eq!(held.base().time(), duration, "it holds the clip's end");
    assert_eq!(held.pose(&model), last, "it holds its last pose");
    assert_ne!(last, start, "the death moved the body");
}

/// Everything the sim keeps of the enemies' and the bodies' playback, in enemy order.
fn playback(
    sim: &SearchlightSim,
    enemies: usize,
) -> (Vec<Option<Animator>>, Vec<Option<Animator>>) {
    let living = (0..enemies)
        .map(|index| sim.enemy_animator(index).cloned())
        .collect();
    let dead = (0..enemies)
        .map(|index| {
            u16::try_from(index)
                .ok()
                .and_then(|number| sim.bodies().get(&number))
                .and_then(|body| body.animator.clone())
        })
        .collect();
    (living, dead)
}

#[test]
fn two_runs_of_the_same_commands_give_equal_enemy_and_body_animators_every_tick() {
    let arena = || {
        arena_with(
            &[],
            FAR_PLAYER,
            &[WALKER, Vec3::new(-3.0, 0.0, 4.0), Vec3::new(-9.0, 0.0, 4.0)],
            &[WALKER_GOAL],
        )
    };
    let (mut first, _) = with_body(arena(), unaware());
    let (mut second, _) = with_body(arena(), unaware());
    let mut seen = Vec::new();

    for tick in 0..150 {
        if tick == 60 {
            first.kill_enemy(0);
            second.kill_enemy(0);
        }
        first.tick(&idle(), DT);
        second.tick(&idle(), DT);

        let a = playback(&first, 3);
        let b = playback(&second, 3);
        assert_eq!(a, b, "tick {tick}");
        assert!(a.0[1].is_some() && a.0[2].is_some(), "tick {tick}");
        seen.push(a);
    }

    let last = seen.last().expect("the run ticked");
    assert!(last.0[0].is_none(), "enemy 0 died");
    assert!(last.1[0].is_some(), "and left a body playing");
    assert!(
        seen.windows(2).any(|pair| pair[0].0[1] != pair[1].0[1]),
        "the living enemies' playback never advanced"
    );
    assert!(
        seen.windows(2).any(|pair| pair[0].1[0] != pair[1].1[0]),
        "the body's playback never advanced"
    );
}

fn row_arena() -> Arc<Arena> {
    arena_with(
        &[],
        FAR_PLAYER,
        &[
            Vec3::new(-9.0, 0.0, 4.0),
            Vec3::new(-3.0, 0.0, 4.0),
            Vec3::new(3.0, 0.0, 4.0),
            Vec3::new(9.0, 0.0, 4.0),
        ],
        &[WALKER_GOAL],
    )
}

#[test]
fn enemies_start_their_idle_at_different_phases_that_repeat_run_to_run() {
    let (sim, model) = with_body(row_arena(), unaware());
    let duration = idle_duration(&model);

    for (index, fraction) in [0.0, 0.618, 0.236, 0.854].into_iter().enumerate() {
        let animator = animator_of(&sim, index);

        assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
        assert_eq!(animator.base().playback(), Playback::Loop, "enemy {index}");
        let time = animator.base().time();
        assert!(
            (time - fraction * duration).abs() < 1e-3,
            "enemy {index} starts at {time}, not {}",
            fraction * duration
        );
    }
}

#[test]
fn enemies_spawned_after_the_body_was_set_start_idle_at_their_phase() {
    let model = enemy_body_model();
    let arena = row_arena();
    let mut sim = SearchlightSim::with_start(arena, unaware(), Start::Empty).with_enemy_body(
        Arc::clone(&model),
        crate::test_support::measured_gaits(&model),
    );
    let duration = idle_duration(&model);

    sim.spawn_enemy(1, Grade::default())
        .expect("marker 1 is free");
    sim.spawn_enemy(3, Grade::default())
        .expect("marker 3 is free");

    for (index, number) in [(0, 0), (1, 1)] {
        let animator = animator_of(&sim, index);
        assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
        assert!(
            (animator.base().time() - phase(number, duration)).abs() < 1e-3,
            "enemy {index}: {}",
            animator.base().time()
        );
    }
}

#[test]
fn a_restart_gives_respawned_enemies_fresh_idle_animators_and_clears_bodies() {
    let arena = arena_with(
        &[],
        FAR_PLAYER,
        &[WALKER, Vec3::new(-3.0, 0.0, 4.0)],
        &[WALKER_GOAL],
    );
    let (mut sim, model) = with_body(arena, unaware());
    let duration = idle_duration(&model);
    tick_n(&mut sim, &idle(), 40);
    assert_eq!(clip_of(&model, animator_of(&sim, 1)), "rifle_walk");
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    assert!(sim.bodies()[&0].animator.is_some(), "the death plays");
    sim.kill_player();
    sim.tick(&idle(), DT);

    sim.tick(&restart(), DT);

    assert!(sim.bodies().is_empty());
    assert_eq!(sim.enemy_count(), 2);
    for (index, number) in [(0, 0), (1, 1)] {
        let animator = animator_of(&sim, index);
        assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
        assert_eq!(animator.base().playback(), Playback::Loop, "enemy {index}");
        assert!(
            (animator.base().time() - phase(number, duration)).abs() < 1e-3,
            "enemy {index} restarts at its phase: {}",
            animator.base().time()
        );
        assert_eq!(animator.aim_pitch(), 0.0, "enemy {index}");
    }
}

#[test]
fn an_enemy_aiming_beyond_the_pitch_limit_holds_the_limit_without_oscillating() {
    // The player falls from 80 m, which an enemy half a metre off its line aims almost
    // straight up at.
    let arena = arena_with(
        &[],
        Vec3::new(0.0, 80.0, 0.0),
        &[Vec3::new(0.5, 0.0, 0.0)],
        &[Vec3::new(-10.0, 0.0, 0.0)],
    );
    let mut config = config();
    config.enemy.sight_range = 200.0;
    let (mut sim, _) = with_body(arena, config);
    let limit = moho_physics::PITCH_LIMIT;
    let mut pitches = Vec::new();

    for _ in 0..100 {
        sim.tick(&god_mode(), DT);
        let state = sim.enemy_state(0).expect("the enemy lives");
        let chain = animator_of(&sim, 0).aim_pitch();
        let expected = body_pitch(state.pitch, sim.held_body_tuning());
        assert!((chain - expected).abs() < 1e-5, "{chain} for {expected}");
        pitches.push(state.pitch);
    }

    let aim = sim.player_aim_point();
    let eye = sim.enemy_state(0).expect("the enemy lives").eye_position();
    assert!(
        atan2(aim.y - eye.y, flat_distance(eye, aim)) > limit,
        "the player is steeper than the limit"
    );
    assert!(
        pitches.iter().all(|pitch| pitch.abs() <= limit + 1e-6),
        "{pitches:?}"
    );
    for pitch in &pitches[30..] {
        assert!((pitch - limit).abs() < 1e-5, "{pitch} is not the limit");
    }
}

#[test]
fn a_second_body_starts_its_own_death_and_the_first_runs_to_its_end_and_holds() {
    let arena = arena_with(
        &[],
        FAR_PLAYER,
        &[WALKER, Vec3::new(-3.0, 0.0, 4.0)],
        &[WALKER_GOAL],
    );
    let (mut sim, model) = with_body(arena, unaware());
    tick_n(&mut sim, &idle(), 10);
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    let first_time =
        |sim: &SearchlightSim| sim.bodies()[&0].animator.as_ref().unwrap().base().time();
    assert_eq!(first_time(&sim), 0.0);

    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let second = sim.bodies()[&1].animator.as_ref().expect("a second body");
    assert_eq!(clip_of(&model, second), "death");
    assert_eq!(second.base().time(), 0.0, "the second death starts at 0");
    assert!((first_time(&sim) - DT).abs() < 1e-6, "{}", first_time(&sim));
    let duration = model.clips()[second.base().clip()].duration();
    tick_n(&mut sim, &idle(), 600);
    let end = sim.bodies()[&0]
        .animator
        .as_ref()
        .expect("body 0")
        .pose(&model);
    tick_n(&mut sim, &idle(), 20);
    for number in [0, 1] {
        let animator = sim.bodies()[&number].animator.as_ref().expect("a body");
        assert_eq!(
            animator.base().time(),
            duration,
            "body {number} holds the end"
        );
    }
    let held = sim.bodies()[&0]
        .animator
        .as_ref()
        .expect("body 0")
        .pose(&model);
    assert_eq!(held, end);
}

#[test]
fn enemies_spawned_after_a_kill_resolve_by_their_own_index_and_a_dead_index_has_none() {
    let model = enemy_body_model();
    let mut sim = SearchlightSim::with_start(row_arena(), unaware(), Start::Empty).with_enemy_body(
        Arc::clone(&model),
        crate::test_support::measured_gaits(&model),
    );
    let duration = idle_duration(&model);
    sim.spawn_enemy(0, Grade::default())
        .expect("marker 0 is free");
    sim.spawn_enemy(1, Grade::default())
        .expect("marker 1 is free");
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);

    sim.spawn_enemy(2, Grade::default())
        .expect("marker 2 is free");
    sim.spawn_enemy(3, Grade::default())
        .expect("marker 3 is free");

    assert!(
        sim.enemy_animator(0).is_none(),
        "the dead enemy plays nothing"
    );
    assert_eq!(sim.bodies().keys().copied().collect::<Vec<_>>(), [0]);
    assert_eq!(
        clip_of(&model, sim.bodies()[&0].animator.as_ref().expect("a body")),
        "death"
    );
    for (index, number) in [(2, 2), (3, 3)] {
        let animator = animator_of(&sim, index);
        assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
        assert!(
            (animator.base().time() - phase(number, duration)).abs() < 1e-3,
            "enemy {index}: {}",
            animator.base().time()
        );
    }
    assert!(sim.enemy_animator(1).is_some());
    assert!(sim.enemy_animator(4).is_none());
    assert_ne!(
        animator_of(&sim, 2).base().time(),
        animator_of(&sim, 3).base().time()
    );
}

#[test]
fn a_standing_enemys_idle_advances_exactly_one_tick_of_time_per_tick() {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(2.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    );
    let (mut sim, model) = with_body(arena, config());
    let duration = idle_duration(&model);
    let ticks = 400;

    tick_n(&mut sim, &god_mode(), ticks);

    for (index, number) in [(0, 0), (1, 1)] {
        assert!(flat_speed(&sim, index) < 0.1, "enemy {index} stands");
        let animator = animator_of(&sim, index);
        assert_eq!(clip_of(&model, animator), "rifle_idle", "enemy {index}");
        let want = (phase(number, duration) + ticks as f32 * DT).rem_euclid(duration);
        let gap = (animator.base().time() - want).abs();
        assert!(
            gap.min(duration - gap) < 1e-3,
            "enemy {index}: {} for {want}",
            animator.base().time()
        );
    }
}

#[test]
fn enemy_animator_indexes_enemies_after_the_dummies_and_stops_at_the_last_enemy() {
    let mut arena = (*arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0), Vec3::new(2.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    ))
    .clone();
    arena.dummy_spawns = vec![Vec3::new(-6.0, 0.0, 6.0), Vec3::new(-8.0, 0.0, 6.0)];
    let (sim, model) = with_body(Arc::new(arena), config());
    let duration = idle_duration(&model);

    let first = animator_of(&sim, 0).base().time();
    let second = animator_of(&sim, 1).base().time();

    assert_eq!(sim.enemy_count(), 2);
    assert!(
        (first - phase(2, duration)).abs() < 1e-3,
        "enemy 0 is target 2: {first}"
    );
    assert!(
        (second - phase(3, duration)).abs() < 1e-3,
        "enemy 1 is target 3: {second}"
    );
    assert!(sim.enemy_animator(2).is_none());
}
