//! The held rifle while sprinting: the sprint pose is where the lowered rifle is drawn across the
//! body, it eases from and to the poses beside it without a jump, and it is shouldered on the
//! tick the carry rule lets it fire again.

use std::sync::Arc;

use glam::Vec3;
use moho_level::Model;
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use crate::body::{PLAYER_BODY, RIFLE};
use crate::fp_body::{frame_pose_held, rifle_transform};
use crate::held_pose::{HeldPose, HeldPoseEase};
use crate::held_pose_tests::{
    SETTLE_TICKS, animator, fields, held, idle, load, on_screen, player_body, press, reload,
    requesting, settled, sprint, view_at, view_in_world,
};
use crate::input::SearchlightCommand;
use crate::sim::{Feedback, SearchlightSim, SimConfig};
use crate::test_support::{DT, long_floor, mag, rifle_from, test_config};
use crate::tuning::{
    SHIPPED_HELD_BODY, SHIPPED_LEAN, SHIPPED_LOW_READY, SHIPPED_SPRINT_POSE, WORK_LOWER_TICKS,
};

/// The drawn rifle's muzzle in the view's frame with the rifle held at `held`.
fn muzzle_in_view(held: &HeldPose) -> Vec3 {
    let body = load(PLAYER_BODY);
    let rifle = load(RIFLE);
    let animator = animator(&body);
    let drawn = view_at(0.0);
    let pose = frame_pose_held(
        &body,
        &animator,
        &drawn,
        (&SHIPPED_HELD_BODY, &SHIPPED_LEAN),
        held,
    );
    let placed = rifle_transform(&body, &pose, &rifle).expect("the rifle has grip_r");
    let muzzle = rifle.node("muzzle").expect("the rifle has a muzzle");
    view_in_world(&drawn)
        .inverse()
        .transform_point3((placed * muzzle.rest).translation.into())
}

#[test]
fn the_shipped_sprint_pose_keeps_the_muzzle_on_screen_left_of_centre() {
    let sprint = muzzle_in_view(&SHIPPED_SPRINT_POSE);
    let low_ready = muzzle_in_view(&SHIPPED_LOW_READY);

    assert!(sprint.z > 0.0, "the muzzle is behind the eye: {sprint:?}");
    let (x, y) = on_screen(sprint);
    let (low_x, _) = on_screen(low_ready);
    assert!(
        (-0.5..=-0.2).contains(&x),
        "the sprinting muzzle is at screen x {x}, not left of centre and on screen"
    );
    assert!(
        (-0.98..=-0.7).contains(&y),
        "the sprinting muzzle is at screen height {y}, not low and on screen"
    );
    assert!(
        x < low_x - 0.1,
        "the sprinting muzzle at x {x} is not clearly left of low-ready's at {low_x}"
    );
}

/// A rifle holding `rounds` and `spares`, a lowering of `lower` ticks and a raise of `raise`.
fn config(lower: u32, raise: u32, rounds: u32, spares: Vec<Magazine>) -> SimConfig {
    let mut config = test_config(rifle_from(mag(30, rounds)), spares);
    config.rifle_carry = CarryTuning {
        lower_ticks: lower,
        raise_ticks: raise,
    };
    config
}

/// A sim lowered to low-ready and settled there.
fn at_low_ready(model: &Arc<Model>, config: SimConfig) -> SearchlightSim {
    let mut sim = settled(model, config);
    for _ in 0..12 {
        let command = if sim.carry_pose() == CarryPose::LowReady {
            idle()
        } else {
            requesting(CarryRequest::Lower)
        };
        sim.tick(&command, DT);
    }
    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    assert_eq!(sim.held_pose(), SHIPPED_LOW_READY);
    sim
}

/// The most each field moves in one tick of a whole ease of `ticks` ticks, either way between
/// the poses `a` and `b`.
fn steepest_fields(a: HeldPose, b: HeldPose, ticks: u32) -> [f32; 6] {
    let mut steepest = [0.0_f32; 6];
    for (from, to) in [(a, b), (b, a)] {
        let mut ease = HeldPoseEase::new(from);
        ease.aim(to, ticks);
        for _ in 0..ticks {
            let before = fields(&ease.pose());
            ease.step();
            for (most, (b, a)) in steepest
                .iter_mut()
                .zip(before.iter().zip(fields(&ease.pose())))
            {
                *most = most.max((a - b).abs());
            }
        }
    }
    steepest
}

#[test]
fn after_a_sprint_the_rifle_is_shouldered_on_the_tick_fire_is_allowed() {
    let model = player_body();
    let mut sim = settled(&model, config(2, 3, 30, vec![]));
    for _ in 0..10 {
        sim.tick(&sprint(), DT);
    }
    assert_eq!(
        sim.held_pose(),
        SHIPPED_SPRINT_POSE,
        "the rifle is not on the sprint pose after a settled sprint"
    );
    sim.drain_feedback();
    let mut script = vec![press()];
    script.extend([held(); 8]);

    let mut fired = None;
    let mut poses = Vec::new();
    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);
        poses.push(sim.held_pose());
        if fired.is_none() && sim.drain_feedback().contains(&Feedback::Fired) {
            fired = Some(index);
        }
    }

    let fired = fired.expect("the rifle fires after the sprint");
    assert!(fired > 0, "the rifle fired at once, with no time to raise");
    assert_eq!(
        poses[fired],
        HeldPose::SHOULDERED,
        "the rifle is at {:?} on the tick the shot leaves",
        poses[fired]
    );
    for (index, pose) in poses.iter().enumerate().take(fired) {
        assert!(
            *pose != HeldPose::SHOULDERED,
            "tick {index}: the rifle is up before the shot"
        );
    }
}

#[test]
fn a_sprint_from_low_ready_eases_there_and_back() {
    const LOWER: u32 = 4;
    const RAISE: u32 = 6;
    const SPRINT_TICKS: usize = 12;
    let model = player_body();
    let mut sim = at_low_ready(&model, config(LOWER, RAISE, 30, vec![]));
    let bound = steepest_fields(SHIPPED_LOW_READY, SHIPPED_SPRINT_POSE, LOWER);
    let mut script = vec![sprint(); SPRINT_TICKS];
    script.extend([idle(); 14]);
    let mut before = sim.held_pose();
    let mut poses = Vec::new();

    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = sim.held_pose();
        for (field, ((b, a), limit)) in fields(&before)
            .iter()
            .zip(fields(&now))
            .zip(bound)
            .enumerate()
        {
            assert!(
                (a - b).abs() <= limit * 1.001 + 1e-6,
                "tick {index}: field {field} moved {} in a tick, a whole ease moves it {limit} at most",
                (a - b).abs()
            );
        }
        assert!(
            now != HeldPose::SHOULDERED,
            "tick {index}: the rifle came up to the shoulder"
        );
        poses.push(now);
        before = now;
    }

    let there = poses
        .iter()
        .position(|pose| *pose == SHIPPED_SPRINT_POSE)
        .expect("the rifle reaches the sprint pose");
    assert!(
        (1..=LOWER as usize + 1).contains(&there),
        "the rifle reaches the sprint pose on tick {there}, not over the lowering's {LOWER} ticks"
    );
    assert!(
        poses[..there]
            .iter()
            .any(|pose| *pose != SHIPPED_LOW_READY && *pose != SHIPPED_SPRINT_POSE),
        "the rifle goes to the sprint pose in a jump"
    );
    assert_eq!(poses[SPRINT_TICKS - 1], SHIPPED_SPRINT_POSE);
    let back = poses[SPRINT_TICKS..]
        .iter()
        .position(|pose| *pose == SHIPPED_LOW_READY)
        .expect("the rifle returns to low-ready");
    assert!(
        (1..=LOWER as usize + 1).contains(&back),
        "the rifle is back at low-ready {back} ticks after the sprint, not over the lowering's {LOWER} ticks"
    );
    assert_eq!(poses.last(), Some(&SHIPPED_LOW_READY));
}

#[test]
fn a_sprint_mid_reload_stops_it_and_lowers_the_rifle() {
    const LOWER: u32 = 4;
    let model = player_body();
    let mut sim = settled(&model, config(LOWER, 3, 5, vec![mag(30, 30)]));
    sim.tick(&reload(), DT);
    assert!(sim.is_reloading(), "the reload did not start");
    sim.drain_feedback();

    sim.tick(&sprint(), DT);

    assert!(!sim.is_reloading(), "the reload runs on through the sprint");
    let mut poses = vec![sim.held_pose()];
    for _ in 0..WORK_LOWER_TICKS + 2 {
        sim.tick(&sprint(), DT);
        poses.push(sim.held_pose());
    }
    let sprint_fields = fields(&SHIPPED_SPRINT_POSE);
    let from_sprint = |pose: &HeldPose| {
        fields(pose)
            .iter()
            .zip(sprint_fields)
            .map(|(field, sprint)| (field - sprint).abs())
            .sum::<f32>()
    };
    for (index, pair) in poses.windows(2).enumerate() {
        assert!(
            from_sprint(&pair[1]) <= from_sprint(&pair[0]) + 1e-6,
            "tick {}: the rifle moved away from the sprint pose, from {:?} to {:?}",
            index + 1,
            pair[0],
            pair[1]
        );
    }
    let lowered_on = poses
        .iter()
        .position(|pose| *pose == SHIPPED_SPRINT_POSE)
        .expect("the rifle reaches the sprint pose");
    assert!(
        lowered_on <= WORK_LOWER_TICKS as usize,
        "the rifle is on the sprint pose {lowered_on} ticks after the cut, not within \
         {WORK_LOWER_TICKS}"
    );
    let feedback = sim.drain_feedback();
    assert!(
        !feedback.contains(&Feedback::ReloadDone),
        "the cancelled reload finished: {feedback:?}"
    );
    assert!(!sim.is_reloading());
    assert_eq!(
        sim.held_pose(),
        SHIPPED_SPRINT_POSE,
        "the rifle is not lowered to the sprint pose"
    );
}

#[test]
fn a_sprint_started_again_part_way_through_the_raise_lowers_the_rifle_without_a_jump() {
    const LOWER: u32 = 4;
    const RAISE: u32 = 6;
    let model = player_body();
    let mut sim = settled(&model, config(LOWER, RAISE, 30, vec![]));
    let lowering = steepest_fields(HeldPose::SHOULDERED, SHIPPED_SPRINT_POSE, LOWER);
    let raising = steepest_fields(HeldPose::SHOULDERED, SHIPPED_SPRINT_POSE, RAISE);
    let bound: [f32; 6] = std::array::from_fn(|i| lowering[i].max(raising[i]));
    let mut script = vec![sprint(); 10];
    script.extend([idle(); 2]);
    let again = script.len();
    script.extend([sprint(); 10]);
    let mut before = sim.held_pose();
    let mut poses = Vec::new();

    for (index, command) in script.iter().enumerate() {
        sim.tick(command, DT);

        let now = sim.held_pose();
        for (field, ((b, a), limit)) in fields(&before)
            .iter()
            .zip(fields(&now))
            .zip(bound)
            .enumerate()
        {
            assert!(
                (a - b).abs() <= limit * 1.001 + 1e-6,
                "tick {index}: field {field} moved {} in a tick, a whole ease moves it {limit} at most",
                (a - b).abs()
            );
        }
        poses.push(now);
        before = now;
    }

    assert_eq!(
        poses[again - 3],
        SHIPPED_SPRINT_POSE,
        "the first sprint settled"
    );
    for (index, pose) in poses.iter().enumerate().skip(again - 2) {
        assert!(
            *pose != HeldPose::SHOULDERED,
            "tick {index}: the rifle came all the way up between the sprints"
        );
    }
    assert!(
        poses[again - 1] != SHIPPED_SPRINT_POSE,
        "the rifle was still on the sprint pose after two idle ticks"
    );
    let settled_on = poses[again..]
        .iter()
        .position(|pose| *pose == SHIPPED_SPRINT_POSE)
        .expect("the rifle returns to the sprint pose");
    assert!(
        settled_on <= LOWER as usize + 1,
        "the rifle took {settled_on} ticks to return to the sprint pose, not the lowering's {LOWER}"
    );
}

#[test]
fn a_prone_player_cannot_sprint_so_the_rifle_keeps_the_prone_low_ready() {
    const LOWER: u32 = 4;
    const PRONE: u16 = 40;
    let mut config = config(LOWER, 3, 30, vec![]);
    config.move_settings.crouch_ticks = 18;
    config.move_settings.prone_ticks = PRONE;
    let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config);
    for _ in 0..SETTLE_TICKS {
        sim.tick(&idle(), DT);
    }
    sim.tick(
        &SearchlightCommand {
            prone: true,
            ..idle()
        },
        DT,
    );
    for _ in 0..(18 + usize::from(PRONE) + SETTLE_TICKS) {
        sim.tick(&idle(), DT);
    }
    sim.tick(&requesting(CarryRequest::Lower), DT);
    for _ in 0..(2 * usize::from(PRONE)) {
        sim.tick(&idle(), DT);
    }
    assert_eq!(sim.drawn_posture(), Posture::Prone);
    assert_eq!(sim.carry_pose(), CarryPose::LowReady);
    let prone_ready = sim.held_pose();
    assert!(
        prone_ready != SHIPPED_LOW_READY && prone_ready != SHIPPED_SPRINT_POSE,
        "the prone low-ready is {prone_ready:?}"
    );

    for index in 0..20 {
        sim.tick(&sprint(), DT);

        assert_eq!(
            sim.held_pose(),
            prone_ready,
            "tick {index}: a prone player's rifle left the prone low-ready"
        );
    }
}
