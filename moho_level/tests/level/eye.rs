//! A character's eye read from its posed body: a pivot node plus an offset turned by the view.

use std::f32::consts::FRAC_PI_2;

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{CHEST_DEPTH, CROUCH_DROP, HumanoidSpec, write_humanoid};

const TICK: f32 = 1.0 / 60.0;

const OFFSET: Vec3 = Vec3::new(0.0, 0.08, 0.10);

fn degrees(angle: f32) -> f32 {
    angle.to_radians()
}

fn load(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn load_spine() -> (TempDir, Model) {
    load(&HumanoidSpec {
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

fn looping(model: &Model, clip: &str) -> Animator {
    Animator::new(ClipPlayer::new(model, clip, Playback::Loop).expect("clip exists"))
}

/// The spine takes the aim pitch and yaw in thirds; the neck and head share the look pitch.
fn chain(model: &Model) -> Vec<AimLink> {
    let third = 1.0 / 3.0;
    let spine = ["spine_01", "spine_02", "spine_03"].map(|name| AimLink {
        node: node_named(model, name),
        pitch_share: third,
        yaw_share: third,
        look_share: 0.0,
    });
    let neck = ["neck_01", "head"].map(|name| AimLink {
        node: node_named(model, name),
        pitch_share: 0.0,
        yaw_share: 0.0,
        look_share: 0.5,
    });
    spine.into_iter().chain(neck).collect()
}

/// The view that turns +Z to a forward of `yaw` and `pitch` (positive up), as Searchlight builds it.
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

fn head_origin(model: &Model, animator: &Animator) -> Vec3 {
    let head = node_named(model, "head");
    Vec3::from(animator.pose(model).nodes()[head].translation)
}

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load_spine();
    let animator = looping(&model, "walk");
    let pose = animator.pose(&model);

    let eye = eye_of(&model).point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = head_origin(&model, &animator);
    assert_near(head, Vec3::new(0.0, 1.95, 0.0), 1e-6);
    assert_near(eye - head, Vec3::new(0.0, 0.08, 0.10), 1e-6);
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load_spine();
    let level = looping(&model, "walk");
    let mut looking = level.clone();
    looking.set_aim_chain(chain(&model));
    looking.set_aim_pitch(degrees(-45.0));
    looking.set_look_pitch(degrees(-35.0));
    let eye = eye_of(&model);

    let level_eye = eye.point(
        level.pose(&model).nodes(),
        Affine3A::IDENTITY,
        Quat::IDENTITY,
    );
    let pose = looking.pose(&model);
    let down = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let chest_front =
        Vec3::from(chest.translation) + chest.transform_vector3(Vec3::Z) * CHEST_DEPTH;
    assert!(
        down.z > chest_front.z,
        "eye {down:?} is not ahead of the chest front {chest_front:?}"
    );
    assert!(down.y < level_eye.y, "{down:?} is not below {level_eye:?}");
    assert_near(level_eye, Vec3::new(0.0, 2.03, 0.10), 1e-5);
    assert_near(chest_front, Vec3::new(0.0, 1.298, 0.161), 2e-3);
    assert_near(down, Vec3::new(0.0, 1.650, 0.588), 2e-3);
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load_spine();
    let eye = eye_of(&model);
    let standing = looping(&model, "walk");
    let mut crouching =
        Animator::new(ClipPlayer::new(&model, "crouch", Playback::Once).expect("crouch exists"));
    crouching.advance(&model, 1.0);
    let stood = eye.point(
        standing.pose(&model).nodes(),
        Affine3A::IDENTITY,
        Quat::IDENTITY,
    );

    let crouched = eye.point(
        crouching.pose(&model).nodes(),
        Affine3A::IDENTITY,
        Quat::IDENTITY,
    );

    assert_near(crouched, head_origin(&model, &crouching) + OFFSET, 1e-6);
    assert_near(stood - crouched, Vec3::new(0.0, CROUCH_DROP, 0.0), 1e-5);
}

/// The aim, look and yaw the sim sets on each tick.
const SETS: [(usize, f32, f32, f32); 4] = [
    (10, 0.1, -0.2, 0.3),
    (60, -0.3, -0.1, -0.6),
    (90, 0.5, -0.4, 0.9),
    (125, 0.2, -0.3, -0.2),
];

fn eye_bits_at_tick_130(model: &Model, looking: bool) -> [u32; 3] {
    let mut animator = looping(model, "walk");
    animator.set_aim_chain(chain(model));
    let (mut aim, mut look, mut yaw) = (0.0, 0.0, 0.0);
    for tick in 0..=130 {
        animator.advance(model, TICK);
        if let Some(&(_, a, l, y)) = SETS.iter().find(|(at, ..)| *at == tick) {
            (aim, look, yaw) = (a, if looking { l } else { 0.0 }, y);
            animator.set_aim_pitch(aim);
            animator.set_look_pitch(look);
            animator.set_aim_yaw(yaw);
        }
    }
    let pose = animator.pose(model);
    let point = eye_of(model).point(pose.nodes(), Affine3A::IDENTITY, view(yaw, aim + look));
    point.to_array().map(f32::to_bits)
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let (_first_dir, first) = load_spine();
    let (_second_dir, second) = load_spine();

    let a = eye_bits_at_tick_130(&first, true);
    let b = eye_bits_at_tick_130(&second, true);

    assert_eq!(a, b);
    assert_ne!(
        a,
        eye_bits_at_tick_130(&first, false),
        "the look moves the eye"
    );
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load(&HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    });
    let animator = looping(&model, "lean");
    let pose = animator.pose(&model);
    let turn = view(0.7, 0.3);

    let eye = eye_of(&model).point(pose.nodes(), Affine3A::IDENTITY, turn);

    let head = pose.nodes()[node_named(&model, "head")];
    assert!(
        !head.matrix3.abs_diff_eq(glam::Mat3A::IDENTITY, 0.1),
        "the clip rolls the head bone: {:?}",
        head.matrix3
    );
    assert_near(eye - Vec3::from(head.translation), turn * OFFSET, 1e-6);
    assert!(
        (head.transform_vector3(OFFSET) - turn * OFFSET).length() > 0.01,
        "reading the head's rotation would differ"
    );
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let (_dir, model) = load_spine();
    let pose = looping(&model, "walk").pose(&model);
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(FRAC_PI_2),
        Vec3::new(3.0, 0.0, 5.0),
    );

    let eye = eye_of(&model).point(pose.nodes(), root, view(FRAC_PI_2, 0.0));

    let pivot = root.transform_point3(Vec3::new(0.0, 1.95, 0.0));
    assert_near(pivot, Vec3::new(3.0, 1.95, 5.0), 1e-5);
    assert_near(eye, pivot + Vec3::new(0.10, 0.08, 0.0), 1e-5);
}

#[test]
fn root_yaw_places_the_pivot_and_does_not_turn_the_offset() {
    let (_dir, model) = load_spine();
    let pose = looping(&model, "walk").pose(&model);
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(FRAC_PI_2),
        Vec3::new(3.0, 0.0, 5.0),
    );
    let pivot = root.transform_point3(Vec3::new(0.0, 1.95, 0.0));

    let level = eye_of(&model).point(pose.nodes(), root, Quat::IDENTITY);
    let opposite = eye_of(&model).point(pose.nodes(), root, view(-FRAC_PI_2, 0.0));

    assert_near(level, pivot + Vec3::new(0.0, 0.08, 0.10), 1e-5);
    assert_near(opposite, pivot + Vec3::new(-0.10, 0.08, 0.0), 1e-5);
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let (_dir, model) = load_spine();
    let animator = looping(&model, "walk");
    let pose = animator.pose(&model);

    let eye = eye_of(&model).point(pose.nodes(), Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    let head = head_origin(&model, &animator);
    assert_near(eye - head, Vec3::new(0.0, -0.0846, 0.0962), 1e-4);
}

#[test]
#[should_panic(expected = "pivot")]
fn pivot_out_of_range_panics() {
    let (_dir, model) = load_spine();
    let pose = looping(&model, "walk").pose(&model);
    let eye = Eye {
        pivot: pose.nodes().len(),
        offset: OFFSET,
    };

    eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
}

#[test]
fn the_last_node_is_a_valid_pivot_and_reads_its_origin() {
    let (_dir, model) = load_spine();
    let pose = looping(&model, "walk").pose(&model);
    let last = pose.nodes().len() - 1;
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(FRAC_PI_2),
        Vec3::new(3.0, 0.0, 5.0),
    );
    let turn = view(0.4, 0.2);
    let eye = Eye {
        pivot: last,
        offset: OFFSET,
    };

    let point = eye.point(pose.nodes(), root, turn);

    let origin = Vec3::from(pose.nodes()[last].translation);
    assert_near(point, root.transform_point3(origin) + turn * OFFSET, 1e-6);
}
