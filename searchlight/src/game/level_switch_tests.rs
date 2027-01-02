//! Switching level while the game runs: by console and by menu, what a switch leaves behind, and
//! the refusals that keep the current level.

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

/// The shipped content as the binary loads it when launched on the arena.
fn shipped_config() -> SimConfig {
    let gives = crate::launch::switchable_gives(&level_arena("arena.glb").1, &placeholder_assets());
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
    game.install_level(loaded, arena)
        .expect("the level installs");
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
fn after_a_switch_to_the_smaller_arena_only_its_meshes_are_live() {
    let baseline = fresh_live_shapes("arena.glb");
    let mut game = game_on("proving_ground.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    assert!(!baseline.is_empty(), "the arena draws nothing");
    assert_ne!(
        renderer.shapes(),
        baseline,
        "the two levels draw the same set of meshes"
    );

    switch_and_draw(&mut game, &mut clock, &mut renderer, "level arena");

    assert_eq!(
        renderer.shapes(),
        baseline,
        "the live meshes are not those of a game that started on the arena"
    );
}

#[test]
fn after_a_switch_to_a_level_with_one_spawn_nothing_of_the_arena_is_live() {
    let dir = tempfile::tempdir().expect("temp folder");
    let json = r#"{"asset":{"version":"2.0"},"nodes":[{"name":"player_spawn"}],"scenes":[{"nodes":[0]}],"scene":0}"#;
    let path = temp_level(&dir, "spawn_only.gltf", json);
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    draw(&mut game, &mut renderer);
    assert!(!renderer.live.is_empty(), "the arena draws nothing");
    let mut fresh = LiveMeshes::default();
    let mut other = game_on("proving_ground.glb");
    type_into_console(&other, &format!("level {}", path.display()));
    step(&mut other, &mut clock);
    assert!(
        printed_anywhere(&other, "Level: "),
        "the spawn-only level did not load: {:?}",
        console_lines(&other)
    );
    draw(&mut other, &mut fresh);

    switch_and_draw(
        &mut game,
        &mut clock,
        &mut renderer,
        &format!("level {}", path.display()),
    );

    assert_eq!(renderer.shapes(), fresh.shapes());
    assert!(game.stage.segments.is_empty(), "arena dummies remain");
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
    let clock = GameClock::default();
    let proving_start = start_of("proving_ground.glb");
    let fresh = game_on("proving_ground.glb");
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 3);
    let mut play = GameClock::new(0.0, 1.0, 1.0);
    for (press, ticks) in [
        (
            SearchlightCommand {
                crouch: true,
                ..SearchlightCommand::default()
            },
            60,
        ),
        (
            SearchlightCommand {
                prone: true,
                ..SearchlightCommand::default()
            },
            120,
        ),
        (
            SearchlightCommand {
                fire: true,
                fire_held: true,
                ..SearchlightCommand::default()
            },
            1,
        ),
        (SearchlightCommand::default(), 1),
    ] {
        tick_game(&mut game, &mut play, press.into());
        for _ in 1..ticks {
            tick_game(&mut game, &mut play, SearchlightCommand::default().into());
        }
    }
    assert_ne!(game.previous_kick, fresh.previous_kick, "no shot kicked");
    assert_ne!(
        game.previous_lean_view, fresh.previous_lean_view,
        "the player never lay down"
    );
    let worn = Bob {
        phase: 1.0,
        amplitude: 1.0,
    };
    game.bob = worn;
    game.previous_bob = worn;
    game.previous_lean = Lean::full(LeanSide::Left);
    open_the_console(&mut game, &clock);
    headless.advance(&mut game, Duration::ZERO);
    assert!(headless.paused(), "the open console did not pause the loop");
    let next_tick = headless.next_tick();
    type_into_console(&game, "level proving_ground");

    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(headless.next_tick(), next_tick, "a tick ran");
    assert!(!game.mode.has_waves(), "the switch did not apply");
    assert!(
        flat_distance(game.previous.position, proving_start) < 0.1,
        "the view blends from {} to the new spawn {proving_start}",
        game.previous.position
    );
    assert_eq!(game.previous_lean, game.sim().player_lean());
    assert_eq!(game.previous_kick, game.sim().player_kick());
    assert_eq!(game.previous_lean_view, game.sim().lean_view_tuning());
    assert_eq!(game.bob, Bob::REST);
    assert_eq!(game.previous_bob, Bob::REST);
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
fn a_switch_brings_the_first_wave_of_the_forced_grade_as_a_restart_does() {
    let wave_grades = |game: &SearchlightGame| -> Vec<Option<Grade>> {
        (0..game.mode.sim().enemy_count())
            .map(|index| game.mode.sim().enemy_grade(index))
            .collect()
    };
    let mut switched = game_on("arena.glb");
    let mut restarted = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    for game in [&switched, &restarted] {
        type_into_console(game, "grade veteran");
    }
    type_into_console(&switched, "level arena");

    step(&mut switched, &mut clock);
    let forced = command_of(&mut restarted);
    restarted.mode.sim_mut().kill_player();
    tick_game(&mut restarted, &mut clock, GameCommand::default());
    let restart = SearchlightCommand {
        restart: true,
        ..forced.sim
    };
    tick_game(&mut restarted, &mut clock, restart.into());

    let after_restart = wave_grades(&restarted);
    assert!(!after_restart.is_empty(), "the restart brought no wave");
    assert!(
        after_restart
            .iter()
            .all(|grade| *grade == Some(Grade::Veteran)),
        "{after_restart:?}"
    );
    assert_eq!(wave_grades(&switched), after_restart);
}

#[test]
fn a_broken_other_shipped_level_still_launches_and_its_switch_is_refused_naming_the_file() {
    let dir = tempfile::tempdir().expect("temp folder");
    temp_level(&dir, "parkour.glb", EMPTY_LEVEL);
    let assets = placeholder_assets()
        .with_folder(dir.path())
        .expect("the override folder exists");
    let (loaded, arena) = level_arena("arena.glb");

    let gives = crate::launch::switchable_gives(&arena, &assets);

    assert!(
        !gives.is_empty(),
        "the broken level took the other levels' gives with it"
    );
    let tuning = WaveTuning::default();
    let config = shipped_config();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_level_switching(assets, config, tuning);
    game.install_level(loaded, arena)
        .expect("the level installs");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level parkour");

    step(&mut game, &mut clock);

    assert!(game.mode.has_waves(), "the arena was left");
    assert!(
        printed_anywhere(&game, "parkour.glb"),
        "no error names the file: {:?}",
        console_lines(&game)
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
    assert!(
        !printed_anywhere(&game, "Grade forced"),
        "a grade was claimed forced on a level without waves"
    );
}

#[test]
fn grade_on_a_level_with_waves_confirms_the_force_once_when_applied() {
    let mut game = game_on("arena.glb");
    type_into_console(&game, "grade rookie");

    let command = command_of(&mut game);
    let again = command_of(&mut game);

    let confirmations = console_lines(&game)
        .iter()
        .filter(|line| line.as_str() == "Grade forced: rookie")
        .count();
    assert_eq!(confirmations, 1);
    assert_eq!(command.sim.forced_grade, Some(Grade::Rookie));
    assert_eq!(again.sim.forced_grade, Some(Grade::Rookie));
    assert!(!printed_anywhere(&game, "No waves"));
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
    game.install_level(loaded, arena)
        .expect("the level installs");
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

/// A game on `file` that scatters every level it installs with the shipped rules.
fn game_with_scatter(file: &str) -> SearchlightGame {
    let config = shipped_config();
    let rules = crate::launch::load_scatter_rules(&content_root(), &[])
        .expect("the shipped scatter rules load");
    let (loaded, arena) = level_arena(file);
    let tuning = WaveTuning::default();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_level_switching(placeholder_assets(), config, tuning)
        .with_scatter_rules(Arc::new(rules));
    game.install_level(loaded, arena)
        .expect("the level installs");
    game
}

fn menu_is_empty(game: &SearchlightGame) -> bool {
    game.stage.shell().menu_mut().top().is_none()
}

/// Everything the restart of a game and the switch to a fresh level should leave equal.
fn view_and_carry_state(game: &SearchlightGame) -> String {
    format!(
        "{:?}",
        (
            (
                game.sim().player_lean(),
                game.sim().carry_pose(),
                game.sim().held_pose(),
                game.sim().player_stance(),
                game.sim().player_kick(),
            ),
            (
                game.previous_lean,
                game.previous_kick,
                game.bob,
                game.previous_bob,
            ),
            (
                game.aiming,
                game.look_scale,
                game.walking,
                game.strip_ticks_left,
                game.check_ticks_left,
            ),
        )
    )
}

#[test]
fn a_switch_mid_fight_leaves_no_trace_of_the_fight() {
    let baseline = fresh_live_shapes("proving_ground.glb");
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    for _ in 0..30 {
        step(&mut game, &mut clock);
    }
    super::test_fixtures::check_the_magazine(&mut game, &mut clock);
    for _ in 0..300 {
        if game.check_reading.is_some() {
            break;
        }
        step(&mut game, &mut clock);
        draw(&mut game, &mut renderer);
    }
    assert!(game.check_reading.is_some(), "the check never showed");
    tick_game(&mut game, &mut clock, pull_command().into());
    draw(&mut game, &mut renderer);
    game.stage.enemy_rig(0).gun_flash = 3;
    let reload = SearchlightCommand {
        reload: true,
        ..SearchlightCommand::default()
    };
    tick_game(&mut game, &mut clock, reload.into());
    draw(&mut game, &mut renderer);
    assert!(game.mode.sim().enemies_alive() > 0, "no enemy is alive");
    assert!(!game.stage.tracers.is_empty(), "no tracer is in flight");
    assert!(!game.stage.enemies.is_empty());
    assert!(game.sim().is_reloading(), "the player is not reloading");
    assert!(game.check_reading.is_some(), "no check is showing");

    switch_and_draw(&mut game, &mut clock, &mut renderer, "level proving_ground");
    draw(&mut game, &mut renderer);

    // The renderer keeps one shared mesh per effect kind once any effect of the kind has been
    // drawn, whatever the level; the shot's streak left the kite behind, which is not the old
    // level's geometry.
    let kite: Vec<[u32; 3]> = [
        [0.0f32, 0.0, 0.0],
        [0.8, -0.5, 0.0],
        [1.0, 0.0, 0.0],
        [0.8, 0.5, 0.0],
    ]
    .iter()
    .map(|p| p.map(f32::to_bits))
    .collect();
    let mut live = renderer.shapes();
    let kites = live.iter().filter(|shape| **shape == kite).count();
    assert_eq!(kites, 1, "the streak's shared mesh is kept once");
    live.retain(|shape| *shape != kite);
    assert_eq!(live, baseline);
    assert!(game.stage.tracers.is_empty(), "a tracer outlived the level");
    assert!(
        game.stage.enemies.is_empty(),
        "an enemy rig outlived the level"
    );
    assert!(!game.sim().is_reloading());
    assert_eq!(game.check_reading, None);
    assert_eq!(game.check_ticks_left, 0);
}

#[test]
fn switching_to_the_level_in_play_twice_changes_nothing_but_the_run() {
    let mut game = game_with_scatter("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    let mut fresh = game_with_scatter("arena.glb");
    step(&mut fresh, &mut clock);
    draw(&mut game, &mut renderer);
    let (shapes, count) = (renderer.shapes(), renderer.live.len());
    let pieces = game.scatter_meshes;
    assert!(pieces > 0, "the arena scatters no piece");
    for _ in 0..30 {
        step(&mut game, &mut clock);
    }
    game.mode.sim_mut().kill_enemy(0);
    step(&mut game, &mut clock);

    for _ in 0..2 {
        switch_and_draw(&mut game, &mut clock, &mut renderer, "level arena");

        assert_eq!(renderer.live.len(), count, "meshes leaked or were lost");
        assert_eq!(renderer.shapes(), shapes);
        assert_eq!(game.scatter_meshes, pieces);
        assert_eq!(
            game.mode.arena().controls.len(),
            fresh.mode.arena().controls.len()
        );
        assert_eq!(game.mode.tally(), fresh.mode.tally());
        assert_eq!(game.sim().kills(), 0);
        assert_eq!(
            game.sim().player_body().health(),
            fresh.sim().player_body().health()
        );
        assert_eq!(game.sim().player(), fresh.sim().player());
    }
}

#[test]
fn picking_a_level_from_the_death_screen_starts_a_living_player_with_input_free() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let ctx_clock = GameClock::default();
    let mut ctx = EventContext::new(&ctx_clock, None, None);
    let proving_start = start_of("proving_ground.glb");
    step(&mut game, &mut clock);
    game.mode.sim_mut().kill_player();
    step(&mut game, &mut clock);
    assert!(game.sim().player_body().is_dead());
    press_keys(&mut game, &mut ctx, &[Key::Escape]);
    press_item(&mut game, &mut ctx, "Level", is_button("Level"));
    press_item(
        &mut game,
        &mut ctx,
        "Proving ground",
        is_button("Proving ground"),
    );

    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.step(&mut game, 1);

    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.sim().player_body().is_dead(), "the player is dead");
    assert!(flat_distance(game.sim().player().position, proving_start) < 0.1);
    assert!(!game.input_captured(), "the input is still captured");
    assert!(menu_is_empty(&game));
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    assert_eq!(
        command_of(&mut game).sim.movement.forward,
        1.0,
        "forward does not move the new player"
    );
}

#[test]
fn a_level_entered_on_the_console_after_death_starts_a_living_player_with_input_free() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let ctx_clock = GameClock::default();
    let mut ctx = EventContext::new(&ctx_clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    step(&mut game, &mut clock);
    game.mode.sim_mut().kill_player();
    step(&mut game, &mut clock);
    open_the_console(&mut game, &ctx_clock);
    headless.advance(&mut game, Duration::ZERO);
    type_into_console(&game, "level proving_ground");
    headless.advance(&mut game, Duration::ZERO);
    game.route_input(&mut ctx, super::test_fixtures::BACKTICK, true, false);
    headless.advance(&mut game, Duration::ZERO);

    assert!(!game.sim().player_body().is_dead(), "the player is dead");
    assert_eq!(game.screen, Screen::Playing);
    assert!(!game.input_captured(), "the input is still captured");
    game.route_input(&mut ctx, Input::Key(Key::W), true, false);
    assert_eq!(command_of(&mut game).sim.movement.forward, 1.0);
}

#[test]
fn a_switch_with_the_gear_screen_open_leaves_no_stale_inventory_state() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut fresh = game_on("proving_ground.glb");
    step(&mut fresh, &mut clock);
    game.queued_inventory = Some(stale_move());
    step(&mut game, &mut clock);
    super::test_fixtures::open_gear_screen(&mut game);
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    super::test_fixtures::tap_keys(&mut game, &mut ctx, &[Key::ArrowRight]);
    assert!(game.selected.is_some(), "no inventory row is selected");
    assert!(
        !game.shown_inventory.is_empty(),
        "the inventory list shows no rows"
    );
    type_into_console(&game, "level proving_ground");
    let command = command_of(&mut game);
    game.queued_inventory = Some(stale_move());

    tick_game(&mut game, &mut clock, command);
    let next = command_of(&mut game);

    assert!(!game.mode.has_waves(), "the proving ground did not load");
    assert_eq!(game.screen, Screen::Playing, "the gear screen is still up");
    assert!(menu_is_empty(&game), "a list screen is still open");
    assert_eq!(game.queued_inventory, None);
    assert_eq!(next.sim.inventory, None, "a stale move reached the new sim");
    assert!(game.selected.is_none());
    assert!(
        game.shown_inventory.is_empty(),
        "the old rows are still shown"
    );
    assert_eq!(game.sim().loadout(), fresh.sim().loadout());
}

/// A move that changes the shipped kit: the magazine in rig slot 2 goes to the inventory.
fn stale_move() -> InventoryCommand {
    InventoryCommand::Move {
        from: Source::MagazineSlot(2),
        to: Place::Inventory,
    }
}

#[test]
fn a_stale_inventory_move_does_not_ride_the_switch_tick_into_the_new_sim() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut fresh = game_on("proving_ground.glb");
    step(&mut fresh, &mut clock);
    step(&mut game, &mut clock);
    assert!(
        game.sim()
            .loadout()
            .rig()
            .slots()
            .get(2)
            .is_some_and(Option::is_some),
        "the shipped kit has no magazine in rig slot 2"
    );
    game.queued_inventory = Some(stale_move());
    type_into_console(&game, "level proving_ground");
    let command = command_of(&mut game);
    assert!(command.switch.is_some() && command.sim.inventory.is_some());

    tick_game(&mut game, &mut clock, command);

    assert_eq!(
        game.sim().loadout(),
        fresh.sim().loadout(),
        "the old level's inventory move changed the new player's kit"
    );
}

#[test]
fn a_valid_level_then_an_unknown_one_in_one_frame_applies_the_valid_one() {
    let refusal = levels::choose(Some(OsStr::new("nowhere")))
        .expect_err("`nowhere` is no level")
        .to_string();
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level proving_ground");
    type_into_console(&game, "level nowhere");

    step(&mut game, &mut clock);

    assert!(!game.mode.has_waves(), "the valid request was lost");
    assert!(console_lines(&game).contains(&refusal));
}

#[test]
fn an_unknown_level_then_a_valid_one_in_one_frame_applies_the_valid_one() {
    let refusal = levels::choose(Some(OsStr::new("nowhere")))
        .expect_err("`nowhere` is no level")
        .to_string();
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level nowhere");
    type_into_console(&game, "level proving_ground");

    step(&mut game, &mut clock);

    assert!(!game.mode.has_waves(), "the valid request was lost");
    assert!(console_lines(&game).contains(&refusal));
}

#[test]
fn two_valid_levels_in_one_frame_switch_once_to_the_last() {
    let parkour = level_arena("parkour.glb").1.player_spawn;
    let proving = level_arena("proving_ground.glb").1.player_spawn;
    assert_ne!(parkour, proving, "the levels start in one place");
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "level proving_ground");
    type_into_console(&game, "level parkour");

    step(&mut game, &mut clock);

    assert_eq!(game.mode.arena().player_spawn, parkour);
    let switched: Vec<String> = console_lines(&game)
        .into_iter()
        .filter(|line| line.starts_with("Level:"))
        .collect();
    assert_eq!(switched, ["Level: parkour"]);
}

#[test]
fn switching_through_the_level_list_back_and_forth_is_stable_and_leaves_no_menu() {
    let mut game = game_on("arena.glb");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut renderer = LiveMeshes::default();
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    draw(&mut game, &mut renderer);
    let arena_shapes = renderer.shapes();
    let mut proving_shapes = None;

    for round in 0..3 {
        for (display, is_arena) in [("Proving ground", false), ("Arena", true)] {
            press_keys(&mut game, &mut ctx, &[Key::Escape]);
            press_item(&mut game, &mut ctx, "Level", is_button("Level"));
            press_item(&mut game, &mut ctx, display, is_button(display));
            headless.step(&mut game, 1);
            draw(&mut game, &mut renderer);

            assert_eq!(game.screen, Screen::Playing, "round {round} {display}");
            assert!(menu_is_empty(&game), "round {round} {display}");
            assert_eq!(game.mode.has_waves(), is_arena, "round {round} {display}");
            if is_arena {
                assert_eq!(renderer.shapes(), arena_shapes, "round {round}");
            } else {
                let first = proving_shapes.get_or_insert_with(|| renderer.shapes());
                assert_eq!(&renderer.shapes(), first, "round {round}");
            }
        }
    }
}

#[test]
fn a_switch_drops_the_impact_marks_left_on_the_old_levels_walls() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    step(&mut game, &mut clock);
    game.stage.react(
        &Feedback::Impact {
            point: Vec3::new(1.0, 1.0, 1.0),
            normal: Vec3::Y,
        },
        None,
    );
    assert_eq!(game.stage.scene.effects_mut().live(), 1, "no mark was laid");

    type_into_console(&game, "level proving_ground");
    step(&mut game, &mut clock);

    assert_eq!(game.stage.scene.effects_mut().live(), 0);
}

#[test]
fn a_switch_resets_lean_aim_and_the_carry_as_a_restart_does() {
    let drive = |game: &mut SearchlightGame, clock: &mut GameClock| {
        super::test_fixtures::hold_aim(game);
        crate::test_support::press(game.input_mut(), SearchlightAction::LeanLeft);
        let low = SearchlightCommand {
            low_ready: Some(CarryRequest::Lower),
            ..SearchlightCommand::default()
        };
        step(game, clock);
        tick_game(game, clock, low.into());
        for _ in 0..20 {
            step(game, clock);
        }
    };
    let mut switched = game_on("arena.glb");
    let mut restarted = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    drive(&mut switched, &mut clock);
    drive(&mut restarted, &mut clock);
    assert_ne!(switched.sim().player_lean(), Lean::default(), "no lean");
    assert!(switched.aiming && switched.lean_side.is_some());

    type_into_console(&switched, "level arena");
    // The switch tick starts the new life on no input, as the restart tick below does; the step
    // after it reads the held keys, as the one after the restart does.
    step(&mut switched, &mut clock);
    step(&mut switched, &mut clock);
    restarted.mode.sim_mut().kill_player();
    tick_game(&mut restarted, &mut clock, GameCommand::default());
    let restart = SearchlightCommand {
        restart: true,
        ..SearchlightCommand::default()
    };
    tick_game(&mut restarted, &mut clock, restart.into());
    step(&mut restarted, &mut clock);

    assert_eq!(
        view_and_carry_state(&switched),
        view_and_carry_state(&restarted)
    );
}

/// What a tick of input would change about a new sim: where the player stands, the magazine and
/// whether a reload runs.
fn sim_after_one_tick(game: &SearchlightGame) -> String {
    format!(
        "{:?}",
        (
            game.sim().player(),
            game.sim().magazine_reading(),
            game.sim().is_reloading(),
        )
    )
}

#[test]
fn the_command_sampled_for_the_old_level_does_not_reach_the_new_sim() {
    let mut fresh = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    tick_game(&mut fresh, &mut clock, GameCommand::default());
    let mut game = game_on("arena.glb");
    for _ in 0..30 {
        step(&mut game, &mut clock);
    }
    type_into_console(&game, "level arena");
    let mut command = command_of(&mut game);
    command.sim = SearchlightCommand {
        movement: moho_physics::movement::CharacterCommand {
            forward: 1.0,
            jump: true,
            ..Default::default()
        },
        fire: true,
        fire_held: true,
        reload: true,
        crouch: true,
        ..SearchlightCommand::default()
    };
    assert!(command.switch.is_some());

    tick_game(&mut game, &mut clock, command);

    assert_eq!(sim_after_one_tick(&game), sim_after_one_tick(&fresh));
}

#[test]
fn the_host_levels_still_ride_the_switch_tick() {
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    type_into_console(&game, "tgm 1");
    type_into_console(&game, "grade veteran");
    type_into_console(&game, "level arena");
    let command = command_of(&mut game);
    assert!(command.sim.god_mode && command.switch.is_some());

    tick_game(&mut game, &mut clock, command);
    let next = command_of(&mut game);

    assert!(next.sim.god_mode);
    assert_eq!(next.sim.forced_grade, Some(Grade::Veteran));
}

/// Scatter rules whose one rule has a piece that stages and a second whose model is nowhere.
fn rules_whose_second_piece_fails() -> Arc<moho_core::content::Definitions<moho_level::ScatterRule>>
{
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(
        dir.path().join("scatter.toml"),
        "[grass]\nmaterial = \"grass\"\ndensity = 4.0\npieces = [{ model = \"scatter/grass_clump.glb\" }, { model = \"scatter/not_there.glb\" }]\n",
    )
    .expect("the rules are written");
    Arc::new(crate::launch::load_scatter_rules(dir.path(), &[]).expect("the rules parse"))
}

#[test]
fn a_scatter_piece_that_fails_after_one_staged_is_removed_by_the_next_switch() {
    let (loaded, arena) = level_arena("arena.glb");
    let config = shipped_config();
    let tuning = WaveTuning::default();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_level_switching(placeholder_assets(), config, tuning)
        .with_scatter_rules(rules_whose_second_piece_fails());
    let error = game
        .install_level(loaded, arena)
        .expect_err("the second piece fails");
    assert_eq!(error.model, "scatter/not_there.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let mut renderer = LiveMeshes::default();
    assert!(game.scatter_meshes > 0, "the staged piece is not tracked");
    let baseline = fresh_live_shapes("proving_ground.glb");
    game.scatter_rules = None;

    switch_and_draw(&mut game, &mut clock, &mut renderer, "level proving_ground");
    draw(&mut game, &mut renderer);

    assert_eq!(renderer.shapes(), baseline);
    assert_eq!(game.scatter_meshes, 0);
}

#[cfg(unix)]
#[test]
fn a_level_path_that_is_not_utf8_is_refused_and_keeps_the_level() {
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join(OsStr::from_bytes(b"borrowed\xff.glb"));
    std::fs::copy(assets_root().join("proving_ground.glb"), &path).expect("the copy is made");
    assert!(path.to_str().is_none(), "the path is utf-8");
    let mut game = game_on("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);

    game.request_level(&crate::levels::LevelChoice::Path(path));
    let command = command_of(&mut game);
    tick_game(&mut game, &mut clock, command.clone());

    assert_eq!(command.switch, None, "a path the step cannot record queued");
    assert!(game.mode.has_waves(), "the arena was left");
    assert!(
        printed_anywhere(&game, "not UTF-8"),
        "no refusal printed: {:?}",
        console_lines(&game)
    );
}

#[test]
fn launched_on_the_arena_every_listed_level_can_be_switched_to() {
    for level in LEVELS {
        let mut game = game_on("arena.glb");
        let mut clock = GameClock::new(0.0, 1.0, 1.0);

        type_into_console(&game, &format!("level {}", level.name));
        step(&mut game, &mut clock);

        let (_, expected) = level_arena(level.file);
        assert_eq!(
            game.mode.arena().meshes.len(),
            expected.meshes.len(),
            "{}: the level did not load: {:?}",
            level.name,
            console_lines(&game)
        );
        assert!(
            !printed_anywhere(&game, "lacks"),
            "{}: {:?}",
            level.name,
            console_lines(&game)
        );
    }
}

#[test]
fn a_scatter_piece_that_fails_on_a_switch_prints_and_keeps_the_new_level() {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::copy(
        assets_root().join("arena.glb"),
        dir.path().join("arena.glb"),
    )
    .expect("the copy is made");
    let mut game = game_with_scatter("arena.glb");
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    game.keeper
        .as_mut()
        .expect("the game keeps what a switch needs")
        .assets =
        moho_core::assets::AssetRoots::placeholders(dir.path()).expect("the temp folder exists");
    game.mode.sim_mut().kill_enemy(0);
    step(&mut game, &mut clock);
    assert!(game.mode.score() > 0, "the kill scored nothing");

    type_into_console(&game, "level arena");
    step(&mut game, &mut clock);

    assert_eq!(game.mode.score(), 0, "the switch did not carry on");
    assert!(
        printed_anywhere(&game, "Scatter piece refused"),
        "{:?}",
        console_lines(&game)
    );
}

#[test]
fn install_level_returns_the_scatter_error_for_the_launch_to_exit_on() {
    let dir = tempfile::tempdir().expect("temp folder");
    let mut game = game_with_scatter("arena.glb");
    game.keeper
        .as_mut()
        .expect("the game keeps what a switch needs")
        .assets =
        moho_core::assets::AssetRoots::placeholders(dir.path()).expect("the temp folder exists");
    let (loaded, arena) = level_arena("arena.glb");

    let result = game.install_level(loaded, arena);

    assert!(result.is_err(), "a refused piece was swallowed");
}

#[test]
fn rules_without_asset_roots_skip_scatter_and_say_so() {
    let (loaded, arena) = level_arena("arena.glb");
    let config = shipped_config();
    let rules = crate::launch::load_scatter_rules(&content_root(), &[])
        .expect("the shipped scatter rules load");
    let mode = ArenaMode::for_level(Arc::clone(&arena), config, WaveTuning::default());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_scatter_rules(Arc::new(rules));

    game.install_level(loaded, arena)
        .expect("a skipped scatter is not an error");

    assert_eq!(game.scatter_meshes, 0);
    assert!(
        printed_anywhere(&game, "Scatter skipped"),
        "{:?}",
        console_lines(&game)
    );
}

/// A folder holding a level `baked.glb` (a 60 m floor and a player spawn at the origin) with a
/// bake of one 2 m rock 3 m ahead of the spawn, and, when `with_rock` is set, the rock's model.
fn baked_level_folder(with_rock: bool) -> tempfile::TempDir {
    use crate::test_support::{box_glb, rock_glb, solid_bake};
    use moho_level::{BakedPiece, CellCoord};

    let dir = tempfile::tempdir().expect("temp folder");
    let level = box_glb(
        "floor",
        Vec3::new(-30.0, -1.0, -30.0),
        Vec3::new(30.0, 0.0, 30.0),
        &["player_spawn"],
    );
    std::fs::write(dir.path().join("baked.glb"), level).expect("write the level");
    let piece = BakedPiece {
        rule: 0,
        piece: 0,
        cell: CellCoord { x: 0, z: 0 },
        position: Vec3::new(0.0, 0.0, 3.0),
        yaw: 0.0,
        scale: 1.0,
    };
    let bake = postcard::to_allocvec(&solid_bake(&["rock.glb"], vec![piece])).expect("serialises");
    std::fs::write(dir.path().join("baked.scatter.bake"), bake).expect("write the bake");
    if with_rock {
        std::fs::write(dir.path().join("rock.glb"), rock_glb()).expect("write the rock");
    }
    dir
}

/// A game on the shipped arena whose switches resolve models from the shipped placeholders and
/// then `folder`.
fn game_reading(folder: &tempfile::TempDir) -> SearchlightGame {
    let assets = placeholder_assets()
        .with_folder(folder.path())
        .expect("the folder exists");
    let config = shipped_config();
    let (loaded, arena) = level_arena("arena.glb");
    let tuning = WaveTuning::default();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_level_switching(assets, config, tuning);
    game.install_level(loaded, arena)
        .expect("the level installs");
    game
}

#[test]
fn a_switch_to_a_level_with_a_baked_rock_puts_the_rock_in_the_world() {
    let folder = baked_level_folder(true);
    let mut game = game_reading(&folder);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let arena_start = start_of("arena.glb");
    assert!(
        flat_distance(arena_start, Vec3::ZERO) > 1.0,
        "the arena starts the player where the fixture level does"
    );
    type_into_console(
        &game,
        &format!("level {}", folder.path().join("baked.glb").display()),
    );

    step(&mut game, &mut clock);

    assert!(
        flat_distance(game.sim().player().position, Vec3::ZERO) < 0.1,
        "the switch to the baked level was refused: {:?}",
        console_lines(&game)
    );
    let hit = game.sim().world().cast_ray(&RayQuery {
        origin: Vec3::new(0.0, 1.0, 1.0),
        direction: Vec3::Z,
        max_distance: 10.0,
        ignore: None,
    });
    let hit = hit.expect("the baked rock is in the world after the switch");
    assert!((hit.distance - 1.0).abs() < 0.05, "{}", hit.distance);
}

#[test]
fn a_switch_to_a_baked_level_whose_rock_model_is_missing_refuses_naming_it() {
    let folder = baked_level_folder(false);
    let mut game = game_reading(&folder);
    let mut clock = GameClock::new(0.0, 1.0, 1.0);
    let before = game.sim().player().position;
    type_into_console(
        &game,
        &format!("level {}", folder.path().join("baked.glb").display()),
    );

    step(&mut game, &mut clock);

    assert!(
        flat_distance(game.sim().player().position, before) < 0.1,
        "the level changed although a piece model is missing"
    );
    assert!(
        printed_anywhere(&game, "rock.glb"),
        "{:?}",
        console_lines(&game)
    );
}
