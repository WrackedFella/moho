//! The player's movement: speed, stamina and sprint, and where the eye is.

#[cfg(test)]
mod load_tests;

use glam::Vec3;
use moho_physics::CharacterCommand;
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use super::SearchlightSim;

impl SearchlightSim {
    /// Height of the standing eye above the feet, in metres.
    pub fn eye_height(&self) -> f32 {
        self.body.standing.eye_height
    }

    /// Where the player's eye is after the last tick: the upright eye shifted sideways by the
    /// lean.
    pub fn player_eye(&self) -> Vec3 {
        self.leaned_eye(&self.player())
    }

    /// The player's jog speed in m/s, before a lean or load slows it.
    pub fn max_speed(&self) -> f32 {
        self.move_settings.max_speed
    }

    /// Seconds of sprint the player has left.
    pub fn stamina(&self) -> f32 {
        self.stamina.current()
    }

    /// Whether this tick sprints, by the stamina rules over the `sprint` key, the `movement` the
    /// character gets after stance input, whether a lean is held or still blending out, and
    /// whether the player stands and wants to.
    pub(super) fn sprint_permitted(
        &self,
        sprint: bool,
        movement: &CharacterCommand,
        pool: f32,
    ) -> bool {
        let intent = SprintIntent {
            held: sprint,
            forward: movement.forward,
            right: movement.right,
            leaning: self.leaning_held || self.lean.amount() != 0.0,
            standing: self.stance_input.intent.wants() == Posture::Standing && self.is_standing(),
        };
        self.stamina.may_sprint(pool, &intent)
    }
}
