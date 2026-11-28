//! Checks the character body of an art folder over the placeholders:
//! `cargo run -p searchlight --example check_body -- <art folder>`.
//! With no folder it checks the placeholders alone. After the body check it runs the head bob
//! check on the player's body. Exits non-zero when the body is refused.

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use moho_core::assets::AssetRoots;
use searchlight::assets_root;
use searchlight::body::{PLAYER_BODY, check, load};
use searchlight::fp_body::{BobRun, bob_check};
use searchlight::tuning::SHIPPED_BODY;

fn run() -> Result<String, Box<dyn Error>> {
    let mut roots = AssetRoots::placeholders(&assets_root())?;
    if let Some(folder) = std::env::args_os().nth(1) {
        roots = roots.with_folder(Path::new(&folder))?;
    }
    let report = check(&roots, SHIPPED_BODY.standing.eye_height)?;
    let player_body = load(&roots, PLAYER_BODY)?;
    bob_check(&player_body, &BobRun::shipped())?;
    Ok(format!("{report}\nhead bob check: passed"))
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
