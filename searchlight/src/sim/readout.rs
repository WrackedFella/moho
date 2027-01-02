//! A read-only view of the weapon in hand, for the weapon panel.

use searchlight_rules::prelude::*;

use super::SearchlightSim;
use crate::fp_body::ReloadView;

/// The magazine in a weapon's well.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MagazineReadout {
    /// The magazine's item.
    pub item: ItemId,
    /// The rounds it holds, not counting the chambered one.
    pub rounds: u32,
    /// The rounds it takes.
    pub capacity: u32,
}

/// The weapon in hand as the weapon panel shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WeaponReadout {
    /// The weapon's display name.
    pub name: String,
    /// The slot in hand, or `None` for an empty hand.
    pub slot: Option<WeaponSlot>,
    /// The reload under way, if any.
    pub reload: Option<ReloadView>,
    /// The plan a reload started now would run, from the weapon as it is this tick.
    pub plan: Option<ReloadPlan>,
    /// The magazine in the well, or `None` when it is out.
    pub magazine: Option<MagazineReadout>,
    /// The round in the chamber, if any.
    pub chamber: Option<ItemId>,
    /// The round that fires next: the chambered one, else the magazine's top.
    pub next_round: Option<ItemId>,
}

impl WeaponReadout {
    /// An empty hand: no weapon, nothing to show.
    #[must_use]
    pub fn empty() -> Self {
        Self {
            name: String::new(),
            slot: None,
            reload: None,
            plan: None,
            magazine: None,
            chamber: None,
            next_round: None,
        }
    }
}

impl SearchlightSim {
    /// The weapon in hand as the panel reads it; it changes nothing.
    #[must_use]
    pub fn weapon_readout(&self) -> WeaponReadout {
        if self.is_away() {
            return WeaponReadout::empty();
        }
        let held = self.loadout().held_weapon();
        let magazine = held.magazine();
        WeaponReadout {
            name: self.held_weapon_name().to_owned(),
            slot: Some(self.loadout().held_slot()),
            reload: self.reload_view(),
            plan: ReloadPlan::for_firearm(held, true),
            magazine: magazine.map(|magazine| MagazineReadout {
                item: magazine.item().clone(),
                rounds: magazine.rounds(),
                capacity: magazine.capacity(),
            }),
            chamber: held.chamber().cloned(),
            next_round: held
                .chamber()
                .or_else(|| magazine.and_then(|magazine| magazine.round_items().last()))
                .cloned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_fixtures::*;
    use super::super::*;
    use crate::test_support::{
        flat_floor, mag, named, rifle_from, test_config, test_mag_spec, weighing,
    };

    fn id(name: &str) -> ItemId {
        ItemId::new(name)
    }

    /// A sim whose carry config knows the round `ap_round` as well as the test round.
    fn sim_knowing_ap_rounds(rifle: Firearm) -> SearchlightSim {
        let mut config = test_config(rifle, vec![]);
        config
            .carry
            .items
            .insert(id("ap_round"), named("ap_round", weighing(0.0)));
        SearchlightSim::new(flat_floor(), Vec3::ZERO, &[], config)
    }

    #[test]
    fn a_rifle_at_rest_reads_its_name_slot_magazine_and_chamber() {
        let sim = arena_sim(rifle_with(10), vec![mag(30, 30)]);

        let readout = sim.weapon_readout();

        assert_eq!(readout.name, "test_rifle");
        assert_eq!(readout.slot, Some(WeaponSlot::Primary));
        assert_eq!(readout.reload, None);
        assert_eq!(
            readout.magazine,
            Some(MagazineReadout {
                item: id("test_mag"),
                rounds: 9,
                capacity: 30,
            })
        );
        assert_eq!(readout.chamber, Some(id("test_round")));
        assert_eq!(readout.next_round, Some(id("test_round")));
        let plan = readout.plan.expect("a spare magazine allows a reload");
        assert_eq!(plan.stages(), [Stage::Remove, Stage::Seat]);
    }

    #[test]
    fn the_next_round_is_the_chambered_round_not_the_magazines_top() {
        let mut magazine = Magazine::empty(id("test_mag"), &test_mag_spec());
        magazine.load(id("test_round")).expect("room for a round");
        magazine.load(id("ap_round")).expect("room for a round");
        let sim = sim_knowing_ap_rounds(rifle_from(magazine));

        let readout = sim.weapon_readout();

        assert_eq!(readout.chamber, Some(id("ap_round")));
        assert_eq!(readout.magazine.map(|magazine| magazine.rounds), Some(1));
        assert_eq!(readout.next_round, Some(id("ap_round")));
    }

    #[test]
    fn with_an_empty_chamber_the_next_round_is_the_magazines_top() {
        let mut rifle = rifle_with(10);
        rifle.remove_magazine();
        rifle.fire();
        let mut magazine = Magazine::empty(id("test_mag"), &test_mag_spec());
        magazine.load(id("ap_round")).expect("room for a round");
        rifle.seat(magazine).expect("the magazine fits the well");
        let sim = sim_knowing_ap_rounds(rifle);

        let readout = sim.weapon_readout();

        assert_eq!(readout.chamber, None);
        assert_eq!(readout.next_round, Some(id("ap_round")));
    }

    #[test]
    fn a_running_reload_reads_its_stage_and_progress() {
        let mut sim = arena_sim(rifle_with(10), vec![mag(30, 30)]);

        run(&mut sim, &[reload(), idle(), idle()]);
        let readout = sim.weapon_readout();

        let view = readout.reload.expect("the reload is running");
        assert_eq!(
            (view.stage, view.elapsed, view.ticks),
            (Stage::Remove, 2, 4)
        );
    }

    #[test]
    fn after_the_remove_stage_the_magazine_is_absent_and_the_chamber_stays() {
        let mut sim = arena_sim(rifle_with(10), vec![mag(30, 30)]);

        run(&mut sim, &[reload(), idle(), idle(), idle(), idle()]);
        let readout = sim.weapon_readout();

        assert_eq!(readout.magazine, None);
        assert_eq!(readout.chamber, Some(id("test_round")));
        assert_eq!(readout.next_round, Some(id("test_round")));
        let view = readout.reload.expect("the seat stage is running");
        assert_eq!((view.stage, view.elapsed), (Stage::Seat, 0));
        let plan = readout.plan.expect("a seat can still run");
        assert_eq!(plan.stages(), [Stage::Seat]);
    }
}
