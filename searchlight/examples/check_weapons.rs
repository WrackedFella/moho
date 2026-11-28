//! Checks the weapon models of an art folder over the placeholders:
//! `cargo run -p searchlight --example check_weapons -- <art folder>`.
//! With no folder it checks the placeholders alone. Exits non-zero when a weapon is refused.

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use moho_core::assets::AssetRoots;
use searchlight::assets_root;
use searchlight::weapon_model::check;

fn run() -> Result<String, Box<dyn Error>> {
    let mut roots = AssetRoots::placeholders(&assets_root())?;
    if let Some(folder) = std::env::args_os().nth(1) {
        roots = roots.with_folder(Path::new(&folder))?;
    }
    let report = check(&roots)?;
    Ok(report.to_string())
}

fn main() -> ExitCode {
    match run() {
        Ok(report) => {
            if writeln!(std::io::stdout(), "{report}").is_err() {
                return ExitCode::FAILURE;
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
