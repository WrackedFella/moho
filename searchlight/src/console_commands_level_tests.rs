//! The `level` console command: what it queues and what it says.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::path::PathBuf;

use moho_ui_shell::Console;

use crate::console_commands::{ConsoleCommand, console};
use crate::levels::{self, LEVELS, LevelChoice};

fn last_line(console: &Console<ConsoleCommand>) -> String {
    console
        .output()
        .lines()
        .back()
        .cloned()
        .expect("the console printed something")
}

fn printed(console: &Console<ConsoleCommand>) -> Vec<String> {
    console.output().lines().iter().cloned().collect()
}

#[test]
fn level_with_a_name_queues_that_level() {
    let (mut console, _) = console(&BTreeMap::new());

    for level in LEVELS {
        console.submit(&format!("level {}", level.name));

        assert_eq!(
            console.take_commands(),
            vec![ConsoleCommand::Level(LevelChoice::Named(level))],
            "{}",
            level.name
        );
    }
}

#[test]
fn level_with_an_unknown_name_lists_the_levels() {
    let (mut console, _) = console(&BTreeMap::new());
    let refusal = levels::choose(Some(OsStr::new("nowhere")))
        .expect_err("`nowhere` is no level")
        .to_string();

    console.submit("level nowhere");

    assert_eq!(console.take_commands(), vec![]);
    assert_eq!(last_line(&console), refusal);
    for level in LEVELS {
        assert!(refusal.contains(level.name), "{refusal}");
    }
}

#[test]
fn level_joins_a_path_with_spaces() {
    let (mut console, _) = console(&BTreeMap::new());

    console.submit("level my maps/de_x.glb");

    assert_eq!(
        console.take_commands(),
        vec![ConsoleCommand::Level(LevelChoice::Path(PathBuf::from(
            "my maps/de_x.glb"
        )))]
    );
}

#[test]
fn level_without_an_argument_prints_its_usage() {
    let (mut console, _) = console(&BTreeMap::new());

    console.submit("level");

    assert!(console.take_commands().is_empty());
    assert_eq!(last_line(&console), "Usage: level <name|path.glb>");
}

#[test]
fn level_accepts_a_gltf_path() {
    let (mut console, _) = console(&BTreeMap::new());

    for path in ["maps/local/de_x.glb", "borrowed.gltf", "MAP.GLB"] {
        console.submit(&format!("level {path}"));

        assert_eq!(
            console.take_commands(),
            vec![ConsoleCommand::Level(LevelChoice::Path(PathBuf::from(
                path
            )))],
            "{path}"
        );
    }
}

#[test]
fn help_lists_level() {
    let (mut console, _) = console(&BTreeMap::new());

    console.submit("help");

    let lines = printed(&console);
    assert!(
        lines.iter().any(|line| line.starts_with("  level ")),
        "{lines:?}"
    );
}
