//! Switching level while the game runs: by console and by menu, what a switch leaves behind, and
//! the refusals that keep the current level.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::path::PathBuf;

use moho_app::{GameClock, HeadlessLoop, LoopConfig};
use moho_input::bindings::ActionBindings;
use moho_level::LoadedLevel;
use moho_physics::RayQuery;

use super::test_fixtures::{
    ALPHA, SettingsRenderer, TICK, draw_frame, held_models, is_button, labels, open_the_console,
    press_item, press_keys, pull_command, type_into_console,
};
use super::*;
use crate::arena::{Arena, ArenaMarkers, arena_mesh_id};
use crate::levels::{self, LEVELS, LevelSwitch};
use crate::sim::SimConfig;
use crate::test_support::{WaveScore, measured_gaits, placeholder_assets};
use crate::wave::WaveTuning;
use crate::{assets_root, content_root};

const EMPTY_LEVEL: &str = r#"{"asset":{"version":"2.0"}}"#;

/// The shipped level `file` opened the way the binary opens its first one.
fn level_arena(file: &str) -> (LoadedLevel, Arc<Arena>) {
    let loaded = LoadedLevel::open(&assets_root().join(file), None, arena_mesh_id(0))
        .unwrap_or_else(|error| panic!("{file}: {error}"));
    let markers =
        ArenaMarkers::from_level(loaded.level()).unwrap_or_else(|error| panic!("{file}: {error}"));
    let arena = Arc::new(
        Arena::from_level(loaded.level(), &markers)
            .unwrap_or_else(|error| panic!("{file}: {error}")),
    );
    (loaded, arena)
}

/// The shipped content as the binary loads it for the arena and the proving ground together.
fn shipped_config() -> SimConfig {
    let gives: BTreeSet<ItemId> = ["arena.glb", "proving_ground.glb"]
        .into_iter()
        .flat_map(|file| level_arena(file).1.give_items())
        .collect();
    let gives: Vec<ItemId> = gives.into_iter().collect();
    crate::launch::load_start_kit_with_gives(&content_root(), &[], &gives)
        .expect("the shipped content loads with the levels' gives")
}

/// A game on the shipped level `file` that can switch level, with `config` kept for the rebuild.
fn game_with_config(file: &str, config: SimConfig) -> SearchlightGame {
    let (loaded, arena) = level_arena(file);
    let tuning = WaveTuning::default();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0)).with_level_switching(
        placeholder_assets(),
        config,
        tuning,
    );
    game.install_level(loaded, arena);
    game
}

fn game_on(file: &str) -> SearchlightGame {
    game_with_config(file, shipped_config())
}

/// Where the player stands when the shipped level `file` starts.
fn start_of(file: &str) -> Vec3 {
    SearchlightSim::start(level_arena(file).1, shipped_config())
        .player()
        .position
}

fn flat_distance(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// `command` as the game's own command type, whichever that is.
fn as_game_command<C: From<GameCommand>>(command: GameCommand) -> C {
    C::from(command)
}

/// The game's own command as a [`GameCommand`], whichever type that is.
fn into_game_command<C: Into<GameCommand>>(command: C) -> GameCommand {
    command.into()
}

fn command_of(game: &mut SearchlightGame) -> GameCommand {
    into_game_command(game.command())
}

fn tick_game(game: &mut SearchlightGame, clock: &mut GameClock, command: GameCommand) {
    let mut ctx = TickContext {
        tick: 0,
        tick_length: Duration::from_secs_f32(1.0 / 60.0),
        clock,
    };
    game.tick(&mut ctx, &as_game_command(command));
}

/// Samples the game's command and ticks it, as the loop does for one tick.
fn step(game: &mut SearchlightGame, clock: &mut GameClock) {
    let command = command_of(game);
    tick_game(game, clock, command);
}

fn console_lines(game: &SearchlightGame) -> Vec<String> {
    game.stage
        .shell()
        .console_mut()
        .output()
        .lines()
        .iter()
        .cloned()
        .collect()
}

/// Whether the console printed `needle` in a reply, not just in the echo of a typed line.
fn printed_anywhere(game: &SearchlightGame, needle: &str) -> bool {
    console_lines(game)
        .iter()
        .any(|line| !line.starts_with("> ") && line.contains(needle))
}

/// The shape of every mesh the backend holds registered, in a fixed order.
type LiveShapes = Vec<Vec<[u32; 3]>>;

/// Keeps which world meshes are registered with it as the scene flushes them.
#[derive(Default)]
struct LiveMeshes {
    next_handle: u32,
    live: BTreeMap<u32, Vec<[u32; 3]>>,
}

impl LiveMeshes {
    fn shapes(&self) -> LiveShapes {
        let mut shapes: LiveShapes = self.live.values().cloned().collect();
        shapes.sort();
        shapes
    }
}

impl RendererBackend for LiveMeshes {
    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        0
    }
    fn register_world_mesh(&mut self, mesh: &WorldMesh, _material: &[u32]) -> u32 {
        self.next_handle += 1;
        let shape = mesh
            .positions()
            .iter()
            .map(|p| [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()])
            .collect();
        self.live.insert(self.next_handle, shape);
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
        0
    }
    fn unregister_mesh(&mut self, mesh: u32) {
        self.live.remove(&mesh);
    }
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
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
}

/// Draws one frame of `game` into `renderer`, which flushes the queued mesh changes.
fn draw(game: &mut SearchlightGame, renderer: &mut LiveMeshes) {
    let clock = GameClock::default();
    let backend: &mut dyn RendererBackend = renderer;
    let mut ctx = FrameContext::new(TICK, &clock, Some(backend), None);
    game.frame(&mut ctx, ALPHA);
}

/// The meshes a fresh game on `file` has live after its first frame.
fn fresh_live_shapes(file: &str) -> LiveShapes {
    let mut game = game_on(file);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    renderer.shapes()
}

/// Asks for the level `line` names and ticks once so the switch applies, then draws a frame.
fn switch_and_draw(
    game: &mut SearchlightGame,
    clock: &mut GameClock,
    renderer: &mut LiveMeshes,
    line: &str,
) {
    type_into_console(game, line);
    step(game, clock);
    draw(game, renderer);
}

fn temp_level(dir: &tempfile::TempDir, name: &str, json: &str) -> PathBuf {
    let path = dir.path().join(name);
    std::fs::write(&path, json).expect("the temp level is written");
    path
}

#[test]
fn level_command_loads_the_proving_ground_at_its_spawn() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let (arena_start, proving_start) = (start_of("arena.glb"), start_of("proving_ground.glb"));
    assert!(
        flat_distance(arena_start, proving_start) > 1.0,
        "the two levels start the player in one place"
    );
    assert!(game.mode.has_waves(), "the arena runs waves");
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);

    assert!(!game.mode.has_waves(), "the proving ground runs no waves");
    assert_eq!(game.sim().enemy_count(), 0);
    let player = game.sim().player().position;
    assert!(
        flat_distance(player, proving_start) < 0.1,
        "the player stands at {player}, the proving ground starts them at {proving_start}"
    );
}

#[test]
fn after_a_switch_only_the_new_level_meshes_are_live() {
    let baseline = fresh_live_shapes("proving_ground.glb");
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    let before = renderer.shapes();
    assert!(!baseline.is_empty(), "the proving ground draws nothing");
    assert_ne!(
        before, baseline,
        "the two levels draw the same set of meshes"
    );

    switch_and_draw(&mut game, &mut clock, &mut renderer, "level proving_ground");

    assert_eq!(
        renderer.shapes(),
        baseline,
        "the live meshes are not those of a game that started on the proving ground"
    );
}

#[test]
fn after_a_switch_an_arena_wall_no_longer_stops_a_shot() {
    let top_at = |game: &SearchlightGame, x: f32, z: f32| {
        game.sim()
            .world()
            .cast_ray(&RayQuery {
                origin: Vec3::new(x, 20.0, z),
                direction: Vec3::NEG_Y,
                max_distance: 40.0,
                ignore: None,
            })
            .map(|hit| hit.distance)
    };
    let points: Vec<(f32, f32)> = (-20..=20)
        .flat_map(|i| (-20..=20).map(move |j| (i as f32 * 2.0, j as f32 * 2.0)))
        .collect();
    let arena = game_on("arena.glb");
    let mut proving = game_on("proving_ground.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    step(&mut proving, &mut clock);
    let walls: Vec<(f32, f32)> = points
        .iter()
        .copied()
        .filter(|&(x, z)| top_at(&arena, x, z) != top_at(&proving, x, z))
        .collect();
    assert!(
        !walls.is_empty(),
        "no point where the arena stops a shot the proving ground lets through"
    );
    let mut game = game_on("arena.glb");
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);

    let stopped: Vec<&(f32, f32)> = walls
        .iter()
        .filter(|&&(x, z)| top_at(&game, x, z) != top_at(&proving, x, z))
        .collect();
    assert!(
        stopped.is_empty(),
        "{} of {} points still shoot as in the arena, first {:?}",
        stopped.len(),
        walls.len(),
        stopped.first()
    );
}

#[test]
fn picking_proving_ground_from_the_level_list_switches_and_resumes() {
    let mut game = game_on("arena.glb");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let proving_start = start_of("proving_ground.glb");
    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    assert_eq!(game.screen, Screen::Paused, "Escape did not pause");
    press_item(&mut game, &mut ctx, "Level", is_button("Level"));
    assert!(
        labels(&game).iter().any(|label| label == "Proving ground"),
        "the level list shows {:?}",
        labels(&game)
    );

    press_item(
        &mut game,
        &mut ctx,
        "Proving ground",
        is_button("Proving ground"),
    );
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 1);

    assert_eq!(game.screen, Screen::Playing, "the pick did not resume play");
    assert!(!game.mode.has_waves(), "the proving ground did not load");
    assert!(flat_distance(game.sim().player().position, proving_start) < 0.1);
}

#[test]
fn backing_out_of_the_level_list_returns_to_the_pause_menu_and_switches_nothing() {
    let mut game = game_on("arena.glb");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    press_item(&mut game, &mut ctx, "Level", is_button("Level"));
    assert!(
        labels(&game).iter().any(|label| label == "Proving ground"),
        "the level list did not open: {:?}",
        labels(&game)
    );

    press_item(&mut game, &mut ctx, "Back", is_button("Back"));

    assert_eq!(game.screen, Screen::Paused);
    assert!(
        labels(&game).iter().any(|label| label == "Resume"),
        "the pause menu is not on top: {:?}",
        labels(&game)
    );
    assert_eq!(command_of(&mut game).switch, None);
    assert!(game.mode.has_waves(), "the arena was left");
}

#[test]
fn an_unknown_level_keeps_the_current_level() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    let live = renderer.shapes();
    let refusal = levels::choose(Some(OsStr::new("nowhere")))
        .expect_err("`nowhere` is no level")
        .to_string();
    type_into_console(&game, "level nowhere");

    let command = command_of(&mut game);
    tick_game(&mut game, &mut clock, command.clone());
    draw(&mut game, &mut renderer);

    assert_eq!(command.switch, None, "an unknown level queued a switch");
    assert!(game.mode.has_waves(), "the arena was left");
    assert_eq!(renderer.shapes(), live);
    assert_eq!(console_lines(&game).last(), Some(&refusal));
    for level in LEVELS {
        assert!(refusal.contains(level.name), "{refusal}");
    }
}

#[test]
fn an_unreadable_level_file_prints_the_error_and_queues_nothing() {
    let dir = tempfile::tempdir().expect("temp folder");
    let missing = dir.path().join("missing.glb");
    let mut game = game_on("arena.glb");
    type_into_console(&game, &format!("level {}", missing.display()));

    let command = command_of(&mut game);

    assert_eq!(command.switch, None);
    assert!(
        printed_anywhere(&game, "missing.glb"),
        "no error names the file: {:?}",
        console_lines(&game)
    );
    assert!(game.mode.has_waves(), "the arena was left");
}

#[test]
fn a_level_without_a_player_spawn_keeps_the_current_level() {
    let dir = tempfile::tempdir().expect("temp folder");
    let path = temp_level(&dir, "no_spawn.gltf", EMPTY_LEVEL);
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    let live = renderer.shapes();
    let player = game.sim().player().position;
    type_into_console(&game, &format!("level {}", path.display()));

    step(&mut game, &mut clock);
    draw(&mut game, &mut renderer);

    assert!(game.mode.has_waves(), "the arena was left");
    assert_eq!(renderer.shapes(), live, "the arena's meshes changed");
    assert!(
        flat_distance(game.sim().player().position, player) < 1.0,
        "the player was moved to another level's spawn"
    );
    assert!(
        printed_anywhere(&game, "player_spawn"),
        "no error names the missing marker: {:?}",
        console_lines(&game)
    );
    assert_eq!(
        command_of(&mut game).switch,
        None,
        "the refusal was retried"
    );
}

#[test]
fn a_switch_whose_file_changed_refuses_and_keeps_the_level() {
    let dir = tempfile::tempdir().expect("temp folder");
    let path = temp_level(
        &dir,
        "edited.gltf",
        r#"{"asset":{"version":"2.0","generator":"one"}}"#,
    );
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    let live = renderer.shapes();
    type_into_console(&game, &format!("level {}", path.display()));
    let command = command_of(&mut game);
    let queued = command.switch.clone().expect("the request queued a switch");
    temp_level(
        &dir,
        "edited.gltf",
        r#"{"asset":{"version":"2.0","generator":"two"}}"#,
    );

    tick_game(&mut game, &mut clock, command);
    draw(&mut game, &mut renderer);

    assert!(game.mode.has_waves(), "the arena was left");
    assert_eq!(renderer.shapes(), live, "the arena's meshes changed");
    assert!(
        printed_anywhere(&game, "content hash is"),
        "no error reports the hash: {:?}",
        console_lines(&game)
    );
    assert!(
        printed_anywhere(&game, &queued.hash.to_string()),
        "the error does not give the hash the request recorded: {:?}",
        console_lines(&game)
    );
}

#[test]
fn a_switch_to_a_level_whose_gives_the_config_lacks_refuses_and_keeps_the_level() {
    let arena_gives = level_arena("arena.glb").1.give_items();
    let config = crate::launch::load_start_kit_with_gives(&content_root(), &[], &arena_gives)
        .expect("the shipped content loads with the arena's gives");
    let missing: Vec<ItemId> = level_arena("proving_ground.glb")
        .1
        .give_items()
        .into_iter()
        .filter(|item| !arena_gives.contains(item))
        .collect();
    assert!(
        !missing.is_empty(),
        "the proving ground gives nothing the arena does not"
    );
    let mut game = game_with_config("arena.glb", config);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);

    assert!(game.mode.has_waves(), "the arena was left");
    let lines = console_lines(&game);
    assert!(
        lines
            .iter()
            .any(|line| missing.iter().any(|item| line.contains(item.as_str()))),
        "no error names a give the config lacks ({missing:?}): {lines:?}"
    );
}

#[test]
fn a_switch_entered_in_the_open_console_applies_before_the_next_tick() {
    let mut game = game_on("arena.glb");
    let clock = GameClock::default();
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 3);
    open_the_console(&mut game, &clock);
    headless.advance(&mut game, Duration::ZERO);
    assert!(headless.paused(), "the open console did not pause the loop");
    let next_tick = headless.next_tick();
    let proving_start = start_of("proving_ground.glb");
    type_into_console(&game, "level proving_ground");

    headless.advance(&mut game, Duration::ZERO);

    assert!(
        !game.mode.has_waves(),
        "the switch waited for a tick the paused loop never runs"
    );
    assert_eq!(headless.next_tick(), next_tick, "a tick ran");
    assert!(headless.paused());
    assert!(flat_distance(game.sim().player().position, proving_start) < 0.1);
}

#[test]
fn a_switch_starts_kills_waves_and_health_fresh() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut fresh = game_on("arena.glb");
    step(&mut fresh, &mut clock);
    tick_game(&mut game, &mut clock, pull_command().into());
    game.mode.sim_mut().kill_enemy(0);
    step(&mut game, &mut clock);
    assert!(game.mode.score() > 0, "the kill scored nothing");
    game.mode.sim_mut().kill_player();
    step(&mut game, &mut clock);
    assert!(game.sim().player_body().is_dead());
    type_into_console(&game, "level arena");

    step(&mut game, &mut clock);

    assert_eq!(game.mode.tally(), fresh.mode.tally());
    assert_eq!(game.sim().kills(), 0);
    assert_eq!(game.sim().enemy_count(), fresh.sim().enemy_count());
    assert!(!game.sim().player_body().is_dead());
    assert_eq!(
        game.sim().player_body().health(),
        fresh.sim().player_body().health()
    );
    assert_eq!(
        game.sim().rifle().magazine().map(Magazine::rounds),
        fresh.sim().rifle().magazine().map(Magazine::rounds),
        "the magazine was not refilled"
    );
    assert_eq!(game.sim().player(), fresh.sim().player());
}

#[test]
fn a_switch_does_not_blend_the_view_from_the_old_levels_player() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let proving_start = start_of("proving_ground.glb");
    step(&mut game, &mut clock);
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);

    assert!(
        flat_distance(game.previous.position, proving_start) < 0.1,
        "the view blends from {} to the new spawn {proving_start}",
        game.previous.position
    );
}

#[test]
fn a_switch_keeps_god_mode_and_the_grade_force() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for line in ["tgm 1", "grade veteran", "simple 1", "round_gravity 0.5"] {
        type_into_console(&game, line);
    }
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);
    let command = command_of(&mut game);

    assert!(!game.mode.has_waves(), "the proving ground did not load");
    assert!(command.sim.god_mode, "god mode was dropped");
    assert_eq!(command.sim.forced_grade, Some(Grade::Veteran));
    assert!(command.sim.simple, "simple was dropped");
    assert_eq!(
        Some(command.sim.round_gravity),
        GravityScale::new(0.5).ok(),
        "round gravity was dropped"
    );
}

#[test]
fn grade_works_after_switching_from_a_level_without_waves() {
    let mut game = game_on("proving_ground.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level arena");
    step(&mut game, &mut clock);

    type_into_console(&game, "grade rookie");
    let command = command_of(&mut game);

    assert!(game.mode.has_waves(), "the arena did not load");
    assert!(
        !printed_anywhere(&game, "No waves on this level"),
        "{:?}",
        console_lines(&game)
    );
    assert_eq!(command.sim.forced_grade, Some(Grade::Rookie));
}

#[test]
fn grade_on_a_level_without_waves_says_so_when_applied_and_forces_nothing() {
    let mut game = game_on("proving_ground.glb");
    type_into_console(&game, "grade rookie");

    let command = command_of(&mut game);

    assert_eq!(
        console_lines(&game).last().map(String::as_str),
        Some("No waves on this level")
    );
    assert_eq!(command.sim.forced_grade, None);
}

#[test]
fn the_queued_switch_carries_the_level_name_and_file_hash() {
    let mut game = game_on("arena.glb");
    type_into_console(&game, "level proving_ground");
    let expected = LevelSwitch {
        name: "proving_ground".to_owned(),
        hash: moho_level::level_hash(&assets_root().join("proving_ground.glb"))
            .expect("the shipped level hashes"),
    };

    let command = command_of(&mut game);
    let again = command_of(&mut game);

    assert_eq!(command.switch, Some(expected));
    assert_eq!(again.switch, None, "a request rode a second command");
}

#[test]
fn the_queued_switch_for_a_path_carries_the_path_text_and_file_hash() {
    let dir = tempfile::tempdir().expect("temp folder");
    let path = temp_level(&dir, "borrowed.gltf", EMPTY_LEVEL);
    let text = path.to_str().expect("a utf-8 temp path").to_owned();
    let mut game = game_on("arena.glb");
    type_into_console(&game, &format!("level {text}"));
    let expected = LevelSwitch {
        name: text,
        hash: moho_level::level_hash(&path).expect("the temp level hashes"),
    };

    let command = command_of(&mut game);

    assert_eq!(command.switch, Some(expected));
}

#[test]
fn a_borrowed_glb_path_switches_like_a_named_level() {
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("borrowed.glb");
    std::fs::copy(assets_root().join("proving_ground.glb"), &path).expect("the copy is made");
    let proving_start = start_of("proving_ground.glb");
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, &format!("level {}", path.display()));

    step(&mut game, &mut clock);

    assert!(!game.mode.has_waves(), "the borrowed map did not load");
    assert!(flat_distance(game.sim().player().position, proving_start) < 0.1);
}

#[test]
fn arena_proving_ground_arena_returns_to_the_same_live_mesh_count() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    let (first, first_count) = (renderer.shapes(), renderer.live.len());

    switch_and_draw(&mut game, &mut clock, &mut renderer, "level proving_ground");
    let (middle, middle_count) = (renderer.shapes(), renderer.live.len());
    switch_and_draw(&mut game, &mut clock, &mut renderer, "level arena");

    assert_ne!(middle, first, "the proving ground was never drawn");
    assert!(middle_count > 0, "the proving ground drew nothing");
    assert_eq!(renderer.live.len(), first_count, "meshes leaked");
    assert_eq!(renderer.shapes(), first);
}

#[test]
fn after_a_switch_the_renderer_gets_only_the_new_levels_mirrors_and_water() {
    let (_, arena) = level_arena("arena.glb");
    let (_, proving) = level_arena("proving_ground.glb");
    assert!(
        !arena.mirrors.is_empty() || !arena.water.is_empty(),
        "the arena declares no reflective plane to leave behind"
    );
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level proving_ground");
    step(&mut game, &mut clock);
    let mut renderer = SettingsRenderer::default();

    draw_frame(&mut game, &mut renderer);

    let declared: Vec<_> = proving
        .mirrors
        .iter()
        .chain(&proving.water)
        .copied()
        .collect();
    assert_eq!(renderer.planes.last(), Some(&declared));
}

#[test]
fn after_a_switch_the_main_menu_cuts_between_the_new_levels_cameras() {
    let (_, arena) = level_arena("arena.glb");
    assert!(
        !arena.menu_cameras.is_empty(),
        "the arena declares no menu camera"
    );
    let mut game = game_on("proving_ground.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    assert!(
        game.menu_feed.view().is_none(),
        "the proving ground has cameras"
    );
    type_into_console(&game, "level arena");

    step(&mut game, &mut clock);

    assert_eq!(
        game.menu_feed.view(),
        MenuFeed::new(arena.menu_cameras.clone()).view()
    );
}

#[test]
fn after_a_switch_the_player_still_stands_in_its_body() {
    let models = held_models();
    let config = shipped_config();
    let (loaded, arena) = level_arena("arena.glb");
    let tuning = WaveTuning::default();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone())
        .with_player_body(Arc::clone(&models.body), measured_gaits(&models.body))
        .with_enemy_body(
            Arc::clone(&models.full_body),
            measured_gaits(&models.full_body),
        );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_held_body(models)
        .with_level_switching(placeholder_assets(), config, tuning);
    game.install_level(loaded, arena);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    assert!(
        game.sim().player_animator().is_some(),
        "the fixture's player has no body"
    );
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);

    assert!(!game.mode.has_waves(), "the proving ground did not load");
    assert!(
        game.sim().player_animator().is_some(),
        "the new level's player has no body"
    );
}
