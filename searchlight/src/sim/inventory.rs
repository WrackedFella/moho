//! What the player carries: the loadout, wearing and moving items, loading magazines, and the
//! load and stats that come of it.

#[cfg(test)]
mod gear_tests;
#[cfg(test)]
mod giving_tests;
#[cfg(test)]
mod loading_tests;

use std::collections::BTreeMap;

use searchlight_rules::prelude::*;

use super::loot::LootState;
use super::stance::posture;
use super::weapon::ReloadKind;
use super::{Feedback, SearchlightSim};
use crate::input::SearchlightCommand;

/// The data the player's load and stats resolve from.
#[derive(Clone, Debug)]
pub struct CarryConfig {
    /// The attribute sheet, thresholds and baselines.
    pub player: PlayerDef,
    /// Every item the player can carry, by id, for its weight and stats.
    pub items: BTreeMap<ItemId, ItemDef>,
    /// The item id of the rifle in hand.
    pub weapon: ItemId,
}

/// The player's load and stat contributions at one moment, from [`SearchlightSim::carry_sheet`].
#[derive(Clone, Debug)]
pub struct CarrySheet {
    /// Everything carried and worn, in kilograms.
    pub load_kg: f32,
    /// What the player can carry, in kilograms.
    pub capacity: f32,
    /// How far load has taken the player's capability.
    pub state: LoadState,
    /// Every contribution to the player's stats, from equipment, load and stance.
    pub contributions: Vec<Contribution>,
    pub(super) player: PlayerDef,
}

impl CarrySheet {
    /// The player's resolved `stat`.
    pub fn stat(&self, stat: Stat) -> f32 {
        resolve(stat, self.player.baseline(stat), 0.0, &self.contributions)
    }

    /// Where load, as a fraction of capacity, changes the player's state.
    pub fn thresholds(&self) -> &LoadThresholds {
        &self.player.thresholds
    }
}

/// A magazine being loaded from an ammo box, one round per load time.
#[derive(Clone, Debug)]
pub(super) struct Loading {
    magazine: Source,
    from: usize,
    ticks_left: u32,
}

impl SearchlightSim {
    /// Wears the rig or backpack at inventory index `from`, on the gear screen only: a search or
    /// an open body ignores it. A new rig stops a reload under way, so the weapon in hand keeps the
    /// magazine it has; a hand reload's staged magazine goes back to the inventory. A refused
    /// wear changes nothing.
    pub(super) fn wear(&mut self, from: usize) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(from, "wear ignored while looting");
            return;
        }
        let items = &self.origin.1.carry.items;
        match self.loadout.wear(|id| items.get(id), from) {
            Ok(Worn::Rig) => {
                if self.is_reloading() {
                    self.abort_reload();
                }
            }
            Ok(Worn::Backpack) => {}
            Err(refused) => tracing::debug!(%refused, from, "wear refused"),
        }
    }

    /// Starts reloading the weapon in hand with the magazine at `from`, on the gear screen only: a search
    /// or an open body ignores it. Only an inventory source is accepted, and nothing starts
    /// while a reload runs or when the loadout refuses the magazine.
    pub(super) fn begin_hand_reload(&mut self, from: Source) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(?from, "hand reload ignored while looting");
            return;
        }
        let Source::Inventory(index) = from else {
            tracing::debug!(?from, "hand reload refused: not an inventory source");
            return;
        };
        if self.is_reloading() || self.is_drawing() {
            tracing::debug!(index, "hand reload refused: a reload or a draw is running");
            return;
        }
        if let Err(refused) = self.loadout.begin_hand_reload(index) {
            tracing::debug!(%refused, index, "hand reload refused");
            return;
        }
        self.start_reload(ReloadKind::Hand);
    }

    /// Ticks one round takes to load: the command's setting, or the config's when the command
    /// carries none.
    pub(super) fn load_time(&self, command: &SearchlightCommand) -> u32 {
        command.load_ticks.unwrap_or(self.config().load_ticks)
    }

    /// Starts loading the magazine at `magazine` from the box at inventory index `from`, on the
    /// gear screen only: a search or an open body ignores it. A load the loadout would refuse
    /// (not a magazine and a box, another caliber, a full magazine) changes nothing and starts
    /// no load.
    pub(super) fn begin_load(&mut self, magazine: Source, from: usize, load_ticks: u32) {
        if !matches!(self.loot, LootState::Idle) {
            tracing::debug!(?magazine, from, "load ignored while looting");
            return;
        }
        let items = &self.config().carry.items;
        if let Err(refused) = self.loadout.check_load(magazine, from, |id| items.get(id)) {
            tracing::debug!(%refused, ?magazine, from, "load refused");
            return;
        }
        self.loading = Some(Loading {
            magazine,
            from,
            ticks_left: load_ticks,
        });
    }

    /// Counts the load down and puts a round in when its time is up. The load ends on a full
    /// magazine, an empty box, a refusal, a search or loot screen, or a reload that took the
    /// magazine being loaded into the weapon in hand.
    pub(super) fn step_loading(&mut self, load_ticks: u32) {
        let Some(mut load) = self.loading.take() else {
            return;
        };
        if !matches!(self.loot, LootState::Idle) {
            return;
        }
        if load.ticks_left > 1 {
            load.ticks_left -= 1;
            self.loading = Some(load);
            return;
        }
        let items = &self.origin.1.carry.items;
        match self
            .loadout
            .load_one(load.magazine, load.from, |id| items.get(id))
        {
            Ok(LoadStep::Loaded) => {
                load.ticks_left = load_ticks;
                self.loading = Some(load);
            }
            Ok(LoadStep::MagazineFull | LoadStep::BoxEmptied) => {}
            Err(refused) => tracing::debug!(%refused, "load refused"),
        }
    }

    /// The magazine being loaded from an ammo box, if one is.
    pub fn loading(&self) -> Option<Source> {
        self.loading.as_ref().map(|load| load.magazine)
    }

    /// Moves one item for the player, the body being looted taking part only while it lies
    /// within the search reach. A refused move changes nothing.
    pub(super) fn move_item(&mut self, from: Source, to: Place) {
        let remains = self
            .looted_in_reach()
            .and_then(|number| self.bodies.get_mut(&number))
            .map(|dead| &mut dead.remains);
        if let Err(refused) = self.loadout.move_item(remains, from, to) {
            tracing::debug!(%refused, ?from, ?to, "inventory move refused");
        }
    }

    /// The definition of item `id` in the carry config, if it has one.
    pub fn item_def(&self, id: &ItemId) -> Option<&ItemDef> {
        self.config().carry.items.get(id)
    }

    /// The display name of the weapon in hand: its own item's, else the kit's primary weapon's.
    pub fn held_weapon_name(&self) -> &str {
        let item = self
            .loadout
            .held_weapon()
            .item()
            .unwrap_or(&self.config().carry.weapon);
        self.item_def(item)
            .map_or("weapon", |def| def.name.as_str())
    }

    /// The item id of the kit's primary weapon, which names and weighs a weapon that has no item of its own on a screen.
    pub fn weapon_item(&self) -> &ItemId {
        &self.config().carry.weapon
    }

    /// Everything the player carries.
    pub fn loadout(&self) -> &Loadout {
        &self.loadout
    }

    /// Puts `count` of the item `item` in the inventory: empty magazines, full ammo boxes, or
    /// plain items by what the carry definitions say `item` is.
    pub fn give(&mut self, item: &ItemId, count: std::num::NonZeroU32) {
        let given = match self.config().carry.items.get(item).map(|def| &def.kind) {
            Some(ItemKind::Magazine(spec)) => Item::Magazine(Magazine::empty(item.clone(), spec)),
            Some(ItemKind::Round(spec)) => Item::AmmoBox(
                AmmoBox::new(item.clone(), spec.box_size, spec)
                    .expect("a round section validated at load has a box size of one or more"),
            ),
            _ => Item::Other(item.clone()),
        };
        for _ in 0..count.get() {
            self.loadout.take_in(given.clone());
        }
        self.outbox.push(Feedback::Given {
            item: item.clone(),
            count,
        });
    }

    /// What the player carries, can carry and is slowed by, worked out from the loadout and the
    /// held lean in one pass. Derived on every call and never stored (ADR-0041); a caller
    /// needing several of its values takes one sheet and reads them all from it.
    ///
    /// # Panics
    /// If the loadout holds an item the carry config has no definition of.
    pub fn carry_sheet(&self) -> CarrySheet {
        let carry = &self.config().carry;
        let load_kg = load(&self.loadout, &carry.weapon, |id| carry.items.get(id))
            .expect("every item the player holds is defined in the carry config");
        let mut contributions = equipment_contributions(&self.loadout, |id| carry.items.get(id))
            .expect("every worn item is defined in the carry config");
        let capacity = resolve(
            Stat::CarryCapacity,
            carry.player.baseline(Stat::CarryCapacity),
            0.0,
            &contributions,
        );
        let state = load_state(load_kg, capacity, &carry.player.thresholds);
        contributions.extend(load_contributions(state, carry.player.slowed_scale));
        if self.leaning_held {
            contributions.push(Contribution {
                source: SourceLabel::Stance,
                stat: Stat::MovementSpeed,
                verb: Verb::Scale(self.lean_tuning.speed_factor),
            });
        }
        if let Some(factor) = self
            .stance_tuning
            .speed_factor(posture(self.player().stance))
        {
            contributions.push(Contribution {
                source: SourceLabel::Stance,
                stat: Stat::MovementSpeed,
                verb: Verb::Scale(factor),
            });
        }
        CarrySheet {
            load_kg,
            capacity,
            state,
            contributions,
            player: carry.player.clone(),
        }
    }

    /// Everything the player carries and wears, in kilograms, as it stands now.
    ///
    /// # Panics
    /// If the loadout holds an item the carry config has no definition of.
    pub fn load_kg(&self) -> f32 {
        self.carry_sheet().load_kg
    }

    /// The player's resolved `stat`, from what they wear, carry and hold now.
    pub fn stat(&self, stat: Stat) -> f32 {
        self.carry_sheet().stat(stat)
    }

    /// How far load has taken the player's capability.
    pub fn load_state(&self) -> LoadState {
        self.carry_sheet().state
    }

    /// Every contribution to the player's stats now, from equipment, load and stance.
    ///
    /// # Panics
    /// If the loadout holds an item the carry config has no definition of.
    pub fn stat_contributions(&self) -> Vec<Contribution> {
        self.carry_sheet().contributions
    }
}
