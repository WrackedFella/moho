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
    /// The player is looking the magazine over; the look reports its level once.
    Checking(Check),
    /// The weapon is put away: it stays in its slot and nothing is done with it.
    Away,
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
    pub(super) check_ticks: u32,
    pub(super) check_look_at: CheckLookAt,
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
    /// Starts reloading the weapon in hand with the magazine at `from`, on the gear screen only: an open
    /// body ignores it. Only an inventory source is accepted, and nothing starts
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
            Weapon::Ready | Weapon::Away => {}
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
            Weapon::Checking(check) => {
                let step = check.step();
                self.after_check_step(step);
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
            // A pull that would neither fire nor click leaves the check running.
            Weapon::Checking(_)
                if self.loadout.held_weapon().is_chambered() || !self.dry_clicked => {}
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
        self.interrupt_action();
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
    pub(crate) fn muzzle_position(&self, eye: Vec3, forward: Vec3) -> Vec3 {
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

    /// Whether a reload may start: none runs, the weapon is neither being drawn nor put away and
    /// the player is not sprinting.
    fn can_start_reload(&self) -> bool {
        !self.is_reloading() && !self.is_drawing() && !self.is_away() && !self.sprinting
    }

    /// Puts the weapon in hand away. It stays in its slot, so its load, magazine and name do not
    /// change. A reload or check is cut as a weapon switch cuts it, a magazine load stops and the
    /// cooldown clears.
    pub(super) fn put_away(&mut self) {
        self.interrupt_action();
        self.stop_loading();
        self.cooldown = 0;
        self.weapon = Weapon::Away;
    }

    /// Takes the weapon put away back in hand: drawn for its draw time, or ready at once when
    /// that is 0.
    pub(super) fn take_out(&mut self) {
        match self.handling().draw {
            0 => {
                self.weapon = Weapon::Ready;
                self.outbox.push(Feedback::Drawn);
            }
            ticks => self.weapon = Weapon::Drawing(ticks),
        }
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
        self.cancel_check();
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
                ReloadKind::Key => self.loadout.seat_from_rig().is_some(),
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
            Weapon::Ready | Weapon::Drawing(_) | Weapon::Checking(_) | Weapon::Away => None,
        }
    }

    /// Whether a reload of either kind is running.
    pub fn is_reloading(&self) -> bool {
        matches!(self.weapon, Weapon::Reloading { .. })
    }

    /// Whether the weapon is put away.
    pub fn is_away(&self) -> bool {
        matches!(self.weapon, Weapon::Away)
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
                check_ticks: def.check_ticks,
                check_look_at: def.check_look_at,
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
                check_ticks: config.check_ticks,
                check_look_at: config.check_look_at,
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
        self.interrupt_action();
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

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::*;
    use super::super::*;
    use crate::input::InventoryCommand;
    use crate::test_support::{
        DT, ammo_box, flat_floor, foreign_mag, mag, rifle_from, test_config, weighing,
    };

    mod check_tests;

    fn check() -> SearchlightCommand {
        SearchlightCommand {
            check: true,
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn trigger_pulls_spend_rounds_and_report_dry() {
        let mut sim = arena_sim(rifle_with(3), vec![]);
        let spaced = [pull(), idle(), idle()];
        let script: Vec<SearchlightCommand> = spaced.iter().cycle().take(10).copied().collect();

        let ticks = run(&mut sim, &script);

        let flat: Vec<Feedback> = ticks.into_iter().flatten().collect();
        assert_eq!(
            &flat[..4],
            [
                Feedback::Fired,
                Feedback::Fired,
                Feedback::Fired,
                Feedback::Dry
            ]
        );
        assert_eq!(flat.len(), 4);
        assert!(!sim.rifle().is_chambered());
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), 0);
    }

    #[test]
    fn a_dry_pull_does_not_delay_the_next_one() {
        let mut sim = arena_sim(rifle_with(0), vec![]);

        let ticks = run(&mut sim, &[pull(), pull()]);

        assert_eq!(ticks, [vec![Feedback::Dry], vec![Feedback::Dry]]);
    }

    #[test]
    fn the_cooldown_blocks_a_pull_until_its_ticks_pass() {
        let mut sim = arena_sim(rifle_with(30), vec![]);

        let ticks = run(&mut sim, &[pull(), pull(), pull(), pull(), pull()]);

        assert_eq!(fired_on(&ticks), [0, 3]);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), 27);
    }

    #[test]
    fn a_blocked_pull_is_neither_fired_nor_dry() {
        let mut sim = arena_sim(rifle_with(30), vec![]);

        let ticks = run(&mut sim, &[pull(), pull()]);

        assert_eq!(ticks[1], []);
    }

    #[test]
    fn checking_the_magazine_reports_its_level() {
        let mut rifle = rifle_from(mag(30, 1));
        rifle.remove_magazine();
        rifle
            .seat(mag(30, 30))
            .expect("the test magazine fits the open well");
        let mut sim = arena_sim(rifle, vec![]);

        let full = run(&mut sim, &looked_at_check());
        let after_shot = run(
            &mut sim,
            &[pull(), idle(), idle(), check(), idle(), idle(), idle()],
        );

        assert_eq!(
            full.last().expect("the check ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 30)),
                true
            ))]
        );
        assert_eq!(
            after_shot.last().expect("seven ticks ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 29)),
                true
            ))]
        );
    }

    /// A check press and the idle ticks up to and including the look tick of the test config.
    fn looked_at_check() -> Vec<SearchlightCommand> {
        let mut script = vec![check()];
        script.extend(std::iter::repeat_n(
            idle(),
            crate::test_support::TEST_CHECK_LOOK_TICK as usize,
        ));
        script
    }

    #[test]
    fn checking_an_empty_magazine_reports_empty_without_spending_anything() {
        let mut sim = arena_sim(rifle_with(1), vec![]);

        let ticks = run(&mut sim, &looked_at_check());

        assert_eq!(
            ticks.last().expect("the check ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 0)),
                true
            ))]
        );
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn checking_a_magazine_fired_dry_reports_an_empty_chamber() {
        let mut sim = arena_sim(rifle_with(1), vec![]);

        let ticks = run(
            &mut sim,
            &[pull(), idle(), idle(), check(), idle(), idle(), idle()],
        );

        assert!(!sim.rifle().is_chambered());
        assert_eq!(
            ticks.last().expect("seven ticks ran"),
            &[Feedback::MagazineCheck(MagazineReading::of(
                Some(&mag(30, 0)),
                false
            ))]
        );
    }

    fn charging_sim(
        rifle: Firearm,
        spares: Vec<Magazine>,
        reload_ticks: u32,
        charge_ticks: u32,
    ) -> SearchlightSim {
        let mut config = test_config(rifle, spares);
        config.remove_ticks = reload_ticks / 2;
        config.seat_ticks = reload_ticks - reload_ticks / 2;
        config.charge_ticks = charge_ticks;
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn reload_wait_pull(idles: usize) -> Vec<SearchlightCommand> {
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(idle(), idles));
        script.push(pull());
        script
    }

    #[test]
    fn the_rifle_cannot_fire_while_reloading() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(pull(), 13));
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert!(
            fired_on(&ticks).is_empty(),
            "fired during a reload of an empty chamber"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "dry feedback during the reload"
        );
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine().unwrap().rounds(), 29);
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(sim.loadout().inventory(), [Item::Magazine(mag(30, 0))]);
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn a_pull_during_a_chambered_reload_stops_it_and_fires() {
        let mut sim = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);
        let mut script = vec![reload()];
        script.extend(std::iter::repeat_n(pull(), 9));
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert_eq!(
            fired_on(&ticks),
            [1, 4, 7],
            "a 3-tick cooldown between shots"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "no dry click"
        );
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "the reload never finished"
        );
        assert_eq!(sim_rounds(&sim), (true, 6));
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
        assert_eq!(sim.loadout().inventory(), []);
    }

    #[test]
    fn a_tactical_reload_ends_on_exactly_the_reload_tick() {
        let mut early = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(10), vec![mag(30, 30)], 10, 4);

        let before = run(&mut early, &reload_wait_pull(8));
        let after = run(&mut on_time, &reload_wait_pull(9));

        assert_eq!(
            before[..9],
            vec![vec![]; 9][..],
            "nothing ends before the reload tick"
        );
        assert_eq!(
            before[9],
            [Feedback::Fired],
            "a pull before the end stops the reload and fires the chambered round"
        );
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
        assert_eq!(sim_rounds(&on_time), (true, 29));
    }

    fn sim_rounds(sim: &SearchlightSim) -> (bool, u32) {
        (
            sim.rifle().is_chambered(),
            sim.rifle().magazine().unwrap().rounds(),
        )
    }

    #[test]
    fn an_empty_chamber_reload_ends_after_reload_plus_charge_ticks() {
        let mut early = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(0), vec![mag(30, 30)], 10, 4);

        let before = run(&mut early, &reload_wait_pull(12));
        let after = run(&mut on_time, &reload_wait_pull(13));

        assert!(before.iter().flatten().next().is_none(), "{before:?}");
        assert_eq!(after[..14], vec![vec![]; 14][..]);
        assert_eq!(after[14], [Feedback::ReloadDone, Feedback::Fired]);
        assert_eq!(sim_rounds(&on_time), (true, 28));
    }

    #[test]
    fn a_chambered_round_with_an_empty_magazine_reloads_tactically() {
        let mut early = charging_sim(rifle_with(1), vec![mag(30, 30)], 10, 4);
        let mut on_time = charging_sim(rifle_with(1), vec![mag(30, 30)], 10, 4);
        assert_eq!(sim_rounds(&early), (true, 0));

        let before = run(&mut early, &reload_wait_pull(8));
        let after = run(&mut on_time, &reload_wait_pull(9));

        assert_eq!(before[..9], vec![vec![]; 9][..]);
        assert_eq!(
            before[9],
            [Feedback::Fired],
            "the chambered round fires and stops the reload"
        );
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
    }

    #[test]
    fn an_empty_chamber_pays_the_charge_even_with_an_empty_spare() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 0)], 10, 4);
        let mut script = vec![reload()];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[..14], vec![vec![]; 14][..]);
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
        assert_eq!(sim_rounds(&sim), (false, 0));
    }

    #[test]
    fn an_instant_reload_still_charges_on_an_empty_chamber() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], 0, 4);
        let mut script = vec![reload()];
        script.extend([idle(); 3]);
        script.push(pull());

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[..4], vec![vec![]; 4][..]);
        assert_eq!(ticks[4], [Feedback::ReloadDone, Feedback::Fired]);
    }

    #[test]
    fn an_overlong_reload_plus_charge_saturates_instead_of_wrapping() {
        let mut sim = charging_sim(rifle_with(0), vec![mag(30, 30)], u32::MAX, 1);

        let ticks = run(&mut sim, &[reload(), idle(), pull()]);

        assert!(ticks.iter().all(Vec::is_empty), "{ticks:?}");
    }

    #[test]
    fn an_instant_reload_completes_at_once_on_a_chambered_round() {
        let mut sim = charging_sim(rifle_with(10), vec![mag(30, 30)], 0, 4);

        let ticks = run(&mut sim, &[reload()]);

        assert_eq!(ticks, [vec![Feedback::ReloadDone]]);
    }

    #[test]
    fn the_reload_ends_on_exactly_the_configured_tick() {
        let mut early = arena_sim(rifle_with(10), vec![mag(30, 30)]);
        let mut on_time = arena_sim(rifle_with(10), vec![mag(30, 30)]);
        let wait = |ticks| {
            let mut script = vec![reload()];
            script.extend(std::iter::repeat_n(idle(), ticks));
            script.push(pull());
            script
        };

        let before = run(&mut early, &wait(8));
        let after = run(&mut on_time, &wait(9));

        assert_eq!(before[..9], vec![vec![]; 9][..]);
        assert_eq!(
            fired_on(&before),
            [9],
            "a pull before the end stops the reload and fires the chambered round"
        );
        assert_eq!(fired_on(&after), [10]);
        assert_eq!(after[10], [Feedback::ReloadDone, Feedback::Fired]);
    }

    #[test]
    fn reloading_with_an_empty_rig_starts_no_reload() {
        let cases = [
            (rifle_with(10), Feedback::Fired, (true, 8)),
            (rifle_with(0), Feedback::Dry, (false, 0)),
        ];
        for (rifle, pulled, rounds) in cases {
            for free_slots in [0, 3] {
                let chambered = rifle.is_chambered();
                let mut config = test_config(rifle.clone(), vec![]);
                config.remove_ticks = 5;
                config.seat_ticks = 5;
                config.charge_ticks = 4;
                config.loadout = Loadout::new(rifle.clone(), empty_rig(free_slots));
                let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
                let mut script = vec![reload(), pull()];
                script.extend([idle(); 14]);

                let ticks = run(&mut sim, &script);

                let label = format!("chambered {chambered}, {free_slots} free slots");
                assert_eq!(ticks[0], [], "{label}");
                assert_eq!(ticks[1], std::slice::from_ref(&pulled), "{label}");
                assert!(ticks[2..].iter().all(Vec::is_empty), "{label}: {ticks:?}");
                assert_eq!(sim_rounds(&sim), rounds, "{label}");
                assert_eq!(sim.rig().magazines().count(), 0, "{label}");
            }
        }
    }

    #[test]
    fn a_rig_holding_only_magazines_of_another_well_starts_no_reload() {
        let mut sim = charging_sim(rifle_with(10), vec![foreign_mag(30, 30)], 10, 4);
        let mut script = vec![reload(), pull()];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[0], []);
        assert_eq!(ticks[1], [Feedback::Fired]);
        assert!(ticks[2..].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(sim_rounds(&sim), (true, 8));
        assert_eq!(sim.rig().slots(), [Some(foreign_mag(30, 30))]);
    }

    #[test]
    fn a_finished_reload_puts_the_empty_magazine_in_the_inventory() {
        let mut sim = arena_sim(rifle_with(1), vec![mag(30, 30)]);

        let mid = run(&mut sim, &[reload(), idle(), idle(), idle(), idle()]);
        let held_mid_reload = (
            sim.rifle().magazine().cloned(),
            sim.rig().slots().to_vec(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &[idle(); 6]);

        assert!(mid.iter().all(Vec::is_empty), "{mid:?}");
        assert_eq!(
            held_mid_reload.0, None,
            "the remove took the old magazine out"
        );
        assert_eq!(held_mid_reload.1, [Some(mag(30, 30))]);
        assert_eq!(
            held_mid_reload.2,
            [Item::Magazine(mag(30, 0))],
            "the old magazine is in the inventory at the end of the remove"
        );
        assert!(rest[..5].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[5], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "the empty magazine went to the inventory, not back to its slot"
        );
    }

    /// A sim on open ground whose rig holds `spares` and whose inventory holds `inventory`, with
    /// the given reload and charge times.
    fn hand_reload_sim(
        rifle: Firearm,
        spares: Vec<Magazine>,
        inventory: Vec<Item>,
        times: (u32, u32),
    ) -> SearchlightSim {
        let mut config = test_config(rifle, spares);
        config.remove_ticks = times.0 / 2;
        config.seat_ticks = times.0 - times.0 / 2;
        config.charge_ticks = times.1;
        config.loadout = config.loadout.with_inventory(inventory);
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn hand_reloading(from: Source) -> SearchlightCommand {
        asking(InventoryCommand::HandReload { from })
    }

    #[test]
    fn a_hand_reload_seats_the_inventory_magazine_after_the_normal_time() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![rag(), Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(1))];
        script.extend([idle(); 10]);

        let started = run(&mut sim, &script[..1]);
        let held = (
            sim.loadout().staged().cloned(),
            sim.rifle().magazine().cloned(),
            sim.loadout().inventory().to_vec(),
        );
        let removed = run(&mut sim, &script[1..6]);
        let between = (
            sim.loadout().staged().cloned(),
            sim.rifle().magazine().cloned(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &script[6..]);

        assert_eq!(started, [vec![]]);
        assert_eq!(held.0, Some(mag(30, 30)), "the magazine is in hand");
        assert_eq!(
            held.1,
            Some(mag(30, 9)),
            "the rifle keeps its own through the remove"
        );
        assert_eq!(held.2, [rag()]);
        assert!(removed.iter().all(Vec::is_empty), "{removed:?}");
        assert_eq!(between.0, Some(mag(30, 30)), "the magazine stays in hand");
        assert_eq!(
            between.1, None,
            "the rifle has no magazine between remove and seat"
        );
        assert_eq!(
            between.2,
            [rag(), Item::Magazine(mag(30, 9))],
            "the old magazine was stowed at the end of the remove"
        );
        assert!(rest[..4].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[4], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [rag(), Item::Magazine(mag(30, 9))]
        );
    }

    #[test]
    fn the_rifle_cannot_fire_during_a_hand_reload_of_an_empty_chamber() {
        let mut sim = hand_reload_sim(
            rifle_with(0),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([pull(); 13]);
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert!(fired_on(&ticks).is_empty(), "{ticks:?}");
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::Dry),
            "{ticks:?}"
        );
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
    }

    #[test]
    fn a_pull_during_a_chambered_hand_reload_stops_it_fires_and_returns_the_magazine() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([pull(); 9]);
        script.push(idle());

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [1, 4, 7]);
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(sim.loadout().inventory(), [Item::Magazine(mag(30, 30))]);
        assert_eq!(sim_rounds(&sim), (true, 6));
    }

    #[test]
    fn a_hand_reload_on_an_empty_chamber_adds_the_charge_time() {
        let mut sim = hand_reload_sim(
            rifle_with(0),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0))];
        script.extend([idle(); 14]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[..14], vec![vec![]; 14][..], "{ticks:?}");
        assert_eq!(ticks[14], [Feedback::ReloadDone]);
        assert_eq!(sim_rounds(&sim), (true, 29));
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "the empty magazine was stowed"
        );
    }

    #[test]
    fn a_hand_reload_during_a_reload_is_refused() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![
            reload(),
            idle(),
            idle(),
            hand_reloading(Source::Inventory(0)),
        ];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        let done: Vec<usize> = ticks
            .iter()
            .enumerate()
            .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(done, [10], "{ticks:?}");
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 20)),
            "the key reload's"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 30)), Item::Magazine(mag(30, 9))],
            "the refused magazine never left the inventory"
        );
    }

    #[test]
    fn a_key_reload_during_a_hand_reload_is_refused() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![hand_reloading(Source::Inventory(0)), idle(), reload()];
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        let done: Vec<usize> = ticks
            .iter()
            .enumerate()
            .filter(|(_, fb)| fb.contains(&Feedback::ReloadDone))
            .map(|(i, _)| i)
            .collect();
        assert_eq!(done, [10], "{ticks:?}");
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 30)),
            "the hand reload's"
        );
        assert_eq!(
            sim.rig().slots(),
            [Some(mag(30, 20))],
            "the rig is untouched"
        );
    }

    #[test]
    fn a_hand_reload_of_something_that_does_not_fit_starts_no_reload() {
        use crate::test_support::foreign_mag;

        let refused = [
            (vec![rag()], Source::Inventory(0)),
            (
                vec![Item::Magazine(foreign_mag(30, 30))],
                Source::Inventory(0),
            ),
            (vec![Item::Magazine(mag(30, 30))], Source::Inventory(1)),
            (vec![Item::Magazine(mag(30, 30))], Source::MagazineSlot(0)),
            (vec![Item::Magazine(mag(30, 30))], Source::BodyCarried(0)),
        ];
        for (inventory, from) in refused {
            let mut sim = hand_reload_sim(
                rifle_with(10),
                vec![mag(30, 20)],
                inventory.clone(),
                (10, 4),
            );
            let before = sim.loadout().clone();

            let ticks = run(&mut sim, &[hand_reloading(from), pull()]);

            assert_eq!(ticks[1], [Feedback::Fired], "{inventory:?} from {from:?}");
            assert_eq!(sim.loadout().staged(), None, "{inventory:?} from {from:?}");
            assert_eq!(sim.loadout().inventory(), inventory, "{from:?}");
            assert_eq!(sim.loadout().rig(), before.rig(), "{from:?}");
        }
    }

    #[test]
    fn closing_the_screen_does_not_cancel_a_hand_reload() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let mut script = vec![
            hand_reloading(Source::Inventory(0)),
            idle(),
            asking(InventoryCommand::Close),
        ];
        script.extend([idle(); 8]);

        let ticks = run(&mut sim, &script);

        assert!(ticks[..10].iter().all(Vec::is_empty), "{ticks:?}");
        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.loadout().staged(), None);
    }

    #[test]
    fn wearing_a_rig_during_a_hand_reload_returns_the_staged_magazine() {
        let mut sim = sim_wearing(
            vec![mag(30, 20)],
            vec![rig_item("rig_five"), Item::Magazine(mag(30, 30))],
        );

        run(&mut sim, &[hand_reloading(Source::Inventory(1)), idle()]);
        let staged = sim.loadout().staged().cloned();
        let mut script = vec![wearing(0), pull()];
        script.extend([idle(); 12]);
        let ticks = run(&mut sim, &script);

        assert_eq!(staged, Some(mag(30, 30)), "the reload had begun");
        assert_eq!(ticks[1], [Feedback::Fired], "the reload stopped");
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [
                rig_item("test_rig"),
                Item::Magazine(mag(30, 20)),
                Item::Magazine(mag(30, 30))
            ],
            "the old rig's magazines, then the staged one at the end"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 8)));
    }

    const OUT: &str = "rifle_mag_out";
    const IN: &str = "rifle_mag_in";
    const CHARGE: &str = "rifle_charge";

    /// The placeholder player body's upper-body action on a tick: its clip and its playback.
    type Action = Option<(String, moho_level::anim::ClipPlayer)>;

    /// What one tick of a staged reload showed.
    struct Shown {
        feedback: Vec<Feedback>,
        action: Action,
    }

    impl Shown {
        fn clip(&self) -> Option<&str> {
            self.action.as_ref().map(|(name, _)| name.as_str())
        }

        fn finished(&self, model: &moho_level::Model) -> bool {
            self.action
                .as_ref()
                .is_some_and(|(_, player)| player.is_finished(model))
        }
    }

    fn action_of(sim: &SearchlightSim, model: &moho_level::Model) -> Action {
        let player = sim.player_animator()?.action()?;
        let name = model.clips()[player.clip()].name()?.to_owned();
        Some((name, player.clone()))
    }

    /// Ticks once per command in `script`, noting the feedback and the player's action each tick.
    fn show(
        sim: &mut SearchlightSim,
        model: &moho_level::Model,
        script: &[SearchlightCommand],
    ) -> Vec<Shown> {
        script
            .iter()
            .map(|command| {
                sim.tick(command, DT);
                Shown {
                    feedback: sim.drain_feedback(),
                    action: action_of(sim, model),
                }
            })
            .collect()
    }

    fn ticked(count: u32) -> moho_level::anim::Playback {
        moho_level::anim::Playback::Ticks(
            std::num::NonZeroU32::new(count).expect("a stage of ticks"),
        )
    }

    /// A sim with the placeholder player body on open ground, settled, whose reload stages take
    /// `remove`, `seat` and `charge` ticks.
    fn staged_sim(
        config: SimConfig,
        (remove, seat, charge): (u32, u32, u32),
    ) -> (SearchlightSim, Arc<moho_level::Model>) {
        let mut config = config;
        config.remove_ticks = remove;
        config.seat_ticks = seat;
        config.charge_ticks = charge;
        let model = held_model();
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config).with_player_body(
            Arc::clone(&model),
            crate::test_support::measured_gaits(&model),
        );
        hold(&mut sim, &idle(), 5);
        sim.drain_feedback();
        (sim, model)
    }

    fn staged_key_sim(
        rifle: Firearm,
        spares: Vec<Magazine>,
        times: (u32, u32, u32),
    ) -> (SearchlightSim, Arc<moho_level::Model>) {
        staged_sim(test_config(rifle, spares), times)
    }

    fn sprinting_now() -> SearchlightCommand {
        sprinting(false)
    }

    fn feedback_ticks(shown: &[Shown], wanted: &Feedback) -> Vec<usize> {
        shown
            .iter()
            .enumerate()
            .filter(|(_, tick)| tick.feedback.contains(wanted))
            .map(|(index, _)| index)
            .collect()
    }

    #[test]
    fn a_tactical_reload_plays_out_then_in_and_ends_when_the_rifle_can_fire() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[0].clip(), Some(OUT));
        assert_eq!(
            shown[0]
                .action
                .as_ref()
                .map(|(_, player)| player.playback()),
            Some(ticked(4)),
            "the out clip is stretched to the remove ticks"
        );
        assert_eq!(shown[2].clip(), Some(OUT));
        assert_eq!(shown[7].clip(), Some(IN));
        assert_eq!(
            shown[7]
                .action
                .as_ref()
                .map(|(_, player)| player.playback()),
            Some(ticked(6)),
            "the in clip is stretched to the seat ticks"
        );
        assert!(!shown[9].finished(&model), "the seat clip still has a tick");
        assert!(
            shown[10].finished(&model),
            "the seat clip shows its last pose on the tick the rifle can fire"
        );
        assert_eq!(shown[10].clip(), Some(IN));
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [10]);
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHARGE)),
            "a chambered round skips the charge"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert!(sim.rifle().is_chambered());
    }

    #[test]
    fn an_empty_reload_plays_out_in_and_charge() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 14]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[2].clip(), Some(OUT));
        assert_eq!(shown[7].clip(), Some(IN));
        assert_eq!(shown[11].clip(), Some(CHARGE));
        assert_eq!(
            shown[11]
                .action
                .as_ref()
                .map(|(_, player)| player.playback()),
            Some(ticked(3)),
            "the charge clip is stretched to the charge ticks"
        );
        assert!(!shown[12].finished(&model));
        assert!(
            shown[13].finished(&model),
            "the charge clip shows its last pose on the tick the rifle can fire"
        );
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [13]);
        assert_eq!(sim_rounds(&sim), (true, 29));
    }

    #[test]
    fn a_longer_seat_time_stretches_the_seat_clip_to_the_same_end_tick() {
        let (mut base, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 8, 3));
        let (mut slower, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 10, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 14]);

        let normal = show(&mut base, &model, &script);
        let stretched = show(&mut slower, &model, &script);

        let progress = |shown: &[Shown]| {
            let (name, player) = shown[6].action.as_ref().expect("the seat is playing");
            assert_eq!(name, IN);
            player.time()
        };
        let ratio = progress(&stretched) / progress(&normal);
        assert!(
            (ratio - 0.8).abs() < 1e-4,
            "25% longer plays 25% slower, got {ratio}"
        );
        assert_eq!(feedback_ticks(&normal, &Feedback::ReloadDone), [12]);
        assert_eq!(feedback_ticks(&stretched, &Feedback::ReloadDone), [14]);
        assert!(normal[12].finished(&model));
        assert!(!normal[11].finished(&model));
        assert!(stretched[14].finished(&model));
        assert!(!stretched[13].finished(&model));
    }

    fn leg_nodes(model: &moho_level::Model, pose: &Pose) -> Vec<glam::Affine3A> {
        ["thigh_l", "calf_l", "foot_l", "thigh_r", "calf_r", "foot_r"]
            .into_iter()
            .map(|bone| {
                let at = model
                    .nodes()
                    .iter()
                    .position(|node| node.name.as_deref() == Some(bone))
                    .unwrap_or_else(|| panic!("the body has {bone}"));
                pose.nodes()[at]
            })
            .collect()
    }

    #[test]
    fn a_reload_while_walking_keeps_the_legs_on_the_walk_clip() {
        let (mut reloading, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let (mut control, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        hold(&mut reloading, &walk_forward(), 40);
        hold(&mut control, &walk_forward(), 40);
        let reload_walking = SearchlightCommand {
            reload: true,
            ..walk_forward()
        };

        let walk = walk_forward();
        let mut arms_differ = false;
        for tick in 0..10 {
            let command = if tick == 0 { &reload_walking } else { &walk };
            reloading.tick(command, DT);
            control.tick(&walk, DT);

            // The legs follow the ground speed, so the reload must leave the clip the
            // control sim plays alone.
            assert_eq!(
                base_clip(&reloading, &model),
                base_clip(&control, &model),
                "tick {tick}"
            );
            let (a, b) = (
                reloading.player_pose().expect("a body"),
                control.player_pose().expect("a body"),
            );
            assert_eq!(leg_nodes(&model, &a), leg_nodes(&model, &b), "tick {tick}");
            arms_differ |= a != b;
        }
        assert!(arms_differ, "the arms played the reload");
        assert_eq!(
            action_of(&reloading, &model)
                .map(|(name, _)| name)
                .as_deref(),
            Some(IN)
        );
    }

    #[test]
    fn sprinting_after_the_remove_leaves_no_magazine_and_the_old_one_stowed() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 5]);

        let before = show(&mut sim, &model, &script);
        let mid_seat = (sim.is_reloading(), action_of(&sim, &model).is_some());
        let cut = show(&mut sim, &model, &[sprinting_now()]);
        let rest = show(&mut sim, &model, &[idle(); 12]);

        assert_eq!(mid_seat, (true, true), "the seat was under way");
        assert!(!sim.is_reloading(), "the reload stopped on the sprint tick");
        assert_eq!(cut[0].action, None, "the hands hold the rifle");
        assert_eq!(sim.rifle().magazine(), None, "the old magazine is out");
        assert!(sim.rifle().is_chambered(), "only the chambered round is in");
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 9))],
            "the old magazine is in the inventory"
        );
        assert_eq!(
            sim.rig().slots(),
            [Some(mag(30, 30))],
            "the spare was never taken"
        );
        assert!(
            before
                .iter()
                .chain(&cut)
                .chain(&rest)
                .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)),
            "the reload never finished"
        );
        assert!(rest.iter().all(|tick| tick.action.is_none()));
    }

    #[test]
    fn sprinting_during_the_charge_cuts_it_and_leaves_the_chamber_empty() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 11]);

        let before = show(&mut sim, &model, &script);
        let cut = show(&mut sim, &model, &[sprinting_now()]);

        assert_eq!(before[11].clip(), Some(CHARGE), "the charge was running");
        assert!(!sim.is_reloading());
        assert_eq!(cut[0].action, None);
        assert_eq!(
            sim.rifle().magazine(),
            Some(&mag(30, 30)),
            "the seat stayed done"
        );
        assert!(!sim.rifle().is_chambered(), "the charge did not finish");
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 0))],
            "the remove stayed done"
        );
    }

    #[test]
    fn firing_mid_reload_with_a_round_chambered_interrupts_and_fires_it() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload(), idle(), pull()];
        script.extend([idle(); 14]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(feedback_ticks(&shown, &Feedback::Fired), [2]);
        assert_eq!(
            shown[2].action, None,
            "the reload clip stopped with the reload"
        );
        assert!(!sim.is_reloading());
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            Vec::<usize>::new()
        );
        assert_eq!(
            sim_rounds(&sim),
            (true, 8),
            "one round spent, the magazine kept"
        );
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
    }

    #[test]
    fn firing_after_the_remove_fires_the_chambered_round_from_a_rifle_with_no_magazine() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 5]);
        script.extend([pull(), idle(), idle(), idle(), pull()]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(feedback_ticks(&shown, &Feedback::Fired), [6]);
        assert_eq!(feedback_ticks(&shown, &Feedback::Dry), [10]);
        assert_eq!(sim.rifle().magazine(), None);
        assert!(!sim.rifle().is_chambered());
        assert!(!sim.is_reloading());
    }

    #[test]
    fn a_pull_during_an_empty_reload_changes_nothing() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([pull(); 12]);
        script.push(idle());

        let shown = show(&mut sim, &model, &script);

        assert!(
            shown[..13].iter().all(|tick| tick.feedback.is_empty()),
            "no shot and no dry click while an empty chamber reloads"
        );
        assert_eq!(shown[12].clip(), Some(CHARGE), "the reload carried on");
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [13]);
        assert_eq!(sim_rounds(&sim), (true, 29));
    }

    #[test]
    fn reloading_a_rifle_with_no_magazine_seats_and_takes_only_the_seat_time() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut cut = vec![reload()];
        cut.extend([idle(); 5]);
        cut.push(sprinting_now());
        show(&mut sim, &model, &cut);
        assert_eq!(
            sim.rifle().magazine(),
            None,
            "the reload was cut after the remove"
        );
        let mut again = vec![reload()];
        again.extend([idle(); 7]);

        let shown = show(&mut sim, &model, &again);

        assert_eq!(shown[0].clip(), Some(IN), "the remove is not played again");
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [6],
            "only the seat's ticks"
        );
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert!(
            shown
                .iter()
                .all(|tick| tick.clip() != Some(OUT) && tick.clip() != Some(CHARGE)),
            "no remove and no charge with a round chambered"
        );
    }

    #[test]
    fn reloading_a_rifle_with_no_magazine_and_an_empty_chamber_seats_then_charges() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut cut = vec![reload()];
        cut.extend([idle(); 5]);
        cut.push(sprinting_now());
        cut.push(pull());
        cut.extend([idle(); 4]);
        show(&mut sim, &model, &cut);
        assert_eq!(
            sim_rounds_or_none(&sim),
            (false, None),
            "no magazine, no round"
        );
        let mut again = vec![reload()];
        again.extend([idle(); 10]);

        let shown = show(&mut sim, &model, &again);

        assert_eq!(shown[0].clip(), Some(IN));
        assert_eq!(shown[7].clip(), Some(CHARGE));
        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [9],
            "the seat and the charge, no remove"
        );
        assert_eq!(sim_rounds(&sim), (true, 29));
    }

    /// Whether a round is chambered and the rounds in the magazine, `None` with no magazine.
    fn sim_rounds_or_none(sim: &SearchlightSim) -> (bool, Option<u32>) {
        (
            sim.rifle().is_chambered(),
            sim.rifle().magazine().map(Magazine::rounds),
        )
    }

    #[test]
    fn a_cut_seat_restarts_and_leaves_the_spare_in_the_rig() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 7]);
        show(&mut sim, &model, &script);
        let mid_seat = action_of(&sim, &model).map(|(name, player)| (name, player.time()));

        show(&mut sim, &model, &[sprinting_now()]);
        let spare_after_the_cut = sim.rig().slots().to_vec();
        let mut again = vec![reload()];
        again.extend([idle(); 7]);
        let shown = show(&mut sim, &model, &again);

        let (name, time) = mid_seat.expect("the seat was playing");
        assert_eq!(name, IN);
        assert!(time > 0.0, "the seat was under way");
        assert_eq!(
            spare_after_the_cut,
            [Some(mag(30, 30))],
            "the spare is back in the rig"
        );
        assert_eq!(shown[0].clip(), Some(IN));
        assert_eq!(
            shown[0].action.as_ref().map(|(_, player)| player.time()),
            Some(0.0),
            "the seat starts from its beginning"
        );
        assert!(!shown[5].finished(&model));
        assert!(
            shown[6].finished(&model),
            "a whole seat's ticks, not what was left"
        );
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [6]);
        assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)));
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(sim.loadout().inventory(), [Item::Magazine(mag(30, 9))]);
    }

    #[test]
    fn an_interrupted_hand_reload_returns_the_staged_magazine_to_the_inventory() {
        for (cut_after, rifle_magazine, inventory) in [
            (3, Some(mag(30, 9)), vec![Item::Magazine(mag(30, 30))]),
            (
                7,
                None,
                vec![Item::Magazine(mag(30, 9)), Item::Magazine(mag(30, 30))],
            ),
        ] {
            let config = {
                let mut config = test_config(rifle_with(10), vec![]);
                config.loadout = config
                    .loadout
                    .with_inventory(vec![Item::Magazine(mag(30, 30))]);
                config
            };
            let (mut sim, model) = staged_sim(config, (5, 5, 3));
            let mut script = vec![hand_reloading(Source::Inventory(0))];
            script.extend(vec![idle(); cut_after]);
            show(&mut sim, &model, &script);
            assert!(
                sim.is_reloading(),
                "cut after {cut_after}: it was under way"
            );

            let cut = show(&mut sim, &model, &[sprinting_now()]);
            let rest = show(&mut sim, &model, &[idle(); 12]);

            assert!(!sim.is_reloading(), "cut after {cut_after}");
            assert_eq!(cut[0].action, None, "cut after {cut_after}");
            assert_eq!(sim.loadout().staged(), None, "cut after {cut_after}");
            assert_eq!(
                sim.loadout().inventory(),
                inventory,
                "cut after {cut_after}"
            );
            assert_eq!(
                sim.rifle().magazine().cloned(),
                rifle_magazine,
                "cut after {cut_after}"
            );
            assert!(
                rest.iter()
                    .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)),
                "cut after {cut_after}"
            );
        }
    }

    #[test]
    fn reload_with_an_empty_rig_still_charges_a_loaded_magazine() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        rifle.fire();
        rifle
            .seat(mag(30, 5))
            .expect("the spare fits the open well");
        let (mut sim, model) = staged_key_sim(rifle, vec![], (4, 6, 3));
        assert_eq!(sim_rounds_or_none(&sim), (false, Some(5)));
        let mut script = vec![reload()];
        script.extend([idle(); 4]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(shown[0].clip(), Some(CHARGE), "only the charge plays");
        assert!(
            shown
                .iter()
                .all(|tick| tick.clip() != Some(OUT) && tick.clip() != Some(IN))
        );
        assert_eq!(feedback_ticks(&shown, &Feedback::ReloadDone), [3]);
        assert_eq!(sim_rounds_or_none(&sim), (true, Some(4)));
    }

    #[test]
    fn a_zero_tick_charge_completes_on_the_tick_the_seat_ends() {
        let (mut sim, model) = staged_key_sim(rifle_with(0), vec![mag(30, 30)], (4, 6, 0));
        let mut script = vec![reload()];
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(
            feedback_ticks(&shown, &Feedback::ReloadDone),
            [10],
            "no extra tick for a charge of no ticks"
        );
        assert_eq!(shown[10].clip(), Some(IN));
        assert!(shown[10].finished(&model));
        assert!(
            shown.iter().all(|tick| tick.clip() != Some(CHARGE)),
            "a stage of no ticks plays no clip"
        );
        assert_eq!(sim_rounds(&sim), (true, 29), "the chamber is loaded");
    }

    #[test]
    fn a_magazine_check_on_a_rifle_with_no_magazine_reports_none() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        let mut sim = arena_sim(rifle, vec![]);

        let ticks = run(&mut sim, &[check()]);

        let [Feedback::MagazineCheck(reading)] = &ticks[0][..] else {
            panic!("one magazine check expected, got {:?}", ticks[0]);
        };
        assert_eq!(*reading, MagazineReading::of(None, true));
        assert_eq!(reading.band(), None);
        assert_eq!(reading.rounds(), None);
        assert!(reading.chambered(), "the chambered round is still reported");
    }

    #[test]
    fn a_spare_taken_out_of_the_rig_mid_seat_stops_the_reload_and_loses_nothing() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 6]);
        script.push(asking(InventoryCommand::Move {
            from: Source::MagazineSlot(0),
            to: Place::Inventory,
        }));
        script.extend([idle(); 12]);

        let shown = show(&mut sim, &model, &script);

        assert_eq!(
            shown[6].clip(),
            Some(IN),
            "the seat was running when the spare left"
        );
        assert!(
            shown
                .iter()
                .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)),
            "no ReloadDone without a magazine to seat"
        );
        assert!(
            !sim.is_reloading(),
            "the reload stopped at the end of the seat"
        );
        assert_eq!(sim.rifle().magazine(), None, "the well stays empty");
        assert!(sim.rifle().is_chambered());
        assert_eq!(sim.rig().slots(), [None]);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 9)), Item::Magazine(mag(30, 30))],
            "the old magazine and the spare are both kept"
        );
    }

    #[test]
    fn a_reload_pressed_while_sprinting_does_not_start() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let sprint_and_reload = SearchlightCommand {
            reload: true,
            ..sprinting_now()
        };
        let mut script = vec![sprint_and_reload, sprinting_now(), sprint_and_reload];
        script.extend([sprinting_now(); 5]);

        let shown = show(&mut sim, &model, &script);

        assert!(!sim.is_reloading());
        assert!(shown.iter().all(|tick| tick.action.is_none()));
        assert!(shown.iter().all(|tick| tick.feedback.is_empty()));
        assert_eq!(sim_rounds(&sim), (true, 9), "the rifle is untouched");
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
        let after = show(
            &mut sim,
            &model,
            &[idle(), idle(), idle(), idle(), idle(), idle()],
        );
        assert!(
            after.iter().all(|tick| tick.action.is_none()),
            "the press did not wait for the sprint to end"
        );
    }

    #[test]
    fn switching_weapon_mid_seat_leaves_the_rifle_without_a_magazine_and_it_resumes_there() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        let mut config = pistol_worn(vec![spare.clone()]);
        config.loadout = Loadout::new(
            a_gun("test_rifle", "test", "half_mag", 15),
            config.loadout.rig().clone(),
        )
        .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
        let mut sim = armed_sim(config);
        let mut script = vec![reload()];
        script.extend([idle(); 6]);
        script.push(switching(WeaponSlot::Sidearm));
        let first = run(&mut sim, &script);

        let old_magazine = a_gun("test_rifle", "test", "half_mag", 15)
            .magazine()
            .cloned()
            .expect("a loaded gun has its magazine");
        let switched = (
            sim.is_reloading(),
            sim.loadout()
                .weapon(WeaponSlot::Primary)
                .map(|rifle| (rifle.magazine().cloned(), rifle.is_chambered())),
            sim.loadout().inventory().to_vec(),
        );
        let mut resume = vec![idle(); 4];
        resume.push(switching(WeaponSlot::Primary));
        resume.extend([idle(); 9]);
        resume.push(reload());
        resume.extend([idle(); 6]);
        let rest = run(&mut sim, &resume);

        assert!(!switched.0, "the switch ended the reload");
        assert_eq!(
            switched.1,
            Some((None, true)),
            "the remove stayed done: no magazine, the chambered round kept"
        );
        assert_eq!(
            switched.2.last(),
            Some(&Item::Magazine(old_magazine)),
            "the old magazine was stowed when the remove ended"
        );
        assert!(first.iter().flatten().all(|fb| *fb != Feedback::ReloadDone));
        assert_eq!(
            ticks_with(&rest, &Feedback::ReloadDone),
            [19],
            "after the draw, a reload seats at once: the seat's 5 ticks only"
        );
        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Primary)
                .and_then(|rifle| rifle.magazine().map(Magazine::item).cloned()),
            Some(ItemId::new("rifle_spare"))
        );
    }

    #[test]
    fn wearing_a_new_rig_mid_reload_stops_the_reload_and_its_clip() {
        for (wear_after, rifle_magazine) in [(2, Some(mag(30, 9))), (6, None)] {
            let config = with_gear_to_wear(
                test_config(rifle_with(10), vec![mag(30, 20)]),
                vec![rig_item("rig_five")],
            );
            let (mut sim, model) = staged_sim(config, (4, 6, 3));
            let mut script = vec![reload()];
            script.extend(vec![idle(); wear_after]);
            show(&mut sim, &model, &script);
            assert!(
                sim.is_reloading(),
                "worn after {wear_after}: it was under way"
            );

            let worn = show(&mut sim, &model, &[wearing(0)]);
            let stopped = !sim.is_reloading();
            let quiet = show(&mut sim, &model, &[idle(); 12]);
            let mut after = vec![pull()];
            after.extend([idle(); 11]);
            let rest = show(&mut sim, &model, &after);

            assert!(
                stopped,
                "worn after {wear_after}: the reload stopped on the wear tick"
            );
            assert!(
                quiet
                    .iter()
                    .all(|tick| tick.feedback.is_empty() && tick.action.is_none()),
                "worn after {wear_after}: nothing finished or played after the wear"
            );
            assert!(!sim.is_reloading(), "worn after {wear_after}");
            assert_eq!(worn[0].action, None, "worn after {wear_after}");
            assert_eq!(
                feedback_ticks(&rest, &Feedback::Fired),
                [0],
                "worn after {wear_after}: the chambered round fires at once"
            );
            assert!(
                rest.iter()
                    .all(|tick| !tick.feedback.contains(&Feedback::ReloadDone)
                        && tick.action.is_none()),
                "worn after {wear_after}"
            );
            assert_eq!(
                sim.rifle().magazine().map(Magazine::item).cloned(),
                rifle_magazine.map(|magazine| magazine.item().clone()),
                "worn after {wear_after}"
            );
        }
    }

    #[test]
    fn two_runs_of_an_interrupted_reload_pose_the_body_the_same_every_tick() {
        let script: Vec<SearchlightCommand> = {
            let mut script = vec![reload()];
            script.extend([idle(); 6]);
            script.push(sprinting_now());
            script.push(reload());
            script.extend([idle(); 10]);
            script
        };
        let (mut first, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let (mut second, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let (mut control, _) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut moved = false;

        for (tick, command) in script.iter().enumerate() {
            first.tick(command, DT);
            second.tick(command, DT);
            control.tick(
                &SearchlightCommand {
                    reload: false,
                    ..*command
                },
                DT,
            );

            let pose = first.player_pose().expect("the first sim has a body");
            assert_eq!(Some(&pose), second.player_pose().as_ref(), "tick {tick}");
            assert_eq!(
                first.player_animator(),
                second.player_animator(),
                "tick {tick}"
            );
            moved |= Some(&pose) != control.player_pose().as_ref();
        }

        assert!(
            moved,
            "the reload clips moved the body from the same inputs with no reload"
        );
    }

    #[test]
    fn a_death_during_a_hand_reload_drops_the_staged_magazine_and_a_restart_rebuilds_the_kit() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![mag(30, 20)],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let start = sim.loadout().clone();
        run(&mut sim, &[hand_reloading(Source::Inventory(0)), idle()]);
        assert!(sim.loadout().staged().is_some(), "the reload had begun");

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&restart_now(), DT);
        let ticks = run(&mut sim, &[idle(); 12]);

        assert_eq!(sim.loadout(), &start);
        assert!(
            ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone),
            "{ticks:?}"
        );
    }

    #[test]
    fn a_hand_reload_begun_in_a_cooldown_blocks_pulls_until_it_ends_and_leaves_no_cooldown() {
        for cooldown_ticks in [3, 30] {
            let mut config = test_config(rifle_with(1), vec![]);
            config.cooldown_ticks = cooldown_ticks;
            config.loadout = config
                .loadout
                .with_inventory(vec![Item::Magazine(mag(30, 30))]);
            let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
            let mut script = vec![pull(), hand_reloading(Source::Inventory(0))];
            script.extend([pull(); 9]);
            script.push(pull());
            script.push(pull());

            let ticks = run(&mut sim, &script);

            for (i, fb) in ticks.iter().enumerate().take(11).skip(1) {
                assert!(
                    !fb.contains(&Feedback::Fired) && !fb.contains(&Feedback::Dry),
                    "cooldown {cooldown_ticks}: tick {i} acted during the reload: {fb:?}"
                );
            }
            assert_eq!(ticks[0], [Feedback::Fired]);
            assert_eq!(ticks[11], [Feedback::ReloadDone, Feedback::Fired]);
            assert_eq!(
                ticks[12],
                [],
                "the ordinary cooldown still applies after a shot"
            );
        }
    }

    #[test]
    fn a_sprint_cut_reload_leaves_the_last_shots_cooldown_running() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 6;
        let (mut sim, _) = staged_sim(config, (4, 6, 3));
        let sprint_and_pull = SearchlightCommand {
            fire: true,
            ..sprinting_now()
        };
        let mut script = vec![pull(), reload(), sprint_and_pull];
        script.extend([pull(); 5]);

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [0, 6], "the 6-tick cooldown is not cut");
    }

    #[test]
    fn a_rig_swap_cut_reload_leaves_the_last_shots_cooldown_running() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 6;
        config.remove_ticks = 4;
        config.seat_ticks = 6;
        config.charge_ticks = 3;
        let config = with_gear_to_wear(config, vec![rig_item("rig_five")]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut script = vec![pull(), reload(), wearing(0)];
        script.extend([pull(); 5]);

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [0, 6], "the 6-tick cooldown is not cut");
    }

    #[test]
    fn a_reload_of_no_ticks_begun_in_a_cooldown_leaves_the_cooldown_running() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 6;
        let (mut sim, _) = staged_sim(config, (0, 0, 0));
        let mut script = vec![pull(), reload()];
        script.extend([pull(); 6]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[1], [Feedback::ReloadDone]);
        assert_eq!(fired_on(&ticks), [0, 6]);
    }

    #[test]
    fn a_hand_reload_the_weapon_has_no_use_for_changes_the_inventory_not_at_all() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        rifle.fire();
        rifle.seat(mag(30, 5)).expect("the well is open");
        let inventory = vec![Item::Magazine(mag(30, 30)), rag()];
        let mut sim = hand_reload_sim(rifle, vec![], inventory.clone(), (10, 4));

        run(&mut sim, &[hand_reloading(Source::Inventory(0))]);

        assert!(!sim.is_reloading());
        assert_eq!(sim.loadout().inventory(), inventory.as_slice());
        assert_eq!(sim.loadout().staged(), None);
    }

    #[test]
    fn a_pull_that_cuts_a_key_reload_still_waits_out_the_last_shots_cooldown() {
        let mut config = test_config(rifle_with(10), vec![mag(30, 30)]);
        config.cooldown_ticks = 3;
        let (mut sim, _) = staged_sim(config, (4, 6, 3));

        let ticks = run(&mut sim, &[pull(), reload(), pull(), pull()]);

        assert_eq!(ticks[0], [Feedback::Fired]);
        assert_eq!(ticks[2], [], "the cooldown of tick 0's shot still holds");
        assert_eq!(ticks[3], [Feedback::Fired], "it ends on its own tick");
        assert!(!sim.is_reloading(), "the pull cut the reload");
        assert!(
            sim.rifle().magazine().is_some(),
            "the remove never finished"
        );
        assert_eq!(sim.loadout().inventory(), []);
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
    }

    #[test]
    fn a_pull_that_cuts_a_hand_reload_still_waits_out_the_last_shots_cooldown() {
        let mut config = test_config(rifle_with(10), vec![]);
        config.cooldown_ticks = 3;
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 30))]);
        let (mut sim, _) = staged_sim(config, (4, 6, 3));

        let ticks = run(
            &mut sim,
            &[pull(), hand_reloading(Source::Inventory(0)), pull(), pull()],
        );

        assert_eq!(ticks[0], [Feedback::Fired]);
        assert_eq!(ticks[2], [], "the cooldown of tick 0's shot still holds");
        assert_eq!(ticks[3], [Feedback::Fired], "it ends on its own tick");
        assert!(!sim.is_reloading(), "the pull cut the reload");
        assert!(
            sim.rifle().magazine().is_some(),
            "the remove never finished"
        );
        assert_eq!(sim.loadout().staged(), None);
        assert_eq!(
            sim.loadout().inventory(),
            [Item::Magazine(mag(30, 30))],
            "the staged magazine went back"
        );
    }

    #[test]
    fn sprinting_on_the_tick_the_remove_would_end_cuts_it() {
        let (mut sim, model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 6, 3));
        let mut script = vec![reload()];
        script.extend([idle(); 3]);

        let before = show(&mut sim, &model, &script);
        let cut = show(&mut sim, &model, &[sprinting_now()]);

        assert_eq!(before[3].clip(), Some(OUT), "the remove was running");
        assert!(!sim.is_reloading());
        assert_eq!(cut[0].action, None, "no clip plays");
        assert!(sim.rifle().magazine().is_some(), "nothing was taken out");
        assert_eq!(sim.loadout().inventory(), []);
        assert_eq!(sim.rig().slots(), [Some(mag(30, 30))]);
    }

    #[test]
    fn a_key_reload_over_carry_capacity_still_stows_the_spent_magazine_last() {
        let config =
            crate::test_support::carrying(test_config(rifle_with(10), vec![mag(30, 30)]), 60.0);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        let mut script = vec![reload()];
        script.extend([idle(); 10]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks[10], [Feedback::ReloadDone]);
        assert_eq!(
            sim.loadout().inventory(),
            [
                Item::Other(Piece::new(ItemId::new("ballast"))),
                Item::Magazine(mag(30, 9))
            ]
        );
    }

    #[test]
    fn a_hand_reload_while_loading_ends_the_load_then_begins() {
        // The first case hand-reloads the magazine being loaded; the second another one.
        for (loaded, staged_rounds) in [(0, 1), (1, 0)] {
            let mut sim = loading_sim(
                rifle_with(10),
                vec![],
                vec![
                    Item::Magazine(mag(30, 0)),
                    Item::Magazine(mag(30, 0)),
                    ammo_box("test_round", 10),
                ],
            );
            sim.tick(&loading(Source::Inventory(loaded), 2), DT);
            idle_for(&mut sim, L);
            assert_eq!(boxed_in(&sim, 2), Some(9), "one round went in");

            sim.tick(&hand_reloading(Source::Inventory(0)), DT);
            let after = (
                sim.loading(),
                sim.loadout().staged().map(Magazine::rounds),
                boxed_in(&sim, 1),
            );
            idle_for(&mut sim, 3 * L);

            let label = format!("loading magazine {loaded}");
            assert_eq!(after, (None, Some(staged_rounds), Some(9)), "{label}");
            assert_eq!(
                boxed_in(&sim, 1),
                Some(9),
                "{label}: no round went in later"
            );
            assert_eq!(
                sim.loadout().staged().map(Magazine::rounds),
                Some(staged_rounds)
            );
        }
    }

    #[test]
    fn a_hand_reload_while_looting_is_refused() {
        let mut config = loot_config(two_magazines());
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Magazine(mag(30, 30))]);
        let mut sim = looting_sim(config);
        let before = sim.loadout().clone();

        sim.tick(&hand_reloading(Source::Inventory(0)), DT);
        let refused = (sim.loadout().clone(), sim.looting());
        sim.tick(&asking(InventoryCommand::Close), DT);
        sim.tick(&hand_reloading(Source::Inventory(0)), DT);

        assert_eq!(refused, (before, Some(0)));
        assert_eq!(
            sim.loadout().staged(),
            Some(&mag(30, 30)),
            "on the gear screen it begins"
        );
    }

    #[test]
    fn a_hand_reload_after_the_player_died_stages_nothing() {
        let mut sim = hand_reload_sim(
            rifle_with(10),
            vec![],
            vec![Item::Magazine(mag(30, 30))],
            (10, 4),
        );
        let before = sim.loadout().clone();

        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.tick(&hand_reloading(Source::Inventory(0)), DT);
        let ticks = run(&mut sim, &[idle(); 12]);

        assert!(sim.player_body().is_dead());
        assert_eq!(sim.loadout(), &before);
        assert!(ticks.iter().flatten().all(|fb| *fb != Feedback::ReloadDone));
    }

    #[test]
    fn a_put_in_a_slot_on_the_magazine_being_loaded_ends_the_load_and_keeps_its_rounds() {
        let mut config = crate::test_support::with_round_defs(test_config(rifle_with(5), vec![]));
        config.loadout = Loadout::new(
            rifle_with(5),
            Rig::new(ItemId::new("test_rig"), &crate::test_support::rig_spec(1)),
        )
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        sim.tick(&loading(Source::Inventory(0), 1), DT);
        idle_for(&mut sim, L);
        assert_eq!(sim.loading(), Some(Source::Inventory(0)));

        sim.tick(
            &asking(InventoryCommand::Move {
                from: Source::Inventory(0),
                to: Place::MagazineSlots,
            }),
            DT,
        );
        let ended = sim.loading();
        idle_for(&mut sim, 3 * L);

        assert_eq!(ended, None);
        assert_eq!(sim.loading(), None);
        assert_eq!(sim.rig().slots(), [Some(mag(30, 1))]);
        assert_eq!(
            boxed_in(&sim, 0),
            Some(9),
            "no round went in after the move"
        );
    }

    #[test]
    fn a_hand_reload_with_an_empty_magazine_is_allowed_and_leaves_the_chamber_as_it_was() {
        let cases = [
            (rifle_with(10), 10, (true, 0)),
            (rifle_with(0), 14, (false, 0)),
        ];
        for (rifle, done_at, expected) in cases {
            let chambered = rifle.is_chambered();
            let mut sim = hand_reload_sim(rifle, vec![], vec![Item::Magazine(mag(30, 0))], (10, 4));
            let mut script = vec![hand_reloading(Source::Inventory(0))];
            script.extend([idle(); 14]);

            let ticks = run(&mut sim, &script);

            assert!(
                ticks[..done_at].iter().all(Vec::is_empty),
                "chambered {chambered}: {ticks:?}"
            );
            assert_eq!(
                ticks[done_at],
                [Feedback::ReloadDone],
                "chambered {chambered}"
            );
            assert_eq!(
                sim.rifle().magazine(),
                Some(&mag(30, 0)),
                "chambered {chambered}"
            );
            assert_eq!(sim_rounds(&sim), expected, "chambered {chambered}");
        }
    }

    #[test]
    fn a_refused_wear_mid_hand_reload_changes_nothing_and_the_reload_finishes() {
        let inventory = || {
            vec![
                Item::Other(Piece::new(ItemId::new("bandage"))),
                rig_item("rig_five"),
                Item::Magazine(mag(30, 30)),
            ]
        };
        for from in [0, 5] {
            let mut control = sim_wearing(vec![], inventory());
            let mut sim = sim_wearing(vec![], inventory());
            let mut wear_script = vec![hand_reloading(Source::Inventory(2)), idle(), wearing(from)];
            wear_script.extend([idle(); 8]);
            let mut control_script = vec![hand_reloading(Source::Inventory(2)), idle(), idle()];
            control_script.extend([idle(); 8]);

            let ticks = run(&mut sim, &wear_script);
            run(&mut control, &control_script);

            assert!(ticks[..10].iter().all(Vec::is_empty), "{from}: {ticks:?}");
            assert_eq!(ticks[10], [Feedback::ReloadDone], "{from}");
            assert_eq!(sim.rifle().magazine(), Some(&mag(30, 30)), "{from}");
            assert_eq!(sim.loadout(), control.loadout(), "{from}");
            assert_eq!(
                sim.loadout().inventory(),
                [
                    Item::Other(Piece::new(ItemId::new("bandage"))),
                    rig_item("rig_five"),
                    Item::Magazine(mag(30, 9))
                ],
                "{from}"
            );
        }
    }

    use crate::test_support::{named, round_def};

    /// A magazine of `item` for `well` and `caliber` holding `rounds` of `test_round`, 30 deep, in
    /// a `test` slot.
    fn a_magazine(item: &str, well: &str, caliber: &str, rounds: u32) -> Magazine {
        let spec = MagazineSpec {
            well: MagazineWell::new(well),
            caliber: Caliber::new(caliber),
            slot: SlotKind::new("test"),
            capacity: 30,
        };
        Magazine::filled(ItemId::new(item), &spec, &ItemId::new("test_round"), rounds)
            .expect("the rounds fit the magazine")
    }

    /// The weapon `item` for `well`, loaded from a `test`-caliber magazine `magazine` holding
    /// `rounds`.
    fn a_gun(item: &str, well: &str, magazine: &str, rounds: u32) -> Firearm {
        Firearm::loaded(
            MagazineWell::new(well),
            a_magazine(magazine, well, "test", rounds),
        )
        .expect("the magazine is of the gun's well")
        .with_item(ItemId::new(item))
    }

    /// A weapon definition: `(cooldown, reload, charge, draw)` ticks, a barrel of `factor` and a
    /// muzzle `forward` metres ahead of the eye, on the eye's axis.
    fn a_def(
        well: &str,
        slot: WeaponSlotKind,
        (cooldown_ticks, reload_ticks, charge_ticks, draw_ticks): (u32, u32, u32, u32),
        factor: f32,
        forward: f32,
    ) -> FirearmDef {
        FirearmDef {
            slot,
            draw_ticks,
            one_handed: false,
            well: MagazineWell::new(well),
            fire: FireBehaviour::SemiAuto,
            cooldown_ticks,
            remove_ticks: reload_ticks / 2,
            seat_ticks: reload_ticks - reload_ticks / 2,
            charge_ticks,
            check_ticks: crate::test_support::TEST_CHECK_TICKS,
            check_look_at: crate::test_support::test_look_at(),
            muzzle_velocity_factor: VelocityFactor::try_from(factor).expect("a valid factor"),
            muzzle: MuzzleOffset::new(0.0, 0.0, forward).expect("a muzzle in range"),
        }
    }

    /// Weapon switching tuning with the rifle held and alone on the player: the rifle (draw 9,
    /// cooldown 3, reload 10), a pistol item (sidearm: draw 4, cooldown 2, reload 6, barrel 0.5,
    /// muzzle 0.4 m ahead) and an SMG item (long gun: draw 5, cooldown 2, reload 8) defined, with
    /// `spares` on the rig.
    fn armed_config(spares: Vec<Magazine>) -> SimConfig {
        let mut config = test_config(a_gun("test_rifle", "test", "rifle_mag", 10), spares);
        config.weapons = BTreeMap::from([
            (
                ItemId::new("test_rifle"),
                a_def("test", WeaponSlotKind::LongGun, (3, 10, 0, 9), 1.0, 0.87),
            ),
            (
                ItemId::new("test_pistol"),
                a_def(
                    "test_pistol",
                    WeaponSlotKind::Sidearm,
                    (2, 6, 0, 4),
                    0.5,
                    0.4,
                ),
            ),
            (
                ItemId::new("test_smg"),
                a_def("test_smg", WeaponSlotKind::LongGun, (2, 8, 0, 5), 1.0, 0.87),
            ),
        ]);
        for name in [
            "test_pistol",
            "test_smg",
            "rifle_mag",
            "half_mag",
            "rifle_spare",
            "pistol_mag",
            "pistol_spare",
            "smg_mag",
        ] {
            config
                .carry
                .items
                .insert(ItemId::new(name), named(name, weighing(0.0)));
        }
        config
            .carry
            .items
            .insert(ItemId::new("round_pistol"), round_def("test_9mm", 30));
        config
    }

    /// [`armed_config`] with a pistol of 5 rounds worn in the sidearm slot.
    fn pistol_worn(spares: Vec<Magazine>) -> SimConfig {
        let mut config = armed_config(spares);
        config.loadout =
            config
                .loadout
                .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
        config
    }

    /// [`armed_config`] with the pistol (5 rounds) in hand and nothing else worn.
    fn pistol_in_hand(spares: Vec<Magazine>) -> SimConfig {
        let mut config = armed_config(spares);
        config.loadout = Loadout::holding(
            WeaponSlot::Sidearm,
            a_gun("test_pistol", "test_pistol", "pistol_mag", 5),
            config.loadout.rig().clone(),
        );
        config
    }

    fn armed_sim(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    fn switching(slot: WeaponSlot) -> SearchlightCommand {
        SearchlightCommand {
            switch: Some(slot),
            ..SearchlightCommand::default()
        }
    }

    fn rounds_of(sim: &SearchlightSim, slot: WeaponSlot) -> u32 {
        sim.loadout()
            .weapon(slot)
            .unwrap_or_else(|| panic!("nothing in the {slot:?} slot"))
            .magazine()
            .unwrap()
            .rounds()
    }

    fn ticks_with(ticks: &[Vec<Feedback>], wanted: &Feedback) -> Vec<usize> {
        ticks
            .iter()
            .enumerate()
            .filter(|(_, feedback)| feedback.contains(wanted))
            .map(|(tick, _)| tick)
            .collect()
    }

    /// [`armed_config`] with the SMG (cooldown 2, reload 8, draw 5) in hand with `rounds`, firing
    /// as `fire`.
    fn smg_in_hand(rounds: u32, fire: FireBehaviour, spares: Vec<Magazine>) -> SimConfig {
        let mut config = armed_config(spares);
        config.loadout = Loadout::new(
            a_gun("test_smg", "test_smg", "smg_mag", rounds),
            config.loadout.rig().clone(),
        );
        config
            .weapons
            .get_mut(&ItemId::new("test_smg"))
            .expect("the SMG is defined")
            .fire = fire;
        config
    }

    /// A command with the fire input down, a press only when `pressed`.
    fn trigger(pressed: bool) -> SearchlightCommand {
        SearchlightCommand {
            fire: pressed,
            fire_held: true,
            ..SearchlightCommand::default()
        }
    }

    /// The trigger pressed on the first of `ticks` ticks and held on the rest.
    fn trigger_held_for(ticks: usize) -> Vec<SearchlightCommand> {
        (0..ticks).map(|tick| trigger(tick == 0)).collect()
    }

    #[test]
    fn holding_the_trigger_on_a_full_auto_weapon_fires_once_per_cooldown() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));

        let ticks = run(&mut sim, &trigger_held_for(10));

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [0, 2, 4, 6, 8],
            "5 cooldowns of 2 ticks fire 5 rounds"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Primary),
            4,
            "10 loaded is 9 in the magazine and 1 chambered; 5 shots leave 4"
        );
    }

    #[test]
    fn holding_the_trigger_on_a_semi_auto_weapon_fires_once() {
        let configs = [
            ("the rifle", armed_config(vec![])),
            (
                "an SMG set to semi-auto",
                smg_in_hand(10, FireBehaviour::SemiAuto, vec![]),
            ),
        ];

        for (who, config) in configs {
            let mut sim = armed_sim(config);

            let ticks = run(&mut sim, &trigger_held_for(15));

            assert_eq!(
                ticks_with(&ticks, &Feedback::Fired),
                [0],
                "{who}: 5 cooldowns held still fire one round"
            );
            assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 8, "{who}");
        }
    }

    #[test]
    fn holding_the_trigger_on_a_full_auto_weapon_fires_once_per_cooldown_under_simple() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
        let script: Vec<_> = trigger_held_for(10)
            .into_iter()
            .map(|command| SearchlightCommand {
                simple: true,
                ..command
            })
            .collect();

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2, 4, 6, 8]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 4);
    }

    #[test]
    fn a_press_that_is_also_held_fires_one_round_on_a_full_auto_weapon() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));

        let ticks = run(&mut sim, &trigger_held_for(1));

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 8);
    }

    #[test]
    fn a_full_auto_weapon_with_no_cooldown_fires_every_tick_until_dry_and_clicks_once() {
        let mut config = smg_in_hand(3, FireBehaviour::FullAuto, vec![]);
        config
            .weapons
            .get_mut(&ItemId::new("test_smg"))
            .expect("the SMG is defined")
            .cooldown_ticks = 0;
        let mut sim = armed_sim(config);

        let ticks = run(&mut sim, &trigger_held_for(8));

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 1, 2]);
        assert_eq!(ticks_with(&ticks, &Feedback::Dry), [3]);
    }

    #[test]
    fn a_trigger_held_through_a_switch_to_a_full_auto_weapon_fires_when_the_draw_ends() {
        let mut sim = armed_sim(pistol_worn_with_smg());
        let mut script = vec![trigger(true)];
        script.push(SearchlightCommand {
            fire_held: true,
            ..switching(WeaponSlot::Sidearm)
        });
        script.extend((0..6).map(|_| trigger(false)));

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [0, 6],
            "the rifle fires on the press, nothing during the 5-tick draw, the SMG as it ends"
        );
        assert_eq!(ticks[6], [Feedback::Drawn, Feedback::Fired]);
    }

    #[test]
    fn releasing_the_trigger_stops_full_auto_fire() {
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![]));
        let mut script = trigger_held_for(3);
        script.extend([idle(); 6]);

        let ticks = run(&mut sim, &script);

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2]);
    }

    #[test]
    fn a_new_press_on_an_empty_full_auto_weapon_reports_dry_once_more() {
        let mut sim = armed_sim(smg_in_hand(3, FireBehaviour::FullAuto, vec![]));
        let mut script = trigger_held_for(8);
        script.extend([idle(); 2]);
        script.extend(trigger_held_for(4));

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Dry),
            [6, 10],
            "one click per press: {ticks:?}"
        );
    }

    #[test]
    fn full_auto_with_three_rounds_fires_three_and_reports_dry_once() {
        let mut sim = armed_sim(smg_in_hand(3, FireBehaviour::FullAuto, vec![]));

        let ticks = run(&mut sim, &trigger_held_for(10));

        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [0, 2, 4]);
        assert_eq!(
            ticks_with(&ticks, &Feedback::Dry),
            [6],
            "a held trigger on an empty gun clicks once, on the first ready tick: {ticks:?}"
        );
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 0);
    }

    #[test]
    fn held_fire_during_a_reload_or_draw_fires_nothing() {
        let spare = a_magazine("smg_mag", "test_smg", "test", 30);
        let mut sim = armed_sim(smg_in_hand(0, FireBehaviour::FullAuto, vec![spare]));
        let mut script = vec![reload()];
        script.extend(trigger_held_for(9));

        let ticks = run(&mut sim, &script);

        assert!(
            ticks[..8].iter().all(Vec::is_empty),
            "no round and no dry click while reloading: {ticks:?}"
        );
        assert_eq!(
            ticks[8],
            [Feedback::ReloadDone, Feedback::Fired],
            "the held trigger fires on the tick the 8-tick reload completes"
        );
        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [8]);
    }

    #[test]
    fn held_fire_with_a_round_chambered_cuts_a_reload_and_keeps_firing_at_the_cooldown_rate() {
        let spare = a_magazine("smg_mag", "test_smg", "test", 30);
        let mut sim = armed_sim(smg_in_hand(10, FireBehaviour::FullAuto, vec![spare]));
        let mut script = vec![reload()];
        script.extend((0..8).map(|_| trigger(false)));

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Fired),
            [1, 3, 5, 7],
            "the first held tick cuts the reload, then one round per 2-tick cooldown"
        );
        assert_eq!(
            ticks_with(&ticks, &Feedback::ReloadDone),
            Vec::<usize>::new()
        );
        assert!(!sim.is_reloading(), "no reload resumed by itself");
        assert!(
            sim.rifle().magazine().is_some(),
            "the remove stage never finished"
        );
    }

    #[test]
    fn held_fire_during_a_draw_fires_only_when_the_draw_ends() {
        let mut sim = armed_sim(pistol_worn_with_smg());
        let mut script = vec![SearchlightCommand {
            fire_held: true,
            ..switching(WeaponSlot::Sidearm)
        }];
        script.extend((0..6).map(|_| trigger(false)));

        let ticks = run(&mut sim, &script);

        assert!(
            ticks[..5].iter().all(Vec::is_empty),
            "no round and no dry click while drawing: {ticks:?}"
        );
        assert_eq!(
            ticks[5],
            [Feedback::Drawn, Feedback::Fired],
            "the held trigger fires on the tick the 5-tick draw ends"
        );
        assert_eq!(ticks_with(&ticks, &Feedback::Fired), [5]);
    }

    /// [`armed_config`] with a full-auto SMG of 10 rounds worn in the sidearm slot.
    fn pistol_worn_with_smg() -> SimConfig {
        let mut config = armed_config(vec![]);
        config.loadout = config
            .loadout
            .with_sidearm(a_gun("test_smg", "test_smg", "smg_mag", 10));
        config
            .weapons
            .get_mut(&ItemId::new("test_smg"))
            .expect("the SMG is defined")
            .fire = FireBehaviour::FullAuto;
        config
    }

    #[test]
    fn switching_to_the_sidearm_holds_the_pistol_after_its_draw_time_and_it_fires_next() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![switching(WeaponSlot::Sidearm)];
        script.extend([idle(); 3]);
        script.push(pull());

        sim.tick(&script[0], DT);
        let held_at_the_press = sim.loadout().held_slot();
        sim.drain_feedback();
        let rest = run(&mut sim, &script[1..]);

        assert_eq!(
            held_at_the_press,
            WeaponSlot::Sidearm,
            "the pistol is in hand as the switch starts"
        );
        assert!(rest[..3].iter().all(Vec::is_empty), "{rest:?}");
        assert_eq!(rest[3], [Feedback::Drawn, Feedback::Fired]);
        assert_eq!(sim.loadout().held_slot(), WeaponSlot::Sidearm);
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 3, "the pistol fired");
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9, "the rifle did not");
    }

    #[test]
    fn a_pull_during_the_draw_fires_nothing() {
        let mut sim = armed_sim(pistol_worn(vec![]));

        let ticks = run(
            &mut sim,
            &[
                switching(WeaponSlot::Sidearm),
                pull(),
                pull(),
                pull(),
                idle(),
            ],
        );

        assert!(
            ticks[..4].iter().all(Vec::is_empty),
            "no round and no dry click while drawing: {ticks:?}"
        );
        assert_eq!(ticks[4], [Feedback::Drawn]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 4);
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9);
    }

    #[test]
    fn a_reload_during_the_draw_starts_nothing() {
        let spares = vec![
            a_magazine("rifle_spare", "test", "test", 30),
            a_magazine("pistol_spare", "test_pistol", "test", 15),
        ];
        let mut sim = armed_sim(pistol_worn(spares.clone()));

        let ticks = run(
            &mut sim,
            &[switching(WeaponSlot::Sidearm), reload(), idle()],
        );
        let busy = sim.is_reloading();
        let settled = run(&mut sim, &[idle(); 20]);

        assert!(!busy, "no reload starts mid-draw");
        assert!(ticks.iter().flatten().all(|fb| *fb != Feedback::Dry));
        assert!(
            !settled
                .iter()
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "{settled:?}"
        );
        assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), spares);
    }

    #[test]
    fn the_reload_view_counts_each_stage_from_zero_and_ends_with_the_reload() {
        let (mut sim, _model) = staged_key_sim(rifle_with(10), vec![mag(30, 30)], (4, 3, 2));
        let mut views = vec![sim.reload_view()];
        let mut script = vec![reload()];
        script.extend([idle(); 7]);

        for command in &script {
            sim.tick(command, DT);
            views.push(sim.reload_view());
        }

        let view = |stage, elapsed, ticks| {
            Some(crate::fp_body::ReloadView {
                stage,
                elapsed,
                ticks,
            })
        };
        assert_eq!(
            views,
            [
                None,
                view(Stage::Remove, 0, 4),
                view(Stage::Remove, 1, 4),
                view(Stage::Remove, 2, 4),
                view(Stage::Remove, 3, 4),
                view(Stage::Seat, 0, 3),
                view(Stage::Seat, 1, 3),
                view(Stage::Seat, 2, 3),
                None,
            ]
        );
    }

    #[test]
    fn the_reload_view_is_none_while_the_weapon_is_drawn() {
        let mut sim = armed_sim(pistol_worn(vec![]));

        sim.tick(&switching(WeaponSlot::Sidearm), DT);

        assert!(sim.is_drawing());
        assert_eq!(sim.reload_view(), None);
    }

    #[test]
    fn the_draw_takes_the_drawn_weapons_own_ticks() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![switching(WeaponSlot::Sidearm)];
        script.extend([idle(); 4]);
        script.push(switching(WeaponSlot::Primary));
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [4, 14],
            "the pistol takes 4 ticks, the rifle 9 from tick 5"
        );
        assert_eq!(sim.loadout().held_slot(), WeaponSlot::Primary);
    }

    #[test]
    fn a_switch_mid_reload_leaves_the_old_magazine_in_the_rifle() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        let mut config = pistol_worn(vec![spare.clone()]);
        config.loadout = Loadout::new(
            a_gun("test_rifle", "test", "half_mag", 15),
            config.loadout.rig().clone(),
        )
        .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 5));
        let mut sim = armed_sim(config);

        let ticks = run(
            &mut sim,
            &[reload(), idle(), idle(), switching(WeaponSlot::Sidearm)],
        );
        let mid = sim.is_reloading();
        let rest = run(&mut sim, &[idle(); 20]);

        assert!(!mid, "the switch ended the reload");
        assert!(
            !ticks
                .iter()
                .chain(&rest)
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "no magazine was seated"
        );
        let rifle = sim
            .loadout()
            .weapon(WeaponSlot::Primary)
            .expect("the rifle is still worn");
        assert_eq!(rifle.magazine().unwrap().item(), &ItemId::new("half_mag"));
        assert_eq!(rifle.magazine().unwrap().rounds(), 14);
        assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), [spare]);
        assert_eq!(sim.loadout().inventory(), []);
    }

    #[test]
    fn a_switch_mid_hand_reload_returns_a_hand_reloads_magazine_to_the_inventory() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        let mut config = pistol_worn(vec![]);
        config.loadout = config
            .loadout
            .with_inventory(vec![rag(), Item::Magazine(spare.clone())]);
        let mut sim = armed_sim(config);

        let ticks = run(
            &mut sim,
            &[
                asking(InventoryCommand::HandReload {
                    from: Source::Inventory(1),
                }),
                idle(),
                switching(WeaponSlot::Sidearm),
            ],
        );
        let mid = (sim.is_reloading(), sim.loadout().staged().cloned());
        let rest = run(&mut sim, &[idle(); 20]);

        assert_eq!(mid, (false, None), "nothing is in hand or being seated");
        assert!(
            !ticks
                .iter()
                .chain(&rest)
                .flatten()
                .any(|fb| *fb == Feedback::ReloadDone),
            "no magazine was seated"
        );
        assert_eq!(
            sim.loadout().inventory(),
            [rag(), Item::Magazine(spare)],
            "the staged magazine is back at the end of the inventory"
        );
        assert_eq!(rounds_of(&sim, WeaponSlot::Primary), 9);
    }

    #[test]
    fn the_pistol_reloads_and_cools_on_its_own_numbers() {
        let spare = a_magazine("pistol_spare", "test_pistol", "test", 15);
        let mut cooling = armed_sim(pistol_in_hand(vec![]));
        let mut reloading = armed_sim(pistol_in_hand(vec![spare]));

        let shots = run(&mut cooling, &[pull(); 6]);
        let mut script = vec![reload()];
        script.extend([idle(); 5]);
        script.push(pull());
        let reloaded = run(&mut reloading, &script);

        assert_eq!(
            fired_on(&shots),
            [0, 2, 4],
            "a 2-tick cooldown, not the rifle's 3"
        );
        assert_eq!(
            reloaded[6],
            [Feedback::ReloadDone, Feedback::Fired],
            "a 6-tick reload, not the rifle's 10: {reloaded:?}"
        );
        assert!(reloaded[..6].iter().all(Vec::is_empty), "{reloaded:?}");
    }

    /// The first round in the air after one pull by `config`'s player, and where the eye was.
    fn first_round_of(config: SimConfig) -> (RoundInFlight, Vec3) {
        let mut sim = armed_sim(config);
        sim.tick(&pull(), DT);
        let round = sim
            .rounds_in_flight()
            .first()
            .cloned()
            .expect("one pull sends one round");
        (round, sim.player_eye())
    }

    #[test]
    fn the_pistol_shot_uses_its_own_muzzle_velocity_factor_and_muzzle() {
        let (rifle, rifle_eye) = first_round_of(armed_config(vec![]));
        let (pistol, pistol_eye) = first_round_of(pistol_in_hand(vec![]));

        let speeds = (
            rifle.flight.velocity.length(),
            pistol.flight.velocity.length(),
        );
        let ahead = (
            rifle.flight.position.z - rifle_eye.z,
            pistol.flight.position.z - pistol_eye.z,
        );

        assert!((speeds.0 - 940.0).abs() < 0.5, "{speeds:?}");
        assert!((speeds.1 - 470.0).abs() < 0.5, "the 0.5 barrel: {speeds:?}");
        assert!((ahead.0 - 0.87).abs() < 0.02, "{ahead:?}");
        assert!(
            (ahead.1 - 0.4).abs() < 0.02,
            "the pistol's muzzle: {ahead:?}"
        );
    }

    #[test]
    fn pistol_rounds_load_both_magazines() {
        let mut config = armed_config(vec![]);
        let twelve_deep = |item: &str, well: &str| {
            let spec = MagazineSpec {
                well: MagazineWell::new(well),
                caliber: Caliber::new("test_9mm"),
                slot: SlotKind::new("test"),
                capacity: 12,
            };
            Item::Magazine(
                Magazine::filled(ItemId::new(item), &spec, &ItemId::new("round_pistol"), 0)
                    .expect("an empty magazine"),
            )
        };
        config.loadout = config.loadout.with_inventory(vec![
            twelve_deep("pistol_mag", "test_pistol"),
            twelve_deep("smg_mag", "test_smg"),
            ammo_box("round_pistol", 20),
        ]);
        let mut sim = armed_sim(config);

        sim.tick(&loading(Source::Inventory(0), 2), DT);
        idle_for(&mut sim, 20 * L);
        sim.tick(&loading(Source::Inventory(1), 2), DT);
        idle_for(&mut sim, 20 * L);

        let loaded = |index: usize| {
            let magazine = magazine_at(&sim, index);
            (
                magazine.rounds(),
                magazine
                    .round_items()
                    .iter()
                    .all(|round| *round == ItemId::new("round_pistol")),
            )
        };
        let (pistol, smg) = (loaded(0), loaded(1));
        assert!(
            pistol.0 > 0 && smg.0 > 0,
            "both magazines took rounds: {pistol:?} {smg:?}"
        );
        assert!(pistol.1 && smg.1, "only pistol rounds went in");
        assert_eq!(
            pistol.0 + smg.0 + boxed_in(&sim, 2).unwrap_or(0),
            20,
            "every round of the box is in a magazine or still in the box"
        );
    }

    #[test]
    fn an_equip_command_on_the_gear_screen_puts_the_pack_weapon_in_its_free_slot() {
        let mut config = armed_config(vec![]);
        config.loadout = config.loadout.with_inventory(vec![
            rag(),
            Item::Weapon(a_gun("test_pistol", "test_pistol", "pistol_mag", 5)),
        ]);
        let mut sim = armed_sim(config);

        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::Inventory(1),
            }),
            DT,
        );

        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Sidearm)
                .and_then(Firearm::item),
            Some(&ItemId::new("test_pistol"))
        );
        assert_eq!(sim.loadout().inventory(), [rag()]);
        assert_eq!(
            sim.loadout().held_slot(),
            WeaponSlot::Primary,
            "equipping does not change what is in hand"
        );
    }

    #[test]
    fn an_equip_command_from_an_open_body_takes_its_weapon_into_a_free_slot() {
        let mut config = armed_config(vec![]);
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        config.enemy_remains = Remains {
            carried: vec![
                rag(),
                Item::Weapon(a_gun("test_smg", "test_smg", "smg_mag", 0)),
            ],
            ..Remains::default()
        };
        let mut sim = looting_sim(config);

        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::BodyCarried(1),
            }),
            DT,
        );

        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Secondary)
                .and_then(Firearm::item),
            Some(&ItemId::new("test_smg"))
        );
        assert_eq!(sim.bodies()[&0].remains.carried, [rag()]);
    }

    #[test]
    fn a_refused_switch_cancels_no_reload_starts_no_draw_and_blocks_no_fire() {
        let spare = a_magazine("rifle_spare", "test", "test", 30);
        for refused in [WeaponSlot::Secondary, WeaponSlot::Primary] {
            let mut sim = armed_sim(pistol_worn(vec![spare.clone()]));

            let ticks = run(&mut sim, &[reload(), idle(), switching(refused)]);
            let rest = run(&mut sim, &[idle(); 12]);

            assert!(
                ticks
                    .iter()
                    .chain(&rest)
                    .flatten()
                    .any(|fb| *fb == Feedback::ReloadDone),
                "{refused:?}: the reload ran to its end"
            );
            assert!(
                ticks
                    .iter()
                    .chain(&rest)
                    .flatten()
                    .all(|fb| *fb != Feedback::Drawn),
                "{refused:?}: no draw started"
            );
            assert_eq!(sim.loadout().held_slot(), WeaponSlot::Primary);
            assert_eq!(
                sim.loadout().weapon(WeaponSlot::Primary).map(|rifle| rifle
                    .magazine()
                    .unwrap()
                    .item()
                    .clone()),
                Some(ItemId::new("rifle_spare")),
                "{refused:?}: the new magazine seated"
            );
        }
        for refused in [WeaponSlot::Secondary, WeaponSlot::Sidearm] {
            let mut sim = armed_sim(pistol_worn(vec![]));

            let ticks = run(
                &mut sim,
                &[
                    switching(WeaponSlot::Sidearm),
                    switching(refused),
                    idle(),
                    idle(),
                    idle(),
                    pull(),
                ],
            );

            assert_eq!(
                ticks_with(&ticks, &Feedback::Drawn),
                [4],
                "{refused:?}: the first draw ends on its own time and no second starts"
            );
            assert_eq!(ticks[5], [Feedback::Fired], "{refused:?}: the pull fires");
            assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 3);
        }
    }

    fn pistol_twelve_deep(item: &str) -> Item {
        let spec = MagazineSpec {
            well: MagazineWell::new("test_pistol"),
            caliber: Caliber::new("test_9mm"),
            slot: SlotKind::new("test"),
            capacity: 12,
        };
        Item::Magazine(
            Magazine::filled(ItemId::new(item), &spec, &ItemId::new("round_pistol"), 0)
                .expect("an empty magazine"),
        )
    }

    fn switching_and_pulling(slot: WeaponSlot) -> SearchlightCommand {
        SearchlightCommand {
            switch: Some(slot),
            fire: true,
            ..SearchlightCommand::default()
        }
    }

    #[test]
    fn a_hand_reload_during_a_draw_is_refused_and_stages_nothing() {
        let spare = Item::Magazine(a_magazine("pistol_spare", "test_pistol", "test", 15));
        let mut config = pistol_worn(vec![]);
        config.loadout = config.loadout.with_inventory(vec![spare.clone()]);
        let mut sim = armed_sim(config);

        let ticks = run(
            &mut sim,
            &[
                switching(WeaponSlot::Sidearm),
                asking(InventoryCommand::HandReload {
                    from: Source::Inventory(0),
                }),
            ],
        );
        let during = (
            sim.is_reloading(),
            sim.loadout().staged().cloned(),
            sim.loadout().inventory().to_vec(),
        );
        let rest = run(&mut sim, &[idle(); 20]);

        assert_eq!(during, (false, None, vec![spare.clone()]));
        assert!(
            ticks
                .iter()
                .chain(&rest)
                .flatten()
                .all(|fb| *fb != Feedback::ReloadDone),
            "no magazine was seated"
        );
        assert!(
            !sim.is_reloading(),
            "nothing latched to start after the draw"
        );
        assert_eq!(sim.loadout().inventory(), [spare]);
        assert_eq!(rounds_of(&sim, WeaponSlot::Sidearm), 4);
    }

    #[test]
    fn a_key_reload_pressed_during_a_draw_does_not_start_when_the_draw_ends() {
        let spares = vec![a_magazine("pistol_spare", "test_pistol", "test", 15)];
        let mut sim = armed_sim(pistol_worn(spares.clone()));

        let ticks = run(
            &mut sim,
            &[switching(WeaponSlot::Sidearm), idle(), reload(), idle()],
        );
        assert!(
            ticks.iter().all(Vec::is_empty),
            "no click and no reload mid-draw: {ticks:?}"
        );
        let rest = run(&mut sim, &[idle(); 4]);
        let busy_after_the_draw = sim.is_reloading();
        let settled = run(&mut sim, &[idle(); 20]);

        assert_eq!(ticks_with(&rest, &Feedback::Drawn), [0], "{rest:?}");
        assert!(!busy_after_the_draw, "the draw end did not start a reload");
        assert!(
            settled
                .iter()
                .flatten()
                .all(|fb| *fb != Feedback::ReloadDone),
            "{settled:?}"
        );
        assert_eq!(sim.rig().magazines().cloned().collect::<Vec<_>>(), spares);
    }

    #[test]
    fn switching_back_mid_draw_restarts_the_draw_for_the_primary_and_the_pistol_never_fires() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![
            switching_and_pulling(WeaponSlot::Sidearm),
            pull(),
            switching_and_pulling(WeaponSlot::Primary),
        ];
        script.extend([pull(); 9]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            sim.loadout().held_slot(),
            WeaponSlot::Primary,
            "the rifle is in hand again"
        );
        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [11],
            "one Drawn, at 2 + the rifle's 9 draw ticks: {ticks:?}"
        );
        assert!(
            ticks[..11].iter().all(Vec::is_empty),
            "no shot or click before the draw ends: {ticks:?}"
        );
        assert_eq!(ticks[11], [Feedback::Drawn, Feedback::Fired]);
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Sidearm),
            4,
            "the pistol never fired"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Primary),
            8,
            "the rifle fired once"
        );
    }

    #[test]
    fn switching_while_dead_does_nothing_and_a_restart_rebuilds_the_kit_with_the_primary_held() {
        let config = pistol_worn(vec![]);
        let start = config.loadout.clone();
        let mut dead_first = armed_sim(config.clone());
        dead_first.kill_player();
        dead_first.tick(&idle(), DT);
        dead_first.drain_feedback();
        let mut sim = armed_sim(config);
        sim.tick(&switching(WeaponSlot::Sidearm), DT);
        sim.kill_player();
        sim.tick(&idle(), DT);
        sim.drain_feedback();

        let dead_ticks = run(&mut dead_first, &[switching(WeaponSlot::Sidearm), idle()]);
        sim.tick(&switching(WeaponSlot::Primary), DT);
        let held_dead = sim.loadout().held_slot();
        sim.tick(&restart_now(), DT);
        sim.drain_feedback();
        let rebuilt = sim.loadout().clone();
        let after = run(&mut sim, &[pull()]);

        assert_eq!(dead_first.loadout().held_slot(), WeaponSlot::Primary);
        assert!(dead_ticks.iter().all(Vec::is_empty), "{dead_ticks:?}");
        assert_eq!(
            held_dead,
            WeaponSlot::Sidearm,
            "a switch while dead changes nothing"
        );
        assert_eq!(rebuilt, start);
        assert_eq!(rebuilt.held_slot(), WeaponSlot::Primary);
        assert_eq!(after[0], [Feedback::Fired], "no draw is running: {after:?}");
    }

    fn weighted(mut config: SimConfig) -> SimConfig {
        for (name, kg) in [("test_smg", 2.0), ("smg_mag", 0.5)] {
            config
                .carry
                .items
                .insert(ItemId::new(name), named(name, weighing(kg)));
        }
        config
    }

    #[test]
    fn equipping_from_the_inventory_leaves_the_load_and_from_a_body_raises_it_by_that_weapon() {
        let smg = || Item::Weapon(a_gun("test_smg", "test_smg", "smg_mag", 0));
        let mut packed = weighted(armed_config(vec![]));
        packed.loadout = packed.loadout.with_inventory(vec![rag(), smg()]);
        let mut sim = armed_sim(packed);
        let mut looted = weighted(armed_config(vec![]));
        looted.enemy.sight_range = 0.5;
        looted.enemy.patrol_speed = 0.0;
        looted.enemy_remains = Remains {
            carried: vec![rag(), smg()],
            ..Remains::default()
        };
        let mut at_a_body = looting_sim(looted);

        let (pack_before, body_before) = (sim.load_kg(), at_a_body.load_kg());
        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::Inventory(1),
            }),
            DT,
        );
        at_a_body.tick(
            &asking(InventoryCommand::Equip {
                from: Source::BodyCarried(1),
            }),
            DT,
        );

        assert!(
            sim.loadout().weapon(WeaponSlot::Secondary).is_some(),
            "the pack weapon was equipped"
        );
        assert!(
            at_a_body.loadout().weapon(WeaponSlot::Secondary).is_some(),
            "the body weapon was equipped"
        );
        assert!(
            (sim.load_kg() - pack_before).abs() < 1e-4,
            "{} vs {pack_before}",
            sim.load_kg()
        );
        assert!(
            (at_a_body.load_kg() - body_before - 2.5).abs() < 1e-4,
            "{} vs {body_before} + the 2 kg SMG and its 0.5 kg magazine",
            at_a_body.load_kg()
        );
    }

    #[test]
    fn a_key_reload_with_the_pistol_in_hand_takes_a_pistol_magazine_and_its_own_charge_time() {
        let mut config = armed_config(vec![
            a_magazine("rifle_spare", "test", "test", 30),
            a_magazine("pistol_spare", "test_pistol", "test", 15),
        ]);
        config.loadout =
            config
                .loadout
                .with_sidearm(a_gun("test_pistol", "test_pistol", "pistol_mag", 0));
        for (item, charge) in [("test_rifle", 7), ("test_pistol", 3)] {
            config
                .weapons
                .get_mut(&ItemId::new(item))
                .expect("a defined weapon")
                .charge_ticks = charge;
        }
        let mut sim = armed_sim(config);
        let mut script = vec![
            switching(WeaponSlot::Sidearm),
            idle(),
            idle(),
            idle(),
            idle(),
        ];
        script.push(reload());
        script.extend([idle(); 12]);

        let ticks = run(&mut sim, &script);

        assert_eq!(
            ticks_with(&ticks, &Feedback::ReloadDone),
            [14],
            "6 reload + the pistol's 3 charge ticks from tick 5, not the rifle's 7: {ticks:?}"
        );
        assert_eq!(
            sim.loadout()
                .weapon(WeaponSlot::Sidearm)
                .map(|pistol| pistol.magazine().unwrap().item().clone()),
            Some(ItemId::new("pistol_spare"))
        );
        assert_eq!(
            sim.rig()
                .magazines()
                .map(|magazine| magazine.item().clone())
                .collect::<Vec<_>>(),
            [ItemId::new("rifle_spare")],
            "the rifle's magazine stayed in the rig"
        );
    }

    #[test]
    fn the_weapon_in_hand_is_named_by_its_own_item() {
        let mut sim = armed_sim(pistol_worn(vec![]));

        let rifle = sim.held_weapon_name().to_owned();
        sim.tick(&switching(WeaponSlot::Sidearm), DT);
        let pistol = sim.held_weapon_name().to_owned();

        assert_eq!(
            (rifle.as_str(), pistol.as_str()),
            ("test_rifle", "test_pistol")
        );
    }

    #[test]
    fn switching_does_not_end_a_running_round_load() {
        let setup = || {
            let mut config = pistol_worn(vec![]);
            config.loadout = config.loadout.with_inventory(vec![
                pistol_twelve_deep("pistol_mag"),
                ammo_box("round_pistol", 20),
            ]);
            armed_sim(config)
        };
        let (mut switched, mut control) = (setup(), setup());

        switched.tick(&loading(Source::Inventory(0), 1), DT);
        control.tick(&loading(Source::Inventory(0), 1), DT);
        switched.tick(&switching(WeaponSlot::Sidearm), DT);
        control.tick(&idle(), DT);
        idle_for(&mut switched, 4 * L);
        idle_for(&mut control, 4 * L);
        let midway = magazine_at(&switched, 0).rounds();
        idle_for(&mut switched, 12 * L);

        assert_eq!(switched.loadout().held_slot(), WeaponSlot::Sidearm);
        assert!(
            midway >= 3,
            "the load kept going through the switch: {midway}"
        );
        assert_eq!(midway, magazine_at(&control, 0).rounds());
        assert_eq!(magazine_at(&switched, 0).rounds(), 12, "the load finished");
        assert_eq!(boxed_in(&switched, 1), Some(8));
    }

    #[test]
    fn a_switch_during_a_cooldown_starts_the_draw_and_the_old_cooldown_adds_nothing() {
        let mut sim = armed_sim(pistol_worn(vec![]));
        let mut script = vec![pull(), switching_and_pulling(WeaponSlot::Sidearm)];
        script.extend([pull(); 6]);

        let ticks = run(&mut sim, &script);

        assert_eq!(fired_on(&ticks), [0, 5, 7], "{ticks:?}");
        assert_eq!(
            ticks_with(&ticks, &Feedback::Drawn),
            [5],
            "the pistol is drawn 4 ticks after the press"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Primary),
            8,
            "the rifle fired once"
        );
        assert_eq!(
            rounds_of(&sim, WeaponSlot::Sidearm),
            2,
            "the pistol fired twice"
        );
    }

    const BURST: usize = 5;

    /// The test tuning with the rifle's 6-tick cooldown and shipped legs, and nothing but a
    /// burst's own fire spread opening the cone: no kick lifts the view and the muzzle sits on
    /// the eye axis, so a round's heading is the shot's scatter.
    fn stance_config() -> SimConfig {
        let mut config = prone_config();
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.cooldown_ticks = 6;
        config.accuracy.kick_per_shot = 0.0;
        config
    }

    fn settled_in(stance: Posture, config: SimConfig) -> SearchlightSim {
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config);
        hold(&mut sim, &idle(), SETTLE_TICKS);
        match stance {
            Posture::Standing => {}
            Posture::Crouched => {
                sim.tick(&crouch_press(), DT);
                hold(&mut sim, &idle(), CROUCH_TICKS + SETTLE_TICKS);
            }
            Posture::Prone => {
                sim.tick(&prone_press(), DT);
                hold(&mut sim, &idle(), CROUCH_TICKS + PRONE_TICKS + SETTLE_TICKS);
            }
        }
        let state = sim.player();
        assert_eq!(
            (state.stance, state.from),
            (engine_stance(stance), engine_stance(stance)),
            "the player never came to rest {stance:?}"
        );
        sim
    }

    /// One shot: the spread the crosshair showed as it left, and its heading as `(x, y)`
    /// tangents off the view direction (+Z).
    #[derive(Debug)]
    struct StanceShot {
        shown: f32,
        offset: (f32, f32),
    }

    impl StanceShot {
        fn reach(&self) -> f32 {
            self.offset.0.hypot(self.offset.1)
        }
    }

    /// Holds the trigger until `count` rounds have left.
    fn stance_burst(sim: &mut SearchlightSim, count: usize) -> Vec<StanceShot> {
        let held = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        let mut shots = Vec::new();
        for _ in 0..count * 10 {
            let shown = sim.player_spread();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                shots.push(StanceShot {
                    shown,
                    offset: (velocity.x / velocity.z, velocity.y / velocity.z),
                });
                if shots.len() == count {
                    break;
                }
            }
        }
        assert_eq!(shots.len(), count, "the burst ran out of ticks");
        shots
    }

    fn group_rms(shots: &[StanceShot]) -> f32 {
        let sum: f32 = shots.iter().map(|shot| shot.reach().powi(2)).sum();
        (sum / shots.len() as f32).sqrt()
    }

    fn assert_groups_tighter(tighter: &[StanceShot], looser: &[StanceShot]) {
        assert_eq!(tighter.len(), looser.len());
        assert!(
            group_rms(looser) > 0.0,
            "the looser burst did not scatter: {looser:?}"
        );
        assert!(
            group_rms(tighter) < group_rms(looser),
            "rms {} is not under {}",
            group_rms(tighter),
            group_rms(looser)
        );
        assert_eq!(tighter[0].offset, (0.0, 0.0), "the first shot is exact");
        for (index, (tight, loose)) in tighter.iter().zip(looser).enumerate().skip(1) {
            assert!(
                tight.reach() < loose.reach(),
                "shot {index}: {} is not inside {}",
                tight.reach(),
                loose.reach()
            );
        }
    }

    #[test]
    fn the_same_burst_groups_tighter_crouched_than_standing() {
        let config = stance_config();
        let scale = config.accuracy.crouched_cone_scale;
        let mut standing = settled_in(Posture::Standing, config.clone());
        let mut crouched = settled_in(Posture::Crouched, config);

        let upright = stance_burst(&mut standing, BURST);
        let low = stance_burst(&mut crouched, BURST);

        assert_groups_tighter(&low, &upright);
        let ratio = group_rms(&low) / group_rms(&upright);
        assert!(
            (ratio - scale).abs() < 0.05,
            "the group is {ratio} of the standing one, not the {scale} scale"
        );
    }

    #[test]
    fn the_same_burst_groups_tighter_prone_than_crouched() {
        let config = stance_config();
        let scale = config.accuracy.prone_cone_scale / config.accuracy.crouched_cone_scale;
        let mut crouched = settled_in(Posture::Crouched, config.clone());
        let mut prone = settled_in(Posture::Prone, config);

        let low = stance_burst(&mut crouched, BURST);
        let lying = stance_burst(&mut prone, BURST);

        assert_groups_tighter(&lying, &low);
        let ratio = group_rms(&lying) / group_rms(&low);
        assert!(
            (ratio - scale).abs() < 0.05,
            "the group is {ratio} of the crouched one, not the {scale} scale"
        );
    }

    #[test]
    fn a_crouched_burst_shows_a_smaller_crosshair_gap() {
        let config = stance_config();
        let scale = config.accuracy.crouched_cone_scale;
        let mut standing = settled_in(Posture::Standing, config.clone());
        let mut crouched = settled_in(Posture::Crouched, config);

        let upright = stance_burst(&mut standing, BURST);
        let low = stance_burst(&mut crouched, BURST);

        let upright_gap = standing.player_spread();
        let low_gap = crouched.player_spread();
        assert!(upright_gap > 0.0, "the burst opened no gap");
        assert!(
            low_gap < upright_gap,
            "crouched gap {low_gap} is not under standing {upright_gap}"
        );
        assert!(
            (low_gap - upright_gap * scale).abs() < 1e-6,
            "crouched gap {low_gap} is not {scale} of {upright_gap}"
        );
        for (index, (tight, loose)) in low.iter().zip(&upright).enumerate().skip(1) {
            assert!(
                tight.shown < loose.shown,
                "shot {index}: showed {} not under {}",
                tight.shown,
                loose.shown
            );
        }
    }

    #[test]
    fn a_settled_shot_is_exact_in_every_stance() {
        for stance in [Posture::Standing, Posture::Crouched, Posture::Prone] {
            let mut sim = settled_in(stance, stance_config());

            let rested = sim.player_spread();
            let shot = stance_burst(&mut sim, 1);

            assert_eq!(rested, 0.0, "{stance:?}: a gap at rest");
            assert_eq!(shot[0].shown, 0.0, "{stance:?}: a gap as the shot left");
            assert_eq!(shot[0].offset, (0.0, 0.0), "{stance:?}: the shot strayed");
        }
    }

    #[test]
    #[expect(clippy::too_many_lines, reason = "existing debt")]
    fn the_cone_tightens_only_once_the_stance_has_settled() {
        let mut config = stance_config();
        // Nothing falls over the leg, so the cone only changes with the stance.
        config.accuracy.settle_seconds = 1000.0;
        let tuning = config.accuracy;
        // (the row, the stance it starts in, the press, the scale from each tick on: the first
        // entry is the scale at rest, each later one starts on the tick a leg settles)
        let rows = [
            (
                "crouching down",
                Posture::Standing,
                crouch_press(),
                vec![
                    (1, tuning.standing_cone_scale),
                    (CROUCH_TICKS, tuning.crouched_cone_scale),
                ],
            ),
            (
                "standing up",
                Posture::Crouched,
                crouch_press(),
                vec![
                    (1, tuning.crouched_cone_scale),
                    (CROUCH_TICKS, tuning.standing_cone_scale),
                ],
            ),
            (
                "crouched to prone",
                Posture::Crouched,
                prone_press(),
                vec![
                    (1, tuning.crouched_cone_scale),
                    (PRONE_TICKS, tuning.prone_cone_scale),
                ],
            ),
            (
                "standing to prone",
                Posture::Standing,
                prone_press(),
                vec![
                    (1, tuning.standing_cone_scale),
                    (CROUCH_TICKS, tuning.crouched_cone_scale),
                    (CROUCH_TICKS + PRONE_TICKS, tuning.prone_cone_scale),
                ],
            ),
        ];
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };

        for (row, start, press, scales) in rows {
            let scale_at = |tick: usize| {
                scales
                    .iter()
                    .rev()
                    .find(|(from_tick, _)| *from_tick <= tick)
                    .map(|(_, scale)| *scale)
                    .expect("the first entry starts at tick 1")
            };
            let at_rest = scales[0].1;
            let last_settle = scales[scales.len() - 1].0;
            // The hands are busy through a leg, so the one shot comes after the last settles.
            let shot_ticks = [last_settle + 7];
            let mut moving = settled_in(start, config.clone());
            let mut staying = settled_in(start, config.clone());
            stance_burst(&mut moving, 3);
            stance_burst(&mut staying, 3);
            hold(&mut moving, &idle(), 10);
            hold(&mut staying, &idle(), 10);
            assert!(
                staying.player_spread() > 0.0,
                "{row}: the burst opened no cone"
            );

            moving.tick(&press, DT);
            staying.tick(&idle(), DT);
            for tick in 1..=last_settle + 8 {
                if tick > 1 {
                    let command = if shot_ticks.contains(&tick) {
                        &fire
                    } else {
                        &idle()
                    };
                    moving.tick(command, DT);
                    staying.tick(command, DT);
                }

                let scale = scale_at(tick);
                let cone = staying.player_spread() / at_rest;
                assert!(
                    (moving.player_spread() - cone * scale).abs() < 1e-6,
                    "{row}, tick {tick}: the gap is {}, expected {}",
                    moving.player_spread(),
                    cone * scale
                );
                if shot_ticks.contains(&tick) {
                    let (moved, stayed) = (
                        newest_round_reach(&mut moving),
                        newest_round_reach(&mut staying),
                    );
                    assert!(
                        stayed > 0.0,
                        "{row}, tick {tick}: the control shot was exact"
                    );
                    assert!(
                        (moved / stayed - scale / at_rest).abs() < 0.02,
                        "{row}, tick {tick}: the shot strayed {moved} against {stayed}, \
                         not {} of it",
                        scale / at_rest
                    );
                }
            }
        }
    }

    /// How far the round that left this tick leaves the view direction, as a tangent.
    fn newest_round_reach(sim: &mut SearchlightSim) -> f32 {
        assert!(
            sim.drain_feedback().contains(&Feedback::Fired),
            "no round left this tick"
        );
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        (velocity.x / velocity.z).hypot(velocity.y / velocity.z)
    }

    /// A sim and an identical control that never moves, both from a rest in `start` with a burst
    /// fired and the cooldown run out, on a tuning where nothing settles over a test's length.
    fn moving_and_staying(start: Posture) -> (SearchlightSim, SearchlightSim) {
        let mut config = stance_config();
        config.accuracy.settle_seconds = 1000.0;
        let mut moving = settled_in(start, config.clone());
        let mut staying = settled_in(start, config);
        for sim in [&mut moving, &mut staying] {
            stance_burst(sim, 3);
            hold(sim, &idle(), 10);
        }
        assert!(staying.player_spread() > 0.0, "the burst opened no cone");
        (moving, staying)
    }

    #[test]
    fn reversing_a_leg_mid_way_keeps_the_last_settled_cone_until_the_new_leg_settles() {
        let (mut moving, mut staying) = moving_and_staying(Posture::Standing);
        let tuning = stance_config().accuracy;
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        // Crouch down at tick 1, turn back up at tick 10, crouch again at tick 14: the legs
        // settle crouched at tick 26.
        let presses = [1, 10, 14];
        // The hands are busy through a leg, so the one shot comes after the legs settle.
        let shots = [30];
        let settled_tick = 26;

        for tick in 1..=31 {
            let command = if presses.contains(&tick) {
                crouch_press()
            } else if shots.contains(&tick) {
                fire
            } else {
                idle()
            };
            moving.tick(&command, DT);
            staying.tick(&if shots.contains(&tick) { fire } else { idle() }, DT);

            let scale = if tick < settled_tick {
                tuning.standing_cone_scale
            } else {
                tuning.crouched_cone_scale
            };
            let cone = staying.player_spread() / tuning.standing_cone_scale;
            assert!(
                (moving.player_spread() - cone * scale).abs() < 1e-6,
                "tick {tick}: the gap is {}, expected {}",
                moving.player_spread(),
                cone * scale
            );
            if shots.contains(&tick) {
                let (moved, stayed) = (
                    newest_round_reach(&mut moving),
                    newest_round_reach(&mut staying),
                );
                assert!(stayed > 0.0, "tick {tick}: the control shot was exact");
                assert!(
                    (moved / stayed - scale).abs() < 0.02,
                    "tick {tick}: the shot strayed {moved} against {stayed}, not {scale} of it"
                );
            }
        }
        let state = moving.player();
        assert_eq!(
            (state.stance, state.from),
            (moho_physics::Stance::Crouch, moho_physics::Stance::Crouch),
            "the legs had not settled crouched"
        );
    }

    #[test]
    fn turning_back_from_a_prone_leg_keeps_the_crouched_cone_throughout() {
        let (mut moving, mut staying) = moving_and_staying(Posture::Crouched);
        let tuning = stance_config().accuracy;
        let fire = SearchlightCommand {
            fire: true,
            ..SearchlightCommand::default()
        };
        // Lie down at tick 1, turn back to crouched at tick 20, back and settled by tick 41.
        // The hands are busy through a leg, so the one shot comes after the body settles.
        let shots = [50];
        let mut turned = false;

        for tick in 1..=60 {
            let command = match tick {
                1 => prone_press(),
                20 => crouch_press(),
                _ if shots.contains(&tick) => fire,
                _ => idle(),
            };
            moving.tick(&command, DT);
            staying.tick(&if shots.contains(&tick) { fire } else { idle() }, DT);

            turned |= moving.player().from == moho_physics::Stance::Prone;
            if tick >= 20 {
                assert_ne!(
                    moving.player().stance,
                    moho_physics::Stance::Prone,
                    "tick {tick}: the leg back to crouched never began"
                );
            }
            let cone = staying.player_spread() / tuning.crouched_cone_scale;
            assert!(
                (moving.player_spread() - cone * tuning.crouched_cone_scale).abs() < 1e-6,
                "tick {tick}: the gap is {}, expected {}",
                moving.player_spread(),
                staying.player_spread()
            );
            if shots.contains(&tick) {
                let (moved, stayed) = (
                    newest_round_reach(&mut moving),
                    newest_round_reach(&mut staying),
                );
                assert!(stayed > 0.0, "tick {tick}: the control shot was exact");
                assert!(
                    (moved / stayed - 1.0).abs() < 0.02,
                    "tick {tick}: the shot strayed {moved} against {stayed}"
                );
            }
        }
        assert!(turned, "the prone leg never ran before it was turned back");
    }

    #[test]
    fn a_prone_press_held_back_in_the_air_keeps_the_crouched_cone_until_the_prone_leg_ends() {
        let config = stance_config();
        let tuning = config.accuracy;
        let mut sim = SearchlightSim::new(flat_floor(), Vec3::new(0.0, 10.0, 0.0), &[], config);
        sim.tick(&crouch_press(), DT);
        hold(&mut sim, &idle(), CROUCH_TICKS + 2);
        assert!(
            !sim.player().grounded,
            "the player landed before the test began"
        );
        let mut held_back = 0;
        let mut lay_down = false;

        sim.tick(&prone_press(), DT);
        for tick in 1..=300 {
            let state = sim.player();
            let lying = state.stance == moho_physics::Stance::Prone
                && state.from == moho_physics::Stance::Prone;
            lay_down |= lying;
            if !state.grounded && state.stance == moho_physics::Stance::Crouch {
                held_back += 1;
            }
            let scale = if lying {
                tuning.prone_cone_scale
            } else {
                tuning.crouched_cone_scale
            };
            let cone = sim.accuracy.spread(Posture::Standing, &tuning);
            assert!(
                (sim.player_spread() - cone * scale).abs() < 1e-6,
                "tick {tick}: the gap is {}, expected {} of {cone} ({state:?})",
                sim.player_spread(),
                scale
            );
            sim.tick(&idle(), DT);
        }

        assert!(
            held_back > 5,
            "the press was held back for {held_back} ticks"
        );
        assert!(lay_down, "the player never lay down");
    }

    #[test]
    fn a_prone_cone_is_the_capped_cone_scaled_not_the_cap() {
        let mut config = stance_config();
        config.accuracy.settle_seconds = 1000.0;
        config.accuracy.per_shot = 0.03;
        config.accuracy.fire_cap = 0.05;
        config.accuracy.total_cap = 0.04;
        let tuning = config.accuracy;
        let mut standing = settled_in(Posture::Standing, config.clone());
        let mut prone = settled_in(Posture::Prone, config);

        let upright = stance_burst(&mut standing, BURST);
        let lying = stance_burst(&mut prone, BURST);

        assert!(
            (standing.player_spread() - tuning.total_cap).abs() < 1e-5,
            "the standing cone {} is not at the cap",
            standing.player_spread()
        );
        let capped = tuning.total_cap * tuning.prone_cone_scale;
        assert!(
            (prone.player_spread() - capped).abs() < 1e-5,
            "the prone cone {} is not the cap times the scale, {capped}",
            prone.player_spread()
        );
        for (index, shot) in lying.iter().enumerate() {
            assert!(
                shot.shown <= capped + 1e-5,
                "shot {index} showed {} past {capped}",
                shot.shown
            );
            assert!(
                shot.reach() <= capped.tan() * 1.001,
                "shot {index} left the cone: {}",
                shot.reach()
            );
        }
        assert!(
            upright
                .iter()
                .any(|shot| shot.reach() > capped.tan() * 1.001)
        );
    }

    /// Ticks one round of a load takes in the shipped tuning.
    const TAKEN_LOAD_TICKS: usize = crate::tuning::LOAD_TICKS as usize;

    #[test]
    fn a_taken_smg_equips_loads_and_fires_full_auto_until_empty() {
        let mut sim = taking_sim(&["smg", "mag_smg", "round_pistol_ball"]);
        take(&mut sim, &["smg", "mag_smg", "round_pistol_ball"]);
        sim.drain_feedback();
        let [Item::Weapon(_), Item::Magazine(_), Item::AmmoBox(_)] = sim.loadout().inventory()
        else {
            panic!("the three takes: {:?}", sim.loadout().inventory());
        };

        sim.tick(&loading(Source::Inventory(1), 2), DT);
        idle_for(&mut sim, 30 * TAKEN_LOAD_TICKS + 10);
        let loaded = magazine_at(&sim, 1).rounds();
        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::Inventory(0),
            }),
            DT,
        );
        sim.tick(&switching(WeaponSlot::Secondary), DT);
        idle_for(&mut sim, 40);
        sim.tick(
            &asking(InventoryCommand::HandReload {
                from: Source::Inventory(0),
            }),
            DT,
        );
        idle_for(&mut sim, 150);
        sim.drain_feedback();
        let ticks = run(&mut sim, &trigger_held_for(30 * 6 + 20));

        assert_eq!(loaded, 30, "the whole box went into the magazine");
        let gun = sim.loadout().held_weapon();
        assert_eq!(gun.item(), Some(&ItemId::new("smg")), "the smg is in hand");
        let fired = ticks_with(&ticks, &Feedback::Fired);
        assert_eq!(
            fired.len(),
            30,
            "one chambered round and 29 from the magazine: {fired:?}"
        );
        assert!(
            fired.windows(2).all(|pair| pair[1] - pair[0] == 6),
            "one round every 6-tick cooldown on a held trigger: {fired:?}"
        );
        assert_eq!(gun.magazine().unwrap().rounds(), 0);
        assert!(!gun.is_chambered());
        assert!(
            ticks_with(&ticks, &Feedback::Dry).len() == 1,
            "a held trigger clicks once on the empty gun"
        );
    }

    #[test]
    fn a_taken_weapon_arrives_empty_and_cannot_fire_until_loaded() {
        let mut sim = taking_sim(&["smg"]);
        take(&mut sim, &["smg"]);
        sim.tick(
            &asking(InventoryCommand::Equip {
                from: Source::Inventory(0),
            }),
            DT,
        );
        sim.tick(&switching(WeaponSlot::Secondary), DT);
        idle_for(&mut sim, 40);
        sim.drain_feedback();

        let ticks = run(&mut sim, &trigger_held_for(10));

        let gun = sim.loadout().held_weapon();
        assert_eq!(gun.item(), Some(&ItemId::new("smg")));
        assert_eq!(gun.magazine().unwrap().rounds(), 0);
        assert!(ticks_with(&ticks, &Feedback::Fired).is_empty(), "{ticks:?}");
        assert_eq!(ticks_with(&ticks, &Feedback::Dry).len(), 1, "{ticks:?}");
    }
}

#[cfg(test)]
mod player_spread_tests {
    use moho_physics::CharacterCommand;

    use super::super::*;
    use crate::test_support::{DT, long_floor, mag, rifle_from, set_eye_above_centre, test_config};

    /// Slow walking, so a long volley stays near where it began; ratios are of this speed.
    const WALK_SPEED: f32 = 1.0;

    /// Ticks walked before a volley so the speed and the spread have settled.
    const WARM_UP: usize = 10;

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        // These tests are about movement spread; rapid fire has its own tests.
        config.accuracy.per_shot = 0.0;
        config.accuracy.kick_per_shot = 0.0;
        config.move_settings.max_speed = WALK_SPEED;
        config.move_settings.friction = 100.0;
        // Enough to reach full speed in one tick, so a ratio is the one asked for from tick 1.
        config.move_settings.ground_accel = 1000.0;
        config
    }

    /// The player's horizontal speed in m/s.
    fn ground_speed(sim: &SearchlightSim) -> f32 {
        let velocity = sim.player().velocity;
        Vec3::new(velocity.x, 0.0, velocity.z).length()
    }

    fn sim_with(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    /// Walks forward at `forward` of walking speed, with the trigger held or not.
    fn stride(forward: f32, fire: bool, simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward,
                ..CharacterCommand::default()
            },
            fire,
            simple,
            ..SearchlightCommand::default()
        }
    }

    fn walk(sim: &mut SearchlightSim, forward: f32, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(&stride(forward, false, false), DT);
        }
    }

    /// Holds the trigger while walking at `forward` until `count` rounds have left; returns each
    /// round's direction as `(x, y)` tangents off the view direction (+Z).
    fn volley(sim: &mut SearchlightSim, forward: f32, count: usize) -> Vec<(f32, f32)> {
        let command = stride(forward, true, false);
        let mut offsets = Vec::new();
        for _ in 0..count * 10 {
            sim.tick(&command, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                offsets.push((velocity.x / velocity.z, velocity.y / velocity.z));
                if offsets.len() == count {
                    break;
                }
            }
        }
        assert_eq!(offsets.len(), count, "the volley ran out of ticks");
        offsets
    }

    fn rms(offsets: &[(f32, f32)]) -> f32 {
        let sum: f32 = offsets.iter().map(|(a, b)| a * a + b * b).sum();
        (sum / offsets.len() as f32).sqrt()
    }

    fn farthest(offsets: &[(f32, f32)]) -> f32 {
        offsets.iter().map(|(a, b)| a.hypot(*b)).fold(0.0, f32::max)
    }

    /// The rms radius of a disc of radius `radius` drawn uniformly.
    fn disc_rms(radius: f32) -> f32 {
        radius / 2.0_f32.sqrt()
    }

    #[test]
    fn a_settled_shot_leaves_exactly_along_the_view() {
        let mut sim = sim_with(config());

        let offsets = volley(&mut sim, 0.0, 5);

        assert!(
            offsets.iter().all(|&offset| offset == (0.0, 0.0)),
            "{offsets:?}"
        );
        assert_eq!(sim.player_spread(), 0.0);
    }

    #[test]
    fn the_speed_ratio_sets_the_player_spread() {
        let config = config();
        let walk_spread = config.accuracy.walk_spread;
        let rows = [("standing", 0.0), ("half speed", 0.5), ("walking", 1.0)];

        for (row, ratio) in rows {
            let mut sim = sim_with(config.clone());
            walk(&mut sim, ratio, WARM_UP);

            let reached = ground_speed(&sim);
            let spread = sim.player_spread();

            assert!(
                (reached - ratio * WALK_SPEED).abs() < 1e-3,
                "{row}: the fixture reached {reached} m/s, not {} m/s",
                ratio * WALK_SPEED
            );
            assert!(
                (spread - walk_spread * ratio).abs() <= walk_spread * 0.01,
                "{row}: spread {spread}, expected {}",
                walk_spread * ratio
            );
        }
    }

    #[test]
    fn walking_shots_land_wider_than_half_speed_and_half_speed_wider_than_standing() {
        let config = config();
        let walk_spread = config.accuracy.walk_spread;
        let group_at = |forward: f32| {
            let mut sim = sim_with(config.clone());
            walk(&mut sim, forward, WARM_UP);
            volley(&mut sim, forward, 50)
        };

        let standing = group_at(0.0);
        let half = group_at(0.5);
        let walking = group_at(1.0);

        assert_eq!(rms(&standing), 0.0, "standing: shots left the crosshair");
        for (row, group, spread) in [
            ("half speed", &half, walk_spread * 0.5),
            ("walking", &walking, walk_spread),
        ] {
            let expected = disc_rms(spread.tan());
            assert!(
                (0.7 * expected..1.3 * expected).contains(&rms(group)),
                "{row}: rms {} outside the band around {expected}",
                rms(group)
            );
            assert!(
                farthest(group) <= spread.tan() * 1.001,
                "{row}: a shot left the cone, {} past {}",
                farthest(group),
                spread.tan()
            );
        }
        assert!(
            rms(&half) < rms(&walking),
            "half speed {} is not narrower than walking {}",
            rms(&half),
            rms(&walking)
        );
    }

    #[test]
    fn a_walking_group_centres_on_the_crosshair() {
        let config = config();
        let radius = config.accuracy.walk_spread.tan();
        let mut sim = sim_with(config);
        walk(&mut sim, 1.0, WARM_UP);

        let offsets = volley(&mut sim, 1.0, 200);

        let count = offsets.len() as f32;
        let mean_a = offsets.iter().map(|o| o.0).sum::<f32>() / count;
        let mean_b = offsets.iter().map(|o| o.1).sum::<f32>() / count;
        assert!(
            mean_a.abs() < 0.25 * radius,
            "mean across {mean_a} of {radius}"
        );
        assert!(mean_b.abs() < 0.25 * radius, "mean up {mean_b} of {radius}");
        assert!(farthest(&offsets) > 0.5 * radius, "the group is not spread");
    }

    #[test]
    fn a_shot_after_stopping_and_settling_is_exact() {
        let config = config();
        let settle_ticks = (config.accuracy.settle_seconds / DT).ceil() as usize;
        let mut sim = sim_with(config);
        walk(&mut sim, 1.0, WARM_UP);
        let walking = sim.player_spread();

        walk(&mut sim, 0.0, settle_ticks / 2);
        let midway = sim.player_spread();
        walk(&mut sim, 0.0, settle_ticks / 2 + 3);
        let settled = sim.player_spread();
        let offsets = volley(&mut sim, 0.0, 5);

        assert!(walking > 0.0, "walking opened no spread");
        assert!(midway > 0.0 && midway < walking, "{midway} of {walking}");
        assert_eq!(settled, 0.0);
        assert!(
            offsets.iter().all(|&offset| offset == (0.0, 0.0)),
            "{offsets:?}"
        );
    }

    #[test]
    fn simple_and_simulated_shots_both_scatter_while_walking() {
        let mut config = config();
        config.move_settings.max_speed = 0.1;
        set_eye_above_centre(&mut config, 0.25);
        let walk_spread = config.accuracy.walk_spread;
        // The dummy's torso is 0.4 m wide and 0.7 m tall around the eye, so at 5 m the whole
        // cone (radius 0.15 m at the shipped spread) lands on its front face.
        let hitscan_group = |forward: f32| {
            let mut sim = SearchlightSim::new(
                long_floor(),
                Vec3::ZERO,
                &[Vec3::new(0.0, 0.0, 5.0)],
                config.clone(),
            );
            walk(&mut sim, forward, WARM_UP);
            let command = stride(forward, true, true);
            let (mut fired, mut offsets) = (0, Vec::new());
            for _ in 0..500 {
                sim.tick(&command, DT);
                let eye = sim.player_eye();
                for feedback in sim.drain_feedback() {
                    match feedback {
                        Feedback::Fired => fired += 1,
                        Feedback::Hit { point, .. } => {
                            // The ray runs from the eye along the shot, so the hit point's
                            // offset over its depth is the shot's tangent off +Z, exactly.
                            let depth = point.z - eye.z;
                            offsets.push(((point.x - eye.x) / depth, (point.y - eye.y) / depth));
                        }
                        _ => {}
                    }
                }
                if fired == 50 {
                    break;
                }
            }
            (fired, offsets)
        };
        let mut simulated = sim_with(config.clone());
        walk(&mut simulated, 1.0, WARM_UP);

        let (standing_fired, standing) = hitscan_group(0.0);
        let (walking_fired, walking) = hitscan_group(1.0);
        let rounds = volley(&mut simulated, 1.0, 50);

        assert_eq!(standing_fired, 50);
        assert_eq!(
            standing.len(),
            50,
            "a settled hitscan shot missed the dummy"
        );
        assert!(rms(&standing) < 1e-4, "standing: {}", rms(&standing));
        assert_eq!(walking_fired, 50);
        assert_eq!(walking.len(), 50, "a walking shot left the torso's face");
        let full = disc_rms(walk_spread.tan());
        for (model, group) in [("Simple", &walking), ("simulated", &rounds)] {
            assert!(
                (0.7 * full..1.3 * full).contains(&rms(group)),
                "{model}: rms {} outside the band around {full}",
                rms(group)
            );
        }
        assert!(
            farthest(&walking) <= walk_spread.tan() * 1.001,
            "a Simple shot left the cone: {}",
            farthest(&walking)
        );
    }

    #[test]
    fn walking_and_firing_replays_land_every_round_in_the_same_place() {
        let run = || {
            let mut sim = sim_with(config());
            walk(&mut sim, 1.0, WARM_UP);
            volley(&mut sim, 1.0, 40)
        };

        let first = run();
        let second = run();

        assert_eq!(first, second);
        assert!(
            first.iter().any(|&offset| offset != first[0]),
            "no scatter to compare"
        );
    }

    #[test]
    fn a_settled_shot_consumes_no_randomness() {
        let walking_group = |settled_shots: usize| {
            let mut sim = sim_with(config());
            if settled_shots > 0 {
                volley(&mut sim, 0.0, settled_shots);
            }
            walk(&mut sim, 1.0, WARM_UP);
            volley(&mut sim, 1.0, 20)
        };

        let after_standing_shots = walking_group(5);
        let fresh = walking_group(0);

        assert_eq!(after_standing_shots, fresh);
        assert!(rms(&fresh) > 0.0, "walking did not scatter");
    }

    #[test]
    fn restart_clears_the_player_spread() {
        let mut sim = sim_with(config());
        walk(&mut sim, 1.0, WARM_UP);
        let walking = sim.player_spread();
        volley(&mut sim, 1.0, 7);
        sim.kill_player();
        let restart = SearchlightCommand {
            restart: true,
            ..SearchlightCommand::default()
        };

        sim.tick(&restart, DT);
        let after = sim.player_spread();
        walk(&mut sim, 1.0, WARM_UP);
        let restarted = volley(&mut sim, 1.0, 20);

        let mut fresh = sim_with(config());
        walk(&mut fresh, 1.0, WARM_UP);
        let expected = volley(&mut fresh, 1.0, 20);
        assert!(walking > 0.0, "walking opened no spread");
        assert_eq!(after, 0.0);
        assert_eq!(restarted, expected, "the draws start over with the sim");
        assert!(rms(&expected) > 0.0, "walking did not scatter");
    }

    #[test]
    fn the_players_shots_leave_the_enemy_spread_draws_untouched() {
        let enemy_outcomes = |fire: bool| {
            let arena = crate::test_support::arena_with(
                &[],
                Vec3::ZERO,
                &[Vec3::new(0.0, 0.0, 10.0)],
                &[Vec3::new(0.0, 0.0, 6.0)],
            );
            let mut config = config();
            config.body = BodyProfile {
                max_health: 1_000_000,
                head_status: 1_000_000,
                arm_status: 1_000_000,
                leg_status: 1_000_000,
            };
            config.enemy.aim_error = 0.05;
            config.enemy.damage = 1;
            config.move_settings.max_speed = 4.0;
            let mut sim = SearchlightSim::start(arena, config);
            let (mut enemy_fired, mut player_hit) = (Vec::new(), Vec::new());
            for tick in 0..300 {
                // Turned about on the first tick, then walking and shooting away from the enemy.
                let mut command = stride(1.0, fire, false);
                if tick == 0 {
                    command.movement.yaw_delta = std::f32::consts::PI;
                }
                sim.tick(&command, DT);
                for feedback in sim.drain_feedback() {
                    match feedback {
                        Feedback::EnemyFired { .. } => enemy_fired.push(tick),
                        Feedback::PlayerHit { .. } => player_hit.push(tick),
                        _ => {}
                    }
                }
            }
            (enemy_fired, player_hit)
        };

        let silent = enemy_outcomes(false);
        let shooting = enemy_outcomes(true);

        assert_eq!(shooting, silent);
        assert!(!silent.0.is_empty(), "the enemy never fired");
        assert!(!silent.1.is_empty(), "no enemy shot was on target");
        assert!(
            silent.1.len() < silent.0.len(),
            "no enemy shot was off target"
        );
    }

    #[test]
    fn a_sim_that_cannot_walk_reads_a_standing_player_as_settled() {
        let mut config = config();
        config.move_settings.max_speed = 0.0;
        let mut sim = sim_with(config);

        walk(&mut sim, 0.0, WARM_UP);
        let spread = sim.player_spread();
        let offsets = volley(&mut sim, 0.0, 5);

        assert_eq!(sim.max_speed(), 0.0);
        assert_eq!(spread, 0.0);
        assert!(
            offsets.iter().all(|&offset| offset == (0.0, 0.0)),
            "{offsets:?}"
        );
    }

    #[test]
    fn a_walking_shot_looking_straight_up_or_down_stays_in_the_cone_of_the_view() {
        for (row, pitch) in [("up", 3.0), ("down", -3.0)] {
            let mut sim = sim_with(config());
            let mut look = stride(1.0, false, false);
            look.movement.pitch_delta = pitch;
            sim.tick(&look, DT);
            walk(&mut sim, 1.0, WARM_UP);
            let command = stride(1.0, true, false);
            let mut shots = 0;

            for _ in 0..60 {
                sim.tick(&command, DT);
                if !sim.drain_feedback().contains(&Feedback::Fired) {
                    continue;
                }
                shots += 1;
                let state = sim.player();
                let view = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
                let shot = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;

                assert!(shot.is_finite() && shot.length() > 0.0, "{row}: {shot:?}");
                let angle = shot.normalize().dot(view).clamp(-1.0, 1.0).acos();
                assert!(
                    angle <= sim.player_spread() + 1e-4,
                    "{row}: {angle} rad off the view, spread {}",
                    sim.player_spread()
                );
            }
            assert!(shots >= 5, "{row}: only {shots} shots fired");
        }
    }

    #[test]
    fn the_speed_ratio_comes_from_ground_speed_over_the_unleaned_walking_speed() {
        let config = config();
        let walk_spread = config.accuracy.walk_spread;
        let lean_factor = config.lean.speed_factor;
        let jump = SearchlightCommand {
            movement: CharacterCommand {
                jump: true,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let lean_walk = SearchlightCommand {
            lean: Some(LeanSide::Left),
            ..stride(1.0, false, false)
        };
        let rows = [
            (
                "a jump from standing reads walking while airborne",
                jump,
                4,
                1.0,
            ),
            (
                "a lean-walk reads the lean's speed factor",
                lean_walk,
                40,
                lean_factor,
            ),
        ];

        for (row, command, ticks, ratio) in rows {
            let mut sim = sim_with(config.clone());
            // A fresh spawn is not grounded until its first move, so it cannot jump yet.
            sim.tick(&SearchlightCommand::default(), DT);

            for _ in 0..ticks {
                sim.tick(&command, DT);
            }

            let spread = sim.player_spread();
            assert!(
                (spread - walk_spread * ratio).abs() <= walk_spread * 0.02,
                "{row}: spread {spread}, expected {}",
                walk_spread * ratio
            );
        }
    }

    #[test]
    fn a_shot_on_the_first_tick_of_a_jump_or_a_walk_leaves_in_the_cone_the_crosshair_showed() {
        let fire_and = |movement: CharacterCommand| SearchlightCommand {
            movement,
            fire: true,
            ..SearchlightCommand::default()
        };
        let rows = [
            (
                "jump",
                CharacterCommand {
                    jump: true,
                    ..CharacterCommand::default()
                },
            ),
            (
                "walk",
                CharacterCommand {
                    forward: 1.0,
                    ..CharacterCommand::default()
                },
            ),
        ];

        for (row, movement) in rows {
            let mut sim = sim_with(config());
            walk(&mut sim, 0.0, WARM_UP);
            let shown = sim.player_spread();
            sim.drain_feedback();

            sim.tick(&fire_and(movement), DT);

            assert_eq!(shown, 0.0, "{row}: settled before the shot");
            assert!(
                sim.drain_feedback().contains(&Feedback::Fired),
                "{row}: the rifle fired"
            );
            let velocity = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity;
            assert_eq!(
                (velocity.x / velocity.z, velocity.y / velocity.z),
                (0.0, 0.0),
                "{row}: the shot left outside the settled cone"
            );
            assert!(
                sim.player_spread() > 0.0,
                "{row}: the move opens the next shot"
            );
        }
    }
}

#[cfg(test)]
mod rapid_fire_tests {
    use moho_physics::CharacterCommand;

    use super::super::*;
    use crate::test_support::{DT, long_floor, mag, rifle_from, test_config, world_with};

    /// The rifle's cooldown as shipped: 6 ticks, so a held trigger fires every 0.1 s.
    const COOLDOWN_TICKS: u32 = 6;

    /// Ticks walked before a volley so the speed and the spread have settled.
    const WARM_UP: usize = 10;

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.cooldown_ticks = COOLDOWN_TICKS;
        config.move_settings.max_speed = 1.0;
        config.move_settings.friction = 100.0;
        config.move_settings.ground_accel = 1000.0;
        config
    }

    fn sim_with(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    fn command(forward: f32, fire: bool, simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                forward,
                ..CharacterCommand::default()
            },
            fire,
            simple,
            ..SearchlightCommand::default()
        }
    }

    fn idle(sim: &mut SearchlightSim, forward: f32, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(&command(forward, false, false), DT);
        }
    }

    /// One shot: the spread the crosshair showed as it left, and its direction as `(x, y)`
    /// tangents off the view direction (+Z).
    #[derive(Debug)]
    struct Shot {
        shown: f32,
        offset: (f32, f32),
    }

    /// Holds the trigger while walking at `forward` until `count` rounds leave.
    fn rapid(sim: &mut SearchlightSim, forward: f32, count: usize) -> Vec<Shot> {
        let held = command(forward, true, false);
        let mut shots = Vec::new();
        for _ in 0..count * 10 {
            let shown = sim.player_spread();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                shots.push(Shot {
                    shown,
                    offset: (velocity.x / velocity.z, velocity.y / velocity.z),
                });
                if shots.len() == count {
                    break;
                }
            }
        }
        assert_eq!(shots.len(), count, "the volley ran out of ticks");
        shots
    }

    fn single(sim: &mut SearchlightSim) -> Shot {
        let shown = sim.player_spread();
        sim.tick(&command(0.0, true, false), DT);
        assert!(sim.drain_feedback().contains(&Feedback::Fired));
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        Shot {
            shown,
            offset: (velocity.x / velocity.z, velocity.y / velocity.z),
        }
    }

    fn settle_ticks(config: &SimConfig) -> usize {
        (config.accuracy.settle_seconds / DT).ceil() as usize + 2
    }

    #[test]
    fn the_first_rapid_shot_is_exact_and_each_later_one_wider() {
        let config = config();
        let tuning = config.accuracy;
        let mut sim = sim_with(config);

        let shots = rapid(&mut sim, 0.0, 5);

        assert_eq!(shots[0].shown, 0.0);
        assert_eq!(shots[0].offset, (0.0, 0.0), "the first shot is exact");
        assert!(
            shots[..5]
                .windows(2)
                .all(|pair| pair[0].shown < pair[1].shown),
            "the first five shots do not each widen: {shots:?}"
        );
        let one_cooldown = tuning.fire_cap / tuning.settle_seconds * COOLDOWN_TICKS as f32 * DT;
        assert!(
            (shots[1].shown - (tuning.per_shot - one_cooldown)).abs() < 1e-4,
            "the second shot's spread {} is not one shot less one cooldown's fall",
            shots[1].shown
        );
        assert!(
            shots[1..].iter().all(|shot| shot.offset != (0.0, 0.0)),
            "a widened cone drew nothing: {shots:?}"
        );
    }

    #[test]
    fn shots_a_settle_time_apart_are_all_exact() {
        let config = config();
        let wait = settle_ticks(&config);
        let mut sim = sim_with(config);

        let mut shots = Vec::new();
        for _ in 0..5 {
            shots.push(single(&mut sim));
            assert!(
                sim.player_spread() > 0.0,
                "the shot opened nothing to reset"
            );
            idle(&mut sim, 0.0, wait);
        }

        assert!(
            shots
                .iter()
                .all(|shot| shot.shown == 0.0 && shot.offset == (0.0, 0.0)),
            "{shots:?}"
        );
    }

    #[test]
    fn after_a_pause_the_next_shot_is_exact() {
        let config = config();
        let wait = settle_ticks(&config);
        let mut sim = sim_with(config);
        let group = rapid(&mut sim, 0.0, 5);

        let open = sim.player_spread();
        idle(&mut sim, 0.0, wait);
        let closed = sim.player_spread();
        let next = single(&mut sim);

        assert!(
            group[4].shown > 0.0 && open > 0.0,
            "rapid fire opened nothing"
        );
        assert_eq!(closed, 0.0, "the crosshair's gap closes to today's");
        assert_eq!(next.offset, (0.0, 0.0));
    }

    #[test]
    fn moving_and_rapid_fire_add_up_and_stop_at_the_total_cap() {
        let config = config();
        let tuning = config.accuracy;
        let mut walking = sim_with(config.clone());
        idle(&mut walking, 1.0, WARM_UP);
        let mut standing = sim_with(config);

        let moving = rapid(&mut walking, 1.0, 8);
        let still = rapid(&mut standing, 0.0, 8);

        assert!(
            (moving[0].shown - tuning.walk_spread).abs() < 1e-4,
            "walking alone: {}",
            moving[0].shown
        );
        assert!(
            moving[4].shown > moving[0].shown,
            "no wider than walking alone"
        );
        assert!(
            moving[4].shown > still[4].shown,
            "no wider than rapid fire alone"
        );
        assert!(
            moving
                .iter()
                .all(|shot| shot.shown <= tuning.total_cap + 1e-6),
            "past the total cap: {moving:?}"
        );
        assert!(
            (moving[4].shown - tuning.total_cap).abs() < 1e-4,
            "the fifth shot reads {}, the cap is {}",
            moving[4].shown,
            tuning.total_cap
        );
    }

    #[test]
    fn a_round_that_leaves_opens_the_group_in_both_models_and_with_a_blocked_muzzle() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));
        let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));

        for (muzzle, solids) in [("clear", vec![floor]), ("blocked", vec![floor, wall])] {
            for (model, simple) in [("simple", true), ("flight", false)] {
                let mut config = config();
                config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
                    .expect("the placeholder offset is in range");
                let mut sim = SearchlightSim::new(world_with(&solids), Vec3::ZERO, &[], config);
                idle(&mut sim, 0.0, 5);

                sim.tick(&command(0.0, true, simple), DT);

                assert!(
                    sim.drain_feedback().contains(&Feedback::Fired),
                    "{muzzle} {model}: the rifle fired"
                );
                assert!(
                    sim.player_spread() > 0.0,
                    "{muzzle} {model}: the shot left the group closed"
                );
            }
        }
    }

    #[test]
    fn with_the_shipped_tuning_a_shot_exactly_the_settle_time_after_a_capped_burst_is_exact() {
        let roots = moho_core::content::ContentRoots::base(&crate::content_root())
            .expect("the shipped content");
        let shipped = crate::tuning::shipped(&roots, crate::kit::START_KIT_ID)
            .expect("the shipped tuning loads");
        let mut config = config();
        config.accuracy = shipped.accuracy;
        config.cooldown_ticks = shipped.cooldown_ticks;
        let settle = (config.accuracy.settle_seconds * 60.0).round() as usize;
        let mut sim = sim_with(config);
        let burst = rapid(&mut sim, 0.0, 12);

        idle(&mut sim, 0.0, settle - 1);
        let after = single(&mut sim);

        assert!(burst[11].shown > 0.0, "the burst opened nothing");
        assert_eq!(settle, 21);
        assert_eq!(after.shown, 0.0, "{after:?}");
        assert_eq!(after.offset, (0.0, 0.0));
    }

    #[test]
    fn one_pull_held_through_the_cooldown_releases_one_round_and_opens_the_group_once() {
        let mut sim = sim_with(config());
        idle(&mut sim, 0.0, 5);
        sim.drain_feedback();
        let mut fired = 0;

        for _ in 0..COOLDOWN_TICKS {
            sim.tick(&command(0.0, true, false), DT);
            fired += sim
                .drain_feedback()
                .iter()
                .filter(|feedback| **feedback == Feedback::Fired)
                .count();
        }

        let tuning = sim.config().accuracy;
        assert_eq!(fired, 1);
        assert!(sim.player_spread() > 0.0);
        assert!(
            sim.player_spread() <= tuning.per_shot,
            "{} is more than one shot's {}",
            sim.player_spread(),
            tuning.per_shot
        );
    }

    #[test]
    fn a_pull_that_releases_no_round_opens_nothing() {
        let mut no_stats = config();
        no_stats.rounds.clear();
        let mut empty = test_config(rifle_from(mag(30, 0)), vec![]);
        empty.cooldown_ticks = COOLDOWN_TICKS;
        let rows = [
            ("rounds with no stats", no_stats, Feedback::Fired),
            ("an empty magazine", empty, Feedback::Dry),
        ];

        for (row, config, pulled) in rows {
            let mut sim = sim_with(config);
            idle(&mut sim, 0.0, 5);
            sim.drain_feedback();

            sim.tick(&command(0.0, true, false), DT);

            assert!(sim.drain_feedback().contains(&pulled), "{row}");
            assert_eq!(sim.player_spread(), 0.0, "{row}: nothing left the rifle");
        }
    }
}

#[cfg(test)]
mod kick_tests {
    use moho_physics::{CharacterCommand, PITCH_LIMIT};

    use super::super::*;
    use crate::test_support::{DT, long_floor, mag, rifle_from, test_config, world_with};

    /// The rifle's cooldown as shipped: 6 ticks, so a held trigger fires every 0.1 s.
    const COOLDOWN_TICKS: u32 = 6;

    /// Close enough for angles that went through a sine, a tangent and a division.
    const CLOSE: f32 = 1e-5;

    /// Spread is off, so a shot leaves exactly along the (kicked) view and a test can compare it
    /// to the view's direction.
    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        crate::test_support::muzzle_on_the_eye_axis(&mut config);
        config.cooldown_ticks = COOLDOWN_TICKS;
        config.accuracy.per_shot = 0.0;
        config
    }

    fn sim_with(config: SimConfig) -> SearchlightSim {
        SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config)
    }

    fn command(fire: bool, pitch_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta,
                ..CharacterCommand::default()
            },
            fire,
            ..SearchlightCommand::default()
        }
    }

    fn idle(sim: &mut SearchlightSim, ticks: usize) {
        for _ in 0..ticks {
            sim.tick(&command(false, 0.0), DT);
        }
    }

    fn settle_ticks(config: &SimConfig) -> usize {
        (config.accuracy.settle_seconds / DT).ceil() as usize + 2
    }

    /// One shot: the kick the view carried as the tick began, and the round's direction as
    /// `(x, y)` tangents off +Z.
    #[derive(Debug)]
    struct Fired {
        kick_before: f32,
        offset: (f32, f32),
    }

    fn offset_of(sim: &SearchlightSim) -> (f32, f32) {
        let velocity = sim
            .rounds_in_flight()
            .last()
            .expect("a round fired this tick is in the air")
            .flight
            .velocity;
        (velocity.x / velocity.z, velocity.y / velocity.z)
    }

    /// Holds the trigger until `count` rounds have left.
    fn rapid(sim: &mut SearchlightSim, count: usize) -> Vec<Fired> {
        let held = command(true, 0.0);
        let mut shots = Vec::new();
        for _ in 0..count * 10 {
            let kick_before = sim.player_kick();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                shots.push(Fired {
                    kick_before,
                    offset: offset_of(sim),
                });
                if shots.len() == count {
                    break;
                }
            }
        }
        assert_eq!(shots.len(), count, "the burst ran out of ticks");
        shots
    }

    fn single(sim: &mut SearchlightSim) -> Fired {
        rapid(sim, 1).remove(0)
    }

    /// A tick that turns the view by `pitch_delta` without a pull, then the pitch it left.
    fn turn(sim: &mut SearchlightSim, pitch_delta: f32) -> f32 {
        sim.tick(&command(false, pitch_delta), DT);
        sim.player().pitch
    }

    fn assert_close(actual: f32, expected: f32, what: &str) {
        assert!(
            (actual - expected).abs() < CLOSE,
            "{what}: expected {expected}, got {actual}"
        );
    }

    #[test]
    fn a_shot_kicks_the_view_up_and_it_falls_back_to_nothing() {
        let config = config();
        let tuning = config.accuracy;
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        assert_eq!(sim.player_kick(), 0.0, "a settled player is not kicked");

        sim.tick(&command(true, 0.0), DT);

        assert!(sim.drain_feedback().contains(&Feedback::Fired));
        let fall = tuning.kick_cap / tuning.settle_seconds * DT;
        assert_close(
            sim.player_kick(),
            tuning.kick_per_shot - fall,
            "one shot's kick less the tick's fall",
        );
        idle(&mut sim, settle);
        assert_eq!(sim.player_kick(), 0.0, "settled after the settle time");
    }

    #[test]
    fn the_second_rapid_shot_leaves_along_the_kicked_view() {
        let config = config();
        let tuning = config.accuracy;
        let mut sim = sim_with(config);
        idle(&mut sim, 5);

        let shots = rapid(&mut sim, 4);

        assert_eq!(shots[0].offset, (0.0, 0.0), "the first shot is unkicked");
        let cooldown_fall = tuning.kick_cap / tuning.settle_seconds * COOLDOWN_TICKS as f32 * DT;
        assert_close(
            shots[1].kick_before,
            tuning.kick_per_shot - cooldown_fall,
            "the kick the second shot meets",
        );
        for (index, shot) in shots.iter().enumerate().skip(1) {
            assert!(shot.kick_before > 0.0, "shot {index} meets no kick");
            assert_close(
                shot.offset.1,
                shot.kick_before.tan(),
                &format!("shot {index} climb"),
            );
            assert!(
                shot.offset.0.abs() < CLOSE,
                "shot {index} drifted sideways: {:?}",
                shot.offset
            );
        }
        assert!(
            shots
                .windows(2)
                .all(|pair| pair[0].kick_before < pair[1].kick_before),
            "a burst at the shipped cooldown climbs: {shots:?}"
        );
    }

    #[test]
    fn the_kick_adds_to_the_players_own_pitch_and_never_writes_it() {
        let mut sim = sim_with(config());
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.2);

        let shots = rapid(&mut sim, 3);

        for (index, shot) in shots.iter().enumerate() {
            assert_close(
                shot.offset.1,
                (aimed + shot.kick_before).tan(),
                &format!("shot {index}"),
            );
        }
        assert!(shots[2].kick_before > 0.0, "the burst kicked nothing");
        assert_eq!(
            sim.player().pitch,
            aimed,
            "the kick is not in the player's pitch"
        );
    }

    #[test]
    fn after_settling_the_shot_view_is_the_pre_burst_view() {
        let config = config();
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.3);
        let before = single(&mut sim);
        idle(&mut sim, settle);
        let burst = rapid(&mut sim, 3);

        idle(&mut sim, settle);
        assert_eq!(sim.player_kick(), 0.0, "no kick left after the settle time");
        let after = single(&mut sim);

        assert!(burst[2].kick_before > 0.0, "the burst kicked nothing");
        assert_close(before.offset.1, aimed.tan(), "the pre-burst shot");
        assert_eq!(after.kick_before, 0.0, "the view settled");
        assert_close(after.offset.1, aimed.tan(), "the settled shot");
    }

    #[test]
    fn aim_moved_down_during_a_burst_is_kept_after_the_kick_settles() {
        let config = config();
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.2);
        let first = single(&mut sim);
        let lowered = turn(&mut sim, -0.1);
        let burst = rapid(&mut sim, 2);

        idle(&mut sim, settle);
        let after = single(&mut sim);

        assert!(burst[1].kick_before > 0.0, "the burst kicked nothing");
        assert_close(
            lowered,
            aimed - 0.1,
            "the player's pitch fell by the amount",
        );
        assert_close(first.offset.1, aimed.tan(), "the shot before moving down");
        assert_eq!(after.kick_before, 0.0, "the view settled");
        assert_close(
            after.offset.1,
            (aimed - 0.1).tan(),
            "the view is the amount below where it aimed",
        );
        assert_eq!(sim.player().pitch, lowered);
    }

    #[test]
    fn the_players_body_aims_at_the_unkicked_pitch_through_a_burst() {
        let model = Arc::new(
            moho_level::load_model(&crate::assets_root().join(crate::body::PLAYER_BODY))
                .expect("the placeholder player body loads"),
        );
        let gaits = crate::test_support::measured_gaits(&model);
        let mut sim = sim_with(config()).with_player_body(model, gaits);
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 0.3);
        let held = command(true, 0.0);
        let mut highest_kick = 0.0_f32;

        for tick in 0..40 {
            sim.tick(&held, DT);

            highest_kick = highest_kick.max(sim.player_kick());
            let aim = sim
                .player_animator()
                .expect("the sim has a player body")
                .aim_pitch();
            assert_close(aim, aimed, &format!("tick {tick}: the body's aim"));
        }

        assert!(highest_kick > 0.0, "the burst kicked nothing");
    }

    #[test]
    fn kick_at_the_pitch_limit_is_clamped() {
        let mut sim = sim_with(config());
        idle(&mut sim, 5);
        let aimed = turn(&mut sim, 3.0);
        assert_eq!(aimed, PITCH_LIMIT, "the player looks straight up");

        let held = command(true, 0.0);
        let mut climbed = 0;
        for _ in 0..40 {
            let kick_before = sim.player_kick();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                assert_close(
                    velocity.normalize().y,
                    PITCH_LIMIT.sin(),
                    "the shot stays at the limit",
                );
                if kick_before > 0.0 {
                    climbed += 1;
                }
            }
        }

        assert!(climbed >= 2, "only {climbed} shots met a kick");
        assert_eq!(sim.player().pitch, PITCH_LIMIT);
    }

    #[test]
    fn aiming_down_at_the_limit_while_the_kick_settles_never_passes_the_limit() {
        let config = config();
        let settle = settle_ticks(&config);
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let at_limit = turn(&mut sim, 3.0);
        assert_eq!(at_limit, PITCH_LIMIT);
        let burst = rapid(&mut sim, 3);
        assert!(burst[2].kick_before > 0.0, "the burst kicked nothing");
        let lowered = turn(&mut sim, -0.01);
        let held = command(true, 0.0);
        let mut clamped = 0;

        for _ in 0..40 {
            let kick_before = sim.player_kick();
            sim.tick(&held, DT);
            if sim.drain_feedback().contains(&Feedback::Fired) {
                let velocity = sim
                    .rounds_in_flight()
                    .last()
                    .expect("a round fired this tick is in the air")
                    .flight
                    .velocity;
                let wanted = (lowered + kick_before).min(PITCH_LIMIT);
                assert_close(velocity.normalize().y, wanted.sin(), "the shot's climb");
                assert!(velocity.normalize().y <= PITCH_LIMIT.sin() + CLOSE);
                clamped += usize::from(lowered + kick_before > PITCH_LIMIT);
            }
        }

        assert!(clamped >= 1, "no shot was held down by the limit");
        idle(&mut sim, settle);
        assert_eq!(sim.player_kick(), 0.0);
        let after = single(&mut sim);
        assert_close(after.offset.1, lowered.tan(), "the settled shot");
        assert_eq!(sim.player().pitch, lowered);
    }

    #[test]
    fn one_capped_burst_of_the_shipped_tuning_is_exactly_settled_after_the_settle_ticks() {
        let roots = moho_core::content::ContentRoots::base(&crate::content_root())
            .expect("the shipped content");
        let shipped = crate::tuning::shipped(&roots, crate::kit::START_KIT_ID)
            .expect("the shipped tuning loads");
        let mut config = config();
        config.accuracy = shipped.accuracy;
        config.cooldown_ticks = shipped.cooldown_ticks;
        let ticks = (config.accuracy.settle_seconds / DT).ceil() as usize;
        let mut sim = sim_with(config);
        idle(&mut sim, 5);
        let burst = rapid(&mut sim, 12);
        assert!(burst[11].kick_before > 0.0, "the burst kicked nothing");

        idle(&mut sim, ticks);

        assert_eq!(sim.player_kick(), 0.0, "residue after {ticks} ticks");
    }

    fn leaning(fire: bool, pitch_delta: f32) -> SearchlightCommand {
        SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..command(fire, pitch_delta)
        }
    }

    /// A sim leaned fully right with the muzzle off the eye's axis, so the roll and the shift
    /// show in where a round starts.
    fn leaned_sim(kick_per_shot: f32) -> SearchlightSim {
        let mut config = config();
        config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
            .expect("the placeholder offset is in range");
        config.accuracy.kick_per_shot = kick_per_shot;
        config.lean.blend_seconds = 0.1;
        let mut sim = sim_with(config);
        for _ in 0..40 {
            sim.tick(&leaning(false, 0.0), DT);
        }
        assert!(sim.player_lean().amount() > 0.99, "the lean never settled");
        sim
    }

    #[test]
    fn a_kicked_shot_while_leaning_is_the_leaned_shot_of_a_view_raised_by_the_kick() {
        let mut kicked = leaned_sim(0.02);
        let mut plain = leaned_sim(0.0);
        let held = leaning(true, 0.0);
        let mut second = None;
        let mut fired = 0;
        for _ in 0..40 {
            let kick_before = kicked.player_kick();
            kicked.tick(&held, DT);
            if kicked.drain_feedback().contains(&Feedback::Fired) {
                fired += 1;
                if fired == 2 {
                    second = Some((kick_before, kicked.rounds_in_flight().last().cloned()));
                    break;
                }
            }
        }
        let (kick_before, round) = second.expect("a second shot left");
        let round = round.expect("the second round is in the air");
        assert!(kick_before > 0.0, "the second shot met no kick");

        plain.tick(&leaning(false, kick_before), DT);
        plain.tick(&held, DT);

        assert!(plain.drain_feedback().contains(&Feedback::Fired));
        let reference = plain
            .rounds_in_flight()
            .last()
            .expect("the reference round is in the air");
        assert!(
            round.flight.position.distance(reference.flight.position) < 1e-5,
            "the kicked round starts at {:?}, the raised view's at {:?}",
            round.flight.position,
            reference.flight.position
        );
        assert!(
            round.flight.velocity.distance(reference.flight.velocity) < 1e-2,
            "the kicked round flies {:?}, the raised view's {:?}",
            round.flight.velocity,
            reference.flight.velocity
        );
    }

    #[test]
    fn the_kick_settles_on_the_same_schedule_standing_or_walking() {
        let mut standing = sim_with(config());
        let mut walking = sim_with(config());
        let walk = SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        let walk_and_fire = SearchlightCommand { fire: true, ..walk };
        idle(&mut standing, 10);
        for _ in 0..10 {
            walking.tick(&walk, DT);
        }

        standing.tick(&command(true, 0.0), DT);
        walking.tick(&walk_and_fire, DT);

        assert!(walking.player_spread() > 0.0, "the walker has spread");
        for tick in 0..30 {
            assert_eq!(
                standing.player_kick().to_bits(),
                walking.player_kick().to_bits(),
                "tick {tick}: the kick"
            );
            standing.tick(&command(false, 0.0), DT);
            walking.tick(&walk, DT);
        }
        assert_eq!(walking.player_kick(), 0.0);
    }

    #[test]
    fn rapid_fire_replays_match_view_and_rounds() {
        let script = |tick: usize| {
            let pitch_delta = match tick {
                8 => 0.1,
                31 => -0.05,
                _ => 0.0,
            };
            command(tick >= 5, pitch_delta)
        };
        let mut first = sim_with(config());
        let mut second = sim_with(config());
        let mut fired = 0;
        let mut kicked = 0;

        for tick in 0..90 {
            first.tick(&script(tick), DT);
            second.tick(&script(tick), DT);

            assert_eq!(first.player(), second.player(), "tick {tick}: the view");
            assert_eq!(
                first.player_kick().to_bits(),
                second.player_kick().to_bits(),
                "tick {tick}: the kick"
            );
            let velocities = |sim: &SearchlightSim| -> Vec<Vec3> {
                sim.rounds_in_flight()
                    .iter()
                    .map(|round| round.flight.velocity)
                    .collect()
            };
            assert_eq!(
                velocities(&first),
                velocities(&second),
                "tick {tick}: rounds"
            );
            let feedback = first.drain_feedback();
            assert_eq!(feedback, second.drain_feedback(), "tick {tick}: feedback");
            fired += feedback.iter().filter(|f| **f == Feedback::Fired).count();
            kicked += usize::from(first.player_kick() > 0.0);
        }

        assert!(fired >= 10, "only {fired} rounds fired");
        assert!(kicked > 60, "the view was kicked on only {kicked} ticks");
    }

    #[test]
    fn a_pull_that_releases_no_round_kicks_nothing() {
        let mut no_stats = config();
        no_stats.rounds.clear();
        let mut empty = test_config(rifle_from(mag(30, 0)), vec![]);
        empty.cooldown_ticks = COOLDOWN_TICKS;
        let rows = [
            ("rounds with no stats", no_stats, Feedback::Fired),
            ("an empty magazine", empty, Feedback::Dry),
        ];

        for (row, config, pulled) in rows {
            let mut sim = sim_with(config);
            idle(&mut sim, 5);
            sim.drain_feedback();

            sim.tick(&command(true, 0.0), DT);

            assert!(sim.drain_feedback().contains(&pulled), "{row}");
            assert_eq!(sim.player_kick(), 0.0, "{row}: nothing left the rifle");
        }
    }

    #[test]
    fn a_round_that_leaves_kicks_the_view_in_both_models_and_with_a_blocked_muzzle() {
        let floor = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));
        let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));

        for (muzzle, solids) in [("clear", vec![floor]), ("blocked", vec![floor, wall])] {
            for (model, simple) in [("simple", true), ("flight", false)] {
                let mut config = config();
                config.muzzle = searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87)
                    .expect("the placeholder offset is in range");
                let mut sim = SearchlightSim::new(world_with(&solids), Vec3::ZERO, &[], config);
                idle(&mut sim, 5);
                let pull = SearchlightCommand {
                    simple,
                    ..command(true, 0.0)
                };

                sim.tick(&pull, DT);

                assert!(
                    sim.drain_feedback().contains(&Feedback::Fired),
                    "{muzzle} {model}: the rifle fired"
                );
                assert!(
                    sim.player_kick() > 0.0,
                    "{muzzle} {model}: the shot left the view unkicked"
                );
            }
        }
    }
}

#[cfg(test)]
mod muzzle_tests {
    use moho_physics::CharacterCommand;

    use super::super::*;
    use crate::test_support::{
        DT, arena_with_controls, long_floor, mag, rifle_from, run_until_settled, test_config,
        world_with,
    };

    const FLOOR: (Vec3, Vec3) = (Vec3::new(-30.0, -1.0, -30.0), Vec3::new(30.0, 0.0, 400.0));

    fn config() -> SimConfig {
        let mut config = test_config(rifle_from(mag(400, 400)), vec![]);
        // These tests are about where the muzzle sits and the line from it; a kick would turn the
        // view between shots.
        config.accuracy.kick_per_shot = 0.0;
        config.move_settings.max_speed = 1.0;
        config.move_settings.friction = 100.0;
        config.move_settings.ground_accel = 1000.0;
        config
    }

    /// A sim with the player at the origin facing +Z, settled on the floor of `world`.
    fn settled(world: PhysicsWorld, dummies: &[Vec3], config: SimConfig) -> SearchlightSim {
        let mut sim = SearchlightSim::new(world, Vec3::ZERO, dummies, config);
        for _ in 0..5 {
            sim.tick(&SearchlightCommand::default(), DT);
        }
        sim.drain_feedback();
        sim
    }

    fn pull(simple: bool) -> SearchlightCommand {
        SearchlightCommand {
            fire: true,
            simple,
            ..SearchlightCommand::default()
        }
    }

    /// The configured offset in world axes for a level view facing +Z, where right is -X.
    fn level_offset(config: &SimConfig) -> Vec3 {
        let muzzle = config.muzzle;
        Vec3::new(-muzzle.side(), -muzzle.down(), muzzle.forward())
    }

    fn near(a: Vec3, b: Vec3, tolerance: f32) -> bool {
        a.distance(b) < tolerance
    }

    fn impacts(feedback: &[Feedback]) -> Vec<Vec3> {
        feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::Impact { point, .. } => Some(*point),
                _ => None,
            })
            .collect()
    }

    fn hits(feedback: &[Feedback]) -> Vec<(u16, BodyPart)> {
        feedback
            .iter()
            .filter_map(|fb| match fb {
                Feedback::Hit { target, part, .. } => Some((*target, *part)),
                _ => None,
            })
            .collect()
    }

    /// Fires `simple` or in flight and returns the feedback until the shot has landed: the firing
    /// tick alone in Simple, else every tick until no round is in the air.
    fn shoot(sim: &mut SearchlightSim, simple: bool) -> Vec<Feedback> {
        if simple {
            sim.tick(&pull(true), DT);
            sim.drain_feedback()
        } else {
            run_until_settled(sim, &pull(false))
        }
    }

    #[test]
    fn a_fired_round_starts_right_of_below_and_ahead_of_the_eye() {
        let config = config();
        let offset = config.muzzle;
        let mut sim = settled(long_floor(), &[], config);
        let eye = sim.player_eye();

        sim.tick(&pull(false), DT);

        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        let from = trace.from - eye;
        assert!(
            (-from.x - offset.side()).abs() < 1e-4,
            "right of the eye (-X facing +Z) by {}, got {from:?}",
            offset.side()
        );
        assert!(
            (-from.y - offset.down()).abs() < 1e-4,
            "below the eye by {}, got {from:?}",
            offset.down()
        );
        assert!(
            (from.z - offset.forward()).abs() < 1e-4,
            "ahead of the eye by {}, got {from:?}",
            offset.forward()
        );
        let in_flight = sim.rounds_in_flight();
        assert_eq!(in_flight.len(), 1);
        assert!(near(in_flight[0].flight.position, trace.from, 1e-4));
    }

    #[test]
    fn a_settled_simple_shot_strikes_the_crosshair_point_at_each_distance() {
        for distance in [5.0, 20.0, 50.0] {
            let wall = (
                Vec3::new(-10.0, 0.0, distance),
                Vec3::new(10.0, 4.0, distance + 0.5),
            );
            let mut sim = settled(world_with(&[FLOOR, wall]), &[], config());
            let eye = sim.player_eye();

            let feedback = shoot(&mut sim, true);

            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{distance} m: {feedback:?}");
            let crosshair_point = Vec3::new(eye.x, eye.y, distance);
            assert!(
                near(struck[0], crosshair_point, 0.01),
                "{distance} m: struck {:?}, the crosshair is on {crosshair_point:?}",
                struck[0]
            );
        }
    }

    #[test]
    fn a_settled_flying_round_lands_on_the_crosshair_point_less_its_drop() {
        let distance = 20.0;
        let wall = (
            Vec3::new(-10.0, 0.0, distance),
            Vec3::new(10.0, 4.0, distance + 0.5),
        );
        let mut sim = settled(world_with(&[FLOOR, wall]), &[], config());
        let eye = sim.player_eye();

        let feedback = shoot(&mut sim, false);

        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{feedback:?}");
        // The test round leaves at 940 m/s and the 1/s drag sheds under 5% over 20 m, so it
        // never travels slower than this on the way; the longest flight gives the largest drop.
        let slowest_speed = 900.0_f32;
        let drop = 0.5 * 18.0 * (distance / slowest_speed).powi(2);
        assert!(
            (struck[0].x - eye.x).abs() < 0.01,
            "off the crosshair sideways: {:?}",
            struck[0]
        );
        assert!(
            struck[0].y <= eye.y + 0.01 && struck[0].y >= eye.y - drop - 0.01,
            "struck at height {}, the crosshair is at {} with {drop} m of drop",
            struck[0].y,
            eye.y
        );
        assert!((struck[0].z - distance).abs() < 0.01, "{:?}", struck[0]);
    }

    #[test]
    fn a_shot_aimed_at_a_dummys_head_hits_its_head_in_both_modes() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let mut sim = settled(world_with(&[FLOOR]), &[Vec3::new(0.0, 0.0, 20.0)], config());

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [(0, BodyPart::Head)], "{mode}");
        }
    }

    #[test]
    fn a_muzzle_inside_a_wall_lip_the_eye_clears_strikes_the_lip_at_once() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let config = config();
            let offset = level_offset(&config);
            let lip = (Vec3::new(-5.0, 0.0, 0.5), Vec3::new(5.0, 1.5, 1.5));
            let dummy = Vec3::new(0.0, 0.0, 10.0);
            let mut sim = settled(world_with(&[FLOOR, lip]), &[dummy], config);
            let eye = sim.player_eye();
            let health = sim.dummy_body(0).expect("a dummy stands").health();
            assert!(eye.y > 1.5, "the eye clears the lip: {eye:?}");

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
            assert_eq!(
                sim.dummy_body(0).expect("a dummy stands").health(),
                health,
                "{mode}"
            );
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            let along = (0.5 - eye.z) / offset.z;
            let on_the_lip = eye + offset * along;
            assert!(
                near(struck[0], on_the_lip, 0.01),
                "{mode}: struck {:?}, the eye-to-muzzle line meets the lip at {on_the_lip:?}",
                struck[0]
            );
            if simple {
                assert!(sim.rounds_in_flight().is_empty(), "{mode}");
            }
        }
    }

    #[test]
    fn a_muzzle_past_a_wall_the_player_hugs_strikes_the_wall_at_once() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let config = config();
            let offset = level_offset(&config);
            let wall = (Vec3::new(-5.0, 0.0, 0.43), Vec3::new(5.0, 4.0, 0.53));
            let dummy = Vec3::new(0.0, 0.0, 3.0);
            let mut sim = settled(world_with(&[FLOOR, wall]), &[dummy], config);
            let eye = sim.player_eye();
            let health = sim.dummy_body(0).expect("a dummy stands").health();
            assert!(offset.z > 0.53, "the muzzle is past the wall");

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
            assert_eq!(
                sim.dummy_body(0).expect("a dummy stands").health(),
                health,
                "{mode}"
            );
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            let on_the_near_face = eye + offset * ((0.43 - eye.z) / offset.z);
            assert!(
                near(struck[0], on_the_near_face, 0.01),
                "{mode}: struck {:?}, the eye-to-muzzle line meets the near face at {on_the_near_face:?}",
                struck[0]
            );
            if simple {
                assert!(sim.rounds_in_flight().is_empty(), "{mode}");
            }
        }
    }

    #[test]
    fn a_lip_several_metres_out_that_the_eye_line_clears_takes_the_aimed_round() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let config = config();
            let offset = level_offset(&config);
            let lip = (
                Vec3::new(-5.0, 0.0, 3.0),
                Vec3::new(5.0, config.character_body.standing.eye_height - 0.1, 4.0),
            );
            let dummy = Vec3::new(0.0, 0.0, 10.0);
            let mut sim = settled(world_with(&[FLOOR, lip]), &[dummy], config);
            let eye = sim.player_eye();
            assert!(eye.y > lip.1.y, "the eye line clears the lip: {eye:?}");
            let health = sim.dummy_body(0).expect("a dummy stands").health();

            let feedback = shoot(&mut sim, simple);

            assert_eq!(hits(&feedback), [], "{mode}: the dummy was hit");
            assert_eq!(
                sim.dummy_body(0).expect("a dummy stands").health(),
                health,
                "{mode}"
            );
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            // The crosshair is on the dummy's head, whose front face is 0.12 m short of 10 m.
            let muzzle = eye + offset;
            let aim = Vec3::new(eye.x, eye.y, 10.0 - 0.12);
            let on_the_lip = muzzle + (aim - muzzle) * ((3.0 - muzzle.z) / (aim.z - muzzle.z));
            assert!(
                near(struck[0], on_the_lip, 0.02),
                "{mode}: struck {:?}, the muzzle-to-aim line meets the lip at {on_the_lip:?}",
                struck[0]
            );
        }
    }

    #[test]
    fn a_turned_and_pitched_view_places_the_muzzle_in_its_own_basis() {
        let config = config();
        let offset = config.muzzle;
        let mut sim = settled(long_floor(), &[], config);
        let (yaw, pitch) = (std::f32::consts::FRAC_PI_2, 0.3_f32);
        sim.tick(
            &SearchlightCommand {
                movement: CharacterCommand {
                    yaw_delta: yaw,
                    pitch_delta: pitch,
                    ..CharacterCommand::default()
                },
                ..SearchlightCommand::default()
            },
            DT,
        );
        sim.drain_feedback();
        let state = sim.player();
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        let eye = sim.player_eye();
        assert!(
            forward.x > 0.9 && forward.y > 0.25,
            "the view turned to +X and looks up: {forward:?}"
        );

        sim.tick(&pull(false), DT);

        // Hand-computed: at yaw 90 degrees the view faces +X, so right (forward x Y) is +Z; the
        // pitch tips forward up and the view's up back toward -X.
        let (sin, cos) = (pitch.sin(), pitch.cos());
        let forward = Vec3::new(cos, sin, 0.0);
        let right = Vec3::new(0.0, 0.0, 1.0);
        let up = Vec3::new(-sin, cos, 0.0);
        let expected =
            eye + right * offset.side() - up * offset.down() + forward * offset.forward();
        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        assert!(
            near(trace.from, expected, 1e-4),
            "left from {:?}, expected {expected:?}",
            trace.from
        );
    }

    #[test]
    fn a_near_miss_is_counted_along_the_muzzle_line_not_the_eye_line() {
        let mut config = config();
        config.enemy.near_miss_radius = 1.5;
        config.enemy.sight_range = 0.5;
        config.enemy.patrol_speed = 0.0;
        // Nothing is under the crosshair, so the shot runs from the muzzle toward the point 100 m
        // out. At the enemy's 12 m the eye line passes 1.53 m from its centre (outside the
        // 1.5 m radius) and the muzzle line 1.34 m from it (inside).
        let enemy = Vec3::new(-1.35, 0.0, 12.0);
        let arena = crate::test_support::arena_with(&[], Vec3::ZERO, &[enemy], &[enemy]);
        let mut sim = SearchlightSim::start(arena, config);
        for _ in 0..5 {
            sim.tick(&SearchlightCommand::default(), DT);
        }
        sim.drain_feedback();

        sim.tick(&pull(true), DT);

        let target = &sim.targets[sim.dummy_count];
        assert!(
            target.near_misses > 0 || target.under_fire.is_some(),
            "the shot from the muzzle passed the enemy within its radius and was not counted"
        );
    }

    #[test]
    fn with_nothing_under_the_crosshair_the_round_flies_through_the_convergence_point() {
        let config = config();
        let offset = level_offset(&config);
        let mut sim = settled(long_floor(), &[], config);
        let eye = sim.player_eye();

        sim.tick(&pull(false), DT);

        let &[trace] = sim.round_traces() else {
            panic!("expected one trace: {:?}", sim.round_traces());
        };
        let muzzle = eye + offset;
        let convergence_point = eye + Vec3::Z * 100.0;
        let heading = trace.heading.normalize();
        let to_point = convergence_point - muzzle;
        assert!(to_point.dot(heading) > 0.0, "{heading:?}");
        let miss = to_point.cross(heading).length();
        assert!(
            miss < 1e-3,
            "the heading {heading:?} from {muzzle:?} passes {miss} m from {convergence_point:?}"
        );
    }

    #[test]
    fn a_leaned_muzzle_turns_with_the_view_roll() {
        for side in [LeanSide::Right, LeanSide::Left] {
            let config = config();
            let tuning = config.lean;
            let offset = level_offset(&config);
            let mut sim = settled(long_floor(), &[], config);
            let leaning = SearchlightCommand {
                lean: Some(side),
                ..SearchlightCommand::default()
            };
            for _ in 0..40 {
                sim.tick(&leaning, DT);
            }
            sim.drain_feedback();

            sim.tick(
                &SearchlightCommand {
                    fire: true,
                    ..leaning
                },
                DT,
            );

            let lean = sim.player_lean();
            assert_eq!(lean.amount().abs(), 1.0, "{side:?}: a full lean");
            let &[trace] = sim.round_traces() else {
                panic!("expected one trace: {:?}", sim.round_traces());
            };
            let rolled = Quat::from_axis_angle(Vec3::Z, lean.roll(&tuning)) * offset;
            let expected = sim.player_eye() + rolled;
            assert!(
                near(trace.from, expected, 1e-4),
                "{side:?}: left from {:?}, expected {expected:?}",
                trace.from
            );
        }
    }

    /// A sim whose eye is level with the centre of dummy 0's torso, the player at the origin
    /// facing +Z and the dummy standing on `z`, with a wall 3 m out behind it.
    fn torso_level_sim_with_dummy_at(z: f32) -> SearchlightSim {
        let mut config = config();
        crate::test_support::set_eye_above_centre(&mut config, 0.25);
        let behind = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.5));
        settled(
            world_with(&[FLOOR, behind]),
            &[Vec3::new(0.0, 0.0, z)],
            config,
        )
    }

    #[test]
    fn a_muzzle_inside_a_body_at_point_blank_hits_that_body_once_and_nothing_behind_it() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            // The torso's front face is 0.12 m short of the dummy's centre: 0.6 m from the eye.
            let mut sim = torso_level_sim_with_dummy_at(0.72);

            let feedback = shoot(&mut sim, simple);

            assert_eq!(
                hits(&feedback),
                [(0, BodyPart::Torso)],
                "{mode}: {feedback:?}"
            );
            assert_eq!(impacts(&feedback), [], "{mode}");
        }
    }

    #[test]
    fn a_body_nearer_than_the_floor_but_beyond_the_muzzle_is_hit() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            // The torso's front face is 0.95 m out: past the muzzle (0.87 m), short of the 1 m
            // floor, so the aim point is clamped to 1 m, inside the body.
            let mut sim = torso_level_sim_with_dummy_at(1.07);

            let feedback = shoot(&mut sim, simple);

            assert_eq!(
                hits(&feedback),
                [(0, BodyPart::Torso)],
                "{mode}: {feedback:?}"
            );
            assert_eq!(impacts(&feedback), [], "{mode}");
        }
    }

    /// Fires from a view pitched by `pitch_delta` (clamped by the sim) standing in the open and
    /// returns the first trace of the round when it flies, with all feedback until it landed.
    fn fire_pitched(pitch_delta: f32, simple: bool) -> (Option<RoundTrace>, Vec<Feedback>) {
        let mut sim = settled(world_with(&[FLOOR]), &[], config());
        let look = SearchlightCommand {
            movement: CharacterCommand {
                pitch_delta,
                ..CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        sim.tick(&look, DT);
        sim.drain_feedback();
        sim.tick(&pull(simple), DT);
        let first = sim.round_traces().first().copied();
        let mut feedback = sim.drain_feedback();
        for _ in 0..600 {
            if sim.rounds_in_flight().is_empty() {
                break;
            }
            sim.tick(&SearchlightCommand::default(), DT);
            feedback.extend(sim.drain_feedback());
        }
        (first, feedback)
    }

    #[test]
    fn looking_straight_down_the_round_strikes_the_floor_not_the_player() {
        for (mode, simple) in [("simple", true), ("flight", false)] {
            let (first, feedback) = fire_pitched(-10.0, simple);

            if let Some(trace) = first {
                assert!(
                    trace.from.is_finite() && trace.heading.is_finite(),
                    "{mode}: {trace:?}"
                );
            } else {
                assert!(simple, "{mode}: no round flew");
            }
            let struck = impacts(&feedback);
            assert_eq!(struck.len(), 1, "{mode}: {feedback:?}");
            assert!(struck[0].is_finite(), "{mode}: {:?}", struck[0]);
            assert!(
                struck[0].y.abs() < 0.05,
                "{mode}: not on the floor: {:?}",
                struck[0]
            );
            assert!(
                struck[0].x.abs() < 2.0 && struck[0].z.abs() < 2.0,
                "{mode}: not below the player: {:?}",
                struck[0]
            );
            assert_eq!(hits(&feedback), [], "{mode}");
        }
    }

    #[test]
    fn looking_straight_up_the_round_flies_with_a_finite_heading() {
        let (first, _) = fire_pitched(10.0, false);

        let trace = first.expect("a round flew");
        assert!(trace.from.is_finite(), "{trace:?}");
        assert!(
            trace.heading.is_finite() && trace.heading.length() > 0.0,
            "{trace:?}"
        );
        assert!(trace.heading.normalize().y > 0.99, "{trace:?}");
    }

    #[test]
    fn looking_straight_up_a_simple_shot_is_finite_and_strikes_nothing() {
        let (_, feedback) = fire_pitched(10.0, true);

        assert!(feedback.contains(&Feedback::Fired), "{feedback:?}");
        assert_eq!(impacts(&feedback), []);
        assert_eq!(hits(&feedback), []);
    }

    #[test]
    fn a_turned_and_fully_leaned_simple_shot_strikes_the_crosshair_point() {
        let mut sim = settled(
            world_with(&[
                FLOOR,
                (Vec3::new(10.0, 0.0, -10.0), Vec3::new(10.5, 4.0, 10.0)),
            ]),
            &[],
            config(),
        );
        let turn_and_lean = SearchlightCommand {
            movement: CharacterCommand {
                yaw_delta: std::f32::consts::FRAC_PI_2,
                ..CharacterCommand::default()
            },
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        sim.tick(&turn_and_lean, DT);
        let leaning = SearchlightCommand {
            lean: Some(LeanSide::Right),
            ..SearchlightCommand::default()
        };
        for _ in 0..40 {
            sim.tick(&leaning, DT);
        }
        sim.drain_feedback();
        assert_eq!(sim.player_lean().amount(), 1.0, "a full lean");
        let eye = sim.player_eye();

        sim.tick(
            &SearchlightCommand {
                fire: true,
                simple: true,
                ..leaning
            },
            DT,
        );

        let feedback = sim.drain_feedback();
        let struck = impacts(&feedback);
        assert_eq!(struck.len(), 1, "{feedback:?}");
        let crosshair_point = Vec3::new(10.0, eye.y, eye.z);
        assert!(
            near(struck[0], crosshair_point, 0.01),
            "struck {:?}, the crosshair is on {crosshair_point:?}",
            struck[0]
        );
    }

    #[test]
    fn a_moving_shot_scatters_around_the_muzzle_to_crosshair_line() {
        let mut config = config();
        // Narrower than the 0.01 rad between the eye line and the muzzle line at the wall, so a
        // shot scattered around the wrong line is outside the spread every time.
        config.accuracy.walk_spread = 0.005;
        // Rapid fire would widen the cone past that gap; this test is about walking spread.
        config.accuracy.per_shot = 0.0;
        let offset = level_offset(&config);
        let wall = (Vec3::new(-30.0, 0.0, 30.0), Vec3::new(30.0, 4.0, 30.5));
        let mut sim = settled(world_with(&[FLOOR, wall]), &[], config);
        let stride = |fire: bool| SearchlightCommand {
            movement: CharacterCommand {
                forward: 1.0,
                ..CharacterCommand::default()
            },
            fire,
            ..SearchlightCommand::default()
        };
        for _ in 0..10 {
            sim.tick(&stride(false), DT);
        }
        let mut shots = 0;
        let mut widest = 0.0_f32;

        for _ in 0..150 {
            sim.tick(&stride(true), DT);
            if !sim.drain_feedback().contains(&Feedback::Fired) {
                continue;
            }
            shots += 1;
            let eye = sim.player_eye();
            let line = (Vec3::new(eye.x, eye.y, 30.0) - (eye + offset)).normalize();
            let shot = sim
                .rounds_in_flight()
                .last()
                .expect("a round fired this tick is in the air")
                .flight
                .velocity
                .normalize();
            let angle = shot.dot(line).clamp(-1.0, 1.0).acos();
            assert!(
                angle <= sim.player_spread() + 1e-4,
                "shot {shots}: {angle} rad off the muzzle line, spread {}",
                sim.player_spread()
            );
            widest = widest.max(angle);
        }

        assert!(shots >= 30, "only {shots} shots fired");
        assert!(widest > 0.0, "a walking shot never scattered");
    }

    #[test]
    fn use_still_reaches_from_the_eye() {
        let post = |distance: f32| {
            (
                Vec3::new(-0.3, 0.0, distance),
                Vec3::new(0.3, 2.0, distance + 0.4),
            )
        };
        let sim_with_post = |distance: f32| {
            let arena = arena_with_controls(&[], Vec3::ZERO, &[], &[], &[post(distance)]);
            let mut sim = SearchlightSim::with_start(arena, config(), Start::Empty);
            sim.tick(&SearchlightCommand::default(), DT);
            sim
        };
        let within = sim_with_post(1.95);
        let beyond = sim_with_post(2.1);

        let (origin, _, strike) = within
            .use_ray(USE_REACH)
            .expect("a living player has a use ray");

        assert_eq!(origin, within.player_eye());
        let strike = strike.expect("the post is within reach of the eye");
        assert!(
            (strike.distance - 1.95).abs() < 1e-3,
            "measured from the eye, not the muzzle: {}",
            strike.distance
        );
        assert_eq!(within.use_target(), Some(UseTarget::Control(0)));
        assert_eq!(beyond.control_in_reach(), None, "2.1 m from the eye");
        assert_eq!(beyond.use_target(), None);
    }
}
