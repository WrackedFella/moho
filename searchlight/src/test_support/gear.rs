use std::collections::BTreeMap;

use searchlight_rules::prelude::*;
use serde_json::json;

use crate::sim::SimConfig;

/// A rig section with `slots` magazine slots of the `test` kind, the kind of every test magazine.
pub(crate) fn rig_spec(slots: u32) -> RigSpec {
    RigSpec {
        magazine_slots: BTreeMap::from([(SlotKind::new("test"), slots)]),
    }
}

/// A magazine of the `test` well holding `rounds` of `test_round`.
pub(crate) fn mag(capacity: u32, rounds: u32) -> Magazine {
    let spec = MagazineSpec {
        well: MagazineWell::new("test"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity,
    };
    Magazine::filled(
        ItemId::new("test_mag"),
        &spec,
        &ItemId::new("test_round"),
        rounds,
    )
    .expect("test rounds fit the capacity")
}

/// A magazine of a well the `test` rifle does not take.
pub(crate) fn foreign_mag(capacity: u32, rounds: u32) -> Magazine {
    let spec = MagazineSpec {
        well: MagazineWell::new("foreign"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity,
    };
    Magazine::filled(
        ItemId::new("foreign_mag"),
        &spec,
        &ItemId::new("test_round"),
        rounds,
    )
    .expect("test rounds fit the capacity")
}

/// A rifle taking the `test` well, loaded from `magazine`.
pub(crate) fn rifle_from(magazine: Magazine) -> Firearm {
    Firearm::loaded(MagazineWell::new("test"), magazine).expect("test magazines fit the test well")
}

/// The test player: 30 kg of carry capacity (10 strength at 3 kg each), slowed to 0.7 of walking
/// speed from 60% of capacity, unable to sprint from 80% and to move at 100%.
pub(crate) fn test_player() -> PlayerDef {
    PlayerDef {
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
    }
}

/// A plain item weighing `kg`.
pub(crate) fn weighing(kg: f32) -> ItemDef {
    ItemDef {
        name: "Test item".to_owned(),
        class: ItemClass::Tool,
        size: Size {
            width: 1,
            height: 1,
        },
        lifecycle: Lifecycle::Unchanging,
        weight: kg,
        kind: ItemKind::Plain,
        stats: Vec::new(),
    }
}

/// Weightless definitions of every item id the tests carry, plus `ballast`, which `carrying`
/// weighs.
pub(crate) fn test_items() -> BTreeMap<ItemId, ItemDef> {
    [
        "test_rifle",
        "test_mag",
        "foreign_mag",
        "test_round",
        "test_rig",
        "body_rig",
        "backpack_small",
        "backpack_large",
        "rig_assault",
        "bandage",
        "rag",
        "ballast",
    ]
    .into_iter()
    .map(|name| (ItemId::new(name), named(name, weighing(0.0))))
    .collect()
}

/// `def` shown under `name`.
pub(crate) fn named(name: &str, def: ItemDef) -> ItemDef {
    ItemDef {
        name: name.to_owned(),
        ..def
    }
}

/// `config` with the player carrying `kg` of ballast in the inventory, against 30 kg of capacity.
pub(crate) fn carrying(mut config: SimConfig, kg: f32) -> SimConfig {
    config
        .carry
        .items
        .insert(ItemId::new("ballast"), named("ballast", weighing(kg)));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Other(Piece::new(ItemId::new("ballast")))]);
    config
}

/// Ticks one round takes to load in the test config.
pub(crate) const LOAD_TICKS: u32 = 3;

/// Rounds in a full box of the test rounds.
pub(crate) const TEST_BOX_SIZE: u32 = 20;

/// A round section of `caliber`, with boxes of `box_size`, as data writes it.
pub(crate) fn round_spec(caliber: &str, box_size: u32) -> RoundSpec {
    serde_json::from_value(json!({
        "caliber": caliber, "muzzle_velocity": 940.0, "drag": 0.0, "damage": 30,
        "box_size": box_size
    }))
    .expect("a round section names its box size")
}

/// A round item definition of `caliber` doing `damage`, weightless, with boxes of
/// [`TEST_BOX_SIZE`].
pub(crate) fn round_def(caliber: &str, damage: u32) -> ItemDef {
    ItemDef {
        class: ItemClass::Consumable,
        kind: ItemKind::Round(RoundSpec {
            damage,
            ..round_spec(caliber, TEST_BOX_SIZE)
        }),
        ..weighing(0.0)
    }
}

/// A box of `count` of the round item `round`.
pub(crate) fn ammo_box(round: &str, count: u32) -> Item {
    Item::AmmoBox(
        AmmoBox::new(
            ItemId::new(round),
            count,
            &round_spec("test", TEST_BOX_SIZE),
        )
        .expect("the test box is neither empty nor over a full box"),
    )
}

/// `config` knowing the rounds a load test names: the `test` caliber `test_round` (30 damage)
/// and `test_round_ap` (55), neither slowed by drag, and `test_round_other` of another caliber,
/// each defined as a round item.
pub(crate) fn with_round_defs(mut config: SimConfig) -> SimConfig {
    let stats = |damage| RoundStats {
        ballistics: Ballistics {
            muzzle_velocity: 940.0,
            drag: 0.0,
        },
        damage,
    };
    config.rounds.insert(ItemId::new("test_round"), stats(30));
    config
        .rounds
        .insert(ItemId::new("test_round_ap"), stats(55));
    for (name, caliber, damage) in [
        ("test_round", "test", 30),
        ("test_round_ap", "test", 55),
        ("test_round_other", "other", 30),
    ] {
        config
            .carry
            .items
            .insert(ItemId::new(name), round_def(caliber, damage));
    }
    config
}

/// The spec of the `test_mag` item: a 30-round magazine of the `test` well and caliber.
pub(crate) fn test_mag_spec() -> MagazineSpec {
    MagazineSpec {
        well: MagazineWell::new("test"),
        caliber: Caliber::new("test"),
        slot: SlotKind::new("test"),
        capacity: 30,
    }
}

/// Rounds in a full box of `test_round_ap` once [`with_giveable_defs`] defines it: not the
/// [`TEST_BOX_SIZE`] of the other test rounds.
pub(crate) const AP_BOX_SIZE: u32 = 15;

/// A full box of `test_round_ap` as a spawner gives it.
pub(crate) fn full_ap_box() -> Item {
    Item::AmmoBox(
        AmmoBox::new(
            ItemId::new("test_round_ap"),
            AP_BOX_SIZE,
            &round_spec("test", AP_BOX_SIZE),
        )
        .expect("a full box is neither empty nor over a full box"),
    )
}

/// An empty magazine item as a spawner gives it.
pub(crate) fn empty_mag() -> Magazine {
    Magazine::empty(ItemId::new("test_mag"), &test_mag_spec())
}

/// `config` that defines what a spawner of the test items hands out: `test_mag` as a magazine,
/// the rounds of [`with_round_defs`] and the plain `bandage`.
pub(crate) fn with_giveable_defs(config: SimConfig) -> SimConfig {
    let mut config = with_round_defs(config);
    config.carry.items.insert(
        ItemId::new("test_round_ap"),
        ItemDef {
            kind: ItemKind::Round(RoundSpec {
                damage: 55,
                ..round_spec("test", AP_BOX_SIZE)
            }),
            ..round_def("test", 55)
        },
    );
    config.carry.items.insert(
        ItemId::new("test_mag"),
        ItemDef {
            class: ItemClass::Tool,
            kind: ItemKind::Magazine(test_mag_spec()),
            ..weighing(0.0)
        },
    );
    config
        .carry
        .items
        .insert(ItemId::new("bandage"), weighing(0.0));
    config
}

/// The id of every item the shipped `items.toml` defines, in file order.
///
/// # Panics
/// If the file cannot be read, a table header is not a bare `[id]` or `[id.section]` (so none is
/// skipped silently), or an id does not load as an item definition.
pub(crate) fn shipped_item_ids() -> Vec<String> {
    let text = std::fs::read_to_string(crate::content_root().join("items.toml"))
        .expect("the shipped items.toml reads");
    let mut ids = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| l.starts_with('[')) {
        let header = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or_else(|| panic!("an items.toml header this reader cannot take: {line}"));
        assert!(
            !header.contains(['[', '"', ' ', '#']),
            "an items.toml header this reader cannot take: {line}"
        );
        if !header.contains('.') {
            ids.push(header.to_owned());
        }
    }
    let roots = moho_core::content::ContentRoots::base(&crate::content_root())
        .expect("the shipped content folder");
    let items = moho_core::content::load_kind::<ItemDef>(&roots, "items")
        .expect("the shipped items.toml loads");
    for id in &ids {
        items
            .require(id)
            .unwrap_or_else(|error| panic!("{id} did not load as an item: {error}"));
    }
    ids
}
