//! The magazine check: the player looks the magazine over, and the look reports its level.

use std::num::NonZeroU32;

use searchlight_rules::prelude::*;

use super::weapon::Weapon;
use super::{Feedback, SearchlightSim};

impl SearchlightSim {
    /// What a tick of the check under way did: the look reports the level once, the end hands the
    /// weapon back.
    pub(super) fn after_check_step(&mut self, step: CheckStep) {
        if matches!(step, CheckStep::Look | CheckStep::LookDone) {
            self.report_magazine();
        }
        if matches!(step, CheckStep::Done | CheckStep::LookDone) {
            self.weapon = Weapon::Ready;
        }
    }

    /// Starts a magazine check from a weapon that is ready, not cooling down and not sprinting.
    /// With no magazine in, nothing plays and the reading, none, comes at once.
    pub(super) fn begin_check(&mut self) {
        if !matches!(self.weapon, Weapon::Ready) || self.cooldown > 0 || self.sprinting {
            return;
        }
        if self.loadout.held_weapon().magazine().is_none() {
            self.report_magazine();
            return;
        }
        let handling = self.handling();
        self.weapon = Weapon::Checking(Check::start(handling.check_ticks, handling.check_look_at));
        if let (Some(ticks), Some(body)) =
            (NonZeroU32::new(handling.check_ticks), &mut self.held_body)
        {
            crate::fp_body::play_upper_body_action(
                &body.model,
                &mut body.animator,
                crate::body::CHECK_CLIP,
                ticks,
            );
        }
    }

    /// Cuts the magazine check under way, if any, and drops its clip. A look that already
    /// landed stays reported.
    pub(super) fn cancel_check(&mut self) {
        if !matches!(self.weapon, Weapon::Checking(_)) {
            return;
        }
        if let Weapon::Checking(check) = std::mem::replace(&mut self.weapon, Weapon::Ready) {
            tracing::debug!(looked = check.cancel(), "the magazine check was cut");
        }
        if let Some(body) = &mut self.held_body {
            body.animator.cancel_action();
        }
    }

    /// Cuts what the player's hands are doing with the weapon: a reload or a magazine check.
    pub(super) fn interrupt_action(&mut self) {
        self.interrupt_reload();
        self.cancel_check();
    }

    /// Reports the level of the magazine in hand as it is now.
    fn report_magazine(&mut self) {
        let reading = self.magazine_reading();
        self.outbox.push(Feedback::MagazineCheck(reading));
    }

    /// The magazine check under way as a frame draws it, or `None` when none runs.
    #[must_use]
    pub fn check_view(&self) -> Option<crate::fp_body::CheckView> {
        match &self.weapon {
            Weapon::Checking(check) => Some(crate::fp_body::CheckView {
                elapsed: check.elapsed(),
                ticks: check.ticks(),
            }),
            Weapon::Ready | Weapon::Drawing(_) | Weapon::Reloading { .. } | Weapon::Away => None,
        }
    }
}
