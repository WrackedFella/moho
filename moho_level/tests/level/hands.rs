//! A character's hands on targets anchored to a posed node: the arms reach them with the same
//! two-bone solve as the feet, never stretching a bone. Everything runs on the `walk` clip of
//! the support humanoid (right grip `ik_hand_gun`, left grip `hand_l`, anchor `spine_01`).
//! At tick 0 both arms lie straight along X; at tick 60 (t = 1 s) `hand_r` is swung 0.4 m
//! forward, so the right elbow is bent. Positions are within 1e-3 m and angles within 1e-3 rad.

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{
    AimLink, Animator, Arm, Arms, ClipPlayer, Feet, FootTarget, HandTarget, Leg, Playback, Pose,
};
use moho_level::humanoid::{Bone, Humanoid};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{HumanoidSpec, write_humanoid};

mod elbows;

const TICK: f32 = 1.0 / 60.0;

const TOLERANCE: f32 = 1e-3;

fn load_with(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn load() -> (TempDir, Model) {
    load_with(&HumanoidSpec::default())
}

/// A looping `walk` animator advanced `ticks` ticks.
fn walking(model: &Model, ticks: u32) -> Animator {
    let mut animator =
        Animator::new(ClipPlayer::new(model, "walk", Playback::Loop).expect("walk exists"));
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

fn length(pose: &Pose, parent: usize, child: usize) -> f32 {
    origin(pose, parent).distance(origin(pose, child))
}

fn pose_bits(pose: &Pose) -> Vec<[u32; 12]> {
    pose.nodes()
        .iter()
        .map(|m: &Affine3A| m.to_cols_array().map(f32::to_bits))
        .collect()
}

/// A target that rides `anchor` as `base` poses it, meeting `world` there.
fn anchored(base: &Pose, anchor: usize, world: Affine3A) -> HandTarget {
    HandTarget {
        anchor,
        offset: base.nodes()[anchor].inverse() * world,
    }
}

/// Where `target` lands in `base`.
fn resolved(base: &Pose, target: &HandTarget) -> Affine3A {
    base.nodes()[target.anchor] * target.offset
}

/// `animator` with `arms`, the two targets and `weight` set.
fn holding(
    animator: &Animator,
    arms: Arms,
    left: Option<HandTarget>,
    right: Option<HandTarget>,
    weight: f32,
) -> Animator {
    let mut holding = animator.clone();
    holding.set_arms(Some(arms));
    holding.set_hand_targets(left, right);
    holding.set_hand_weight(weight);
    holding
}

/// A point `delta` from `arm`'s shoulder in `clip`, facing `turn`.
fn near_shoulder(clip: &Pose, arm: Arm, delta: Vec3, turn: Quat) -> Affine3A {
    Affine3A::from_rotation_translation(turn, origin(clip, arm.upper) + delta)
}

const LEFT_DELTA: Vec3 = Vec3::new(0.15, -0.15, 0.2);
const RIGHT_DELTA: Vec3 = Vec3::new(-0.1, -0.15, 0.15);

fn assert_meets(pose: &Pose, grip: usize, goal: Affine3A, what: &str) {
    let (at, want) = (origin(pose, grip), Vec3::from(goal.translation));
    assert!(
        at.distance(want) <= TOLERANCE,
        "{what}: grip origin {at} is {} from {want}",
        at.distance(want)
    );
    let turned = angle_between(rotation(pose, grip), Quat::from_mat3a(&goal.matrix3));
    assert!(turned <= TOLERANCE, "{what}: grip is {turned} rad off");
}

fn assert_arm_lengths_kept(clip: &Pose, pose: &Pose, arm: Arm, what: &str) {
    for (parent, child) in [
        (arm.upper, arm.lower),
        (arm.lower, arm.hand),
        (arm.hand, arm.grip),
    ] {
        let (was, is) = (length(clip, parent, child), length(pose, parent, child));
        assert!(
            (was - is).abs() <= TOLERANCE,
            "{what}: {parent}->{child} was {was}, is {is}"
        );
    }
}

/// Every node of `arm`'s subtree is bit-equal in `a` and `b`.
fn assert_arm_bit_equal(a: &Pose, b: &Pose, arm: Arm, what: &str) {
    let (bits_a, bits_b) = (pose_bits(a), pose_bits(b));
    for node in [arm.upper, arm.lower, arm.hand, arm.grip] {
        assert_eq!(bits_a[node], bits_b[node], "{what}: node {node}");
    }
}

#[test]
fn both_hands_meet_a_rifle_pulled_back_0_2_m_along_its_bore() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 60);
    let clip = unheld.pose(&model);
    // The rifle's grips, 0.2 m apart along its bore (+Z), the pull-back moving both back along it.
    let rifle = |pull: f32| {
        [
            Affine3A::from_translation(Vec3::new(0.05, 1.3, 0.15 - pull)),
            Affine3A::from_translation(Vec3::new(0.05, 1.3, 0.35 - pull)),
        ]
    };
    for pull in [0.0, 0.2] {
        let [grip_r, grip_l] = rifle(pull);
        assert!(
            Vec3::from(grip_r.translation).distance(origin(&clip, arms.right.upper)) < 0.5
                && Vec3::from(grip_l.translation).distance(origin(&clip, arms.left.upper)) < 0.5,
            "the fixture keeps both grips within 0.5 m of their shoulders at pull {pull}"
        );
    }

    let [grip_r, grip_l] = rifle(0.0);
    let held = holding(
        &unheld,
        arms,
        Some(anchored(&clip, spine, grip_l)),
        Some(anchored(&clip, spine, grip_r)),
        1.0,
    );
    let before = held.pose(&model);
    let [grip_r, grip_l] = rifle(0.2);
    let pulled = holding(
        &unheld,
        arms,
        Some(anchored(&clip, spine, grip_l)),
        Some(anchored(&clip, spine, grip_r)),
        1.0,
    );

    let after = pulled.pose(&model);

    assert_meets(&before, arms.right.grip, rifle(0.0)[0], "right, before");
    assert_meets(&before, arms.left.grip, rifle(0.0)[1], "left, before");
    assert_meets(&after, arms.right.grip, grip_r, "right, pulled back");
    assert_meets(&after, arms.left.grip, grip_l, "left, pulled back");
    assert_arm_lengths_kept(&clip, &after, arms.right, "right");
    assert_arm_lengths_kept(&clip, &after, arms.left, "left");
    let moved = origin(&after, arms.right.grip) - origin(&before, arms.right.grip);
    assert!(
        moved.abs_diff_eq(Vec3::new(0.0, 0.0, -0.2), TOLERANCE),
        "the right grip moved {moved}, not 0.2 m back"
    );
}

#[test]
fn weight_zero_is_bit_equal_to_the_pose_without_hand_targets() {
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

    let zero = holding(&unheld, arms, Some(left), Some(right), 0.0).pose(&model);

    assert_eq!(pose_bits(&zero), pose_bits(&clip));
    let full = holding(&unheld, arms, Some(left), Some(right), 1.0).pose(&model);
    assert_ne!(
        pose_bits(&full),
        pose_bits(&clip),
        "the same targets at weight 1 do move the arms"
    );
}

#[test]
fn a_target_2_m_from_the_shoulder_straightens_the_arm_toward_it() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    for (right, toward, turn) in [
        (false, Vec3::new(0.6, 0.3, 0.7).normalize(), Quat::IDENTITY),
        (
            true,
            Vec3::new(-0.5, 0.2, 0.8).normalize(),
            Quat::from_rotation_y(0.9),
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

        let pose = held.pose(&model);

        // The grip turns by the whole way to the target rotation (weight 1), carrying its
        // offset from the wrist with it; the wrist goal is the target less that offset.
        let grip_offset = origin(&clip, arm.grip) - origin(&clip, arm.hand);
        let turned_offset = (turn * rotation(&clip, arm.grip).inverse()) * grip_offset;
        let wrist_goal = shoulder + toward * 2.0 - turned_offset;
        let along = (wrist_goal - shoulder).normalize();
        let reach = length(&clip, arm.upper, arm.lower) + length(&clip, arm.lower, arm.hand);
        let wrist = origin(&pose, arm.hand);
        assert!(
            wrist.distance(shoulder + along * reach) <= TOLERANCE,
            "right {right}: the wrist {wrist} is not at full reach {reach} toward its goal {wrist_goal}"
        );
        assert_arm_lengths_kept(&clip, &pose, arm, "the reaching arm");
        assert!(
            origin(&pose, arm.upper).distance(shoulder) <= TOLERANCE,
            "right {right}: the shoulder stays"
        );
        assert!(
            origin(&pose, arm.grip).distance(wrist + turned_offset) <= TOLERANCE,
            "right {right}: the grip keeps its turned offset from the wrist"
        );
        assert!(
            angle_between(rotation(&pose, arm.grip), turn) <= TOLERANCE,
            "right {right}: the grip faces the target"
        );
    }
}

#[test]
fn two_runs_with_the_same_hand_targets_are_bit_equal_at_tick_130() {
    let run = || {
        let (_dir, model) = load();
        let arms = arms_for(&model);
        let mut animator = walking(&model, 0);
        animator.set_arms(Some(arms));
        for tick in 0..130_u32 {
            animator.advance(&model, TICK);
            if tick % 40 == 0 {
                let lift = 0.01 * tick as f32 / 40.0;
                let spine = node_named(&model, "spine_01");
                let at = |x: f32, z: f32| HandTarget {
                    anchor: spine,
                    offset: Affine3A::from_rotation_translation(
                        Quat::from_rotation_y(lift),
                        Vec3::new(x, 0.15 - lift, z),
                    ),
                };
                animator.set_hand_targets(Some(at(-0.05, 0.2)), Some(at(0.05, 0.15)));
                animator.set_hand_weight(1.0);
            }
        }
        let mut unheld = animator.clone();
        unheld.set_arms(None);
        (
            pose_bits(&animator.pose(&model)),
            pose_bits(&unheld.pose(&model)),
        )
    };

    let (first, unheld) = run();
    let (second, _) = run();

    assert_eq!(first, second);
    assert_ne!(first, unheld, "the hand targets did move the arms");
}

#[test]
fn no_arms_or_no_targets_is_bit_equal_to_the_unheld_pose() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 10);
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
    let mut no_arms = holding(&unheld, arms, Some(left), Some(right), 1.0);
    no_arms.set_arms(None);
    let no_targets = holding(&unheld, arms, None, None, 1.0);

    let without_arms = no_arms.pose(&model);
    let without_targets = no_targets.pose(&model);

    assert_eq!(pose_bits(&without_arms), pose_bits(&clip));
    assert_eq!(pose_bits(&without_targets), pose_bits(&clip));
    let held = holding(&unheld, arms, Some(left), Some(right), 1.0).pose(&model);
    assert_ne!(
        pose_bits(&held),
        pose_bits(&clip),
        "arms and targets do move the arms"
    );
}

#[test]
fn targets_anchored_on_the_chest_follow_a_40_degree_aim_yaw() {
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
    let mut yawing = unheld.clone();
    yawing.set_aim_chain([AimLink {
        node: spine,
        pitch_share: 0.0,
        yaw_share: 1.0,
        look_share: 0.0,
    }]);
    yawing.set_aim_yaw(40.0_f32.to_radians());
    let yawed = yawing.pose(&model);

    let pose = holding(&yawing, arms, Some(left), Some(right), 1.0).pose(&model);

    assert_meets(&pose, arms.left.grip, resolved(&yawed, &left), "left");
    assert_meets(&pose, arms.right.grip, resolved(&yawed, &right), "right");
    assert!(
        origin(&yawed, arms.left.grip).distance(origin(&clip, arms.left.grip)) > 0.05,
        "the yaw moved the chest, so the targets moved with it"
    );
    assert_arm_lengths_kept(&yawed, &pose, arms.left, "left");
    assert_arm_lengths_kept(&yawed, &pose, arms.right, "right");

    // The pelvis is below the chain, so the yaw does not turn it: targets on it stay put.
    let pelvis = node_named(&model, "pelvis");
    let left_fixed = anchored(
        &clip,
        pelvis,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right_fixed = anchored(
        &clip,
        pelvis,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );

    let fixed = holding(&yawing, arms, Some(left_fixed), Some(right_fixed), 1.0).pose(&model);

    assert_meets(
        &fixed,
        arms.left.grip,
        resolved(&clip, &left_fixed),
        "left on the pelvis",
    );
    assert_meets(
        &fixed,
        arms.right.grip,
        resolved(&clip, &right_fixed),
        "right on the pelvis",
    );
    assert_arm_lengths_kept(&yawed, &fixed, arms.left, "left on the pelvis");
    assert_arm_lengths_kept(&yawed, &fixed, arms.right, "right on the pelvis");
}

/// The feet of the support humanoid, as a game would resolve them.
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

#[test]
fn targets_ride_the_pelvis_drop_of_planted_feet() {
    let (_dir, model) = load_with(&HumanoidSpec {
        soles: true,
        ..HumanoidSpec::default()
    });
    let arms = arms_for(&model);
    let feet = feet_for(&model);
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
    let low = Vec3::new(0.0, -0.2, 0.0);
    let mut planting = unheld.clone();
    planting.set_feet(Some(feet));
    planting.set_foot_targets(
        Some(FootTarget {
            point: origin(&clip, feet.left.sole) + low,
            up: Vec3::Y,
        }),
        Some(FootTarget {
            point: origin(&clip, feet.right.sole) + low,
            up: Vec3::Y,
        }),
    );
    planting.set_foot_weight(1.0);
    let planted = planting.pose(&model);

    let pose = holding(&planting, arms, Some(left), Some(right), 1.0).pose(&model);

    assert!(
        origin(&planted, spine).distance(origin(&clip, spine) + low) <= TOLERANCE,
        "the feet dropped the chest 0.2 m"
    );
    assert_meets(&pose, arms.left.grip, resolved(&planted, &left), "left");
    assert_meets(&pose, arms.right.grip, resolved(&planted, &right), "right");
    assert_arm_lengths_kept(&planted, &pose, arms.left, "left");
    assert_arm_lengths_kept(&planted, &pose, arms.right, "right");
}

#[test]
fn half_weight_lands_the_grip_halfway_and_turns_it_halfway() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let turn_left = Quat::from_rotation_z(0.8);
    let turn_right = Quat::from_rotation_y(60.0_f32.to_radians());
    let left = near_shoulder(&clip, arms.left, LEFT_DELTA, turn_left);
    let right = near_shoulder(&clip, arms.right, RIGHT_DELTA, turn_right);
    let held = holding(
        &unheld,
        arms,
        Some(anchored(&clip, spine, left)),
        Some(anchored(&clip, spine, right)),
        0.5,
    );

    let pose = held.pose(&model);

    for (arm, goal, what) in [(arms.left, left, "left"), (arms.right, right, "right")] {
        let halfway = Affine3A::from_rotation_translation(
            rotation(&clip, arm.grip).slerp(Quat::from_mat3a(&goal.matrix3), 0.5),
            origin(&clip, arm.grip).lerp(Vec3::from(goal.translation), 0.5),
        );
        assert_meets(&pose, arm.grip, halfway, what);
        assert_arm_lengths_kept(&clip, &pose, arm, what);
    }
}

#[test]
fn a_grip_on_the_hand_itself_needs_no_offset() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    assert_eq!(arms.left.grip, arms.left.hand, "the left grip is the hand");
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let goal = near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::from_rotation_z(0.8));
    let held = holding(&unheld, arms, Some(anchored(&clip, spine, goal)), None, 1.0);

    let pose = held.pose(&model);

    assert_meets(&pose, arms.left.hand, goal, "the hand");
    assert_arm_lengths_kept(&clip, &pose, arms.left, "left");
    assert_arm_bit_equal(&pose, &clip, arms.right, "the untargeted right arm");
}

#[test]
fn targets_and_weight_hold_across_advances_until_set_again() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let mut animator = walking(&model, 0);
    assert_eq!(animator.hand_targets(), [None, None], "none until set");
    assert_eq!(animator.hand_weight(), 0.0, "weight 0 until set");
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

    for _ in 0..30 {
        animator.advance(&model, TICK);
    }

    assert_eq!(animator.hand_targets(), [Some(left), Some(right)]);
    assert_eq!(animator.hand_weight(), 1.0);
    let mut unheld = animator.clone();
    unheld.set_arms(None);
    let later = unheld.pose(&model);
    let pose = animator.pose(&model);
    assert_meets(&pose, arms.left.grip, resolved(&later, &left), "left");
    assert_meets(&pose, arms.right.grip, resolved(&later, &right), "right");

    animator.set_hand_targets(None, Some(left));
    animator.set_hand_weight(0.25);

    assert_eq!(animator.hand_targets(), [None, Some(left)]);
    assert_eq!(animator.hand_weight(), 0.25);
}

#[test]
fn hand_weight_clamps_to_zero_and_one() {
    let (_dir, model) = load();
    let mut animator = walking(&model, 0);

    animator.set_hand_weight(2.5);
    assert_eq!(animator.hand_weight(), 1.0);

    animator.set_hand_weight(-0.5);
    assert_eq!(animator.hand_weight(), 0.0);
}

#[test]
fn targets_anchored_inside_the_right_arm_resolve_before_either_hand_moves() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let anchor = arms.right.grip;
    assert_eq!(model.nodes()[anchor].name.as_deref(), Some("ik_hand_gun"));
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let left = anchored(
        &clip,
        anchor,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );
    let right = anchored(
        &clip,
        anchor,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );

    let pose = holding(&unheld, arms, Some(left), Some(right), 1.0).pose(&model);

    assert_meets(&pose, arms.left.grip, resolved(&clip, &left), "left");
    assert_meets(&pose, arms.right.grip, resolved(&clip, &right), "right");
    assert!(
        origin(&pose, anchor).distance(origin(&clip, anchor)) > 0.3,
        "the right grip, the anchor, moved a long way, so a late resolve would show"
    );
    assert_arm_lengths_kept(&clip, &pose, arms.left, "left");
    assert_arm_lengths_kept(&clip, &pose, arms.right, "right");
}

#[test]
fn a_straight_left_arm_bends_its_elbow_down_to_reach_a_target() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let straight = (origin(&clip, arms.left.lower) - origin(&clip, arms.left.upper))
        .cross(origin(&clip, arms.left.hand) - origin(&clip, arms.left.upper));
    assert!(straight.length() < 1e-6, "the clip's left arm is straight");
    let goal = near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY);
    let held = holding(&unheld, arms, Some(anchored(&clip, spine, goal)), None, 1.0);

    let pose = held.pose(&model);

    let shoulder = origin(&pose, arms.left.upper);
    let along = (origin(&pose, arms.left.hand) - shoulder).normalize();
    let elbow = origin(&pose, arms.left.lower) - shoulder;
    let bend = elbow - along * elbow.dot(along);
    assert!(bend.length() > 0.05, "the elbow bent, by {}", bend.length());
    let down = (Vec3::NEG_Y - along * Vec3::NEG_Y.dot(along)).normalize();
    assert!(
        bend.normalize().abs_diff_eq(down, TOLERANCE),
        "the elbow bends {} not down {down}",
        bend.normalize()
    );
}

#[test]
fn a_target_on_one_hand_leaves_every_node_of_the_other_arm_bit_equal() {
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

    let right_only = holding(&unheld, arms, None, Some(right), 1.0).pose(&model);
    let left_only = holding(&unheld, arms, Some(left), None, 1.0).pose(&model);

    assert_arm_bit_equal(
        &right_only,
        &clip,
        arms.left,
        "left, with only a right target",
    );
    assert_arm_bit_equal(
        &left_only,
        &clip,
        arms.right,
        "right, with only a left target",
    );
    assert_meets(
        &right_only,
        arms.right.grip,
        resolved(&clip, &right),
        "right",
    );
    assert_meets(&left_only, arms.left.grip, resolved(&clip, &left), "left");
}

#[test]
fn a_target_anchored_inside_the_other_arm_leaves_that_arm_bit_equal() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let right = anchored(
        &clip,
        arms.left.hand,
        near_shoulder(&clip, arms.right, RIGHT_DELTA, Quat::IDENTITY),
    );
    let left = anchored(
        &clip,
        arms.right.grip,
        near_shoulder(&clip, arms.left, LEFT_DELTA, Quat::IDENTITY),
    );

    let right_only = holding(&unheld, arms, None, Some(right), 1.0).pose(&model);
    let left_only = holding(&unheld, arms, Some(left), None, 1.0).pose(&model);

    assert_arm_bit_equal(
        &right_only,
        &clip,
        arms.left,
        "left hand anchors the right target",
    );
    assert_meets(
        &right_only,
        arms.right.grip,
        resolved(&clip, &right),
        "right",
    );
    assert_arm_bit_equal(
        &left_only,
        &clip,
        arms.right,
        "right grip anchors the left target",
    );
    assert_meets(&left_only, arms.left.grip, resolved(&clip, &left), "left");
}

#[test]
fn animators_differing_in_hand_weight_a_target_or_the_arms_compare_unequal() {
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
    let nudged = HandTarget {
        offset: right.offset * Affine3A::from_translation(Vec3::new(0.0, 0.01, 0.0)),
        ..right
    };
    let base = holding(&unheld, arms, Some(left), Some(right), 1.0);
    let mut other_arms = base.clone();
    other_arms.set_arms(Some(Arms {
        left: arms.right,
        right: arms.left,
    }));
    let mut no_arms = base.clone();
    no_arms.set_arms(None);

    assert_eq!(base, base.clone());
    assert_ne!(base, holding(&unheld, arms, Some(left), Some(right), 0.5));
    assert_ne!(base, holding(&unheld, arms, Some(left), None, 1.0));
    assert_ne!(base, holding(&unheld, arms, Some(left), Some(nudged), 1.0));
    assert_ne!(base, holding(&unheld, arms, Some(right), Some(left), 1.0));
    assert_ne!(base, other_arms);
    assert_ne!(base, no_arms);
}

#[test]
fn a_clone_taken_mid_run_poses_bit_equal_to_the_original_continuing() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let target = |lift: f32| HandTarget {
        anchor: spine,
        offset: Affine3A::from_translation(Vec3::new(-0.05, 0.15 - lift, 0.2)),
    };
    let mut original = walking(&model, 0);
    original.set_arms(Some(arms));
    for tick in 0..20 {
        original.advance(&model, TICK);
        original.set_hand_targets(Some(target(0.001 * tick as f32)), None);
        original.set_hand_weight(0.75);
    }

    let mut restored = original.clone();

    assert_eq!(restored, original);
    assert_eq!(restored.hand_targets(), original.hand_targets());
    assert_eq!(restored.hand_weight(), 0.75);
    for tick in 0..30 {
        for animator in [&mut original, &mut restored] {
            animator.advance(&model, TICK);
            if tick == 10 {
                animator.set_hand_targets(Some(target(0.02)), Some(target(0.0)));
            }
        }
        assert_eq!(
            pose_bits(&original.pose(&model)),
            pose_bits(&restored.pose(&model)),
            "tick {tick}"
        );
    }
    assert_eq!(restored, original);
}

#[test]
fn a_half_turn_target_at_half_weight_lands_the_grip_halfway_and_a_quarter_turn_on() {
    let (_dir, model) = load();
    let arms = arms_for(&model);
    let spine = node_named(&model, "spine_01");
    let unheld = walking(&model, 0);
    let clip = unheld.pose(&model);
    let half_turn = Quat::from_rotation_y(std::f32::consts::PI);
    let left = near_shoulder(&clip, arms.left, LEFT_DELTA, half_turn);
    let right = near_shoulder(&clip, arms.right, RIGHT_DELTA, half_turn);
    let held = holding(
        &unheld,
        arms,
        Some(anchored(&clip, spine, left)),
        Some(anchored(&clip, spine, right)),
        0.5,
    );

    let pose = held.pose(&model);

    for node in pose.nodes() {
        assert!(
            node.to_cols_array().iter().all(|v| v.is_finite()),
            "{node:?}"
        );
    }
    for (arm, goal, what) in [(arms.left, left, "left"), (arms.right, right, "right")] {
        let halfway = origin(&clip, arm.grip).lerp(Vec3::from(goal.translation), 0.5);
        assert!(
            origin(&pose, arm.grip).distance(halfway) <= TOLERANCE,
            "{what}: grip {} is not halfway at {halfway}",
            origin(&pose, arm.grip)
        );
        let turned = angle_between(rotation(&pose, arm.grip), rotation(&clip, arm.grip));
        assert!(
            (turned - std::f32::consts::FRAC_PI_2).abs() <= TOLERANCE,
            "{what}: the grip turned {turned} rad, not a quarter turn"
        );
        assert_arm_lengths_kept(&clip, &pose, arm, what);
    }
}
