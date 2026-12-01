//! A character's eye read from its posed body: a pivot node plus an offset turned by the view.

use std::f32::consts::FRAC_PI_2;
use std::num::NonZeroU32;

use glam::{Affine3A, Quat, Vec3};
use moho_level::anim::{AimLink, Animator, ClipPlayer, Eye, Playback, Pose, Region};
use moho_level::{Model, load_model};
use tempfile::TempDir;

use crate::support::humanoid::{
    BOB_RISE, CHEST_DEPTH, CROUCH_DROP, CROUCH_DURATION, HumanoidSpec, write_humanoid,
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
    let view = Quat::from_rotation_y(-FRAC_PI_2);

    let at_head = head_eye(&model).point(pose.nodes(), root, view);

    assert_near(at_head, Vec3::new(2.90, 2.03, 5.0), 1e-5, "head pivot");
    let side = Eye {
        pivot: node_named(&model, "upperarm_r"),
        offset: OFFSET,
    };
    assert_near(
        side.point(pose.nodes(), root, view),
        Vec3::new(2.90, 1.78, 4.80),
        1e-5,
        "off-axis pivot",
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

fn load_bob_with(reload: bool) -> (TempDir, Model) {
    let spec = HumanoidSpec {
        extra_spine: 2,
        bob: true,
        soles: true,
        reload,
        ..HumanoidSpec::default()
    };
    let (dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn load_bob() -> (TempDir, Model) {
    load_bob_with(false)
}

/// A character looping the `bob` clip with the aim chain set.
fn bobbing(model: &Model) -> Animator {
    let mut animator = playing(model, "bob", Playback::Loop);
    animator.set_aim_chain(chain(model));
    animator
}

fn steady_eye_of(animator: &Animator, model: &Model, view: Quat) -> Vec3 {
    head_eye(model).point(
        animator.steady_pose(model).nodes(),
        Affine3A::IDENTITY,
        view,
    )
}

fn posed_eye_of(animator: &Animator, model: &Model, view: Quat) -> Vec3 {
    head_eye(model).point(animator.pose(model).nodes(), Affine3A::IDENTITY, view)
}

/// `(steady, posed)` eyes on every tick of one bob cycle (60 ticks at 60 Hz).
fn eyes_over_a_cycle(animator: &mut Animator, model: &Model, view: Quat) -> Vec<(Vec3, Vec3)> {
    (0..60)
        .map(|_| {
            animator.advance(model, TICK);
            (
                steady_eye_of(animator, model, view),
                posed_eye_of(animator, model, view),
            )
        })
        .collect()
}

/// Largest minus smallest value of `axis` over `points`.
fn range(points: impl Iterator<Item = Vec3>, axis: impl Fn(Vec3) -> f32) -> f32 {
    let values: Vec<f32> = points.map(axis).collect();
    let high = values.iter().copied().fold(f32::MIN, f32::max);
    let low = values.iter().copied().fold(f32::MAX, f32::min);
    high - low
}

/// A bobbing character a quarter of a cycle in, the pelvis near its first peak: its steady and
/// posed eyes, which differ.
fn steady_and_posed_a_quarter_in() -> (Vec3, Vec3) {
    let (_dir, model) = load_bob();
    let mut animator = bobbing(&model);
    for _ in 0..15 {
        animator.advance(&model, TICK);
    }
    let level = view(0.0, 0.0);
    let (steady, posed) = (
        steady_eye_of(&animator, &model, level),
        posed_eye_of(&animator, &model, level),
    );
    assert!(
        steady.distance(posed) > 0.01,
        "the clip moves the eye: steady {steady:?}, posed {posed:?}"
    );
    (steady, posed)
}

#[test]
fn bobbed_at_share_0_is_the_steady_eye_exactly() {
    let (steady, posed) = steady_and_posed_a_quarter_in();

    let drawn = Eye::bobbed(steady, posed, 0.0);

    assert_eq!(drawn, steady);
}

#[test]
fn bobbed_at_share_one_half_is_half_way() {
    let (steady, posed) = steady_and_posed_a_quarter_in();

    let drawn = Eye::bobbed(steady, posed, 0.5);

    assert_near(drawn, (steady + posed) * 0.5, 1e-6, "half way");
}

#[test]
fn bobbed_at_share_1_is_the_posed_eye_exactly() {
    let (steady, posed) = steady_and_posed_a_quarter_in();

    let drawn = Eye::bobbed(steady, posed, 1.0);

    assert_eq!(drawn, posed);
}

#[test]
fn steady_eye_height_varies_under_1_mm_over_a_bob_cycle() {
    let (_dir, model) = load_bob();
    let mut animator = bobbing(&model);

    let eyes = eyes_over_a_cycle(&mut animator, &model, view(0.0, 0.0));

    let drawn = eyes
        .iter()
        .map(|&(steady, posed)| Eye::bobbed(steady, posed, 0.0));
    assert!(
        range(drawn, |p| p.y) <= 1e-3,
        "the share-0 eye bobs {} m",
        range(eyes.iter().map(|e| e.0), |p| p.y)
    );
    assert!(
        range(eyes.iter().map(|e| e.1), |p| p.y) > 0.03,
        "the posed eye must bob more than 30 mm for this to prove anything"
    );
}

/// Aim -45 and look -35 degrees at `yaw`, over one bob cycle: the steady eye's largest distance
/// from its first reading, and the posed eye's.
fn travel_over_a_cycle_at_aim_minus_45_look_minus_35(yaw: f32) -> (f32, f32) {
    let aim = -45.0_f32.to_radians();
    let look = -35.0_f32.to_radians();
    let (_dir, model) = load_bob();
    let mut animator = bobbing(&model);
    animator.set_aim_pitch(aim);
    animator.set_look_pitch(look);
    animator.set_aim_yaw(yaw);

    let eyes = eyes_over_a_cycle(&mut animator, &model, view(yaw, aim + look));

    let travel = |eye: fn(&(Vec3, Vec3)) -> Vec3| {
        let first = eye(&eyes[0]);
        eyes.iter()
            .map(|pair| eye(pair).distance(first))
            .fold(0.0_f32, f32::max)
    };
    (travel(|pair| pair.0), travel(|pair| pair.1))
}

#[test]
fn steady_eye_moves_under_1_mm_over_a_bob_cycle_at_aim_minus_45_look_minus_35() {
    let (steady_travel, posed_travel) = travel_over_a_cycle_at_aim_minus_45_look_minus_35(0.0);

    assert!(
        steady_travel <= 1e-3,
        "the steady eye moves {steady_travel} m"
    );
    assert!(
        posed_travel > 0.03,
        "the posed eye must move more than 30 mm, moved {posed_travel}"
    );
}

#[test]
fn steady_eye_moves_under_1_mm_over_a_bob_cycle_at_aim_minus_45_look_minus_35_and_yaw_30() {
    let (steady_travel, posed_travel) =
        travel_over_a_cycle_at_aim_minus_45_look_minus_35(30.0_f32.to_radians());

    assert!(
        steady_travel <= 1e-3,
        "the steady eye moves {steady_travel} m"
    );
    assert!(
        posed_travel > 0.03,
        "the posed eye must move more than 30 mm, moved {posed_travel}"
    );
}

/// The steady eye of a bobbing character 23 ticks in, at the angles, against the eye of a fresh
/// one at the same angles (clip time 0: the pelvis at rest, the spine unpitched) raised by the
/// pelvis's average rise, half of `BOB_RISE`. The sway and the spine pitch average to nothing,
/// and the turns pivot on node origins, so the lift carries through at every angle.
fn assert_steady_eye_is_the_fresh_eye_lifted(aim: f32, look: f32, yaw: f32) {
    let (_dir, model) = load_bob();
    let set_angles = |animator: &mut Animator| {
        animator.set_aim_pitch(aim);
        animator.set_look_pitch(look);
        animator.set_aim_yaw(yaw);
    };
    let mut running = bobbing(&model);
    set_angles(&mut running);
    for _ in 0..23 {
        running.advance(&model, TICK);
    }
    let mut fresh = bobbing(&model);
    set_angles(&mut fresh);
    let view = view(yaw, aim + look);

    let steady = steady_eye_of(&running, &model, view);

    let expected = posed_eye_of(&fresh, &model, view) + Vec3::new(0.0, BOB_RISE / 2.0, 0.0);
    assert_near(steady, expected, 1e-5, "steady eye");
}

#[test]
fn steady_eye_at_level_view_is_the_rest_eye_lifted_by_half_the_bob_rise() {
    assert_steady_eye_is_the_fresh_eye_lifted(0.0, 0.0, 0.0);
}

#[test]
fn steady_eye_at_aim_minus_45_and_look_minus_35_is_the_rest_eye_lifted_by_half_the_bob_rise() {
    assert_steady_eye_is_the_fresh_eye_lifted(-45.0_f32.to_radians(), -35.0_f32.to_radians(), 0.0);
}

#[test]
fn steady_eye_at_aim_minus_45_look_minus_35_and_yaw_30_is_the_rest_eye_lifted_by_half_the_bob_rise()
{
    assert_steady_eye_is_the_fresh_eye_lifted(
        -45.0_f32.to_radians(),
        -35.0_f32.to_radians(),
        30.0_f32.to_radians(),
    );
}

#[test]
fn steady_eye_follows_the_crouch_clip_down() {
    let (_dir, model) = load_bob();
    let mut animator = playing(&model, "crouch", Playback::Once);
    animator.set_aim_chain(chain(&model));
    animator.set_aim_pitch(-0.4);
    animator.set_look_pitch(-0.3);
    let level = view(0.0, -0.7);
    let standing = steady_eye_of(&animator, &model, level);
    let mut heights = vec![standing.y];

    for tick in 0..31 {
        animator.advance(&model, TICK);
        let steady = steady_eye_of(&animator, &model, level);
        assert_near(
            steady,
            posed_eye_of(&animator, &model, level),
            1e-6,
            &format!("tick {tick}: steady is posed"),
        );
        heights.push(steady.y);
    }

    assert!(
        heights.windows(2).all(|pair| pair[1] <= pair[0]),
        "the eye only goes down: {heights:?}"
    );
    let crouched = steady_eye_of(&animator, &model, level);
    assert_near(
        standing - crouched,
        Vec3::new(0.0, CROUCH_DROP, 0.0),
        1e-5,
        "drop from standing",
    );
}

/// An independent run of the bob: its own load, the angles changed on several ticks, the
/// steady and posed eyes at tick 130.
fn steady_eye_at_tick_130() -> (Vec3, Vec3) {
    let (_dir, model) = load_bob();
    let mut animator = bobbing(&model);
    let mut aim = 0.0;
    let mut look = 0.0;
    let mut yaw = 0.0;
    let mut eyes = (Vec3::ZERO, Vec3::ZERO);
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
            let view = view(yaw, aim + look);
            eyes = (
                steady_eye_of(&animator, &model, view),
                posed_eye_of(&animator, &model, view),
            );
        }
    }
    eyes
}

#[test]
fn two_runs_read_bit_equal_steady_eyes_at_tick_130() {
    let (first, first_posed) = steady_eye_at_tick_130();
    let (second, _) = steady_eye_at_tick_130();

    let apart = first.distance(first_posed);
    assert!(
        (0.01..0.1).contains(&apart),
        "at tick 130 the steady eye is the posed eye less its bob, {apart} m away: steady {first:?}, posed {first_posed:?}"
    );
    assert_eq!(first.x.to_bits(), second.x.to_bits());
    assert_eq!(first.y.to_bits(), second.y.to_bits());
    assert_eq!(first.z.to_bits(), second.z.to_bits());
    assert!(first.is_finite());
    assert!(first.length() > 1.0, "the eye is read");
}

fn bits(pose: &Pose) -> Vec<[u32; 12]> {
    pose.nodes()
        .iter()
        .map(|m: &Affine3A| m.to_cols_array().map(f32::to_bits))
        .collect()
}

#[test]
fn steady_pose_of_a_once_base_clip_is_the_pose() {
    let (_dir, model) = load_bob();
    let mut animator = playing(&model, "crouch", Playback::Once);
    animator.set_aim_chain(chain(&model));
    animator.set_aim_pitch(-0.4);
    animator.set_look_pitch(-0.3);
    animator.set_aim_yaw(0.5);

    for _ in 0..20 {
        animator.advance(&model, TICK);
        assert_eq!(
            bits(&animator.steady_pose(&model)),
            bits(&animator.pose(&model))
        );
    }
}

#[test]
fn steady_pose_of_a_ticks_base_clip_is_the_pose() {
    let (_dir, model) = load_bob();
    let ticks = NonZeroU32::new(60).expect("60 is positive");
    let mut animator = playing(&model, "bob", Playback::Ticks(ticks));
    animator.set_aim_chain(chain(&model));
    animator.set_aim_pitch(-0.4);
    animator.set_aim_yaw(0.5);

    for _ in 0..20 {
        animator.advance(&model, TICK);
        assert_eq!(
            bits(&animator.steady_pose(&model)),
            bits(&animator.pose(&model))
        );
    }
}

#[test]
fn steady_pose_keeps_an_upper_body_actions_motion() {
    let (_dir, model) = load_bob_with(true);
    let spine = node_named(&model, "spine_01");
    let mut animator = bobbing(&model);
    animator
        .play_action(&model, "reload", Playback::Once, Region::From(spine))
        .expect("the clip and node exist");
    for _ in 0..90 {
        animator.advance(&model, TICK);
    }
    let steady = animator.steady_pose(&model);
    let posed = animator.pose(&model);
    let rest = model.rest_pose();
    let relative = |pose: &Pose, node: usize| pose.nodes()[spine].inverse() * pose.nodes()[node];

    let mut region = 0;
    for node in 0..model.nodes().len() {
        if node == spine || is_below(&model, node, spine) {
            region += 1;
            let (kept, expected) = (relative(&steady, node), relative(&posed, node));
            assert!(
                kept.abs_diff_eq(expected, 1e-5),
                "node {node}: {kept:?} != {expected:?}"
            );
        }
    }

    let hand = node_named(&model, "hand_r");
    assert!(region > 5, "the region holds the arm and the head");
    assert!(
        !relative(&steady, hand).abs_diff_eq(relative(&rest, hand), 0.05),
        "the reload moves the hand from its rest"
    );
    let pelvis = node_named(&model, "pelvis");
    assert!(
        steady.nodes()[pelvis]
            .translation
            .distance(posed.nodes()[pelvis].translation)
            > 0.01,
        "outside the region the base is averaged"
    );
    let spine_in_pelvis = |pose: &Pose| pose.nodes()[pelvis].inverse() * pose.nodes()[spine];
    let (kept, expected) = (spine_in_pelvis(&steady), spine_in_pelvis(&posed));
    assert!(
        kept.abs_diff_eq(expected, 1e-5),
        "spine_01 in the pelvis frame: {kept:?} != {expected:?}"
    );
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
#[should_panic(expected = "is not a node")]
fn pivot_out_of_range_panics() {
    let (_dir, model) = load();
    let pose = playing(&model, "walk", Playback::Loop).pose(&model);
    let eye = Eye {
        pivot: pose.nodes().len(),
        offset: OFFSET,
    };

    eye.point(pose.nodes(), Affine3A::IDENTITY, Quat::IDENTITY);
}
