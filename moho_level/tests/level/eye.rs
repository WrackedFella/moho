//! A character's eye read from its pose: a pivot node it names plus an offset turned by the
//! view, never by the pivot's own rotation.

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback, Pose};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{CHEST_DEPTH, CROUCH_DROP, CROUCH_DURATION, HumanoidSpec};
use crate::support::humanoid::{HEAD_REST_Y, write_humanoid};

const TICK: f32 = 1.0 / 60.0;

/// Where the fixture's eye sits from its head: 0.08 m up and 0.10 m ahead.
const OFFSET: Vec3 = Vec3::new(0.0, 0.08, 0.10);

fn degrees(angle: f32) -> f32 {
    angle.to_radians()
}

fn load_with(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

/// A rig with `spine_01`, `spine_02` and `spine_03`, `neck_01` and `head`; the head rests at
/// y 1.95.
fn load() -> (TempDir, Model) {
    load_with(&HumanoidSpec {
        extra_spine: 2,
        ..HumanoidSpec::default()
    })
}

fn node_named(model: &Model, name: &str) -> usize {
    model
        .nodes()
        .iter()
        .position(|n| n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no node named {name}"))
}

fn eye_of(model: &Model) -> Eye {
    Eye {
        pivot: node_named(model, "head"),
        offset: OFFSET,
    }
}

fn origin(pose: &Pose, node: usize) -> Vec3 {
    Vec3::from(pose.nodes()[node].translation)
}

/// The view that turns +Z to the forward of `yaw` and `pitch` (positive pitch looks up).
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{actual:?} != {expected:?}"
    );
}

/// `spine_01` to `spine_03` with a third of the aim pitch and of the aim yaw each, and
/// `neck_01` and `head` with half of the look pitch each.
fn aim_and_look_chain(model: &Model) -> Vec<AimLink> {
    [
        ("spine_01", 1.0 / 3.0, 1.0 / 3.0, 0.0),
        ("spine_02", 1.0 / 3.0, 1.0 / 3.0, 0.0),
        ("spine_03", 1.0 / 3.0, 1.0 / 3.0, 0.0),
        ("neck_01", 0.0, 0.0, 0.5),
        ("head", 0.0, 0.0, 0.5),
    ]
    .iter()
    .map(|&(name, pitch_share, yaw_share, look_share)| AimLink {
        node: node_named(model, name),
        pitch_share,
        yaw_share,
        look_share,
    })
    .collect()
}

fn walker(model: &Model) -> Animator {
    Animator::new(ClipPlayer::new(model, "walk", Playback::Loop).expect("walk exists"))
}

/// The standing rest pose: `crouch` at its first key leaves the pelvis at its rest.
fn standing(model: &Model) -> Pose {
    model.pose(model.clip("crouch").expect("crouch exists"), 0.0)
}

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let pose = walker(&model).pose(&model);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, 0.0));

    let head = origin(&pose, eye.pivot);
    assert!((head.y - HEAD_REST_Y - 0.2).abs() <= 1e-6, "{head:?}");
    assert_near(point - head, Vec3::new(0.0, 0.08, 0.10), 1e-6);
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let mut looking = walker(&model);
    looking.set_aim_chain(aim_and_look_chain(&model));
    looking.set_aim_pitch(degrees(-45.0));
    looking.set_look_pitch(degrees(-35.0));
    let pose = looking.pose(&model);
    let level = eye.point(
        walker(&model).pose(&model).nodes(),
        Affine3A::IDENTITY,
        view(0.0, 0.0),
    );

    let down = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let chest_front =
        Vec3::from(chest.translation) + chest.transform_vector3(Vec3::Z) * CHEST_DEPTH;
    assert!(
        down.z > chest_front.z,
        "eye {down:?} is not ahead of the chest's front {chest_front:?}"
    );
    assert!(down.y < level.y, "{down:?} is not lower than {level:?}");
    assert_near(chest_front, Vec3::new(0.0, 1.298, 0.161), 2e-3);
    assert_near(down, Vec3::new(0.0, 1.650, 0.588), 2e-3);
    assert!((level.y - 2.03).abs() <= 1e-5, "{level:?}");
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let crouch = model.clip("crouch").expect("crouch exists");
    let crouched = model.pose(crouch, CROUCH_DURATION);
    let stood = standing(&model);

    let low = eye.point(crouched.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
    let high = eye.point(stood.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    assert_near(low, origin(&crouched, eye.pivot) + OFFSET, 1e-6);
    assert_near(high - low, Vec3::new(0.0, CROUCH_DROP, 0.0), 1e-5);
}

/// The eye at tick 130 of a run that sets its aim, look and yaw on several ticks; the look set
/// on tick 125 is `last_look`.
fn eye_at_tick_130(model: &Model, last_look: f32) -> Vec3 {
    let mut animator = walker(model);
    animator.set_aim_chain(aim_and_look_chain(model));
    let (mut yaw, mut pitch) = (0.0_f32, 0.0_f32);
    for tick in 0..=130 {
        animator.advance(model, TICK);
        match tick {
            10 => {
                animator.set_aim_pitch(0.1);
                animator.set_look_pitch(0.2);
                animator.set_aim_yaw(0.3);
                (yaw, pitch) = (0.3, 0.3);
            }
            60 => {
                animator.set_aim_pitch(-0.3);
                animator.set_look_pitch(-0.5);
                animator.set_aim_yaw(-0.6);
                (yaw, pitch) = (-0.6, -0.8);
            }
            125 => {
                animator.set_aim_pitch(0.2);
                animator.set_look_pitch(last_look);
                animator.set_aim_yaw(0.9);
                (yaw, pitch) = (0.9, 0.1);
            }
            _ => {}
        }
    }
    let pose = animator.pose(model);
    eye_of(model).point(pose.nodes(), Affine3A::IDENTITY, view(yaw, pitch))
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let (_first_dir, first) = load();
    let (_second_dir, second) = load();

    let a = eye_at_tick_130(&first, -0.1);
    let b = eye_at_tick_130(&second, -0.1);

    assert_eq!(a.x.to_bits(), b.x.to_bits());
    assert_eq!(a.y.to_bits(), b.y.to_bits());
    assert_eq!(a.z.to_bits(), b.z.to_bits());
    assert_ne!(a, Vec3::ZERO);
    let other = eye_at_tick_130(&first, 0.3);
    assert_ne!(a, other, "the look pitch moves the eye");
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load_with(&HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    });
    let eye = eye_of(&model);
    let pose = Animator::new(ClipPlayer::new(&model, "lean", Playback::Loop).expect("lean exists"))
        .pose(&model);
    let turn = view(0.3, degrees(-20.0));
    let head = pose.nodes()[eye.pivot];
    assert!(
        Quat::from_mat3a(&head.matrix3).angle_between(Quat::IDENTITY) > 0.3,
        "the clip rolls the head"
    );

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, turn);

    assert_near(point - origin(&pose, eye.pivot), turn * OFFSET, 1e-6);
    let by_the_bone = head.transform_vector3(OFFSET);
    assert!(
        (by_the_bone - turn * OFFSET).length() > 0.02,
        "the control differs: {by_the_bone:?}"
    );
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let pose = standing(&model);
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(degrees(90.0)),
        Vec3::new(5.0, 0.0, -3.0),
    );

    let point = eye.point(pose.nodes(), root, view(degrees(90.0), 0.0));

    assert_near(point, Vec3::new(5.10, 2.03, -3.0), 1e-5);
}

#[test]
fn root_turns_an_off_axis_pivot_and_the_view_alone_turns_the_offset() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let mut looking = walker(&model);
    looking.set_aim_chain(aim_and_look_chain(&model));
    looking.set_aim_pitch(degrees(-45.0));
    looking.set_look_pitch(degrees(-35.0));
    let pose = looking.pose(&model);
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(degrees(90.0)),
        Vec3::new(5.0, 0.0, -3.0),
    );

    let point = eye.point(pose.nodes(), root, Quat::IDENTITY);

    let head = origin(&pose, eye.pivot);
    assert_near(head, Vec3::new(0.0, 1.735, 0.492), 2e-3);
    assert_near(point, root.transform_point3(head) + OFFSET, 1e-5);
    assert_near(point, Vec3::new(5.492, 1.815, -2.900), 2e-3);
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let pose = standing(&model);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    assert_near(
        point - origin(&pose, eye.pivot),
        Vec3::new(0.0, -0.0846, 0.0962),
        1e-4,
    );
}

#[test]
fn a_scaled_root_scales_the_pivot_position_and_not_the_offset() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let pose = standing(&model);
    let root = Affine3A::from_scale_rotation_translation(
        Vec3::splat(2.0),
        Quat::from_rotation_y(0.7),
        Vec3::new(1.0, 2.0, 3.0),
    );
    let turn = view(0.4, degrees(-20.0));

    let point = eye.point(pose.nodes(), root, turn);

    let pivot = root.transform_point3(origin(&pose, eye.pivot));
    assert_near(point, pivot + turn * OFFSET, 1e-5);
    assert_near(point - pivot, turn * OFFSET, 1e-5);
}

#[test]
#[should_panic(expected = "pivot")]
fn pivot_out_of_range_panics() {
    let (_dir, model) = load();
    let pose = standing(&model);
    let eye = Eye {
        pivot: pose.nodes().len(),
        offset: OFFSET,
    };

    eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
}
