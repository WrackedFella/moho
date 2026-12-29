//! A character's eye read from its posed body: a pivot node plus an offset turned by the view.

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback, Pose};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{
    CHEST_DEPTH, CROUCH_DROP, CROUCH_DURATION, HumanoidSpec, write_humanoid,
};

const TICK: f32 = 1.0 / 60.0;

/// Where the eye sits from the head bone's origin, in the view's frame.
const OFFSET: Vec3 = Vec3::new(0.0, 0.08, 0.10);

/// The rest head's height in the fixture with two extra spine bones.
const HEAD_Y: f32 = 1.95;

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

fn eye_on(model: &Model, bone: &str) -> Eye {
    Eye {
        pivot: node_named(model, bone),
        offset: OFFSET,
    }
}

fn playing(model: &Model, clip: &str, playback: Playback) -> Animator {
    Animator::new(ClipPlayer::new(model, clip, playback).expect("clip exists"))
}

/// The origin of `name` in `pose`.
fn origin(model: &Model, pose: &Pose, name: &str) -> Vec3 {
    Vec3::from(pose.nodes()[node_named(model, name)].translation)
}

/// `spine_01` to `spine_03` sharing the aim pitch and `neck_01` and `head` the look pitch.
fn chain(model: &Model) -> Vec<AimLink> {
    let spine = |name: &str| AimLink {
        node: node_named(model, name),
        pitch_share: 1.0 / 3.0,
        yaw_share: 1.0 / 3.0,
        look_share: 0.0,
    };
    let neck = |name: &str| AimLink {
        node: node_named(model, name),
        pitch_share: 0.0,
        yaw_share: 0.0,
        look_share: 0.5,
    };
    vec![
        spine("spine_01"),
        spine("spine_02"),
        spine("spine_03"),
        neck("neck_01"),
        neck("head"),
    ]
}

/// The view that looks `yaw` to the left of ahead and `pitch` up, as Searchlight builds it.
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32, what: &str) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{what}: {actual:?} != {expected:?}"
    );
}

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let head = origin(&model, &pose, "head");

    let eye = eye_on(&model, "head").point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    assert_near(
        head,
        Vec3::new(0.0, HEAD_Y, 0.0),
        1e-6,
        "the fixture's head",
    );
    assert_near(
        eye - head,
        Vec3::new(0.0, 0.08, 0.10),
        1e-6,
        "eye from head",
    );
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load();
    let mut animator = playing(&model, "walk", Playback::Loop);
    animator.set_aim_chain(chain(&model));
    animator.set_aim_pitch(-45.0_f32.to_radians());
    animator.set_look_pitch(-35.0_f32.to_radians());
    let pose = animator.pose(&model);
    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let chest_front =
        Vec3::from(chest.translation) + chest.transform_vector3(Vec3::Z) * CHEST_DEPTH;
    let eye = eye_on(&model, "head");

    let down = eye.point(
        pose.nodes(),
        Affine3A::IDENTITY,
        view(0.0, -80.0_f32.to_radians()),
    );
    let level = eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    assert!(
        down.z > chest_front.z,
        "{down:?} is not ahead of {chest_front:?}"
    );
    assert!(down.y < level.y, "{down:?} is not lower than {level:?}");
    assert_near(
        chest_front,
        Vec3::new(0.0, 1.298, 0.161),
        2e-3,
        "chest front",
    );
    assert_near(down, Vec3::new(0.0, 1.650, 0.588), 2e-3, "eye looking down");
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load();
    let standing = playing(&model, "walk", Playback::Loop).pose(&model);
    let mut crouching = playing(&model, "crouch", Playback::Once);
    crouching.advance(&model, CROUCH_DURATION);
    let crouched = crouching.pose(&model);
    let eye = eye_on(&model, "head");

    let low = eye.point(crouched.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
    let high = eye.point(standing.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = origin(&model, &crouched, "head");
    assert_near(low, head + OFFSET, 1e-5, "crouched eye");
    assert_near(
        high - low,
        Vec3::new(0.0, CROUCH_DROP, 0.0),
        1e-5,
        "the drop",
    );
}

/// The animator after `ticks` ticks of a run that sets the aim pitch, look pitch and yaw on
/// several ticks; `looks` false never sets the look pitch. Returns the eye at the last view.
fn run_eye(model: &Model, ticks: usize, looks: bool) -> Vec3 {
    const SETS: [(usize, f32, f32, f32); 4] = [
        (10, 0.1, -0.2, 0.3),
        (60, -0.3, -0.4, -0.5),
        (100, 0.5, -0.1, 0.9),
        (128, -0.7, -0.3, -0.2),
    ];
    let mut animator = playing(model, "walk", Playback::Loop);
    animator.set_aim_chain(chain(model));
    let mut view_angles = (0.0, 0.0);
    for tick in 0..=ticks {
        animator.advance(model, TICK);
        if let Some(&(_, aim, look, yaw)) = SETS.iter().find(|(at, ..)| *at == tick) {
            animator.set_aim_pitch(aim);
            animator.set_aim_yaw(yaw);
            if looks {
                animator.set_look_pitch(look);
            }
            view_angles = (yaw, aim + look);
        }
    }
    let pose = animator.pose(model);
    eye_on(model, "head").point(
        pose.nodes(),
        Affine3A::IDENTITY,
        view(view_angles.0, view_angles.1),
    )
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let (_first_dir, first) = load();
    let (_second_dir, second) = load();

    let a = run_eye(&first, 130, true);
    let b = run_eye(&second, 130, true);
    let never_looked = run_eye(&first, 130, false);

    assert_eq!(
        a.to_array().map(f32::to_bits),
        b.to_array().map(f32::to_bits)
    );
    assert!(a.is_finite() && a.length() > 1.0, "{a:?}");
    assert!(a.distance(never_looked) > 1e-3, "the look moves the eye");
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load();
    let pose = playing(&model, "lean", Playback::Loop).pose(&model);
    let head = pose.nodes()[node_named(&model, "head")];
    let turned = view(0.7, 0.3);

    let eye = eye_on(&model, "head").point(pose.nodes(), Affine3A::IDENTITY, turned);

    let rolled = head.matrix3.abs_diff_eq(glam::Mat3A::IDENTITY, 1e-2);
    assert!(!rolled, "the clip rolls the head bone: {:?}", head.matrix3);
    assert_near(
        eye - Vec3::from(head.translation),
        turned * OFFSET,
        1e-6,
        "eye from the head bone",
    );
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let eye = eye_on(&model, "upperarm_r");
    let pivot = origin(&model, &pose, "upperarm_r");
    let quarter = std::f32::consts::FRAC_PI_2;
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(quarter),
        Vec3::new(5.0, 0.0, 3.0),
    );

    let turned = eye.point(pose.nodes(), root, view(quarter, 0.0));
    let unturned = eye.point(pose.nodes(), root, Quat::IDENTITY);

    let placed = root.transform_point3(pivot);
    assert_near(
        turned,
        placed + Vec3::new(0.10, 0.08, 0.0),
        1e-5,
        "view yaw 90",
    );
    assert_near(
        unturned,
        placed + OFFSET,
        1e-5,
        "the root does not turn the offset",
    );
    assert!(
        placed.x > 4.9 && placed.z < 3.0,
        "the root turned the pivot: {placed:?}"
    );
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let head = origin(&model, &pose, "head");
    let down = 80.0_f32.to_radians();

    let eye = eye_on(&model, "head").point(pose.nodes(), Affine3A::IDENTITY, view(0.0, -down));

    let expected = Vec3::new(
        0.0,
        0.08 * down.cos() - 0.10 * down.sin(),
        0.08 * down.sin() + 0.10 * down.cos(),
    );
    assert_near(eye - head, expected, 1e-6, "pitched offset");
    assert_near(
        eye - head,
        Vec3::new(0.0, -0.0846, 0.0962),
        1e-3,
        "worked numbers",
    );
}

#[test]
#[should_panic]
fn pivot_out_of_range_panics() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let eye = Eye {
        pivot: pose.nodes().len(),
        offset: OFFSET,
    };

    eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
}
