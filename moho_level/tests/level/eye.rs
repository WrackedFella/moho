//! A character's eye read from the tick's pose: a pivot node plus an offset turned by the view.

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{
    CHEST_DEPTH, CROUCH_DROP, CROUCH_DURATION, HumanoidSpec, write_humanoid,
};

const TICK: f32 = 1.0 / 60.0;

/// Where the eye sits from the head bone's origin, in the view's frame.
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

fn degrees(angle: f32) -> f32 {
    angle.to_radians()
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

fn origin(nodes: &[Affine3A], node: usize) -> Vec3 {
    Vec3::from(nodes[node].translation)
}

/// The view a Searchlight-style game builds: yaw about +Y after pitch about +X, pitch up positive.
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

/// `spine_01` to `spine_03` share the aim pitch, `neck_01` and `head` the look pitch.
fn aim_and_look_chain(model: &Model, yaw_share: f32) -> Vec<AimLink> {
    let spine = ["spine_01", "spine_02", "spine_03"].map(|name| AimLink {
        node: node_named(model, name),
        pitch_share: 1.0 / 3.0,
        yaw_share,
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

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);

    let at = eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = origin(pose.nodes(), eye.pivot);
    assert_near(head, Vec3::new(0.0, 1.95, 0.0), 1e-6);
    assert_near(at - head, Vec3::new(0.0, 0.08, 0.10), 1e-6);
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let standing = playing(&model, "walk", Playback::Loop);
    let level = eye.point(
        standing.pose(&model).nodes(),
        Affine3A::IDENTITY,
        Quat::IDENTITY,
    );
    let mut looking = standing.clone();
    looking.set_aim_chain(aim_and_look_chain(&model, 0.0));
    looking.set_aim_pitch(degrees(-45.0));
    looking.set_look_pitch(degrees(-35.0));

    let pose = looking.pose(&model);
    let at = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let chest_front =
        Vec3::from(chest.translation) + chest.transform_vector3(Vec3::Z) * CHEST_DEPTH;
    assert!(
        at.z > chest_front.z,
        "eye {at:?} is not ahead of the chest's front {chest_front:?}"
    );
    assert!(at.y < level.y, "eye {at:?} is not lower than {level:?}");
    assert_near(level, Vec3::new(0.0, 2.03, 0.10), 1e-5);
    assert_near(chest_front, Vec3::new(0.0, 1.298, 0.161), 2e-3);
    assert_near(at, Vec3::new(0.0, 1.650, 0.588), 2e-3);
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let standing = playing(&model, "walk", Playback::Loop).pose(&model);
    let mut crouching = playing(&model, "crouch", Playback::Once);
    let ticks = (CROUCH_DURATION / TICK) as usize + 10;
    for _ in 0..ticks {
        crouching.advance(&model, TICK);
    }

    let pose = crouching.pose(&model);

    let at = eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
    let head = origin(pose.nodes(), eye.pivot);
    assert_near(head, Vec3::new(0.0, 1.95 - CROUCH_DROP, 0.0), 1e-5);
    assert_near(at, head + OFFSET, 1e-6);
    let level = eye.point(standing.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
    assert_near(level - at, Vec3::new(0.0, CROUCH_DROP, 0.0), 1e-5);
}

/// The eye at tick 130 of a run that sets the aim pitch, look pitch and yaw on several ticks.
fn eye_after_run(model: &Model, setting: bool) -> Vec3 {
    const SETS: [(usize, f32, f32, f32); 4] = [
        (10, 0.1, -0.05, 0.2),
        (60, -0.3, -0.2, -0.4),
        (90, 0.5, 0.0, 0.9),
        (125, -0.6, -0.5, -0.2),
    ];
    let mut animator = playing(model, "walk", Playback::Loop);
    animator.set_aim_chain(aim_and_look_chain(model, 1.0 / 3.0));
    let mut angles = (0.0, 0.0, 0.0);
    for tick in 0..=130 {
        animator.advance(model, TICK);
        if setting && let Some(&(_, aim, look, yaw)) = SETS.iter().find(|s| s.0 == tick) {
            animator.set_aim_pitch(aim);
            animator.set_look_pitch(look);
            animator.set_aim_yaw(yaw);
            angles = (aim, look, yaw);
        }
    }
    let (aim, look, yaw) = angles;
    eye_of(model).point(
        animator.pose(model).nodes(),
        Affine3A::IDENTITY,
        view(yaw, aim + look),
    )
}

fn bits(v: Vec3) -> [u32; 3] {
    [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let (_first_dir, first) = load();
    let (_second_dir, second) = load();

    let a = eye_after_run(&first, true);
    let b = eye_after_run(&second, true);

    assert_eq!(bits(a), bits(b));
    let unset = eye_after_run(&first, false);
    assert_ne!(bits(a), bits(unset), "the angles move the eye");
    assert!(a.y > 1.0, "{a:?}");
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load();
    let eye = eye_of(&model);
    let pose = playing(&model, "lean", Playback::Loop).pose(&model);
    let turned = view(0.7, 0.3) * Quat::from_rotation_z(0.2);

    let at = eye.point(pose.nodes(), Affine3A::IDENTITY, turned);

    let head = pose.nodes()[eye.pivot];
    let by_the_bone = head.transform_vector3(OFFSET);
    assert!(
        by_the_bone.distance(turned * OFFSET) > 0.02,
        "the head bone is rolled: {by_the_bone:?}"
    );
    assert_near(at - Vec3::from(head.translation), turned * OFFSET, 1e-6);
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let eye = Eye {
        pivot: 0,
        offset: OFFSET,
    };
    let nodes = [Affine3A::from_translation(Vec3::new(1.0, 2.0, 3.0))];
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(degrees(90.0)),
        Vec3::new(10.0, 0.0, 5.0),
    );

    let at = eye.point(&nodes, root, view(degrees(90.0), 0.0));

    assert_near(at, Vec3::new(13.10, 2.08, 4.0), 1e-5);

    let half_way = eye.point(&nodes, root, view(degrees(45.0), 0.0));

    let side = 0.10 * degrees(45.0).sin();
    assert_near(half_way, Vec3::new(13.0 + side, 2.08, 4.0 + side), 1e-5);
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let eye = Eye {
        pivot: 0,
        offset: OFFSET,
    };
    let nodes = [Affine3A::IDENTITY];

    let at = eye.point(&nodes, Affine3A::IDENTITY, view(0.0, degrees(-80.0)));

    assert_near(at, Vec3::new(0.0, -0.0846, 0.0962), 1e-4);
}

#[test]
fn a_scaled_root_places_the_pivot_but_does_not_scale_the_offset() {
    let eye = Eye {
        pivot: 0,
        offset: OFFSET,
    };
    let nodes = [Affine3A::from_translation(Vec3::new(0.5, 1.0, -1.0))];
    let root = Affine3A::from_scale_rotation_translation(
        Vec3::splat(2.0),
        Quat::IDENTITY,
        Vec3::new(1.0, 2.0, 3.0),
    );
    let turned = view(0.4, 0.2);

    let at = eye.point(&nodes, root, turned);

    assert_near(at, Vec3::new(2.0, 4.0, 1.0) + turned * OFFSET, 1e-5);
}

#[test]
#[should_panic(expected = "is not a node")]
fn pivot_out_of_range_panics() {
    let eye = Eye {
        pivot: 3,
        offset: OFFSET,
    };
    let nodes = [Affine3A::IDENTITY; 3];

    eye.point(&nodes, Affine3A::IDENTITY, Quat::IDENTITY);
}

#[test]
fn the_pivot_may_be_the_last_node() {
    let eye = Eye {
        pivot: 2,
        offset: Vec3::ZERO,
    };
    let nodes = [
        Affine3A::IDENTITY,
        Affine3A::IDENTITY,
        Affine3A::from_translation(Vec3::new(4.0, 5.0, 6.0)),
    ];

    let at = eye.point(&nodes, Affine3A::IDENTITY, Quat::IDENTITY);

    assert_near(at, Vec3::new(4.0, 5.0, 6.0), 1e-6);
}
