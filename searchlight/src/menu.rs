//! The main, pause and settings menus as data for the engine's menu screens: which items they
//! list and what choosing each one asks of the game. The shell draws and drives them.

use moho_input::Action;
use moho_ui_shell::{
    Chevron, EngineSetting, EngineSettings, GameChoice, GameSlider, ListRow, MenuItem, MenuScreen,
    Slot,
};

use crate::controls::{ControlsDraft, label};
use crate::debug_settings::GameRows;
use crate::head_bob::HeadBobLevel;
use crate::hud::AmmoReadout;
use crate::input::SearchlightAction;
use crate::inventory::ItemAction;
use crate::levels::LEVELS;
use crate::load_time::LoadTime;

/// What choosing a menu item asks the game to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuAction {
    Play,
    Resume,
    Settings,
    Quit,
    /// Closes the top screen.
    Back,
    /// Opens the Controls page.
    Controls,
    /// Makes the Controls page's drafted bindings live and saves them.
    ApplyControls,
    /// Puts the Controls page's draft back on every action's defaults; nothing is live until Apply.
    ResetControls,
    /// The Controls row of an action, which captures its bindings and is never chosen.
    Rebind(SearchlightAction),
    /// Puts one action's drafted bindings back on its defaults; nothing is live until Apply.
    ResetAction(SearchlightAction),
    /// Answers the conflict dialog by moving the input to the capturing action.
    Replace,
    /// Answers the conflict dialog by keeping both actions as they were.
    Cancel,
    /// The item with this id in the item lists.
    Item(u32),
    /// An action a row of the item lists offers.
    ItemAction(ItemAction),
    /// Runs the first action of the selected row that needs no second row, on an inventory
    /// screen's key bar.
    UseSelected,
    /// Sends the selected row to the other container, on an inventory screen's key bar.
    QuickMove,
    /// Opens a Settings page.
    Page(SettingsPage),
    /// Switches to the level at this index of [`LEVELS`].
    Level(usize),
    /// Opens the list of levels.
    Levels,
    /// Continues a saved game; opens the not-in-this-build screen.
    Continue,
    /// Loads a saved game; opens the not-in-this-build screen.
    Load,
    /// Saves the game; opens the not-in-this-build screen.
    Save,
}

/// The row at `index` of an item list: `label` and `count`, with no tooltip or actions.
///
/// # Panics
/// If `index` does not fit a `u32`, which no list reaches.
pub fn item_row(index: usize, label: String, count: Option<u32>) -> ListRow<MenuAction> {
    ListRow {
        count,
        ..ListRow::new(
            label,
            MenuAction::Item(u32::try_from(index).expect("a list has fewer than 2^32 rows")),
        )
    }
}

/// A category of the Settings screen, in the order they are listed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    Controls,
    Mouse,
    Audio,
    Graphics,
    Display,
    Game,
}

impl SettingsPage {
    pub const ALL: [SettingsPage; 6] = [
        SettingsPage::Controls,
        SettingsPage::Mouse,
        SettingsPage::Audio,
        SettingsPage::Graphics,
        SettingsPage::Display,
        SettingsPage::Game,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SettingsPage::Controls => "Controls",
            SettingsPage::Mouse => "Mouse",
            SettingsPage::Audio => "Audio",
            SettingsPage::Graphics => "Graphics",
            SettingsPage::Display => "Display",
            SettingsPage::Game => "Game",
        }
    }
}

/// The page `setting` is shown on. The match has no wildcard arm, so an engine row added later
/// does not compile until it is placed on a page.
pub fn page_of(setting: EngineSetting) -> SettingsPage {
    match setting {
        EngineSetting::MouseSensitivity
        | EngineSetting::MouseSmoothing
        | EngineSetting::InvertMouseY => SettingsPage::Mouse,
        EngineSetting::MasterVolume
        | EngineSetting::SoundEffectVolume
        | EngineSetting::MusicVolume
        | EngineSetting::UiVolume => SettingsPage::Audio,
        EngineSetting::ShadowQuality
        | EngineSetting::SsaoQuality
        | EngineSetting::EffectsQuality
        | EngineSetting::ScatterDetail => SettingsPage::Graphics,
        EngineSetting::WindowMode | EngineSetting::Resolution => SettingsPage::Display,
    }
}

impl MenuAction {
    fn button(self) -> MenuItem<MenuAction> {
        MenuItem::Button {
            label: self.label().to_owned(),
            action: self,
            greyed: false,
        }
    }

    fn label(self) -> &'static str {
        match self {
            MenuAction::Play => "Play",
            MenuAction::Resume => "Resume",
            MenuAction::Settings => "Settings",
            MenuAction::Quit => "Quit",
            MenuAction::Back => "Back",
            MenuAction::Controls => "Controls",
            MenuAction::ApplyControls => "Apply",
            MenuAction::ResetControls => "Reset",
            MenuAction::Rebind(action) => label(action),
            MenuAction::ResetAction(_) => "Reset",
            MenuAction::Replace => "Replace",
            MenuAction::Cancel => "Cancel",
            MenuAction::Item(_) => "Item",
            MenuAction::ItemAction(_) => "Item action",
            MenuAction::UseSelected => "Use",
            MenuAction::QuickMove => "Quick move",
            MenuAction::Page(page) => page.label(),
            MenuAction::Level(index) => {
                LEVELS
                    .get(index)
                    .expect("level_screen only offers indexes of LEVELS")
                    .display
            }
            MenuAction::Levels => "Level",
            MenuAction::Continue => "Continue",
            MenuAction::Load => "Load",
            MenuAction::Save => "Save",
        }
    }
}

/// The screen Continue, Load and Save open: it says the feature comes in a later build, with a
/// Back item; Escape is Back.
pub fn not_in_this_build_screen() -> MenuScreen<MenuAction> {
    MenuScreen {
        title: Some("Comes in a later build".to_owned()),
        items: vec![MenuAction::Back.button()],
        back: Some(MenuAction::Back),
        settings: None,
        bar: Vec::new(),
    }
}

/// The list of levels, shared by the pause menu's Level button (a switch) and the main menu's
/// Play (a start): one button per shipped level by display name, then Back; Escape is Back.
pub fn level_screen() -> MenuScreen<MenuAction> {
    let mut items: Vec<MenuItem<MenuAction>> = (0..LEVELS.len())
        .map(|index| MenuAction::Level(index).button())
        .collect();
    items.push(MenuAction::Back.button());
    MenuScreen {
        title: Some("Level".to_owned()),
        items,
        back: Some(MenuAction::Back),
        settings: None,
        bar: Vec::new(),
    }
}

/// Play, Continue, Load, Settings and Quit, in that order; Escape does nothing. Play opens
/// [`level_screen`] rather than starting play.
pub fn main_screen() -> MenuScreen<MenuAction> {
    MenuScreen {
        title: None,
        items: vec![
            MenuAction::Play.button(),
            MenuAction::Continue.button(),
            MenuAction::Load.button(),
            MenuAction::Settings.button(),
            MenuAction::Quit.button(),
        ],
        back: None,
        settings: None,
        bar: Vec::new(),
    }
}

/// Resume, Save, Settings, Quit and Level, in that order; Escape resumes.
pub fn pause_screen() -> MenuScreen<MenuAction> {
    MenuScreen {
        title: None,
        items: vec![
            MenuAction::Resume.button(),
            MenuAction::Save.button(),
            MenuAction::Settings.button(),
            MenuAction::Quit.button(),
            MenuAction::Levels.button(),
        ],
        back: Some(MenuAction::Resume),
        settings: None,
        bar: Vec::new(),
    }
}

/// The Head bob slider row, starting at `level`.
pub fn head_bob_row(level: HeadBobLevel) -> MenuItem<MenuAction> {
    game_slider(
        HeadBobLevel::KEY,
        "Head bob",
        (HeadBobLevel::MIN, HeadBobLevel::MAX, HeadBobLevel::STEP),
        "%",
        level.percent(),
    )
}

/// The Load time per round slider row, starting at `load_time`.
pub fn load_time_row(load_time: LoadTime) -> MenuItem<MenuAction> {
    game_slider(
        LoadTime::KEY,
        "Load time per round",
        (LoadTime::MIN, LoadTime::MAX, LoadTime::STEP),
        "ms",
        load_time.ms(),
    )
}

/// The Ammo readout choice row, starting on `readout`.
pub fn ammo_readout_row(readout: AmmoReadout) -> MenuItem<MenuAction> {
    MenuItem::GameChoice(GameChoice {
        key: AmmoReadout::KEY.to_owned(),
        label: "Ammo readout".to_owned(),
        options: AmmoReadout::labels(),
        value: readout.position(),
    })
}

/// The Colour coding choice row, On or Off.
pub fn colour_coding_row(on: bool) -> MenuItem<MenuAction> {
    MenuItem::GameChoice(GameChoice {
        key: GameRows::COLOUR_CODING_KEY.to_owned(),
        label: "Colour coding".to_owned(),
        options: vec!["On".to_owned(), "Off".to_owned()],
        value: GameRows::colour_coding_position(on),
    })
}

/// A game slider row of whole numbers, starting at `value`.
fn game_slider(
    key: &str,
    label: &str,
    (min, max, step): (i32, i32, i32),
    unit: &str,
    value: i32,
) -> MenuItem<MenuAction> {
    MenuItem::GameSlider(GameSlider {
        key: key.to_owned(),
        label: label.to_owned(),
        min,
        max,
        step,
        unit: unit.to_owned(),
        value,
    })
}

/// The Field of view slider row, starting at `degrees`.
fn fov_row(degrees: i32) -> MenuItem<MenuAction> {
    game_slider(
        GameRows::FOV_KEY,
        "Field of view",
        (GameRows::FOV_MIN, GameRows::FOV_MAX, 1),
        "°",
        degrees,
    )
}

/// The Crosshair opacity slider row, starting at `percent`.
fn crosshair_opacity_row(percent: i32) -> MenuItem<MenuAction> {
    game_slider(
        GameRows::CROSSHAIR_OPACITY_KEY,
        "Crosshair opacity",
        (
            GameRows::CROSSHAIR_OPACITY_MIN,
            GameRows::CROSSHAIR_OPACITY_MAX,
            10,
        ),
        "%",
        percent,
    )
}

/// Titled Settings: a button for each page, in order, then Back; Escape is Back. The Controls
/// button opens the Controls page.
pub fn settings_categories_screen() -> MenuScreen<MenuAction> {
    let mut items: Vec<MenuItem<MenuAction>> = SettingsPage::ALL
        .into_iter()
        .map(|page| match page {
            SettingsPage::Controls => MenuAction::Controls.button(),
            other => MenuAction::Page(other).button(),
        })
        .collect();
    items.push(MenuAction::Back.button());
    MenuScreen {
        title: Some("Settings".to_owned()),
        items,
        back: Some(MenuAction::Back),
        settings: None,
        bar: Vec::new(),
    }
}

/// `page` titled with its label: the engine rows placed on it by [`page_of`] in listing order,
/// starting from `engine`, then its game rows starting from `game`, then Apply and a Back
/// button; Escape is Back.
pub fn settings_page(
    page: SettingsPage,
    engine: EngineSettings,
    game: &GameRows,
) -> MenuScreen<MenuAction> {
    let mut items: Vec<MenuItem<MenuAction>> = EngineSetting::ALL
        .into_iter()
        .filter(|&setting| page_of(setting) == page)
        .map(MenuItem::Setting)
        .collect();
    match page {
        SettingsPage::Display => items.push(fov_row(game.fov)),
        SettingsPage::Game => {
            items.push(crosshair_opacity_row(game.crosshair_opacity));
            items.push(head_bob_row(game.head_bob));
            items.push(load_time_row(game.load_time));
            items.push(ammo_readout_row(game.ammo_readout));
            items.push(colour_coding_row(game.colour_coding));
        }
        SettingsPage::Controls
        | SettingsPage::Mouse
        | SettingsPage::Audio
        | SettingsPage::Graphics => {}
    }
    items.push(MenuItem::Apply);
    items.push(MenuAction::Back.button());
    MenuScreen {
        title: Some(page.label().to_owned()),
        items,
        back: Some(MenuAction::Back),
        settings: Some(engine),
        bar: Vec::new(),
    }
}

/// The Controls page's rows for `draft`: one per action with its two slots, then Apply, Reset and
/// Back. `open` is the action whose details are shown under its row.
pub fn controls_rows_with(
    draft: &ControlsDraft,
    open: Option<SearchlightAction>,
) -> Vec<MenuItem<MenuAction>> {
    let mut items = Vec::new();
    for &action in SearchlightAction::ALL {
        let is_open = open == Some(action);
        items.push(MenuItem::Control {
            label: label(action).to_owned(),
            action: MenuAction::Rebind(action),
            slots: draft.slots(action),
            note: None,
            chevron: Some(if is_open {
                Chevron::Open
            } else {
                Chevron::Closed
            }),
            mode: action.toggleable().then(|| draft.mode(action)),
            changed: false,
        });
        if is_open {
            for slot in [Slot::Primary, Slot::Secondary] {
                let (trigger, modifiers) = draft.details(action, slot);
                items.push(MenuItem::Details {
                    action: MenuAction::Rebind(action),
                    slot,
                    trigger,
                    modifiers,
                });
            }
            items.push(MenuAction::ResetAction(action).button());
        }
    }
    items.push(MenuAction::ApplyControls.button());
    items.push(MenuAction::ResetControls.button());
    items.push(MenuAction::Back.button());
    items
}

/// The titled Controls page for `draft` with no action open; Escape is Back.
pub fn controls_screen(draft: &ControlsDraft) -> MenuScreen<MenuAction> {
    controls_screen_with(draft, None)
}

/// The titled Controls page for `draft` with `open` expanded; Escape is Back.
pub fn controls_screen_with(
    draft: &ControlsDraft,
    open: Option<SearchlightAction>,
) -> MenuScreen<MenuAction> {
    MenuScreen {
        title: Some("Controls".to_owned()),
        items: controls_rows_with(draft, open),
        back: Some(MenuAction::Back),
        settings: None,
        bar: Vec::new(),
    }
}

/// The dialog asking whether `input_label` moves from `by_label`'s action; Escape is Cancel.
pub fn conflict_screen(input_label: &str, by_label: &str) -> MenuScreen<MenuAction> {
    MenuScreen {
        title: Some(format!("{input_label} is used by {by_label}")),
        items: vec![MenuAction::Replace.button(), MenuAction::Cancel.button()],
        back: Some(MenuAction::Cancel),
        settings: None,
        bar: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use moho_core::prefs::Prefs;
    use moho_input::bindings::{
        Action, ActionBindings, ActionMode, Binding, Input, Modifiers, Trigger,
    };
    use moho_input::key::{Key, MouseButton};
    use moho_ui_shell::{Chevron, GameSlider, Slot};

    use super::*;
    use crate::controls::label;
    use crate::hud::AmmoReadout;
    use crate::input::SearchlightAction;

    fn level(percent: i32) -> HeadBobLevel {
        HeadBobLevel::new(percent).expect("a percentage on the grid")
    }

    #[test]
    fn the_head_bob_row_is_a_zero_to_a_hundred_percent_slider_in_steps_of_five() {
        let row = head_bob_row(level(35));

        assert_eq!(
            row,
            MenuItem::GameSlider(GameSlider {
                key: "head_bob".to_owned(),
                label: "Head bob".to_owned(),
                min: 0,
                max: 100,
                step: 5,
                unit: "%".to_owned(),
                value: 35,
            })
        );
    }

    #[test]
    fn the_head_bob_row_starts_at_each_level_it_is_given() {
        for percent in [0, 5, 50, 100] {
            let MenuItem::GameSlider(slider) = head_bob_row(level(percent)) else {
                panic!("the Head bob row is a game slider");
            };

            assert_eq!(slider.value, percent);
            assert_eq!(slider.key, HeadBobLevel::KEY);
        }
    }

    #[test]
    fn settings_puts_the_head_bob_row_after_the_engine_rows_and_before_apply() {
        let settings = EngineSettings::from_prefs(&Prefs::default());

        let rows = GameRows {
            head_bob: level(30),
            ..GameRows::default()
        };

        let screen = settings_page(SettingsPage::Game, settings, &rows);

        let expected = vec![
            crosshair_opacity_row(100),
            head_bob_row(level(30)),
            load_time_row(LoadTime::DEFAULT),
            ammo_readout_row(AmmoReadout::CheckPips),
            colour_coding_row(true),
            MenuItem::Apply,
            MenuAction::Back.button(),
        ];
        assert_eq!(screen.items, expected);
        assert_eq!(screen.title.as_deref(), Some("Game"));
        assert_eq!(screen.back, Some(MenuAction::Back));
        assert_eq!(screen.settings, Some(settings));
    }

    fn page(page: SettingsPage) -> MenuScreen<MenuAction> {
        let settings = EngineSettings::from_prefs(&Prefs::default());
        settings_page(page, settings, &GameRows::default())
    }

    fn slider(
        key: &str,
        label: &str,
        range: (i32, i32, i32),
        unit: &str,
        value: i32,
    ) -> MenuItem<MenuAction> {
        MenuItem::GameSlider(GameSlider {
            key: key.to_owned(),
            label: label.to_owned(),
            min: range.0,
            max: range.1,
            step: range.2,
            unit: unit.to_owned(),
            value,
        })
    }

    #[test]
    fn the_categories_screen_lists_the_six_pages_in_order_then_back() {
        let screen = settings_categories_screen();

        let labels: Vec<&str> = screen
            .items
            .iter()
            .map(|item| match item {
                MenuItem::Button { label, .. } => label.as_str(),
                other => panic!("the categories screen lists only buttons, not {other:?}"),
            })
            .collect();
        assert_eq!(
            labels,
            [
                "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
            ]
        );
        assert_eq!(screen.title.as_deref(), Some("Settings"));
        assert_eq!(screen.back, Some(MenuAction::Back));
        assert_eq!(
            screen.settings, None,
            "no setting is staged on the categories"
        );
        assert_eq!(
            SettingsPage::ALL.map(SettingsPage::label),
            ["Controls", "Mouse", "Audio", "Graphics", "Display", "Game"]
        );
    }

    #[test]
    fn page_of_places_each_engine_row_on_its_page() {
        let placed = EngineSetting::ALL.map(page_of);

        assert_eq!(
            placed,
            [
                SettingsPage::Mouse,
                SettingsPage::Mouse,
                SettingsPage::Mouse,
                SettingsPage::Audio,
                SettingsPage::Audio,
                SettingsPage::Audio,
                SettingsPage::Audio,
                SettingsPage::Graphics,
                SettingsPage::Graphics,
                SettingsPage::Display,
                SettingsPage::Display,
                SettingsPage::Graphics,
                SettingsPage::Graphics,
            ]
        );
    }

    #[test]
    fn audio_page_lists_only_the_audio_rows() {
        let settings = EngineSettings::from_prefs(&Prefs::default());

        let screen = settings_page(SettingsPage::Audio, settings, &GameRows::default());

        assert_eq!(
            screen.items,
            vec![
                MenuItem::Setting(EngineSetting::MasterVolume),
                MenuItem::Setting(EngineSetting::SoundEffectVolume),
                MenuItem::Setting(EngineSetting::MusicVolume),
                MenuItem::Setting(EngineSetting::UiVolume),
                MenuItem::Apply,
                MenuAction::Back.button(),
            ],
            "master above the other volumes, then Apply and Back"
        );
        assert_eq!(screen.title.as_deref(), Some("Audio"));
        assert_eq!(screen.back, Some(MenuAction::Back));
        assert_eq!(screen.settings, Some(settings));
    }

    #[test]
    fn the_mouse_graphics_and_display_pages_list_only_their_rows_in_listing_order() {
        let mouse = page(SettingsPage::Mouse);
        let graphics = page(SettingsPage::Graphics);
        let display = page(SettingsPage::Display);

        assert_eq!(
            mouse.items,
            vec![
                MenuItem::Setting(EngineSetting::MouseSensitivity),
                MenuItem::Setting(EngineSetting::MouseSmoothing),
                MenuItem::Setting(EngineSetting::InvertMouseY),
                MenuItem::Apply,
                MenuAction::Back.button(),
            ]
        );
        assert_eq!(
            graphics.items,
            vec![
                MenuItem::Setting(EngineSetting::ShadowQuality),
                MenuItem::Setting(EngineSetting::SsaoQuality),
                MenuItem::Setting(EngineSetting::EffectsQuality),
                MenuItem::Setting(EngineSetting::ScatterDetail),
                MenuItem::Apply,
                MenuAction::Back.button(),
            ]
        );
        assert_eq!(
            display.items,
            vec![
                MenuItem::Setting(EngineSetting::WindowMode),
                MenuItem::Setting(EngineSetting::Resolution),
                slider("fov", "Field of view", (50, 90, 1), "°", 75),
                MenuItem::Apply,
                MenuAction::Back.button(),
            ]
        );
        assert_eq!(
            [mouse.title, graphics.title, display.title].map(Option::unwrap_or_default),
            ["Mouse", "Graphics", "Display"]
        );
    }

    #[test]
    fn the_game_page_lists_crosshair_opacity_then_head_bob_then_apply_and_back() {
        let rows = GameRows {
            fov: 60,
            crosshair_opacity: 30,
            head_bob: level(25),
            load_time: LoadTime::clamped(1250),
            ..GameRows::default()
        };
        let settings = EngineSettings::from_prefs(&Prefs::default());

        let screen = settings_page(SettingsPage::Game, settings, &rows);

        assert_eq!(
            screen.items,
            vec![
                slider(
                    "crosshair_opacity",
                    "Crosshair opacity",
                    (0, 100, 10),
                    "%",
                    30
                ),
                head_bob_row(level(25)),
                load_time_row(LoadTime::clamped(1250)),
                ammo_readout_row(AmmoReadout::CheckPips),
                colour_coding_row(true),
                MenuItem::Apply,
                MenuAction::Back.button(),
            ]
        );
        assert_eq!(screen.title.as_deref(), Some("Game"));
        assert_eq!(screen.back, Some(MenuAction::Back));
    }

    fn choice(key: &str, label: &str, options: &[&str], value: i32) -> MenuItem<MenuAction> {
        MenuItem::GameChoice(moho_ui_shell::GameChoice {
            key: key.to_owned(),
            label: label.to_owned(),
            options: options.iter().map(|&option| option.to_owned()).collect(),
            value,
        })
    }

    #[test]
    fn the_game_page_lists_ammo_readout_and_colour_coding() {
        let ammo_options = ["Check: pips", "Check: words", "Constant counter", "None"];
        let fresh = page(SettingsPage::Game);
        let chosen = settings_page(
            SettingsPage::Game,
            EngineSettings::from_prefs(&Prefs::default()),
            &GameRows {
                ammo_readout: AmmoReadout::Counter,
                colour_coding: false,
                ..GameRows::default()
            },
        );

        let at = |screen: &MenuScreen<MenuAction>, wanted: &MenuItem<MenuAction>| {
            screen.items.iter().position(|item| item == wanted)
        };

        let fresh_ammo = at(
            &fresh,
            &choice("ammo_readout", "Ammo readout", &ammo_options, 0),
        );
        let fresh_colour = at(
            &fresh,
            &choice("colour_coding", "Colour coding", &["On", "Off"], 0),
        );
        let chosen_ammo = at(
            &chosen,
            &choice("ammo_readout", "Ammo readout", &ammo_options, 2),
        );
        let chosen_colour = at(
            &chosen,
            &choice("colour_coding", "Colour coding", &["On", "Off"], 1),
        );
        assert!(fresh_ammo.is_some(), "{:?}", fresh.items);
        assert!(fresh_colour.is_some(), "{:?}", fresh.items);
        assert!(chosen_ammo.is_some(), "{:?}", chosen.items);
        assert!(chosen_colour.is_some(), "{:?}", chosen.items);
        assert_eq!(
            fresh_colour
                .zip(fresh_ammo)
                .map(|(colour, ammo)| colour > ammo),
            Some(true),
            "Colour coding follows Ammo readout"
        );
    }

    #[test]
    fn the_game_page_shows_a_load_time_of_750_ms_by_default() {
        let game = page(SettingsPage::Game);
        let others = [
            SettingsPage::Mouse,
            SettingsPage::Audio,
            SettingsPage::Graphics,
            SettingsPage::Display,
        ]
        .map(|at| page(at).items.contains(&load_time_row(LoadTime::DEFAULT)));

        assert!(
            game.items.contains(&slider(
                "load_time",
                "Load time per round",
                (250, 2000, 50),
                "ms",
                750
            )),
            "{:?}",
            game.items
        );
        assert_eq!(others, [false; 4], "the row is on the Game page only");
    }

    #[test]
    fn the_display_page_starts_the_field_of_view_slider_at_the_saved_value() {
        let rows = GameRows {
            fov: 90,
            ..GameRows::default()
        };
        let settings = EngineSettings::from_prefs(&Prefs::default());

        let screen = settings_page(SettingsPage::Display, settings, &rows);

        assert!(
            screen
                .items
                .contains(&slider("fov", "Field of view", (50, 90, 1), "°", 90))
        );
    }

    #[test]
    fn every_engine_setting_is_on_exactly_one_page() {
        let pages = [
            SettingsPage::Mouse,
            SettingsPage::Audio,
            SettingsPage::Graphics,
            SettingsPage::Display,
            SettingsPage::Game,
        ];

        for setting in EngineSetting::ALL {
            let homes: Vec<SettingsPage> = pages
                .into_iter()
                .filter(|&at| page(at).items.contains(&MenuItem::Setting(setting)))
                .collect();

            assert_eq!(homes, vec![page_of(setting)], "{}", setting.label());
        }
        for key in ["fov", "crosshair_opacity", HeadBobLevel::KEY] {
            let homes = pages
                .into_iter()
                .filter(|&at| {
                    page(at).items.iter().any(
                        |item| matches!(item, MenuItem::GameSlider(slider) if slider.key == key),
                    )
                })
                .count();

            assert_eq!(homes, 1, "the {key} row");
        }
    }

    type ControlRow = (String, [Option<Binding>; 2]);

    fn default_bindings() -> ActionBindings<SearchlightAction> {
        let (bindings, warnings) = ActionBindings::load(&BTreeMap::new());
        assert!(warnings.is_empty());
        bindings
    }

    fn control_rows(screen: &MenuScreen<MenuAction>) -> Vec<ControlRow> {
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Control { label, slots, .. } => Some((label.clone(), *slots)),
                _ => None,
            })
            .collect()
    }

    fn slots_of(
        bindings: &ActionBindings<SearchlightAction>,
        action: SearchlightAction,
    ) -> [Option<Binding>; 2] {
        let held = bindings.get(action);
        [held.first().copied(), held.get(1).copied()]
    }

    #[test]
    fn one_controls_row_reads_lower_weapon_more_and_shows_alt() {
        let draft = ControlsDraft::new(&crate::input::load_bindings(
            &BTreeMap::new(),
            &BTreeMap::new(),
        ));

        let screen = controls_screen(&draft);

        let rows: Vec<_> = screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Control {
                    label, slots, mode, ..
                } if label == "Lower weapon / More" => Some((*slots, *mode)),
                _ => None,
            })
            .collect();
        let alt = Binding::key(moho_input::key::Key::Alt);
        let rows_showing_alt: Vec<String> = control_rows(&screen)
            .into_iter()
            .filter(|(_, slots)| slots.contains(&Some(alt)))
            .map(|(label, _)| label)
            .collect();
        assert_eq!(
            rows,
            [(
                [Some(alt), None],
                Some(moho_input::bindings::ActionMode::Toggle)
            )]
        );
        assert_eq!(rows_showing_alt, ["Lower weapon / More"]);
    }

    #[test]
    fn the_controls_page_lists_walk_on_slash_with_its_toggle_mode() {
        let draft = ControlsDraft::new(&crate::input::load_bindings(
            &BTreeMap::new(),
            &BTreeMap::new(),
        ));

        let screen = controls_screen(&draft);

        let row = screen.items.iter().find_map(|item| match item {
            MenuItem::Control {
                label, slots, mode, ..
            } if label == "Walk" => Some((*slots, *mode)),
            _ => None,
        });
        assert_eq!(
            row,
            Some((
                [Some(Binding::key(moho_input::key::Key::Slash)), None],
                Some(moho_input::bindings::ActionMode::Toggle)
            ))
        );
    }

    #[test]
    fn controls_lists_every_action_with_its_primary_label() {
        let bindings = default_bindings();
        let draft = ControlsDraft::new(&bindings);

        let screen = controls_screen(&draft);

        let rows = control_rows(&screen);
        let expected: Vec<ControlRow> = SearchlightAction::ALL
            .iter()
            .map(|&action| (label(action).to_owned(), slots_of(&bindings, action)))
            .collect();
        assert_eq!(rows, expected, "every action, in order, with its slots");
        let primary_labels: Vec<Option<String>> = rows
            .iter()
            .map(|(_, slots)| slots[0].map(Binding::label))
            .collect();
        let expected_labels: Vec<Option<String>> = [
            "W",
            "S",
            "A",
            "D",
            "Spacebar",
            "Mouse Left",
            "R",
            "Hold R",
            "F8",
            "Q",
            "E",
            "F",
            "Tab",
            "Shift+X",
            "K",
            "Shift",
            "/",
            "C",
            "Z",
            "Mouse Right",
            "3",
            "4",
            "2",
            "Alt",
        ]
        .map(|text| Some(text.to_owned()))
        .to_vec();
        assert_eq!(primary_labels, expected_labels);
        assert_eq!(screen.back, Some(MenuAction::Back));
        assert!(
            screen.items.iter().any(|item| matches!(
                item,
                MenuItem::Button {
                    action: MenuAction::Back,
                    ..
                }
            )),
            "the page has a Back button"
        );
    }

    #[test]
    fn an_action_with_no_binding_is_marked_unbound() {
        let mut bindings = default_bindings();
        bindings.set(SearchlightAction::LeanLeft, vec![]);
        let draft = ControlsDraft::new(&bindings);

        let rows = control_rows(&controls_screen(&draft));

        let slots = |action| {
            let at = SearchlightAction::ALL.iter().position(|&a| a == action);
            rows[at.expect("the action is listed")].1
        };
        assert_eq!(slots(SearchlightAction::LeanLeft), [None, None]);
        assert!(draft.is_unbound(SearchlightAction::LeanLeft));
        assert!(!draft.is_unbound(SearchlightAction::LeanRight));
        assert_ne!(slots(SearchlightAction::LeanRight), [None, None]);
    }

    #[test]
    fn only_toggleable_actions_show_the_checkbox() {
        let mut draft = ControlsDraft::new(&default_bindings());
        draft.set_mode(SearchlightAction::LeanRight, ActionMode::Toggle);

        let screen = controls_screen(&draft);

        let shown: Vec<(SearchlightAction, Option<ActionMode>)> = screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Control {
                    action: MenuAction::Rebind(action),
                    mode,
                    ..
                } => Some((*action, *mode)),
                _ => None,
            })
            .collect();
        let expected: Vec<(SearchlightAction, Option<ActionMode>)> = SearchlightAction::ALL
            .iter()
            .map(|&action| {
                let mode = match action {
                    SearchlightAction::LeanLeft => Some(ActionMode::Hold),
                    SearchlightAction::LeanRight => Some(ActionMode::Toggle),
                    SearchlightAction::LowReady => Some(ActionMode::Hold),
                    SearchlightAction::Walk => Some(ActionMode::Hold),
                    _ => None,
                };
                (action, mode)
            })
            .collect();
        assert_eq!(shown, expected, "Reload and the rest show no checkbox");
    }

    #[test]
    fn the_conflict_dialog_names_both_and_offers_replace_or_cancel() {
        let screen = conflict_screen("Q", "Lean left");

        assert_eq!(screen.title.as_deref(), Some("Q is used by Lean left"));
        assert_eq!(
            screen.items,
            vec![MenuAction::Replace.button(), MenuAction::Cancel.button()]
        );
        assert_eq!(screen.back, Some(MenuAction::Cancel), "Escape cancels");
    }

    #[test]
    fn check_magazine_row_shows_hold_r() {
        let draft = ControlsDraft::new(&default_bindings());

        let rows = control_rows(&controls_screen(&draft));

        let at = SearchlightAction::ALL
            .iter()
            .position(|&a| a == SearchlightAction::CheckMagazine)
            .expect("the action is listed");
        assert_eq!(rows[at].1, [Some(Binding::key(Key::R).held()), None]);
    }

    fn control_chevrons(
        screen: &MenuScreen<MenuAction>,
    ) -> Vec<(SearchlightAction, Option<Chevron>)> {
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Control {
                    action: MenuAction::Rebind(action),
                    chevron,
                    ..
                } => Some((*action, *chevron)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn every_controls_row_carries_a_chevron_and_its_whole_bindings() {
        let mut bindings = default_bindings();
        bindings.set(
            SearchlightAction::Jump,
            vec![
                Binding::key(Key::Space),
                Binding::key(Key::X).held().with(Modifiers::CTRL),
            ],
        );
        let draft = ControlsDraft::new(&bindings);

        let closed = controls_screen(&draft);
        let open = controls_screen_with(&draft, Some(SearchlightAction::Fire));

        let all_closed: Vec<_> = SearchlightAction::ALL
            .iter()
            .map(|&action| (action, Some(Chevron::Closed)))
            .collect();
        assert_eq!(control_chevrons(&closed), all_closed);
        let one_open: Vec<_> = SearchlightAction::ALL
            .iter()
            .map(|&action| {
                let chevron = if action == SearchlightAction::Fire {
                    Chevron::Open
                } else {
                    Chevron::Closed
                };
                (action, Some(chevron))
            })
            .collect();
        assert_eq!(control_chevrons(&open), one_open, "at most one row is open");
        for screen in [&closed, &open] {
            let rows = control_rows(screen);
            let expected: Vec<ControlRow> = SearchlightAction::ALL
                .iter()
                .map(|&action| (label(action).to_owned(), draft.slots(action)))
                .collect();
            assert_eq!(rows, expected, "the whole bindings, hold and chord too");
        }
        assert!(
            closed
                .items
                .iter()
                .all(|item| !matches!(item, MenuItem::Details { .. })),
            "a closed page has no details rows"
        );
    }

    #[test]
    fn an_open_action_is_followed_by_a_details_row_per_slot_and_its_reset() {
        let mut draft = ControlsDraft::new(&default_bindings());
        draft.pick(
            SearchlightAction::CheckMagazine,
            Slot::Secondary,
            Trigger::Press,
            Modifiers::SHIFT,
        );
        let action = SearchlightAction::CheckMagazine;

        let screen = controls_screen_with(&draft, Some(action));

        let at = screen
            .items
            .iter()
            .position(|item| {
                matches!(item, MenuItem::Control { action: MenuAction::Rebind(a), .. } if *a == action)
            })
            .expect("the action is listed");
        assert_eq!(
            screen.items[at + 1..at + 4],
            [
                MenuItem::Details {
                    action: MenuAction::Rebind(action),
                    slot: Slot::Primary,
                    trigger: Trigger::Hold,
                    modifiers: Modifiers::NONE,
                },
                MenuItem::Details {
                    action: MenuAction::Rebind(action),
                    slot: Slot::Secondary,
                    trigger: Trigger::Press,
                    modifiers: Modifiers::SHIFT,
                },
                MenuAction::ResetAction(action).button(),
            ],
            "the empty slot shows its preset"
        );
        let details = screen
            .items
            .iter()
            .filter(|item| matches!(item, MenuItem::Details { .. }))
            .count();
        assert_eq!(details, 2, "no other action shows details");
    }

    #[test]
    fn only_an_open_page_offers_the_actions_reset_beside_the_pages_own() {
        let draft = ControlsDraft::new(&default_bindings());
        let reset_buttons = |screen: &MenuScreen<MenuAction>| {
            screen
                .items
                .iter()
                .filter(|item| matches!(item, MenuItem::Button { label, .. } if label == "Reset"))
                .cloned()
                .collect::<Vec<_>>()
        };

        let closed = reset_buttons(&controls_screen(&draft));
        let open = reset_buttons(&controls_screen_with(&draft, Some(SearchlightAction::Fire)));

        assert_eq!(closed, [MenuAction::ResetControls.button()]);
        assert_eq!(
            open,
            [
                MenuAction::ResetAction(SearchlightAction::Fire).button(),
                MenuAction::ResetControls.button()
            ]
        );
    }

    #[test]
    fn controls_shows_the_input_a_draft_holds() {
        let mut draft = ControlsDraft::new(&default_bindings());
        draft.capture(SearchlightAction::Reload, Slot::Primary, Input::Key(Key::T));
        draft.capture(
            SearchlightAction::Fire,
            Slot::Primary,
            Input::Mouse(MouseButton::Middle),
        );

        let rows = control_rows(&controls_screen(&draft));

        let slots = |action| {
            let at = SearchlightAction::ALL.iter().position(|&a| a == action);
            rows[at.expect("the action is listed")].1
        };
        assert_eq!(
            slots(SearchlightAction::Reload),
            [Some(Binding::key(Key::T)), None]
        );
        assert_eq!(
            slots(SearchlightAction::Fire),
            [Some(Binding::mouse(MouseButton::Middle)), None]
        );
        assert_eq!(
            slots(SearchlightAction::CheckMagazine),
            [Some(Binding::key(Key::R).held()), None]
        );
    }

    fn buttons(screen: &MenuScreen<MenuAction>) -> Vec<(String, MenuAction)> {
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, action, .. } => Some((label.clone(), *action)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_level_screen_lists_every_level_by_display_name_then_back() {
        let screen = level_screen();

        let mut expected: Vec<(String, MenuAction)> = LEVELS
            .iter()
            .enumerate()
            .map(|(index, level)| (level.display.to_owned(), MenuAction::Level(index)))
            .collect();
        expected.push(("Back".to_owned(), MenuAction::Back));
        assert_eq!(buttons(&screen), expected);
        assert_eq!(screen.back, Some(MenuAction::Back));
    }

    #[test]
    fn the_pause_screen_offers_a_level_button_beside_resume_settings_and_quit() {
        let labels: Vec<String> = buttons(&pause_screen())
            .into_iter()
            .map(|(label, _)| label)
            .collect();

        for wanted in ["Resume", "Settings", "Quit", "Level"] {
            assert!(labels.iter().any(|label| label == wanted), "{labels:?}");
        }
    }

    #[test]
    fn main_screen_lists_play_continue_load_settings_quit() {
        let screen = main_screen();

        assert_eq!(
            buttons(&screen),
            [
                ("Play".to_owned(), MenuAction::Play),
                ("Continue".to_owned(), MenuAction::Continue),
                ("Load".to_owned(), MenuAction::Load),
                ("Settings".to_owned(), MenuAction::Settings),
                ("Quit".to_owned(), MenuAction::Quit),
            ]
        );
        assert_eq!(screen.items.len(), 5, "only buttons");
        assert_eq!(screen.back, None, "Escape does nothing on the main menu");
    }

    #[test]
    fn pause_screen_lists_save_directly_after_resume() {
        let screen = pause_screen();

        assert_eq!(
            buttons(&screen),
            [
                ("Resume".to_owned(), MenuAction::Resume),
                ("Save".to_owned(), MenuAction::Save),
                ("Settings".to_owned(), MenuAction::Settings),
                ("Quit".to_owned(), MenuAction::Quit),
                ("Level".to_owned(), MenuAction::Levels),
            ]
        );
        assert_eq!(screen.items.len(), 5, "only buttons");
        assert_eq!(screen.back, Some(MenuAction::Resume), "Escape resumes");
    }

    #[test]
    fn the_main_screen_has_no_level_button() {
        let labels: Vec<String> = buttons(&main_screen())
            .into_iter()
            .map(|(label, _)| label)
            .collect();

        assert!(!labels.iter().any(|label| label == "Level"), "{labels:?}");
    }
}
