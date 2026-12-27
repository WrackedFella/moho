use std::collections::BTreeMap;

use moho_physics::MoveSettings;
use searchlight_rules::prelude::*;

use super::TEST_BALLISTICS;
use super::arena::enemy_tuning;
use super::gear::{LOAD_TICKS, rig_spec, test_items, test_player};
use crate::sim::{CarryConfig, SimConfig};
use crate::tuning::SHIPPED_BODY;

pub(crate) fn test_move_settings() -> MoveSettings {
    MoveSettings {
        max_speed: 4.0,
        ground_accel: 40.0,
        friction: 4.0,
        stop_speed: 1.0,
        air_accel: 10.0,
        air_speed_cap: 0.8,
        gravity: None,
        jump_speed: 8.0,
        max_velocity: 90.0,
        autohop: false,
        crouch_ticks: 0,
        prone_ticks: 0,
        lean_ticks: 0,
        push: None,
    }
}

/// Ticks a magazine check takes in the test config.
pub(crate) const TEST_CHECK_TICKS: u32 = 6;
/// The tick, counted from the press, a test config's check looks at the magazine on.
pub(crate) const TEST_CHECK_LOOK_TICK: u32 = 3;

/// Where in a check the test config looks: [`TEST_CHECK_LOOK_TICK`] of [`TEST_CHECK_TICKS`].
pub(crate) fn test_look_at() -> CheckLookAt {
    CheckLookAt::try_from(0.5).expect("half is a fraction")
}

pub(crate) fn test_profile() -> BodyProfile {
    BodyProfile {
        max_health: 100,
        head_status: 50,
        arm_status: 60,
        leg_status: 60,
    }
}

/// Tuning with a 3-tick cooldown, 10-tick reload, 30 damage and the given rifle, with
/// `spares` stowed in order on a rig that has one slot per spare.
pub(crate) fn test_config(rifle: Firearm, spares: Vec<Magazine>) -> SimConfig {
    let slots = u32::try_from(spares.len()).expect("a handful of test spares");
    let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(slots));
    for spare in spares {
        rig.stow(spare).expect("the rig has a slot per spare");
    }
    SimConfig {
        move_settings: test_move_settings(),
        sprint_speed: 7.0,
        walk_speed: 2.3,
        gravity: 18.0,
        character_body: SHIPPED_BODY,
        rounds: BTreeMap::from([(
            ItemId::new("test_round"),
            RoundStats {
                ballistics: TEST_BALLISTICS,
                damage: 30,
            },
        )]),
        weapons: BTreeMap::new(),
        cooldown_ticks: 3,
        remove_ticks: 4,
        seat_ticks: 6,
        charge_ticks: 0,
        check_ticks: TEST_CHECK_TICKS,
        check_look_at: test_look_at(),
        muzzle_velocity_factor: VelocityFactor::default(),
        muzzle: MuzzleOffset::new(0.10, 0.29, 0.87)
            .expect("the shipped placeholder offset is in range"),
        convergence: Convergence {
            min: 1.0,
            fallback: 100.0,
        },
        body: test_profile(),
        loadout: Loadout::new(rifle, rig),
        enemy: enemy_tuning(),
        enemy_aim_at: BodyPart::Torso,
        lean: LeanTuning {
            shift: 0.35,
            roll: 12.0_f32.to_radians(),
            prone_shift: 0.2,
            prone_roll: 6.0_f32.to_radians(),
            blend_seconds: 0.25,
            speed_factor: 0.5,
        },
        stance: crate::tuning::SHIPPED_STANCE,
        held_body: crate::tuning::SHIPPED_HELD_BODY,
        accuracy: AccuracyTuning {
            walk_spread: 0.03,
            settle_seconds: 0.35,
            per_shot: 0.015,
            fire_cap: 0.03,
            total_cap: 0.05,
            kick_per_shot: 0.02,
            kick_cap: 0.05,
            standing_cone_scale: 1.0,
            crouched_cone_scale: 0.7,
            prone_cone_scale: 0.5,
        },
        load_ticks: LOAD_TICKS,
        search_ticks: SEARCH_TICKS,
        search_reach: SEARCH_REACH,
        body_radius: BODY_RADIUS,
        enemy_remains: Remains::default(),
        grade_remains: BTreeMap::new(),
        carry: CarryConfig {
            player: test_player(),
            items: test_items(),
            weapon: ItemId::new("test_rifle"),
        },
        rifle_carry: CarryTuning {
            lower_ticks: 0,
            raise_ticks: 0,
        },
    }
}

/// Ticks a search takes in the test config.
pub(crate) const SEARCH_TICKS: u32 = 6;
/// How far from the eye a body can be searched in the test config, in metres: the eye is 1.63 m
/// over the floor, so a body lying 1.5 m away is 2.2 m from it.
pub(crate) const SEARCH_REACH: f32 = 3.0;
/// How close to the use ray a body must lie in the test config, in metres.
pub(crate) const BODY_RADIUS: f32 = 0.8;

/// Puts `config`'s eye `height` m above the capsule centre, the frame hit volumes are posed in.
pub(crate) fn set_eye_above_centre(config: &mut SimConfig, height: f32) {
    let centre_above_feet = config
        .character_body
        .centre_above_feet(moho_physics::Stance::Stand);
    config.character_body.standing.eye_height = height + centre_above_feet;
}

/// Puts `config`'s muzzle on the eye's axis, 0.87 m ahead, for tests of something other than
/// where the gun sits: a level shot stays level and a round's speed and damage do not depend on a
/// climb to the crosshair.
pub(crate) fn muzzle_on_the_eye_axis(config: &mut SimConfig) {
    config.muzzle = MuzzleOffset::new(0.0, 0.0, 0.87).expect("a muzzle on the axis is in range");
}

pub(crate) fn set_round_damage(config: &mut SimConfig, damage: u32) {
    config
        .rounds
        .get_mut(&ItemId::new("test_round"))
        .expect("the test config has the test round")
        .damage = damage;
}
