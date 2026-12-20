//! The weapon in hand: its handling, the trigger, the reload and the player's accuracy.

use std::collections::BTreeMap;
use std::num::NonZeroU32;

use glam::Vec3;
use moho_core::sim_math::sin_cos;
use moho_physics::first_person_view;
use searchlight_rules::Stance as Posture;
use searchlight_rules::prelude::*;

use super::rounds::{aim_basis, heard_shot};
use super::{Feedback, LootState, SearchlightSim, SimConfig, posture};
use crate::shot::{ShotRay, Strike, resolve_shot};

/// What the weapon in hand is doing; one thing at a time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Weapon {
    Ready,
    /// A reload is under way, stage by stage.
    Reloading {
        reload: Reload,
        kind: ReloadKind,
    },
    /// The weapon just taken in hand is being drawn; ready when the count of ticks left runs
    /// out. Nothing fires or reloads meanwhile.
    Drawing(u32),
}

/// The numbers of the weapon in hand.
#[derive(Clone, Copy, Debug)]
pub(super) struct Handling {
    pub(super) cooldown: u32,
    pub(super) stages: StageTicks,
    pub(super) factor: VelocityFactor,
    pub(super) muzzle: MuzzleOffset,
    pub(super) draw: u32,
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

/// The weapon items of `config`: those its carry catalogue defines as weapons, and each weapon
/// the config defines on top of its catalogue item.
pub(super) fn weapon_defs(config: &SimConfig) -> BTreeMap<ItemId, ItemDef> {
    let carry = &config.carry;
    let mut defs: BTreeMap<ItemId, ItemDef> = carry
        .items
        .iter()
        .filter(|(_, def)| matches!(def.kind, ItemKind::Weapon(_)))
        .map(|(id, def)| (id.clone(), def.clone()))
        .collect();
    for (id, weapon) in &config.weapons {
        if let Some(base) = carry.items.get(id) {
            defs.insert(
                id.clone(),
                ItemDef {
                    kind: ItemKind::Weapon(weapon.clone()),
                    ..base.clone()
                },
            );
        }
    }
    defs
}

impl SearchlightSim {
    /// Starts reloading the weapon in hand with the magazine at `from`, on the gear screen only: a search
    /// or an open body ignores it. Only an inventory source is accepted, and nothing starts
    /// while a reload runs or when the loadout refuses the magazine.
    pub(super) fn begin_hand_reload(&mut self, from: Source) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(?from, "hand reload ignored while looting");
            return;
        }
        let Source::Inventory(index) = from else {
            tracing::debug!(?from, "hand reload refused: not an inventory source");
            return;
        };
        if !self.can_start_reload() {
            tracing::debug!(index, "hand reload refused: a reload, a draw or a sprint");
            return;
        }
        // Planned before the magazine is taken out of the inventory, so a refusal reorders nothing.
        let Some(plan) = ReloadPlan::for_staged(self.loadout.held_weapon()) else {
            tracing::debug!(index, "hand reload refused: the weapon has no use for it");
            return;
        };
        if let Err(refused) = self.loadout.begin_hand_reload(index) {
            tracing::debug!(%refused, index, "hand reload refused");
            return;
        }
        self.start_reload(plan, ReloadKind::Hand);
    }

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
        self.cooldown = self.cooldown.saturating_sub(1);
        match &mut self.weapon {
            Weapon::Ready => {}
            Weapon::Reloading { reload, kind } => {
                let kind = *kind;
                let step = reload.step();
                self.after_step(step, kind);
            }
            Weapon::Drawing(left) if *left > 1 => *left -= 1,
            Weapon::Drawing(_) => {
                self.weapon = Weapon::Ready;
                self.outbox.push(Feedback::Drawn);
            }
        }
    }

    pub(super) fn pull_trigger(&mut self, simple: bool) {
        // A pull with a round chambered cuts a reload and fires; with none it does nothing.
        if self.cooldown > 0 {
            return;
        }
        match self.weapon {
            Weapon::Ready => {}
            Weapon::Reloading { .. } if self.loadout.held_weapon().is_chambered() => {}
            _ => return,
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
        self.interrupt_reload();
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
                self.cooldown = handling.cooldown;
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

    /// Whether a reload may start: none runs, the weapon is not being drawn and the player is not
    /// sprinting.
    fn can_start_reload(&self) -> bool {
        !self.is_reloading() && !self.is_drawing() && !self.sprinting
    }

    pub(super) fn begin_reload(&mut self) {
        if !self.can_start_reload() {
            return;
        }
        let Some(plan) =
            ReloadPlan::for_firearm(self.loadout.held_weapon(), self.loadout.can_reload())
        else {
            return;
        };
        self.start_reload(plan, ReloadKind::Key);
    }

    /// Starts a reload of `plan`: its first stage begins this tick, and a stage of no ticks is
    /// done in the same tick.
    fn start_reload(&mut self, plan: ReloadPlan, kind: ReloadKind) {
        let stages = self.handling().stages;
        self.weapon = Weapon::Reloading {
            reload: Reload::start(plan, stages),
            kind,
        };
        let cooldown = self.cooldown;
        self.begin_stage(kind);
        if !self.is_reloading() {
            // Every stage took no ticks: the reload was over at once and the shot's cooldown runs on.
            self.cooldown = cooldown;
        }
    }

    /// Begins the stage the reload is at: its clip plays, or when it takes no ticks it is done
    /// at once.
    fn begin_stage(&mut self, kind: ReloadKind) {
        let Weapon::Reloading { reload, .. } = &mut self.weapon else {
            return;
        };
        let stage = reload.stage();
        let Some(ticks) = NonZeroU32::new(reload.stage_ticks()) else {
            let step = reload.step();
            self.after_step(step, kind);
            return;
        };
        let clip = crate::body::reload_clip(stage);
        if let Some(body) = &mut self.held_body {
            crate::fp_body::play_upper_body_action(&body.model, &mut body.animator, clip, ticks);
        }
    }

    /// Takes what a reload's `step` ended: a finished stage has its effect, the next one
    /// begins, and the last one ends the reload.
    fn after_step(&mut self, step: Step, kind: ReloadKind) {
        match step {
            Step::Running => {}
            Step::StageDone(stage) => {
                if self.apply_stage(stage, kind) {
                    self.begin_stage(kind);
                } else {
                    self.stop_reload();
                }
            }
            Step::Done(stage) => {
                if self.apply_stage(stage, kind) {
                    self.end_reload();
                    // A reload that took time leaves no cooldown behind it.
                    self.cooldown = 0;
                    self.outbox.push(Feedback::ReloadDone);
                } else {
                    self.stop_reload();
                }
            }
        }
    }

    /// The effect of a finished `stage` on the weapon in hand and the loadout; whether the
    /// reload can go on. A seat with no magazine left to take stops it.
    fn apply_stage(&mut self, stage: Stage, kind: ReloadKind) -> bool {
        match stage {
            Stage::Remove => {
                self.loadout.stow_magazine();
                true
            }
            Stage::Seat => match kind {
                ReloadKind::Key => {
                    let Some(slot) = self.loadout.seat_from_rig() else {
                        return false;
                    };
                    if self.loading() == Some(Source::MagazineSlot(slot)) {
                        self.loading = None;
                    }
                    true
                }
                ReloadKind::Hand => self.loadout.seat_staged(),
            },
            Stage::Charge => {
                self.loadout.charge();
                true
            }
        }
    }

    /// Ends the reload under way; a clip still playing plays out. A magazine in hand goes back to
    /// the inventory. The shot cooldown is not touched.
    fn end_reload(&mut self) {
        self.weapon = Weapon::Ready;
        self.loadout.cancel_hand_reload();
    }

    /// Ends the reload under way and drops its clip. Stages done stay done; the running one is
    /// lost and starts over at the next reload.
    fn stop_reload(&mut self) {
        self.end_reload();
        if let Some(body) = &mut self.held_body {
            body.animator.cancel_action();
        }
    }

    /// Cuts the reload under way, if any, as [`Self::stop_reload`].
    pub(super) fn interrupt_reload(&mut self) {
        if self.is_reloading() {
            self.stop_reload();
        }
    }

    /// The reload under way as a frame draws it, or `None` when none runs.
    #[must_use]
    pub fn reload_view(&self) -> Option<crate::fp_body::ReloadView> {
        match &self.weapon {
            Weapon::Reloading { reload, .. } => Some(crate::fp_body::ReloadView {
                stage: reload.stage(),
                elapsed: reload.elapsed(),
                ticks: reload.stage_ticks(),
            }),
            Weapon::Ready | Weapon::Drawing(_) => None,
        }
    }

    /// Whether a reload of either kind is running.
    pub fn is_reloading(&self) -> bool {
        matches!(self.weapon, Weapon::Reloading { .. })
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
                stages: StageTicks {
                    remove: def.remove_ticks,
                    seat: def.seat_ticks,
                    charge: def.charge_ticks,
                },
                factor: def.muzzle_velocity_factor,
                muzzle: def.muzzle,
                draw: def.draw_ticks,
                fire: def.fire,
            },
            None => Handling {
                cooldown: self.cooldown_ticks,
                stages: StageTicks {
                    remove: self.remove_ticks,
                    seat: self.seat_ticks,
                    charge: self.charge_ticks,
                },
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
        self.interrupt_reload();
        self.cooldown = 0;
        match self.handling().draw {
            0 => {
                self.weapon = Weapon::Ready;
                self.outbox.push(Feedback::Drawn);
            }
            ticks => self.weapon = Weapon::Drawing(ticks),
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
        MagazineReading::of(held.magazine(), held.is_chambered())
    }

    /// The rig the player reloads from.
    pub fn rig(&self) -> &Rig {
        self.loadout.rig()
    }
}
