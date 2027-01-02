//! Dragging an ammo box onto a magazine of the inventory grid starts the load the Load menu
//! action starts; any other drop does what it did before.

use moho_app::{GameClock, HeadlessLoop, LoopConfig};
use moho_ui_shell::GridPos;

use super::test_fixtures::*;
use super::*;
use crate::input::InventoryCommand;
use crate::inventory::INVENTORY;
use crate::test_support::{LOAD_TICKS, ammo_box, mag, with_round_defs};

/// The gear screen over a pack of `inventory`, the focus on its first row.
fn gear_over(inventory: Vec<Item>) -> (SearchlightGame, GameClock) {
    gear_screen_carrying(inventory)
}

/// What the inventory grid shows, row by row: the cell and the label of each row.
fn grid_rows(game: &SearchlightGame) -> Vec<(GridPos, String)> {
    let mut shell = game.stage.shell();
    let lists = shell.menu_mut().top_lists().expect("the inventory is open");
    let list = lists
        .lists
        .iter()
        .find(|list| list.id == INVENTORY)
        .expect("the inventory grid is on the screen");
    list.rows
        .iter()
        .map(|row| {
            (
                row.cell.expect("every inventory row has a cell").at,
                row.label.clone(),
            )
        })
        .collect()
}

/// The keys that step the focus or a held item from the cell of row `from` to the cell of row
/// `to`, which sit on one grid row.
fn steps(rows: &[(GridPos, String)], from: usize, to: usize) -> Vec<Key> {
    assert_eq!(
        rows[from].0.row, rows[to].0.row,
        "the rows share a grid row"
    );
    let (from, to) = (rows[from].0.column, rows[to].0.column);
    let key = if to >= from {
        Key::ArrowRight
    } else {
        Key::ArrowLeft
    };
    vec![key; usize::from(from.abs_diff(to))]
}

fn press_keys_on(game: &mut SearchlightGame, keys: &[Key]) {
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    tap_keys(game, &mut ctx, keys);
}

/// The row of the one magazine in the grid, and the row of the one other item, a box or a
/// bandage.
fn magazine_and_other(game: &SearchlightGame) -> (usize, usize) {
    let rows = grid_rows(game);
    assert_eq!(rows.len(), 2, "a magazine and one other item: {rows:?}");
    let other = rows
        .iter()
        .position(|row| row.1.contains("box") || row.1.contains("bandage"))
        .unwrap_or_else(|| panic!("no box or bandage among {rows:?}"));
    (1 - other, other)
}

/// Picks the other item up with the keys and drops it on the magazine's cell, which the shell
/// reports as a move onto the occupied cell of the grid.
fn drag_the_other_onto_the_magazine(game: &mut SearchlightGame) {
    let (magazine, other) = magazine_and_other(game);
    let rows = grid_rows(game);
    let keys = [
        steps(&rows, 0, other),
        vec![Key::Enter],
        steps(&rows, other, magazine),
        vec![Key::Enter],
    ]
    .concat();
    press_keys_on(game, &keys);
}

/// Starts the load the Load menu action starts: Load on the magazine, then the other row.
fn load_from_the_menu(game: &mut SearchlightGame) {
    let (magazine, other) = magazine_and_other(game);
    let rows = grid_rows(game);
    press_keys_on(game, &steps(&rows, 0, magazine));
    open_the_selected_list_and_press(game, &[Key::Enter]);
    let keys = [steps(&rows, magazine, other), vec![Key::Enter]].concat();
    press_keys_on(game, &keys);
}

/// Takes the queued command, runs one tick on it, and lets a frame rebuild the lists.
fn tick_and_frame(game: &mut SearchlightGame, clock: &mut GameClock) {
    let command = game.command();
    tick_with(game, clock, &command);
    HeadlessLoop::new(LoopConfig::new(60)).advance(game, std::time::Duration::ZERO);
}

fn magazine_rounds(game: &SearchlightGame) -> Vec<u32> {
    game.sim()
        .loadout()
        .inventory()
        .iter()
        .filter_map(|item| match item {
            Item::Magazine(magazine) => Some(magazine.rounds()),
            _ => None,
        })
        .collect()
}

fn boxes_left(game: &SearchlightGame) -> usize {
    game.sim()
        .loadout()
        .inventory()
        .iter()
        .filter(|item| matches!(item, Item::AmmoBox(_)))
        .count()
}

#[test]
fn dragging_a_box_onto_a_magazine_loads_it() {
    let (mut game, mut clock) =
        gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);

    drag_the_other_onto_the_magazine(&mut game);
    for _ in 0..=10 * LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }

    assert_eq!(magazine_rounds(&game), [10]);
    assert_eq!(boxes_left(&game), 0, "the emptied box is gone");
    assert_eq!(game.sim().loading(), None, "the load is over");
    assert_eq!(game.stage.status, "");
}

#[test]
fn dragging_another_caliber_onto_a_magazine_says_wrong_caliber_and_loads_nothing() {
    let (mut game, mut clock) = gear_over(vec![
        Item::Magazine(mag(30, 0)),
        ammo_box("test_round_other", 5),
    ]);

    drag_the_other_onto_the_magazine(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    for _ in 0..=5 * LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "Wrong caliber");
    assert_eq!(magazine_rounds(&game), [0]);
    assert_eq!(boxes_left(&game), 1);
}

#[test]
fn dragging_a_box_onto_a_full_magazine_says_so() {
    let (mut game, mut clock) =
        gear_over(vec![Item::Magazine(mag(30, 30)), ammo_box("test_round", 5)]);

    drag_the_other_onto_the_magazine(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    for _ in 0..=5 * LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "Magazine full");
    assert_eq!(magazine_rounds(&game), [30]);
    assert_eq!(boxes_left(&game), 1);
}

#[test]
fn dragging_a_bandage_onto_a_magazine_still_just_moves() {
    let bandage = Item::Other(searchlight_rules::Piece::new(
        searchlight_rules::ItemId::new("bandage"),
    ));
    let (mut game, mut clock) = gear_over(vec![Item::Magazine(mag(30, 0)), bandage]);
    let bandage_at = game
        .sim()
        .loadout()
        .inventory()
        .iter()
        .position(|item| matches!(item, Item::Other(_)))
        .expect("the bandage is carried");

    drag_the_other_onto_the_magazine(&mut game);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    for _ in 0..=3 * LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Move {
            from: Source::Inventory(bandage_at),
            to: Place::Inventory,
        })
    );
    assert_eq!(game.stage.status, "");
    assert_eq!(magazine_rounds(&game), [0], "nothing was loaded");
    assert_eq!(game.sim().loading(), None);
}

#[test]
fn a_drag_queues_the_command_the_load_menu_queues() {
    let carried = || vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)];
    let (mut by_menu, _clock) = gear_over(carried());
    let (mut by_drag, _clock) = gear_over(carried());

    load_from_the_menu(&mut by_menu);
    drag_the_other_onto_the_magazine(&mut by_drag);
    let from_the_menu = by_menu.command().inventory;
    let from_the_drag = by_drag.command().inventory;

    assert_eq!(
        from_the_menu,
        Some(InventoryCommand::Load {
            magazine: Source::Inventory(0),
            from: 1,
        })
    );
    assert_eq!(from_the_drag, from_the_menu);
}

#[test]
fn a_drag_onto_a_loading_magazine_is_ignored() {
    let (mut game, mut clock) =
        gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    load_from_the_menu(&mut game);
    tick_and_frame(&mut game, &mut clock);
    assert!(game.sim().loading().is_some(), "the menu load is under way");

    drag_the_other_onto_the_magazine(&mut game);
    let command = game.command();

    assert!(
        !matches!(command.inventory, Some(InventoryCommand::Load { .. })),
        "no second load: {:?}",
        command.inventory
    );
    assert_eq!(game.stage.status, "");
    assert!(game.sim().loading().is_some(), "the first load carries on");
}

/// The rows of the inventory grid as (row, cell, count), the ammo boxes left out.
fn magazine_cells(game: &SearchlightGame) -> Vec<(u32, GridPos, Option<u32>)> {
    let mut shell = game.stage.shell();
    let lists = shell.menu_mut().top_lists().expect("the inventory is open");
    let list = lists
        .lists
        .iter()
        .find(|list| list.id == INVENTORY)
        .expect("the inventory grid is on the screen");
    list.rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !row.label.contains("box"))
        .map(|(at, row)| {
            (
                u32::try_from(at).expect("a few rows"),
                row.cell.expect("a cell").at,
                row.count,
            )
        })
        .collect()
}

fn box_row(game: &SearchlightGame) -> u32 {
    let (_, other) = magazine_and_other(game);
    u32::try_from(other).expect("a few rows")
}

fn cell(column: u16, row: u16) -> Option<moho_ui_shell::Place> {
    Some(moho_ui_shell::Place::Cell(GridPos { column, row }))
}

fn the_box_moves_within_the_pack(game: &SearchlightGame) -> Option<InventoryCommand> {
    let at = game
        .sim()
        .loadout()
        .inventory()
        .iter()
        .position(|item| matches!(item, Item::AmmoBox(_)))
        .expect("the box is carried");
    Some(InventoryCommand::Move {
        from: Source::Inventory(at),
        to: Place::Inventory,
    })
}

#[test]
fn dropping_the_box_on_its_own_cell_falls_to_the_move() {
    let (mut game, _clock) = gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)]);
    let rows = grid_rows(&game);
    let own = rows[box_row(&game) as usize].0;
    let status = game.stage.status.clone();

    game.queue_move(
        box_row(&game),
        INVENTORY,
        INVENTORY,
        cell(own.column, own.row),
    );
    let command = game.command();

    assert_eq!(command.inventory, the_box_moves_within_the_pack(&game));
    assert_eq!(game.stage.status, status);
}

#[test]
fn dropping_a_box_with_no_cell_falls_to_the_move() {
    let (mut game, _clock) = gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)]);
    let status = game.stage.status.clone();

    game.queue_move(box_row(&game), INVENTORY, INVENTORY, None);
    let on_the_list = game.command();
    game.queue_move(
        box_row(&game),
        INVENTORY,
        crate::inventory::MAGAZINE_SLOTS,
        None,
    );
    let on_a_rows_list = game.command();

    assert_eq!(on_the_list.inventory, the_box_moves_within_the_pack(&game));
    assert!(
        matches!(
            on_a_rows_list.inventory,
            Some(InventoryCommand::Move {
                to: Place::MagazineSlots,
                ..
            })
        ),
        "{:?}",
        on_a_rows_list.inventory
    );
    assert_eq!(game.stage.status, status);
}

#[test]
fn a_drop_on_the_second_magazines_lower_cell_loads_the_second_magazine() {
    let mut config = with_round_defs(crate::test_support::test_config(
        crate::test_support::rifle_from(mag(30, 30)),
        vec![],
    ));
    config
        .carry
        .items
        .get_mut(&searchlight_rules::ItemId::new("test_mag"))
        .expect("the test magazine is defined")
        .size = searchlight_rules::Size {
        width: 1,
        height: 2,
    };
    config.loadout = config.loadout.with_inventory(vec![
        Item::Magazine(mag(30, 0)),
        Item::Magazine(mag(30, 10)),
        ammo_box("test_round", 5),
    ]);
    let mode = ArenaMode::new(
        crate::test_support::arena_with(&[], glam::Vec3::ZERO, &[], &[]),
        config,
        crate::test_support::wave_tuning(1),
    );
    let (bindings, _) = moho_input::bindings::ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    open_gear_screen(&mut game);
    let boxed = u32::try_from(
        grid_rows(&game)
            .iter()
            .position(|row| row.1.contains("box"))
            .expect("the box is shown"),
    )
    .expect("a few rows");
    let cells = magazine_cells(&game);
    assert_eq!(cells.len(), 2);
    let inventory = game.sim().loadout().inventory().to_vec();
    let carried = |rounds: u32| {
        inventory
            .iter()
            .position(|item| matches!(item, Item::Magazine(m) if m.rounds() == rounds))
            .expect("the magazine is carried")
    };
    let box_at = inventory
        .iter()
        .position(|item| matches!(item, Item::AmmoBox(_)))
        .expect("the box is carried");

    let mut loaded = Vec::new();
    for (_, at, count) in &cells {
        game.queue_move(boxed, INVENTORY, INVENTORY, cell(at.column, at.row + 1));
        loaded.push((game.command().inventory, carried(count.expect("rounds"))));
    }

    for (command, magazine) in loaded {
        assert_eq!(
            command,
            Some(InventoryCommand::Load {
                magazine: Source::Inventory(magazine),
                from: box_at,
            })
        );
    }
}

#[test]
fn a_drop_after_the_box_emptied_queues_nothing_and_does_not_panic() {
    let (mut game, mut clock) =
        gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 1)]);
    let (magazine, _) = magazine_and_other(&game);
    let rows = grid_rows(&game);
    let on_the_magazine = cell(rows[magazine].0.column, rows[magazine].0.row);
    let boxed = box_row(&game);
    load_from_the_menu(&mut game);
    for _ in 0..LOAD_TICKS {
        tick_and_frame(&mut game, &mut clock);
    }
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    assert_eq!(boxes_left(&game), 0, "the box emptied");
    let status = game.stage.status.clone();

    game.queue_move(boxed, INVENTORY, INVENTORY, on_the_magazine);
    game.queue_move(u32::MAX, INVENTORY, INVENTORY, on_the_magazine);
    game.queue_move(99, INVENTORY, INVENTORY, on_the_magazine);
    let command = game.command();

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, status);
}

#[test]
fn a_row_past_the_end_of_the_list_queues_nothing_and_does_not_panic() {
    let (mut game, _clock) = gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)]);
    let (magazine, _) = magazine_and_other(&game);
    let rows = grid_rows(&game);

    game.queue_move(
        7,
        INVENTORY,
        INVENTORY,
        cell(rows[magazine].0.column, rows[magazine].0.row),
    );
    let command = game.command();

    assert_eq!(command.inventory, None);
}

#[test]
fn a_second_drop_in_the_same_tick_is_dropped() {
    let (mut game, _clock) = gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)]);
    let (magazine, _) = magazine_and_other(&game);
    let rows = grid_rows(&game);
    let on_the_magazine = cell(rows[magazine].0.column, rows[magazine].0.row);
    let boxed = box_row(&game);

    game.queue_move(boxed, INVENTORY, INVENTORY, on_the_magazine);
    game.queue_move(boxed, INVENTORY, INVENTORY, cell(7, 7));
    let command = game.command();

    assert_eq!(
        command.inventory,
        Some(InventoryCommand::Load {
            magazine: Source::Inventory(0),
            from: 1,
        })
    );
}

#[test]
fn a_drop_on_a_loading_magazine_falls_to_the_move() {
    let (mut game, mut clock) =
        gear_over(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 10)]);
    load_from_the_menu(&mut game);
    tick_and_frame(&mut game, &mut clock);
    assert!(game.sim().loading().is_some(), "the menu load is under way");
    let (magazine, _) = magazine_and_other(&game);
    let at = grid_rows(&game)[magazine].0;
    let status = game.stage.status.clone();

    game.queue_move(
        box_row(&game),
        INVENTORY,
        INVENTORY,
        cell(at.column, at.row),
    );
    let command = game.command();

    assert_eq!(command.inventory, the_box_moves_within_the_pack(&game));
    assert_eq!(game.stage.status, status);
}

#[test]
fn a_drop_on_a_magazine_on_the_loot_screen_falls_to_the_move() {
    let mut config = with_round_defs(weighed_loot_config(1.0, 0.0));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)]);
    let (mut game, _clock) = game_looting(config);
    let body_at = position_of(&game, crate::inventory::BODY);
    let inventory_at = position_of(&game, INVENTORY);
    press_keys_on(&mut game, &vec![Key::ArrowRight; inventory_at - body_at]);
    let (magazine, _) = magazine_and_other(&game);
    let at = grid_rows(&game)[magazine].0;
    let status = game.stage.status.clone();

    game.queue_move(
        box_row(&game),
        INVENTORY,
        INVENTORY,
        cell(at.column, at.row),
    );
    let command = game.command();

    assert_eq!(command.inventory, the_box_moves_within_the_pack(&game));
    assert_eq!(game.stage.status, status);
}

#[test]
fn a_drag_on_the_loot_screen_loads_nothing() {
    let mut config = with_round_defs(weighed_loot_config(1.0, 0.0));
    config.loadout = config
        .loadout
        .with_inventory(vec![Item::Magazine(mag(30, 0)), ammo_box("test_round", 5)]);
    let (mut game, _clock) = game_looting(config);
    let body_at = position_of(&game, crate::inventory::BODY);
    let inventory_at = position_of(&game, INVENTORY);
    assert!(body_at < inventory_at, "the body is left of the pack");
    press_keys_on(&mut game, &vec![Key::ArrowRight; inventory_at - body_at]);
    assert_eq!(
        grid_rows(&game).len(),
        2,
        "the pack's rows are the ones shown"
    );

    let status = game.stage.status.clone();

    drag_the_other_onto_the_magazine(&mut game);
    let command = game.command();

    assert!(
        !matches!(command.inventory, Some(InventoryCommand::Load { .. })),
        "no load on the loot screen: {:?}",
        command.inventory
    );
    assert_eq!(game.stage.status, status, "the status line is unchanged");
}
