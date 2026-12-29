//! The real `bake_scatter` binary, so its `main` is held to the contract too.

use std::process::{Command, Output};

fn bake_scatter(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_bake_scatter"))
        .args(args)
        .output()
        .expect("the binary starts")
}

#[test]
fn the_binary_exits_2_on_a_bad_argument() {
    let output = bake_scatter(&["--bogus"]);

    assert_eq!(output.status.code(), Some(2));
    let stderr = String::from_utf8(output.stderr).expect("utf-8");
    assert_eq!(stderr.lines().count(), 1, "{stderr:?}");
    assert!(stderr.starts_with("bake_scatter: "), "{stderr:?}");
    assert!(output.stdout.is_empty());
}

#[test]
fn the_binary_exits_1_on_a_missing_level() {
    let content = tempfile::tempdir().expect("temp dir");
    std::fs::write(
        content.path().join("scatter.toml"),
        "[a]\nmaterial = \"stone\"\ndensity = 1.0\ninteraction = \"solid\"\npieces = [{ model = \"a.glb\" }]\n",
    )
    .expect("write rules");
    let level = content.path().join("absent.glb");

    let output = bake_scatter(&[
        level.to_str().expect("utf-8"),
        content.path().to_str().expect("utf-8"),
    ]);

    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8(output.stderr).expect("utf-8");
    assert_eq!(stderr.lines().count(), 1, "{stderr:?}");
    assert!(stderr.contains("absent.glb"), "{stderr:?}");
}

#[test]
fn the_binary_prints_its_contract_version_and_exits_0() {
    let output = bake_scatter(&["--version"]);

    assert_eq!(output.status.code(), Some(0));
    assert_eq!(output.stdout, b"bake_scatter contract 1\n");
    assert!(output.stderr.is_empty());
}
