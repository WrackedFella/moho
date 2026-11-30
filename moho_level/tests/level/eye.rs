//! A character's eye read from its posed body: a pivot node plus an offset turned by the view.

use std::f32::consts::FRAC_PI_2;

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback, Pose};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{
    CHEST_DEPTH, CROUCH_DROP, CROUCH_DURATION, HumanoidSpec, write_humanoid,
};

const TICK: f32 = 1.0 / 60.0;

/// The rest head origin's height with two extra spine bones.
const HEAD_Y: f32 = 1.95;

const OFFSET: Vec3 = Vec3::new(0.0, 0.08, 0.10);

fn load() -> (TempDir, Model) {
    let spec = HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    };
    let (dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn node_named(model: &Model, name: &str) -> usize {
    model
        .nodes()
        .iter()
        .position(|n| n.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("no node named {name}"))
}

fn head_eye(model: &Model) -> Eye {
    Eye {
        pivot: node_named(model, "head"),
        offset: OFFSET,
    }
}

fn playing(model: &Model, clip: &str, playback: Playback) -> Animator {
    Animator::new(ClipPlayer::new(model, clip, playback).expect("clip exists"))
}

fn origin(pose: &Pose, model: &Model, name: &str) -> Vec3 {
    Vec3::from(pose.nodes()[node_named(model, name)].translation)
}

/// The view's rotation as Searchlight builds it: yaw about +Y after the pitch about +X.
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32, what: &str) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{what}: {actual:?} != {expected:?}"
    );
}

/// The aim chain: the spine bones share the aim pitch and yaw, `neck_01` and `head` the look pitch.
fn chain(model: &Model) -> Vec<AimLink> {
    let third = 1.0 / 3.0;
    [
        ("spine_01", third, third, 0.0),
        ("spine_02", third, third, 0.0),
        ("spine_03", third, third, 0.0),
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

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load();
    let animator = playing(&model, "walk", Playback::Loop);
    let pose = animator.pose(&model);

    let eye = head_eye(&model).point(pose.nodes(), Affine3A::IDENTITY, view(0.0, 0.0));

    let head = origin(&pose, &model, "head");
    assert_near(head, Vec3::new(0.0, HEAD_Y, 0.0), 1e-6, "rest head origin");
    assert_near(eye - head, Vec3::new(0.0, 0.08, 0.10), 1e-6, "eye - head");
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load();
    let mut animator = playing(&model, "walk", Playback::Loop);
    animator.set_aim_chain(chain(&model));
    let level = head_eye(&model).point(
        animator.pose(&model).nodes(),
        Affine3A::IDENTITY,
        view(0.0, 0.0),
    );
    animator.set_aim_pitch(-45.0_f32.to_radians());
    animator.set_look_pitch(-35.0_f32.to_radians());
    let pose = animator.pose(&model);

    let eye = head_eye(&model).point(
        pose.nodes(),
        Affine3A::IDENTITY,
        view(0.0, -80.0_f32.to_radians()),
    );

    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let chest_front =
        Vec3::from(chest.translation) + Vec3::from(chest.z_axis).normalize() * CHEST_DEPTH;
    assert!(
        eye.z > chest_front.z,
        "eye {eye:?} not ahead of the chest front {chest_front:?}"
    );
    assert!(
        eye.y < level.y,
        "eye {eye:?} not lower than level {level:?}"
    );
    assert_near(eye, Vec3::new(0.0, 1.6507, 0.5879), 2e-3, "worked eye");
    assert_near(
        chest_front,
        Vec3::new(0.0, 1.298, 0.161),
        2e-3,
        "chest front",
    );
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load();
    let standing = playing(&model, "walk", Playback::Loop).pose(&model);
    let mut crouching = playing(&model, "crouch", Playback::Once);
    crouching.advance(&model, CROUCH_DURATION);
    let crouched = crouching.pose(&model);
    let eye = head_eye(&model);
    let view = view(0.0, 0.0);

    let low = eye.point(crouched.nodes(), Affine3A::IDENTITY, view);
    let high = eye.point(standing.nodes(), Affine3A::IDENTITY, view);

    assert_near(
        low,
        origin(&crouched, &model, "head") + OFFSET,
        1e-6,
        "crouched eye",
    );
    assert_near(
        high - low,
        Vec3::new(0.0, CROUCH_DROP, 0.0),
        1e-5,
        "drop from standing",
    );
}

/// An independent run: its own load, the angles changed on several ticks, the eye at tick 130.
fn eye_at_tick_130() -> Vec3 {
    let (_dir, model) = load();
    let mut animator = playing(&model, "walk", Playback::Loop);
    animator.set_aim_chain(chain(&model));
    let mut aim = 0.0;
    let mut look = 0.0;
    let mut yaw = 0.0;
    let mut eye = Vec3::ZERO;
    for tick in 0..=130 {
        animator.advance(&model, TICK);
        match tick {
            10 => aim = 0.3,
            40 => (aim, look) = (-0.7, -0.5),
            75 => yaw = 0.9,
            110 => (aim, look, yaw) = (-0.2, -0.9, -0.4),
            _ => {}
        }
        animator.set_aim_pitch(aim);
        animator.set_look_pitch(look);
        animator.set_aim_yaw(yaw);
        if tick == 130 {
            eye = head_eye(&model).point(
                animator.pose(&model).nodes(),
                Affine3A::IDENTITY,
                view(yaw, aim + look),
            );
        }
    }
    eye
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let first = eye_at_tick_130();
    let second = eye_at_tick_130();

    assert_eq!(first.x.to_bits(), second.x.to_bits());
    assert_eq!(first.y.to_bits(), second.y.to_bits());
    assert_eq!(first.z.to_bits(), second.z.to_bits());
    assert!(first.is_finite());
    assert!(first.length() > 1.0, "the eye is read");
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load();
    let mut leaning = playing(&model, "lean", Playback::Once);
    leaning.advance(&model, 1.0);
    let pose = leaning.pose(&model);
    let head = pose.nodes()[node_named(&model, "head")];
    let view = view(0.3, -0.2);

    let eye = head_eye(&model).point(pose.nodes(), Affine3A::IDENTITY, view);

    assert!(
        !head.matrix3.abs_diff_eq(Affine3A::IDENTITY.matrix3, 0.1),
        "the clip rolls the head bone"
    );
    assert_near(
        eye - Vec3::from(head.translation),
        view * OFFSET,
        1e-6,
        "eye - head",
    );
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(FRAC_PI_2),
        Vec3::new(3.0, 0.0, 5.0),
    );
    let view = Quat::from_rotation_y(FRAC_PI_2);

    let at_head = head_eye(&model).point(pose.nodes(), root, view);

    assert_near(at_head, Vec3::new(3.10, 2.03, 5.0), 1e-5, "head pivot");
    let side = Eye {
        pivot: node_named(&model, "upperarm_r"),
        offset: OFFSET,
    };
    let arm = Vec3::from(pose.nodes()[side.pivot].translation);
    assert_near(
        side.point(pose.nodes(), root, view),
        root.transform_point3(arm) + view * OFFSET,
        1e-5,
        "off-axis pivot",
    );
    assert!(
        arm.x.abs() > 0.1,
        "the off-axis pivot is off the root's axis"
    );
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);

    let eye = head_eye(&model).point(
        pose.nodes(),
        Affine3A::IDENTITY,
        view(0.0, -80.0_f32.to_radians()),
    );

    let head = origin(&pose, &model, "head");
    assert_near(
        eye - head,
        Vec3::new(0.0, -0.0846, 0.0962),
        1e-4,
        "eye - head",
    );
}

#[test]
#[should_panic(expected = "index out of bounds")]
fn pivot_out_of_range_panics() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let eye = Eye {
        pivot: pose.nodes().len(),
        offset: OFFSET,
    };

    eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
}
