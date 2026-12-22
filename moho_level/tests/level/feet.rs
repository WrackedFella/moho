//! A character's feet planted on targets the sim gives it: the knee bends in the leg's own
//! plane, the sole lands on the point tilted to the surface, and the pelvis lowers so the
//! lower foot reaches. Everything runs on the `stand` clip (bent legs, feet flat) with soles
//! unless a test says otherwise, with positions and angles within 1e-4.

use std::sync::OnceLock;

use glam::{Affine3A, Quat, Vec3};
use moho_level::Assembly;
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Feet, FootTarget, Leg, Playback, Pose};
use moho_level::humanoid::{Bone, Humanoid};
use moho_level::{Model, load_model};
use moho_physics::{HitTag, HitVolume};
use proptest::prelude::*;
use tempfile::TempDir;

use crate::support::humanoid::{HumanoidSpec, SOLE_OFFSET, twist_from_rest, write_humanoid};

const TICK: f32 = 1.0 / 60.0;

const EPSILON: f32 = 1e-4;

fn load_with(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn load() -> (TempDir, Model) {
    load_with(&HumanoidSpec {
        soles: true,
        stand: true,
        ..HumanoidSpec::default()
    })
}

fn playing(model: &Model, clip: &str) -> Animator {
    Animator::new(ClipPlayer::new(model, clip, Playback::Loop).expect("clip exists"))
}

fn standing(model: &Model) -> Animator {
    playing(model, "stand")
}

fn node_named(model: &Model, name: &str) -> usize {
    model
        .nodes()
        .iter()
        .position(|n| n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no node named {name}"))
}

fn feet_for(model: &Model, max_drop: f32) -> Feet {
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
        max_drop,
    }
}

fn target(point: Vec3, up: Vec3) -> FootTarget {
    FootTarget { point, up }
}

/// `animator` with `feet`, the two targets and `weight` set.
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

fn origin(pose: &Pose, node: usize) -> Vec3 {
    Vec3::from(pose.nodes()[node].translation)
}

/// The unit +Y axis of `node`'s posed transform: a sole's up.
fn up_of(pose: &Pose, node: usize) -> Vec3 {
    Vec3::from(pose.nodes()[node].matrix3.y_axis).normalize()
}

fn assert_near(actual: Vec3, expected: Vec3, what: &str) {
    assert!(
        actual.abs_diff_eq(expected, EPSILON),
        "{what}: {actual} != {expected}"
    );
}

fn assert_affine_near(actual: Affine3A, expected: Affine3A, what: &str) {
    assert!(
        actual.abs_diff_eq(expected, EPSILON),
        "{what}: {actual:?} != {expected:?}"
    );
}

fn pose_bits(pose: &Pose) -> Vec<[u32; 12]> {
    pose.nodes()
        .iter()
        .map(|m: &Affine3A| m.to_cols_array().map(f32::to_bits))
        .collect()
}

fn length(pose: &Pose, parent: usize, child: usize) -> f32 {
    origin(pose, parent).distance(origin(pose, child))
}

fn is_below(model: &Model, node: usize, ancestor: usize) -> bool {
    let mut current = model.nodes()[node].parent;
    while let Some(parent) = current {
        if parent == ancestor {
            return true;
        }
        current = model.nodes()[parent].parent;
    }
    false
}

#[test]
fn a_left_foot_on_a_raised_point_lands_its_sole_there_upright_with_the_knee_in_the_clip_leg_plane()
{
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let goal = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.1, 0.0);
    let planting = planting(&unplanted, feet, Some(target(goal, Vec3::Y)), None, 1.0);

    let pose = planting.pose(&model);

    assert_near(origin(&pose, feet.left.sole), goal, "sole on the target");
    assert_near(up_of(&pose, feet.left.sole), Vec3::Y, "sole up");
    let hip = origin(&clip, feet.left.thigh);
    let normal = (origin(&clip, feet.left.calf) - hip)
        .cross(origin(&clip, feet.left.foot) - hip)
        .normalize();
    let off_plane = (origin(&pose, feet.left.calf) - hip).dot(normal);
    assert!(
        off_plane.abs() <= EPSILON,
        "the knee is {off_plane} off the clip leg plane"
    );
    assert!(
        origin(&pose, feet.left.calf).distance(origin(&clip, feet.left.calf)) > 1e-3,
        "the knee bent to let the foot up"
    );
    let leg = feet.left;
    let (a, b) = (
        length(&clip, leg.thigh, leg.calf),
        length(&clip, leg.calf, leg.foot),
    );
    assert!(
        (length(&pose, leg.thigh, leg.calf) - a).abs() <= EPSILON,
        "thigh length"
    );
    assert!(
        (length(&pose, leg.calf, leg.foot) - b).abs() <= EPSILON,
        "calf length"
    );
    let clip_knee = origin(&clip, leg.calf) - hip;
    assert!(clip_knee.z > 0.1, "the clip's knee is forward");
    let ankle_goal = goal - (origin(&clip, leg.sole) - origin(&clip, leg.foot));
    let reach = ankle_goal - hip;
    let (d, u) = (reach.length(), reach.normalize());
    let along = (d * d + a * a - b * b) / (2.0 * d);
    let pole = clip_knee - u * clip_knee.dot(u);
    let expected_knee = hip + u * along + pole.normalize() * (a * a - along * along).sqrt();
    assert_near(
        origin(&pose, leg.calf),
        expected_knee,
        "knee on the clip knee's side",
    );
    assert_near(origin(&pose, leg.thigh), hip, "hip stays");
    assert_affine_near(
        pose.nodes()[feet.pelvis],
        clip.nodes()[feet.pelvis],
        "pelvis unchanged",
    );
}

#[test]
fn the_pelvis_lowers_to_the_lower_target_and_both_soles_land() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let left = origin(&clip, feet.left.sole);
    let right = origin(&clip, feet.right.sole) - Vec3::new(0.0, 0.2, 0.0);
    let planting = planting(
        &unplanted,
        feet,
        Some(target(left, Vec3::Y)),
        Some(target(right, Vec3::Y)),
        1.0,
    );

    let pose = planting.pose(&model);

    let lowered = origin(&clip, feet.pelvis) - Vec3::new(0.0, 0.2, 0.0);
    assert_near(origin(&pose, feet.pelvis), lowered, "pelvis");
    assert_near(origin(&pose, feet.left.sole), left, "left sole");
    assert_near(origin(&pose, feet.right.sole), right, "right sole");
}

fn load_bob() -> (TempDir, Model) {
    load_with(&HumanoidSpec {
        extra_spine: 2,
        bob: true,
        soles: true,
        ..HumanoidSpec::default()
    })
}

/// The eye on the head, level, read from the steady pose.
fn steady_eye(animator: &Animator, model: &Model) -> Vec3 {
    let eye = Eye {
        pivot: node_named(model, "head"),
        offset: Vec3::new(0.0, 0.08, 0.10),
    };
    eye.point(
        animator.steady_pose(model).nodes(),
        Affine3A::IDENTITY,
        Quat::IDENTITY,
    )
}

/// Every tick of one bob cycle: the steady eye with both soles' targets `below` metres under
/// their steady soles, less the steady eye with no targets, at `weight`.
fn steady_eye_lowering(weight: f32, below: f32) -> Vec<Vec3> {
    let (_dir, model) = load_bob();
    let feet = feet_for(&model, 0.3);
    let mut unplanted = playing(&model, "bob");
    let mut lowerings = Vec::new();
    for _ in 0..60 {
        unplanted.advance(&model, TICK);
        let steady = unplanted.steady_pose(&model);
        let under =
            |sole: usize| target(origin(&steady, sole) - Vec3::new(0.0, below, 0.0), Vec3::Y);
        let planted = planting(
            &unplanted,
            feet,
            Some(under(feet.left.sole)),
            Some(under(feet.right.sole)),
            weight,
        );
        lowerings.push(steady_eye(&unplanted, &model) - steady_eye(&planted, &model));
    }
    lowerings
}

#[test]
fn steady_eye_drops_by_the_pelvis_drop() {
    let lowerings = steady_eye_lowering(1.0, 0.1);

    for (tick, lowering) in lowerings.iter().enumerate() {
        assert_near(*lowering, Vec3::new(0.0, 0.1, 0.0), &format!("tick {tick}"));
    }
}

#[test]
fn steady_eye_drops_by_the_weighted_pelvis_drop() {
    let lowerings = steady_eye_lowering(0.5, 0.1);

    for (tick, lowering) in lowerings.iter().enumerate() {
        assert_near(
            *lowering,
            Vec3::new(0.0, 0.05, 0.0),
            &format!("tick {tick}"),
        );
    }
}

#[test]
fn steady_eye_on_fixed_ground_targets_does_not_bob() {
    let (_dir, model) = load_bob();
    let feet = feet_for(&model, 0.3);
    let start = playing(&model, "bob");
    let rest = start.pose(&model);
    let ground = |sole: usize| target(origin(&rest, sole) - Vec3::new(0.0, 0.05, 0.0), Vec3::Y);
    let mut planted = planting(
        &start,
        feet,
        Some(ground(feet.left.sole)),
        Some(ground(feet.right.sole)),
        1.0,
    );
    let mut heights = Vec::new();
    for _ in 0..60 {
        planted.advance(&model, TICK);
        heights.push(steady_eye(&planted, &model).y);
    }

    let range = heights.iter().copied().fold(f32::MIN, f32::max)
        - heights.iter().copied().fold(f32::MAX, f32::min);
    assert!(
        range <= 1e-3,
        "steady eye height range {range} m over a cycle on fixed ground targets"
    );
}

#[test]
fn steady_pose_with_legs_but_no_target_or_no_weight_is_bit_equal_to_the_one_without_legs() {
    let (_dir, model) = load_bob();
    let feet = feet_for(&model, 0.3);
    let mut bare = playing(&model, "bob");
    for _ in 0..20 {
        bare.advance(&model, TICK);
    }
    let below = |sole: usize| {
        let posed = bare.pose(&model);
        target(origin(&posed, sole) - Vec3::new(0.0, 0.1, 0.0), Vec3::Y)
    };
    let (left, right) = (below(feet.left.sole), below(feet.right.sole));

    let no_targets = planting(&bare, feet, None, None, 1.0);
    let no_weight = planting(&bare, feet, Some(left), Some(right), 0.0);

    let expected = pose_bits(&bare.steady_pose(&model));
    assert_eq!(pose_bits(&no_targets.steady_pose(&model)), expected);
    assert_eq!(pose_bits(&no_weight.steady_pose(&model)), expected);
}

#[test]
fn a_foot_on_a_20_degree_slope_tilts_its_sole_up_by_20_degrees() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let slope = Quat::from_rotation_x(20.0_f32.to_radians()) * Vec3::Y;
    let goal = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.03, 0.0);
    let planting = planting(&unplanted, feet, Some(target(goal, slope)), None, 1.0);

    let pose = planting.pose(&model);

    let sole_up = up_of(&pose, feet.left.sole);
    assert_near(sole_up, slope, "sole up");
    let tilt = sole_up.angle_between(Vec3::Y);
    assert!(
        (tilt - 20.0_f32.to_radians()).abs() <= EPSILON,
        "tilted {tilt} rad"
    );
    assert_near(origin(&pose, feet.left.sole), goal, "sole on the target");
}

#[test]
fn weight_0_with_targets_set_is_bit_equal_to_the_unplanted_pose() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let raised = |weight: f32| {
        planting(
            &unplanted,
            feet,
            Some(target(
                origin(&clip, feet.left.sole) + Vec3::Y * 0.1,
                Vec3::Y,
            )),
            Some(target(
                origin(&clip, feet.right.sole) - Vec3::Y * 0.2,
                Vec3::Y,
            )),
            weight,
        )
    };

    let off = raised(0.0).pose(&model);
    let on = raised(1.0).pose(&model);

    assert_eq!(pose_bits(&off), pose_bits(&clip));
    assert_ne!(
        pose_bits(&on),
        pose_bits(&clip),
        "the same targets at weight 1 do plant"
    );
}

#[test]
fn an_unreachable_target_straightens_the_leg_toward_it_without_stretching() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.2);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let leg = feet.left;
    let hip = origin(&clip, leg.thigh);
    let goal = hip - Vec3::new(0.0, 1.5, 0.0);
    let planting = planting(&unplanted, feet, Some(target(goal, Vec3::Y)), None, 1.0);

    let pose = planting.pose(&model);

    assert_near(
        origin(&pose, feet.pelvis),
        origin(&clip, feet.pelvis) - Vec3::new(0.0, 0.2, 0.0),
        "pelvis down by max_drop",
    );
    for (parent, child, what) in [(leg.thigh, leg.calf, "thigh"), (leg.calf, leg.foot, "calf")] {
        let (was, is) = (length(&clip, parent, child), length(&pose, parent, child));
        assert!((was - is).abs() <= EPSILON, "{what}: {was} != {is}");
    }
    let hip = origin(&pose, leg.thigh);
    let sole_from_ankle = origin(&clip, leg.sole) - origin(&clip, leg.foot);
    assert_near(sole_from_ankle, SOLE_OFFSET, "the clip's foot is flat");
    let ankle_goal = goal - sole_from_ankle;
    let toward_goal = (ankle_goal - hip).normalize();
    let toward_ankle = (origin(&pose, leg.foot) - hip).normalize();
    assert!(
        toward_ankle.abs_diff_eq(toward_goal, 1e-3),
        "{toward_ankle} is not along {toward_goal}"
    );
    let reach = length(&clip, leg.thigh, leg.calf) + length(&clip, leg.calf, leg.foot);
    let reached = hip.distance(origin(&pose, leg.foot));
    assert!(
        (reach - reached).abs() <= 1e-3,
        "{reached} of {reach}: not straight"
    );
    for node in pose.nodes() {
        assert!(
            node.to_cols_array().iter().all(|v| v.is_finite()),
            "{node:?}"
        );
    }
}

const CALF_L: HitTag = HitTag(11);

fn calf_volume(calf: Affine3A) -> HitVolume {
    HitVolume {
        offset: Vec3::from(calf.translation),
        rotation: Quat::from_mat3a(&calf.matrix3),
        half_extents: Vec3::splat(0.1),
        tag: CALF_L,
    }
}

#[test]
fn a_calf_hit_volume_and_a_part_on_the_foot_follow_the_planted_leg() {
    let (_dir, model) = load();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let goal = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.1, 0.0);
    let planting = planting(&unplanted, feet, Some(target(goal, Vec3::Y)), None, 1.0);
    let pose = planting.pose(&model);
    let models = |_key: usize| &model;
    let mut character = Assembly::new(0_usize);
    character
        .attach(
            &models,
            "foot_l",
            Assembly::new(0_usize),
            Affine3A::IDENTITY,
        )
        .expect("foot_l exists");

    let flat = calf_volume(humanoid.bone(&clip, Bone::CalfL));
    let planted = calf_volume(humanoid.bone(&pose, Bone::CalfL));

    assert_near(
        planted.offset,
        origin(&pose, feet.left.calf),
        "volume offset",
    );
    let down = planted.rotation * Vec3::NEG_Y;
    let to_foot = (origin(&pose, feet.left.foot) - planted.offset).normalize();
    assert_near(down, to_foot, "volume lies along the planted calf");
    assert!(
        planted.offset.distance(flat.offset) > 1e-3,
        "the volume moved with the knee"
    );
    assert!(
        planted.rotation.angle_between(flat.rotation) > 1e-3,
        "the volume turned with the calf"
    );
    let before = character.posed_placements(&models, Affine3A::IDENTITY, &clip);
    let after = character.posed_placements(&models, Affine3A::IDENTITY, &pose);
    assert_eq!(after.len(), 4, "the body's two meshes and the part's two");
    let foot_motion = pose.nodes()[feet.left.foot] * clip.nodes()[feet.left.foot].inverse();
    assert!(
        !foot_motion.abs_diff_eq(Affine3A::IDENTITY, 1e-3),
        "the foot moved"
    );
    for (was, is) in before.iter().zip(&after).skip(2) {
        assert_affine_near(
            is.2 * was.2.inverse(),
            foot_motion,
            "rider moves with the foot",
        );
    }
}

#[test]
fn no_legs_or_no_targets_is_bit_equal_to_the_unplanted_pose() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let left = Some(target(
        origin(&clip, feet.left.sole) + Vec3::Y * 0.1,
        Vec3::Y,
    ));
    let right = Some(target(
        origin(&clip, feet.right.sole) - Vec3::Y * 0.1,
        Vec3::Y,
    ));
    let planted = planting(&unplanted, feet, left, right, 1.0);
    let mut no_legs = planted.clone();
    no_legs.set_feet(None);
    let mut no_targets = planted.clone();
    no_targets.set_foot_targets(None, None);

    let without_legs = no_legs.pose(&model);
    let without_targets = no_targets.pose(&model);

    assert_eq!(pose_bits(&without_legs), pose_bits(&clip));
    assert_eq!(pose_bits(&without_targets), pose_bits(&clip));
    assert_ne!(
        pose_bits(&planted.pose(&model)),
        pose_bits(&clip),
        "legs and targets together do plant"
    );
}

fn stand_model() -> &'static (TempDir, Model) {
    static MODEL: OnceLock<(TempDir, Model)> = OnceLock::new();
    MODEL.get_or_init(load)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn between_0_and_1_the_sole_lies_on_the_line_from_clip_to_target(
        weight in 0.05_f32..0.95,
        shift in prop::array::uniform3(0.0_f32..1.0),
        tilt in prop::array::uniform2(-0.5_f32..0.5),
        below in 0.0_f32..0.25,
    ) {
        let (_, model) = stand_model();
        let feet = feet_for(model, 0.3);
        let unplanted = standing(model);
        let clip = unplanted.pose(model);
        let from = origin(&clip, feet.left.sole);
        let goal = from + Vec3::new(
            (shift[0] - 0.5) * 0.2,
            0.02 + shift[1] * 0.13,
            (shift[2] - 0.5) * 0.2,
        );
        let up = Vec3::new(tilt[0], 1.0, tilt[1]);
        let right = origin(&clip, feet.right.sole) - Vec3::new(0.0, below, 0.0);
        let planting = planting(
            &unplanted,
            feet,
            Some(target(goal, up)),
            Some(target(right, Vec3::Y)),
            weight,
        );

        let pose = planting.pose(model);

        let drop = Vec3::new(0.0, weight * below, 0.0);
        let pelvis = origin(&pose, feet.pelvis);
        let pelvis_expected = origin(&clip, feet.pelvis) - drop;
        prop_assert!(
            pelvis.abs_diff_eq(pelvis_expected, EPSILON),
            "weight {weight}, offset {below}: pelvis {pelvis} != {pelvis_expected}"
        );
        let expected = (from - drop).lerp(goal, weight);
        let sole = origin(&pose, feet.left.sole);
        prop_assert!(
            sole.abs_diff_eq(expected, EPSILON),
            "weight {weight}: {sole} != {expected}"
        );
        let blended = Vec3::Y.lerp(up.normalize(), weight).normalize();
        let sole_up = up_of(&pose, feet.left.sole);
        prop_assert!(
            sole_up.abs_diff_eq(blended, EPSILON),
            "weight {weight}: sole up {sole_up} != {blended}"
        );
    }
}

#[test]
fn a_sole_tilted_by_3e_3_rad_about_z_with_no_shift_lies_on_the_clip_to_target_line() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let weight = 0.05_f32;
    let below = 0.0_f32;
    let from = origin(&clip, feet.left.sole);
    let goal = from + Vec3::new(-0.1, 0.02, -0.1);
    let up = Vec3::new(0.0, 1.0, -0.003_174_588_3);
    let right = origin(&clip, feet.right.sole) - Vec3::new(0.0, below, 0.0);
    let planting = planting(
        &unplanted,
        feet,
        Some(target(goal, up)),
        Some(target(right, Vec3::Y)),
        weight,
    );

    let pose = planting.pose(&model);

    let drop = Vec3::new(0.0, weight * below, 0.0);
    let pelvis = origin(&pose, feet.pelvis);
    let pelvis_expected = origin(&clip, feet.pelvis) - drop;
    assert!(
        pelvis.abs_diff_eq(pelvis_expected, EPSILON),
        "weight {weight}, offset {below}: pelvis {pelvis} != {pelvis_expected}"
    );
    let expected = (from - drop).lerp(goal, weight);
    let sole = origin(&pose, feet.left.sole);
    assert!(
        sole.abs_diff_eq(expected, EPSILON),
        "weight {weight}: {sole} != {expected}"
    );
    let blended = Vec3::Y.lerp(up.normalize(), weight).normalize();
    let sole_up = up_of(&pose, feet.left.sole);
    assert!(
        sole_up.abs_diff_eq(blended, EPSILON),
        "weight {weight}: sole up {sole_up} != {blended}"
    );
}

#[test]
fn a_sole_turns_toward_a_target_tilted_by_3e_3_rad() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let tilted = Quat::from_rotation_x(3e-3) * Vec3::Y;
    let weight = 0.05;
    let planting = planting(
        &unplanted,
        feet,
        Some(target(origin(&clip, feet.left.sole), tilted)),
        None,
        weight,
    );

    let pose = planting.pose(&model);

    let expected = up_of(&clip, feet.left.sole)
        .lerp(tilted, weight)
        .normalize();
    let sole_up = up_of(&pose, feet.left.sole);
    assert!(
        sole_up.abs_diff_eq(expected, 1e-6),
        "sole up {sole_up} != {expected}"
    );
}

#[test]
fn targets_above_both_clip_soles_never_raise_the_pelvis() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let left = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.05, 0.0);
    let right = origin(&clip, feet.right.sole) + Vec3::new(0.0, 0.1, 0.0);
    let planting = planting(
        &unplanted,
        feet,
        Some(target(left, Vec3::Y)),
        Some(target(right, Vec3::Y)),
        1.0,
    );

    let pose = planting.pose(&model);

    assert_affine_near(
        pose.nodes()[feet.pelvis],
        clip.nodes()[feet.pelvis],
        "pelvis stays",
    );
    assert_near(origin(&pose, feet.left.sole), left, "left sole");
    assert_near(origin(&pose, feet.right.sole), right, "right sole");
}

#[test]
fn the_pelvis_drop_stops_at_max_drop() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let right = origin(&clip, feet.right.sole) - Vec3::new(0.0, 0.5, 0.0);
    let planting = planting(&unplanted, feet, None, Some(target(right, Vec3::Y)), 1.0);

    let pose = planting.pose(&model);

    assert_near(
        origin(&pose, feet.pelvis),
        origin(&clip, feet.pelvis) - Vec3::new(0.0, 0.3, 0.0),
        "pelvis",
    );
    let unreached = origin(&pose, feet.right.sole).y - right.y;
    assert!(
        unreached > 0.05,
        "the sole stops short of the target by {unreached}"
    );
    let rider = origin(&clip, feet.left.sole) - Vec3::new(0.0, 0.3, 0.0);
    assert_near(
        origin(&pose, feet.left.sole),
        rider,
        "the untargeted foot rides the drop",
    );
}

#[test]
fn a_straight_clip_leg_bends_its_knee_forward() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = playing(&model, "walk");
    let clip = unplanted.pose(&model);
    let leg = feet.left;
    let goal = origin(&clip, leg.sole) + Vec3::new(0.0, 0.1, 0.0);
    let planting = planting(&unplanted, feet, Some(target(goal, Vec3::Y)), None, 1.0);
    let hip = origin(&clip, leg.thigh);
    let thigh = length(&clip, leg.thigh, leg.calf);
    let ankle_goal = goal - (origin(&clip, leg.sole) - origin(&clip, leg.foot));
    let reach = hip.distance(ankle_goal);
    let along = reach / 2.0;
    let forward = (thigh * thigh - along * along).sqrt();
    assert!(
        forward > 0.1,
        "the fixture bends the knee by a visible amount"
    );

    let pose = planting.pose(&model);

    let expected = hip + (ankle_goal - hip).normalize() * along + Vec3::Z * forward;
    assert_near(origin(&pose, leg.calf), expected, "knee");
    assert_near(origin(&pose, leg.sole), goal, "sole");
}

#[test]
fn feet_plant_after_the_aim_pitch() {
    let (_dir, model) = load_with(&HumanoidSpec {
        soles: true,
        stand: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let feet = feet_for(&model, 0.3);
    let chain: Vec<AimLink> = ["spine_01", "spine_02", "spine_03"]
        .iter()
        .map(|name| AimLink {
            node: node_named(&model, name),
            pitch_share: 1.0 / 3.0,
            yaw_share: 0.0,
            look_share: 0.0,
        })
        .collect();
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let left = origin(&clip, feet.left.sole);
    let right = origin(&clip, feet.right.sole) - Vec3::new(0.0, 0.2, 0.0);
    let mut pitching = unplanted.clone();
    pitching.set_aim_chain(chain);
    pitching.set_aim_pitch(30.0_f32.to_radians());
    let both = planting(
        &pitching,
        feet,
        Some(target(left, Vec3::Y)),
        Some(target(right, Vec3::Y)),
        1.0,
    );
    let planted_only = planting(
        &unplanted,
        feet,
        Some(target(left, Vec3::Y)),
        Some(target(right, Vec3::Y)),
        1.0,
    );

    let pose = both.pose(&model);
    let legs = planted_only.pose(&model);
    let pitch = pitching.pose(&model);

    let drop = origin(&legs, feet.pelvis).y - origin(&clip, feet.pelvis).y;
    assert!(
        (drop + 0.2).abs() <= EPSILON,
        "the pelvis drops 0.2, not {drop}"
    );
    let lowered = Affine3A::from_translation(Vec3::new(0.0, drop, 0.0));
    let spine = node_named(&model, "spine_01");
    let mut upper = 0;
    let mut lower = 0;
    for node in 0..model.nodes().len() {
        if node == spine || is_below(&model, node, spine) {
            assert_affine_near(
                pose.nodes()[node],
                lowered * pitch.nodes()[node],
                "upper body is the pitched pose moved by the drop",
            );
            upper += 1;
        } else if node == feet.left.thigh
            || node == feet.right.thigh
            || is_below(&model, node, feet.left.thigh)
            || is_below(&model, node, feet.right.thigh)
            || node == feet.pelvis
        {
            assert_affine_near(
                pose.nodes()[node],
                legs.nodes()[node],
                "legs and pelvis are the planted pose",
            );
            lower += 1;
        }
    }
    assert!(
        upper >= 10 && lower >= 9,
        "{upper} upper and {lower} lower nodes checked"
    );
}

#[test]
fn planted_soles_stay_on_their_targets_under_a_45_degree_yaw() {
    let (_dir, model) = load_with(&HumanoidSpec {
        soles: true,
        stand: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let feet = feet_for(&model, 0.3);
    let chain: Vec<AimLink> = ["spine_01", "spine_02", "spine_03"]
        .iter()
        .map(|name| AimLink {
            node: node_named(&model, name),
            pitch_share: 0.0,
            yaw_share: 1.0 / 3.0,
            look_share: 0.0,
        })
        .collect();
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let left = origin(&clip, feet.left.sole);
    let right = origin(&clip, feet.right.sole) - Vec3::new(0.0, 0.2, 0.0);
    let mut yawing = unplanted.clone();
    yawing.set_aim_chain(chain);
    yawing.set_aim_yaw(-45.0_f32.to_radians());
    let planted = planting(
        &yawing,
        feet,
        Some(target(left, Vec3::Y)),
        Some(target(right, Vec3::Y)),
        1.0,
    );

    let pose = planted.pose(&model);

    assert_near(origin(&pose, feet.left.sole), left, "left sole");
    assert_near(origin(&pose, feet.right.sole), right, "right sole");
    assert_near(
        origin(&pose, feet.pelvis),
        origin(&clip, feet.pelvis) - Vec3::new(0.0, 0.2, 0.0),
        "pelvis",
    );
    let chest = node_named(&model, "spine_03");
    let twist = twist_from_rest(pose.nodes()[chest], model.nodes()[chest].rest);
    assert!(
        (twist + 45.0_f32.to_radians()).abs() <= EPSILON,
        "the chest turned {twist} rad, not -45 degrees"
    );
}

#[test]
fn targets_and_weight_hold_across_advances_until_set_again() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let raised = Some(target(
        origin(&clip, feet.left.sole) + Vec3::Y * 0.1,
        Vec3::Y,
    ));
    let mut held = planting(&unplanted, feet, raised, None, 0.8);
    let mut plain = unplanted.clone();

    for _ in 0..30 {
        held.advance(&model, TICK);
        plain.advance(&model, TICK);
    }

    assert_eq!(held.foot_targets(), [raised, None]);
    assert_eq!(held.foot_weight(), 0.8);
    let set_late = planting(&plain, feet, raised, None, 0.8);
    assert_eq!(
        pose_bits(&held.pose(&model)),
        pose_bits(&set_late.pose(&model))
    );
    assert_ne!(
        pose_bits(&held.pose(&model)),
        pose_bits(&plain.pose(&model))
    );
    let lowered = Some(target(
        origin(&clip, feet.right.sole) + Vec3::Y * 0.05,
        Vec3::Y,
    ));
    held.set_foot_targets(None, lowered);
    held.set_foot_weight(0.0);
    held.advance(&model, TICK);
    assert_eq!(held.foot_targets(), [None, lowered]);
    assert_eq!(held.foot_weight(), 0.0);
}

#[test]
fn weight_outside_0_to_1_is_clamped() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let raised = Some(target(
        origin(&clip, feet.left.sole) + Vec3::Y * 0.1,
        Vec3::Y,
    ));
    let mut animator = planting(&unplanted, feet, raised, None, 1.0);
    let full = animator.pose(&model);

    animator.set_foot_weight(7.0);
    let over = (animator.foot_weight(), animator.pose(&model));
    animator.set_foot_weight(-3.0);
    let under = (animator.foot_weight(), animator.pose(&model));
    animator.set_foot_weight(0.25);
    let inside = animator.foot_weight();

    assert_eq!(over.0, 1.0);
    assert_eq!(pose_bits(&over.1), pose_bits(&full));
    assert_eq!(under.0, 0.0);
    assert_eq!(pose_bits(&under.1), pose_bits(&clip));
    assert_eq!(inside, 0.25);
    assert_ne!(pose_bits(&full), pose_bits(&clip), "weight 1 plants");
}

/// One run of 90 ticks with the targets and weight changed on ticks 10, 40 and 70; the pose
/// bits of every tick.
fn run(model: &Model, planting: bool) -> Vec<Vec<[u32; 12]>> {
    let feet = feet_for(model, 0.3);
    let mut animator = playing(model, "stand");
    let sole_l = origin(&animator.pose(model), feet.left.sole);
    let sole_r = origin(&animator.pose(model), feet.right.sole);
    if planting {
        animator.set_feet(Some(feet));
    }
    let mut ticks = Vec::new();
    for tick in 0..90 {
        animator.advance(model, TICK);
        match tick {
            10 => {
                animator.set_foot_targets(Some(target(sole_l + Vec3::Y * 0.1, Vec3::Y)), None);
                animator.set_foot_weight(1.0);
            }
            40 => {
                let slope = Quat::from_rotation_x(0.3) * Vec3::Y;
                animator.set_foot_targets(
                    Some(target(sole_l + Vec3::Y * 0.02, slope)),
                    Some(target(sole_r - Vec3::Y * 0.15, Vec3::Y)),
                );
                animator.set_foot_weight(0.6);
            }
            70 => animator.set_foot_targets(None, Some(target(sole_r - Vec3::Y * 0.05, Vec3::Y))),
            _ => {}
        }
        ticks.push(pose_bits(&animator.pose(model)));
    }
    ticks
}

#[test]
fn two_runs_with_the_same_targets_are_bit_equal() {
    let (_first_dir, first) = load();
    let (_second_dir, second) = load();

    let a = run(&first, true);
    let b = run(&second, true);

    assert_eq!(a, b);
    assert_ne!(a, run(&first, false), "the run plants");
}

#[test]
fn a_target_up_need_not_be_unit_length() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let goal = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.05, 0.0);
    let slope = Quat::from_rotation_x(20.0_f32.to_radians()) * Vec3::Y;
    let unit = planting(&unplanted, feet, Some(target(goal, slope)), None, 1.0);
    let long = planting(&unplanted, feet, Some(target(goal, slope * 3.0)), None, 1.0);

    let pose = long.pose(&model);

    assert_near(up_of(&pose, feet.left.sole), slope, "sole up");
    assert_near(origin(&pose, feet.left.sole), goal, "sole");
    for (a, b) in pose.nodes().iter().zip(unit.pose(&model).nodes()) {
        assert_affine_near(*a, *b, "same as the unit up");
    }
}

#[test]
fn a_target_up_whose_squared_length_underflows_is_accepted_and_orients_the_sole() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let goal = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.03, 0.0);
    let slope = Quat::from_rotation_x(20.0_f32.to_radians()) * Vec3::Y;

    let planting = planting(
        &unplanted,
        feet,
        Some(target(goal, slope * 1e-30)),
        None,
        1.0,
    );

    let sole_up = up_of(&planting.pose(&model), feet.left.sole);
    assert!(
        sole_up.abs_diff_eq(slope, 1e-6),
        "sole up {sole_up} != {slope}"
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "finite")]
fn setting_a_non_finite_weight_panics_in_debug_builds() {
    let (_dir, model) = load();
    let mut animator = standing(&model);

    animator.set_foot_weight(f32::NAN);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "finite")]
fn setting_a_target_with_a_non_finite_point_panics_in_debug_builds() {
    let (_dir, model) = load();
    let mut animator = standing(&model);

    animator.set_foot_targets(Some(target(Vec3::new(f32::NAN, 0.0, 0.0), Vec3::Y)), None);
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "finite")]
fn setting_a_target_with_a_non_finite_up_panics_in_debug_builds() {
    let (_dir, model) = load();
    let mut animator = standing(&model);

    animator.set_foot_targets(
        None,
        Some(target(Vec3::ZERO, Vec3::new(0.0, f32::INFINITY, 0.0))),
    );
}

#[test]
fn an_up_opposed_to_the_sole_keeps_the_bones_finite_and_rigid() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    // High enough that the flipped foot's ankle is within the leg's reach.
    let goal = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.12, 0.0);

    for weight in [1.0, 0.5] {
        let pose = planting(
            &unplanted,
            feet,
            Some(target(goal, Vec3::NEG_Y)),
            None,
            weight,
        )
        .pose(&model);

        for node in pose.nodes() {
            assert!(
                node.to_cols_array().iter().all(|v| v.is_finite()),
                "weight {weight}: {node:?}"
            );
        }
        let leg = feet.left;
        for (parent, child) in [
            (leg.thigh, leg.calf),
            (leg.calf, leg.foot),
            (leg.foot, leg.sole),
        ] {
            let (was, is) = (length(&clip, parent, child), length(&pose, parent, child));
            assert!(
                (was - is).abs() <= EPSILON,
                "weight {weight}, {parent}->{child}: {was} != {is}"
            );
        }
        if weight == 1.0 {
            assert_near(origin(&pose, leg.sole), goal, "sole at the goal");
            assert_near(up_of(&pose, leg.sole), Vec3::NEG_Y, "sole faces down");
        }
    }
}

#[test]
fn the_right_knee_stays_in_the_clip_leg_plane_and_the_left_leg_is_untouched() {
    let (_dir, model) = load();
    let feet = feet_for(&model, 0.3);
    let unplanted = standing(&model);
    let clip = unplanted.pose(&model);
    let leg = feet.right;
    let goal = origin(&clip, leg.sole) + Vec3::new(0.0, 0.1, 0.0);
    let planting = planting(&unplanted, feet, None, Some(target(goal, Vec3::Y)), 1.0);

    let pose = planting.pose(&model);

    assert_near(origin(&pose, leg.sole), goal, "right sole");
    let hip = origin(&clip, leg.thigh);
    let normal = (origin(&clip, leg.calf) - hip)
        .cross(origin(&clip, leg.foot) - hip)
        .normalize();
    let off_plane = (origin(&pose, leg.calf) - hip).dot(normal);
    assert!(
        off_plane.abs() <= EPSILON,
        "the knee is {off_plane} off the plane"
    );
    assert!(
        origin(&pose, leg.calf).distance(origin(&clip, leg.calf)) > 1e-3,
        "the right knee bent"
    );
    let left = feet.left.thigh;
    let mut compared = 0;
    for node in 0..model.nodes().len() {
        if node == left || is_below(&model, node, left) {
            assert_eq!(
                pose.nodes()[node].to_cols_array().map(f32::to_bits),
                clip.nodes()[node].to_cols_array().map(f32::to_bits),
                "left leg node {node}"
            );
            compared += 1;
        }
    }
    assert_eq!(compared, 4, "thigh, calf, foot and sole");
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "up")]
fn setting_a_target_with_a_zero_up_panics_in_debug_builds() {
    let (_dir, model) = load();
    let mut animator = standing(&model);

    animator.set_foot_targets(Some(target(Vec3::ZERO, Vec3::ZERO)), None);
}

/// Ground under a walk: its height and up at world `z`, and the body's height at `progress`.
trait Ground {
    fn height(&self, z: f32) -> f32;
    fn up(&self) -> Vec3;
    fn body_height(&self, progress: f32) -> f32;
}

/// The 30° ramp the spec's manual check walks; the body rides the surface.
struct Ramp;

impl Ground for Ramp {
    fn height(&self, z: f32) -> f32 {
        z * 30.0_f32.to_radians().tan()
    }
    fn up(&self) -> Vec3 {
        Quat::from_rotation_x(-30.0_f32.to_radians()) * Vec3::Y
    }
    fn body_height(&self, progress: f32) -> f32 {
        self.height(progress)
    }
}

/// A stair flight of 0.2 m risers and 0.3 m treads (the proving ground's); the body rides
/// the line through the nosings, as a capsule does.
struct Stairs;

const RISE: f32 = 0.2;
const RUN: f32 = 0.3;

impl Stairs {
    fn tread(z: f32) -> f32 {
        (z / RUN).floor()
    }
}

impl Ground for Stairs {
    fn height(&self, z: f32) -> f32 {
        Self::tread(z) * RISE
    }
    fn up(&self) -> Vec3 {
        Vec3::Y
    }
    fn body_height(&self, progress: f32) -> f32 {
        progress * RISE / RUN
    }
}

/// A planted leg's knee as seen from its hip: the bend angle and the bend side (the knee's
/// offset from the hip-ankle line).
struct Knee {
    angle: f32,
    side: Vec3,
}

fn knee(pose: &Pose, leg: &Leg) -> Knee {
    let hip = origin(pose, leg.thigh);
    let knee = origin(pose, leg.calf);
    let ankle = origin(pose, leg.foot);
    let reach = (ankle - hip).normalize();
    let thigh = knee - hip;
    Knee {
        angle: thigh.angle_between(ankle - knee),
        side: thigh - reach * thigh.dot(reach),
    }
}

/// One tick of a planted walk: each foot's target point (model frame) and its knee.
struct Planted {
    goals: [Vec3; 2],
    knees: [Knee; 2],
}

/// How far each foot swings fore and aft of its clip sole while the body climbs. The `stand`
/// fixture's legs are nearly straight, so a larger swing puts a rear sole out of reach.
const SWING: f32 = 0.08;

/// Walks the standing body `distance` m up `ground` along +Z over 600 ticks, its feet
/// swinging fore and aft out of phase (four strides, both feet always planted, no swing lift),
/// as a sim would set targets from casts under each foot. Asserts every sole lands on its
/// target tilted to the ground, and returns the clip's knees and every tick.
fn walk_over(ground: &impl Ground, distance: f32) -> ([Knee; 2], Vec<Planted>) {
    const TICKS: usize = 600;
    let (_, model) = stand_model();
    let feet = feet_for(model, 0.4);
    let unplanted = standing(model);
    let clip = unplanted.pose(model);
    let legs = [feet.left, feet.right];
    let mut ticks = Vec::with_capacity(TICKS);
    for tick in 0..TICKS {
        let phase = tick as f32 / TICKS as f32;
        let progress = phase * distance;
        let swing = SWING * (phase * std::f32::consts::TAU * 4.0).cos();
        let offsets = [swing, -swing];
        let goals = [0, 1].map(|i| {
            let sole = origin(&clip, legs[i].sole);
            let z = sole.z + offsets[i];
            let y = sole.y + ground.height(progress + z) - ground.body_height(progress);
            Vec3::new(sole.x, y, z)
        });
        let planting = planting(
            &unplanted,
            feet,
            Some(target(goals[0], ground.up())),
            Some(target(goals[1], ground.up())),
            1.0,
        );

        let pose = planting.pose(model);

        for (leg, goal) in legs.iter().zip(goals) {
            assert_near(origin(&pose, leg.sole), goal, "sole on the ground");
            assert_near(up_of(&pose, leg.sole), ground.up(), "sole up");
        }
        ticks.push(Planted {
            goals,
            knees: legs.map(|leg| knee(&pose, &leg)),
        });
    }
    (legs.map(|leg| knee(&clip, &leg)), ticks)
}

/// A target that moves further than this in one tick jumped (a stair edge): the sim eases
/// such jumps, so the knee may follow them in one tick.
const JUMP: f32 = RISE / 2.0;

/// The most a knee may bend or unbend per centimetre a target moves, in degrees. A smooth
/// walk on this fixture peaks near 5.5°/cm; a pop (a knee snapping as the leg passes
/// straight, or an unstable bend solve) is far above it.
const MAX_BEND_PER_CM: f32 = 8.0;

/// Asserts no knee flips to the other side of its leg, and no knee bends faster than its
/// targets move except across a jump. Returns how many tick pairs were compared and jumped.
fn assert_no_pop_or_flip(clip: &[Knee; 2], ticks: &[Planted]) -> (usize, usize) {
    for (tick, planted) in ticks.iter().enumerate() {
        for (i, (knee, clip)) in planted.knees.iter().zip(clip).enumerate() {
            assert!(
                knee.side.dot(clip.side) > 0.0,
                "tick {tick}: leg {i}'s knee flipped to the other side"
            );
        }
    }
    let (mut compared, mut jumped) = (0, 0);
    for (tick, pair) in ticks.windows(2).enumerate() {
        let (before, after) = (&pair[0], &pair[1]);
        let moved = (0..2)
            .map(|i| before.goals[i].distance(after.goals[i]))
            .fold(0.0, f32::max);
        if moved > JUMP {
            jumped += 1;
            continue;
        }
        compared += 1;
        for i in 0..2 {
            let bend = (after.knees[i].angle - before.knees[i].angle)
                .abs()
                .to_degrees();
            assert!(
                bend <= MAX_BEND_PER_CM * moved * 100.0,
                "tick {}: leg {i}'s knee popped {bend}° for a {moved} m target move",
                tick + 1
            );
        }
    }
    (compared, jumped)
}

#[test]
fn walking_a_30_degree_ramp_keeps_both_soles_on_it_with_no_knee_pop_or_flip() {
    let (clip, ticks) = walk_over(&Ramp, 2.0);

    let (compared, jumped) = assert_no_pop_or_flip(&clip, &ticks);

    assert_eq!(
        (compared, jumped),
        (ticks.len() - 1, 0),
        "a ramp never jumps"
    );
}

#[test]
fn walking_a_stair_flight_keeps_both_soles_on_the_treads_with_no_knee_pop_or_flip() {
    let (clip, ticks) = walk_over(&Stairs, 2.0);

    let (compared, jumped) = assert_no_pop_or_flip(&clip, &ticks);

    assert!(jumped > 0, "the walk crosses tread edges");
    assert!(compared > ticks.len() * 9 / 10, "most ticks are compared");
}
