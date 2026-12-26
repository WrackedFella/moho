//! Loads the starting kit from item and kit definitions in the content roots.

use std::collections::BTreeMap;

use moho_core::content::{ContentError, ContentRoots, Definitions, load_kind};
use searchlight_rules::prelude::*;
use thiserror::Error;

/// The id of the kit a run starts with.
pub const START_KIT_ID: &str = "start";

/// Why a kit could not be loaded.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum KitLoadError {
    /// A definitions file or id could not be loaded.
    #[error(transparent)]
    Content(#[from] ContentError),
    /// The kit's items do not make a valid kit.
    #[error("kit \"{kit}\": {source}")]
    Kit {
        /// The kit's id.
        kit: String,
        /// What is wrong with it.
        #[source]
        source: KitError,
    },
    /// A round the player can hold, from a kit or the level's controls, does not launch from the
    /// player's weapons or from a weapon the level's controls give.
    #[error("round \"{round}\" held alongside the level's given weapons: {source}")]
    Given {
        /// The given round.
        round: ItemId,
        /// What is wrong with it.
        #[source]
        source: KitError,
    },
    /// A weapon the level's controls give has no magazine item of its well.
    #[error(
        "weapon \"{weapon}\" given by the level's controls: no magazine item fits a {well} well"
    )]
    GivenWeaponWithoutMagazine {
        /// The given weapon.
        weapon: ItemId,
        /// The well no magazine item fits.
        well: MagazineWell,
    },
    /// A weapon the level's controls give takes a magazine of a caliber no round item has.
    #[error(
        "weapon \"{weapon}\" given by the level's controls: magazine \"{magazine}\" takes {caliber} and no round item has it"
    )]
    GivenWeaponWithoutRound {
        /// The given weapon.
        weapon: ItemId,
        /// The magazine item its well takes.
        magazine: ItemId,
        /// The caliber no round item has.
        caliber: Caliber,
    },
}

/// The id of the kit every enemy carries and wears.
pub const ENEMY_KIT_ID: &str = "enemy";

/// An enemy kit resolved: what it leaves, and the stats of the rounds it names.
pub type ResolvedEnemy = (Remains, BTreeMap<ItemId, RoundStats>);

/// The items and kits of the content `roots`, loaded once, for resolving any number of enemy
/// kits from them.
#[derive(Debug)]
pub struct EnemyKits {
    items: Definitions<ItemDef>,
    kits: Definitions<KitDef>,
}

impl EnemyKits {
    /// Loads `items` and `kits` through `roots`.
    ///
    /// # Errors
    ///
    /// [`KitLoadError::Content`] when a file or entry is malformed.
    pub fn load(roots: &ContentRoots) -> Result<Self, KitLoadError> {
        Ok(Self {
            items: load_kind::<ItemDef>(roots, "items")?,
            kits: load_kind::<KitDef>(roots, "kits")?,
        })
    }

    /// The kit `kit` as the gear of a dead enemy, with the ballistics and damage of every round
    /// it names.
    ///
    /// # Errors
    ///
    /// As [`Self::load`].
    pub fn resolve(&self, kit: &str) -> Result<ResolvedEnemy, KitLoadError> {
        self.kits
            .require(kit)?
            .resolve_remains(|id: &ItemId| self.items.get(id.as_str()))
            .map_err(|source| KitLoadError::Kit {
                kit: kit.to_owned(),
                source,
            })
    }

    /// [`Self::resolve`] for an enemy of `grade`: the kit `{base}_{grade}` (the grade's
    /// lower-case name) when the kits define one, else `base`.
    ///
    /// # Errors
    ///
    /// As [`Self::resolve`], for the kit that was chosen.
    pub fn resolve_for_grade(
        &self,
        base: &str,
        grade: Grade,
    ) -> Result<ResolvedEnemy, KitLoadError> {
        self.resolve(&self.kit_for_grade(base, grade))
    }

    /// The id of the kit an enemy of `grade` wears: `{base}_{grade}` when the kits define it,
    /// else `base`.
    #[must_use]
    pub fn kit_for_grade(&self, base: &str, grade: Grade) -> String {
        let own = format!("{base}_{}", grade.name());
        if self.kits.get(&own).is_some() {
            own
        } else {
            base.to_owned()
        }
    }
}

/// Loads `items` and `kits` through `roots` and resolves the kit `kit` as the gear of a dead
/// enemy, with the ballistics and damage of every round it names.
///
/// # Errors
///
/// As [`load`].
pub fn load_enemy(roots: &ContentRoots, kit: &str) -> Result<ResolvedEnemy, KitLoadError> {
    EnemyKits::load(roots)?.resolve(kit)
}

/// [`load_enemy`] for an enemy of `grade`: the kit `enemy_<grade>` (the grade's lower-case name)
/// when the kits define one, else [`ENEMY_KIT_ID`].
///
/// # Errors
///
/// As [`load_enemy`], for the kit that was chosen.
pub fn load_enemy_for_grade(
    roots: &ContentRoots,
    grade: Grade,
) -> Result<ResolvedEnemy, KitLoadError> {
    EnemyKits::load(roots)?.resolve_for_grade(ENEMY_KIT_ID, grade)
}

/// Loads `items` and `kits` through `roots` once and resolves the kit `start` as the player's
/// and the kit `enemy` as the gear of a dead enemy, with the ballistics and damage of every
/// round the enemy kit names.
///
/// The player may fire any looted round, so every enemy round is checked against each of the
/// player's weapons whose loaded magazine takes its caliber.
///
/// # Errors
///
/// As [`load_catalogue`] and [`load_enemy`]; also [`KitLoadError::Kit`] for `enemy` with
/// [`KitError::TooSlowFromWeapon`] or [`KitError::NotFiniteFromWeapon`], naming the player's
/// weapon and the round, when the player's barrel launches an enemy round too slowly or at a
/// speed that is not finite.
pub fn load_start_and_enemy(
    roots: &ContentRoots,
    start: &str,
    enemy: &str,
) -> Result<(Catalogue, Remains, BTreeMap<ItemId, RoundStats>), KitLoadError> {
    let catalogue = load_catalogue(roots, start)?;
    let (remains, rounds) = load_enemy(roots, enemy)?;
    check_enemy_launch(&catalogue, enemy, &rounds)?;
    Ok((catalogue, remains, rounds))
}

/// Checks every round of the enemy kit `enemy` against each of the player's weapons whose
/// loaded magazine takes that round's caliber, as [`load_start_and_enemy`] does. A weapon that
/// can never chamber a round does not check it.
///
/// # Errors
///
/// [`KitLoadError::Kit`] for `enemy`, as [`load_start_and_enemy`]; [`KitLoadError::Content`]
/// when a round or weapon is not defined.
pub fn check_enemy_launch(
    catalogue: &Catalogue,
    enemy: &str,
    rounds: &BTreeMap<ItemId, RoundStats>,
) -> Result<(), KitLoadError> {
    launch_failure(catalogue, rounds, &[])?.map_or(Ok(()), |(_, source)| {
        Err(KitLoadError::Kit {
            kit: enemy.to_owned(),
            source,
        })
    })
}

/// A weapon a level's controls give, with the magazine item it arrives with.
#[derive(Clone, Debug)]
pub struct GivenWeapon {
    /// The weapon item.
    pub weapon: ItemId,
    /// The weapon's definition.
    pub def: FirearmDef,
    /// The lowest-id magazine item of the weapon's well.
    pub magazine: ItemId,
    /// The caliber that magazine takes.
    pub caliber: Caliber,
}

/// Checks every round `rounds` that a level's controls give against the player's weapons and
/// against the weapons `weapons` that they give, as [`check_enemy_launch`] does for an enemy
/// kit's.
///
/// # Errors
///
/// [`KitLoadError::Given`] naming the round, as [`check_enemy_launch`] reports the kit;
/// [`KitLoadError::Content`] when a round or weapon is not defined.
pub fn check_given_launch(
    catalogue: &Catalogue,
    rounds: &BTreeMap<ItemId, RoundStats>,
    weapons: &[GivenWeapon],
) -> Result<(), KitLoadError> {
    launch_failure(catalogue, rounds, weapons)?.map_or(Ok(()), |(round, source)| {
        Err(KitLoadError::Given { round, source })
    })
}

/// The first round of `rounds` a weapon of the player, or a given weapon of `given`, launches
/// badly, with why.
fn launch_failure(
    catalogue: &Catalogue,
    rounds: &BTreeMap<ItemId, RoundStats>,
    given: &[GivenWeapon],
) -> Result<Option<(ItemId, KitError)>, ContentError> {
    let items = &catalogue.items;
    for (round, stats) in rounds {
        let ItemKind::Round(spec) = &items.require(round.as_str())?.kind else {
            continue;
        };
        for gift in given.iter().filter(|gift| gift.caliber == spec.caliber) {
            if let Err(source) = check_launch(&gift.weapon, &gift.def, round, stats) {
                return Ok(Some((round.clone(), source)));
            }
        }
        for slot in WeaponSlot::ALL {
            let Some(gun) = catalogue.kit.loadout.weapon(slot) else {
                continue;
            };
            if !gun
                .magazine()
                .is_some_and(|magazine| magazine.accepts(spec))
            {
                continue;
            }
            let id = gun.item().expect("a weapon a kit resolved knows its item");
            let ItemKind::Weapon(weapon) = &items.require(id.as_str())?.kind else {
                continue;
            };
            if let Err(source) = check_launch(id, weapon, round, stats) {
                return Ok(Some((round.clone(), source)));
            }
        }
    }
    Ok(None)
}

/// Loads `items` and `kits` through `roots`, finds the kit `kit` and resolves it with `resolve`,
/// returning the result with the item definitions it resolved against.
fn resolve_kit<T>(
    roots: &ContentRoots,
    kit: &str,
    resolve: impl for<'d> FnOnce(
        &'d KitDef,
        &dyn Fn(&ItemId) -> Option<&'d ItemDef>,
    ) -> Result<T, KitError>,
) -> Result<(T, Definitions<ItemDef>), KitLoadError> {
    let items = load_kind::<ItemDef>(roots, "items")?;
    let kits = load_kind::<KitDef>(roots, "kits")?;
    let resolved =
        resolve(kits.require(kit)?, &|id: &ItemId| items.get(id.as_str())).map_err(|source| {
            KitLoadError::Kit {
                kit: kit.to_owned(),
                source,
            }
        })?;
    Ok((resolved, items))
}

/// A resolved kit with the item definitions it was resolved against and the id of its weapon.
#[derive(Debug)]
pub struct Catalogue {
    /// The resolved kit.
    pub kit: Kit,
    /// The item id of the kit's weapon.
    pub weapon: ItemId,
    items: Definitions<ItemDef>,
}

impl Catalogue {
    /// The definition of each of `ids`, by id.
    ///
    /// # Errors
    ///
    /// [`KitLoadError::Content`] naming the first id the catalogue does not define. An id a
    /// resolved kit holds is always defined, so this means `ids` came from somewhere else.
    pub fn define(&self, ids: &[ItemId]) -> Result<BTreeMap<ItemId, ItemDef>, KitLoadError> {
        ids.iter()
            .map(|id| Ok((id.clone(), self.items.require(id.as_str())?.clone())))
            .collect()
    }

    /// The weapons among `gives`, each with the lowest-id magazine item of its well.
    /// `defined` holds the definition of every give.
    ///
    /// # Errors
    ///
    /// [`KitLoadError::GivenWeaponWithoutMagazine`] when no magazine item fits a weapon's well;
    /// [`KitLoadError::GivenWeaponWithoutRound`] when no round item has the caliber of that
    /// magazine.
    pub fn given_weapons(
        &self,
        defined: &BTreeMap<ItemId, ItemDef>,
        gives: &[ItemId],
    ) -> Result<Vec<GivenWeapon>, KitLoadError> {
        let mut weapons = Vec::new();
        for id in gives {
            let Some(ItemKind::Weapon(weapon)) = defined.get(id).map(|def| &def.kind) else {
                continue;
            };
            let (magazine, spec) =
                magazine_for_well(self.items.iter(), &weapon.well).ok_or_else(|| {
                    KitLoadError::GivenWeaponWithoutMagazine {
                        weapon: id.clone(),
                        well: weapon.well.clone(),
                    }
                })?;
            let has_round = self.items.iter().any(
                |(_, def)| matches!(&def.kind, ItemKind::Round(round) if round.caliber == spec.caliber),
            );
            if !has_round {
                return Err(KitLoadError::GivenWeaponWithoutRound {
                    weapon: id.clone(),
                    magazine,
                    caliber: spec.caliber.clone(),
                });
            }
            weapons.push(GivenWeapon {
                weapon: id.clone(),
                def: weapon.clone(),
                magazine,
                caliber: spec.caliber.clone(),
            });
        }
        Ok(weapons)
    }
}

/// Loads `items` and `kits` through `roots` and resolves the kit `kit`, keeping the item
/// definitions for [`Catalogue::define`].
///
/// # Errors
///
/// As [`load`].
pub fn load_catalogue(roots: &ContentRoots, kit: &str) -> Result<Catalogue, KitLoadError> {
    let ((resolved, weapon), items) = resolve_kit(roots, kit, |def, lookup| {
        def.resolve(lookup).map(|resolved| {
            let primary = def
                .weapons
                .primary
                .as_ref()
                .expect("a kit that resolved wears a primary weapon");
            (resolved, primary.weapon.clone())
        })
    })?;
    Ok(Catalogue {
        kit: resolved,
        weapon,
        items,
    })
}

/// Loads `items` and `kits` through `roots` and resolves the kit `kit`.
///
/// # Errors
///
/// [`KitLoadError::Content`] when a file or entry is malformed or `kit` is undefined;
/// [`KitLoadError::Kit`] when the kit names an unknown or unsuitable item.
pub fn load(roots: &ContentRoots, kit: &str) -> Result<Kit, KitLoadError> {
    resolve_kit(roots, kit, |def, lookup| def.resolve(lookup)).map(|(kit, _)| kit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content_root;
    use moho_core::content::{ContentError, ContentRoots, load_kind};
    use std::path::Path;

    use crate::tuning::{tuning, with_enemy_kit};

    const RIFLE: &str = r#"
[rifle]
class = "weapon"
size = [2, 5]
condition = 100
weight = 3.0
name = "Rifle"
[rifle.weapon]
slot = "long_gun"
draw_ticks = 0
well = "rifle"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 45
seat_ticks = 75
muzzle = { side = 0.10, down = 0.29, forward = 0.87 }
charge_ticks = 30
check_ticks = 54
check_look_at = 0.6
"#;

    const OTHER_ITEMS: &str = r#"
[mag_rifle]
class = "gear"
size = [1, 2]
magazine = { well = "rifle", caliber = "5.56x45", capacity = 30, slot = "rifle" }
weight = 0.25
name = "Rifle magazine"

[round_ball]
class = "consumable"
size = [1, 1]
round = { caliber = "5.56x45", muzzle_velocity = 940.0, drag = 1.0, damage = 30, box_size = 20 }
weight = 0.01
name = "Ball round"

[rig_chest]
class = "gear"
size = [3, 2]
rig = { magazine_slots = { rifle = 3 } }
weight = 1.0
name = "Chest rig"

[crowbar]
class = "tool"
size = [1, 3]
condition = 100
weight = 2.0
name = "Crowbar"
"#;

    fn items_toml() -> String {
        format!("{RIFLE}{OTHER_ITEMS}")
    }

    fn start_kit(magazines: usize) -> String {
        let entry = "{ magazine = \"mag_rifle\", round = \"round_ball\" }";
        let list = vec![entry; magazines].join(", ");
        format!(
            "[start]\nrig = \"rig_chest\"\nweapons = {{ primary = {{ weapon = \"rifle\", magazine = \"mag_rifle\", round = \"round_ball\" }} }}\nmagazines = [{list}]\n"
        )
    }

    fn write(dir: &Path, name: &str, text: &str) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), text).unwrap();
    }

    fn base_with(items: &str, kits: &str) -> (tempfile::TempDir, ContentRoots) {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "items.toml", items);
        write(dir.path(), "kits.toml", kits);
        let roots = ContentRoots::base(dir.path()).unwrap();
        (dir, roots)
    }

    fn with_mod(
        items: &str,
        kits: &str,
        mod_items: Option<&str>,
        mod_kits: Option<&str>,
    ) -> (tempfile::TempDir, ContentRoots) {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("content");
        let mods = dir.path().join("mods");
        write(&base, "items.toml", items);
        write(&base, "kits.toml", kits);
        if let Some(text) = mod_items {
            write(&mods.join("wells"), "items.toml", text);
        }
        if let Some(text) = mod_kits {
            write(&mods.join("wells"), "kits.toml", text);
        }
        let roots = ContentRoots::base(&base)
            .unwrap()
            .with_mods(&mods, &["wells".to_owned()])
            .unwrap();
        (dir, roots)
    }

    #[test]
    fn the_shipped_start_kit_loads_with_three_full_magazines() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let kit = load(&roots, START_KIT_ID).expect("the shipped start kit loads");

        let loadout = &kit.loadout;
        assert!(loadout.rifle().is_chambered());
        assert_eq!(loadout.rifle().magazine().unwrap().capacity(), 30);
        assert_eq!(loadout.rifle().magazine().unwrap().rounds(), 29);
        assert_eq!(loadout.rig().slots().len(), 5);
        assert_eq!(loadout.rig().free_slots(), 2);
        assert_eq!(loadout.rig().magazines().count(), 3);
        assert!(
            loadout
                .rig()
                .magazines()
                .all(|m| m.capacity() == 30 && m.rounds() == 30)
        );
        assert_eq!(kit.weapon.cooldown_ticks, 6);
        assert_eq!(kit.weapon.remove_ticks, 39);
        assert_eq!(kit.weapon.seat_ticks, 75);
        assert_eq!(kit.weapon.charge_ticks, 60);
        assert_eq!(kit.weapon.well, MagazineWell::new("rifle"));
    }

    #[test]
    fn the_shipped_start_kit_carries_the_5_56_ball_round_ballistics() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let kit = load(&roots, START_KIT_ID).expect("the shipped start kit loads");

        let ball = kit
            .rounds
            .get(&ItemId::new("round_rifle_ball"))
            .expect("the start kit names the ball round");
        assert_eq!(ball.ballistics.muzzle_velocity, 940.0);
        assert_eq!(ball.ballistics.drag, 1.0);
        assert_eq!(ball.damage, 30);
        let mut round_types: Vec<_> = kit.rounds.keys().map(ToString::to_string).collect();
        round_types.sort();
        assert_eq!(round_types, ["round_pistol_ball", "round_rifle_ball"]);
    }

    #[test]
    fn a_weapon_that_still_names_damage_fails_the_load_naming_the_weapon_and_the_field() {
        let items = items_toml().replace(
            "well = \"rifle\"\nfire",
            "well = \"rifle\"\ndamage = 30\nfire",
        );
        let (dir, roots) = base_with(&items, &start_kit(2));

        let Err(error) = load(&roots, START_KIT_ID) else {
            panic!("a weapon that names damage loaded");
        };

        let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
            panic!("expected Invalid content, got {error:?}");
        };
        assert_eq!(file, &dir.path().join("items.toml"));
        assert_eq!(id, "rifle");
        assert!(reason.contains("damage"), "{reason}");
    }

    #[test]
    fn a_bad_barrel_factor_fails_the_load_naming_the_weapon_and_the_field() {
        for bad in ["0", "0.0", "-0.8", "nan", "inf", "-inf"] {
            let items = items_toml().replace(
                "charge_ticks = 30",
                &format!("charge_ticks = 30\nmuzzle_velocity_factor = {bad}"),
            );
            let (dir, roots) = base_with(&items, &start_kit(2));

            let Err(error) = load(&roots, START_KIT_ID) else {
                panic!("a weapon with muzzle_velocity_factor = {bad} loaded");
            };

            let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
                panic!("{bad}: expected Invalid content, got {error:?}");
            };
            assert_eq!(file, &dir.path().join("items.toml"));
            assert_eq!(id, "rifle");
            assert!(reason.contains("muzzle_velocity_factor"), "{bad}: {reason}");
        }
    }

    #[test]
    fn a_weapon_with_a_barrel_factor_loads_it_into_the_kit() {
        let items = items_toml().replace(
            "charge_ticks = 30",
            "charge_ticks = 30\nmuzzle_velocity_factor = 0.8",
        );
        let (_dir, roots) = base_with(&items, &start_kit(2));

        let kit = load(&roots, START_KIT_ID).expect("a 0.8 barrel loads");

        assert_eq!(kit.weapon.muzzle_velocity_factor.get(), 0.8);
        assert_eq!(tuning(kit).muzzle_velocity_factor.get(), 0.8);
    }

    #[test]
    fn a_bad_round_fails_the_load_naming_the_round_and_the_field() {
        let cases = [
            ("damage = 30", "damage = 0", "damage"),
            (", damage = 30", "", "damage"),
            (
                "muzzle_velocity = 940.0",
                "muzzle_velocity = 0.0",
                "muzzle_velocity",
            ),
            ("drag = 1.0", "drag = -1.0", "drag"),
        ];
        for (good, bad, field) in cases {
            let items = items_toml().replace(good, bad);
            let (dir, roots) = base_with(&items, &start_kit(2));

            let Err(error) = load(&roots, START_KIT_ID) else {
                panic!("a round with {bad} loaded");
            };

            let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
                panic!("{bad}: expected Invalid content, got {error:?}");
            };
            assert_eq!(file, &dir.path().join("items.toml"));
            assert_eq!(id, "round_ball");
            assert!(reason.contains(field), "{bad}: {reason}");
        }
    }

    #[test]
    fn a_non_finite_round_value_fails_the_load_naming_the_round_and_the_field() {
        let cases = [
            (
                "muzzle_velocity = 940.0",
                "muzzle_velocity = nan",
                "muzzle_velocity",
            ),
            (
                "muzzle_velocity = 940.0",
                "muzzle_velocity = inf",
                "muzzle_velocity",
            ),
            ("drag = 1.0", "drag = nan", "drag"),
            ("drag = 1.0", "drag = inf", "drag"),
        ];
        for (good, bad, field) in cases {
            let items = items_toml().replace(good, bad);
            let (dir, roots) = base_with(&items, &start_kit(2));

            let Err(error) = load(&roots, START_KIT_ID) else {
                panic!("a round with {bad} loaded");
            };

            let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
                panic!("{bad}: expected Invalid content, got {error:?}");
            };
            assert_eq!(file, &dir.path().join("items.toml"));
            assert_eq!(id, "round_ball");
            assert!(reason.contains(field), "{bad}: {reason}");
        }
    }

    #[test]
    fn the_shipped_tool_resolves_by_id() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let tool = items
            .require("crowbar")
            .expect("the shipped items define a tool");

        assert_eq!(tool.class, ItemClass::Tool);
        assert!(matches!(tool.kind, ItemKind::Plain), "{:?}", tool.kind);
        for id in ["rifle", "mag_rifle", "round_rifle_ball", "rig_chest"] {
            assert!(items.get(id).is_some(), "the shipped items lack {id}");
        }
    }

    #[test]
    fn the_shipped_smg_fires_full_auto_and_the_rifle_and_pistol_stay_semi_auto() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let fire_of = |id: &str| match &items.require(id).expect("a shipped weapon").kind {
            ItemKind::Weapon(def) => def.fire,
            other => panic!("{id} is not a weapon: {other:?}"),
        };

        let fires = ["rifle", "pistol", "smg"].map(fire_of);

        assert_eq!(
            fires,
            [
                FireBehaviour::SemiAuto,
                FireBehaviour::SemiAuto,
                FireBehaviour::FullAuto
            ]
        );
    }

    #[test]
    fn every_shipped_item_has_a_name() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let expected = [
            ("rifle", "Rifle"),
            ("mag_rifle", "Rifle magazine"),
            ("round_rifle_ball", "5.56 ball round"),
            ("rig_chest", "Chest rig"),
            ("rig_assault", "Assault rig"),
            ("backpack_small", "Small backpack"),
            ("backpack_large", "Large backpack"),
            ("backpack_frame", "Frame backpack"),
            ("bandage", "Bandage"),
            ("crowbar", "Crowbar"),
        ];

        let names: Vec<(&str, &str)> = expected
            .iter()
            .map(|(id, _)| {
                let def = items.require(id).expect("the item is defined");
                (*id, def.name.as_str())
            })
            .collect();

        assert_eq!(names, expected);
    }

    #[test]
    fn a_nameless_item_is_refused_naming_its_file_and_id() {
        let nameless = items_toml().replace("name = \"Ball round\"\n", "");
        let (dir, roots) = base_with(&nameless, &start_kit(2));

        let Err(error) = load(&roots, START_KIT_ID) else {
            panic!("an item without a name loaded");
        };

        let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
            panic!("expected Invalid content, got {error:?}");
        };
        assert_eq!(file, &dir.path().join("items.toml"));
        assert_eq!(id, "round_ball");
        assert!(reason.contains("name"), "{reason}");
    }

    #[test]
    fn an_overfilled_start_kit_fails_naming_the_kit() {
        let (_dir, roots) = base_with(&items_toml(), &start_kit(4));

        let Err(error) = load(&roots, START_KIT_ID) else {
            panic!("a kit with four magazines on a three-slot rig loaded");
        };

        let text = error.to_string();
        assert!(text.contains("start"), "{text}");
        assert!(text.starts_with("kit \"start\": "), "{text}");
        assert!(
            matches!(
                &error,
                KitLoadError::Kit { kit, source: KitError::RigOverfilled { .. } } if kit == "start"
            ),
            "{error:?}"
        );
    }

    #[test]
    fn an_item_with_condition_and_uses_fails_naming_file_and_id() {
        let cases = [
            (
                items_toml().replace(
                    "[crowbar]\nclass = \"tool\"\nsize = [1, 3]\ncondition = 100",
                    "[crowbar]\nclass = \"tool\"\nsize = [1, 3]\ncondition = 100\nuses = 3",
                ),
                "crowbar",
                "uses",
            ),
            (items_toml().replace("semi_auto", "burst"), "rifle", "burst"),
        ];
        for (items, offender, mention) in cases {
            let (dir, roots) = base_with(&items, &start_kit(2));

            let Err(error) = load(&roots, START_KIT_ID) else {
                panic!("a malformed {offender} loaded");
            };

            let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
                panic!("{offender}: expected Invalid content, got {error:?}");
            };
            assert_eq!(file, &dir.path().join("items.toml"));
            assert_eq!(id, offender);
            assert!(reason.contains(mention), "{offender}: {reason}");
        }
    }

    #[test]
    fn an_unknown_kit_id_is_a_missing_id_error() {
        let (_dir, roots) = base_with(&items_toml(), &start_kit(2));

        let Err(error) = load(&roots, "nope") else {
            panic!("a kit that is not defined loaded");
        };

        assert!(
            matches!(&error, KitLoadError::Content(ContentError::MissingId { id, .. }) if id == "nope"),
            "{error:?}"
        );
    }

    #[test]
    fn a_kit_naming_an_undefined_item_fails_naming_the_kit_and_the_item() {
        let kits = start_kit(2).replace("rig_chest", "rig_missing");
        let (_dir, roots) = base_with(&items_toml(), &kits);

        let Err(error) = load(&roots, START_KIT_ID) else {
            panic!("a kit with an undefined rig loaded");
        };

        let text = error.to_string();
        assert!(text.contains("start"), "{text}");
        assert!(text.contains("rig_missing"), "{text}");
        assert!(
            matches!(
                &error,
                KitLoadError::Kit { source: KitError::UnknownItem { id }, .. }
                    if *id == ItemId::new("rig_missing")
            ),
            "{error:?}"
        );
    }

    const MOD_MAGAZINE: &str = r#"
[mag_rifle_20]
class = "gear"
size = [1, 2]
magazine = { well = "rifle", caliber = "5.56x45", capacity = 20, slot = "rifle" }
weight = 0.2
name = "Short rifle magazine"
"#;

    #[test]
    fn a_mod_magazine_in_the_start_kit_empties_after_20_shots() {
        let mod_kit = "[start]\nrig = \"rig_chest\"\nweapons = { primary = { weapon = \"rifle\", magazine = \"mag_rifle\", round = \"round_ball\", rounds = 0 } }\nmagazines = [{ magazine = \"mag_rifle_20\", round = \"round_ball\" }]\n";
        let (_dir, roots) = with_mod(
            &items_toml(),
            &start_kit(2),
            Some(MOD_MAGAZINE),
            Some(mod_kit),
        );
        let mut kit = load(&roots, START_KIT_ID).expect("the modded start kit loads");
        assert_eq!(kit.loadout.fire(), Shot::Dry);

        assert!(kit.loadout.reload());

        let shots: Vec<Shot> = (0..21).map(|_| kit.loadout.fire()).collect();
        let (fired, dry) = shots.split_at(20);
        assert!(
            fired
                .iter()
                .all(|shot| *shot == Shot::Fired(ItemId::new("round_ball"))),
            "{shots:?}"
        );
        assert_eq!(dry, [Shot::Dry]);
    }

    const LOOT_ITEMS: &str = r#"
[round_heavy]
class = "consumable"
size = [1, 1]
weight = 0.02
name = "Heavy round"
round = { caliber = "5.56x45", muzzle_velocity = 800.0, drag = 2.5, damage = 55, box_size = 20 }

[bandage]
class = "consumable"
size = [1, 1]
weight = 0.05
name = "Bandage"
uses = 1

[backpack_small]
class = "gear"
size = [4, 4]
weight = 0.9
name = "Small backpack"
backpack = {}
"#;

    const ENEMY_KIT: &str = r#"
[enemy]
rig = "rig_chest"
weapons = { primary = { weapon = "rifle", magazine = "mag_rifle", round = "round_ball" } }
magazines = [{ magazine = "mag_rifle", round = "round_heavy", rounds = 12 }]
carried = [{ item = "bandage" }]
"#;

    fn loot_content(kits: &str) -> (tempfile::TempDir, ContentRoots) {
        base_with(&format!("{}{LOOT_ITEMS}", items_toml()), kits)
    }

    #[test]
    fn the_shipped_start_kit_wears_the_small_backpack_and_carries_nothing_else() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let kit = load(&roots, START_KIT_ID).expect("the shipped start kit loads");

        assert_eq!(kit.loadout.backpack(), Some(&ItemId::new("backpack_small")));
        assert!(kit.loadout.inventory().is_empty());
    }

    #[test]
    fn the_shipped_enemy_kit_loads() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let (remains, rounds) =
            load_enemy(&roots, ENEMY_KIT_ID).expect("the shipped enemy kit loads");

        let rig = remains.rig.as_ref().expect("the enemy wears a rig");
        assert_eq!(rig.item(), &ItemId::new("rig_chest"));
        assert!(
            matches!(remains.carried.first(), Some(Item::Weapon(_))),
            "the rifle comes first: {:?}",
            remains.carried
        );
        let ball = rounds
            .get(&ItemId::new("round_rifle_ball"))
            .expect("the enemy kit names the ball round");
        assert_eq!(ball.ballistics.muzzle_velocity, 940.0);
        assert_eq!(ball.ballistics.drag, 1.0);
        assert_eq!(ball.damage, 30);
    }

    const ASSAULT_RIG: &str = r#"
[rig_assault]
class = "gear"
size = [3, 3]
rig = { magazine_slots = { rifle = 5 } }
weight = 2.0
name = "Assault rig"
"#;

    #[test]
    fn a_grade_without_its_own_kit_wears_the_default() {
        let (_dir, roots) = loot_content(&format!("{}{ENEMY_KIT}", start_kit(2)));
        let default = load_enemy(&roots, ENEMY_KIT_ID).expect("the default enemy kit loads");

        for grade in Grade::LADDER {
            let worn = load_enemy_for_grade(&roots, grade).expect("the default kit loads");

            assert_eq!(worn, default, "{}", grade.name());
        }

        let veteran = ENEMY_KIT
            .replace("[enemy]", "[enemy_veteran]")
            .replace("rig_chest", "rig_assault");
        let kits = format!("{}{ENEMY_KIT}{veteran}", start_kit(2));
        let (_dir, roots) = base_with(&format!("{}{LOOT_ITEMS}{ASSAULT_RIG}", items_toml()), &kits);

        let worn = load_enemy_for_grade(&roots, Grade::Veteran).expect("the veteran kit loads");
        let others: Vec<_> = Grade::LADDER
            .into_iter()
            .filter(|grade| *grade != Grade::Veteran)
            .map(|grade| load_enemy_for_grade(&roots, grade).expect("the default kit loads"))
            .collect();

        assert_eq!(
            worn,
            load_enemy(&roots, "enemy_veteran").expect("the veteran kit loads")
        );
        assert_eq!(
            worn.0.rig.as_ref().map(|rig| rig.item().clone()),
            Some(ItemId::new("rig_assault"))
        );
        let default = load_enemy(&roots, ENEMY_KIT_ID).expect("the default enemy kit loads");
        assert_eq!(others.len(), 4);
        assert!(others.iter().all(|other| *other == default), "{others:?}");
    }

    #[test]
    fn a_grade_kit_naming_an_undefined_item_fails_naming_that_kit() {
        let veteran = ENEMY_KIT
            .replace("[enemy]", "[enemy_veteran]")
            .replace("rig_chest", "rig_missing");
        let (_dir, roots) = loot_content(&format!("{}{ENEMY_KIT}{veteran}", start_kit(2)));

        let Err(error) = load_enemy_for_grade(&roots, Grade::Veteran) else {
            panic!("a grade kit with an undefined rig loaded");
        };

        let text = error.to_string();
        assert!(text.starts_with("kit \"enemy_veteran\": "), "{text}");
        assert!(text.contains("rig_missing"), "{text}");
    }

    #[test]
    fn the_shipped_grade_kits_load() {
        use searchlight_rules::Grade::{Experienced, Novice, Professional, Rookie, Veteran};
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let default = load_enemy(&roots, ENEMY_KIT_ID).expect("the shipped enemy kit loads");

        for grade in Grade::LADDER {
            let worn = load_enemy_for_grade(&roots, grade)
                .unwrap_or_else(|error| panic!("{}: {error}", grade.name()));

            match grade {
                Veteran | Professional => {
                    let (remains, _) = &worn;
                    let rig = remains.rig.as_ref().expect("a veteran wears a rig");
                    assert_eq!(rig.item(), &ItemId::new("rig_assault"), "{}", grade.name());
                    let backpack = remains.backpack.as_ref().map(ItemId::as_str);
                    assert!(
                        matches!(backpack, Some("backpack_large" | "backpack_frame")),
                        "{}: {backpack:?}",
                        grade.name()
                    );
                }
                Rookie | Novice | Experienced => {
                    assert_eq!(worn, default, "{}", grade.name());
                }
            }
        }
    }

    #[test]
    fn the_shipped_rigs_and_backpacks_differ_in_slots_and_carry_capacity() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let capacity = |id: &str| {
            items
                .require(id)
                .unwrap_or_else(|error| panic!("{id}: {error}"))
                .stats
                .iter()
                .find(|entry| entry.stat == Stat::CarryCapacity)
                .map(|entry| entry.verb)
        };
        let slots = |id: &str| match &items.require(id).expect("the rig is defined").kind {
            ItemKind::Rig(spec) => spec
                .magazine_slots
                .get(&SlotKind::new("rifle"))
                .copied()
                .unwrap_or(0),
            other => panic!("{id} is not a rig: {other:?}"),
        };
        let pistol_slots = |id: &str| match &items.require(id).expect("the rig is defined").kind {
            ItemKind::Rig(spec) => spec
                .magazine_slots
                .get(&SlotKind::new("pistol"))
                .copied()
                .unwrap_or(0),
            other => panic!("{id} is not a rig: {other:?}"),
        };
        let weight = |id: &str| items.require(id).expect("the item is defined").weight;
        let add = |verb: Option<Verb>| match verb {
            Some(Verb::Add(kg)) => kg,
            other => panic!("expected a carry capacity add, got {other:?}"),
        };

        assert_eq!((slots("rig_chest"), slots("rig_assault")), (3, 5));
        assert_eq!(
            (pistol_slots("rig_chest"), pistol_slots("rig_assault")),
            (2, 2)
        );
        assert!(weight("rig_assault") > weight("rig_chest"));
        assert!(add(capacity("rig_assault")) > add(capacity("rig_chest")));
        assert!(add(capacity("backpack_large")) > add(capacity("backpack_small")));
        assert!(
            matches!(capacity("backpack_frame"), Some(Verb::Scale(scale)) if scale > 1.0),
            "{:?}",
            capacity("backpack_frame")
        );
        for id in ["backpack_small", "backpack_large", "backpack_frame"] {
            let kind = &items.require(id).expect("the backpack is defined").kind;
            assert!(matches!(kind, ItemKind::Backpack(_)), "{id}: {kind:?}");
        }
    }

    const CARBINE_AND_SLOW_ROUND: &str = r#"
[carbine]
class = "weapon"
size = [2, 4]
condition = 100
weight = 2.5
name = "Carbine"
[carbine.weapon]
slot = "long_gun"
draw_ticks = 0
well = "rifle"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 45
seat_ticks = 75
muzzle = { side = 0.10, down = 0.29, forward = 0.87 }
charge_ticks = 30
check_ticks = 54
check_look_at = 0.6

[round_slow]
class = "consumable"
size = [1, 1]
weight = 0.01
name = "Slow round"
round = { caliber = "5.56x45", muzzle_velocity = 150.0, drag = 1.0, damage = 20, box_size = 20 }
"#;

    /// A player rifle with a 0.5 barrel and an enemy carbine with the default barrel that
    /// holds `enemy_round`.
    fn looting_content(enemy_round: &str) -> (tempfile::TempDir, ContentRoots) {
        let items = items_toml().replace(
            "charge_ticks = 30",
            "charge_ticks = 30\nmuzzle_velocity_factor = 0.5",
        );
        let enemy = format!(
            "[enemy]\nrig = \"rig_chest\"\nweapons = {{ primary = {{ weapon = \"carbine\", magazine = \"mag_rifle\", round = \"{enemy_round}\" }} }}\n"
        );
        base_with(
            &format!("{items}{CARBINE_AND_SLOW_ROUND}"),
            &format!("{}{enemy}", start_kit(2)),
        )
    }

    #[test]
    fn a_grade_kit_with_a_round_the_players_barrel_slows_too_far_is_refused_when_assembled() {
        let (dir, roots) = looting_content("round_ball");
        let items = std::fs::read_to_string(dir.path().join("kits.toml")).expect("kits.toml");
        let veteran = "[enemy_veteran]\nrig = \"rig_chest\"\nweapons = { primary = { weapon = \"carbine\", magazine = \"mag_rifle\", round = \"round_slow\" } }\n";
        std::fs::write(dir.path().join("kits.toml"), format!("{items}{veteran}"))
            .expect("kits.toml is writable");
        for file in ["player.toml", "carry.toml"] {
            std::fs::copy(content_root().join(file), dir.path().join(file))
                .expect("the shipped player file copies");
        }

        let Err(error) = crate::tuning::shipped_with_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID)
        else {
            panic!("a grade kit with a round the player's barrel slows too far loaded");
        };

        let KitLoadError::Kit { kit, source } = &error else {
            panic!("expected a kit error, got {error:?}");
        };
        assert_eq!(kit, "enemy_veteran");
        assert!(
            matches!(source, KitError::TooSlowFromWeapon { .. }),
            "{source:?}"
        );
    }

    #[test]
    fn a_looted_round_the_players_barrel_slows_to_the_minimum_speed_is_refused() {
        let (_dir, roots) = looting_content("round_slow");

        let Err(error) = load_start_and_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID) else {
            panic!("a 150 m/s round from a 0.5 barrel loaded");
        };

        let KitLoadError::Kit { kit, source } = &error else {
            panic!("expected a kit error, got {error:?}");
        };
        assert_eq!(kit, ENEMY_KIT_ID);
        assert!(
            matches!(
                source,
                KitError::TooSlowFromWeapon { weapon, round }
                    if *weapon == ItemId::new("rifle") && *round == ItemId::new("round_slow")
            ),
            "{source:?}"
        );
    }

    #[test]
    fn a_looted_round_the_players_barrel_overflows_is_refused() {
        let items = items_toml().replace(
            "charge_ticks = 30",
            "charge_ticks = 30\nmuzzle_velocity_factor = 1e10",
        );
        let huge = "\n[round_huge]\nclass = \"consumable\"\nsize = [1, 1]\nweight = 0.01\nname = \"Huge round\"\nround = { caliber = \"5.56x45\", muzzle_velocity = 1e30, drag = 1.0, damage = 20, box_size = 20 }\n";
        let enemy = "[enemy]\nrig = \"rig_chest\"\nweapons = { primary = { weapon = \"carbine\", magazine = \"mag_rifle\", round = \"round_huge\" } }\n";
        let (_dir, roots) = base_with(
            &format!("{items}{CARBINE_AND_SLOW_ROUND}{huge}"),
            &format!("{}{enemy}", start_kit(2)),
        );

        let Err(error) = load_start_and_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID) else {
            panic!("a round that overflows the player's barrel loaded");
        };

        let KitLoadError::Kit { kit, source } = &error else {
            panic!("expected a kit error, got {error:?}");
        };
        assert_eq!(kit, ENEMY_KIT_ID);
        assert!(
            matches!(
                source,
                KitError::NotFiniteFromWeapon { weapon, round }
                    if *weapon == ItemId::new("rifle") && *round == ItemId::new("round_huge")
            ),
            "{source:?}"
        );
    }

    #[test]
    fn a_looted_round_fast_enough_for_the_players_barrel_is_accepted() {
        let (_dir, roots) = looting_content("round_ball");

        let (catalogue, remains, rounds) =
            load_start_and_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID).expect("both kits load");

        assert_eq!(catalogue.kit.weapon.muzzle_velocity_factor.get(), 0.5);
        assert!(matches!(remains.carried.first(), Some(Item::Weapon(_))));
        assert!(rounds.contains_key(&ItemId::new("round_ball")));
    }

    const PISTOL_ITEMS: &str = r#"
[mag_pistol]
class = "gear"
size = [1, 1]
magazine = { well = "pistol", caliber = "9mm", capacity = 15, slot = "pistol" }
weight = 0.2
name = "Pistol magazine"

[round_pistol_slow]
class = "consumable"
size = [1, 1]
weight = 0.01
name = "Slow pistol round"
round = { caliber = "9mm", muzzle_velocity = 150.0, drag = 1.0, damage = 20, box_size = 20 }
"#;

    fn pistol_item(factor: f32) -> String {
        format!(
            r#"
[pistol]
class = "weapon"
size = [1, 2]
condition = 100
weight = 1.0
name = "Pistol"
[pistol.weapon]
slot = "sidearm"
draw_ticks = 4
well = "pistol"
fire = "semi_auto"
cooldown_ticks = 2
remove_ticks = 24
seat_ticks = 36
muzzle = {{ side = 0.0, down = 0.1, forward = 0.4 }}
charge_ticks = 10
check_ticks = 54
check_look_at = 0.6
muzzle_velocity_factor = {factor}
"#
        )
    }

    /// A player rifle with a 0.5 barrel; an enemy with a carbine and a pistol of barrel `factor`
    /// holding a slow 9mm round.
    fn enemy_pistol_content(factor: f32) -> (tempfile::TempDir, ContentRoots) {
        let items = items_toml().replace(
            "charge_ticks = 30",
            "charge_ticks = 30\nmuzzle_velocity_factor = 0.5",
        );
        let enemy = "[enemy]\nrig = \"rig_chest\"\nweapons = { primary = { weapon = \"carbine\", magazine = \"mag_rifle\", round = \"round_ball\" }, sidearm = { weapon = \"pistol\", magazine = \"mag_pistol\", round = \"round_pistol_slow\" } }\n";
        base_with(
            &format!(
                "{items}{CARBINE_AND_SLOW_ROUND}{PISTOL_ITEMS}{}",
                pistol_item(factor)
            ),
            &format!("{}{enemy}", start_kit(2)),
        )
    }

    #[test]
    fn a_slow_pistol_round_in_an_enemy_kit_is_refused_naming_the_short_barrel_pistol() {
        let (_dir, roots) = enemy_pistol_content(0.5);

        let Err(error) = load_start_and_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID) else {
            panic!("a 150 m/s round from a 0.5 pistol barrel loaded");
        };

        let KitLoadError::Kit { kit, source } = &error else {
            panic!("expected a kit error, got {error:?}");
        };
        assert_eq!(kit, ENEMY_KIT_ID);
        assert!(
            matches!(
                source,
                KitError::TooSlowFromWeapon { weapon, round }
                    if *weapon == ItemId::new("pistol") && *round == ItemId::new("round_pistol_slow")
            ),
            "{source:?}"
        );
    }

    #[test]
    fn a_short_barrel_player_rifle_does_not_refuse_pistol_rounds_it_can_never_chamber() {
        let (_dir, roots) = enemy_pistol_content(1.0);

        let (_, remains, rounds) = load_start_and_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID)
            .expect("the pistol's own barrel launches its round fast enough");

        assert!(rounds.contains_key(&ItemId::new("round_pistol_slow")));
        assert!(remains.carried.iter().any(
            |item| matches!(item, Item::Weapon(gun) if gun.item() == Some(&ItemId::new("pistol")))
        ));
    }

    #[test]
    fn a_weapon_missing_its_slot_is_refused_naming_the_item_and_the_field() {
        let items = items_toml().replace("slot = \"long_gun\"\n", "");
        let (_dir, roots) = base_with(&items, &start_kit(2));

        let Err(error) = load(&roots, START_KIT_ID) else {
            panic!("a weapon without a slot loaded");
        };

        let KitLoadError::Content(ContentError::Invalid { id, reason, .. }) = &error else {
            panic!("expected invalid content, got {error:?}");
        };
        assert_eq!(id, "rifle");
        assert!(reason.contains("slot"), "{reason}");
    }

    #[test]
    fn a_weapon_missing_its_draw_ticks_is_refused_naming_the_item_and_the_field() {
        let items = items_toml().replace("draw_ticks = 0\n", "");
        let (_dir, roots) = base_with(&items, &start_kit(2));

        let Err(error) = load(&roots, START_KIT_ID) else {
            panic!("a weapon without draw ticks loaded");
        };

        let KitLoadError::Content(ContentError::Invalid { id, reason, .. }) = &error else {
            panic!("expected invalid content, got {error:?}");
        };
        assert_eq!(id, "rifle");
        assert!(reason.contains("draw_ticks"), "{reason}");
    }

    #[test]
    fn the_enemy_kits_rounds_join_the_ballistics_map() {
        let start = start_kit(2).replace("round_ball", "round_heavy");
        let enemy = ENEMY_KIT.replace("round_heavy", "round_ball");
        let (_dir, roots) = loot_content(&format!("{start}{enemy}"));
        let kit = load(&roots, START_KIT_ID).expect("the start kit loads");
        let (remains, rounds) = load_enemy(&roots, ENEMY_KIT_ID).expect("the enemy kit loads");

        let config = with_enemy_kit(tuning(kit), remains.clone(), rounds);

        let expected = BTreeMap::from([
            (
                ItemId::new("round_ball"),
                RoundStats {
                    ballistics: Ballistics {
                        muzzle_velocity: 940.0,
                        drag: 1.0,
                    },
                    damage: 30,
                },
            ),
            (
                ItemId::new("round_heavy"),
                RoundStats {
                    ballistics: Ballistics {
                        muzzle_velocity: 800.0,
                        drag: 2.5,
                    },
                    damage: 55,
                },
            ),
        ]);
        assert_eq!(config.rounds, expected);
        assert_eq!(config.enemy_remains, remains);
    }

    #[test]
    fn an_undefined_enemy_kit_is_a_missing_id_error() {
        let (_dir, roots) = loot_content(&start_kit(2));

        let Err(error) = load_enemy(&roots, ENEMY_KIT_ID) else {
            panic!("an enemy kit that is not defined loaded");
        };

        assert!(
            matches!(&error, KitLoadError::Content(ContentError::MissingId { id, .. }) if id == "enemy"),
            "{error:?}"
        );
    }

    #[test]
    fn an_enemy_kit_with_a_misfitting_carried_entry_fails_naming_the_kit_and_the_item() {
        let kits = format!(
            "{}{}",
            start_kit(2),
            ENEMY_KIT.replace(
                "{ item = \"bandage\" }",
                "{ item = \"bandage\", count = 3 }"
            )
        );
        let (_dir, roots) = loot_content(&kits);

        let Err(error) = load_enemy(&roots, ENEMY_KIT_ID) else {
            panic!("a bandage with a count loaded");
        };

        let text = error.to_string();
        assert!(text.starts_with("kit \"enemy\": "), "{text}");
        assert!(text.contains("bandage"), "{text}");
        assert!(
            matches!(
                &error,
                KitLoadError::Kit { kit, source: KitError::EntryFields { id } }
                    if kit == "enemy" && *id == ItemId::new("bandage")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_missing_negative_or_non_finite_weight_fails_the_load() {
        for bad in ["missing", "-1.0", "nan", "inf", "-inf"] {
            let weight = if bad == "missing" {
                String::new()
            } else {
                format!("weight = {bad}\n")
            };
            let items = items_toml().replace("weight = 2.0\n", &weight);
            let (dir, roots) = base_with(&items, &start_kit(2));

            let Err(error) = load(&roots, START_KIT_ID) else {
                panic!("a weight of {bad} loaded");
            };

            let KitLoadError::Content(ContentError::Invalid { file, id, reason }) = &error else {
                panic!("{bad}: expected Invalid content, got {error:?}");
            };
            assert_eq!(file, &dir.path().join("items.toml"));
            assert_eq!(id, "crowbar");
            assert!(reason.contains("weight"), "{bad}: {reason}");
        }
    }

    #[test]
    fn the_shipped_items_define_ball_and_armor_piercing_rounds_with_boxes_of_twenty() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let round = |id: &str| match &items
            .require(id)
            .unwrap_or_else(|e| panic!("the shipped items lack {id}: {e}"))
            .kind
        {
            ItemKind::Round(spec) => spec.clone(),
            other => panic!("{id} is not a round: {other:?}"),
        };

        let ball = round("round_rifle_ball");
        let armor_piercing = round("round_rifle_ap");

        assert_eq!(ball.box_size, 20);
        assert_eq!(armor_piercing.box_size, 20);
        assert_eq!(armor_piercing.caliber, Caliber::new("5.56x45"));
        assert_eq!(armor_piercing.caliber, ball.caliber);
        assert!(
            armor_piercing.damage > ball.damage,
            "{} against {}",
            armor_piercing.damage,
            ball.damage
        );
    }

    #[test]
    fn a_mod_round_in_a_carried_box_loads_and_hits_for_its_damage() {
        use crate::input::{InventoryCommand, SearchlightCommand};
        use crate::sim::{Feedback, SearchlightSim, dummy_hit_volumes};
        use crate::tag::SurfaceTag;
        use crate::test_support::{DT, long_floor, run_until_hit, set_eye_above_centre};
        use glam::Vec3;

        let items = format!(
            "{RIFLE}\n\
            [mag_rifle]\nclass = \"gear\"\nsize = [1, 2]\nweight = 0.25\nname = \"Rifle magazine\"\n\
            magazine = {{ well = \"rifle\", caliber = \"5.56x45\", capacity = 30, slot = \"rifle\" }}\n\
            [round_ball]\nclass = \"consumable\"\nsize = [1, 1]\nweight = 0.01\nname = \"Ball round\"\n\
            round = {{ caliber = \"5.56x45\", muzzle_velocity = 940.0, drag = 1.0, damage = 30, box_size = 20 }}\n\
            [rig_chest]\nclass = \"gear\"\nsize = [3, 2]\nweight = 1.0\nname = \"Chest rig\"\n\
            rig = {{ magazine_slots = {{ rifle = 3 }} }}\n"
        );
        let mod_items = "[round_mod]\nclass = \"consumable\"\nsize = [1, 1]\nweight = 0.02\nname = \"Mod round\"\n\
            round = { caliber = \"5.56x45\", muzzle_velocity = 800.0, drag = 0.0, damage = 77, box_size = 10 }\n";
        let mod_kit = "[start]\nrig = \"rig_chest\"\n\
            weapons = { primary = { weapon = \"rifle\", magazine = \"mag_rifle\", round = \"round_ball\", rounds = 0 } }\n\
            magazines = [{ magazine = \"mag_rifle\", round = \"round_ball\", rounds = 0 }]\n\
            carried = [{ item = \"round_mod\", count = 5 }]\n";
        let (dir, roots) = with_mod(&items, &start_kit(2), Some(mod_items), Some(mod_kit));
        for file in ["player.toml", "carry.toml"] {
            std::fs::copy(
                content_root().join(file),
                dir.path().join("content").join(file),
            )
            .expect("the player file is copied beside the items");
        }
        let mut config = crate::tuning::shipped(&roots, START_KIT_ID)
            .expect("the modded start kit with a carried box loads");
        let torso = dummy_hit_volumes(0)
            .into_iter()
            .find(|volume| {
                volume.tag
                    == SurfaceTag::Part {
                        target: 0,
                        part: BodyPart::Torso,
                    }
                    .into()
            })
            .expect("a dummy has a torso volume");
        set_eye_above_centre(&mut config, torso.offset.y);
        let ticks = |count: u32| (config.load_ticks * count) as usize;
        let load_time = ticks(5);
        let reload_time =
            (config.remove_ticks + config.seat_ticks + config.charge_ticks) as usize + 2;
        let mut sim = SearchlightSim::new(
            long_floor(),
            Vec3::ZERO,
            &[Vec3::new(0.0, 0.0, 10.0)],
            config,
        );
        let idle = SearchlightCommand::default();
        let ask = |command| SearchlightCommand {
            inventory: Some(command),
            ..SearchlightCommand::default()
        };

        sim.tick(
            &ask(InventoryCommand::Load {
                magazine: Source::MagazineSlot(0),
                from: 0,
            }),
            DT,
        );
        for _ in 0..load_time {
            sim.tick(&idle, DT);
        }
        sim.tick(
            &SearchlightCommand {
                reload: true,
                ..SearchlightCommand::default()
            },
            DT,
        );
        for _ in 0..reload_time {
            sim.tick(&idle, DT);
        }
        let chambered = sim.rifle().chamber().cloned();
        sim.drain_feedback();
        let feedback = run_until_hit(
            &mut sim,
            &SearchlightCommand {
                fire: true,
                round_gravity: GravityScale::new(0.0).expect("a valid scale"),
                ..SearchlightCommand::default()
            },
        );

        assert_eq!(
            chambered,
            Some(ItemId::new("round_mod")),
            "the mod round is loaded"
        );
        let damages: Vec<u32> = feedback
            .iter()
            .filter_map(|feedback| match feedback {
                Feedback::Hit { report, .. } => Some(report.damage),
                _ => None,
            })
            .collect();
        assert_eq!(damages, [77], "the hit reports the mod round's damage");
    }

    fn carried_weapons(remains: &Remains) -> Vec<ItemId> {
        remains
            .carried
            .iter()
            .filter_map(|item| match item {
                Item::Weapon(gun) => gun.item().cloned(),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_shipped_items_define_the_one_handed_pistol_and_the_smg_with_their_own_magazines() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let weapon = |id: &str| match &items
            .require(id)
            .unwrap_or_else(|e| panic!("the shipped items lack {id}: {e}"))
            .kind
        {
            ItemKind::Weapon(def) => def.clone(),
            other => panic!("{id} is not a weapon: {other:?}"),
        };
        let magazine = |id: &str| match &items
            .require(id)
            .unwrap_or_else(|e| panic!("the shipped items lack {id}: {e}"))
            .kind
        {
            ItemKind::Magazine(spec) => spec.clone(),
            other => panic!("{id} is not a magazine: {other:?}"),
        };
        let round = match &items
            .require("round_pistol_ball")
            .unwrap_or_else(|e| panic!("the shipped items lack the pistol round: {e}"))
            .kind
        {
            ItemKind::Round(spec) => spec.clone(),
            other => panic!("round_pistol_ball is not a round: {other:?}"),
        };

        let (pistol, smg, rifle) = (weapon("pistol"), weapon("smg"), weapon("rifle"));
        let (mag_pistol, mag_smg) = (magazine("mag_pistol"), magazine("mag_smg"));

        assert_eq!(pistol.slot, WeaponSlotKind::Sidearm);
        assert!(pistol.one_handed);
        assert_eq!(smg.slot, WeaponSlotKind::LongGun);
        assert!(!smg.one_handed);
        assert_eq!(rifle.slot, WeaponSlotKind::LongGun);
        assert!(!rifle.one_handed);
        assert_ne!(
            pistol.well, smg.well,
            "each weapon has its own magazine well"
        );
        assert_eq!(mag_pistol.well, pistol.well);
        assert_eq!(mag_smg.well, smg.well);
        assert_eq!(mag_pistol.capacity, 15);
        assert_eq!(mag_smg.capacity, 30);
        assert_eq!(mag_pistol.caliber, round.caliber);
        assert_eq!(
            mag_smg.caliber, round.caliber,
            "one pistol caliber for both"
        );
        assert_eq!(mag_pistol.slot, SlotKind::new("pistol"));
        assert_eq!(mag_smg.slot, SlotKind::new("pistol"));
        assert!(
            round.box_size > 1,
            "the rounds come in a box: {}",
            round.box_size
        );
        assert!(round.damage > 0);
        assert!(pistol.draw_ticks > 0 && smg.draw_ticks > 0 && rifle.draw_ticks > 0);
    }

    #[test]
    fn the_shipped_weapons_reload_in_the_stage_times_that_leave_time_to_cut_the_charge() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");
        let stages = |id: &str| match &items
            .require(id)
            .unwrap_or_else(|e| panic!("the shipped items lack {id}: {e}"))
            .kind
        {
            ItemKind::Weapon(def) => (def.remove_ticks, def.seat_ticks, def.charge_ticks),
            other => panic!("{id} is not a weapon: {other:?}"),
        };

        let (rifle, smg, pistol) = (stages("rifle"), stages("smg"), stages("pistol"));

        assert_eq!(rifle, (39, 75, 60), "rifle (remove, seat, charge)");
        assert_eq!(smg, (33, 62, 50), "smg (remove, seat, charge)");
        assert_eq!(pistol, (26, 50, 40), "pistol (remove, seat, charge)");
    }

    #[test]
    fn on_every_shipped_weapon_an_empty_reload_outlasts_a_chambered_one_and_the_charge_is_long_enough_to_cut()
     {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");
        let items = load_kind::<ItemDef>(&roots, "items").expect("the shipped items.toml loads");

        for id in ["rifle", "smg", "pistol"] {
            let ItemKind::Weapon(def) = &items
                .require(id)
                .unwrap_or_else(|e| panic!("the shipped items lack {id}: {e}"))
                .kind
            else {
                panic!("{id} is not a weapon");
            };
            let chambered = def.remove_ticks + def.seat_ticks;
            let empty = chambered + def.charge_ticks;

            assert!(empty > chambered, "{id}: {empty} against {chambered}");
            assert!(def.charge_ticks >= 40, "{id}: charge {}", def.charge_ticks);
        }
    }

    #[test]
    fn the_shipped_start_kit_wears_a_loaded_pistol_in_the_sidearm_slot() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let kit = load(&roots, START_KIT_ID).expect("the shipped start kit loads");

        let loadout = &kit.loadout;
        assert_eq!(loadout.held_slot(), WeaponSlot::Primary);
        assert_eq!(
            loadout.weapon(WeaponSlot::Primary).and_then(Firearm::item),
            Some(&ItemId::new("rifle"))
        );
        let sidearm = loadout
            .weapon(WeaponSlot::Sidearm)
            .expect("the start kit wears a pistol");
        assert_eq!(sidearm.item(), Some(&ItemId::new("pistol")));
        let magazine = sidearm.magazine().unwrap();
        assert_eq!(magazine.item(), &ItemId::new("mag_pistol"));
        assert_eq!(magazine.capacity(), 15);
        assert_eq!(magazine.rounds(), 14, "full, one chambered");
        assert_eq!(loadout.weapon(WeaponSlot::Secondary), None);
        assert!(kit.rounds.contains_key(&ItemId::new("round_pistol_ball")));
        let spare_pistol_magazines = loadout
            .rig()
            .magazines()
            .filter(|magazine| magazine.item() == &ItemId::new("mag_pistol"))
            .count()
            + loadout
                .inventory()
                .iter()
                .filter(|item| matches!(item, Item::Magazine(m) if m.item() == &ItemId::new("mag_pistol")))
                .count();
        assert_eq!(
            spare_pistol_magazines, 0,
            "the start kit's pistol comes with the one loaded magazine and no spare"
        );
    }

    #[test]
    fn only_the_veteran_and_professional_kits_carry_the_smg_and_spare_pistol_magazines() {
        let roots = ContentRoots::base(&content_root()).expect("the shipped content folder");

        let table = [
            (Grade::Rookie, false, false),
            (Grade::Novice, false, false),
            (Grade::Experienced, false, false),
            (Grade::Veteran, true, true),
            (Grade::Professional, true, true),
        ];

        let seen: Vec<_> = table
            .iter()
            .map(|(grade, ..)| {
                let (remains, _) = load_enemy_for_grade(&roots, *grade)
                    .unwrap_or_else(|error| panic!("{}: {error}", grade.name()));
                let weapons = carried_weapons(&remains);
                let spare_pistol_magazines = remains.rig.as_ref().map_or(0, |rig| {
                    rig.magazines()
                        .filter(|magazine| magazine.item() == &ItemId::new("mag_pistol"))
                        .count()
                });
                (
                    *grade,
                    weapons.contains(&ItemId::new("smg")),
                    spare_pistol_magazines > 0,
                    weapons.first().cloned(),
                )
            })
            .collect();

        let expected: Vec<_> = table
            .iter()
            .map(|(grade, smg, spare)| (*grade, *smg, *spare, Some(ItemId::new("rifle"))))
            .collect();
        assert_eq!(
            seen, expected,
            "(grade, carries an SMG, has spare pistol magazines, first weapon)"
        );
    }

    #[test]
    fn a_mod_rifle_carried_by_enemies_equips_fires_reloads_and_loads() {
        use crate::input::{InventoryCommand, SearchlightCommand};
        use crate::sim::{Feedback, SearchlightSim};
        use crate::test_support::{DT, long_floor};
        use glam::Vec3;

        let mod_items = "[rifle_b]\nclass = \"weapon\"\nsize = [2, 5]\ncondition = 100\nweight = 3.2\nname = \"Rifle B\"\n\
            [rifle_b.weapon]\nslot = \"long_gun\"\nwell = \"rifle_b\"\nfire = \"semi_auto\"\ncooldown_ticks = 4\nremove_ticks = 12\nseat_ticks = 18\n\
            charge_ticks = 5\ncheck_ticks = 54\ncheck_look_at = 0.6\nmuzzle = { side = 0.10, down = 0.29, forward = 0.87 }\n\
            draw_ticks = 7\n\
            [mag_rifle_b]\nclass = \"gear\"\nsize = [1, 2]\nweight = 0.3\nname = \"Rifle B magazine\"\n\
            magazine = { well = \"rifle_b\", caliber = \"5.56x45\", capacity = 10, slot = \"rifle\" }\n";
        let mod_kits = "[start]\nrig = \"rig_chest\"\n\
            weapons = { primary = { weapon = \"rifle\", magazine = \"mag_rifle\", round = \"round_ball\" } }\n\
            magazines = [{ magazine = \"mag_rifle_b\", round = \"round_ball\", rounds = 0 }]\n\
            carried = [{ item = \"round_ball\", count = 10 }]\n\
            [enemy]\nrig = \"rig_chest\"\n\
            weapons = { primary = { weapon = \"rifle_b\", magazine = \"mag_rifle_b\", round = \"round_ball\", rounds = 5 } }\n";
        let (dir, roots) = with_mod(
            &items_toml(),
            &start_kit(2),
            Some(mod_items),
            Some(mod_kits),
        );
        for file in ["player.toml", "carry.toml"] {
            std::fs::copy(
                content_root().join(file),
                dir.path().join("content").join(file),
            )
            .expect("the player file is copied beside the items");
        }
        let mut config = crate::tuning::shipped_with_enemy(&roots, START_KIT_ID, ENEMY_KIT_ID)
            .expect("the modded start and enemy kits load");
        let mod_rifle = config
            .enemy_remains
            .carried
            .iter()
            .find_map(|item| match item {
                Item::Weapon(gun) if gun.item() == Some(&ItemId::new("rifle_b")) => {
                    Some(gun.clone())
                }
                _ => None,
            })
            .expect("the enemy's remains carry the mod rifle");
        let mut pack = config.loadout.inventory().to_vec();
        pack.push(Item::Weapon(mod_rifle));
        let rifle_at = pack.len() - 1;
        config.loadout = config.loadout.with_inventory(pack);
        let numbers = config.weapons.get(&ItemId::new("rifle_b")).cloned();
        let load_time = (config.load_ticks * 10) as usize;
        let mut sim = SearchlightSim::new(long_floor(), Vec3::ZERO, &[], config);
        let idle = SearchlightCommand::default();
        let ask = |command| SearchlightCommand {
            inventory: Some(command),
            ..SearchlightCommand::default()
        };

        sim.tick(
            &ask(InventoryCommand::Equip {
                from: Source::Inventory(rifle_at),
            }),
            DT,
        );
        let equipped = sim.loadout().weapon(WeaponSlot::Secondary).cloned();
        let numbers = numbers.expect("the sim knows the mod rifle's own numbers");
        sim.tick(
            &SearchlightCommand {
                switch: Some(WeaponSlot::Secondary),
                ..SearchlightCommand::default()
            },
            DT,
        );
        for _ in 0..numbers.draw_ticks {
            sim.tick(&idle, DT);
        }
        sim.drain_feedback();
        sim.tick(
            &SearchlightCommand {
                fire: true,
                ..SearchlightCommand::default()
            },
            DT,
        );
        let fired = sim.drain_feedback();
        let held = sim.loadout().held_weapon();
        let after_the_shot = (held.item().cloned(), held.magazine().unwrap().rounds());
        sim.tick(
            &ask(InventoryCommand::Load {
                magazine: Source::MagazineSlot(0),
                from: 0,
            }),
            DT,
        );
        for _ in 0..load_time {
            sim.tick(&idle, DT);
        }
        sim.tick(
            &SearchlightCommand {
                reload: true,
                ..SearchlightCommand::default()
            },
            DT,
        );
        for _ in 0..numbers.remove_ticks + numbers.seat_ticks + numbers.charge_ticks + 2 {
            sim.tick(&idle, DT);
        }

        assert_eq!(
            equipped.as_ref().and_then(Firearm::item),
            Some(&ItemId::new("rifle_b")),
            "the mod rifle equips into the free secondary slot"
        );
        assert_eq!(sim.loadout().held_slot(), WeaponSlot::Secondary);
        assert!(fired.contains(&Feedback::Fired), "{fired:?}");
        assert_eq!(
            after_the_shot,
            (Some(ItemId::new("rifle_b")), 3),
            "five rounds load as one chambered and four in the magazine; the shot leaves three"
        );
        assert_eq!(
            sim.loadout().held_weapon().magazine().unwrap().rounds(),
            10,
            "the magazine loaded from rifle rounds reloaded into the mod rifle"
        );
    }

    /// The shipped content with `items` as its `items.toml`, in a temporary folder.
    fn shipped_content_with_items(items: &str) -> (tempfile::TempDir, ContentRoots) {
        let dir = tempfile::tempdir().expect("a temporary content folder");
        std::fs::write(dir.path().join("items.toml"), items).expect("items");
        for file in ["kits.toml", "player.toml", "carry.toml"] {
            std::fs::copy(content_root().join(file), dir.path().join(file))
                .expect("the shipped file copies");
        }
        let roots = ContentRoots::base(dir.path()).expect("the copied content");
        (dir, roots)
    }

    #[test]
    fn a_given_smgs_round_that_launches_badly_from_its_barrel_is_refused() {
        let shipped =
            std::fs::read_to_string(content_root().join("items.toml")).expect("items.toml");
        // A second SMG on a 0.1 barrel that no kit holds, so only the level's give meets it.
        let slow_smg = r#"
[smg_slow]
name = "Slow submachine gun"
class = "weapon"
size = [2, 3]
weight = 2.8
condition = 100

[smg_slow.weapon]
well = "smg"
slot = "long_gun"
fire = "full_auto"
cooldown_ticks = 6
remove_ticks = 38
seat_ticks = 62
charge_ticks = 25
check_ticks = 54
check_look_at = 0.6
draw_ticks = 28
muzzle_velocity_factor = 0.1
muzzle = { side = 0.10, down = 0.25, forward = 0.60 }
"#;
        let (_dir, roots) = shipped_content_with_items(&format!("{shipped}\n{slow_smg}"));
        let load = |weapon: &str| {
            let gives = [ItemId::new(weapon), ItemId::new("round_pistol_ball")];
            crate::tuning::shipped_with_gives(&roots, START_KIT_ID, ENEMY_KIT_ID, &gives)
        };

        let fine = load("smg");
        let slowed = load("smg_slow");

        assert!(fine.is_ok(), "{:?}", fine.err());
        let Err(error) = slowed else {
            panic!("a 9x19 round a 0.1 SMG barrel slows to 38 m/s loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    round: given,
                    source: KitError::TooSlowFromWeapon { weapon, round },
                } if *weapon == ItemId::new("smg_slow")
                    && *round == ItemId::new("round_pistol_ball")
                    && *given == ItemId::new("round_pistol_ball")
            ),
            "{error:?}"
        );
    }
}
