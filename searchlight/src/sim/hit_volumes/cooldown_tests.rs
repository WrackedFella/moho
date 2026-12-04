use moho_physics::HitTag;

use crate::sim::*;
use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_settled, test_config};

fn offset_of(volumes: &[HitVolume; 6], part: BodyPart) -> Vec3 {
    let tag = HitTag::from(SurfaceTag::Part { target: 4, part });
    volumes
        .iter()
        .find(|v| v.tag == tag)
        .expect("every part has a volume")
        .offset
}

#[test]
fn dummy_volumes_put_left_parts_on_plus_x_right_on_minus_x_and_legs_below_the_torso() {
    let volumes = dummy_hit_volumes(4);

    let offsets = [
        BodyPart::Head,
        BodyPart::Torso,
        BodyPart::LeftArm,
        BodyPart::RightArm,
        BodyPart::LeftLeg,
        BodyPart::RightLeg,
    ]
    .map(|part| offset_of(&volumes, part).to_array());

    assert_eq!(
        offsets,
        [
            [0.0, 0.72, 0.0],
            [0.0, 0.25, 0.0],
            [0.3, 0.25, 0.0],
            [-0.3, 0.25, 0.0],
            [0.12, -0.5075, 0.0],
            [-0.12, -0.5075, 0.0],
        ]
    );
}

/// Ticks that fired when the trigger is pulled on each of `ticks` consecutive ticks.
fn fired_ticks(cooldown_ticks: u32, ticks: usize) -> Vec<usize> {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.cooldown_ticks = cooldown_ticks;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
    let pull = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };
    (0..ticks)
        .filter(|_| {
            sim.tick(&pull, DT);
            sim.drain_feedback().contains(&Feedback::Fired)
        })
        .collect()
}

#[test]
fn the_next_pull_is_accepted_exactly_cooldown_ticks_after_a_shot() {
    assert_eq!(fired_ticks(0, 4), [0, 1, 2, 3]);
    assert_eq!(fired_ticks(1, 4), [0, 1, 2, 3]);
    assert_eq!(fired_ticks(2, 6), [0, 2, 4]);
    assert_eq!(fired_ticks(3, 7), [0, 3, 6]);
}

#[test]
fn a_held_trigger_on_a_weapon_the_config_does_not_define_fires_once() {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.cooldown_ticks = 2;
    let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    let fired: Vec<usize> = (0..10)
        .filter(|&tick| {
            let command = SearchlightCommand {
                fire: tick == 0,
                fire_held: true,
                ..SearchlightCommand::default()
            };
            sim.tick(&command, DT);
            sim.drain_feedback().contains(&Feedback::Fired)
        })
        .collect();

    assert_eq!(fired, [0], "5 cooldowns held fire one round");
}

/// Whether a level shot at a dummy `distance` ahead, from `eye_height` and sideways
/// offset `x`, reports a hit.
fn level_shot_hits(eye_height: f32, x: f32, distance: f32) -> bool {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    crate::test_support::muzzle_on_the_eye_axis(&mut config);
    crate::test_support::set_eye_above_centre(&mut config, eye_height);
    let mut sim = SearchlightSim::new(
        flat_floor(),
        Vec3::new(x, 0.0, 0.0),
        &[Vec3::new(0.0, 0.0, distance)],
        config,
    );
    let pull = SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    };

    run_until_settled(&mut sim, &pull)
        .iter()
        .any(|fb| matches!(fb, Feedback::Hit { target: 0, .. }))
}

#[test]
fn a_level_shot_from_the_shipped_eye_height_hits_the_dummy() {
    let hit = level_shot_hits(0.7, 0.0, 4.0);

    assert!(hit);
}

#[test]
fn a_level_shot_hits_at_every_height_between_the_dummys_feet_and_crown() {
    let volumes = dummy_hit_volumes(0);
    let bottom = volumes
        .iter()
        .map(|v| v.offset.y - v.half_extents.y)
        .fold(f32::INFINITY, f32::min);
    let top = volumes
        .iter()
        .map(|v| v.offset.y + v.half_extents.y)
        .fold(f32::NEG_INFINITY, f32::max);
    // Sideways 0.1 is inside the head, torso and both legs, so only vertical gaps can miss.
    let x = 0.1;
    // The exact bottom and top planes are grazing rays, so start and stop one step inside.
    let steps = ((top - bottom) / 0.01).floor() as i32;

    let misses: Vec<f32> = (1..steps)
        .map(|step| bottom + step as f32 * 0.01)
        .filter(|&eye| !level_shot_hits(eye, x, 5.0))
        .collect();

    assert!(
        misses.is_empty(),
        "level shots passed through at {misses:?}"
    );
}

#[test]
fn eye_height_reports_the_configured_height() {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.character_body.standing.eye_height = 1.6;

    let sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);

    assert_eq!(sim.eye_height(), 1.6);
}
