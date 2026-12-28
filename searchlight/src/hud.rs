//! Wording the player reads for rifle state.

use glam::Vec3;
use searchlight_rules::prelude::*;

use crate::control::ControlAction;
use crate::mode::Tally;
use crate::sim::Feedback;

/// How the player reads their ammunition, saved by position in the order listed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AmmoReadout {
    /// A check shows six pips and a `+` for a chambered round.
    #[default]
    CheckPips,
    /// A check shows the fill in words.
    CheckWords,
    /// The rounds in the magazine plus the chamber, always on screen.
    Counter,
    /// A check shows nothing.
    None,
}

impl AmmoReadout {
    /// The prefs key the readout is saved under.
    pub const KEY: &'static str = "ammo_readout";
    /// Every readout, in the order its row steps through them.
    pub const ALL: [AmmoReadout; 4] = [
        AmmoReadout::CheckPips,
        AmmoReadout::CheckWords,
        AmmoReadout::Counter,
        AmmoReadout::None,
    ];

    /// The option names of the row, in [`AmmoReadout::ALL`] order.
    pub fn labels() -> Vec<String> {
        ["Check: pips", "Check: words", "Constant counter", "None"]
            .map(str::to_owned)
            .to_vec()
    }

    /// The position the readout is saved as: its place in [`AmmoReadout::ALL`].
    pub fn position(self) -> i32 {
        match self {
            AmmoReadout::CheckPips => 0,
            AmmoReadout::CheckWords => 1,
            AmmoReadout::Counter => 2,
            AmmoReadout::None => 3,
        }
    }

    /// The readout saved as `position`, or `None` for a position no option has.
    pub fn from_position(position: i32) -> Option<Self> {
        usize::try_from(position)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
    }
}

/// The colour a reading takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmmoColour {
    White,
    Yellow,
    Red,
}

/// A line of ammunition text and its colour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmmoText {
    pub text: String,
    pub colour: AmmoColour,
}

/// What a magazine check puts on screen under `readout`, or `None` when it shows nothing: under
/// `None` and under the constant counter, which a check adds nothing to.
pub fn check_text(
    reading: &MagazineReading,
    readout: AmmoReadout,
    colour_coding: bool,
) -> Option<AmmoText> {
    let text = match readout {
        AmmoReadout::CheckPips => pips_text(reading),
        AmmoReadout::CheckWords => words_text(reading),
        AmmoReadout::Counter | AmmoReadout::None => return None,
    };
    let colour = if colour_coding {
        band_colour(reading.band())
    } else {
        AmmoColour::White
    };
    Some(AmmoText { text, colour })
}

/// The colour of a band: white while full or mostly full, yellow at about half, red below that
/// and with no magazine.
fn band_colour(band: Option<MagazineLevel>) -> AmmoColour {
    match band {
        Some(MagazineLevel::Full | MagazineLevel::MostlyFull) => AmmoColour::White,
        Some(MagazineLevel::AboutHalf) => AmmoColour::Yellow,
        Some(MagazineLevel::AlmostEmpty | MagazineLevel::Empty) | None => AmmoColour::Red,
    }
}

fn pips_text(reading: &MagazineReading) -> String {
    let mut text = if reading.band().is_some() {
        let lit = usize::from(reading.pips());
        format!("{}{}", "•".repeat(lit), "○".repeat(usize::from(PIPS) - lit))
    } else {
        "X".to_owned()
    };
    if reading.chambered() {
        text.push_str(" +");
    }
    text
}

fn words_text(reading: &MagazineReading) -> String {
    let words = match reading.band() {
        Some(MagazineLevel::Full) => "Full",
        Some(MagazineLevel::MostlyFull) => "Mostly full",
        Some(MagazineLevel::AboutHalf) => "About half",
        Some(MagazineLevel::AlmostEmpty) => "Almost empty",
        Some(MagazineLevel::Empty) => "Empty",
        None => "No magazine",
    };
    if reading.chambered() {
        format!("{words} + 1")
    } else {
        words.to_owned()
    }
}

/// The pips a check shows, one per sixth of the magazine.
const PIPS: u8 = 6;

/// The constant counter's line: the rounds in the magazine (0 with none), then ` + 1` while a
/// round is chambered.
pub fn counter_text(reading: &MagazineReading) -> String {
    let rounds = reading.rounds().unwrap_or_default();
    if reading.chambered() {
        format!("{rounds} + 1")
    } else {
        rounds.to_string()
    }
}

/// The name of the body part a hit reports.
pub fn part_text(part: BodyPart) -> &'static str {
    match part {
        BodyPart::Head => "head",
        BodyPart::Torso => "torso",
        BodyPart::LeftArm => "left arm",
        BodyPart::RightArm => "right arm",
        BodyPart::LeftLeg => "left leg",
        BodyPart::RightLeg => "right leg",
    }
}

/// The status line a piece of feedback puts in the window title, if it changes it. `weapon` is
/// the display name of the weapon in hand.
pub fn status_text(feedback: &Feedback, weapon: &str) -> Option<String> {
    match feedback {
        Feedback::Fired => None,
        Feedback::Dry => Some(format!("click, the {} is empty", weapon.to_lowercase())),
        Feedback::Hit { part, report, .. } => Some(format!(
            "hit the {} for {}",
            part_text(*part),
            report.damage
        )),
        Feedback::ReloadDone => Some("reloaded".to_owned()),
        Feedback::MagazineCheck(_)
        | Feedback::Drawn
        | Feedback::EnemyFired { .. }
        | Feedback::PlayerHit { .. }
        | Feedback::Impact { .. }
        | Feedback::EnemyDied { .. }
        | Feedback::SearchOpened { .. }
        | Feedback::SearchCancelled
        | Feedback::Callout { .. }
        | Feedback::Given { .. }
        | Feedback::PlayerDied => None,
    }
}

/// The side of the screen a hit came from, as the player faces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Front,
    Right,
    Behind,
    Left,
}

/// The screen edge to flash for a shot that began at `from`, for a player standing at
/// `player` and facing `yaw` (0 faces +Z; the player's right at yaw 0 is -X).
pub fn hit_edge(player: Vec3, yaw: f32, from: Vec3) -> Edge {
    let offset = from - player;
    let forward = offset.x * yaw.sin() + offset.z * yaw.cos();
    let right = -offset.x * yaw.cos() + offset.z * yaw.sin();
    if forward.abs() >= right.abs() {
        if forward >= 0.0 {
            Edge::Front
        } else {
            Edge::Behind
        }
    } else if right > 0.0 {
        Edge::Right
    } else {
        Edge::Left
    }
}

pub fn health_text(health: u32, max_health: u32) -> String {
    format!("HP {health}/{max_health}")
}

/// The wave and score line, such as `Wave 3  Score 200`.
pub fn arena_text(wave: u32, score: u32) -> String {
    format!("Wave {wave}  Score {score}")
}

/// The title line: `vitals` followed by the wave and score, such as `HP 70/100 | Wave 3  Score 200`.
/// With no `tally` (a level without waves) it is `vitals` unchanged.
pub fn vitals_text(vitals: &str, tally: Option<Tally>) -> String {
    match tally {
        Some(tally) => format!("{vitals} | {}", arena_text(tally.wave, tally.score)),
        None => vitals.to_owned(),
    }
}

/// `vitals` with `GOD MODE` appended while god mode is on, unchanged while off.
pub fn god_mode_text(vitals: &str, god_mode: bool) -> String {
    if god_mode {
        format!("{vitals} | GOD MODE")
    } else {
        vitals.to_owned()
    }
}

/// What the dead player reads in the title, or `None` while alive.
pub fn death_text(dead: bool) -> Option<&'static str> {
    dead.then_some("Dead - press F8 to restart")
}

/// The prompt for a control in reach: the `key` that uses it and what it does, such as
/// `[F] Next wave`. A `key` of `unbound` says the action has no key. A give reads as a plain
/// item; use [`give_prompt`] when the kind of the item is known.
pub fn use_prompt(key: &str, action: ControlAction) -> String {
    let what = match action {
        ControlAction::NextWave => "Next wave",
        ControlAction::SaveCheckpoint => "Save checkpoint",
        ControlAction::ReturnToCheckpoint => "Return to checkpoint",
        ControlAction::Give { item, count } => {
            return give_prompt(key, &item, count, GiveKind::Other);
        }
    };
    bracketed(key, what)
}

/// What a spawner's item is, which words its prompt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GiveKind {
    /// A magazine.
    Magazine,
    /// A round, handed out in full boxes.
    RoundBox,
    /// Anything else.
    Other,
}

/// The prompt for a spawner of `count` of `item`, which is a `kind`: the `key` and what is
/// taken, such as `[F] Take mag_rifle` or `[F] Take 2 round_rifle_ap boxes`.
pub fn give_prompt(
    key: &str,
    item: &ItemId,
    count: std::num::NonZeroU32,
    kind: GiveKind,
) -> String {
    let count = count.get();
    let what = match (kind, count) {
        (GiveKind::RoundBox, 1) => format!("Take 1 {item} box"),
        (GiveKind::RoundBox, _) => format!("Take {count} {item} boxes"),
        (GiveKind::Magazine | GiveKind::Other, 1) => format!("Take {item}"),
        (GiveKind::Magazine | GiveKind::Other, _) => format!("Take {count} {item}"),
    };
    bracketed(key, &what)
}

/// The steps in a search's progress readout.
pub const SEARCH_STEPS: u32 = 5;

/// How many of the [`SEARCH_STEPS`] a search `elapsed` ticks into `total` has filled: each fills
/// at its fifth of the time. A search of no time reads none.
pub fn search_steps(elapsed: u32, total: u32) -> u32 {
    if total == 0 {
        return 0;
    }
    let filled = u64::from(elapsed) * u64::from(SEARCH_STEPS) / u64::from(total);
    u32::try_from(filled).map_or(SEARCH_STEPS, |steps| steps.min(SEARCH_STEPS))
}

/// The prompt for a body in view: the `key` that searches it and `Search`, or `Searching` with
/// the `[###--]` readout of `steps` filled while the search is under way.
pub fn search_prompt(key: &str, steps: Option<u32>) -> String {
    match steps {
        None => bracketed(key, "Search"),
        Some(steps) => {
            let filled = steps.min(SEARCH_STEPS);
            let (done, left) = (filled as usize, (SEARCH_STEPS - filled) as usize);
            bracketed(
                key,
                &format!("Searching [{}{}]", "#".repeat(done), "-".repeat(left)),
            )
        }
    }
}

/// A prompt line: the `key` in brackets, then what it does.
fn bracketed(key: &str, what: &str) -> String {
    format!("[{key}] {what}")
}

/// What one rig slot holds, as the strip shows it: never a round count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotMark {
    Empty,
    Present,
}

/// One mark per slot of `rig`, in slot order: a free slot or an empty magazine is `Empty`, any
/// other magazine `Present`.
pub fn rig_strip(rig: &Rig) -> Vec<SlotMark> {
    rig.slots()
        .iter()
        .map(|slot| match slot {
            Some(magazine) if magazine.rounds() > 0 => SlotMark::Present,
            Some(_) | None => SlotMark::Empty,
        })
        .collect()
}

/// Whether `feedback` puts the rig strip up for the fade time.
pub fn shows_strip(feedback: &Feedback) -> bool {
    match feedback {
        Feedback::ReloadDone => true,
        Feedback::Fired
        | Feedback::Dry
        | Feedback::Hit { .. }
        | Feedback::MagazineCheck(_)
        | Feedback::Drawn
        | Feedback::EnemyFired { .. }
        | Feedback::PlayerHit { .. }
        | Feedback::Impact { .. }
        | Feedback::EnemyDied { .. }
        | Feedback::SearchOpened { .. }
        | Feedback::SearchCancelled
        | Feedback::Callout { .. }
        | Feedback::Given { .. }
        | Feedback::PlayerDied => false,
    }
}

/// The strip's text, one word per slot such as `[mag] [mag] [empty]`.
pub fn strip_text(marks: &[SlotMark]) -> String {
    marks
        .iter()
        .map(|mark| match mark {
            SlotMark::Present => "[mag]",
            SlotMark::Empty => "[empty]",
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The colour of the load icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadIcon {
    White,
    Yellow,
    Red,
}

/// The icon colour for `state`: white while fine, yellow while slowed or unable to sprint, red
/// while unable to move.
pub fn load_icon(state: LoadState) -> LoadIcon {
    match state {
        LoadState::Fine => LoadIcon::White,
        LoadState::Slowed | LoadState::NoSprint => LoadIcon::Yellow,
        LoadState::CannotMove => LoadIcon::Red,
    }
}

/// The word the HUD shows for `stance`.
pub fn stance_text(stance: Stance) -> &'static str {
    match stance {
        Stance::Standing => "STAND",
        Stance::Crouched => "CROUCH",
        Stance::Prone => "PRONE",
    }
}

/// A translucent rectangle in screen pixels, colour as straight RGBA.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlay {
    pub min: [f32; 2],
    pub max: [f32; 2],
    pub rgba: [u8; 4],
}

/// The tint over a `screen`-sized frame while the player is dead, or `None` while alive.
pub fn death_overlay(dead: bool, screen: [u32; 2]) -> Option<Overlay> {
    dead.then(|| Overlay {
        min: [0.0, 0.0],
        max: [screen[0] as f32, screen[1] as f32],
        rgba: [120, 0, 0, 140],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::mag;

    #[test]
    fn a_dry_click_names_the_weapon_in_hand() {
        let pistol = status_text(&Feedback::Dry, "Service pistol");
        let rifle = status_text(&Feedback::Dry, "Rifle");

        assert_eq!(
            pistol.as_deref(),
            Some("click, the service pistol is empty")
        );
        assert_eq!(rifle.as_deref(), Some("click, the rifle is empty"));
    }

    #[test]
    fn stance_text_names_each_stance() {
        let rows = [
            (Stance::Standing, "STAND"),
            (Stance::Crouched, "CROUCH"),
            (Stance::Prone, "PRONE"),
        ];

        let texts: Vec<&str> = rows.iter().map(|&(s, _)| stance_text(s)).collect();

        let expected: Vec<&str> = rows.iter().map(|&(_, t)| t).collect();
        assert_eq!(texts, expected);
    }

    /// The reading of a 30-round magazine holding `rounds`.
    fn reading(rounds: u32, chambered: bool) -> MagazineReading {
        MagazineReading::of(Some(&mag(30, rounds)), chambered)
    }

    /// One reading per band, with in-band rounds of a 30-round magazine.
    fn every_band(chambered: bool) -> [(MagazineLevel, MagazineReading); 5] {
        [
            (MagazineLevel::Full, reading(30, chambered)),
            (MagazineLevel::MostlyFull, reading(25, chambered)),
            (MagazineLevel::AboutHalf, reading(14, chambered)),
            (MagazineLevel::AlmostEmpty, reading(4, chambered)),
            (MagazineLevel::Empty, reading(0, chambered)),
        ]
    }

    fn no_magazine(chambered: bool) -> MagazineReading {
        MagazineReading::of(None, chambered)
    }

    fn text_of(
        reading: &MagazineReading,
        readout: AmmoReadout,
        colour_coding: bool,
    ) -> Option<String> {
        check_text(reading, readout, colour_coding).map(|shown| shown.text)
    }

    #[test]
    fn a_14_of_30_chambered_check_reads_about_half_plus_one_three_pips_or_nothing() {
        let check = reading(14, true);

        let words = text_of(&check, AmmoReadout::CheckWords, true);
        let pips = text_of(&check, AmmoReadout::CheckPips, true);
        let none = text_of(&check, AmmoReadout::None, true);
        let counter = text_of(&check, AmmoReadout::Counter, true);

        assert_eq!(words.as_deref(), Some("About half + 1"));
        assert_eq!(pips.as_deref(), Some("•••○○○ +"));
        assert_eq!(none, None);
        assert_eq!(counter, None, "the counter replaces the check");
    }

    #[test]
    fn each_band_reads_its_own_words_and_pips() {
        let bands = [
            (MagazineLevel::Full, 6, 30, "Full", "••••••"),
            (MagazineLevel::MostlyFull, 5, 25, "Mostly full", "•••••○"),
            (MagazineLevel::AboutHalf, 3, 14, "About half", "•••○○○"),
            (MagazineLevel::AboutHalf, 4, 16, "About half", "••••○○"),
            (MagazineLevel::AlmostEmpty, 1, 4, "Almost empty", "•○○○○○"),
            (MagazineLevel::AlmostEmpty, 2, 7, "Almost empty", "••○○○○"),
            (MagazineLevel::Empty, 0, 0, "Empty", "○○○○○○"),
        ];

        for (band, pips, rounds, words, dots) in bands {
            for chambered in [false, true] {
                let check = reading(rounds, chambered);
                let plus = if chambered { " +" } else { "" };

                assert_eq!(check.band(), Some(band), "{rounds} rounds");
                assert_eq!(check.pips(), pips, "{rounds} rounds");

                assert_eq!(
                    text_of(&check, AmmoReadout::CheckWords, true),
                    Some(format!("{words}{}", if chambered { " + 1" } else { "" })),
                    "{band:?} {pips} chambered {chambered}"
                );
                assert_eq!(
                    text_of(&check, AmmoReadout::CheckPips, true),
                    Some(format!("{dots}{plus}")),
                    "{band:?} {pips} chambered {chambered}"
                );
            }
        }
    }

    #[test]
    fn a_magazine_check_leaves_the_window_title_alone() {
        let check = reading(14, true);

        let status = status_text(&Feedback::MagazineCheck(check), "Rifle");

        assert_eq!(status, None);
    }

    #[test]
    fn a_reading_with_no_magazine_and_a_chambered_round_reads_no_magazine_plus_one() {
        let check = no_magazine(true);

        let words = text_of(&check, AmmoReadout::CheckWords, true);

        assert_eq!(words.as_deref(), Some("No magazine + 1"));
    }

    #[test]
    fn a_reading_with_no_magazine_and_no_chambered_round_reads_no_magazine_or_x() {
        let check = no_magazine(false);

        let words = text_of(&check, AmmoReadout::CheckWords, true);
        let pips = text_of(&check, AmmoReadout::CheckPips, true);

        assert_eq!(words.as_deref(), Some("No magazine"));
        assert_eq!(pips.as_deref(), Some("X"));
    }

    #[test]
    fn every_check_pips_glyph_exists_in_the_default_egui_font() {
        let mut checks: Vec<MagazineReading> = vec![no_magazine(true), no_magazine(false)];
        for rounds in 0..=30 {
            for chambered in [false, true] {
                checks.push(reading(rounds, chambered));
            }
        }
        let mut glyphs: Vec<char> = checks
            .iter()
            .filter_map(|check| text_of(check, AmmoReadout::CheckPips, true))
            .flat_map(|text| text.chars().collect::<Vec<_>>())
            .collect();
        glyphs.sort_unstable();
        glyphs.dedup();
        let ctx = egui::Context::default();
        let mut frame = ctx.run_ui(egui::RawInput::default(), |_| {});
        frame.textures_delta.clear();

        let missing: Vec<char> = ctx.fonts_mut(|fonts| {
            glyphs
                .iter()
                .copied()
                .filter(|&c| !fonts.has_glyph(&egui::FontId::proportional(24.0), c))
                .collect()
        });

        assert!(
            missing.is_empty(),
            "glyphs missing from the default egui font: {missing:?} (U+{:04X})",
            missing.first().map_or(0, |&c| c as u32)
        );
    }

    #[test]
    fn band_colours_are_white_white_yellow_red_red() {
        let expected = [
            AmmoColour::White,
            AmmoColour::White,
            AmmoColour::Yellow,
            AmmoColour::Red,
            AmmoColour::Red,
        ];

        for ((band, check), expected) in every_band(true).into_iter().zip(expected) {
            for readout in [AmmoReadout::CheckPips, AmmoReadout::CheckWords] {
                let colour = check_text(&check, readout, true).map(|shown| shown.colour);

                assert_eq!(colour, Some(expected), "{band:?} under {readout:?}");
            }
        }
        let missing =
            check_text(&no_magazine(true), AmmoReadout::CheckWords, true).map(|shown| shown.colour);
        assert_eq!(missing, Some(AmmoColour::Red), "no magazine");
    }

    #[test]
    fn with_colour_coding_off_an_almost_empty_check_is_white() {
        let almost_empty = reading(4, true);
        let coded = check_text(&almost_empty, AmmoReadout::CheckWords, true);
        let plain = check_text(&almost_empty, AmmoReadout::CheckWords, false);
        let mut checks: Vec<MagazineReading> = every_band(true)
            .into_iter()
            .map(|(_, check)| check)
            .collect();
        checks.push(no_magazine(true));

        assert_eq!(coded.map(|shown| shown.colour), Some(AmmoColour::Red));
        assert_eq!(plain.map(|shown| shown.colour), Some(AmmoColour::White));
        for check in checks {
            for readout in [AmmoReadout::CheckPips, AmmoReadout::CheckWords] {
                let colour = check_text(&check, readout, false).map(|shown| shown.colour);

                assert_eq!(
                    colour,
                    Some(AmmoColour::White),
                    "{check:?} under {readout:?}"
                );
            }
        }
    }

    #[test]
    fn the_counter_reads_the_magazine_rounds_plus_the_chamber() {
        let chambered = reading(13, true);
        let spent = reading(13, false);

        assert_eq!(counter_text(&chambered), "13 + 1");
        assert_eq!(counter_text(&spent), "13");
    }

    #[test]
    fn the_counter_with_no_magazine_reads_zero_rounds_plus_the_chamber() {
        assert_eq!(counter_text(&no_magazine(true)), "0 + 1");
        assert_eq!(counter_text(&no_magazine(false)), "0");
    }

    fn rig_holding(slots: u32, magazines: Vec<searchlight_rules::Magazine>) -> Rig {
        let mut rig = Rig::new(
            searchlight_rules::ItemId::new("test_rig"),
            &crate::test_support::rig_spec(slots),
        );
        for magazine in magazines {
            rig.stow(magazine).expect("the rig has a slot per magazine");
        }
        rig
    }

    #[test]
    fn the_strip_marks_two_present_one_empty() {
        let rig = rig_holding(3, vec![mag(30, 30), mag(30, 30), mag(30, 0)]);

        let strip = rig_strip(&rig);

        assert_eq!(
            strip,
            [SlotMark::Present, SlotMark::Present, SlotMark::Empty]
        );
    }

    #[test]
    fn a_half_magazine_reads_present_with_no_number() {
        let rig = rig_holding(3, vec![mag(30, 15), mag(30, 1), mag(30, 29)]);

        let strip = rig_strip(&rig);

        assert_eq!(strip, [SlotMark::Present; 3]);
        assert_eq!(strip[0], rig_strip(&rig_holding(1, vec![mag(30, 30)]))[0]);
        assert_eq!(format!("{:?}", strip[0]), "Present");
    }

    #[test]
    fn the_strip_text_of_a_part_full_rig_holds_no_digit() {
        let rig = rig_holding(3, vec![mag(30, 15), mag(30, 1), mag(30, 0)]);

        let text = strip_text(&rig_strip(&rig));

        assert_eq!(text, "[mag] [mag] [empty]");
        assert!(!text.chars().any(|c| c.is_ascii_digit()), "{text}");
    }

    #[test]
    fn an_unfilled_rig_slot_reads_empty() {
        let rig = rig_holding(3, vec![mag(30, 30)]);

        let strip = rig_strip(&rig);

        assert_eq!(strip, [SlotMark::Present, SlotMark::Empty, SlotMark::Empty]);
    }

    #[test]
    fn the_strip_reads_one_word_per_slot() {
        let marks = [SlotMark::Present, SlotMark::Empty, SlotMark::Present];

        assert_eq!(strip_text(&marks), "[mag] [empty] [mag]");
        assert_eq!(strip_text(&[]), "");
    }

    #[test]
    fn only_a_finished_reload_puts_the_strip_up() {
        assert!(shows_strip(&Feedback::ReloadDone));
        assert!(!shows_strip(&Feedback::Fired));
        assert!(!shows_strip(&Feedback::Dry));
    }

    #[test]
    fn a_rig_with_no_slots_has_an_empty_strip() {
        let rig = rig_holding(0, vec![]);

        assert_eq!(rig_strip(&rig), []);
    }

    #[test]
    fn the_load_icon_is_white_yellow_or_red_by_load_state() {
        let icons = [
            (LoadState::Fine, LoadIcon::White),
            (LoadState::Slowed, LoadIcon::Yellow),
            (LoadState::NoSprint, LoadIcon::Yellow),
            (LoadState::CannotMove, LoadIcon::Red),
        ];

        for (state, icon) in icons {
            assert_eq!(load_icon(state), icon, "{state:?}");
        }
    }

    fn prompt(key: &str, item: &str, count: u32, kind: GiveKind) -> String {
        let count = std::num::NonZeroU32::new(count).expect("a test count is positive");
        give_prompt(key, &ItemId::new(item), count, kind)
    }

    #[test]
    fn a_give_prompt_names_the_item_and_count() {
        let magazines = [1, 2].map(|n| prompt("F", "mag_rifle", n, GiveKind::Magazine));
        let others = [1, 2].map(|n| prompt("F", "crowbar", n, GiveKind::Other));
        let boxes = [1, 2].map(|n| prompt("F", "round_rifle_ap", n, GiveKind::RoundBox));
        let unbound = prompt("unbound", "mag_rifle", 1, GiveKind::Magazine);

        assert_eq!(magazines, ["[F] Take mag_rifle", "[F] Take 2 mag_rifle"]);
        assert_eq!(others, ["[F] Take crowbar", "[F] Take 2 crowbar"]);
        assert_eq!(
            boxes,
            [
                "[F] Take 1 round_rifle_ap box",
                "[F] Take 2 round_rifle_ap boxes"
            ]
        );
        assert_eq!(unbound, "[unbound] Take mag_rifle");
    }
}

#[cfg(test)]
mod feedback_tests {
    use std::f32::consts::FRAC_PI_2;

    use super::*;

    #[test]
    fn the_dead_title_keeps_wave_and_score() {
        let alive = health_text(70, 100);
        let dead = death_text(true).expect("a dead player has a title");

        let alive_title = vitals_text(
            &alive,
            Some(Tally {
                wave: 3,
                score: 200,
            }),
        );
        let dead_title = vitals_text(
            dead,
            Some(Tally {
                wave: 3,
                score: 200,
            }),
        );

        assert_eq!(alive_title, "HP 70/100 | Wave 3  Score 200");
        assert_eq!(dead_title, "Dead - press F8 to restart | Wave 3  Score 200");
    }

    #[test]
    fn vitals_without_a_tally_show_no_wave_or_score() {
        let alive = health_text(70, 100);
        let dead = death_text(true).expect("a dead player has a title");

        let alive_title = vitals_text(&alive, None);
        let dead_title = vitals_text(dead, None);

        assert_eq!(alive_title, "HP 70/100");
        assert_eq!(dead_title, "Dead - press F8 to restart");
    }

    #[test]
    fn the_title_shows_god_mode_only_when_on() {
        let tally = Some(Tally {
            wave: 3,
            score: 200,
        });
        let alive = vitals_text(&health_text(70, 100), tally);
        let dead = vitals_text(death_text(true).expect("dead"), tally);

        let off = god_mode_text(&alive, false);
        let on = god_mode_text(&alive, true);
        let on_while_dead = god_mode_text(&dead, true);

        assert_eq!(off, alive);
        assert!(on.starts_with(&alive), "{on}");
        assert!(on.ends_with("GOD MODE"), "{on}");
        assert!(on_while_dead.starts_with(&dead), "{on_while_dead}");
        assert!(on_while_dead.ends_with("GOD MODE"), "{on_while_dead}");
        assert!(!off.contains("GOD MODE"));
    }

    #[test]
    fn the_hit_edge_points_toward_the_shooter() {
        let player = Vec3::new(2.0, 1.0, -3.0);
        let at = |offset: Vec3| player + offset * 8.0;

        let front = hit_edge(player, 0.0, at(Vec3::Z));
        let right = hit_edge(player, 0.0, at(Vec3::NEG_X));
        let behind = hit_edge(player, 0.0, at(Vec3::NEG_Z));
        let left = hit_edge(player, 0.0, at(Vec3::X));

        assert_eq!(
            [front, right, behind, left],
            [Edge::Front, Edge::Right, Edge::Behind, Edge::Left]
        );
    }

    #[test]
    fn the_hit_edge_turns_with_the_player() {
        let player = Vec3::ZERO;
        let shooter = Vec3::new(8.0, 3.0, 0.0);

        let facing_it = hit_edge(player, FRAC_PI_2, shooter);
        let facing_away = hit_edge(player, -FRAC_PI_2, shooter);
        let facing_z = hit_edge(player, 0.0, shooter);
        let facing_back = hit_edge(player, std::f32::consts::PI, shooter);

        assert_eq!(
            [facing_it, facing_away, facing_z, facing_back],
            [Edge::Front, Edge::Behind, Edge::Left, Edge::Right]
        );
    }

    #[test]
    fn the_hit_edge_ignores_height_and_splits_at_the_diagonals() {
        let from = |x: f32, z: f32| Vec3::new(x, 50.0, z);

        let nearly_front = hit_edge(Vec3::ZERO, 0.0, from(-4.0, 5.0));
        let nearly_right = hit_edge(Vec3::ZERO, 0.0, from(-5.0, 4.0));
        let nearly_behind = hit_edge(Vec3::ZERO, 0.0, from(4.0, -5.0));
        let nearly_left = hit_edge(Vec3::ZERO, 0.0, from(5.0, -4.0));

        assert_eq!(
            [nearly_front, nearly_right, nearly_behind, nearly_left],
            [Edge::Front, Edge::Right, Edge::Behind, Edge::Left]
        );
    }

    #[test]
    fn the_hit_edge_mixes_both_axes_when_the_player_faces_sideways() {
        let player = Vec3::ZERO;
        let ahead_in_world_z = Vec3::new(0.0, 0.0, 5.0);
        let behind_in_world_z = Vec3::new(0.0, 0.0, -5.0);

        let right = hit_edge(player, FRAC_PI_2, ahead_in_world_z);
        let left = hit_edge(player, FRAC_PI_2, behind_in_world_z);

        assert_eq!([right, left], [Edge::Right, Edge::Left]);
    }

    #[test]
    fn the_use_prompt_names_the_key_and_next_wave() {
        let bound = use_prompt("F", ControlAction::NextWave);
        let rebound = use_prompt("Mouse Right", ControlAction::NextWave);
        let unbound = use_prompt("unbound", ControlAction::NextWave);

        assert_eq!(bound, "[F] Next wave");
        assert_eq!(rebound, "[Mouse Right] Next wave");
        assert_eq!(unbound, "[unbound] Next wave");
    }

    #[test]
    fn use_prompt_names_the_checkpoint_actions() {
        let save = use_prompt("F", ControlAction::SaveCheckpoint);
        let back = use_prompt("F", ControlAction::ReturnToCheckpoint);
        let rebound = use_prompt("Mouse Right", ControlAction::SaveCheckpoint);
        let unbound = use_prompt("unbound", ControlAction::ReturnToCheckpoint);

        assert_eq!(save, "[F] Save checkpoint");
        assert_eq!(back, "[F] Return to checkpoint");
        assert_eq!(rebound, "[Mouse Right] Save checkpoint");
        assert_eq!(unbound, "[unbound] Return to checkpoint");
    }

    #[test]
    fn the_search_prompt_names_the_key_and_search_or_searching() {
        let idle = search_prompt("F", None);
        let begun = search_prompt("F", Some(0));
        let unbound = search_prompt("unbound", None);

        assert_eq!(idle, "[F] Search");
        assert_eq!(begun, "[F] Searching [-----]");
        assert_eq!(unbound, "[unbound] Search");
    }

    #[test]
    fn the_search_prompt_clamps_steps_past_the_last_to_a_full_readout() {
        assert_eq!(search_prompt("F", Some(9)), "[F] Searching [#####]");
    }

    #[test]
    fn the_search_prompt_fills_one_glyph_per_step() {
        let readings: Vec<String> = (0..=SEARCH_STEPS)
            .map(|steps| search_prompt("F", Some(steps)))
            .collect();

        assert_eq!(
            readings,
            [
                "[F] Searching [-----]",
                "[F] Searching [#----]",
                "[F] Searching [##---]",
                "[F] Searching [###--]",
                "[F] Searching [####-]",
                "[F] Searching [#####]",
            ]
        );
    }

    #[test]
    fn sixty_percent_of_a_search_fills_three_of_five_steps() {
        assert_eq!(search_steps(60, 100), 3);
    }

    #[test]
    fn under_a_fifth_of_a_search_fills_no_step() {
        assert_eq!(search_steps(0, 100), 0);
        assert_eq!(search_steps(19, 100), 0);
    }

    #[test]
    fn each_step_fills_exactly_at_its_fifth() {
        assert_eq!([search_steps(19, 100), search_steps(20, 100)], [0, 1]);
        assert_eq!([search_steps(39, 100), search_steps(40, 100)], [1, 2]);
        assert_eq!([search_steps(59, 100), search_steps(60, 100)], [2, 3]);
        assert_eq!([search_steps(79, 100), search_steps(80, 100)], [3, 4]);
        assert_eq!(search_steps(100, 100), 5);
    }

    #[test]
    fn a_zero_length_search_reads_no_step() {
        assert_eq!(search_steps(0, 0), 0);
        assert_eq!(search_steps(7, 0), 0);
    }

    #[test]
    fn search_steps_do_not_overflow_or_pass_five() {
        assert_eq!(search_steps(u32::MAX, u32::MAX), 5);
        assert_eq!(search_steps(u32::MAX, 1), 5);
    }

    proptest::proptest! {
        #[test]
        fn search_steps_never_fall_as_time_passes(total in 1_u32..=10_000, a in 0_u32..=12_000, b in 0_u32..=12_000) {
            let (earlier, later) = (a.min(b), a.max(b));

            proptest::prop_assert!(search_steps(earlier, total) <= search_steps(later, total));
            proptest::prop_assert!(search_steps(later, total) <= SEARCH_STEPS);
        }
    }

    #[test]
    fn the_status_line_shows_health() {
        assert_eq!(health_text(70, 100), "HP 70/100");
        assert_eq!(health_text(0, 100), "HP 0/100");
        assert_eq!(health_text(100, 100), "HP 100/100");
        assert_eq!(health_text(5, 12), "HP 5/12");
    }

    #[test]
    fn the_status_line_shows_wave_and_score() {
        assert_eq!(arena_text(3, 200), "Wave 3  Score 200");
        assert_eq!(arena_text(1, 0), "Wave 1  Score 0");
        assert_eq!(arena_text(12, 4_000), "Wave 12  Score 4000");
    }

    #[test]
    fn the_death_overlay_shows_only_when_dead() {
        let screen = [800, 600];

        let alive = death_overlay(false, screen);
        let dead = death_overlay(true, screen);

        assert_eq!(alive, None);
        let dead = dead.expect("a dead player sees the overlay");
        assert_eq!((dead.min, dead.max), ([0.0, 0.0], [800.0, 600.0]));
        assert!(dead.rgba[3] > 0 && dead.rgba[3] < 255, "{dead:?}");
        assert_eq!(death_text(false), None);
        assert_eq!(death_text(true), Some("Dead - press F8 to restart"));
    }
}

#[cfg(test)]
mod part_wording_tests {
    use super::*;

    #[test]
    fn each_part_reads_as_its_own_name() {
        let parts = [
            (BodyPart::Head, "head"),
            (BodyPart::Torso, "torso"),
            (BodyPart::LeftArm, "left arm"),
            (BodyPart::RightArm, "right arm"),
            (BodyPart::LeftLeg, "left leg"),
            (BodyPart::RightLeg, "right leg"),
        ];

        let words: Vec<&str> = parts.iter().map(|&(p, _)| part_text(p)).collect();

        let expected: Vec<&str> = parts.iter().map(|&(_, w)| w).collect();
        assert_eq!(words, expected);
    }
}
