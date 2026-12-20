//! The enemies' bodies: their clip playback, advanced and posed by the sim.

use std::sync::Arc;

use moho_level::anim::{Animator, ClipPlayer, Playback};
use searchlight_rules::prelude::*;

use super::SearchlightSim;
use super::spawn::target_number;

/// The playback of enemy `number` standing: `rifle_idle` looping, its aim chain on the spine
/// bones `model` has, started `number` times 0.618 of the clip into it so enemies do not breathe
/// in step.
///
/// # Panics
/// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
fn new_enemy_animator(model: &moho_level::Model, number: u16) -> Animator {
    let mut animator = crate::fp_body::idle_animator(model);
    let duration = model.clips()[animator.base().clip()].duration();
    animator.advance(model, f32::from(number) * 0.618 * duration);
    animator
}

/// The playback of an enemy that just died: `death` once, from its start.
///
/// # Panics
/// When `model` lacks `death`; [`crate::body::check`] refuses such a body at launch.
pub(super) fn dying_animator(model: &moho_level::Model) -> Animator {
    let death = crate::fp_body::DEATH_CLIP;
    let base = ClipPlayer::new(model, death, Playback::Once)
        .unwrap_or_else(|error| panic!("the enemy body was checked for {death}: {error}"));
    Animator::new(base)
}

/// The animator of the enemy numbered `number` when the sim draws enemies as `model`, none
/// without a body.
pub(super) fn enemy_animator_for(
    model: Option<&moho_level::Model>,
    number: u16,
) -> Option<Animator> {
    model.map(|model| new_enemy_animator(model, number))
}

impl SearchlightSim {
    /// This sim with every enemy, now and from a spawn or restart on, drawn as `model`, a rigged
    /// humanoid with the clips `rifle_idle`, `rifle_walk` and `death`, whose measured stride speeds
    /// are `gaits` (from [`crate::body::check`]).
    ///
    /// # Panics
    /// When `model` lacks `rifle_idle`; [`crate::body::check`] refuses such a body at launch.
    #[must_use]
    pub fn with_enemy_body(mut self, model: Arc<moho_level::Model>, gaits: Gaits) -> Self {
        self.origin.0.enemy_gaits = Some(gaits);
        self.origin.0.enemy_model = Some(Arc::clone(&model));
        for (index, target) in self.targets.iter_mut().enumerate() {
            if target.enemy.is_some() {
                target.animator = enemy_animator_for(Some(&model), target_number(index));
            }
        }
        self
    }

    /// The playback state of enemy `index` (enemy order); `None` for a sim with no enemy body, a
    /// dead enemy or no such enemy.
    pub fn enemy_animator(&self, index: usize) -> Option<&Animator> {
        self.targets
            .get(self.dummy_count + index)?
            .animator
            .as_ref()
    }

    /// Advances every enemy's and every dead body's clips by `dt`, before the tick's commands
    /// (the [`Animator`] tick order).
    pub(super) fn advance_enemy_bodies(&mut self, dt: f32) {
        let Some(model) = self.origin.0.enemy_model.as_deref() else {
            return;
        };
        for animator in self
            .targets
            .iter_mut()
            .filter_map(|target| target.animator.as_mut())
        {
            animator.advance(model, dt);
        }
        for animator in self
            .bodies
            .values_mut()
            .filter_map(|body| body.animator.as_mut())
        {
            animator.advance(model, dt);
        }
    }

    /// Plays the clip each living enemy's ground speed calls for and pitches its body with its
    /// aim, as the player's body is.
    pub(super) fn pose_enemy_bodies(&mut self) {
        let (Some(model), Some(gaits)) = (
            self.origin.0.enemy_model.as_deref(),
            self.origin.0.enemy_gaits.as_ref(),
        ) else {
            return;
        };
        let tuning = self.held_body_tuning;
        for target in &mut self.targets {
            let (Some(handle), Some(animator)) = (target.handle, target.animator.as_mut()) else {
                continue;
            };
            let state = self
                .world
                .character(handle)
                .expect("a living enemy is in the world");
            crate::fp_body::pose_from_state(model, animator, &state, gaits, &tuning);
        }
    }
}
