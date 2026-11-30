//! A sim-timed action clip over locomotion, driven the way a sim ticks: `advance` once per
//! tick before that tick's commands.

use std::num::NonZeroU32;

use glam::Affine3A;
use glam::{Mat3A, Quat, Vec3};
use moho_level::Assembly;
use moho_level::anim::AimLink;
use moho_level::anim::{
    Animator, ClipError, ClipPlayer, Feet, FootTarget, Leg, Playback, Pose, Region,
};
use moho_level::humanoid::{Bone, Humanoid};
use moho_level::{Model, load_model};
use moho_physics::{HitTag, HitVolume};
use tempfile::TempDir;

use crate::support::humanoid::{
    HumanoidSpec, RELOAD_DURATION, SPINE_01_TWIST, SPINE_03_TWIST, STEP_TURN, twist_from_rest,
    write_humanoid,
};

const TICK: f32 = 1.0 / 60.0;

/// A reload of 2.6 s at 60 Hz.
const RELOAD_TICKS: u32 = 156;

const START_TICK: usize = 100;

fn load() -> (TempDir, Model) {
    let spec = HumanoidSpec {
        reload: true,
        ..HumanoidSpec::default()
    };
    let (dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn walker(model: &Model) -> Animator {
    Animator::new(ClipPlayer::new(model, "walk", Playback::Loop).expect("walk exists"))
}

fn ticks(n: u32) -> Playback {
    Playback::Ticks(NonZeroU32::new(n).expect("n is positive"))
}

/// The animator after each tick's advance and commands, from tick 0 to `last_tick`.
fn simulate(
    model: &Model,
    reload: Option<Playback>,
    cancel_at: Option<usize>,
    last_tick: usize,
) -> Vec<Animator> {
    let mut animator = walker(model);
    let mut states = Vec::new();
    for tick in 0..=last_tick {
        animator.advance(model, TICK);
        if tick == START_TICK
            && let Some(playback) = reload
        {
            animator
                .play_action(model, "reload", playback, Region::Whole)
                .expect("reload exists");
        }
        if Some(tick) == cancel_at {
            animator.cancel_action();
        }
        states.push(animator.clone());
    }
    states
}

fn pose_bits(pose: &Pose) -> Vec<[u32; 12]> {
    pose.nodes()
        .iter()
        .map(|m: &Affine3A| m.to_cols_array().map(f32::to_bits))
        .collect()
}

#[test]
fn reload_for_156_ticks_reaches_its_last_pose_on_tick_256_and_not_before() {
    let (_dir, model) = load();
    let reload = model.clip("reload").expect("reload exists");
    let duration = model.clips()[reload].duration();
    let last = pose_bits(&model.pose(reload, duration));

    let states = simulate(&model, Some(ticks(RELOAD_TICKS)), None, 256);

    assert_eq!(duration, RELOAD_DURATION);
    assert!(states[START_TICK - 1].action().is_none());
    assert_eq!(states[START_TICK].action().expect("started").time(), 0.0);
    let before = &states[255];
    let action = before.action().expect("still playing at tick 255");
    assert!(action.time() < duration, "{}", action.time());
    assert!(!action.is_finished(&model));
    assert_ne!(pose_bits(&before.pose(&model)), last);
    let end = &states[256];
    let action = end.action().expect("still held at tick 256");
    assert_eq!(action.time(), duration);
    assert!(action.is_finished(&model));
    assert_eq!(pose_bits(&end.pose(&model)), last);
}

#[test]
fn two_runs_give_bit_equal_poses_at_tick_130() {
    let (_first_dir, first) = load();
    let (_second_dir, second) = load();

    let a = simulate(&first, Some(ticks(RELOAD_TICKS)), None, 130);
    let b = simulate(&second, Some(ticks(RELOAD_TICKS)), None, 130);

    let (a, b) = (a[130].pose(&first), b[130].pose(&second));
    assert_eq!(pose_bits(&a), pose_bits(&b));
    let never = simulate(&first, None, None, 130);
    assert_ne!(pose_bits(&a), pose_bits(&never[130].pose(&first)));
}

#[test]
fn cancel_at_tick_120_gives_the_pose_of_a_character_that_never_reloaded() {
    let (_dir, model) = load();

    let cancelled = simulate(&model, Some(ticks(RELOAD_TICKS)), Some(120), 180);
    let never = simulate(&model, None, None, 180);

    assert_ne!(
        pose_bits(&cancelled[119].pose(&model)),
        pose_bits(&never[119].pose(&model)),
    );
    for tick in 120..180 {
        assert!(cancelled[tick].action().is_none(), "tick {tick}");
        assert_eq!(
            pose_bits(&cancelled[tick].pose(&model)),
            pose_bits(&never[tick].pose(&model)),
            "tick {tick}"
        );
    }
}

#[test]
fn finished_action_is_dropped_on_the_next_advance() {
    let (_dir, model) = load();

    let states = simulate(&model, Some(ticks(RELOAD_TICKS)), None, 257);
    let never = simulate(&model, None, None, 257);

    assert!(states[256].action().is_some());
    assert!(states[257].action().is_none());
    assert_eq!(
        pose_bits(&states[257].pose(&model)),
        pose_bits(&never[257].pose(&model)),
    );
}

#[test]
fn play_action_replaces_a_running_action() {
    let (_dir, model) = load();
    let duration = model.clips()[model.clip("reload").expect("reload exists")].duration();
    let mut animator = walker(&model);
    let mut states = Vec::new();

    for tick in 0..=286 {
        animator.advance(&model, TICK);
        if tick == START_TICK || tick == 130 {
            animator
                .play_action(&model, "reload", ticks(RELOAD_TICKS), Region::Whole)
                .expect("reload exists");
        }
        states.push(animator.clone());
    }

    assert_eq!(states[130].action().expect("restarted").time(), 0.0);
    for (tick, state) in states.iter().enumerate().take(286).skip(131) {
        let action = state.action().expect("still playing");
        assert!(!action.is_finished(&model), "tick {tick}");
        assert!(action.time() < duration, "tick {tick}");
    }
    let end = states[286].action().expect("held on its last tick");
    assert_eq!(end.time(), duration);
    assert!(end.is_finished(&model));
}

#[test]
fn looping_action_never_ends_until_cancelled() {
    let (_dir, model) = load();

    let states = simulate(&model, Some(Playback::Loop), Some(1000), 1000);
    let never = simulate(&model, None, None, 1000);

    for (tick, state) in states.iter().enumerate().take(1000).skip(START_TICK) {
        let action = state.action().expect("still looping");
        assert!(!action.is_finished(&model), "tick {tick}");
    }
    assert!(states[1000].action().is_none());
    assert_eq!(
        pose_bits(&states[1000].pose(&model)),
        pose_bits(&never[1000].pose(&model)),
    );
}

#[test]
fn unknown_action_clip_changes_nothing() {
    let (_dir, model) = load();
    let idle = walker(&model);
    let mut playing = simulate(&model, Some(ticks(RELOAD_TICKS)), None, 130).remove(130);
    let mut not_playing = idle.clone();
    let playing_before = playing.clone();

    let from_playing = playing.play_action(&model, "dance", Playback::Once, Region::Whole);
    let from_idle = not_playing.play_action(&model, "dance", Playback::Once, Region::Whole);

    let expected = ClipError::UnknownClip {
        name: "dance".into(),
    };
    assert_eq!(from_playing, Err(expected));
    assert_eq!(
        from_idle,
        Err(ClipError::UnknownClip {
            name: "dance".into()
        })
    );
    assert_eq!(playing, playing_before);
    assert_eq!(not_playing, idle);
}

/// Walk index of `spine_01`, the root of the upper body.
const SPINE_01: usize = 1;

/// Walk indices of the upper body: `spine_01` and every node below it.
const UPPER_BODY: std::ops::RangeInclusive<usize> = 1..=10;

/// Walk indices of `pelvis` and the legs.
const LOWER_BODY: [usize; 7] = [0, 11, 12, 13, 14, 15, 16];

fn load_with_idle() -> (TempDir, Model) {
    let spec = HumanoidSpec {
        reload: true,
        idle: true,
        ..HumanoidSpec::default()
    };
    let (dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

fn looping(model: &Model, clip: &str) -> Animator {
    Animator::new(ClipPlayer::new(model, clip, Playback::Loop).expect("clip exists"))
}

/// The animator on `base` after each tick's advance and commands, from tick 0 to `last_tick`.
/// `reload` starts on tick `start` over `region` and is cancelled on tick `cancel_at`.
fn simulate_over(
    model: &Model,
    base: &str,
    reload: Option<(Playback, Region)>,
    start: usize,
    cancel_at: Option<usize>,
    last_tick: usize,
) -> Vec<Animator> {
    let mut animator = looping(model, base);
    let mut states = Vec::new();
    for tick in 0..=last_tick {
        animator.advance(model, TICK);
        if tick == start
            && let Some((playback, region)) = reload
        {
            animator
                .play_action(model, "reload", playback, region)
                .expect("reload exists");
        }
        if Some(tick) == cancel_at {
            animator.cancel_action();
        }
        states.push(animator.clone());
    }
    states
}

fn upper_body() -> Region {
    Region::From(SPINE_01)
}

fn assert_nodes_bit_equal(actual: &Pose, expected: &Pose, nodes: &[usize], context: &str) {
    for &node in nodes {
        assert_eq!(
            actual.nodes()[node].to_cols_array().map(f32::to_bits),
            expected.nodes()[node].to_cols_array().map(f32::to_bits),
            "{context}: node {node}"
        );
    }
}

#[test]
fn reload_from_spine_01_over_walk_moves_the_upper_body_and_not_the_legs() {
    let (_dir, model) = load_with_idle();
    let reload = model.clip("reload").expect("reload exists");

    let layered = simulate_over(
        &model,
        "walk",
        Some((ticks(RELOAD_TICKS), upper_body())),
        START_TICK,
        None,
        130,
    );
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 130);

    let state = &layered[130];
    let pose = state.pose(&model);
    let walk = walking[130].pose(&model);
    let time = state.action().expect("reload is playing").time();
    let reload_pose = model.pose(reload, time);
    assert_nodes_bit_equal(&pose, &walk, &LOWER_BODY, "legs follow walk");
    for node in UPPER_BODY {
        let parent = model.nodes()[node].parent.expect("upper body has parents");
        let local = reload_pose.nodes()[parent].inverse() * reload_pose.nodes()[node];
        let expected = pose.nodes()[parent] * local;
        assert!(
            pose.nodes()[node].abs_diff_eq(expected, 1e-5),
            "node {node}: {:?} != {expected:?}",
            pose.nodes()[node]
        );
    }
    let spine_parent = model.nodes()[SPINE_01].parent.expect("spine has a parent");
    assert_eq!(spine_parent, 0);
    assert_ne!(
        reload_pose.nodes()[0],
        walk.nodes()[0],
        "the action's pelvis differs from the base's"
    );
    let spine_local = reload_pose.nodes()[0].inverse() * reload_pose.nodes()[SPINE_01];
    assert!(
        pose.nodes()[SPINE_01].abs_diff_eq(walk.nodes()[0] * spine_local, 1e-5),
        "the upper body rides the base's pelvis"
    );
    assert_ne!(pose.nodes()[SPINE_01], walk.nodes()[SPINE_01]);
    assert_ne!(pose.nodes()[9], walk.nodes()[9]);
}

#[test]
fn upper_body_follows_idle_again_after_reload_ends() {
    let (_dir, model) = load_with_idle();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));

    let states = simulate_over(&model, "idle", reload, START_TICK, None, 260);
    let never = simulate_over(&model, "idle", None, START_TICK, None, 260);

    let all: Vec<usize> = (0..model.nodes().len()).collect();
    assert_ne!(
        states[256].pose(&model).nodes()[SPINE_01],
        never[256].pose(&model).nodes()[SPINE_01],
        "the layer still holds its last pose on tick 256"
    );
    for tick in 257..=260 {
        assert!(states[tick].action().is_none(), "tick {tick}");
        assert_nodes_bit_equal(
            &states[tick].pose(&model),
            &never[tick].pose(&model),
            &all,
            &format!("tick {tick}"),
        );
    }
}

#[test]
fn upper_body_follows_idle_again_after_reload_is_cancelled() {
    let (_dir, model) = load_with_idle();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));

    let cancelled = simulate_over(&model, "idle", reload, START_TICK, Some(120), 180);
    let never = simulate_over(&model, "idle", None, START_TICK, None, 180);

    let all: Vec<usize> = (0..model.nodes().len()).collect();
    assert_ne!(
        cancelled[119].pose(&model).nodes()[SPINE_01],
        never[119].pose(&model).nodes()[SPINE_01],
    );
    for tick in 120..=180 {
        assert_nodes_bit_equal(
            &cancelled[tick].pose(&model),
            &never[tick].pose(&model),
            &all,
            &format!("tick {tick}"),
        );
    }
}

#[test]
fn two_runs_of_reload_over_walk_are_bit_equal_at_tick_45() {
    let (_first_dir, first) = load_with_idle();
    let (_second_dir, second) = load_with_idle();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));

    let a = simulate_over(&first, "walk", reload, 0, None, 45);
    let b = simulate_over(&second, "walk", reload, 0, None, 45);

    let (a, b) = (a[45].pose(&first), b[45].pose(&second));
    assert_eq!(pose_bits(&a), pose_bits(&b));
    let never = simulate_over(&first, "walk", None, 0, None, 45);
    assert_ne!(pose_bits(&a), pose_bits(&never[45].pose(&first)));
    assert_nodes_bit_equal(&a, &never[45].pose(&first), &LOWER_BODY, "legs follow walk");
}

#[test]
fn leg_channels_in_the_action_are_ignored() {
    let (_dir, model) = load_with_idle();
    let reload = model.clip("reload").expect("reload exists");
    let thigh_l = 11;

    let layered = simulate_over(
        &model,
        "idle",
        Some((ticks(RELOAD_TICKS), upper_body())),
        START_TICK,
        None,
        150,
    );
    let idling = simulate_over(&model, "idle", None, START_TICK, None, 150);

    for tick in START_TICK..=150 {
        assert_nodes_bit_equal(
            &layered[tick].pose(&model),
            &idling[tick].pose(&model),
            &LOWER_BODY,
            &format!("tick {tick}"),
        );
    }
    let time = layered[150].action().expect("playing").time();
    assert_ne!(
        model.pose(reload, time).nodes()[thigh_l],
        idling[150].pose(&model).nodes()[thigh_l],
        "the action's leg channel moves the leg, so ignoring it is observable"
    );
}

#[test]
fn switching_the_base_under_an_action_keeps_the_action() {
    let (_dir, model) = load_with_idle();
    let reload = model.clip("reload").expect("reload exists");
    let idle = model.clip("idle").expect("idle exists");
    let mut states = simulate_over(
        &model,
        "walk",
        Some((ticks(RELOAD_TICKS), upper_body())),
        START_TICK,
        None,
        130,
    );
    let mut animator = states.remove(130);
    let action_before = animator.action().expect("playing").clone();

    animator
        .base_mut()
        .play(&model, "idle", Playback::Loop)
        .expect("idle exists");

    assert_eq!(animator.action(), Some(&action_before));
    let expected = model.layered_pose((idle, 0.0), (reload, action_before.time()), SPINE_01);
    assert_eq!(pose_bits(&animator.pose(&model)), pose_bits(&expected));
    let action_pose = model.pose(reload, action_before.time());
    let base_pose = model.pose(idle, 0.0);
    assert_ne!(action_pose.nodes()[0], base_pose.nodes()[0]);
    let spine_local = action_pose.nodes()[0].inverse() * action_pose.nodes()[SPINE_01];
    assert!(
        animator.pose(&model).nodes()[SPINE_01]
            .abs_diff_eq(base_pose.nodes()[0] * spine_local, 1e-5),
        "the upper body rides the new base's pelvis"
    );
    assert_nodes_bit_equal(
        &animator.pose(&model),
        &model.pose(idle, 0.0),
        &LOWER_BODY,
        "legs follow the new base",
    );
}

/// A walker advanced `ticks` ticks, with `reload` just started over `region`.
fn walker_reloading(model: &Model, region: Region, ticks: usize) -> Animator {
    let mut animator = walker(model);
    for _ in 0..ticks {
        animator.advance(model, TICK);
    }
    animator
        .play_action(model, "reload", Playback::Loop, region)
        .expect("reload exists");
    animator
}

#[test]
fn playing_a_whole_action_replaces_an_upper_body_action() {
    let (_dir, model) = load_with_idle();
    let reload = model.clip("reload").expect("reload exists");
    let mut animator = walker_reloading(&model, upper_body(), 30);
    let layered = pose_bits(&animator.pose(&model));

    animator
        .play_action(&model, "reload", Playback::Loop, Region::Whole)
        .expect("reload exists");
    animator.advance(&model, TICK);

    let time = animator.action().expect("playing").time();
    assert_eq!(
        pose_bits(&animator.pose(&model)),
        pose_bits(&model.pose(reload, time))
    );
    assert_ne!(pose_bits(&animator.pose(&model)), layered);
    let upper_only = model.layered_pose(
        (animator.base().clip(), animator.base().time()),
        (reload, time),
        SPINE_01,
    );
    assert_ne!(pose_bits(&animator.pose(&model)), pose_bits(&upper_only));
}

#[test]
fn playing_an_upper_body_action_replaces_a_whole_action() {
    let (_dir, model) = load_with_idle();
    let reload = model.clip("reload").expect("reload exists");
    let mut animator = walker_reloading(&model, Region::Whole, 30);

    animator
        .play_action(&model, "reload", Playback::Loop, upper_body())
        .expect("reload exists");
    animator.advance(&model, TICK);

    let time = animator.action().expect("playing").time();
    let base = (animator.base().clip(), animator.base().time());
    let expected = model.layered_pose(base, (reload, time), SPINE_01);
    assert_eq!(pose_bits(&animator.pose(&model)), pose_bits(&expected));
    assert_ne!(
        pose_bits(&animator.pose(&model)),
        pose_bits(&model.pose(reload, time))
    );
}

#[test]
fn cancelling_an_upper_body_action_returns_the_base_only_pose() {
    let (_dir, model) = load_with_idle();
    let mut animator = walker_reloading(&model, upper_body(), 30);
    let walking = simulate_over(&model, "walk", None, 0, None, 29).remove(29);
    assert_ne!(
        pose_bits(&animator.pose(&model)),
        pose_bits(&walking.pose(&model))
    );

    animator.cancel_action();

    assert!(animator.action().is_none());
    assert_eq!(
        pose_bits(&animator.pose(&model)),
        pose_bits(&walking.pose(&model))
    );
}

fn degrees(angle: f32) -> f32 {
    angle.to_radians()
}

/// A rig with the chain `spine_01`, `spine_02` and `spine_03` under the pelvis, and `reload`
/// and `idle` as clips.
fn load_aimer() -> (TempDir, Model) {
    let spec = HumanoidSpec {
        reload: true,
        idle: true,
        extra_spine: 2,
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

fn links(model: &Model, shares: &[(&str, f32)]) -> Vec<AimLink> {
    shares
        .iter()
        .map(|&(name, pitch_share)| AimLink {
            node: node_named(model, name),
            pitch_share,
            yaw_share: 0.0,
            look_share: 0.0,
        })
        .collect()
}

fn three_bone_chain(model: &Model) -> Vec<AimLink> {
    let third = 1.0 / 3.0;
    links(
        model,
        &[
            ("spine_01", third),
            ("spine_02", third),
            ("spine_03", third),
        ],
    )
}

/// Whether `node` is a strict descendant of `ancestor`.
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

/// Every node strictly below `ancestor`.
fn below(model: &Model, ancestor: usize) -> Vec<usize> {
    (0..model.nodes().len())
        .filter(|&node| is_below(model, node, ancestor))
        .collect()
}

/// Every node that is neither `spine_01` nor below it: the pelvis, the legs and loose roots.
fn lower_body(model: &Model) -> Vec<usize> {
    (0..model.nodes().len())
        .filter(|&node| node != SPINE_01 && !is_below(model, node, SPINE_01))
        .collect()
}

fn aiming(animator: &Animator, chain: Vec<AimLink>, pitch: f32) -> Animator {
    let mut aiming = animator.clone();
    aiming.set_aim_chain(chain);
    aiming.set_aim_pitch(pitch);
    aiming
}

/// The one rigid transform that takes every one of `nodes` from `before` to `after`.
fn shared_motion(after: &Pose, before: &Pose, nodes: &[usize]) -> Affine3A {
    let motion_of = |node: usize| after.nodes()[node] * before.nodes()[node].inverse();
    let motion = motion_of(nodes[0]);
    for &node in nodes {
        assert!(
            motion_of(node).abs_diff_eq(motion, 1e-4),
            "node {node}: {:?} != {motion:?}",
            motion_of(node)
        );
    }
    assert!(
        !motion.abs_diff_eq(Affine3A::IDENTITY, 1e-3),
        "the nodes did not move"
    );
    motion
}

fn assert_rotation(motion: Affine3A, expected: Quat) {
    let want = Mat3A::from_quat(expected);
    assert!(
        motion.matrix3.abs_diff_eq(want, 1e-5),
        "{:?} != {want:?}",
        motion.matrix3
    );
}

/// `node`'s transform in the frame of its parent's posed global.
fn relative(pose: &Pose, model: &Model, node: usize) -> Affine3A {
    let parent = model.nodes()[node].parent.expect("node has a parent");
    pose.nodes()[parent].inverse() * pose.nodes()[node]
}

/// `name` sits in `pitched` as in `walk`, turned by `angle` about model X relative to its parent.
fn assert_turned_relative_to_parent(
    model: &Model,
    pitched: &Pose,
    walk: &Pose,
    name: &str,
    angle: f32,
) {
    let node = node_named(model, name);
    let want = Mat3A::from_rotation_x(angle) * relative(walk, model, node).matrix3;
    let got = relative(pitched, model, node).matrix3;
    assert!(got.abs_diff_eq(want, 1e-5), "{name}: {got:?} != {want:?}");
}

#[test]
fn pitch_30_up_turns_everything_above_a_three_bone_chain_and_not_the_legs() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 130).remove(130);
    let pitching = aiming(&walking, three_bone_chain(&model), degrees(30.0));
    let above = below(&model, node_named(&model, "spine_03"));

    let pitched = pitching.pose(&model);
    let walk = walking.pose(&model);

    assert_nodes_bit_equal(&pitched, &walk, &lower_body(&model), "legs keep walk");
    assert_eq!(above.len(), 9, "neck, head, both arms and hands, the gun");
    let motion = shared_motion(&pitched, &walk, &above);
    assert_rotation(motion, Quat::from_rotation_x(-degrees(30.0)));
    let models = |_key: usize| &model;
    let mut character = Assembly::new(0_usize);
    character
        .attach(
            &models,
            "hand_r",
            Assembly::new(0_usize),
            Affine3A::IDENTITY,
        )
        .expect("hand_r exists");
    let rifle_before = character.posed_placements(&models, Affine3A::IDENTITY, &walk);
    let rifle_after = character.posed_placements(&models, Affine3A::IDENTITY, &pitched);
    assert_eq!(
        rifle_after.len(),
        4,
        "the body's two meshes and the rifle's two"
    );
    for (before, after) in rifle_before.iter().zip(&rifle_after).skip(2) {
        let moved = after.2 * before.2.inverse();
        assert!(moved.abs_diff_eq(motion, 1e-4), "{moved:?} != {motion:?}");
    }
}

#[test]
fn pitch_20_down_over_reload_on_idle_turns_the_reload_pose_and_not_the_legs() {
    let (_dir, model) = load_aimer();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));
    let reloading = simulate_over(&model, "idle", reload, START_TICK, None, 130).remove(130);
    let idling = simulate_over(&model, "idle", None, START_TICK, None, 130).remove(130);
    let pitching = aiming(&reloading, three_bone_chain(&model), degrees(-20.0));
    let above = below(&model, node_named(&model, "spine_03"));

    let pitched = pitching.pose(&model);
    let reload_pose = reloading.pose(&model);
    let idle = idling.pose(&model);

    assert_ne!(
        reload_pose.nodes()[SPINE_01],
        idle.nodes()[SPINE_01],
        "the reload layer is playing"
    );
    assert_nodes_bit_equal(&pitched, &idle, &lower_body(&model), "legs follow idle");
    let motion = shared_motion(&pitched, &reload_pose, &above);
    assert_rotation(motion, Quat::from_rotation_x(degrees(20.0)));
}

const HEAD: HitTag = HitTag(10);

fn head_volume(head: Affine3A) -> HitVolume {
    HitVolume {
        offset: Vec3::from(head.translation),
        rotation: Quat::from_mat3a(&head.matrix3),
        half_extents: Vec3::splat(0.1),
        tag: HEAD,
    }
}

/// Where the head of a rig at rest ends up when each link turns its node by its share of
/// `pitch` (positive up) about the model's X axis, working down the chain from the pelvis.
fn pitched_head(model: &Model, chain: &[AimLink], pitch: f32) -> Vec3 {
    let rest_of = |node: usize| Vec3::from(model.nodes()[node].rest.translation);
    let mut origin = rest_of(node_named(model, "pelvis"));
    let mut rest_origin = origin;
    let mut rotation = Quat::IDENTITY;
    for link in chain {
        let rest = rest_of(link.node);
        origin += rotation * (rest - rest_origin);
        rotation = Quat::from_rotation_x(-pitch * link.pitch_share) * rotation;
        rest_origin = rest;
    }
    origin + rotation * (rest_of(node_named(model, "head")) - rest_origin)
}

#[test]
fn head_hit_volume_follows_the_pitched_head() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let chain = three_bone_chain(&model);
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let pitching = aiming(&walking, chain.clone(), degrees(30.0));

    let flat = head_volume(humanoid.bone(&walking.pose(&model), Bone::Head));
    let raised = head_volume(humanoid.bone(&pitching.pose(&model), Bone::Head));

    let expected = pitched_head(&model, &chain, degrees(30.0));
    assert!(
        raised.offset.abs_diff_eq(expected, 1e-4),
        "{:?} != {expected:?}",
        raised.offset
    );
    assert_ne!(raised.offset, flat.offset);
    assert_ne!(raised.rotation, flat.rotation);
}

/// Pitches the sim sets, by tick.
const PITCHES: [(usize, f32); 4] = [(10, 0.1), (60, -0.3), (90, 0.5), (125, 0.2)];

fn pitched_run(model: &Model, pitching: bool) -> Animator {
    let mut animator = walker(model);
    if pitching {
        animator.set_aim_chain(three_bone_chain(model));
    }
    for tick in 0..=130 {
        animator.advance(model, TICK);
        if tick == START_TICK {
            animator
                .play_action(model, "reload", ticks(RELOAD_TICKS), upper_body())
                .expect("reload exists");
        }
        if pitching && let Some(&(_, radians)) = PITCHES.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_pitch(radians);
        }
    }
    animator
}

#[test]
fn two_runs_with_the_same_pitches_are_bit_equal_at_tick_130() {
    let (_first_dir, first) = load_aimer();
    let (_second_dir, second) = load_aimer();

    let a = pitched_run(&first, true).pose(&first);
    let b = pitched_run(&second, true).pose(&second);

    assert_eq!(pose_bits(&a), pose_bits(&b));
    let flat = pitched_run(&first, false).pose(&first);
    assert_ne!(pose_bits(&a), pose_bits(&flat));
}

#[test]
fn a_one_bone_chain_turns_spine_01_by_the_whole_pitch() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let pitching = aiming(&walking, links(&model, &[("spine_01", 1.0)]), degrees(30.0));

    assert_turned_relative_to_parent(
        &model,
        &pitching.pose(&model),
        &walking.pose(&model),
        "spine_01",
        -degrees(30.0),
    );
}

#[test]
fn a_three_bone_chain_turns_spine_02_by_a_third() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let pitching = aiming(&walking, three_bone_chain(&model), degrees(30.0));

    let (pitched, walk) = (pitching.pose(&model), walking.pose(&model));

    for name in ["spine_01", "spine_02", "spine_03"] {
        assert_turned_relative_to_parent(&model, &pitched, &walk, name, -degrees(10.0));
    }
}

#[test]
fn shares_need_not_sum_to_one() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let chain = links(&model, &[("spine_01", 0.5), ("spine_02", 0.25)]);
    let pitching = aiming(&walking, chain, degrees(30.0));
    let above = below(&model, node_named(&model, "spine_02"));

    let motion = shared_motion(&pitching.pose(&model), &walking.pose(&model), &above);

    assert_rotation(motion, Quat::from_rotation_x(-degrees(22.5)));
}

fn bits_of(animator: &Animator, model: &Model) -> Vec<[u32; 12]> {
    pose_bits(&animator.pose(model))
}

#[test]
fn empty_chain_or_zero_pitch_is_bit_equal_to_the_unpitched_pose() {
    let (_dir, model) = load_aimer();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));
    let state = simulate_over(&model, "idle", reload, START_TICK, None, 130).remove(130);
    let plain = bits_of(&state, &model);
    let chain = three_bone_chain(&model);
    let chain_only = aiming(&state, chain.clone(), 0.0);
    let pitch_only = aiming(&state, Vec::new(), degrees(30.0));
    let mut pitch_cleared = aiming(&state, chain.clone(), degrees(30.0));
    pitch_cleared.set_aim_pitch(0.0);
    let mut chain_emptied = aiming(&state, chain.clone(), degrees(30.0));
    chain_emptied.set_aim_chain(Vec::<AimLink>::new());
    let no_shares = aiming(&state, links(&model, &[("spine_01", 0.0)]), degrees(30.0));

    let turned = aiming(&state, chain, degrees(30.0));

    for (what, animator) in [
        ("chain without pitch", &chain_only),
        ("pitch without chain", &pitch_only),
        ("pitch set back to zero", &pitch_cleared),
        ("chain emptied", &chain_emptied),
        ("links with no share", &no_shares),
    ] {
        assert_eq!(bits_of(animator, &model), plain, "{what}");
    }
    assert_ne!(bits_of(&turned, &model), plain, "the control turns");
}

#[test]
fn positive_pitch_raises_the_front() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let pitching = aiming(&walking, three_bone_chain(&model), degrees(30.0));

    let ahead = |animator: &Animator| {
        humanoid
            .bone(&animator.pose(&model), Bone::Head)
            .transform_vector3(Vec3::Z)
    };

    let (level, raised) = (ahead(&walking), ahead(&pitching));

    assert!(level.y.abs() < 1e-5, "{level:?}");
    assert!((raised.y - degrees(30.0).sin()).abs() < 1e-4, "{raised:?}");
    assert!(raised.z < level.z, "the front also comes back: {raised:?}");
}

#[test]
fn pitch_holds_across_advances_until_set_again() {
    let (_dir, model) = load_aimer();
    let chain = three_bone_chain(&model);
    let mut held = aiming(&walker(&model), chain.clone(), 0.4);
    let mut plain = walker(&model);

    for _ in 0..5 {
        held.advance(&model, TICK);
        plain.advance(&model, TICK);
    }

    assert_eq!(held.aim_pitch(), 0.4);
    let set_late = aiming(&plain, chain, 0.4);
    assert_eq!(bits_of(&held, &model), bits_of(&set_late, &model));
    assert_ne!(bits_of(&held, &model), bits_of(&plain, &model));
    held.set_aim_pitch(0.0);
    assert_eq!(held.aim_pitch(), 0.0);
    assert_eq!(bits_of(&held, &model), bits_of(&plain, &model));
}

#[test]
fn a_new_chain_replaces_the_old_one() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let one_bone = links(&model, &[("spine_01", 1.0)]);
    let mut replaced = aiming(&walking, three_bone_chain(&model), degrees(30.0));
    replaced.set_aim_chain(one_bone.clone());
    let fresh = aiming(&walking, one_bone, degrees(30.0));

    assert_eq!(bits_of(&replaced, &model), bits_of(&fresh, &model));
    assert_ne!(bits_of(&replaced, &model), bits_of(&walking, &model));
}

#[test]
fn animators_with_different_aim_state_are_not_equal() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let chain = three_bone_chain(&model);

    let pitched = aiming(&walking, chain.clone(), 0.3);

    assert_eq!(pitched, aiming(&walking, chain.clone(), 0.3));
    assert_ne!(pitched, aiming(&walking, chain.clone(), 0.4));
    assert_ne!(pitched, aiming(&walking, Vec::new(), 0.3));
    assert_ne!(pitched, aiming(&walking, chain[..2].to_vec(), 0.3));
}

#[test]
fn pitch_turns_about_the_model_x_axis_even_when_a_chain_bone_is_rotated_by_the_clip() {
    let spec = HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    };
    let (_dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    let leaning = looping(&model, "lean");
    let pitching = aiming(&leaning, three_bone_chain(&model), degrees(30.0));
    let above = below(&model, node_named(&model, "spine_03"));

    let pitched = pitching.pose(&model);
    let lean = leaning.pose(&model);

    let spine = lean.nodes()[SPINE_01];
    let expected = Mat3A::from_rotation_z(0.5) * Mat3A::from_rotation_y(0.4);
    assert!(
        spine.matrix3.abs_diff_eq(expected, 1e-5),
        "the clip turns spine_01 about Z then Y: {:?}",
        spine.matrix3
    );
    let motion = shared_motion(&pitched, &lean, &above);
    assert_rotation(motion, Quat::from_rotation_x(-degrees(30.0)));
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "finite")]
fn setting_a_non_finite_pitch_panics_in_debug_builds() {
    let (_dir, model) = load_aimer();
    let mut animator = walker(&model);

    animator.set_aim_pitch(f32::NAN);
}

#[test]
fn pitch_over_a_whole_body_action_turns_the_action_pose_above_the_chain() {
    let (_dir, model) = load_aimer();
    let mut reloading = walker(&model);
    for _ in 0..30 {
        reloading.advance(&model, TICK);
    }
    reloading
        .play_action(&model, "reload", Playback::Loop, Region::Whole)
        .expect("reload exists");
    reloading.advance(&model, TICK);
    let pitching = aiming(&reloading, three_bone_chain(&model), degrees(30.0));
    let above = below(&model, node_named(&model, "spine_03"));

    let (pitched, action_pose) = (pitching.pose(&model), reloading.pose(&model));

    assert_nodes_bit_equal(
        &pitched,
        &action_pose,
        &lower_body(&model),
        "legs follow the action",
    );
    let motion = shared_motion(&pitched, &action_pose, &above);
    assert_rotation(motion, Quat::from_rotation_x(-degrees(30.0)));
}

#[test]
fn a_node_listed_twice_adds_its_shares() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let twice = links(&model, &[("spine_01", 0.5), ("spine_01", 0.5)]);
    let once = links(&model, &[("spine_01", 1.0)]);

    let doubled = aiming(&walking, twice, degrees(30.0)).pose(&model);
    let single = aiming(&walking, once, degrees(30.0)).pose(&model);

    for (node, (a, b)) in doubled.nodes().iter().zip(single.nodes()).enumerate() {
        assert!(a.abs_diff_eq(*b, 1e-6), "node {node}: {a:?} != {b:?}");
    }
}

#[test]
fn chain_order_does_not_change_the_pose() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let parent_first = three_bone_chain(&model);
    let child_first: Vec<AimLink> = parent_first.iter().rev().copied().collect();

    let a = aiming(&walking, parent_first, degrees(30.0));
    let b = aiming(&walking, child_first, degrees(30.0));

    assert_eq!(bits_of(&a, &model), bits_of(&b, &model));
    assert_ne!(bits_of(&a, &model), bits_of(&walking, &model));
}

#[test]
fn extreme_pitches_stay_finite_and_whole_turns_return_to_the_unpitched_pose() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let plain = walking.pose(&model);

    for pitch in [
        std::f32::consts::FRAC_PI_2,
        -std::f32::consts::FRAC_PI_2,
        6.0 * std::f32::consts::PI,
    ] {
        let pose = aiming(&walking, three_bone_chain(&model), pitch).pose(&model);
        for m in pose.nodes() {
            assert!(
                m.to_cols_array().iter().all(|v| v.is_finite()),
                "{pitch}: {m:?}"
            );
        }
        if pitch > 6.0 {
            for (node, (a, b)) in pose.nodes().iter().zip(plain.nodes()).enumerate() {
                assert!(a.abs_diff_eq(*b, 1e-4), "node {node}: {a:?} != {b:?}");
            }
        }
    }
}

#[test]
#[should_panic(expected = "is not a node")]
fn posing_with_a_link_past_the_last_node_panics() {
    let (_dir, model) = load_aimer();
    let link = AimLink {
        node: model.nodes().len(),
        pitch_share: 1.0,
        yaw_share: 0.0,
        look_share: 0.0,
    };
    let animator = aiming(&walker(&model), vec![link], 0.5);

    animator.pose(&model);
}

#[test]
#[should_panic(expected = "is not a node of the model")]
fn posing_with_a_yaw_link_past_the_last_node_panics() {
    let (_dir, model) = load_aimer();
    let link = AimLink {
        node: model.nodes().len(),
        pitch_share: 0.0,
        yaw_share: 1.0,
        look_share: 0.0,
    };
    let animator = turning(&walker(&model), vec![link], 0.5, 0.0);

    animator.pose(&model);
}

/// One link per `(name, pitch share, yaw share)`.
fn shared_links(model: &Model, shares: &[(&str, f32, f32)]) -> Vec<AimLink> {
    shares
        .iter()
        .map(|&(name, pitch_share, yaw_share)| AimLink {
            node: node_named(model, name),
            pitch_share,
            yaw_share,
            look_share: 0.0,
        })
        .collect()
}

/// `spine_01`, `spine_02` and `spine_03`, each with `pitch_share` and `yaw_share`.
fn spine_chain(model: &Model, pitch_share: f32, yaw_share: f32) -> Vec<AimLink> {
    shared_links(
        model,
        &[
            ("spine_01", pitch_share, yaw_share),
            ("spine_02", pitch_share, yaw_share),
            ("spine_03", pitch_share, yaw_share),
        ],
    )
}

/// `animator` with `chain`, the aim `yaw` and the aim `pitch` set.
fn turning(animator: &Animator, chain: Vec<AimLink>, yaw: f32, pitch: f32) -> Animator {
    let mut turning = aiming(animator, chain, pitch);
    turning.set_aim_yaw(yaw);
    turning
}

/// The rifle's two placements on `hand_r`: its transform in the model's frame.
fn rifle_globals(model: &Model, pose: &Pose) -> Vec<Affine3A> {
    let models = |_key: usize| model;
    let mut character = Assembly::new(0_usize);
    character
        .attach(
            &models,
            "hand_r",
            Assembly::new(0_usize),
            Affine3A::IDENTITY,
        )
        .expect("hand_r exists");
    let placed = character.posed_placements(&models, Affine3A::IDENTITY, pose);
    assert_eq!(placed.len(), 4, "the body's two meshes and the rifle's two");
    placed.iter().skip(2).map(|placement| placement.2).collect()
}

/// `name`'s posed twist about model +Y, from its rest.
fn twist_of(model: &Model, pose: &Pose, name: &str) -> f32 {
    let node = node_named(model, name);
    twist_from_rest(pose.nodes()[node], model.nodes()[node].rest)
}

fn assert_angle(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() <= 1e-5,
        "{what}: {actual} != {expected}"
    );
}

/// `name`'s rotation in the model's frame.
fn rotation_of(model: &Model, pose: &Pose, name: &str) -> Mat3A {
    pose.nodes()[node_named(model, name)].matrix3
}

fn assert_matrix(actual: Mat3A, expected: Quat, what: &str) {
    let want = Mat3A::from_quat(expected);
    assert!(
        actual.abs_diff_eq(want, 1e-5),
        "{what}: {actual:?} != {want:?}"
    );
}

#[test]
fn yaw_40_right_turns_everything_above_a_three_bone_chain_and_not_the_legs() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 130).remove(130);
    let chain = spine_chain(&model, 0.0, 1.0 / 3.0);
    let held = turning(&walking, chain.clone(), 0.0, 0.0);
    let yawing = turning(&walking, chain, -degrees(40.0), 0.0);
    let above = below(&model, node_named(&model, "spine_03"));

    let (yawed, held_pose, walk) = (yawing.pose(&model), held.pose(&model), walking.pose(&model));

    assert_nodes_bit_equal(&yawed, &walk, &lower_body(&model), "legs keep walk");
    assert_eq!(above.len(), 9, "neck, head, both arms and hands, the gun");
    let motion = shared_motion(&yawed, &held_pose, &above);
    assert_rotation(motion, Quat::from_rotation_y(-degrees(40.0)));
    let before = rifle_globals(&model, &held_pose);
    let after = rifle_globals(&model, &yawed);
    for (was, is) in before.iter().zip(&after) {
        let moved = *is * was.inverse();
        assert!(moved.abs_diff_eq(motion, 1e-4), "{moved:?} != {motion:?}");
    }
    assert_angle(
        twist_of(&model, &yawed, "spine_03"),
        -degrees(40.0),
        "spine_03 twist",
    );
}

#[test]
fn the_chest_faces_the_legs_through_a_step_that_turns_the_pelvis() {
    let spec = HumanoidSpec {
        step: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    };
    let (_dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    let step = model.clip("step").expect("step exists");
    let pelvis = node_named(&model, "pelvis");
    let mut animator = looping(&model, "step");
    animator.set_aim_chain(spine_chain(&model, 0.0, 1.0 / 3.0));
    let mut most_turned = 0.0_f32;
    let unturned = model.pose(step, 0.0);
    let above = below(&model, node_named(&model, "spine_03"));
    let unturned_rifle = rifle_globals(&model, &unturned);

    for tick in 0..59 {
        animator.advance(&model, TICK);
        let pose = animator.pose(&model);
        let clip = model.pose(step, animator.base().time());

        for &node in &above {
            assert!(
                pose.nodes()[node].abs_diff_eq(unturned.nodes()[node], 1e-5),
                "tick {tick}: node {node}: {:?} != {:?}",
                pose.nodes()[node],
                unturned.nodes()[node]
            );
        }
        for (is, was) in rifle_globals(&model, &pose).iter().zip(&unturned_rifle) {
            assert!(
                is.abs_diff_eq(*was, 1e-5),
                "tick {tick}: rifle {is:?} != {was:?}"
            );
        }

        assert_nodes_bit_equal(&pose, &clip, &[pelvis], &format!("tick {tick}"));
        assert_angle(
            twist_of(&model, &pose, "spine_03"),
            0.0,
            &format!("tick {tick}: chest twist"),
        );
        assert_angle(
            twist_of(&model, &pose, "head"),
            0.0,
            &format!("tick {tick}: head twist"),
        );
        most_turned = most_turned.max(twist_of(&model, &pose, "pelvis").abs());
    }

    assert!(
        most_turned > 0.9 * STEP_TURN,
        "the step turns the pelvis by {most_turned}"
    );
}

#[test]
fn yaw_and_pitch_turn_the_rifle_without_roll() {
    let (_dir, model) = load_aimer();
    let idling = simulate_over(&model, "idle", None, START_TICK, None, 30).remove(30);
    let chain = spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0);
    let held = turning(&idling, chain.clone(), 0.0, 0.0);
    let aimed = turning(&idling, chain, -degrees(40.0), degrees(20.0));

    let before = rifle_globals(&model, &held.pose(&model));
    let after = rifle_globals(&model, &aimed.pose(&model));

    let expected = Quat::from_rotation_y(-degrees(40.0)) * Quat::from_rotation_x(-degrees(20.0));
    assert_eq!(after.len(), 2);
    for (was, is) in before.iter().zip(&after) {
        assert_rotation(*is * was.inverse(), expected);
        let side = is.transform_vector3(Vec3::X);
        assert!(
            side.y.abs() <= 1e-5,
            "the rifle's side axis rolled: {side:?}"
        );
    }
}

#[test]
fn yaw_30_left_over_reload_on_idle_holds_the_reload_relative_to_the_chest() {
    let (_dir, model) = load_aimer();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));
    let reloading = simulate_over(&model, "idle", reload, START_TICK, None, 130).remove(130);
    let idling = simulate_over(&model, "idle", None, START_TICK, None, 130).remove(130);
    let yawing = turning(
        &reloading,
        spine_chain(&model, 0.0, 1.0 / 3.0),
        degrees(30.0),
        0.0,
    );
    let chest = node_named(&model, "spine_03");

    let yawed = yawing.pose(&model);
    let reload_pose = reloading.pose(&model);
    let idle = idling.pose(&model);

    assert_ne!(
        reload_pose.nodes()[SPINE_01],
        idle.nodes()[SPINE_01],
        "the reload layer is playing"
    );
    assert_nodes_bit_equal(&yawed, &idle, &lower_body(&model), "legs follow idle");
    assert_angle(
        twist_of(&model, &yawed, "spine_03"),
        degrees(30.0),
        "chest twist",
    );
    let held_below = below(&model, chest);
    assert_eq!(held_below.len(), 9);
    for node in held_below {
        let held = yawed.nodes()[chest].inverse() * yawed.nodes()[node];
        let reloaded = reload_pose.nodes()[chest].inverse() * reload_pose.nodes()[node];
        assert!(
            held.abs_diff_eq(reloaded, 1e-5),
            "node {node}: {held:?} != {reloaded:?}"
        );
    }
}

#[test]
fn head_hit_volume_follows_the_twisted_head() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let chain = spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0);
    let (yaw, pitch) = (-degrees(40.0), degrees(30.0));
    let aiming = turning(&walking, chain.clone(), yaw, pitch);
    let beside_the_head = Vec3::new(0.2, 0.05, 0.1);
    let riding = |head: Affine3A| head_volume(head * Affine3A::from_translation(beside_the_head));

    let flat = riding(humanoid.bone(&walking.pose(&model), Bone::Head));
    let turned = riding(humanoid.bone(&aiming.pose(&model), Bone::Head));

    let (head, rotation) = turned_head(&model, &chain, yaw, pitch);
    let expected = head + rotation * beside_the_head;
    assert!(
        turned.offset.abs_diff_eq(expected, 1e-4),
        "{:?} != {expected:?}",
        turned.offset
    );
    assert!(
        turned.rotation.angle_between(rotation) <= 1e-4,
        "{:?} is not {rotation:?}",
        turned.rotation
    );
    assert!(
        turned.offset.distance(flat.offset) > 0.1,
        "the volume moved off the unturned head"
    );
    assert!(turned.rotation.angle_between(flat.rotation) > 0.5);
}

/// Where the head of a rig at rest, and its rotation, end up when the chain's links are
/// applied in node order and each node's cumulative turn is `Ry(Σyaw · yaw) · Rx(-Σpitch · pitch)`
/// over the links at or above it.
fn turned_head(model: &Model, chain: &[AimLink], yaw: f32, pitch: f32) -> (Vec3, Quat) {
    let rest_of = |node: usize| Vec3::from(model.nodes()[node].rest.translation);
    let mut origin = rest_of(node_named(model, "pelvis"));
    let mut rest_origin = origin;
    let mut rotation = Quat::IDENTITY;
    let (mut yaw_sum, mut pitch_sum) = (0.0, 0.0);
    for link in chain {
        let rest = rest_of(link.node);
        origin += rotation * (rest - rest_origin);
        yaw_sum += link.yaw_share;
        pitch_sum += link.pitch_share;
        rotation = Quat::from_rotation_y(yaw_sum * yaw) * Quat::from_rotation_x(-pitch_sum * pitch);
        rest_origin = rest;
    }
    let head = origin + rotation * (rest_of(node_named(model, "head")) - rest_origin);
    (head, rotation)
}

/// Yaws the sim sets, by tick.
const YAWS: [(usize, f32); 4] = [(20, 0.3), (70, -0.6), (100, 0.9), (128, -0.2)];

fn aimed_run(model: &Model, yawing: bool) -> Animator {
    let mut animator = walker(model);
    animator.set_aim_chain(spine_chain(model, 1.0 / 3.0, 1.0 / 3.0));
    for tick in 0..=130 {
        animator.advance(model, TICK);
        if tick == START_TICK {
            animator
                .play_action(model, "reload", ticks(RELOAD_TICKS), upper_body())
                .expect("reload exists");
        }
        if let Some(&(_, radians)) = PITCHES.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_pitch(radians);
        }
        if yawing && let Some(&(_, radians)) = YAWS.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_yaw(radians);
        }
    }
    animator
}

#[test]
fn two_runs_with_the_same_yaws_and_pitches_are_bit_equal_at_tick_130() {
    let (_first_dir, first) = load_aimer();
    let (_second_dir, second) = load_aimer();

    let a = aimed_run(&first, true).pose(&first);
    let b = aimed_run(&second, true).pose(&second);

    assert_eq!(pose_bits(&a), pose_bits(&b));
    let pitch_only = aimed_run(&first, false).pose(&first);
    assert_ne!(
        pose_bits(&a),
        pose_bits(&pitch_only),
        "the yaws turn the pose"
    );
}

#[test]
fn a_three_bone_chain_turns_spine_02_by_a_third_of_each_angle() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let (yaw, pitch) = (-degrees(30.0), degrees(30.0));
    let aimed = turning(
        &walking,
        spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0),
        yaw,
        pitch,
    );

    let pose = aimed.pose(&model);

    for (name, links) in [("spine_01", 1.0), ("spine_02", 2.0), ("spine_03", 3.0)] {
        let sum = links / 3.0;
        let expected = Quat::from_rotation_y(yaw * sum) * Quat::from_rotation_x(-pitch * sum);
        assert_matrix(rotation_of(&model, &pose, name), expected, name);
    }
}

#[test]
fn pitch_on_spine_01_and_yaw_on_spine_03_turn_only_their_own_links() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let (yaw, pitch) = (-degrees(30.0), degrees(30.0));
    let chain = shared_links(&model, &[("spine_01", 1.0, 0.0), ("spine_03", 0.0, 1.0)]);
    let aimed = turning(&walking, chain, yaw, pitch);

    let pose = aimed.pose(&model);

    let turn_over_parent = |name: &str, parent: &str| {
        rotation_of(&model, &pose, name) * rotation_of(&model, &pose, parent).inverse()
    };
    assert_matrix(
        rotation_of(&model, &pose, "spine_01"),
        Quat::from_rotation_x(-pitch),
        "spine_01 takes all the pitch and none of the yaw",
    );
    assert_matrix(
        turn_over_parent("spine_02", "spine_01"),
        Quat::IDENTITY,
        "spine_02 has no link",
    );
    assert_matrix(
        turn_over_parent("spine_03", "spine_02"),
        Quat::from_rotation_y(yaw),
        "spine_03 takes all the yaw and none of the pitch",
    );
}

#[test]
fn zero_yaw_shares_or_an_empty_chain_are_bit_equal_to_the_unyawed_pose() {
    let (_dir, model) = load_aimer();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));
    let state = simulate_over(&model, "idle", reload, START_TICK, None, 130).remove(130);
    let plain = bits_of(&state, &model);
    let pitched = aiming(&state, spine_chain(&model, 1.0 / 3.0, 0.0), degrees(30.0));
    let pitch_only = bits_of(&pitched, &model);
    let yaw = degrees(40.0);
    let mut yawed_pitch_only = pitched.clone();
    yawed_pitch_only.set_aim_yaw(yaw);
    let mut yawed_no_chain = state.clone();
    yawed_no_chain.set_aim_yaw(yaw);
    let no_yaw_shares = turning(&state, spine_chain(&model, 0.0, 0.0), yaw, 0.0);
    let turning_chain = turning(
        &state,
        spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0),
        yaw,
        degrees(30.0),
    );

    assert_eq!(
        bits_of(&yawed_pitch_only, &model),
        pitch_only,
        "pitched chain"
    );
    assert_eq!(bits_of(&yawed_no_chain, &model), plain, "no chain");
    assert_eq!(
        bits_of(&no_yaw_shares, &model),
        plain,
        "links with no shares"
    );
    assert_ne!(pitch_only, plain, "the pitched control turns");
    assert_ne!(
        bits_of(&turning_chain, &model),
        pitch_only,
        "the yawed control turns"
    );
}

#[test]
fn positive_yaw_turns_the_front_toward_plus_x() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let yawing = turning(
        &walking,
        spine_chain(&model, 0.0, 1.0 / 3.0),
        degrees(30.0),
        0.0,
    );

    let ahead = |animator: &Animator| {
        humanoid
            .bone(&animator.pose(&model), Bone::Head)
            .transform_vector3(Vec3::Z)
    };

    let (level, turned) = (ahead(&walking), ahead(&yawing));

    assert_near_vec(level, Vec3::Z);
    assert_near_vec(
        turned,
        Vec3::new(degrees(30.0).sin(), 0.0, degrees(30.0).cos()),
    );
}

fn assert_near_vec(actual: Vec3, expected: Vec3) {
    assert!(
        actual.abs_diff_eq(expected, 1e-5),
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn yaw_holds_across_advances_until_set_again() {
    let (_dir, model) = load_aimer();
    let chain = spine_chain(&model, 0.0, 1.0 / 3.0);
    let mut held = turning(&walker(&model), chain.clone(), 0.4, 0.0);
    let mut plain = walker(&model);
    plain.set_aim_chain(chain.clone());

    for _ in 0..5 {
        held.advance(&model, TICK);
        plain.advance(&model, TICK);
    }

    assert_eq!(held.aim_yaw(), 0.4);
    assert_eq!(plain.aim_yaw(), 0.0);
    let set_late = turning(&plain, chain, 0.4, 0.0);
    assert_eq!(bits_of(&held, &model), bits_of(&set_late, &model));
    assert_ne!(bits_of(&held, &model), bits_of(&plain, &model));
    held.set_aim_yaw(0.0);
    assert_eq!(held.aim_yaw(), 0.0);
    assert_eq!(bits_of(&held, &model), bits_of(&plain, &model));
    assert_eq!(held, plain);
    assert_ne!(
        held, set_late,
        "animators with different yaws are not equal"
    );
}

#[test]
fn chain_order_and_duplicate_links_do_not_change_a_yawed_pose() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let parent_first = spine_chain(&model, 0.0, 1.0 / 3.0);
    let child_first: Vec<AimLink> = parent_first.iter().rev().copied().collect();
    let twice = shared_links(&model, &[("spine_01", 0.0, 0.5), ("spine_01", 0.0, 0.5)]);
    let once = shared_links(&model, &[("spine_01", 0.0, 1.0)]);
    let yaw = -degrees(35.0);

    let a = turning(&walking, parent_first.clone(), yaw, 0.0);
    let b = turning(&walking, child_first, yaw, 0.0);
    let doubled = turning(&walking, twice, yaw, 0.0);
    let single = turning(&walking, once.clone(), yaw, 0.0);

    assert_eq!(bits_of(&a, &model), bits_of(&b, &model));
    assert_eq!(bits_of(&doubled, &model), bits_of(&single, &model));
    let unyawed = turning(&walking, parent_first.clone(), 0.0, 0.0);
    assert_ne!(bits_of(&a, &model), bits_of(&unyawed, &model), "yaw turns");
    let unyawed_single = turning(&walking, once, 0.0, 0.0);
    assert_ne!(
        bits_of(&single, &model),
        bits_of(&unyawed_single, &model),
        "yaw turns"
    );
    let mixed = spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0);
    let mixed_reversed: Vec<AimLink> = mixed.iter().rev().copied().collect();
    let (a, b) = (
        turning(&walking, mixed, yaw, degrees(25.0)).pose(&model),
        turning(&walking, mixed_reversed, yaw, degrees(25.0)).pose(&model),
    );
    for (node, (x, y)) in a.nodes().iter().zip(b.nodes()).enumerate() {
        assert!(x.abs_diff_eq(*y, 1e-5), "node {node}: {x:?} != {y:?}");
    }
}

#[test]
fn yaw_shares_summing_to_one_half_keep_half_the_clips_twist() {
    let spec = HumanoidSpec {
        extra_spine: 2,
        lean: true,
        ..HumanoidSpec::default()
    };
    let (_dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    let leaning = looping(&model, "lean");
    let yaw = degrees(35.0);
    let held = turning(&leaning, spine_chain(&model, 0.0, 1.0 / 6.0), yaw, 0.0);

    let clip_twist = twist_of(&model, &leaning.pose(&model), "spine_03");
    let twist = twist_of(&model, &held.pose(&model), "spine_03");

    assert!(
        clip_twist.abs() > 0.2,
        "the clip twists the chest: {clip_twist}"
    );
    assert_angle(twist, clip_twist + 0.5 * (yaw - clip_twist), "chest twist");
}

fn assert_finite(pose: &Pose, what: &str) {
    for m in pose.nodes() {
        assert!(
            m.to_cols_array().iter().all(|v| v.is_finite()),
            "{what}: {m:?}"
        );
    }
}

#[test]
fn a_yaw_of_plus_or_minus_pi_turns_the_chest_half_way_round_and_stays_finite() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let chain = spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0);
    let right = turning(&walking, chain.clone(), std::f32::consts::PI, 0.0).pose(&model);
    let left = turning(&walking, chain, -std::f32::consts::PI, 0.0).pose(&model);

    assert_finite(&right, "+pi");
    assert_finite(&left, "-pi");
    for (pose, what) in [(&right, "+pi"), (&left, "-pi")] {
        let half_turn = twist_of(&model, pose, "spine_03").abs();
        assert!(
            (half_turn - std::f32::consts::PI).abs() <= 1e-4,
            "{what}: the chest turns half way round, not {half_turn}"
        );
        let front = pose.nodes()[node_named(&model, "head")].transform_vector3(Vec3::Z);
        assert!(front.z < -0.999, "{what}: the front faces {front:?}");
    }
}

#[test]
fn a_yaw_of_six_pi_is_the_plain_pose_and_is_not_wrapped_or_clamped() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let plain = walking.pose(&model);
    let chain = spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0);
    let quarter = std::f32::consts::FRAC_PI_2;
    let six_pi = 6.0 * std::f32::consts::PI;

    let whole_turns = turning(&walking, chain.clone(), six_pi, 0.0).pose(&model);
    let quarter_turn = turning(&walking, chain.clone(), quarter, 0.0).pose(&model);
    let turns_and_a_quarter = turning(&walking, chain, six_pi + quarter, 0.0).pose(&model);

    assert_finite(&whole_turns, "6 pi");
    for (node, (a, b)) in whole_turns.nodes().iter().zip(plain.nodes()).enumerate() {
        assert!(a.abs_diff_eq(*b, 1e-4), "node {node}: {a:?} != {b:?}");
    }
    assert_angle(
        twist_of(&model, &quarter_turn, "spine_03"),
        quarter,
        "a quarter turn is a quarter turn",
    );
    for (node, (a, b)) in turns_and_a_quarter
        .nodes()
        .iter()
        .zip(quarter_turn.nodes())
        .enumerate()
    {
        assert!(a.abs_diff_eq(*b, 1e-4), "node {node}: {a:?} != {b:?}");
    }
}

#[test]
fn a_chest_flipped_a_half_turn_by_the_clip_stays_finite_and_still_takes_the_yaw() {
    let spec = HumanoidSpec {
        extra_spine: 2,
        flip: true,
        ..HumanoidSpec::default()
    };
    let (_dir, path) = write_humanoid(&spec);
    let model = load_model(&path).expect("humanoid loads");
    let flipped = looping(&model, "flip");
    let chain = spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0);
    let held = turning(&flipped, chain.clone(), 0.0, 0.0);
    let yawing = turning(&flipped, chain, -degrees(40.0), 0.0);
    let above = below(&model, node_named(&model, "spine_03"));

    let (held_pose, yawed) = (held.pose(&model), yawing.pose(&model));

    assert_finite(&held_pose, "held");
    assert_finite(&yawed, "yawed");
    let motion = shared_motion(&yawed, &held_pose, &above);
    assert_rotation(motion, Quat::from_rotation_y(-degrees(40.0)));
}

fn load_with(spec: &HumanoidSpec) -> (TempDir, Model) {
    let (dir, path) = write_humanoid(spec);
    let model = load_model(&path).expect("humanoid loads");
    (dir, model)
}

#[test]
fn yaw_and_pitch_through_a_step_mid_turn_leave_the_rifle_level_and_turned_from_the_legs_axes() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let step = model.clip("step").expect("step exists");
    let mut animator = looping(&model, "step");
    animator.set_aim_chain(spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0));
    for _ in 0..30 {
        animator.advance(&model, TICK);
    }
    let (yaw, pitch) = (-degrees(40.0), degrees(20.0));
    animator.set_aim_yaw(yaw);
    animator.set_aim_pitch(pitch);

    let pose = animator.pose(&model);

    let unturned = rifle_globals(&model, &model.pose(step, 0.0));
    let pelvis_turn = twist_of(&model, &pose, "pelvis");
    assert!(
        pelvis_turn < -degrees(10.0),
        "the pelvis is mid-turn: {pelvis_turn}"
    );
    let expected = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-pitch);
    for (is, was) in rifle_globals(&model, &pose).iter().zip(&unturned) {
        assert_rotation(*is * was.inverse(), expected);
        let side = is.transform_vector3(Vec3::X);
        assert!(
            side.y.abs() <= 1e-5,
            "the rifle's side axis rolled: {side:?}"
        );
    }
}

#[test]
fn the_hold_measures_the_last_chain_bone_whatever_the_order_of_the_chain_list() {
    let (_dir, model) = load_with(&HumanoidSpec {
        extra_spine: 2,
        spine_twist: true,
        ..HumanoidSpec::default()
    });
    let twisted = looping(&model, "spine_twist");
    let yaw = degrees(35.0);
    let chain = spine_chain(&model, 0.0, 1.0 / 6.0);
    let reversed: Vec<AimLink> = chain.iter().rev().copied().collect();
    let parent_first = turning(&twisted, chain, yaw, 0.0);
    let child_first = turning(&twisted, reversed, yaw, 0.0);

    let clip = twisted.pose(&model);
    let held = parent_first.pose(&model);

    let clip_twist = twist_of(&model, &clip, "spine_03");
    assert_angle(
        clip_twist,
        SPINE_01_TWIST + SPINE_03_TWIST,
        "the chest's clip twist is the sum of its bones' own",
    );
    assert!(
        (twist_of(&model, &clip, "spine_01") - clip_twist).abs() > 0.1,
        "spine_01 twists by its own amount"
    );
    assert_angle(
        twist_of(&model, &held, "spine_03"),
        clip_twist + 0.5 * (yaw - clip_twist),
        "chest twist",
    );
    assert_eq!(
        bits_of(&parent_first, &model),
        bits_of(&child_first, &model)
    );
}

#[test]
fn the_chest_lands_at_the_aim_yaw_on_a_rig_whose_spine_rests_rotated() {
    let (_dir, model) = load_with(&HumanoidSpec {
        extra_spine: 2,
        spine_twist: true,
        tilted_rest: true,
        ..HumanoidSpec::default()
    });
    let chest = node_named(&model, "spine_03");
    let rest_rotation = Quat::from_mat3a(&model.nodes()[chest].rest.matrix3);
    assert!(
        rest_rotation.angle_between(Quat::IDENTITY) > 0.3,
        "the chest rests rotated: {rest_rotation:?}"
    );
    let chain = spine_chain(&model, 0.0, 1.0 / 3.0);
    let above = below(&model, chest);

    for base in ["walk", "spine_twist"] {
        let playing = looping(&model, base);
        let held = turning(&playing, chain.clone(), 0.0, 0.0).pose(&model);
        let yawed = turning(&playing, chain.clone(), -degrees(40.0), 0.0).pose(&model);

        assert_angle(
            twist_of(&model, &held, "spine_03"),
            0.0,
            &format!("{base}: chest twist at yaw 0"),
        );
        assert_angle(
            twist_of(&model, &yawed, "spine_03"),
            -degrees(40.0),
            &format!("{base}: chest twist at yaw -40"),
        );
        let motion = shared_motion(&yawed, &held, &above);
        assert_rotation(motion, Quat::from_rotation_y(-degrees(40.0)));
    }
}

/// An animator on `base` advanced `count` ticks.
fn advanced(model: &Model, base: &str, count: usize) -> Animator {
    let mut animator = looping(model, base);
    for _ in 0..count {
        animator.advance(model, TICK);
    }
    animator
}

#[test]
fn yaw_and_pitch_over_a_reload_on_a_mid_turn_step_keep_the_legs_and_the_chest_at_the_aim() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        reload: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let step = model.clip("step").expect("step exists");
    let mut animator = advanced(&model, "step", 30);
    animator
        .play_action(&model, "reload", Playback::Loop, upper_body())
        .expect("reload exists");
    animator.advance(&model, TICK);
    let aimed = turning(
        &animator,
        spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0),
        -degrees(40.0),
        degrees(20.0),
    );

    let pose = aimed.pose(&model);

    let step_alone = model.pose(step, animator.base().time());
    assert_nodes_bit_equal(&pose, &step_alone, &lower_body(&model), "legs follow step");
    assert!(twist_of(&model, &pose, "pelvis") < -degrees(10.0));
    assert_finite(&pose, "aimed");
    assert_angle(
        twist_of(&model, &pose, "spine_03"),
        -degrees(40.0),
        "chest twist",
    );
}

#[test]
fn pitch_changes_nothing_on_a_yaw_only_chain_even_with_a_hold() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let stepping = advanced(&model, "step", 30);
    let chain = shared_links(&model, &[("spine_03", 0.0, 1.0)]);

    let level = turning(&stepping, chain.clone(), -degrees(30.0), 0.0);
    let pitched = turning(&stepping, chain, -degrees(30.0), degrees(25.0));

    assert_eq!(bits_of(&level, &model), bits_of(&pitched, &model));
    let unaimed = bits_of(&stepping, &model);
    assert_ne!(bits_of(&level, &model), unaimed, "the yaw turns the chest");
}

#[test]
fn planted_feet_land_on_their_targets_after_a_yaw_and_pitch_with_a_hold() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        soles: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let leg = |thigh, calf, foot, sole: &str| Leg {
        thigh: humanoid.node(thigh),
        calf: humanoid.node(calf),
        foot: humanoid.node(foot),
        sole: node_named(&model, sole),
    };
    let feet = Feet {
        pelvis: humanoid.node(Bone::Pelvis),
        left: leg(Bone::ThighL, Bone::CalfL, Bone::FootL, "sole_l"),
        right: leg(Bone::ThighR, Bone::CalfR, Bone::FootR, "sole_r"),
        max_drop: 0.3,
    };
    let stepping = advanced(&model, "step", 30);
    let clip = stepping.pose(&model);
    let origin = |pose: &Pose, node: usize| Vec3::from(pose.nodes()[node].translation);
    let left = origin(&clip, feet.left.sole) + Vec3::new(0.0, 0.05, 0.0);
    let right = origin(&clip, feet.right.sole) + Vec3::new(0.0, 0.02, 0.0);
    let mut planting = turning(
        &stepping,
        spine_chain(&model, 1.0 / 3.0, 1.0 / 3.0),
        -degrees(45.0),
        degrees(30.0),
    );
    planting.set_feet(Some(feet));
    planting.set_foot_targets(
        Some(FootTarget {
            point: left,
            up: Vec3::Y,
        }),
        Some(FootTarget {
            point: right,
            up: Vec3::Y,
        }),
    );
    planting.set_foot_weight(1.0);

    let pose = planting.pose(&model);

    assert!(twist_of(&model, &pose, "pelvis") < -degrees(10.0));
    assert_near_vec_to(origin(&pose, feet.left.sole), left, 1e-4);
    assert_near_vec_to(origin(&pose, feet.right.sole), right, 1e-4);
    assert_angle(
        twist_of(&model, &pose, "spine_03"),
        -degrees(45.0),
        "chest twist",
    );
}

fn assert_near_vec_to(actual: Vec3, expected: Vec3, tolerance: f32) {
    assert!(
        actual.abs_diff_eq(expected, tolerance),
        "{actual:?} != {expected:?}"
    );
}

#[test]
fn a_zero_yaw_with_yaw_shares_on_walk_is_the_plain_pose_within_1e_5() {
    let (_dir, model) = load_aimer();
    let walking = advanced(&model, "walk", 45);
    let held = turning(&walking, spine_chain(&model, 0.0, 1.0 / 3.0), 0.0, 0.0);

    let (held, plain) = (held.pose(&model), walking.pose(&model));

    for (node, (a, b)) in held.nodes().iter().zip(plain.nodes()).enumerate() {
        assert!(a.abs_diff_eq(*b, 1e-5), "node {node}: {a:?} != {b:?}");
    }
}

#[test]
fn a_zero_yaw_with_yaw_shares_on_idle_is_bit_equal_to_the_plain_pose() {
    let (_dir, model) = load_aimer();
    let idling = advanced(&model, "idle", 20);
    let held = turning(&idling, spine_chain(&model, 0.0, 1.0 / 3.0), 0.0, 0.0);

    assert_eq!(bits_of(&held, &model), bits_of(&idling, &model));
}

#[test]
fn the_chest_lands_at_the_aim_yaw_under_a_scaled_ancestor_while_a_step_turns_the_hips() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        extra_spine: 2,
        scaled_pelvis: true,
        ..HumanoidSpec::default()
    });
    let stepping = advanced(&model, "step", 50);
    let chain = spine_chain(&model, 0.0, 1.0 / 3.0);

    let held = turning(&stepping, chain.clone(), 0.0, 0.0).pose(&model);
    let yawed = turning(&stepping, chain, -0.7, 0.0).pose(&model);

    assert!(
        twist_of(&model, &held, "pelvis") < -degrees(10.0),
        "the pelvis is turned by the step"
    );
    let tolerance = 1e-4;
    let at_zero = twist_of(&model, &held, "spine_03");
    assert!(
        at_zero.abs() <= tolerance,
        "chest twist at yaw 0: {at_zero}"
    );
    let at_yaw = twist_of(&model, &yawed, "spine_03");
    assert!(
        (at_yaw + 0.7).abs() <= tolerance,
        "chest twist at yaw -0.7: {at_yaw}"
    );
}

/// One link per `(name, pitch share, yaw share, look share)`.
fn looking_links(model: &Model, shares: &[(&str, f32, f32, f32)]) -> Vec<AimLink> {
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

/// The three spine bones share the aim pitch and `yaw_share` of the yaw each; `neck_01` and `head`
/// share the look pitch.
fn looking_chain(model: &Model, yaw_share: f32) -> Vec<AimLink> {
    let third = 1.0 / 3.0;
    looking_links(
        model,
        &[
            ("spine_01", third, yaw_share, 0.0),
            ("spine_02", third, yaw_share, 0.0),
            ("spine_03", third, yaw_share, 0.0),
            ("neck_01", 0.0, 0.0, 0.5),
            ("head", 0.0, 0.0, 0.5),
        ],
    )
}

/// `animator` with `chain` and the aim and look pitches set.
fn looking(animator: &Animator, chain: Vec<AimLink>, aim: f32, look: f32) -> Animator {
    let mut looking = aiming(animator, chain, aim);
    looking.set_look_pitch(look);
    looking
}

#[test]
fn look_pitch_turns_neck_and_head_and_leaves_the_arms_on_the_aim() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let aim_only = aiming(&walking, looking_chain(&model, 0.0), -degrees(45.0)).pose(&model);

    let looked = looking(
        &walking,
        looking_chain(&model, 0.0),
        -degrees(45.0),
        -degrees(35.0),
    )
    .pose(&model);

    for name in ["hand_r", "ik_hand_gun"] {
        let node = node_named(&model, name);
        assert!(
            looked.nodes()[node].abs_diff_eq(aim_only.nodes()[node], 1e-6),
            "{name}: {:?} != {:?}",
            looked.nodes()[node],
            aim_only.nodes()[node]
        );
    }
    let arms_and_below = below(&model, node_named(&model, "spine_03"))
        .into_iter()
        .filter(|&node| !is_below(&model, node, node_named(&model, "neck_01")))
        .filter(|&node| node != node_named(&model, "neck_01"));
    for node in arms_and_below {
        assert!(
            looked.nodes()[node].abs_diff_eq(aim_only.nodes()[node], 1e-6),
            "node {node}: {:?} != {:?}",
            looked.nodes()[node],
            aim_only.nodes()[node]
        );
    }
    assert_matrix(
        rotation_of(&model, &looked, "head"),
        Quat::from_rotation_x(degrees(80.0)),
        "head turn from rest",
    );
    assert_matrix(
        rotation_of(&model, &looked, "neck_01"),
        Quat::from_rotation_x(degrees(62.5)),
        "neck turn from rest",
    );
}

#[test]
fn zero_look_shares_or_zero_look_pitch_are_bit_equal_to_the_unlooked_pose() {
    let (_dir, model) = load_aimer();
    let walking = advanced(&model, "walk", 50);
    let aim = degrees(25.0);

    for yaw_share in [0.0, 1.0 / 3.0] {
        let yaw = -degrees(30.0);
        let unlooked_chain = looking_links(
            &model,
            &[
                ("spine_01", 1.0 / 3.0, yaw_share, 0.0),
                ("spine_02", 1.0 / 3.0, yaw_share, 0.0),
                ("spine_03", 1.0 / 3.0, yaw_share, 0.0),
                ("neck_01", 0.0, 0.0, 0.0),
                ("head", 0.0, 0.0, 0.0),
            ],
        );
        let mut unlooked = turning(&walking, unlooked_chain.clone(), yaw, aim);
        let baseline = bits_of(&unlooked, &model);
        let shared = looking_chain(&model, yaw_share);

        let mut no_share = turning(&walking, unlooked_chain, yaw, aim);
        no_share.set_look_pitch(-degrees(35.0));
        let mut no_pitch = turning(&walking, shared.clone(), yaw, aim);
        no_pitch.set_look_pitch(0.0);
        let mut both = turning(&walking, shared, yaw, aim);
        both.set_look_pitch(-degrees(35.0));

        assert_eq!(bits_of(&no_share, &model), baseline, "yaw {yaw_share}");
        assert_eq!(bits_of(&no_pitch, &model), baseline, "yaw {yaw_share}");
        assert_ne!(bits_of(&both, &model), baseline, "yaw {yaw_share}");
        unlooked.set_look_pitch(0.0);
        assert_eq!(bits_of(&unlooked, &model), baseline);
    }
}

#[test]
fn look_and_aim_yaw_stack_without_rolling_the_head() {
    let (_dir, model) = load_aimer();
    let walking = advanced(&model, "walk", 10);
    let (yaw, aim, look) = (degrees(30.0), degrees(20.0), degrees(20.0));
    let mut looked = looking(&walking, looking_chain(&model, 1.0 / 3.0), aim, look);
    looked.set_aim_yaw(yaw);

    let pose = looked.pose(&model);

    let head = rotation_of(&model, &pose, "head");
    assert!(head.x_axis.y.abs() <= 1e-5, "side axis rolled: {head:?}");
    assert_matrix(
        head,
        Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-(aim + look)),
        "head turn from rest",
    );
}

#[test]
fn look_pitch_holds_across_advances_until_set_again() {
    let (_dir, model) = load_aimer();
    let chain = looking_chain(&model, 0.0);
    let mut held = looking(&walker(&model), chain.clone(), 0.2, -0.4);
    let mut plain = aiming(&walker(&model), chain.clone(), 0.2);

    for _ in 0..5 {
        held.advance(&model, TICK);
        plain.advance(&model, TICK);
    }

    assert_eq!(held.look_pitch(), -0.4);
    let set_late = looking(&plain, chain, 0.2, -0.4);
    assert_eq!(bits_of(&held, &model), bits_of(&set_late, &model));
    assert_ne!(bits_of(&held, &model), bits_of(&plain, &model));
    held.set_look_pitch(0.0);
    assert_eq!(held.look_pitch(), 0.0);
    assert_eq!(bits_of(&held, &model), bits_of(&plain, &model));
    assert_eq!(walker(&model).look_pitch(), 0.0);
}

#[test]
fn chain_order_does_not_change_a_looked_pose() {
    let (_dir, model) = load_aimer();
    let walking = advanced(&model, "walk", 20);
    let (aim, look) = (-degrees(30.0), -degrees(25.0));

    let parent_first = looking_chain(&model, 0.0);
    let child_first: Vec<AimLink> = parent_first.iter().rev().copied().collect();
    let a = looking(&walking, parent_first, aim, look);
    let b = looking(&walking, child_first, aim, look);

    assert_eq!(bits_of(&a, &model), bits_of(&b, &model));
    assert_ne!(
        bits_of(&a, &model),
        bits_of(&aiming(&walking, looking_chain(&model, 0.0), aim), &model),
        "look turns"
    );
    let mixed = looking_chain(&model, 1.0 / 3.0);
    let mixed_reversed: Vec<AimLink> = mixed.iter().rev().copied().collect();
    let (mut c, mut d) = (
        looking(&walking, mixed, aim, look),
        looking(&walking, mixed_reversed, aim, look),
    );
    c.set_aim_yaw(-degrees(35.0));
    d.set_aim_yaw(-degrees(35.0));
    for (node, (x, y)) in c
        .pose(&model)
        .nodes()
        .iter()
        .zip(d.pose(&model).nodes())
        .enumerate()
    {
        assert!(x.abs_diff_eq(*y, 1e-5), "node {node}: {x:?} != {y:?}");
    }
    let unlooked = aiming(&walking, looking_chain(&model, 1.0 / 3.0), aim);
    assert_ne!(
        bits_of(&c, &model),
        bits_of(
            &turning(
                &unlooked,
                looking_chain(&model, 1.0 / 3.0),
                -degrees(35.0),
                aim
            ),
            &model
        ),
        "look turns under yaw"
    );
}

#[test]
fn duplicate_links_sum_like_one_link_in_a_looked_pose() {
    let (_dir, model) = load_aimer();
    let walking = advanced(&model, "walk", 20);
    let twice = looking_links(
        &model,
        &[("neck_01", 0.0, 0.0, 0.25), ("neck_01", 0.0, 0.0, 0.25)],
    );
    let once = looking_links(&model, &[("neck_01", 0.0, 0.0, 0.5)]);
    let look = -degrees(25.0);

    let doubled = looking(&walking, twice, 0.0, look).pose(&model);
    let single = looking(&walking, once, 0.0, look).pose(&model);

    for (node, (x, y)) in doubled.nodes().iter().zip(single.nodes()).enumerate() {
        assert!(x.abs_diff_eq(*y, 1e-6), "node {node}: {x:?} != {y:?}");
    }
    assert!(
        !doubled.nodes()[node_named(&model, "head")].abs_diff_eq(
            walking.pose(&model).nodes()[node_named(&model, "head")],
            1e-3
        ),
        "the shares turn the head"
    );
}

#[test]
fn look_pitch_under_a_hold_turns_the_head_by_aim_plus_look_without_roll() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let mut animator = looping(&model, "step");
    for _ in 0..30 {
        animator.advance(&model, TICK);
    }
    let mut looked = looking(
        &animator,
        looking_chain(&model, 1.0 / 3.0),
        degrees(20.0),
        degrees(15.0),
    );
    let yaw = -degrees(40.0);
    looked.set_aim_yaw(yaw);

    let pose = looked.pose(&model);

    let pelvis_turn = twist_of(&model, &pose, "pelvis");
    assert!(
        pelvis_turn < -degrees(10.0),
        "the pelvis is mid-turn: {pelvis_turn}"
    );
    let head = rotation_of(&model, &pose, "head");
    assert!(head.x_axis.y.abs() <= 1e-5, "side axis rolled: {head:?}");
    assert_matrix(
        head,
        Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-degrees(35.0)),
        "head turn from rest",
    );
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "finite")]
fn non_finite_look_pitch_trips_the_debug_assert() {
    let (_dir, model) = load_aimer();
    let mut animator = walker(&model);

    animator.set_look_pitch(f32::NAN);
}

#[test]
fn a_negative_pitch_share_with_zero_pitches_keeps_the_unlooked_pose_bit_for_bit() {
    let (_dir, model) = load_with(&HumanoidSpec {
        step: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    });
    let stepping = advanced(&model, "step", 30);
    let link = |look_share: f32, yaw_share: f32| {
        looking_links(
            &model,
            &[
                ("spine_01", -0.5, yaw_share, look_share),
                ("spine_02", -0.5, yaw_share, look_share),
                ("spine_03", -0.5, yaw_share, look_share),
                ("neck_01", -0.5, 0.0, look_share),
                ("head", -0.5, 0.0, look_share),
            ],
        )
    };

    for yaw_share in [0.0, 1.0 / 3.0] {
        for yaw in [0.0, -degrees(40.0)] {
            let unlooked = turning(&stepping, link(0.0, yaw_share), yaw, 0.0);
            let mut looked = turning(&stepping, link(0.5, yaw_share), yaw, 0.0);
            looked.set_look_pitch(0.0);

            assert_eq!(
                bits_of(&looked, &model),
                bits_of(&unlooked, &model),
                "yaw share {yaw_share}, yaw {yaw}"
            );
        }
    }
}

#[test]
fn animators_differing_only_in_look_pitch_are_not_equal_and_a_clone_keeps_it() {
    let (_dir, model) = load_aimer();
    let plain = aiming(&walker(&model), looking_chain(&model, 0.0), 0.2);
    let mut looked = plain.clone();

    looked.set_look_pitch(0.3);

    assert_eq!(plain.look_pitch(), 0.0);
    assert_ne!(plain, looked);
    let copy = looked.clone();
    assert_eq!(copy, looked);
    assert_eq!(copy.look_pitch(), 0.3);
    assert_eq!(looked.look_pitch(), 0.3);
    let mut reset = looked.clone();
    reset.set_look_pitch(0.0);
    assert_eq!(reset, plain);
}
