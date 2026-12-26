//! The weapon panel for a reload that was cut and for a panel that joins a reload under way: a
//! stage row is white when done or not needed and grey while still owed.

use searchlight_rules::prelude::*;

use crate::fp_body::ReloadView;
use crate::sim::{MagazineReadout, WeaponReadout};
use crate::test_support::{mag, rifle_from};
use crate::weapon_panel::{GREY, PanelRow, PlanLatch, WHITE, rows};

const ROW_STAGE: usize = 1;
const ROW_STAGE_ONE: usize = 3;
const ROW_STAGE_THREE: usize = 5;

/// The plan of a rifle whose magazine has come out, the chamber as given.
fn plan_after_remove(chambered: bool) -> Option<ReloadPlan> {
    let mut rifle = rifle_from(mag(30, if chambered { 10 } else { 0 }));
    rifle.remove_magazine();
    ReloadPlan::for_firearm(&rifle, true)
}

/// The plan of a rifle whose magazine is seated with rounds and whose chamber is empty.
fn plan_of_seated_empty_chamber() -> Option<ReloadPlan> {
    let mut rifle = rifle_from(mag(30, 10));
    rifle.remove_magazine();
    rifle.fire();
    rifle.seat(mag(30, 10)).expect("the magazine fits");
    ReloadPlan::for_firearm(&rifle, true)
}

/// The plan of a rifle with an empty magazine seated and an empty chamber.
fn plan_of_empty_rifle() -> Option<ReloadPlan> {
    ReloadPlan::for_firearm(&rifle_from(mag(30, 0)), true)
}

fn readout(
    reload: Option<ReloadView>,
    plan: Option<ReloadPlan>,
    magazine_in: bool,
) -> WeaponReadout {
    WeaponReadout {
        name: "Rifle".to_owned(),
        slot: Some(WeaponSlot::Primary),
        reload,
        plan,
        magazine: magazine_in.then(|| MagazineReadout {
            item: ItemId::new("test_mag"),
            rounds: 10,
            capacity: 30,
        }),
        chamber: None,
        next_round: None,
    }
}

fn shown(readout: &WeaponReadout) -> Vec<PanelRow> {
    let mut latch = PlanLatch::default();
    let shown = rows(readout, &mut latch);
    assert_eq!(shown.len(), 10, "{shown:?}");
    shown
}

fn stage_texts(rows: &[PanelRow]) -> Vec<&str> {
    rows[ROW_STAGE_ONE..=ROW_STAGE_THREE]
        .iter()
        .map(|row| row.text.as_str())
        .collect()
}

fn stage_colours(rows: &[PanelRow]) -> Vec<[u8; 4]> {
    rows[ROW_STAGE_ONE..=ROW_STAGE_THREE]
        .iter()
        .map(|row| row.colour)
        .collect()
}

#[test]
fn a_cut_reload_greys_the_stages_still_owed() {
    let cases = [
        (
            "cut in remove",
            readout(None, plan_of_empty_rifle(), true),
            "Stage: idle, next: remove",
            [GREY, GREY, GREY],
        ),
        (
            "cut in seat",
            readout(None, plan_after_remove(false), false),
            "Stage: idle, next: seat",
            [WHITE, GREY, GREY],
        ),
        (
            "cut in charge",
            readout(None, plan_of_seated_empty_chamber(), true),
            "Stage: idle, next: charge",
            [WHITE, WHITE, GREY],
        ),
    ];

    for (case, out, stage_line, colours) in cases {
        let panel = shown(&out);

        assert_eq!(panel[ROW_STAGE].text, stage_line, "{case}");
        assert_eq!(stage_colours(&panel), colours, "{case}");
        assert_eq!(
            stage_texts(&panel),
            ["1 remove", "2 seat", "3 charge"],
            "{case}"
        );
    }
}

#[test]
fn a_cut_seat_with_a_round_chambered_skips_the_charge() {
    let mut out = readout(None, plan_after_remove(true), false);
    out.chamber = Some(ItemId::new("test_round"));

    let panel = shown(&out);

    assert_eq!(panel[ROW_STAGE].text, "Stage: idle, next: seat");
    assert_eq!(stage_texts(&panel), ["1 remove", "2 seat", "3 -"]);
    assert_eq!(stage_colours(&panel), [WHITE, GREY, WHITE]);
}

#[test]
fn an_unready_weapon_with_no_plan_owes_nothing() {
    let out = readout(None, None, false);

    let panel = shown(&out);

    assert_eq!(panel[ROW_STAGE].text, "Stage: idle");
    assert_eq!(stage_texts(&panel), ["1 remove", "2 seat", "3 charge"]);
    assert_eq!(stage_colours(&panel), [WHITE, WHITE, WHITE]);
}

#[test]
fn a_ready_weapon_owes_nothing_whatever_the_plan() {
    let mut out = readout(None, plan_of_empty_rifle(), true);
    out.chamber = Some(ItemId::new("test_round"));

    let panel = shown(&out);

    assert_eq!(panel[ROW_STAGE].text, "Stage: idle");
    assert_eq!(stage_texts(&panel), ["1 remove", "2 seat", "3 charge"]);
    assert_eq!(stage_colours(&panel), [WHITE, WHITE, WHITE]);
}

#[test]
fn a_latched_plan_is_dropped_once_the_reload_is_gone() {
    let mut latch = PlanLatch::default();
    let running = readout(
        Some(ReloadView {
            stage: Stage::Seat,
            elapsed: 1,
            ticks: 6,
        }),
        plan_after_remove(true),
        false,
    );
    rows(&running, &mut latch);
    let mut done = readout(None, plan_after_remove(true), true);
    done.chamber = Some(ItemId::new("test_round"));

    let panel = rows(&done, &mut latch);

    assert_eq!(panel[ROW_STAGE].text, "Stage: idle");
    assert_eq!(stage_texts(&panel), ["1 remove", "2 seat", "3 charge"]);
    assert_eq!(stage_colours(&panel), [WHITE, WHITE, WHITE]);
}

#[test]
fn a_resumed_reload_names_the_stages_already_done() {
    let cases = [
        (
            "resumed at seat",
            readout(
                Some(ReloadView {
                    stage: Stage::Seat,
                    elapsed: 2,
                    ticks: 6,
                }),
                plan_after_remove(false),
                false,
            ),
            "Stage: seat",
            [WHITE, GREY, GREY],
        ),
        (
            "resumed at charge",
            readout(
                Some(ReloadView {
                    stage: Stage::Charge,
                    elapsed: 1,
                    ticks: 3,
                }),
                plan_of_seated_empty_chamber(),
                true,
            ),
            "Stage: charge",
            [WHITE, WHITE, GREY],
        ),
    ];

    for (case, out, stage_line, colours) in cases {
        let panel = shown(&out);

        assert_eq!(panel[ROW_STAGE].text, stage_line, "{case}");
        assert_eq!(stage_colours(&panel), colours, "{case}");
        assert_eq!(
            stage_texts(&panel),
            ["1 remove", "2 seat", "3 charge"],
            "{case}"
        );
    }
}
