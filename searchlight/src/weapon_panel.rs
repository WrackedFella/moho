//! The weapon panel: the held weapon's live state as rows of text, built from a
//! [`WeaponReadout`] alone.
//!
//! Rows, in order: weapon, stage, progress, stage 1, stage 2, stage 3, magazine, rounds, chamber,
//! next round. An empty hand slot gives no rows.

use searchlight_rules::prelude::*;

use crate::sim::WeaponReadout;

/// The colour of a row at rest and of a stage already done, as straight-alpha sRGBA.
pub const WHITE: [u8; 4] = [255, 255, 255, 230];

/// The colour of a stage still to run or running.
pub const GREY: [u8; 4] = [140, 140, 140, 230];

/// One line of the panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PanelRow {
    pub text: String,
    pub colour: [u8; 4],
}

/// The plan of the reload the panel last saw start, kept until that reload ends or is cut.
#[derive(Debug, Default)]
pub struct PlanLatch {
    plan: Option<ReloadPlan>,
    /// The panel was just switched on or off: the next call may find a reload already running.
    armed: bool,
    /// The latched plan was taken from a reload already under way, so the stages before the
    /// running one have run and the firearm's plan no longer lists them.
    joined_mid_reload: bool,
}

impl PlanLatch {
    /// A latch for a panel just switched on or off: a reload it first sees under way counts the
    /// stages before the running one as run.
    #[must_use]
    pub fn after_toggle() -> Self {
        Self {
            armed: true,
            ..Self::default()
        }
    }

    /// Updates the latch from `readout`: dropped for an empty hand or no reload, else it takes
    /// the readout's plan on the first reloading call and keeps it after. Any call disarms it.
    pub fn observe(&mut self, readout: &WeaponReadout) {
        if readout.slot.is_none() || readout.reload.is_none() {
            self.plan = None;
            self.joined_mid_reload = false;
        } else if self.plan.is_none() {
            self.plan = readout.plan;
            self.joined_mid_reload = self.armed;
        }
        self.armed = false;
    }
}

/// Characters in the progress bar.
const BAR_WIDTH: u32 = 10;

/// The stages in the order the stage list shows them.
const STAGES: [Stage; 3] = [Stage::Remove, Stage::Seat, Stage::Charge];

/// Where `stage` sits in [`STAGES`].
fn stage_index(stage: Stage) -> usize {
    match stage {
        Stage::Remove => 0,
        Stage::Seat => 1,
        Stage::Charge => 2,
    }
}

fn stage_name(stage: Stage) -> &'static str {
    match stage {
        Stage::Remove => "remove",
        Stage::Seat => "seat",
        Stage::Charge => "charge",
    }
}

fn slot_name(slot: WeaponSlot) -> &'static str {
    match slot {
        WeaponSlot::Primary => "primary",
        WeaponSlot::Secondary => "secondary",
        WeaponSlot::Sidearm => "sidearm",
    }
}

/// A row of `text` in the resting colour.
fn row(text: String) -> PanelRow {
    PanelRow {
        text,
        colour: WHITE,
    }
}

fn round_name(round: Option<&ItemId>, none: &str) -> String {
    round.map_or_else(|| none.to_owned(), ToString::to_string)
}

/// The rows the panel shows for `readout`; `latch` holds the running reload's plan between calls.
/// An empty hand gives no rows.
pub fn rows(readout: &WeaponReadout, latch: &mut PlanLatch) -> Vec<PanelRow> {
    latch.observe(readout);
    let Some(slot) = readout.slot else {
        return Vec::new();
    };
    let (stage_line, progress) = match readout.reload {
        None => ("idle", "-".to_owned()),
        Some(view) => {
            let filled = view
                .elapsed
                .saturating_mul(BAR_WIDTH)
                .checked_div(view.ticks)
                .map_or(BAR_WIDTH, |filled| filled.min(BAR_WIDTH));
            let bar = "#".repeat(filled as usize) + &"-".repeat((BAR_WIDTH - filled) as usize);
            (
                stage_name(view.stage),
                format!("{} of {} [{bar}]", view.elapsed, view.ticks),
            )
        }
    };
    let mut rows = vec![
        row(format!("Weapon: {} ({})", readout.name, slot_name(slot))),
        row(format!("Stage: {stage_line}")),
        row(format!("Progress: {progress}")),
    ];
    for (index, stage) in STAGES.into_iter().enumerate() {
        let ran = latch.joined_mid_reload
            && readout
                .reload
                .is_some_and(|view| stage_index(stage) < stage_index(view.stage));
        let planned = ran
            || latch
                .plan
                .is_some_and(|plan| plan.stages().contains(&stage));
        let text = if readout.reload.is_none() || planned {
            format!("{} {}", index + 1, stage_name(stage))
        } else {
            format!("{} -", index + 1)
        };
        let done = readout
            .reload
            .is_none_or(|view| stage_index(stage) < stage_index(view.stage));
        rows.push(PanelRow {
            text,
            colour: if done { WHITE } else { GREY },
        });
    }
    rows.push(row(match &readout.magazine {
        Some(magazine) => format!("Magazine: {}", magazine.item),
        None => "Magazine: none".to_owned(),
    }));
    rows.push(row(match &readout.magazine {
        Some(magazine) => format!("Rounds: {} of {}", magazine.rounds, magazine.capacity),
        None => "Rounds: -".to_owned(),
    }));
    rows.push(row(match &readout.chamber {
        Some(round) => format!("Chamber: loaded ({round})"),
        None => "Chamber: empty".to_owned(),
    }));
    rows.push(row(format!(
        "Next: {}",
        round_name(readout.next_round.as_ref(), "none")
    )));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fp_body::ReloadView;
    use crate::sim::MagazineReadout;
    use crate::test_support::{mag, rifle_from};

    /// [`super::rows`], which must give the ten rows of a weapon in hand, so that a missing row
    /// is one clear failure and not an index out of bounds.
    fn rows(readout: &WeaponReadout, latch: &mut PlanLatch) -> Vec<PanelRow> {
        let shown = super::rows(readout, latch);
        if readout.slot.is_some() {
            assert_eq!(shown.len(), 10, "{shown:?}");
        }
        shown
    }

    const ROW_WEAPON: usize = 0;
    const ROW_STAGE: usize = 1;
    const ROW_PROGRESS: usize = 2;
    const ROW_STAGE_ONE: usize = 3;
    const ROW_STAGE_THREE: usize = 5;
    const ROW_MAGAZINE: usize = 6;
    const ROW_ROUNDS: usize = 7;
    const ROW_CHAMBER: usize = 8;
    const ROW_NEXT: usize = 9;

    fn id(name: &str) -> ItemId {
        ItemId::new(name)
    }

    /// The plan a reload started now would run on a rifle with a magazine of 30 and, when
    /// `chambered`, a round chambered.
    fn plan_of(chambered: bool) -> Option<ReloadPlan> {
        ReloadPlan::for_firearm(&rifle_from(mag(30, if chambered { 10 } else { 0 })), true)
    }

    /// The plan of a rifle whose magazine has come out, the chamber as given.
    fn plan_after_remove(chambered: bool) -> Option<ReloadPlan> {
        let mut rifle = rifle_from(mag(30, if chambered { 10 } else { 0 }));
        rifle.remove_magazine();
        ReloadPlan::for_firearm(&rifle, true)
    }

    fn view(stage: Stage, elapsed: u32, ticks: u32) -> Option<ReloadView> {
        Some(ReloadView {
            stage,
            elapsed,
            ticks,
        })
    }

    fn readout(reload: Option<ReloadView>, plan: Option<ReloadPlan>) -> WeaponReadout {
        WeaponReadout {
            name: "Rifle".to_owned(),
            slot: Some(WeaponSlot::Primary),
            reload,
            plan,
            magazine: Some(MagazineReadout {
                item: id("test_mag"),
                rounds: 29,
                capacity: 30,
            }),
            chamber: Some(id("test_round")),
            next_round: Some(id("test_round")),
        }
    }

    fn texts(rows: &[PanelRow]) -> Vec<&str> {
        rows.iter().map(|row| row.text.as_str()).collect()
    }

    fn stage_colours(rows: &[PanelRow]) -> Vec<[u8; 4]> {
        rows[ROW_STAGE_ONE..=ROW_STAGE_THREE]
            .iter()
            .map(|row| row.colour)
            .collect()
    }

    fn stage_texts(rows: &[PanelRow]) -> Vec<&str> {
        texts(&rows[ROW_STAGE_ONE..=ROW_STAGE_THREE])
    }

    #[test]
    fn rows_name_remove_then_seat_then_idle_for_a_chambered_rifle() {
        let mut latch = PlanLatch::default();

        let removing = rows(
            &readout(view(Stage::Remove, 0, 4), plan_of(true)),
            &mut latch,
        );
        let seating = rows(
            &readout(view(Stage::Seat, 3, 6), plan_after_remove(true)),
            &mut latch,
        );
        let idle = rows(&readout(None, plan_of(true)), &mut latch);

        assert_eq!(removing.len(), 10, "{removing:?}");
        assert_eq!(removing[ROW_STAGE].text, "Stage: remove");
        assert_eq!(removing[ROW_PROGRESS].text, "Progress: 0 of 4 [----------]");
        assert_eq!(seating[ROW_STAGE].text, "Stage: seat");
        assert_eq!(seating[ROW_PROGRESS].text, "Progress: 3 of 6 [#####-----]");
        assert_eq!(idle[ROW_STAGE].text, "Stage: idle");
        assert_eq!(idle[ROW_PROGRESS].text, "Progress: -");
        for shown in [&removing, &seating, &idle] {
            assert_ne!(shown[ROW_STAGE].text, "Stage: charge");
        }
        assert_eq!(removing[ROW_WEAPON].text, "Weapon: Rifle (primary)");
    }

    #[test]
    fn an_empty_chamber_lists_remove_seat_charge() {
        let mut latch = PlanLatch::default();

        let removing = rows(
            &readout(view(Stage::Remove, 1, 4), plan_of(false)),
            &mut latch,
        );
        let seating = rows(
            &readout(view(Stage::Seat, 0, 6), plan_after_remove(false)),
            &mut latch,
        );
        let charging = rows(
            &readout(view(Stage::Charge, 2, 3), plan_after_remove(false)),
            &mut latch,
        );
        let idle = rows(&readout(None, plan_of(true)), &mut latch);

        let list = ["1 remove", "2 seat", "3 charge"];
        for shown in [&removing, &seating, &charging, &idle] {
            assert_eq!(stage_texts(shown), list);
        }
        let stages: Vec<&str> = [&removing, &seating, &charging, &idle]
            .iter()
            .map(|shown| shown[ROW_STAGE].text.as_str())
            .collect();
        assert_eq!(
            stages,
            [
                "Stage: remove",
                "Stage: seat",
                "Stage: charge",
                "Stage: idle"
            ]
        );
        assert_eq!(charging[ROW_PROGRESS].text, "Progress: 2 of 3 [######----]");
    }

    #[test]
    fn magazine_and_chamber_rows_follow_the_readout() {
        let examples = [
            (30, true, "Rounds: 30 of 30", "Chamber: loaded (test_round)"),
            (0, true, "Rounds: 0 of 30", "Chamber: loaded (test_round)"),
            (0, false, "Rounds: 0 of 30", "Chamber: empty"),
        ];

        for (rounds, loaded, rounds_row, chamber_row) in examples {
            let mut latch = PlanLatch::default();
            let mut at_rest = readout(None, plan_of(loaded));
            at_rest.magazine = Some(MagazineReadout {
                item: id("test_mag"),
                rounds,
                capacity: 30,
            });
            at_rest.chamber = loaded.then(|| id("test_round"));
            at_rest.next_round = loaded.then(|| id("test_round"));

            let shown = rows(&at_rest, &mut latch);

            let case = format!("mag {rounds}, chamber loaded {loaded}");
            assert_eq!(shown.len(), 10, "{case}");
            assert_eq!(shown[ROW_MAGAZINE].text, "Magazine: test_mag", "{case}");
            assert_eq!(shown[ROW_ROUNDS].text, rounds_row, "{case}");
            assert_eq!(shown[ROW_CHAMBER].text, chamber_row, "{case}");
        }
    }

    #[test]
    fn after_remove_the_magazine_row_is_absent_and_the_chamber_stays() {
        let mut latch = PlanLatch::default();
        rows(
            &readout(view(Stage::Remove, 3, 4), plan_of(true)),
            &mut latch,
        );
        let mut out = readout(view(Stage::Seat, 0, 6), plan_after_remove(true));
        out.magazine = None;

        let shown = rows(&out, &mut latch);

        assert_eq!(shown[ROW_MAGAZINE].text, "Magazine: none");
        assert_eq!(shown[ROW_ROUNDS].text, "Rounds: -");
        assert_eq!(shown[ROW_CHAMBER].text, "Chamber: loaded (test_round)");
    }

    #[test]
    fn stage_rows_turn_white_as_each_stage_completes() {
        let mut latch = PlanLatch::default();

        let removing = rows(
            &readout(view(Stage::Remove, 0, 4), plan_of(false)),
            &mut latch,
        );
        let seating = rows(
            &readout(view(Stage::Seat, 0, 6), plan_after_remove(false)),
            &mut latch,
        );
        let charging = rows(
            &readout(view(Stage::Charge, 0, 3), plan_after_remove(false)),
            &mut latch,
        );
        let done = rows(&readout(None, plan_of(true)), &mut latch);

        assert_eq!(stage_colours(&removing), [GREY, GREY, GREY]);
        assert_eq!(stage_colours(&seating), [WHITE, GREY, GREY]);
        assert_eq!(stage_colours(&charging), [WHITE, WHITE, GREY]);
        assert_eq!(stage_colours(&done), [WHITE, WHITE, WHITE]);
        assert_eq!(stage_texts(&seating), ["1 remove", "2 seat", "3 charge"]);
    }

    #[test]
    fn at_rest_every_stage_row_is_white() {
        let mut latch = PlanLatch::default();

        let loaded = rows(&readout(None, plan_of(true)), &mut latch);
        let empty = rows(&readout(None, plan_of(false)), &mut latch);

        assert_eq!(stage_colours(&loaded), [WHITE, WHITE, WHITE]);
        assert_eq!(stage_colours(&empty), [WHITE, WHITE, WHITE]);
        assert_eq!(stage_texts(&loaded), ["1 remove", "2 seat", "3 charge"]);
        assert_eq!(stage_texts(&empty), ["1 remove", "2 seat", "3 charge"]);
    }

    #[test]
    fn a_skipped_stage_shows_a_dash_for_the_whole_reload() {
        let mut latch = PlanLatch::default();

        let removing = rows(
            &readout(view(Stage::Remove, 2, 4), plan_of(true)),
            &mut latch,
        );
        let seating = rows(
            &readout(view(Stage::Seat, 5, 6), plan_after_remove(true)),
            &mut latch,
        );
        let idle = rows(&readout(None, plan_of(true)), &mut latch);

        assert_eq!(removing[ROW_STAGE_THREE].text, "3 -");
        assert_eq!(seating[ROW_STAGE_THREE].text, "3 -");
        assert_eq!(idle[ROW_STAGE_THREE].text, "3 charge");
        assert_eq!(stage_texts(&removing)[..2], ["1 remove", "2 seat"]);
    }

    #[test]
    fn the_plan_is_latched_on_the_first_tick_and_dropped_when_the_reload_ends() {
        let mut latch = PlanLatch::default();
        rows(
            &readout(view(Stage::Remove, 0, 4), plan_of(true)),
            &mut latch,
        );

        let mid = rows(
            &readout(view(Stage::Seat, 1, 6), plan_after_remove(false)),
            &mut latch,
        );
        rows(&readout(None, plan_of(false)), &mut latch);
        let next = rows(
            &readout(view(Stage::Remove, 0, 4), plan_of(false)),
            &mut latch,
        );

        assert_eq!(
            mid[ROW_STAGE_THREE].text, "3 -",
            "the plan of the first tick is kept"
        );
        assert_eq!(
            next[ROW_STAGE_THREE].text, "3 charge",
            "the next reload latches its own plan"
        );
    }

    #[test]
    fn next_round_names_the_chambered_round_over_the_magazines_top() {
        let mut latch = PlanLatch::default();
        let mut out = readout(None, plan_of(true));
        out.chamber = Some(id("ap_round"));
        out.next_round = Some(id("ap_round"));

        let shown = rows(&out, &mut latch);
        out.chamber = None;
        out.next_round = None;
        let nothing_next = rows(&out, &mut latch);

        assert_eq!(shown[ROW_CHAMBER].text, "Chamber: loaded (ap_round)");
        assert_eq!(shown[ROW_NEXT].text, "Next: ap_round");
        assert_eq!(nothing_next[ROW_NEXT].text, "Next: none");
    }

    #[test]
    fn an_empty_slot_gives_no_rows_and_does_not_panic() {
        let mut latch = PlanLatch::default();
        rows(
            &readout(view(Stage::Remove, 1, 4), plan_of(true)),
            &mut latch,
        );

        let empty = rows(&WeaponReadout::empty(), &mut latch);
        let again = rows(&readout(None, plan_of(true)), &mut latch);

        assert_eq!(empty, Vec::new());
        assert_eq!(again.len(), 10, "the panel recovers with the next weapon");
        assert_eq!(again[ROW_STAGE].text, "Stage: idle");
    }

    #[test]
    fn a_panel_switched_on_mid_reload_counts_the_stages_already_run() {
        let cases = [
            (
                "chambered, seating",
                view(Stage::Seat, 2, 6),
                plan_after_remove(true),
                ["1 remove", "2 seat", "3 -"],
                [WHITE, GREY, GREY],
            ),
            (
                "empty chamber, seating",
                view(Stage::Seat, 2, 6),
                plan_after_remove(false),
                ["1 remove", "2 seat", "3 charge"],
                [WHITE, GREY, GREY],
            ),
            (
                "empty chamber, charging",
                view(Stage::Charge, 1, 3),
                plan_of_seated_empty_chamber(),
                ["1 remove", "2 seat", "3 charge"],
                [WHITE, WHITE, GREY],
            ),
        ];

        for (case, running, plan, list, colours) in cases {
            let mut latch = PlanLatch::after_toggle();

            let shown = rows(&readout(running, plan), &mut latch);

            assert_eq!(stage_texts(&shown), list, "{case}");
            assert_eq!(stage_colours(&shown), colours, "{case}");
        }
    }

    #[test]
    fn a_seat_only_reload_seen_from_its_first_call_keeps_its_dash() {
        let mut latch = PlanLatch::after_toggle();
        rows(&readout(None, plan_of(true)), &mut latch);

        let first = rows(
            &readout(view(Stage::Seat, 0, 6), plan_after_remove(true)),
            &mut latch,
        );
        let later = rows(
            &readout(view(Stage::Seat, 3, 6), plan_after_remove(true)),
            &mut latch,
        );

        assert_eq!(stage_texts(&first), ["1 -", "2 seat", "3 -"]);
        assert_eq!(stage_texts(&later), ["1 -", "2 seat", "3 -"]);
    }

    /// The plan of a rifle whose magazine is seated with rounds and whose chamber is empty.
    fn plan_of_seated_empty_chamber() -> Option<ReloadPlan> {
        let mut rifle = rifle_from(mag(30, 10));
        rifle.remove_magazine();
        rifle.fire();
        rifle.seat(mag(30, 10)).expect("the magazine fits");
        ReloadPlan::for_firearm(&rifle, true)
    }
}
