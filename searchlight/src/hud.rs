//! Wording the player reads for rifle state.

use glam::Vec3;
use searchlight_rules::prelude::*;

use crate::control::ControlAction;
use crate::mode::Tally;
use crate::sim::Feedback;

/// How a magazine check or the rounds left read on screen, chosen on the Game page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AmmoReadout {
    /// A check shows pips.
    CheckPips,
    /// A check shows words.
    CheckWords,
    /// The rounds left always show and a check adds nothing.
    Counter,
    /// A check shows nothing.
    None,
}

impl AmmoReadout {
    /// The preference key the choice is saved under.
    pub const KEY: &'static str = "ammo_readout";

    /// The choices in the order the row steps through them, which is also how a saved position
    /// reads: new choices go at the end.
    pub const ALL: [AmmoReadout; 4] = [
        AmmoReadout::CheckPips,
        AmmoReadout::CheckWords,
        AmmoReadout::Counter,
        AmmoReadout::None,
    ];

    /// The position of this choice in [`AmmoReadout::ALL`].
    pub fn position(self) -> i32 {
        let index = Self::ALL
            .iter()
            .position(|&choice| choice == self)
            .expect("every choice is in ALL");
        i32::try_from(index).expect("ALL has a handful of choices")
    }

    /// Whether a magazine check shows a reading under this choice.
    pub fn shows_checks(self) -> bool {
        matches!(self, AmmoReadout::CheckPips | AmmoReadout::CheckWords)
    }

    /// The name the Ammo readout row shows for this choice.
    pub fn label(self) -> &'static str {
        match self {
            AmmoReadout::CheckPips => "Check: pips",
            AmmoReadout::CheckWords => "Check: words",
            AmmoReadout::Counter => "Constant counter",
            AmmoReadout::None => "None",
        }
    }

    /// The choice at `position`, or `None` when no choice is there.
    pub fn from_position(position: i32) -> Option<Self> {
        usize::try_from(position)
            .ok()
            .and_then(|index| Self::ALL.get(index).copied())
    }
}

/// The colour a readout is drawn in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadoutColour {
    White,
    Yellow,
    Red,
}

/// A readout's text and the colour it is drawn in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AmmoText {
    pub text: String,
    pub colour: ReadoutColour,
}

/// What a magazine check shows under `readout`: pips or words for the `reading`, coloured by its
/// band while `colour_coding` is on and white otherwise. `None` when the choice shows no check
/// (the counter and None).
pub fn check_text(
    reading: MagazineReading,
    readout: AmmoReadout,
    colour_coding: bool,
) -> Option<AmmoText> {
    let text = match readout {
        AmmoReadout::CheckPips => pips_text(reading),
        AmmoReadout::CheckWords => words_text(reading),
        AmmoReadout::Counter | AmmoReadout::None => return None,
    };
    Some(AmmoText {
        text,
        colour: band_colour(reading, colour_coding),
    })
}

/// The always-on counter: rounds in the magazine (`X` with no magazine), then `+ 1` for a
/// chambered round. It is always white.
pub fn counter_text(reading: MagazineReading) -> AmmoText {
    let rounds = reading
        .rounds()
        .map_or_else(|| "X".to_owned(), |rounds| rounds.to_string());
    AmmoText {
        text: if reading.chambered() {
            format!("{rounds} + 1")
        } else {
            rounds
        },
        colour: ReadoutColour::White,
    }
}

/// The pips of `reading`: a filled circle per lit pip of six, or `X` with no magazine, then ` +`
/// for a chambered round.
fn pips_text(reading: MagazineReading) -> String {
    let mut text = if reading.band().is_none() {
        "X".to_owned()
    } else {
        let lit = usize::from(reading.pips());
        format!("{}{}", "●".repeat(lit), "○".repeat(6 - lit))
    };
    if reading.chambered() {
        text.push_str(" +");
    }
    text
}

/// The words of `reading`'s band, or `No magazine`, then ` + 1` for a chambered round.
fn words_text(reading: MagazineReading) -> String {
    let mut text = match reading.band() {
        Some(MagazineLevel::Full) => "Full",
        Some(MagazineLevel::MostlyFull) => "Mostly full",
        Some(MagazineLevel::AboutHalf) => "About half",
        Some(MagazineLevel::AlmostEmpty) => "Almost empty",
        Some(MagazineLevel::Empty) => "Empty",
        None => "No magazine",
    }
    .to_owned();
    if reading.chambered() {
        text.push_str(" + 1");
    }
    text
}

/// The colour of `reading`: white when full or mostly full, yellow about half, red when almost
/// empty, empty or without a magazine; always white with `colour_coding` off.
fn band_colour(reading: MagazineReading, colour_coding: bool) -> ReadoutColour {
    if !colour_coding {
        return ReadoutColour::White;
    }
    match reading.band() {
        Some(MagazineLevel::Full | MagazineLevel::MostlyFull) => ReadoutColour::White,
        Some(MagazineLevel::AboutHalf) => ReadoutColour::Yellow,
        Some(MagazineLevel::AlmostEmpty | MagazineLevel::Empty) | None => ReadoutColour::Red,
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

    /// The reading of a 30-round magazine holding `rounds`, with a round chambered or not.
    fn reading(rounds: u32, chambered: bool) -> MagazineReading {
        MagazineReading::of(Some(&mag(30, rounds)), chambered)
    }

    fn text_of(reading: MagazineReading, readout: AmmoReadout, colour_coding: bool) -> String {
        check_text(reading, readout, colour_coding)
            .expect("a check style shows a reading")
            .text
    }

    #[test]
    fn a_14_of_30_chambered_check_reads_about_half_plus_one_three_pips_or_nothing() {
        let check = reading(14, true);

        let words = check_text(check, AmmoReadout::CheckWords, true);
        let pips = check_text(check, AmmoReadout::CheckPips, true);
        let none = check_text(check, AmmoReadout::None, true);

        assert_eq!(
            words.map(|shown| shown.text).as_deref(),
            Some("About half + 1")
        );
        assert_eq!(pips.map(|shown| shown.text).as_deref(), Some("●●●○○○ +"));
        assert_eq!(none, None);
    }

    #[test]
    fn a_reading_with_no_magazine_and_a_chambered_round_reads_no_magazine_plus_one() {
        let check = MagazineReading::of(None, true);

        let words = check_text(check, AmmoReadout::CheckWords, true);

        assert_eq!(
            words,
            Some(AmmoText {
                text: "No magazine + 1".to_owned(),
                colour: ReadoutColour::Red,
            })
        );
    }

    #[test]
    fn a_reading_with_no_magazine_and_no_chambered_round_reads_x_in_pips_and_no_magazine_in_words()
    {
        let check = MagazineReading::of(None, false);
        let chambered = MagazineReading::of(None, true);

        let pips = text_of(check, AmmoReadout::CheckPips, true);
        let words = text_of(check, AmmoReadout::CheckWords, true);
        let chambered_pips = text_of(chambered, AmmoReadout::CheckPips, true);

        assert_eq!(pips, "X");
        assert_eq!(words, "No magazine");
        assert_eq!(chambered_pips, "X +");
    }

    #[test]
    fn band_colours_are_white_white_yellow_red_red() {
        let bands = [
            (30, ReadoutColour::White),
            (25, ReadoutColour::White),
            (15, ReadoutColour::Yellow),
            (5, ReadoutColour::Red),
            (0, ReadoutColour::Red),
        ];

        for (rounds, expected) in bands {
            for readout in [AmmoReadout::CheckWords, AmmoReadout::CheckPips] {
                let shown = check_text(reading(rounds, true), readout, true)
                    .expect("a check style shows a reading");

                assert_eq!(shown.colour, expected, "{rounds} rounds, {readout:?}");
            }
        }
    }

    #[test]
    fn with_colour_coding_off_an_almost_empty_check_is_white() {
        for rounds in [0, 5, 15, 25, 30] {
            for readout in [AmmoReadout::CheckWords, AmmoReadout::CheckPips] {
                let shown = check_text(reading(rounds, true), readout, false)
                    .expect("a check style shows a reading");

                assert_eq!(
                    shown.colour,
                    ReadoutColour::White,
                    "{rounds} rounds, {readout:?}"
                );
            }
        }
        assert_eq!(
            check_text(
                MagazineReading::of(None, true),
                AmmoReadout::CheckWords,
                false
            )
            .map(|shown| shown.colour),
            Some(ReadoutColour::White)
        );
    }

    #[test]
    fn words_name_each_band_and_add_plus_one_only_for_a_chambered_round() {
        let words = [
            (30, "Full"),
            (25, "Mostly full"),
            (15, "About half"),
            (5, "Almost empty"),
            (0, "Empty"),
        ];

        for (rounds, expected) in words {
            assert_eq!(
                text_of(reading(rounds, false), AmmoReadout::CheckWords, true),
                expected
            );
            assert_eq!(
                text_of(reading(rounds, true), AmmoReadout::CheckWords, true),
                format!("{expected} + 1")
            );
        }
    }

    #[test]
    fn pips_light_one_circle_per_pip_of_six_and_a_plus_for_a_chambered_round() {
        let pips = [
            (30, "●●●●●●"),
            (29, "●●●●●○"),
            (14, "●●●○○○"),
            (1, "●○○○○○"),
            (0, "○○○○○○"),
        ];

        for (rounds, expected) in pips {
            assert_eq!(
                text_of(reading(rounds, false), AmmoReadout::CheckPips, true),
                expected
            );
            assert_eq!(
                text_of(reading(rounds, true), AmmoReadout::CheckPips, true),
                format!("{expected} +")
            );
        }
    }

    #[test]
    fn the_counter_and_none_choices_show_no_check() {
        for readout in [AmmoReadout::Counter, AmmoReadout::None] {
            assert_eq!(
                check_text(reading(14, true), readout, true),
                None,
                "{readout:?}"
            );
        }
    }

    #[test]
    fn the_counter_reads_the_magazine_rounds_plus_one_for_the_chamber() {
        let counter = counter_text(reading(13, true));

        assert_eq!(counter.text, "13 + 1");
        assert_eq!(counter.colour, ReadoutColour::White);
        assert_eq!(counter_text(reading(13, false)).text, "13");
        assert_eq!(counter_text(reading(0, true)).text, "0 + 1");
    }

    #[test]
    fn the_counter_with_no_magazine_reads_x_and_not_zero() {
        let bare = counter_text(MagazineReading::of(None, false));
        let chambered = counter_text(MagazineReading::of(None, true));

        assert_eq!(bare.text, "X");
        assert_eq!(chambered.text, "X + 1");
        assert_eq!(chambered.colour, ReadoutColour::White);
    }

    #[test]
    fn a_magazine_check_leaves_the_window_title() {
        let check = Feedback::MagazineCheck(reading(14, true));

        assert_eq!(status_text(&check, "Rifle"), None);
        assert!(!shows_strip(&check));
    }

    #[test]
    fn each_ammo_readout_choice_keeps_its_saved_position() {
        let positions = AmmoReadout::ALL.map(AmmoReadout::position);

        assert_eq!(positions, [0, 1, 2, 3]);
        assert_eq!(AmmoReadout::from_position(0), Some(AmmoReadout::CheckPips));
        assert_eq!(AmmoReadout::from_position(1), Some(AmmoReadout::CheckWords));
        assert_eq!(AmmoReadout::from_position(2), Some(AmmoReadout::Counter));
        assert_eq!(AmmoReadout::from_position(3), Some(AmmoReadout::None));
        assert_eq!(AmmoReadout::from_position(4), None);
        assert_eq!(AmmoReadout::from_position(-1), None);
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
