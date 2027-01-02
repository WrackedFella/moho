//! Picking a level on the main menu: Play opens the list of levels, a pick starts play on it, and
//! Back or a level that fails to load leaves the player on the menu.

use moho_app::{GameClock, HeadlessLoop, LoopConfig};
use moho_input::bindings::ActionBindings;
use moho_level::LoadedLevel;

use super::test_fixtures::{is_button, labels, press_item, type_into_console};
use super::*;
use crate::arena::{Arena, ArenaMarkers, arena_mesh_id};
use crate::levels::LEVELS;
use crate::sim::SimConfig;
use crate::test_support::placeholder_assets;
use crate::wave::WaveTuning;
use crate::{assets_root, content_root};

const EMPTY_LEVEL: &str = r#"{"asset":{"version":"2.0"}}"#;

/// The labels of the main menu's own screen.
const MAIN: [&str; 5] = ["Play", "Continue", "Load", "Settings", "Quit"];

/// The shipped level `file` opened the way the binary opens its first one.
fn level_arena(file: &str) -> (LoadedLevel, Arc<Arena>) {
    let loaded = LoadedLevel::open(&assets_root().join(file), None, arena_mesh_id(0))
        .unwrap_or_else(|error| panic!("{file}: {error}"));
    let markers =
        ArenaMarkers::from_level(loaded.level()).unwrap_or_else(|error| panic!("{file}: {error}"));
    let arena = Arc::new(
        Arena::from_level(loaded.level(), &markers, Vec::new())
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

/// A game on the main menu, launched on the shipped level `file`, whose switches resolve level
/// names against `assets`.
fn menu_game_with_assets(file: &str, assets: moho_core::assets::AssetRoots) -> SearchlightGame {
    let (loaded, arena) = level_arena(file);
    let config = shipped_config();
    let tuning = WaveTuning::default();
    let mode = ArenaMode::for_level(Arc::clone(&arena), config.clone(), tuning.clone());
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0))
        .with_main_menu()
        .with_level_switching(assets, config, tuning);
    game.install_level(loaded, arena)
        .expect("the level installs");
    game
}

fn menu_game_on(file: &str) -> SearchlightGame {
    menu_game_with_assets(file, placeholder_assets())
}

/// Where the player stands when the shipped level `file` starts.
fn start_of(file: &str) -> Vec3 {
    crate::sim::SearchlightSim::start(level_arena(file).1, shipped_config())
        .player()
        .position
}

fn flat_distance(a: Vec3, b: Vec3) -> f32 {
    Vec3::new(a.x - b.x, 0.0, a.z - b.z).length()
}

/// The game's own command as a [`GameCommand`], whichever type that is.
fn command_of(game: &mut SearchlightGame) -> GameCommand {
    let command: GameCommand = game.command();
    command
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

fn menu_is_empty(game: &SearchlightGame) -> bool {
    game.stage.shell().menu_mut().top().is_none()
}

fn display_of(name: &str) -> &'static str {
    LEVELS
        .iter()
        .find(|level| level.name == name)
        .unwrap_or_else(|| panic!("`{name}` is no listed level"))
        .display
}

/// Chooses Play on the main menu and checks that the list of levels opened instead of play.
fn open_the_level_list(game: &mut SearchlightGame, ctx: &mut EventContext<'_>) {
    press_item(game, ctx, "Play", is_button("Play"));
    assert_eq!(
        game.screen,
        Screen::MainMenu,
        "Play started play instead of opening the level list"
    );
    assert!(
        labels(game).iter().any(|label| label == "Back"),
        "the list of levels did not open: {:?}",
        labels(game)
    );
}

#[test]
fn picking_proving_ground_from_the_main_menu_starts_play_there() {
    let mut game = menu_game_on("arena.glb");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    let proving_start = start_of("proving_ground.glb");
    headless.advance(&mut game, Duration::ZERO);
    assert!(headless.paused(), "the main menu did not pause the loop");
    assert!(game.mode.has_waves(), "the game did not start on the arena");
    open_the_level_list(&mut game, &mut ctx);

    press_item(
        &mut game,
        &mut ctx,
        "Proving ground",
        is_button("Proving ground"),
    );
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::Playing, "the pick did not start play");
    assert!(!game.mode.has_waves(), "the proving ground did not load");
    assert!(
        flat_distance(game.sim().player().position, proving_start) < 0.1,
        "the player is not at the proving ground's spawn"
    );
    assert!(menu_is_empty(&game), "a menu screen is still open");
    assert!(game.stage.cursor_captured, "the cursor was not captured");
    assert_eq!(headless.next_tick(), 0, "a tick ran before play started");
}

#[test]
fn play_lists_every_level_by_display_name() {
    let mut game = menu_game_on("arena.glb");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);

    open_the_level_list(&mut game, &mut ctx);

    let shown = labels(&game);
    for level in LEVELS {
        let times = shown
            .iter()
            .filter(|label| label.as_str() == level.display)
            .count();
        assert_eq!(
            times, 1,
            "{} is listed {times} times in {shown:?}",
            level.display
        );
    }
}

#[test]
fn back_from_the_main_menu_level_list_shows_the_main_menu_and_starts_nothing() {
    let mut game = menu_game_on("arena.glb");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    open_the_level_list(&mut game, &mut ctx);

    press_item(&mut game, &mut ctx, "Back", is_button("Back"));
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::MainMenu);
    assert_eq!(labels(&game), MAIN);
    assert_eq!(headless.next_tick(), 0, "a tick ran");
    assert!(headless.paused(), "the loop left the main menu's pause");
    assert!(game.mode.has_waves(), "the arena was left");
    assert!(!game.stage.cursor_captured, "the cursor was captured");
    assert_eq!(command_of(&mut game).switch, None, "a switch was queued");
    assert!(
        !printed_anywhere(&game, "Level:"),
        "a level was loaded: {:?}",
        console_lines(&game)
    );
}

#[test]
fn picking_the_launch_level_enters_play_without_a_switch() {
    let mut game = menu_game_on("arena.glb").with_level_name("arena");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    open_the_level_list(&mut game, &mut ctx);

    press_item(
        &mut game,
        &mut ctx,
        display_of("arena"),
        is_button(display_of("arena")),
    );
    let queued = command_of(&mut game).switch;
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::Playing, "the pick did not start play");
    assert_eq!(queued, None, "the loaded level was queued for a reload");
    assert!(game.mode.has_waves(), "the arena was left");
    assert!(
        !printed_anywhere(&game, "Level:"),
        "the level was reloaded: {:?}",
        console_lines(&game)
    );
    assert!(game.stage.cursor_captured, "the cursor was not captured");
}

#[test]
fn a_level_that_fails_to_load_keeps_the_main_menu_open() {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("parkour.glb"), EMPTY_LEVEL)
        .expect("the broken level is written");
    let assets = placeholder_assets()
        .with_folder(dir.path())
        .expect("the override folder exists");
    let mut game = menu_game_with_assets("arena.glb", assets).with_level_name("arena");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    let arena_start = game.sim().player().position;
    headless.advance(&mut game, Duration::ZERO);
    open_the_level_list(&mut game, &mut ctx);

    press_item(
        &mut game,
        &mut ctx,
        display_of("parkour"),
        is_button(display_of("parkour")),
    );
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::MainMenu, "play started on a bad level");
    assert!(!menu_is_empty(&game), "the menu was closed");
    assert!(headless.paused(), "the loop left the main menu's pause");
    assert_eq!(headless.next_tick(), 0, "a tick ran");
    assert!(game.mode.has_waves(), "the arena was left");
    assert_eq!(game.sim().player().position, arena_start);
    assert!(
        printed_anywhere(&game, "parkour.glb"),
        "no error names the file: {:?}",
        console_lines(&game)
    );
    assert!(!game.stage.cursor_captured, "the cursor was captured");
    assert_eq!(
        command_of(&mut game).switch,
        None,
        "the refusal was retried"
    );
}

#[test]
fn a_level_command_on_the_main_menu_switches_but_does_not_start_play() {
    let mut game = menu_game_on("arena.glb");
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    type_into_console(&game, "level proving_ground");

    headless.advance(&mut game, Duration::ZERO);

    assert!(!game.mode.has_waves(), "the switch did not apply");
    assert_eq!(game.screen, Screen::MainMenu, "the console started play");
    assert!(!menu_is_empty(&game), "the menu was closed");
    assert!(headless.paused(), "the loop left the main menu's pause");
    assert!(!game.stage.cursor_captured, "the cursor was captured");
}

#[test]
fn a_console_level_after_a_failed_main_menu_pick_does_not_start_play() {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("parkour.glb"), EMPTY_LEVEL)
        .expect("the broken level is written");
    let assets = placeholder_assets()
        .with_folder(dir.path())
        .expect("the override folder exists");
    let mut game = menu_game_with_assets("arena.glb", assets);
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    open_the_level_list(&mut game, &mut ctx);
    press_item(
        &mut game,
        &mut ctx,
        display_of("parkour"),
        is_button(display_of("parkour")),
    );
    headless.advance(&mut game, Duration::ZERO);
    assert!(game.mode.has_waves(), "the broken level loaded");
    assert_eq!(game.screen, Screen::MainMenu);
    type_into_console(&game, "level proving_ground");

    headless.advance(&mut game, Duration::ZERO);

    assert!(!game.mode.has_waves(), "the console switch did not apply");
    assert_eq!(game.screen, Screen::MainMenu, "the console started play");
    assert!(headless.paused(), "the loop left the main menu's pause");
}

#[test]
fn picking_the_launch_level_after_a_console_switch_switches_back_to_it() {
    let mut game = menu_game_on("arena.glb").with_level_name("arena");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    type_into_console(&game, "level proving_ground");
    headless.advance(&mut game, Duration::ZERO);
    assert!(!game.mode.has_waves(), "the console switch did not apply");
    assert_eq!(game.screen, Screen::MainMenu);
    open_the_level_list(&mut game, &mut ctx);

    press_item(
        &mut game,
        &mut ctx,
        display_of("arena"),
        is_button(display_of("arena")),
    );
    headless.advance(&mut game, Duration::ZERO);

    assert!(game.mode.has_waves(), "play started on the proving ground");
    assert_eq!(game.screen, Screen::Playing);
}

#[test]
fn picking_the_loaded_level_after_another_cancels_the_queued_switch() {
    let mut game = menu_game_on("arena.glb").with_level_name("arena");
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    let mut headless = HeadlessLoop::new(LoopConfig::new(60));
    headless.advance(&mut game, Duration::ZERO);
    open_the_level_list(&mut game, &mut ctx);
    press_item(
        &mut game,
        &mut ctx,
        "Proving ground",
        is_button("Proving ground"),
    );

    press_item(
        &mut game,
        &mut ctx,
        display_of("arena"),
        is_button(display_of("arena")),
    );
    headless.advance(&mut game, Duration::ZERO);
    headless.advance(&mut game, Duration::ZERO);

    assert_eq!(game.screen, Screen::Playing, "the pick did not start play");
    assert!(
        game.mode.has_waves(),
        "the abandoned pick switched the level"
    );
    assert!(
        !printed_anywhere(&game, "Level:"),
        "a switch applied: {:?}",
        console_lines(&game)
    );
}
