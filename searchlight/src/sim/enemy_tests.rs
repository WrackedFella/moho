use std::f32::consts::FRAC_PI_2;
use std::path::PathBuf;

use moho_physics::CharacterCommand;

use super::*;
use crate::arena;
use crate::test_support::{
    DT, arena_with, mag, rifle_from, run_until_hit, run_until_settled, set_round_damage,
    test_config,
};

/// Height of the head volume's centre above the capsule centre: a level shot from here
/// strikes a standing body's head.
const HEAD_HEIGHT: f32 = 0.72;
/// Head status of every body in these tests (see `test_profile`): two 30-damage hits kill.
const PLAYER_ONE_SHOT: u32 = 60;

fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, HEAD_HEIGHT);
    config
}

fn sturdy(mut config: SimConfig) -> SimConfig {
    config.body = BodyProfile {
        max_health: 1_000_000,
        head_status: 1_000_000,
        arm_status: 1_000_000,
        leg_status: 1_000_000,
    };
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

/// `len` ticks of nothing, with a trigger pull on each tick in `pulls`.
fn script(len: usize, pulls: &[usize]) -> Vec<SearchlightCommand> {
    (0..len)
        .map(|tick| {
            if pulls.contains(&tick) {
                pull()
            } else {
                idle()
            }
        })
        .collect()
}

fn run(sim: &mut SearchlightSim, script: &[SearchlightCommand]) -> Vec<Vec<Feedback>> {
    script
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            sim.drain_feedback()
        })
        .collect()
}

fn ticks_where(ticks: &[Vec<Feedback>], matches: impl Fn(&Feedback) -> bool) -> Vec<usize> {
    ticks
        .iter()
        .enumerate()
        .filter(|(_, feedback)| feedback.iter().any(&matches))
        .map(|(tick, _)| tick)
        .collect()
}

fn count(ticks: &[Vec<Feedback>], matches: impl Fn(&Feedback) -> bool) -> usize {
    ticks.iter().flatten().filter(|fb| matches(fb)).count()
}

fn enemy_fired(feedback: &Feedback) -> bool {
    matches!(feedback, Feedback::EnemyFired { .. })
}

fn player_hit(feedback: &Feedback) -> bool {
    matches!(feedback, Feedback::PlayerHit { .. })
}

fn player_died(feedback: &Feedback) -> bool {
    matches!(feedback, Feedback::PlayerDied)
}

fn hit_of(feedback: &Feedback) -> Option<(u16, BodyPart)> {
    match feedback {
        Feedback::Hit { target, part, .. } => Some((*target, *part)),
        _ => None,
    }
}

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

const ENEMY_SPAWN: Vec3 = Vec3::new(0.0, 0.0, 10.0);
/// Between the enemy and the player, so the enemy spawns facing the player.
const TOWARD_PLAYER: Vec3 = Vec3::new(0.0, 0.0, 6.0);
/// Far behind the enemy as seen from the player, so the enemy spawns facing away.
const AWAY_FROM_PLAYER: Vec3 = Vec3::new(0.0, 0.0, 40.0);

/// The player at the origin facing +Z and one enemy ten metres ahead, facing the player.
fn duel(boxes: &[(Vec3, Vec3)]) -> Arc<Arena> {
    arena_with(boxes, Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER])
}

#[test]
fn an_enemy_walks_a_full_lap_of_the_shipped_arena() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
    let (level, markers) = arena::load(&path).expect("the shipped arena loads");
    let mut arena =
        Arena::from_level(&level, &markers, Vec::new()).expect("the shipped arena builds");
    arena.enemy_spawns.truncate(1);
    let route = arena.route.clone();
    let mut config = config();
    // Too short to ever notice the player, so only the route moves the enemy.
    config.enemy.sight_range = 0.5;
    let speed = config.move_settings.max_speed * config.enemy.patrol_speed;
    let lap: f32 = route
        .iter()
        .zip(route.iter().cycle().skip(1))
        .map(|(a, b)| horizontal(*a, *b))
        .sum();
    let budget = (lap / speed * 60.0 * 2.0) as usize + 600;
    let mut sim = SearchlightSim::start(Arc::new(arena), config);
    let mut closest = vec![f32::MAX; route.len()];

    for _ in 0..budget {
        sim.tick(&idle(), DT);
        let at = sim
            .enemy_state(0)
            .expect("nothing hurts the enemy")
            .position;
        for (best, waypoint) in closest.iter_mut().zip(&route) {
            *best = best.min(horizontal(at, *waypoint));
        }
    }

    for (index, best) in closest.iter().enumerate() {
        assert!(
            *best < 1.0,
            "waypoint {} was never reached, closest {best} m",
            index + 1
        );
    }
}

#[test]
fn a_patrolling_enemy_walks_around_cover_to_the_next_waypoint() {
    let first = Vec3::new(-10.0, 0.0, 0.0);
    let second = Vec3::new(10.0, 0.0, 0.0);
    let cover = (Vec3::new(-1.0, 0.0, -6.0), Vec3::new(1.0, 3.0, 6.0));
    let arena = arena_with(
        &[cover],
        Vec3::new(0.0, 0.0, 25.0),
        &[first],
        &[first, second],
    );
    let mut config = config();
    // Too short to ever notice the player, so only the route moves the enemy.
    config.enemy.sight_range = 0.5;
    let mut sim = SearchlightSim::start(arena, config);
    let mut closest = f32::MAX;

    for _ in 0..2400 {
        sim.tick(&idle(), DT);
        let at = sim
            .enemy_state(0)
            .expect("nothing hurts the enemy")
            .position;
        closest = closest.min(horizontal(at, second));
    }

    assert!(
        closest < 1.0,
        "the second waypoint was never reached, closest {closest} m"
    );
}

#[test]
fn an_enemy_spawns_facing_its_nearest_waypoint_and_walks_to_it() {
    let arena = arena_with(
        &[],
        Vec3::new(0.0, 0.0, -10.0),
        &[ENEMY_SPAWN],
        &[Vec3::new(10.0, 0.0, 10.0), AWAY_FROM_PLAYER],
    );
    let mut sim = SearchlightSim::start(arena, config());

    let spawned = sim.enemy_state(0).expect("the enemy spawned");
    run(&mut sim, &script(30, &[]));

    let walked = sim.enemy_state(0).expect("the enemy is alive");
    assert!((spawned.yaw - FRAC_PI_2).abs() < 1e-3, "{spawned:?}");
    assert!(walked.position.x > 0.5, "{walked:?}");
    assert!((walked.position.z - 10.0).abs() < 0.2, "{walked:?}");
}

#[test]
fn an_enemy_with_sight_fires_at_the_player() {
    let mut sim = SearchlightSim::start(duel(&[]), config());

    let ticks = run(&mut sim, &script(12, &[]));

    assert_eq!(ticks_where(&ticks, enemy_fired), [2, 6, 10]);
    assert_eq!(ticks_where(&ticks, player_hit), [2, 6, 10]);
    let Some(Feedback::PlayerHit { part, from }) =
        ticks[2].iter().find(|fb| player_hit(fb)).cloned()
    else {
        panic!("no hit on tick 2: {ticks:?}");
    };
    assert_eq!(part, BodyPart::Torso);
    assert!(horizontal(from, ENEMY_SPAWN) < 1.0, "{from:?}");
    assert_eq!(sim.player_body().health(), 70);
}

#[test]
fn an_enemy_shot_reports_the_eye_it_fired_from() {
    let mut sim = SearchlightSim::start(duel(&[]), config());
    let mut reported = None;

    for _ in 0..12 {
        sim.tick(&idle(), DT);
        let eye = sim.enemy_state(0).expect("the enemy lives").eye_position();
        let from = sim.drain_feedback().into_iter().find_map(|fb| match fb {
            Feedback::EnemyFired { from, .. } => Some(from),
            _ => None,
        });
        if let Some(from) = from {
            reported = Some((from, eye));
            break;
        }
    }

    let (from, eye) = reported.expect("the enemy fires within 12 ticks");
    assert!(from.distance(eye) < 1e-3, "from {from:?}, eye {eye:?}");
}

#[test]
fn an_enemy_beyond_its_sight_range_does_not_fire() {
    let fired_with_range = |sight_range: f32| {
        let mut config = config();
        config.enemy.sight_range = sight_range;
        let mut sim = SearchlightSim::start(duel(&[]), config);
        let ticks = run(&mut sim, &script(30, &[]));
        count(&ticks, enemy_fired)
    };

    let short = fired_with_range(9.0);
    let long = fired_with_range(11.0);

    assert_eq!(short, 0);
    assert!(long > 0);
}

#[test]
fn an_enemy_behind_a_wall_does_not_damage_the_player() {
    let wall = (Vec3::new(-8.0, 0.0, 5.0), Vec3::new(8.0, 4.0, 5.5));
    let mut sim = SearchlightSim::start(duel(&[wall]), config());

    let ticks = run(&mut sim, &script(180, &[]));

    assert_eq!(count(&ticks, player_hit), 0);
    assert_eq!(count(&ticks, enemy_fired), 0);
    assert_eq!(sim.player_body().health(), 100);
}

#[test]
fn an_enemy_hit_drains_the_players_health_and_the_struck_part() {
    let cases = [
        // part, head status, left leg status
        (BodyPart::Head, 40, 60),
        (BodyPart::Torso, 50, 60),
        (BodyPart::LeftLeg, 50, 50),
    ];
    for (part, head, left_leg) in cases {
        let mut config = config();
        config.enemy_aim_at = part;
        let mut sim = SearchlightSim::start(duel(&[]), config);

        let ticks = run(&mut sim, &script(3, &[]));

        let hits: Vec<_> = ticks.iter().flatten().filter(|fb| player_hit(fb)).collect();
        assert!(
            matches!(hits[..], [Feedback::PlayerHit { part: struck, .. }] if *struck == part),
            "{part:?}: {ticks:?}"
        );
        let body = sim.player_body();
        assert_eq!(body.health(), 90, "{part:?}");
        assert_eq!(body.status(BodyPart::Head), Some(head), "{part:?}");
        assert_eq!(body.status(BodyPart::LeftLeg), Some(left_leg), "{part:?}");
        assert_eq!(body.status(BodyPart::RightLeg), Some(60), "{part:?}");
        assert_eq!(body.status(BodyPart::LeftArm), Some(60), "{part:?}");
        assert_eq!(body.status(BodyPart::RightArm), Some(60), "{part:?}");
        assert_eq!(body.status(BodyPart::Torso), None, "{part:?}");
    }
}

#[test]
fn an_enemy_hit_on_the_player_from_80_m_costs_the_same_as_one_from_10_m() {
    let health_after_the_first_hit = |distance: f32| {
        let spawn = Vec3::new(0.0, 0.0, distance);
        let toward = Vec3::new(0.0, 0.0, distance - 4.0);
        let arena = crate::test_support::arena_on(200.0, &[], Vec3::ZERO, &[spawn], &[toward]);
        let mut config = config();
        config.enemy.damage = 15;
        config.enemy.sight_range = 150.0;
        let mut sim = SearchlightSim::start(arena, config);
        for _ in 0..300 {
            sim.tick(&idle(), DT);
            if sim.drain_feedback().iter().any(player_hit) {
                return sim.player_body().health();
            }
        }
        panic!("the enemy at {distance} m never hit the player");
    };

    let near = health_after_the_first_hit(10.0);
    let far = health_after_the_first_hit(80.0);

    assert_eq!(near, 85, "a 15-damage torso hit");
    assert_eq!(far, 85, "enemy damage is not scaled by distance");
}

#[test]
fn enemy_shots_to_the_head_kill_a_player_with_health_left() {
    let mut config = config();
    config.enemy_aim_at = BodyPart::Head;
    let mut sim = SearchlightSim::start(duel(&[]), config);

    let ticks = run(&mut sim, &script(60, &[]));

    assert_eq!(ticks_where(&ticks, player_died), [18]);
    let body = sim.player_body();
    assert!(body.is_dead());
    assert_eq!(body.status(BodyPart::Head), Some(0));
    assert_eq!(body.health(), 50);
    assert_eq!(count(&ticks, player_hit), 5);
    assert_eq!(count(&ticks, enemy_fired), 5);
}

#[test]
fn enemy_shots_to_the_torso_kill_when_health_is_gone() {
    let mut sim = SearchlightSim::start(duel(&[]), config());

    let ticks = run(&mut sim, &script(80, &[]));

    assert_eq!(ticks_where(&ticks, player_died), [38]);
    let body = sim.player_body();
    assert!(body.is_dead());
    assert_eq!(body.health(), 0);
    assert_eq!(body.status(BodyPart::Head), Some(50));
    assert_eq!(count(&ticks, player_hit), 10);
    assert_eq!(count(&ticks, enemy_fired), 10);
}

#[test]
fn spread_is_deterministic_for_a_seed() {
    let hit_pattern = |seed: u64| {
        let mut config = sturdy(config());
        config.enemy.aim_error = 0.05;
        config.enemy.damage = 1;
        config.enemy.seed = seed;
        let mut sim = SearchlightSim::start(duel(&[]), config);
        let ticks = run(&mut sim, &script(300, &[]));
        (
            ticks_where(&ticks, enemy_fired),
            ticks_where(&ticks, player_hit),
        )
    };

    let first = hit_pattern(1);
    let again = hit_pattern(1);
    let other = hit_pattern(2);

    assert_eq!(first, again);
    assert_ne!(first.1, other.1);
    assert!(first.1.len() < first.0.len(), "no shot was off target");
    assert!(!first.1.is_empty(), "no shot was on target");
}

#[test]
fn a_shot_that_clips_another_enemy_is_absorbed() {
    let shooter = Vec3::new(0.0, 0.0, 12.0);
    // Beside the line from the shooter to the player, close enough that a wide spread
    // sometimes strikes it, and turned away so it never shoots.
    let bystander = Vec3::new(0.6, 0.0, 6.0);
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[shooter, bystander],
        &[Vec3::new(0.0, 0.0, 8.0), Vec3::new(0.6, 0.0, 40.0)],
    );
    let mut config = sturdy(config());
    config.enemy.aim_error = 0.2;
    config.enemy.patrol_speed = 0.0;
    let untouched = Body::new(config.body);
    let mut probe = SearchlightSim::start(arena.clone(), config.clone());
    let mut sim = SearchlightSim::start(arena, config);

    let ticks = run(&mut sim, &script(600, &[]));

    // Replay the shooter's spread on a twin sim: the same seed gives the same shots.
    let shooter = probe.targets[0].handle.expect("the shooter spawned");
    let eye = probe
        .world
        .character(shooter)
        .expect("alive")
        .eye_position();
    let aim = probe.player_aim_point();
    let clipped = (0..count(&ticks, enemy_fired))
        .filter(|_| {
            let direction = probe.with_spread(aim - eye, probe.enemy.aim_error);
            matches!(
                resolve_shot(
                    &probe.world,
                    ShotRay {
                        origin: eye,
                        direction,
                        range: probe.enemy.sight_range,
                        ignore: Some(shooter),
                    },
                ),
                Some(Strike {
                    tag: SurfaceTag::Part { target: 1, .. },
                    ..
                })
            )
        })
        .count();
    assert!(clipped > 0, "no shot struck the bystander");

    assert!(
        count(&ticks, enemy_fired) > 100,
        "{} shots",
        count(&ticks, enemy_fired)
    );
    assert_eq!(sim.enemy_body(1), Some(&untouched));
}

#[test]
fn a_killed_enemy_stops_moving_and_firing() {
    // Walking away from the player, who shoots it in the back of the head.
    let away = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[AWAY_FROM_PLAYER]);
    let mut config_a = config();
    set_round_damage(&mut config_a, 30);
    let mut walking = SearchlightSim::start(away, config_a);
    // Facing the player, who answers its first shot with a killing one.
    let mut config_b = config();
    set_round_damage(&mut config_b, PLAYER_ONE_SHOT);
    let mut firing = SearchlightSim::start(duel(&[]), config_b);

    run(&mut walking, &script(5, &[]));
    let before = walking.enemy_state(0).expect("alive unshot").position;
    let walked = run(&mut walking, &script(3, &[0]));
    let killed = run(&mut walking, &script(2, &[0]));
    let after_death = run(&mut walking, &script(60, &[]));
    let shooting = run(&mut firing, &script(90, &[3]));

    assert!(before.z > ENEMY_SPAWN.z + 0.02, "never walked: {before:?}");
    assert!(
        walked
            .iter()
            .flatten()
            .any(|fb| hit_of(fb) == Some((0, BodyPart::Head)))
    );
    assert!(
        killed[1].contains(&Feedback::EnemyDied { target: 0 }),
        "{killed:?}"
    );
    assert!(walking.enemy_state(0).is_none());
    assert!(walking.enemy_body(0).is_some_and(Body::is_dead));
    assert!(after_death.iter().all(Vec::is_empty), "{after_death:?}");
    assert_eq!(ticks_where(&shooting, enemy_fired), [2]);
    assert_eq!(
        ticks_where(&shooting, |fb| *fb == Feedback::EnemyDied { target: 0 }),
        [4]
    );
    assert_eq!(count(&shooting, player_hit), 1);
    assert_eq!(firing.player_body().health(), 90);
    assert!(firing.enemy_state(0).is_none());
}

#[test]
fn shots_pass_through_where_a_dead_enemy_stood() {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[ENEMY_SPAWN, Vec3::new(0.0, 0.0, 16.0)],
        &[AWAY_FROM_PLAYER],
    );
    let mut config = config();
    set_round_damage(&mut config, PLAYER_ONE_SHOT);
    let mut sim = SearchlightSim::start(arena, config);

    let ticks = run(&mut sim, &script(8, &[0, 3]));

    assert!(
        ticks[1].contains(&Feedback::EnemyDied { target: 0 }),
        "{ticks:?}"
    );
    let second: Vec<_> = ticks[3..].iter().flatten().filter_map(hit_of).collect();
    assert_eq!(second, [(1, BodyPart::Head)], "{ticks:?}");
}

#[test]
fn an_enemy_killed_this_tick_does_not_fire() {
    let mut config = config();
    set_round_damage(&mut config, PLAYER_ONE_SHOT);
    let mut control = SearchlightSim::start(duel(&[]), config.clone());
    let mut contested = SearchlightSim::start(duel(&[]), config);

    let undisturbed = run(&mut control, &script(60, &[]));
    let shot_down = run(&mut contested, &script(60, &[1]));

    assert_eq!(ticks_where(&undisturbed, enemy_fired)[0], 2);
    assert!(
        shot_down[2].contains(&Feedback::EnemyDied { target: 0 }),
        "{shot_down:?}"
    );
    assert_eq!(count(&shot_down, enemy_fired), 0);
    assert_eq!(count(&shot_down, player_hit), 0);
    assert_eq!(contested.player_body().health(), 100);
}

#[test]
fn an_enemy_does_not_fire_at_a_player_behind_it() {
    let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[AWAY_FROM_PLAYER]);
    let mut sim = SearchlightSim::start(arena, config());

    let ticks = run(&mut sim, &script(180, &[]));

    assert_eq!(count(&ticks, enemy_fired), 0);
    assert_eq!(count(&ticks, player_hit), 0);
    let at = sim.enemy_state(0).expect("alive").position;
    assert!(at.z > ENEMY_SPAWN.z + 3.0, "stopped patrolling: {at:?}");
}

#[test]
fn an_enemy_stops_firing_when_the_player_ducks_behind_a_wall() {
    let wall = (Vec3::new(1.0, 0.0, 5.0), Vec3::new(9.0, 4.0, 5.5));
    let arena = arena_with(
        &[wall],
        Vec3::ZERO,
        &[ENEMY_SPAWN],
        &[TOWARD_PLAYER, Vec3::new(0.0, 0.0, 25.0)],
    );
    let mut sim = SearchlightSim::start(arena, sturdy(config()));
    let turn_and_walk = |first: bool| SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            yaw_delta: if first { FRAC_PI_2 } else { 0.0 },
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };

    let mut exposed = Vec::new();
    let mut first = true;
    while sim.player().position.x < 4.5 {
        sim.tick(&turn_and_walk(first), DT);
        exposed.push(sim.drain_feedback());
        first = false;
        assert!(exposed.len() < 300, "the player never got behind the wall");
    }
    let enemy_when_hidden = sim.enemy_state(0).expect("alive").position;
    let hidden = run(&mut sim, &script(90, &[]));

    assert!(
        count(&exposed, enemy_fired) > 0,
        "it never fired in the open"
    );
    assert_eq!(count(&hidden, enemy_fired), 0);
    assert_eq!(count(&hidden, player_hit), 0);
    let enemy_now = sim.enemy_state(0).expect("alive").position;
    assert!(
        horizontal(enemy_now, enemy_when_hidden) > 0.5,
        "it did not resume its patrol: {enemy_when_hidden:?} -> {enemy_now:?}"
    );
}

#[test]
fn a_dead_player_freezes_the_arena() {
    // The first enemy kills the player; the second walks away from them unaware.
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[ENEMY_SPAWN, Vec3::new(25.0, 0.0, 5.0)],
        &[TOWARD_PLAYER, Vec3::new(40.0, 0.0, 5.0)],
    );
    let mut config = config();
    config.enemy.damage = 100;
    config.enemy.reaction_ticks = 30;
    let mut sim = SearchlightSim::start(arena, config);
    let walker_start = sim.enemy_state(1).expect("spawned").position;

    let mut ticks: Vec<Vec<Feedback>> = Vec::new();
    while !ticks.iter().flatten().any(player_died) {
        ticks.extend(run(&mut sim, &script(1, &[])));
        assert!(ticks.len() < 300, "the player never died");
    }
    let walker_at_death = sim.enemy_state(1).expect("alive").position;
    let player_at_death = sim.player();
    let rounds = sim.rifle().magazine().unwrap().rounds();
    let restless = SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            jump: true,
            ..CharacterCommand::default()
        },
        fire: true,
        reload: true,
        check: true,
        ..SearchlightCommand::default()
    };
    let frozen = run(&mut sim, &[restless; 90]);

    assert!(walker_at_death.x > walker_start.x + 0.5, "it never walked");
    assert!(frozen.iter().all(Vec::is_empty), "{frozen:?}");
    let walker_after = sim.enemy_state(1).expect("alive").position;
    assert!(horizontal(walker_after, walker_at_death) < 1e-4);
    assert!((sim.player().position - player_at_death.position).length() < 1e-4);
    assert_eq!(sim.rifle().magazine().unwrap().rounds(), rounds);
}

#[test]
fn no_enemy_fires_once_the_player_is_dead() {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(-3.0, 0.0, 10.0), Vec3::new(3.0, 0.0, 10.0)],
        &[TOWARD_PLAYER],
    );
    let mut config = config();
    config.enemy.damage = 100;
    let mut sim = SearchlightSim::start(arena, config);

    let ticks = run(&mut sim, &script(120, &[]));

    let death = ticks_where(&ticks, player_died);
    assert_eq!(death.len(), 1, "{ticks:?}");
    let fired_that_tick = ticks[death[0]].iter().filter(|fb| enemy_fired(fb)).count();
    assert_eq!(fired_that_tick, 1, "{:?}", ticks[death[0]]);
    assert_eq!(count(&ticks, enemy_fired), 1);
    assert_eq!(count(&ticks, player_hit), 1);
}

/// The player killed by one of two enemies after dropping the other, then restarted.
fn dead_player_in_a_busy_arena() -> (SearchlightSim, Arc<Arena>, SimConfig) {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[ENEMY_SPAWN, Vec3::new(3.0, 0.0, 10.0)],
        &[TOWARD_PLAYER],
    );
    let mut config = config();
    set_round_damage(&mut config, PLAYER_ONE_SHOT);
    config.enemy.damage = 100;
    config.enemy.aim_error = 0.05;
    let mut sim = SearchlightSim::start(arena.clone(), config.clone());
    let mut dead = false;
    for tick in 0..2000 {
        sim.tick(&if tick == 0 { pull() } else { idle() }, DT);
        dead |= sim.drain_feedback().iter().any(player_died);
        if dead {
            break;
        }
    }
    assert!(dead, "the player never died");
    (sim, arena, config)
}

#[test]
fn a_restart_after_a_reload_restores_the_kit_from_the_config() {
    let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER]);
    let mut config = test_config(rifle_from(mag(30, 10)), vec![mag(30, 30)]);
    crate::test_support::set_eye_above_centre(&mut config, HEAD_HEIGHT);
    config.enemy.damage = 100;
    config.enemy.reaction_ticks = 40;
    let fresh = SearchlightSim::start(arena.clone(), config.clone());
    let mut sim = SearchlightSim::start(arena, config);
    let reload = SearchlightCommand {
        reload: true,
        ..idle()
    };
    let mut dead = false;
    for tick in 0..2000 {
        sim.tick(&if tick == 0 { reload } else { idle() }, DT);
        dead |= sim.drain_feedback().iter().any(player_died);
        if dead {
            break;
        }
    }
    assert!(dead, "the player never died");
    assert_ne!(
        sim.rig(),
        fresh.rig(),
        "the reload should have moved magazines"
    );
    assert_eq!(
        sim.loadout().inventory(),
        [searchlight_rules::Item::Magazine(mag(30, 9))],
        "the reload stowed the ejected magazine in the inventory"
    );

    sim.tick(&restart(), DT);

    assert_eq!(sim.rig(), fresh.rig());
    assert_eq!(sim.rifle(), fresh.rifle());
    assert_eq!(sim.loadout().inventory(), fresh.loadout().inventory());
}

#[test]
fn restart_after_death_matches_a_fresh_start() {
    let (mut restarted, arena, config) = dead_player_in_a_busy_arena();
    let mut fresh = SearchlightSim::start(arena, config);
    assert!(
        restarted.enemy_state(0).is_none(),
        "the setup killed the first enemy"
    );

    restarted.tick(&restart(), DT);

    assert_eq!(restarted.player(), fresh.player());
    assert_eq!(restarted.player_body(), fresh.player_body());
    assert!(!restarted.player_body().is_dead());
    assert_eq!(restarted.rifle(), fresh.rifle());
    assert_eq!(restarted.rig(), fresh.rig());
    assert_eq!(restarted.enemy_count(), fresh.enemy_count());
    for index in 0..fresh.enemy_count() {
        assert_eq!(
            restarted.enemy_state(index),
            fresh.enemy_state(index),
            "{index}"
        );
        assert_eq!(
            restarted.enemy_body(index),
            fresh.enemy_body(index),
            "{index}"
        );
    }
    assert_eq!(restarted.pending_feedback(), fresh.pending_feedback());
    let commands = script(300, &[0]);
    assert_eq!(run(&mut restarted, &commands), run(&mut fresh, &commands));
    assert_eq!(restarted.player(), fresh.player());
}

#[test]
fn restart_replays_the_spread_of_a_fresh_start() {
    let (mut restarted, arena, config) = dead_player_in_a_busy_arena();
    let mut fresh = SearchlightSim::start(arena, config);
    assert_ne!(restarted.rng, fresh.rng, "enemies fired before the restart");

    restarted.tick(&restart(), DT);

    let aim = Vec3::new(0.0, 0.0, 5.0);
    for _ in 0..4 {
        assert_eq!(
            restarted.with_spread(aim, restarted.enemy.aim_error),
            fresh.with_spread(aim, fresh.enemy.aim_error)
        );
    }
}

#[test]
fn a_dead_player_in_an_arena_sim_restarts_to_a_living_one() {
    let mut sim = SearchlightSim::start(arena_with(&[], Vec3::ZERO, &[], &[]), config());
    sim.player_body.hit(BodyPart::Torso, 1_000);
    assert!(sim.player_body().is_dead());

    sim.tick(&restart(), DT);

    assert!(!sim.player_body().is_dead());
}

#[test]
fn a_dead_player_in_a_sim_built_without_an_arena_restarts_to_a_living_one() {
    let mut sim = SearchlightSim::new(crate::test_support::flat_floor(), Vec3::ZERO, &[], config());
    sim.player_body.hit(BodyPart::Torso, 1_000);
    assert!(sim.player_body().is_dead());

    sim.tick(&restart(), DT);

    assert!(!sim.player_body().is_dead());
}

#[test]
fn restart_while_alive_does_nothing() {
    let arena = duel(&[]);
    let mut config = config();
    set_round_damage(&mut config, PLAYER_ONE_SHOT);
    let mut pressed = SearchlightSim::start(arena.clone(), config.clone());
    let mut control = SearchlightSim::start(arena, config);
    let walk = SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let lead_in = [walk; 5];
    let with_restart = SearchlightCommand {
        restart: true,
        ..walk
    };
    run(&mut pressed, &lead_in);
    run(&mut control, &lead_in);

    let after_restart = run(&mut pressed, &[with_restart, pull(), idle(), idle()]);
    let after_nothing = run(&mut control, &[walk, pull(), idle(), idle()]);

    assert_eq!(after_restart, after_nothing);
    assert_eq!(pressed.player(), control.player());
    assert_eq!(pressed.player_body(), control.player_body());
    assert_eq!(pressed.rifle(), control.rifle());
    assert_eq!(pressed.enemy_state(0), control.enemy_state(0));
    assert_eq!(pressed.enemy_body(0), control.enemy_body(0));
    assert!(pressed.player().position.z > 0.05, "the walk was undone");
}

#[test]
fn the_players_hit_volumes_are_a_dummys_tagged_as_the_player() {
    let player = player_hit_volumes();
    let dummy = dummy_hit_volumes(0);

    for (own, theirs) in player.iter().zip(&dummy) {
        assert_eq!(own.offset, theirs.offset);
        assert_eq!(own.half_extents, theirs.half_extents);
        let tag = SurfaceTag::try_from(own.tag).expect("a surface tag");
        let expected = SurfaceTag::try_from(theirs.tag).expect("a surface tag");
        let (SurfaceTag::Player(part), SurfaceTag::Part { part: same, .. }) = (tag, expected)
        else {
            panic!("{tag:?} / {expected:?}");
        };
        assert_eq!(part, same);
    }
}

/// Low enough that the sight and shot rays at head height pass over it, high enough to
/// stop a ray to the hide height: behind it, as seen from the player, is cover.
const LOW_WALL: (Vec3, Vec3) = (Vec3::new(0.5, 0.0, 9.0), Vec3::new(9.0, 1.2, 9.2));
const SHIELDED: Vec3 = Vec3::new(4.0, 0.0, 10.0);
const DECOY: Vec3 = Vec3::new(-2.0, 0.0, 10.0);
/// Two shielded points near the enemies spawned at `ENEMY_SPAWN` and `NEIGHBOUR_SPAWN`:
/// `NEAR_COVER` is the nearer to both.
const NEAR_COVER: Vec3 = Vec3::new(1.2, 0.0, 10.0);
const FAR_COVER: Vec3 = Vec3::new(5.5, 0.0, 10.0);
const NEIGHBOUR_SPAWN: Vec3 = Vec3::new(3.0, 0.0, 10.0);

fn with_covers(arena: Arc<Arena>, covers: &[Vec3]) -> Arc<Arena> {
    let mut arena = (*arena).clone();
    arena.covers = covers.to_vec();
    Arc::new(arena)
}

/// Behind the enemy at `ENEMY_SPAWN`, off its straight walk to `SHIELDED`.
const BYSTANDER_SPAWN: Vec3 = Vec3::new(-3.0, 0.0, 10.0);

/// A player sturdy enough to outlive these scenarios however long the enemies fire.
fn cover_config() -> SimConfig {
    let mut config = config();
    config.enemy.damage = 1;
    config.body.max_health = 1_000_000;
    config
}

fn shoot_at(sim: &SearchlightSim, index: usize) -> SearchlightCommand {
    let at = sim
        .enemy_state(index)
        .expect("the enemy to shoot at is alive")
        .position;
    let player = sim.player();
    let bearing = (at.x - player.position.x).atan2(at.z - player.position.z);
    SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: bearing - player.yaw,
            ..CharacterCommand::default()
        },
        fire: true,
        ..SearchlightCommand::default()
    }
}

fn enemy_at(sim: &SearchlightSim, index: usize) -> Vec3 {
    sim.enemy_state(index).expect("the enemy is alive").position
}

fn fired_by(target: u16) -> impl Fn(&Feedback) -> bool {
    move |feedback| matches!(feedback, Feedback::EnemyFired { target: fired, .. } if *fired == target)
}

#[test]
fn an_enemy_hit_by_the_player_runs_to_cover() {
    let arena = with_covers(duel(&[LOW_WALL]), &[DECOY, SHIELDED]);
    let mut sim = SearchlightSim::start(arena, cover_config());

    let ticks = run(&mut sim, &script(300, &[0]));

    let hits: Vec<_> = ticks.iter().flatten().filter_map(hit_of).collect();
    assert_eq!(hits, [(0, BodyPart::Head)], "{:?}", &ticks[..3]);
    let at = enemy_at(&sim, 0);
    assert!(
        horizontal(at, SHIELDED) < 1.0,
        "not at the shielded point: {at:?}"
    );
}

/// A low wall between the enemy at `ENEMY_SPAWN` and `COVER_BEHIND_WALL`, wide enough that
/// a straight run to the cover meets it.
const COVER_WALL: (Vec3, Vec3) = (Vec3::new(-3.0, 0.0, 13.0), Vec3::new(3.0, 1.2, 13.4));
const COVER_BEHIND_WALL: Vec3 = Vec3::new(0.0, 0.0, 16.0);

fn walled_cover_sim() -> SearchlightSim {
    let arena = with_covers(duel(&[COVER_WALL]), &[COVER_BEHIND_WALL]);
    SearchlightSim::start(arena, cover_config())
}

/// Horizontal distance from `at` to the wall's footprint.
fn distance_to_wall(at: Vec3) -> f32 {
    let (min, max) = COVER_WALL;
    let dx = (min.x - at.x).max(at.x - max.x).max(0.0);
    let dz = (min.z - at.z).max(at.z - max.z).max(0.0);
    dx.hypot(dz)
}

/// The enemy's position after each of `ticks` ticks, the player firing on the first.
fn enemy_track(sim: &mut SearchlightSim, ticks: usize) -> Vec<Vec3> {
    script(ticks, &[0])
        .iter()
        .map(|command| {
            sim.tick(command, DT);
            sim.drain_feedback();
            enemy_at(sim, 0)
        })
        .collect()
}

#[test]
fn an_enemy_hit_behind_a_wall_walks_around_it_to_cover() {
    let mut sim = walled_cover_sim();
    let cover_ticks = sim.enemy.cover_ticks as usize;

    let track = enemy_track(&mut sim, cover_ticks);

    let last = *track.last().expect("the track has a tick");
    assert!(
        horizontal(last, COVER_BEHIND_WALL) < 1.0,
        "not at the cover point: {last:?}"
    );
    let pressed = track
        .iter()
        .map(|&at| distance_to_wall(at) <= CAPSULE_RADIUS + 0.02)
        .fold((0_u32, 0_u32), |(run, longest), pressed| {
            let run = if pressed { run + 1 } else { 0 };
            (run, longest.max(run))
        })
        .1;
    assert!(
        pressed <= 1,
        "the enemy stood against the wall for {pressed} ticks"
    );
}

#[test]
fn cover_inside_a_closed_box_is_never_offered() {
    let pen_point = Vec3::new(8.0, 0.0, 14.0);
    let pen = [
        (Vec3::new(6.0, 0.0, 12.0), Vec3::new(10.0, 1.2, 12.4)),
        (Vec3::new(6.0, 0.0, 15.6), Vec3::new(10.0, 1.2, 16.0)),
        (Vec3::new(6.0, 0.0, 12.0), Vec3::new(6.4, 1.2, 16.0)),
        (Vec3::new(9.6, 0.0, 12.0), Vec3::new(10.0, 1.2, 16.0)),
    ];
    let arena = with_covers(duel(&pen), &[pen_point]);
    let mut sim = SearchlightSim::start(arena, cover_config());

    let track = enemy_track(&mut sim, 300);

    let last = *track.last().expect("the track has a tick");
    assert!(
        horizontal(last, ENEMY_SPAWN) < 1.0,
        "the enemy left its spot for the sealed pen: {last:?}"
    );
}

#[test]
fn an_enemy_skips_a_nearer_sealed_pen_for_a_reachable_cover_point() {
    let pen_point = Vec3::new(8.0, 0.0, 14.0);
    let open_point = Vec3::new(-12.0, 0.0, 14.0);
    let boxes = [
        (Vec3::new(6.0, 0.0, 12.0), Vec3::new(10.0, 1.2, 12.4)),
        (Vec3::new(6.0, 0.0, 15.6), Vec3::new(10.0, 1.2, 16.0)),
        (Vec3::new(6.0, 0.0, 12.0), Vec3::new(6.4, 1.2, 16.0)),
        (Vec3::new(9.6, 0.0, 12.0), Vec3::new(10.0, 1.2, 16.0)),
        (Vec3::new(-15.0, 0.0, 12.6), Vec3::new(-9.0, 1.2, 13.0)),
    ];
    let arena = with_covers(duel(&boxes), &[pen_point, open_point]);
    let mut sim = SearchlightSim::start(arena, cover_config());
    let cover_ticks = sim.enemy.cover_ticks as usize;
    let arrive = sim.enemy.arrive_radius;

    let track = enemy_track(&mut sim, cover_ticks);

    let last = *track.last().expect("the track has a tick");
    assert!(
        horizontal(last, open_point) <= arrive,
        "not at the reachable point: {last:?}"
    );
}

#[test]
fn two_runs_send_the_enemy_the_same_way_to_the_same_cover() {
    let mut first = walled_cover_sim();
    let mut second = walled_cover_sim();
    let cover_ticks = first.enemy.cover_ticks as usize;

    let one = enemy_track(&mut first, cover_ticks);
    let other = enemy_track(&mut second, cover_ticks);

    assert_eq!(one, other);
    let last = *one.last().expect("the track has a tick");
    assert!(
        horizontal(last, COVER_BEHIND_WALL) < 1.0,
        "not at the cover point: {last:?}"
    );
}

#[test]
fn an_enemy_in_the_shipped_arena_takes_cover_when_shot() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
    let (level, markers) = arena::load(&path).expect("the shipped arena loads");
    let mut arena =
        Arena::from_level(&level, &markers, Vec::new()).expect("the shipped arena builds");
    arena.enemy_spawns.retain(|spawn| spawn.x.abs() < 0.1);
    assert_eq!(
        arena.enemy_spawns.len(),
        1,
        "the test needs the enemy on x = 0"
    );
    arena.player_spawn = Vec3::new(0.0, 0.0, -5.0);
    let spawn = arena.enemy_spawns[0];
    let nearest = arena
        .covers
        .iter()
        .copied()
        .min_by(|a, b| horizontal(*a, spawn).total_cmp(&horizontal(*b, spawn)))
        .expect("the shipped arena has cover points");
    assert!(
        horizontal(nearest, spawn) < 15.0,
        "no cover point within range of the enemy"
    );
    let first_enemy =
        u16::try_from(arena.dummy_spawns.len()).expect("a few dummies fit a target number");
    let mut sim = SearchlightSim::start(Arc::new(arena), cover_config());

    let ticks = run(&mut sim, &script(400, &[0]));

    let hits: Vec<_> = ticks.iter().flatten().filter_map(hit_of).collect();
    assert_eq!(hits, [(first_enemy, BodyPart::Head)], "{:?}", &ticks[..3]);
    let at = enemy_at(&sim, 0);
    assert!(
        horizontal(at, nearest) < 1.0,
        "not at the cover point {nearest:?}: {at:?}"
    );
}

#[test]
fn a_hit_that_kills_sends_nobody_to_cover() {
    let arena = with_covers(
        arena_with(
            &[LOW_WALL],
            Vec3::ZERO,
            &[ENEMY_SPAWN, BYSTANDER_SPAWN],
            &[TOWARD_PLAYER],
        ),
        &[SHIELDED],
    );
    let mut lethal = cover_config();
    set_round_damage(&mut lethal, PLAYER_ONE_SHOT);
    let mut wounding = cover_config();
    set_round_damage(&mut wounding, 30);
    let mut killer = SearchlightSim::start(arena.clone(), lethal);
    let mut control = SearchlightSim::start(arena, wounding);

    let killed = run(&mut killer, &script(300, &[0]));
    run(&mut control, &script(300, &[0]));

    assert_eq!(
        count(&killed, |fb| *fb == Feedback::EnemyDied { target: 0 }),
        1,
        "{:?}",
        killed[0]
    );
    assert!(killer.enemy_state(0).is_none());
    assert!(
        horizontal(enemy_at(&control, 0), SHIELDED) < 1.0,
        "the control enemy did not take cover: {:?}",
        enemy_at(&control, 0)
    );
    assert!(
        horizontal(enemy_at(&killer, 1), BYSTANDER_SPAWN) < 1.0,
        "the bystander ran for cover: {:?}",
        enemy_at(&killer, 1)
    );
}

fn two_enemies_and_two_shielded_points() -> Arc<Arena> {
    with_covers(
        arena_with(
            &[LOW_WALL],
            Vec3::ZERO,
            &[ENEMY_SPAWN, NEIGHBOUR_SPAWN],
            &[TOWARD_PLAYER],
        ),
        &[NEAR_COVER, FAR_COVER],
    )
}

#[test]
fn two_enemies_hit_together_take_different_cover_points() {
    let mut config = cover_config();
    config.cooldown_ticks = 0;
    let mut sim = SearchlightSim::start(two_enemies_and_two_shielded_points(), config);

    let first = shoot_at(&sim, 0);
    sim.tick(&first, DT);
    let second = shoot_at(&sim, 1);
    sim.tick(&second, DT);
    let mut ticks = vec![sim.drain_feedback()];
    ticks.extend(run(&mut sim, &script(300, &[])));

    let mut struck: Vec<u16> = ticks
        .iter()
        .flatten()
        .filter_map(hit_of)
        .map(|(target, _)| target)
        .collect();
    struck.sort_unstable();
    assert_eq!(struck, [0, 1], "both enemies must be hit");
    assert!(
        horizontal(enemy_at(&sim, 0), NEAR_COVER) < 1.0,
        "the first enemy is at {:?}",
        enemy_at(&sim, 0)
    );
    assert!(
        horizontal(enemy_at(&sim, 1), FAR_COVER) < 1.0,
        "the second enemy is at {:?}",
        enemy_at(&sim, 1)
    );
}

#[test]
fn a_dead_enemys_cover_point_is_free_again() {
    let mut config = cover_config();
    config.cooldown_ticks = 0;
    let mut sim = SearchlightSim::start(two_enemies_and_two_shielded_points(), config);
    let first = shoot_at(&sim, 0);
    sim.tick(&first, DT);
    run(&mut sim, &script(120, &[]));
    assert!(
        horizontal(enemy_at(&sim, 0), NEAR_COVER) < 1.0,
        "the first enemy never reached the near point: {:?}",
        enemy_at(&sim, 0)
    );

    let finisher = shoot_at(&sim, 0);
    let killed = run_until_settled(&mut sim, &finisher);
    let second = shoot_at(&sim, 1);
    sim.tick(&second, DT);
    run(&mut sim, &script(300, &[]));

    assert!(
        killed.contains(&Feedback::EnemyDied { target: 0 }),
        "{killed:?}"
    );
    assert!(
        horizontal(enemy_at(&sim, 1), NEAR_COVER) < 1.0,
        "the second enemy is at {:?}, not at the freed point",
        enemy_at(&sim, 1)
    );
}

#[test]
fn an_enemy_at_cover_fires_at_the_player() {
    let arena = with_covers(duel(&[LOW_WALL]), &[SHIELDED]);
    let mut sim = SearchlightSim::start(arena, cover_config());
    sim.tick(&pull(), DT);
    sim.drain_feedback();
    let mut waited = 0;
    while horizontal(enemy_at(&sim, 0), SHIELDED) > 0.6 {
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        waited += 1;
        assert!(waited < 300, "never reached cover: {:?}", enemy_at(&sim, 0));
    }

    let ticks = run(&mut sim, &script(120, &[]));

    assert!(
        count(&ticks, enemy_fired) >= 5,
        "{} shots",
        count(&ticks, enemy_fired)
    );
    assert!(
        count(&ticks, player_hit) >= 5,
        "{} hits",
        count(&ticks, player_hit)
    );
    assert!(horizontal(enemy_at(&sim, 0), SHIELDED) < 1.0);
}

/// A wall near the player: walking east past it, the player leaves the sight of an enemy
/// ten metres ahead at x = 1.1 or so, with the wall far from the enemy's way there.
const SIDE_WALL: (Vec3, Vec3) = (Vec3::new(1.0, 0.0, 0.8), Vec3::new(9.0, 4.0, 1.0));
const LAST_SEEN: Vec3 = Vec3::new(1.1, 0.0, 0.0);

/// The enemy ten metres ahead of the player, a waypoint beside it and a far one behind,
/// and the player walking east behind `SIDE_WALL`.
fn player_ducks_behind_the_side_wall() -> SearchlightSim {
    let arena = arena_with(
        &[SIDE_WALL],
        Vec3::ZERO,
        &[ENEMY_SPAWN],
        &[TOWARD_PLAYER, Vec3::new(0.0, 0.0, 25.0)],
    );
    let mut config = cover_config();
    config.enemy.arrive_radius = 2.5;
    config.enemy.patrol_speed = 1.0;
    config.enemy.chase_ticks = 600;
    let mut sim = SearchlightSim::start(arena, config);
    let turn_and_walk = |first: bool| SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            yaw_delta: if first { FRAC_PI_2 } else { 0.0 },
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let mut first = true;
    let mut walked = 0;
    while sim.player().position.x < 4.0 {
        sim.tick(&turn_and_walk(first), DT);
        sim.drain_feedback();
        first = false;
        walked += 1;
        assert!(walked < 300, "the player never got behind the wall");
    }
    sim
}

#[test]
fn an_enemy_chases_a_player_who_ducks_behind_a_wall() {
    let mut sim = player_ducks_behind_the_side_wall();

    let mut closest = f32::MAX;
    for _ in 0..500 {
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        closest = closest.min(horizontal(enemy_at(&sim, 0), LAST_SEEN));
    }

    assert!(
        closest < 3.0,
        "the enemy never came within 3 m of the last seen position, closest {closest} m"
    );
}

#[test]
fn a_chasing_enemy_that_finds_nothing_patrols_again() {
    let mut sim = player_ducks_behind_the_side_wall();

    let mut arrived = false;
    let mut patrolling_again = false;
    for _ in 0..1500 {
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        let at = enemy_at(&sim, 0);
        arrived |= horizontal(at, LAST_SEEN) < 3.0;
        patrolling_again |= arrived && at.z > 12.0;
    }

    assert!(arrived, "the enemy never went to the last seen position");
    assert!(
        patrolling_again,
        "the enemy never walked its route again: {:?}",
        enemy_at(&sim, 0)
    );
}

/// Waist high: sight and shot rays pass over it, a walking enemy cannot. Across the straight
/// line between the enemy and the player, and ending well short of both sides' spawns.
const LOW_BARRIER: (Vec3, Vec3) = (Vec3::new(-3.0, 0.0, 4.9), Vec3::new(3.0, 1.0, 5.1));

/// How far the position the enemy remembers may sit from the player's centre where it lost
/// sight: the aim offset to the torso, plus a tick of the player's running.
const LAST_SEEN_SLACK: f32 = 0.5;

#[test]
fn a_chasing_enemy_walks_around_a_wall_to_the_last_seen_position() {
    let mut config = cover_config();
    // The player is lost by running out of range, not by a wall in the way.
    config.enemy.sight_range = 13.0;
    let mut sim = SearchlightSim::start(duel(&[LOW_BARRIER]), config);
    let flee = |first: bool| SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            yaw_delta: if first { std::f32::consts::PI } else { 0.0 },
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let first_shot = shoot_at(&sim, 0);
    sim.tick(&first_shot, DT);
    sim.drain_feedback();

    let mut closest_z = f32::MAX;
    let mut lost_at = None;
    let mut closest_to_lost = f32::MAX;
    for tick in 0..500 {
        sim.tick(&flee(tick == 0), DT);
        sim.drain_feedback();
        let enemy = enemy_at(&sim, 0);
        closest_z = closest_z.min(enemy.z);
        if lost_at.is_none()
            && matches!(
                sim.targets[0].enemy.map(|enemy| enemy.brain),
                Some(Brain::Chase { .. })
            )
        {
            lost_at = Some(sim.player().position);
        }
        if let Some(lost) = lost_at {
            closest_to_lost = closest_to_lost.min(horizontal(enemy, lost));
        }
    }

    assert!(lost_at.is_some(), "the enemy never lost the player");
    assert!(
        sim.player().position.z < -10.0,
        "the player never ran out of the enemy's range: {:?}",
        sim.player().position
    );
    assert!(
        closest_z < 0.0,
        "the enemy never got past the barrier at z = 5, closest z {closest_z}"
    );
    let reach = sim.enemy.arrive_radius + LAST_SEEN_SLACK;
    assert!(
        closest_to_lost <= reach,
        "the enemy never reached the place it lost the player {lost_at:?}, closest {closest_to_lost} m"
    );
}

#[test]
fn an_enemy_that_loses_a_player_at_a_jump_apex_keeps_chasing_toward_them() {
    let mut sim = SearchlightSim::start(duel(&[]), cover_config());
    run(&mut sim, &script(10, &[]));
    let standing = sim.player().position.y;
    let jump = SearchlightCommand {
        movement: CharacterCommand {
            jump: true,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&jump, DT);
    sim.drain_feedback();
    let mut apex = sim.player().position;
    for _ in 0..120 {
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        if sim.player().position.y < apex.y {
            break;
        }
        apex = sim.player().position;
    }
    assert!(
        apex.y - standing > 0.9,
        "the jump never rose well off the floor: {apex:?}, standing at {standing}"
    );
    // Nothing can be seen beyond a metre from now on; the player is still airborne.
    sim.enemy.sight_range = 1.0;
    let before = enemy_at(&sim, 0);
    let airborne = sim.player().position;

    sim.tick(&idle(), DT);
    sim.drain_feedback();
    let after_losing_sight = sim.targets[0].enemy.map(|enemy| enemy.brain);
    for _ in 0..5 {
        sim.tick(&idle(), DT);
        sim.drain_feedback();
    }

    assert!(
        airborne.y - standing > 0.9,
        "the player landed before sight was lost: {airborne:?}"
    );
    assert!(
        matches!(after_losing_sight, Some(Brain::Chase { .. })),
        "the enemy should keep chasing: {after_losing_sight:?}"
    );
    assert!(
        horizontal(enemy_at(&sim, 0), airborne) < horizontal(before, airborne) - 0.05,
        "the enemy did not walk toward the player: {before:?} -> {:?}",
        enemy_at(&sim, 0)
    );
}

/// Full height: neither sight nor a walking enemy passes it. It runs east from just beside
/// the straight line between the enemy and the player to the edge of the floor, so the only
/// way past is the west end.
const FULL_WALL: (Vec3, Vec3) = (Vec3::new(-0.2, 0.0, 4.0), Vec3::new(30.0, 4.0, 4.4));

#[test]
fn a_chasing_enemy_rounds_a_full_height_wall_to_where_it_lost_the_player() {
    let mut config = cover_config();
    config.enemy.arrive_radius = 1.0;
    config.enemy.chase_ticks = 900;
    // The player is lost to the wall, and runs on out of range of the wall's west end.
    config.enemy.sight_range = 11.0;
    let arena = arena_with(
        &[FULL_WALL],
        Vec3::new(-3.0, 0.0, 0.0),
        &[ENEMY_SPAWN],
        &[TOWARD_PLAYER, Vec3::new(0.0, 0.0, 25.0)],
    );
    let mut sim = SearchlightSim::start(arena, config);
    let step_east = |first: bool| SearchlightCommand {
        movement: CharacterCommand {
            forward: 1.0,
            yaw_delta: if first { FRAC_PI_2 } else { 0.0 },
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    let mut lost_at = None;
    let mut closest_to_lost = f32::MAX;

    for tick in 0..900 {
        let command = if tick < 240 {
            step_east(tick == 0)
        } else {
            idle()
        };
        sim.tick(&command, DT);
        sim.drain_feedback();
        if lost_at.is_none()
            && matches!(
                sim.targets[0].enemy.map(|enemy| enemy.brain),
                Some(Brain::Chase { .. })
            )
        {
            lost_at = Some(sim.player().position);
        }
        if let Some(lost) = lost_at {
            closest_to_lost = closest_to_lost.min(horizontal(enemy_at(&sim, 0), lost));
        }
    }

    let lost = lost_at.expect("the enemy never lost the player");
    let reach = sim.enemy.arrive_radius + LAST_SEEN_SLACK;
    assert!(
        closest_to_lost <= reach,
        "the enemy never reached {lost:?}, closest {closest_to_lost} m"
    );
}

/// A box the player can stand on but no enemy can climb: taller than the 0.5 m autostep.
const PLATEAU: (Vec3, Vec3) = (Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 1.5, 2.0));

#[test]
fn an_enemy_that_loses_a_player_it_cannot_reach_resumes_its_patrol() {
    let top = Vec3::new(0.0, PLATEAU.1.y, 0.0);
    let arena = arena_with(&[PLATEAU], top, &[ENEMY_SPAWN], &[TOWARD_PLAYER]);
    let mut sim = SearchlightSim::start(arena, cover_config());
    run(&mut sim, &script(10, &[]));
    let engaged = matches!(
        sim.targets[0].enemy.map(|enemy| enemy.brain),
        Some(Brain::Engage { .. })
    );
    // Nothing can be seen beyond a metre from now on.
    sim.enemy.sight_range = 1.0;

    sim.tick(&idle(), DT);
    sim.drain_feedback();
    let after_losing_sight = sim.targets[0].enemy.map(|enemy| enemy.brain);
    let mut closest_z = f32::MAX;
    for _ in 0..600 {
        sim.tick(&idle(), DT);
        sim.drain_feedback();
        closest_z = closest_z.min(enemy_at(&sim, 0).z);
    }

    assert!(
        sim.player().position.y > 1.0,
        "the player is not on the box"
    );
    assert!(engaged, "the enemy never engaged the player on the box");
    assert!(
        matches!(after_losing_sight, Some(Brain::Patrol { .. })),
        "the enemy should give up at once: {after_losing_sight:?}"
    );
    assert!(
        closest_z > TOWARD_PLAYER.z - 1.0,
        "the enemy walked toward the box, closest z {closest_z}"
    );
    assert!(
        horizontal(enemy_at(&sim, 0), TOWARD_PLAYER) < 1.0,
        "the enemy is not at its waypoint: {:?}",
        enemy_at(&sim, 0)
    );
}

#[test]
fn a_hurt_enemy_with_no_free_cover_keeps_firing() {
    let arena = with_covers(
        arena_with(
            &[LOW_WALL],
            Vec3::ZERO,
            &[ENEMY_SPAWN, NEIGHBOUR_SPAWN],
            &[TOWARD_PLAYER],
        ),
        &[NEAR_COVER],
    );
    let mut config = cover_config();
    config.cooldown_ticks = 0;
    let mut sim = SearchlightSim::start(arena, config);
    let first = shoot_at(&sim, 0);
    sim.tick(&first, DT);
    run(&mut sim, &script(120, &[]));
    assert!(
        horizontal(enemy_at(&sim, 0), NEAR_COVER) < 1.0,
        "the first enemy never took the only cover point: {:?}",
        enemy_at(&sim, 0)
    );

    let second = shoot_at(&sim, 1);
    let hit = run_until_hit(&mut sim, &second);
    let ticks = run(&mut sim, &script(400, &[]));

    assert!(hit.iter().filter_map(hit_of).any(|h| h.0 == 1), "{hit:?}");
    assert!(
        count(&ticks, fired_by(1)) >= 30,
        "the second enemy fired {} times",
        count(&ticks, fired_by(1))
    );
    assert!(
        horizontal(enemy_at(&sim, 1), NEIGHBOUR_SPAWN) < 1.0,
        "the second enemy left its place: {:?}",
        enemy_at(&sim, 1)
    );
}

#[test]
fn an_enemy_shot_from_behind_with_no_cover_turns_and_fires_without_walking() {
    let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[AWAY_FROM_PLAYER]);
    let mut sim = SearchlightSim::start(arena, cover_config());
    let mut farthest: f32 = 0.0;

    let mut ticks = Vec::new();
    for command in script(180, &[0]) {
        ticks.extend(run(&mut sim, &[command]));
        farthest = farthest.max(horizontal(enemy_at(&sim, 0), ENEMY_SPAWN));
    }

    let hits: Vec<_> = ticks.iter().flatten().filter_map(hit_of).collect();
    assert_eq!(hits.len(), 1, "{:?}", &ticks[..3]);
    assert!(
        count(&ticks, enemy_fired) >= 5,
        "{} shots",
        count(&ticks, enemy_fired)
    );
    assert!(
        farthest < 0.3,
        "the enemy walked {farthest} m instead of standing to fight"
    );
}

#[test]
fn a_hurt_enemy_in_an_arena_without_cover_points_keeps_firing() {
    let mut sim = SearchlightSim::start(duel(&[LOW_WALL]), cover_config());

    let ticks = run(&mut sim, &script(400, &[0]));

    assert!(
        count(&ticks[1..], enemy_fired) >= 30,
        "{} shots",
        count(&ticks[1..], enemy_fired)
    );
    assert!(horizontal(enemy_at(&sim, 0), ENEMY_SPAWN) < 1.0);
}

/// A wall halfway between the player and `SHIELDED`'s row of points, `top` metres high.
/// The line from the player's eye (about 1.635 m up) to the hide height behind it
/// crosses the wall at about 1.27 m; level enemy shots at the player's head pass over it.
fn midfield_wall(top: f32) -> (Vec3, Vec3) {
    (Vec3::new(-10.0, 0.0, 5.0), Vec3::new(10.0, top, 5.1))
}

fn head_aiming_cover_config() -> SimConfig {
    let mut config = cover_config();
    crate::test_support::muzzle_on_the_eye_axis(&mut config);
    config.enemy_aim_at = BodyPart::Head;
    config
}

#[test]
fn a_wall_above_the_line_from_the_players_eye_hides_a_cover_point() {
    let arena = with_covers(duel(&[midfield_wall(1.55)]), &[SHIELDED]);
    let mut sim = SearchlightSim::start(arena, head_aiming_cover_config());

    run(&mut sim, &script(300, &[0]));

    let at = enemy_at(&sim, 0);
    assert!(
        horizontal(at, SHIELDED) < 1.0,
        "the enemy did not take the hidden point: {at:?}"
    );
}

#[test]
fn a_wall_below_the_line_from_the_players_eye_leaves_a_cover_point_in_view() {
    let arena = with_covers(duel(&[midfield_wall(1.2)]), &[SHIELDED]);
    let mut sim = SearchlightSim::start(arena, head_aiming_cover_config());

    let ticks = run(&mut sim, &script(300, &[0]));

    let at = enemy_at(&sim, 0);
    assert!(
        horizontal(at, ENEMY_SPAWN) < 1.0,
        "the enemy ran to a point the player can see: {at:?}"
    );
    assert!(count(&ticks[1..], enemy_fired) >= 30);
}
