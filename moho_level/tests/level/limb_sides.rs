//! A moved hand or foot keeps the clip's bend: the knee or elbow stays on the side the clip bends
//! it to, and each bone turns with the limb so the joint stays a hinge about the clip's axis.
//! Arms run on the `walk` clip of the support humanoid (at tick 0 both arms are straight along X;
//! at tick 60 the right arm is bent by the clip). Legs run on its `bent` clip, both legs bent in
//! the YZ plane with the foot ahead of the hip, or on `walk` where they are straight. Positions
//! are within 1e-3 m and angles within 1e-3 rad unless said.

use std::sync::OnceLock;

use glam::{Affine3A, EulerRot, Quat, Vec3};
use moho_level::anim::{
    Animator, Arm, Arms, ClipPlayer, Feet, FootTarget, HandTarget, Leg, Playback, Pose,
};
use moho_level::humanoid::{Bone, Humanoid};
use moho_level::{Model, load_model};
use proptest::prelude::*;
use tempfile::TempDir;

use crate::support::humanoid::{HumanoidSpec, write_humanoid};

const TICK: f32 = 1.0 / 60.0;

const TOLERANCE: f32 = 1e-3;

/// The clip's own leg: the thigh this far ahead of straight down, in degrees, beyond half the bend.
const AHEAD: f32 = 40.0;

fn load_bent(bend: f32) -> (TempDir, Model) {
    let thigh = (bend / 2.0 + AHEAD).to_radians();
    let (dir, path) = write_humanoid(&HumanoidSpec {
        soles: true,
        bent_legs: Some((thigh, bend.to_radians())),
        ..HumanoidSpec::default()
    });
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn playing(model: &Model, clip: &str, ticks: u32) -> Animator {
    let mut animator =
        Animator::new(ClipPlayer::new(model, clip, Playback::Loop).expect("clip exists"));
    for _ in 0..ticks {
        animator.advance(model, TICK);
    }
    animator
}

fn node_named(model: &Model, name: &str) -> usize {
    model
        .nodes()
        .iter()
        .position(|n| n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no node named {name}"))
}

fn arms_for(model: &Model) -> Arms {
    let arm = |upper: &str, lower: &str, hand: &str, grip: &str| Arm {
        upper: node_named(model, upper),
        lower: node_named(model, lower),
        hand: node_named(model, hand),
        grip: node_named(model, grip),
    };
    Arms {
        left: arm("upperarm_l", "lowerarm_l", "hand_l", "hand_l"),
        right: arm("upperarm_r", "lowerarm_r", "hand_r", "ik_hand_gun"),
    }
}

fn feet_for(model: &Model) -> Feet {
    let humanoid = Humanoid::of(model).expect("the fixture has every bone");
    Feet {
        pelvis: humanoid.node(Bone::Pelvis),
        left: Leg {
            thigh: humanoid.node(Bone::ThighL),
            calf: humanoid.node(Bone::CalfL),
            foot: humanoid.node(Bone::FootL),
            sole: node_named(model, "sole_l"),
        },
        right: Leg {
            thigh: humanoid.node(Bone::ThighR),
            calf: humanoid.node(Bone::CalfR),
            foot: humanoid.node(Bone::FootR),
            sole: node_named(model, "sole_r"),
        },
        max_drop: 0.3,
    }
}

fn origin(pose: &Pose, node: usize) -> Vec3 {
    Vec3::from(pose.nodes()[node].translation)
}

fn rotation(pose: &Pose, node: usize) -> Quat {
    Quat::from_mat3a(&pose.nodes()[node].matrix3)
}

/// The angle in radians of the turn from `a` to `b`, exact near 0.
fn angle_between(a: Quat, b: Quat) -> f32 {
    let delta = a * b.inverse();
    2.0 * Vec3::new(delta.x, delta.y, delta.z)
        .length()
        .atan2(delta.w.abs())
}

/// The angle in radians between `a` and `b`, exact near 0 and near pi.
fn gap(a: Vec3, b: Vec3) -> f32 {
    a.cross(b).length().atan2(a.dot(b))
}

fn length(pose: &Pose, parent: usize, child: usize) -> f32 {
    origin(pose, parent).distance(origin(pose, child))
}

/// A hand target that rides `anchor` as `base` poses it, meeting `world` there.
fn anchored(base: &Pose, anchor: usize, world: Affine3A) -> HandTarget {
    HandTarget {
        anchor,
        offset: base.nodes()[anchor].inverse() * world,
    }
}

fn handing(
    animator: &Animator,
    arms: Arms,
    left: Option<HandTarget>,
    right: Option<HandTarget>,
    weight: f32,
) -> Animator {
    let mut handing = animator.clone();
    handing.set_arms(Some(arms));
    handing.set_hand_targets(left, right);
    handing.set_hand_weight(weight);
    handing
}

fn planting(
    animator: &Animator,
    feet: Feet,
    left: Option<FootTarget>,
    right: Option<FootTarget>,
    weight: f32,
) -> Animator {
    let mut planting = animator.clone();
    planting.set_feet(Some(feet));
    planting.set_foot_targets(left, right);
    planting.set_foot_weight(weight);
    planting
}

fn upright(point: Vec3) -> FootTarget {
    FootTarget { point, up: Vec3::Y }
}

/// The unit line from the root to the end of a limb, and the unit part of the middle joint's
/// offset from the root that is square to it.
fn line_and_side(pose: &Pose, root: usize, joint: usize, end: usize) -> (Vec3, Vec3) {
    let along = (origin(pose, end) - origin(pose, root)).normalize();
    let offset = origin(pose, joint) - origin(pose, root);
    (along, (offset - along * offset.dot(along)).normalize())
}

/// The unit axis the joint bends about, in the frame of the upper bone and of the lower bone.
fn hinge_in_bones(pose: &Pose, root: usize, joint: usize, end: usize) -> [Vec3; 2] {
    let axis = (origin(pose, joint) - origin(pose, root))
        .cross(origin(pose, end) - origin(pose, joint))
        .normalize();
    [
        rotation(pose, root).inverse() * axis,
        rotation(pose, joint).inverse() * axis,
    ]
}

/// Every node of `pose` is within 0.1 mm and 0.1 degrees of `clip`'s.
fn assert_pose_kept(pose: &Pose, clip: &Pose, what: &str) {
    for node in 0..clip.nodes().len() {
        let moved = origin(pose, node).distance(origin(clip, node));
        assert!(moved <= 1e-4, "{what}: node {node} moved {moved} m");
        let turned = angle_between(rotation(pose, node), rotation(clip, node));
        assert!(
            turned <= 0.1_f32.to_radians(),
            "{what}: node {node} turned {} degrees",
            turned.to_degrees()
        );
    }
}

fn assert_all_finite(pose: &Pose, what: &str) {
    for node in pose.nodes() {
        assert!(
            node.to_cols_array().iter().all(|v| v.is_finite()),
            "{what}: {node:?}"
        );
    }
}

#[test]
fn a_lifted_foot_keeps_a_barely_bent_knee_forward() {
    for (bend, lift) in [(11.0_f32, 0.15_f32), (11.0, 0.25), (60.0, 0.15)] {
        let (_dir, model) = load_bent(bend);
        let feet = feet_for(&model);
        let leg = feet.left;
        let unplanted = playing(&model, "bent", 0);
        let clip = unplanted.pose(&model);
        let goal = origin(&clip, leg.sole) + Vec3::new(0.0, lift, 0.0);
        let clip_normal = (origin(&clip, leg.calf) - origin(&clip, leg.thigh))
            .cross(origin(&clip, leg.foot) - origin(&clip, leg.calf))
            .normalize();

        let pose = planting(&unplanted, feet, Some(upright(goal)), None, 1.0).pose(&model);

        let at = origin(&pose, leg.sole);
        assert!(
            at.distance(goal) <= 1e-3,
            "bend {bend}, lift {lift}: the sole is {} m from its target",
            at.distance(goal)
        );
        let normal = (origin(&pose, leg.calf) - origin(&pose, leg.thigh))
            .cross(origin(&pose, leg.foot) - origin(&pose, leg.calf))
            .normalize();
        assert!(
            normal.dot(clip_normal) > 0.99,
            "bend {bend}, lift {lift}: the knee bends the wrong way, hinge {normal} not {clip_normal}"
        );
    }
}

#[test]
fn a_moved_hand_keeps_the_hinge_axis_in_both_bones() {
    let (_dir, model) = load_bent(35.0);
    let arm = arms_for(&model).right;
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let walking = playing(&model, "walk", 60);
    let clip = walking.pose(&model);
    let clip_hinge = hinge_in_bones(&clip, arm.upper, arm.lower, arm.hand);
    let shoulder = origin(&clip, arm.upper);
    let reach = length(&clip, arm.upper, arm.lower) + length(&clip, arm.lower, arm.hand);

    for_each_move(|around, scale, what| {
        let wrist =
            (around * (origin(&clip, arm.hand) - shoulder) * scale).clamp_length_max(reach * 0.999);
        let grip = Affine3A::from_rotation_translation(
            around * rotation(&clip, arm.grip),
            shoulder + wrist + around * (origin(&clip, arm.grip) - origin(&clip, arm.hand)),
        );
        let held = handing(
            &walking,
            arms,
            None,
            Some(anchored(&clip, spine, grip)),
            1.0,
        );

        let pose = held.pose(&model);

        let at = origin(&pose, arm.grip);
        assert!(
            at.distance(Vec3::from(grip.translation)) <= TOLERANCE,
            "arm, {what}: the grip missed its target"
        );
        assert_hinge_kept(
            &hinge_in_bones(&pose, arm.upper, arm.lower, arm.hand),
            &clip_hinge,
            ["upper arm", "forearm"],
            what,
        );
    });
}

#[test]
fn a_moved_foot_keeps_the_hinge_axis_in_both_bones() {
    let (_dir, model) = load_bent(35.0);
    let feet = feet_for(&model);
    let leg = feet.left;
    let standing = playing(&model, "bent", 0);
    let clip = standing.pose(&model);
    let clip_hinge = hinge_in_bones(&clip, leg.thigh, leg.calf, leg.foot);
    let hip = origin(&clip, leg.thigh);
    let reach = length(&clip, leg.thigh, leg.calf) + length(&clip, leg.calf, leg.foot);
    let sole_from_ankle = origin(&clip, leg.sole) - origin(&clip, leg.foot);

    for_each_move(|around, scale, what| {
        let ankle =
            (around * (origin(&clip, leg.foot) - hip) * scale).clamp_length_max(reach * 0.999);
        let point = hip + ankle + sole_from_ankle;

        let pose = planting(&standing, feet, Some(upright(point)), None, 1.0).pose(&model);

        let at = origin(&pose, leg.sole);
        assert!(
            at.distance(point) <= TOLERANCE,
            "leg, {what}: the sole is {} m from its target",
            at.distance(point)
        );
        assert_hinge_kept(
            &hinge_in_bones(&pose, leg.thigh, leg.calf, leg.foot),
            &clip_hinge,
            ["thigh", "calf"],
            what,
        );
    });
}

/// Runs `check` for turns of 10 to 60 degrees about several axes, each with the end's distance
/// from the root left as it is and scaled to 0.85 and 1.05 of it.
fn for_each_move(mut check: impl FnMut(Quat, f32, &str)) {
    let axes = [
        Vec3::X,
        Vec3::Y,
        Vec3::Z,
        Vec3::new(1.0, 1.0, 0.0).normalize(),
        Vec3::new(-1.0, 2.0, 1.0).normalize(),
    ];
    for degrees in [10.0_f32, 25.0, 40.0, 60.0] {
        for axis in axes {
            for scale in [1.0_f32, 0.85, 1.05] {
                let around = Quat::from_axis_angle(axis, degrees.to_radians());
                check(
                    around,
                    scale,
                    &format!("{degrees} degrees about {axis}, scaled {scale}"),
                );
            }
        }
    }
}

fn assert_hinge_kept(hinge: &[Vec3; 2], clip: &[Vec3; 2], bones: [&str; 2], what: &str) {
    for (bone, name) in bones.iter().enumerate() {
        let off = gap(hinge[bone], clip[bone]);
        assert!(
            off <= 0.1_f32.to_radians(),
            "{what}: the hinge in the {name} is {} degrees off the clip's",
            off.to_degrees()
        );
    }
}

#[test]
fn a_target_straight_behind_the_root_keeps_lengths_and_finite_nodes() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let feet = feet_for(&model);
    let spine = node_named(&model, "spine_01");

    for (clip_name, ticks) in [("walk", 0), ("walk", 60), ("bent", 0)] {
        let unheld = playing(&model, clip_name, ticks);
        let clip = unheld.pose(&model);
        for (right, arm) in [(false, arms.left), (true, arms.right)] {
            let shoulder = origin(&clip, arm.upper);
            let wrist = origin(&clip, arm.hand) - shoulder;
            let grip = Affine3A::from_rotation_translation(
                rotation(&clip, arm.grip),
                shoulder - wrist + (origin(&clip, arm.grip) - origin(&clip, arm.hand)),
            );
            let target = Some(anchored(&clip, spine, grip));
            let (left_target, right_target) = if right {
                (None, target)
            } else {
                (target, None)
            };

            let pose = handing(&unheld, arms, left_target, right_target, 1.0).pose(&model);

            let what = format!("{clip_name} at tick {ticks}, right arm {right}");
            assert_all_finite(&pose, &what);
            for (parent, child) in [
                (arm.upper, arm.lower),
                (arm.lower, arm.hand),
                (arm.hand, arm.grip),
            ] {
                let (was, is) = (length(&clip, parent, child), length(&pose, parent, child));
                assert!(
                    (was - is).abs() <= TOLERANCE,
                    "{what}: {parent}->{child} was {was}, is {is}"
                );
            }
        }
        for (right, leg) in [(false, feet.left), (true, feet.right)] {
            let hip = origin(&clip, leg.thigh);
            let ankle = origin(&clip, leg.foot) - hip;
            let point = hip - ankle + (origin(&clip, leg.sole) - origin(&clip, leg.foot));
            let target = Some(upright(point));
            let (left_target, right_target) = if right {
                (None, target)
            } else {
                (target, None)
            };

            let pose = planting(&unheld, feet, left_target, right_target, 1.0).pose(&model);

            let what = format!("{clip_name} at tick {ticks}, right leg {right}");
            assert_all_finite(&pose, &what);
            for (parent, child) in [
                (leg.thigh, leg.calf),
                (leg.calf, leg.foot),
                (leg.foot, leg.sole),
            ] {
                let (was, is) = (length(&clip, parent, child), length(&pose, parent, child));
                assert!(
                    (was - is).abs() <= TOLERANCE,
                    "{what}: {parent}->{child} was {was}, is {is}"
                );
            }
        }
    }
}

#[test]
fn a_target_where_the_clip_holds_the_end_keeps_the_pose() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let feet = feet_for(&model);
    let spine = node_named(&model, "spine_01");

    for (clip_name, ticks) in [("walk", 0), ("walk", 25), ("walk", 60), ("bent", 0)] {
        let unheld = playing(&model, clip_name, ticks);
        let clip = unheld.pose(&model);
        let own = |arm: Arm| anchored(&clip, spine, clip.nodes()[arm.grip]);
        let sole = |leg: Leg| FootTarget {
            point: origin(&clip, leg.sole),
            up: Vec3::Y,
        };
        let held = handing(
            &unheld,
            arms,
            Some(own(arms.left)),
            Some(own(arms.right)),
            1.0,
        );
        let both = planting(
            &held,
            feet,
            Some(sole(feet.left)),
            Some(sole(feet.right)),
            1.0,
        );

        let pose = both.pose(&model);

        assert_pose_kept(&pose, &clip, &format!("{clip_name} at tick {ticks}"));
    }
}

#[test]
fn a_straight_leg_bends_its_knee_forward() {
    let (_dir, model) = load_bent(35.0);
    let feet = feet_for(&model);
    let leg = feet.left;
    let unplanted = playing(&model, "walk", 0);
    let clip = unplanted.pose(&model);
    let straight = (origin(&clip, leg.calf) - origin(&clip, leg.thigh))
        .cross(origin(&clip, leg.foot) - origin(&clip, leg.thigh));
    assert!(straight.length() < 1e-6, "the clip's left leg is straight");

    for delta in [Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.0, 0.1, 0.15)] {
        let goal = origin(&clip, leg.sole) + delta;

        let pose = planting(&unplanted, feet, Some(upright(goal)), None, 1.0).pose(&model);

        let (along, side) = line_and_side(&pose, leg.thigh, leg.calf, leg.foot);
        let knee = origin(&pose, leg.calf) - origin(&pose, leg.thigh);
        assert!(
            (knee - along * knee.dot(along)).length() > 0.05,
            "{delta}: the knee bent"
        );
        let forward = (Vec3::Z - along * Vec3::Z.dot(along)).normalize();
        assert!(
            side.abs_diff_eq(forward, TOLERANCE),
            "{delta}: the knee bends {side}, not forward {forward}"
        );
        assert!(
            origin(&pose, leg.sole).distance(goal) <= TOLERANCE,
            "{delta}: the sole missed its target"
        );
    }
}

#[test]
fn a_direction_on_the_elbows_own_side_changes_nothing() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");

    for (clip_name, ticks, right, delta) in [
        ("walk", 60, true, Vec3::new(0.0, 0.0, 0.03)),
        ("walk", 60, true, Vec3::new(0.05, 0.1, 0.0)),
        ("walk", 60, true, Vec3::new(-0.1, -0.1, 0.1)),
        ("walk", 0, false, Vec3::new(0.15, -0.15, 0.2)),
        ("walk", 25, false, Vec3::new(0.15, -0.15, 0.2)),
    ] {
        let unheld = playing(&model, clip_name, ticks);
        let clip = unheld.pose(&model);
        let arm = if right { arms.right } else { arms.left };
        let goal = Affine3A::from_rotation_translation(
            rotation(&clip, arm.grip),
            origin(&clip, arm.grip) + delta,
        );
        let target = Some(anchored(&clip, spine, goal));
        let (left_target, right_target) = if right {
            (None, target)
        } else {
            (target, None)
        };
        let held = handing(&unheld, arms, left_target, right_target, 1.0);
        let plain = held.pose(&model);
        let (_, side) = line_and_side(&plain, arm.upper, arm.lower, arm.hand);
        let mut directed = held.clone();
        if right {
            directed.set_elbow_directions(None, Some(side * 3.0));
        } else {
            directed.set_elbow_directions(Some(side * 3.0), None);
        }

        let pose = directed.pose(&model);

        let what = format!("{clip_name} at tick {ticks}, right {right}, moved {delta}");
        for node in [arm.upper, arm.lower, arm.hand, arm.grip] {
            let moved = origin(&pose, node).distance(origin(&plain, node));
            assert!(moved <= 1e-4, "{what}: node {node} moved {moved} m");
            let turned = angle_between(rotation(&pose, node), rotation(&plain, node));
            assert!(
                turned <= 0.1_f32.to_radians(),
                "{what}: node {node} turned {} degrees",
                turned.to_degrees()
            );
        }
    }
}

#[test]
fn a_small_step_of_the_target_moves_the_joint_a_little() {
    for bend in [11.0_f32, 25.0, 60.0] {
        let (_dir, model) = load_bent(bend);
        let feet = feet_for(&model);
        let leg = feet.left;
        let unplanted = playing(&model, "bent", 0);
        let clip = unplanted.pose(&model);
        let mut last: Option<(Vec3, Vec3)> = None;

        for millimetres in 0..=300_u16 {
            let lift = f32::from(millimetres) * 0.001;
            let goal = origin(&clip, leg.sole) + Vec3::new(0.0, lift, 0.0);

            let pose = planting(&unplanted, feet, Some(upright(goal)), None, 1.0).pose(&model);

            assert_all_finite(&pose, "stepped leg");
            let (knee, foot) = (origin(&pose, leg.calf), origin(&pose, leg.foot));
            if let Some((was_knee, was_foot)) = last {
                let jump = knee.distance(was_knee);
                assert!(
                    jump <= 0.01,
                    "bend {bend}: the knee jumped {jump} m when the foot rose to {lift} m"
                );
                assert!(
                    foot.distance(was_foot) <= 0.01,
                    "bend {bend}: the ankle jumped at lift {lift}"
                );
            }
            last = Some((knee, foot));
        }
    }
}

fn shared_model() -> &'static (TempDir, Model) {
    static MODEL: OnceLock<(TempDir, Model)> = OnceLock::new();
    MODEL.get_or_init(|| load_bent(30.0))
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn any_reachable_target_keeps_lengths_and_finite_nodes(
        leg_not_arm in any::<bool>(),
        right in any::<bool>(),
        toward in prop::array::uniform3(-1.0_f32..1.0),
        distance in 0.3_f32..0.85,
        turn in prop::array::uniform3(-3.0_f32..3.0),
        weight in 0.0_f32..=1.0,
        full in any::<bool>(),
    ) {
        let toward = Vec3::from(toward);
        prop_assume!(toward.length() > 0.1);
        let (_, model) = shared_model();
        let weight = if full { 1.0 } else { weight };
        let turn = Quat::from_euler(EulerRot::YXZ, turn[0], turn[1], turn[2]);
        let (pose, clip, bones) = if leg_not_arm {
            let feet = feet_for(model);
            let leg = if right { feet.right } else { feet.left };
            let unplanted = playing(model, "bent", 0);
            let clip = unplanted.pose(model);
            let point = origin(&clip, leg.thigh)
                + toward.normalize() * distance
                + (origin(&clip, leg.sole) - origin(&clip, leg.foot));
            let target = Some(FootTarget { point, up: turn * Vec3::Y });
            let (left_target, right_target) = if right { (None, target) } else { (target, None) };
            let pose = planting(&unplanted, feet, left_target, right_target, weight).pose(model);
            (pose, clip, vec![(leg.thigh, leg.calf), (leg.calf, leg.foot), (leg.foot, leg.sole)])
        } else {
            let arms = arms_for(model);
            let arm = if right { arms.right } else { arms.left };
            let spine = node_named(model, "spine_01");
            let unheld = playing(model, "walk", 25);
            let clip = unheld.pose(model);
            let goal = Affine3A::from_rotation_translation(
                turn,
                origin(&clip, arm.upper) + toward.normalize() * distance.min(0.38),
            );
            let target = Some(anchored(&clip, spine, goal));
            let (left_target, right_target) = if right { (None, target) } else { (target, None) };
            let pose = handing(&unheld, arms, left_target, right_target, weight).pose(model);
            (pose, clip, vec![(arm.upper, arm.lower), (arm.lower, arm.hand), (arm.hand, arm.grip)])
        };

        for node in pose.nodes() {
            prop_assert!(
                node.to_cols_array().iter().all(|v| v.is_finite()),
                "non-finite node {node:?} for weight {weight}"
            );
        }
        for (parent, child) in bones {
            let (was, is) = (length(&clip, parent, child), length(&pose, parent, child));
            prop_assert!(
                (was - is).abs() <= TOLERANCE,
                "{parent}->{child} was {was}, is {is} for weight {weight}"
            );
        }
    }
}

fn assert_sound(pose: &Pose, clip: &Pose, bones: [(usize, usize); 3], what: &str) {
    assert_all_finite(pose, what);
    for (parent, child) in bones {
        let (was, is) = (length(clip, parent, child), length(pose, parent, child));
        assert!(
            (was - is).abs() <= TOLERANCE,
            "{what}: {parent}->{child} was {was}, is {is}"
        );
    }
}

fn arm_bones(arm: Arm) -> [(usize, usize); 3] {
    [
        (arm.upper, arm.lower),
        (arm.lower, arm.hand),
        (arm.hand, arm.grip),
    ]
}

fn leg_bones(leg: Leg) -> [(usize, usize); 3] {
    [
        (leg.thigh, leg.calf),
        (leg.calf, leg.foot),
        (leg.foot, leg.sole),
    ]
}

fn set_elbow(animator: &mut Animator, right: bool, direction: Vec3) {
    if right {
        animator.set_elbow_directions(None, Some(direction));
    } else {
        animator.set_elbow_directions(Some(direction), None);
    }
}

#[test]
fn a_goal_exactly_at_the_root_keeps_lengths_and_finite_nodes_with_or_without_a_direction() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let feet = feet_for(&model);
    let spine = node_named(&model, "spine_01");

    for (clip_name, ticks) in [("walk", 0), ("walk", 60), ("bent", 0)] {
        let unheld = playing(&model, clip_name, ticks);
        let clip = unheld.pose(&model);
        for (right, arm) in [(false, arms.left), (true, arms.right)] {
            let grip = Affine3A::from_rotation_translation(
                rotation(&clip, arm.grip),
                origin(&clip, arm.upper) + origin(&clip, arm.grip) - origin(&clip, arm.hand),
            );
            let target = Some(anchored(&clip, spine, grip));
            let (left_target, right_target) = if right {
                (None, target)
            } else {
                (target, None)
            };
            let held = handing(&unheld, arms, left_target, right_target, 1.0);
            for direction in [None, Some(Vec3::Y), Some(Vec3::new(1.0, -1.0, 0.5))] {
                let mut directed = held.clone();
                if let Some(direction) = direction {
                    set_elbow(&mut directed, right, direction);
                }

                let pose = directed.pose(&model);

                let what = format!("{clip_name} {ticks}, right {right}, direction {direction:?}");
                assert_sound(&pose, &clip, arm_bones(arm), &what);
            }
        }
        for (right, leg) in [(false, feet.left), (true, feet.right)] {
            let point =
                origin(&clip, leg.thigh) + origin(&clip, leg.sole) - origin(&clip, leg.foot);
            let target = Some(upright(point));
            let (left_target, right_target) = if right {
                (None, target)
            } else {
                (target, None)
            };

            let pose = planting(&unheld, feet, left_target, right_target, 1.0).pose(&model);

            let what = format!("{clip_name} {ticks}, right leg {right}");
            assert_sound(&pose, &clip, leg_bones(leg), &what);
        }
    }
}

#[test]
fn a_direction_parallel_or_anti_parallel_to_the_line_poses_as_no_direction() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");

    for (ticks, right, delta) in [
        (60, true, Vec3::new(0.0, 0.0, 0.03)),
        (60, true, Vec3::new(0.05, 0.1, 0.0)),
        (25, false, Vec3::new(0.15, -0.15, 0.2)),
    ] {
        let unheld = playing(&model, "walk", ticks);
        let clip = unheld.pose(&model);
        let arm = if right { arms.right } else { arms.left };
        let goal = Affine3A::from_rotation_translation(
            rotation(&clip, arm.grip),
            origin(&clip, arm.grip) + delta,
        );
        let target = Some(anchored(&clip, spine, goal));
        let (left_target, right_target) = if right {
            (None, target)
        } else {
            (target, None)
        };
        let held = handing(&unheld, arms, left_target, right_target, 1.0);
        let plain = held.pose(&model);
        let (along, _) = line_and_side(&plain, arm.upper, arm.lower, arm.hand);

        for direction in [along * 3.0, -along * 3.0] {
            let mut directed = held.clone();
            set_elbow(&mut directed, right, direction);

            let pose = directed.pose(&model);

            let what = format!("tick {ticks}, right {right}, {direction}");
            assert_all_finite(&pose, &what);
            assert_pose_kept(&pose, &plain, &what);
        }
    }
}

#[test]
fn a_clip_bend_just_above_the_plane_threshold_keeps_lengths_and_the_sole_on_target() {
    // Half the knee bend is the angle of the knee off the hip-to-ankle line: 0.00011 rad is just
    // above the 0.0001 of the thigh that counts as a bend.
    let bend = (2.2e-4_f32).to_degrees();
    let (_dir, model) = load_bent(bend);
    let feet = feet_for(&model);
    let leg = feet.left;
    let unplanted = playing(&model, "bent", 0);
    let clip = unplanted.pose(&model);
    let hip = origin(&clip, leg.thigh);
    let sole_from_ankle = origin(&clip, leg.sole) - origin(&clip, leg.foot);

    for axis in [Vec3::NEG_X, Vec3::Y] {
        for degrees in [30.0_f32, 170.0] {
            let around = Quat::from_axis_angle(axis, degrees.to_radians());
            let point = hip + around * (origin(&clip, leg.foot) - hip) + sole_from_ankle;

            let pose = planting(&unplanted, feet, Some(upright(point)), None, 1.0).pose(&model);

            let what = format!("{degrees} degrees about {axis}");
            assert_sound(&pose, &clip, leg_bones(leg), &what);
            let at = origin(&pose, leg.sole);
            assert!(
                at.distance(point) <= 1e-3,
                "{what}: the sole is {} m from its target",
                at.distance(point)
            );
        }
    }
}

/// The angle in radians from `a` to `b` about the unit `axis`.
fn signed_angle(a: Vec3, b: Vec3, axis: Vec3) -> f32 {
    axis.dot(a.cross(b)).atan2(a.dot(b))
}

#[test]
fn a_direction_at_part_weight_swings_from_the_side_the_moved_hand_has_without_one() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let arm = arms.right;
    let spine = node_named(&model, "spine_01");
    let unheld = playing(&model, "walk", 60);
    let clip = unheld.pose(&model);
    let goal = Affine3A::from_rotation_translation(
        rotation(&clip, arm.grip),
        origin(&clip, arm.grip) + Vec3::new(0.05, 0.1, 0.0),
    );
    let target = Some(anchored(&clip, spine, goal));
    let full = handing(&unheld, arms, None, target, 1.0).pose(&model);
    let (along, side) = line_and_side(&full, arm.upper, arm.lower, arm.hand);
    let direction = Quat::from_axis_angle(along, 2.0) * side;
    let mut swings = Vec::new();

    for weight in [0.0_f32, 0.5, 1.0] {
        let held = handing(&unheld, arms, None, target, weight);
        let (line, plain_side) = {
            let plain = held.pose(&model);
            let (line, plain_side) = line_and_side(&plain, arm.upper, arm.lower, arm.hand);
            (line, plain_side)
        };
        let mut directed = held.clone();
        set_elbow(&mut directed, true, direction);

        let pose = directed.pose(&model);

        let (_, posed_side) = line_and_side(&pose, arm.upper, arm.lower, arm.hand);
        let square = (direction - line * direction.dot(line)).normalize();
        let wanted = weight * signed_angle(plain_side, square, line);
        let swung = signed_angle(plain_side, posed_side, line);
        assert!(
            (swung - wanted).abs() <= TOLERANCE,
            "weight {weight}: the elbow swung {swung} rad, not {wanted}"
        );
        swings.push(swung);
    }
    assert!(swings[1].abs() > 0.1, "half weight does swing the elbow");
    assert!(
        swings[1].abs() < swings[2].abs() || (swings[1] - swings[2]).abs() <= TOLERANCE,
        "half weight swings no further than full: {swings:?}"
    );
}

#[test]
fn a_goal_on_or_a_hair_off_the_clip_ankle_of_a_bent_leg_keeps_every_node() {
    for bend in [11.0_f32, 60.0] {
        let (_dir, model) = load_bent(bend);
        let feet = feet_for(&model);
        let leg = feet.left;
        let unplanted = playing(&model, "bent", 0);
        let clip = unplanted.pose(&model);
        let hip = origin(&clip, leg.thigh);

        for (radians, metres) in [(0.0_f32, 1e-4_f32), (1e-4, 2e-4)] {
            let around = Quat::from_rotation_x(radians);
            let point = hip + around * (origin(&clip, leg.sole) - hip);

            let pose = planting(&unplanted, feet, Some(upright(point)), None, 1.0).pose(&model);

            for node in 0..clip.nodes().len() {
                let moved = origin(&pose, node).distance(origin(&clip, node));
                assert!(
                    moved <= metres,
                    "bend {bend}, {radians} rad: node {node} moved {moved} m"
                );
                let turned = angle_between(rotation(&pose, node), rotation(&clip, node));
                assert!(
                    turned <= 0.1_f32.to_radians(),
                    "bend {bend}, {radians} rad: node {node} turned {} degrees",
                    turned.to_degrees()
                );
            }
        }
    }
}

fn load_hanging() -> (TempDir, Model) {
    let (dir, path) = write_humanoid(&HumanoidSpec {
        soles: true,
        arms_down: true,
        ..HumanoidSpec::default()
    });
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

/// A few millimetres each way: back, forward and to either side, each also a little closer to
/// the root so the limb is not quite straight.
const NUDGES: [Vec3; 4] = [
    Vec3::new(0.0, 0.003, -0.003),
    Vec3::new(0.0, 0.003, 0.003),
    Vec3::new(0.003, 0.003, 0.0),
    Vec3::new(-0.003, 0.003, 0.0),
];

/// Each bone of the limb `root`, `mid`, `end` turned from the clip by no more than the tilt of
/// its line plus the bend of the joint, and no more than 0.1 degrees besides: a twist about the
/// bone's length would show here.
fn assert_bones_turn_a_little(pose: &Pose, clip: &Pose, limb: [usize; 3], what: &str) {
    let [root, mid, end] = limb;
    let clip_line = (origin(clip, end) - origin(clip, root)).normalize();
    let along = (origin(pose, end) - origin(pose, root)).normalize();
    let tilt = gap(clip_line, along);
    for (bone, from, to) in [(root, root, mid), (mid, mid, end)] {
        let new_direction = (origin(pose, to) - origin(pose, from)).normalize();
        let allowed = tilt + gap(along, new_direction) + 0.1_f32.to_radians();
        let turned = angle_between(rotation(pose, bone), rotation(clip, bone));
        assert!(
            turned <= allowed,
            "{what}: bone {bone} turned {} degrees, at most {} allowed",
            turned.to_degrees(),
            allowed.to_degrees()
        );
    }
}

#[test]
fn a_hand_nudged_on_a_straight_hanging_arm_turns_each_bone_a_little_and_bends_the_elbow_down() {
    let (_dir, model) = load_hanging();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = playing(&model, "arms_down", 0);
    let clip = unheld.pose(&model);

    for (right, arm) in [(false, arms.left), (true, arms.right)] {
        let straight = (origin(&clip, arm.lower) - origin(&clip, arm.upper))
            .cross(origin(&clip, arm.hand) - origin(&clip, arm.upper));
        assert!(straight.length() < 1e-6, "the clip's arm is straight");
        for nudge in NUDGES {
            for with_direction in [false, true] {
                let goal = Affine3A::from_rotation_translation(
                    rotation(&clip, arm.grip),
                    origin(&clip, arm.grip) + nudge,
                );
                let target = Some(anchored(&clip, spine, goal));
                let (left_target, right_target) = if right {
                    (None, target)
                } else {
                    (target, None)
                };
                let mut held = handing(&unheld, arms, left_target, right_target, 1.0);
                let plain = held.pose(&model);
                let (along, side) = line_and_side(&plain, arm.upper, arm.lower, arm.hand);
                if with_direction {
                    set_elbow(&mut held, right, side * 3.0);
                }

                let pose = held.pose(&model);

                let what = format!("right {right}, nudge {nudge}, direction {with_direction}");
                assert_sound(&pose, &clip, arm_bones(arm), &what);
                assert!(
                    origin(&pose, arm.grip).distance(Vec3::from(goal.translation)) <= TOLERANCE,
                    "{what}: the grip missed its target"
                );
                let down = (Vec3::NEG_Y - along * Vec3::NEG_Y.dot(along)).normalize();
                let (_, posed_side) = line_and_side(&pose, arm.upper, arm.lower, arm.hand);
                assert!(
                    posed_side.abs_diff_eq(down, TOLERANCE),
                    "{what}: the elbow bends {posed_side}, not down {down}"
                );
                assert_bones_turn_a_little(&pose, &clip, [arm.upper, arm.lower, arm.hand], &what);
            }
        }
    }
}

#[test]
fn a_foot_nudged_on_a_straight_leg_turns_each_bone_a_little_and_bends_the_knee_forward() {
    let (_dir, model) = load_bent(35.0);
    let feet = feet_for(&model);
    let unplanted = playing(&model, "walk", 0);
    let clip = unplanted.pose(&model);

    for (right, leg) in [(false, feet.left), (true, feet.right)] {
        for nudge in NUDGES {
            let goal = origin(&clip, leg.sole) + nudge;
            let target = Some(upright(goal));
            let (left_target, right_target) = if right {
                (None, target)
            } else {
                (target, None)
            };

            let pose = planting(&unplanted, feet, left_target, right_target, 1.0).pose(&model);

            let what = format!("right {right}, nudge {nudge}");
            assert_sound(&pose, &clip, leg_bones(leg), &what);
            assert!(
                origin(&pose, leg.sole).distance(goal) <= TOLERANCE,
                "{what}: the sole missed its target"
            );
            let (along, side) = line_and_side(&pose, leg.thigh, leg.calf, leg.foot);
            let forward = (Vec3::Z - along * Vec3::Z.dot(along)).normalize();
            assert!(
                side.abs_diff_eq(forward, TOLERANCE),
                "{what}: the knee bends {side}, not forward {forward}"
            );
            assert_bones_turn_a_little(&pose, &clip, [leg.thigh, leg.calf, leg.foot], &what);
        }
    }
}

#[test]
fn a_straight_clip_arm_turns_each_bone_by_the_least_that_places_it() {
    for (name, (_dir, model), clip_name) in [
        ("out to the side", load_bent(35.0), "walk"),
        ("hanging", load_hanging(), "arms_down"),
    ] {
        let arms = arms_for(&model);
        let arm = arms.left;
        let spine = node_named(&model, "spine_01");
        let unheld = playing(&model, clip_name, 0);
        let clip = unheld.pose(&model);

        for delta in [Vec3::new(0.15, -0.15, 0.2), Vec3::new(0.1, 0.2, 0.2)] {
            let goal = Affine3A::from_rotation_translation(
                rotation(&clip, arm.grip),
                origin(&clip, arm.grip) + delta,
            );
            let target = Some(anchored(&clip, spine, goal));
            for direction in [None, Some(Vec3::NEG_Y), Some(Vec3::Z)] {
                let mut held = handing(&unheld, arms, target, None, 1.0);
                if let Some(direction) = direction {
                    set_elbow(&mut held, false, direction);
                }

                let pose = held.pose(&model);

                let bone = |pose: &Pose, from: usize, to: usize| {
                    (origin(pose, to) - origin(pose, from)).normalize()
                };
                let turn = |node: usize| rotation(&pose, node) * rotation(&clip, node).inverse();
                let upper = Quat::from_rotation_arc(
                    bone(&clip, arm.upper, arm.lower),
                    bone(&pose, arm.upper, arm.lower),
                );
                let lower = Quat::from_rotation_arc(
                    upper * bone(&clip, arm.lower, arm.hand),
                    bone(&pose, arm.lower, arm.hand),
                ) * upper;
                for (node, least) in [(arm.upper, upper), (arm.lower, lower)] {
                    let off = angle_between(turn(node), least).to_degrees();
                    assert!(
                        off <= 0.1,
                        "arm {name}, moved {delta}, direction {direction:?}: node {node} is {off} degrees off"
                    );
                }
            }
        }
    }
}

/// Where a pointed elbow stood, and for a bent clip arm how both bones were turned, before the
/// clip's side turned with the limb: `(tick, right arm, hand moved by, direction, elbow, turns)`.
type Pointed = (u32, bool, Vec3, Vec3, Vec3, Option<(Quat, Quat)>);

const POINTED: [Pointed; 3] = [
    (
        0,
        false,
        Vec3::new(0.15, -0.15, 0.2),
        Vec3::NEG_Y,
        Vec3::new(-0.384_721_64, 1.282_405_4, 0.092_360_854),
        None,
    ),
    (
        0,
        false,
        Vec3::new(0.15, -0.15, 0.2),
        Vec3::Z,
        Vec3::new(-0.368_890_73, 1.436_666_1, 0.239_717_96),
        None,
    ),
    (
        60,
        true,
        Vec3::new(-0.1, -0.1, 0.1),
        Vec3::NEG_Y,
        Vec3::new(0.343_183_76, 1.289_790_9, 0.159_092_9),
        Some((
            Quat::from_xyzw(-0.488_992_6, -0.021_777_904, -0.510_770_4, 0.706_771_4),
            Quat::from_xyzw(-0.488_992_54, -0.021_777_883, -0.510_770_4, 0.706_771_4),
        )),
    ),
];

#[test]
fn a_pointed_elbow_stays_where_it_was_and_a_bent_arm_keeps_its_turn() {
    let (_dir, model) = load_bent(35.0);
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");

    for (ticks, right, delta, direction, elbow, turns) in POINTED {
        let unheld = playing(&model, "walk", ticks);
        let clip = unheld.pose(&model);
        let arm = if right { arms.right } else { arms.left };
        let goal = Affine3A::from_rotation_translation(
            rotation(&clip, arm.grip),
            origin(&clip, arm.grip) + delta,
        );
        let target = Some(anchored(&clip, spine, goal));
        let (left_target, right_target) = if right {
            (None, target)
        } else {
            (target, None)
        };
        let mut held = handing(&unheld, arms, left_target, right_target, 1.0);
        set_elbow(&mut held, right, direction);

        let pose = held.pose(&model);

        let what = format!("tick {ticks}, right {right}, direction {direction}");
        let off = origin(&pose, arm.lower).distance(elbow);
        assert!(
            off <= 1e-4,
            "{what}: the elbow is {off} m off, at {:?}",
            origin(&pose, arm.lower)
        );
        let Some((upper, lower)) = turns else {
            continue;
        };
        for (bone, before) in [(arm.upper, upper), (arm.lower, lower)] {
            let turned = angle_between(rotation(&pose, bone), before).to_degrees();
            assert!(turned <= 0.1, "{what}: node {bone} turned {turned} degrees");
        }
    }
}
