//! The settings rows of a menu screen: choosing, applying and nudging the engine and game values
//! staged on it.

use std::collections::BTreeMap;

use crate::settings::{Control, EngineSetting, EngineSettings, GameChoice, GameSlider};

use super::{MenuEvent, MenuItem, Open};

impl<A: Clone> Open<A> {
    /// What choosing `row` does: a button chooses its action, a settings row flips or cycles
    /// its staged value, Apply hands over the staged values and makes them the baseline.
    pub(super) fn choose(&mut self, row: usize) -> Vec<MenuEvent<A>> {
        if self.is_greyed(row) {
            return Vec::new();
        }
        match self.screen.items.get(row) {
            Some(MenuItem::Button { action, .. }) => vec![MenuEvent::Chosen(action.clone())],
            Some(MenuItem::Setting(setting)) => {
                if let Some(staged) = &mut self.staged {
                    cycle(staged, *setting);
                }
                Vec::new()
            }
            Some(MenuItem::Apply) => self.apply(),
            Some(MenuItem::GameChoice(choice)) => {
                let advanced = choice.advanced(self.choice_value(choice));
                self.game_staged.insert(choice.key.clone(), advanced);
                Vec::new()
            }
            Some(MenuItem::Control { .. } | MenuItem::Details { .. } | MenuItem::GameSlider(_))
            | None => Vec::new(),
        }
    }

    /// Applies the staged engine values and every game row's value, making them the baseline.
    /// The engine values come first; the game values are the whole set, one entry per key, the
    /// first row in item order winning a key shared by rows that start apart.
    fn apply(&mut self) -> Vec<MenuEvent<A>> {
        let mut events = Vec::new();
        if let Some(staged) = self.staged {
            self.screen.settings = Some(staged);
            events.push(MenuEvent::SettingsApplied(staged));
        }
        let mut games = BTreeMap::new();
        for item in &self.screen.items {
            match item {
                MenuItem::GameSlider(slider) => {
                    games
                        .entry(slider.key.clone())
                        .or_insert_with(|| self.game_value(slider));
                }
                MenuItem::GameChoice(choice) => {
                    games.entry(choice.key.clone()).or_insert_with(|| {
                        // A staged value is reported as staged; only an unstaged start is
                        // read as the nearest option.
                        self.game_staged
                            .get(&choice.key)
                            .copied()
                            .unwrap_or_else(|| self.choice_value(choice))
                    });
                }
                _ => {}
            }
        }
        for item in &mut self.screen.items {
            match item {
                MenuItem::GameSlider(slider) => slider.value = games[&slider.key],
                MenuItem::GameChoice(choice) => choice.value = games[&choice.key],
                _ => {}
            }
        }
        self.game_staged.clear();
        if !games.is_empty() {
            events.push(MenuEvent::GameSettingsApplied(games));
        }
        events
    }
}

impl<A> Open<A> {
    /// What `slider` shows and applies: the value staged under its key, else the start value of
    /// the first game row with that key.
    pub(super) fn game_value(&self, slider: &GameSlider) -> i32 {
        self.staged_or_start(&slider.key, slider.value)
    }

    /// The option `choice` shows and applies: the value staged under its key, else the start
    /// value of the first game row with that key, read as the nearest option.
    pub(super) fn choice_value(&self, choice: &GameChoice) -> i32 {
        choice.position(self.staged_or_start(&choice.key, choice.value))
    }

    /// The value staged under `key`, else the start value of the first game row with that key
    /// in item order (`own` when no row has it).
    fn staged_or_start(&self, key: &str, own: i32) -> i32 {
        self.game_staged
            .get(key)
            .copied()
            .unwrap_or_else(|| self.applied_value(key, own))
    }

    /// The value last applied under `key`: the start value of the first game row with that key
    /// in item order (`own` when no row has it).
    pub(super) fn applied_value(&self, key: &str, own: i32) -> i32 {
        self.screen
            .items
            .iter()
            .find_map(|item| match item {
                MenuItem::GameSlider(slider) if slider.key == key => Some(slider.value),
                MenuItem::GameChoice(choice) if choice.key == key => {
                    Some(choice.position(choice.value))
                }
                _ => None,
            })
            .unwrap_or(own)
    }

    /// Moves the staged value of the settings row `row` one step towards `direction`.
    pub(super) fn nudge(&mut self, row: usize, direction: i8) {
        if let Some(MenuItem::GameSlider(slider)) = self.screen.items.get(row) {
            let moved = slider.stepped(self.game_value(slider), direction);
            self.game_staged.insert(slider.key.clone(), moved);
        } else if let Some(MenuItem::GameChoice(choice)) = self.screen.items.get(row) {
            let moved = choice.stepped(self.choice_value(choice), direction);
            self.game_staged.insert(choice.key.clone(), moved);
        } else if let (Some(staged), Some(MenuItem::Setting(setting))) =
            (&mut self.staged, self.screen.items.get(row))
        {
            match setting.control() {
                Control::Slider { step, .. } => {
                    let value = staged.slider_value(*setting) + f32::from(direction) * step;
                    staged.set_slider(*setting, value);
                }
                Control::Toggle => staged.flip(*setting),
                Control::Choice => {
                    let last = staged.choice_count(*setting).saturating_sub(1);
                    let at = staged.choice_index(*setting);
                    let moved = if direction < 0 {
                        at.saturating_sub(1)
                    } else {
                        (at + 1).min(last)
                    };
                    staged.set_choice_index(*setting, moved);
                }
            }
        }
    }

    /// Sets the staged slider on `row` from where `x` lies along the row's band.
    pub(super) fn set_slider_from(&mut self, row: usize, x: f32, size: [f32; 2]) {
        let Some(rect) = self.rects(size).get(row).copied() else {
            return;
        };
        let fraction = ((x - rect.min[0]) / (rect.max[0] - rect.min[0])).clamp(0.0, 1.0);
        if let Some(MenuItem::GameSlider(slider)) = self.screen.items.get(row) {
            self.game_staged
                .insert(slider.key.clone(), slider.at_fraction(fraction));
        } else if let (Some(staged), Some(MenuItem::Setting(setting))) =
            (&mut self.staged, self.screen.items.get(row))
            && let Control::Slider { min, max, .. } = setting.control()
        {
            staged.set_slider(*setting, min + fraction * (max - min));
        }
    }
}

/// Flips a toggle and advances a choice, wrapping; a slider does nothing.
fn cycle(staged: &mut EngineSettings, setting: EngineSetting) {
    match setting.control() {
        Control::Slider { .. } => {}
        Control::Toggle => staged.flip(setting),
        Control::Choice => {
            let count = staged.choice_count(setting);
            staged.set_choice_index(setting, (staged.choice_index(setting) + 1) % count);
        }
    }
}

#[cfg(test)]
mod tests {
    use moho_input::key::Key;

    use super::*;
    use crate::menu::fixtures::{Act, SIZE, button, main_screen, press, scrolled_base, stack_of};
    use crate::menu::{MenuScreen, MenuStack, Rect, layout};
    use crate::text::{Anchor, ScreenText};

    #[test]
    fn a_twelve_row_settings_screen_scrolls_at_720_points() {
        let mut items: Vec<MenuItem<Act>> = EngineSetting::ALL
            .into_iter()
            .map(MenuItem::Setting)
            .collect();
        items.push(MenuItem::Apply);
        items.push(button("Back", Act::Back));
        let mut stack = stack_of(MenuScreen {
            title: None,
            items,
            back: Some(Act::Back),
            settings: None,
            bar: Vec::new(),
        });
        let drawn =
            |stack: &MenuStack<Act>, text: &str| stack.texts(SIZE).iter().any(|t| t.text == text);
        let first = EngineSetting::ALL[0].label();
        let second = EngineSetting::ALL[1].label();
        let third = EngineSetting::ALL[2].label();

        let top = (
            drawn(&stack, first),
            drawn(&stack, "Apply"),
            drawn(&stack, "Back"),
        );
        press(&mut stack, Key::ArrowUp);
        let end = (
            drawn(&stack, first),
            drawn(&stack, second),
            drawn(&stack, third),
            drawn(&stack, "Back"),
        );

        assert_eq!(top, (true, false, false), "ten of the fourteen rows fit");
        assert_eq!(
            end,
            (false, false, false, true),
            "the end of the list is reachable"
        );
    }

    /// The y of the centre of the first text reading `text` on `SIZE`.
    fn text_y<A: Clone>(stack: &MenuStack<A>, text: &str) -> f32 {
        let found = stack.texts(SIZE).into_iter().find(|t| t.text == text);
        let found = found.unwrap_or_else(|| panic!("{text:?} is not drawn"));
        SIZE[1] / 2.0 + found.offset[1]
    }

    /// Fourteen settings-screen rows at 720 points, scrolled to the end: rows 4 to 13 are in view.
    fn scrolled_settings_stack() -> MenuStack<Act> {
        let mut items: Vec<MenuItem<Act>> = EngineSetting::ALL
            .into_iter()
            .map(MenuItem::Setting)
            .collect();
        items.push(MenuItem::Apply);
        items.push(button("Back", Act::Back));
        let mut stack = stack_of(MenuScreen {
            title: None,
            items,
            back: Some(Act::Back),
            settings: Some(scrolled_base()),
            bar: Vec::new(),
        });
        press(&mut stack, Key::ArrowUp);
        assert!(
            !stack
                .texts(SIZE)
                .iter()
                .any(|t| t.text == EngineSetting::ALL[0].label()),
            "the first row must be scrolled out of view"
        );
        stack
    }

    #[test]
    fn a_slider_press_and_drag_on_a_scrolled_settings_screen_hit_the_scrolled_row() {
        let volume = EngineSetting::MusicVolume;
        let mut pressed = scrolled_settings_stack();
        let mut dragged = scrolled_settings_stack();
        let slider_y = text_y(&pressed, volume.label());
        let apply_at = [640.0, text_y(&pressed, "Apply")];

        pressed.click([592.0, slider_y], SIZE, false);
        pressed.click(apply_at, SIZE, false);
        dragged.click([592.0, slider_y], SIZE, false);
        let dragging = dragged.is_dragging();
        dragged.drag([712.0, slider_y], SIZE);
        dragged.left_release([712.0, slider_y], SIZE);
        dragged.click(apply_at, SIZE, false);

        let applied = |music_volume| {
            vec![MenuEvent::SettingsApplied(EngineSettings {
                music_volume,
                ..scrolled_base()
            })]
        };
        assert!(dragging, "the press started a drag");
        assert_eq!(pressed.take_events(), applied(3.0));
        assert_eq!(dragged.take_events(), applied(8.0));
    }

    #[test]
    fn a_left_release_still_ends_a_slider_drag() {
        let volume = EngineSetting::MusicVolume;
        let mut stack = scrolled_settings_stack();
        let slider_y = text_y(&stack, volume.label());
        let apply_at = [640.0, text_y(&stack, "Apply")];

        stack.click([592.0, slider_y], SIZE, false);
        let dragging = stack.is_dragging();
        stack.left_release([592.0, slider_y], SIZE);
        let after_release = stack.is_dragging();
        stack.drag([712.0, slider_y], SIZE);
        stack.click(apply_at, SIZE, false);

        assert!(dragging, "the press started a drag");
        assert!(!after_release, "letting go of the left button ended it");
        assert_eq!(
            stack.take_events(),
            [MenuEvent::SettingsApplied(EngineSettings {
                music_volume: 3.0,
                ..scrolled_base()
            })],
            "a move after the release leaves the slider where the press put it"
        );
    }

    mod settings_rows {
        use moho_core::prefs::WindowMode;

        use super::*;

        /// Tall enough that the fourteen 56-point rows of `screen_of` need no scrolling.
        const SIZE: [f32; 2] = [1280.0, 1000.0];

        fn base() -> EngineSettings {
            EngineSettings {
                mouse_sensitivity: 2.5,
                mouse_smoothing: false,
                invert_mouse_y: false,
                master_volume: 10.0,
                sound_effect_volume: 8.0,
                music_volume: 6.0,
                ui_volume: 7.0,
                shadow_quality: 3,
                ssao_quality: 3,
                effects_quality: 3,
                scatter_quality: 3,
                window_mode: WindowMode::Windowed,
                resolution: (1920, 1080),
            }
        }

        /// The twelve rows, Apply, then Back: fourteen rows, so the whole column fits on this
        /// module's `SIZE`.
        fn screen_of(settings: EngineSettings) -> MenuScreen<Act> {
            let mut items: Vec<MenuItem<Act>> = EngineSetting::ALL
                .into_iter()
                .map(MenuItem::Setting)
                .collect();
            items.push(MenuItem::Apply);
            items.push(button("Back", Act::Back));
            MenuScreen {
                title: Some("Settings".to_owned()),
                items,
                back: Some(Act::Back),
                settings: Some(settings),
                bar: Vec::new(),
            }
        }

        fn row_of(stack: &MenuStack<Act>, item: MenuItem<Act>) -> usize {
            let screen = stack.top().expect("a screen is open");
            screen
                .items
                .iter()
                .position(|candidate| *candidate == item)
                .expect("the screen lists the item")
        }

        fn row_centre(stack: &MenuStack<Act>, row: usize) -> [f32; 2] {
            let rect = layout(stack.top().expect("a screen is open"), SIZE)[row];
            [
                (rect.min[0] + rect.max[0]) / 2.0,
                (rect.min[1] + rect.max[1]) / 2.0,
            ]
        }

        /// Moves the focus to `setting`'s row the way a mouse would.
        fn focus(stack: &mut MenuStack<Act>, setting: EngineSetting) -> usize {
            let row = row_of(stack, MenuItem::Setting(setting));
            let centre = row_centre(stack, row);
            stack.hover(centre, SIZE);
            row
        }

        fn step(stack: &mut MenuStack<Act>, setting: EngineSetting, keys: &[Key]) {
            focus(stack, setting);
            for &key in keys {
                press(stack, key);
            }
        }

        fn click_row(stack: &mut MenuStack<Act>, setting: EngineSetting) {
            let row = row_of(stack, MenuItem::Setting(setting));
            let centre = row_centre(stack, row);
            stack.click(centre, SIZE, false);
        }

        /// Presses Apply and returns the one event it emits.
        fn apply(stack: &mut MenuStack<Act>) -> EngineSettings {
            let row = row_of(stack, MenuItem::Apply);
            let centre = row_centre(stack, row);
            stack.hover(centre, SIZE);
            press(stack, Key::Enter);
            let mut events = stack.take_events();
            assert_eq!(events.len(), 1, "Apply emits exactly one event: {events:?}");
            match events.remove(0) {
                MenuEvent::SettingsApplied(applied) => applied,
                other => panic!("Apply emitted {other:?}"),
            }
        }

        fn close(a: f32, b: f32) -> bool {
            (a - b).abs() < 1e-4
        }

        #[test]
        fn a_staged_change_emits_nothing_until_apply() {
            let mut stack = stack_of(screen_of(base()));

            step(
                &mut stack,
                EngineSetting::MusicVolume,
                &[Key::ArrowRight, Key::ArrowRight],
            );
            let before_apply = stack.take_events();
            let baseline = stack.top().and_then(|screen| screen.settings);
            let applied = apply(&mut stack);

            assert_eq!(before_apply, []);
            assert_eq!(baseline, Some(base()), "staging edits a copy");
            assert_eq!(
                applied,
                EngineSettings {
                    music_volume: 7.0,
                    ..base()
                }
            );
            assert_eq!(
                stack.top().and_then(|screen| screen.settings),
                Some(applied),
                "Apply makes the staged values the screen's baseline"
            );
        }

        #[test]
        fn popping_a_settings_screen_discards_its_staged_values() {
            let mut stack = stack_of(main_screen());
            stack.push(screen_of(base()));
            step(&mut stack, EngineSetting::WindowMode, &[Key::ArrowRight]);
            step(&mut stack, EngineSetting::InvertMouseY, &[Key::Enter]);
            step(&mut stack, EngineSetting::ShadowQuality, &[Key::ArrowLeft]);
            step(&mut stack, EngineSetting::EffectsQuality, &[Key::ArrowLeft]);
            step(
                &mut stack,
                EngineSetting::MasterVolume,
                &[Key::ArrowLeft, Key::ArrowLeft],
            );
            let drawn: Vec<String> = stack.texts(SIZE).into_iter().map(|t| t.text).collect();

            stack.pop();
            stack.push(screen_of(base()));
            step(&mut stack, EngineSetting::UiVolume, &[Key::ArrowRight]);
            let applied = apply(&mut stack);

            assert!(drawn.contains(&"9.0".to_owned()), "{drawn:?}");
            assert_eq!(
                applied,
                EngineSettings {
                    ui_volume: 7.5,
                    ..base()
                }
            );
            assert_eq!(stack.take_events(), []);
        }

        #[test]
        fn left_and_right_step_a_slider_and_clamp_at_its_ends() {
            let ends = EngineSettings {
                sound_effect_volume: 9.5,
                ui_volume: 0.5,
                ..base()
            };
            let mut stack = stack_of(screen_of(ends));
            step(
                &mut stack,
                EngineSetting::SoundEffectVolume,
                &[Key::ArrowRight, Key::ArrowRight],
            );
            step(
                &mut stack,
                EngineSetting::UiVolume,
                &[Key::ArrowLeft, Key::ArrowLeft],
            );
            step(
                &mut stack,
                EngineSetting::MusicVolume,
                &[Key::ArrowRight, Key::ArrowRight, Key::ArrowLeft],
            );
            step(
                &mut stack,
                EngineSetting::MouseSensitivity,
                &[Key::ArrowRight],
            );

            let applied = apply(&mut stack);

            assert_eq!(applied.sound_effect_volume, 10.0);
            assert_eq!(applied.ui_volume, 0.0);
            assert_eq!(applied.music_volume, 6.5);
            assert!(close(applied.mouse_sensitivity, 2.6), "{applied:?}");
        }

        #[test]
        fn a_slider_at_its_range_ends_stays_there() {
            let low = EngineSettings {
                mouse_sensitivity: 0.1,
                ..base()
            };
            let high = EngineSettings {
                mouse_sensitivity: 10.0,
                ..base()
            };
            let mut at_low = stack_of(screen_of(low));
            let mut at_high = stack_of(screen_of(high));

            step(
                &mut at_low,
                EngineSetting::MouseSensitivity,
                &[Key::ArrowLeft],
            );
            step(
                &mut at_high,
                EngineSetting::MouseSensitivity,
                &[Key::ArrowRight],
            );
            step(&mut at_low, EngineSetting::UiVolume, &[Key::ArrowRight]);
            step(&mut at_high, EngineSetting::UiVolume, &[Key::ArrowRight]);

            assert!(close(apply(&mut at_low).mouse_sensitivity, 0.1));
            assert!(close(apply(&mut at_high).mouse_sensitivity, 10.0));
        }

        #[test]
        fn left_and_right_step_a_choice_and_clamp_at_its_ends() {
            let ends = EngineSettings {
                shadow_quality: 3,
                ssao_quality: 0,
                ..base()
            };
            let mut stack = stack_of(screen_of(ends));
            step(
                &mut stack,
                EngineSetting::ShadowQuality,
                &[Key::ArrowRight, Key::ArrowRight],
            );
            step(
                &mut stack,
                EngineSetting::SsaoQuality,
                &[Key::ArrowLeft, Key::ArrowRight, Key::ArrowRight],
            );
            step(&mut stack, EngineSetting::Resolution, &[Key::ArrowRight]);

            let applied = apply(&mut stack);

            assert_eq!(applied.shadow_quality, 4);
            assert_eq!(applied.ssao_quality, 2);
            assert_eq!(applied.resolution, (2560, 1440));
        }

        #[test]
        fn the_effects_quality_row_steps_and_clamps_like_a_quality_choice() {
            let low = EngineSettings {
                effects_quality: 0,
                ..base()
            };
            let mut stack = stack_of(screen_of(low));

            step(
                &mut stack,
                EngineSetting::EffectsQuality,
                &[Key::ArrowLeft, Key::ArrowRight],
            );
            let applied = apply(&mut stack);

            assert_eq!(applied.effects_quality, 1);
            assert_eq!(applied.ssao_quality, base().ssao_quality);
        }

        #[test]
        fn left_and_right_flip_a_toggle() {
            let mut stack = stack_of(screen_of(base()));
            step(
                &mut stack,
                EngineSetting::MouseSmoothing,
                &[Key::ArrowRight],
            );
            step(
                &mut stack,
                EngineSetting::InvertMouseY,
                &[Key::ArrowLeft, Key::ArrowLeft, Key::ArrowLeft],
            );

            let applied = apply(&mut stack);

            assert!(applied.mouse_smoothing);
            assert!(applied.invert_mouse_y);
        }

        #[test]
        fn enter_flips_a_toggle_and_cycles_a_choice() {
            let ends = EngineSettings {
                shadow_quality: 4,
                ssao_quality: 1,
                resolution: (3840, 2160),
                ..base()
            };
            let mut stack = stack_of(screen_of(ends));
            step(&mut stack, EngineSetting::MouseSmoothing, &[Key::Enter]);
            step(
                &mut stack,
                EngineSetting::InvertMouseY,
                &[Key::Enter, Key::Enter],
            );
            step(&mut stack, EngineSetting::ShadowQuality, &[Key::Enter]);
            step(&mut stack, EngineSetting::SsaoQuality, &[Key::Enter]);
            step(&mut stack, EngineSetting::WindowMode, &[Key::Enter]);
            step(&mut stack, EngineSetting::Resolution, &[Key::Enter]);
            let after_one_press = stack.take_events();

            let first = apply(&mut stack);
            step(&mut stack, EngineSetting::WindowMode, &[Key::Enter]);
            step(&mut stack, EngineSetting::Resolution, &[Key::Enter]);
            let second = apply(&mut stack);

            assert_eq!(after_one_press, [], "Enter on a row chooses nothing");
            assert!(first.mouse_smoothing);
            assert!(!first.invert_mouse_y);
            assert_eq!(first.shadow_quality, 0, "Ultra wraps to Off");
            assert_eq!(first.ssao_quality, 2);
            assert_eq!(first.window_mode, WindowMode::Borderless);
            assert_eq!(first.resolution, (1280, 720), "the last preset wraps");
            assert_eq!(second.window_mode, WindowMode::Windowed);
            assert_eq!(second.resolution, (1920, 1080));
        }

        #[test]
        fn a_saved_fullscreen_cycles_back_to_windowed() {
            let saved = EngineSettings {
                window_mode: WindowMode::Fullscreen,
                ..base()
            };
            let mut stack = stack_of(screen_of(saved));

            step(&mut stack, EngineSetting::WindowMode, &[Key::Enter]);

            assert_eq!(apply(&mut stack).window_mode, WindowMode::Windowed);
        }

        #[test]
        fn moving_the_focus_off_a_row_does_not_change_its_value() {
            let mut stack = stack_of(screen_of(base()));

            press(&mut stack, Key::ArrowDown);
            press(&mut stack, Key::ArrowUp);
            press(&mut stack, Key::ArrowDown);
            press(&mut stack, Key::ArrowDown);
            step(&mut stack, EngineSetting::UiVolume, &[Key::ArrowRight]);

            assert_eq!(
                apply(&mut stack),
                EngineSettings {
                    ui_volume: 7.5,
                    ..base()
                }
            );
        }

        #[test]
        fn a_click_flips_a_toggle_and_advances_a_choice() {
            let mut stack = stack_of(screen_of(base()));

            click_row(&mut stack, EngineSetting::MouseSmoothing);
            click_row(&mut stack, EngineSetting::ShadowQuality);
            click_row(&mut stack, EngineSetting::WindowMode);
            let clicked = stack.take_events();
            let applied = apply(&mut stack);

            assert_eq!(clicked, []);
            assert!(applied.mouse_smoothing);
            assert_eq!(applied.shadow_quality, 4);
            assert_eq!(applied.window_mode, WindowMode::Borderless);
        }

        /// The x a press must land on to sit `fraction` of the way along a row's track, taking
        /// the track as the row's whole 240-point band.
        fn track_x(stack: &MenuStack<Act>, setting: EngineSetting, fraction: f32) -> f32 {
            let row = row_of(stack, MenuItem::Setting(setting));
            let rect = layout(stack.top().expect("a screen is open"), SIZE)[row];
            rect.min[0] + fraction * (rect.max[0] - rect.min[0])
        }

        fn press_track(stack: &mut MenuStack<Act>, setting: EngineSetting, fraction: f32) {
            let row = row_of(stack, MenuItem::Setting(setting));
            let y = row_centre(stack, row)[1];
            let x = track_x(stack, setting, fraction);
            stack.click([x, y], SIZE, false);
        }

        #[test]
        fn a_press_on_a_slider_track_sets_the_value_from_x_snapped_to_the_step() {
            let mut stack = stack_of(screen_of(base()));

            press_track(&mut stack, EngineSetting::SoundEffectVolume, 0.3);
            press_track(&mut stack, EngineSetting::MusicVolume, 0.33);
            press_track(&mut stack, EngineSetting::UiVolume, 0.99);
            let events = stack.take_events();
            let applied = apply(&mut stack);

            assert_eq!(events, [], "a press on a slider chooses nothing");
            assert_eq!(applied.sound_effect_volume, 3.0);
            assert_eq!(applied.music_volume, 3.5, "3.3 snaps to the nearest 0.5");
            assert_eq!(applied.ui_volume, 10.0);
        }

        #[test]
        fn a_settings_screen_draws_each_rows_label_and_value_and_the_apply_row() {
            let stack = stack_of(screen_of(base()));

            let texts: Vec<String> = stack.texts(SIZE).into_iter().map(|t| t.text).collect();

            for setting in EngineSetting::ALL {
                assert!(
                    texts.iter().any(|text| text == setting.label()),
                    "no label for {setting:?} in {texts:?}"
                );
                let value = base().value_text(setting);
                assert!(
                    texts.contains(&value),
                    "no value {value:?} for {setting:?} in {texts:?}"
                );
            }
            assert!(texts.iter().any(|text| text == "Apply"), "{texts:?}");
            assert!(texts.iter().any(|text| text == "Back"), "{texts:?}");
        }
    }

    mod game_rows {
        use std::collections::BTreeMap;

        use moho_core::prefs::WindowMode;

        use super::*;

        fn engine_base() -> EngineSettings {
            EngineSettings {
                mouse_sensitivity: 2.5,
                mouse_smoothing: false,
                invert_mouse_y: false,
                master_volume: 10.0,
                sound_effect_volume: 8.0,
                music_volume: 6.0,
                ui_volume: 7.0,
                shadow_quality: 3,
                ssao_quality: 3,
                effects_quality: 3,
                scatter_quality: 3,
                window_mode: WindowMode::Windowed,
                resolution: (1920, 1080),
            }
        }

        fn slider(key: &str, label: &str, value: i32) -> GameSlider {
            GameSlider {
                key: key.to_owned(),
                label: label.to_owned(),
                min: 0,
                max: 100,
                step: 5,
                unit: "%".to_owned(),
                value,
            }
        }

        fn head_bob(value: i32) -> GameSlider {
            slider("head_bob", "Head bob", value)
        }

        /// The sliders, then Apply and Back; an engine volume row leads when `engine` is given.
        fn screen_of(sliders: Vec<GameSlider>, engine: Option<EngineSettings>) -> MenuScreen<Act> {
            let mut items: Vec<MenuItem<Act>> = Vec::new();
            if engine.is_some() {
                items.push(MenuItem::Setting(EngineSetting::MusicVolume));
            }
            items.extend(sliders.into_iter().map(MenuItem::GameSlider));
            items.push(MenuItem::Apply);
            items.push(button("Back", Act::Back));
            MenuScreen {
                title: Some("Settings".to_owned()),
                items,
                back: Some(Act::Back),
                settings: engine,
                bar: Vec::new(),
            }
        }

        fn game_values(pairs: &[(&str, i32)]) -> BTreeMap<String, i32> {
            pairs
                .iter()
                .map(|(key, value)| ((*key).to_owned(), *value))
                .collect()
        }

        fn row_of(stack: &MenuStack<Act>, item: MenuItem<Act>) -> usize {
            let screen = stack.top().expect("a screen is open");
            screen
                .items
                .iter()
                .position(|candidate| *candidate == item)
                .expect("the screen lists the item")
        }

        fn game_row(stack: &MenuStack<Act>, key: &str) -> usize {
            let screen = stack.top().expect("a screen is open");
            screen
                .items
                .iter()
                .position(|item| matches!(item, MenuItem::GameSlider(s) if s.key == key))
                .expect("the screen lists the game slider")
        }

        fn rect_of(stack: &MenuStack<Act>, row: usize) -> Rect {
            layout(stack.top().expect("a screen is open"), SIZE)[row]
        }

        fn focus(stack: &mut MenuStack<Act>, row: usize) {
            let rect = rect_of(stack, row);
            stack.hover(
                [
                    (rect.min[0] + rect.max[0]) / 2.0,
                    (rect.min[1] + rect.max[1]) / 2.0,
                ],
                SIZE,
            );
        }

        fn step_game(stack: &mut MenuStack<Act>, key: &str, keys: &[Key]) {
            let row = game_row(stack, key);
            focus(stack, row);
            for &pressed in keys {
                press(stack, pressed);
            }
        }

        /// Presses the mouse `fraction` of the way along the band of the `key` slider.
        fn press_band(stack: &mut MenuStack<Act>, key: &str, fraction: f32) {
            let rect = rect_of(stack, game_row(stack, key));
            let x = rect.min[0] + fraction * (rect.max[0] - rect.min[0]);
            stack.click([x, (rect.min[1] + rect.max[1]) / 2.0], SIZE, false);
        }

        fn drag_band(stack: &mut MenuStack<Act>, key: &str, fraction: f32) {
            let rect = rect_of(stack, game_row(stack, key));
            let x = rect.min[0] + fraction * (rect.max[0] - rect.min[0]);
            stack.drag([x, (rect.min[1] + rect.max[1]) / 2.0], SIZE);
        }

        fn release(stack: &mut MenuStack<Act>) {
            stack.left_release([0.0, 0.0], SIZE);
        }

        fn apply_events(stack: &mut MenuStack<Act>) -> Vec<MenuEvent<Act>> {
            let row = row_of(stack, MenuItem::Apply);
            focus(stack, row);
            press(stack, Key::Enter);
            stack.take_events()
        }

        fn applied_game(stack: &mut MenuStack<Act>) -> BTreeMap<String, i32> {
            let mut games: Vec<_> = apply_events(stack)
                .into_iter()
                .filter_map(|event| match event {
                    MenuEvent::GameSettingsApplied(values) => Some(values),
                    _ => None,
                })
                .collect();
            assert_eq!(
                games.len(),
                1,
                "Apply sends the game values once: {games:?}"
            );
            games.remove(0)
        }

        /// The texts on the `label` row: the label itself, then the value shown beside it.
        fn row_texts_of(stack: &MenuStack<Act>, label: &str) -> (ScreenText, Option<ScreenText>) {
            let texts = stack.texts(SIZE);
            let name = texts
                .iter()
                .find(|t| t.text == label)
                .unwrap_or_else(|| panic!("{label:?} is not drawn in {texts:?}"))
                .clone();
            let value = texts
                .iter()
                .find(|t| t.offset[1] == name.offset[1] && t.anchor == Anchor::Right)
                .cloned();
            (name, value)
        }

        fn shown_value(stack: &MenuStack<Act>, label: &str) -> Option<String> {
            row_texts_of(stack, label).1.map(|value| value.text)
        }

        #[test]
        fn apply_sends_game_values_beside_engine_values() {
            let mut stack = stack_of(screen_of(
                vec![head_bob(50), slider("sway", "Sway", 20)],
                Some(engine_base()),
            ));
            step_game(&mut stack, "head_bob", &[Key::ArrowLeft; 10]);
            let music = row_of(&stack, MenuItem::Setting(EngineSetting::MusicVolume));
            focus(&mut stack, music);
            press(&mut stack, Key::ArrowLeft);

            let events = apply_events(&mut stack);

            assert_eq!(
                events,
                [
                    MenuEvent::SettingsApplied(EngineSettings {
                        music_volume: 5.5,
                        ..engine_base()
                    }),
                    MenuEvent::GameSettingsApplied(game_values(&[("head_bob", 0), ("sway", 20)])),
                ]
            );
        }

        #[test]
        fn apply_on_a_screen_without_engine_rows_sends_only_game_values() {
            let mut stack = stack_of(screen_of(vec![head_bob(50)], None));
            step_game(&mut stack, "head_bob", &[Key::ArrowLeft; 10]);

            let events = apply_events(&mut stack);

            assert_eq!(
                events,
                [MenuEvent::GameSettingsApplied(game_values(&[(
                    "head_bob", 0
                )]))]
            );
        }

        #[test]
        fn pop_discards_staged_game_values() {
            let mut stack = stack_of(main_screen());
            stack.push(screen_of(vec![head_bob(50)], Some(engine_base())));
            step_game(&mut stack, "head_bob", &[Key::ArrowLeft; 10]);
            let staged = shown_value(&stack, "Head bob");

            stack.pop();
            let after_pop = stack.take_events();
            stack.push(screen_of(vec![head_bob(50)], Some(engine_base())));
            let reshown = shown_value(&stack, "Head bob");
            let music = row_of(&stack, MenuItem::Setting(EngineSetting::MusicVolume));
            focus(&mut stack, music);
            press(&mut stack, Key::ArrowLeft);
            let events = apply_events(&mut stack);

            assert_eq!(staged.as_deref(), Some("0 %"));
            assert_eq!(after_pop, []);
            assert_eq!(reshown.as_deref(), Some("50 %"));
            assert_eq!(
                events,
                [
                    MenuEvent::SettingsApplied(EngineSettings {
                        music_volume: 5.5,
                        ..engine_base()
                    }),
                    MenuEvent::GameSettingsApplied(game_values(&[("head_bob", 50)])),
                ]
            );
        }

        #[test]
        fn arrows_step_and_clamp_a_game_slider() {
            let mut stack = stack_of(screen_of(vec![head_bob(95)], None));

            step_game(&mut stack, "head_bob", &[Key::ArrowRight, Key::ArrowRight]);
            let at_top = shown_value(&stack, "Head bob");
            press(&mut stack, Key::Enter);
            let after_enter = shown_value(&stack, "Head bob");
            press_band(&mut stack, "head_bob", 0.25);
            let clicked = shown_value(&stack, "Head bob");
            release(&mut stack);
            step_game(&mut stack, "head_bob", &[Key::ArrowLeft]);
            let stepped_down = shown_value(&stack, "Head bob");
            let mut low = stack_of(screen_of(vec![head_bob(5)], None));
            step_game(&mut low, "head_bob", &[Key::ArrowLeft, Key::ArrowLeft]);
            let at_bottom = shown_value(&low, "Head bob");

            assert_eq!(at_bottom.as_deref(), Some("0 %"));
            assert_eq!(at_top.as_deref(), Some("100 %"));
            assert_eq!(after_enter.as_deref(), Some("100 %"));
            assert_eq!(clicked.as_deref(), Some("25 %"));
            assert_eq!(stepped_down.as_deref(), Some("20 %"));
            assert_eq!(stack.take_events(), [], "a slider chooses nothing");
        }

        #[test]
        fn click_and_drag_set_a_game_slider() {
            let mut stack = stack_of(screen_of(vec![head_bob(10)], None));
            let band = rect_of(&stack, game_row(&stack, "head_bob"));

            press_band(&mut stack, "head_bob", 0.3);
            let pressed = shown_value(&stack, "Head bob");
            let dragging = stack.is_dragging();
            drag_band(&mut stack, "head_bob", 0.7);
            let dragged = shown_value(&stack, "Head bob");
            let beyond = band.max[0] + 500.0;
            stack.drag([beyond, (band.min[1] + band.max[1]) / 2.0], SIZE);
            let past_the_end = shown_value(&stack, "Head bob");
            stack.drag(
                [band.min[0] - 500.0, (band.min[1] + band.max[1]) / 2.0],
                SIZE,
            );
            let before_the_start = shown_value(&stack, "Head bob");
            drag_band(&mut stack, "head_bob", 1.0);
            release(&mut stack);
            let still_dragging = stack.is_dragging();
            drag_band(&mut stack, "head_bob", 0.1);
            let after_release = shown_value(&stack, "Head bob");

            assert_eq!(pressed.as_deref(), Some("30 %"));
            assert!(dragging, "the press started a drag");
            assert_eq!(dragged.as_deref(), Some("70 %"));
            assert_eq!(past_the_end.as_deref(), Some("100 %"));
            assert_eq!(before_the_start.as_deref(), Some("0 %"));
            assert!(!still_dragging, "releasing the button ended the drag");
            assert_eq!(after_release.as_deref(), Some("100 %"));
            assert_eq!(applied_game(&mut stack), game_values(&[("head_bob", 100)]));
        }

        #[test]
        fn an_off_step_value_snaps_on_the_next_step() {
            let stepped = |value, min, key| {
                let row = GameSlider {
                    min,
                    max: 100,
                    ..head_bob(value)
                };
                let mut stack = stack_of(screen_of(vec![row], None));
                step_game(&mut stack, "head_bob", &[key]);
                applied_game(&mut stack)["head_bob"]
            };

            assert_eq!(stepped(52, 0, Key::ArrowRight), 55);
            assert_eq!(stepped(52, 0, Key::ArrowLeft), 45);
            assert_eq!(stepped(53, 0, Key::ArrowRight), 60);
            assert_eq!(stepped(4, 3, Key::ArrowRight), 8, "steps count from min");
        }

        #[test]
        fn extreme_ranges_stay_in_bounds() {
            let widest = GameSlider {
                min: i32::MIN,
                max: i32::MAX,
                step: 1,
                ..head_bob(i32::MAX)
            };
            let mut stack = stack_of(screen_of(vec![widest], None));

            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let right_at_max = shown_value(&stack, "Head bob");
            step_game(&mut stack, "head_bob", &[Key::ArrowLeft]);
            let left_once = shown_value(&stack, "Head bob");
            press_band(&mut stack, "head_bob", 0.5);
            drag_band(&mut stack, "head_bob", 1.0);
            let right_end = shown_value(&stack, "Head bob");
            drag_band(&mut stack, "head_bob", 0.0);
            let left_end = shown_value(&stack, "Head bob");
            release(&mut stack);
            let applied = applied_game(&mut stack);

            assert_eq!(right_at_max.as_deref(), Some("2147483647 %"));
            assert_eq!(left_once.as_deref(), Some("2147483646 %"));
            assert_eq!(right_end.as_deref(), Some("2147483647 %"));
            assert_eq!(left_end.as_deref(), Some("-2147483648 %"));
            assert_eq!(applied, game_values(&[("head_bob", i32::MIN)]));
        }

        #[test]
        fn a_negative_range_snaps_from_its_min() {
            let negative = |value| GameSlider {
                min: -10,
                max: 10,
                ..head_bob(value)
            };
            let mut stack = stack_of(screen_of(vec![negative(-3)], None));
            let mut fresh = stack_of(screen_of(vec![negative(-3)], None));

            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let first_right = shown_value(&stack, "Head bob");
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let second_right = shown_value(&stack, "Head bob");
            step_game(&mut fresh, "head_bob", &[Key::ArrowLeft]);
            let left = shown_value(&fresh, "Head bob");

            assert_eq!(first_right.as_deref(), Some("0 %"));
            assert_eq!(second_right.as_deref(), Some("5 %"));
            assert_eq!(left.as_deref(), Some("-10 %"));
        }

        #[test]
        fn inverted_range_and_zero_step_do_not_panic() {
            let inverted = GameSlider {
                min: 10,
                max: 0,
                ..slider("inverted", "Inverted", 5)
            };
            let no_step = GameSlider {
                step: 0,
                ..slider("no_step", "No step", 40)
            };
            let mut stack = stack_of(screen_of(vec![inverted, no_step], None));

            step_game(&mut stack, "inverted", &[Key::ArrowLeft, Key::ArrowRight]);
            let after_arrows = shown_value(&stack, "Inverted");
            press_band(&mut stack, "inverted", 0.5);
            drag_band(&mut stack, "inverted", 0.2);
            release(&mut stack);
            step_game(&mut stack, "no_step", &[Key::ArrowRight]);
            let stepped = applied_game(&mut stack);
            press_band(&mut stack, "no_step", 0.5);
            release(&mut stack);
            let clicked = applied_game(&mut stack);

            assert_eq!(after_arrows.as_deref(), Some("10 %"));
            assert_eq!(stepped, game_values(&[("inverted", 10), ("no_step", 41)]));
            assert_eq!(clicked, game_values(&[("inverted", 10), ("no_step", 50)]));
        }

        #[test]
        fn rows_sharing_a_key_show_and_edit_one_value() {
            let first = head_bob(50);
            let second = slider("head_bob", "Head bob again", 50);
            let mut stack = stack_of(screen_of(vec![first, second], None));

            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let first_shown = shown_value(&stack, "Head bob");
            let second_shown = shown_value(&stack, "Head bob again");
            let applied = applied_game(&mut stack);

            assert_eq!(first_shown.as_deref(), Some("55 %"));
            assert_eq!(second_shown.as_deref(), Some("55 %"));
            assert_eq!(applied, game_values(&[("head_bob", 55)]));
        }

        #[test]
        fn a_game_slider_shows_label_and_value_with_unit() {
            let bare = GameSlider {
                unit: String::new(),
                ..slider("sway", "Sway", 7)
            };
            let stack = stack_of(screen_of(vec![head_bob(50), bare], None));

            let (label, value) = row_texts_of(&stack, "Head bob");
            let (bare_label, bare_value) = row_texts_of(&stack, "Sway");

            let rect = rect_of(&stack, game_row(&stack, "head_bob"));
            let value = value.expect("the row shows a value");
            assert_eq!(value.text, "50 %");
            assert_eq!(label.anchor, Anchor::Left);
            assert_eq!(label.offset[0], rect.min[0]);
            assert_eq!(value.anchor, Anchor::Right);
            assert_eq!(value.offset[0], rect.max[0] - SIZE[0]);
            assert_eq!(value.offset[1], label.offset[1]);
            assert_eq!(
                bare_value.map(|value| value.text).as_deref(),
                Some("7"),
                "no unit, no trailing space"
            );
            assert_eq!(bare_label.anchor, Anchor::Left);
        }

        #[test]
        fn a_second_apply_sends_the_applied_values() {
            let mut stack = stack_of(screen_of(
                vec![head_bob(50), slider("sway", "Sway", 20)],
                None,
            ));
            step_game(&mut stack, "head_bob", &[Key::ArrowLeft; 10]);

            let first = applied_game(&mut stack);
            let baseline = stack.top().map(|screen| screen.items.clone());
            step_game(&mut stack, "sway", &[Key::ArrowRight]);
            let second = applied_game(&mut stack);
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let third = applied_game(&mut stack);

            assert_eq!(first, game_values(&[("head_bob", 0), ("sway", 20)]));
            assert_eq!(
                baseline.and_then(|items| items.into_iter().find_map(|item| match item {
                    MenuItem::GameSlider(slider) => Some(slider.value),
                    _ => None,
                })),
                Some(0),
                "Apply makes the staged value the row's baseline"
            );
            assert_eq!(second, game_values(&[("head_bob", 0), ("sway", 25)]));
            assert_eq!(third, game_values(&[("head_bob", 5), ("sway", 25)]));
        }

        fn choice(key: &str, label: &str, names: &[&str], value: i32) -> GameChoice {
            GameChoice {
                key: key.to_owned(),
                label: label.to_owned(),
                options: names.iter().map(|name| (*name).to_owned()).collect(),
                value,
            }
        }

        fn default_reload(value: i32) -> GameChoice {
            choice(
                "default_reload",
                "Default reload",
                &["Normal", "Quick"],
                value,
            )
        }

        fn ammo_readout(value: i32) -> GameChoice {
            choice(
                "ammo_readout",
                "Ammo readout",
                &["Pips", "Words", "Counter", "None"],
                value,
            )
        }

        /// `rows`, then Apply and Back; an engine volume row leads when `engine` is given.
        fn screen_with(
            rows: Vec<MenuItem<Act>>,
            engine: Option<EngineSettings>,
        ) -> MenuScreen<Act> {
            let mut items: Vec<MenuItem<Act>> = Vec::new();
            if engine.is_some() {
                items.push(MenuItem::Setting(EngineSetting::MusicVolume));
            }
            items.extend(rows);
            items.push(MenuItem::Apply);
            items.push(button("Back", Act::Back));
            MenuScreen {
                title: Some("Settings".to_owned()),
                items,
                back: Some(Act::Back),
                settings: engine,
                bar: Vec::new(),
            }
        }

        fn choice_screen(
            choices: Vec<GameChoice>,
            engine: Option<EngineSettings>,
        ) -> MenuScreen<Act> {
            screen_with(
                choices.into_iter().map(MenuItem::GameChoice).collect(),
                engine,
            )
        }

        fn choice_row(stack: &MenuStack<Act>, key: &str) -> usize {
            let screen = stack.top().expect("a screen is open");
            screen
                .items
                .iter()
                .position(|item| matches!(item, MenuItem::GameChoice(c) if c.key == key))
                .expect("the screen lists the game choice")
        }

        fn step_choice(stack: &mut MenuStack<Act>, key: &str, keys: &[Key]) {
            let row = choice_row(stack, key);
            focus(stack, row);
            for &pressed in keys {
                press(stack, pressed);
            }
        }

        fn click_choice(stack: &mut MenuStack<Act>, key: &str) {
            let rect = rect_of(stack, choice_row(stack, key));
            stack.click(
                [
                    (rect.min[0] + rect.max[0]) / 2.0,
                    (rect.min[1] + rect.max[1]) / 2.0,
                ],
                SIZE,
                false,
            );
        }

        #[test]
        fn a_game_choice_shows_label_and_option_name() {
            let stack = stack_of(choice_screen(
                vec![default_reload(0), ammo_readout(3)],
                None,
            ));

            let (label, value) = row_texts_of(&stack, "Default reload");
            let (other_label, other_value) = row_texts_of(&stack, "Ammo readout");

            let rect = rect_of(&stack, choice_row(&stack, "default_reload"));
            let value = value.expect("the row shows a value");
            assert_eq!(value.text, "Normal");
            assert_eq!(label.anchor, Anchor::Left);
            assert_eq!(label.offset[0], rect.min[0]);
            assert_eq!(value.anchor, Anchor::Right);
            assert_eq!(value.offset[0], rect.max[0] - SIZE[0]);
            assert_eq!(value.offset[1], label.offset[1]);
            assert_eq!(other_value.map(|value| value.text).as_deref(), Some("None"));
            assert_eq!(other_label.anchor, Anchor::Left);
        }

        #[test]
        fn apply_sends_a_game_choice_position_beside_engine_values() {
            let mut stack = stack_of(choice_screen(vec![ammo_readout(0)], Some(engine_base())));
            step_choice(&mut stack, "ammo_readout", &[Key::ArrowRight]);

            let events = apply_events(&mut stack);

            assert_eq!(
                events,
                [
                    MenuEvent::SettingsApplied(engine_base()),
                    MenuEvent::GameSettingsApplied(game_values(&[("ammo_readout", 1)])),
                ]
            );
        }

        #[test]
        fn pop_discards_a_staged_game_choice() {
            let mut stack = stack_of(main_screen());
            stack.push(choice_screen(vec![default_reload(0)], Some(engine_base())));
            step_choice(&mut stack, "default_reload", &[Key::ArrowRight]);
            let staged = shown_value(&stack, "Default reload");

            stack.pop();
            let after_pop = stack.take_events();
            stack.push(choice_screen(vec![default_reload(0)], Some(engine_base())));
            let reshown = shown_value(&stack, "Default reload");
            let music = row_of(&stack, MenuItem::Setting(EngineSetting::MusicVolume));
            focus(&mut stack, music);
            press(&mut stack, Key::ArrowLeft);
            let events = apply_events(&mut stack);

            assert_eq!(staged.as_deref(), Some("Quick"));
            assert_eq!(after_pop, []);
            assert_eq!(reshown.as_deref(), Some("Normal"));
            assert_eq!(
                events,
                [
                    MenuEvent::SettingsApplied(EngineSettings {
                        music_volume: 5.5,
                        ..engine_base()
                    }),
                    MenuEvent::GameSettingsApplied(game_values(&[("default_reload", 0)])),
                ]
            );
        }

        #[test]
        fn arrows_step_and_stop_a_game_choice_at_its_ends() {
            let mut stack = stack_of(choice_screen(vec![ammo_readout(2)], None));

            step_choice(&mut stack, "ammo_readout", &[Key::ArrowRight]);
            let at_none = shown_value(&stack, "Ammo readout");
            press(&mut stack, Key::ArrowRight);
            let still_none = shown_value(&stack, "Ammo readout");
            press(&mut stack, Key::ArrowLeft);
            let back_to_counter = shown_value(&stack, "Ammo readout");
            press(&mut stack, Key::ArrowLeft);
            press(&mut stack, Key::ArrowLeft);
            let at_pips = shown_value(&stack, "Ammo readout");
            press(&mut stack, Key::ArrowLeft);
            let still_pips = shown_value(&stack, "Ammo readout");

            assert_eq!(at_none.as_deref(), Some("None"));
            assert_eq!(still_none.as_deref(), Some("None"));
            assert_eq!(back_to_counter.as_deref(), Some("Counter"));
            assert_eq!(at_pips.as_deref(), Some("Pips"));
            assert_eq!(still_pips.as_deref(), Some("Pips"));
            assert_eq!(stack.take_events(), [], "a choice chooses nothing");
            assert_eq!(
                applied_game(&mut stack),
                game_values(&[("ammo_readout", 0)])
            );
        }

        #[test]
        fn enter_advances_a_game_choice_and_wraps() {
            let on_off = choice("toggle", "Toggle", &["On", "Off"], 1);
            let mut stack = stack_of(choice_screen(vec![on_off], None));

            step_choice(&mut stack, "toggle", &[Key::Enter]);
            let after_one = shown_value(&stack, "Toggle");
            let events = stack.take_events();
            press(&mut stack, Key::Enter);
            let after_two = shown_value(&stack, "Toggle");
            press(&mut stack, Key::Enter);
            let after_three = shown_value(&stack, "Toggle");

            assert_eq!(after_one.as_deref(), Some("On"));
            assert_eq!(events, [], "a press on a choice chooses nothing");
            assert_eq!(after_two.as_deref(), Some("Off"));
            assert_eq!(after_three.as_deref(), Some("On"));
            assert_eq!(applied_game(&mut stack), game_values(&[("toggle", 0)]));
        }

        #[test]
        fn a_click_advances_a_game_choice_and_wraps() {
            let mut stack = stack_of(choice_screen(vec![default_reload(0)], None));

            click_choice(&mut stack, "default_reload");
            let after_one = shown_value(&stack, "Default reload");
            let dragging = stack.is_dragging();
            click_choice(&mut stack, "default_reload");
            let after_two = shown_value(&stack, "Default reload");

            assert_eq!(after_one.as_deref(), Some("Quick"));
            assert!(!dragging, "a choice row is not dragged");
            assert_eq!(after_two.as_deref(), Some("Normal"));
            assert_eq!(
                stack.take_events(),
                [],
                "a click on a choice chooses nothing"
            );
        }

        #[test]
        fn choice_and_slider_rows_share_one_apply() {
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameSlider(head_bob(50)),
                    MenuItem::GameChoice(default_reload(0)),
                ],
                None,
            ));
            step_choice(&mut stack, "default_reload", &[Key::ArrowRight]);

            let applied = applied_game(&mut stack);

            assert_eq!(
                applied,
                game_values(&[("default_reload", 1), ("head_bob", 50)])
            );
        }

        #[test]
        fn an_off_list_start_shows_and_applies_the_nearest_option() {
            let names = ["Pips", "Words", "Counter"];
            let below = choice("below", "Below", &names, -1);
            let above = choice("above", "Above", &names, 9);
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(below),
                    MenuItem::GameChoice(above),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));

            let shown = (shown_value(&stack, "Below"), shown_value(&stack, "Above"));
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let applied = applied_game(&mut stack);
            let mut stepped = stack_of(choice_screen(
                vec![choice("below", "Below", &names, -1)],
                None,
            ));
            step_choice(&mut stepped, "below", &[Key::ArrowRight]);
            let after_step = shown_value(&stepped, "Below");

            assert_eq!(shown.0.as_deref(), Some("Pips"));
            assert_eq!(shown.1.as_deref(), Some("Counter"));
            assert_eq!(
                applied,
                game_values(&[("above", 2), ("below", 0), ("head_bob", 55)])
            );
            assert_eq!(after_step.as_deref(), Some("Words"));
            assert_eq!(applied_game(&mut stepped), game_values(&[("below", 1)]));
        }

        #[test]
        fn a_game_choice_without_options_shows_its_label_and_applies_zero() {
            let empty = choice("empty", "Empty", &[], 3);
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(empty),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));

            let (label, value) = row_texts_of(&stack, "Empty");
            step_choice(
                &mut stack,
                "empty",
                &[Key::ArrowRight, Key::ArrowLeft, Key::Enter],
            );
            let after = shown_value(&stack, "Empty");
            let events = stack.take_events();
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let applied = applied_game(&mut stack);

            assert_eq!(label.anchor, Anchor::Left);
            assert!(
                value.is_none_or(|value| value.text.is_empty()),
                "no option, no value"
            );
            assert!(after.is_none_or(|text| text.is_empty()));
            assert_eq!(events, []);
            assert_eq!(applied, game_values(&[("empty", 0), ("head_bob", 55)]));
        }

        #[test]
        fn a_second_apply_sends_the_applied_choice() {
            let mut stack = stack_of(choice_screen(
                vec![ammo_readout(0), default_reload(0)],
                None,
            ));
            step_choice(&mut stack, "ammo_readout", &[Key::ArrowRight]);

            let first = applied_game(&mut stack);
            let baseline = stack.top().and_then(|screen| {
                screen.items.iter().find_map(|item| match item {
                    MenuItem::GameChoice(choice) => Some(choice.value),
                    _ => None,
                })
            });
            step_choice(&mut stack, "default_reload", &[Key::ArrowRight]);
            let second = applied_game(&mut stack);
            step_choice(&mut stack, "ammo_readout", &[Key::ArrowRight]);
            let third = applied_game(&mut stack);

            assert_eq!(
                first,
                game_values(&[("ammo_readout", 1), ("default_reload", 0)])
            );
            assert_eq!(
                baseline,
                Some(1),
                "Apply makes the staged option the baseline"
            );
            assert_eq!(
                second,
                game_values(&[("ammo_readout", 1), ("default_reload", 1)])
            );
            assert_eq!(
                third,
                game_values(&[("ammo_readout", 2), ("default_reload", 1)])
            );
        }

        #[test]
        fn a_key_shared_by_a_slider_and_a_choice_applies_once() {
            let shared = |value| choice("level", "Level choice", &["Low", "Mid", "High"], value);
            let mut choice_first = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(shared(1)),
                    MenuItem::GameSlider(slider("level", "Level slider", 50)),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));
            let mut slider_first = stack_of(screen_with(
                vec![
                    MenuItem::GameSlider(slider("level", "Level slider", 50)),
                    MenuItem::GameChoice(shared(1)),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));

            let choice_shows = shown_value(&choice_first, "Level choice");
            let slider_shows = shown_value(&choice_first, "Level slider");
            let slider_first_shows = shown_value(&slider_first, "Level choice");
            step_game(&mut choice_first, "head_bob", &[Key::ArrowRight]);
            step_game(&mut slider_first, "head_bob", &[Key::ArrowRight]);

            assert_eq!(choice_shows.as_deref(), Some("Mid"));
            assert_eq!(slider_shows.as_deref(), Some("1 %"));
            assert_eq!(
                applied_game(&mut choice_first),
                game_values(&[("head_bob", 55), ("level", 1)])
            );
            assert_eq!(slider_first_shows.as_deref(), Some("High"));
            assert_eq!(
                applied_game(&mut slider_first),
                game_values(&[("head_bob", 55), ("level", 50)])
            );
        }

        #[test]
        fn set_items_keeps_a_staged_game_choice_and_its_focus() {
            let rows = |extra: bool| {
                let mut rows = Vec::new();
                if extra {
                    rows.push(button("Extra", Act::Back));
                }
                rows.push(MenuItem::GameChoice(ammo_readout(0)));
                rows
            };
            let mut stack = stack_of(screen_with(rows(false), None));
            step_choice(&mut stack, "ammo_readout", &[Key::ArrowRight]);
            let screen = screen_with(rows(true), None);

            stack.set_items(screen.items);
            let kept = shown_value(&stack, "Ammo readout");
            press(&mut stack, Key::ArrowRight);
            let moved_on = shown_value(&stack, "Ammo readout");

            assert_eq!(kept.as_deref(), Some("Words"));
            assert_eq!(
                moved_on.as_deref(),
                Some("Counter"),
                "the focus stayed on the choice row"
            );
            assert_eq!(
                applied_game(&mut stack),
                game_values(&[("ammo_readout", 2)])
            );
        }

        #[test]
        fn choice_rows_sharing_a_key_each_show_the_nearest_option_to_one_value() {
            let first = choice("k", "First", &["a", "b"], 1);
            let second = choice("k", "Second", &["A", "B", "C", "D"], 3);
            let mut stack = stack_of(choice_screen(vec![first, second], None));

            let before = (shown_value(&stack, "First"), shown_value(&stack, "Second"));
            focus(&mut stack, 1);
            for _ in 0..3 {
                press(&mut stack, Key::ArrowRight);
            }
            let after = (shown_value(&stack, "First"), shown_value(&stack, "Second"));
            let applied = applied_game(&mut stack);

            assert_eq!(before.0.as_deref(), Some("b"));
            assert_eq!(before.1.as_deref(), Some("B"));
            assert_eq!(
                after.0.as_deref(),
                Some("b"),
                "position 3 clamps to the last of two"
            );
            assert_eq!(after.1.as_deref(), Some("D"));
            assert_eq!(applied, game_values(&[("k", 3)]));
        }

        #[test]
        fn choice_rows_sharing_a_key_apply_the_first_rows_start() {
            let first = choice("k", "First", &["a", "b"], 1);
            let second = choice("k", "Second", &["A", "B", "C", "D"], 3);
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(first),
                    MenuItem::GameChoice(second),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);

            let applied = applied_game(&mut stack);

            assert_eq!(applied, game_values(&[("head_bob", 55), ("k", 1)]));
        }

        #[test]
        fn an_empty_choice_before_a_slider_sharing_its_key_applies_zero_and_stays_put() {
            let empty = choice("k", "Empty", &[], 3);
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(empty),
                    MenuItem::GameSlider(slider("k", "Slider", 50)),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let start = applied_game(&mut stack);
            focus(&mut stack, 0);

            press(&mut stack, Key::ArrowRight);
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let after_right = applied_game(&mut stack);
            focus(&mut stack, 0);
            press(&mut stack, Key::Enter);
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let after_enter = applied_game(&mut stack);

            assert_eq!(start, game_values(&[("head_bob", 55), ("k", 0)]));
            assert_eq!(after_right, game_values(&[("head_bob", 60), ("k", 0)]));
            assert_eq!(after_enter, game_values(&[("head_bob", 65), ("k", 0)]));
        }

        #[test]
        fn extreme_starts_read_as_the_nearest_option_and_stay_there() {
            let names = ["x", "y", "z"];
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(choice("max", "Max", &names, i32::MAX)),
                    MenuItem::GameChoice(choice("min", "Min", &names, i32::MIN)),
                    MenuItem::GameSlider(head_bob(50)),
                ],
                None,
            ));

            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let first = applied_game(&mut stack);
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let second = applied_game(&mut stack);
            step_choice(&mut stack, "max", &[Key::ArrowLeft]);
            let shown = shown_value(&stack, "Max");
            let stepped = applied_game(&mut stack);

            assert_eq!(
                first,
                game_values(&[("head_bob", 55), ("max", 2), ("min", 0)])
            );
            assert_eq!(
                second,
                game_values(&[("head_bob", 60), ("max", 2), ("min", 0)]),
                "a second Apply reports the same options"
            );
            assert_eq!(shown.as_deref(), Some("y"));
            assert_eq!(
                stepped,
                game_values(&[("head_bob", 60), ("max", 1), ("min", 0)])
            );
        }

        #[test]
        fn a_slider_after_a_choice_with_an_off_list_start_shows_what_apply_reports() {
            for (names, start, expected) in [(&[][..], 3, 0), (&["a", "b", "c"][..], 9, 2)] {
                let mut stack = stack_of(screen_with(
                    vec![
                        MenuItem::GameChoice(choice("k", "Choice", names, start)),
                        MenuItem::GameSlider(slider("k", "Slider", 50)),
                        MenuItem::GameSlider(head_bob(50)),
                    ],
                    None,
                ));

                let shown = shown_value(&stack, "Slider");
                step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
                let applied = applied_game(&mut stack);
                let after = shown_value(&stack, "Slider");

                assert_eq!(applied, game_values(&[("head_bob", 55), ("k", expected)]));
                assert_eq!(shown, Some(format!("{expected} %")), "start {start}");
                assert_eq!(after, shown, "the slider does not jump on Apply");
            }
        }

        #[test]
        fn sliders_sharing_a_key_show_and_apply_the_first_rows_start() {
            let mut stack = stack_of(screen_of(
                vec![
                    slider("k", "First", 50),
                    slider("k", "Second", 30),
                    head_bob(50),
                ],
                None,
            ));

            let shown = (shown_value(&stack, "First"), shown_value(&stack, "Second"));
            step_game(&mut stack, "head_bob", &[Key::ArrowRight]);
            let applied = applied_game(&mut stack);

            assert_eq!(shown.0.as_deref(), Some("50 %"));
            assert_eq!(shown.1.as_deref(), Some("50 %"));
            assert_eq!(applied, game_values(&[("head_bob", 55), ("k", 50)]));
        }

        #[test]
        fn a_click_on_a_one_option_choice_keeps_it_and_starts_no_drag() {
            let only = choice("only", "Only", &["Solo"], 0);
            let mut stack = stack_of(screen_with(
                vec![
                    MenuItem::GameChoice(only),
                    MenuItem::GameSlider(head_bob(50)),
                    MenuItem::GameSlider(slider("sway", "Sway", 20)),
                ],
                None,
            ));

            click_choice(&mut stack, "only");
            let shown = shown_value(&stack, "Only");
            let dragging = stack.is_dragging();
            drag_band(&mut stack, "head_bob", 1.0);
            let slider = shown_value(&stack, "Head bob");
            step_game(&mut stack, "sway", &[Key::ArrowRight]);
            let applied = applied_game(&mut stack);

            assert_eq!(shown.as_deref(), Some("Solo"));
            assert!(!dragging);
            assert_eq!(slider.as_deref(), Some("50 %"), "no drag was started");
            assert_eq!(
                applied,
                game_values(&[("head_bob", 50), ("only", 0), ("sway", 25)])
            );
        }
    }
}
