use std::f32::consts::PI;

use moho_physics::CharacterCommand;

use crate::sim::*;
use crate::test_support::{
    DT, arena_with, mag, rifle_from, set_eye_above_centre, sim_with_groups, test_config,
};

const ROOKIES: [Grade; 3] = [Grade::Rookie; 3];
const EXPERIENCED: [Grade; 3] = [Grade::Experienced; 3];

/// Where the group of three stands in most scenes: ten metres north of the origin.
const GROUP_MARKER: Vec3 = Vec3::new(0.0, 0.0, 10.0);

/// Where a patrol route waypoint far behind the group faces it away from the south.
const BEHIND_GROUP: Vec3 = Vec3::new(0.0, 0.0, 25.0);

/// A rifle with no spread, an eye at head height, and enemies that stand where they are.
fn config() -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    set_eye_above_centre(&mut config, 0.72);
    config.enemy.patrol_speed = 0.5;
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

fn flat(a: Vec3, b: Vec3) -> f32 {
    Vec2::new(a.x - b.x, a.z - b.z).length()
}

fn brain_of(sim: &SearchlightSim, enemy: usize) -> Brain {
    sim.targets[sim.dummy_count + enemy]
        .enemy
        .expect("the target is an enemy")
        .brain
}

fn position_of(sim: &SearchlightSim, enemy: usize) -> Vec3 {
    sim.enemy_state(enemy)
        .unwrap_or_else(|| panic!("enemy {enemy} is not alive"))
        .position
}

fn is_patrolling(brain: Brain) -> bool {
    matches!(brain, Brain::Patrol { .. })
}

/// How far enemy `enemy` has to turn, in radians, to face the floor point `toward`.
fn facing_gap(sim: &SearchlightSim, enemy: usize, toward: Vec3) -> f32 {
    let state = sim
        .enemy_state(enemy)
        .unwrap_or_else(|| panic!("enemy {enemy} is not alive"));
    let wanted = (toward.x - state.position.x).atan2(toward.z - state.position.z);
    ((wanted - state.yaw + PI).rem_euclid(2.0 * PI) - PI).abs()
}

fn gaps_to(sim: &SearchlightSim, count: usize, toward: Vec3) -> Vec<f32> {
    (0..count)
        .map(|enemy| facing_gap(sim, enemy, toward))
        .collect()
}

/// Asserts enemy `enemy` is chasing `spot` and has turned at least half a radian toward it
/// since its gap was `before`.
fn assert_turned_toward(sim: &SearchlightSim, enemy: usize, spot: Vec3, before: f32) {
    let brain = brain_of(sim, enemy);
    let after = facing_gap(sim, enemy, spot);
    assert!(
        matches!(brain, Brain::Chase { last_seen, .. } if flat(last_seen, spot) < 1.0),
        "enemy {enemy} should chase {spot:?}: {brain:?}"
    );
    assert!(
        after < before - 0.5,
        "enemy {enemy} faced {before} rad off {spot:?} and now {after}"
    );
}

/// Ticks `sim` once with `first` and then `ticks - 1` times with `rest`; returns all the
/// feedback, in order.
fn play(
    sim: &mut SearchlightSim,
    first: &SearchlightCommand,
    rest: &SearchlightCommand,
    ticks: usize,
) -> Vec<Feedback> {
    let mut all = Vec::new();
    for tick in 0..ticks {
        sim.tick(if tick == 0 { first } else { rest }, DT);
        all.extend(sim.drain_feedback());
    }
    all
}

fn hits(feedback: &[Feedback]) -> Vec<u16> {
    feedback
        .iter()
        .filter_map(|feedback| match feedback {
            Feedback::Hit { target, .. } => Some(*target),
            _ => None,
        })
        .collect()
}

fn enemy_shots(feedback: &[Feedback]) -> usize {
    feedback
        .iter()
        .filter(|feedback| matches!(feedback, Feedback::EnemyFired { .. }))
        .count()
}

/// A trigger pull with the player turned to pass `wide` metres to the -x side of the floor
/// point `at`.
fn aimed_past(sim: &SearchlightSim, at: Vec3, wide: f32) -> SearchlightCommand {
    let from = sim.player().position;
    let distance = flat(at, from);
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

/// A trigger pull with the player turned right round, away from everything north of him.
fn aimed_away(simple: bool) -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: PI,
            ..CharacterCommand::default()
        },
        fire: true,
        simple,
        ..SearchlightCommand::default()
    }
}

/// The player 28 m south of a group of `grades` that cannot see five metres and is well out
/// of earshot of him.
const FAR_PLAYER: Vec3 = Vec3::new(0.0, 0.0, -18.0);

fn far_sim(grades: &[Grade], seed: u64) -> SearchlightSim {
    let mut config = config();
    config.enemy.sight_range = 5.0;
    config.enemy.seed = seed;
    let arena = arena_with(&[], FAR_PLAYER, &[GROUP_MARKER], &[BEHIND_GROUP]);
    sim_with_groups(arena, config, &[(0, grades)])
}

/// The player at the origin, ten metres from a group that cannot see five metres.
fn near_sim(grades: &[Grade]) -> SearchlightSim {
    let mut config = config();
    config.enemy.sight_range = 5.0;
    let arena = arena_with(&[], Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
    sim_with_groups(arena, config, &[(0, grades)])
}

/// The player at the south-east, and a wall across the way to a group of three whose only
/// line of sight to him is a 0.5 m slit that one member, the one on the marker, looks
/// through. Without `slit` the wall is whole and nobody sees him.
const SLIT_PLAYER: Vec3 = Vec3::new(8.0, 0.0, 0.0);

/// A waypoint 1.5 m from the marker along the line to [`SLIT_PLAYER`]: the group faces it at
/// the start, so the member on the marker looks through the slit at the player.
const TOWARD_SLIT_PLAYER: Vec3 = Vec3::new(0.94, 0.0, 8.83);

fn slit_sim(slit: bool) -> SearchlightSim {
    slit_scene(slit, TOWARD_SLIT_PLAYER, 0.5)
}

/// The slit scene with the group facing `waypoint` at the start and patrolling at `speed`.
fn slit_scene(slit: bool, waypoint: Vec3, speed: f32) -> SearchlightSim {
    let mut config = config();
    config.enemy.patrol_speed = speed;
    let walls: Vec<(Vec3, Vec3)> = if slit {
        vec![
            (Vec3::new(-30.0, 0.0, 7.3), Vec3::new(1.83, 4.0, 7.5)),
            (Vec3::new(2.33, 0.0, 7.3), Vec3::new(6.5, 4.0, 7.5)),
        ]
    } else {
        vec![(Vec3::new(-30.0, 0.0, 7.3), Vec3::new(6.5, 4.0, 7.5))]
    };
    let arena = arena_with(&walls, SLIT_PLAYER, &[GROUP_MARKER], &[waypoint]);
    sim_with_groups(arena, config, &[(0, &EXPERIENCED)])
}

#[test]
fn a_member_seeing_the_player_turns_the_other_two_toward_the_player_within_a_second() {
    let mut sim = slit_sim(true);
    let mut walled = slit_sim(false);
    let on_the_marker = position_of(&sim, 0);
    let mut engaged_ever = [false; 3];

    for _ in 0..60 {
        sim.tick(&god(), DT);
        walled.tick(&god(), DT);
        for (member, engaged) in engaged_ever.iter_mut().enumerate() {
            *engaged |= matches!(brain_of(&sim, member), Brain::Engage { .. });
        }
    }

    assert!(
        flat(on_the_marker, GROUP_MARKER) < 1e-3,
        "member 0 stands on the marker, the one that can see through the slit: {on_the_marker:?}"
    );
    for (member, &engaged) in engaged_ever.iter().enumerate().skip(1) {
        // The group faces the player already, so the others are told by their chase.
        let brain = brain_of(&sim, member);
        assert!(
            matches!(brain, Brain::Chase { last_seen, .. } if flat(last_seen, SLIT_PLAYER) < 1.0),
            "member {member} should chase the player: {brain:?}"
        );
        assert!(!engaged, "member {member} must not see the player itself");
    }
    for member in 0..3 {
        assert!(
            is_patrolling(brain_of(&walled, member)),
            "with the wall whole nobody sees the player, so nobody wakes: member {member}"
        );
    }
}

#[test]
fn a_member_with_the_player_behind_it_does_not_wake_its_group() {
    let mut behind = slit_scene(true, BEHIND_GROUP, 0.0);
    let mut facing = slit_scene(true, TOWARD_SLIT_PLAYER, 0.0);
    let mut behind_left_patrol = false;

    for _ in 0..60 {
        behind.tick(&god(), DT);
        facing.tick(&god(), DT);
        behind_left_patrol |= (0..3).any(|member| !is_patrolling(brain_of(&behind, member)));
    }

    assert!(
        !behind_left_patrol,
        "the member on the marker has a clear line to the player but faces away from him"
    );
    assert!(
        (0..3).all(|member| !is_patrolling(brain_of(&facing, member))),
        "the same scene with the group facing the player wakes it, so the line is clear"
    );
}

#[test]
fn an_alerted_member_out_of_sight_walks_to_the_last_seen_position() {
    let mut sim = slit_sim(true);
    let start: Vec<f32> = (0..3)
        .map(|member| flat(position_of(&sim, member), SLIT_PLAYER))
        .collect();

    // Once round the wall's end a member sees the player and engages, as a chase does, so
    // the chase toward the last seen position is checked on every tick it lasts.
    let mut chased_the_last_seen = [false; 3];
    for _ in 0..180 {
        sim.tick(&god(), DT);
        for (member, chased) in chased_the_last_seen.iter_mut().enumerate() {
            *chased |= matches!(
                brain_of(&sim, member),
                Brain::Chase { last_seen, .. } if flat(last_seen, SLIT_PLAYER) < 1.0
            );
        }
    }

    for (member, &was) in start.iter().enumerate().skip(1) {
        let now = flat(position_of(&sim, member), SLIT_PLAYER);
        assert!(
            now < was - 2.0,
            "member {member} was {was} m from the player and is {now} m"
        );
        assert!(
            chased_the_last_seen[member],
            "member {member} never chased the last seen position: {:?}",
            brain_of(&sim, member)
        );
    }
}

#[test]
fn a_non_lethal_hit_on_one_member_turns_the_other_two_within_a_second() {
    let mut sim = far_sim(&ROOKIES, 7);
    let mut quiet = far_sim(&ROOKIES, 7);
    let before = gaps_to(&sim, 3, FAR_PLAYER);
    let shot = aimed_past(&sim, GROUP_MARKER, 0.0);

    let feedback = play(&mut sim, &shot, &idle(), 60);
    play(&mut quiet, &idle(), &idle(), 60);

    let struck = hits(&feedback);
    assert_eq!(struck.len(), 1, "one round, one hit: {feedback:?}");
    let struck = usize::from(struck[0]);
    assert_eq!(sim.enemy_body(struck).map(Body::is_dead), Some(false));
    for member in (0..3).filter(|&member| member != struck) {
        assert_turned_toward(&sim, member, FAR_PLAYER, before[member]);
    }
    for member in 0..3 {
        assert!(
            is_patrolling(brain_of(&quiet, member)),
            "nothing happens to a group left alone: member {member}"
        );
    }
}

#[test]
fn near_misses_reaching_the_grade_count_turn_the_other_two_within_a_second() {
    // Member 0 is Experienced, which counts two near misses; the rookies count none.
    let grades = [Grade::Experienced, Grade::Rookie, Grade::Rookie];
    let mut once = far_sim(&grades, 7);
    let mut twice = far_sim(&grades, 7);
    let mut rookies = far_sim(&ROOKIES, 7);
    let before = gaps_to(&twice, 3, FAR_PLAYER);
    let shot = aimed_past(&twice, GROUP_MARKER, 0.6);
    // The first pull turns the player onto the bearing; the second fires along it unturned.
    let again = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };

    let mut feedback = Vec::new();
    for tick in 0..60 {
        let pull = |at: &[usize]| match tick {
            0 if at.contains(&0) => shot,
            _ if at.contains(&tick) => again,
            _ => idle(),
        };
        once.tick(&pull(&[0]), DT);
        twice.tick(&pull(&[0, 8]), DT);
        rookies.tick(&pull(&[0, 8]), DT);
        feedback.extend(twice.drain_feedback());
        feedback.extend(rookies.drain_feedback());
        once.drain_feedback();
    }

    assert!(hits(&feedback).is_empty(), "the rounds pass every body");
    for (member, &gap) in before.iter().enumerate().skip(1) {
        assert!(
            is_patrolling(brain_of(&once, member)),
            "one near miss is short of Experienced's two: member {member}"
        );
        assert_turned_toward(&twice, member, FAR_PLAYER, gap);
    }
    for member in 0..3 {
        assert!(
            is_patrolling(brain_of(&rookies, member)),
            "rookies never count near misses, so two shots wake nobody: member {member}"
        );
    }
}

#[test]
fn a_player_shot_within_hearing_range_turns_a_sleeping_group_toward_the_player() {
    for simple in [false, true] {
        let mut sim = near_sim(&EXPERIENCED);
        let mut quiet = near_sim(&EXPERIENCED);
        let before = gaps_to(&sim, 3, Vec3::ZERO);

        let feedback = play(&mut sim, &aimed_away(simple), &idle(), 60);
        play(&mut quiet, &idle(), &idle(), 60);

        assert!(
            hits(&feedback).is_empty(),
            "simple {simple}: the shot hits nothing"
        );
        for (member, &gap) in before.iter().enumerate() {
            assert_turned_toward(&sim, member, Vec3::ZERO, gap);
            assert!(
                is_patrolling(brain_of(&quiet, member)),
                "simple {simple}: a group nobody fires near stays asleep: member {member}"
            );
        }
    }
}

#[test]
fn a_shot_is_heard_through_a_wall_by_straight_line_distance() {
    let wall = [(Vec3::new(-30.0, 0.0, 4.0), Vec3::new(6.5, 4.0, 4.2))];
    let build = || {
        let mut config = config();
        config.enemy.sight_range = 5.0;
        let arena = arena_with(&wall, Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
        sim_with_groups(arena, config, &[(0, &EXPERIENCED)])
    };
    let mut sim = build();
    let mut quiet = build();
    let before = gaps_to(&sim, 3, Vec3::ZERO);

    play(&mut sim, &aimed_away(false), &idle(), 60);
    play(&mut quiet, &idle(), &idle(), 60);

    for (member, &gap) in before.iter().enumerate() {
        assert_turned_toward(&sim, member, Vec3::ZERO, gap);
        assert!(
            is_patrolling(brain_of(&quiet, member)),
            "without the shot the group sleeps on: member {member}"
        );
    }
}

/// Group A at the marker ten metres north of the player, who is in its sight, and group B
/// twenty-six metres north, out of the player's sight but within 20 m of A's members.
/// A faces the player and B faces away.
const AT_THE_FIGHT: Vec3 = Vec3::new(0.0, 0.0, 10.0);
const BEHIND_THE_FIGHT: Vec3 = Vec3::new(0.0, 0.0, 26.0);

fn two_group_sim(group_b: bool, aim_error: f32) -> SearchlightSim {
    let mut config = config();
    config.enemy.sight_range = 15.0;
    config.enemy.aim_error = aim_error;
    let route = [Vec3::new(0.0, 0.0, 6.0), Vec3::new(0.0, 0.0, 40.0)];
    let arena = arena_with(&[], Vec3::ZERO, &[AT_THE_FIGHT, BEHIND_THE_FIGHT], &route);
    if group_b {
        sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)])
    } else {
        sim_with_groups(arena, config, &[(0, &EXPERIENCED)])
    }
}

#[test]
fn an_enemy_shot_wakes_a_group_in_earshot_toward_the_shooter() {
    let mut sim = two_group_sim(true, 0.0);
    let before = gaps_to(&sim, 6, AT_THE_FIGHT);

    let feedback = play(&mut sim, &god(), &god(), 120);

    assert!(
        enemy_shots(&feedback) >= 3,
        "group A should be shooting at the player: {feedback:?}"
    );
    for (member, &gap) in before.iter().enumerate().skip(3) {
        let brain = brain_of(&sim, member);
        assert!(
            matches!(
                brain,
                Brain::Chase { last_seen, .. }
                    if flat(last_seen, AT_THE_FIGHT) < 2.5 && flat(last_seen, Vec3::ZERO) > 8.0
            ),
            "member {member} should head for the shooter, not the player: {brain:?}"
        );
        assert!(
            facing_gap(&sim, member, AT_THE_FIGHT) < gap - 0.5,
            "member {member} still faces away from the fight"
        );
    }
}

/// The player 20 m south of a group of three, which shoots back, and a second group
/// far north, out of earshot of every shot and out of sight.
const PLAYER_IN_THE_FIGHT: Vec3 = Vec3::new(0.0, 0.0, -20.0);
const NEAR_GROUP: Vec3 = Vec3::new(0.0, 0.0, -8.0);
const FAR_GROUP: Vec3 = Vec3::new(0.0, 0.0, 22.0);

#[test]
fn a_group_beyond_hearing_range_keeps_its_patrol_through_a_fight() {
    let mut config = config();
    config.enemy.patrol_speed = 0.0;
    let arena = arena_with(
        &[],
        PLAYER_IN_THE_FIGHT,
        &[NEAR_GROUP, FAR_GROUP],
        &[Vec3::new(0.0, 0.0, -14.0)],
    );
    let mut sim = sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)]);
    let shot = aimed_past(&sim, NEAR_GROUP, 0.0);
    let mut feedback = Vec::new();
    let mut far_patrolling = Vec::new();

    for tick in 0..180 {
        let mut command = if tick == 0 || tick == 8 { shot } else { idle() };
        command.god_mode = true;
        sim.tick(&command, DT);
        feedback.extend(sim.drain_feedback());
        far_patrolling.push((3..6).all(|member| is_patrolling(brain_of(&sim, member))));
    }

    assert!(!hits(&feedback).is_empty(), "the player hit the near group");
    assert!(
        enemy_shots(&feedback) >= 5,
        "the near group shot back: {feedback:?}"
    );
    assert!(
        far_patrolling.iter().all(|&patrolling| patrolling),
        "the far group left its patrol on tick {:?}",
        far_patrolling.iter().position(|&patrolling| !patrolling)
    );
}

/// Group A ten metres from the player, who is in its sight, and group B 25 m from him,
/// out of his sight but within 20 m of A. Enemies shoot only after `reaction` ticks.
fn sighting_sim(reaction: u32) -> SearchlightSim {
    let mut config = config();
    config.enemy.sight_range = 15.0;
    config.enemy.patrol_speed = 0.0;
    config.enemy.reaction_ticks = reaction;
    let arena = arena_with(
        &[],
        Vec3::ZERO,
        &[AT_THE_FIGHT, Vec3::new(0.0, 0.0, 25.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    );
    sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)])
}

#[test]
fn a_sighting_by_group_a_leaves_group_b_patrolling() {
    let mut silent = sighting_sim(100_000);
    let mut shooting = sighting_sim(3);
    let mut a_engaged = false;
    let mut b_left_patrol = false;

    for _ in 0..150 {
        silent.tick(&god(), DT);
        a_engaged |= (0..3).any(|member| matches!(brain_of(&silent, member), Brain::Engage { .. }));
        b_left_patrol |= (3..6).any(|member| !is_patrolling(brain_of(&silent, member)));
        shooting.tick(&god(), DT);
    }

    assert!(a_engaged, "group A sees the player and engages");
    assert!(!b_left_patrol, "group B woke although nobody fired");
    assert!(
        (3..6).all(|member| !is_patrolling(brain_of(&shooting, member))),
        "the same scene with A firing does wake B, so B's patrol above was a result"
    );
}

fn wake_ticks(seed: u64) -> [Option<usize>; 3] {
    let mut sim = far_sim(&ROOKIES, seed);
    let shot = aimed_past(&sim, GROUP_MARKER, 0.0);
    let mut woke = [None; 3];
    let quiet = idle();
    for tick in 0..120 {
        sim.tick(if tick == 0 { &shot } else { &quiet }, DT);
        for (member, at) in woke.iter_mut().enumerate() {
            if at.is_none() && matches!(brain_of(&sim, member), Brain::Chase { .. }) {
                *at = Some(tick);
            }
        }
    }
    woke
}

fn trace(seed: u64) -> Vec<(Vec<Brain>, Vec<Wake>)> {
    let mut sim = far_sim(&ROOKIES, seed);
    let shot = aimed_past(&sim, GROUP_MARKER, 0.0);
    let quiet = idle();
    (0..90)
        .map(|tick| {
            sim.tick(if tick == 0 { &shot } else { &quiet }, DT);
            let brains = (0..3).map(|member| brain_of(&sim, member)).collect();
            let wake = sim
                .groups
                .get(GroupId(0))
                .expect("the group stands")
                .wake
                .clone();
            (brains, wake)
        })
        .collect()
}

#[test]
fn the_same_seed_and_commands_wake_the_same_members_on_the_same_ticks() {
    let first = trace(7);
    let second = trace(7);
    let woke = wake_ticks(7);
    let across_seeds: Vec<[Option<usize>; 3]> = (1..=8).map(wake_ticks).collect();

    assert_eq!(first, second);
    assert_eq!(woke, wake_ticks(7));
    assert!(
        first
            .iter()
            .any(|(_, wake)| wake.iter().any(|w| matches!(w, Wake::WakingIn(_)))),
        "the scene wakes the group by a stagger"
    );
    assert!(
        across_seeds.windows(2).any(|pair| pair[0] != pair[1]),
        "the seed sets the delays: {across_seeds:?}"
    );
}

#[test]
fn adding_a_group_leaves_enemy_aim_spread_draws_unchanged() {
    let mut one = two_group_sim(false, 0.05);
    let mut two = two_group_sim(true, 0.05);

    play(&mut one, &god(), &god(), 100);
    play(&mut two, &god(), &god(), 100);

    let fresh_spread = SimRng::new(7, SPREAD_STREAM);
    let fresh_group = SimRng::new(7, StreamId::named("searchlight.group_tactics"));
    assert_ne!(one.rng, fresh_spread, "the enemies aimed and drew spread");
    assert_eq!(
        one.rng, two.rng,
        "the second group changed the spread draws"
    );
    assert_ne!(
        two.group_rng, fresh_group,
        "the second group drew its wake delays"
    );
    assert_ne!(one.group_rng, two.group_rng);
}

#[test]
fn a_group_with_too_few_clear_formation_points_spawns_nobody() {
    let closet = [
        (Vec3::new(-1.2, 0.0, 8.8), Vec3::new(-0.8, 3.0, 11.2)),
        (Vec3::new(0.8, 0.0, 8.8), Vec3::new(1.2, 3.0, 11.2)),
        (Vec3::new(-1.2, 0.0, 8.8), Vec3::new(1.2, 3.0, 9.2)),
        (Vec3::new(-1.2, 0.0, 10.8), Vec3::new(1.2, 3.0, 11.2)),
    ];
    let open = Vec3::new(12.0, 0.0, 10.0);
    let arena = arena_with(&closet, Vec3::ZERO, &[GROUP_MARKER, open], &[BEHIND_GROUP]);
    let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);

    let walled = sim.spawn_group(0, &[Grade::Experienced; 2]);
    let too_many = sim.spawn_group(1, &[Grade::Experienced; 10]);
    let after_failures = (sim.enemy_count(), sim.enemies_alive(), sim.groups.len());
    let open_group = sim.spawn_group(1, &[Grade::Experienced; 2]);

    assert_eq!(walled, Err(SpawnError::NoRoomForGroup { marker: 0 }));
    assert_eq!(
        too_many,
        Err(SpawnError::NoRoomForGroup { marker: 1 }),
        "the marker and its ring hold nine"
    );
    assert_eq!(
        after_failures,
        (0, 0, 0),
        "a refused group leaves nothing behind"
    );
    assert_eq!(open_group, Ok(()));
    assert_eq!(
        sim.groups
            .get(GroupId(0))
            .map(|group| group.members.clone()),
        Some(vec![MemberId(0), MemberId(1)]),
        "the refusals took no target numbers"
    );
}

#[test]
fn a_group_stands_its_first_member_on_the_marker_then_the_axis_points_then_the_diagonals() {
    let arena = arena_with(&[], Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
    let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);

    let spawned = sim.spawn_group(0, &[Grade::Experienced; 9]);

    assert_eq!(spawned, Ok(()));
    let offsets: Vec<Vec2> = (0..9)
        .map(|member| {
            let at = position_of(&sim, member);
            assert!((at.y - STAND_HEIGHT).abs() < 1e-3, "{at:?}");
            Vec2::new(at.x - GROUP_MARKER.x, at.z - GROUP_MARKER.z)
        })
        .collect();
    assert!(offsets[0].length() < 1e-3, "{:?}", offsets[0]);
    let mut axes: Vec<(i32, i32)> = offsets[1..5]
        .iter()
        .map(|offset| {
            assert!((offset.length() - 1.2).abs() < 1e-3, "{offset:?}");
            (
                (offset.x / 1.2).round() as i32,
                (offset.y / 1.2).round() as i32,
            )
        })
        .collect();
    axes.sort_unstable();
    assert_eq!(
        axes,
        [(-1, 0), (0, -1), (0, 1), (1, 0)],
        "the four axis points first"
    );
    let mut diagonals: Vec<(i32, i32)> = offsets[5..9]
        .iter()
        .map(|offset| {
            assert!((offset.length() - 1.2).abs() < 1e-3, "{offset:?}");
            assert!((offset.x.abs() - offset.y.abs()).abs() < 1e-3, "{offset:?}");
            (offset.x.signum() as i32, offset.y.signum() as i32)
        })
        .collect();
    diagonals.sort_unstable();
    assert_eq!(diagonals, [(-1, -1), (-1, 1), (1, -1), (1, 1)]);
    for a in 0..9 {
        for b in a + 1..9 {
            let apart = offsets[a].distance(offsets[b]);
            assert!(apart >= 0.81, "members {a} and {b} stand {apart} m apart");
        }
    }
    assert_eq!(
        sim.groups
            .get(GroupId(0))
            .map(|group| group.members.clone()),
        Some((0..9).map(MemberId).collect())
    );
}

#[test]
fn formation_points_within_two_hull_radii_of_a_living_character_are_skipped() {
    let ring = 1.2;
    let markers = [
        GROUP_MARKER,
        GROUP_MARKER + Vec3::new(ring, 0.0, 0.0),
        GROUP_MARKER + Vec3::new(-ring, 0.0, 0.0),
        GROUP_MARKER + Vec3::new(0.0, 0.0, ring),
    ];
    let crowded = || {
        let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);
        let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
        for marker in 1..4 {
            sim.spawn_enemy(marker, Grade::Experienced)
                .expect("the marker is free");
        }
        sim
    };
    let mut sim = crowded();
    let mut full = crowded();
    let mut too_many = crowded();

    let spawned = sim.spawn_group(0, &[Grade::Experienced; 2]);
    // The marker, the one axis point left and the four diagonals are clear: six places.
    let six = full.spawn_group(0, &[Grade::Experienced; 6]);
    let seven = too_many.spawn_group(0, &[Grade::Experienced; 7]);

    assert_eq!(spawned, Ok(()));
    let member = position_of(&sim, 4);
    assert!(
        flat(member, GROUP_MARKER + Vec3::new(0.0, 0.0, -ring)) < 1e-3,
        "the only axis point left is south of the marker: {member:?}"
    );
    assert_eq!(six, Ok(()), "six places are clear");
    assert_eq!(
        seven,
        Err(SpawnError::NoRoomForGroup { marker: 0 }),
        "a seventh has nowhere to stand"
    );
    assert_eq!(too_many.enemy_count(), 3, "the refusal spawned nobody");
}

#[test]
fn spawn_enemy_still_adds_a_group_of_one() {
    let mut arena = (*arena_with(
        &[],
        Vec3::ZERO,
        &[GROUP_MARKER, Vec3::new(5.0, 0.0, 10.0)],
        &[BEHIND_GROUP],
    ))
    .clone();
    arena.dummy_spawns = vec![Vec3::new(-8.0, 0.0, 4.0)];
    let mut sim = SearchlightSim::with_start(Arc::new(arena), config(), Start::Empty);

    sim.spawn_enemy(0, Grade::Experienced).expect("free");
    sim.spawn_enemy(1, Grade::Veteran).expect("free");

    assert_eq!(sim.groups.len(), 2);
    let members: Vec<Vec<MemberId>> = (0..2)
        .map(|group| {
            sim.groups
                .get(GroupId(group))
                .expect("a group per enemy")
                .members
                .clone()
        })
        .collect();
    assert_eq!(
        members,
        [vec![MemberId(1)], vec![MemberId(2)]],
        "target numbers, after the dummy"
    );
}

#[test]
fn enemies_that_start_on_the_markers_are_a_group_of_one_each() {
    let markers = [
        GROUP_MARKER,
        Vec3::new(5.0, 0.0, 10.0),
        Vec3::new(-5.0, 0.0, 10.0),
    ];
    let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);

    let sim = SearchlightSim::start(arena, config());

    assert_eq!(sim.groups.len(), 3);
    for group in 0..3 {
        assert_eq!(
            sim.groups
                .get(GroupId(group))
                .map(|group| group.members.clone()),
            Some(vec![MemberId(u16::try_from(group).expect("a few groups"))])
        );
    }
}

#[test]
fn a_killed_member_leaves_its_group_and_the_group_keeps_its_place() {
    let arena = arena_with(&[], Vec3::ZERO, &[GROUP_MARKER], &[BEHIND_GROUP]);
    let mut sim = sim_with_groups(arena, config(), &[(0, &EXPERIENCED)]);

    sim.kill_enemy(1);
    sim.tick(&god(), DT);
    let after_one = sim
        .groups
        .get(GroupId(0))
        .map(|group| group.members.clone());
    sim.kill_enemy(0);
    sim.kill_enemy(2);
    sim.tick(&god(), DT);

    assert_eq!(after_one, Some(vec![MemberId(0), MemberId(2)]));
    assert_eq!(sim.groups.len(), 1, "the emptied group stays where it is");
    assert_eq!(
        sim.groups
            .get(GroupId(0))
            .map(|group| group.members.is_empty()),
        Some(true)
    );
}

#[test]
fn a_restart_rebuilds_groups_and_the_group_stream() {
    let fresh_group = SimRng::new(7, StreamId::named("searchlight.group_tactics"));
    let mut sim = near_sim(&EXPERIENCED);
    play(&mut sim, &aimed_away(false), &idle(), 10);
    let drew = sim.group_rng != fresh_group;
    let before = sim.groups.len();
    sim.kill_player();
    sim.tick(&idle(), DT);

    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
        DT,
    );

    assert!(drew, "the shot woke the group by draws");
    assert_eq!(before, 1);
    assert_eq!(sim.groups.len(), 0, "an empty start restarts with no group");
    assert_eq!(sim.group_rng, fresh_group, "the stream starts over");
    assert_eq!(sim.spawn_group(0, &EXPERIENCED), Ok(()));
    assert_eq!(
        sim.groups
            .get(GroupId(0))
            .map(|group| group.members.clone()),
        Some(vec![MemberId(0), MemberId(1), MemberId(2)]),
        "target numbers start over too"
    );
}

#[test]
fn a_restart_of_an_at_markers_sim_rebuilds_a_group_of_one_per_marker() {
    let markers = [GROUP_MARKER, Vec3::new(5.0, 0.0, 10.0)];
    let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);
    let mut sim = SearchlightSim::start(arena, config());
    sim.kill_enemy(0);
    sim.tick(&idle(), DT);
    sim.kill_player();
    sim.tick(&idle(), DT);

    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
        DT,
    );

    assert_eq!(sim.groups.len(), 2);
    for group in 0..2 {
        assert_eq!(
            sim.groups
                .get(GroupId(group))
                .map(|group| group.members.len()),
            Some(1)
        );
    }
}

#[test]
fn a_group_wakes_toward_the_second_shot_after_a_first_one_out_of_earshot() {
    let first_spot = Vec3::new(0.0, 0.0, -20.0);
    let mut config = config();
    config.enemy.sight_range = 5.0;
    // The group stands where it is, so the walk up to it is the only change in range.
    config.enemy.patrol_speed = 0.0;
    let arena = arena_with(&[], first_spot, &[GROUP_MARKER], &[BEHIND_GROUP]);
    let mut sim = sim_with_groups(arena, config, &[(0, &EXPERIENCED)]);
    let mut left_patrol_early = false;

    for tick in 0..60 {
        let command = if tick == 0 { aimed_away(true) } else { idle() };
        sim.tick(&command, DT);
        left_patrol_early |= (0..3).any(|member| !is_patrolling(brain_of(&sim, member)));
    }
    let mut walked = 0;
    while flat(sim.player().position, GROUP_MARKER) > 14.0 && walked < 2000 {
        let turn_round = if walked == 0 { PI } else { 0.0 };
        sim.tick(
            &SearchlightCommand {
                movement: CharacterCommand {
                    forward: 1.0,
                    yaw_delta: turn_round,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            },
            DT,
        );
        walked += 1;
    }
    play(&mut sim, &idle(), &idle(), 30);
    let second_spot = sim.player().position;
    let asleep_before_the_second = (0..3).all(|member| is_patrolling(brain_of(&sim, member)));
    play(&mut sim, &aimed_away(true), &idle(), 90);

    assert!(!left_patrol_early, "a shot 30 m away woke the group");
    assert!(flat(second_spot, GROUP_MARKER) <= 15.0, "{second_spot:?}");
    assert!(asleep_before_the_second, "walking up woke the group");
    for member in 0..3 {
        let brain = brain_of(&sim, member);
        assert!(
            matches!(
                brain,
                Brain::Chase { last_seen, .. }
                    if flat(last_seen, second_spot) < 1.0 && flat(last_seen, first_spot) > 10.0
            ),
            "member {member} should chase the second shot at {second_spot:?}: {brain:?}"
        );
    }
}

#[test]
fn two_sleeping_groups_in_earshot_of_one_shot_both_wake_on_the_same_ticks_every_run() {
    let wake_ticks = || {
        let mut config = config();
        config.enemy.sight_range = 5.0;
        let markers = [
            GROUP_MARKER + Vec3::new(-4.0, 0.0, 0.0),
            GROUP_MARKER + Vec3::new(4.0, 0.0, 0.0),
        ];
        let arena = arena_with(&[], Vec3::ZERO, &markers, &[BEHIND_GROUP]);
        let mut sim = sim_with_groups(arena, config, &[(0, &EXPERIENCED), (1, &EXPERIENCED)]);
        let mut woke: [Option<usize>; 6] = [None; 6];
        for tick in 0..120 {
            let command = if tick == 0 { aimed_away(true) } else { idle() };
            sim.tick(&command, DT);
            for (member, at) in woke.iter_mut().enumerate() {
                if at.is_none() && !is_patrolling(brain_of(&sim, member)) {
                    *at = Some(tick);
                }
            }
        }
        woke
    };

    let first = wake_ticks();
    let second = wake_ticks();

    assert!(
        first.iter().all(Option::is_some),
        "every member of both groups wakes: {first:?}"
    );
    assert_eq!(first, second);
}

#[test]
fn a_group_still_stands_with_the_player_blocking_one_of_its_formation_points() {
    let player = GROUP_MARKER + Vec3::new(1.3, 0.0, 0.0);
    let arena = arena_with(&[], player, &[GROUP_MARKER], &[BEHIND_GROUP]);
    let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);

    let spawned = sim.spawn_group(0, &[Grade::Experienced; 3]);

    assert_eq!(spawned, Ok(()));
    assert_eq!(sim.enemy_count(), 3);
    let clearance = 2.0 * sim.character_body().standing.hull.radius;
    for member in 0..3 {
        let apart = flat(position_of(&sim, member), player);
        assert!(
            apart >= clearance,
            "member {member} stands {apart} m from the player, closer than {clearance}"
        );
    }
}
