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
        message.contains(SEAT_CLIP) && message.contains("cm"),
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
