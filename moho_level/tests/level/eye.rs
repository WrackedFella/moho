//! A character's eye read from the posed body: a pivot node plus an offset turned by the view.

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{
    CHEST_DEPTH, CROUCH_DROP, CROUCH_DURATION, HEAD_REST_Y, HumanoidSpec, write_humanoid,
};

const TICK: f32 = 1.0 / 60.0;

const OFFSET: Vec3 = Vec3::new(0.0, 0.08, 0.10);

fn degrees(angle: f32) -> f32 {
    angle.to_radians()
}

fn load_with(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

/// A rig with `spine_01`, `spine_02` and `spine_03` under the pelvis: the head rests at y 1.95.
fn load_tall() -> (TempDir, Model) {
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

fn eye_at_head(model: &Model) -> Eye {
    Eye {
        pivot: node_named(model, "head"),
        offset: OFFSET,
    }
}

fn walker(model: &Model) -> Animator {
    Animator::new(ClipPlayer::new(model, "walk", Playback::Loop).expect("walk exists"))
}

/// The spine takes the aim pitch (a third each), `neck_01` and `head` the look pitch (half each)
/// and the spine the aim yaw (a third each).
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

/// The view that turns +Z to a view `pitch` radians up and `yaw` radians toward +X.
fn view(yaw: f32, pitch: f32) -> Quat {
    Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch)
}

fn origin(nodes: &[Affine3A], node: usize) -> Vec3 {
    Vec3::from(nodes[node].translation)
}

fn assert_near(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn level_eye_is_the_offset_ahead_of_and_above_the_posed_pivot() {
    let (_dir, model) = load_tall();
    let eye = eye_at_head(&model);
    let pose = walker(&model).pose(&model);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = origin(pose.nodes(), eye.pivot);
    assert_near(head, Vec3::new(0.0, HEAD_REST_Y + 0.2, 0.0), 1e-6);
    assert_near(point - head, Vec3::new(0.0, 0.08, 0.10), 1e-6);
}

#[test]
fn aim_minus_45_and_look_minus_35_put_the_eye_ahead_of_the_chest_and_lower() {
    let (_dir, model) = load_tall();
    let eye = eye_at_head(&model);
    let level = walker(&model);
    let mut looking = walker(&model);
    looking.set_aim_chain(chain(&model));
    looking.set_aim_pitch(-degrees(45.0));
    looking.set_look_pitch(-degrees(35.0));

    let level_eye = eye.point(
        level.pose(&model).nodes(),
        Affine3A::IDENTITY,
        view(0.0, 0.0),
    );
    let pose = looking.pose(&model);
    let down = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, -degrees(80.0)));

    let chest = pose.nodes()[node_named(&model, "spine_03")];
    let chest_front =
        Vec3::from(chest.translation) + chest.transform_vector3(Vec3::Z) * CHEST_DEPTH;
    assert!(
        down.z > chest_front.z,
        "eye {down:?} is not ahead of the chest front {chest_front:?}"
    );
    assert!(down.y < level_eye.y, "{down:?} is not below {level_eye:?}");
    assert_near(level_eye, Vec3::new(0.0, 2.03, 0.10), 1e-5);
    assert_near(down, Vec3::new(0.0, 1.650, 0.588), 2e-3);
    assert_near(chest_front, Vec3::new(0.0, 1.298, 0.161), 2e-3);
}

#[test]
fn crouch_clip_lowers_the_eye_with_the_posed_pivot() {
    let (_dir, model) = load_tall();
    let eye = eye_at_head(&model);
    let crouch = model.clip("crouch").expect("crouch exists");
    let standing = model.pose(crouch, 0.0);
    let crouched = model.pose(crouch, CROUCH_DURATION);

    let high = eye.point(standing.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
    let low = eye.point(crouched.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);

    let head = origin(crouched.nodes(), eye.pivot);
    assert_near(low, head + OFFSET, 1e-6);
    assert_near(high - low, Vec3::new(0.0, CROUCH_DROP, 0.0), 1e-5);
}

/// Aim pitches, look pitches and yaws the sim sets, by tick.
const AIMS: [(usize, f32); 4] = [(10, 0.1), (60, -0.3), (90, -0.7), (125, -0.2)];
const LOOKS: [(usize, f32); 3] = [(20, -0.1), (70, -0.5), (100, -0.2)];
const YAWS: [(usize, f32); 2] = [(30, 0.3), (80, -0.6)];

/// The eye at tick 130 of a walker whose sim sets the angles above (when `setting`).
fn run_eye(model: &Model, setting: bool) -> Vec3 {
    let eye = eye_at_head(model);
    let mut animator = walker(model);
    animator.set_aim_chain(chain(model));
    for tick in 0..=130 {
        animator.advance(model, TICK);
        if !setting {
            continue;
        }
        if let Some(&(_, radians)) = AIMS.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_pitch(radians);
        }
        if let Some(&(_, radians)) = LOOKS.iter().find(|(at, _)| *at == tick) {
            animator.set_look_pitch(radians);
        }
        if let Some(&(_, radians)) = YAWS.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_yaw(radians);
        }
    }
    let pitch = animator.aim_pitch() + animator.look_pitch();
    eye.point(
        animator.pose(model).nodes(),
        Affine3A::IDENTITY,
        view(animator.aim_yaw(), pitch),
    )
}

fn bits(point: Vec3) -> [u32; 3] {
    [point.x.to_bits(), point.y.to_bits(), point.z.to_bits()]
}

#[test]
fn two_runs_with_the_same_angles_read_bit_equal_eyes_at_tick_130() {
    let (_first_dir, first) = load_tall();
    let (_second_dir, second) = load_tall();

    let a = run_eye(&first, true);
    let b = run_eye(&second, true);

    assert_eq!(bits(a), bits(b));
    let unset = run_eye(&first, false);
    assert_ne!(bits(a), bits(unset), "the angles move the eye");
}

#[test]
fn a_clip_that_rolls_the_head_leaves_the_offset_turned_by_the_view_alone() {
    let (_dir, model) = load_with(&HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    });
    let eye = eye_at_head(&model);
    let leaning =
        Animator::new(ClipPlayer::new(&model, "lean", Playback::Loop).expect("lean exists"));
    let pose = leaning.pose(&model);
    let turn = view(0.3, 0.2);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, turn);

    let head = pose.nodes()[eye.pivot];
    assert!(
        head.transform_vector3(Vec3::Y).distance(Vec3::Y) > 0.1,
        "the head bone is rolled"
    );
    assert_near(point - Vec3::from(head.translation), turn * OFFSET, 1e-6);
    let head_turned = head.transform_vector3(OFFSET);
    assert!(
        (point - Vec3::from(head.translation)).distance(head_turned) > 0.01,
        "the head's own turn does not reach the eye"
    );
}

#[test]
fn root_places_the_pivot_and_view_turns_the_offset() {
    let (_dir, model) = load_with(&HumanoidSpec::default());
    let hand = node_named(&model, "hand_r");
    let eye = Eye {
        pivot: hand,
        offset: OFFSET,
    };
    let pose = walker(&model).pose(&model);
    let root = Affine3A::from_rotation_translation(
        Quat::from_rotation_y(degrees(90.0)),
        Vec3::new(3.0, 0.0, -2.0),
    );

    let point = eye.point(pose.nodes(), root, Quat::from_rotation_y(degrees(90.0)));

    assert_near(origin(pose.nodes(), hand), Vec3::new(0.75, 1.5, 0.0), 1e-6);
    assert_near(point, Vec3::new(3.1, 1.58, -2.75), 1e-5);
}

#[test]
fn eye_offset_is_turned_by_view_pitch_down_forward_and_down() {
    let (_dir, model) = load_tall();
    let eye = eye_at_head(&model);
    let pose = walker(&model).pose(&model);

    let point = eye.point(pose.nodes(), Affine3A::IDENTITY, view(0.0, -degrees(80.0)));

    let head = origin(pose.nodes(), eye.pivot);
    assert_near(point - head, Vec3::new(0.0, -0.0846, 0.0962), 1e-4);
}

#[test]
#[should_panic(expected = "pivot")]
fn pivot_out_of_range_panics() {
    let (_dir, model) = load_tall();
    let pose = walker(&model).pose(&model);
    let eye = Eye {
        pivot: pose.nodes().len(),
        offset: OFFSET,
    };

    eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
}
