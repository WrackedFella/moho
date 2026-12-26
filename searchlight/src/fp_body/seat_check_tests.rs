use glam::Vec3;
use moho_core::content::ContentRoots;
use moho_level::Model;

use super::test_fixtures::{held_models, held_with_body, model_from};
use super::*;
use crate::assets_root;
use crate::input::SearchlightCommand;
use crate::kit::START_KIT_ID;
use crate::sim::SearchlightSim;
use crate::test_support::{DT, flat_floor, mag, rifle_from, test_config};
use crate::{content_root, tuning};

const SEAT_CLIP: &str = "rifle_mag_in";

/// The placeholder body whose `rifle_mag_in` is one rotation channel of `rifle_walk` turned onto
/// the left upper arm, its keys rewritten to a steady 2.4 rad swing about X: the left hand ends
/// the clip well away from the rifle's magazine slot.
fn body_whose_seat_clip_ends_with_the_hand_away() -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let upper_arm = gltf.node("upperarm_l");
    let animations = gltf.json["animations"].as_array_mut().expect("animations");
    let mut walk = animations
        .iter()
        .find(|candidate| candidate["name"] == "rifle_walk")
        .expect("the body walks with the rifle")
        .clone();
    walk["name"] = serde_json::json!(SEAT_CLIP);
    let channels = walk["channels"].as_array_mut().expect("channels");
    channels.retain(|channel| channel["target"]["path"] == "rotation");
    channels.truncate(1);
    channels[0]["target"]["node"] = serde_json::json!(upper_arm);
    let sampler = channels[0]["sampler"].as_u64().expect("sampler") as usize;
    let output = walk["samplers"][sampler]["output"]
        .as_u64()
        .expect("output") as usize;
    let at = animations
        .iter()
        .position(|candidate| candidate["name"] == SEAT_CLIP)
        .expect("the body has the seat clip");
    animations[at] = walk;
    let accessor = &gltf.json["accessors"][output];
    let count = accessor["count"].as_u64().expect("count") as usize;
    let view = &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    for key in 0..count {
        let half = key as f32 / (count - 1) as f32 * 2.4 / 2.0;
        let quat = [half.sin(), 0.0, 0.0, half.cos()];
        for (part, value) in quat.iter().enumerate() {
            let at = start + (key * 4 + part) * 4;
            gltf.bin[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    model_from(&gltf.pack(), "body.glb")
}

#[test]
fn a_seat_clip_that_ends_with_the_hand_off_the_well_is_refused_naming_it() {
    let held = held_with_body(body_whose_seat_clip_ends_with_the_hand_away());

    let fault = seat_check(&held).expect_err("a seat that ends with the hand away is refused");

    let SeatFault::OffSlot { clip, distance } = fault;
    assert_eq!(clip, SEAT_CLIP);
    assert!(
        distance > SEAT_TOLERANCE,
        "the reported distance {distance} m is over the {SEAT_TOLERANCE} m the check allows"
    );
    let message = SeatFault::OffSlot { clip, distance }.to_string();
    assert!(
        message.contains(SEAT_CLIP) && message.contains(&format!("{:.1}", distance * 100.0)),
        "the message names the clip and the distance: {message}"
    );
}

#[test]
fn the_shipped_placeholder_seats_the_magazine_in_its_slot() {
    let held = held_models();

    let result = seat_check(&held);

    assert_eq!(result, Ok(()));
}

#[test]
fn sprinting_half_a_second_into_the_shipped_rifle_charge_leaves_the_chamber_empty() {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let shipped = tuning::shipped(&roots, START_KIT_ID).expect("the shipped tuning loads");
    let mut config = test_config(rifle_from(mag(30, 0)), vec![mag(30, 30)]);
    config.remove_ticks = shipped.remove_ticks;
    config.seat_ticks = shipped.seat_ticks;
    config.charge_ticks = shipped.charge_ticks;
    let half_a_second = crate::TICK_HZ / 2;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    let sprint = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        sprint: true,
        ..SearchlightCommand::default()
    };
    for _ in 0..5 {
        sim.tick(&SearchlightCommand::default(), DT);
    }

    sim.tick(&reload, DT);
    for _ in 0..shipped.remove_ticks + shipped.seat_ticks + half_a_second {
        sim.tick(&SearchlightCommand::default(), DT);
    }
    let charging = sim.is_reloading();
    let seated = sim.rifle().magazine().cloned();
    sim.tick(&sprint, DT);

    assert!(charging, "the charge is still running half a second in");
    assert_eq!(seated, Some(mag(30, 30)), "the magazine has seated");
    assert!(!sim.is_reloading(), "the sprint cut the reload");
    assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
    assert!(!sim.rifle().is_chambered(), "the charge did not finish");
}

use super::test_fixtures::node;

/// The placeholder body whose seat clip swings the left upper arm steadily to `angle` radians about
/// X, so the hand ends the clip a distance from where it took the magazine that grows with `angle`.
fn body_whose_seat_clip_swings_to(angle: f32) -> Model {
    let bytes = std::fs::read(assets_root().join(PLAYER_BODY)).expect("the placeholder body");
    let mut gltf = crate::test_support::Gltf::parse(&bytes);
    let upper_arm = gltf.node("upperarm_l");
    let seat = gltf.json["animations"]
        .as_array()
        .expect("animations")
        .iter()
        .find(|candidate| candidate["name"] == SEAT_CLIP)
        .expect("the body has the seat clip");
    let channel = seat["channels"]
        .as_array()
        .expect("channels")
        .iter()
        .find(|channel| {
            channel["target"]["node"] == serde_json::json!(upper_arm)
                && channel["target"]["path"] == "rotation"
        })
        .expect("the seat clip keys the left upper arm");
    let sampler = channel["sampler"].as_u64().expect("sampler") as usize;
    let output = seat["samplers"][sampler]["output"]
        .as_u64()
        .expect("output") as usize;
    let accessor = &gltf.json["accessors"][output];
    let count = accessor["count"].as_u64().expect("count") as usize;
    let view = &gltf.json["bufferViews"][accessor["bufferView"].as_u64().expect("view") as usize];
    let start = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + accessor["byteOffset"].as_u64().unwrap_or(0) as usize;
    for key in 0..count {
        let at = start + key * 16;
        let mut keyed = [0.0_f32; 4];
        for (part, value) in keyed.iter_mut().enumerate() {
            let bytes: [u8; 4] = gltf.bin[at + part * 4..at + part * 4 + 4]
                .try_into()
                .expect("four bytes");
            *value = f32::from_le_bytes(bytes);
        }
        let half = key as f32 / (count - 1) as f32 * angle / 2.0;
        let turned = Quat::from_xyzw(keyed[0], keyed[1], keyed[2], keyed[3])
            * Quat::from_xyzw(half.sin(), 0.0, 0.0, half.cos());
        for (part, value) in turned.to_array().iter().enumerate() {
            gltf.bin[at + part * 4..at + part * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    model_from(&gltf.pack(), "body.glb")
}

/// How far, in metres, the magazine the hand took at the remove clip's grab mark ends the seat
/// clip from the rifle's slot, worked out from the clips directly.
fn true_gap(held: &HeldModels) -> f32 {
    let pose_at = |clip: &str, fraction: f32| {
        let index = held.body.clip(clip).expect("the body has the clip");
        let time = held.body.clips()[index].duration() * fraction;
        FramePose::standing(Affine3A::IDENTITY, &held.body.pose(index, time))
    };
    let hand = node(&held.body, "hand_l");
    let well = |pose: &FramePose| {
        let root = rifle_transform(&held.body, pose, &held.rifle).expect("the rifle has grip_r");
        magazine_transform(root, &held.rifle, &held.magazine).expect("both points exist")
    };
    let grabbed = pose_at("rifle_mag_out", 0.30);
    let offset = grabbed.world(hand).inverse() * well(&grabbed);
    let seated = pose_at(SEAT_CLIP, 1.0);
    let in_hand = seated.world(hand) * offset;
    Vec3::from(in_hand.translation).distance(Vec3::from(well(&seated).translation))
}

/// Held models whose seat clip ends `target` metres off the slot, found by scaling the swing
/// until the independently measured gap is within 0.2 mm of it.
fn held_ending_off_the_slot_by(target: f32) -> HeldModels {
    let mut angle = 0.1;
    for _ in 0..4 {
        let gap = true_gap(&held_with_body(body_whose_seat_clip_swings_to(angle)));
        angle *= target / gap;
    }
    let held = held_with_body(body_whose_seat_clip_swings_to(angle));
    let gap = true_gap(&held);
    assert!(
        (gap - target).abs() < 2e-4,
        "the test body ends {gap} m off the slot, wanted {target} m"
    );
    held
}

#[test]
fn a_seat_clip_that_ends_nine_millimetres_off_the_slot_passes() {
    let held = held_ending_off_the_slot_by(0.009);

    let result = seat_check(&held);

    assert_eq!(result, Ok(()));
}

#[test]
fn a_seat_clip_that_ends_eleven_millimetres_off_the_slot_is_refused_with_that_distance() {
    let held = held_ending_off_the_slot_by(0.011);

    let fault = seat_check(&held).expect_err("1.1 cm off the slot is refused");

    let SeatFault::OffSlot { clip, distance } = fault;
    assert_eq!(clip, SEAT_CLIP);
    assert!(
        (distance - true_gap(&held)).abs() < 1e-3,
        "reported {distance} m, the clips are {} m apart",
        true_gap(&held)
    );
}

/// An empty shipped rifle reloading from a spare, the sprint pressed on tick `sprint_at` counted
/// from the reload press at 0: whether it is still reloading, its magazine, and its chamber.
fn sprint_at_tick(sprint_at: u32) -> (bool, Option<Magazine>, bool) {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let shipped = tuning::shipped(&roots, START_KIT_ID).expect("the shipped tuning loads");
    let mut config = test_config(rifle_from(mag(30, 0)), vec![mag(30, 30)]);
    config.remove_ticks = shipped.remove_ticks;
    config.seat_ticks = shipped.seat_ticks;
    config.charge_ticks = shipped.charge_ticks;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let idle = SearchlightCommand::default();
    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    let sprint = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        sprint: true,
        ..SearchlightCommand::default()
    };
    for _ in 0..5 {
        sim.tick(&idle, DT);
    }
    sim.tick(&reload, DT);
    for _ in 1..sprint_at {
        sim.tick(&idle, DT);
    }
    sim.tick(&sprint, DT);
    (
        sim.is_reloading(),
        sim.rifle().magazine().cloned(),
        sim.rifle().is_chambered(),
    )
}

#[test]
fn sprinting_on_the_last_tick_of_the_shipped_charge_cuts_it() {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let shipped = tuning::shipped(&roots, START_KIT_ID).expect("the shipped tuning loads");
    let last_charge_tick = shipped.remove_ticks + shipped.seat_ticks + shipped.charge_ticks;

    let (reloading, magazine, chambered) = sprint_at_tick(last_charge_tick);

    assert!(!reloading, "the sprint stopped the reload");
    assert_eq!(magazine, Some(mag(30, 30)), "the magazine stays in");
    assert!(!chambered, "the chamber stays empty");
}

#[test]
fn sprinting_on_the_tick_after_the_shipped_charge_has_run_its_ticks_finds_the_round_chambered() {
    let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
    let shipped = tuning::shipped(&roots, START_KIT_ID).expect("the shipped tuning loads");
    let completes = shipped.remove_ticks + shipped.seat_ticks + shipped.charge_ticks + 1;

    let (_, magazine, chambered) = sprint_at_tick(completes);

    assert_eq!(
        magazine,
        Some(mag(30, 29)),
        "the magazine stays in, one round lighter"
    );
    assert!(chambered, "the charge finished before the sprint");
}

#[test]
fn only_the_remove_clip_has_a_grab_mark() {
    for clip in [
        "rifle_mag_in",
        "rifle_charge",
        "rifle_check",
        "rifle_idle",
        "",
        "rifle_mag_out_",
    ] {
        assert_eq!(grab_mark(clip), None, "{clip:?}");
    }
    assert!(grab_mark("rifle_mag_out").is_some());
}
