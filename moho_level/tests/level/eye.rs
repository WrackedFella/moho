//! A character's eye read from its tick's pose: a pivot node plus an offset turned by the view.

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{CHEST_DEPTH, CROUCH_DROP, HumanoidSpec, write_humanoid};

const TICK: f32 = 1.0 / 60.0;

/// 0.10 m ahead of and 0.08 m above the pivot.
const OFFSET: Vec3 = Vec3::new(0.0, 0.08, 0.10);

fn degrees(angle: f32) -> f32 {
    angle.to_radians()
}

fn load_with(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn load_aimer() -> (TempDir, Model) {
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

fn playing(model: &Model, clip: &str, playback: Playback) -> Animator {
    Animator::new(ClipPlayer::new(model, clip, playback).expect("clip exists"))
}

/// `(node, pitch share, yaw share, look share)` links by name.
fn chain(model: &Model, shares: &[(&str, f32, f32, f32)]) -> Vec<AimLink> {
    shares
        .iter()
        .map(|&(name, pitch_share, yaw_share, look_share)| AimLink {
            node: node_named(model, name),
            pitch_share,
            yaw_share,
            look_share,
        })
        .collect()
}

/// `spine_01`, `spine_02` and `spine_03` share the aim pitch; `neck_01` and `head` share the
/// look pitch.
fn look_chain(model: &Model) -> Vec<AimLink> {
    let third = 1.0 / 3.0;
    chain(
        model,
        &[
            ("spine_01", third, 0.0, 0.0),
            ("spine_02", third, 0.0, 0.0),
            ("spine_03", third, 0.0, 0.0),
            ("neck_01", 0.0, 0.0, 0.5),
            ("head", 0.0, 0.0, 0.5),
        ],
    )
}

/// The view that turns +Z to the facing of `yaw` and `pitch` (positive up), as Searchlight builds it.
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

fn origin(pose: &[Affine3A], node: usize) -> Vec3 {
    Vec3::from(pose[node].translation)
}

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load_aimer();
    let eye = eye_of(&model);
    let animator = playing(&model, "walk", Playback::Loop);
    let pose = animator.pose(&model);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = origin(pose.nodes(), eye.pivot);
    assert_near(head, Vec3::new(0.0, 1.95, 0.0), 1e-5);
    assert_near(point - head, Vec3::new(0.0, 0.08, 0.10), 1e-6);
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load_aimer();
    let eye = eye_of(&model);
    let walking = playing(&model, "walk", Playback::Loop);
    let level = eye.point(
        walking.pose(&model).nodes(),
        Affine3A::IDENTITY,
        Quat::IDENTITY,
    );
    let mut looking = walking.clone();
    looking.set_aim_chain(look_chain(&model));
    looking.set_aim_pitch(degrees(-45.0));
    looking.set_look_pitch(degrees(-35.0));
    let pose = looking.pose(&model);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let front = Vec3::from(chest.translation) + chest.transform_vector3(Vec3::Z) * CHEST_DEPTH;
    assert!(
        point.z > front.z,
        "the eye {point:?} is not ahead of the chest's front {front:?}"
    );
    assert!(point.y < level.y, "{point:?} is not lower than {level:?}");
    assert_near(point, Vec3::new(0.0, 1.650, 0.588), 2e-3);
    assert_near(front, Vec3::new(0.0, 1.298, 0.161), 2e-3);
    assert!((level.y - 2.03).abs() <= 1e-5, "{level:?}");
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load_aimer();
    let eye = eye_of(&model);
    let standing = playing(&model, "walk", Playback::Loop);
    let mut crouching = playing(&model, "crouch", Playback::Once);
    crouching.advance(&model, 1.0);
    let stood = standing.pose(&model);
    let crouched = crouching.pose(&model);

    let high = eye.point(stood.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
    let low = eye.point(crouched.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = origin(crouched.nodes(), eye.pivot);
    assert_near(low, head + OFFSET, 1e-5);
    assert!(
        (high.y - low.y - CROUCH_DROP).abs() <= 1e-5,
        "{high:?} to {low:?}"
    );
}

/// An animator on `walk` for 130 ticks that sets aim, look and yaw on several ticks, and the eye
/// it reads on the last one; `looking` false never sets the look pitch.
fn eye_after_130_ticks(model: &Model, looking: bool) -> Vec3 {
    const SETS: [(usize, f32, f32, f32); 4] = [
        (10, 0.1, -0.2, 0.3),
        (60, -0.3, -0.4, -0.6),
        (90, -0.7, -0.35, 0.9),
        (125, 0.2, 0.1, -0.2),
    ];
    let third = 1.0 / 3.0;
    let mut animator = playing(model, "walk", Playback::Loop);
    animator.set_aim_chain(chain(
        model,
        &[
            ("spine_01", third, third, 0.0),
            ("spine_02", third, third, 0.0),
            ("spine_03", third, third, 0.0),
            ("neck_01", 0.0, 0.0, 0.5),
            ("head", 0.0, 0.0, 0.5),
        ],
    ));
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
    eye_of(model).point(
        animator.pose(model).nodes(),
        Affine3A::IDENTITY,
        view(yaw, aim + look),
    )
}

fn bits(point: Vec3) -> [u32; 3] {
    [point.x, point.y, point.z].map(f32::to_bits)
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let (_first_dir, first) = load_aimer();
    let (_second_dir, second) = load_aimer();

    let a = eye_after_130_ticks(&first, true);
    let b = eye_after_130_ticks(&second, true);

    assert_eq!(bits(a), bits(b));
    let unlooked = eye_after_130_ticks(&first, false);
    assert_ne!(bits(a), bits(unlooked), "the look pitch moves the eye");
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load_with(&HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    });
    let eye = eye_of(&model);
    let leaning = playing(&model, "lean", Playback::Loop);
    let pose = leaning.pose(&model);
    let turned = view(degrees(40.0), degrees(-25.0));

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, turned);

    let head = pose.nodes()[eye.pivot];
    let rolled = head.transform_vector3(Vec3::X);
    assert!(
        rolled.y.abs() > 0.3,
        "the clip rolls the head bone: {rolled:?}"
    );
    assert_near(
        point - origin(pose.nodes(), eye.pivot),
        turned * OFFSET,
        1e-6,
    );
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let nodes = [
        Affine3A::IDENTITY,
        Affine3A::from_rotation_translation(Quat::from_rotation_z(1.0), Vec3::new(1.0, 2.0, 3.0)),
    ];
    let eye = Eye {
        pivot: 1,
        offset: OFFSET,
    };
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(degrees(90.0)),
        Vec3::new(10.0, 0.0, 20.0),
    );

    let point = eye.point(&nodes, root, Quat::from_rotation_y(degrees(90.0)));

    assert_near(point, Vec3::new(13.10, 2.08, 19.0), 1e-5);
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let nodes = [Affine3A::IDENTITY];
    let eye = Eye {
        pivot: 0,
        offset: OFFSET,
    };

    let point = eye.point(&nodes, Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    assert_near(point, Vec3::new(0.0, -0.0846, 0.0962), 1e-4);
}

#[test]
#[should_panic]
fn pivot_out_of_range_panics() {
    let nodes = [Affine3A::IDENTITY];
    let eye = Eye {
        pivot: 1,
        offset: OFFSET,
    };

    eye.point(&nodes, Affine3A::IDENTITY, Quat::IDENTITY);
}
