//! A malformed table in a mod's `player.toml` is reported against that mod's file.

use moho_core::content::{ContentError, ContentRoots};

const SHEET: &str = r"
[player]
strength = 8.0
carry_capacity_per_strength = 2.5
movement_speed = 1.2
stamina_pool = 7.0
recovery_per_second = 1.4
restart_fraction = 0.3
slowed_scale = 0.55
[player.thresholds]
slowed = 0.5
no_sprint = 0.7
cannot_move = 0.9
";

#[test]
fn a_malformed_player_table_in_a_mod_names_the_mods_file() {
    let base = tempfile::tempdir().unwrap();
    std::fs::write(base.path().join("player.toml"), SHEET).unwrap();
    let mods = tempfile::tempdir().unwrap();
    let mod_dir = mods.path().join("m");
    std::fs::create_dir(&mod_dir).unwrap();
    std::fs::write(
        mod_dir.join("player.toml"),
        "[player]\nstrength = \"strong\"\n",
    )
    .unwrap();
    let roots = ContentRoots::base(base.path())
        .unwrap()
        .with_mods(mods.path(), &["m".to_owned()])
        .unwrap();

    let error = searchlight::player::load(&roots).expect_err("a malformed table is refused");

    let ContentError::Invalid { file, .. } = &error else {
        panic!("expected Invalid, got {error:?}");
    };
    assert_eq!(file, &mod_dir.join("player.toml"));
}
