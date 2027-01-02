//! The key bar along the bottom of a shell screen: the entries a game gives, each with its label,
//! the keys bound to it and the action the game is told when it is chosen. Everything here is
//! plain data and geometry, so key and click hit tests need no egui.

use moho_input::bindings::{Binding, Input, Modifiers, Trigger};
use moho_input::key::Key;

use crate::menu::{BAND, CONTROL_HEIGHT, Rect};

/// One entry of a screen's key bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyBarEntry<A> {
    pub label: String,
    /// Shown in order inside one bracket ("Sort [T / Y]"); press bindings also run the entry. On
    /// an item screen a press binding on the left button with at least one modifier also runs it,
    /// on a click on an item with those modifiers held; a left click with no modifier is never
    /// the entry's. On an item screen a hold binding on a key runs the entry once the key has
    /// been down for the stack's hold time (see `MenuStack::advance`); a press entry on the same
    /// key then runs on the release instead of the press. A hold on a menu screen, a click or a
    /// prompt or tab does nothing.
    pub bindings: Vec<Binding>,
    /// Drawn greyed; neither its keys nor a click, its own or a bound one, choose it.
    pub greyed: bool,
    /// Not drawn and not clickable, takes no width; its keys and its bound click still choose it.
    pub hidden: bool,
    pub action: A,
}

impl<A> KeyBarEntry<A> {
    /// An entry with no bindings, neither greyed nor hidden.
    pub fn new(label: impl Into<String>, action: A) -> Self {
        Self {
            label: label.into(),
            bindings: Vec::new(),
            greyed: false,
            hidden: false,
            action,
        }
    }
}

/// The text of `entry` on the bar: its label, then its bindings as the Controls page labels them,
/// joined by " / " inside one bracket; the label alone when it has none.
pub(crate) fn entry_text<A>(entry: &KeyBarEntry<A>) -> String {
    if entry.bindings.is_empty() {
        return entry.label.clone();
    }
    let keys: Vec<String> = entry
        .bindings
        .iter()
        .map(|binding| binding.label())
        .collect();
    format!("{} [{}]", entry.label, keys.join(" / "))
}

/// The widest an entry's box is, in points.
const ENTRY_WIDTH: f32 = 192.0;
/// Space kept free across the window, shared by the entries when they would not fit.
const BAR_MARGIN: f32 = 32.0;

/// The boxes of `count` entries on a window `size` points across and tall, left to right.
pub(crate) fn entry_rects(count: usize, size: [f32; 2]) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let width = ENTRY_WIDTH
        .min((size[0] - BAR_MARGIN) / count as f32)
        .max(0.0);
    let left = (size[0] - width * count as f32) / 2.0;
    let top = size[1] - BAND + (BAND - CONTROL_HEIGHT) / 2.0;
    (0..count)
        .map(|at| {
            let x = left + width * at as f32;
            Rect {
                min: [x, top],
                max: [x + width, top + CONTROL_HEIGHT],
            }
        })
        .collect()
}

/// The modifier `input` is, or `NONE` for any other input.
fn modifier_of(input: Input) -> Modifiers {
    match input {
        Input::Key(Key::Ctrl) => Modifiers::CTRL,
        Input::Key(Key::Shift) => Modifiers::SHIFT,
        Input::Key(Key::Alt) => Modifiers::ALT,
        _ => Modifiers::NONE,
    }
}

const MODIFIERS: [Modifiers; 3] = [Modifiers::CTRL, Modifiers::SHIFT, Modifiers::ALT];

/// The modifiers held after `input` is pressed (`pressed`) or released.
pub(crate) fn modifiers_after(held: Modifiers, input: Input, pressed: bool) -> Modifiers {
    let changed = modifier_of(input);
    if pressed {
        return held.and(changed);
    }
    MODIFIERS
        .into_iter()
        .filter(|modifier| held.contains(*modifier) && *modifier != changed)
        .fold(Modifiers::NONE, Modifiers::and)
}

/// Whether some binding of any entry, greyed or not and whatever its trigger, is on `input`, or
/// needs `input` as a held modifier.
pub(crate) fn bar_uses<'a, A: 'a>(
    entries: impl IntoIterator<Item = &'a KeyBarEntry<A>>,
    input: Input,
) -> bool {
    entries
        .into_iter()
        .any(|entry| bindings_use(&entry.bindings, input))
}

/// Whether some of `bindings`, whatever its trigger, is on `input` or needs `input` as a held
/// modifier.
pub(crate) fn bindings_use(bindings: &[Binding], input: Input) -> bool {
    let modifier = modifier_of(input);
    bindings.iter().any(|binding| {
        binding.input == input
            || (modifier != Modifiers::NONE && binding.modifiers.contains(modifier))
    })
}

/// How many modifiers the best of `bindings` that `input` presses needs while `held` are down:
/// among the press bindings on `input` whose modifiers are all held, the most; `None` when no
/// binding is pressed.
pub(crate) fn pressed_by(bindings: &[Binding], input: Input, held: Modifiers) -> Option<usize> {
    triggered_by(bindings, input, held, Trigger::Press)
}

/// [`pressed_by`] for the bindings of any one `trigger`.
fn triggered_by(
    bindings: &[Binding],
    input: Input,
    held: Modifiers,
    trigger: Trigger,
) -> Option<usize> {
    bindings
        .iter()
        .filter(|b| b.trigger == trigger && b.input == input)
        .filter(|b| held.contains(b.modifiers))
        .map(|b| {
            MODIFIERS
                .iter()
                .filter(|m| b.modifiers.contains(**m))
                .count()
        })
        .max()
}

/// The index of the entry `input` chooses while `held` modifiers are down, if any: among the
/// enabled entries with a press binding on `input` whose modifiers are all held, the binding with
/// the most modifiers, then the first in bar order.
pub(crate) fn chosen<'a, A: 'a>(
    entries: impl IntoIterator<Item = &'a KeyBarEntry<A>>,
    input: Input,
    held: Modifiers,
) -> Option<usize> {
    best_match(entries, input, held, Trigger::Press).map(|(at, _)| at)
}

/// What a press of a key does on a screen with a key bar.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Press {
    /// Chooses the entry at this index on the press.
    Act(usize),
    /// Waits for the release or the hold time: the release chooses `tap`, if any, and the hold
    /// time chooses `hold`.
    Wait { tap: Option<usize>, hold: usize },
}

/// What pressing `input` does while `held` modifiers are down, among the enabled entries of
/// `entries`; `holds` is whether hold bindings count, as on an item screen.
///
/// With no live hold the best press entry acts. Otherwise the key waits, unless the best press
/// binding needs more modifiers than the best hold, when it acts (so Shift+F never waits for
/// Hold F). The tap is the press entry that needs as many modifiers as the hold; one that needs
/// fewer is not the tap.
pub(crate) fn press_of<A>(
    entries: &[KeyBarEntry<A>],
    input: Input,
    held: Modifiers,
    holds: bool,
) -> Option<Press> {
    let press = best_match(entries, input, held, Trigger::Press);
    let hold = holds
        .then(|| best_match(entries, input, held, Trigger::Hold))
        .flatten();
    match (press, hold) {
        (press, None) => press.map(|(at, _)| Press::Act(at)),
        (Some((at, needs)), Some((_, hold_needs))) if needs > hold_needs => Some(Press::Act(at)),
        (press, Some((hold, hold_needs))) => Some(Press::Wait {
            tap: press
                .filter(|(_, needs)| *needs == hold_needs)
                .map(|(at, _)| at),
            hold,
        }),
    }
}

/// [`chosen`], refusing a winner that needs no modifier, so a plain click stays the screen's
/// whatever is bound to it.
pub(crate) fn chosen_with_modifier<'a, A: 'a>(
    entries: impl IntoIterator<Item = &'a KeyBarEntry<A>>,
    input: Input,
    held: Modifiers,
) -> Option<usize> {
    best_match(entries, input, held, Trigger::Press)
        .filter(|(_, modifiers)| *modifiers > 0)
        .map(|(at, _)| at)
}

/// The winning entry's index and its binding's modifier count, among the bindings of `trigger`.
fn best_match<'a, A: 'a>(
    entries: impl IntoIterator<Item = &'a KeyBarEntry<A>>,
    input: Input,
    held: Modifiers,
    trigger: Trigger,
) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (at, entry) in entries.into_iter().enumerate().filter(|(_, e)| !e.greyed) {
        if let Some(most) = triggered_by(&entry.bindings, input, held, trigger)
            && best.is_none_or(|(_, so_far)| most > so_far)
        {
            best = Some((at, most));
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use moho_input::bindings::Trigger;
    use moho_input::key::{Key, MouseButton};
    use proptest::prelude::{any, proptest};

    use super::*;
    use crate::menu::BAND;

    const SIZE: [f32; 2] = [1280.0, 720.0];

    fn entry(label: &str, bindings: Vec<Binding>, action: u32) -> KeyBarEntry<u32> {
        KeyBarEntry {
            label: label.to_owned(),
            bindings,
            greyed: false,
            hidden: false,
            action,
        }
    }

    fn greyed(mut entry: KeyBarEntry<u32>) -> KeyBarEntry<u32> {
        entry.greyed = true;
        entry
    }

    fn t() -> Binding {
        Binding::key(Key::T)
    }

    fn key(key: Key) -> Input {
        Input::Key(key)
    }

    #[test]
    fn an_unbound_entry_shows_its_label_alone() {
        let entry = entry("Sort", vec![], 1);

        assert_eq!(entry_text(&entry), "Sort");
    }

    #[test]
    fn a_bound_entry_shows_its_key_in_brackets() {
        assert_eq!(entry_text(&entry("Sort", vec![t()], 1)), "Sort [T]");
        assert_eq!(
            entry_text(&entry("Close", vec![Binding::key(Key::Tab)], 2)),
            "Close [Tab]"
        );
        assert_eq!(
            entry_text(&entry("Take all", vec![Binding::key(Key::Space)], 3)),
            "Take all [Spacebar]",
            "the label the Controls page shows, not the persisted name"
        );
    }

    #[test]
    fn a_hold_chord_or_mouse_binding_shows_as_the_controls_page_labels_it() {
        let hold = entry("Sort", vec![t().held()], 1);
        let chord = entry("Sort", vec![t().with(Modifiers::CTRL)], 1);
        let double = entry("Sort", vec![t().doubled()], 1);
        let mouse = entry("Sort", vec![Binding::mouse(MouseButton::Right)], 1);

        assert_eq!(entry_text(&hold), "Sort [Hold T]");
        assert_eq!(entry_text(&chord), "Sort [Ctrl+T]");
        assert_eq!(entry_text(&double), "Sort [Double T]");
        assert_eq!(entry_text(&mouse), "Sort [Mouse Right]");
    }

    #[test]
    fn several_bindings_show_in_order_inside_one_bracket() {
        let entry = entry("Sort", vec![t(), Binding::key(Key::Y), t().held()], 1);

        assert_eq!(entry_text(&entry), "Sort [T / Y / Hold T]");
    }

    #[test]
    fn two_entries_get_192_wide_boxes_touching_and_centred_in_the_bottom_band() {
        let rects = entry_rects(2, SIZE);

        assert_eq!(
            rects,
            [
                Rect {
                    min: [448.0, 676.0],
                    max: [640.0, 708.0],
                },
                Rect {
                    min: [640.0, 676.0],
                    max: [832.0, 708.0],
                },
            ]
        );
    }

    #[test]
    fn six_entries_fit_1280_by_720_side_by_side_below_every_row() {
        let rects = entry_rects(6, SIZE);

        assert_eq!(rects.len(), 6);
        for (at, rect) in rects.iter().enumerate() {
            assert!(
                rect.min[0] >= 0.0 && rect.max[0] <= SIZE[0],
                "{at}: {rect:?} is outside the window across"
            );
            assert!(
                rect.min[1] >= SIZE[1] - BAND && rect.max[1] <= SIZE[1],
                "{at}: {rect:?} is outside the bottom band"
            );
            assert!(rect.max[0] > rect.min[0], "{at}: {rect:?} has no width");
        }
        for pair in rects.windows(2) {
            assert!(
                pair[0].max[0] <= pair[1].min[0],
                "{:?} overlaps {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn entries_are_32_tall_192_wide_at_most_and_centred_across_the_window() {
        for count in 1..=6 {
            let rects = entry_rects(count, SIZE);

            assert_eq!(rects.len(), count);
            let left = rects[0].min[0];
            let right = rects[count - 1].max[0];
            assert!(
                ((left + right) / 2.0 - SIZE[0] / 2.0).abs() < 0.01,
                "{count} entries are centred: {left}..{right}"
            );
            for rect in &rects {
                assert_eq!(rect.max[1] - rect.min[1], 32.0, "{count}: {rect:?}");
                assert_eq!(rect.max[0] - rect.min[0], 192.0, "{count}: {rect:?}");
                assert_eq!(rect.min[1], 676.0, "{count}: centred in the band");
            }
        }
    }

    #[test]
    fn more_entries_than_fit_shrink_to_the_width_less_32_points_shared() {
        let rects = entry_rects(8, SIZE);

        assert_eq!(rects.len(), 8);
        for rect in &rects {
            assert_eq!(rect.max[0] - rect.min[0], 156.0, "(1280 - 32) / 8");
        }
        assert_eq!(rects[0].min[0], 16.0);
        assert_eq!(rects[7].max[0], 1264.0);
    }

    #[test]
    fn the_bar_follows_the_window_size() {
        let rects = entry_rects(2, [1920.0, 1080.0]);

        assert_eq!(
            rects,
            [
                Rect {
                    min: [768.0, 1036.0],
                    max: [960.0, 1068.0],
                },
                Rect {
                    min: [960.0, 1036.0],
                    max: [1152.0, 1068.0],
                },
            ]
        );
    }

    #[test]
    fn no_entries_have_no_boxes() {
        assert_eq!(entry_rects(0, SIZE), []);
    }

    #[test]
    fn pressing_and_releasing_a_modifier_key_sets_and_clears_only_that_modifier() {
        let ctrl = modifiers_after(Modifiers::NONE, key(Key::Ctrl), true);
        let ctrl_shift = modifiers_after(ctrl, key(Key::Shift), true);
        let all = modifiers_after(ctrl_shift, key(Key::Alt), true);
        let without_shift = modifiers_after(all, key(Key::Shift), false);
        let none = modifiers_after(
            modifiers_after(without_shift, key(Key::Ctrl), false),
            key(Key::Alt),
            false,
        );

        assert_eq!(ctrl, Modifiers::CTRL);
        assert_eq!(ctrl_shift, Modifiers::CTRL.and(Modifiers::SHIFT));
        assert_eq!(
            all,
            Modifiers::CTRL.and(Modifiers::SHIFT).and(Modifiers::ALT)
        );
        assert_eq!(without_shift, Modifiers::CTRL.and(Modifiers::ALT));
        assert_eq!(none, Modifiers::NONE);
    }

    #[test]
    fn other_keys_and_buttons_leave_the_held_modifiers_alone() {
        let held = Modifiers::CTRL.and(Modifiers::ALT);

        for input in [
            key(Key::T),
            key(Key::Space),
            Input::Mouse(MouseButton::Left),
        ] {
            assert_eq!(modifiers_after(held, input, true), held, "{input:?} down");
            assert_eq!(modifiers_after(held, input, false), held, "{input:?} up");
        }
    }

    #[test]
    fn ctrl_t_chooses_the_chord_and_t_alone_does_not() {
        let entries = [entry("Sort", vec![t().with(Modifiers::CTRL)], 1)];

        let ctrl_down = modifiers_after(Modifiers::NONE, key(Key::Ctrl), true);
        let with_ctrl = chosen(&entries, key(Key::T), ctrl_down);
        let alone = chosen(&entries, key(Key::T), Modifiers::NONE);
        let ctrl_up = modifiers_after(ctrl_down, key(Key::Ctrl), false);
        let after_release = chosen(&entries, key(Key::T), ctrl_up);

        assert_eq!(with_ctrl, Some(0));
        assert_eq!(alone, None);
        assert_eq!(after_release, None, "Ctrl was released before T");
    }

    #[test]
    fn a_chord_needs_every_one_of_its_modifiers_and_extra_ones_do_not_hurt() {
        let entries = [entry(
            "Sort",
            vec![t().with(Modifiers::CTRL.and(Modifiers::SHIFT))],
            1,
        )];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::CTRL), None);
        assert_eq!(chosen(&entries, key(Key::T), Modifiers::SHIFT), None);
        assert_eq!(
            chosen(&entries, key(Key::T), Modifiers::CTRL.and(Modifiers::SHIFT)),
            Some(0)
        );
        assert_eq!(
            chosen(
                &entries,
                key(Key::T),
                Modifiers::CTRL.and(Modifiers::SHIFT).and(Modifiers::ALT)
            ),
            Some(0)
        );
    }

    #[test]
    fn a_plain_binding_runs_while_a_modifier_is_held_when_no_chord_exists() {
        let entries = [entry("Sort", vec![t()], 1)];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::NONE), Some(0));
        assert_eq!(chosen(&entries, key(Key::T), Modifiers::CTRL), Some(0));
    }

    #[test]
    fn an_input_no_entry_is_bound_to_chooses_nothing() {
        let entries = [entry("Sort", vec![t()], 1)];

        assert_eq!(chosen(&entries, key(Key::Y), Modifiers::NONE), None);
        assert_eq!(
            chosen(&entries, Input::Mouse(MouseButton::Left), Modifiers::NONE),
            None
        );
        assert_eq!(chosen::<u32>(&[], key(Key::T), Modifiers::NONE), None);
    }

    #[test]
    fn any_of_an_entrys_bindings_chooses_it_and_the_index_is_its_place_in_the_bar() {
        let entries = [
            entry("Take all", vec![Binding::key(Key::A)], 1),
            entry("Sort", vec![t(), Binding::key(Key::Y)], 2),
            entry(
                "Close",
                vec![Binding::key(Key::Tab), Binding::mouse(MouseButton::Right)],
                3,
            ),
        ];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::NONE), Some(1));
        assert_eq!(chosen(&entries, key(Key::Y), Modifiers::NONE), Some(1));
        assert_eq!(chosen(&entries, key(Key::Tab), Modifiers::NONE), Some(2));
        assert_eq!(
            chosen(&entries, Input::Mouse(MouseButton::Right), Modifiers::NONE),
            Some(2)
        );
        assert_eq!(chosen(&entries, key(Key::A), Modifiers::NONE), Some(0));
    }

    #[test]
    fn hold_and_double_bindings_never_match() {
        let entries = [
            entry("Sort", vec![t().held()], 1),
            entry("Close", vec![t().doubled()], 2),
        ];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::NONE), None);
        assert_eq!(
            entries[0].bindings[0].trigger,
            Trigger::Hold,
            "the fixture really is a hold binding"
        );
    }

    #[test]
    fn a_greyed_entry_never_matches() {
        let entries = [greyed(entry("Sort", vec![t()], 1))];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::NONE), None);
    }

    #[test]
    fn the_first_enabled_entry_in_bar_order_wins_a_shared_key() {
        let entries = [
            greyed(entry("Sort", vec![t()], 1)),
            entry("Take all", vec![t()], 2),
            entry("Close", vec![t()], 3),
        ];
        let none_greyed = [entry("Sort", vec![t()], 1), entry("Take all", vec![t()], 2)];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::NONE), Some(1));
        assert_eq!(chosen(&none_greyed, key(Key::T), Modifiers::NONE), Some(0));
    }

    fn hidden(mut entry: KeyBarEntry<u32>) -> KeyBarEntry<u32> {
        entry.hidden = true;
        entry
    }

    #[test]
    fn a_hidden_entry_still_matches_its_key_and_keeps_its_place_in_bar_order() {
        let entries = [
            entry("Sort", vec![Binding::key(Key::Y)], 1),
            hidden(entry("Use", vec![Binding::key(Key::F)], 2)),
            entry("Close", vec![Binding::key(Key::F)], 3),
        ];

        let hidden_first = chosen(&entries, key(Key::F), Modifiers::NONE);
        let shown = chosen(&entries, key(Key::Y), Modifiers::NONE);

        assert_eq!(hidden_first, Some(1), "the first enabled entry wins F");
        assert_eq!(shown, Some(0));
    }

    #[test]
    fn a_hidden_greyed_entry_does_nothing() {
        let entries = [
            greyed(hidden(entry("Use", vec![Binding::key(Key::F)], 1))),
            entry("Close", vec![Binding::key(Key::F)], 2),
        ];
        let alone = [greyed(hidden(entry("Use", vec![Binding::key(Key::F)], 1)))];

        assert_eq!(chosen(&alone, key(Key::F), Modifiers::NONE), None);
        assert_eq!(
            chosen(&entries, key(Key::F), Modifiers::NONE),
            Some(1),
            "the greyed hidden entry gives way to the next enabled one"
        );
    }

    #[test]
    fn among_equal_chords_bar_order_decides_not_the_modifier_rank() {
        let entries = [
            entry("Sort", vec![t().with(Modifiers::SHIFT)], 1),
            entry("Close", vec![t().with(Modifiers::CTRL)], 2),
        ];

        let both = chosen(&entries, key(Key::T), Modifiers::CTRL.and(Modifiers::SHIFT));

        assert_eq!(both, Some(0), "Ctrl+T does not outrank Shift+T");
    }

    #[test]
    fn a_greyed_chord_gives_way_to_a_less_specific_enabled_entry() {
        let entries = [
            entry("Sort", vec![t()], 1),
            greyed(entry("Close", vec![t().with(Modifiers::CTRL)], 2)),
        ];

        assert_eq!(chosen(&entries, key(Key::T), Modifiers::CTRL), Some(0));
    }

    proptest! {
        #[test]
        fn with_ctrl_held_ctrl_t_beats_t_and_t_runs_when_alone(
            ctrl in any::<bool>(),
            shift in any::<bool>(),
            alt in any::<bool>(),
        ) {
            let entries = [
                entry("Plain", vec![t()], 1),
                entry("Ctrl", vec![t().with(Modifiers::CTRL)], 2),
                entry(
                    "Both",
                    vec![t().with(Modifiers::CTRL.and(Modifiers::SHIFT))],
                    3,
                ),
            ];
            let mut held = Modifiers::NONE;
            for (on, modifier) in [
                (ctrl, Modifiers::CTRL),
                (shift, Modifiers::SHIFT),
                (alt, Modifiers::ALT),
            ] {
                if on {
                    held = held.and(modifier);
                }
            }

            let expected = match (ctrl, shift) {
                (true, true) => 2,
                (true, false) => 1,
                _ => 0,
            };

            proptest::prop_assert_eq!(chosen(&entries, key(Key::T), held), Some(expected));
        }

        #[test]
        fn entry_rects_never_invert_or_go_not_a_number_at_any_window_size(
            width in 0.0f32..2000.0,
            height in 0.0f32..2000.0,
            count in 0usize..12,
        ) {
            let rects = entry_rects(count, [width, height]);

            proptest::prop_assert_eq!(rects.len(), count);
            for rect in rects {
                proptest::prop_assert!(rect.min.iter().chain(&rect.max).all(|v| v.is_finite()));
                proptest::prop_assert!(rect.min[0] <= rect.max[0], "{rect:?}");
                proptest::prop_assert!(rect.min[1] <= rect.max[1], "{rect:?}");
            }
        }
    }

    #[test]
    fn a_window_narrower_than_the_margin_gives_zero_width_boxes() {
        let rects = entry_rects(3, [20.0, 720.0]);

        assert_eq!(rects.len(), 3);
        assert!(
            rects.iter().all(|rect| rect.min[0] <= rect.max[0]),
            "{rects:?}"
        );
    }

    #[test]
    fn a_window_shorter_than_the_band_never_inverts_a_box() {
        let rects = entry_rects(2, [1280.0, 30.0]);

        assert_eq!(rects.len(), 2);
        assert!(
            rects.iter().all(|rect| rect.min[1] <= rect.max[1]),
            "{rects:?}"
        );
    }
}
