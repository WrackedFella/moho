//! The FPS prototype binary: loads a level by name or path and runs the fixed-tick loop.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use moho_app::{AppConfig, LoopConfig, split_fullscreen_binding};
use moho_core::prefs::Prefs;
use moho_level::LoadedLevel;
use moho_ui_shell::UiShell;
use searchlight::arena::{Arena, ArenaMarkers, arena_mesh_id, baked_solids};
use searchlight::console_commands;
use searchlight::debug_settings::DebugSettings;
use searchlight::game::{SearchlightGame, WINDOW_TITLE, start_window_mode};
use searchlight::input::{build_action_map, load_bindings};
use searchlight::launch;
use searchlight::levels;
use searchlight::mode::ArenaMode;
use searchlight::wave::WaveTuning;
use searchlight::{TICK_HZ, prefs_path, split_console_binding};

/// The folder holding the running executable.
fn executable_folder() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    exe.parent().map(Path::to_owned).ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "the executable path has no parent folder",
        )
    })
}

#[expect(clippy::too_many_lines, reason = "existing debt")]
fn main() -> Result<ExitCode, Box<dyn Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .init();

    let exe_dir = match executable_folder() {
        Ok(dir) => dir,
        Err(error) => {
            tracing::error!(%error, "Executable folder unknown");
            return Ok(ExitCode::FAILURE);
        }
    };
    let install = match launch::locate(&exe_dir) {
        Ok(install) => install,
        Err(error) => {
            tracing::error!(%error, "Shipped folders not found");
            return Ok(ExitCode::FAILURE);
        }
    };
    let launch = match launch::parse(std::env::args_os().skip(1)) {
        Ok(launch) => launch,
        Err(error) => {
            tracing::error!(%error, "Launch arguments refused");
            return Ok(ExitCode::FAILURE);
        }
    };
    let assets = match launch::asset_roots(&launch, &install.root().join("assets")) {
        Ok(assets) => assets,
        Err(error) => {
            tracing::error!(%error, "Asset folder refused");
            return Ok(ExitCode::FAILURE);
        }
    };

    let (prefs, prefs_warnings) = Prefs::load_from(&prefs_path());
    for warning in prefs_warnings {
        tracing::warn!(%warning, "Preferences load fallback");
    }
    let choice = match levels::choose(launch.level.as_deref()) {
        Ok(choice) => choice,
        Err(error) => {
            tracing::error!(%error, "Level not found");
            return Ok(ExitCode::FAILURE);
        }
    };
    let (level_file, shot_sound) = match launch::resolve_shipped(&choice, &assets) {
        Ok(files) => files,
        Err(error) => {
            tracing::error!(%error, "Asset not found");
            return Ok(ExitCode::FAILURE);
        }
    };
    let named = |error: &dyn Error| format!("{}: {error}", level_file.display());
    let loaded = LoadedLevel::open(&level_file, None, arena_mesh_id(0)).map_err(|e| named(&e))?;
    let markers = ArenaMarkers::from_level(loaded.level()).map_err(|e| named(&e))?;
    let solids = baked_solids(loaded.level(), &assets).map_err(|e| named(&e))?;
    let arena =
        Arc::new(Arena::from_level(loaded.level(), &markers, solids).map_err(|e| named(&e))?);
    // The level loads first: what its controls give must be defined, and its rounds checked,
    // with the content.
    let gives = launch::switchable_gives(&arena, &assets);
    let config = match launch::load_start_kit_with_gives(
        &install.root().join("content"),
        prefs.content_mods(),
        &gives,
    ) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(%error, "Content failed to load");
            return Ok(ExitCode::FAILURE);
        }
    };
    let fist = match launch::load_fist(&install.root().join("content"), prefs.content_mods()) {
        Ok(fist) => fist,
        Err(error) => {
            tracing::error!(%error, "Content failed to load");
            return Ok(ExitCode::FAILURE);
        }
    };
    let scatter_rules =
        match launch::load_scatter_rules(&install.root().join("content"), prefs.content_mods()) {
            Ok(rules) => rules,
            Err(error) => {
                tracing::error!(%error, "Content failed to load");
                return Ok(ExitCode::FAILURE);
            }
        };
    let callout_sounds = match launch::resolve_callouts(&assets) {
        Ok(files) => files,
        Err(error) => {
            tracing::error!(%error, "Asset not found");
            return Ok(ExitCode::FAILURE);
        }
    };
    let (held, gaits) =
        match launch::load_held_models(&assets, config.character_body.standing.eye_height) {
            Ok(loaded) => loaded,
            Err(error) => {
                tracing::error!(%error, "Player body refused");
                return Ok(ExitCode::FAILURE);
            }
        };
    let mode = ArenaMode::for_level(arena.clone(), config.clone(), WaveTuning::default())
        .with_player_body(Arc::clone(&held.body), gaits.player)
        .with_enemy_body(Arc::clone(&held.full_body), gaits.full);
    let (toggle_keys, bindings_section) = split_fullscreen_binding(prefs.bindings());
    let (console_section, game_section) = split_console_binding(&bindings_section);
    let bindings = load_bindings(&game_section, prefs.action_modes());
    let actions = build_action_map(bindings, &prefs);
    let window_mode = start_window_mode(prefs.window_mode());
    let debug_settings = DebugSettings::new(prefs, prefs_path());
    let (console, console_warnings) = console_commands::console(&console_section);
    for warning in console_warnings {
        tracing::warn!(?warning, "console binding");
    }
    let mut game = SearchlightGame::new(mode, actions)
        .with_shell(UiShell::new(console))
        .with_debug_settings(debug_settings)
        .with_level_switching(assets, config, WaveTuning::default())
        .with_scatter_rules(Arc::new(scatter_rules))
        .with_shot_sound(&shot_sound)
        .with_held_body(held)
        .with_fist(fist)
        .with_main_menu();
    if let levels::LevelChoice::Named(level) = &choice {
        game = game.with_level_name(level.name);
    }
    if let Err(error) = game.install_level(loaded, arena) {
        tracing::error!(%error, "Scatter piece refused");
        return Ok(ExitCode::FAILURE);
    }
    let game = callout_sounds.iter().fold(game, |game, (kind, path)| {
        game.with_callout_sound(*kind, path)
    });

    moho_app::run(
        game,
        AppConfig {
            window_title: WINDOW_TITLE.to_owned(),
            loop_config: LoopConfig::new(TICK_HZ),
            init_audio: true,
            ui_click: None,
            toggle_keys,
            window_mode,
        },
    )?;
    Ok(ExitCode::SUCCESS)
}
