//! The player's held body: its model and clip playback, advanced and posed by the sim.

use std::sync::Arc;

use moho_level::anim::{Animator, Pose};
use moho_physics::CharacterBody;
use searchlight_rules::prelude::*;

use super::SearchlightSim;

/// The body the player holds the rifle with: its model and the clip playback the sim advances.
/// Simulation state (ADR-0039); a frame poses a clone of the animator and never writes back.
#[derive(Clone, Debug)]
pub(super) struct PlayerBody {
    pub(super) model: Arc<moho_level::Model>,
    pub(super) animator: Animator,
    /// The stride speeds of the model's gait clips, measured once.
    gaits: Gaits,
}

impl PlayerBody {
    /// `model` playing `rifle_idle` from its start, looping, its aim chain on the spine bones it
    /// has; `gaits` are the stride speeds measured on it.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    pub(super) fn new(model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        let animator = crate::fp_body::idle_animator(&model);
        Self {
            model,
            animator,
            gaits,
        }
    }
}

/// `body` as a target has it: targets are never asked to lie down, so they have no prone stature.
pub(super) fn standing_or_crouching_only(body: CharacterBody) -> CharacterBody {
    CharacterBody {
        prone: None,
        ..body
    }
}

impl SearchlightSim {
    /// This sim with the player holding the rifle in `model`, a rigged humanoid with the clips
    /// `rifle_idle` and `rifle_walk`, whose measured stride speeds are `gaits` (from
    /// [`crate::body::check`]). Without one the sim has no player pose. A restart keeps it.
    ///
    /// The body starts `rifle_idle` looping, its aim chain on the spine bones it has.
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    #[must_use]
    pub fn with_player_body(mut self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        self.origin.0.player_model = Some(Arc::clone(&model));
        self.origin.0.player_gaits = Some(gaits);
        self.held_body = Some(PlayerBody::new(model, gaits));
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
        crate::fp_body::pose_from_state(
            &body.model,
            &mut body.animator,
            &state,
            &body.gaits,
            &tuning,
        );
    }

    /// When the player's held body walks and how far it pitches with the view.
    pub fn held_body_tuning(&self) -> &HeldBodyTuning {
        &self.held_body_tuning
    }
}
