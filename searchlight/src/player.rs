//! Loads the player's attribute sheet from the content roots.

use moho_core::content::{ContentError, ContentRoots, load_id, refuse_unknown_ids};
use searchlight_rules::prelude::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;

/// The id of the player's sheet in `player.toml`.
pub const PLAYER_ID: &str = "player";

/// The id of the rifle carry's table in `player.toml`.
pub const CARRY_ID: &str = "carry";

/// The file `player.toml`, which holds these tables and no others.
const KIND: &str = "player";

/// Loads table `id` of `player.toml`, refusing first any table the file may not hold.
fn load_table<T: DeserializeOwned>(roots: &ContentRoots, id: &str) -> Result<T, ContentError> {
    refuse_unknown_ids(roots, KIND, &[PLAYER_ID, CARRY_ID])?;
    load_id(roots, KIND, id)
}

/// The `carry` table as the file spells it.
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct CarryTable {
    lower_ticks: u32,
    raise_ticks: u32,
}

/// Loads the `player` table of `player.toml` through `roots`.
///
/// # Errors
///
/// A [`ContentError`] naming the file and id when the table is missing or malformed, or when
/// the file holds a table other than `player` and `carry`.
pub fn load(roots: &ContentRoots) -> Result<PlayerDef, ContentError> {
    load_table(roots, PLAYER_ID)
}

/// Loads the `carry` table of `player.toml` through `roots`.
///
/// # Errors
///
/// A [`ContentError`] naming the file and `carry` when the table is missing or malformed: an
/// unknown key is refused naming it, a missing key names it too, and so does a table other
/// than `player` and `carry`.
pub fn load_carry(roots: &ContentRoots) -> Result<CarryTuning, ContentError> {
    let CarryTable {
        lower_ticks,
        raise_ticks,
    } = load_table(roots, CARRY_ID)?;
    Ok(CarryTuning {
        lower_ticks,
        raise_ticks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_root;
    use crate::tuning::SHIPPED_PLAYER;
    use moho_core::content::load_kind;

    fn roots_with(player: Option<&str>) -> (tempfile::TempDir, ContentRoots) {
        let dir = tempfile::tempdir().unwrap();
        if let Some(text) = player {
            std::fs::write(dir.path().join("player.toml"), text).unwrap();
        }
        let roots = ContentRoots::base(dir.path()).unwrap();
        (dir, roots)
    }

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
    fn the_shipped_player_sheet_matches_the_shipped_tuning_constant() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let player = load(&roots).expect("the shipped player sheet loads");

        assert_eq!(player, SHIPPED_PLAYER);
    }

    #[test]
    fn a_sheet_in_a_content_folder_loads_whole() {
        let (_dir, roots) = roots_with(Some(SHEET));

        let player = load(&roots).expect("a valid sheet loads");

        assert_eq!(
            player,
            PlayerDef {
                strength: 8.0,
                carry_capacity_per_strength: 2.5,
                movement_speed: 1.2,
                stamina_pool: 7.0,
                recovery_per_second: 1.4,
                restart_fraction: 0.3,
                slowed_scale: 0.55,
                thresholds: LoadThresholds {
                    slowed: 0.5,
                    no_sprint: 0.7,
                    cannot_move: 0.9,
                },
            }
        );
    }

    #[test]
    fn a_sheet_with_an_unknown_key_is_refused_naming_it() {
        let sheet = SHEET.replace("slowed_scale = 0.55", "slowed_scale = 0.55\nbogus = 1");
        let (_dir, roots) = roots_with(Some(&sheet));

        let error = load(&roots).expect_err("an unknown key is refused");

        assert!(error.to_string().contains("bogus"), "{error}");
    }

    #[test]
    fn a_folder_with_no_player_table_is_an_error_naming_the_id() {
        let (_dir, roots) = roots_with(None);

        let error = load(&roots).expect_err("no sheet, no player");

        assert!(error.to_string().contains(PLAYER_ID), "{error}");
    }

    const CARRY: &str = "
[carry]
lower_ticks = 4
raise_ticks = 6
";

    #[test]
    fn a_sheet_with_a_carry_table_loads_both_the_player_and_the_carry() {
        let (_dir, roots) = roots_with(Some(&format!("{SHEET}{CARRY}")));

        let player = load(&roots).expect("the carry table is not a player");
        let carry = load_carry(&roots).expect("the carry table loads");

        assert_eq!(player, sheet_player());
        assert_eq!(
            carry,
            CarryTuning {
                lower_ticks: 4,
                raise_ticks: 6
            }
        );
    }

    fn sheet_player() -> PlayerDef {
        PlayerDef {
            strength: 8.0,
            carry_capacity_per_strength: 2.5,
            movement_speed: 1.2,
            stamina_pool: 7.0,
            recovery_per_second: 1.4,
            restart_fraction: 0.3,
            slowed_scale: 0.55,
            thresholds: LoadThresholds {
                slowed: 0.5,
                no_sprint: 0.7,
                cannot_move: 0.9,
            },
        }
    }

    #[test]
    fn a_carry_table_with_an_unknown_key_is_refused_naming_it() {
        let carry = CARRY.replace("raise_ticks = 6", "raise_ticks = 6\nbogus = 1");
        let (_dir, roots) = roots_with(Some(&format!("{SHEET}{carry}")));

        let error = load_carry(&roots).expect_err("an unknown key is refused");

        assert!(error.to_string().contains("bogus"), "{error}");
    }

    #[test]
    fn a_carry_table_missing_a_tick_count_is_refused_naming_it() {
        let carry = CARRY.replace("raise_ticks = 6", "");
        let (_dir, roots) = roots_with(Some(&format!("{SHEET}{carry}")));

        let error = load_carry(&roots).expect_err("a missing count is refused");

        assert!(error.to_string().contains("raise_ticks"), "{error}");
    }

    #[test]
    fn a_player_file_with_no_carry_table_is_an_error_naming_it() {
        let (_dir, roots) = roots_with(Some(SHEET));

        let error = load_carry(&roots).expect_err("no carry table, no carry");

        assert!(error.to_string().contains("carry"), "{error}");
    }

    #[test]
    fn a_stray_tick_key_in_the_player_table_is_refused_while_the_carry_still_loads() {
        let sheet = SHEET.replace(
            "slowed_scale = 0.55",
            "slowed_scale = 0.55\nraise_ticks = 3",
        );
        let (_dir, roots) = roots_with(Some(&format!("{sheet}{CARRY}")));

        let error = load(&roots).expect_err("an unknown key in the player table is refused");
        let carry = load_carry(&roots).expect("the carry table is valid");

        assert!(error.to_string().contains("raise_ticks"), "{error}");
        assert!(
            matches!(error, ContentError::Invalid { ref id, .. } if id == PLAYER_ID),
            "{error:?}"
        );
        assert_eq!(
            carry,
            CarryTuning {
                lower_ticks: 4,
                raise_ticks: 6
            }
        );
    }

    #[test]
    fn a_carry_table_with_misspelt_keys_is_invalid_naming_the_id_and_key() {
        let carry = "\n[carry]\nlower = 9\nraise = 15\n";
        let (_dir, roots) = roots_with(Some(&format!("{SHEET}{carry}")));

        let error = load_carry(&roots).expect_err("misspelt keys are refused");

        let ContentError::Invalid { id, reason, .. } = &error else {
            panic!("expected Invalid, got {error:?}");
        };
        assert_eq!(id, CARRY_ID);
        assert!(
            reason.contains("lower") || reason.contains("raise"),
            "{reason}"
        );
    }

    #[test]
    fn a_table_with_the_other_tables_shape_is_invalid_not_missing() {
        let swapped = "
[player]
lower_ticks = 4
raise_ticks = 6

[carry]
strength = 8.0
";
        let (_dir, roots) = roots_with(Some(swapped));

        let player = load(&roots).expect_err("a carry-shaped player table is refused");
        let carry = load_carry(&roots).expect_err("a player-shaped carry table is refused");

        assert!(
            matches!(player, ContentError::Invalid { ref id, .. } if id == PLAYER_ID),
            "{player:?}"
        );
        assert!(
            matches!(carry, ContentError::Invalid { ref id, .. } if id == CARRY_ID),
            "{carry:?}"
        );
    }

    #[test]
    fn a_mod_table_misspelt_as_cary_is_refused_naming_the_mod_file_and_the_table() {
        let (_base, roots) = roots_with(Some(&format!("{SHEET}{CARRY}")));
        let mods = tempfile::tempdir().unwrap();
        let folder = mods.path().join("m");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            folder.join("player.toml"),
            "[cary]\nlower_ticks = 0\nraise_ticks = 0\n",
        )
        .unwrap();
        let roots = roots.with_mods(mods.path(), &["m".to_owned()]).unwrap();

        for error in [
            load(&roots).expect_err("the player load refuses the unknown table"),
            load_carry(&roots).expect_err("the carry load refuses the unknown table"),
        ] {
            let ContentError::Invalid { file, id, .. } = &error else {
                panic!("expected Invalid, got {error:?}");
            };
            assert_eq!(file, &folder.join("player.toml"));
            assert_eq!(id, "cary");
        }
    }

    #[test]
    fn the_shipped_backpack_adds_to_carry_capacity() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items load");

        let pack = items
            .get(ItemId::new("backpack_small").as_str())
            .expect("the shipped content has a small backpack");

        assert!(
            pack.stats.iter().any(|entry| matches!(
                entry,
                ItemStat {
                    stat: Stat::CarryCapacity,
                    verb: Verb::Add(kg)
                } if *kg > 0.0
            )),
            "{:?}",
            pack.stats
        );
    }
}
