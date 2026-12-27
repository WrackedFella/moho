//! The game says which way each elbow points, in the model's frame, per arm and per tick.
//! The hand stays on its target and the arm turns about the shoulder-to-hand line to put the
//! elbow on the asked side; with no direction the elbow keeps the clip's side. Everything runs
//! on the `walk` clip of the support humanoid: at tick 0 both arms lie straight along X; at
//! tick 60 the right arm is bent by the clip (shoulder, elbow and wrist in the XZ plane, the
//! elbow on the -Z side of the shoulder-to-hand line). Positions are within 1e-3 m and angles
//! within 1e-3 rad unless said.

use std::f32::consts::{FRAC_PI_2, PI};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{Animator, Arm, HandTarget, Pose};
use moho_level::{Model, load_model};
use proptest::prelude::*;
use tempfile::TempDir;

use super::{
    LEFT_DELTA, RIGHT_DELTA, TICK, TOLERANCE, anchored, angle_between, arms_for,
    assert_arm_bit_equal, assert_arm_lengths_kept, assert_meets, holding, length, load,
    near_shoulder, node_named, origin, pose_bits, rotation, walking,
};
use crate::support::humanoid::{HumanoidSpec, write_humanoid};

/// The angle in radians between `a` and `b`, exact near 0 and near pi.
fn gap(a: Vec3, b: Vec3) -> f32 {
    a.cross(b).length().atan2(a.dot(b))
}

/// The unit line from the shoulder to the hand (the wrist) of `arm` in `pose`.
fn along_of(pose: &Pose, arm: Arm) -> Vec3 {
    (origin(pose, arm.hand) - origin(pose, arm.upper)).normalize()
}

/// The unit part of the elbow's offset from the shoulder that is square to the shoulder-to-hand line.
fn side_of(pose: &Pose, arm: Arm) -> Vec3 {
    let along = along_of(pose, arm);
    let elbow = origin(pose, arm.lower) - origin(pose, arm.upper);
    (elbow - along * elbow.dot(along)).normalize()
}

/// The unit part of `direction` square to `along`.
fn square_part(direction: Vec3, along: Vec3) -> Vec3 {
    let unit = direction.normalize();
    (unit - along * unit.dot(along)).normalize()
}

/// The elbow's hinge axis in the frame of the upper arm and of the forearm.
fn hinge_in_bones(pose: &Pose, arm: Arm) -> [Vec3; 2] {
    let (shoulder, elbow, wrist) = (
        origin(pose, arm.upper),
        origin(pose, arm.lower),
        origin(pose, arm.hand),
    );
    let axis = (elbow - shoulder).cross(wrist - elbow).normalize();
    [
        rotation(pose, arm.upper).inverse() * axis,
        rotation(pose, arm.lower).inverse() * axis,
    ]
}

fn directed(base: &Animator, left: Option<Vec3>, right: Option<Vec3>) -> Animator {
    let mut directed = base.clone();
    directed.set_elbow_directions(left, right);
    directed
}

fn arm_bits(pose: &Pose, arm: Arm) -> Vec<[u32; 12]> {
    let bits = pose_bits(pose);
    [arm.upper, arm.lower, arm.hand, arm.grip]
        .map(|node| bits[node])
        .to_vec()
}

fn assert_all_finite(pose: &Pose, what: &str) {
    for node in pose.nodes() {
        assert!(
            node.to_cols_array().iter().all(|v| v.is_finite()),
            "{what}: {node:?}"
        );
    }
}

/// A target on the chest meeting the grip of `arm` exactly where `clip` holds it.
fn own_grip(clip: &Pose, spine: usize, arm: Arm) -> HandTarget {
    anchored(clip, spine, clip.nodes()[arm.grip])
}

#[test]
fn each_elbow_points_the_way_the_game_says() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let left_goal = near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY);
    let right_goal = near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::from_rotation_z(0.3));
    let held = holding(
        &unheld,
        arms,
        Some(anchored(&clip, spine, left_goal)),
        Some(anchored(&clip, spine, right_goal)),
        1.0,
    );
    let cases = [
        (false, Vec3::NEG_Y, "left, down"),
        (true, Vec3::NEG_Y, "right, down"),
        (false, Vec3::NEG_X, "left, out to the side"),
        (true, Vec3::new(1.0, 1.0, 0.0), "right, up and to the side"),
        (true, Vec3::new(100.0, -270.0, 90.0), "right, 300 long"),
    ];

    for (right, direction, what) in cases {
        let (left_direction, right_direction) = if right {
            (None, Some(direction))
        } else {
            (Some(direction), None)
        };
        let pose = directed(&held, left_direction, right_direction).pose(&model);

        let arm = if right { arms.right } else { arms.left };
        let (goal, other) = if right {
            (right_goal, arms.left)
        } else {
            (left_goal, arms.right)
        };
        let wanted = square_part(direction, along_of(&pose, arm));
        let side = side_of(&pose, arm);
        assert!(
            side.abs_diff_eq(wanted, TOLERANCE),
            "{what}: the elbow is on side {side}, not {wanted}"
        );
        assert_meets(&pose, arm.grip, goal, what);
        assert_arm_lengths_kept(&clip, &pose, arm, what);
        assert_arm_bit_equal(
            &pose,
            &held.pose(&model),
            other,
            "the arm with no direction",
        );
    }
}

#[test]
fn a_quarter_swing_turns_the_upper_arm_and_the_forearm_by_the_same_quarter() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let held = holding(
        &unheld,
        arms,
        None,
        Some(own_grip(&clip, spine, arms.right)),
        1.0,
    );
    let along = along_of(&clip, arms.right);
    let clip_side = side_of(&clip, arms.right);
    assert!(
        (origin(&clip, arms.right.lower) - origin(&clip, arms.right.upper))
            .cross(along)
            .length()
            > 0.1,
        "the clip bends the right arm"
    );

    for quarter in [FRAC_PI_2, -FRAC_PI_2] {
        let turn = Quat::from_axis_angle(along, quarter);
        let pose = directed(&held, None, Some(turn * clip_side * 2.0)).pose(&model);

        for (bone, what) in [
            (arms.right.upper, "upper arm"),
            (arms.right.lower, "forearm"),
        ] {
            let off = angle_between(rotation(&pose, bone), turn * rotation(&clip, bone));
            assert!(
                off <= TOLERANCE,
                "swing {quarter}: the {what} is {off} rad off the quarter turn"
            );
        }
        let side = side_of(&pose, arms.right);
        assert!(
            side.abs_diff_eq(turn * clip_side, TOLERANCE),
            "swing {quarter}: the elbow is on side {side}"
        );
        assert_meets(
            &pose,
            arms.right.grip,
            clip.nodes()[arms.right.grip],
            "right",
        );
        assert_arm_lengths_kept(&clip, &pose, arms.right, "right");
    }
}

#[test]
fn a_moved_hand_keeps_the_elbows_hinge_axis_in_both_bones() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let shoulder = origin(&clip, arms.right.upper);
    let grip = origin(&clip, arms.right.grip);
    let grip_turn = rotation(&clip, arms.right.grip);
    let clip_hinge = hinge_in_bones(&clip, arms.right);
    let axes = [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(1.0, 1.0, 0.0).normalize(),
        Vec3::new(-1.0, 2.0, 1.0).normalize(),
    ];

    for degrees in [10.0_f32, 20.0, 40.0] {
        for axis in axes {
            let around = Quat::from_axis_angle(axis, degrees.to_radians());
            let goal = Affine3A::from_rotation_translation(
                around * grip_turn,
                shoulder + around * (grip - shoulder),
            );
            let held = holding(&unheld, arms, None, Some(anchored(&clip, spine, goal)), 1.0);
            let what = format!("{degrees} degrees about {axis}");

            let pose = directed(&held, None, Some(Vec3::new(0.3, -1.0, 0.2))).pose(&model);

            assert_meets(&pose, arms.right.grip, goal, &what);
            assert_arm_lengths_kept(&clip, &pose, arms.right, &what);
            let hinge = hinge_in_bones(&pose, arms.right);
            for (bone, name) in [(0, "upper arm"), (1, "forearm")] {
                let off = gap(hinge[bone], clip_hinge[bone]);
                assert!(
                    off <= 0.1_f32.to_radians(),
                    "{what}: the hinge in the {name} is {} degrees off the clip's",
                    off.to_degrees()
                );
            }
        }
    }
}

#[test]
fn a_direction_for_the_left_elbow_leaves_the_right_arm_bit_equal() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let held = holding(&unheld, arms, Some(left), Some(right), 1.0);
    let plain = held.pose(&model);

    let left_only = directed(&held, Some(Vec3::Y), None).pose(&model);
    let right_only = directed(&held, None, Some(Vec3::Y)).pose(&model);

    assert_arm_bit_equal(&left_only, &plain, arms.right, "right, left directed");
    assert_ne!(
        arm_bits(&left_only, arms.left),
        arm_bits(&plain, arms.left),
        "the left direction turns the left arm"
    );
    assert_arm_bit_equal(&right_only, &plain, arms.left, "left, right directed");
    assert_ne!(
        arm_bits(&right_only, arms.right),
        arm_bits(&plain, arms.right),
        "the right direction turns the right arm"
    );
}

/// The pose before the elbow directions existed, hashed: FNV-1a over the bits of every node of
/// every tick of `without_a_direction_the_pose_is_bit_equal_to_the_recorded_one`.
const RECORDED_HASH: u64 = 0x512b_a339_45d2_ffee;

#[test]
fn without_a_direction_the_pose_is_bit_equal_to_the_recorded_one() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let mut animator = walking(&model, 0);
    animator.set_arms(Some(arms));
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;

    for tick in 0..120_u32 {
        animator.advance(&model, TICK);
        let phase = (tick % 40) as f32 / 40.0;
        let swing = (phase - 0.5).abs();
        let turn = Quat::from_xyzw(0.0, 0.2 * phase, 0.1 * swing, 1.0).normalize();
        let target = |x: f32, y: f32, z: f32| HandTarget {
            anchor: spine,
            offset: Affine3A::from_rotation_translation(turn, Vec3::new(x, y, z)),
        };
        let left = (tick % 7 != 0).then(|| target(-0.05 + 0.1 * swing, 0.15 - 0.1 * phase, 0.2));
        let right = (tick % 11 != 0).then(|| {
            target(
                0.05 - 0.2 * swing,
                0.1 + 0.5 * phase * swing,
                0.15 + 0.9 * swing,
            )
        });
        animator.set_hand_targets(left, right);
        animator.set_hand_weight(match tick {
            0..10 => 0.0,
            10..30 => (tick - 10) as f32 / 20.0,
            100.. => 0.0,
            _ => 1.0,
        });

        for node in pose_bits(&animator.pose(&model)) {
            for word in node {
                for byte in word.to_le_bytes() {
                    hash = (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
                }
            }
        }
    }

    assert_eq!(
        hash, RECORDED_HASH,
        "recorded {RECORDED_HASH:#x}, got {hash:#x}"
    );
}

#[test]
fn a_direction_along_the_arm_keeps_the_clips_side() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let moved = Affine3A::from_rotation_translation(
        rotation(&clip, arms.right.grip),
        origin(&clip, arms.right.grip) + Vec3::new(0.0, 0.0, 0.03),
    );
    let held = holding(
        &unheld,
        arms,
        None,
        Some(anchored(&clip, spine, moved)),
        1.0,
    );
    let plain = held.pose(&model);
    let along = along_of(&plain, arms.right);
    let clip_side = side_of(&plain, arms.right);
    let elbow = origin(&plain, arms.right.lower);
    let off_line = |sideways: f32| (along - clip_side * sideways).normalize() * 5.0;

    for (direction, what) in [
        (along * 3.0, "along the arm"),
        (-along * 3.0, "back along the arm"),
        (off_line(0.008), "0.008 off the line"),
    ] {
        let pose = directed(&held, None, Some(direction)).pose(&model);

        assert!(
            origin(&pose, arms.right.lower).distance(elbow) <= TOLERANCE,
            "{what}: the elbow left the clip's side"
        );
        assert_meets(&pose, arms.right.grip, moved, what);
    }

    let pose = directed(&held, None, Some(off_line(0.012))).pose(&model);

    let side = side_of(&pose, arms.right);
    assert!(
        side.abs_diff_eq(-clip_side, TOLERANCE),
        "0.012 off the line: the elbow is on {side}, not the new side {}",
        -clip_side
    );
}

#[test]
fn at_weight_0_a_direction_changes_no_bit() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let (up, down) = (Some(Vec3::Y), Some(Vec3::NEG_Y));

    let faded = directed(
        &holding(&unheld, arms, Some(left), Some(right), 0.0),
        up,
        down,
    )
    .pose(&model);

    assert_eq!(pose_bits(&faded), pose_bits(&clip));
    let full = holding(&unheld, arms, Some(left), Some(right), 1.0);
    assert_ne!(
        pose_bits(&directed(&full, up, down).pose(&model)),
        pose_bits(&full.pose(&model)),
        "the same directions at weight 1 do turn the arms"
    );
}

#[test]
fn a_new_direction_shows_on_the_tick_it_is_set() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let mut animator = holding(&unheld, arms, Some(left), Some(right), 1.0);

    for tick in 0..12 {
        animator.advance(&model, TICK);
        let flip = if tick % 2 == 0 { 1.0 } else { -1.0 };
        let now = [Vec3::new(0.0, flip, 0.0), Vec3::new(0.5, flip, 0.0)];
        animator.set_elbow_directions(Some(now[0]), Some(now[1]));

        let pose = animator.pose(&model);

        for (arm, direction, what) in [(arms.left, now[0], "left"), (arms.right, now[1], "right")] {
            let wanted = square_part(direction, along_of(&pose, arm));
            let side = side_of(&pose, arm);
            assert!(
                side.abs_diff_eq(wanted, TOLERANCE),
                "tick {tick}, {what}: the elbow is on {side}, not {wanted}"
            );
        }
    }
}

#[test]
fn two_runs_with_the_same_directions_are_bit_equal_at_tick_130() {
    let run = |with_directions: bool| {
        let (_dir, model) = load();
        let arms = arms_for(&model);
        let spine = node_named(&model, "spine_01");
        let mut animator = walking(&model, 0);
        animator.set_arms(Some(arms));
        for tick in 0..130_u32 {
            animator.advance(&model, TICK);
            if tick % 40 == 0 {
                let lift = 0.01 * tick as f32 / 40.0;
                let at = |x: f32, z: f32| HandTarget {
                    anchor: spine,
                    offset: Affine3A::from_rotation_translation(
                        Quat::from_rotation_y(lift),
                        Vec3::new(x, 0.15 - lift, z),
                    ),
                };
                animator.set_hand_targets(Some(at(-0.05, 0.2)), Some(at(0.05, 0.15)));
                animator.set_hand_weight(1.0);
                if with_directions {
                    let k = tick as f32 / 40.0;
                    animator.set_elbow_directions(
                        Some(Vec3::new(-1.0 + 0.3 * k, -1.0, 0.2 * k)),
                        Some(Vec3::new(1.0 - 0.2 * k, 0.5, -0.4 * k)),
                    );
                }
            }
        }
        pose_bits(&animator.pose(&model))
    };

    let first = run(true);
    let second = run(true);

    assert_eq!(first, second);
    assert_ne!(first, run(false), "the directions did turn the arms");
}

#[test]
fn half_weight_swings_the_elbow_half_way() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let along = along_of(&clip, arms.right);
    let clip_side = side_of(&clip, arms.right);
    let swing = 3.0_f32;
    let direction = Quat::from_axis_angle(along, swing) * clip_side;

    for weight in [0.001_f32, 0.5, 1.0] {
        let held = holding(
            &unheld,
            arms,
            None,
            Some(own_grip(&clip, spine, arms.right)),
            weight,
        );

        let pose = directed(&held, None, Some(direction)).pose(&model);

        let side = side_of(&pose, arms.right);
        let wanted = Quat::from_axis_angle(along, weight * swing) * clip_side;
        assert!(
            gap(side, wanted) <= TOLERANCE,
            "weight {weight}: the elbow is {} rad round, not {}",
            gap(side, clip_side),
            weight * swing
        );
        assert_meets(
            &pose,
            arms.right.grip,
            clip.nodes()[arms.right.grip],
            "right",
        );
        assert_arm_lengths_kept(&clip, &pose, arms.right, "right");
    }
}

#[test]
fn half_weight_with_a_moved_hand_swings_the_elbow_half_way_from_its_side_without_a_direction() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let moved = Affine3A::from_rotation_translation(
        rotation(&clip, arms.right.grip),
        origin(&clip, arms.right.grip) + Vec3::new(0.05, 0.1, 0.0),
    );
    let held = holding(
        &unheld,
        arms,
        None,
        Some(anchored(&clip, spine, moved)),
        0.5,
    );
    let plain = held.pose(&model);
    let along = along_of(&plain, arms.right);
    let plain_side = side_of(&plain, arms.right);
    let swing = 2.0_f32;
    let direction = Quat::from_axis_angle(along, swing) * plain_side;

    let pose = directed(&held, None, Some(direction)).pose(&model);

    let side = side_of(&pose, arms.right);
    let wanted = Quat::from_axis_angle(along_of(&pose, arms.right), swing / 2.0) * plain_side;
    assert!(
        gap(side, wanted) <= TOLERANCE,
        "the elbow is {} rad round from its side without a direction, not {}",
        gap(side, plain_side),
        swing / 2.0
    );
    assert_arm_lengths_kept(&clip, &pose, arms.right, "right");
}

#[test]
fn an_opposite_direction_swings_the_elbow_about_the_arm() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let held = holding(
        &unheld,
        arms,
        None,
        Some(own_grip(&clip, spine, arms.right)),
        1.0,
    );
    let along = along_of(&clip, arms.right);
    let clip_side = side_of(&clip, arms.right);

    for extra in [0.0_f32, 1e-4, -1e-4, 1e-3, -1e-3] {
        let direction = Quat::from_axis_angle(along, PI + extra) * clip_side;

        let pose = directed(&held, None, Some(direction)).pose(&model);

        assert_all_finite(&pose, "opposite");
        let side = side_of(&pose, arms.right);
        assert!(
            gap(side, direction) <= TOLERANCE,
            "{extra} rad past opposite: the elbow is on {side}, not {direction}"
        );
        assert_meets(
            &pose,
            arms.right.grip,
            clip.nodes()[arms.right.grip],
            "right",
        );
        assert_arm_lengths_kept(&clip, &pose, arms.right, "right");
    }

    let halfway = directed(
        &holding(
            &unheld,
            arms,
            None,
            Some(own_grip(&clip, spine, arms.right)),
            0.5,
        ),
        None,
        Some(-clip_side),
    )
    .pose(&model);

    let side = side_of(&halfway, arms.right);
    assert!(
        side.dot(clip_side).abs() <= TOLERANCE,
        "half way to opposite the elbow is a quarter round from the clip's side, not {side}"
    );
    assert!(
        side.dot(along).abs() <= TOLERANCE,
        "half way to opposite the elbow stays square to the arm, not {side}"
    );
}

#[test]
fn a_straight_clip_arm_takes_a_direction() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let goal = near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY);
    let held = holding(&unheld, arms, Some(anchored(&clip, spine, goal)), None, 1.0);

    for direction in [
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
        Vec3::new(-1.0, 1.0, -1.0),
    ] {
        let pose = directed(&held, Some(direction), None).pose(&model);

        let elbow = origin(&pose, arms.left.lower) - origin(&pose, arms.left.upper);
        let along = along_of(&pose, arms.left);
        assert!(
            (elbow - along * elbow.dot(along)).length() > 0.05,
            "{direction}: the elbow bent"
        );
        let side = side_of(&pose, arms.left);
        let wanted = square_part(direction, along);
        assert!(
            side.abs_diff_eq(wanted, TOLERANCE),
            "{direction}: the elbow is on {side}, not {wanted}"
        );
        assert_meets(&pose, arms.left.grip, goal, "left");
        assert_arm_lengths_kept(&clip, &pose, arms.left, "left");
        assert_all_finite(&pose, "straight clip arm");
    }
}

#[test]
fn an_out_of_reach_target_with_a_direction_straightens_the_arm_without_stretching() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);

    for (right, toward, turn, direction) in [
        (
            false,
            Vec3::new(0.6, 0.3, 0.7).normalize(),
            Quat::IDENTITY,
            Vec3::Y,
        ),
        (
            true,
            Vec3::new(-0.5, 0.2, 0.8).normalize(),
            Quat::from_rotation_y(0.9),
            Vec3::new(1.0, -1.0, 0.0),
        ),
    ] {
        let arm = if right { arms.right } else { arms.left };
        let shoulder = origin(&clip, arm.upper);
        let far = Affine3A::from_rotation_translation(turn, shoulder + toward * 2.0);
        let target = Some(anchored(&clip, spine, far));
        let (left_target, right_target) = if right {
            (None, target)
        } else {
            (target, None)
        };
        let held = holding(&unheld, arms, left_target, right_target, 1.0);
        let (left_direction, right_direction) = if right {
            (None, Some(direction))
        } else {
            (Some(direction), None)
        };

        let pose = directed(&held, left_direction, right_direction).pose(&model);

        let grip_offset = origin(&clip, arm.grip) - origin(&clip, arm.hand);
        let turned_offset = (turn * rotation(&clip, arm.grip).inverse()) * grip_offset;
        let wrist_goal = shoulder + toward * 2.0 - turned_offset;
        let along = (wrist_goal - shoulder).normalize();
        let reach = length(&clip, arm.upper, arm.lower) + length(&clip, arm.lower, arm.hand);
        assert_all_finite(&pose, "out of reach");
        assert!(
            origin(&pose, arm.hand).distance(shoulder + along * reach) <= TOLERANCE,
            "right {right}: the wrist is not at full reach toward its goal"
        );
        assert_arm_lengths_kept(&clip, &pose, arm, "the reaching arm");
        assert!(
            angle_between(rotation(&pose, arm.grip), turn) <= TOLERANCE,
            "right {right}: the grip faces the target"
        );
    }
}

#[test]
fn a_direction_without_a_hand_target_changes_no_bit() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let one_hand = holding(&unheld, arms, None, Some(right), 1.0);
    let plain = one_hand.pose(&model);
    let no_hands = holding(&unheld, arms, None, None, 1.0);

    let left_only = directed(&one_hand, Some(Vec3::Y), None).pose(&model);
    let both_without_targets = directed(&no_hands, Some(Vec3::Y), Some(Vec3::Y)).pose(&model);

    assert_eq!(pose_bits(&left_only), pose_bits(&plain));
    assert_eq!(pose_bits(&both_without_targets), pose_bits(&clip));
    assert_ne!(
        pose_bits(&directed(&one_hand, None, Some(Vec3::Y)).pose(&model)),
        pose_bits(&plain),
        "a direction on the arm that has a target does turn it"
    );
}

#[test]
fn directions_hold_across_advances_and_travel_with_a_clone() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let mut animator = walking(&model, 0);
    assert_eq!(animator.elbow_directions(), [None, None], "none until set");
    let clip = animator.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    animator.set_arms(Some(arms));
    animator.set_hand_targets(Some(left), Some(right));
    animator.set_hand_weight(1.0);
    let plain = animator.clone();
    let direction = Vec3::new(0.2, 1.0, -0.3);

    animator.set_elbow_directions(Some(direction), None);

    assert_eq!(animator.elbow_directions(), [Some(direction), None]);
    assert_ne!(animator, plain, "a direction is part of the state");
    let mut restored = animator.clone();
    assert_eq!(restored, animator);
    for _ in 0..30 {
        animator.advance(&model, TICK);
        restored.advance(&model, TICK);
    }
    assert_eq!(animator.elbow_directions(), [Some(direction), None]);
    assert_eq!(restored.elbow_directions(), [Some(direction), None]);
    assert_eq!(
        pose_bits(&animator.pose(&model)),
        pose_bits(&restored.pose(&model)),
        "a clone poses bit-equal"
    );
    let mut undirected = animator.clone();
    undirected.set_elbow_directions(None, None);
    assert_ne!(
        pose_bits(&animator.pose(&model)),
        pose_bits(&undirected.pose(&model)),
        "the held direction still turns the arm 30 ticks on"
    );

    animator.set_elbow_directions(None, Some(Vec3::X));

    assert_eq!(animator.elbow_directions(), [None, Some(Vec3::X)]);
}

#[cfg(debug_assertions)]
#[test]
fn a_zero_or_non_finite_direction_panics_in_debug_builds() {
    let (_dir, model) = load();
    let bad = [
        Vec3::ZERO,
        Vec3::new(f32::NAN, 0.0, 1.0),
        Vec3::new(0.0, f32::INFINITY, 1.0),
        Vec3::new(0.0, 1.0, f32::NEG_INFINITY),
    ];

    for direction in bad {
        for right in [false, true] {
            let mut animator = walking(&model, 0);
            let (left_direction, right_direction) = if right {
                (None, Some(direction))
            } else {
                (Some(direction), None)
            };

            let result = catch_unwind(AssertUnwindSafe(|| {
                animator.set_elbow_directions(left_direction, right_direction);
            }));

            assert!(
                result.is_err(),
                "right {right}: {direction} was accepted as an elbow direction"
            );
        }
    }
    let mut animator = walking(&model, 0);
    animator.set_elbow_directions(Some(Vec3::splat(1e-30)), Some(Vec3::splat(1e30)));
    assert_eq!(
        animator.elbow_directions(),
        [Some(Vec3::splat(1e-30)), Some(Vec3::splat(1e30))],
        "any finite non-zero length is a direction"
    );
}

#[test]
fn a_hand_target_at_the_shoulder_with_a_direction_keeps_finite_nodes_and_lengths() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);

    for (arm, right) in [(arms.left, false), (arms.right, true)] {
        let shoulder = origin(&clip, arm.upper);
        let offset = origin(&clip, arm.grip) - origin(&clip, arm.hand);
        let turn = Quat::from_rotation_y(0.4);
        let wrist_to_grip = (turn * rotation(&clip, arm.grip).inverse()) * offset;
        let goal = Affine3A::from_rotation_translation(turn, shoulder + wrist_to_grip);
        let target = Some(anchored(&clip, spine, goal));
        let (left_target, right_target) = if right {
            (None, target)
        } else {
            (target, None)
        };
        let held = holding(&unheld, arms, left_target, right_target, 1.0);

        for direction in [Vec3::Y, Vec3::NEG_Y, Vec3::new(1.0, 0.0, 1.0)] {
            let (left_direction, right_direction) = if right {
                (None, Some(direction))
            } else {
                (Some(direction), None)
            };

            let pose = directed(&held, left_direction, right_direction).pose(&model);

            assert_all_finite(&pose, "target at the shoulder");
            assert_arm_lengths_kept(&clip, &pose, arm, "target at the shoulder");
        }
    }
}

#[test]
fn a_hand_target_on_the_far_side_of_the_shoulder_with_a_direction_is_met() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    let shoulder = origin(&clip, arms.right.upper);
    let around = Quat::from_rotation_y(PI);
    let goal = Affine3A::from_rotation_translation(
        around * rotation(&clip, arms.right.grip),
        shoulder + around * (origin(&clip, arms.right.grip) - shoulder),
    );
    let held = holding(&unheld, arms, None, Some(anchored(&clip, spine, goal)), 1.0);

    for direction in [Vec3::NEG_Y, Vec3::Y, Vec3::X, Vec3::new(-1.0, 0.5, 2.0)] {
        let pose = directed(&held, None, Some(direction)).pose(&model);

        assert_all_finite(&pose, "far side");
        assert_arm_lengths_kept(&clip, &pose, arms.right, "far side");
        assert_meets(&pose, arms.right.grip, goal, "far side");
    }
}

#[test]
fn a_huge_or_tiny_direction_gives_the_same_side_as_its_unit() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let held = holding(&unheld, arms, None, Some(right), 1.0);
    let unit = Vec3::new(0.3, -1.0, 0.2).normalize();

    for (direction, wanted) in [
        (unit * 1e30, unit),
        (unit * 1e-30, unit),
        (Vec3::splat(1e30), Vec3::ONE.normalize()),
        (Vec3::splat(1e-30), Vec3::ONE.normalize()),
        (
            Vec3::new(1e30, 0.0, -1e30),
            Vec3::new(1.0, 0.0, -1.0).normalize(),
        ),
    ] {
        let pose = directed(&held, None, Some(direction)).pose(&model);

        assert_all_finite(&pose, "extreme length");
        let side = side_of(&pose, arms.right);
        let expected = square_part(wanted, along_of(&pose, arms.right));
        assert!(
            side.abs_diff_eq(expected, TOLERANCE),
            "{direction}: the elbow is on {side}, not {expected}"
        );
        assert_arm_lengths_kept(&clip, &pose, arms.right, "extreme length");
    }
}

#[test]
fn a_hand_weight_outside_0_to_1_poses_as_its_clamp_with_a_direction() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let (up, down) = (Some(Vec3::Y), Some(Vec3::NEG_Y));
    let posed = |weight: f32| {
        directed(
            &holding(&unheld, arms, Some(left), Some(right), weight),
            up,
            down,
        )
        .pose(&model)
    };

    let over = posed(2.0);
    let under = posed(-0.5);

    assert_all_finite(&over, "weight 2");
    assert_all_finite(&under, "weight -0.5");
    assert_eq!(pose_bits(&over), pose_bits(&posed(1.0)));
    assert_eq!(pose_bits(&under), pose_bits(&posed(0.0)));
    assert_eq!(pose_bits(&under), pose_bits(&clip));
    assert_arm_lengths_kept(&clip, &over, arms.left, "left, weight 2");
    assert_arm_lengths_kept(&clip, &over, arms.right, "right, weight 2");
}

#[test]
fn directing_both_arms_gives_each_the_pose_it_has_directed_alone() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let held = holding(&unheld, arms, Some(left), Some(right), 1.0);
    let (left_direction, right_direction) = (Vec3::new(-1.0, -1.0, 0.5), Vec3::new(1.0, -1.0, 0.5));

    let both = directed(&held, Some(left_direction), Some(right_direction)).pose(&model);
    let left_alone = directed(&held, Some(left_direction), None).pose(&model);
    let right_alone = directed(&held, None, Some(right_direction)).pose(&model);

    assert_arm_bit_equal(
        &both,
        &left_alone,
        arms.left,
        "left, with the right directed too",
    );
    assert_arm_bit_equal(
        &both,
        &right_alone,
        arms.right,
        "right, with the left directed too",
    );
    for (arm, direction, what) in [
        (arms.left, left_direction, "left"),
        (arms.right, right_direction, "right"),
    ] {
        let wanted = square_part(direction, along_of(&both, arm));
        assert!(
            side_of(&both, arm).abs_diff_eq(wanted, TOLERANCE),
            "{what}: the elbow is not on its asked side"
        );
    }
}

#[test]
fn a_direction_changed_between_two_pose_reads_leaves_no_memory_of_the_first() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 25);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        spine,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let held = holding(&unheld, arms, Some(left), Some(right), 0.7);
    let (first, second) = (
        [Some(Vec3::Y), Some(Vec3::new(1.0, 0.0, 0.3))],
        [Some(Vec3::NEG_Y), Some(Vec3::new(-0.5, -1.0, 0.0))],
    );
    let mut reused = directed(&held, first[0], first[1]);
    let before = reused.pose(&model);
    reused.set_elbow_directions(second[0], second[1]);

    let after = reused.pose(&model);

    let fresh = directed(&held, second[0], second[1]).pose(&model);
    assert_eq!(pose_bits(&after), pose_bits(&fresh));
    assert_ne!(
        pose_bits(&before),
        pose_bits(&after),
        "the two directions pose differently"
    );
}

fn shared_model() -> &'static (TempDir, Model) {
    static MODEL: OnceLock<(TempDir, Model)> = OnceLock::new();
    MODEL.get_or_init(|| {
        let (dir, path) = write_humanoid(&HumanoidSpec::default());
        let model = load_model(&path).expect("humanoid loads");
        (dir, model)
    })
}

/// A direction of length 10^`exponent` along `unit`, so lengths run from tiny to huge.
fn scaled(unit: [f32; 3], exponent: i32) -> Vec3 {
    Vec3::from(unit) * 10.0_f32.powi(exponent)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_direction_keeps_lengths_finite_nodes_and_the_grip_on_a_reachable_target(
        right in any::<bool>(),
        toward in prop::array::uniform3(-1.0_f32..1.0),
        distance in 0.3_f32..0.38,
        turn in prop::array::uniform3(-3.0_f32..3.0),
        unit in prop::array::uniform3(-1.0_f32..1.0),
        exponent in -3_i32..4,
        weight in 0.0_f32..=1.0,
        full in any::<bool>(),
    ) {
        let toward = Vec3::from(toward);
        let direction = scaled(unit, exponent);
        prop_assume!(toward.length() > 0.1 && direction.length() > 1e-6);
        let (_, model) = shared_model();
        let arms = arms_for(model);
        let spine = node_named(model, "spine_01");
        let unheld = walking(model, 25);
        let clip = unheld.pose(model);
        let arm = if right { arms.right } else { arms.left };
        let goal = Affine3A::from_rotation_translation(
            Quat::from_euler(glam::EulerRot::YXZ, turn[0], turn[1], turn[2]),
            origin(&clip, arm.upper) + toward.normalize() * distance,
        );
        let weight = if full { 1.0 } else { weight };
        let target = Some(anchored(&clip, spine, goal));
        let (left_target, right_target) = if right { (None, target) } else { (target, None) };
        let held = holding(&unheld, arms, left_target, right_target, weight);
        let (left_direction, right_direction) = if right {
            (None, Some(direction))
        } else {
            (Some(direction), None)
        };

        let pose = directed(&held, left_direction, right_direction).pose(model);

        for node in pose.nodes() {
            prop_assert!(
                node.to_cols_array().iter().all(|v| v.is_finite()),
                "non-finite node {node:?} for direction {direction}, weight {weight}"
            );
        }
        for (parent, child) in [
            (arm.upper, arm.lower),
            (arm.lower, arm.hand),
            (arm.hand, arm.grip),
        ] {
            let (was, is) = (length(&clip, parent, child), length(&pose, parent, child));
            prop_assert!(
                (was - is).abs() <= TOLERANCE,
                "{parent}->{child} was {was}, is {is} for direction {direction}, weight {weight}"
            );
        }
        if full {
            let at = origin(&pose, arm.grip);
            let want = Vec3::from(goal.translation);
            prop_assert!(
                at.distance(want) <= TOLERANCE,
                "grip {at} is {} from {want} for direction {direction}",
                at.distance(want)
            );
            let off = angle_between(rotation(&pose, arm.grip), Quat::from_mat3a(&goal.matrix3));
            prop_assert!(off <= TOLERANCE, "grip is {off} rad off for direction {direction}");
            let along = along_of(&pose, arm);
            let unit = direction.normalize();
            if (unit - along * unit.dot(along)).length() > 0.02 {
                let wanted = square_part(direction, along);
                let side = side_of(&pose, arm);
                prop_assert!(
                    side.abs_diff_eq(wanted, TOLERANCE),
                    "the elbow is on {side}, not {wanted}, for direction {direction}"
                );
            }
        }
    }
}
