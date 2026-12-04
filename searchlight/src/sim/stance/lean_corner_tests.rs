use std::f32::consts::FRAC_PI_2;

use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, arena_with, run_until_settled, test_config, world_with};

#[test]
fn walking_while_leaning_covers_less_ground_than_walking_upright() {
    let travelled = |side: Option<LeanSide>| {
        let mut sim = open_sim();
        hold(&mut sim, &walking(side), 60);
        sim.player().position.z
    };

    let upright = travelled(None);
    let leaning = travelled(Some(LeanSide::Left));

    assert!(upright > 1.0, "upright barely moved: {upright}");
    assert!(leaning > 0.5, "a lean should slow, not stop: {leaning}");
    assert!(
        leaning < upright * 0.75,
        "leaning {leaning} m vs upright {upright} m"
    );
}

/// A dummy on a 0.3 m plinth 8 m ahead whose torso, 0.4 m wide, spans both the upright
/// eye's line (x = 0) and the line of an eye leaned fully right (x = -0.35) at eye
/// height; with `corner`, a wall across the upright line that leaves the right-leaned
/// line open.
fn corner_sim(corner: bool) -> SearchlightSim {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let plinth = (Vec3::new(-1.0, 0.0, 7.0), Vec3::new(1.0, 0.3, 9.0));
    let wall = (Vec3::new(-0.2, 0.0, 3.0), Vec3::new(2.0, 4.0, 4.0));
    let boxes: Vec<_> = [Some(floor), Some(plinth), corner.then_some(wall)]
        .into_iter()
        .flatten()
        .collect();
    SearchlightSim::new(
        world_with(&boxes),
        Vec3::ZERO,
        &[Vec3::new(-0.175, 0.3, 8.0)],
        test_config(rifle_with(5), vec![]),
    )
}

/// Fires while holding `side` and ticks until the round has landed or ended; returns the
/// feedback of the shot.
fn fire_while(sim: &mut SearchlightSim, side: Option<LeanSide>) -> Vec<Feedback> {
    hold(sim, &leaning(side), SETTLE_TICKS);
    let shot = SearchlightCommand {
        fire: true,
        lean: side,
        ..SearchlightCommand::default()
    };
    run_until_settled(sim, &shot)
}

fn hit(feedback: &[Feedback]) -> bool {
    feedback
        .iter()
        .any(|fb| matches!(fb, Feedback::Hit { target: 0, .. }))
}

#[test]
fn without_the_corner_the_same_upright_shot_hits_the_dummy() {
    let mut upright = corner_sim(false);

    let feedback = fire_while(&mut upright, None);

    assert!(hit(&feedback), "the dummy should stand in the open line");
    assert!(upright.dummy_body(0).expect("a dummy").health() < 100);
}

#[test]
fn a_leaned_shot_hits_a_dummy_visible_only_past_the_corner() {
    let mut upright = corner_sim(true);
    let mut leaned = corner_sim(true);

    let upright_feedback = fire_while(&mut upright, None);
    let leaned_feedback = fire_while(&mut leaned, Some(LeanSide::Right));

    assert!(
        !hit(&upright_feedback),
        "the corner should cover the upright eye"
    );
    assert_eq!(upright.dummy_body(0).expect("a dummy").health(), 100);
    assert!(hit(&leaned_feedback), "the leaned eye sees past the corner");
    assert!(leaned.dummy_body(0).expect("a dummy").health() < 100);
}

#[test]
fn restart_stands_the_player_upright() {
    let mut sim = open_sim();
    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
    assert!(
        sim.player_lean().amount() < -0.99,
        "the lean never settled before the restart"
    );
    sim.kill_player();

    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
        DT,
    );

    assert_eq!(sim.player_lean().amount(), 0.0);
    assert!(sim.player_eye().distance(standing_eye(&sim)) < 1e-4);
}

#[test]
fn sidestepping_into_a_wall_while_leaned_pulls_the_lean_in() {
    const FACE: f32 = -1.5;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let wall = (Vec3::new(FACE - 1.0, 0.0, -5.0), Vec3::new(FACE, 4.0, 5.0));
    let mut sim = SearchlightSim::new(
        world_with(&[floor, wall]),
        Vec3::ZERO,
        &[],
        test_config(rifle_with(5), vec![]),
    );
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    assert!((sim.player_lean().amount() - 1.0).abs() < 1e-4);
    let sidestep = SearchlightCommand {
        movement: CharacterCommand {
            right: 1.0,
            ..CharacterCommand::default()
        },
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };

    for tick in 0..400 {
        sim.tick(&sidestep, DT);

        let gap = sim.player_eye().x - FACE;
        assert!(
            gap >= 0.15 - 1e-3,
            "tick {tick}: the eye is {gap} m from the wall"
        );
    }

    assert!(
        sim.player().position.x < -0.8,
        "the player never reached the wall: {:?}",
        sim.player().position
    );
    assert!(
        sim.player_lean().amount() < 1.0,
        "still a full lean against the wall"
    );
}

#[test]
fn a_shot_on_the_first_lean_tick_leaves_from_the_part_leaned_eye() {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let plinth = (Vec3::new(-1.0, 0.0, 7.0), Vec3::new(1.0, 0.3, 9.0));
    // Its edge at x = -0.01 blocks the upright line (x = 0) but not an eye already 0.023 m
    // to the right, which is where the first lean tick puts it.
    let wall = (Vec3::new(-0.01, 0.0, 3.0), Vec3::new(2.0, 4.0, 4.0));
    let mut sim = SearchlightSim::new(
        world_with(&[floor, plinth, wall]),
        Vec3::ZERO,
        &[Vec3::new(-0.175, 0.3, 8.0)],
        test_config(rifle_with(5), vec![]),
    );
    let shot = SearchlightCommand {
        fire: true,
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };

    sim.tick(&shot, DT);

    let sideways = standing_eye(&sim).x - sim.player_eye().x;
    assert!(
        sideways > 0.01 + 1e-3 && sideways < 0.05,
        "the first tick should lean a little: {sideways}"
    );
    let mut feedback = sim.drain_feedback();
    feedback.extend(run_until_settled(&mut sim, &idle()));
    assert!(
        hit(&feedback),
        "the shot should leave from the eye as leaned that tick"
    );
}

/// Where the player's `part` centre stands upright, in the body frame around the capsule
/// centre.
fn upright_centre(part: BodyPart) -> Vec3 {
    player_hit_volumes()
        .into_iter()
        .find(|v| v.tag == SurfaceTag::Player(part).into())
        .expect("the player has a volume for every part")
        .offset
}

/// Where the player's `part` centre sits when fully leaning `side`, in the body frame
/// (right is -X): head, torso and arms roll 12 degrees about the hips (0.10 m below the
/// capsule centre) and slide so the head centre is 0.35 m toward `side`; the legs stay.
fn leaned_centre(part: BodyPart, side: LeanSide) -> Vec3 {
    let sign = match side {
        LeanSide::Right => 1.0,
        LeanSide::Left => -1.0,
    };
    let hip = Vec3::new(0.0, -0.10, 0.0);
    let roll = Quat::from_rotation_z(sign * 12.0_f32.to_radians());
    let rolled = |point: Vec3| hip + roll * (point - hip);
    if matches!(part, BodyPart::LeftLeg | BodyPart::RightLeg) {
        return upright_centre(part);
    }
    let slide = -sign * 0.35 - rolled(upright_centre(BodyPart::Head)).x;
    rolled(upright_centre(part)) + Vec3::new(slide, 0.0, 0.0)
}

/// A sim on open ground whose player has turned `yaw` radians and settled a full lean to
/// `side`.
fn leaned_player(yaw: f32, side: LeanSide) -> SearchlightSim {
    let mut sim = open_sim();
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: yaw,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&turn, DT);
    hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
    assert!(
        (sim.player_lean().amount().abs() - 1.0).abs() < 1e-4,
        "the lean never settled"
    );
    sim
}

#[test]
fn a_ray_at_the_leaned_part_hits_it() {
    let cases = [
        (LeanSide::Left, BodyPart::Head),
        (LeanSide::Left, BodyPart::LeftArm),
        (LeanSide::Right, BodyPart::Head),
        (LeanSide::Right, BodyPart::RightArm),
    ];
    for yaw in [0.0, FRAC_PI_2] {
        for (side, part) in cases {
            let sim = leaned_player(yaw, side);

            let struck = struck_at(&sim, leaned_centre(part, side));

            assert_eq!(
                struck,
                Some(SurfaceTag::Player(part)),
                "leaning {side:?} at yaw {yaw}: a ray at the {part:?}"
            );
        }
    }
}

#[test]
fn legs_stay_at_the_standing_position_while_leaning() {
    for yaw in [0.0, FRAC_PI_2] {
        let sim = leaned_player(yaw, LeanSide::Right);

        let head = struck_at(&sim, leaned_centre(BodyPart::Head, LeanSide::Right));
        // 0.05 m below the torso's bottom: legs that rolled with the upper body would be
        // about 0.17 m off here.
        let legs = [0.12, -0.12].map(|x| struck_at(&sim, Vec3::new(x, -0.15, 0.0)));

        assert_eq!(
            head,
            Some(SurfaceTag::Player(BodyPart::Head)),
            "yaw {yaw}: the head did not follow the lean"
        );
        assert_eq!(
            legs,
            [
                Some(SurfaceTag::Player(BodyPart::LeftLeg)),
                Some(SurfaceTag::Player(BodyPart::RightLeg)),
            ],
            "yaw {yaw}: rays at the tops of the standing legs"
        );
    }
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

#[test]
fn restarting_while_leaning_stands_the_hit_volumes_upright() {
    let mut sim = leaned_player(0.0, LeanSide::Right);
    sim.kill_player();

    sim.tick(
        &SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        },
        DT,
    );

    assert_eq!(sim.player_lean().amount(), 0.0);
    assert_eq!(
        struck_at(&sim, upright_centre(BodyPart::Head)),
        Some(SurfaceTag::Player(BodyPart::Head)),
        "a ray at the upright head"
    );
    assert_eq!(
        struck_at(&sim, leaned_centre(BodyPart::Head, LeanSide::Right)),
        None,
        "a ray where the leaned head was"
    );
}

/// Where the player's `part` centre sits leaning `amount` of a full lean to the right
/// (negative leans left), in the body frame.
fn leaned_centre_by(part: BodyPart, amount: f32) -> Vec3 {
    let hip = Vec3::new(0.0, -0.10, 0.0);
    let roll = Quat::from_rotation_z(amount * 12.0_f32.to_radians());
    let rolled = |point: Vec3| hip + roll * (point - hip);
    let slide = -amount * 0.35 - rolled(upright_centre(BodyPart::Head)).x;
    rolled(upright_centre(part)) + Vec3::new(slide, 0.0, 0.0)
}

#[test]
fn a_partial_lean_holds_the_hit_volumes_at_that_amount() {
    const FACE: f32 = 0.45;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let wall = (
        Vec3::new(-FACE - 1.0, 0.0, -5.0),
        Vec3::new(-FACE, 4.0, 5.0),
    );
    let mut sim = SearchlightSim::new(
        world_with(&[floor, wall]),
        Vec3::ZERO,
        &[],
        test_config(rifle_with(5), vec![]),
    );
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    let amount = sim.player_lean().amount();
    assert!(
        (amount - (FACE - 0.15) / 0.35).abs() < 0.02,
        "the wall should hold the lean part way, got {amount}"
    );

    let partial = struck_at(&sim, leaned_centre_by(BodyPart::Head, amount));
    let mut full = leaned_centre_by(BodyPart::Head, 1.0);
    // Inside the head of a full lean, 0.02 m clear of the head of this one.
    full.x -= 0.09;
    let beyond = struck_at(&sim, full);

    assert_eq!(partial, Some(SurfaceTag::Player(BodyPart::Head)));
    assert_ne!(beyond, Some(SurfaceTag::Player(BodyPart::Head)));
}

#[test]
fn a_ray_at_the_head_as_leaned_last_tick_hits_it_throughout_the_blend() {
    let mut sim = open_sim();
    let mut previous = sim.player_lean().amount();

    for tick in 0..SETTLE_TICKS {
        sim.tick(&leaning(Some(LeanSide::Right)), DT);

        let struck = struck_at(&sim, leaned_centre_by(BodyPart::Head, previous));
        assert_eq!(
            struck,
            Some(SurfaceTag::Player(BodyPart::Head)),
            "tick {tick}: a ray at the head as leaned {previous} after the tick before"
        );
        previous = sim.player_lean().amount();
    }
}

/// The player's six volumes leaning `amount` of a full lean (right positive), in the body
/// frame.
fn volumes_leaning(amount: f32, tuning: &LeanTuning) -> [HitVolume; 6] {
    let side = if amount < 0.0 {
        LeanSide::Left
    } else {
        LeanSide::Right
    };
    let lean = Lean::default().step(
        Some(side),
        LeanReach::FULL,
        amount.abs() * tuning.blend_seconds,
        tuning,
    );
    lean_volumes(&player_hit_volumes(), lean, tuning)
}

/// A sim on open ground whose player has turned `yaw` radians and is leaning `side` about
/// halfway, with the amount a tick before the last (its hit volumes stand a step further
/// on, which moves the hip band by millimetres).
fn half_leaned_player(yaw: f32, side: LeanSide) -> (SearchlightSim, f32) {
    let mut sim = open_sim();
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: yaw,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&turn, DT);
    let mut previous = sim.player_lean().amount();
    for _ in 0..SETTLE_TICKS {
        sim.tick(&leaning(Some(side)), DT);
        let now = sim.player_lean().amount();
        if now.abs() >= 0.5 {
            assert!(previous.abs() > 0.4, "not about half: {previous}");
            return (sim, previous);
        }
        previous = now;
    }
    panic!("the lean never reached half");
}

/// Ray targets at the centre line of the leg on the side away from a lean to `side`, 5 cm
/// above the leg tops, in the body frame.
fn far_hip(side: LeanSide) -> Vec3 {
    let x = match side {
        LeanSide::Right => 0.12,
        LeanSide::Left => -0.12,
    };
    Vec3::new(x, -0.05, 0.0)
}

#[test]
fn a_shot_at_the_far_hip_of_a_leaning_player_hits_the_torso() {
    for yaw in [0.0, FRAC_PI_2] {
        for side in [LeanSide::Right, LeanSide::Left] {
            let sim = leaned_player(yaw, side);

            let struck = struck_at(&sim, far_hip(side));

            assert_eq!(
                struck,
                Some(SurfaceTag::Player(BodyPart::Torso)),
                "leaning {side:?} at yaw {yaw}: a shot at the far hip"
            );
        }
    }
}

#[test]
fn level_shots_across_a_leaning_players_hips_all_hit_a_part() {
    for yaw in [0.0, FRAC_PI_2] {
        for side in [LeanSide::Right, LeanSide::Left] {
            for full in [false, true] {
                let (sim, amount) = if full {
                    let sim = leaned_player(yaw, side);
                    let amount = sim.player_lean().amount();
                    (sim, amount)
                } else {
                    half_leaned_player(yaw, side)
                };
                let (_, top) = hip_band(&volumes_leaning(amount, sim.lean_tuning()));
                let legs_top = -0.10;
                let mut misses = Vec::new();

                for column in 0..44 {
                    let x = -0.215 + 0.01 * column as f32;
                    let mut y = legs_top + 0.005;
                    while y < top - 0.005 {
                        let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                        if !matches!(struck, Some(SurfaceTag::Player(_))) {
                            misses.push((x, y, struck));
                        }
                        y += 0.01;
                    }
                }

                assert!(
                    misses.is_empty(),
                    "yaw {yaw}, {side:?}, full {full}, amount {amount}: {} shots passed \
                         through, first {:?}",
                    misses.len(),
                    misses.first()
                );
            }
        }
    }
}

#[test]
fn an_upright_player_has_exactly_the_six_part_volumes() {
    // The notch beside each hip, between the torso's side and the leg's outer edge below
    // the arm: only a hip piece present while upright would fill it.
    let notches = [0.21, -0.21].map(|x| Vec3::new(x, -0.075, 0.0));
    for yaw in [0.0, FRAC_PI_2] {
        let mut sim = open_sim();
        sim.tick(
            &SearchlightCommand {
                movement: CharacterCommand {
                    yaw_delta: yaw,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            },
            DT,
        );

        let at_parts = BodyPart::ALL.map(|part| struck_at(&sim, upright_centre(part)));
        let at_notches = notches.map(|notch| struck_at(&sim, notch));

        assert_eq!(
            at_parts,
            BodyPart::ALL.map(|part| Some(SurfaceTag::Player(part))),
            "yaw {yaw}: a shot at the centre of each part"
        );
        assert_eq!(
            at_notches,
            [None, None],
            "yaw {yaw}: the notches beside the hips"
        );
    }
}

#[test]
fn releasing_the_lean_leaves_the_six_upright_volumes() {
    for side in [LeanSide::Right, LeanSide::Left] {
        let mut sim = leaned_player(0.0, side);
        let while_leaning = struck_at(&sim, far_hip(side));

        hold(&mut sim, &leaning(None), SETTLE_TICKS);

        assert_eq!(sim.player_lean().amount(), 0.0, "the lean never released");
        assert_eq!(
            while_leaning,
            Some(SurfaceTag::Player(BodyPart::Torso)),
            "{side:?}: the hip piece was there while leaning"
        );
        let notch = struck_at(&sim, Vec3::new(far_hip(side).x * 1.75, -0.075, 0.0));
        assert_eq!(
            notch, None,
            "{side:?}: the notch beside the hip once upright"
        );
    }
}

#[test]
fn a_shot_at_a_leaning_players_leg_top_still_hits_the_leg() {
    // 1 cm under the leg tops, where the piece reaches down beside the legs but a shot from
    // the front meets the leg first.
    let legs = [(0.12, BodyPart::LeftLeg), (-0.12, BodyPart::RightLeg)];
    for yaw in [0.0, FRAC_PI_2] {
        for side in [LeanSide::Right, LeanSide::Left] {
            let sim = leaned_player(yaw, side);

            for (x, leg) in legs {
                let struck = struck_at(&sim, Vec3::new(x, -0.11, 0.0));

                assert_eq!(
                    struck,
                    Some(SurfaceTag::Player(leg)),
                    "leaning {side:?} at yaw {yaw}: a shot at the top of the {leg:?}"
                );
            }
        }
    }
}

#[test]
fn level_shots_across_the_hips_all_hit_a_part_while_the_lean_is_released() {
    for side in [LeanSide::Right, LeanSide::Left] {
        let mut sim = leaned_player(0.0, side);
        let mut previous = sim.player_lean().amount();
        let mut now = previous;
        while now.abs() > 0.5 {
            previous = now;
            sim.tick(&leaning(None), DT);
            now = sim.player_lean().amount();
        }
        // The world holds the lean of one of the two ticks (which one is the physics
        // world's business); a shot inside the band of both must hit either way.
        let (_, top_before) = hip_band(&volumes_leaning(previous, sim.lean_tuning()));
        let (_, top_now) = hip_band(&volumes_leaning(now, sim.lean_tuning()));
        let top = top_before.min(top_now);
        let mut misses = Vec::new();

        for column in 0..88 {
            let x = -0.2175 + 0.005 * column as f32;
            let mut y = -0.10 + 0.0005;
            while y < top - 0.0005 {
                let struck = struck_at(&sim, Vec3::new(x, y, 0.0));
                if !matches!(struck, Some(SurfaceTag::Player(_))) {
                    misses.push((x, y, struck));
                }
                y += 0.001;
            }
        }

        assert!(
            misses.is_empty(),
            "{side:?}, released from {previous} to {now}: {} shots passed through, \
                 first {:?}, last {:?}",
            misses.len(),
            misses.first(),
            misses.last()
        );
    }
}

/// An open-ground sim with a ball dropped high overhead, so it falls through every tick.
fn sim_with_a_falling_ball() -> (SearchlightSim, moho_physics::LooseId) {
    let mut sim = open_sim();
    let mut spawn =
        moho_physics::LooseSpawn::new(moho_physics::LooseShape::Sphere { radius: 0.2 }, 1.0);
    spawn.position = Vec3::new(4.0, 50.0, 4.0);
    let ball = sim.world.spawn_loose(&spawn);
    (sim, ball)
}

/// Everything the world holds that moves, as `sim` has it now.
fn dynamic_state(
    sim: &SearchlightSim,
    ball: moho_physics::LooseId,
) -> (
    CharacterState,
    moho_physics::LooseState,
    moho_physics::LoosePoses,
) {
    (
        sim.player(),
        sim.world.loose(ball).expect("the ball is in the world"),
        sim.world
            .loose_poses(ball)
            .expect("the ball is in the world"),
    )
}

#[test]
fn starting_and_ending_a_lean_advance_the_world_no_extra_tick() {
    for side in [LeanSide::Right, LeanSide::Left] {
        let (mut leaner, ball) = sim_with_a_falling_ball();
        let (mut stander, _) = sim_with_a_falling_ball();
        // The lean starts on tick 0 and, after 10 ticks held, ends once the blend is back
        // at upright.
        let mut ticks = 0;
        let mut ended = false;
        let mut started_or_ended_ticks = 0;

        while ticks < 60 {
            let want = if ticks < 10 { Some(side) } else { None };
            let before = leaner.player_lean().amount();
            leaner.tick(&leaning(want), DT);
            stander.tick(&idle(), DT);
            ticks += 1;
            let after = leaner.player_lean().amount();
            if (before == 0.0) != (after == 0.0) {
                started_or_ended_ticks += 1;
                ended |= after == 0.0;
            }

            assert_eq!(
                dynamic_state(&leaner, ball),
                dynamic_state(&stander, ball),
                "{side:?}, tick {ticks}: lean {before} -> {after}"
            );
        }

        assert!(ended, "{side:?}: the lean never came back to upright");
        assert_eq!(started_or_ended_ticks, 2, "{side:?}: one start and one end");
    }
}

proptest::proptest! {
    #[test]
    fn the_hip_piece_covers_every_point_between_the_legs_and_the_leaned_upper_body(
        amount in -1.0f32..=1.0,
        across in -1.0f32..=1.0,
        up in 0.0f32..=1.0,
        depth in -1.0f32..=1.0,
    ) {
        let tuning = test_config(rifle_with(5), vec![]).lean;
        let volumes = volumes_leaning(amount, &tuning);
        let (low, high) = hip_band(&volumes);
        let point = Vec3::new(across * 0.22, low + up * (high - low), depth * 0.09);

        let piece = hip_piece(&volumes);
        let local = piece.rotation.inverse() * (point - piece.offset);

        proptest::prop_assert_eq!(piece.tag, SurfaceTag::Player(BodyPart::Torso).into());
        proptest::prop_assert!(
            local.abs().cmple(piece.half_extents + Vec3::splat(1e-4)).all(),
            "amount {amount}: {point:?} is outside the piece {piece:?}"
        );
    }
}

#[test]
fn the_hip_piece_follows_legs_that_are_rotated() {
    let mut volumes = player_hit_volumes();
    for part in [BodyPart::LeftLeg, BodyPart::RightLeg] {
        let slot = BodyPart::ALL
            .iter()
            .position(|&p| p == part)
            .expect("BodyPart::ALL lists every part");
        volumes[slot].rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
    }
    let legs = [
        volume_of(&volumes, BodyPart::LeftLeg),
        volume_of(&volumes, BodyPart::RightLeg),
    ];
    let corners = |leg: HitVolume| {
        let half = leg.half_extents;
        [-1.0_f32, 1.0]
            .into_iter()
            .flat_map(move |x| {
                [-1.0_f32, 1.0].into_iter().flat_map(move |y| {
                    [-1.0_f32, 1.0].into_iter().map(move |z| {
                        leg.offset + leg.rotation * Vec3::new(x * half.x, y * half.y, z * half.z)
                    })
                })
            })
            .collect::<Vec<_>>()
    };
    let top_of = |leg: HitVolume| corners(leg).iter().map(|c| c.y).fold(f32::MIN, f32::max);
    let thickness_of = |leg: HitVolume| {
        corners(leg)
            .iter()
            .map(|c| (c.z - leg.offset.z).abs())
            .fold(f32::MIN, f32::max)
    };
    let outer_left = legs
        .iter()
        .flat_map(|&leg| corners(leg))
        .map(|c| c.x)
        .fold(f32::MAX, f32::min);
    let outer_right = legs
        .iter()
        .flat_map(|&leg| corners(leg))
        .map(|c| c.x)
        .fold(f32::MIN, f32::max);
    let lowest_top = legs.iter().map(|&leg| top_of(leg)).fold(f32::MAX, f32::min);
    let thinnest = legs
        .iter()
        .map(|&leg| thickness_of(leg))
        .fold(f32::MAX, f32::min);
    let tolerance = 1e-4;

    let piece = hip_piece(&volumes);

    assert!(
        piece.offset.y - piece.half_extents.y <= lowest_top + tolerance,
        "the piece starts at {} but the rotated legs end at {lowest_top}: {piece:?}",
        piece.offset.y - piece.half_extents.y
    );
    assert!(
        piece.offset.x - piece.half_extents.x <= outer_left + tolerance
            && piece.offset.x + piece.half_extents.x >= outer_right - tolerance,
        "the piece does not span the legs' x edges {outer_left}..{outer_right}: {piece:?}"
    );
    assert!(
        piece.half_extents.z <= thinnest + tolerance,
        "the piece is {} deep but the legs are only {thinnest} thick: {piece:?}",
        piece.half_extents.z
    );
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
