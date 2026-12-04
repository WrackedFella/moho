use std::f32::consts::FRAC_PI_2;

use moho_physics::CharacterCommand;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{DT, test_config, world_with};

#[test]
fn max_speed_is_the_unleaned_walking_speed_even_while_leaning() {
    let config = test_config(rifle_with(5), vec![]);
    let walking_speed = config.move_settings.max_speed;
    let mut sim = open_sim();

    let at_rest = sim.max_speed();
    hold(&mut sim, &walking(Some(LeanSide::Left)), SETTLE_TICKS);
    let leaning = sim.max_speed();

    assert_eq!(walking_speed, 4.0, "the test tuning walks at 4 m/s");
    assert_eq!(at_rest, walking_speed);
    assert_eq!(leaning, walking_speed);
}

#[test]
fn holding_lean_left_settles_the_eye_0_35_m_left() {
    let mut sim = open_sim();

    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

    let offset = sim.player_eye() - standing_eye(&sim);
    assert!(
        offset.distance(Vec3::new(0.35, 0.0, 0.0)) < 1e-3,
        "left is +X at yaw 0: {offset:?}"
    );
    assert!((sim.player_lean().amount() + 1.0).abs() < 1e-4);
    let roll = sim.player_lean().roll(sim.lean_tuning());
    assert!(
        (roll + 12.0_f32.to_radians()).abs() < 1e-4,
        "rolled toward the left: {roll}"
    );
}

#[test]
fn holding_lean_right_settles_the_eye_0_35_m_right() {
    let mut sim = open_sim();

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let offset = sim.player_eye() - standing_eye(&sim);
    assert!(
        offset.distance(Vec3::new(-0.35, 0.0, 0.0)) < 1e-3,
        "right is -X at yaw 0: {offset:?}"
    );
    assert!((sim.player_lean().amount() - 1.0).abs() < 1e-4);
    let roll = sim.player_lean().roll(sim.lean_tuning());
    assert!(
        (roll - 12.0_f32.to_radians()).abs() < 1e-4,
        "rolled toward the right: {roll}"
    );
}

#[test]
fn a_lean_follows_the_players_facing() {
    let mut sim = open_sim();
    let turn_left = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: FRAC_PI_2,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&turn_left, DT);

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let offset = sim.player_eye() - standing_eye(&sim);
    assert!(
        offset.distance(Vec3::new(0.0, 0.0, 0.35)) < 1e-3,
        "facing +X, right is +Z: {offset:?}"
    );
}

#[test]
fn releasing_the_lean_returns_the_eye_to_standing() {
    let mut sim = open_sim();
    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
    assert!(
        (sim.player_lean().amount() + 1.0).abs() < 1e-4,
        "the lean never settled"
    );

    hold(&mut sim, &leaning(None), SETTLE_TICKS);

    assert!(sim.player_eye().distance(standing_eye(&sim)) < 1e-4);
    assert_eq!(sim.player_lean().amount(), 0.0);
    assert_eq!(sim.player_lean().roll(sim.lean_tuning()), 0.0);
}

#[test]
fn the_first_lean_tick_moves_the_eye_less_than_a_full_lean() {
    let mut sim = open_sim();

    sim.tick(&leaning(Some(LeanSide::Left)), DT);

    let sideways = sim.player_eye().x - standing_eye(&sim).x;
    assert!(sideways > 0.0, "the eye did not move left: {sideways}");
    assert!(sideways < 0.35 - 0.05, "the lean snapped: {sideways}");
    let amount = sim.player_lean().amount();
    assert!(amount < 0.0 && amount > -1.0, "{amount}");
}

#[test]
fn a_wall_0_15_m_beside_the_capsule_stops_the_lean_short_of_it() {
    const FACE: f32 = 0.45;
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let along_x = |near: f32, far: f32| (Vec3::new(near, 0.0, -5.0), Vec3::new(far, 4.0, 5.0));
    let along_z = |near: f32, far: f32| (Vec3::new(-5.0, 0.0, near), Vec3::new(5.0, 4.0, far));
    // Facing +X (yaw a quarter turn) the player's right is +Z and its left is -Z.
    let cases = [
        (LeanSide::Left, 0.0, along_x(FACE, FACE + 1.0)),
        (LeanSide::Right, 0.0, along_x(-FACE - 1.0, -FACE)),
        (LeanSide::Left, FRAC_PI_2, along_z(-FACE - 1.0, -FACE)),
        (LeanSide::Right, FRAC_PI_2, along_z(FACE, FACE + 1.0)),
    ];
    for (side, yaw, wall) in cases {
        let mut sim = SearchlightSim::new(
            world_with(&[floor, wall]),
            Vec3::ZERO,
            &[],
            test_config(rifle_with(5), vec![]),
        );
        let turn = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: yaw,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&turn, DT);

        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

        let out = sim.player_eye() - standing_eye(&sim);
        let sideways = out.length();
        assert!(
            sideways <= FACE - 0.15 + 1e-3,
            "{side:?} at yaw {yaw}: the eye is {sideways} m out, within 0.15 m of the wall at {FACE}"
        );
        let amount = sim.player_lean().amount().abs();
        assert!(
            amount < 1.0,
            "{side:?} at yaw {yaw}: a full lean against a wall"
        );
        assert!(
            (amount - (FACE - 0.15) / 0.35).abs() < 0.02,
            "{side:?} at yaw {yaw}: the lean should use all the room, got {amount}"
        );
    }
}

/// The 5 cm wall of the thin-cover tests: its near face is `THIN_FACE` m from the player's
/// centre line, so a full lean's eye (0.35 m out) clears it but the arm (about 0.7 m out)
/// reaches through it.
const THIN_FACE: f32 = 0.5;
const THIN_WALL: f32 = 0.05;

/// A sim on a floor with a 5 cm wall beside the player on `side` when the player faces
/// `yaw`, the player having turned to face that way.
fn sim_beside_thin_wall(side: LeanSide, yaw: f32) -> SearchlightSim {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let (near, far) = (THIN_FACE, THIN_FACE + THIN_WALL);
    // Facing +X (a quarter turn) the player's right is +Z and its left is -Z.
    let wall = match (side, yaw == 0.0) {
        (LeanSide::Left, true) => (Vec3::new(near, 0.0, -5.0), Vec3::new(far, 4.0, 5.0)),
        (LeanSide::Right, true) => (Vec3::new(-far, 0.0, -5.0), Vec3::new(-near, 4.0, 5.0)),
        (LeanSide::Left, false) => (Vec3::new(-5.0, 0.0, -far), Vec3::new(5.0, 4.0, -near)),
        (LeanSide::Right, false) => (Vec3::new(-5.0, 0.0, near), Vec3::new(5.0, 4.0, far)),
    };
    let mut sim = SearchlightSim::new(
        world_with(&[floor, wall]),
        Vec3::ZERO,
        &[],
        test_config(rifle_with(5), vec![]),
    );
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: yaw,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&turn, DT);
    sim
}

/// The world direction of `side` for a player facing `yaw`.
fn side_direction(side: LeanSide, yaw: f32) -> Vec3 {
    let left = Quat::from_rotation_y(yaw) * Vec3::X;
    match side {
        LeanSide::Left => left,
        LeanSide::Right => -left,
    }
}

#[test]
fn a_full_lean_toward_a_5_cm_wall_keeps_every_part_short_of_its_near_face() {
    for yaw in [0.0, FRAC_PI_2] {
        for side in [LeanSide::Left, LeanSide::Right] {
            let mut sim = sim_beside_thin_wall(side, yaw);

            hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

            let state = sim.player();
            let (position, facing) = (state.position, Quat::from_rotation_y(state.yaw));
            let toward = side_direction(side, yaw);
            for volume in sim.player_hit_volumes() {
                for corner in volume_corners(volume) {
                    let out = (facing * corner).dot(toward) + position.dot(toward);
                    assert!(
                        out <= THIN_FACE + 1e-3,
                        "{side:?} at yaw {yaw}: a corner of {:?} is {out} m out, past the \
                             wall's near face at {THIN_FACE}",
                        volume.tag
                    );
                }
            }
            let amount = sim.player_lean().amount().abs();
            assert!(
                amount > 0.1 && amount < 1.0,
                "{side:?} at yaw {yaw}: the lean should be shortened, not gone or full: {amount}"
            );
        }
    }
}

#[test]
fn a_shot_from_behind_a_5_cm_wall_at_the_leaned_arm_strikes_the_wall() {
    for side in [LeanSide::Left, LeanSide::Right] {
        let mut sim = sim_beside_thin_wall(side, 0.0);
        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
        let arm = match side {
            LeanSide::Left => BodyPart::LeftArm,
            LeanSide::Right => BodyPart::RightArm,
        };
        let aim = sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
        let toward = side_direction(side, 0.0);

        let strike = resolve_shot(
            &sim.world,
            ShotRay {
                origin: aim + toward * 1.0,
                direction: -toward,
                range: 5.0,
                ignore: None,
            },
        )
        .expect("the shot meets the wall or the arm");

        assert_eq!(
            strike.tag,
            SurfaceTag::World,
            "{side:?}: a shot at the leaned arm from behind the wall"
        );
    }
}

/// The volume for `part` among `volumes` in any order.
fn volume_of_slice(volumes: &[HitVolume], part: BodyPart) -> HitVolume {
    *volumes
        .iter()
        .find(|v| v.tag == SurfaceTag::Player(part).into())
        .expect("the player has a volume for every part")
}

#[test]
fn stepping_away_from_a_thin_wall_lets_the_lean_grow_back_to_full() {
    let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    let held_short = sim.player_lean().amount();
    let away = SearchlightCommand {
        movement: CharacterCommand {
            right: -1.0,
            ..CharacterCommand::default()
        },
        lean: Some(LeanSide::Right),
        ..SearchlightCommand::default()
    };

    hold(&mut sim, &away, 90);

    assert!(
        held_short > 0.1 && held_short < 0.9,
        "the thin wall should hold the lean short first: {held_short}"
    );
    assert!(
        sim.player().position.x > 1.0,
        "the player never stepped away: {:?}",
        sim.player().position
    );
    assert!(
        (sim.player_lean().amount() - 1.0).abs() < 1e-4,
        "the lean should grow back to full: {}",
        sim.player_lean().amount()
    );
}

use std::f32::consts::FRAC_PI_4;

/// A sim on a floor with `wall` beside the player, who has turned `yaw` radians.
fn sim_with_wall(wall: (Vec3, Vec3), yaw: f32) -> SearchlightSim {
    let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 30.0));
    let mut sim = SearchlightSim::new(
        world_with(&[floor, wall]),
        Vec3::ZERO,
        &[],
        test_config(rifle_with(5), vec![]),
    );
    let turn = SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: yaw,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    sim.tick(&turn, DT);
    sim
}

/// Every corner of every leaned volume of `sim`'s player, in the world.
fn leaned_corners(sim: &SearchlightSim) -> Vec<Vec3> {
    let state = sim.player();
    let facing = Quat::from_rotation_y(state.yaw);
    sim.player_hit_volumes()
        .iter()
        .flat_map(volume_corners)
        .map(|corner| state.position + facing * corner)
        .collect()
}

#[test]
fn a_diagonal_lean_toward_a_thin_wall_keeps_every_part_on_this_side_of_its_near_face() {
    // Facing a diagonal the player's right is (-1, 0, 1) / sqrt 2. The wall's near face is
    // the plane x = -0.424, 0.6 m out along that line and clear of the 0.405 m hull; the
    // wall is 5 cm thick across x.
    const NEAR_X: f32 = -0.424;
    let wall = (
        Vec3::new(NEAR_X - THIN_WALL, 0.0, -5.0),
        Vec3::new(NEAR_X, 4.0, 5.0),
    );
    let mut sim = sim_with_wall(wall, FRAC_PI_4);

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    for corner in leaned_corners(&sim) {
        assert!(
            corner.x >= NEAR_X - 1e-3,
            "a corner at {corner:?} is past the near face at x = {NEAR_X}"
        );
    }
    let amount = sim.player_lean().amount();
    assert!(amount > 0.1 && amount < 1.0, "{amount}");
}

#[test]
fn a_lean_toward_a_5_cm_wall_the_arm_would_end_inside_stops_short_of_its_near_face() {
    // The arm's upper outer corners travel 0.706 m on a full lean, so they would end inside
    // this wall, whose far face is 0.73 m out.
    const NEAR: f32 = 0.68;
    for side in [LeanSide::Left, LeanSide::Right] {
        let wall = match side {
            LeanSide::Left => (Vec3::new(NEAR, 0.0, -5.0), Vec3::new(NEAR + 0.05, 4.0, 5.0)),
            LeanSide::Right => (
                Vec3::new(-NEAR - 0.05, 0.0, -5.0),
                Vec3::new(-NEAR, 4.0, 5.0),
            ),
        };
        let mut sim = sim_with_wall(wall, 0.0);

        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

        let toward = side_direction(side, 0.0);
        for corner in leaned_corners(&sim) {
            let out = corner.dot(toward);
            assert!(
                out <= NEAR + 1e-3,
                "{side:?}: a corner at {corner:?} is {out} m out, past the near face at {NEAR}"
            );
        }
    }
}

#[test]
fn a_lean_toward_a_5_cm_post_stops_short_and_a_shot_from_behind_hits_the_post() {
    // The post is narrower in depth than the gap between the arm's corner rays (z = +-0.1),
    // so rays at the corners alone miss it.
    const NEAR: f32 = 0.52;
    for side in [LeanSide::Left, LeanSide::Right] {
        let post = match side {
            LeanSide::Left => (
                Vec3::new(NEAR, 0.0, -0.025),
                Vec3::new(NEAR + 0.05, 4.0, 0.025),
            ),
            LeanSide::Right => (
                Vec3::new(-NEAR - 0.05, 0.0, -0.025),
                Vec3::new(-NEAR, 4.0, 0.025),
            ),
        };
        let mut sim = sim_with_wall(post, 0.0);
        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
        let arm = match side {
            LeanSide::Left => BodyPart::LeftArm,
            LeanSide::Right => BodyPart::RightArm,
        };
        let toward = side_direction(side, 0.0);
        let mut aim = sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
        aim.z = sim.player().position.z;

        let strike = resolve_shot(
            &sim.world,
            ShotRay {
                origin: aim + toward * 1.0,
                direction: -toward,
                range: 5.0,
                ignore: None,
            },
        )
        .expect("the shot meets the post or the arm");

        assert_eq!(
            strike.tag,
            SurfaceTag::World,
            "{side:?}: a shot from behind the post at the leaned arm"
        );
        for corner in leaned_corners(&sim) {
            let out = corner.dot(toward);
            assert!(
                out <= NEAR + 1e-3,
                "{side:?}: a corner at {corner:?} is {out} m out, past the post's near face"
            );
        }
    }
}

/// The box from `near` to `near + depth` out toward `side`, spanning `ys` and `zs`.
fn box_toward(
    side: LeanSide,
    near: f32,
    depth: f32,
    ys: (f32, f32),
    zs: (f32, f32),
) -> (Vec3, Vec3) {
    match side {
        LeanSide::Left => (
            Vec3::new(near, ys.0, zs.0),
            Vec3::new(near + depth, ys.1, zs.1),
        ),
        LeanSide::Right => (
            Vec3::new(-near - depth, ys.0, zs.0),
            Vec3::new(-near, ys.1, zs.1),
        ),
    }
}

#[test]
fn a_lean_toward_a_20_cm_wall_stops_short_of_its_near_face() {
    // Thinner than THIN_WALL_MAX, so the arm ending inside it must read it as thin.
    const NEAR: f32 = 0.5;
    for side in [LeanSide::Left, LeanSide::Right] {
        let wall = box_toward(side, NEAR, 0.2, (0.0, 4.0), (-5.0, 5.0));
        let mut sim = sim_with_wall(wall, 0.0);

        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

        let toward = side_direction(side, 0.0);
        for corner in leaned_corners(&sim) {
            let out = corner.dot(toward);
            assert!(
                out <= NEAR + 1e-3,
                "{side:?}: a corner at {corner:?} is {out} m out, past the near face at {NEAR}"
            );
        }
    }
}

#[test]
fn a_lean_toward_a_5_cm_post_off_the_arms_centre_depth_stops_short_and_blocks_a_shot() {
    // The post sits between z = 0 and the arm's corners at z = 0.1, where only samples
    // spaced 4 cm or closer land on it.
    const NEAR: f32 = 0.52;
    const SHOT_Z: f32 = 0.07;
    for side in [LeanSide::Left, LeanSide::Right] {
        let post = box_toward(side, NEAR, 0.05, (0.0, 4.0), (0.045, 0.095));
        let mut sim = sim_with_wall(post, 0.0);
        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);
        let arm = match side {
            LeanSide::Left => BodyPart::LeftArm,
            LeanSide::Right => BodyPart::RightArm,
        };
        let toward = side_direction(side, 0.0);
        let mut aim = sim.player().position + volume_of_slice(sim.player_hit_volumes(), arm).offset;
        aim.z = sim.player().position.z + SHOT_Z;

        let strike = resolve_shot(
            &sim.world,
            ShotRay {
                origin: aim + toward * 1.0,
                direction: -toward,
                range: 5.0,
                ignore: None,
            },
        )
        .expect("the shot meets the post or the arm");

        assert_eq!(
            strike.tag,
            SurfaceTag::World,
            "{side:?}: a shot from behind the post at the leaned arm"
        );
        let amount = sim.player_lean().amount().abs();
        assert!(amount < 0.9, "{side:?}: the lean ran to {amount}");
    }
}

#[test]
fn a_lean_toward_a_5_cm_bar_between_sample_rows_stops_short() {
    // A bar 5 cm tall across the arm's height, off the arm's centre row, which only
    // samples spaced 4 cm or closer land on.
    const NEAR: f32 = 0.52;
    let bottom = STAND_HEIGHT + 0.08;
    for side in [LeanSide::Left, LeanSide::Right] {
        let bar = box_toward(side, NEAR, 0.05, (bottom, bottom + 0.05), (-5.0, 5.0));
        let mut sim = sim_with_wall(bar, 0.0);

        hold(&mut sim, &leaning(Some(side)), SETTLE_TICKS);

        let amount = sim.player_lean().amount().abs();
        assert!(amount < 0.9, "{side:?}: the lean ran to {amount}");
    }
}

#[test]
fn releasing_a_lean_while_strafing_into_a_thin_wall_keeps_every_part_short() {
    // The lean blends back from the side it is on, so that side is still checked once the
    // lean is released.
    const NEAR: f32 = 0.74;
    let wall = box_toward(LeanSide::Right, NEAR, 0.05, (0.0, 4.0), (-5.0, 5.0));
    let mut sim = sim_with_wall(wall, 0.0);
    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);
    let strafe = SearchlightCommand {
        movement: CharacterCommand {
            right: 1.0,
            ..CharacterCommand::default()
        },
        ..leaning(None)
    };
    let toward = side_direction(LeanSide::Right, 0.0);
    let mut deepest = f32::NEG_INFINITY;

    for _ in 0..SETTLE_TICKS {
        sim.tick(&strafe, DT);
        for corner in leaned_corners(&sim) {
            deepest = deepest.max(corner.dot(toward));
        }
    }

    assert!(
        deepest <= NEAR + 1e-3,
        "a corner reached {deepest} m out, past the near face at {NEAR}"
    );
}

#[test]
fn a_low_wall_just_under_the_thin_limit_met_at_an_angle_keeps_the_arm_inside_it() {
    // 29.5 cm thick, below the eye, met turned 0.25 rad: along the turned lean ray it reads
    // over THIN_WALL_MAX, but square to its face it is thin.
    const NEAR: f32 = 0.41;
    const DEPTH: f32 = 0.295;
    let wall = box_toward(LeanSide::Right, NEAR, DEPTH, (0.0, 1.45), (-5.0, 5.0));
    let mut sim = sim_with_wall(wall, 0.25);

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let far = -(NEAR + DEPTH);
    for corner in leaned_corners(&sim) {
        assert!(
            corner.x >= far + 1e-3,
            "a corner at {corner:?} is past the far face at x = {far}"
        );
    }
    let arm = sim.player().position
        + Quat::from_rotation_y(sim.player().yaw)
            * volume_of_slice(sim.player_hit_volumes(), BodyPart::RightArm).offset;
    let strike = resolve_shot(
        &sim.world,
        ShotRay {
            origin: Vec3::new(far - 1.0, arm.y, arm.z),
            direction: Vec3::X,
            range: 5.0,
            ignore: None,
        },
    )
    .expect("the shot meets the wall or the arm");
    assert_eq!(strike.tag, SurfaceTag::World, "a shot from behind the wall");
}

#[test]
fn a_thin_wall_on_the_right_does_not_shorten_a_lean_to_the_left() {
    let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);

    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);

    let amount = sim.player_lean().amount();
    assert!((amount + 1.0).abs() < 1e-3, "{amount}");
}

#[test]
fn a_thin_parapet_below_the_torso_does_not_shorten_the_lean() {
    let near = THIN_FACE;
    let parapet = (
        Vec3::new(-near - THIN_WALL, 0.0, -5.0),
        Vec3::new(-near, 0.7, 5.0),
    );
    // A fully right-leaned arm's lowest outer corner is 0.78 m up, so this clears it.
    let mut sim = sim_with_wall(parapet, 0.0);

    hold(&mut sim, &leaning(Some(LeanSide::Right)), SETTLE_TICKS);

    let amount = sim.player_lean().amount();
    assert!((amount - 1.0).abs() < 1e-3, "{amount}");
}

#[test]
fn switching_the_lean_from_the_open_side_to_a_thin_wall_stops_short_of_the_wall() {
    let mut sim = sim_beside_thin_wall(LeanSide::Right, 0.0);
    hold(&mut sim, &leaning(Some(LeanSide::Left)), SETTLE_TICKS);
    assert!(
        (sim.player_lean().amount() + 1.0).abs() < 1e-3,
        "the lean away from the wall never settled"
    );

    hold(&mut sim, &leaning(Some(LeanSide::Right)), 2 * SETTLE_TICKS);

    let amount = sim.player_lean().amount();
    assert!(amount > 0.1 && amount < 1.0, "{amount}");
    for corner in leaned_corners(&sim) {
        assert!(
            -corner.x <= THIN_FACE + 1e-3,
            "a corner at {corner:?} is past the near face {THIN_FACE} m out"
        );
    }
}
