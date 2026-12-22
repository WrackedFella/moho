//! A reload in stages: remove the magazine, seat a new one, charge when the chamber is empty.
//!
//! The firearm's own state is the progress of a reload, so a plan is made from it each time a
//! reload starts and a cut reload needs no saved record.

use crate::firearm::Firearm;

/// One part of a reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    /// The magazine comes out of the well.
    Remove,
    /// A magazine goes into the empty well.
    Seat,
    /// A round is chambered from the magazine.
    Charge,
}

/// How many ticks each stage takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StageTicks {
    /// Ticks the remove stage takes.
    pub remove: u32,
    /// Ticks the seat stage takes.
    pub seat: u32,
    /// Ticks the charge stage takes.
    pub charge: u32,
}

impl StageTicks {
    /// The ticks `stage` takes.
    #[must_use]
    pub fn of(&self, stage: Stage) -> u32 {
        match stage {
            Stage::Remove => self.remove,
            Stage::Seat => self.seat,
            Stage::Charge => self.charge,
        }
    }
}

/// The stages a reload still has to do, in order; never empty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReloadPlan {
    stages: &'static [Stage],
}

impl ReloadPlan {
    /// The stages left from `firearm`'s state, or `None` when no reload starts. `has_spare` is
    /// whether the rig holds a magazine the firearm takes.
    ///
    /// - magazine in and chamber loaded: remove, seat (needs a spare);
    /// - magazine in with rounds and chamber empty: charge;
    /// - magazine in, empty, chamber empty: remove, seat, charge (needs a spare);
    /// - no magazine: seat, then charge when the chamber is empty (needs a spare).
    #[must_use]
    pub fn for_firearm(firearm: &Firearm, has_spare: bool) -> Option<Self> {
        let stages: &'static [Stage] = match firearm.magazine() {
            Some(_) if firearm.is_chambered() => &[Stage::Remove, Stage::Seat],
            Some(magazine) if magazine.rounds() > 0 => &[Stage::Charge],
            Some(_) => &[Stage::Remove, Stage::Seat, Stage::Charge],
            None if firearm.is_chambered() => &[Stage::Seat],
            None => &[Stage::Seat, Stage::Charge],
        };
        (has_spare || stages == [Stage::Charge]).then_some(Self { stages })
    }

    /// [`Self::for_firearm`] for a reload that seats a magazine already in hand: `None` when
    /// the plan has no seat in it, a charge alone or nothing to do.
    #[must_use]
    pub fn for_staged(firearm: &Firearm) -> Option<Self> {
        Self::for_firearm(firearm, true).filter(|plan| plan.stages.contains(&Stage::Seat))
    }

    /// The stages, in the order they run.
    #[must_use]
    pub fn stages(&self) -> &[Stage] {
        self.stages
    }
}

/// What one tick of a [`Reload`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// The running stage goes on.
    Running,
    /// A stage that is not the last ended on this tick; the next one starts on the next.
    StageDone(Stage),
    /// The last stage ended on this tick: the reload is over.
    Done(Stage),
}

/// A reload under way: its plan, the stage running and the ticks that stage has run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reload {
    plan: ReloadPlan,
    ticks: StageTicks,
    running: usize,
    elapsed: u32,
}

impl Reload {
    /// A reload of `plan` at its first stage, each stage taking its time from `ticks`.
    #[must_use]
    pub fn start(plan: ReloadPlan, ticks: StageTicks) -> Self {
        Self {
            plan,
            ticks,
            running: 0,
            elapsed: 0,
        }
    }

    /// The stage running.
    #[must_use]
    pub fn stage(&self) -> Stage {
        self.plan.stages[self.running]
    }

    /// The ticks the running stage takes.
    #[must_use]
    pub fn stage_ticks(&self) -> u32 {
        self.ticks.of(self.stage())
    }

    /// The ticks the running stage has run: 0 as it starts, and again as the next one starts.
    #[must_use]
    pub fn elapsed(&self) -> u32 {
        self.elapsed
    }

    /// Runs one tick. A stage ends on the tick that is its n-th, and a stage of zero ticks on
    /// its first; the next stage then starts from no elapsed time.
    pub fn step(&mut self) -> Step {
        self.elapsed = self.elapsed.saturating_add(1);
        let stage = self.stage();
        if self.elapsed < self.ticks.of(stage) {
            return Step::Running;
        }
        self.elapsed = 0;
        if self.running + 1 == self.plan.stages.len() {
            Step::Done(stage)
        } else {
            self.running += 1;
            Step::StageDone(stage)
        }
    }

    /// Drops the running stage, which restarts from its beginning at the next reload, and
    /// gives it back. Stages already done stay done in the firearm and the loadout.
    pub fn interrupt(self) -> Stage {
        self.stage()
    }
}

/// What one tick of a [`Check`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckStep {
    /// The check goes on.
    Running,
    /// The player looks at the magazine on this tick.
    Look,
    /// The last tick of the check, the look having landed before: it is over.
    Done,
    /// The look tick is also the last tick: the player looks and the check ends.
    LookDone,
}

/// A magazine check under way: it takes `check_ticks` and looks at the magazine on its look tick.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    ticks: u32,
    look_tick: u32,
    elapsed: u32,
}

impl Check {
    /// A check of `ticks` ticks that looks at `look_at` of the way through.
    #[must_use]
    pub fn start(ticks: u32, look_at: crate::weapon::CheckLookAt) -> Self {
        let last = ticks.max(1);
        // `look_at` is within 0 to 1, so the product is within 0 to `ticks` (up to float rounding
        // for very large `ticks`), and the clamp keeps the result in range.
        let rounded = (ticks as f32 * look_at.get()).round() as u32;
        Self {
            ticks,
            look_tick: rounded.clamp(1, last),
            elapsed: 0,
        }
    }

    /// The ticks the check takes.
    #[must_use]
    pub fn ticks(&self) -> u32 {
        self.ticks
    }

    /// The tick, counted from 1 as the first one after the press, the look lands on: the check's
    /// ticks times its look point, rounded, within 1 and the last tick.
    #[must_use]
    pub fn look_tick(&self) -> u32 {
        self.look_tick
    }

    /// The ticks the check has run.
    #[must_use]
    pub fn elapsed(&self) -> u32 {
        self.elapsed
    }

    /// Runs one tick. The look lands once: on the look tick, which is also the last tick when
    /// the check looks at its very end or takes no ticks.
    pub fn step(&mut self) -> CheckStep {
        self.elapsed = self.elapsed.saturating_add(1);
        let last = self.elapsed >= self.ticks;
        match (self.elapsed == self.look_tick, last) {
            (true, true) => CheckStep::LookDone,
            (true, false) => CheckStep::Look,
            (false, true) => CheckStep::Done,
            (false, false) => CheckStep::Running,
        }
    }

    /// Cuts the check; whether the look had already landed.
    #[must_use]
    pub fn cancel(&self) -> bool {
        self.elapsed >= self.look_tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::item::ItemId;
    use crate::magazine::Magazine;
    use crate::test_support::{mag, mag_of, rifle_well};
    use proptest::prelude::*;

    fn rifle_with(magazine: Magazine) -> Firearm {
        Firearm::loaded(rifle_well(), magazine).expect("the test magazine fits the rifle")
    }

    /// A rifle with no magazine and a chambered round.
    fn open_and_chambered() -> Firearm {
        let mut rifle = rifle_with(mag(30, 10));
        rifle.remove_magazine();
        rifle
    }

    /// A rifle with no magazine and an empty chamber.
    fn open_and_empty() -> Firearm {
        let mut rifle = open_and_chambered();
        rifle.fire();
        rifle
    }

    fn stages_of(firearm: &Firearm, has_spare: bool) -> Option<Vec<Stage>> {
        ReloadPlan::for_firearm(firearm, has_spare).map(|plan| plan.stages().to_vec())
    }

    #[test]
    fn a_loaded_chamber_plans_remove_and_seat() {
        let rifle = rifle_with(mag(30, 10));

        let plan = stages_of(&rifle, true);

        assert_eq!(plan, Some(vec![Stage::Remove, Stage::Seat]));
    }

    #[test]
    fn a_loaded_chamber_over_an_empty_magazine_still_plans_remove_and_seat() {
        let rifle = rifle_with(mag(30, 1));

        let plan = stages_of(&rifle, true);

        assert_eq!(plan, Some(vec![Stage::Remove, Stage::Seat]));
    }

    #[test]
    fn an_empty_rifle_plans_all_three_stages() {
        let rifle = rifle_with(mag(30, 0));

        let plan = stages_of(&rifle, true);

        assert_eq!(plan, Some(vec![Stage::Remove, Stage::Seat, Stage::Charge]));
    }

    #[test]
    fn an_empty_rifle_with_no_spare_plans_nothing() {
        let rifle = rifle_with(mag(30, 0));

        assert_eq!(stages_of(&rifle, false), None);
    }

    #[test]
    fn no_magazine_plans_seat_then_charge_only_if_empty() {
        let chambered = open_and_chambered();
        let empty = open_and_empty();

        assert_eq!(stages_of(&chambered, true), Some(vec![Stage::Seat]));
        assert_eq!(
            stages_of(&empty, true),
            Some(vec![Stage::Seat, Stage::Charge])
        );
    }

    #[test]
    fn no_magazine_and_no_spare_plans_nothing() {
        assert_eq!(stages_of(&open_and_chambered(), false), None);
        assert_eq!(stages_of(&open_and_empty(), false), None);
    }

    #[test]
    fn a_loaded_magazine_and_empty_chamber_plans_only_the_charge() {
        let mut rifle = open_and_empty();
        rifle.seat(mag(30, 5)).expect("the spare fits an open well");

        assert_eq!(stages_of(&rifle, true), Some(vec![Stage::Charge]));
        assert_eq!(
            stages_of(&rifle, false),
            Some(vec![Stage::Charge]),
            "a charge needs no spare"
        );
    }

    #[test]
    fn a_full_chambered_rifle_with_no_spare_plans_nothing() {
        let rifle = rifle_with(mag(30, 30));

        assert_eq!(stages_of(&rifle, false), None);
    }

    #[test]
    fn a_staged_magazine_plans_only_plans_that_seat() {
        let mut charge_only = open_and_empty();
        charge_only.seat(mag(30, 5)).expect("the well is open");

        let plans = [
            stages_of_staged(&rifle_with(mag(30, 10))),
            stages_of_staged(&rifle_with(mag(30, 0))),
            stages_of_staged(&open_and_chambered()),
            stages_of_staged(&open_and_empty()),
            stages_of_staged(&charge_only),
        ];

        assert_eq!(
            plans,
            [
                Some(vec![Stage::Remove, Stage::Seat]),
                Some(vec![Stage::Remove, Stage::Seat, Stage::Charge]),
                Some(vec![Stage::Seat]),
                Some(vec![Stage::Seat, Stage::Charge]),
                None,
            ]
        );
    }

    fn stages_of_staged(firearm: &Firearm) -> Option<Vec<Stage>> {
        ReloadPlan::for_staged(firearm).map(|plan| plan.stages().to_vec())
    }

    fn ticks(remove: u32, seat: u32, charge: u32) -> StageTicks {
        StageTicks {
            remove,
            seat,
            charge,
        }
    }

    fn reload_of(rifle: &Firearm, times: StageTicks) -> Reload {
        let plan = ReloadPlan::for_firearm(rifle, true).expect("the test rifle can reload");
        Reload::start(plan, times)
    }

    #[test]
    fn a_stage_ends_on_its_last_tick_and_the_next_starts_on_the_following_one() {
        let mut reload = reload_of(&rifle_with(mag(30, 0)), ticks(2, 3, 1));

        let steps: Vec<Step> = (0..6).map(|_| reload.step()).collect();

        assert_eq!(
            steps,
            [
                Step::Running,
                Step::StageDone(Stage::Remove),
                Step::Running,
                Step::Running,
                Step::StageDone(Stage::Seat),
                Step::Done(Stage::Charge),
            ]
        );
    }

    #[test]
    fn the_running_stage_follows_the_steps() {
        let mut reload = reload_of(&rifle_with(mag(30, 10)), ticks(2, 3, 1));
        let mut seen = vec![reload.stage()];

        for _ in 0..3 {
            reload.step();
            seen.push(reload.stage());
        }

        assert_eq!(
            seen,
            [Stage::Remove, Stage::Remove, Stage::Seat, Stage::Seat]
        );
        assert_eq!(reload.stage_ticks(), 3);
    }

    #[test]
    fn the_elapsed_ticks_count_up_in_a_stage_and_start_over_in_the_next() {
        let mut reload = reload_of(&rifle_with(mag(30, 10)), ticks(3, 2, 1));
        let mut seen = vec![reload.elapsed()];

        for _ in 0..5 {
            reload.step();
            seen.push(reload.elapsed());
        }

        assert_eq!(seen, [0, 1, 2, 0, 1, 0]);
    }

    #[test]
    fn a_zero_tick_stage_finishes_on_its_first_tick() {
        let mut reload = reload_of(&rifle_with(mag(30, 10)), ticks(0, 2, 0));

        let first = reload.step();
        let second = reload.step();
        let third = reload.step();

        assert_eq!(first, Step::StageDone(Stage::Remove));
        assert_eq!(second, Step::Running);
        assert_eq!(third, Step::Done(Stage::Seat));
    }

    #[test]
    fn a_one_stage_plan_is_done_on_that_stages_last_tick() {
        let mut rifle = open_and_chambered();
        rifle.fire();
        rifle.seat(mag(30, 5)).expect("the spare fits an open well");
        let mut reload = reload_of(&rifle, ticks(9, 9, 2));

        let steps = [reload.step(), reload.step()];

        assert_eq!(steps, [Step::Running, Step::Done(Stage::Charge)]);
    }

    #[test]
    fn interrupting_gives_back_the_stage_that_was_cut() {
        let mut reload = reload_of(&rifle_with(mag(30, 10)), ticks(2, 5, 1));
        for _ in 0..4 {
            reload.step();
        }

        let cut = reload.interrupt();

        assert_eq!(cut, Stage::Seat);
    }

    fn check_of(ticks: u32, look_at: f32) -> Check {
        let look_at = crate::weapon::CheckLookAt::try_from(look_at).expect("a fraction");
        Check::start(ticks, look_at)
    }

    #[test]
    fn a_check_reports_the_ticks_it_was_started_with() {
        for ticks in [17, 54] {
            let mut check = check_of(ticks, 0.5);

            let at_start = check.ticks();
            check.step();

            assert_eq!(at_start, ticks);
            assert_eq!(check.ticks(), ticks, "running does not change it");
        }
    }

    #[test]
    fn a_check_looks_on_its_look_tick_and_ends_on_its_last() {
        let mut check = check_of(10, 0.6);

        let steps: Vec<CheckStep> = (0..10).map(|_| check.step()).collect();

        assert_eq!(check.look_tick(), 6);
        assert_eq!(
            steps,
            [
                CheckStep::Running,
                CheckStep::Running,
                CheckStep::Running,
                CheckStep::Running,
                CheckStep::Running,
                CheckStep::Look,
                CheckStep::Running,
                CheckStep::Running,
                CheckStep::Running,
                CheckStep::Done,
            ]
        );
    }

    #[test]
    fn the_look_tick_is_the_check_ticks_times_the_look_point_rounded() {
        assert_eq!(check_of(54, 0.6).look_tick(), 32, "32.4 rounds down");
        assert_eq!(check_of(5, 0.5).look_tick(), 3, "2.5 rounds up");
        assert_eq!(check_of(40, 0.25).look_tick(), 10);
    }

    #[test]
    fn a_look_at_the_start_lands_on_the_first_tick_and_one_at_the_end_on_the_last() {
        assert_eq!(check_of(8, 0.0).look_tick(), 1);
        assert_eq!(check_of(8, 1.0).look_tick(), 8);

        let mut late = check_of(8, 1.0);
        let steps: Vec<CheckStep> = (0..8).map(|_| late.step()).collect();
        assert!(steps[..7].iter().all(|step| *step == CheckStep::Running));
        assert_eq!(
            steps[7],
            CheckStep::LookDone,
            "the look and the end are one tick"
        );
    }

    #[test]
    fn a_look_at_the_start_still_looks() {
        let mut check = check_of(4, 0.0);

        let steps: Vec<CheckStep> = (0..4).map(|_| check.step()).collect();

        assert_eq!(steps[0], CheckStep::Look);
        assert_eq!(steps[3], CheckStep::Done);
    }

    #[test]
    fn the_elapsed_ticks_of_a_check_count_up() {
        let mut check = check_of(10, 0.6);
        let mut seen = vec![check.elapsed()];

        for _ in 0..3 {
            check.step();
            seen.push(check.elapsed());
        }

        assert_eq!(seen, [0, 1, 2, 3]);
    }

    #[test]
    fn cancelling_a_check_reports_whether_the_look_had_landed() {
        let mut early = check_of(10, 0.6);
        let mut landed = check_of(10, 0.6);
        let mut just_before = check_of(10, 0.6);
        for _ in 0..6 {
            landed.step();
        }
        for _ in 0..5 {
            just_before.step();
        }
        for _ in 0..2 {
            early.step();
        }

        assert!(!check_of(10, 0.6).cancel(), "on the press tick");
        assert!(!early.cancel());
        assert!(!just_before.cancel(), "the tick before the look");
        assert!(landed.cancel(), "on the look tick");
    }

    #[test]
    fn a_check_of_no_ticks_is_done_on_its_first_tick() {
        let mut check = check_of(0, 0.5);

        assert_eq!(check.step(), CheckStep::LookDone);
    }

    proptest! {
        #[test]
        fn the_look_tick_lies_within_the_check(ticks in 0u32..2000, look_at in 0.0f32..=1.0) {
            let mut check = check_of(ticks, look_at);
            let look_tick = check.look_tick();
            let last = ticks.max(1);

            let steps: Vec<CheckStep> = (0..last).map(|_| check.step()).collect();

            prop_assert!((1..=last).contains(&look_tick), "look tick {look_tick} of {ticks}");
            let looks = |step: &&CheckStep| matches!(step, CheckStep::Look | CheckStep::LookDone);
            prop_assert_eq!(steps.iter().filter(looks).count(), 1, "the look lands once");
            let at = steps.iter().position(|step| looks(&step)).expect("one look");
            prop_assert_eq!(at as u32 + 1, look_tick, "on the look tick");
            let ends = |step: &&CheckStep| matches!(step, CheckStep::Done | CheckStep::LookDone);
            prop_assert_eq!(steps.iter().position(|step| ends(&step)), Some(last as usize - 1));
            prop_assert_eq!(steps.iter().filter(ends).count(), 1, "only the last tick ends it");
            prop_assert_eq!(steps[last as usize - 1] == CheckStep::LookDone, look_tick == last);
        }
    }

    /// Applies a finished stage's effect the way the sim does: a removed magazine goes to the
    /// inventory, the seated one comes off the rig, a charge chambers.
    fn apply(stage: Stage, world: &mut World) {
        match stage {
            Stage::Remove => {
                let old = world
                    .rifle
                    .remove_magazine()
                    .expect("a plan with a remove starts with a magazine in");
                world.inventory.push(old);
            }
            Stage::Seat => {
                let spare = world.rig.pop().expect("a reload with a seat has a spare");
                world
                    .rifle
                    .seat(spare)
                    .expect("a plan with a seat starts with an open well and a fitting spare");
            }
            Stage::Charge => {
                world.rifle.charge();
            }
        }
    }

    struct World {
        rifle: Firearm,
        rig: Vec<Magazine>,
        inventory: Vec<Magazine>,
        fired: u32,
        reload: Option<Reload>,
    }

    impl World {
        fn rounds(&self) -> u32 {
            u32::from(self.rifle.is_chambered())
                + self.rifle.magazine().map_or(0, Magazine::rounds)
                + self.rig.iter().map(Magazine::rounds).sum::<u32>()
                + self.inventory.iter().map(Magazine::rounds).sum::<u32>()
                + self.fired
        }

        fn magazines(&self) -> usize {
            usize::from(self.rifle.magazine().is_some()) + self.rig.len() + self.inventory.len()
        }

        fn item_names(&self) -> Vec<ItemId> {
            let mut names: Vec<ItemId> = self
                .rifle
                .magazine()
                .into_iter()
                .chain(&self.rig)
                .chain(&self.inventory)
                .map(|magazine| magazine.item().clone())
                .collect();
            names.sort();
            names
        }
    }

    #[derive(Debug, Clone, Copy)]
    enum Op {
        Start,
        Tick,
        Interrupt,
        Fire,
    }

    fn op() -> impl Strategy<Value = Op> {
        prop_oneof![
            1 => Just(Op::Start),
            4 => Just(Op::Tick),
            1 => Just(Op::Interrupt),
            1 => Just(Op::Fire),
        ]
    }

    proptest! {
        #[test]
        fn any_interrupt_sequence_keeps_every_magazine_and_round_exactly_once(
            held_rounds in 0u32..=30,
            spares in proptest::collection::vec(0u32..=30, 0..3),
            (remove, seat, charge) in (0u32..4, 0u32..4, 0u32..4),
            ops in proptest::collection::vec(op(), 0..60),
        ) {
            let times = ticks(remove, seat, charge);
            let rig: Vec<Magazine> = spares
                .iter()
                .enumerate()
                .map(|(index, rounds)| mag_of(&format!("spare_{index}"), "rifle", 30, *rounds))
                .collect();
            let mut world = World {
                rifle: rifle_with(mag_of("held", "rifle", 30, held_rounds)),
                rig,
                inventory: Vec::new(),
                fired: 0,
                reload: None,
            };
            let rounds = world.rounds();
            let magazines = world.magazines();
            let names = world.item_names();

            for op in ops {
                match op {
                    Op::Start if world.reload.is_none() => {
                        let plan = ReloadPlan::for_firearm(&world.rifle, !world.rig.is_empty());
                        world.reload = plan.map(|plan| Reload::start(plan, times));
                    }
                    Op::Start => {}
                    Op::Tick => {
                        if let Some(running) = world.reload.as_mut() {
                            match running.step() {
                                Step::Running => {}
                                Step::StageDone(stage) => apply(stage, &mut world),
                                Step::Done(stage) => {
                                    apply(stage, &mut world);
                                    world.reload = None;
                                    let held = world.rifle.magazine();
                                    prop_assert!(held.is_some(), "a finished reload leaves a magazine in");
                                    prop_assert!(
                                        world.rifle.is_chambered()
                                            || held.is_some_and(|magazine| magazine.rounds() == 0),
                                        "a finished reload leaves a round chambered when the magazine has any"
                                    );
                                }
                            }
                        }
                    }
                    Op::Interrupt => {
                        if let Some(running) = world.reload.take() {
                            running.interrupt();
                        }
                    }
                    Op::Fire => {
                        if world.rifle.is_chambered()
                            && let Some(running) = world.reload.take()
                        {
                            running.interrupt();
                        }
                        if matches!(world.rifle.fire(), crate::firearm::Shot::Fired(_)) {
                            world.fired += 1;
                        }
                    }
                }

                prop_assert_eq!(world.rounds(), rounds);
                prop_assert_eq!(world.magazines(), magazines);
                prop_assert_eq!(world.item_names(), names.clone());
            }
        }
    }
}
