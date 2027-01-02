//! Checks the character body of an art folder over the placeholders:
//! `cargo run -p searchlight --example check_body -- <art folder>`.
//! With no folder it checks the placeholders alone. After the body check it runs the head bob
//! check on the player's body, then the bore, grip and seat checks and the low stance check on the
//! held models. Exits non-zero when the body is refused.

use std::error::Error;
use std::io::Write;
use std::path::Path;
use std::process::ExitCode;

use moho_core::assets::AssetRoots;
use searchlight::assets_root;
use searchlight::body::check;
use searchlight::fp_body::{
    BobRun, WorkPoses, bob_check, finger_report, low_stance_check, work_pose_check,
};
use searchlight::launch::load_held_models;
use searchlight::tuning::SHIPPED_BODY;

fn run() -> Result<String, Box<dyn Error>> {
    let mut roots = AssetRoots::placeholders(&assets_root())?;
    if let Some(folder) = std::env::args_os().nth(1) {
        roots = roots.with_folder(Path::new(&folder))?;
    }
    let report = check(&roots, SHIPPED_BODY.standing.eye_height)?;
    let shown = report.to_string();
    let (model, gaits) = report.into_player_body();
    bob_check(&model, &gaits, &BobRun::shipped())?;
    let fingers = finger_report(&model);
    let (held, _) = load_held_models(&roots, SHIPPED_BODY.standing.eye_height)?;
    low_stance_check(&held)?;
    work_pose_check(&held, &WorkPoses::SHIPPED)?;
    Ok(format!(
        "{shown}\nhead bob check: passed\nbore, grip and seat checks: passed\n\
         low stance check: passed\nwork pose check: passed\n{fingers}"
    ))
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
