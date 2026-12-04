use moho_physics::CharacterCommand;
use searchlight_rules::{CalloutKind, Grade};

use crate::sim::*;
use crate::test_support::{
    DT, arena_with, mag, rifle_from, set_eye_above_centre, sim_with_groups, test_config,
};

use Grade::{Experienced, Novice, Professional, Rookie, Veteran};

/// Where a group of up to three stands: the first member on the marker, the second 1.2 m
/// east of it and the third 1.2 m west.
const MARKER: Vec3 = Vec3::new(0.0, 0.0, 10.0);
const BEHIND: Vec3 = Vec3::new(0.0, 0.0, 25.0);
/// Twenty-eight metres from the marker, far beyond the 5 m sight the scenes give enemies.
const FAR_PLAYER: Vec3 = Vec3::new(0.0, 0.0, -18.0);

/// Enemies that stand where they are and cannot see the player.
fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    set_eye_above_centre(&mut config, 0.72);
    config.enemy.sight_range = 5.0;
    config.enemy.patrol_speed = 0.0;
    config.enemy.aim_error = 0.03;
    config
}

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn god() -> SearchlightCommand {
    SearchlightCommand {
        god_mode: true,
        ..SearchlightCommand::default()
    }
}

/// One group of `grades` at the marker, the player far off, `walls` standing in the arena.
fn group_sim(config: SimConfig, walls: &[(Vec3, Vec3)], grades: &[Grade]) -> SearchlightSim {
    let arena = arena_with(walls, FAR_PLAYER, &[MARKER], &[BEHIND]);
    sim_with_groups(arena, config, &[(0, grades)])
}

/// `config` with the lift reaching `range` metres.
fn lifting_to(range: f32) -> SimConfig {
    let mut config = config();
    config.enemy.lift_range = range;
    config
}

fn tick_idle(sim: &mut SearchlightSim, ticks: usize) -> Vec<Feedback> {
    let mut all = Vec::new();
    for _ in 0..ticks {
        sim.tick(&idle(), DT);
        all.extend(sim.drain_feedback());
    }
    all
}

fn callouts(feedback: &[Feedback]) -> Vec<(CalloutKind, Vec3)> {
    feedback
        .iter()
        .filter_map(|feedback| match feedback {
            Feedback::Callout { kind, from } => Some((*kind, *from)),
            _ => None,
        })
        .collect()
}

fn eye_of(sim: &SearchlightSim, enemy: usize) -> Vec3 {
    sim.enemy_state(enemy)
        .unwrap_or_else(|| panic!("enemy {enemy} is not alive"))
        .eye_position()
}

fn effective(sim: &SearchlightSim) -> Vec<Option<Grade>> {
    (0..sim.enemy_count())
        .map(|enemy| sim.enemy_effective(enemy))
        .collect()
}

#[test]
fn a_novice_beside_its_veteran_leader_fights_as_experienced() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice]);

    sim.tick(&idle(), DT);

    assert_eq!(sim.enemy_effective(1), Some(Experienced));
    assert_eq!(sim.enemy_lift(1), Some(Veteran));
    assert_eq!(
        sim.enemy_grade(1),
        Some(Novice),
        "the grade itself never changes"
    );
    assert_eq!(
        sim.enemy_effective(0),
        Some(Veteran),
        "the leader is not lifted"
    );
    assert_eq!(sim.enemy_lift(0), None);
}

/// Whether the segment `a` to `b` crosses the box `wall` when seen from above.
fn crosses_wall(a: Vec3, b: Vec3, wall: (Vec3, Vec3), margin: f32) -> bool {
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for (from, to, low, high) in [
        (a.x, b.x, wall.0.x - margin, wall.1.x + margin),
        (a.z, b.z, wall.0.z - margin, wall.1.z + margin),
    ] {
        let step = to - from;
        if step.abs() < 1e-9 {
            if from < low || from > high {
                return false;
            }
            continue;
        }
        let (near, far) = ((low - from) / step, (high - from) / step);
        enter = enter.max(near.min(far));
        leave = leave.min(near.max(far));
    }
    enter <= leave
}

#[test]
fn a_wall_between_a_novice_and_its_leader_ends_the_lift() {
    // Both walk north to the waypoint behind the group; a short wall lies along their path
    // between the lanes they walk in, so for some ticks it stands between them.
    let wall = (Vec3::new(0.45, 0.0, 12.0), Vec3::new(0.5, 4.0, 14.0));
    let mut config = config();
    config.enemy.patrol_speed = 0.5;
    let mut sim = group_sim(config, &[wall], &[Veteran, Novice]);
    let mut before = (eye_of(&sim, 0), eye_of(&sim, 1));
    let mut seen = Vec::new();

    for tick in 0..150 {
        sim.tick(&idle(), DT);

        // The lift pass looks at where they stood when the tick began.
        let blocked = crosses_wall(before.0, before.1, wall, 0.0);
        let clearly = blocked == crosses_wall(before.0, before.1, wall, 0.01)
            && blocked == crosses_wall(before.0, before.1, wall, -0.01);
        if clearly {
            let expected = if blocked { Novice } else { Experienced };
            assert_eq!(
                sim.enemy_effective(1),
                Some(expected),
                "tick {tick}, from {before:?}"
            );
            if blocked {
                assert_eq!(sim.enemy_lift(1), None, "tick {tick}");
            }
            seen.push(expected);
        }
        before = (eye_of(&sim, 0), eye_of(&sim, 1));
    }

    let first_blocked = seen.iter().position(|&grade| grade == Novice);
    let last_blocked = seen.iter().rposition(|&grade| grade == Novice);
    assert_eq!(seen.first(), Some(&Experienced), "lifted before the wall");
    assert!(first_blocked.is_some(), "the wall never came between them");
    assert_eq!(
        seen.last(),
        Some(&Experienced),
        "lifted again past the wall: {last_blocked:?} of {}",
        seen.len()
    );
}

#[test]
fn a_squadmate_between_member_and_leader_does_not_block_the_lift() {
    // The leader is the middle one of the three by id, east of the one on the marker.
    let mut sim = group_sim(config(), &[], &[Novice, Veteran, Novice]);

    sim.tick(&idle(), DT);

    assert_eq!(
        effective(&sim),
        [Some(Experienced), Some(Veteran), Some(Experienced)],
        "the novice west of the marker looks past the one standing between it and the leader"
    );
}

#[test]
fn a_member_beyond_lift_range_is_not_lifted() {
    // The leader is the east member: the one on the marker stands near it, the west one
    // twice as far. The distances are measured from the eyes of a sim that has not ticked.
    let probe = group_sim(config(), &[], &[Novice, Veteran, Novice]);
    let near = eye_of(&probe, 0).distance(eye_of(&probe, 1));
    let far = eye_of(&probe, 2).distance(eye_of(&probe, 1));
    let margin = 0.01;
    let cases = [
        (far, [Some(Experienced), Some(Veteran), Some(Experienced)]),
        (
            far - margin,
            [Some(Experienced), Some(Veteran), Some(Novice)],
        ),
        (near, [Some(Experienced), Some(Veteran), Some(Novice)]),
        (near - margin, [Some(Novice), Some(Veteran), Some(Novice)]),
    ];

    for (range, expected) in cases {
        let mut sim = group_sim(lifting_to(range), &[], &[Novice, Veteran, Novice]);

        sim.tick(&idle(), DT);

        assert_eq!(effective(&sim), expected, "lift range {range}");
    }
}

#[test]
fn killing_the_leader_ends_the_lift_on_the_next_tick() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice]);
    sim.tick(&idle(), DT);
    let lifted = sim.enemy_effective(1);

    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.tick(&idle(), DT);

    assert_eq!(
        lifted,
        Some(Experienced),
        "the novice was lifted before the kill"
    );
    assert_eq!(sim.enemy_effective(1), Some(Novice));
    assert_eq!(sim.enemy_lift(1), None);
}

#[test]
fn a_lifted_member_leaves_the_remains_of_its_own_grade() {
    let remains_with_rig = |id: &str, slots| Remains {
        rig: Some(Rig::new(
            ItemId::new(id),
            &crate::test_support::rig_spec(slots),
        )),
        ..Remains::default()
    };
    let novice_remains = remains_with_rig("rig_novice", 2);
    let mut config = config();
    config.enemy_remains = remains_with_rig("rig_default", 3);
    config.grade_remains.insert(Novice, novice_remains.clone());
    config
        .grade_remains
        .insert(Experienced, remains_with_rig("rig_experienced", 4));
    let mut sim = group_sim(config, &[], &[Veteran, Novice]);
    sim.tick(&idle(), DT);
    let lifted = sim.enemy_effective(1);

    sim.kill_enemy(1);
    sim.tick(&idle(), DT);

    let body = sim.bodies().get(&1).expect("the novice left a body");
    assert_eq!(lifted, Some(Experienced), "it was fighting as experienced");
    assert_eq!(body.grade, Some(Novice));
    assert_eq!(body.remains, novice_remains);
}

#[test]
fn the_leader_of_a_group_never_lifts_another_group() {
    let markers = [MARKER, MARKER + Vec3::new(3.0, 0.0, 0.0)];
    let arena = arena_with(&[], FAR_PLAYER, &markers, &[BEHIND]);
    let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
    sim.spawn_enemy(0, Veteran).expect("the marker is free");
    sim.spawn_enemy(1, Novice).expect("the marker is free");

    sim.tick(&idle(), DT);

    assert_eq!(effective(&sim), [Some(Veteran), Some(Novice)]);
    assert_eq!(sim.enemy_lift(1), None);
}

#[test]
fn killing_the_leader_queues_a_leader_down_callout_from_a_survivor() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced]);
    sim.tick(&idle(), DT);
    sim.drain_feedback();

    sim.kill_enemy(0);
    let feedback = tick_idle(&mut sim, 1);

    assert_eq!(
        callouts(&feedback),
        [(CalloutKind::LeaderDown, eye_of(&sim, 2))],
        "the experienced survivor, the best living grade, calls from its eye: {feedback:?}"
    );
    assert!(feedback.contains(&Feedback::EnemyDied { target: 0 }));
}

#[test]
fn killing_a_member_other_than_the_leader_calls_nothing() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced]);

    sim.kill_enemy(1);
    let feedback = tick_idle(&mut sim, 3);

    assert!(feedback.contains(&Feedback::EnemyDied { target: 1 }));
    assert_eq!(callouts(&feedback), []);
}

#[test]
fn the_callout_is_made_once_not_once_per_later_tick() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice]);
    sim.kill_enemy(0);

    let feedback = tick_idle(&mut sim, 20);

    assert_eq!(callouts(&feedback).len(), 1, "{feedback:?}");
}

#[test]
fn after_the_leader_dies_no_member_is_lifted() {
    let mut sim = group_sim(config(), &[], &[Professional, Veteran, Novice]);
    sim.tick(&idle(), DT);
    let before = effective(&sim);

    sim.kill_enemy(0);
    tick_idle(&mut sim, 3);

    assert_eq!(
        before,
        [Some(Professional), Some(Professional), Some(Experienced)],
        "the lift was on before the kill"
    );
    assert_eq!(
        effective(&sim)[1..],
        [Some(Veteran), Some(Novice)],
        "the veteran survivor lifts no one, and the novice stays a novice"
    );
    assert_eq!(sim.enemy_lift(1), None);
    assert_eq!(sim.enemy_lift(2), None);
}

#[test]
fn a_group_of_one_lifts_nobody_and_calls_nothing_when_it_dies() {
    let mut sim = group_sim(config(), &[], &[Novice]);
    sim.tick(&idle(), DT);
    let alone = (sim.enemy_effective(0), sim.enemy_lift(0));

    sim.kill_enemy(0);
    let feedback = tick_idle(&mut sim, 3);

    assert_eq!(alone, (Some(Novice), None));
    assert!(feedback.contains(&Feedback::EnemyDied { target: 0 }));
    assert_eq!(callouts(&feedback), []);
}

#[test]
fn a_group_wiped_out_on_one_tick_calls_nothing() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced]);
    for enemy in 0..3 {
        sim.kill_enemy(enemy);
    }

    let feedback = tick_idle(&mut sim, 3);

    assert_eq!(callouts(&feedback), []);
    assert_eq!(sim.enemies_alive(), 0);
}

#[test]
fn a_leader_and_a_member_dying_on_one_tick_leave_the_call_to_a_survivor() {
    // The member that dies with the leader is the better grade of the two others, and sits
    // either after the leader or before it in the order deaths are applied.
    let cases: [([Grade; 3], [usize; 2]); 2] = [
        ([Veteran, Experienced, Novice], [0, 1]),
        ([Experienced, Veteran, Novice], [1, 0]),
    ];

    for (grades, dying) in cases {
        let mut sim = group_sim(config(), &[], &grades);
        for enemy in dying {
            sim.kill_enemy(enemy);
        }

        let feedback = tick_idle(&mut sim, 1);

        assert_eq!(
            callouts(&feedback),
            [(CalloutKind::LeaderDown, eye_of(&sim, 2))],
            "{grades:?} with {dying:?} dying: {feedback:?}"
        );
    }
}

/// A trigger pull with the player turned to pass `wide` metres to the -x side of the floor
/// point `at`.
fn pull_past(sim: &SearchlightSim, at: Vec3, wide: f32) -> SearchlightCommand {
    let from = sim.player().position;
    let distance = Vec2::new(at.x - from.x, at.z - from.z).length();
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

fn near_misses_of(sim: &SearchlightSim, enemy: usize) -> u32 {
    sim.targets[sim.dummy_count + enemy].near_misses
}

/// The near misses the member east of the marker has after two rounds pass 0.8 m east of it,
/// with the lift reaching `range`.
fn near_misses_after_two_rounds(range: f32) -> u32 {
    let mut config = lifting_to(range);
    // Nobody wakes, so nobody moves out of the rounds' way.
    config.enemy.wake_min_ticks = 1_000;
    config.enemy.wake_max_ticks = 1_000;
    let arena = arena_with(&[], Vec3::ZERO, &[MARKER], &[BEHIND]);
    let mut sim = sim_with_groups(arena, config, &[(0, &[Veteran, Novice])]);
    let member = sim.enemy_state(1).expect("the member stands").position;
    let first = pull_past(&sim, member, -0.8);
    let again = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };

    sim.tick(&first, DT);
    for _ in 0..40 {
        if near_misses_of(&sim, 1) >= 1 {
            break;
        }
        sim.tick(&idle(), DT);
    }
    assert_eq!(
        near_misses_of(&sim, 1),
        1,
        "the first round passed the member"
    );
    tick_idle(&mut sim, 12);
    sim.tick(&again, DT);
    for _ in 0..40 {
        if near_misses_of(&sim, 1) != 1 {
            break;
        }
        sim.tick(&idle(), DT);
    }
    near_misses_of(&sim, 1)
}

#[test]
fn a_lifted_member_counts_near_misses_at_its_effective_grade() {
    // A novice puts itself under fire on its third near miss, an experienced on its second,
    // and the count then starts over.
    let lifted = near_misses_after_two_rounds(10.0);
    let alone = near_misses_after_two_rounds(0.0);

    assert_eq!(
        lifted, 0,
        "lifted to experienced, two near misses were enough"
    );
    assert_eq!(
        alone, 2,
        "a novice out of the lift is two short of its three"
    );
}

/// The player 10 m south of a group at the marker that faces him and fires, with every shot
/// scattered by a wide aim error.
fn duel_config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    set_eye_above_centre(&mut config, 0.72);
    config.enemy.reaction_ticks = 30;
    config.enemy.cooldown_ticks = 12;
    config.enemy.aim_error = 0.03;
    config.enemy.seed = 11;
    config
}

fn duel(config: SimConfig, grades: &[Grade]) -> SearchlightSim {
    let arena = arena_with(&[], Vec3::ZERO, &[MARKER], &[Vec3::new(0.0, 0.0, 6.0)]);
    sim_with_groups(arena, config, &[(0, grades)])
}

fn duel_feedback(config: SimConfig, grades: &[Grade], ticks: usize) -> Vec<Vec<Feedback>> {
    let mut sim = duel(config, grades);
    (0..ticks)
        .map(|_| {
            sim.tick(&god(), DT);
            sim.drain_feedback()
        })
        .collect()
}

fn shot_ticks(feedback: &[Vec<Feedback>], target: u16) -> Vec<usize> {
    feedback
        .iter()
        .enumerate()
        .filter(|(_, tick)| {
            tick.iter()
                .any(|fb| matches!(fb, Feedback::EnemyFired { target: t, .. } if *t == target))
        })
        .map(|(at, _)| at)
        .collect()
}

#[test]
fn a_lifted_member_fires_at_its_effective_cadence() {
    let lifted = duel_feedback(duel_config(), &[Veteran, Novice], 250);
    let mut unlifted_config = duel_config();
    unlifted_config.enemy.lift_range = 0.0;
    let alone = duel_feedback(unlifted_config, &[Veteran, Novice], 250);

    let gaps = |ticks: &[usize]| -> Vec<usize> {
        ticks.windows(2).map(|pair| pair[1] - pair[0]).collect()
    };
    let lifted_gaps = gaps(&shot_ticks(&lifted, 1));
    let alone_gaps = gaps(&shot_ticks(&alone, 1));

    assert!(lifted_gaps.len() >= 3, "{lifted_gaps:?}");
    assert!(alone_gaps.len() >= 3, "{alone_gaps:?}");
    assert!(
        lifted_gaps.iter().all(|&gap| gap == 12),
        "an experienced cadence of 12: {lifted_gaps:?}"
    );
    assert!(
        alone_gaps.iter().all(|&gap| gap == 18),
        "a novice cadence of 18: {alone_gaps:?}"
    );
}

#[test]
fn a_lifted_member_fights_exactly_as_an_unlifted_member_of_its_effective_grade() {
    // A lifted rookie fights as a novice, so a fight with a novice standing alone from the
    // lift is the same fight, shot for shot and draw for draw.
    let mut no_lift = duel_config();
    no_lift.enemy.lift_range = 0.0;
    let lifted_rookie = duel_feedback(duel_config(), &[Experienced, Rookie], 200);
    let plain_novice = duel_feedback(no_lift.clone(), &[Experienced, Novice], 200);
    let plain_rookie = duel_feedback(no_lift, &[Experienced, Rookie], 200);

    assert!(
        shot_ticks(&plain_novice, 1).len() >= 3,
        "the member fires: {:?}",
        shot_ticks(&plain_novice, 1)
    );
    let hit_parts = |feedback: &[Vec<Feedback>]| -> Vec<(usize, BodyPart)> {
        feedback
            .iter()
            .enumerate()
            .flat_map(|(tick, fbs)| {
                fbs.iter().filter_map(move |fb| match fb {
                    Feedback::PlayerHit { part, .. } => Some((tick, *part)),
                    _ => None,
                })
            })
            .collect()
    };
    for target in [0, 1] {
        assert_eq!(
            shot_ticks(&lifted_rookie, target),
            shot_ticks(&plain_novice, target),
            "the shot ticks of member {target}"
        );
    }
    assert_eq!(hit_parts(&lifted_rookie), hit_parts(&plain_novice));
    assert_ne!(
        shot_ticks(&lifted_rookie, 1),
        shot_ticks(&plain_rookie, 1),
        "the lift changed the member's cadence, so the comparison above is not vacuous"
    );
}

#[test]
fn the_lift_draws_nothing_from_any_stream() {
    let mut lifted = group_sim(config(), &[], &[Veteran, Novice, Novice]);
    let mut unlifted = group_sim(lifting_to(0.0), &[], &[Veteran, Novice, Novice]);

    let lifted_feedback = tick_idle(&mut lifted, 60);
    let unlifted_feedback = tick_idle(&mut unlifted, 60);

    assert_eq!(
        effective(&lifted),
        [Some(Veteran), Some(Experienced), Some(Experienced)],
        "the lift was applied throughout"
    );
    assert_eq!(
        effective(&unlifted),
        [Some(Veteran), Some(Novice), Some(Novice)]
    );
    assert_eq!(lifted_feedback, unlifted_feedback);
    assert_eq!(lifted.rng, unlifted.rng);
    assert_eq!(lifted.group_rng, unlifted.group_rng);
    assert_eq!(lifted.player_rng, unlifted.player_rng);
}

#[test]
fn a_member_regains_the_lift_on_the_first_tick_it_is_back_in_range() {
    // The two novices converge on the waypoint, so the west one starts 2.4 m from the
    // leader east of the marker, out of a 2 m lift range, and closes to within it.
    let mut config = lifting_to(2.0);
    config.enemy.patrol_speed = 0.5;
    let mut sim = group_sim(config, &[], &[Novice, Veteran, Novice]);
    let eyes = |sim: &SearchlightSim| [eye_of(sim, 1), eye_of(sim, 2)];
    let mut before = eyes(&sim);
    let mut seen = Vec::new();

    for tick in 0..100 {
        sim.tick(&idle(), DT);

        // The lift pass measures where they stood when the tick began.
        let near = before[0].distance(before[1]);
        let expected = if near <= 2.0 { Experienced } else { Novice };
        if (near - 2.0).abs() > 1e-3 {
            assert_eq!(
                sim.enemy_effective(2),
                Some(expected),
                "tick {tick}, {near} m from the leader"
            );
            seen.push(expected);
        }
        before = eyes(&sim);
    }

    assert_eq!(seen.first(), Some(&Novice), "out of range at the start");
    assert_eq!(seen.last(), Some(&Experienced), "back in range at the end");
}

#[test]
fn a_forced_professional_group_lifts_nobody_and_is_led_by_its_lowest_id() {
    let mut sim = group_sim(config(), &[], &[Professional; 3]);

    sim.tick(&idle(), DT);

    assert_eq!(effective(&sim), [Some(Professional); 3]);
    assert_eq!(
        sim.groups
            .get(GroupId(0))
            .map(searchlight_rules::Group::leader),
        Some(MemberId(0))
    );
    assert_eq!(sim.enemy_lift(0), None);
}

#[test]
fn the_leader_down_callout_is_made_once_as_the_rest_of_the_group_dies() {
    let mut sim = group_sim(config(), &[], &[Veteran, Novice, Experienced, Novice]);
    sim.kill_enemy(0);
    sim.kill_enemy(1);
    let first = tick_idle(&mut sim, 1);
    sim.kill_enemy(2);
    let second = tick_idle(&mut sim, 1);
    let rest = tick_idle(&mut sim, 5);

    assert_eq!(callouts(&first).len(), 1, "{first:?}");
    assert!(second.contains(&Feedback::EnemyDied { target: 2 }));
    assert_eq!(
        callouts(&second),
        [],
        "the caller's own death calls nothing"
    );
    assert_eq!(callouts(&rest), []);
}
