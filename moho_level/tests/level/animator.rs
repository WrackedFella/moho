//! A sim-timed action clip over locomotion, driven the way a sim ticks: `advance` once per
//! tick before that tick's commands.

use std::num::NonZeroU32;

use glam::Affine3A;
use glam::{Mat3A, Quat, Vec3};
use moho_level::Assembly;
use moho_level::anim::AimLink;
use moho_level::anim::{Animator, ClipError, ClipPlayer, Playback, Pose, Region};
use moho_level::humanoid::{Bone, Humanoid};
use moho_level::{Model, load_model};
use moho_physics::{HitTag, HitVolume};
use tempfile::TempDir;

use crate::support::humanoid::{HumanoidSpec, RELOAD_DURATION, STEP_DURATION, write_humanoid};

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
        })
        .collect()
}

/// Links with `(name, pitch share, yaw share)`.
fn split_links(model: &Model, shares: &[(&str, f32, f32)]) -> Vec<AimLink> {
    shares
        .iter()
        .map(|&(name, pitch_share, yaw_share)| AimLink {
            node: node_named(model, name),
            pitch_share,
            yaw_share,
        })
        .collect()
}

/// `spine_01`, `spine_02` and `spine_03`, each with a third of the pitch and of the yaw.
fn yaw_chain(model: &Model) -> Vec<AimLink> {
    let third = 1.0 / 3.0;
    split_links(
        model,
        &[
            ("spine_01", third, third),
            ("spine_02", third, third),
            ("spine_03", third, third),
        ],
    )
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
    };
    let animator = aiming(&walker(&model), vec![link], 0.5);

    animator.pose(&model);
}

/// The twist about model +Y of `rotation`: twice the angle of its (w, y) part, taken the short
/// way round.
fn twist_about_y(rotation: Quat) -> f32 {
    let (w, y) = if rotation.w < 0.0 {
        (-rotation.w, -rotation.y)
    } else {
        (rotation.w, rotation.y)
    };
    2.0 * y.atan2(w)
}

/// The twist about +Y of `node`'s posed global; every rest rotation of the fixture is the
/// identity, so this is the node's twist from rest.
fn twist_of(pose: &Pose, node: usize) -> f32 {
    twist_about_y(Quat::from_mat3a(&pose.nodes()[node].matrix3))
}

fn assert_twist(pose: &Pose, model: &Model, name: &str, expected: f32, tolerance: f32) {
    let twist = twist_of(pose, node_named(model, name));
    assert!(
        (twist - expected).abs() <= tolerance,
        "{name}: twist {twist} != {expected}"
    );
}

/// `animator` with `chain`, `pitch` and `yaw` set.
fn yawing(animator: &Animator, chain: Vec<AimLink>, pitch: f32, yaw: f32) -> Animator {
    let mut yawing = aiming(animator, chain, pitch);
    yawing.set_aim_yaw(yaw);
    yawing
}

/// The model-space transforms of the rifle's two meshes on `hand_r`.
fn rifle_placements(model: &Model, pose: &Pose) -> Vec<Affine3A> {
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
    let placements = character.posed_placements(&models, Affine3A::IDENTITY, pose);
    assert_eq!(
        placements.len(),
        4,
        "the body's two meshes and the rifle's two"
    );
    placements.iter().skip(2).map(|p| p.2).collect()
}

fn assert_matrix_near(actual: Affine3A, expected: Quat, what: &str) {
    let want = Mat3A::from_quat(expected);
    assert!(
        actual.matrix3.abs_diff_eq(want, 1e-5),
        "{what}: {:?} != {want:?}",
        actual.matrix3
    );
}

#[test]
fn yaw_40_right_turns_everything_above_a_three_bone_chain_and_not_the_legs() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 130).remove(130);
    let held = yawing(&walking, yaw_chain(&model), 0.0, 0.0);
    let turning = yawing(&walking, yaw_chain(&model), 0.0, -degrees(40.0));
    let above = below(&model, node_named(&model, "spine_03"));

    let yawed = turning.pose(&model);
    let straight = held.pose(&model);
    let walk = walking.pose(&model);

    assert_nodes_bit_equal(&yawed, &walk, &lower_body(&model), "legs keep walk");
    assert_eq!(above.len(), 9, "neck, head, both arms and hands, the gun");
    let motion = shared_motion(&yawed, &straight, &above);
    assert_rotation(motion, Quat::from_rotation_y(-degrees(40.0)));
    for (before, after) in rifle_placements(&model, &straight)
        .iter()
        .zip(rifle_placements(&model, &yawed))
    {
        let moved = after * before.inverse();
        assert!(moved.abs_diff_eq(motion, 1e-4), "{moved:?} != {motion:?}");
    }
    assert_twist(&yawed, &model, "spine_03", -degrees(40.0), 1e-5);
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
    assert_eq!(model.clips()[step].duration(), STEP_DURATION);
    let mut stepping =
        Animator::new(ClipPlayer::new(&model, "step", ticks(60)).expect("step exists"));
    let mut last_pelvis_twist = 0.0;

    for tick in 1..=60 {
        stepping.advance(&model, TICK);
        let holding = yawing(&stepping, yaw_chain(&model), 0.0, 0.0);

        let pose = holding.pose(&model);
        let clip = stepping.pose(&model);

        assert_nodes_bit_equal(&pose, &clip, &lower_body(&model), &format!("tick {tick}"));
        assert_twist(&pose, &model, "spine_03", 0.0, 1e-5);
        assert_twist(&pose, &model, "hand_r", 0.0, 1e-5);
        last_pelvis_twist = twist_of(&pose, node_named(&model, "pelvis"));
    }

    assert!(
        (last_pelvis_twist + degrees(30.0)).abs() <= 1e-4,
        "the clip turns the pelvis 30 degrees right: {last_pelvis_twist}"
    );
}

#[test]
fn yaw_and_pitch_turn_the_rifle_without_roll() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 130).remove(130);
    let held = yawing(&walking, yaw_chain(&model), 0.0, 0.0);
    let turning = yawing(&walking, yaw_chain(&model), degrees(20.0), -degrees(40.0));

    let straight = rifle_placements(&model, &held.pose(&model));
    let turned = rifle_placements(&model, &turning.pose(&model));

    let expected = Quat::from_rotation_y(-degrees(40.0)) * Quat::from_rotation_x(-degrees(20.0));
    for (before, after) in straight.iter().zip(turned) {
        let moved = after * before.inverse();
        assert_rotation(moved, expected);
        let side = moved.matrix3 * glam::Vec3A::X;
        assert!(side.y.abs() <= 1e-5, "the side axis rolled: {side:?}");
    }
}

#[test]
fn yaw_30_left_over_reload_on_idle_holds_the_reload_relative_to_the_chest() {
    let (_dir, model) = load_aimer();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));
    let reloading = simulate_over(&model, "idle", reload, START_TICK, None, 130).remove(130);
    let idling = simulate_over(&model, "idle", None, START_TICK, None, 130).remove(130);
    let held = yawing(&reloading, yaw_chain(&model), 0.0, 0.0);
    let turning = yawing(&reloading, yaw_chain(&model), 0.0, degrees(30.0));
    let spine_03 = node_named(&model, "spine_03");

    let yawed = turning.pose(&model);
    let straight = held.pose(&model);
    let idle = idling.pose(&model);

    assert_ne!(
        straight.nodes()[SPINE_01],
        idle.nodes()[SPINE_01],
        "the reload layer is playing"
    );
    assert_nodes_bit_equal(&yawed, &idle, &lower_body(&model), "legs follow idle");
    assert_twist(&yawed, &model, "spine_03", degrees(30.0), 1e-5);
    let arms = below(&model, spine_03);
    assert_eq!(arms.len(), 9);
    for node in arms {
        let turned = yawed.nodes()[spine_03].inverse() * yawed.nodes()[node];
        let held = straight.nodes()[spine_03].inverse() * straight.nodes()[node];
        assert!(
            turned.abs_diff_eq(held, 1e-5),
            "node {node}: {turned:?} != {held:?}"
        );
    }
}

/// A volume 0.1 m in front of the head bone, off the twist axis so a yaw moves it.
fn forward_head_volume(head: Affine3A) -> HitVolume {
    HitVolume {
        offset: head.transform_point3(Vec3::new(0.0, 0.0, 0.1)),
        ..head_volume(head)
    }
}

#[test]
fn head_hit_volume_follows_the_twisted_head() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let turning = yawing(&walking, yaw_chain(&model), 0.0, -degrees(40.0));

    let flat = forward_head_volume(humanoid.bone(&walking.pose(&model), Bone::Head));
    let turned = forward_head_volume(humanoid.bone(&turning.pose(&model), Bone::Head));

    assert!(
        flat.offset.abs_diff_eq(Vec3::new(0.0, 1.95, 0.1), 1e-4),
        "{:?}",
        flat.offset
    );
    let expected = Vec3::new(
        (-degrees(40.0)).sin() * 0.1,
        1.95,
        (-degrees(40.0)).cos() * 0.1,
    );
    assert!(
        turned.offset.abs_diff_eq(expected, 1e-4),
        "{:?} != {expected:?}",
        turned.offset
    );
    assert_ne!(turned.offset, flat.offset);
    let facing = Quat::from_rotation_y(-degrees(40.0));
    assert!(
        turned.rotation.dot(facing).abs() > 1.0 - 1e-5,
        "{:?} is not a 40 degree right turn",
        turned.rotation
    );
}

/// Yaws the sim sets, by tick.
const YAWS: [(usize, f32); 4] = [(20, 0.6), (70, -0.4), (100, 0.9), (128, -0.2)];

fn twisted_run(model: &Model, twisting: bool) -> Animator {
    let mut animator = walker(model);
    if twisting {
        animator.set_aim_chain(yaw_chain(model));
    }
    for tick in 0..=130 {
        animator.advance(model, TICK);
        if tick == START_TICK {
            animator
                .play_action(model, "reload", ticks(RELOAD_TICKS), upper_body())
                .expect("reload exists");
        }
        if twisting && let Some(&(_, radians)) = PITCHES.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_pitch(radians);
        }
        if twisting && let Some(&(_, radians)) = YAWS.iter().find(|(at, _)| *at == tick) {
            animator.set_aim_yaw(radians);
        }
    }
    animator
}

#[test]
fn two_runs_with_the_same_yaws_and_pitches_are_bit_equal_at_tick_130() {
    let (_first_dir, first) = load_aimer();
    let (_second_dir, second) = load_aimer();

    let a = twisted_run(&first, true).pose(&first);
    let b = twisted_run(&second, true).pose(&second);

    assert_eq!(pose_bits(&a), pose_bits(&b));
    let flat = twisted_run(&first, false).pose(&first);
    assert_ne!(pose_bits(&a), pose_bits(&flat));
    let pitch_only = pitched_run(&first, true).pose(&first);
    assert_ne!(pose_bits(&a), pose_bits(&pitch_only), "the yaw turns too");
}

#[test]
fn a_three_bone_chain_turns_spine_02_by_a_third_of_each_angle() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let (yaw, pitch) = (-degrees(30.0), degrees(30.0));
    let turning = yawing(&walking, yaw_chain(&model), pitch, yaw);

    let pose = turning.pose(&model);

    let cumulative =
        |share: f32| Quat::from_rotation_y(yaw * share) * Quat::from_rotation_x(-pitch * share);
    for (name, share) in [
        ("spine_01", 1.0 / 3.0),
        ("spine_02", 2.0 / 3.0),
        ("spine_03", 1.0),
    ] {
        let node = node_named(&model, name);
        assert_matrix_near(pose.nodes()[node], cumulative(share), name);
    }
    let link = pose.nodes()[node_named(&model, "spine_02")]
        * pose.nodes()[node_named(&model, "spine_01")].inverse();
    assert_matrix_near(
        link,
        cumulative(2.0 / 3.0) * cumulative(1.0 / 3.0).inverse(),
        "spine_02's own turn",
    );
    assert_nodes_bit_equal(
        &pose,
        &walking.pose(&model),
        &lower_body(&model),
        "legs keep walk",
    );
}

#[test]
fn pitch_on_spine_01_and_yaw_on_spine_03_turn_only_their_own_links() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let (yaw, pitch) = (-degrees(30.0), degrees(30.0));
    let chain = split_links(&model, &[("spine_01", 1.0, 0.0), ("spine_03", 0.0, 1.0)]);
    let turning = yawing(&walking, chain, pitch, yaw);
    let [spine_01, spine_02, spine_03] =
        ["spine_01", "spine_02", "spine_03"].map(|name| node_named(&model, name));

    let pose = turning.pose(&model);

    let pitched = Quat::from_rotation_x(-pitch);
    assert_matrix_near(pose.nodes()[spine_01], pitched, "spine_01 takes the pitch");
    assert_matrix_near(pose.nodes()[spine_02], pitched, "spine_02 inherits it");
    let spine_03_turn = pose.nodes()[spine_03] * pose.nodes()[spine_02].inverse();
    assert_matrix_near(
        spine_03_turn,
        Quat::from_rotation_y(yaw),
        "spine_03's own turn is all yaw and no pitch",
    );
}

#[test]
fn zero_yaw_shares_or_an_empty_chain_are_bit_equal_to_the_unyawed_pose() {
    let (_dir, model) = load_aimer();
    let reload = Some((ticks(RELOAD_TICKS), upper_body()));
    let state = simulate_over(&model, "idle", reload, START_TICK, None, 130).remove(130);
    let plain = bits_of(&state, &model);
    let pitched = bits_of(
        &aiming(&state, three_bone_chain(&model), degrees(30.0)),
        &model,
    );
    let yaw = -degrees(40.0);
    let no_yaw_shares = yawing(&state, three_bone_chain(&model), degrees(30.0), yaw);
    let empty = yawing(&state, Vec::new(), 0.0, yaw);
    let zero_shares = yawing(
        &state,
        split_links(&model, &[("spine_01", 0.0, 0.0), ("spine_03", 0.0, 0.0)]),
        degrees(30.0),
        yaw,
    );
    let turned = yawing(&state, yaw_chain(&model), 0.0, yaw);

    assert_eq!(bits_of(&no_yaw_shares, &model), pitched, "pitch-only chain");
    assert_eq!(bits_of(&empty, &model), plain, "no chain");
    assert_eq!(bits_of(&zero_shares, &model), plain, "links with no share");
    assert_ne!(bits_of(&turned, &model), plain, "the control turns");
}

#[test]
fn positive_yaw_turns_the_front_toward_plus_x() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let turning = yawing(&walking, yaw_chain(&model), 0.0, degrees(30.0));

    let ahead = |animator: &Animator| {
        humanoid
            .bone(&animator.pose(&model), Bone::Head)
            .transform_vector3(Vec3::Z)
    };

    let (level, turned) = (ahead(&walking), ahead(&turning));

    assert!(level.x.abs() < 1e-5, "{level:?}");
    assert!((turned.x - degrees(30.0).sin()).abs() < 1e-4, "{turned:?}");
    assert!((turned.z - degrees(30.0).cos()).abs() < 1e-4, "{turned:?}");
    assert!(turned.y.abs() < 1e-5, "{turned:?}");
}

#[test]
fn yaw_holds_across_advances_until_set_again() {
    let (_dir, model) = load_aimer();
    let chain = yaw_chain(&model);
    let mut held = yawing(&walker(&model), chain.clone(), 0.0, 0.4);
    let mut plain = walker(&model);

    for _ in 0..5 {
        held.advance(&model, TICK);
        plain.advance(&model, TICK);
    }

    assert_eq!(held.aim_yaw(), 0.4);
    assert_eq!(walker(&model).aim_yaw(), 0.0);
    let set_late = yawing(&plain, chain, 0.0, 0.4);
    assert_eq!(bits_of(&held, &model), bits_of(&set_late, &model));
    assert_ne!(bits_of(&held, &model), bits_of(&plain, &model));
    held.set_aim_yaw(0.0);
    assert_eq!(held.aim_yaw(), 0.0);
    for (node, (a, b)) in held
        .pose(&model)
        .nodes()
        .iter()
        .zip(plain.pose(&model).nodes())
        .enumerate()
    {
        assert!(a.abs_diff_eq(*b, 1e-6), "node {node}: {a:?} != {b:?}");
    }
}

#[test]
fn chain_order_and_duplicate_links_do_not_change_a_yawed_pose() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let yaw = -degrees(40.0);
    let parent_first = yaw_chain(&model);
    let child_first: Vec<AimLink> = parent_first.iter().rev().copied().collect();
    let split = split_links(
        &model,
        &[
            ("spine_03", 0.25, 0.25),
            ("spine_01", 0.5, 0.5),
            ("spine_03", 0.25, 0.25),
            ("spine_01", 0.5, 0.5),
            ("spine_02", 1.0, 1.0),
        ],
    );
    let whole = split_links(
        &model,
        &[
            ("spine_01", 1.0, 1.0),
            ("spine_02", 1.0, 1.0),
            ("spine_03", 0.5, 0.5),
        ],
    );

    let a = yawing(&walking, parent_first, degrees(30.0), yaw);
    let b = yawing(&walking, child_first, degrees(30.0), yaw);
    let doubled = yawing(&walking, split, degrees(30.0), yaw).pose(&model);
    let single = yawing(&walking, whole, degrees(30.0), yaw).pose(&model);

    assert_eq!(bits_of(&a, &model), bits_of(&b, &model));
    let unyawed = yawing(&walking, yaw_chain(&model), degrees(30.0), 0.0);
    assert_ne!(
        bits_of(&a, &model),
        bits_of(&unyawed, &model),
        "the yaw turns"
    );
    for (node, (x, y)) in doubled.nodes().iter().zip(single.nodes()).enumerate() {
        assert!(x.abs_diff_eq(*y, 1e-5), "node {node}: {x:?} != {y:?}");
    }
    assert_ne!(pose_bits(&single), bits_of(&walking, &model));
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
    let yaw = -degrees(40.0);
    let chain = split_links(&model, &[("spine_01", 0.0, 0.25), ("spine_03", 0.0, 0.25)]);
    let turning = yawing(&leaning, chain, 0.0, yaw);

    let clip_twist = twist_of(&leaning.pose(&model), node_named(&model, "spine_03"));
    let pose = turning.pose(&model);

    assert!(
        clip_twist.abs() > 0.1 && (clip_twist - yaw).abs() > 0.1,
        "the clip's twist {clip_twist} is told apart from the yaw {yaw}"
    );
    let expected = clip_twist + 0.5 * (yaw - clip_twist);
    assert_twist(&pose, &model, "spine_03", expected, 1e-4);
}

#[test]
fn extreme_yaws_stay_finite() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let pi = std::f32::consts::PI;

    for yaw in [pi, -pi, 6.0 * pi] {
        let turning = yawing(&walking, yaw_chain(&model), degrees(30.0), yaw);

        let pose = turning.pose(&model);

        for m in pose.nodes() {
            assert!(
                m.to_cols_array().iter().all(|v| v.is_finite()),
                "{yaw}: {m:?}"
            );
        }
    }
}

#[test]
fn a_yaw_of_plus_or_minus_pi_faces_the_head_backwards() {
    let (_dir, model) = load_aimer();
    let humanoid = Humanoid::of(&model).expect("the fixture has every bone");
    let walking = walker(&model);
    let pi = std::f32::consts::PI;

    for yaw in [pi, -pi] {
        let turning = yawing(&walking, yaw_chain(&model), degrees(30.0), yaw);

        let faced = humanoid
            .bone(&turning.pose(&model), Bone::Head)
            .transform_vector3(Vec3::Z);

        let expected = Vec3::new(0.0, 0.5, -0.866_025_4);
        assert!(faced.abs_diff_eq(expected, 1e-3), "{yaw}: {faced:?}");
    }
}

#[test]
fn six_pi_of_yaw_poses_as_no_yaw() {
    let (_dir, model) = load_aimer();
    let walking = walker(&model);
    let plain = yawing(&walking, yaw_chain(&model), 0.0, 0.0).pose(&model);
    let turning = yawing(&walking, yaw_chain(&model), 0.0, 6.0 * std::f32::consts::PI);

    let whole_turns = turning.pose(&model);

    for (node, (a, b)) in whole_turns.nodes().iter().zip(plain.nodes()).enumerate() {
        assert!(a.abs_diff_eq(*b, 1e-4), "node {node}: {a:?} != {b:?}");
    }
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "finite")]
fn setting_a_non_finite_yaw_panics_in_debug_builds() {
    let (_dir, model) = load_aimer();
    let mut animator = walker(&model);

    animator.set_aim_yaw(f32::NAN);
}

#[test]
fn the_hold_ignores_a_uniform_scale_above_the_chain() {
    let unscaled = HumanoidSpec {
        step: true,
        extra_spine: 2,
        ..HumanoidSpec::default()
    };
    let specs = [
        unscaled.clone(),
        HumanoidSpec {
            root_scale: Some(0.01),
            ..unscaled.clone()
        },
        HumanoidSpec {
            spine_scale: Some(0.01),
            ..unscaled
        },
    ];

    for (which, spec) in specs.iter().enumerate() {
        let (_dir, path) = write_humanoid(spec);
        let model = load_model(&path).expect("humanoid loads");
        let mut stepping =
            Animator::new(ClipPlayer::new(&model, "step", ticks(60)).expect("step exists"));
        let spine_03 = node_named(&model, "spine_03");
        for tick in 1..=60 {
            stepping.advance(&model, TICK);
            for yaw in [0.0, -degrees(40.0)] {
                let holding = yawing(&stepping, yaw_chain(&model), 0.0, yaw);

                let pose = holding.pose(&model);

                let (_, rotation, _) = pose.nodes()[spine_03].to_scale_rotation_translation();
                let twist = twist_about_y(rotation.normalize());
                assert!(
                    (twist - yaw).abs() <= 1e-5,
                    "spec {which}, tick {tick}: twist {twist} != {yaw}"
                );
            }
        }
    }
}

#[test]
fn zero_yaw_with_yaw_shares_matches_the_pitch_only_pose_over_walk() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 130).remove(130);
    let pitch = degrees(25.0);
    let pitch_only = aiming(&walking, three_bone_chain(&model), pitch).pose(&model);

    let with_shares = yawing(&walking, yaw_chain(&model), pitch, 0.0).pose(&model);

    for (node, (a, b)) in with_shares
        .nodes()
        .iter()
        .zip(pitch_only.nodes())
        .enumerate()
    {
        assert!(a.abs_diff_eq(*b, 1e-5), "node {node}: {a:?} != {b:?}");
    }
    assert_ne!(
        pose_bits(&with_shares),
        bits_of(&walking, &model),
        "the pitch turns"
    );
}

#[test]
fn a_yaw_link_on_a_root_node_turns_every_node_below_it_and_stays_finite() {
    let (_dir, model) = load_aimer();
    let walking = simulate_over(&model, "walk", None, START_TICK, None, 30).remove(30);
    let pelvis = node_named(&model, "pelvis");
    assert_eq!(model.nodes()[pelvis].parent, None);
    let chain = split_links(&model, &[("pelvis", 1.0, 1.0)]);
    let held = yawing(&walking, chain.clone(), 0.0, 0.0);
    let turning = yawing(&walking, chain, degrees(20.0), -degrees(40.0));
    let mut nodes = below(&model, pelvis);
    nodes.push(pelvis);

    let turned = turning.pose(&model);
    let straight = held.pose(&model);

    for m in turned.nodes() {
        assert!(m.to_cols_array().iter().all(|v| v.is_finite()), "{m:?}");
    }
    let motion = shared_motion(&turned, &straight, &nodes);
    assert_rotation(
        motion,
        Quat::from_rotation_y(-degrees(40.0)) * Quat::from_rotation_x(-degrees(20.0)),
    );
}
