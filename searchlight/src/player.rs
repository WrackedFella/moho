//! Loads the player's attribute sheet and the rifle's carry from the content roots.

use moho_core::content::{ContentError, ContentRoots, load_kind, refuse_unknown_ids};
use searchlight_rules::prelude::*;
use serde::Deserialize;

/// The kind, and the one id, of the player's sheet: table `player` of `player.toml`.
pub const PLAYER_ID: &str = "player";

/// The kind, and the one id, of the rifle carry: table `carry` of `carry.toml`.
pub const CARRY_ID: &str = "carry";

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
/// the file holds any table other than `player`.
pub fn load(roots: &ContentRoots) -> Result<PlayerDef, ContentError> {
    refuse_unknown_ids(roots, PLAYER_ID, &[PLAYER_ID])?;
    load_kind::<PlayerDef>(roots, PLAYER_ID)?
        .require(PLAYER_ID)
        .cloned()
}

/// Loads the `carry` table of `carry.toml` through `roots`.
///
/// # Errors
///
/// A [`ContentError`] naming the file and `carry` when the table is missing or malformed: an
/// unknown key is refused naming it, a missing key names it too, and a table other than
/// `carry` is refused naming that table.
pub fn load_carry(roots: &ContentRoots) -> Result<CarryTuning, ContentError> {
    refuse_unknown_ids(roots, CARRY_ID, &[CARRY_ID])?;
    let tables = load_kind::<CarryTable>(roots, CARRY_ID)?;
    let CarryTable {
        lower_ticks,
        raise_ticks,
    } = tables.require(CARRY_ID)?;
    Ok(CarryTuning {
        lower_ticks: *lower_ticks,
        raise_ticks: *raise_ticks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_root;
    use crate::tuning::SHIPPED_PLAYER;

    /// A base content folder holding `files`, each a file name and its text.
    fn roots_with(files: &[(&str, &str)]) -> (tempfile::TempDir, ContentRoots) {
        let dir = tempfile::tempdir().unwrap();
        for (name, text) in files {
            std::fs::write(dir.path().join(name), text).unwrap();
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

    const CARRY: &str = "
[carry]
lower_ticks = 4
raise_ticks = 6
";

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
    fn the_shipped_player_sheet_matches_the_shipped_tuning_constant() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let player = load(&roots).expect("the shipped player sheet loads");

        assert_eq!(player, SHIPPED_PLAYER);
    }

    #[test]
    fn a_sheet_in_a_content_folder_loads_whole() {
        let (_dir, roots) = roots_with(&[("player.toml", SHEET)]);

        let player = load(&roots).expect("a valid sheet loads");

        assert_eq!(player, sheet_player());
    }

    #[test]
    fn a_sheet_with_an_unknown_key_is_refused_naming_it() {
        let sheet = SHEET.replace("slowed_scale = 0.55", "slowed_scale = 0.55\nbogus = 1");
        let (_dir, roots) = roots_with(&[("player.toml", &sheet)]);

        let error = load(&roots).expect_err("an unknown key is refused");

        assert!(error.to_string().contains("bogus"), "{error}");
    }

    #[test]
    fn a_folder_with_no_player_table_is_an_error_naming_the_id() {
        let (_dir, roots) = roots_with(&[]);

        let error = load(&roots).expect_err("no sheet, no player");

        assert!(error.to_string().contains(PLAYER_ID), "{error}");
    }

    #[test]
    fn the_player_and_the_carry_load_from_their_own_files() {
        let (_dir, roots) = roots_with(&[("player.toml", SHEET), ("carry.toml", CARRY)]);

        let player = load(&roots).expect("the player sheet loads");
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

    #[test]
    fn a_carry_table_with_an_unknown_key_is_refused_naming_it() {
        let carry = CARRY.replace("raise_ticks = 6", "raise_ticks = 6\nbogus = 1");
        let (_dir, roots) = roots_with(&[("carry.toml", &carry)]);

        let error = load_carry(&roots).expect_err("an unknown key is refused");

        assert!(error.to_string().contains("bogus"), "{error}");
    }

    #[test]
    fn a_carry_table_missing_a_tick_count_is_refused_naming_it() {
        let carry = CARRY.replace("raise_ticks = 6", "");
        let (_dir, roots) = roots_with(&[("carry.toml", &carry)]);

        let error = load_carry(&roots).expect_err("a missing count is refused");

        assert!(error.to_string().contains("raise_ticks"), "{error}");
    }

    #[test]
    fn a_folder_with_no_carry_table_is_an_error_naming_it() {
        let (_dir, roots) = roots_with(&[("player.toml", SHEET)]);

        let error = load_carry(&roots).expect_err("no carry table, no carry");

        assert!(
            matches!(error, ContentError::MissingId { ref id, .. } if id == CARRY_ID),
            "{error:?}"
        );
    }

    #[test]
    fn a_carry_table_with_misspelt_keys_is_invalid_naming_the_id_and_key() {
        let carry = "\n[carry]\nlower = 9\nraise = 15\n";
        let (_dir, roots) = roots_with(&[("carry.toml", carry)]);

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
    fn a_player_file_still_holding_a_carry_table_is_refused_naming_it() {
        let (dir, roots) = roots_with(&[("player.toml", &format!("{SHEET}{CARRY}"))]);

        let error = load(&roots).expect_err("player.toml holds only the player table");

        let ContentError::Invalid { file, id, reason } = &error else {
            panic!("expected Invalid, got {error:?}");
        };
        assert_eq!(file, &dir.path().join("player.toml"));
        assert_eq!(id, CARRY_ID);
        assert!(reason.contains("unknown table"), "{reason}");
    }

    #[test]
    fn a_mod_carry_table_misspelt_as_cary_is_refused_naming_the_mod_file_and_the_table() {
        let (_base, roots) = roots_with(&[("player.toml", SHEET), ("carry.toml", CARRY)]);
        let mods = tempfile::tempdir().unwrap();
        let folder = mods.path().join("m");
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(
            folder.join("carry.toml"),
            "[cary]\nlower_ticks = 0\nraise_ticks = 0\n",
        )
        .unwrap();
        let roots = roots.with_mods(mods.path(), &["m".to_owned()]).unwrap();

        let error = load_carry(&roots).expect_err("the unknown table is refused");

        let ContentError::Invalid { file, id, reason } = &error else {
            panic!("expected Invalid, got {error:?}");
        };
        assert_eq!(file, &folder.join("carry.toml"));
        assert_eq!(id, "cary");
        assert!(reason.contains("unknown table"), "{reason}");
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
