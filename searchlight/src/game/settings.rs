//! settings

use super::{
    BTreeMap, Capture, ConsoleCommand, ControlsDraft, DebugSettings, EngineSettings, EventContext,
    GameRows, HeadBobLevel, Input, LoadTime, MenuAction, MenuCamera, MenuEvent, MenuFeed, MenuItem,
    Modifiers, MutexGuard, Paint, PoisonError, Prefs, RendererBackend, Screen, SearchlightAction,
    SearchlightGame, Slot, Stage, Trigger, UiShell, WorldMesh, aimed_fov_y, build_action_map,
    conflict_screen, control_mesh_id, controls_rows_with, controls_screen, hud, inventory, label,
    look_from, settings_categories_screen, settings_page,
};
use crate::levels::{LEVELS, LevelChoice};
use crate::menu::{level_screen, not_in_this_build_screen};

/// The note on a Controls row whose edit was refused as reserved.
const REFUSED_NOTE: &str = "That input can't be bound";

/// How far cascaded shadows reach, in metres.
const SHADOW_DISTANCE: f32 = 500.0;

impl Stage {
    /// Draws every scene at `fov` degrees (vertical) and sizes the crosshair's gap for it, and
    /// gives the crosshair `opacity` percent.
    pub(super) fn set_view_rows(&mut self, fov: i32, opacity: i32) {
        self.fov_degrees = fov as f32;
        self.scene
            .scatter_mut()
            .set_reference_fov(self.fov_degrees.to_radians());
        let mut crosshair = self
            .crosshair
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        crosshair.fov_degrees = self.fov_degrees;
        crosshair.opacity = opacity;
    }

    pub(super) fn set_effects_quality(&mut self, quality: u32) {
        self.scene.effects_mut().set_quality(quality);
    }

    pub(super) fn set_scatter_quality(&mut self, quality: u32) {
        self.scene
            .scatter_mut()
            .set_detail(moho_renderer::ScatterDetail::from_quality(quality));
    }

    /// The console shell. Never hold the guard across `draw`: the renderer locks the shell
    /// itself when it pulls the UI frame.
    pub(super) fn shell(&self) -> MutexGuard<'_, UiShell<ConsoleCommand, MenuAction>> {
        self.shell.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl SearchlightGame {
    /// Whether `input` is bound to `action`.
    pub(super) fn is_bound(&self, action: SearchlightAction, input: Input) -> bool {
        self.input
            .bindings()
            .get(action)
            .iter()
            .any(|binding| binding.input == input)
    }

    /// Answers what the player chose on the menu screens since the last call.
    #[expect(clippy::too_many_lines, reason = "existing debt")]
    pub(super) fn answer_menu(&mut self, ctx: &mut EventContext<'_>) {
        let events = self.stage.shell().menu_mut().take_events();
        for event in events {
            // The focus follows the mouse, so it may stand in for a selection only while the
            // quick move itself emptied that selection; anything else the player does ends it.
            if matches!(
                event,
                MenuEvent::PressedEmpty { .. }
                    | MenuEvent::MoveRequested { .. }
                    | MenuEvent::ActionPicked { .. }
                    | MenuEvent::BarChosen {
                        action: MenuAction::UseSelected,
                        ..
                    }
            ) {
                self.quick_moved_from = None;
            }
            match event {
                MenuEvent::Chosen(MenuAction::Resume) => self.enter_play(),
                MenuEvent::Chosen(MenuAction::Play | MenuAction::Levels) => {
                    self.stage.shell().menu_mut().push(level_screen());
                }
                MenuEvent::Chosen(MenuAction::Level(index)) => {
                    let level = LEVELS
                        .get(index)
                        .expect("level_screen only offers indexes of LEVELS");
                    if self.screen != Screen::MainMenu {
                        self.request_level(&LevelChoice::Named(level));
                        self.enter_play();
                    } else if self.level_name == Some(level.name) {
                        self.queued_switch = None;
                        self.switch_starts_play = false;
                        self.enter_play();
                    } else {
                        self.switch_starts_play = self.request_level(&LevelChoice::Named(level));
                    }
                }
                MenuEvent::Chosen(MenuAction::Continue | MenuAction::Load | MenuAction::Save) => {
                    self.stage
                        .shell()
                        .menu_mut()
                        .push(not_in_this_build_screen());
                }
                MenuEvent::Chosen(MenuAction::Settings) => {
                    self.stage
                        .shell()
                        .menu_mut()
                        .push(settings_categories_screen());
                }
                MenuEvent::Chosen(MenuAction::Page(page)) => {
                    let settings = self.debug_settings.as_ref().map_or_else(
                        || EngineSettings::from_prefs(&Prefs::default()),
                        |saved| EngineSettings::from_prefs(saved.prefs()),
                    );
                    let rows = self.game_rows();
                    self.stage
                        .shell()
                        .menu_mut()
                        .push(settings_page(page, settings, &rows));
                }
                MenuEvent::Chosen(MenuAction::Controls) => {
                    let draft = ControlsDraft::new(self.input.bindings());
                    self.open_action = None;
                    self.stage.shell().menu_mut().push(controls_screen(&draft));
                    self.controls = Some(draft);
                }
                MenuEvent::Chosen(MenuAction::ApplyControls) => self.apply_controls(),
                MenuEvent::Chosen(MenuAction::ResetControls) => {
                    if let Some(draft) = &mut self.controls {
                        draft.reset_all();
                    }
                    self.show_controls();
                }
                MenuEvent::Chosen(MenuAction::Rebind(_)) => {}
                MenuEvent::Chosen(MenuAction::ResetAction(action)) => {
                    if let Some(draft) = &mut self.controls {
                        draft.reset(action);
                    }
                    self.show_controls();
                }
                MenuEvent::Chosen(MenuAction::Back) if self.screen == Screen::Inventory => {
                    self.close_inventory();
                }
                MenuEvent::Chosen(MenuAction::Back) if self.screen == Screen::Character => {
                    self.enter_play();
                }
                MenuEvent::Chosen(MenuAction::Back) => {
                    self.controls = None;
                    self.open_action = None;
                    self.stage.shell().menu_mut().pop();
                }
                MenuEvent::Chosen(MenuAction::Replace) => self.answer_conflict(true),
                MenuEvent::Chosen(MenuAction::Cancel) => self.answer_conflict(false),
                MenuEvent::Chosen(MenuAction::Quit) => ctx.request_exit(),
                MenuEvent::SettingsApplied(settings) => self.settings_applied(settings),
                MenuEvent::GameSettingsApplied(values) => self.game_settings_applied(&values),
                MenuEvent::MoveRequested {
                    item: MenuAction::Item(row),
                    from,
                    to,
                    at,
                    onto: _,
                } => self.queue_move(row, from, to, at),
                MenuEvent::Captured {
                    action: MenuAction::Rebind(action),
                    slot,
                    input,
                } => self.captured(action, slot, input),
                MenuEvent::Cleared {
                    action: MenuAction::Rebind(action),
                    slot,
                } => {
                    if let Some(draft) = &mut self.controls {
                        draft.clear(action, slot);
                    }
                    self.show_controls();
                }
                MenuEvent::Captured { .. } | MenuEvent::Cleared { .. } => self.show_controls(),
                MenuEvent::ModeChosen { action, mode } => {
                    if let (MenuAction::Rebind(action), Some(draft)) = (action, &mut self.controls)
                    {
                        draft.set_mode(action, mode);
                    }
                    self.show_controls();
                }
                MenuEvent::DetailsToggled {
                    action: MenuAction::Rebind(action),
                } => {
                    self.open_action = (self.open_action != Some(action)).then_some(action);
                    self.show_controls();
                }
                MenuEvent::Picked {
                    action: MenuAction::Rebind(action),
                    slot,
                    trigger,
                    modifiers,
                } => self.picked(action, slot, trigger, modifiers),
                MenuEvent::DetailsToggled { .. } | MenuEvent::Picked { .. } => {
                    self.show_controls();
                }
                MenuEvent::ActionPicked {
                    action: MenuAction::ItemAction(inventory::ItemAction::Load),
                    item: MenuAction::Item(row),
                    list,
                    target: Some(target),
                } => self.queue_load((list, row), &target),
                MenuEvent::ActionPicked {
                    action: MenuAction::ItemAction(action),
                    item: MenuAction::Item(row),
                    list,
                    ..
                } => self.run_item_action(action, row, list),
                MenuEvent::BarChosen {
                    action: MenuAction::Back,
                    ..
                } if self.screen == Screen::Inventory => self.close_inventory(),
                MenuEvent::BarChosen {
                    action: MenuAction::UseSelected,
                    selected,
                    ..
                } => self.use_selected(selected.as_ref()),
                MenuEvent::BarChosen {
                    action: MenuAction::QuickMove,
                    selected,
                    focused,
                } => self.quick_move(selected.as_ref(), focused.as_ref()),
                MenuEvent::SelectionChanged { selected } => {
                    if selected.is_some() {
                        self.quick_moved_from = None;
                    }
                    self.selected = selected;
                }
                MenuEvent::MoveRequested { .. }
                | MenuEvent::ActionPicked { .. }
                | MenuEvent::BarChosen { .. }
                | MenuEvent::PromptChosen { .. }
                | MenuEvent::TabChosen { .. }
                | MenuEvent::PressedEmpty { .. }
                | MenuEvent::CarryChanged { .. }
                | MenuEvent::Chosen(
                    MenuAction::Item(_)
                    | MenuAction::ItemAction(_)
                    | MenuAction::UseSelected
                    | MenuAction::QuickMove,
                ) => {}
            }
        }
    }

    /// Shows the Controls page's rows from the draft.
    fn show_controls(&mut self) {
        if let Some(draft) = &self.controls {
            let mut rows = controls_rows_with(draft, self.open_action);
            if let Some(refused) = self.refused.take() {
                for row in &mut rows {
                    if let MenuItem::Control {
                        action: MenuAction::Rebind(action),
                        note,
                        ..
                    } = row
                        && *action == refused
                    {
                        *note = Some(REFUSED_NOTE.to_owned());
                    }
                }
            }
            self.stage.shell().menu_mut().set_items(rows);
        }
    }

    /// Stages a captured `input` for `action`'s `slot` on the Controls page, or asks about the
    /// action that holds it.
    fn captured(&mut self, action: SearchlightAction, slot: Slot, input: Input) {
        let Some(draft) = &mut self.controls else {
            return;
        };
        let outcome = draft.capture(action, slot, input);
        self.answer_edit(action, outcome);
    }

    /// Stages the kind and modifiers a picker chose for `action`'s `slot`.
    fn picked(
        &mut self,
        action: SearchlightAction,
        slot: Slot,
        trigger: Trigger,
        modifiers: Modifiers,
    ) {
        let Some(draft) = &mut self.controls else {
            return;
        };
        let outcome = draft.pick(action, slot, trigger, modifiers);
        self.answer_edit(action, outcome);
    }

    /// Answers an edit of `action`'s row: a conflict opens the dialog, a refusal is noted on the
    /// row, anything else refreshes the page.
    fn answer_edit(&mut self, action: SearchlightAction, outcome: Capture) {
        match outcome {
            Capture::Conflict { by, .. } => {
                let held = self
                    .controls
                    .as_ref()
                    .and_then(ControlsDraft::pending_binding)
                    .map_or_else(String::new, moho_input::bindings::Binding::label);
                let dialog = conflict_screen(&held, label(by));
                self.stage.shell().menu_mut().push(dialog);
            }
            Capture::Reserved => {
                self.refused = Some(action);
                self.show_controls();
            }
            Capture::Set | Capture::Unchanged => self.show_controls(),
        }
    }

    /// Closes the conflict dialog, answers it through the draft and refreshes the Controls rows.
    fn answer_conflict(&mut self, replace: bool) {
        if let Some(draft) = &mut self.controls {
            if replace {
                draft.replace();
            } else {
                draft.cancel();
            }
        }
        self.stage.shell().menu_mut().pop();
        self.show_controls();
    }

    /// Makes the drafted bindings live, replacing the action map, and saves them; a failed save
    /// warns and the bindings stay live for the session.
    fn apply_controls(&mut self) {
        let Some(draft) = &self.controls else {
            return;
        };
        let bindings = draft.bindings();
        let prefs = self
            .debug_settings
            .as_ref()
            .map_or_else(Prefs::default, |saved| saved.prefs().clone());
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_bindings(&bindings)
        {
            tracing::warn!(%error, "bindings not saved");
        }
        self.input = build_action_map(bindings, &prefs);
    }

    /// The game rows as the game holds them now.
    pub(super) fn game_rows(&self) -> GameRows {
        let (fov, opacity) = {
            let crosshair = self
                .stage
                .crosshair
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            (self.stage.fov_degrees as i32, crosshair.opacity)
        };
        GameRows {
            fov,
            crosshair_opacity: opacity,
            head_bob: self.head_bob,
            load_time: self.load_time.unwrap_or(LoadTime::DEFAULT),
            ammo_readout: self.ammo_readout,
            colour_coding: self.colour_coding,
        }
    }

    /// Makes `rows` live.
    pub(super) fn apply_game_rows(&mut self, rows: GameRows) {
        self.ammo_readout = rows.ammo_readout;
        self.colour_coding = rows.colour_coding;
        self.head_bob = rows.head_bob;
        self.load_time = Some(rows.load_time);
        self.stage.set_view_rows(rows.fov, rows.crosshair_opacity);
    }

    /// Applies and saves the game rows a page sent. A row the page does not carry keeps the
    /// value the game holds; a failed save warns and the values stay for the session.
    pub(super) fn game_settings_applied(&mut self, values: &BTreeMap<String, i32>) {
        let mut rows = self.game_rows();
        if let Some(&fov) = values.get(GameRows::FOV_KEY) {
            rows.fov = fov.clamp(GameRows::FOV_MIN, GameRows::FOV_MAX);
        }
        if let Some(&opacity) = values.get(GameRows::CROSSHAIR_OPACITY_KEY) {
            rows.crosshair_opacity = opacity.clamp(
                GameRows::CROSSHAIR_OPACITY_MIN,
                GameRows::CROSSHAIR_OPACITY_MAX,
            );
        }
        if let Some(&percent) = values.get(HeadBobLevel::KEY) {
            rows.head_bob = HeadBobLevel::nearest(percent);
        }
        if let Some(&ms) = values.get(LoadTime::KEY) {
            rows.load_time = LoadTime::clamped(ms);
        }
        if let Some(readout) = values
            .get(hud::AmmoReadout::KEY)
            .and_then(|&position| hud::AmmoReadout::from_position(position))
        {
            rows.ammo_readout = readout;
        }
        if let Some(on) = values
            .get(GameRows::COLOUR_CODING_KEY)
            .and_then(|&position| GameRows::colour_coding_from_position(position))
        {
            rows.colour_coding = on;
        }
        self.apply_game_rows(rows);
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_game_rows(rows)
        {
            tracing::warn!(%error, "game settings not saved");
        }
    }

    /// Saves the head bob; a failed save warns and the value stays for the session.
    pub(super) fn save_head_bob(&mut self) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_head_bob(self.head_bob)
        {
            tracing::warn!(%error, head_bob = self.head_bob.percent(), "head bob not saved");
        }
    }

    pub(super) fn save_zoom(&mut self) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_zoom(self.zoom)
        {
            tracing::warn!(%error, zoom = self.zoom.get(), "zoom not saved");
        }
    }

    /// The scale of the pending look, by the aim state it was sampled under: 1 unzoomed.
    pub(super) fn aim_look_scale(&self) -> f32 {
        self.look_scale
    }

    /// Whether the view is zoomed: aim is held and the player's hands are free of a ladder.
    pub(super) fn zooming(&self) -> bool {
        self.aiming && self.mode.sim().on_ladder().is_none()
    }

    /// The vertical field of view the play view draws with, in degrees.
    pub(super) fn play_fov_degrees(&self) -> f32 {
        if self.zooming() {
            aimed_fov_y(self.stage.fov_degrees.to_radians(), self.zoom).to_degrees()
        } else {
            self.stage.fov_degrees
        }
    }

    /// Saves the applied `settings`, sets the look from them and queues them for the next frame,
    /// which hands the renderer, audio and window theirs.
    fn settings_applied(&mut self, settings: EngineSettings) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_engine_settings(settings)
        {
            tracing::warn!(%error, "settings not saved");
        }
        self.input.set_look(look_from(
            settings.mouse_sensitivity,
            settings.mouse_smoothing,
            settings.invert_mouse_y,
        ));
        self.pending_settings = Some(settings);
    }

    /// Saves `applied`, whose shadow quality the renderer lowered because the GPU could not
    /// allocate the asked level, so the next start does not ask for it again.
    pub(super) fn save_fallen_back_settings(&mut self, applied: EngineSettings) {
        if let Some(saved) = &mut self.debug_settings
            && let Err(error) = saved.set_engine_settings(applied)
        {
            tracing::warn!(%error, "lowered shadow quality not saved");
        }
    }

    /// Starts in the god mode `settings` holds and saves every change to it. The engine settings
    /// it holds apply on the first frame.
    #[must_use]
    pub fn with_debug_settings(mut self, settings: DebugSettings) -> Self {
        self.god_mode = settings.god_mode();
        self.simple = settings.simple();
        self.zoom = settings.zoom();
        self.apply_game_rows(settings.game_rows());
        self.pending_settings = Some(EngineSettings::from_prefs(settings.prefs()));
        self.debug_settings = Some(settings);
        self
    }

    /// Hands the renderer the Brightness the debug settings' prefs hold.
    pub(super) fn apply_saved_brightness(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_brightness(settings.prefs().brightness());
        }
    }

    /// Caps the cascaded shadows at `SHADOW_DISTANCE`: with no far plane they would otherwise
    /// stretch to the engine maximum and thin out the near cascades.
    pub(super) fn apply_shadow_distance(&self, renderer: &mut dyn RendererBackend) {
        renderer.set_shadow_distance(SHADOW_DISTANCE);
    }

    /// Hands the renderer the Mirrors level the debug settings' prefs hold.
    pub(super) fn apply_saved_mirror_quality(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_mirror_quality(settings.prefs().mirror_quality() as u8);
        }
    }

    pub(super) fn apply_saved_bloom(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_bloom_quality(settings.prefs().bloom() as u8);
        }
    }

    /// Hands the renderer the Reflections level the debug settings' prefs hold.
    pub(super) fn apply_saved_reflections(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_reflection_quality(settings.prefs().reflections() as u8);
        }
    }

    /// Hands the renderer the Auto-exposure setting the debug settings' prefs hold.
    pub(super) fn apply_saved_auto_exposure(&self, renderer: &mut dyn RendererBackend) {
        if let Some(settings) = &self.debug_settings {
            renderer.set_auto_exposure(settings.prefs().auto_exposure());
        }
    }

    /// Shows the main menu over the level from `cameras`, cutting between them.
    #[must_use]
    pub fn with_menu_cameras(mut self, cameras: Vec<MenuCamera>) -> Self {
        self.menu_feed = MenuFeed::new(cameras);
        self
    }

    /// Draws `meshes` as the arena's control posts, the `i`th being control `i`.
    #[must_use]
    pub fn with_controls(mut self, meshes: impl IntoIterator<Item = WorldMesh>) -> Self {
        let material = self
            .stage
            .scene
            .material_table
            .find_or_push(&Paint::Control);
        for (index, mesh) in meshes.into_iter().enumerate() {
            self.stage
                .scene
                .world_meshes_mut()
                .upsert(control_mesh_id(index), mesh, material);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use glam::Vec3;
    use moho_app::GameClock;
    use moho_core::prefs::Prefs;

    use crate::game::test_fixtures::*;
    use crate::game::*;

    #[test]
    fn with_effects_off_an_impact_places_nothing_and_play_goes_on() {
        let wall = (Vec3::new(-5.0, 0.0, 3.0), Vec3::new(5.0, 4.0, 3.2));
        let mut game = tracer_game(&[wall], tracer_config());
        let mut on = tracer_game(&[wall], tracer_config());
        game.stage.set_effects_quality(0);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut renderer = TracerRenderer::default();
        let mut on_renderer = TracerRenderer::default();

        for played in [&mut game, &mut on] {
            played
                .stage
                .react(&impact_at(Vec3::new(0.0, 1.0, 3.0), Vec3::NEG_Z), None);
            tick_with(played, &mut clock, &pull_command());
            for _ in 0..10 {
                tick_with(played, &mut clock, &SearchlightCommand::default());
            }
        }
        tracer_frame(&mut game, &mut renderer, 0.5);
        tracer_frame(&mut on, &mut on_renderer, 0.5);

        assert_eq!(
            drawn_marks(&on_renderer).len(),
            2,
            "the control drew no marks"
        );
        assert_eq!(live_effects(&mut game), 0);
        assert!(renderer.tracers.is_empty());
        assert_eq!(
            game.sim().rifle().magazine().unwrap().rounds(),
            on.sim().rifle().magazine().unwrap().rounds()
        );
        assert!(game.sim().round_traces().is_empty());
    }

    #[test]
    fn an_effects_quality_of_off_draws_no_tracer_and_breaks_nothing() {
        let wall = (Vec3::new(-5.0, 0.0, 20.0), Vec3::new(5.0, 4.0, 20.2));
        let mut off = tracer_game(&[wall], tracer_config());
        let mut on = tracer_game(&[wall], tracer_config());
        off.stage.set_effects_quality(0);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let mut off_renderer = TracerRenderer::default();
        let mut on_renderer = TracerRenderer::default();
        let (mut off_drawn, mut on_drawn) = (0, 0);

        for tick in 0..6 {
            let command = if tick == 0 {
                pull_command()
            } else {
                SearchlightCommand::default()
            };
            tick_with(&mut off, &mut clock, &command);
            tick_with(&mut on, &mut clock, &command);
            tracer_frame(&mut off, &mut off_renderer, 0.5);
            tracer_frame(&mut on, &mut on_renderer, 0.5);
            off_drawn += off_renderer.tracers.len();
            on_drawn += on_renderer.tracers.len();

            assert_eq!(
                off.sim().round_traces(),
                on.sim().round_traces(),
                "tick {tick}: the flight changed"
            );
            assert_eq!(live_effects(&mut off), 0, "tick {tick}");
        }

        assert!(on_drawn > 0, "the control drew no tracer");
        assert_eq!(off_drawn, 0);
    }

    /// `Game::init` needs a window, so this drives the shadow-distance step it runs.
    #[test]
    fn init_sets_the_shadow_distance_to_500_m() {
        let game = game();
        let mut renderer = SettingsRenderer::default();

        game.apply_shadow_distance(&mut renderer);

        assert_eq!(renderer.shadow_distance, vec![500.0]);
    }

    #[test]
    fn a_game_without_saved_settings_leaves_the_mirror_quality_alone() {
        let game = game();
        let mut renderer = SettingsRenderer::default();

        game.apply_saved_mirror_quality(&mut renderer);

        assert!(renderer.mirror.is_empty(), "{:?}", renderer.mirror);
    }

    #[test]
    fn game_settings_applied_with_ammo_readout_1_and_colour_coding_1_reads_words_in_white() {
        let mut game = game_reading(hud::AmmoReadout::CheckPips, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let values = BTreeMap::from([
            ("ammo_readout".to_owned(), 1),
            ("colour_coding".to_owned(), 1),
        ]);

        game.game_settings_applied(&values);
        check_the_magazine(&mut game, &mut clock);

        assert_eq!(
            game.ammo_text(),
            Some(hud::AmmoText {
                text: "About half + 1".to_owned(),
                colour: hud::AmmoColour::White,
            })
        );
        assert_eq!(game.game_rows().ammo_readout, hud::AmmoReadout::CheckWords);
        assert!(!game.game_rows().colour_coding);
    }

    #[test]
    fn a_check_made_under_the_counter_is_not_shown_by_switching_to_a_check_style() {
        let mut game = game_reading(hud::AmmoReadout::Counter, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);

        game.game_settings_applied(&BTreeMap::from([("ammo_readout".to_owned(), 0)]));
        idle_ticks(&mut game, &mut clock, 1);

        assert_eq!(game.ammo_text(), None);
    }

    #[test]
    fn a_check_made_under_none_is_not_shown_by_switching_to_words() {
        let mut game = game_reading(hud::AmmoReadout::None, true);
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        check_the_magazine(&mut game, &mut clock);

        game.game_settings_applied(&BTreeMap::from([("ammo_readout".to_owned(), 1)]));

        assert_eq!(game.ammo_text(), None);
    }

    #[test]
    fn a_colour_coding_position_no_option_has_leaves_the_setting_alone() {
        for before in [true, false] {
            let mut game = game_reading(hud::AmmoReadout::CheckWords, before);

            game.game_settings_applied(&BTreeMap::from([("colour_coding".to_owned(), 2)]));
            game.game_settings_applied(&BTreeMap::from([("colour_coding".to_owned(), -1)]));

            assert_eq!(game.game_rows().colour_coding, before, "before {before}");
        }
    }

    #[test]
    fn game_settings_applied_without_the_ammo_rows_keeps_them() {
        let mut game = game_reading(hud::AmmoReadout::Counter, false);

        game.game_settings_applied(&BTreeMap::from([("fov".to_owned(), 60)]));

        assert_eq!(game.game_rows().ammo_readout, hud::AmmoReadout::Counter);
        assert!(!game.game_rows().colour_coding);
    }

    #[test]
    fn applying_mouse_leaves_graphics_values_as_saved() {
        let dir = tempfile::tempdir().unwrap();
        let (_, path) = settings_in(&dir);
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(1);
        prefs.set_ssao_quality(2);
        prefs.set_effects_quality(1);
        let mut game = game_with_prefs(prefs, &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let before = staged_sensitivity(&mut game, &mut ctx);
        choose_page(&mut game, &mut ctx, "Mouse");
        focus_engine_row(&game, moho_ui_shell::EngineSetting::MouseSensitivity);
        press_keys(&mut game, &mut ctx, &[Key::ArrowRight; 5]);
        focus_apply(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        focus_back(&game);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        choose_page(&mut game, &mut ctx, "Graphics");

        let shown = staged_settings(&game);
        assert_eq!(
            (
                shown.shadow_quality,
                shown.ssao_quality,
                shown.effects_quality
            ),
            (1, 2, 1)
        );
        assert!(shown.mouse_sensitivity > before, "the Mouse apply is kept");
        let (reloaded, _) = Prefs::load_from(&path);
        assert_eq!(
            (
                reloaded.shadow_quality(),
                reloaded.ssao_quality(),
                reloaded.effects_quality()
            ),
            (1, 2, 1)
        );
        assert!(reloaded.mouse_sensitivity() > before);
    }

    /// The sensitivity the Mouse page starts from, leaving Settings on its categories.
    fn staged_sensitivity(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) -> f32 {
        open_settings(game, ctx);
        choose_page(game, ctx, "Mouse");
        let sensitivity = staged_settings(game).mouse_sensitivity;
        focus_back(game);
        press_keys(game, ctx, &[Key::Enter]);
        sensitivity
    }

    #[test]
    fn looking_down_keeps_torso_and_leg_bones_inside_the_view() {
        let (mut game, models) = held_game();
        let mut renderer = HeldRenderer::default();
        let mut clock = GameClock::new(0.0, 1.0, 1.0);
        let walk_and_turn = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                yaw_delta: 0.02,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..30 {
            tick_with(&mut game, &mut clock, &walk_and_turn);
        }
        assert!(
            game.sim().player().position.length() > 1.0,
            "the player left the spawn: {:?}",
            game.sim().player().position
        );
        let look_down = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                pitch_delta: -3.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        tick_with(&mut game, &mut clock, &look_down);
        assert!(
            game.sim().player().pitch < -1.5,
            "the view is straight down: {}",
            game.sim().player().pitch
        );
        game.stage.set_view_rows(FOV_DEGREES as i32, 100);

        held_frame(&mut game, &mut renderer, 1.0);

        let (view, projection, _) = renderer.camera.expect("a frame began");
        let mut outside = Vec::new();
        for bone in [
            "pelvis", "spine_01", "thigh_l", "thigh_r", "calf_l", "calf_r", "foot_l", "foot_r",
        ] {
            let at = bone_in_world(&models, &renderer, bone).translation;
            let clip = projection * view * Vec3::from(at).extend(1.0);
            let inside = clip.w > 0.0
                && clip.x.abs() <= clip.w
                && clip.y.abs() <= clip.w
                && (0.0..=clip.w).contains(&clip.z);
            if !inside {
                outside.push((bone, at, clip));
            }
        }
        assert!(
            outside.is_empty(),
            "outside the view looking down: {outside:?}"
        );
    }
}

/// The menus, observed through the shell's screen stack and the game's outward behavior.
#[cfg(test)]
mod menu_tests {
    use moho_app::GameClock;
    use moho_input::key::MouseButton;
    use moho_ui_shell::MenuItem;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceEvent, DeviceId, WindowEvent};

    use crate::game::test_fixtures::{
        game_with_a_moving_enemy, launched_on_the_default_level, pick_the_default_level,
        press_down_to,
    };
    use crate::game::*;

    const MAIN: [&str; 5] = ["Play", "Continue", "Load", "Settings", "Quit"];
    const PAUSE: [&str; 5] = ["Resume", "Save", "Settings", "Quit", "Level"];

    fn menu_game() -> SearchlightGame {
        game_with_a_moving_enemy().with_main_menu()
    }

    /// A game in play, its look set up so mouse motion would turn the view.
    fn playing_game() -> SearchlightGame {
        let mut game = game_with_a_moving_enemy();
        game.input_mut()
            .set_look(moho_input::action_map::LookSettings {
                look_per_count: 0.002,
                smoothing: false,
                invert_y: false,
                acceleration: 0.0,
            });
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.event(&mut ctx, Event::Window(WindowEvent::Focused(true)));
        game.stage.capture_cursor();
        game
    }

    fn press_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
        for &key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
    }

    fn pause(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_keys(game, ctx, &[Key::Escape]);
        assert_eq!(game.screen, Screen::Paused, "Escape did not pause");
    }

    /// The labels of the screen the player sees on top.
    fn labels(game: &SearchlightGame) -> Vec<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, .. } => Some(label.clone()),
                MenuItem::Setting(_)
                | MenuItem::Apply
                | MenuItem::Control { .. }
                | MenuItem::Details { .. }
                | MenuItem::GameSlider(_)
                | MenuItem::GameChoice(_) => None,
            })
            .collect()
    }

    fn title(game: &SearchlightGame) -> Option<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.title.clone()
    }

    fn menu_is_open(game: &SearchlightGame) -> bool {
        game.stage.shell().menu_mut().is_open()
    }

    /// The centre of row `row` of a `rows`-row screen on the 1280 by 720 test window.
    fn row_point(rows: usize, row: usize) -> [f64; 2] {
        [640.0, 360.0 + (row as f64 - (rows - 1) as f64 / 2.0) * 56.0]
    }

    fn move_cursor(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, at: [f64; 2]) {
        game.event(
            ctx,
            Event::Window(WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(at[0], at[1]),
            }),
        );
    }

    fn click(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        let left = Input::Mouse(MouseButton::Left);
        game.route_input(ctx, left, true, false);
        game.route_input(ctx, left, false, false);
    }

    fn mouse_motion(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, dx: f64, dy: f64) {
        game.event(
            ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (dx, dy) }),
        );
    }

    #[test]
    fn the_main_menu_survives_replacing_the_shell() {
        let shell = UiShell::new(console_commands::console(&BTreeMap::new()).0);
        let mut game = launched_on_the_default_level(game_with_a_moving_enemy())
            .with_main_menu()
            .with_shell(shell);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        assert_eq!(game.screen, Screen::MainMenu);
        assert!(menu_is_open(&game), "the new shell has no menu open");
        assert_eq!(labels(&game), MAIN);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        pick_the_default_level(&mut game, &mut ctx);

        assert_eq!(game.screen, Screen::Playing);
    }

    #[test]
    fn down_from_play_focuses_settings_and_up_focuses_quit() {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut down = menu_game();
        assert_eq!(labels(&down), MAIN);
        let mut up = menu_game();
        let up_clock = GameClock::default();
        let mut up_ctx = EventContext::new(&up_clock, None, None);

        press_down_to(&mut down, &mut ctx, MenuAction::Settings);
        press_keys(&mut down, &mut ctx, &[Key::Enter]);
        press_keys(&mut up, &mut up_ctx, &[Key::ArrowUp, Key::Enter]);

        assert_eq!(title(&down).as_deref(), Some("Settings"));
        assert!(!ctx.exit_requested());
        assert!(up_ctx.exit_requested());
    }

    #[test]
    fn enter_on_quit_requests_exit() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        assert_eq!(labels(&game), MAIN);

        press_down_to(&mut game, &mut ctx, MenuAction::Quit);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);

        assert!(ctx.exit_requested());
        assert_eq!(game.screen, Screen::MainMenu);
    }

    #[test]
    fn clicking_resume_returns_to_play() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);
        assert!(!game.stage.cursor_captured, "the cursor is free in a menu");
        press_keys(&mut game, &mut ctx, &[Key::ArrowDown]);

        move_cursor(&mut game, &mut ctx, row_point(5, 0));
        click(&mut game, &mut ctx);

        assert_eq!(game.screen, Screen::Playing);
        assert!(!menu_is_open(&game));
        assert!(game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn a_click_that_misses_every_row_chooses_nothing() {
        let mut game = menu_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        assert_eq!(labels(&game), MAIN);

        move_cursor(&mut game, &mut ctx, [10.0, 10.0]);
        click(&mut game, &mut ctx);

        assert_eq!(game.screen, Screen::MainMenu);
        assert_eq!(labels(&game), MAIN);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn back_from_settings_shows_the_menu_it_came_from() {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut main = menu_game();
        let mut paused = playing_game();
        pause(&mut paused, &mut ctx);
        assert_eq!(labels(&main), MAIN);
        assert_eq!(labels(&paused), PAUSE);

        for game in [&mut main, &mut paused] {
            press_down_to(game, &mut ctx, MenuAction::Settings);
            press_keys(game, &mut ctx, &[Key::Enter]);
            let settings = (title(game), labels(game));
            press_keys(game, &mut ctx, &[Key::Escape]);
            let after_back = (title(game), labels(game));
            press_keys(game, &mut ctx, &[Key::Enter]);
            let reopened = title(game);

            assert_eq!(
                settings,
                (
                    Some("Settings".to_owned()),
                    [
                        "Controls", "Mouse", "Audio", "Graphics", "Display", "Game", "Back"
                    ]
                    .map(String::from)
                    .to_vec()
                )
            );
            assert_eq!(after_back.0, None);
            assert_eq!(reopened.as_deref(), Some("Settings"), "Back kept the focus");
        }
        assert_eq!(main.screen, Screen::MainMenu);
        assert_eq!(paused.screen, Screen::Paused);
        assert!(!ctx.exit_requested());
    }

    #[test]
    fn escape_in_settings_from_pause_shows_the_pause_menu_still_paused() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);
        let world = (game.sim().player(), game.sim().enemy_state(0));
        press_down_to(&mut game, &mut ctx, MenuAction::Settings);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        assert_eq!(title(&game).as_deref(), Some("Settings"));

        press_keys(&mut game, &mut ctx, &[Key::Escape]);

        assert_eq!(labels(&game), PAUSE);
        assert_eq!(game.screen, Screen::Paused);
        assert!(!game.stage.cursor_captured);
        assert!(!ctx.exit_requested());
        assert_eq!((game.sim().player(), game.sim().enemy_state(0)), world);
    }

    #[test]
    fn escape_on_the_pause_menu_resumes_and_on_the_main_menu_does_nothing() {
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        let mut paused = playing_game();
        pause(&mut paused, &mut ctx);
        assert_eq!(labels(&paused), PAUSE);
        let mut main = menu_game();
        assert_eq!(labels(&main), MAIN);

        press_keys(&mut paused, &mut ctx, &[Key::Escape]);
        press_keys(&mut main, &mut ctx, &[Key::Escape]);

        assert_eq!(paused.screen, Screen::Playing);
        assert!(!menu_is_open(&paused));
        assert!(paused.stage.cursor_captured);
        assert_eq!(main.screen, Screen::MainMenu);
        assert_eq!(labels(&main), MAIN);
    }

    #[test]
    fn fire_and_mouse_behind_the_pause_menu_do_nothing() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);

        move_cursor(&mut game, &mut ctx, [5.0, 5.0]);
        game.route_input(&mut ctx, Input::Mouse(MouseButton::Left), true, false);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        mouse_motion(&mut game, &mut ctx, 40.0, 30.0);
        let command = game.command();

        assert!(!command.fire);
        assert_eq!(command.movement.forward, 0.0);
        assert_eq!(command.movement.yaw_delta, 0.0);
        assert_eq!(command.movement.pitch_delta, 0.0);
        assert_eq!(game.input.pending_look(), (0.0, 0.0));
        assert_eq!(game.screen, Screen::Paused);
        assert_eq!(labels(&game), PAUSE);
    }

    #[test]
    fn forward_held_as_the_pause_menu_opens_does_not_move_after_resume() {
        let mut game = playing_game();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        assert_eq!(game.command().movement.forward, 1.0);

        pause(&mut game, &mut ctx);
        assert_eq!(labels(&game), PAUSE);
        game.route_input(&mut ctx, Input::Key(Key::W), false, false);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        let resumed = game.command();
        game.route_input(&mut ctx, Input::Key(Key::W), true, false);
        let pressed_again = game.command();

        assert_eq!(game.screen, Screen::Playing);
        assert!(!menu_is_open(&game));
        assert_eq!(resumed.movement.forward, 0.0);
        assert_eq!(pressed_again.movement.forward, 1.0);
    }
}

/// The Settings screen as the player drives it: through keys and the game's frames, with the
/// prefs file and the renderer as the places a change shows.
#[cfg(test)]
mod settings_tests {
    use std::time::Duration;

    use moho_app::GameClock;
    use moho_core::prefs::{Prefs, WindowMode as Saved};
    use moho_input::bindings::ActionBindings;
    use moho_ui_shell::{EngineSetting, MenuItem};
    use winit::event::DeviceEvent;

    use crate::game::test_fixtures::{game_with_a_moving_enemy, press_down_to};

    use crate::game::*;
    use crate::input::build_action_map;

    const SIZE: [f32; 2] = [1280.0, 720.0];
    const PAUSE: [&str; 5] = ["Resume", "Save", "Settings", "Quit", "Level"];

    /// Records the engine's quality calls; the draw calls do nothing.
    #[derive(Default)]
    struct QualityRenderer {
        shadow: Vec<u8>,
        /// Highest shadow level the fake GPU can allocate; `None` allows every level.
        shadow_cap: Option<u8>,
        ssao: Vec<u8>,
    }

    impl RendererBackend for QualityRenderer {
        fn resize(&mut self, _width: u32, _height: u32) {}
        fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
            0
        }
        fn register_indexed_mesh(
            &mut self,
            _vertices: &[[f32; 3]],
            _normals: &[[f32; 3]],
            _ao: &[f32],
            _geometry_type: &[u32],
            _light_level: &[f32],
            _block_light_rgb: &[[f32; 3]],
            _sky_exposed: &[f32],
            _material: &[u32],
            _indices: &[u32],
        ) -> u32 {
            0
        }
        fn unregister_mesh(&mut self, _mesh: u32) {}
        fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
            Ok(())
        }
        fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
        fn submit_frame(&mut self) {}
        fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
        fn update_lighting(&mut self, _lighting: LightingGpu) {}
        fn add_point_light(&mut self, _p: Vec3, _c: Vec3, _intensity: f32, _range: f32) -> u32 {
            0
        }
        fn remove_light(&mut self, _id: u32) -> bool {
            true
        }
        fn set_light_position(&mut self, _id: u32, _position: Vec3) {}
        fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
        fn set_shadow_quality(&mut self, quality: u8) -> u8 {
            self.shadow.push(quality);
            self.shadow_cap.map_or(quality, |cap| quality.min(cap))
        }
        fn set_ssao_quality(&mut self, quality: u8) {
            self.ssao.push(quality);
        }
    }

    #[derive(Debug, PartialEq)]
    struct Requests {
        paused: Option<bool>,
        window_mode: Option<WindowMode>,
        window_size: Option<(u32, u32)>,
    }

    fn run_frame(game: &mut SearchlightGame, renderer: &mut QualityRenderer) -> Requests {
        let clock = GameClock::default();
        let backend: &mut dyn RendererBackend = renderer;
        let mut ctx = FrameContext::new(Duration::from_millis(16), &clock, Some(backend), None);
        game.frame(&mut ctx, 0.5);
        Requests {
            paused: ctx.requested_paused(),
            window_mode: ctx.requested_window_mode(),
            window_size: ctx.requested_window_size(),
        }
    }

    fn settings_file(dir: &tempfile::TempDir) -> PathBuf {
        dir.path().join("searchlight.ini")
    }

    fn with_prefs(game: SearchlightGame, prefs: Prefs, path: &Path) -> SearchlightGame {
        game.with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
    }

    fn main_menu_game(prefs: Prefs, path: &Path) -> SearchlightGame {
        with_prefs(game_with_a_moving_enemy().with_main_menu(), prefs, path)
    }

    fn playing_game(prefs: Prefs, path: &Path) -> SearchlightGame {
        with_prefs(game_with_a_moving_enemy(), prefs, path)
    }

    fn game_prefs(game: &SearchlightGame) -> &Prefs {
        game.debug_settings
            .as_ref()
            .expect("the game holds debug settings")
            .prefs()
    }

    fn saved(path: &Path) -> Prefs {
        assert!(path.exists(), "nothing was saved to {}", path.display());
        let (prefs, warnings) = Prefs::load_from(path);
        assert_eq!(warnings, vec![]);
        prefs
    }

    fn press_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
        for &key in keys {
            game.route_input(ctx, Input::Key(key), true, false);
            game.route_input(ctx, Input::Key(key), false, false);
        }
    }

    fn back_button() -> MenuItem<MenuAction> {
        MenuItem::Button {
            label: "Back".to_owned(),
            action: MenuAction::Back,
            greyed: false,
        }
    }

    fn focus_item(game: &SearchlightGame, item: &MenuItem<MenuAction>) {
        let mut shell = game.stage.shell();
        let menu = shell.menu_mut();
        let screen = menu.top().expect("a menu screen is open");
        let row = screen
            .items
            .iter()
            .position(|candidate| candidate == item)
            .expect("the screen lists the item");
        let first = moho_ui_shell::menu::layout(screen, SIZE)[0];
        let centre = [
            (first.min[0] + first.max[0]) / 2.0,
            (first.min[1] + first.max[1]) / 2.0,
        ];
        // The sixteen-row Settings screen scrolls at this window size, so a row below the fold
        // has no point to hover: go to the first row, then step down to `row`.
        menu.scroll(-1000.0, centre, SIZE);
        menu.hover(centre, SIZE);
        for _ in 0..row {
            menu.on_key(Input::Key(Key::ArrowDown), true, false);
        }
    }

    fn change(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        setting: EngineSetting,
        keys: &[Key],
    ) {
        show_page_of(game, ctx, setting);
        focus_item(game, &MenuItem::Setting(setting));
        press_keys(game, ctx, keys);
    }

    /// Opens the Settings page `setting` is on, going back to the categories first when another
    /// page is open; that page's unapplied changes are discarded.
    fn show_page_of(
        game: &mut SearchlightGame,
        ctx: &mut EventContext<'_>,
        setting: EngineSetting,
    ) {
        let page = crate::menu::page_of(setting);
        if title(game).as_deref() == Some(page.label()) {
            return;
        }
        if title(game).as_deref() != Some("Settings") {
            click_back(game, ctx);
        }
        focus_item(
            game,
            &MenuItem::Button {
                label: page.label().to_owned(),
                action: MenuAction::Page(page),
                greyed: false,
            },
        );
        press_keys(game, ctx, &[Key::Enter]);
        assert_eq!(title(game).as_deref(), Some(page.label()));
    }

    fn click_apply(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        focus_item(game, &MenuItem::Apply);
        press_keys(game, ctx, &[Key::Enter]);
    }

    fn click_back(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        focus_item(game, &back_button());
        press_keys(game, ctx, &[Key::Enter]);
    }

    /// Opens Settings from the main menu.
    fn open_settings_from_main_menu(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
        press_down_to(game, ctx, MenuAction::Settings);
        press_keys(game, ctx, &[Key::Enter]);
        assert_eq!(title(game).as_deref(), Some("Settings"));
    }

    fn title(game: &SearchlightGame) -> Option<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen.title.clone()
    }

    fn labels(game: &SearchlightGame) -> Vec<String> {
        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("a menu screen is open");
        screen
            .items
            .iter()
            .filter_map(|item| match item {
                MenuItem::Button { label, .. } => Some(label.clone()),
                MenuItem::Setting(_)
                | MenuItem::Apply
                | MenuItem::Control { .. }
                | MenuItem::Details { .. }
                | MenuItem::GameSlider(_)
                | MenuItem::GameChoice(_) => None,
            })
            .collect()
    }

    /// The look one mouse movement turns the game's input map into, leaving the map as it was.
    fn look_of(map: &mut ActionMap<SearchlightAction>) -> (f32, f32) {
        map.reset_look();
        map.mouse_motion(40.0, 25.0);
        map.sample_frame(Duration::from_millis(16));
        let look = map.pending_look();
        map.reset_look();
        look
    }

    fn reference_map(prefs: &Prefs) -> ActionMap<SearchlightAction> {
        let (bindings, _) = ActionBindings::load(&BTreeMap::new());
        build_action_map(bindings, prefs)
    }

    #[test]
    fn settings_shows_the_saved_sensitivity() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = main_menu_game(
            Prefs::default().with_mouse_sensitivity(2.5),
            &settings_file(&dir),
        );
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);

        open_settings_from_main_menu(&mut game, &mut ctx);
        show_page_of(&mut game, &mut ctx, EngineSetting::MouseSensitivity);

        let mut shell = game.stage.shell();
        let screen = shell.menu_mut().top().expect("Mouse is open");
        let expected = vec![
            MenuItem::Setting(EngineSetting::MouseSensitivity),
            MenuItem::Setting(EngineSetting::MouseSmoothing),
            MenuItem::Setting(EngineSetting::InvertMouseY),
            MenuItem::Apply,
            back_button(),
        ];
        assert_eq!(
            screen.items, expected,
            "the three mouse rows, Apply and Back"
        );
        assert_eq!(screen.back, Some(MenuAction::Back));
        assert_eq!(
            screen.settings.map(|settings| settings.mouse_sensitivity),
            Some(2.5)
        );
    }

    #[test]
    fn a_shadow_quality_the_gpu_cannot_allocate_is_saved_at_the_level_it_fell_back_to() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(4);
        let mut game = main_menu_game(prefs, &path);
        let mut renderer = QualityRenderer {
            shadow_cap: Some(2),
            ..QualityRenderer::default()
        };

        run_frame(&mut game, &mut renderer);

        assert_eq!(renderer.shadow, vec![4]);
        assert_eq!(game_prefs(&game).shadow_quality(), 2);
        assert_eq!(
            saved(&path).shadow_quality(),
            2,
            "the next start asks for 2"
        );
    }

    #[test]
    fn a_shadow_quality_the_gpu_allocates_is_not_saved_again() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(4);
        let mut game = main_menu_game(prefs, &path);

        run_frame(&mut game, &mut QualityRenderer::default());

        assert!(!path.exists(), "nothing changed, so nothing was written");
    }

    #[test]
    fn a_change_before_apply_leaves_prefs_and_audio_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let mut renderer = QualityRenderer::default();
        run_frame(&mut game, &mut renderer);
        let launch = (renderer.shadow.clone(), renderer.ssao.clone());
        let look_before = look_of(&mut game.input);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);

        change(
            &mut game,
            &mut ctx,
            EngineSetting::MusicVolume,
            &[Key::ArrowRight, Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::ShadowQuality,
            &[Key::ArrowLeft],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::WindowMode,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::InvertMouseY,
            &[Key::Enter],
        );
        let requests = run_frame(&mut game, &mut renderer);

        let prefs = game_prefs(&game);
        assert_eq!(prefs.music_volume(), 6.0);
        assert_eq!(prefs.shadow_quality(), 3);
        assert_eq!(prefs.window_mode(), Saved::Windowed);
        assert!(!prefs.invert_mouse_y());
        assert!(!path.exists(), "an unapplied change was saved");
        assert_eq!((renderer.shadow, renderer.ssao), launch);
        assert_eq!(requests.window_mode, None);
        assert_eq!(requests.window_size, None);
        assert_eq!(look_of(&mut game.input), look_before);
    }

    #[test]
    fn apply_sets_the_look_from_the_applied_values() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = main_menu_game(Prefs::default(), &settings_file(&dir));
        let look_before = look_of(&mut game.input);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);
        let mut applied = Prefs::default();
        *applied.mouse_sensitivity_mut() = 10.0;
        *applied.invert_mouse_y_mut() = true;

        change(
            &mut game,
            &mut ctx,
            EngineSetting::MouseSensitivity,
            &[Key::ArrowRight; 80],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::InvertMouseY,
            &[Key::Enter],
        );
        click_apply(&mut game, &mut ctx);

        let look = look_of(&mut game.input);
        assert_ne!(look, look_before, "the look did not change");
        assert_eq!(look, look_of(&mut reference_map(&applied)));
    }

    #[test]
    fn saved_settings_apply_on_the_first_frame() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::default();
        prefs.set_shadow_quality(1);
        prefs.set_ssao_quality(2);
        prefs.set_window_resolution(1280, 720);
        let mut game = main_menu_game(prefs, &settings_file(&dir));
        let mut unconfigured = game_with_a_moving_enemy().with_main_menu();
        let mut renderer = QualityRenderer::default();
        let mut bare_renderer = QualityRenderer::default();

        let first = run_frame(&mut game, &mut renderer);
        let after_first = (renderer.shadow.clone(), renderer.ssao.clone());
        let second = run_frame(&mut game, &mut renderer);
        run_frame(&mut unconfigured, &mut bare_renderer);

        assert_eq!(after_first, (vec![1], vec![2]));
        assert_eq!(first.window_size, Some((1280, 720)));
        assert_eq!((renderer.shadow, renderer.ssao), after_first);
        assert_eq!(second.window_size, None, "the launch settings apply once");
        assert_eq!(second.window_mode, None);
        assert!(
            bare_renderer.shadow.is_empty(),
            "no saved settings, no apply"
        );
    }

    /// How many streaks the game's scene lets live, found by asking for more than any cap.
    fn effects_cap(game: &mut SearchlightGame) -> usize {
        let effects = game.stage.scene.effects_mut();
        for _ in 0..300 {
            effects.begin_streak(moho_renderer::StreakStyle::new(1.0, 0.1, 0));
        }
        effects.live()
    }

    #[test]
    fn the_saved_effects_quality_applies_on_the_first_frame() {
        for (quality, cap) in [(0, 0), (1, 32)] {
            let dir = tempfile::tempdir().unwrap();
            let mut prefs = Prefs::default();
            prefs.set_effects_quality(quality);
            let mut game = main_menu_game(prefs, &settings_file(&dir));
            let mut renderer = QualityRenderer::default();

            run_frame(&mut game, &mut renderer);

            assert_eq!(effects_cap(&mut game), cap, "saved quality {quality}");
        }
    }

    #[test]
    fn applying_settings_caps_the_scenes_effects() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = main_menu_game(Prefs::default(), &settings_file(&dir));
        let mut renderer = QualityRenderer::default();
        run_frame(&mut game, &mut renderer);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);
        change(
            &mut game,
            &mut ctx,
            EngineSetting::EffectsQuality,
            &[Key::ArrowLeft, Key::ArrowLeft],
        );
        click_apply(&mut game, &mut ctx);
        let untouched_dir = tempfile::tempdir().unwrap();
        let mut untouched = main_menu_game(Prefs::default(), &settings_file(&untouched_dir));
        run_frame(&mut untouched, &mut QualityRenderer::default());
        let default_cap = effects_cap(&mut untouched);

        run_frame(&mut game, &mut renderer);

        assert_ne!(default_cap, 32, "the default cap is not the applied one");
        assert_eq!(game_prefs(&game).effects_quality(), 1);
        assert_eq!(effects_cap(&mut game), 32);
    }

    #[test]
    fn an_applied_change_reaches_the_renderer_and_window_on_the_next_frame() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let mut renderer = QualityRenderer::default();
        run_frame(&mut game, &mut renderer);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);

        change(
            &mut game,
            &mut ctx,
            EngineSetting::ShadowQuality,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::SsaoQuality,
            &[Key::ArrowLeft],
        );
        let before_apply = renderer.shadow.len();
        click_apply(&mut game, &mut ctx);
        change(
            &mut game,
            &mut ctx,
            EngineSetting::WindowMode,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::Resolution,
            &[Key::ArrowRight],
        );
        click_apply(&mut game, &mut ctx);
        let applied = run_frame(&mut game, &mut renderer);
        let after = run_frame(&mut game, &mut renderer);

        assert_eq!(before_apply, 1, "only the launch settings so far");
        assert_eq!(renderer.shadow, vec![3, 4]);
        assert_eq!(renderer.ssao, vec![3, 2]);
        assert_eq!(applied.window_mode, Some(WindowMode::Borderless));
        assert_eq!(applied.window_size, Some((2560, 1440)));
        assert_eq!(after.window_size, None, "an applied value is taken once");
        let reloaded = saved(&path);
        assert_eq!(reloaded.shadow_quality(), 4);
        assert_eq!(reloaded.ssao_quality(), 2);
        assert_eq!(reloaded.window_mode(), Saved::Borderless);
        assert_eq!(reloaded.window_resolution(), (2560, 1440));
    }

    #[test]
    fn back_after_changing_window_mode_keeps_prefs_and_reopens_with_the_old_value() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        open_settings_from_main_menu(&mut game, &mut ctx);
        change(
            &mut game,
            &mut ctx,
            EngineSetting::WindowMode,
            &[Key::ArrowRight],
        );
        change(
            &mut game,
            &mut ctx,
            EngineSetting::ShadowQuality,
            &[Key::ArrowLeft],
        );

        click_back(&mut game, &mut ctx);
        click_back(&mut game, &mut ctx);
        let after_back = (title(&game), game_prefs(&game).window_mode());
        let saved_by_back = path.exists();
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        show_page_of(&mut game, &mut ctx, EngineSetting::ShadowQuality);
        let reopened = {
            let mut shell = game.stage.shell();
            shell.menu_mut().top().and_then(|screen| screen.settings)
        };
        change(
            &mut game,
            &mut ctx,
            EngineSetting::SsaoQuality,
            &[Key::ArrowLeft],
        );
        click_apply(&mut game, &mut ctx);

        assert_eq!(after_back, (None, Saved::Windowed));
        assert!(!saved_by_back, "Back saved the discarded change");
        let reopened = reopened.expect("Settings reopened with its values");
        assert_eq!(reopened.window_mode, Saved::Windowed);
        assert_eq!(reopened.shadow_quality, 3);
        let applied = saved(&path);
        assert_eq!(applied.window_mode(), Saved::Windowed, "Apply after Back");
        assert_eq!(applied.shadow_quality(), 3);
    }

    #[test]
    fn apply_and_back_from_pause_settings_leave_the_game_paused() {
        let dir = tempfile::tempdir().unwrap();
        let mut game = playing_game(Prefs::default(), &settings_file(&dir));
        let mut renderer = QualityRenderer::default();
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        press_keys(&mut game, &mut ctx, &[Key::Escape]);
        assert_eq!(game.screen, Screen::Paused);
        press_down_to(&mut game, &mut ctx, MenuAction::Settings);
        press_keys(&mut game, &mut ctx, &[Key::Enter]);
        assert_eq!(title(&game).as_deref(), Some("Settings"));
        let world = (game.sim().player(), game.sim().enemy_state(0));

        change(
            &mut game,
            &mut ctx,
            EngineSetting::SoundEffectVolume,
            &[Key::ArrowLeft],
        );
        click_apply(&mut game, &mut ctx);
        let after_apply = (game.screen, title(&game));
        game.event(
            &mut ctx,
            Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) }),
        );
        let paused_by_event = ctx.requested_paused();
        let applied_frame = run_frame(&mut game, &mut renderer);
        click_back(&mut game, &mut ctx);
        click_back(&mut game, &mut ctx);
        let after_back = (game.screen, labels(&game));
        let back_frame = run_frame(&mut game, &mut renderer);

        assert_eq!(after_apply, (Screen::Paused, Some("Audio".to_owned())));
        assert_eq!(paused_by_event, Some(true));
        assert_eq!(applied_frame.paused, Some(true));
        assert_eq!(
            after_back,
            (Screen::Paused, PAUSE.map(String::from).to_vec())
        );
        assert_eq!(back_frame.paused, Some(true));
        assert_eq!((game.sim().player(), game.sim().enemy_state(0)), world);
    }

    #[test]
    fn a_console_debug_value_survives_a_settings_apply() {
        let dir = tempfile::tempdir().unwrap();
        let path = settings_file(&dir);
        let mut game = main_menu_game(Prefs::default(), &path);
        let clock = GameClock::default();
        let mut ctx = EventContext::new(&clock, None, None);
        game.stage.shell().console_mut().submit("tgm 1");
        game.command();
        open_settings_from_main_menu(&mut game, &mut ctx);

        change(
            &mut game,
            &mut ctx,
            EngineSetting::SoundEffectVolume,
            &[Key::ArrowRight, Key::ArrowRight],
        );
        click_apply(&mut game, &mut ctx);
        let after_apply = saved(&path);
        game.stage.shell().console_mut().submit("tgm");
        game.command();
        let after_console = saved(&path);

        assert_eq!(after_apply.sound_effect_volume(), 9.0);
        assert_eq!(after_apply.debug_value("god_mode"), Some("1"));
        assert_eq!(after_console.sound_effect_volume(), 9.0);
        assert_eq!(after_console.debug_value("god_mode"), Some("0"));
    }
}
