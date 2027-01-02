//! Builders shared by more than one module's tests.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use glam::Vec3;
use moho_app::{GameClock, HeadlessLoop, LoopConfig};
use moho_core::prefs::Prefs;
use moho_input::bindings::ActionBindings;
use winit::event::DeviceEvent;

use super::hud_draw::{
    LOAD_ICON_OFFSET, STANCE_MARKER_OFFSET, STRIP_SIZE, load_icon_color, stance_marker,
};
use super::*;
use crate::controls::label;
use crate::menu::MenuAction;
use crate::sim::Feedback;
use crate::test_support::{
    arena_with, arena_with_controls, mag, press, rifle_from, test_config, wave_tuning,
};
use moho_ui_shell::ListId;
use moho_ui_shell::{MenuEvent, MenuItem};

pub(super) fn game() -> SearchlightGame {
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![]),
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

pub(super) fn arena_config() -> crate::sim::SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    crate::test_support::set_eye_above_centre(&mut config, 0.72);
    config.enemy.damage = 100;
    config.enemy.reaction_ticks = 30;
    config
}

pub(super) fn arena_arena() -> Arc<crate::arena::Arena> {
    arena_with(
        &[],
        Vec3::ZERO,
        &[Vec3::new(0.0, 0.0, 10.0)],
        &[Vec3::new(0.0, 0.0, 6.0)],
    )
}

pub(super) fn tick_with(
    game: &mut SearchlightGame,
    clock: &mut GameClock,
    command: &SearchlightCommand,
) {
    let mut ctx = TickContext {
        tick: 0,
        tick_length: Duration::from_secs_f32(1.0 / 60.0),
        clock,
    };
    game.tick(&mut ctx, &(*command).into());
}

pub(super) const BACKTICK: Input = Input::Key(Key::Backtick);

pub(super) const TICK: Duration = Duration::from_millis(16);

pub(super) fn open_the_console(game: &mut SearchlightGame, clock: &GameClock) {
    let mut ctx = EventContext::new(clock, None, None);
    let routing = game.route_input(&mut ctx, BACKTICK, true, false);
    assert_eq!(routing, Routing::Opened);
}

/// A game whose enemy is walking toward the player, so every sim tick moves it.
pub(super) fn game_with_a_moving_enemy() -> SearchlightGame {
    let mode = ArenaMode::new(arena_arena(), arena_config(), wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

/// Keeps the unshadowed instances of the last frame, which is where the engine draws streaks.
#[derive(Default)]
pub(super) struct TracerRenderer {
    pub(super) tracers: Vec<InstanceGpu>,
}

impl RendererBackend for TracerRenderer {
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
        self.tracers.clear();
        Ok(())
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
    fn enqueue_unshadowed_draw(&mut self, _mesh: u32, instances: &[InstanceGpu]) {
        self.tracers.extend_from_slice(instances);
    }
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
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
}

/// A game on a floor with `boxes` on it, the player at the origin facing +Z, and no waves.
pub(super) fn tracer_game(
    boxes: &[(Vec3, Vec3)],
    config: crate::sim::SimConfig,
) -> SearchlightGame {
    let mode = ArenaMode::without_waves(arena_with(boxes, Vec3::ZERO, &[], &[]), config);
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

pub(super) fn tracer_config() -> crate::sim::SimConfig {
    test_config(rifle_from(mag(30, 30)), vec![])
}

pub(super) fn pull_command() -> SearchlightCommand {
    SearchlightCommand {
        fire: true,
        ..SearchlightCommand::default()
    }
}

pub(super) fn tracer_frame(game: &mut SearchlightGame, renderer: &mut TracerRenderer, alpha: f32) {
    let clock = GameClock::default();
    let backend: &mut dyn RendererBackend = renderer;
    let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);
    game.frame(&mut ctx, alpha);
}

/// Whether `instance` is a bullet mark: drawn in the stage's mark material, not a tracer's.
/// A fresh stage hands out its materials in the same order as every other.
pub(super) fn is_mark(instance: &InstanceGpu) -> bool {
    instance.material == Stage::new().impact_material
}

pub(super) fn tracers_in(renderer: &TracerRenderer) -> Vec<InstanceGpu> {
    renderer
        .tracers
        .iter()
        .filter(|instance| !is_mark(instance))
        .copied()
        .collect()
}

pub(super) fn live_effects(game: &mut SearchlightGame) -> usize {
    game.stage.scene.effects_mut().live()
}

pub(super) fn column(instance: &InstanceGpu, index: usize) -> Vec3 {
    let [x, y, z, _] = instance.model[index];
    Vec3::new(x, y, z)
}

/// Where the drawn streak's head is: its tail plus its length along its heading.
pub(super) fn tracer_head(instance: &InstanceGpu) -> Vec3 {
    column(instance, 3) + column(instance, 0)
}

/// Where the drawn streak's back end is: its head less its length along its heading.
pub(super) fn tracer_back_end(instance: &InstanceGpu) -> Vec3 {
    tracer_head(instance) - column(instance, 0)
}

pub(super) fn impact_at(point: Vec3, normal: Vec3) -> Feedback {
    Feedback::Impact { point, normal }
}

/// The marks among the last frame's unshadowed instances: those at full size, as
/// [`impact_style`] sets it.
pub(super) fn drawn_marks(renderer: &TracerRenderer) -> Vec<InstanceGpu> {
    renderer
        .tracers
        .iter()
        .filter(|instance| {
            is_mark(instance) && (column(instance, 0).length() - impact_style(0).size).abs() < 1e-3
        })
        .copied()
        .collect()
}

/// Records the engine's renderer settings; the draw calls do nothing.
#[derive(Default)]
pub(super) struct SettingsRenderer {
    pub(super) shadow: Vec<u8>,
    pub(super) ssao: Vec<u8>,
    pub(super) debug_view: Vec<Option<u32>>,
    pub(super) brightness: Vec<f32>,
    pub(super) bloom: Vec<u8>,
    pub(super) mirror: Vec<u8>,
    pub(super) reflections: Vec<u8>,
    pub(super) shadow_distance: Vec<f32>,
    pub(super) auto_exposure: Vec<bool>,
    /// The view matrix of every frame begun.
    pub(super) views: Vec<Mat4>,
    /// The reflective planes each frame enqueued.
    pub(super) planes: Vec<Vec<ReflectivePlane>>,
    /// Each ripple clock the frame set, in seconds.
    pub(super) ripple_clocks: Vec<f32>,
}

impl RendererBackend for SettingsRenderer {
    fn set_ripple_clock(&mut self, seconds: f32) {
        self.ripple_clocks.push(seconds);
    }
    fn enqueue_reflective_planes(&mut self, planes: &[ReflectivePlane]) {
        self.planes.push(planes.to_vec());
    }
    fn set_mirror_quality(&mut self, quality: u8) {
        self.mirror.push(quality);
    }
    fn set_reflection_quality(&mut self, quality: u8) {
        self.reflections.push(quality);
    }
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
    fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
        self.views.push(camera.view);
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
        quality
    }
    fn set_ssao_quality(&mut self, quality: u8) {
        self.ssao.push(quality);
    }
    fn set_debug_view(&mut self, mode: Option<u32>) {
        self.debug_view.push(mode);
    }
    fn set_brightness(&mut self, brightness: f32) {
        self.brightness.push(brightness);
    }
    fn set_bloom_quality(&mut self, quality: u8) {
        self.bloom.push(quality);
    }
    fn set_shadow_distance(&mut self, metres: f32) {
        self.shadow_distance.push(metres);
    }
    fn set_auto_exposure(&mut self, on: bool) {
        self.auto_exposure.push(on);
    }
}

/// The `alpha` the view tests draw with.
pub(super) const ALPHA: f32 = 0.5;

pub(super) fn mouse(game: &mut SearchlightGame, dx: f64, dy: f64) {
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(
        &mut ctx,
        Event::Device(DeviceEvent::MouseMotion { delta: (dx, dy) }),
    );
}

/// Runs one frame and returns the view it drew.
pub(super) fn draw_frame(game: &mut SearchlightGame, renderer: &mut SettingsRenderer) -> Mat4 {
    let clock = GameClock::default();
    let mut ctx = FrameContext::new(TICK, &clock, Some(renderer), None);
    game.frame(&mut ctx, ALPHA);
    *renderer.views.last().expect("a frame began")
}

/// A game whose player stands at the origin facing +Z, with a post at each of `controls`.
pub(super) fn game_with_controls(controls: &[(Vec3, Vec3)]) -> SearchlightGame {
    let mode = ArenaMode::new(
        arena_with_controls(&[], Vec3::ZERO, &[], &[], controls),
        test_config(rifle_from(mag(30, 5)), vec![]),
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

/// What the shell paints after one more frame of `game`, `None` when it paints nothing.
pub(super) fn painted(game: &mut SearchlightGame) -> Option<Vec<UiMesh>> {
    let mut renderer = SettingsRenderer::default();
    draw_frame(game, &mut renderer);
    let frame = game.stage.shell().ui_frame([800, 600]);
    frame.map(|frame| frame.meshes)
}

/// The load icon's screen text in the colour of `icon`.
pub(super) fn load_text(icon: hud::LoadIcon) -> ScreenText {
    ScreenText {
        text: "LOAD".to_owned(),
        anchor: Anchor::BottomLeft,
        offset: LOAD_ICON_OFFSET,
        size: STRIP_SIZE,
        color: load_icon_color(icon),
        clip: None,
    }
}

/// What a fresh shell paints for `texts`, drawn on a twin game's shell so the glyph atlas
/// history matches a game that painted nothing before.
///
/// A living player in play always has a stance marker right after the load icon. When
/// `texts` holds the load icon but no stance marker, the standing one is added after it.
pub(super) fn painted_texts(mut texts: Vec<ScreenText>) -> Option<Vec<UiMesh>> {
    let has_marker = texts.iter().any(|t| t.offset == STANCE_MARKER_OFFSET);
    if let Some(load) = texts.iter().position(|t| t.offset == LOAD_ICON_OFFSET)
        && !has_marker
    {
        texts.insert(load + 1, stance_marker(Stance::Standing));
    }
    let twin = game_with_controls(&[]);
    twin.stage
        .shell()
        .set_texts(texts)
        .expect("valid screen texts");
    let frame = twin.stage.shell().ui_frame([800, 600]);
    frame.map(|frame| frame.meshes)
}

/// A game whose rifle holds an empty magazine and whose three-slot rig holds full ones.
pub(super) fn game_with_a_full_rig() -> SearchlightGame {
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(
            rifle_from(mag(30, 0)),
            vec![mag(30, 30), mag(30, 30), mag(30, 30)],
        ),
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
}

/// Ticks `game` through a whole reload, then draws the frame that sees it finish. The
/// rig is left with slot 0 free and two full magazines; the ejected empty one is in the
/// inventory.
pub(super) fn finish_a_reload(game: &mut SearchlightGame, clock: &mut GameClock) {
    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    tick_with(game, clock, &reload);
    for _ in 0..10 {
        tick_with(game, clock, &SearchlightCommand::default());
    }
    assert_eq!(game.sim().pending_feedback(), [Feedback::ReloadDone]);
    draw_frame(game, &mut SettingsRenderer::default());
}

pub(super) fn idle_ticks(game: &mut SearchlightGame, clock: &mut GameClock, count: u32) {
    for _ in 0..count {
        tick_with(game, clock, &SearchlightCommand::default());
    }
}

/// A game whose rifle holds a magazine of 14 of 30 rounds and a chambered round, reading
/// `readout` with colour coding `colour_coding`.
pub(super) fn game_reading(readout: hud::AmmoReadout, colour_coding: bool) -> SearchlightGame {
    game_reading_with(15, readout, colour_coding)
}

/// [`game_reading`] with a 30-round magazine of `loaded` rounds, one of which is chambered.
pub(super) fn game_reading_with(
    loaded: u32,
    readout: hud::AmmoReadout,
    colour_coding: bool,
) -> SearchlightGame {
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, loaded)), vec![]),
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let rows = GameRows {
        ammo_readout: readout,
        colour_coding,
        ..game.game_rows()
    };
    game.apply_game_rows(rows);
    game
}

/// Ticks `game` through one whole magazine check, so the next can start, and draws the frame
/// that sees it.
pub(super) fn check_the_magazine(game: &mut SearchlightGame, clock: &mut GameClock) {
    let check = SearchlightCommand {
        check: true,
        ..SearchlightCommand::default()
    };
    tick_with(game, clock, &check);
    idle_ticks(game, clock, crate::test_support::TEST_CHECK_TICKS);
    draw_frame(game, &mut SettingsRenderer::default());
}

pub(super) fn type_into_console(game: &SearchlightGame, line: &str) {
    game.stage.shell().console_mut().submit(line);
}

/// Types `line` and runs one `command()`, returning the god mode it carries.
pub(super) fn tgm_tick(game: &mut SearchlightGame, line: &str) -> bool {
    type_into_console(game, line);
    game.command().god_mode
}

pub(super) fn settings_in(dir: &tempfile::TempDir) -> (DebugSettings, std::path::PathBuf) {
    let path = dir.path().join("searchlight.ini");
    (DebugSettings::new(Prefs::default(), path.clone()), path)
}

pub(super) fn menu_game() -> SearchlightGame {
    game_with_a_moving_enemy().with_main_menu()
}

pub(super) fn press_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
    for &key in keys {
        game.route_input(ctx, Input::Key(key), true, false);
        game.route_input(ctx, Input::Key(key), false, false);
    }
}

/// The action of the focused row of the top menu screen, read by pressing Enter on the shell
/// directly so the game never answers it; `None` when no screen is open.
pub(super) fn focused(game: &SearchlightGame) -> Option<MenuAction> {
    let mut shell = game.stage.shell();
    shell.route(Input::Key(Key::Enter), true, false);
    shell
        .menu_mut()
        .take_events()
        .into_iter()
        .find_map(|event| match event {
            MenuEvent::Chosen(action) => Some(action),
            MenuEvent::SettingsApplied(_)
            | MenuEvent::GameSettingsApplied(_)
            | MenuEvent::Captured { .. }
            | MenuEvent::DetailsToggled { .. }
            | MenuEvent::Picked { .. }
            | MenuEvent::ModeChosen { .. }
            | MenuEvent::BarChosen { .. }
            | MenuEvent::PromptChosen { .. }
            | MenuEvent::TabChosen { .. }
            | MenuEvent::SelectionChanged { .. }
            | MenuEvent::PressedEmpty { .. }
            | MenuEvent::CarryChanged { .. }
            | MenuEvent::Cleared { .. } => None,
            MenuEvent::MoveRequested { .. } => None,
            MenuEvent::ActionPicked { .. } => None,
        })
}

/// The labels of the top menu screen's rows.
pub(super) fn labels(game: &SearchlightGame) -> Vec<String> {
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

/// The title of the top menu screen.
pub(super) fn title(game: &SearchlightGame) -> Option<String> {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen.title.clone()
}

pub(super) fn motion() -> Event {
    Event::Device(DeviceEvent::MouseMotion { delta: (1.0, 1.0) })
}

pub(super) fn head_bob_level(percent: i32) -> HeadBobLevel {
    HeadBobLevel::new(percent).expect("a percentage on the grid")
}

/// The flat arena with no enemies, on its main menu, so no enemy walks into the player.
pub(super) fn quiet_menu_game() -> SearchlightGame {
    game().with_main_menu()
}

pub(super) fn walk_command() -> SearchlightCommand {
    SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            forward: 1.0,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    }
}

/// Presses Down until the row of `wanted` has the focus on the top menu screen, so a row added
/// or moved later breaks no test that counts presses.
///
/// # Panics
/// If a full turn of the screen's rows never focuses `wanted`.
pub(super) fn press_down_to(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    wanted: MenuAction,
) {
    let rows = game
        .stage
        .shell()
        .menu_mut()
        .top()
        .expect("a menu screen is open")
        .items
        .len();
    for _ in 0..=rows {
        if focused(game) == Some(wanted) {
            return;
        }
        press_keys(game, ctx, &[Key::ArrowDown]);
    }
    panic!("a full turn of {rows} rows never focused {wanted:?}");
}

/// Opens Settings from the main menu.
pub(super) fn open_settings(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    press_down_to(game, ctx, MenuAction::Settings);
    press_keys(game, ctx, &[Key::Enter]);
    assert_eq!(title(game).as_deref(), Some("Settings"));
}

/// Focuses the first row of the top screen that `wanted` picks, scrolling it into view.
pub(super) fn focus_row(
    game: &SearchlightGame,
    what: &str,
    wanted: impl Fn(&MenuItem<MenuAction>) -> bool,
) {
    const SIZE: [f32; 2] = [1280.0, 720.0];
    let mut shell = game.stage.shell();
    let menu = shell.menu_mut();
    let screen = menu.top().expect("a menu screen is open");
    let row = screen
        .items
        .iter()
        .position(wanted)
        .unwrap_or_else(|| panic!("the screen lists no {what} row"));
    let first = moho_ui_shell::menu::layout(screen, SIZE)[0];
    let centre = [
        (first.min[0] + first.max[0]) / 2.0,
        (first.min[1] + first.max[1]) / 2.0,
    ];
    menu.scroll(-1000.0, centre, SIZE);
    menu.hover(centre, SIZE);
    for _ in 0..row {
        menu.on_key(Input::Key(Key::ArrowDown), true, false);
    }
}

pub(super) fn focus_apply(game: &SearchlightGame) {
    focus_row(game, "Apply", |item| matches!(item, MenuItem::Apply));
}

pub(super) fn focus_back(game: &SearchlightGame) {
    focus_row(
        game,
        "Back",
        |item| matches!(item, MenuItem::Button { label, .. } if label == "Back"),
    );
}

/// Opens the Settings page labelled `page` from the categories screen.
pub(super) fn choose_page(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, page: &str) {
    focus_row(
        game,
        page,
        |item| matches!(item, MenuItem::Button { label, .. } if label == page),
    );
    press_keys(game, ctx, &[Key::Enter]);
    assert_eq!(title(game).as_deref(), Some(page));
}

pub(super) fn focus_engine_row(game: &SearchlightGame, setting: moho_ui_shell::EngineSetting) {
    focus_row(game, setting.label(), |item| {
        *item == MenuItem::Setting(setting)
    });
}

/// The engine settings the top screen stages.
pub(super) fn staged_settings(game: &SearchlightGame) -> EngineSettings {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen.settings.expect("the page stages engine settings")
}

pub(super) fn game_with_prefs(prefs: Prefs, path: &std::path::Path) -> SearchlightGame {
    quiet_menu_game().with_debug_settings(DebugSettings::new(prefs, path.to_path_buf()))
}

/// Records the projection of every frame begun; the draw calls do nothing.
#[derive(Default)]
pub(super) struct ProjectionRenderer {
    lenses: Vec<Lens>,
}

impl RendererBackend for ProjectionRenderer {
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
    fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
        self.lenses.push(camera.lens);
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
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
}

/// The vertical field of view, in degrees, the game's next arena frame is drawn with.
pub(super) fn drawn_fov_degrees(game: &mut SearchlightGame) -> f32 {
    let mut renderer = ProjectionRenderer::default();
    game.stage.draw(&mut renderer, (Mat4::IDENTITY, Vec3::ZERO));
    let lens = renderer.lenses.pop().expect("a frame began");
    lens.vertical_fov.to_degrees()
}

pub(super) fn is_button(wanted: &'static str) -> impl Fn(&MenuItem<MenuAction>) -> bool {
    move |item| matches!(item, MenuItem::Button { label, .. } if label == wanted)
}

pub(super) fn is_apply(item: &MenuItem<MenuAction>) -> bool {
    matches!(item, MenuItem::Apply) || is_button("Apply")(item)
}

/// Focuses the first row `wanted` picks on the top screen and presses Enter on it.
pub(super) fn press_item(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    what: &str,
    wanted: impl Fn(&MenuItem<MenuAction>) -> bool,
) {
    focus_row(game, what, wanted);
    press_keys(game, ctx, &[Key::Enter]);
}

/// `game` told it was launched on the first of the shipped levels, the one a plain fixture
/// stands for.
pub(super) fn launched_on_the_default_level(game: SearchlightGame) -> SearchlightGame {
    game.with_level_name(crate::levels::LEVELS[0].name)
}

/// On the level list a main-menu Play opened, picks the level the fixture game was launched on.
pub(super) fn pick_the_default_level(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    let display = crate::levels::LEVELS[0].display;
    press_item(game, ctx, display, is_button(display));
}

pub(super) fn focus_control(game: &SearchlightGame, action: SearchlightAction) {
    focus_row(
        game,
        "control",
        |item| matches!(item, MenuItem::Control { label: shown, .. } if shown == label(action)),
    );
}

pub(super) fn lists_controls(game: &SearchlightGame) -> bool {
    let mut shell = game.stage.shell();
    let screen = shell.menu_mut().top().expect("a menu screen is open");
    screen
        .items
        .iter()
        .any(|item| matches!(item, MenuItem::Control { .. }))
}

/// Opens the Controls page from the Settings screen on top.
pub(super) fn open_controls_from_settings(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    press_item(game, ctx, "Controls", is_button("Controls"));
    assert!(lists_controls(game), "Controls did not open");
}

/// Opens Controls from a game on its main menu.
pub(super) fn open_controls(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    open_settings(game, ctx);
    open_controls_from_settings(game, ctx);
}

/// Starts a capture on `action`'s primary slot and presses `input` for it.
pub(super) fn capture_input(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    action: SearchlightAction,
    input: Input,
) {
    focus_control(game, action);
    press_keys(game, ctx, &[Key::Enter]);
    game.route_input(ctx, input, true, false);
    game.route_input(ctx, input, false, false);
}

/// Presses and releases `input` in play; returns the commands of the tick after the press and
/// of the tick after the release.
pub(super) fn tap(
    game: &mut SearchlightGame,
    ctx: &mut EventContext<'_>,
    input: Input,
) -> [SearchlightCommand; 2] {
    game.route_input(ctx, input, true, false);
    let pressed = game.command();
    game.route_input(ctx, input, false, false);
    let released = game.command();
    [pressed.sim, released.sim]
}

pub(super) fn reloads(commands: [SearchlightCommand; 2]) -> bool {
    commands.iter().any(|command| command.reload)
}

pub(super) const KEY_R: Input = Input::Key(Key::R);

pub(super) const KEY_T: Input = Input::Key(Key::T);

pub(super) const TAB: Input = Input::Key(Key::Tab);

pub(super) fn hold_aim(game: &mut SearchlightGame) {
    press(game.input_mut(), SearchlightAction::Aim);
}

/// Runs one frame and returns the vertical field of view, in degrees, it drew with.
pub(super) fn drawn_play_fov(game: &mut SearchlightGame, renderer: &mut ProjectionRenderer) -> f32 {
    let clock = GameClock::default();
    let mut ctx = FrameContext::new(TICK, &clock, Some(renderer), None);
    game.frame(&mut ctx, ALPHA);
    let lens = *renderer.lenses.last().expect("a frame began");
    lens.vertical_fov.to_degrees()
}

/// A game whose one enemy lies dead 1.5 m ahead of the player carrying one magazine, the
/// view tilted onto it and the use key not yet pressed.
pub(super) fn game_beside_a_body() -> (SearchlightGame, GameClock) {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    config.enemy_remains = Remains {
        carried: vec![Item::Magazine(mag(30, 30))],
        ..Remains::default()
    };
    let body_at = Vec3::new(0.0, 0.0, 1.5);
    let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
    let mode = ArenaMode::new(arena, config, wave_tuning(1));
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    game.mode.sim_mut().kill_enemy(0);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
    let look = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            pitch_delta: -pitch,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &look);
    game.mode.drain_feedback();
    (game, clock)
}

/// Presses use on the body of [`game_beside_a_body`] and checks the sim opened it.
pub(super) fn use_the_body(game: &mut SearchlightGame, clock: &mut GameClock) {
    let using = SearchlightCommand {
        use_pressed: true,
        ..SearchlightCommand::default()
    };
    tick_with(game, clock, &using);
    assert_eq!(game.sim().looting(), Some(0), "the body never opened");
}

/// Where `list` sits among the lists on top of the screen.
pub(super) fn position_of(game: &SearchlightGame, list: ListId) -> usize {
    let mut shell = game.stage.shell();
    let lists = shell.menu_mut().top_lists().expect("the inventory is open");
    lists
        .lists
        .iter()
        .position(|candidate| candidate.id == list)
        .expect("the list is on the screen")
}

/// A game whose player carries `kg` of ballast against 30 kg of capacity, ticked once.
pub(super) fn game_carrying(kg: f32) -> SearchlightGame {
    let config = crate::test_support::carrying(test_config(rifle_from(mag(30, 5)), vec![]), kg);
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    game
}

/// One text the shell painted: what it says and the rectangle it covers, in points.
pub(super) struct PaintedText {
    pub(super) text: String,
    pub(super) rect: egui::Rect,
}

pub(super) fn collect_text(shape: &egui::Shape, out: &mut Vec<PaintedText>) {
    match shape {
        egui::Shape::Text(text) => out.push(PaintedText {
            text: text.galley.job.text.clone(),
            rect: text.galley.rect.translate(text.pos.to_vec2()),
        }),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_text(shape, out)),
        _ => {}
    }
}

/// Draws a frame of `game`, paints the shell on a window `size` points across and returns
/// every text on it.
pub(super) fn texts_painted_at(game: &mut SearchlightGame, size: [f32; 2]) -> Vec<PaintedText> {
    let mut renderer = SettingsRenderer::default();
    draw_frame(game, &mut renderer);
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        )),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| game.stage.shell().paint(ui.ctx()));
    let mut texts = Vec::new();
    for clipped in &output.shapes {
        collect_text(&clipped.shape, &mut texts);
    }
    output.textures_delta.clear();
    texts
}

pub(super) fn text_named<'a>(texts: &'a [PaintedText], text: &str) -> &'a PaintedText {
    texts
        .iter()
        .find(|painted| painted.text == text)
        .unwrap_or_else(|| {
            let shown: Vec<&str> = texts.iter().map(|t| t.text.as_str()).collect();
            panic!("no painted text {text:?} among {shown:?}")
        })
}

pub(super) fn is_painted(texts: &[PaintedText], text: &str) -> bool {
    texts.iter().any(|painted| painted.text == text)
}

/// The titles of the lists on the screen on top, left to right.
pub(super) fn titles_on_top(game: &SearchlightGame) -> Vec<String> {
    let mut shell = game.stage.shell();
    let lists = shell
        .menu_mut()
        .top_lists()
        .expect("a lists screen is open");
    lists
        .lists
        .iter()
        .map(|list| list.header.title.clone())
        .collect()
}

pub(super) fn open_gear_screen(game: &mut SearchlightGame) {
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    assert_eq!(game.screen, Screen::Inventory);
}

/// Tuning where the dead enemy carries one `loot` item of `body_kg`, and the player carries
/// `carried_kg` of ballast against 30 kg of capacity.
pub(super) fn weighed_loot_config(body_kg: f32, carried_kg: f32) -> crate::sim::SimConfig {
    use crate::test_support::{named, weighing};

    let mut config =
        crate::test_support::carrying(test_config(rifle_from(mag(30, 30)), vec![]), carried_kg);
    config.enemy_remains = Remains {
        carried: vec![Item::Other(Piece::new(ItemId::new("loot")))],
        ..Remains::default()
    };
    config
        .carry
        .items
        .insert(ItemId::new("loot"), named("loot", weighing(body_kg)));
    config
}

/// A game whose one enemy lies dead 1.5 m ahead, opened, with the loot screen open.
pub(super) fn game_looting(config: crate::sim::SimConfig) -> (SearchlightGame, GameClock) {
    game_looting_waves(config, wave_tuning(1))
}

/// Like [`game_looting`], on the waves `tuning` sets, which pick the dead enemy's grade.
pub(super) fn game_looting_waves(
    mut config: crate::sim::SimConfig,
    tuning: crate::wave::WaveTuning,
) -> (SearchlightGame, GameClock) {
    config.enemy.sight_range = 0.5;
    config.enemy.patrol_speed = 0.0;
    let body_at = Vec3::new(0.0, 0.0, 1.5);
    let arena = arena_with(&[], Vec3::ZERO, &[body_at], &[Vec3::new(0.0, 0.0, 10.0)]);
    let mode = ArenaMode::new(arena, config, tuning);
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    game.mode.sim_mut().kill_enemy(0);
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let pitch = (game.sim().eye_height() - 0.3).atan2(body_at.z);
    let look = SearchlightCommand {
        movement: moho_physics::CharacterCommand {
            pitch_delta: -pitch,
            ..moho_physics::CharacterCommand::default()
        },
        ..SearchlightCommand::default()
    };
    tick_with(&mut game, &mut clock, &look);
    use_the_body(&mut game, &mut clock);
    HeadlessLoop::new(LoopConfig::new(60)).advance(&mut game, Duration::ZERO);
    assert_eq!(game.screen, Screen::Inventory);
    (game, clock)
}

pub(super) fn tap_keys(game: &mut SearchlightGame, ctx: &mut EventContext<'_>, keys: &[Key]) {
    for &key in keys {
        game.route_input(ctx, Input::Key(key), true, false);
        game.route_input(ctx, Input::Key(key), false, false);
    }
}

/// Opens the action list of the selected item as the game will with a key of its own, then
/// presses `keys` on it. The selection follows the focus once an arrow has been pressed; with
/// nothing selected yet, Right and Left select the focused row again and leave the focus where
/// it was.
pub(super) fn open_the_selected_list_and_press(game: &mut SearchlightGame, keys: &[Key]) {
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    if game.selected.is_none() {
        tap_keys(game, &mut ctx, &[Key::ArrowRight, Key::ArrowLeft]);
    }
    let selected = game
        .selected
        .clone()
        .expect("an arrow key selects the focused row");
    assert!(
        game.stage.shell().menu_mut().open_actions(&selected),
        "the selected item has an action list to open"
    );
    tap_keys(game, &mut ctx, keys);
}

/// A game on the gear screen carrying `inventory`, knowing the test rounds, with the focus on
/// the inventory list's first row.
pub(super) fn gear_screen_carrying(inventory: Vec<Item>) -> (SearchlightGame, GameClock) {
    use crate::inventory::INVENTORY;
    use crate::test_support::with_round_defs;

    let mut config = with_round_defs(test_config(rifle_from(mag(30, 30)), vec![]));
    config.loadout = config.loadout.with_inventory(inventory);
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.route_input(&mut ctx, TAB, true, false);
    game.route_input(&mut ctx, TAB, false, false);
    assert_eq!(game.screen, Screen::Inventory);
    let inventory_at = position_of(&game, INVENTORY);
    tap_keys(&mut game, &mut ctx, &vec![Key::ArrowRight; inventory_at]);
    (game, clock)
}

/// A gear-screen config whose rig has `slots` free rifle-well slots and whose inventory holds
/// `inventory`.
pub(super) fn config_with_free_slots(slots: u32, inventory: Vec<Item>) -> crate::sim::SimConfig {
    let mut config = test_config(rifle_from(mag(30, 30)), vec![]);
    config.loadout = searchlight_rules::Loadout::new(
        rifle_from(mag(30, 30)),
        searchlight_rules::Rig::new(
            searchlight_rules::ItemId::new("test_rig"),
            &crate::test_support::rig_spec(slots),
        ),
    )
    .with_inventory(inventory);
    config
}

/// A submachine gun of item `test_smg`, a long gun, with a full 30-round magazine.
pub(super) fn a_submachine_gun() -> searchlight_rules::Firearm {
    use searchlight_rules::prelude::*;

    let spec = MagazineSpec {
        well: MagazineWell::new("smg"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 30,
    };
    let magazine = Magazine::filled(
        ItemId::new("smg_mag"),
        &spec,
        &ItemId::new("test_round"),
        30,
    )
    .expect("the rounds fit the magazine");
    Firearm::loaded(MagazineWell::new("smg"), magazine)
        .expect("the magazine is of the gun's well")
        .with_item(ItemId::new("test_smg"))
}

/// `config` knowing the item `test_smg` as a long gun of its own well.
pub(super) fn knowing_the_submachine_gun(
    mut config: crate::sim::SimConfig,
) -> crate::sim::SimConfig {
    use crate::test_support::{named, weighing};
    use searchlight_rules::prelude::*;

    let def = FirearmDef {
        slot: WeaponSlotKind::LongGun,
        draw_ticks: 5,
        one_handed: false,
        well: MagazineWell::new("smg"),
        fire: FireBehaviour::SemiAuto,
        cooldown_ticks: 2,
        remove_ticks: 3,
        seat_ticks: 5,
        charge_ticks: 0,
        check_ticks: crate::test_support::TEST_CHECK_TICKS,
        check_look_at: crate::test_support::test_look_at(),
        muzzle_velocity_factor: VelocityFactor::default(),
        muzzle: MuzzleOffset::new(0.0, 0.0, 0.5).expect("a muzzle in range"),
    };
    let item = ItemDef {
        class: ItemClass::Weapon,
        kind: ItemKind::Weapon(def.clone()),
        ..named("Submachine gun", weighing(0.0))
    };
    config.carry.items.insert(ItemId::new("test_smg"), item);
    config
        .carry
        .items
        .insert(ItemId::new("smg_mag"), named("SMG magazine", weighing(0.0)));
    config.weapons.insert(ItemId::new("test_smg"), def);
    config
}

/// One skinned draw a frame made: where the body stands and its joint palette.
pub(super) struct HeldSkinned {
    pub(super) palette: Vec<[[f32; 4]; 3]>,
    pub(super) instance: InstanceGpu,
}

/// Keeps what the last frame drew: its camera, the skinned draws and the plain placements.
#[derive(Default)]
pub(super) struct HeldRenderer {
    next_handle: u32,
    skins: BTreeSet<u32>,
    pub(super) camera: Option<(Mat4, Mat4, Vec3)>,
    pub(super) skinned: Vec<HeldSkinned>,
    pub(super) placed: Vec<InstanceGpu>,
    /// The unshadowed instances, where the engine draws streaks and marks.
    pub(super) tracers: Vec<InstanceGpu>,
}

impl RendererBackend for HeldRenderer {
    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        self.next_handle += 1;
        self.next_handle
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
        self.next_handle += 1;
        self.next_handle
    }
    fn register_skin(&mut self, mesh: u32, _joints: &[[u16; 4]], _weights: &[[f32; 4]]) {
        self.skins.insert(mesh);
    }
    fn unregister_mesh(&mut self, _mesh: u32) {}
    fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), moho_renderer::FrameError> {
        self.camera = Some((camera.view, camera.lens.projection(16.0 / 9.0), camera.eye));
        self.skinned.clear();
        self.placed.clear();
        self.tracers.clear();
        Ok(())
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
    fn enqueue_unshadowed_draw(&mut self, _mesh: u32, instances: &[InstanceGpu]) {
        self.tracers.extend_from_slice(instances);
    }
    fn enqueue_textured_draw(&mut self, _mesh: u32, _texture: u32, instances: &[InstanceGpu]) {
        self.placed.extend_from_slice(instances);
    }
    fn enqueue_skinned_draw(
        &mut self,
        mesh: u32,
        _texture: u32,
        palette: &[[[f32; 4]; 3]],
        instance: InstanceGpu,
    ) {
        assert!(
            self.skins.contains(&mesh),
            "a skinned draw of an unskinned mesh"
        );
        self.skinned.push(HeldSkinned {
            palette: palette.to_vec(),
            instance,
        });
    }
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
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
}

pub(super) fn held_models() -> crate::fp_body::HeldModels {
    let load = |name: &str| {
        Arc::new(
            moho_level::load_model(&crate::assets_root().join(name))
                .unwrap_or_else(|error| panic!("{name}: {error}")),
        )
    };
    crate::fp_body::HeldModels {
        body: load(crate::body::PLAYER_BODY),
        full_body: load(crate::body::BODY),
        rifle: load(crate::body::RIFLE),
        magazine: load(crate::body::MAGAZINE),
    }
}

/// A game on an empty floor, the player at the origin facing +Z holding the rifle.
pub(super) fn held_game() -> (SearchlightGame, crate::fp_body::HeldModels) {
    let models = held_models();
    let mode = ArenaMode::without_waves(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        test_config(rifle_from(mag(30, 5)), vec![]),
    )
    .with_player_body(
        Arc::clone(&models.body),
        crate::test_support::measured_gaits(&models.body),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let game =
        SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_held_body(models.clone());
    (game, models)
}

pub(super) fn held_frame(game: &mut SearchlightGame, renderer: &mut HeldRenderer, alpha: f32) {
    let clock = GameClock::default();
    let backend: &mut dyn RendererBackend = renderer;
    let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);
    game.frame(&mut ctx, alpha);
}

pub(super) fn rows_to_affine(rows: &[[f32; 4]; 3]) -> Affine3A {
    Affine3A::from_cols(
        Vec3::new(rows[0][0], rows[1][0], rows[2][0]).into(),
        Vec3::new(rows[0][1], rows[1][1], rows[2][1]).into(),
        Vec3::new(rows[0][2], rows[1][2], rows[2][2]).into(),
        Vec3::new(rows[0][3], rows[1][3], rows[2][3]).into(),
    )
}

/// Where the body bone `name` stands in the world in the first skinned draw.
pub(super) fn bone_in_world(
    models: &crate::fp_body::HeldModels,
    renderer: &HeldRenderer,
    name: &str,
) -> Affine3A {
    let body = &models.body;
    let draw = renderer
        .skinned
        .first()
        .expect("the body was drawn skinned");
    let node = body
        .nodes()
        .iter()
        .position(|node| node.name.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("the body has no node {name}"));
    let skin = &body.skins()[0];
    let joint = skin
        .joints
        .iter()
        .position(|&joint| joint == node)
        .unwrap_or_else(|| panic!("{name} is not a joint"));
    let root = Affine3A::from_mat4(Mat4::from_cols_array_2d(&draw.instance.model));
    root * rows_to_affine(&draw.palette[joint]) * skin.inverse_binds[joint].inverse()
}
