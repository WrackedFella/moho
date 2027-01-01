//! Bakes a level's gameplay scatter pieces; the contract is documented on [`moho_level::bake`].

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    moho_level::bake::run(&args, &mut std::io::stdout(), &mut std::io::stderr())
}
