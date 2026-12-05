use std::num::NonZeroU32;

use crate::sim::test_fixtures::*;
use crate::sim::*;
use crate::test_support::{
    TEST_BOX_SIZE, ammo_box, empty_mag, flat_floor, test_config, with_giveable_defs,
};

fn giving_sim(inventory: Vec<Item>) -> SearchlightSim {
    let mut config = with_giveable_defs(test_config(rifle_with(10), vec![]));
    config.loadout = config.loadout.with_inventory(inventory);
    SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
}

fn count_of(count: u32) -> NonZeroU32 {
    NonZeroU32::new(count).expect("a test count is positive")
}

#[test]
fn a_given_magazine_holds_no_rounds() {
    let mut sim = giving_sim(vec![]);

    sim.give(&ItemId::new("test_mag"), count_of(1));

    let inventory = sim.loadout().inventory();
    assert_eq!(inventory.len(), 1);
    let Item::Magazine(magazine) = &inventory[0] else {
        panic!("a magazine spawner gives a magazine: {inventory:?}");
    };
    assert_eq!(magazine.rounds(), 0);
    assert_eq!(magazine.capacity(), 30);
    assert_eq!(magazine.item(), &ItemId::new("test_mag"));
    assert_eq!(inventory, [Item::Magazine(empty_mag())]);
}

#[test]
fn a_given_round_box_holds_box_size_rounds() {
    let mut sim = giving_sim(vec![]);

    sim.give(&ItemId::new("test_round_ap"), count_of(1));

    let inventory = sim.loadout().inventory();
    let [Item::AmmoBox(full)] = inventory else {
        panic!("a round spawner gives one box: {inventory:?}");
    };
    assert_eq!(full.count(), 15);
    assert_eq!(full.round(), &ItemId::new("test_round_ap"));
    assert_eq!(inventory, [crate::test_support::full_ap_box()]);
}

#[test]
fn a_given_count_counts_items_not_rounds() {
    let mut sim = giving_sim(vec![]);

    sim.give(&ItemId::new("test_mag"), count_of(3));
    sim.give(&ItemId::new("test_round"), count_of(2));
    sim.give(&ItemId::new("bandage"), count_of(2));

    assert_eq!(
        sim.loadout().inventory(),
        [
            Item::Magazine(empty_mag()),
            Item::Magazine(empty_mag()),
            Item::Magazine(empty_mag()),
            ammo_box("test_round", TEST_BOX_SIZE),
            ammo_box("test_round", TEST_BOX_SIZE),
            Item::Other(ItemId::new("bandage")),
            Item::Other(ItemId::new("bandage")),
        ]
    );
}
#[test]
fn a_given_item_goes_after_what_is_carried_and_leaves_the_rest_as_it_was() {
    let carried = vec![
        Item::Other(ItemId::new("ballast")),
        ammo_box("test_round", 7),
    ];
    let mut sim = giving_sim(carried.clone());
    let rifle = sim.loadout().rifle().clone();

    sim.give(&ItemId::new("test_round"), count_of(1));

    let mut expected = carried;
    expected.push(ammo_box("test_round", TEST_BOX_SIZE));
    assert_eq!(sim.loadout().inventory(), expected);
    assert_eq!(sim.loadout().rifle(), &rifle);
}

#[test]
fn giving_reports_the_item_and_count_once() {
    let mut sim = giving_sim(vec![]);
    sim.drain_feedback();

    sim.give(&ItemId::new("test_round"), count_of(2));

    assert_eq!(
        sim.drain_feedback(),
        [Feedback::Given {
            item: ItemId::new("test_round"),
            count: count_of(2),
        }]
    );
}
