//! The prototype as a [`moho_app::Game`]: samples input, ticks the sim, and turns its
//! feedback into sound, a title status line, a hit flash and a crosshair.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::num::NonZeroU16;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use glam::{Affine3A, Mat3, Mat4, Quat, Vec3};
use moho_app::{Event, EventContext, FrameContext, Game, InitContext, TickContext, WindowMode};
use moho_audio::AudioSystem;
use moho_input::action_map::{
    ActionFrame, ActionMap, TickPreview, handle_device_event, handle_window_event,
};
use moho_input::bindings::{ActionMode, Input, Modifiers, Trigger};
use moho_input::key::Key;
use moho_physics::{CharacterBody, CharacterState, HitVolume, Orbit, first_person_view, orbit_eye};
use moho_render_api::{
    InstanceGpu, Lens, Marker, MarkerId, MarkerStyle, MaterialGpu, MaterialKey, ReflectivePlane,
    ReflectivePlaneId, RenderMaterial, Renderable, TextureId, UiFrame, UiFrameSource, UiImage,
    UiMesh, UiRect, UiSampler, UiSource, UiTextureId, UiTextureSet, UiVertex, ViewCamera,
    WorldMesh, WorldMeshId,
};
use moho_renderer::{
    EffectHandle, LightingGpu, MarkStyle, RendererBackend, Scene, StreakStyle, WorldMeshes,
};
use searchlight_rules::prelude::*;
use winit::event::WindowEvent;
use winit::window::{CursorGrabMode, Window};

use moho_core::prefs::Prefs;
use moho_ui_shell::host::input_of;
use moho_ui_shell::{
    Anchor, EngineSettings, ItemLists, ListId, MenuEvent, MenuItem, Routing, RowRef, ScreenText,
    Slot, UiLayers, UiShell, apply_engine_command, apply_engine_settings,
};

use crate::aim::{Magnification, aimed_fov_y, look_scale};
use crate::arena::{box_mesh, control_mesh_id};
use crate::character;
use crate::console_commands::{self, ConsoleCommand, GodModeArg, HeadBobArg, SimpleArg};
use crate::control::ControlAction;
use crate::controls::{Capture, ControlsDraft, label};
use crate::debug_settings::{DebugSettings, GameRows};
use crate::fp_body::{
    Drawn, FramePose, GrabOffset, HeldModels, magazine_place, magazine_transform, rifle_transform,
    view_forward,
};
use crate::head_bob::{Bob, HeadBobLevel};
use crate::hud::Edge;
use crate::input::{
    InventoryCommand, SearchlightAction, SearchlightCommand, build_action_map, look_from,
    look_to_turn, resolve_lean, scale_look,
};
use crate::inventory;
use crate::lean::{lean_offset, rolled_view_matrix};
use crate::levels;
use crate::load_time::LoadTime;
use crate::menu::{
    MenuAction, conflict_screen, controls_rows_with, controls_screen, main_screen, pause_screen,
    settings_categories_screen, settings_page,
};
use crate::menu_feed::{MenuCamera, MenuFeed};
use crate::mode::ArenaMode;
use crate::sim::{
    Feedback, RoundTrace, SearchlightSim, UseTarget, dummy_at, dummy_hit_volumes_of, feet_of,
};
use crate::tag::SurfaceTag;
use crate::tracer::{Join, streak_head};
use crate::tuning::{CHECK_SHOW_TICKS, SHIPPED_BODY, STRIP_FADE_TICKS};
use crate::weapon_panel::{self, PlanLatch};
use crate::{TICK_HZ, hud};

mod audio;
mod console;
mod grounds;
mod hud_draw;
mod inventory_screens;
mod level_switch;
mod low_ready_key;
mod settings;
mod staging;
mod tracers;
mod window;

#[cfg(test)]
mod checkpoint_tests;
#[cfg(test)]
mod drag_load_tests;
#[cfg(test)]
mod ladder_view_tests;
#[cfg(test)]
mod later_build_tests;
#[cfg(test)]
mod level_switch_tests;
#[cfg(test)]
mod low_ready_key_tests;
#[cfg(test)]
mod main_menu_level_tests;
#[cfg(test)]
mod quick_move_tests;
#[cfg(test)]
mod read_checks;
#[cfg(test)]
mod scatter_detail_tests;
#[cfg(test)]
mod scatter_solids_tests;
#[cfg(test)]
mod scatter_tests;
#[cfg(test)]
mod shipped_arena_tests;
#[cfg(test)]
mod staging_tests;
#[cfg(test)]
mod test_fixtures;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod walk_key_tests;
#[cfg(test)]
mod weapon_panel_tests;

use self::audio::CalloutSounds;
use self::grounds::SurfaceMeshes;
use self::hud_draw::Crosshair;
use self::staging::{EnemyRig, HeldStage, Paint, Segment, push_quad};
use self::tracers::impact_style;

/// The screen width in points the UI is laid out for.
const DESIGN_WIDTH: NonZeroU16 = match NonZeroU16::new(1920) {
    Some(width) => width,
    None => panic!("the design width is above zero"),
};
/// The screen height in points the UI is laid out for.
const DESIGN_HEIGHT: NonZeroU16 = match NonZeroU16::new(1080) {
    Some(height) => height,
    None => panic!("the design height is above zero"),
};

/// The window title before any status line is appended.
pub const WINDOW_TITLE: &str = "Searchlight";
/// The vertical field of view before a saved one is applied.
const FOV_DEGREES: f32 = 75.0;

/// Everything drawn or heard; the sim knows nothing of it.
#[derive(Debug)]
struct Stage {
    scene: Scene,
    /// Drawn instead of `scene` behind the main menu of a level without menu cameras.
    backdrop: Scene,
    segments: Vec<Segment>,
    /// The level's textured ground.
    grounds: SurfaceMeshes,
    dummy_material: u32,
    struck_material: u32,
    tracer_material: u32,
    impact_material: u32,
    impact_roll: f32,
    /// The streak drawn for each round, by the sim's round id.
    tracers: BTreeMap<u32, EffectHandle>,
    /// Where each traced round was first seen, by the sim's round id: its launch point.
    launches: BTreeMap<u32, Vec3>,
    /// How each round's streak joins the drawn muzzle to its path, by the sim's round id, fixed
    /// on the round's first drawn frame.
    joins: BTreeMap<u32, Join>,
    /// The traces of the ticks since the last frame, or of the last tick if a frame has drawn
    /// them.
    traces: Vec<RoundTrace>,
    /// Whether a frame has drawn `traces`.
    traces_shown: bool,
    /// The hull and eye the dummies and enemies are drawn from, the sim's own.
    body: CharacterBody,
    dummy_count: usize,
    enemies: Vec<EnemyRig>,
    edge_left: [u32; 4],
    crosshair: Arc<Mutex<Crosshair>>,
    /// Vertical field of view in degrees of every scene drawn.
    fov_degrees: f32,
    shot_sound: Option<PathBuf>,
    callout_sounds: CalloutSounds,
    window: Option<Arc<Window>>,
    status: String,
    /// The display name of the weapon in hand, which a dry click names.
    weapon_name: String,
    title: String,
    shell: Arc<Mutex<UiShell<ConsoleCommand, MenuAction>>>,
    /// Whether the cursor is captured for mouse look.
    cursor_captured: bool,
    /// Hit-volume outlines are in the scene.
    outlines_placed: bool,
    /// The player's body holding the rifle, when the game draws one.
    held: Option<HeldStage>,
    /// Times the cursor was captured, windowed or not, so tests can see it.
    #[cfg(test)]
    cursor_captures: u32,
}

/// How the observer view stands back from the player's eye: 3 m on open ground, never nearer
/// than 0.5 m, and 0.2 m off a wall.
const OBSERVER_ORBIT: Orbit = Orbit {
    distance: 3.0,
    min_distance: 0.5,
    radius: 0.2,
};

/// What the player is looking at: the main menu, or the arena.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Screen {
    MainMenu,
    Playing,
    Paused,
    /// The inventory: takes input like a menu while the loop keeps running.
    Inventory,
    /// The character screen: the player's stats and what contributes to them; takes input like
    /// a menu while the loop keeps running.
    Character,
}

impl Screen {
    /// Whether this is a screen over play that takes input like a menu while the loop keeps
    /// running: the inventory or the character screen.
    fn is_overlay(self) -> bool {
        matches!(self, Self::Inventory | Self::Character)
    }
}

/// The mode the window opens in for a saved `mode`: both fullscreen kinds open borderless.
pub fn start_window_mode(mode: moho_core::prefs::WindowMode) -> WindowMode {
    moho_ui_shell::runtime_window_mode(mode)
}

/// The seed of every level's scatter layout: one layout per level file.
pub const SCATTER_SEED: u64 = 0;

/// The first mesh id of scatter piece parts, clear of the other bases.
pub const SCATTER_MESH_BASE: u64 = 7 << 32;

/// A scatter rule's piece could not be set up.
#[derive(Debug, thiserror::Error)]
#[error("scatter piece `{model}`: {reason}")]
pub struct ScatterSetupError {
    pub model: String,
    pub reason: String,
}

/// Loads the piece `model` of rule `id`'s piece number `piece` from `assets`, uploads each of
/// its meshes as a movable mesh under the ids from `next_mesh` and returns how the layer draws
/// it, and the piece's height: the highest vertex of its parts above the origin.
fn stage_scatter_piece(
    scene: &mut Scene,
    (id, piece, model): (&str, usize, &str),
    assets: &moho_core::assets::AssetRoots,
    next_mesh: &mut u64,
) -> Result<(moho_renderer::ScatterPieceDraw, f32), ScatterSetupError> {
    let refused = |reason: String| ScatterSetupError {
        model: model.to_owned(),
        reason,
    };
    let path = assets
        .resolve(Path::new(model))
        .map_err(|error| refused(error.to_string()))?;
    let loaded = moho_level::load_model(&path).map_err(|error| refused(error.to_string()))?;
    let mut parts = Vec::new();
    let mut radius = 0.0_f32;
    let mut height = 0.0_f32;
    for (index, transform) in loaded.placements(Affine3A::IDENTITY) {
        let mesh = &loaded.meshes()[index];
        let material = scene.material_table.find_or_push(loaded.material_of(mesh));
        let mesh_id = WorldMeshId(*next_mesh);
        *next_mesh += 1;
        scene
            .world_meshes_mut()
            .upsert_movable(mesh_id, mesh.mesh.clone());
        for corner in mesh.mesh.positions() {
            let placed = transform.transform_point3(Vec3::from(*corner));
            radius = radius.max(placed.length());
            height = height.max(placed.y);
        }
        parts.push((mesh_id, transform, material));
    }
    let draw = moho_renderer::ScatterPieceDraw {
        rule: id.to_owned(),
        piece,
        parts,
        radius,
    };
    Ok((draw, height))
}

/// The FPS prototype's game: one level's rules and the input that drives it.
#[derive(Debug)]
pub struct SearchlightGame {
    screen: Screen,
    mode: ArenaMode,
    input: ActionMap<SearchlightAction>,
    /// The storage `input` previews the next tick into, so a drawn frame allocates nothing once
    /// warm. Drawing reads the game through a shared reference, hence the cell.
    tick_preview: RefCell<TickPreview<SearchlightAction>>,
    /// The player as the tick before the last left them, for blending the view.
    previous: CharacterState,
    /// The player's lean as the tick before the last left it, blended like `previous`.
    previous_lean: Lean,
    /// The lean tuning the view read as the tick before the last left it, blended like
    /// `previous_lean`.
    previous_lean_view: LeanTuning,
    /// The side the last command held a lean toward, for the most-recent-press rule.
    lean_side: Option<LeanSide>,
    /// Whether the window has focus; look is sampled only while it does.
    focused: bool,
    /// The host released every input (focus lost, window mode changed, the console opened) since
    /// the last command, so a toggle latch it cleared is not a press of the low-ready or Walk key:
    /// the next command forgets the latch levels it saw, and neither a toggled low-ready nor a
    /// toggled Walk flips when the console opens and closes within one tick.
    latch_cleared_by_host: bool,
    /// The Walk and low-ready latch levels the last command saw. A toggle flips when the level
    /// differs, so an odd number of taps inside one tick flips and an even number does not.
    seen_latches: LatchLevels,
    /// The low-ready key as pressed, so an Alt+Tab or Alt+Enter can take its toggle back.
    low_ready_key: low_ready_key::LowReadyKey,
    /// Walk is on: a toggled Walk flips when its latch level changes and outlasts screens, a held
    /// one follows the key.
    walking: bool,
    stage: Stage,
    /// The views the main menu cuts between behind itself.
    menu_feed: MenuFeed,
    god_mode: bool,
    /// The grade the `grade` command forces on new enemies; not saved, a force is a tuning
    /// session's lever. A host action like `god_mode`: once commands are per player slot, only
    /// slot 0's is read.
    forced_grade: Option<Grade>,
    /// Simple is on: shots are hitscan. Saved with the debug settings. A host action like
    /// `god_mode`.
    simple: bool,
    /// How hard gravity pulls on rounds; session state, standard at every launch. A host action
    /// like `god_mode`.
    round_gravity: GravityScale,
    /// How much the view bobs while moving. Saved with the game's settings.
    head_bob: HeadBobLevel,
    /// How long loading one round takes. Saved with the game's settings; sent on every command
    /// as a host level.
    /// `None` until a setting is loaded or applied: the commands then carry no load time and the
    /// sim's config applies.
    load_time: Option<LoadTime>,
    /// Aim was held as of the last tick: view state, read from the tick's frame once per tick.
    aiming: bool,
    /// The scale the pending look was sampled under: 1 unless `aiming` as of the last tick.
    /// Kept while the console drops `aiming`, and fixed when sampled so a later zoom change
    /// cannot rescale a look already drawn.
    look_scale: f32,
    /// How much a held Aim magnifies the view. Saved with the debug settings.
    zoom: Magnification,
    /// The view bob after the last tick, and the tick before it for blending.
    bob: Bob,
    previous_bob: Bob,
    /// The sim's view kick as the last tick began, in radians, blended toward the current one by
    /// the frame like `previous_bob`.
    previous_kick: f32,
    /// The listener of the last frame, read from the view that frame draws.
    listener: moho_audio::Listener,
    debug_settings: Option<DebugSettings>,
    /// A `fullscreen` command waiting for a frame, the first place a window mode can be
    /// requested.
    flip_window_pending: bool,
    /// Engine settings waiting for a frame, the first place the renderer, audio and window can
    /// be reached.
    pending_settings: Option<EngineSettings>,
    /// The move the inventory screen asked for since the last tick, sent with the next command.
    queued_inventory: Option<InventoryCommand>,
    /// The inventory as it was when the screen's lists were last built. Rows are indices, so a
    /// tick that changes the inventory under them (a box emptied, a reload's ejected magazine
    /// appended) can shift them, and a pick on a stale row would aim at another item. A pick is
    /// dropped while the live inventory differs from this; a shorter live one also ends a held
    /// `Load` pick.
    shown_inventory: Vec<searchlight_rules::Item>,
    /// The row selected on the inventory screen, which the key bar's first entry acts on.
    selected: Option<RowRef<MenuAction>>,
    /// The list the last quick move took a row from. While nothing is selected, the next quick
    /// move takes the focused row of this list, so pressing on empties it; a new selection or a
    /// newly opened screen clears it.
    quick_moved_from: Option<ListId>,
    /// The bindings being edited while the Controls page is open.
    controls: Option<ControlsDraft>,
    /// The action whose details the Controls page shows; at most one.
    open_action: Option<SearchlightAction>,
    /// The action whose last edit was refused as reserved; its row notes it on the next refresh.
    refused: Option<SearchlightAction>,
    /// Ticks the rig strip stays up after the last trigger.
    strip_ticks_left: u32,
    /// Outlines of every character's hit volumes are drawn; session state, off at every launch.
    hit_volumes: bool,
    /// The held weapon's panel is shown; session state, off at every launch.
    weapon_panel: bool,
    /// The plan of the reload the panel saw start.
    panel_latch: PlanLatch,
    /// The camera orbits behind the player's own body; session state, off at every launch.
    observer: bool,
    /// How the player reads their ammunition.
    ammo_readout: hud::AmmoReadout,
    /// Whether a reading takes its band's colour.
    colour_coding: bool,
    /// The last magazine check, shown while `check_ticks_left` runs.
    check_reading: Option<MagazineReading>,
    /// Ticks the last check's reading stays up.
    check_ticks_left: u32,
    /// What a level switch builds the next level from; `None` for a game that cannot switch.
    keeper: Option<level_switch::LevelKeeper>,
    /// The level in play, when it was opened from a file.
    loaded: Option<moho_level::LoadedLevel>,
    /// The `LEVELS` name of the level in play; `None` for a level launched by path.
    level_name: Option<&'static str>,
    /// The scatter rules every level is scattered with.
    scatter_rules: Option<Arc<moho_core::content::Definitions<moho_level::ScatterRule>>>,
    /// How many scatter piece meshes the level in play uploaded, from [`SCATTER_MESH_BASE`].
    scatter_meshes: u32,
    /// The switch asked for since the last command, sent with the next one.
    queued_switch: Option<levels::LevelSwitch>,
    /// Whether `queued_switch` is a level picked on the main menu, which starts play once it
    /// applies; any other request, such as the console's, clears it.
    switch_starts_play: bool,
}

impl SearchlightGame {
    /// A game ticking `mode` with commands sampled from `input`.
    pub fn new(mode: ArenaMode, input: ActionMap<SearchlightAction>) -> Self {
        let previous = mode.sim().player();
        let previous_lean_view = mode.sim().lean_view_tuning();
        Self {
            screen: Screen::Playing,
            mode,
            input,
            tick_preview: RefCell::new(TickPreview::default()),
            previous,
            previous_lean: Lean::default(),
            previous_lean_view,
            lean_side: None,
            focused: true,
            latch_cleared_by_host: false,
            seen_latches: LatchLevels::default(),
            low_ready_key: low_ready_key::LowReadyKey::default(),
            walking: false,
            stage: Stage::new(),
            menu_feed: MenuFeed::new(Vec::new()),
            god_mode: false,
            forced_grade: None,
            simple: false,
            round_gravity: GravityScale::default(),
            head_bob: HeadBobLevel::DEFAULT,
            load_time: None,
            aiming: false,
            look_scale: 1.0,
            zoom: Magnification::DEFAULT,
            bob: Bob::REST,
            previous_bob: Bob::REST,
            previous_kick: 0.0,
            listener: moho_audio::Listener::default(),
            debug_settings: None,
            flip_window_pending: false,
            pending_settings: None,
            queued_inventory: None,
            shown_inventory: Vec::new(),
            selected: None,
            quick_moved_from: None,
            controls: None,
            open_action: None,
            refused: None,
            strip_ticks_left: 0,
            hit_volumes: false,
            weapon_panel: false,
            panel_latch: PlanLatch::default(),
            observer: false,
            ammo_readout: hud::AmmoReadout::CheckPips,
            colour_coding: true,
            check_reading: None,
            check_ticks_left: 0,
            keeper: None,
            loaded: None,
            level_name: None,
            scatter_rules: None,
            scatter_meshes: 0,
            queued_switch: None,
            switch_starts_play: false,
        }
    }

    #[must_use]
    pub fn with_main_menu(mut self) -> Self {
        self.screen = Screen::MainMenu;
        self.stage.shell().menu_mut().push(main_screen());
        self
    }

    /// Draws `meshes` as the arena and one dummy at each of `dummy_spawns`.
    #[must_use]
    pub fn with_arena(mut self, meshes: Vec<WorldMesh>, dummy_spawns: &[Vec3]) -> Self {
        self.stage.body = *self.mode.sim().character_body();
        self.stage.add_arena(meshes, dummy_spawns);
        self
    }

    /// Like [`Self::with_arena`], with `material_names` (one per mesh) choosing each mesh's
    /// paint: meshes named `floor` draw glossy. `mirrors` are declared to the scene, the `i`th
    /// under plane id `i`, and `water` under the ids after the mirrors.
    #[must_use]
    pub fn with_named_arena(
        mut self,
        meshes: Vec<WorldMesh>,
        material_names: &[Option<String>],
        dummy_spawns: &[Vec3],
        mirrors: &[ReflectivePlane],
        water: &[ReflectivePlane],
    ) -> Self {
        self.stage.body = *self.mode.sim().character_body();
        self.stage
            .add_named_arena(meshes, material_names, dummy_spawns, mirrors, water);
        self
    }

    /// Scatters the arena's `rules` over its surfaces and draws the pieces; call after
    /// [`Self::with_named_arena`].
    ///
    /// # Errors
    /// [`ScatterSetupError`] when a rule's piece model cannot be loaded.
    pub fn with_scatter(
        mut self,
        rules: &moho_core::content::Definitions<moho_level::ScatterRule>,
        arena: &crate::arena::Arena,
        assets: &moho_core::assets::AssetRoots,
    ) -> Result<Self, ScatterSetupError> {
        self.stage_scatter(rules, arena, assets)?;
        Ok(self)
    }

    /// [`Self::with_scatter`] on a game already built.
    pub(super) fn stage_scatter(
        &mut self,
        rules: &moho_core::content::Definitions<moho_level::ScatterRule>,
        arena: &crate::arena::Arena,
        assets: &moho_core::assets::AssetRoots,
    ) -> Result<(), ScatterSetupError> {
        let rules: Vec<_> = rules.iter().collect();
        let surfaces = arena
            .meshes
            .iter()
            .zip(&arena.material_names)
            .enumerate()
            .map(|(index, (mesh, name))| moho_level::ScatterSurface {
                key: index as u32,
                mesh,
                material: name.as_deref().unwrap_or(""),
            });
        let field = moho_level::ScatterField::new(
            surfaces,
            rules.iter().copied(),
            SCATTER_SEED,
            moho_renderer::ScatterDetail::PLACED_DENSITY_SCALE,
        );
        for rule in field.skipped_rules() {
            tracing::warn!(rule, "scatter rule is not placed at run time");
        }

        let mut next_mesh = SCATTER_MESH_BASE;
        let mut pieces = Vec::new();
        let mut heights: BTreeMap<&str, Vec<f32>> = BTreeMap::new();
        let mut refused = None;
        'rules: for (id, rule) in rules
            .iter()
            .filter(|(_, rule)| rule.interaction() == moho_level::Interaction::None)
        {
            for (piece, scatter_piece) in rule.pieces().iter().enumerate() {
                match stage_scatter_piece(
                    &mut self.stage.scene,
                    (id, piece, &scatter_piece.model),
                    assets,
                    &mut next_mesh,
                ) {
                    Ok((draw, height)) => {
                        pieces.push(draw);
                        heights.entry(id).or_default().push(height);
                    }
                    Err(error) => {
                        refused = Some(error);
                        break 'rules;
                    }
                }
            }
        }
        // The meshes of the pieces staged before a refusal are in the scene all the same, so a
        // later unstage must know them.
        self.scatter_meshes = u32::try_from(next_mesh - SCATTER_MESH_BASE)
            .expect("a level's scatter pieces fit a u32 count");
        let scatter = self.stage.scene.scatter_mut();
        if let Some(error) = refused {
            scatter.clear();
            return Err(error);
        }
        let field = field.kept_clear_of(&arena.meshes, |id, piece| {
            heights
                .get(id)
                .and_then(|rule| rule.get(piece))
                .copied()
                .expect("every placed rule's pieces were staged and measured above")
        });
        scatter.set_reference_fov(self.stage.fov_degrees.to_radians());
        scatter.set_field(Arc::new(field), pieces);
        Ok(())
    }

    pub fn sim(&self) -> &SearchlightSim {
        self.mode.sim()
    }

    /// The input map, for feeding it device events.
    pub fn input_mut(&mut self) -> &mut ActionMap<SearchlightAction> {
        &mut self.input
    }

    /// Replaces the default console shell; a game built to open on the main menu shows it on
    /// the new shell.
    #[must_use]
    pub fn with_shell(mut self, shell: UiShell<ConsoleCommand, MenuAction>) -> Self {
        self.stage.shell = Arc::new(Mutex::new(shell));
        if self.screen == Screen::MainMenu {
            self.stage.shell().menu_mut().push(main_screen());
        }
        self
    }

    /// Opens the inventory on a finished search, and leaves it or the character screen on death,
    /// before the frame reads its view: both discard the pending look, so the listener and the
    /// draw share one view.
    fn settle_screen(&mut self, feedback: &[Feedback]) {
        let searched = feedback
            .iter()
            .any(|f| matches!(f, Feedback::SearchOpened { .. }));
        if searched && self.screen == Screen::Playing {
            self.open_inventory();
        }
        let on_a_screen_over_play = matches!(self.screen, Screen::Inventory | Screen::Character);
        if on_a_screen_over_play && self.mode.sim().player_body().is_dead() {
            self.enter_play();
        }
    }

    /// A frame of the main menu: the title bare, the HUD hidden and the level seen from the
    /// feed's camera, or an empty world on a level without menu cameras; the shell paints the
    /// menu. The feed follows frame time: the sim is paused here.
    fn menu_frame(&mut self, ctx: &mut FrameContext<'_>) {
        self.stage.refresh_title("");
        self.stage.hide_hud();
        self.menu_feed.advance(ctx.frame_dt);
        let view = self.menu_feed.view();
        if let Some(renderer) = ctx.renderer() {
            match view {
                Some(view) => self.stage.draw(renderer, view),
                None => self.stage.draw_backdrop(renderer),
            }
        }
    }

    /// [`Self::route_key_event`] for a real (not made-up) event: the shorthand the tests use.
    #[cfg(test)]
    fn route_input(
        &mut self,
        ctx: &mut EventContext<'_>,
        input: Input,
        pressed: bool,
        repeat: bool,
    ) -> Routing {
        self.route_key_event(ctx, input, pressed, repeat, false)
    }

    /// Where one key or button press or release goes: the console sees it first, so a game
    /// action bound to the console key never shadows it. The window-event path calls this once
    /// it has an `Input`, so it is testable without a winit `KeyEvent`. `is_synthetic` marks an
    /// event the system made up: winit sends a release of every held key just before the window
    /// loses focus, and a press of every key still held when it returns. It is a plain `bool`
    /// for the same reason.
    fn route_key_event(
        &mut self,
        ctx: &mut EventContext<'_>,
        input: Input,
        pressed: bool,
        repeat: bool,
        is_synthetic: bool,
    ) -> Routing {
        let routing = self.stage.shell().route(input, pressed, repeat);
        match routing {
            // A key held as the console opened would otherwise stay held: its release goes to
            // the console.
            // The release is the host's, not a press of a latch key, so the latch ignores it.
            Routing::Opened => {
                self.input.release_all();
                self.latch_cleared_by_host = true;
                self.low_ready_key.cleared();
            }
            Routing::Console | Routing::Closed => {}
            Routing::Menu
                if self.screen == Screen::Character
                    && pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Character, input) =>
            {
                self.enter_play();
            }
            Routing::Menu => self.answer_menu(ctx),
            Routing::Game if self.screen != Screen::Playing => {}
            Routing::Game => {
                if pressed && !repeat && input == Input::Key(Key::Escape) {
                    self.pause();
                    return routing;
                }
                if pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Inventory, input)
                    && !self.mode.sim().player_body().is_dead()
                {
                    self.open_inventory();
                    return routing;
                }
                if pressed
                    && !repeat
                    && self.is_bound(SearchlightAction::Character, input)
                    && !self.mode.sim().player_body().is_dead()
                {
                    self.open_character();
                    return routing;
                }
                if self.is_bound(SearchlightAction::LowReady, input) {
                    // A made-up or repeated press would toggle the weapon on coming back
                    // with the key down; a made-up release is the system's, so the key's
                    // state is left for the focus event that follows it.
                    if pressed && (repeat || is_synthetic) {
                        return routing;
                    }
                    if pressed {
                        self.low_ready_key.pressed();
                    } else if !is_synthetic {
                        self.low_ready_key.released();
                    }
                }
                match input {
                    Input::Key(key) => self.input.key(key, pressed),
                    Input::Mouse(button) => self.input.mouse_button(button, pressed),
                    Input::Pad(_) => {}
                }
            }
        }
        routing
    }
}

/// One tick's command: the sim's, and a level switch queued above it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameCommand {
    pub sim: SearchlightCommand,
    pub switch: Option<crate::levels::LevelSwitch>,
}

impl From<SearchlightCommand> for GameCommand {
    fn from(sim: SearchlightCommand) -> Self {
        Self { sim, switch: None }
    }
}

/// The command reads as the sim's command it carries, so a reader of a field needs no `.sim`.
impl std::ops::Deref for GameCommand {
    type Target = SearchlightCommand;

    fn deref(&self) -> &SearchlightCommand {
        &self.sim
    }
}

/// The toggle latch levels of the Walk and low-ready keys at the end of a tick.
#[derive(Clone, Copy, Debug, Default)]
struct LatchLevels {
    walk: bool,
    low_ready: bool,
}

/// The carry request the low-ready key made this tick. A toggle-mode key sends one `Toggle` when
/// its latch level differs from the level the previous tick saw (`latch_changed`), so an odd
/// number of taps inside one tick toggles and an even number does not. A hold-mode key lowers on
/// press and raises on release; a hold-mode tick with any edge follows the key's level at the
/// tick's end, so a tap ends raised and a release and re-press ends lowered.
fn low_ready_request(
    frame: &ActionFrame<SearchlightAction>,
    mode: ActionMode,
    latch_changed: bool,
) -> Option<CarryRequest> {
    let action = SearchlightAction::LowReady;
    match mode {
        ActionMode::Toggle => latch_changed.then_some(CarryRequest::Toggle),
        ActionMode::Hold => {
            (frame.pressed(action) || frame.released(action)).then_some(if frame.held(action) {
                CarryRequest::Lower
            } else {
                CarryRequest::Raise
            })
        }
    }
}

impl SearchlightGame {
    /// The sim's part of the next command, sampled from the input and the host levels.
    fn sim_command(&mut self) -> SearchlightCommand {
        self.apply_console_commands();
        // The host or a screen released every input, clearing the latches.
        if std::mem::take(&mut self.latch_cleared_by_host) || self.input_captured() {
            self.seen_latches = LatchLevels::default();
        }
        if self.input_captured() {
            self.low_ready_key.cleared();
        }
        let walk_mode = self.input.bindings().mode(SearchlightAction::Walk);
        // The paused loop asks every frame and drops the command; ending the tick would
        // consume the look the frames showed and snap the view back. Edges are dropped
        // instead, so a press made as the console opened does not act when it closes.
        if self.input_captured() {
            self.input.discard_edges();
            self.lean_side = None;
            self.aiming = false;
            // A held key was released with the input; a toggled Walk lives on in the game.
            if walk_mode == ActionMode::Hold {
                self.walking = false;
            }
            // The inventory screen leaves the world running: it keeps the host levels and sends
            // what the player asked of it, and nothing the player's hands would do.
            return if self.screen.is_overlay() && !self.loop_paused() {
                self.with_host_levels(SearchlightCommand::default())
            } else {
                SearchlightCommand::default()
            };
        }
        let frame = self.input.end_tick();
        self.lean_side = resolve_lean(&frame, self.lean_side);
        let mut command = SearchlightCommand::from_frame(&frame);
        // The tick's look was sampled under the aim state before this read.
        (command.movement.yaw_delta, command.movement.pitch_delta) =
            look_to_turn(scale_look(frame.look(), self.aim_look_scale()));
        self.aiming = frame.held(SearchlightAction::Aim);
        command.aiming = self.aiming;
        let low_ready_mode = self.input.bindings().mode(SearchlightAction::LowReady);
        let latches = LatchLevels {
            walk: frame.held(SearchlightAction::Walk),
            low_ready: frame.held(SearchlightAction::LowReady),
        };
        let seen = std::mem::replace(&mut self.seen_latches, latches);
        command.low_ready =
            low_ready_request(&frame, low_ready_mode, latches.low_ready != seen.low_ready);
        // The take-back names the carry outright: a second `Toggle` would undo a raise the
        // player made since, by firing.
        if let Some(restore) = self.low_ready_key.take_restore() {
            command.low_ready = Some(restore);
        } else if command.low_ready == Some(CarryRequest::Toggle) {
            self.low_ready_key
                .sent_toggle(self.mode.sim().chosen_carry());
        }
        self.walking = match walk_mode {
            ActionMode::Hold => latches.walk,
            ActionMode::Toggle => self.walking != (latches.walk != seen.walk),
        };
        self.look_scale = if self.zooming() {
            look_scale(self.zoom)
        } else {
            1.0
        };
        self.with_host_levels(SearchlightCommand {
            lean: self.lean_side,
            ..command
        })
    }
}

impl Game for SearchlightGame {
    type Command = GameCommand;

    fn command(&mut self) -> GameCommand {
        let sim = self.sim_command();
        GameCommand {
            sim,
            // A host action like `god_mode`: once commands are per player slot, only slot 0's
            // switch is read.
            switch: self.queued_switch.take(),
        }
    }

    fn apply_while_paused(&mut self, _next_tick: u64, command: &GameCommand) {
        if let Some(switch) = &command.switch {
            let starts_play = std::mem::take(&mut self.switch_starts_play);
            if self.apply_switch(switch, command.sim.forced_grade) && starts_play {
                self.enter_play();
            }
        }
    }

    fn tick(&mut self, ctx: &mut TickContext<'_>, command: &GameCommand) {
        let mut sim = command.sim;
        if let Some(switch) = &command.switch
            && self.apply_switch(switch, sim.forced_grade)
        {
            // The input was sampled for the level just left: the new sim starts on none,
            // keeping only the host's levels.
            sim = SearchlightCommand {
                god_mode: sim.god_mode,
                forced_grade: sim.forced_grade,
                simple: sim.simple,
                round_gravity: sim.round_gravity,
                load_ticks: sim.load_ticks,
                ..SearchlightCommand::default()
            };
        }
        let command = &sim;
        self.previous = self.mode.sim().player();
        self.previous_lean = self.mode.sim().player_lean();
        self.previous_lean_view = self.mode.sim().lean_view_tuning();
        self.previous_kick = self.mode.sim().player_kick();
        let was_dead = self.mode.sim().player_body().is_dead();
        self.strip_ticks_left = self.strip_ticks_left.saturating_sub(1);
        self.check_ticks_left = self.check_ticks_left.saturating_sub(1);
        let dt = ctx.tick_length.as_secs_f32();
        let returning = self.mode.return_pending();
        self.mode.tick(command, dt);
        if returning {
            // The player was teleported: draw them there from the first frame, not slid from
            // where they stood.
            self.previous = self.mode.sim().player();
        }
        if self.weapon_panel {
            // The latch must see the first tick of a reload, which a frame can miss.
            self.panel_latch.observe(&self.mode.sim().weapon_readout());
        }
        self.previous_bob = self.bob;
        let player = self.mode.sim().player();
        // A dead player does not walk, and a fall is no step, so the last velocity must not keep the view bobbing.
        self.bob = if self.mode.sim().player_body().is_dead() {
            Bob::REST
        } else {
            self.bob.step(
                player.grounded,
                player.velocity.x.hypot(player.velocity.z),
                self.mode.sim().max_speed(),
                dt,
            )
        };
        if was_dead && !self.mode.sim().player_body().is_dead() {
            self.previous = self.mode.sim().player();
            self.previous_lean = self.mode.sim().player_lean();
            self.previous_lean_view = self.mode.sim().lean_view_tuning();
            self.previous_bob = Bob::REST;
            self.previous_kick = self.mode.sim().player_kick();
            self.bob = Bob::REST;
            self.stage.status.clear();
            self.strip_ticks_left = 0;
            self.check_ticks_left = 0;
        }
        // A dead player's rounds are frozen and a restart numbers rounds from 0 again, so the
        // tracers of either end rather than keep a trace to place.
        if was_dead || self.mode.sim().player_body().is_dead() {
            self.stage.end_tracers();
        } else {
            self.stage.absorb_traces(self.mode.sim().round_traces());
        }
        self.stage.tick_flashes();
    }

    fn init(&mut self, ctx: &mut InitContext<'_>) {
        self.stage.window = Some(ctx.window.clone());
        if self.captures_cursor_on_start() {
            self.stage.capture_cursor();
        }
        self.stage.shell().attach(ctx.window.clone());
        self.stage
            .shell()
            .set_design_size(DESIGN_WIDTH, DESIGN_HEIGHT);
        let crosshair: UiSource = self.stage.crosshair.clone();
        let shell: UiSource = self.stage.shell.clone();
        let layers: UiSource = Arc::new(Mutex::new(UiLayers::new(vec![crosshair, shell])));
        ctx.renderer.set_ui_source(Some(layers));
        self.apply_saved_brightness(&mut *ctx.renderer);
        self.apply_saved_bloom(&mut *ctx.renderer);
        self.apply_saved_reflections(&mut *ctx.renderer);
        self.apply_saved_mirror_quality(&mut *ctx.renderer);
        self.apply_shadow_distance(&mut *ctx.renderer);
        self.apply_saved_auto_exposure(&mut *ctx.renderer);
    }

    fn window_mode_changed(&mut self, _ctx: &mut EventContext<'_>, mode: WindowMode) {
        self.window_mode_applied(mode);
    }

    fn event(&mut self, ctx: &mut EventContext<'_>, event: Event) {
        match event {
            Event::Window(event) => {
                if let WindowEvent::Focused(focused) = event {
                    self.focused = focused;
                    if !focused {
                        self.low_ready_key.window_left();
                    }
                }
                if let Some((input, pressed, repeat)) = input_of(&event) {
                    let is_synthetic = matches!(
                        event,
                        WindowEvent::KeyboardInput {
                            is_synthetic: true,
                            ..
                        }
                    );
                    let routing = self.route_key_event(ctx, input, pressed, repeat, is_synthetic);
                    self.stage.shell().feed(&event, routing);
                } else if self.stage.shell().on_window_event(&event) == Routing::Game
                    && self.screen == Screen::Playing
                {
                    handle_window_event(&mut self.input, &event);
                    if matches!(event, WindowEvent::Focused(false)) {
                        self.latch_cleared_by_host = true;
                    }
                }
            }
            Event::Device(event) => {
                if self.focused && !self.input_captured() {
                    handle_device_event(&mut self.input, &event);
                }
            }
        }
        ctx.set_paused(self.loop_paused());
    }

    #[expect(clippy::too_many_lines, reason = "existing debt")]
    fn frame(&mut self, ctx: &mut FrameContext<'_>, alpha: f32) {
        let captured = self.input_captured();
        ctx.set_paused(self.loop_paused());
        if self.focused && !captured {
            self.input.sample_frame(ctx.frame_dt);
        }
        let feedback = self.mode.drain_feedback();
        self.settle_screen(&feedback);
        let (view, drawn) = self.frame_view(alpha);
        self.listener = moho_audio::Listener::from_view(view);
        if let Some(audio) = ctx.audio() {
            audio.set_listener(self.listener);
        }
        let engine_commands = self.stage.shell().console_mut().take_engine_commands();
        for command in &engine_commands {
            apply_engine_command(command, ctx);
        }
        if let Some(settings) = self.pending_settings.take() {
            let applied = apply_engine_settings(&settings, ctx);
            if applied.shadow_quality != settings.shadow_quality {
                self.save_fallen_back_settings(applied);
            }
            self.stage.set_effects_quality(settings.effects_quality);
            self.stage.set_scatter_quality(settings.scatter_quality);
            let mode = start_window_mode(settings.window_mode);
            if mode != ctx.window_mode() {
                self.window_mode_applied(mode);
            }
        }
        if std::mem::take(&mut self.flip_window_pending) {
            let mode = ctx.window_mode().toggled();
            ctx.set_window_mode(mode);
            self.stage.shell().console_mut().print(match mode {
                WindowMode::Windowed => "Window mode: windowed",
                WindowMode::Borderless => "Window mode: fullscreen",
            });
            self.window_mode_applied(mode);
        }
        self.stage.weapon_name = self.mode.sim().held_weapon_name().to_owned();
        if self.screen != Screen::Playing {
            self.check_ticks_left = 0;
        }
        for feedback in feedback {
            if let Feedback::PlayerHit { from, .. } = feedback {
                let player = self.mode.sim().player();
                self.stage
                    .show_hit_edge(hud::hit_edge(player.position, player.yaw, from));
            }
            if hud::shows_strip(&feedback) {
                self.strip_ticks_left = STRIP_FADE_TICKS;
            }
            if let Feedback::MagazineCheck(reading) = &feedback {
                // Only a check under a Check style is shown; switching style must not reveal
                // one made under the counter or None.
                let shown = matches!(
                    self.ammo_readout,
                    hud::AmmoReadout::CheckPips | hud::AmmoReadout::CheckWords
                );
                self.check_reading = shown.then_some(*reading);
                self.check_ticks_left = if shown { CHECK_SHOW_TICKS } else { 0 };
            }
            self.stage.react(&feedback, ctx.audio());
        }
        if self.screen == Screen::MainMenu {
            self.menu_frame(ctx);
            return;
        }
        let dead = self.mode.sim().player_body().is_dead();
        if self.screen == Screen::Inventory {
            let mut lists = self.inventory_lists();
            let live = self.mode.sim().loadout().inventory().to_vec();
            if live.len() < self.shown_inventory.len() {
                // Showing the rows without `Load` ends a pick held on a row that has moved.
                inventory::remove_load_actions(&mut lists);
            }
            self.shown_inventory = live;
            self.stage.shell().menu_mut().set_lists(lists);
        }
        if self.screen == Screen::Character {
            let lists = character::character_lists(self.mode.sim());
            self.stage.shell().menu_mut().set_lists(lists);
        }
        let vitals = self.vitals_line();
        self.stage.refresh_title(&vitals);
        self.stage.refresh_hud(dead);
        self.stage.show_spread(self.mode.sim().player_spread());
        self.stage.show_bars(!self.mode.sim().is_away());
        if self.screen == Screen::Paused {
            self.stage.hide_hud();
        }
        self.refresh_screen_texts(dead);
        self.stage.sync_enemies(self.mode.sim());
        self.stage.sync_bodies(self.mode.sim());
        self.stage
            .sync_hit_volumes(self.mode.sim(), self.hit_volumes);
        let orbit = self
            .observer
            .then(|| {
                orbit_eye(
                    self.mode.sim().world(),
                    drawn.eye,
                    view_forward(drawn.yaw, drawn.pitch),
                    &OBSERVER_ORBIT,
                )
            })
            .filter(|orbit| !orbit.held_at_min);
        self.stage.advance_elbows(
            self.mode.sim(),
            (&drawn, orbit.is_some()),
            ctx.frame_dt.as_secs_f32(),
        );
        let held_pose = self.stage.held_pose(self.mode.sim(), &drawn);
        // The first-person rifle is not drawn from the orbit, so its muzzle is no end for a streak.
        let muzzle = held_pose
            .as_ref()
            .filter(|_| orbit.is_none())
            .and_then(|pose| self.stage.drawn_muzzle(pose));
        self.stage.show_tracers(alpha, muzzle);
        self.stage.scene.effects_mut().advance(ctx.frame_dt);
        self.stage
            .scene
            .reflective_planes_mut()
            .advance(ctx.frame_dt);
        if let Some(renderer) = ctx.renderer() {
            let sim = self.mode.sim();
            let fov = self.play_fov_degrees();
            if let Some(orbit) = orbit {
                self.stage.place_observer_body(sim, &drawn);
                let behind = view * Mat4::from_translation(drawn.eye - orbit.eye);
                self.stage.draw_at(renderer, (behind, orbit.eye), fov);
            } else {
                // First person draws nothing of a body whose hands are on the rungs.
                if let Some(pose) = held_pose.as_ref().filter(|_| !sim.is_away()) {
                    self.stage.place_held_body(sim, pose);
                }
                self.stage.draw_at(renderer, (view, drawn.eye), fov);
            }
        }
    }
}
