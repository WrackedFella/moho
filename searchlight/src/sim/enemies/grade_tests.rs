use moho_physics::CharacterCommand;

use crate::sim::*;
use crate::test_support::{DT, arena_with, mag, rifle_from, run_until_settled, test_config};

const ENEMY_SPAWN: Vec3 = Vec3::new(0.0, 0.0, 10.0);
const TOWARD_PLAYER: Vec3 = Vec3::new(0.0, 0.0, 6.0);

/// A 30-tick reaction and 12-tick cooldown, so grades separate.
fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.enemy.reaction_ticks = 30;
    config.enemy.cooldown_ticks = 12;
    config.enemy.aim_error = 0.0;
    config
}

/// The player at the origin and one enemy of `grade` ten metres ahead, facing the player.
fn duel(grade: Grade, config: SimConfig) -> SearchlightSim {
    let arena = arena_with(&[], Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER]);
    let mut sim = SearchlightSim::with_start(arena, config, Start::Empty);
    sim.spawn_enemy(0, grade).expect("the marker is free");
    sim
}

fn command(god_mode: bool) -> SearchlightCommand {
    SearchlightCommand {
        god_mode,
        ..SearchlightCommand::default()
    }
}

fn run(sim: &mut SearchlightSim, ticks: usize, god_mode: bool) -> Vec<Vec<Feedback>> {
    (0..ticks)
        .map(|_| {
            sim.tick(&command(god_mode), DT);
            sim.drain_feedback()
        })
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

#[test]
fn two_enemies_firing_in_one_tick_each_report_their_own_eye() {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[ENEMY_SPAWN, Vec3::new(4.0, 0.0, 10.0)],
        &[TOWARD_PLAYER],
    );
    let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
    sim.spawn_enemy(0, Grade::Rookie)
        .expect("the marker is free");
    sim.spawn_enemy(1, Grade::Rookie)
        .expect("the marker is free");
    let mut shots = Vec::new();

    for _ in 0..150 {
        sim.tick(&command(true), DT);
        let eyes: Vec<Vec3> = (0..2)
            .map(|index| {
                sim.enemy_state(index)
                    .expect("the enemy lives")
                    .eye_position()
            })
            .collect();
        let fired: Vec<(u16, Vec3)> = sim
            .drain_feedback()
            .into_iter()
            .filter_map(|fb| match fb {
                Feedback::EnemyFired { target, from } => Some((target, from)),
                _ => None,
            })
            .collect();
        if fired.len() == 2 {
            shots = fired
                .into_iter()
                .map(|(t, from)| (t, from, eyes.clone()))
                .collect();
            break;
        }
    }

    assert_eq!(shots.len(), 2, "both enemies fire in the same tick");
    let mut targets: Vec<u16> = shots.iter().map(|(target, ..)| *target).collect();
    targets.sort_unstable();
    assert_eq!(targets, [0, 1]);
    for (target, from, eyes) in &shots {
        let eye = eyes[usize::from(*target)];
        assert!(
            from.distance(eye) < 1e-3,
            "enemy {target}: {from:?} vs {eye:?}"
        );
    }
    assert!(
        shots[0].1.distance(shots[1].1) > 3.0,
        "the two shots began at different points: {shots:?}"
    );
}

fn first_shot_tick(grade: Grade) -> Option<usize> {
    let mut sim = duel(grade, config());
    run(&mut sim, 150, true)
        .iter()
        .position(|tick| tick.iter().any(enemy_fired))
}

#[test]
fn a_professional_fires_its_first_shot_before_a_rookie() {
    let rookie = first_shot_tick(Grade::Rookie);
    let experienced = first_shot_tick(Grade::Experienced);
    let professional = first_shot_tick(Grade::Professional);

    let (Some(rookie), Some(experienced), Some(professional)) = (rookie, experienced, professional)
    else {
        panic!(
            "all fire within 150 ticks: rookie {rookie:?}, experienced {experienced:?}, \
                 professional {professional:?}"
        );
    };
    assert!(
        professional < rookie,
        "professional {professional}, rookie {rookie}"
    );
    assert_eq!(rookie - experienced, 30, "base reaction 30 doubled to 60");
    assert_eq!(
        experienced - professional,
        15,
        "base reaction 30 halved to 15"
    );
}

fn shots_and_hits(grade: Grade) -> (usize, usize) {
    let mut config = config();
    // A rookie's 0.06 rad strays 0.6 m at this range, wider than the player's body.
    config.enemy.aim_error = 0.02;
    config.enemy.seed = 11;
    let mut sim = duel(grade, config);

    let ticks = run(&mut sim, 600, true);

    (count(&ticks, enemy_fired), count(&ticks, player_hit))
}

#[test]
fn hits_on_the_player_never_fall_up_the_ladder() {
    let results: Vec<(Grade, (usize, usize))> = Grade::LADDER
        .into_iter()
        .map(|grade| (grade, shots_and_hits(grade)))
        .collect();

    for pair in results.windows(2) {
        let ((below, (_, below_hits)), (grade, (_, hits))) = (pair[0], pair[1]);
        assert!(
            hits >= below_hits,
            "{grade:?} hit {hits}, {below:?} hit {below_hits}: {results:?}"
        );
    }
    let (rookie_shots, rookie_hits) = results[0].1;
    let (professional_shots, professional_hits) = results[4].1;
    assert!(rookie_hits < rookie_shots, "the rookie never missed");
    assert_eq!(
        professional_hits, professional_shots,
        "the professional missed"
    );
    assert!(professional_hits > rookie_hits, "{results:?}");
}

#[test]
fn a_professional_fires_more_shots_than_a_rookie_in_the_same_time() {
    // The ticks of each shot in the 120 ticks from the enemy's own first shot.
    let shot_ticks = |grade| -> Vec<usize> {
        let mut sim = duel(grade, config());
        let ticks = run(&mut sim, 300, true);
        let first = ticks
            .iter()
            .position(|tick| tick.iter().any(enemy_fired))
            .expect("the enemy fires within 300 ticks");
        ticks
            .iter()
            .enumerate()
            .skip(first)
            .take(120)
            .filter(|(_, tick)| tick.iter().any(enemy_fired))
            .map(|(at, _)| at)
            .collect()
    };
    let gaps = |ticks: &[usize]| -> Vec<usize> {
        ticks.windows(2).map(|pair| pair[1] - pair[0]).collect()
    };

    let rookie = shot_ticks(Grade::Rookie);
    let experienced = shot_ticks(Grade::Experienced);
    let professional = shot_ticks(Grade::Professional);

    assert!(rookie.len() > 1, "the rookie never fired twice");
    assert!(
        professional.len() > rookie.len(),
        "{professional:?} vs {rookie:?}"
    );
    assert!(gaps(&rookie).iter().all(|&gap| gap == 24), "{rookie:?}");
    assert!(
        gaps(&experienced).iter().all(|&gap| gap == 12),
        "{experienced:?}"
    );
    assert!(
        gaps(&professional).iter().all(|&gap| gap == 8),
        "{professional:?}"
    );
    assert!(experienced.len() > 1 && professional.len() > 1);
}

/// An enemy of `grade` out of sight of the player, as the only target.
fn calm_enemy(grade: Grade) -> SearchlightSim {
    let mut config = config();
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    duel(grade, config)
}

/// The enemy of `grade`'s body after each hit of a fixed sequence, up to and including the
/// killing one.
fn bodies_until_dead(grade: Grade) -> Vec<Body> {
    let mut sim = calm_enemy(grade);
    let mut bodies = Vec::new();
    let sequence = [
        (BodyPart::Torso, 30),
        (BodyPart::LeftArm, 20),
        (BodyPart::Torso, 25),
        (BodyPart::Head, 10),
        (BodyPart::RightLeg, 30),
        (BodyPart::Torso, 30),
        (BodyPart::Torso, 30),
    ];
    let from = sim.player().position;
    for (part, damage) in sequence {
        sim.apply_player_hit(0, part, damage, from, from);
        let body = sim.enemy_body(0).expect("the enemy exists").clone();
        let dead = body.is_dead();
        bodies.push(body);
        if dead {
            return bodies;
        }
    }
    panic!("{grade:?} survived the whole sequence");
}

#[test]
fn every_grade_dies_on_the_same_hit_as_an_experienced_enemy() {
    let experienced = bodies_until_dead(Grade::Experienced);

    assert!(experienced.len() > 1, "the sequence kills in one hit");
    for grade in [
        Grade::Rookie,
        Grade::Novice,
        Grade::Veteran,
        Grade::Professional,
    ] {
        let sim = calm_enemy(grade);
        assert_eq!(sim.enemy_grade(0), Some(grade));
        assert_eq!(bodies_until_dead(grade), experienced, "{grade:?}");
    }
}

fn health_after_first_hit(grade: Grade) -> u32 {
    let mut sim = duel(grade, config());
    assert_eq!(sim.enemy_grade(0), Some(grade));
    for _ in 0..150 {
        sim.tick(&command(false), DT);
        if sim.drain_feedback().iter().any(player_hit) {
            return sim.player_body().health();
        }
    }
    panic!("{grade:?} never hit the player");
}

#[test]
fn one_hit_from_any_grade_costs_the_player_the_same_health() {
    let experienced = health_after_first_hit(Grade::Experienced);

    let rookie = health_after_first_hit(Grade::Rookie);
    let professional = health_after_first_hit(Grade::Professional);

    assert_eq!(experienced, 90);
    assert_eq!(rookie, experienced);
    assert_eq!(professional, experienced);
}

#[test]
fn marker_start_and_restarted_enemies_are_experienced() {
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[ENEMY_SPAWN, Vec3::new(3.0, 0.0, 10.0)],
        &[TOWARD_PLAYER],
    );
    let mut sim = SearchlightSim::start(arena, config());
    let at_start = (sim.enemy_grade(0), sim.enemy_grade(1), sim.enemy_grade(2));
    sim.kill_enemy(0);
    sim.tick(&command(true), DT);
    sim.spawn_enemy(0, Grade::Rookie)
        .expect("the dead enemy left marker 0");
    let spawned = sim.enemy_grade(2);
    sim.kill_player();

    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
        DT,
    );

    assert_eq!(
        at_start,
        (Some(Grade::Experienced), Some(Grade::Experienced), None)
    );
    assert_eq!(spawned, Some(Grade::Rookie));
    assert_eq!(sim.enemy_count(), 2);
    assert_eq!(sim.enemy_grade(0), Some(Grade::Experienced));
    assert_eq!(sim.enemy_grade(1), Some(Grade::Experienced));
    assert_eq!(sim.enemy_grade(2), None);
}

#[test]
fn a_spawned_enemy_keeps_its_grade_after_it_dies() {
    let mut sim = duel(Grade::Veteran, config());
    assert_eq!(sim.enemy_grade(0), Some(Grade::Veteran));

    sim.kill_enemy(0);
    sim.tick(&command(false), DT);

    assert_eq!(sim.enemies_alive(), 0);
    assert_eq!(sim.enemy_grade(0), Some(Grade::Veteran));
}

/// Low enough that a shot at head height passes over it, high enough to hide an enemy
/// standing behind it from the player.
const LOW_WALL: (Vec3, Vec3) = (Vec3::new(0.5, 0.0, 9.0), Vec3::new(9.0, 1.2, 9.2));
/// Behind `LOW_WALL` as seen from the player.
const SHIELDED: Vec3 = Vec3::new(4.0, 0.0, 10.0);
/// A second point behind `LOW_WALL`, for a second enemy to run to.
const SECOND_SHIELDED: Vec3 = Vec3::new(6.0, 0.0, 10.0);
/// Closer to the shot at `ENEMY_SPAWN` than the radius, and clear of its capsule.
const BESIDE_SPAWN: Vec3 = Vec3::new(-1.0, 0.0, 10.0);
/// Between the player and the enemy at the full width of the arena.
const TALL_WALL: (Vec3, Vec3) = (Vec3::new(-6.0, 0.0, 5.0), Vec3::new(6.0, 4.0, 5.2));
/// Metres off the enemy's centre of a shot that passes close to it.
const NEAR: f32 = 1.0;
/// Metres off the enemy's centre of a shot that lands far from it.
const FAR: f32 = 4.0;
/// Ticks between pulls, longer than the rifle's cooldown.
const PULL_GAP: usize = 4;

/// Shots into the open, a player that outlives the enemies' fire and enemies that stand
/// where they are until something moves them.
fn cover_config() -> SimConfig {
    let mut config = config();
    config.enemy.damage = 1;
    config.enemy.patrol_speed = 0.0;
    config.body.max_health = 1_000_000;
    config
}

/// The player at the origin and one enemy of `grade` ten metres ahead, with a shielded
/// cover point in reach and `boxes` in the way.
fn cover_duel(grade: Grade, boxes: &[(Vec3, Vec3)]) -> SearchlightSim {
    cover_duel_with(grade, boxes, cover_config())
}

fn cover_duel_with(grade: Grade, boxes: &[(Vec3, Vec3)], config: SimConfig) -> SearchlightSim {
    let mut arena = (*arena_with(boxes, Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER])).clone();
    arena.covers = vec![SHIELDED];
    let mut sim = SearchlightSim::with_start(Arc::new(arena), config, Start::Empty);
    sim.spawn_enemy(0, grade).expect("the marker is free");
    sim
}

/// A trigger pull with the player turned to pass `wide` metres to the side of the enemy
/// at `ENEMY_SPAWN`; the player's rifle has no spread.
fn fire_wide(sim: &SearchlightSim, wide: f32) -> SearchlightCommand {
    fire_past(sim, ENEMY_SPAWN, wide)
}

/// A trigger pull passing `wide` metres to the -x side of the floor point `at`.
fn fire_past(sim: &SearchlightSim, at: Vec3, wide: f32) -> SearchlightCommand {
    let from = sim.player().position;
    let distance = horizontal(at, from);
    let bearing = (at.x - from.x).atan2(at.z - from.z) - (wide / distance).asin();
    SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: bearing - sim.player().yaw,
            ..CharacterCommand::default()
        },
        fire: true,
        ..SearchlightCommand::default()
    }
}

fn horizontal(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

fn enemy_at(sim: &SearchlightSim, index: usize) -> Vec3 {
    sim.enemy_state(index).expect("the enemy is alive").position
}

fn at_shielded_point(sim: &SearchlightSim) -> bool {
    horizontal(enemy_at(sim, 0), SHIELDED) < 1.0
}

/// Plays `ticks` ticks with a shot `wide` metres off the enemy on each tick in `pulls`
/// (counted from now), and returns the first tick the enemy stood at the shielded point.
fn play(sim: &mut SearchlightSim, ticks: usize, pulls: &[usize], wide: f32) -> Option<usize> {
    play_until(sim, ticks, pulls, wide, at_shielded_point)
}

/// As [`play`], returning the first tick `done` holds after.
fn play_until(
    sim: &mut SearchlightSim,
    ticks: usize,
    pulls: &[usize],
    wide: f32,
    done: impl Fn(&SearchlightSim) -> bool,
) -> Option<usize> {
    for tick in 0..ticks {
        let command = if pulls.contains(&tick) {
            fire_wide(sim, wide)
        } else {
            SearchlightCommand::default()
        };
        sim.tick(&command, DT);
        sim.drain_feedback();
        if done(sim) {
            return Some(tick);
        }
    }
    None
}

fn tick_with(sim: &mut SearchlightSim, command: &SearchlightCommand) {
    sim.tick(command, DT);
    sim.drain_feedback();
}

fn idle_for(sim: &mut SearchlightSim, ticks: usize) {
    for _ in 0..ticks {
        tick_with(sim, &SearchlightCommand::default());
    }
}

/// `count` pulls, `PULL_GAP` ticks apart.
fn pulls(count: usize) -> Vec<usize> {
    (0..count).map(|shot| shot * PULL_GAP).collect()
}

fn enemy_target(sim: &SearchlightSim, index: usize) -> &Target {
    &sim.targets[sim.dummy_count + index]
}

fn claim_of(sim: &SearchlightSim, index: usize) -> Option<usize> {
    enemy_target(sim, index)
        .enemy
        .expect("the target is an enemy")
        .brain
        .claim()
}

#[test]
fn a_professional_reaches_cover_before_a_rookie_under_the_same_near_misses() {
    // Both enemies take the same near misses, then the same wound on the same tick.
    const WOUND_TICK: usize = 20;
    let arrival = |grade: Grade| {
        let mut sim = cover_duel(grade, &[LOW_WALL]);
        let from = sim.player().position;
        for tick in 0..400 {
            let command = if tick < WOUND_TICK && pulls(3).contains(&tick) {
                fire_wide(&sim, NEAR)
            } else {
                SearchlightCommand::default()
            };
            if tick == WOUND_TICK {
                sim.apply_player_hit(0, BodyPart::Head, 30, from, from);
            }
            tick_with(&mut sim, &command);
            if at_shielded_point(&sim) {
                return Some(tick);
            }
        }
        None
    };

    let professional = arrival(Grade::Professional);
    let rookie = arrival(Grade::Rookie);

    let (Some(professional), Some(rookie)) = (professional, rookie) else {
        panic!("both reach cover: professional {professional:?}, rookie {rookie:?}");
    };
    assert!(
        professional < rookie,
        "professional at tick {professional}, rookie at tick {rookie}"
    );
}

#[test]
fn one_near_miss_sends_a_professional_to_cover() {
    let mut sim = cover_duel(Grade::Professional, &[LOW_WALL]);

    let reached = play(&mut sim, 300, &[0], NEAR);

    assert!(
        reached.is_some(),
        "the professional stayed at {:?}",
        enemy_at(&sim, 0)
    );
}

#[test]
fn near_misses_alone_leave_a_rookie_where_it_stands() {
    let mut rookie = cover_duel(Grade::Rookie, &[LOW_WALL]);
    let mut professional = cover_duel(Grade::Professional, &[LOW_WALL]);

    let rookie_at = play(&mut rookie, 300, &pulls(6), NEAR);
    let professional_at = play(&mut professional, 300, &pulls(6), NEAR);

    assert!(
        professional_at.is_some(),
        "the same shots did not move a professional, so they were not near misses"
    );
    assert_eq!(rookie_at, None);
    assert!(
        horizontal(enemy_at(&rookie, 0), ENEMY_SPAWN) < 0.5,
        "the rookie moved to {:?}",
        enemy_at(&rookie, 0)
    );
    assert_eq!(
        claim_of(&rookie, 0),
        None,
        "the rookie claimed a cover point"
    );
}

#[test]
fn a_hit_sends_a_rookie_to_cover() {
    let mut sim = cover_duel(Grade::Rookie, &[LOW_WALL]);

    let reached = play(&mut sim, 300, &[0], 0.0);

    assert!(
        reached.is_some(),
        "the rookie stayed at {:?}",
        enemy_at(&sim, 0)
    );
    assert_eq!(sim.enemy_body(0).map(Body::is_dead), Some(false));
}

#[test]
fn a_shot_wide_of_the_radius_leaves_a_professional_in_the_open() {
    let mut near = cover_duel(Grade::Professional, &[LOW_WALL]);
    let mut far = cover_duel(Grade::Professional, &[LOW_WALL]);

    let near_at = play(&mut near, 300, &pulls(3), NEAR);
    let far_at = play(&mut far, 300, &pulls(3), FAR);

    assert!(
        near_at.is_some(),
        "the control shots 1 m wide did not move the professional"
    );
    assert_eq!(
        far_at, None,
        "shots 4 m wide sent the professional to cover"
    );
    assert!(
        horizontal(enemy_at(&far, 0), ENEMY_SPAWN) < 0.5,
        "the professional moved to {:?}",
        enemy_at(&far, 0)
    );
}

#[test]
fn a_novice_runs_for_cover_on_its_third_near_miss() {
    let mut sim = cover_duel(Grade::Novice, &[LOW_WALL]);

    let after_two = play(&mut sim, 60, &pulls(2), NEAR);
    let held = horizontal(enemy_at(&sim, 0), ENEMY_SPAWN);
    let after_three = play(&mut sim, 300, &[0], NEAR);

    assert_eq!(after_two, None, "the novice ran after two near misses");
    assert!(held < 0.5, "the novice moved to {:?}", enemy_at(&sim, 0));
    assert!(
        after_three.is_some(),
        "the novice stayed at {:?} after its third near miss",
        enemy_at(&sim, 0)
    );
}

#[test]
fn a_shot_stopped_short_by_a_wall_is_not_a_near_miss() {
    let mut open = cover_duel(Grade::Professional, &[LOW_WALL]);
    let mut walled = cover_duel(Grade::Professional, &[LOW_WALL, TALL_WALL]);

    let open_at = play(&mut open, 300, &pulls(3), NEAR);
    let walled_at = play(&mut walled, 300, &pulls(3), NEAR);

    assert!(
        open_at.is_some(),
        "the control shots without the wall did not move the professional"
    );
    assert_eq!(
        walled_at, None,
        "a shot the wall stopped scared the professional"
    );
    assert!(
        horizontal(enemy_at(&walled, 0), ENEMY_SPAWN) < 0.5,
        "the professional moved to {:?}",
        enemy_at(&walled, 0)
    );

    let mut open = cover_duel(Grade::Experienced, &[LOW_WALL]);
    let mut walled = cover_duel(Grade::Experienced, &[LOW_WALL, TALL_WALL]);
    play(&mut open, 30, &pulls(1), NEAR);
    play(&mut walled, 30, &pulls(1), NEAR);

    assert_eq!(enemy_target(&open, 0).near_misses, 1, "the control shot");
    assert_eq!(
        enemy_target(&walled, 0).near_misses,
        0,
        "a shot the wall stopped counted as a near miss"
    );
}

#[test]
fn the_enemy_hit_does_not_also_take_a_near_miss() {
    let arena = arena_with(
        &[LOW_WALL],
        Vec3::ZERO,
        &[ENEMY_SPAWN, BESIDE_SPAWN],
        &[TOWARD_PLAYER],
    );
    let mut arena = (*arena).clone();
    arena.covers = vec![SHIELDED, SECOND_SHIELDED];
    let mut sim = SearchlightSim::with_start(Arc::new(arena), cover_config(), Start::Empty);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the first marker is free");
    sim.spawn_enemy(1, Grade::Experienced)
        .expect("the second marker is free");
    let in_cover = |position: Vec3| {
        [SHIELDED, SECOND_SHIELDED]
            .iter()
            .any(|cover| horizontal(position, *cover) < 1.0)
    };

    let reached = play_until(&mut sim, 300, &[0], 0.0, |sim| in_cover(enemy_at(sim, 0)));
    let held = horizontal(enemy_at(&sim, 1), BESIDE_SPAWN);
    let first_shot_count = enemy_target(&sim, 0).near_misses;
    let second_shot = fire_past(&sim, BESIDE_SPAWN, NEAR);
    tick_with(&mut sim, &second_shot);
    idle_for(&mut sim, 300);

    assert!(
        reached.is_some(),
        "the struck enemy stayed at {:?}",
        enemy_at(&sim, 0)
    );
    assert_eq!(first_shot_count, 0, "the struck enemy took a near miss");
    assert!(
        held < 0.5,
        "the first shot, which hit the other enemy, moved the experienced bystander"
    );
    assert!(
        in_cover(enemy_at(&sim, 1)),
        "the bystander did not run for cover on its second near miss: {:?}",
        enemy_at(&sim, 1)
    );
}

#[test]
fn a_near_miss_count_starts_again_after_it_sends_an_enemy_to_cover() {
    let mut sim = cover_duel(Grade::Experienced, &[LOW_WALL]);
    let mut near_misses_after_shot = Vec::new();

    for _ in 0..3 {
        let at = enemy_at(&sim, 0);
        let shot = fire_past(&sim, at, NEAR);
        run_until_settled(&mut sim, &shot);
        near_misses_after_shot.push(enemy_target(&sim, 0).near_misses);
        idle_for(&mut sim, 10);
    }

    assert_eq!(near_misses_after_shot, [1, 0, 1]);
}

#[test]
fn a_shot_that_strikes_a_wall_beside_an_enemy_is_a_near_miss() {
    // The shot ends on this box's face at about (-1.0, 1.9, 10.4), 1.3 m from the enemy.
    let beside = (Vec3::new(-1.6, 0.0, 10.4), Vec3::new(-0.8, 3.0, 10.8));
    let mut sim = cover_duel(Grade::Professional, &[LOW_WALL, beside]);

    let shot = fire_wide(&sim, NEAR);
    run_until_settled(&mut sim, &shot);
    let player = sim.player();
    let strike = resolve_shot(
        &sim.world,
        ShotRay {
            origin: player.eye_position(),
            direction: Vec3::new(player.yaw.sin(), 0.0, player.yaw.cos()),
            range: 50.0,
            ignore: Some(sim.player),
        },
    )
    .expect("the shot strikes the box");
    let reached = play(&mut sim, 300, &[], NEAR);

    assert_eq!(strike.tag, SurfaceTag::World);
    assert!(
        (10.3..10.6).contains(&strike.point.z),
        "the shot did not end on the box: {strike:?}"
    );
    assert!(
        reached.is_some(),
        "the professional stayed at {:?}",
        enemy_at(&sim, 0)
    );
}

#[test]
fn a_dead_enemy_and_a_dummy_take_no_near_miss() {
    let mut arena =
        (*arena_with(&[LOW_WALL], Vec3::ZERO, &[ENEMY_SPAWN], &[TOWARD_PLAYER])).clone();
    arena.covers = vec![SHIELDED];
    // Within the radius of the shot but clear of its path.
    arena.dummy_spawns = vec![Vec3::new(0.0, 0.0, 11.5)];
    let mut sim = SearchlightSim::with_start(Arc::new(arena), cover_config(), Start::Empty);
    sim.spawn_enemy(0, Grade::Experienced)
        .expect("the marker is free");
    sim.kill_enemy(0);
    tick_with(&mut sim, &SearchlightCommand::default());
    let shot = fire_wide(&sim, NEAR);

    tick_with(&mut sim, &shot);
    idle_for(&mut sim, 30);

    assert_eq!(sim.enemies_alive(), 0);
    assert_eq!(enemy_target(&sim, 0).near_misses, 0, "the dead enemy");
    assert_eq!(sim.targets[0].near_misses, 0, "the dummy");
}

#[test]
fn the_near_miss_radius_sets_how_close_a_shot_must_pass() {
    let mut tight = cover_config();
    tight.enemy.near_miss_radius = 0.5;
    let mut wide = cover_config();
    wide.enemy.near_miss_radius = 5.0;
    let mut ignored = cover_duel_with(Grade::Professional, &[LOW_WALL], tight);
    let mut counted = cover_duel_with(Grade::Professional, &[LOW_WALL], wide);

    let ignored_at = play(&mut ignored, 300, &pulls(3), NEAR);
    let counted_at = play(&mut counted, 300, &pulls(3), FAR);

    assert!(
        counted_at.is_some(),
        "a 5 m radius did not count a shot 4 m wide"
    );
    assert_eq!(ignored_at, None, "a 0.5 m radius counted a shot 1 m wide");
}
