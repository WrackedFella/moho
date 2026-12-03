//! The body the player holds the rifle with: its clips and pose.

use std::sync::Arc;

use moho_level::anim::{Animator, Pose};
use searchlight_rules::prelude::*;

use super::SearchlightSim;

/// The body the player holds the rifle with: its model and the clip playback the sim advances.
/// Simulation state (ADR-0039); a frame poses a clone of the animator and never writes back.
#[derive(Clone, Debug)]
pub(super) struct PlayerBody {
    model: Arc<moho_level::Model>,
    animator: Animator,
}

impl PlayerBody {
    /// `model` playing `rifle_idle` from its start, looping, its aim chain on the spine bones it
    /// has.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    pub(super) fn new(model: Arc<moho_level::Model>) -> Self {
        let animator = crate::fp_body::idle_animator(&model);
        Self { model, animator }
    }
}

impl SearchlightSim {
    /// This sim with the player holding the rifle in `model`, a rigged humanoid with the clips
    /// `rifle_idle` and `rifle_walk`. Without one the sim has no player pose. A restart keeps it.
    ///
    /// The body starts `rifle_idle` looping, its aim chain on the spine bones it has.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`, or lacks `rifle_walk` on the first tick that walks;
    /// [`crate::body::check`] refuses such a body at launch.
    #[must_use]
    pub fn with_player_body(mut self, model: Arc<moho_level::Model>) -> Self {
        self.origin.0.player_model = Some(Arc::clone(&model));
        self.held_body = Some(PlayerBody::new(model));
        self
    }

    /// The player's body posed as of the last tick; `None` for a sim with no player body.
    pub fn player_pose(&self) -> Option<Pose> {
        self.held_body
            .as_ref()
            .map(|body| body.animator.pose(&body.model))
    }

    /// The player's playback state, which a frame clones to pose the body; `None` for a sim with
    /// no player body.
    pub fn player_animator(&self) -> Option<&Animator> {
        self.held_body.as_ref().map(|body| &body.animator)
    }

    /// Advances the player body's clips by `dt`, before the tick's commands (the [`Animator`]
    /// tick order).
    pub(super) fn advance_player_body(&mut self, dt: f32) {
        if let Some(body) = &mut self.held_body {
            body.animator.advance(&body.model, dt);
        }
    }

    /// Plays the clip the player's ground speed calls for, switching only when it changes, and
    /// pitches the body with the view within its limit.
    pub(super) fn pose_player_body(&mut self) {
        let state = self.player();
        let tuning = self.held_body_tuning;
        let Some(body) = &mut self.held_body else {
            return;
        };
        crate::fp_body::pose_from_state(&body.model, &mut body.animator, &state, &tuning);
    }

    /// When the player's held body walks and how far it pitches with the view.
    pub fn held_body_tuning(&self) -> &HeldBodyTuning {
        &self.held_body_tuning
    }
}

#[cfg(test)]
mod dummy_pose_tests {

    use glam::Vec3;

    use super::*;
    use crate::input::SearchlightCommand;
    use crate::sim::dummy_hit_volumes;
    use crate::tag::SurfaceTag;
    use crate::test_support::{DT, flat_floor, mag, rifle_from, run_until_hit, test_config};

    #[test]
    fn a_dummy_still_takes_hits_where_it_stood_after_many_ticks() {
        let torso = SurfaceTag::Part {
            target: 0,
            part: BodyPart::Torso,
        };
        let volume = dummy_hit_volumes(0)
            .into_iter()
            .find(|v| v.tag == torso.into())
            .expect("a torso volume");
        let mut config = test_config(rifle_from(mag(30, 5)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        crate::test_support::set_eye_above_centre(&mut config, volume.offset.y);
        let mut sim = SearchlightSim::new(
            flat_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 8.0)],
            config,
        );
        for _ in 0..600 {
            sim.tick(&SearchlightCommand::default(), DT);
        }

        run_until_hit(
            &mut sim,
            &SearchlightCommand {
                fire: true,
                ..SearchlightCommand::default()
            },
        );

        assert_eq!(sim.dummy_body(0).expect("dummy 0 exists").health(), 70);
    }
}
