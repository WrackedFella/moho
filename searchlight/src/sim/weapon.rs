//! The weapon in the player's hands: the trigger, reloads, switching, the muzzle and the spread
//! a shot leaves in.

#[cfg(test)]
mod armed_tests;
#[cfg(test)]
mod kick_tests;
#[cfg(test)]
mod muzzle_tests;
#[cfg(test)]
mod player_spread_tests;
#[cfg(test)]
mod rapid_fire_tests;
#[cfg(test)]
mod stance_spread_tests;
#[cfg(test)]
mod trigger_tests;

use glam::Vec3;
use moho_core::sim_math::sin_cos;
use moho_physics::first_person_view;
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use super::rounds::{aim_basis, heard_shot};
use super::stance::posture;
use super::{Feedback, SearchlightSim};
use crate::shot::{ShotRay, Strike, resolve_shot};

/// What the weapon in hand is doing; one thing at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Weapon {
    Ready,
    /// A shot was just fired; ready again when the count of ticks left runs out.
    Cooling(u32),
    /// A reload is under way; done when the count of ticks left runs out.
    Reloading(u32, ReloadKind),
    /// The weapon just taken in hand is being drawn; ready when the count of ticks left runs
    /// out. Nothing fires or reloads meanwhile.
    Drawing(u32),
}

/// The numbers of the weapon in hand.
#[derive(Clone, Copy, Debug)]
pub(super) struct Handling {
    cooldown: u32,
    reload: u32,
    charge: u32,
    pub(super) factor: VelocityFactor,
    muzzle: MuzzleOffset,
    draw: u32,
    pub(super) fire: FireBehaviour,
}

/// Which reload is running.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ReloadKind {
    /// The reload key: takes the next magazine from the rig when it finishes.
    Key,
    /// A magazine moved onto the weapon: already in hand.
    Hand,
}

impl SearchlightSim {
    /// Moves the player's spread by how fast they ran this tick, against the unleaned walking
    /// speed, and remembers the stance the body last came to rest in (a reversed leg leaves the
    /// engine's `from` at the in-between stance, so the cone reads this instead).
    pub(super) fn step_accuracy(&mut self, dt: f32) {
        let state = self.player();
        let ground_speed = Vec3::new(state.velocity.x, 0.0, state.velocity.z).length();
        // A sim that cannot walk reads any drift as standing still rather than dividing by zero.
        let ratio = if self.max_speed() > 0.0 {
            ground_speed / self.max_speed()
        } else {
            0.0
        };
        if state.from == state.stance {
            self.settled_stance = posture(state.stance);
        }
        self.landed |= state.grounded;
        let grounded = state.grounded || !self.landed;
        self.accuracy = self
            .accuracy
            .step(ratio, grounded, dt, &self.accuracy_tuning);
        self.kick = self.kick.step(dt, &self.accuracy_tuning);
    }

    /// Where the enemies aim: the chosen part of the player's body as it stands now.
    pub(super) fn player_aim_point(&self) -> Vec3 {
        self.leaned_centre(self.aim_part)
    }

    pub(super) fn advance_weapon(&mut self) {
        self.weapon = match self.weapon {
            Weapon::Ready => Weapon::Ready,
            Weapon::Cooling(left) if left > 1 => Weapon::Cooling(left - 1),
            Weapon::Cooling(_) => Weapon::Ready,
            Weapon::Reloading(left, kind) if left > 1 => Weapon::Reloading(left - 1, kind),
            Weapon::Reloading(_, kind) => {
                self.finish_reload(kind);
                Weapon::Ready
            }
            Weapon::Drawing(left) if left > 1 => Weapon::Drawing(left - 1),
            Weapon::Drawing(_) => {
                self.outbox.push(Feedback::Drawn);
                Weapon::Ready
            }
        };
    }

    pub(super) fn pull_trigger(&mut self, simple: bool) {
        if self.weapon != Weapon::Ready {
            return;
        }
        let (from, to, fraction) = self.stance_leg();
        // Between the two legs of standing <-> prone the body is settled crouched for a tick, but
        // the next leg is already wanted and starts on the next tick.
        let intent = self.stance_input.intent;
        let between_legs = from == Posture::Crouched
            && to == Posture::Crouched
            && intent.wants() != Posture::Crouched
            && !intent.awaits_ground(to, self.player().grounded);
        if hands_busy(from, to, fraction >= 1.0) || between_legs {
            return;
        }
        match self.loadout.fire() {
            Shot::Dry => {
                if !self.dry_clicked {
                    self.dry_clicked = true;
                    self.outbox.push(Feedback::Dry);
                }
            }
            Shot::Fired(round) => {
                self.outbox.push(Feedback::Fired);
                let handling = self.handling();
                if handling.cooldown > 0 {
                    self.weapon = Weapon::Cooling(handling.cooldown);
                }
                self.release_round(&round, simple, handling);
            }
        }
    }

    /// Sends the player's `round` on its way: a hitscan ray under Simple, else a round in flight.
    fn release_round(&mut self, round: &ItemId, simple: bool, handling: Handling) {
        let state = self.player();
        // The kick turns the view up, within the pitch limit, so the muzzle, the aim ray and the
        // spread cone all follow it; the player's own pitch is left as it is.
        let view = first_person_view(&state, &state, 1.0, (0.0, self.kick.radians()));
        let eye = self.leaned_eye(&state);
        let Some(&stats) = self.round_stats.get(round) else {
            tracing::warn!(%round, "the round has no stats, nothing is fired");
            return;
        };

        let muzzle = self.muzzle_position(eye, view.forward);
        let to_muzzle = muzzle - eye;
        // A wall between the eye and the muzzle takes the round: the gun is in it or past it. The
        // round then leaves the eye for the muzzle and meets the wall first, with no spread.
        let (origin, direction) = if self
            .shot_along(eye, to_muzzle, to_muzzle.length())
            .is_some()
        {
            (eye, to_muzzle.normalize_or(view.forward))
        } else {
            let aim_hit = self.shot_along(eye, view.forward, self.bounds.reach());
            let aim = aim_point(
                eye,
                view.forward,
                aim_hit.map(|strike| strike.distance),
                self.config().convergence,
            );
            let toward_aim = (aim - muzzle).normalize_or(view.forward);
            (muzzle, self.scattered(toward_aim))
        };
        self.group_events.push(heard_shot(origin));
        self.accuracy = self.accuracy.fired(&self.accuracy_tuning);
        self.kick = self.kick.fired(&self.accuracy_tuning);
        if simple {
            let launch = stats.ballistics.through_barrel(handling.factor);
            let dealt = arrival_damage(
                stats.damage,
                stats.ballistics.muzzle_velocity,
                launch.muzzle_velocity,
            );
            self.hitscan(origin, direction, state.position, dealt);
        } else {
            self.fly_round(origin, direction, stats, state.position, handling);
        }
    }

    /// Where the player's muzzle is: the configured offset from `eye` in the view looking along
    /// `forward`, rolled with the lean.
    pub(super) fn muzzle_position(&self, eye: Vec3, forward: Vec3) -> Vec3 {
        let (right, up) = aim_basis(forward);
        let (sin, cos) = sin_cos(self.lean.roll(&self.lean_view_tuning()));
        self.handling()
            .muzzle
            .place(eye, right * cos - up * sin, up * cos + right * sin, forward)
    }

    /// What the world strikes within `range` of `origin` along `direction`, ignoring the player.
    pub(super) fn shot_along(&self, origin: Vec3, direction: Vec3, range: f32) -> Option<Strike> {
        resolve_shot(
            &self.world,
            ShotRay {
                origin,
                direction,
                range,
                ignore: Some(self.player),
            },
        )
    }

    pub(super) fn begin_reload(&mut self) {
        if self.is_reloading() || self.is_drawing() || !self.loadout.can_reload() {
            return;
        }
        self.start_reload(ReloadKind::Key);
    }

    /// Starts a reload of `kind` for the normal time, plus the charge on an empty chamber.
    pub(super) fn start_reload(&mut self, kind: ReloadKind) {
        let handling = self.handling();
        let total = if self.loadout.held_weapon().is_chambered() {
            handling.reload
        } else {
            handling.reload.saturating_add(handling.charge)
        };
        if total == 0 {
            self.finish_reload(kind);
        } else {
            self.weapon = Weapon::Reloading(total, kind);
        }
    }

    /// Swaps in the next magazine from the rig, or the one in hand; the ejected one goes to the
    /// end of the inventory.
    fn finish_reload(&mut self, kind: ReloadKind) {
        match kind {
            ReloadKind::Key => {
                if let Some(slot) = self.loadout.reload_into_slot() {
                    self.outbox.push(Feedback::ReloadDone);
                    if self.loading() == Some(Source::MagazineSlot(slot)) {
                        self.loading = None;
                    }
                }
            }
            ReloadKind::Hand => {
                if self.loadout.finish_hand_reload() {
                    self.outbox.push(Feedback::ReloadDone);
                }
            }
        }
    }

    /// Stops the reload under way: the weapon in hand keeps its magazine and a magazine in hand goes back
    /// to the inventory.
    pub(super) fn abort_reload(&mut self) {
        self.weapon = Weapon::Ready;
        self.loadout.cancel_hand_reload();
    }

    /// Whether a reload of either kind is running.
    pub fn is_reloading(&self) -> bool {
        matches!(self.weapon, Weapon::Reloading(..))
    }

    /// Whether the weapon just taken in hand is still being drawn.
    pub(super) fn is_drawing(&self) -> bool {
        matches!(self.weapon, Weapon::Drawing(_))
    }

    /// The numbers of the weapon in hand: its own definition in the config's weapons, else the
    /// config's flat numbers for a weapon the config does not define.
    pub(super) fn handling(&self) -> Handling {
        let config = self.config();
        match self
            .loadout
            .held_weapon()
            .item()
            .and_then(|item| config.weapons.get(item))
        {
            Some(def) => Handling {
                cooldown: def.cooldown_ticks,
                reload: def.reload_ticks,
                charge: def.charge_ticks,
                factor: def.muzzle_velocity_factor,
                muzzle: def.muzzle,
                draw: def.draw_ticks,
                fire: def.fire,
            },
            None => Handling {
                cooldown: self.cooldown_ticks,
                reload: self.reload_ticks,
                charge: self.charge_ticks,
                factor: self.muzzle_velocity_factor,
                muzzle: config.muzzle,
                draw: 0,
                fire: FireBehaviour::SemiAuto,
            },
        }
    }

    /// Takes the weapon in `slot` in hand, for its draw time. A switch to an empty slot or the
    /// slot already in hand changes nothing. A running reload ends: the old weapon keeps the
    /// magazine it has, and a magazine in hand goes back to the inventory.
    pub(super) fn switch_weapon(&mut self, slot: WeaponSlot) {
        if !self.loadout.switch_to(slot) {
            return;
        }
        if self.is_reloading() {
            self.abort_reload();
        }
        match self.handling().draw {
            0 => {
                self.weapon = Weapon::Ready;
                self.outbox.push(Feedback::Drawn);
            }
            ticks => self.weapon = Weapon::Drawing(ticks),
        }
    }

    /// Puts the weapon at `from` in the first free slot of its kind, from the inventory or from
    /// the body being looted while it lies within the search reach. A refused equip changes
    /// nothing.
    pub(super) fn equip(&mut self, from: Source) {
        let remains = self
            .looted_in_reach()
            .and_then(|number| self.bodies.get_mut(&number))
            .map(|dead| &mut dead.remains);
        if let Err(refused) = self
            .loadout
            .equip(remains, from, |id| self.weapon_defs.get(id))
        {
            tracing::debug!(%refused, ?from, "equip refused");
        }
    }

    /// The half-angle in radians of the cone the player's next shot leaves in.
    ///
    /// The cone is scaled by the stance the body last came to rest in, so it tightens once a
    /// stance leg has settled, never ahead of it, and a leg turned back never tightens it.
    pub fn player_spread(&self) -> f32 {
        self.accuracy
            .spread(self.settled_stance, &self.accuracy_tuning)
    }

    /// How far shots have kicked the player's view up after the last tick, in radians.
    pub fn player_kick(&self) -> f32 {
        self.kick.radians()
    }

    pub fn rifle(&self) -> &Firearm {
        self.loadout.rifle()
    }

    /// What a check of the weapon in hand reads now: its magazine's band, pips and rounds, and
    /// whether a round is chambered.
    pub fn magazine_reading(&self) -> MagazineReading {
        let held = self.loadout.held_weapon();
        MagazineReading::of(Some(held.magazine()), held.is_chambered())
    }

    /// The rig the player reloads from.
    pub fn rig(&self) -> &Rig {
        self.loadout.rig()
    }
}
