//! inventory_screens

use super::hud_draw::load_icon_color;
use super::{
    InventoryCommand, ItemLists, ListId, MenuAction, RowRef, Screen, SearchlightCommand,
    SearchlightGame, Source, TICK_HZ, character, inventory,
};

impl SearchlightGame {
    /// The lists the inventory screen shows: the loot screen while a body is open, otherwise
    /// the gear screen.
    pub(super) fn inventory_lists(&self) -> ItemLists<MenuAction> {
        let sim = self.mode.sim();
        let weapon = sim.weapon_item();
        let mut lists = match sim.looted_remains() {
            Some(remains) => {
                inventory::loot_lists(sim.loadout(), remains, sim.looted_grade(), weapon, |id| {
                    sim.item_def(id)
                })
            }
            None => inventory::gear_lists_in_hand(
                sim.loadout(),
                weapon,
                |id| sim.item_def(id),
                sim.loading(),
                sim.is_reloading(),
            ),
        };
        let default = self
            .selected
            .as_ref()
            .and_then(|selected| inventory::default_action(&lists, selected));
        lists.bar = inventory::key_bar_entries(self.input.bindings(), default);
        let sheet = sim.carry_sheet();
        let load = inventory::load_header(sheet.load_kg, sheet.capacity, sheet.thresholds());
        inventory::with_weights(lists, &load, sheet.state, sim.looted_weight())
    }

    /// Opens the character screen over play, the world still running behind it.
    pub(super) fn open_character(&mut self) {
        self.screen = Screen::Character;
        let lists = character::character_lists(self.mode.sim());
        self.stage.shell().menu_mut().push_lists(lists);
        self.hand_input_to_screen();
    }

    /// `command` with the host's levels and the inventory command the screen queued, the parts
    /// of a tick's command that do not come from the player's hands.
    pub(super) fn with_host_levels(&mut self, command: SearchlightCommand) -> SearchlightCommand {
        SearchlightCommand {
            god_mode: self.god_mode,
            forced_grade: self.forced_grade,
            simple: self.simple,
            round_gravity: self.round_gravity,
            load_ticks: self.load_time.map(|time| time.ticks(TICK_HZ)),
            walk: self.walking,
            inventory: self.queued_inventory.take(),
            ..command
        }
    }

    /// Opens the inventory screen over play, the world still running behind it.
    pub(super) fn open_inventory(&mut self) {
        self.screen = Screen::Inventory;
        self.selected = None;
        self.quick_moved_from = None;
        let lists = self.inventory_lists();
        self.shown_inventory = self.mode.sim().loadout().inventory().to_vec();
        {
            let mut shell = self.stage.shell();
            let menu = shell.menu_mut();
            for (role, icon) in [
                (
                    inventory::game_roles::LOAD_YELLOW,
                    crate::hud::LoadIcon::Yellow,
                ),
                (inventory::game_roles::LOAD_RED, crate::hud::LoadIcon::Red),
            ] {
                menu.palette_mut().set(role, load_icon_color(icon));
            }
            menu.push_lists(lists);
        }
        self.hand_input_to_screen();
    }

    /// Closes the inventory screen and tells the sim, which ends the looting.
    pub(super) fn close_inventory(&mut self) {
        if self.queued_inventory.is_some() {
            tracing::debug!("inventory move dropped by a close in the same tick");
        }
        self.queued_inventory = Some(InventoryCommand::Close);
        self.enter_play();
    }

    /// Drops what play held or looked at and frees the cursor for a screen to use.
    pub(super) fn hand_input_to_screen(&mut self) {
        self.input.release_all();
        self.latch_cleared_by_host = true;
        self.low_ready_key.cleared();
        self.input.discard_edges();
        self.input.reset_look();
        self.stage.release_cursor();
    }

    /// Queues what dropping row `row` of list `from` onto list `to` means, for the next tick: a
    /// move, or on the Weapons list a hand reload that may instead say on the status line why it
    /// cannot be. One command is sent per tick: a second request before it is sent is dropped,
    /// as is one that names worn equipment or a row that is gone.
    ///
    /// A drop of an ammo box on a row of `to` that offers Load, found by the drop's cell `at`,
    /// is that Load instead.
    pub(super) fn queue_move(
        &mut self,
        row: u32,
        from: ListId,
        to: ListId,
        at: Option<moho_ui_shell::Place>,
    ) {
        if !self.can_queue_pick("move") {
            return;
        }
        if let Some(magazine) = self.load_target(row, from, to, at) {
            let boxed = RowRef {
                item: MenuAction::Item(row),
                list: from,
            };
            self.queue_load((to, magazine), &boxed);
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let drop = inventory::drop_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (from, row),
            to,
        );
        match drop {
            Ok(command) => self.queued_inventory = Some(command),
            Err(Some(status)) => self.stage.status = status.to_owned(),
            Err(None) => tracing::debug!(
                from = from.0,
                row,
                to = to.0,
                "inventory move dropped: nothing movable there, or nothing drops on that list"
            ),
        }
    }

    /// The row of list `to` under the drop at `at` when the dragged row `row` of `from` is an ammo
    /// box and that row offers Load.
    fn load_target(
        &mut self,
        row: u32,
        from: ListId,
        to: ListId,
        at: Option<moho_ui_shell::Place>,
    ) -> Option<u32> {
        let at = at?;
        if !self.dragged_ammo_box(row, from) {
            return None;
        }
        let mut shell = self.stage.shell();
        let lists = shell.menu_mut().top_lists()?;
        let list = lists.lists.iter().find(|list| list.id == to)?;
        let occupant = inventory::occupant_at(list, at)?;
        let offers_load = list.rows[occupant]
            .actions
            .iter()
            .any(|action| action.action == MenuAction::ItemAction(inventory::ItemAction::Load));
        if !offers_load {
            return None;
        }
        u32::try_from(occupant).ok()
    }

    /// Whether row `row` of list `from` is an ammo box of the player's inventory.
    fn dragged_ammo_box(&self, row: u32, from: ListId) -> bool {
        let sim = self.mode.sim();
        let Ok(row) = usize::try_from(row) else {
            return false;
        };
        let Some(Source::Inventory(index)) =
            inventory::source_of(from, row, sim.loadout(), None, sim.weapon_item(), |id| {
                sim.item_def(id)
            })
        else {
            return false;
        };
        matches!(
            sim.loadout().inventory().get(index),
            Some(searchlight_rules::Item::AmmoBox(_))
        )
    }

    /// Queues the move of the magazine on row `row` of list `list` to a free slot, or says on the
    /// status line why it cannot be. One command is sent per tick and a second request before it
    /// is sent is dropped. A pick on the body list after the body moved out of reach says so and
    /// queues nothing.
    pub(super) fn queue_put_in_slot(&mut self, row: u32, list: ListId) {
        if !self.can_queue_pick("put in a slot") {
            return;
        }
        if self.refuse_out_of_reach_body_pick(list) {
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let put = inventory::put_in_slot_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (list, row),
        );
        match put {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => self.stage.status = status.to_owned(),
        }
    }

    /// Queues putting the weapon on row `row` of list `list` in a free slot, or says on the status
    /// line why it cannot be. One command is sent per tick and a second request before it is sent
    /// is dropped. A pick on the body list after the body moved out of reach says so and queues
    /// nothing.
    pub(super) fn queue_equip(&mut self, row: u32, list: ListId) {
        if !self.can_queue_pick("equip") {
            return;
        }
        if self.refuse_out_of_reach_body_pick(list) {
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let equip = inventory::equip_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            (list, row),
            |id| sim.item_def(id),
        );
        match equip {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => self.stage.status = status.to_owned(),
        }
    }

    /// Queues the move of row `row` of the body's list to the inventory, as a drag would, or says
    /// on the status line why it cannot be. One command is sent per tick and a second request
    /// before it is sent is dropped. A take after the body moved out of reach says so and queues
    /// nothing; one on any other list is dropped.
    pub(super) fn queue_take(&mut self, row: u32, list: ListId) {
        if !self.can_queue_pick("take") {
            return;
        }
        if self.refuse_out_of_reach_body_pick(list) {
            return;
        }
        if list != inventory::BODY {
            tracing::debug!(list = list.0, "take dropped: not a body row");
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let take = inventory::drop_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (list, row),
            inventory::INVENTORY,
        );
        match take {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => {
                tracing::debug!(row, ?status, "take dropped: nothing to move on that row");
            }
        }
    }

    /// Runs `action` on row `row` of list `list`: the one dispatch the action list, the double
    /// click and the key bar's first entry share. `Load` needs a second row, so it never comes
    /// here.
    pub(super) fn run_item_action(
        &mut self,
        action: inventory::ItemAction,
        row: u32,
        list: ListId,
    ) {
        match action {
            inventory::ItemAction::Wear => self.queue_wear(row, list),
            inventory::ItemAction::PutInSlot => self.queue_put_in_slot(row, list),
            inventory::ItemAction::Equip => self.queue_equip(row, list),
            inventory::ItemAction::Take => self.queue_take(row, list),
            inventory::ItemAction::Load => {
                tracing::debug!(row, list = list.0, "load dropped: it needs a second row");
            }
        }
    }

    /// Runs the first action of the selected row `selected` that needs no second row; does
    /// nothing with no selection or no such action.
    pub(super) fn use_selected(&mut self, selected: Option<&RowRef<MenuAction>>) {
        let Some(selected) = selected else {
            return;
        };
        let lists = self.inventory_lists();
        let (Some(action), MenuAction::Item(row)) =
            (inventory::default_action(&lists, selected), selected.item)
        else {
            return;
        };
        if let MenuAction::ItemAction(action) = action.action {
            self.run_item_action(action, row, selected.list);
        }
    }

    /// Queues the move of the selected row to the other container: an inventory item to the open
    /// body, anything else to the inventory. With nothing selected it takes the `focused` row,
    /// but only of the list the last quick move came from, since the focus follows the mouse
    /// otherwise. A press that cannot move anything is ignored; with the body out of reach it
    /// says so on the status line instead, in both directions.
    pub(super) fn quick_move(
        &mut self,
        selected: Option<&RowRef<MenuAction>>,
        focused: Option<&RowRef<MenuAction>>,
    ) {
        if !self.can_queue_pick("quick move") {
            return;
        }
        let target =
            selected.or_else(|| focused.filter(|row| Some(row.list) == self.quick_moved_from));
        let Some(RowRef {
            item: MenuAction::Item(row),
            list,
        }) = target.cloned()
        else {
            return;
        };
        if self.mode.sim().looted_out_of_reach() {
            inventory::OUT_OF_REACH.clone_into(&mut self.stage.status);
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        if let Some(command) = inventory::quick_move_command(
            sim.loadout(),
            sim.looted_remains(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (list, row),
        ) {
            self.queued_inventory = Some(command);
            self.quick_moved_from = Some(list);
        }
    }

    /// Queues the wearing of row `row` of the inventory list for the next tick. Like a move, one
    /// command is sent per tick and a second request before it is sent is dropped; a wear
    /// picked on any other list is dropped.
    pub(super) fn queue_wear(&mut self, row: u32, list: ListId) {
        if list != inventory::INVENTORY {
            tracing::debug!(list = list.0, "wear dropped: not an inventory row");
            return;
        }
        if let Some(pending) = self.queued_inventory {
            tracing::debug!(?pending, row, "wear dropped: one is already queued");
            return;
        }
        let sim = self.mode.sim();
        let row = usize::try_from(row).expect("a row index fits usize");
        let Some(Source::Inventory(from)) =
            inventory::source_of(list, row, sim.loadout(), None, sim.weapon_item(), |id| {
                sim.item_def(id)
            })
        else {
            tracing::debug!(row, "wear dropped: no inventory item on that row");
            return;
        };
        self.queued_inventory = Some(InventoryCommand::Wear { from });
    }

    /// Whether a pick on `list` must be refused because it is the body's list and the body moved
    /// out of reach; if so the status line says so.
    fn refuse_out_of_reach_body_pick(&mut self, list: ListId) -> bool {
        let refuse = list == inventory::BODY && self.mode.sim().looted_out_of_reach();
        if refuse {
            inventory::OUT_OF_REACH.clone_into(&mut self.stage.status);
        }
        refuse
    }

    /// Whether a pick on the inventory screen (`what` names it for the log) may queue a command:
    /// none is already queued, and no tick since the last frame has changed the inventory under
    /// the rows shown (a box emptied, say), which would point the pick at another item.
    fn can_queue_pick(&self, what: &'static str) -> bool {
        if let Some(pending) = self.queued_inventory {
            tracing::debug!(?pending, what, "pick dropped: one is already queued");
            return false;
        }
        if self.mode.sim().loadout().inventory() != self.shown_inventory {
            tracing::debug!(
                what,
                "pick dropped: the inventory changed since its rows were shown"
            );
            return false;
        }
        true
    }

    /// Queues the loading of the magazine on row `row` of list `list` from the box on row
    /// `target`, for the next tick, or says on the status line why it cannot be. Like a move, one
    /// command is sent per tick and a second request before it is sent is dropped.
    pub(super) fn queue_load(&mut self, magazine: (ListId, u32), target: &RowRef<MenuAction>) {
        let MenuAction::Item(boxed) = target.item else {
            return;
        };
        if !self.can_queue_pick("load") {
            return;
        }
        let sim = self.mode.sim();
        let row = |row: u32| usize::try_from(row).expect("a row index fits usize");
        match inventory::load_command(
            sim.loadout(),
            sim.weapon_item(),
            |id| sim.item_def(id),
            (magazine.0, row(magazine.1)),
            (target.list, row(boxed)),
        ) {
            Ok(command) => self.queued_inventory = Some(command),
            Err(status) => self.stage.status = status.to_owned(),
        }
    }
}

#[cfg(test)]
mod load_bar_tests;

#[cfg(test)]
mod tests {

    use std::time::Duration;

    use moho_app::{GameClock, HeadlessLoop, LoopConfig};

    use crate::game::test_fixtures::*;
    use crate::game::*;

    use crate::test_support::{mag, press};

    use crate::input::InventoryCommand;

    #[test]
    fn the_inventory_magazine_row_reads_14_of_30_with_the_readout_none() {
        let game = game_reading(hud::AmmoReadout::None, true);

        let lists = game.inventory_lists();

        let weapons = lists
            .lists
            .iter()
            .find(|list| list.id == inventory::WEAPONS)
            .expect("the weapons list is on the inventory screen");
        assert!(
            weapons
                .rows
                .iter()
                .any(|row| row.label.starts_with("In hand") && row.label.ends_with("14/30")),
            "{:?}",
            weapons
                .rows
                .iter()
                .map(|row| &row.label)
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_wear_on_a_row_out_of_range_or_on_a_list_that_is_not_the_inventory_queues_nothing() {
        use crate::inventory::{EQUIPMENT, INVENTORY, MAGAZINE_SLOTS};

        let (mut game, _clock) = gear_screen_carrying(vec![Item::Other(
            searchlight_rules::Piece::new(searchlight_rules::ItemId::new("rag")),
        )]);

        game.queue_wear(1, INVENTORY);
        game.queue_wear(u32::MAX, INVENTORY);
        game.queue_wear(0, EQUIPMENT);
        game.queue_wear(0, MAGAZINE_SLOTS);

        assert_eq!(game.queued_inventory, None);
    }

    /// Backs the player away for 90 ticks, the loot screen staying open, and lets a frame follow.
    fn back_away_from_the_body(game: &mut SearchlightGame, clock: &mut GameClock) {
        let backing = SearchlightCommand {
            movement: moho_physics::CharacterCommand {
                forward: -1.0,
                ..moho_physics::CharacterCommand::default()
            },
            ..SearchlightCommand::default()
        };
        for _ in 0..90 {
            tick_with(game, clock, &backing);
        }
        HeadlessLoop::new(LoopConfig::new(60)).advance(game, Duration::ZERO);
        assert_eq!(game.screen, Screen::Inventory);
        assert!(game.sim().looting().is_some(), "the screen stays open");
    }

    /// A loot-screen config whose body carries a submachine gun and whose pack holds another.
    fn body_and_pack_each_with_a_submachine_gun() -> crate::sim::SimConfig {
        let mut config = knowing_the_submachine_gun(weighed_loot_config(1.0, 0.0));
        config.enemy_remains = Remains {
            carried: vec![Item::Weapon(a_submachine_gun())],
            ..Remains::default()
        };
        config.loadout = config
            .loadout
            .with_inventory(vec![Item::Weapon(a_submachine_gun())]);
        config
    }

    #[test]
    fn equip_from_a_body_out_of_reach_says_so_and_changes_nothing() {
        use crate::inventory::{BODY, OUT_OF_REACH};

        let (mut game, mut clock) = game_looting(body_and_pack_each_with_a_submachine_gun());
        let loadout = game.sim().loadout().clone();
        back_away_from_the_body(&mut game, &mut clock);
        assert!(game.sim().looted_out_of_reach(), "the body is out of reach");

        game.queue_equip(0, BODY);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, OUT_OF_REACH);
        assert_eq!(game.sim().loadout(), &loadout);
    }

    #[test]
    fn equip_from_the_pack_with_the_body_out_of_reach_still_queues() {
        use crate::inventory::INVENTORY;

        let (mut game, mut clock) = game_looting(body_and_pack_each_with_a_submachine_gun());
        back_away_from_the_body(&mut game, &mut clock);

        game.queue_equip(0, INVENTORY);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Equip {
                from: Source::Inventory(0),
            })
        );
        assert_ne!(game.stage.status, crate::inventory::OUT_OF_REACH);
    }

    #[test]
    fn put_in_slot_from_a_body_out_of_reach_says_so() {
        use crate::inventory::{BODY, OUT_OF_REACH};

        let mut config = config_with_free_slots(1, vec![]);
        config.enemy_remains = Remains {
            carried: vec![Item::Magazine(mag(30, 30))],
            ..Remains::default()
        };
        let (mut game, mut clock) = game_looting(config);
        game.queue_put_in_slot(0, BODY);
        assert!(
            game.command().inventory.is_some(),
            "in reach, the magazine goes to the free slot"
        );
        back_away_from_the_body(&mut game, &mut clock);
        assert!(game.sim().looted_out_of_reach(), "the body is out of reach");

        game.queue_put_in_slot(0, BODY);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, OUT_OF_REACH);
    }

    #[test]
    fn take_from_a_body_out_of_reach_says_so() {
        use crate::inventory::{BODY, OUT_OF_REACH};

        let (mut game, mut clock) = game_looting(weighed_loot_config(1.0, 0.0));
        let loadout = game.sim().loadout().clone();
        back_away_from_the_body(&mut game, &mut clock);
        assert!(game.sim().looted_out_of_reach(), "the body is out of reach");

        game.queue_take(0, BODY);
        let command = game.command();

        assert_eq!(command.inventory, None);
        assert_eq!(game.stage.status, OUT_OF_REACH);
        assert_eq!(game.sim().loadout(), &loadout);
    }

    #[test]
    fn take_from_a_body_in_reach_queues_a_move_to_the_inventory() {
        use crate::inventory::{BODY, OUT_OF_REACH};

        let (mut game, _clock) = game_looting(weighed_loot_config(1.0, 0.0));

        game.queue_take(0, BODY);
        let command = game.command();

        assert_eq!(
            command.inventory,
            Some(InventoryCommand::Move {
                from: Source::BodyCarried(0),
                to: Place::Inventory,
            })
        );
        assert_ne!(game.stage.status, OUT_OF_REACH);
    }

    #[test]
    fn closing_the_inventory_with_shift_held_through_it_does_not_stand_a_crouched_player_up() {
        let mut game = game();
        let mut headless = HeadlessLoop::new(LoopConfig::new(60));
        headless.step(&mut game, 5);
        press(game.input_mut(), SearchlightAction::Sprint);
        headless.step(&mut game, 5);
        press(game.input_mut(), SearchlightAction::Crouch);
        headless.step(&mut game, 5);
        let crouched = game.sim().player().stance;

        game.open_inventory();
        headless.step(&mut game, 5);
        press(game.input_mut(), SearchlightAction::Sprint);
        headless.step(&mut game, 5);
        game.close_inventory();
        headless.step(&mut game, 20);

        assert_eq!(
            crouched,
            moho_physics::Stance::Crouch,
            "the setup never crouched"
        );
        assert_eq!(
            game.sim().player().stance,
            moho_physics::Stance::Crouch,
            "closing the inventory with Shift down stood the player up"
        );
    }
}
