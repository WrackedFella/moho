//! The simulation's tuning, with the rifle's numbers taken from its definition.

use std::collections::{BTreeMap, BTreeSet};

use moho_physics::{CharacterBody, Hull, HullShape, MoveSettings, Stature};
use searchlight_rules::prelude::*;

use moho_core::content::ContentRoots;

use crate::brain::EnemyTuning;
use crate::kit::{Catalogue, EnemyKits, KitLoadError, ResolvedEnemy, load_catalogue};
use crate::sim::{CarryConfig, SimConfig};

/// The player's and every target's body: Source's 0.81 m wide, 1.83 m tall capsule, eye at
/// 1.63 m.
pub const SHIPPED_BODY: CharacterBody = CharacterBody {
    standing: Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: 0.405,
            length: 1.83,
        },
        eye_height: 1.63,
    },
    crouched: Some(Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: 0.405,
            length: 1.15,
        },
        eye_height: 1.05,
    }),
    // Lying: the hull's length is along the facing, so it is 0.5 m tall and the eye is 0.35 m up.
    prone: Some(Stature {
        hull: Hull {
            shape: HullShape::Capsule,
            radius: 0.25,
            length: 1.8,
        },
        eye_height: 0.35,
    }),
    lean: moho_physics::Lean {
        upright: moho_physics::LeanReach {
            distance: 0.0,
            roll: 0.0,
        },
        prone: moho_physics::LeanReach {
            distance: 0.0,
            roll: 0.0,
        },
        head_radius: 0.0,
    },
};

/// Where the player's rounds aim: at the crosshair ray's first hit, at least 1 m out, else at 100 m
/// (the zeroing distance, until scopes exist).
pub const SHIPPED_CONVERGENCE: Convergence = Convergence {
    min: 1.0,
    fallback: 100.0,
};

/// The player's default pace, a jog, in metres per second, before load and lean slow it.
pub const SHIPPED_JOG_SPEED: f32 = 6.0;

/// The player's sprinting pace, a run, in metres per second, before load and lean slow it.
pub const SHIPPED_SPRINT_SPEED: f32 = 8.0;

/// The player's pace while any part of the move is backward, in metres per second, before load
/// and lean slow it.
pub const SHIPPED_BACKPEDAL_SPEED: f32 = 1.9;

/// The player's lean: a full lean shifts the eye 0.35 m and rolls 12 degrees (standing or
/// crouched) or 0.2 m and 6 degrees (prone), blends in over 0.25 s, and halves
/// every gait while held.
pub const SHIPPED_LEAN: LeanTuning = LeanTuning {
    shift: 0.35,
    roll: 12.0_f32.to_radians(),
    prone_shift: 0.2,
    prone_roll: 6.0_f32.to_radians(),
    blend_seconds: 0.25,
    speed_factor: 0.5,
};

/// The player's stances: a stand-or-crouch leg takes 0.3 s, a crouch-or-prone leg 0.7 s, and
/// walking crouched or prone is half and a fifth of walking speed.
pub const SHIPPED_STANCE: StanceTuning = StanceTuning {
    crouch_seconds: 0.3,
    prone_seconds: 0.7,
    crouch_speed_factor: 0.5,
    crawl_speed_factor: 0.2,
    prone_turn_rate: 90.0_f32.to_radians(),
};

/// The ticks a leg of `seconds` takes.
fn leg_ticks(seconds: f32) -> u16 {
    (seconds * crate::TICK_HZ as f32).round() as u16
}

/// The body the player sees: it walks from 0.3 m/s, pitches with the view up to 45 degrees
/// either way, and stands with its head bone 0.10 m behind the eye.
pub const SHIPPED_HELD_BODY: HeldBodyTuning = HeldBodyTuning {
    walk_from: 0.3,
    up_limit: 45.0_f32.to_radians(),
    down_limit: 45.0_f32.to_radians(),
    eye_ahead: 0.10,
};

/// The player's attribute sheet as `content/player.toml` ships it, for a config built with no
/// content roots at hand.
pub const SHIPPED_PLAYER: PlayerDef = PlayerDef {
    strength: 10.0,
    carry_capacity_per_strength: 3.0,
    movement_speed: 1.0,
    stamina_pool: 5.0,
    recovery_per_second: 1.0,
    restart_fraction: 0.25,
    slowed_scale: 0.7,
    thresholds: LoadThresholds {
        slowed: 0.6,
        no_sprint: 0.8,
        cannot_move: 1.0,
    },
};

/// Ticks the rig strip stays up after a reload or switch.
pub const STRIP_FADE_TICKS: u32 = 180;

/// Ticks a magazine check's reading stays up: 2 s.
pub const CHECK_SHOW_TICKS: u32 = 120;

/// Ticks one round takes to load from an ammo box: 0.75 s.
pub const LOAD_TICKS: u32 = 45;

/// Ticks a search of a dead enemy takes: 1.5 s.
pub const SEARCH_TICKS: u32 = 90;

/// How far from the eye a body can be searched, in metres: the eye stands 1.63 m over the floor
/// point a body lies at, so this reaches about 1.9 m along the floor.
pub const SEARCH_REACH: f32 = 2.5;

/// How close to the use ray a body's point must pass for the body to be in view, in metres.
pub const BODY_RADIUS: f32 = 0.8;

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
    )
}

/// The tuning around the starting `kit` with `carry` as its carry config.
fn build(kit: Kit, carry: CarryConfig) -> SimConfig {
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
        },
        sprint_speed: SHIPPED_SPRINT_SPEED,
        backpedal_speed: SHIPPED_BACKPEDAL_SPEED,
        gravity: 18.0,
        character_body: SHIPPED_BODY,
        rounds,
        weapons: BTreeMap::new(),
        cooldown_ticks: weapon.cooldown_ticks,
        reload_ticks: weapon.reload_ticks,
        charge_ticks: weapon.charge_ticks,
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
/// among them checked against the player's barrel and joined to the round stats.
///
/// # Errors
///
/// As [`shipped_with_enemy`]; [`KitLoadError::Content`] naming a give the catalogue lacks;
/// [`KitLoadError::Given`] naming a given round the player's barrel launches too slowly or at a
/// speed that is not finite.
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
    let items = catalogue.define(&ids)?;
    let given_rounds: BTreeMap<ItemId, RoundStats> = gives
        .iter()
        .filter_map(|id| match &items.get(id)?.kind {
            ItemKind::Round(spec) => Some((id.clone(), spec.stats())),
            _ => None,
        })
        .collect();
    crate::kit::check_given_launch(&catalogue, &given_rounds)?;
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
mod tests {
    use super::*;
    use crate::input::SearchlightCommand;
    use crate::sim::SearchlightSim;
    use crate::test_support::{DT, arena_with, mag, rifle_from, rig_spec};
    use glam::Vec3;
    use moho_physics::{Hull, HullShape, Stature};
    use std::collections::BTreeMap;

    fn test_muzzle() -> searchlight_rules::MuzzleOffset {
        searchlight_rules::MuzzleOffset::new(0.10, 0.29, 0.87).unwrap()
    }

    #[test]
    fn the_shipped_convergence_is_a_1_m_floor_and_a_100_m_fallback() {
        let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");

        let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");

        assert_eq!(
            config.convergence,
            searchlight_rules::Convergence {
                min: 1.0,
                fallback: 100.0
            }
        );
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
            reload_ticks: 77,
            charge_ticks: 13,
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
        assert_eq!(config.reload_ticks, 77);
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
                reload_ticks: 120,
                charge_ticks: 30,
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

    fn shipped_config() -> SimConfig {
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
                reload_ticks: 120,
                charge_ticks: 30,
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: test_muzzle(),
            },
            loadout: Loadout::new(rifle_from(mag(17, 17)), rig),
            rounds: BTreeMap::new(),
        })
    }

    #[test]
    fn the_shipped_standing_body_is_sources_0_81_m_wide_1_83_m_tall_capsule_with_its_eye_at_1_63_m()
    {
        let config = shipped_config();

        assert_eq!(
            config.character_body,
            CharacterBody {
                standing: Stature {
                    hull: Hull {
                        shape: HullShape::Capsule,
                        radius: 0.405,
                        length: 1.83,
                    },
                    eye_height: 1.63,
                },
                crouched: config.character_body.crouched,
                prone: config.character_body.prone,
                lean: moho_physics::Lean::default(),
            }
        );
    }

    #[test]
    fn the_player_and_a_target_settle_on_a_flat_floor_at_the_shipped_heights() {
        let arena = arena_with(
            &[],
            Vec3::new(0.0, 0.0, -10.0),
            &[Vec3::new(0.0, 0.0, 10.0)],
            &[Vec3::new(0.0, 0.0, 6.0)],
        );
        let mut sim = SearchlightSim::start(arena, shipped_config());

        for _ in 0..90 {
            sim.tick(&SearchlightCommand::default(), DT);
        }

        let player = sim.player();
        let target = sim.enemy_state(0).expect("the enemy is alive");
        assert!(player.grounded, "{player:?}");
        assert!((player.position.y - 0.915).abs() < 0.03, "{player:?}");
        assert!(
            (sim.player_eye().y - 1.63).abs() < 0.03,
            "the player's eye is 1.63 m above the floor, got {}",
            sim.player_eye().y
        );
        assert!((target.position.y - 0.915).abs() < 0.03, "{target:?}");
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

    #[test]
    fn the_shipped_lean_is_0_35_m_and_12_degrees() {
        let mut rig = Rig::new(ItemId::new("test_rig"), &rig_spec(1));
        rig.stow(mag(17, 17)).unwrap();
        let kit = Kit {
            weapon: FirearmDef {
                slot: WeaponSlotKind::LongGun,
                draw_ticks: 0,
                one_handed: false,
                well: MagazineWell::new("test"),
                fire: FireBehaviour::SemiAuto,
                cooldown_ticks: 6,
                reload_ticks: 120,
                charge_ticks: 30,
                muzzle_velocity_factor: VelocityFactor::default(),
                muzzle: test_muzzle(),
            },
            loadout: Loadout::new(rifle_from(mag(17, 17)), rig),
            rounds: BTreeMap::new(),
        };

        let config = tuning(kit);

        assert_eq!(config.lean.shift, 0.35);
        assert!((config.lean.roll - 12.0_f32.to_radians()).abs() < 1e-6);
        assert_eq!(config.lean.blend_seconds, 0.25);
        assert_eq!(config.lean.speed_factor, 0.5);
    }

    #[test]
    fn the_shipped_body_crouches_to_a_1_15_m_capsule_with_its_eye_at_1_05_m() {
        let config = shipped_config();

        assert_eq!(
            config.character_body.crouched,
            Some(Stature {
                hull: Hull {
                    shape: HullShape::Capsule,
                    radius: 0.405,
                    length: 1.15,
                },
                eye_height: 1.05,
            })
        );
    }

    #[test]
    fn the_shipped_crouch_leg_takes_18_ticks() {
        let config = shipped_config();

        assert_eq!(config.move_settings.crouch_ticks, 18);
    }

    #[test]
    fn the_shipped_config_jogs_at_6_and_sprints_at_8() {
        let config = shipped_config();

        assert_eq!(config.move_settings.max_speed, 6.0);
        assert_eq!(config.sprint_speed, 8.0);
    }

    #[test]
    fn the_shipped_config_backs_up_at_1_9_below_the_jog() {
        let config = shipped_config();

        assert_eq!(config.backpedal_speed, 1.9);
        assert!(config.backpedal_speed < config.move_settings.max_speed);
    }

    /// Ticks that settle both a lean blend and the climb to a steady speed.
    const SETTLE_TICKS: usize = 120;

    /// The shipped config on a long floor, the player holding `command` until its speed is steady.
    fn steady_sim(command: &SearchlightCommand) -> SearchlightSim {
        let mut sim = SearchlightSim::new(
            crate::test_support::long_floor(),
            Vec3::ZERO,
            &[],
            shipped_config(),
        );
        for _ in 0..SETTLE_TICKS {
            sim.tick(command, DT);
        }
        sim
    }

    fn forward(lean: Option<LeanSide>, sprint: bool) -> SearchlightCommand {
        SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: 1.0,
                ..moho_physics::CharacterCommand::default()
            },
            lean,
            sprint,
            ..SearchlightCommand::default()
        }
    }

    fn ground_speed(sim: &SearchlightSim) -> f32 {
        let velocity = sim.player().velocity;
        Vec3::new(velocity.x, 0.0, velocity.z).length()
    }

    #[test]
    fn a_shipped_lean_halves_the_jog() {
        let sim = steady_sim(&forward(Some(LeanSide::Left), false));

        let speed = ground_speed(&sim);

        assert!(
            (speed - 6.0 * 0.5).abs() < 0.01,
            "leaning moved at {speed} m/s, not half of 6.0"
        );
    }

    #[test]
    fn spread_at_full_jog_is_the_walk_spread() {
        let sim = steady_sim(&forward(None, false));

        let speed = ground_speed(&sim);
        let spread = sim.player_spread();

        assert!(
            (speed - 6.0).abs() < 0.01,
            "the player jogged at {speed} m/s, not 6.0"
        );
        let walk_spread = shipped_config().accuracy.walk_spread;
        assert!(
            (spread - walk_spread).abs() < walk_spread * 0.01,
            "spread {spread} at full jog, expected {walk_spread}"
        );
    }

    #[test]
    fn shipped_sprint_reads_a_speed_ratio_of_four_thirds() {
        let config = shipped_config();
        let sim = steady_sim(&forward(None, true));

        let speed = ground_speed(&sim);
        let spread = sim.player_spread();

        let ratio = config.sprint_speed / config.move_settings.max_speed;
        assert!(
            (ratio - 4.0 / 3.0).abs() < 1e-4,
            "sprint is {ratio} times the jog, not 4/3"
        );
        assert!(
            (speed - config.sprint_speed).abs() < 0.01,
            "the player sprinted at {speed} m/s, not {}",
            config.sprint_speed
        );
        let scaled = config.accuracy.walk_spread * 4.0 / 3.0;
        assert!(
            (spread - scaled).abs() < scaled * 0.01,
            "sprint spread {spread}, expected {scaled}"
        );
    }

    #[test]
    fn a_shipped_lean_refuses_the_sprint_so_a_held_sprint_moves_at_the_halved_jog() {
        let sim = steady_sim(&forward(Some(LeanSide::Left), true));

        let speed = ground_speed(&sim);

        assert!(
            (speed - 6.0 * 0.5).abs() < 0.01,
            "sprint held while leaning moved at {speed} m/s, not the halved jog 3.0"
        );
    }

    #[test]
    fn the_shipped_sprint_ratio_stays_under_the_accuracy_cap_of_1_5() {
        let config = shipped_config();

        let ratio = config.sprint_speed / config.move_settings.max_speed;

        assert!(
            ratio < 1.5,
            "sprint is {ratio} times the jog, past the accuracy cap of 1.5"
        );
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
            "charge_ticks = 30",
            "charge_ticks = 30\nmuzzle_velocity_factor = 0.5",
            1,
        );
        let slow = "\n[round_rifle_slow]\nname = \"Slow round\"\nclass = \"consumable\"\nsize = [1, 1]\nweight = 0.01\nround = { caliber = \"5.56x45\", muzzle_velocity = 150.0, drag = 1.0, damage = 20, box_size = 20 }\n";
        let dir = tempfile::tempdir().expect("a temporary content folder");
        std::fs::write(dir.path().join("items.toml"), format!("{items}{slow}")).expect("items");
        for file in ["kits.toml", "player.toml"] {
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
        for file in ["kits.toml", "player.toml"] {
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
reload_ticks = 100
charge_ticks = 20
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
}
