//! The builders of the simulation's config: the kit's numbers around the shipped tuning.

use std::collections::{BTreeMap, BTreeSet};

use moho_physics::MoveSettings;
use searchlight_rules::prelude::*;

use moho_core::content::ContentRoots;

use super::movement::leg_ticks;
use super::{
    BODY_RADIUS, LOAD_TICKS, SEARCH_REACH, SEARCH_TICKS, SHIPPED_BODY, SHIPPED_CONVERGENCE,
    SHIPPED_HELD_BODY, SHIPPED_JOG_SPEED, SHIPPED_LEAN, SHIPPED_SPRINT_SPEED, SHIPPED_STANCE,
    SHIPPED_WALK_SPEED,
};
#[cfg(test)]
use super::{SHIPPED_CARRY, SHIPPED_PLAYER};
use crate::brain::EnemyTuning;
use crate::kit::{Catalogue, EnemyKits, KitLoadError, ResolvedEnemy, load_catalogue};
use crate::sim::{CarryConfig, SimConfig};

/// Builds the simulation tuning around the starting `kit`: its weapon's numbers and its loadout.
///
/// The carry config's item definitions are weightless placeholders, one per item the loadout
/// holds, so load is 0 here. Only tests build a config without content; the shipped game uses
/// [`shipped`], whose definitions come from the item catalogue.
#[cfg(test)]
pub fn tuning(kit: Kit) -> SimConfig {
    let weapon = rifle_item();
    let items = weightless(&distinct(loadout_items(&kit.loadout, &weapon)));
    build(
        kit,
        CarryConfig {
            player: SHIPPED_PLAYER,
            items,
            weapon,
        },
        SHIPPED_CARRY,
    )
}

/// The tuning around the starting `kit` with `carry` as its carry config and `rifle_carry` as
/// the rifle's lowering and raise times.
fn build(kit: Kit, carry: CarryConfig, rifle_carry: CarryTuning) -> SimConfig {
    let Kit {
        weapon,
        loadout,
        rounds,
    } = kit;
    SimConfig {
        move_settings: MoveSettings {
            max_speed: SHIPPED_JOG_SPEED,
            ground_accel: 80.0,
            friction: 10.0,
            stop_speed: 1.0,
            air_accel: 20.0,
            air_speed_cap: 1.0,
            gravity: None,
            jump_speed: 6.5,
            max_velocity: 90.0,
            autohop: false,
            crouch_ticks: leg_ticks(SHIPPED_STANCE.crouch_seconds),
            prone_ticks: leg_ticks(SHIPPED_STANCE.prone_seconds),
            lean_ticks: 0,
            push: None,
        },
        sprint_speed: SHIPPED_SPRINT_SPEED,
        walk_speed: SHIPPED_WALK_SPEED,
        gravity: 18.0,
        character_body: SHIPPED_BODY,
        rounds,
        weapons: BTreeMap::new(),
        cooldown_ticks: weapon.cooldown_ticks,
        remove_ticks: weapon.remove_ticks,
        seat_ticks: weapon.seat_ticks,
        charge_ticks: weapon.charge_ticks,
        check_ticks: weapon.check_ticks,
        check_look_at: weapon.check_look_at,
        muzzle_velocity_factor: weapon.muzzle_velocity_factor,
        muzzle: weapon.muzzle,
        convergence: SHIPPED_CONVERGENCE,
        body: BodyProfile {
            max_health: 100,
            head_status: 30,
            arm_status: 60,
            leg_status: 60,
        },
        loadout,
        enemy: EnemyTuning::default(),
        enemy_aim_at: BodyPart::Torso,
        lean: SHIPPED_LEAN,
        stance: SHIPPED_STANCE,
        held_body: SHIPPED_HELD_BODY,
        accuracy: AccuracyTuning {
            walk_spread: 0.03,
            settle_seconds: 0.35,
            per_shot: 0.015,
            fire_cap: 0.03,
            total_cap: 0.05,
            kick_per_shot: 0.02,
            kick_cap: 0.05,
            standing_cone_scale: 1.0,
            crouched_cone_scale: 0.7,
            prone_cone_scale: 0.5,
        },
        load_ticks: LOAD_TICKS,
        search_ticks: SEARCH_TICKS,
        search_reach: SEARCH_REACH,
        body_radius: BODY_RADIUS,
        enemy_remains: Remains::default(),
        grade_remains: BTreeMap::new(),
        carry,
        rifle_carry,
    }
}

/// The item id of the rifle the player holds, in [`tuning`]'s carry config.
#[cfg(test)]
fn rifle_item() -> ItemId {
    ItemId::new("rifle")
}

/// The distinct item ids among `carried`, in id order.
fn distinct(carried: Vec<Carried>) -> Vec<ItemId> {
    let ids: BTreeSet<ItemId> = carried.into_iter().map(|(id, _)| id).collect();
    ids.into_iter().collect()
}

/// A weightless plain definition for each of `ids`.
#[cfg(test)]
fn weightless(ids: &[ItemId]) -> BTreeMap<ItemId, searchlight_rules::ItemDef> {
    ids.iter()
        .map(|id| (id.clone(), crate::test_support::weighing(0.0)))
        .collect()
}

/// The shipped game's tuning: the kit `kit` of the content `roots`, with the catalogue's
/// definitions of everything it carries and `player.toml` as its carry config.
///
/// # Errors
///
/// A [`KitLoadError`] when the kit, the items or the player sheet cannot be loaded.
pub fn shipped(roots: &ContentRoots, kit: &str) -> Result<SimConfig, KitLoadError> {
    assemble(roots, kit, None, &[])
}

/// [`shipped`] with the kit `enemy_kit` as what every enemy leaves, its items defined by the
/// catalogue too.
///
/// # Errors
///
/// As [`shipped`], and for the enemy kit.
pub fn shipped_with_enemy(
    roots: &ContentRoots,
    kit: &str,
    enemy_kit: &str,
) -> Result<SimConfig, KitLoadError> {
    assemble(roots, kit, Some(enemy_kit), &[])
}

/// [`shipped_with_enemy`] with every item of `gives` defined too, and the stats of every round
/// among them joined to the round stats. Every round the player can hold is checked against
/// every gun the player can hold (the start kit's, looted, or given) whose magazines take it.
///
/// # Errors
///
/// As [`shipped_with_enemy`]; [`KitLoadError::Content`] naming a give the catalogue lacks;
/// [`KitLoadError::Given`] naming a round such a gun launches too slowly or at a speed that is
/// not finite, its source naming the gun;
/// [`KitLoadError::GivenWeaponWithoutMagazine`] and [`KitLoadError::GivenWeaponWithoutRound`]
/// naming a given weapon that has no magazine item of its well, or whose magazine's caliber has
/// no round item.
pub fn shipped_with_gives(
    roots: &ContentRoots,
    kit: &str,
    enemy_kit: &str,
    gives: &[ItemId],
) -> Result<SimConfig, KitLoadError> {
    assemble(roots, kit, Some(enemy_kit), gives)
}

fn assemble(
    roots: &ContentRoots,
    kit: &str,
    enemy_kit: Option<&str>,
    gives: &[ItemId],
) -> Result<SimConfig, KitLoadError> {
    let player = crate::player::load(roots)?;
    let rifle_carry = crate::player::load_carry(roots)?;
    // Every enemy kit loaded here passes the launch check against the player's barrel; grades
    // follow the enemy kit unless the kits define `{enemy_kit}_{grade}`.
    let (catalogue, enemy, graded) = match enemy_kit {
        Some(base) => {
            let (catalogue, remains, rounds) = crate::kit::load_start_and_enemy(roots, kit, base)?;
            let graded = graded_remains(&EnemyKits::load(roots)?, &catalogue, base, &remains)?;
            (catalogue, Some((remains, rounds)), graded)
        }
        None => (load_catalogue(roots, kit)?, None, BTreeMap::new()),
    };
    let mut carried = loadout_items(&catalogue.kit.loadout, &catalogue.weapon);
    if let Some((remains, _)) = &enemy {
        carried.extend(remains_items(remains, &catalogue.weapon));
    }
    for (remains, _) in graded.values() {
        carried.extend(remains_items(remains, &catalogue.weapon));
    }
    let ids: Vec<ItemId> = distinct(carried)
        .into_iter()
        .chain(gives.iter().cloned())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut items = catalogue.define(&ids)?;
    let magazines = catalogue.given_magazines(&items, gives)?;
    items.extend(catalogue.define(&magazines)?);
    let given_rounds: BTreeMap<ItemId, RoundStats> = gives
        .iter()
        .filter_map(|id| match &items.get(id)?.kind {
            ItemKind::Round(spec) => Some((id.clone(), spec.stats())),
            _ => None,
        })
        .collect();
    crate::kit::check_held_launch(&items)?;
    let weapons = items
        .iter()
        .filter_map(|(id, def)| match &def.kind {
            ItemKind::Weapon(weapon) => Some((id.clone(), weapon.clone())),
            _ => None,
        })
        .collect();
    let mut config = build(
        catalogue.kit,
        CarryConfig {
            player,
            items,
            weapon: catalogue.weapon,
        },
        rifle_carry,
    );
    config.weapons = weapons;
    let mut config = match enemy {
        Some((remains, rounds)) => with_enemy(config, remains, rounds),
        None => config,
    };
    for (grade, (remains, rounds)) in graded {
        join_rounds(&mut config, rounds);
        config.grade_remains.insert(grade, remains);
    }
    join_rounds(&mut config, given_rounds);
    Ok(config)
}

/// What each grade whose kit differs from `default` leaves, with its rounds' stats.
fn graded_remains(
    kits: &EnemyKits,
    catalogue: &Catalogue,
    base: &str,
    default: &Remains,
) -> Result<BTreeMap<Grade, ResolvedEnemy>, KitLoadError> {
    let mut graded = BTreeMap::new();
    for grade in Grade::LADDER {
        let resolved = kits.resolve_for_grade(base, grade)?;
        if resolved.0 != *default {
            crate::kit::check_enemy_launch(
                catalogue,
                &kits.kit_for_grade(base, grade),
                &resolved.1,
            )?;
            graded.insert(grade, resolved);
        }
    }
    Ok(graded)
}

/// Joins `rounds` to the round stats of `config`, which the sim flies and scores rounds with,
/// so a looted round still fires. A round the config already has keeps its stats.
fn join_rounds(config: &mut SimConfig, rounds: BTreeMap<ItemId, RoundStats>) {
    for (round, stats) in rounds {
        config.rounds.entry(round).or_insert(stats);
    }
}

/// `config` with `remains` as what every enemy leaves when it dies, and `rounds` joined to
/// its round stats.
fn with_enemy(
    mut config: SimConfig,
    remains: Remains,
    rounds: BTreeMap<ItemId, RoundStats>,
) -> SimConfig {
    join_rounds(&mut config, rounds);
    config.enemy_remains = remains;
    config
}

/// [`with_enemy`] for a config built by [`tuning`], where items of `remains` the carry config
/// does not define get weightless placeholders.
#[cfg(test)]
pub fn with_enemy_kit(
    mut config: SimConfig,
    remains: Remains,
    rounds: BTreeMap<ItemId, RoundStats>,
) -> SimConfig {
    let weapon = config.carry.weapon.clone();
    for (id, def) in weightless(&distinct(remains_items(&remains, &weapon))) {
        config.carry.items.entry(id).or_insert(def);
    }
    with_enemy(config, remains, rounds)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::test_support::{mag, rifle_from, rig_spec};

    pub(in crate::tuning) fn test_muzzle() -> searchlight_rules::MuzzleOffset {
        searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87).unwrap()
    }

    #[test]
    fn every_rifle_number_comes_from_the_kits_weapon() {
        let muzzle = searchlight_rules::MuzzleOffset::new(0.2, 0.15, 0.5).unwrap();
        let weapon = FirearmDef {
            slot: WeaponSlotKind::LongGun,
            draw_ticks: 0,
            one_handed: false,
            well: MagazineWell::new("test"),
            fire: FireBehaviour::SemiAuto,
            cooldown_ticks: 9,
            remove_ticks: 30,
            seat_ticks: 47,
            charge_ticks: 13,
            check_ticks: 17,
            check_look_at: searchlight_rules::CheckLookAt::try_from(0.25).unwrap(),
            muzzle_velocity_factor: VelocityFactor::default(),
            muzzle,
        };
        let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(2));
        rig.stow(mag(17, 17)).unwrap();
        let loadout = Loadout::new(rifle_from(mag(17, 17)), rig);
        let rounds = BTreeMap::from([(
            ItemId::new("test_round"),
            RoundStats {
                ballistics: Ballistics {
                    muzzle_velocity: 812.0,
                    drag: 1.5,
                },
                damage: 41,
            },
        )]);
        let kit = Kit {
            weapon,
            loadout: loadout.clone(),
            rounds: rounds.clone(),
        };

        let config = tuning(kit);

        assert_eq!(config.cooldown_ticks, 9);
        assert_eq!(config.remove_ticks, 30);
        assert_eq!(config.seat_ticks, 47);
        assert_eq!(config.charge_ticks, 13);
        assert_eq!(config.muzzle, muzzle);
        assert_eq!(config.loadout, loadout);
        assert_eq!(config.rounds, rounds);
    }

    #[test]
    fn a_shipped_shot_adds_more_spread_than_one_shipped_cooldown_sheds_so_a_burst_widens() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");
        let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
        let accuracy = config.accuracy;

        let shed = accuracy.fire_cap / accuracy.settle_seconds
            * config.cooldown_ticks as f32
            * crate::test_support::DT;

        assert!(
            accuracy.per_shot > shed,
            "a shot adds {} and a cooldown sheds {shed}",
            accuracy.per_shot
        );
    }

    #[test]
    fn a_shipped_shot_kicks_more_than_one_shipped_cooldown_sheds_so_a_burst_climbs() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");
        let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
        let accuracy = config.accuracy;

        let shed = accuracy.kick_cap / accuracy.settle_seconds
            * config.cooldown_ticks as f32
            * crate::test_support::DT;

        assert!(
            accuracy.kick_per_shot > shed,
            "a shot kicks {} and a cooldown sheds {shed}",
            accuracy.kick_per_shot
        );
        assert!(
            accuracy.kick_per_shot <= accuracy.kick_cap,
            "one shot kicks {} past the cap {}",
            accuracy.kick_per_shot,
            accuracy.kick_cap
        );
    }

    #[test]
    fn the_shipped_stances_tighten_the_cone_from_standing_to_crouched_to_prone() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");
        let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");
        let accuracy = config.accuracy;

        assert!(
            accuracy.standing_cone_scale > accuracy.crouched_cone_scale
                && accuracy.crouched_cone_scale > accuracy.prone_cone_scale
                && accuracy.prone_cone_scale > 0.0,
            "standing {}, crouched {}, prone {}",
            accuracy.standing_cone_scale,
            accuracy.crouched_cone_scale,
            accuracy.prone_cone_scale
        );
    }

    fn config_with_barrel(factor: f32) -> SimConfig {
        let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(1));
        rig.stow(mag(17, 17)).unwrap();
        tuning(Kit {
            weapon: FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("test"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                remove_ticks: 45,
                seat_ticks: 75,
                charge_ticks: 30,
                check_ticks: 54,
                check_look_at: searchlight_rules::CheckLookAt::try_from(0.6).unwrap(),
                muzzle_velocity_factor: VelocityFactor::try_from(factor).unwrap(),
                muzzle: test_muzzle(),
            },
            loadout: Loadout::new(rifle_from(mag(17, 17)), rig),
            rounds: BTreeMap::new(),
        })
    }

    #[test]
    fn the_config_takes_its_muzzle_velocity_factor_from_the_kits_weapon() {
        let short = config_with_barrel(0.8);
        let long = config_with_barrel(1.1);

        assert_eq!(short.muzzle_velocity_factor.get(), 0.8);
        assert_eq!(long.muzzle_velocity_factor.get(), 1.1);
    }

    pub(in crate::tuning) fn shipped_config() -> SimConfig {
        let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(1));
        rig.stow(mag(17, 17)).unwrap();
        tuning(Kit {
            weapon: FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("test"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                remove_ticks: 45,
                seat_ticks: 75,
                charge_ticks: 30,
                check_ticks: 54,
                check_look_at: searchlight_rules::CheckLookAt::try_from(0.6).unwrap(),
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: test_muzzle(),
            },
            loadout: Loadout::new(rifle_from(mag(17, 17)), rig),
            rounds: BTreeMap::new(),
        })
    }

    #[test]
    fn the_shipped_start_kit_carries_a_finite_positive_load_that_is_fine() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");

        let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");

        let kg = searchlight_rules::load(&config.loadout, &config.carry.weapon, |id| {
            config.carry.items.get(id)
        })
        .expect("every item in the start kit has a definition");
        let capacity = config
            .carry
            .player
            .baseline(searchlight_rules::Stat::CarryCapacity);
        assert!(kg.is_finite() && kg > 0.0, "{kg}");
        assert_eq!(
            searchlight_rules::load_state(kg, capacity, &config.carry.player.thresholds),
            searchlight_rules::LoadState::Fine,
            "{kg} kg of {capacity}"
        );
    }

    #[test]
    fn the_shipped_config_dresses_veterans_in_the_assault_rig() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");

        let config = shipped_with_enemy(&roots, crate::kit::START_KIT_ID, crate::kit::ENEMY_KIT_ID)
            .expect("the shipped tuning loads");

        let rig_of = |grade: Grade| {
            let remains = config
                .grade_remains
                .get(&grade)
                .unwrap_or(&config.enemy_remains);
            remains.rig.as_ref().map(|rig| rig.item().clone())
        };
        assert_eq!(rig_of(Grade::Veteran), Some(ItemId::new("rig_assault")));
        assert_eq!(rig_of(Grade::Rookie), Some(ItemId::new("rig_chest")));
        for remains in config.grade_remains.values().chain([&config.enemy_remains]) {
            for (item, _) in remains_items(remains, &config.carry.weapon) {
                assert!(
                    config.carry.items.contains_key(&item),
                    "{item} is missing from the carry table"
                );
            }
        }
    }

    fn start_and_enemy(gives: &[&str]) -> Result<SimConfig, KitLoadError> {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");
        let gives: Vec<ItemId> = gives.iter().map(|id| ItemId::new(*id)).collect();

        shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &gives,
        )
    }

    #[test]
    fn a_given_round_joins_the_round_stats_and_carry_definitions() {
        let ap = ItemId::new("round_rifle_ap");
        let crowbar = ItemId::new("crowbar");
        let without = start_and_enemy(&[]).expect("no gives load");

        let config = start_and_enemy(&["round_rifle_ap", "crowbar"]).expect("the gives load");

        assert!(
            !without.rounds.contains_key(&ap),
            "the shipped kits carry no AP round"
        );
        assert!(!without.carry.items.contains_key(&ap));
        assert!(!without.carry.items.contains_key(&crowbar));
        assert_eq!(
            config.rounds.get(&ap),
            Some(&RoundStats {
                ballistics: Ballistics {
                    muzzle_velocity: 960.0,
                    drag: 0.9,
                },
                damage: 40,
            })
        );
        let ball = config
            .rounds
            .get(&ItemId::new("round_rifle_ball"))
            .expect("the start kit's ball round keeps its stats");
        assert_eq!(ball.damage, 30);
        let defined = config.carry.items.get(&ap).map(|def| &def.kind);
        assert!(
            matches!(defined, Some(ItemKind::Round(spec)) if spec.box_size == 20),
            "{defined:?}"
        );
        let tool = config.carry.items.get(&crowbar);
        assert!(
            tool.is_some_and(|def| matches!(def.kind, ItemKind::Plain)),
            "{tool:?}"
        );
        assert!(!config.rounds.contains_key(&crowbar));
    }

    #[test]
    fn a_given_round_the_players_barrel_slows_too_far_fails_the_launch_naming_it() {
        let shipped = crate::content_root();
        let items = std::fs::read_to_string(shipped.join("items.toml")).expect("items.toml");
        let items = items.replacen(
            "charge_ticks = 60",
            "charge_ticks = 60\nmuzzle_velocity_factor = 0.5",
            1,
        );
        let slow = "\n[round_rifle_slow]\nname = \"Slow round\"\nclass = \"consumable\"\nsize = [1, 1]\nweight = 0.01\nround = { caliber = \"5.56x45\", muzzle_velocity = 150.0, drag = 1.0, damage = 20, box_size = 20 }\n";
        let dir = tempfile::tempdir().expect("a temporary content folder");
        std::fs::write(dir.path().join("items.toml"), format!("{items}{slow}")).expect("items");
        for file in ["kits.toml", "player.toml", "carry.toml"] {
            std::fs::copy(shipped.join(file), dir.path().join(file)).expect("the file copies");
        }
        let roots = ContentRoots::base(dir.path()).expect("the copied content");
        let load = |gives: &[&str]| {
            let gives: Vec<ItemId> = gives.iter().map(|id| ItemId::new(*id)).collect();
            shipped_with_gives(
                &roots,
                crate::kit::START_KIT_ID,
                crate::kit::ENEMY_KIT_ID,
                &gives,
            )
        };

        let fast = load(&["round_rifle_ap"]);
        let slowed = load(&["round_rifle_ap", "round_rifle_slow"]);

        assert!(fast.is_ok(), "{:?}", fast.err());
        let Err(error) = slowed else {
            panic!("a round the barrel slows to 75 m/s loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    round: given,
                    source: KitError::TooSlowFromWeapon { weapon, round },
                } if *weapon == ItemId::new("rifle")
                    && *round == ItemId::new("round_rifle_slow")
                    && *given == ItemId::new("round_rifle_slow")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_given_weapon_whose_barrel_slows_a_kit_round_too_far_fails_the_launch_naming_it() {
        let short = r#"
[rifle_short]
name = "Short rifle"
class = "weapon"
size = [2, 5]
weight = 3.4
condition = 100

[rifle_short.weapon]
slot = "long_gun"
well = "rifle"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 45
seat_ticks = 75
charge_ticks = 30
check_ticks = 54
check_look_at = 0.6
draw_ticks = 40
muzzle_velocity_factor = 0.1
muzzle = { side = 0.04, down = 0.10, forward = 0.657 }
"#;
        let (_dir, roots) = content_with_extra_items(short);

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[ItemId::new("rifle_short")],
        );

        let Err(error) = loaded else {
            panic!("a given weapon whose barrel slows the start kit's round too far loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    source: KitError::TooSlowFromWeapon { weapon, round },
                    ..
                } if *weapon == ItemId::new("rifle_short")
                    && *round == ItemId::new("round_rifle_ball")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_give_naming_an_item_the_catalogue_lacks_fails_naming_it() {
        let Err(error) = start_and_enemy(&["round_rifle_ap", "round_unobtainium"]) else {
            panic!("a give the catalogue lacks loaded");
        };

        assert!(
            matches!(
                &error,
                KitLoadError::Content(moho_core::content::ContentError::MissingId { id, .. })
                    if id == "round_unobtainium"
            ),
            "{error:?}"
        );
        assert!(error.to_string().contains("round_unobtainium"), "{error}");
    }

    #[test]
    fn a_post_naming_an_unknown_item_refuses_to_start_and_names_item() {
        let Err(error) = start_and_enemy(&["smg", "mag_smg", "banana_gun"]) else {
            panic!("a post naming an item the catalogue lacks loaded");
        };

        assert!(
            matches!(
                &error,
                KitLoadError::Content(moho_core::content::ContentError::MissingId { id, .. })
                    if id == "banana_gun"
            ),
            "{error:?}"
        );
        assert!(error.to_string().contains("banana_gun"), "{error}");
    }

    /// The shipped content with `extra` items appended to its `items.toml`.
    fn content_with_extra_items(extra: &str) -> (tempfile::TempDir, ContentRoots) {
        let shipped = crate::content_root();
        let items = std::fs::read_to_string(shipped.join("items.toml")).expect("items.toml");
        let dir = tempfile::tempdir().expect("a temporary content folder");
        std::fs::write(dir.path().join("items.toml"), format!("{items}\n{extra}")).expect("items");
        for file in ["kits.toml", "player.toml", "carry.toml"] {
            std::fs::copy(shipped.join(file), dir.path().join(file)).expect("the file copies");
        }
        let roots = ContentRoots::base(dir.path()).expect("the copied content");
        (dir, roots)
    }

    const BLASTER: &str = r#"
[blaster]
name = "Blaster"
class = "weapon"
size = [2, 3]
weight = 2.0
condition = 100

[blaster.weapon]
slot = "long_gun"
well = "plasma"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 45
seat_ticks = 75
charge_ticks = 20
check_ticks = 54
check_look_at = 0.6
draw_ticks = 28
muzzle = { side = 0.10, down = 0.25, forward = 0.60 }
"#;

    const PLASMA_MAGAZINE: &str = r#"
[mag_plasma]
name = "Plasma cell"
class = "gear"
size = [1, 1]
weight = 0.2
magazine = { well = "plasma", caliber = "plasma", capacity = 10, slot = "pistol" }
"#;

    fn blaster_load(roots: &ContentRoots) -> Result<SimConfig, KitLoadError> {
        shipped_with_gives(
            roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[ItemId::new("blaster")],
        )
    }

    #[test]
    fn a_given_weapon_with_no_magazine_of_its_well_is_refused() {
        let (_dir, roots) = content_with_extra_items(BLASTER);

        let Err(error) = blaster_load(&roots) else {
            panic!("a given weapon no magazine item fits loaded");
        };

        assert!(
            matches!(
                &error,
                KitLoadError::GivenWeaponWithoutMagazine { weapon, well }
                    if *weapon == ItemId::new("blaster") && *well == MagazineWell::new("plasma")
            ),
            "{error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains("blaster") && text.contains("plasma"),
            "{text}"
        );
    }

    #[test]
    fn a_given_weapon_whose_caliber_has_no_round_is_refused() {
        let (_dir, roots) = content_with_extra_items(&format!("{BLASTER}{PLASMA_MAGAZINE}"));

        let Err(error) = blaster_load(&roots) else {
            panic!("a given weapon whose magazine's caliber has no round loaded");
        };

        assert!(
            matches!(
                &error,
                KitLoadError::GivenWeaponWithoutRound { weapon, magazine, caliber }
                    if *weapon == ItemId::new("blaster")
                        && *magazine == ItemId::new("mag_plasma")
                        && *caliber == Caliber::new("plasma")
            ),
            "{error:?}"
        );
        let text = error.to_string();
        assert!(
            text.contains("blaster") && text.contains("mag_plasma") && text.contains("plasma"),
            "{text}"
        );
    }

    #[test]
    fn a_given_weapon_with_a_magazine_and_a_round_loads_with_its_definitions() {
        let round = r#"
[round_plasma]
name = "Plasma bolt"
class = "consumable"
size = [1, 1]
weight = 0.01
round = { caliber = "plasma", muzzle_velocity = 900.0, drag = 1.0, damage = 25, box_size = 10 }
"#;
        let (_dir, roots) = content_with_extra_items(&format!("{BLASTER}{PLASMA_MAGAZINE}{round}"));

        let config = blaster_load(&roots).expect("a weapon with a magazine and a round loads");

        for item in ["blaster", "mag_plasma"] {
            assert!(
                config.carry.items.contains_key(&ItemId::new(item)),
                "{item} is not defined in the carry table"
            );
        }
    }

    /// An SMG whose barrel launches rounds at `factor` of their muzzle velocity.
    fn smg_with_barrel(id: &str, factor: f32) -> String {
        format!(
            r#"
[{id}]
name = "Barrelled SMG"
class = "weapon"
size = [2, 3]
weight = 2.8
condition = 100

[{id}.weapon]
well = "smg"
slot = "long_gun"
fire = "full_auto"
cooldown_ticks = 6
remove_ticks = 33
seat_ticks = 62
charge_ticks = 50
check_ticks = 54
check_look_at = 0.6
draw_ticks = 28
muzzle_velocity_factor = {factor}
muzzle = {{ side = 0.10, down = 0.25, forward = 0.60 }}
"#
        )
    }

    /// A second magazine type of the `smg` well, ordered after `mag_smg`, in another caliber.
    const TT_MAGAZINE: &str = r#"
[mag_smg_tt]
name = "SMG 7.62x25 magazine"
class = "gear"
size = [1, 2]
weight = 0.3
magazine = { well = "smg", caliber = "7.62x25", capacity = 30, slot = "pistol" }
"#;

    fn tt_round(muzzle_velocity: f32) -> String {
        format!(
            r#"
[round_tt]
name = "7.62x25 round"
class = "consumable"
size = [1, 1]
weight = 0.01
round = {{ caliber = "7.62x25", muzzle_velocity = {muzzle_velocity:?}, drag = 1.0, damage = 20, box_size = 30 }}
"#
        )
    }

    #[test]
    fn a_round_reaching_a_given_gun_by_a_second_magazine_type_is_launch_checked() {
        let extra = format!(
            "{}{TT_MAGAZINE}{}",
            smg_with_barrel("smg_half", 0.5),
            tt_round(190.0)
        );
        let (_dir, roots) = content_with_extra_items(&extra);

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[
                ItemId::new("smg_half"),
                ItemId::new("mag_smg_tt"),
                ItemId::new("round_tt"),
            ],
        );

        let Err(error) = loaded else {
            panic!("a round the given SMG's barrel slows to 95 m/s loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    round: given,
                    source: KitError::TooSlowFromWeapon { weapon, round },
                } if *weapon == ItemId::new("smg_half")
                    && *round == ItemId::new("round_tt")
                    && *given == ItemId::new("round_tt")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_given_round_is_launch_checked_against_a_lootable_gun() {
        let fast = r#"
[round_pistol_fast]
name = "9x19 fast round"
class = "consumable"
size = [1, 1]
weight = 0.008
round = { caliber = "9x19", muzzle_velocity = 500.0, drag = 2.5, damage = 20, box_size = 30 }
"#;
        let extra = format!("{}{fast}", smg_with_barrel("smg_slow", 0.25));
        let (dir, _) = content_with_extra_items(&extra);
        let kits = std::fs::read_to_string(dir.path().join("kits.toml")).expect("kits.toml");
        let carried = r#"round = "round_rifle_ball" } }
magazines = [
    { magazine = "mag_rifle", round = "round_rifle_ball", rounds = 12 },
]"#;
        let looted = r#"round = "round_rifle_ball" }, secondary = { weapon = "smg_slow", magazine = "mag_smg", round = "round_pistol_fast", rounds = 20 } }
magazines = [
    { magazine = "mag_rifle", round = "round_rifle_ball", rounds = 12 },
]"#;
        assert!(kits.contains(carried), "the enemy kit changed shape");
        std::fs::write(
            dir.path().join("kits.toml"),
            kits.replacen(carried, looted, 1),
        )
        .expect("kits.toml");
        let roots = ContentRoots::base(dir.path()).expect("the edited content");

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[ItemId::new("round_pistol_ball")],
        );

        let Err(error) = loaded else {
            panic!("a given round the enemy's SMG slows to 95 m/s loaded");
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

    #[test]
    fn a_round_no_magazine_of_the_gun_takes_is_not_checked_against_it() {
        let slow_rifle_round = r#"
[round_rifle_slow]
name = "Slow 5.56 round"
class = "consumable"
size = [1, 1]
weight = 0.01
round = { caliber = "5.56x45", muzzle_velocity = 150.0, drag = 1.0, damage = 20, box_size = 20 }
"#;
        let extra = format!("{}{slow_rifle_round}", smg_with_barrel("smg_half", 0.5));
        let (_dir, roots) = content_with_extra_items(&extra);

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[ItemId::new("smg_half"), ItemId::new("round_rifle_slow")],
        );

        assert!(loaded.is_ok(), "{:?}", loaded.err());
    }

    /// A weapon of `well` whose barrel launches rounds at `factor` of their muzzle velocity, a
    /// magazine of `well` taking `caliber`, and a round of `caliber` at `muzzle_velocity`.
    fn gun_set(id: &str, well: &str, caliber: &str, factor: &str, muzzle_velocity: &str) -> String {
        format!(
            r#"
[{id}]
name = "Gun {id}"
class = "weapon"
size = [2, 3]
weight = 2.0
condition = 100

[{id}.weapon]
slot = "long_gun"
well = "{well}"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 45
seat_ticks = 75
charge_ticks = 20
check_ticks = 54
check_look_at = 0.6
draw_ticks = 28
muzzle_velocity_factor = {factor}
muzzle = {{ side = 0.10, down = 0.25, forward = 0.60 }}

[mag_{well}]
name = "Magazine {well}"
class = "gear"
size = [1, 1]
weight = 0.2
magazine = {{ well = "{well}", caliber = "{caliber}", capacity = 10, slot = "pistol" }}

[round_{caliber}]
name = "Round {caliber}"
class = "consumable"
size = [1, 1]
weight = 0.01
round = {{ caliber = "{caliber}", muzzle_velocity = {muzzle_velocity}, drag = 1.0, damage = 20, box_size = 10 }}
"#
        )
    }

    #[test]
    fn the_first_weapon_in_id_order_reports_its_own_first_slow_round() {
        let extra = format!(
            "{}{}",
            gun_set("a_gun", "wa", "z", "0.5", "150.0"),
            gun_set("b_gun", "wb", "a", "0.5", "150.0")
        );
        let (_dir, roots) = content_with_extra_items(&extra);
        let gives = ["b_gun", "mag_wb", "round_a", "a_gun", "mag_wa", "round_z"].map(ItemId::new);

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &gives,
        );

        let Err(error) = loaded else {
            panic!("two guns that slow a given round loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    round: given,
                    source: KitError::TooSlowFromWeapon { weapon, round },
                } if *weapon == ItemId::new("a_gun")
                    && *round == ItemId::new("round_z")
                    && *given == ItemId::new("round_z")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_start_kit_weapon_is_checked_against_a_given_round_only_an_enemy_kit_magazine_takes() {
        let shipped = crate::content_root();
        let items = std::fs::read_to_string(shipped.join("items.toml")).expect("items.toml");
        let items = items.replacen(
            "charge_ticks = 60",
            "charge_ticks = 60\nmuzzle_velocity_factor = 0.5",
            1,
        );
        let second = r#"
[mag_rifle_x]
name = "Rifle magazine x"
class = "gear"
size = [1, 2]
weight = 0.25
magazine = { well = "rifle", caliber = "7.62x39", capacity = 30, slot = "rifle" }

[round_x_fast]
name = "7.62x39 fast round"
class = "consumable"
size = [1, 1]
weight = 0.01
round = { caliber = "7.62x39", muzzle_velocity = 300.0, drag = 1.0, damage = 20, box_size = 20 }

[round_x_slow]
name = "7.62x39 slow round"
class = "consumable"
size = [1, 1]
weight = 0.01
round = { caliber = "7.62x39", muzzle_velocity = 150.0, drag = 1.0, damage = 20, box_size = 20 }
"#;
        let kits = std::fs::read_to_string(shipped.join("kits.toml")).expect("kits.toml");
        let anchor = r#"round = "round_rifle_ball" } }
magazines = [
    { magazine = "mag_rifle", round = "round_rifle_ball", rounds = 12 },
]"#;
        assert!(kits.contains(anchor), "the enemy kit changed shape");
        let kits = kits.replacen(
            anchor,
            r#"round = "round_rifle_ball" } }
magazines = [
    { magazine = "mag_rifle_x", round = "round_x_fast", rounds = 12 },
]"#,
            1,
        );
        let dir = tempfile::tempdir().expect("a temporary content folder");
        std::fs::write(dir.path().join("items.toml"), format!("{items}{second}")).expect("items");
        std::fs::write(dir.path().join("kits.toml"), kits).expect("kits");
        for file in ["player.toml", "carry.toml"] {
            std::fs::copy(shipped.join(file), dir.path().join(file)).expect("the file copies");
        }
        let roots = ContentRoots::base(dir.path()).expect("the edited content");

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[ItemId::new("round_x_slow")],
        );

        let Err(error) = loaded else {
            panic!("a round the start rifle's barrel slows to 75 m/s loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    source: KitError::TooSlowFromWeapon { weapon, round },
                    ..
                } if *weapon == ItemId::new("rifle") && *round == ItemId::new("round_x_slow")
            ),
            "{error:?}"
        );
    }

    #[test]
    fn a_round_whose_launch_speed_overflows_in_a_second_magazine_type_is_refused() {
        let extra = format!(
            "{}{TT_MAGAZINE}{}",
            smg_with_barrel("smg_big", 1000.0),
            r#"
[round_tt]
name = "Huge round"
class = "consumable"
size = [1, 1]
weight = 0.01
round = { caliber = "7.62x25", muzzle_velocity = 1e37, drag = 1.0, damage = 20, box_size = 30 }
"#
        );
        let (_dir, roots) = content_with_extra_items(&extra);

        let loaded = shipped_with_gives(
            &roots,
            crate::kit::START_KIT_ID,
            crate::kit::ENEMY_KIT_ID,
            &[
                ItemId::new("smg_big"),
                ItemId::new("mag_smg_tt"),
                ItemId::new("round_tt"),
            ],
        );

        let Err(error) = loaded else {
            panic!("a round whose launch speed overflows loaded");
        };
        assert!(
            matches!(
                &error,
                KitLoadError::Given {
                    round: given,
                    source: KitError::NotFiniteFromWeapon { weapon, round },
                } if *weapon == ItemId::new("smg_big")
                    && *round == ItemId::new("round_tt")
                    && *given == ItemId::new("round_tt")
            ),
            "{error:?}"
        );
    }
}
