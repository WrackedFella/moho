//! The shipped paces, lean and stances.

use searchlight_rules::prelude::*;

use crate::ladder::LadderTuning;

/// The player's default pace, a jog, in metres per second, before load and lean slow it.
pub const SHIPPED_JOG_SPEED: f32 = 6.0;

/// The player's sprinting pace, a run, in metres per second, before load and lean slow it.
pub const SHIPPED_SPRINT_SPEED: f32 = 8.0;

/// The player's walking pace, used while any part of the move is backward or Walk is on, in
/// metres per second, before load and lean slow it.
pub const SHIPPED_WALK_SPEED: f32 = 1.9;

/// The player's lean: a full lean shifts the eye 0.35 m and rolls 12 degrees (standing or
/// crouched) or 0.2 m and 6 degrees (prone), blends in over 0.25 s, and halves
/// every gait while held.
pub const SHIPPED_LEAN: LeanTuning = LeanTuning {
    shift: 0.35,
    roll: 12.0_f32.to_radians(),
    prone_shift: 0.2,
    prone_roll: 6.0_f32.to_radians(),
    blend_seconds: 0.25,
    speed_factor: 0.5,
};

/// The player's stances: a stand-or-crouch leg takes 0.3 s, a crouch-or-prone leg 0.7 s, and
/// walking crouched or prone is half and a fifth of walking speed.
pub const SHIPPED_STANCE: StanceTuning = StanceTuning {
    crouch_seconds: 0.3,
    prone_seconds: 0.7,
    crouch_speed_factor: 0.5,
    crawl_speed_factor: 0.2,
    prone_turn_rate: 90.0_f32.to_radians(),
};

/// The player's ladders: a climb at 1.5 m/s on a line 0.55 m out from the rungs, feet 1 m under
/// the platform on the highest rung, a landing 0.5 m past the edge, getting on from 1.2 m away
/// and looking within 60 degrees of the nearest rung.
pub const SHIPPED_LADDER: LadderTuning = LadderTuning {
    climb_speed: 1.5,
    standoff: 0.55,
    landing: 0.5,
    top_rest: 1.0,
    reach: 1.2,
    view_cos: 0.5,
    push_speed: 3.0,
};

/// The ticks a leg of `seconds` takes.
pub(super) fn leg_ticks(seconds: f32) -> u16 {
    (seconds * crate::TICK_HZ as f32).round() as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::SearchlightCommand;
    use crate::sim::SearchlightSim;
    use crate::test_support::{DT, mag, rifle_from, rig_spec};
    use crate::tuning::config::tests::{shipped_config, test_muzzle};
    use crate::tuning::tuning;
    use glam::Vec3;
    use std::collections::BTreeMap;

    #[test]
    fn the_shipped_lean_is_0_35_m_and_12_degrees() {
        let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(1));
        rig.stow(mag(17, 17)).unwrap();
        let kit = Kit {
            weapon: FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("test"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                remove_ticks: 45,
                seat_ticks: 75,
                charge_ticks: 30,
                check_ticks: 54,
                check_look_at: searchlight_rules::CheckLookAt::try_from(0.6).unwrap(),
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: test_muzzle(),
            },
            loadout: Loadout::new(rifle_from(mag(17, 17)), rig),
            rounds: BTreeMap::new(),
        };

        let config = tuning(kit);

        assert_eq!(config.lean.shift, 0.35);
        assert!((config.lean.roll - 12.0_f32.to_radians()).abs() < 1e-6);
        assert_eq!(config.lean.blend_seconds, 0.25);
        assert_eq!(config.lean.speed_factor, 0.5);
    }

    #[test]
    fn the_shipped_crouch_leg_takes_18_ticks() {
        let config = shipped_config();

        assert_eq!(config.move_settings.crouch_ticks, 18);
    }

    #[test]
    fn the_shipped_config_jogs_at_6_and_sprints_at_8() {
        let config = shipped_config();

        assert_eq!(config.move_settings.max_speed, 6.0);
        assert_eq!(config.sprint_speed, 8.0);
    }

    #[test]
    fn the_shipped_config_backs_up_at_1_9_below_the_jog() {
        let config = shipped_config();

        assert_eq!(config.walk_speed, 1.9);
        assert!(config.walk_speed < config.move_settings.max_speed);
    }

    /// Ticks that settle both a lean blend and the climb to a steady speed.
    const SETTLE_TICKS: usize = 120;

    /// The shipped config on a long floor, the player holding `command` until its speed is steady.
    fn steady_sim(command: &SearchlightCommand) -> SearchlightSim {
        let mut sim = SearchlightSim::new(
            crate::test_support::long_floor(),
            Vec3::ZERO,
            &[],
            shipped_config(),
        );
        for _ in 0..SETTLE_TICKS {
            sim.tick(command, DT);
        }
        sim
    }

    fn forward(lean: Option<LeanSide>, sprint: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            lean,
            sprint,
            ..SearchlightCommand::default()
        }
    }

    fn ground_speed(sim: &SearchlightSim) -> f32 {
        let velocity = sim.player().velocity;
        Vec3::new(velocity.x, 0.0, velocity.z).length()
    }

    #[test]
    fn a_shipped_lean_halves_the_jog() {
        let sim = steady_sim(&forward(Some(LeanSide::Left), false));

        let speed = ground_speed(&sim);

        assert!(
            (speed - 6.0 * 0.5).abs() < 0.01,
            "leaning moved at {speed} m/s, not half of 6.0"
        );
    }

    #[test]
    fn spread_at_full_jog_is_the_walk_spread() {
        let sim = steady_sim(&forward(None, false));

        let speed = ground_speed(&sim);
        let spread = sim.player_spread();

        assert!(
            (speed - 6.0).abs() < 0.01,
            "the player jogged at {speed} m/s, not 6.0"
        );
        let walk_spread = shipped_config().accuracy.walk_spread;
        assert!(
            (spread - walk_spread).abs() < walk_spread * 0.01,
            "spread {spread} at full jog, expected {walk_spread}"
        );
    }

    #[test]
    fn shipped_sprint_reads_a_speed_ratio_of_four_thirds() {
        let config = shipped_config();
        let sim = steady_sim(&forward(None, true));

        let speed = ground_speed(&sim);
        let spread = sim.player_spread();

        let ratio = config.sprint_speed / config.move_settings.max_speed;
        assert!(
            (ratio - 4.0 / 3.0).abs() < 1e-4,
            "sprint is {ratio} times the jog, not 4/3"
        );
        assert!(
            (speed - config.sprint_speed).abs() < 0.01,
            "the player sprinted at {speed} m/s, not {}",
            config.sprint_speed
        );
        let scaled = config.accuracy.walk_spread * 4.0 / 3.0;
        assert!(
            (spread - scaled).abs() < scaled * 0.01,
            "sprint spread {spread}, expected {scaled}"
        );
    }

    #[test]
    fn a_shipped_lean_refuses_the_sprint_so_a_held_sprint_moves_at_the_halved_jog() {
        let sim = steady_sim(&forward(Some(LeanSide::Left), true));

        let speed = ground_speed(&sim);

        assert!(
            (speed - 6.0 * 0.5).abs() < 0.01,
            "sprint held while leaning moved at {speed} m/s, not the halved jog 3.0"
        );
    }

    #[test]
    fn the_shipped_sprint_ratio_stays_under_the_accuracy_cap_of_1_5() {
        let config = shipped_config();

        let ratio = config.sprint_speed / config.move_settings.max_speed;

        assert!(
            ratio < 1.5,
            "sprint is {ratio} times the jog, past the accuracy cap of 1.5"
        );
    }
}
