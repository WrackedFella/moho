//! The colour of every part of a shell screen a game or skin can recolour, by role.

use std::collections::BTreeMap;

/// A part of a shell screen that a game or skin can recolour. Each role's default is the
/// shell's flat look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[non_exhaustive]
pub enum PaintRole {
    /// Menu rows, list rows, titles and tooltips.
    Text,
    /// The focused menu row, list row or action.
    TextFocused,
    /// A refused binding's note.
    TextWarning,
    /// The scene's dim behind an open screen.
    Dim,
    /// The panel behind a screen's rows.
    Panel,
    /// A grid item's box stroke and label.
    Cell,
    /// The focused grid item's box and the place marker.
    CellFocused,
    /// The panel behind the key bar's entries.
    KeyBarPanel,
    /// A key bar entry's box stroke and label.
    KeyBarEntry,
    /// A greyed key bar entry's box stroke and label.
    KeyBarEntryGreyed,
    /// A slot's box stroke and its item's label.
    Slot,
    /// The focused slot's box.
    SlotFocused,
    /// The text of an empty slot.
    SlotEmptyText,
    /// A slots panel's caption.
    SlotCaption,
    /// The panel behind a tooltip.
    TooltipPanel,
    /// A tooltip's text.
    TooltipText,
    /// The caption that heads a compared tooltip.
    TooltipCaption,
    /// The panel behind the tooltip the game pins; it looks like `TooltipPanel` until recoloured.
    PinnedPanel,
    /// The track of a tooltip's stat bar.
    StatTrack,
    /// The fill of a tooltip's stat bar.
    StatFill,
    /// A bar span marking better than the fill.
    StatBetter,
    /// A bar span marking worse than the fill.
    StatWorse,
    /// The name in a tooltip's row of values.
    TooltipValueName,
    /// The fill behind the selected row, cell or slot.
    Selection,
    /// The frame an item screen's lists sit in.
    Frame,
    /// The well behind one list of a framed item screen.
    Well,
    /// The panel behind a framed screen's action list.
    ActionPanel,
    /// The names a list is within, on the dimmer line above a header's title.
    HeaderWithin,
    /// The 1-point lines between the cells of a framed grid.
    GridLine,
    /// The fill behind each item's box on a framed grid, over the gridlines.
    CellFill,
    /// The track of a framed grid's scrollbar.
    ScrollTrack,
    /// The thumb of a framed grid's scrollbar.
    ScrollThumb,
    /// The see-through fill of an item's overlay.
    CellOverlay,
    /// The name and words on an item's overlay.
    CellOverlayText,
    /// The see-through fill over a greyed item or slot.
    ItemGreyed,
    /// The strip behind a toast's text.
    ToastStrip,
    /// A toast's text.
    ToastText,
    /// A header's tab that is not current.
    Tab,
    /// A header's current tab, and the line under it.
    TabCurrent,
    /// A header's greyed tab.
    TabGreyed,
    /// A greyed menu row.
    TextGreyed,
    /// The focused menu row when it is greyed: a dim yellow.
    TextGreyedFocused,
    /// The dot left of a settings row whose value is changed and not applied.
    SettingChanged,
    /// A role the game names itself.
    Game(GameRole),
}

/// A role a game names itself; unset, it draws in `Text`'s colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GameRole(pub u32);

impl PaintRole {
    /// The flat look, straight-alpha sRGBA like `ScreenText::color`.
    pub const fn default_color(self) -> [u8; 4] {
        match self {
            Self::Text
            | Self::Cell
            | Self::KeyBarEntry
            | Self::Slot
            | Self::SlotCaption
            | Self::TooltipText
            | Self::StatFill
            | Self::ToastText
            | Self::Game(_) => [220, 220, 220, 255],
            Self::TabCurrent => [235, 235, 235, 255],
            Self::TabGreyed => [90, 90, 90, 255],
            Self::TextGreyed => [130, 130, 130, 255],
            Self::TextGreyedFocused => [150, 130, 50, 255],
            Self::SettingChanged => [120, 190, 255, 255],
            Self::TextFocused | Self::CellFocused | Self::SlotFocused | Self::TooltipCaption => {
                [255, 220, 80, 255]
            }
            Self::TextWarning => [255, 120, 80, 255],
            Self::Dim => [0, 0, 0, 153],
            Self::Panel
            | Self::KeyBarPanel
            | Self::TooltipPanel
            | Self::PinnedPanel
            | Self::ActionPanel => [16, 16, 24, 240],
            Self::Frame => [34, 36, 46, 245],
            Self::Well => [14, 14, 20, 255],
            Self::KeyBarEntryGreyed
            | Self::SlotEmptyText
            | Self::TooltipValueName
            | Self::HeaderWithin
            | Self::Tab => [150, 150, 150, 255],
            Self::GridLine => [44, 46, 58, 255],
            Self::CellFill | Self::ScrollTrack => [26, 27, 36, 255],
            Self::ScrollThumb => [90, 92, 104, 255],
            Self::StatTrack => [60, 60, 70, 255],
            Self::StatBetter => [110, 200, 110, 255],
            Self::StatWorse => [220, 90, 80, 255],
            Self::Selection => [90, 140, 230, 90],
            Self::CellOverlay => [8, 10, 12, 205],
            Self::CellOverlayText => [232, 230, 223, 255],
            Self::ItemGreyed => [0, 0, 0, 140],
            Self::ToastStrip => [16, 16, 24, 190],
        }
    }
}

/// The colour of every role: the game's choice where it set one, else the role's default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Palette {
    overrides: BTreeMap<PaintRole, [u8; 4]>,
}

impl Palette {
    /// The colour of `role`, straight-alpha sRGBA. A game role the game never set draws in
    /// `Text`'s colour.
    pub fn color(&self, role: PaintRole) -> [u8; 4] {
        match (self.overrides.get(&role), role) {
            (Some(color), _) => *color,
            (None, PaintRole::Game(_)) => self.color(PaintRole::Text),
            (None, _) => role.default_color(),
        }
    }

    /// Makes `role` draw in `color`, straight-alpha sRGBA.
    pub fn set(&mut self, role: PaintRole, color: [u8; 4]) {
        self.overrides.insert(role, color);
    }

    /// Returns `role` to its default colour.
    pub fn reset(&mut self, role: PaintRole) {
        self.overrides.remove(&role);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROLES: [PaintRole; 13] = [
        PaintRole::Text,
        PaintRole::TextFocused,
        PaintRole::TextWarning,
        PaintRole::Dim,
        PaintRole::Panel,
        PaintRole::Cell,
        PaintRole::CellFocused,
        PaintRole::KeyBarPanel,
        PaintRole::KeyBarEntry,
        PaintRole::KeyBarEntryGreyed,
        PaintRole::Slot,
        PaintRole::SlotFocused,
        PaintRole::SlotEmptyText,
    ];

    #[test]
    fn defaults_are_todays_colours() {
        let expected = [
            (PaintRole::Text, [220, 220, 220, 255]),
            (PaintRole::TextFocused, [255, 220, 80, 255]),
            (PaintRole::TextWarning, [255, 120, 80, 255]),
            (PaintRole::Dim, [0, 0, 0, 153]),
            (PaintRole::Panel, [16, 16, 24, 240]),
            (PaintRole::Cell, [220, 220, 220, 255]),
            (PaintRole::CellFocused, [255, 220, 80, 255]),
            (PaintRole::KeyBarPanel, [16, 16, 24, 240]),
            (PaintRole::KeyBarEntry, [220, 220, 220, 255]),
            (PaintRole::KeyBarEntryGreyed, [150, 150, 150, 255]),
            (PaintRole::Slot, [220, 220, 220, 255]),
            (PaintRole::SlotFocused, [255, 220, 80, 255]),
            (PaintRole::SlotEmptyText, [150, 150, 150, 255]),
        ];

        let defaults = expected.map(|(role, _)| (role, role.default_color()));

        assert_eq!(defaults, expected);
        assert_eq!(
            expected.map(|(role, _)| role),
            ROLES,
            "every role has a row here"
        );
    }

    #[test]
    fn a_fresh_palette_gives_every_role_its_default() {
        let palette = Palette::default();

        for role in ROLES {
            assert_eq!(palette.color(role), role.default_color(), "{role:?}");
        }
        assert_eq!(
            palette.color(PaintRole::KeyBarEntryGreyed),
            [150, 150, 150, 255]
        );
    }

    #[test]
    fn setting_a_role_changes_that_role_only() {
        let mut palette = Palette::default();

        palette.set(PaintRole::Text, [1, 2, 3, 4]);

        assert_eq!(palette.color(PaintRole::Text), [1, 2, 3, 4]);
        for role in ROLES.into_iter().filter(|role| *role != PaintRole::Text) {
            assert_eq!(palette.color(role), role.default_color(), "{role:?}");
        }
    }

    #[test]
    fn setting_a_role_again_replaces_its_colour() {
        let mut palette = Palette::default();

        palette.set(PaintRole::Panel, [1, 2, 3, 4]);
        palette.set(PaintRole::Panel, [9, 8, 7, 6]);

        assert_eq!(palette.color(PaintRole::Panel), [9, 8, 7, 6]);
    }

    #[test]
    fn resetting_a_role_restores_its_default_and_the_palette_equals_a_fresh_one() {
        let mut palette = Palette::default();
        palette.set(PaintRole::Dim, [5, 5, 5, 5]);
        palette.set(PaintRole::Cell, [6, 6, 6, 6]);

        palette.reset(PaintRole::Dim);
        let after_one = palette.clone();
        palette.reset(PaintRole::Cell);

        assert_eq!(after_one.color(PaintRole::Dim), [0, 0, 0, 153]);
        assert_eq!(after_one.color(PaintRole::Cell), [6, 6, 6, 6]);
        assert_eq!(palette, Palette::default());
    }

    #[test]
    fn resetting_a_role_that_was_never_set_changes_nothing() {
        let mut palette = Palette::default();

        palette.reset(PaintRole::Text);

        assert_eq!(palette, Palette::default());
    }

    #[test]
    fn the_tooltip_roles_default_to_the_panel_text_and_focused_text_looks() {
        let defaults = [
            PaintRole::TooltipPanel,
            PaintRole::TooltipText,
            PaintRole::TooltipCaption,
        ]
        .map(PaintRole::default_color);

        assert_eq!(
            defaults,
            [
                PaintRole::Panel.default_color(),
                PaintRole::Text.default_color(),
                PaintRole::TextFocused.default_color(),
            ]
        );
    }

    #[test]
    fn the_stat_roles_default_to_their_colours() {
        let defaults = [
            PaintRole::StatTrack,
            PaintRole::StatFill,
            PaintRole::StatBetter,
            PaintRole::StatWorse,
            PaintRole::TooltipValueName,
        ]
        .map(PaintRole::default_color);

        assert_eq!(
            defaults,
            [
                [60, 60, 70, 255],
                PaintRole::Text.default_color(),
                [110, 200, 110, 255],
                [220, 90, 80, 255],
                [150, 150, 150, 255],
            ]
        );
    }

    #[test]
    fn an_unset_game_role_has_the_text_colour_and_a_set_one_its_own() {
        let mut palette = Palette::default();
        let orange = PaintRole::Game(GameRole(7));
        let other = PaintRole::Game(GameRole(8));

        let unset = palette.color(orange);
        palette.set(orange, [255, 140, 0, 255]);

        assert_eq!(unset, PaintRole::Text.default_color());
        assert_eq!(palette.color(orange), [255, 140, 0, 255]);
        assert_eq!(
            palette.color(other),
            PaintRole::Text.default_color(),
            "another game role is not affected"
        );
    }

    #[test]
    fn setting_a_tooltip_role_changes_that_role_only() {
        let mut palette = Palette::default();

        palette.set(PaintRole::TooltipText, [1, 2, 3, 4]);

        assert_eq!(palette.color(PaintRole::TooltipText), [1, 2, 3, 4]);
        assert_eq!(
            palette.color(PaintRole::Text),
            PaintRole::Text.default_color()
        );
        assert_eq!(
            palette.color(PaintRole::TooltipCaption),
            PaintRole::TextFocused.default_color()
        );
    }
}
