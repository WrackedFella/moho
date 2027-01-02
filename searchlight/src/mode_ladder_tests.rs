//! The use press that lets go of a ladder belongs to the ladder: a control in reach of the
//! climber is left unused by it.

use std::f32::consts::PI;

use glam::Vec3;
use moho_physics::CharacterCommand;

use super::*;
use crate::ladder::Ladder;
use crate::test_support::{
    DT, WaveScore, arena_with_controls, mag, rifle_from, test_config, wave_tuning, with_ladders,
};

fn idle() -> SearchlightCommand {
    SearchlightCommand::default()
}

fn using() -> SearchlightCommand {
    SearchlightCommand {
        use_pressed: true,
        ..SearchlightCommand::default()
    }
}

fn turning_round() -> SearchlightCommand {
    SearchlightCommand {
        movement: CharacterCommand {
            yaw_delta: PI,
            ..CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

/// A level with one far, calm enemy, a tower with a 4 m ladder whose climb line is z = 4.45,
/// and a next-wave post behind the player, who starts at z = 3.9 facing the tower. The wave's
/// one enemy is dead, so a use of the post calls wave 2.
fn mode_with_a_post_behind_the_ladder() -> ArenaMode {
    let tower = (Vec3::new(-2.0, 0.0, 5.0), Vec3::new(2.0, 4.0, 9.0));
    let post = (Vec3::new(-0.3, 0.0, 2.5), Vec3::new(0.3, 2.0, 2.9));
    let ladder = Ladder::new(Vec3::new(0.0, 0.0, 5.0), Vec3::NEG_Z, 4.0).expect("a ladder");
    let arena = arena_with_controls(
        &[tower],
        Vec3::new(0.0, 0.0, 3.9),
        &[Vec3::new(0.0, 0.0, -20.0)],
        &[Vec3::new(0.0, 0.0, -25.0)],
        &[post],
    );
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    let mut mode = ArenaMode::new(with_ladders(arena, &[ladder]), config, wave_tuning(1));
    for _ in 0..30 {
        mode.tick(&idle(), DT);
    }
    mode.sim_mut().kill_enemy(0);
    for _ in 0..2 {
        mode.tick(&idle(), DT);
    }
    mode
}

#[test]
fn the_use_press_that_lets_go_of_a_ladder_leaves_a_control_in_reach_unused() {
    let mut mode = mode_with_a_post_behind_the_ladder();
    mode.tick(&using(), DT);
    assert_eq!(mode.sim().on_ladder(), Some(0), "the first press got on");
    for _ in 0..90 {
        mode.tick(&idle(), DT);
    }
    mode.tick(&turning_round(), DT);
    assert_eq!(
        mode.sim().on_ladder(),
        Some(0),
        "still climbing, facing the post"
    );
    assert_eq!(mode.wave(), 1);

    mode.tick(&using(), DT);

    assert_eq!(mode.sim().on_ladder(), None, "the press let go");
    assert_eq!(
        mode.sim().control_in_reach(),
        Some(0),
        "the post is in reach of the player who let go, so only the ladder's claim on the press \
         keeps it unused"
    );
    assert_eq!(mode.wave(), 1, "the press that let go called the next wave");
}

#[test]
fn the_same_use_press_on_the_floor_uses_the_control() {
    let mut mode = mode_with_a_post_behind_the_ladder();
    mode.tick(&turning_round(), DT);
    assert_eq!(mode.sim().on_ladder(), None);
    assert_eq!(mode.sim().control_in_reach(), Some(0));
    assert_eq!(mode.wave(), 1);

    mode.tick(&using(), DT);

    assert_eq!(mode.wave(), 2, "the press did not call the next wave");
}
