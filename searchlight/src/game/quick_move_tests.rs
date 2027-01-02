//! Quick move on the game: Shift+X sends the selected item to the other container.

use moho_app::GameClock;
use moho_input::bindings::{ActionBindings, Binding};

use crate::game::test_fixtures::*;
use crate::game::*;
use crate::input::SearchlightCommand;
use crate::inventory::{BODY, INVENTORY, MAGAZINE_SLOTS, OUT_OF_REACH};
use crate::test_support::{ammo_box, arena_with, mag, rifle_from, test_config, wave_tuning};

fn bandage() -> Item {
    Item::Other(Piece::new(ItemId::new("bandage")))
}

fn rag() -> Item {
    Item::Other(Piece::new(ItemId::new("rag")))
}

fn magazine() -> Item {
    Item::Magazine(mag(30, 17))
}

fn round_box() -> Item {
    ammo_box("test_round", 10)
}

/// A loot config whose body carries `body` and whose player carries `pack`, the rounds defined.
fn loot_config(body: Vec<Item>, pack: Vec<Item>) -> crate::sim::SimConfig {
    let mut config = crate::test_support::with_round_defs(config_with_free_slots(0, pack));
    config.enemy_remains = Remains {
        carried: body,
        ..Remains::default()
    };
    config
}

/// The loot screen over a body carrying `body` and a player carrying `pack`.
fn looting(body: Vec<Item>, pack: Vec<Item>) -> (SearchlightGame, GameClock) {
    game_looting(loot_config(body, pack))
}

/// The gear screen over a player whose one rig slot holds a 17-round magazine.
fn gear_with_a_slotted_magazine() -> (SearchlightGame, GameClock) {
    let config = test_config(rifle_from(mag(30, 30)), vec![mag(30, 17)]);
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        config,
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    open_gear_screen(&mut game);
    (game, clock)
}

/// The gear screen over a player carrying `pack`, no body open.
fn gear_with(pack: Vec<Item>) -> (SearchlightGame, GameClock) {
    let mode = ArenaMode::new(
        arena_with(&[], Vec3::ZERO, &[], &[]),
        loot_config(vec![], pack),
        wave_tuning(1),
    );
    let (bindings, _) = ActionBindings::load(&BTreeMap::new());
    let mut game = SearchlightGame::new(mode, ActionMap::new(bindings, 1.0));
    let mut clock = GameClock::default();
    tick_with(&mut game, &mut clock, &SearchlightCommand::default());
    open_gear_screen(&mut game);
    (game, clock)
}

fn route(game: &mut SearchlightGame, key: Key, pressed: bool, repeat: bool) {
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.route_input(&mut ctx, Input::Key(key), pressed, repeat);
}

fn tap_key(game: &mut SearchlightGame, key: Key) {
    route(game, key, true, false);
    route(game, key, false, false);
}

/// One Shift+X press with Shift already down.
fn tap_x(game: &mut SearchlightGame) {
    tap_key(game, Key::X);
}

/// Shift down, X tapped, Shift up.
fn shift_x(game: &mut SearchlightGame) {
    route(game, Key::Shift, true, false);
    tap_x(game);
    route(game, Key::Shift, false, false);
}

/// Steps the focus with Right until row `row` of `list` is the selection.
fn select_from_here(game: &mut SearchlightGame, list: ListId, row: u32) {
    let wanted = RowRef {
        item: MenuAction::Item(row),
        list,
    };
    for _ in 0..40 {
        if game.selected.as_ref() == Some(&wanted) {
            return;
        }
        tap_key(game, Key::ArrowRight);
    }
    panic!(
        "row {row} of {list:?} never became the selection, it is {:?}",
        game.selected
    );
}

/// Selects row `row` of `list` from the screen as it opens.
fn select(game: &mut SearchlightGame, list: ListId, row: u32) {
    tap_key(game, Key::ArrowDown);
    select_from_here(game, list, row);
}

/// One tick of what the screen queued, then a frame to show the result.
fn tick_and_show(game: &mut SearchlightGame, clock: &mut GameClock) -> SearchlightCommand {
    let command = tick_only(game, clock);
    draw_frame(game, &mut SettingsRenderer::default());
    command
}

/// One tick of what the screen queued, with no frame after it.
fn tick_only(game: &mut SearchlightGame, clock: &mut GameClock) -> SearchlightCommand {
    let command = game.command();
    tick_with(game, clock, &command);
    command.sim
}

fn on_the_body(game: &SearchlightGame) -> Vec<Item> {
    game.sim()
        .looted_remains()
        .expect("a body is open")
        .carried
        .clone()
}

fn in_the_pack(game: &SearchlightGame) -> Vec<Item> {
    game.sim().loadout().inventory().to_vec()
}

/// What row `row` of `list` is a move of, as the screen shows it now.
fn source_at(game: &SearchlightGame, list: ListId, row: usize) -> Source {
    let sim = game.sim();
    crate::inventory::source_of(
        list,
        row,
        sim.loadout(),
        sim.looted_remains(),
        sim.weapon_item(),
        |id| sim.item_def(id),
    )
    .expect("the row holds something that moves")
}

/// The body's or the pack's item at `source`.
fn item_at(game: &SearchlightGame, source: Source) -> Item {
    match source {
        Source::BodyCarried(at) => on_the_body(game)[at].clone(),
        Source::Inventory(at) => in_the_pack(game)[at].clone(),
        other => panic!("{other:?} is neither carried by the body nor in the pack"),
    }
}

fn move_of(from: Source, to: Place) -> Option<InventoryCommand> {
    Some(InventoryCommand::Move { from, to })
}

/// Backs the player away for 90 ticks with the screen open, then shows a frame.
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
    draw_frame(game, &mut SettingsRenderer::default());
    assert_eq!(game.screen, Screen::Inventory);
    assert!(game.sim().looted_out_of_reach(), "the body is out of reach");
}

#[test]
fn shift_x_sends_the_selected_item_across() {
    let (mut from_the_body, mut body_clock) = looting(vec![bandage()], vec![]);
    let (mut from_the_pack, mut pack_clock) = looting(vec![magazine()], vec![bandage()]);
    select(&mut from_the_body, BODY, 0);
    select(&mut from_the_pack, INVENTORY, 0);

    shift_x(&mut from_the_body);
    let taking = tick_and_show(&mut from_the_body, &mut body_clock);
    shift_x(&mut from_the_pack);
    let putting = tick_and_show(&mut from_the_pack, &mut pack_clock);

    assert_eq!(
        taking.inventory,
        move_of(Source::BodyCarried(0), Place::Inventory)
    );
    assert_eq!(on_the_body(&from_the_body), vec![]);
    assert_eq!(in_the_pack(&from_the_body), vec![bandage()]);
    assert_eq!(
        putting.inventory,
        move_of(Source::Inventory(0), Place::Body)
    );
    assert_eq!(in_the_pack(&from_the_pack), vec![]);
    assert!(on_the_body(&from_the_pack).contains(&bandage()));
    assert_eq!(from_the_body.screen, Screen::Inventory, "the screen stays");
}

#[test]
fn shift_x_on_a_slotted_magazine_empties_the_slot() {
    let (mut game, mut clock) = gear_with_a_slotted_magazine();
    select(&mut game, MAGAZINE_SLOTS, 0);

    shift_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(
        command.inventory,
        move_of(Source::MagazineSlot(0), Place::Inventory)
    );
    assert!(
        game.sim()
            .loadout()
            .rig()
            .slots()
            .iter()
            .all(Option::is_none),
        "the slot is empty"
    );
    assert_eq!(in_the_pack(&game), vec![magazine()]);
}

/// Three presses of X with Shift held from before the first, the body's items starting at row
/// `first`; what each press moved, in order.
fn three_presses_from(first: u32) -> (Vec<Item>, Vec<Item>, Vec<Option<InventoryCommand>>) {
    let (mut game, mut clock) = looting(vec![bandage(), magazine(), round_box()], vec![]);
    select(&mut game, BODY, first);
    let mut sent = Vec::new();

    route(&mut game, Key::Shift, true, false);
    for _ in 0..3 {
        tap_x(&mut game);
        sent.push(tick_and_show(&mut game, &mut clock).inventory);
    }
    route(&mut game, Key::Shift, false, false);

    (in_the_pack(&game), on_the_body(&game), sent)
}

#[test]
fn three_presses_with_shift_held_empty_the_body() {
    for first in [0, 1] {
        let (pack, body, sent) = three_presses_from(first);

        assert_eq!(body, vec![], "from row {first}: the body is empty");
        assert_eq!(pack.len(), 3, "from row {first}: {pack:?}");
        for item in [bandage(), magazine(), round_box()] {
            assert!(
                pack.contains(&item),
                "from row {first}: {item:?} in {pack:?}"
            );
        }
        assert!(
            sent.iter().all(Option::is_some),
            "from row {first}: every press moved an item: {sent:?}"
        );
    }
}

#[test]
fn shift_x_with_no_body_open_leaves_the_item_and_holds_nothing() {
    let (mut game, mut clock) = gear_with(vec![bandage()]);
    let (mut beside_a_body, mut body_clock) = looting(vec![magazine()], vec![bandage()]);
    select(&mut game, INVENTORY, 0);
    select(&mut beside_a_body, INVENTORY, 0);

    shift_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);
    shift_x(&mut beside_a_body);
    let control = tick_and_show(&mut beside_a_body, &mut body_clock);

    assert_eq!(
        control.inventory,
        move_of(Source::Inventory(0), Place::Body),
        "the setup: with a body open the same press moves the bandage"
    );
    assert_eq!(game.sim().looting(), None, "no body is open");
    assert_eq!(command.inventory, None);
    assert_eq!(in_the_pack(&game), vec![bandage()]);
    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(game.stage.status, "", "nothing was refused aloud either");
}

#[test]
fn holding_shift_keeps_the_loot_screen_open() {
    let (mut game, mut clock) = looting(vec![bandage()], vec![]);

    route(&mut game, Key::Shift, true, false);
    route(&mut game, Key::Shift, true, true);
    let command = tick_and_show(&mut game, &mut clock);
    let held_on = tick_and_show(&mut game, &mut clock);

    assert_eq!(game.screen, Screen::Inventory);
    assert_eq!(game.sim().looting(), Some(0), "the body is still open");
    assert_eq!(command.inventory, None);
    assert_eq!(held_on.inventory, None);
    route(&mut game, Key::Shift, false, false);
    assert_eq!(
        game.screen,
        Screen::Inventory,
        "and stays after the release"
    );
}

#[test]
fn plain_x_moves_nothing_and_leaves_the_screen_open() {
    let (mut game, mut clock) = looting(vec![bandage()], vec![]);
    select(&mut game, BODY, 0);

    tap_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(command.inventory, None);
    assert_eq!(on_the_body(&game), vec![bandage()]);
    assert_eq!(game.screen, Screen::Inventory);
}

#[test]
fn a_body_out_of_reach_refuses_both_directions_and_says_so() {
    let (mut game, mut clock) = looting(vec![bandage()], vec![rag()]);
    select(&mut game, BODY, 0);
    back_away_from_the_body(&mut game, &mut clock);
    let body_before = on_the_body(&game);
    let pack_before = in_the_pack(&game);
    game.stage.status.clear();

    shift_x(&mut game);
    let from_the_body = game.command();
    let said_for_the_body = std::mem::take(&mut game.stage.status);
    select_from_here(&mut game, INVENTORY, 0);
    shift_x(&mut game);
    let from_the_pack = game.command();
    let said_for_the_pack = game.stage.status.clone();

    assert_eq!(from_the_body.inventory, None);
    assert_eq!(said_for_the_body, OUT_OF_REACH);
    assert_eq!(from_the_pack.inventory, None);
    assert_eq!(said_for_the_pack, OUT_OF_REACH);
    assert_eq!(on_the_body(&game), body_before);
    assert_eq!(in_the_pack(&game), pack_before);
}

#[test]
fn quick_move_rebound_to_ctrl_m_moves_and_shift_x_does_nothing() {
    let (mut game, mut clock) = looting(vec![bandage(), magazine()], vec![]);
    let (mut bindings, _) = ActionBindings::<SearchlightAction>::load(&BTreeMap::new());
    bindings.set(
        SearchlightAction::QuickMove,
        vec![Binding::key(Key::M).with(Modifiers::CTRL)],
    );
    game.input = build_action_map(bindings, &Prefs::default());
    draw_frame(&mut game, &mut SettingsRenderer::default());
    select(&mut game, BODY, 0);

    shift_x(&mut game);
    let with_the_old_key = tick_and_show(&mut game, &mut clock);
    let before = on_the_body(&game);
    route(&mut game, Key::Ctrl, true, false);
    tap_key(&mut game, Key::M);
    route(&mut game, Key::Ctrl, false, false);
    let with_the_new_key = tick_and_show(&mut game, &mut clock);

    assert_eq!(
        with_the_old_key.inventory, None,
        "Shift+X is no longer bound"
    );
    assert_eq!(before, vec![bandage(), magazine()]);
    assert_eq!(
        with_the_new_key.inventory,
        move_of(Source::BodyCarried(0), Place::Inventory)
    );
    assert_eq!(in_the_pack(&game), vec![bandage()]);
    assert_eq!(on_the_body(&game), vec![magazine()]);
}

#[test]
fn a_second_press_before_the_tick_is_dropped() {
    let (mut game, mut clock) = looting(vec![bandage(), magazine(), round_box()], vec![]);
    select(&mut game, BODY, 0);
    let first_from = source_at(&game, BODY, 0);
    let first_item = item_at(&game, first_from);

    route(&mut game, Key::Shift, true, false);
    tap_x(&mut game);
    tap_x(&mut game);
    let first = tick_only(&mut game, &mut clock);
    tap_x(&mut game);
    let before_a_frame = game.command();
    let moved_so_far = in_the_pack(&game);
    draw_frame(&mut game, &mut SettingsRenderer::default());
    let next_from = source_at(&game, BODY, 0);
    let next_item = item_at(&game, next_from);
    tap_x(&mut game);
    let after_a_frame = tick_and_show(&mut game, &mut clock);
    route(&mut game, Key::Shift, false, false);

    assert_eq!(first.inventory, move_of(first_from, Place::Inventory));
    assert_eq!(
        before_a_frame.inventory, None,
        "no pick is taken until a frame has shown the result"
    );
    assert_eq!(
        moved_so_far,
        vec![first_item.clone()],
        "one item moved, not two"
    );
    assert_ne!(
        next_item, first_item,
        "the setup: the next row is another item"
    );
    assert_eq!(
        after_a_frame.inventory,
        move_of(next_from, Place::Inventory),
        "after the frame the next item moves"
    );
    assert_eq!(in_the_pack(&game), vec![first_item, next_item]);
    assert_eq!(on_the_body(&game).len(), 1);
}

#[test]
fn key_repeat_of_the_held_x_moves_no_more_than_the_first_press() {
    let (mut game, mut clock) = looting(vec![bandage(), magazine(), round_box()], vec![]);
    select(&mut game, BODY, 0);
    let from = source_at(&game, BODY, 0);
    let item = item_at(&game, from);

    route(&mut game, Key::Shift, true, false);
    route(&mut game, Key::X, true, false);
    let first = tick_and_show(&mut game, &mut clock);
    route(&mut game, Key::X, true, true);
    route(&mut game, Key::X, true, true);
    let repeated = tick_and_show(&mut game, &mut clock);
    route(&mut game, Key::X, false, false);
    route(&mut game, Key::Shift, false, false);

    assert_eq!(first.inventory, move_of(from, Place::Inventory));
    assert_eq!(repeated.inventory, None, "holding X moves one item");
    assert_eq!(in_the_pack(&game), vec![item]);
}

#[test]
fn the_focused_row_is_not_moved_without_a_quick_move_first() {
    let (mut quick, mut quick_clock) = looting(vec![bandage(), rag()], vec![]);
    let (mut used, mut used_clock) = looting(vec![bandage(), rag()], vec![]);
    let (mut untouched, mut untouched_clock) = looting(vec![bandage(), rag()], vec![]);
    select(&mut quick, BODY, 1);
    select(&mut used, BODY, 1);

    shift_x(&mut quick);
    let first = tick_and_show(&mut quick, &mut quick_clock);
    shift_x(&mut quick);
    let second = tick_and_show(&mut quick, &mut quick_clock);
    draw_frame(&mut used, &mut SettingsRenderer::default());
    tap_key(&mut used, Key::F);
    tick_and_show(&mut used, &mut used_clock);
    let body_after_use = on_the_body(&used);
    shift_x(&mut used);
    let after_use = tick_and_show(&mut used, &mut used_clock);
    shift_x(&mut untouched);
    let with_nothing_selected = tick_and_show(&mut untouched, &mut untouched_clock);

    assert_eq!(
        first.inventory,
        move_of(Source::BodyCarried(1), Place::Inventory),
        "the setup: the last row goes first"
    );
    assert_eq!(
        second.inventory,
        move_of(Source::BodyCarried(0), Place::Inventory),
        "the setup: after a quick move, the focused row goes next"
    );
    assert_eq!(
        body_after_use,
        vec![bandage()],
        "the setup: Use took the last row"
    );
    assert_eq!(in_the_pack(&used), vec![rag()]);
    assert_eq!(after_use.inventory, None, "Use is not a quick move");
    assert_eq!(on_the_body(&used), vec![bandage()]);
    assert_eq!(with_nothing_selected.inventory, None);
    assert_eq!(on_the_body(&untouched), vec![bandage(), rag()]);
}

#[test]
fn a_new_selection_is_moved_instead_of_the_focused_row() {
    let (mut game, mut clock) = looting(vec![bandage(), magazine()], vec![rag()]);
    select(&mut game, BODY, 1);
    shift_x(&mut game);
    tick_and_show(&mut game, &mut clock);
    assert_eq!(
        on_the_body(&game),
        vec![bandage()],
        "the setup: the last row left"
    );
    select_from_here(&mut game, INVENTORY, 0);

    shift_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(
        command.inventory,
        move_of(Source::Inventory(0), Place::Body),
        "the selected rag, not the focused bandage"
    );
    assert_eq!(on_the_body(&game), vec![bandage(), rag()]);
    assert_eq!(in_the_pack(&game), vec![magazine()]);
}

#[test]
fn reopening_the_loot_screen_forgets_the_last_quick_move() {
    let (mut game, mut clock) = looting(vec![bandage(), magazine()], vec![]);
    select(&mut game, BODY, 1);
    shift_x(&mut game);
    tick_and_show(&mut game, &mut clock);
    assert_eq!(
        on_the_body(&game),
        vec![bandage()],
        "the setup: the last row left"
    );
    tap_key(&mut game, Key::Tab);
    tick_and_show(&mut game, &mut clock);
    assert_eq!(game.screen, Screen::Playing, "the setup: the screen closed");
    use_the_body(&mut game, &mut clock);
    draw_frame(&mut game, &mut SettingsRenderer::default());
    assert_eq!(game.screen, Screen::Inventory, "the setup: it reopened");

    shift_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(
        command.inventory, None,
        "nothing is selected, so nothing moves"
    );
    assert_eq!(on_the_body(&game), vec![bandage()]);
}

#[test]
fn the_quick_move_entry_is_not_drawn_on_the_bar() {
    let (mut game, _clock) = looting(vec![bandage()], vec![]);

    let texts = texts_painted_at(&mut game, [1280.0, 720.0]);

    assert!(is_painted(&texts, "Close [Tab / I]"), "the bar is drawn");
    assert!(
        texts
            .iter()
            .all(|painted| !painted.text.contains("Quick move")),
        "the player sees no Quick move on the bar"
    );
}

#[test]
fn a_gear_screen_reopened_after_walking_from_a_body_says_nothing_about_reach() {
    let (mut game, mut clock) = looting(vec![magazine()], vec![bandage()]);
    back_away_from_the_body(&mut game, &mut clock);
    tap_key(&mut game, Key::Tab);
    tick_and_show(&mut game, &mut clock);
    assert_eq!(game.sim().looting(), None, "the setup: the body is closed");
    tap_key(&mut game, Key::Tab);
    assert_eq!(game.screen, Screen::Inventory, "the setup: the gear screen");
    select(&mut game, INVENTORY, 0);
    game.stage.status.clear();

    shift_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "", "no word about a body out of reach");
    assert_eq!(in_the_pack(&game), vec![bandage()]);
}

#[test]
fn one_press_moves_one_item_of_a_run_of_boxes_and_bandages_and_the_next_press_the_next() {
    let full_box = || ammo_box("test_round", 20);
    let body = vec![full_box(), full_box(), bandage(), bandage(), bandage()];
    let (mut game, mut clock) = looting(body, vec![]);
    select(&mut game, BODY, 0);
    let first_from = source_at(&game, BODY, 0);
    let first_item = item_at(&game, first_from);

    shift_x(&mut game);
    let first = tick_and_show(&mut game, &mut clock);
    let after_one = (in_the_pack(&game), on_the_body(&game).len());
    let next_from = source_at(&game, BODY, 0);
    let next_item = item_at(&game, next_from);
    shift_x(&mut game);
    let second = tick_and_show(&mut game, &mut clock);

    assert_eq!(first.inventory, move_of(first_from, Place::Inventory));
    assert_eq!(
        after_one,
        (vec![first_item.clone()], 4),
        "one item, not all"
    );
    assert_eq!(second.inventory, move_of(next_from, Place::Inventory));
    assert_eq!(in_the_pack(&game), vec![first_item, next_item]);
    assert_eq!(on_the_body(&game).len(), 3);
}

#[test]
fn reopening_the_gear_screen_after_the_last_row_left_moves_nothing_on_a_press() {
    let (mut game, mut clock) = looting(vec![bandage(), rag()], vec![]);
    select(&mut game, BODY, 1);
    shift_x(&mut game);
    tick_and_show(&mut game, &mut clock);
    tap_key(&mut game, Key::Tab);
    tick_and_show(&mut game, &mut clock);
    tap_key(&mut game, Key::Tab);
    assert_eq!(game.screen, Screen::Inventory, "the setup: reopened");

    shift_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(command.inventory, None);
    assert_eq!(in_the_pack(&game), vec![rag()]);
}

#[test]
fn plain_x_leaves_the_status_line_alone() {
    let (mut game, mut clock) = looting(vec![bandage()], vec![]);
    select(&mut game, BODY, 0);
    "Something said before".clone_into(&mut game.stage.status);

    tap_x(&mut game);
    let command = tick_and_show(&mut game, &mut clock);

    assert_eq!(command.inventory, None);
    assert_eq!(game.stage.status, "Something said before");
    assert_eq!(on_the_body(&game), vec![bandage()]);
}

/// A body of four items whose last row was just quick moved, so the run of quick moves is on and
/// nothing is selected; what the focus is on is the new last row.
fn after_quick_moving_the_last_row() -> (SearchlightGame, GameClock) {
    let (mut game, mut clock) =
        looting(vec![bandage(), rag(), magazine(), round_box()], vec![rag()]);
    select(&mut game, BODY, 3);

    shift_x(&mut game);
    let first = tick_and_show(&mut game, &mut clock);

    assert!(
        matches!(
            first.inventory,
            Some(InventoryCommand::Move {
                from: Source::BodyCarried(_),
                to: Place::Inventory
            })
        ),
        "the setup: the last row goes first: {:?}",
        first.inventory
    );
    assert_eq!(on_the_body(&game).len(), 3, "the setup: one item left");
    (game, clock)
}

/// A press of Shift+X, and what it queued.
fn press_quick_move(game: &mut SearchlightGame, clock: &mut GameClock) -> Option<InventoryCommand> {
    shift_x(game);
    tick_and_show(game, clock).inventory
}

fn move_cursor(game: &mut SearchlightGame, at: [f64; 2]) {
    let clock = GameClock::default();
    let mut ctx = EventContext::new(&clock, None, None);
    game.event(
        &mut ctx,
        Event::Window(winit::event::WindowEvent::CursorMoved {
            device_id: winit::event::DeviceId::dummy(),
            position: winit::dpi::PhysicalPosition::new(at[0], at[1]),
        }),
    );
}

#[test]
fn a_press_on_empty_space_ends_the_run_of_quick_moves() {
    let (mut game, mut clock) = after_quick_moving_the_last_row();

    move_cursor(&mut game, [2.0, 2.0]);
    let clock_for_input = GameClock::default();
    let mut ctx = EventContext::new(&clock_for_input, None, None);
    let left = Input::Mouse(moho_input::key::MouseButton::Left);
    game.route_input(&mut ctx, left, true, false);
    game.route_input(&mut ctx, left, false, false);
    tick_and_show(&mut game, &mut clock);
    let body = on_the_body(&game);
    let sent = press_quick_move(&mut game, &mut clock);

    assert_eq!(sent, None, "the focused row is not moved");
    assert_eq!(on_the_body(&game), body);
}

/// A body of four items whose third row was just quick moved: the run of quick moves is on and
/// the row the selection stands on is now the last of three, an item Use takes.
fn after_quick_moving_the_third_row() -> (SearchlightGame, GameClock) {
    let (mut game, mut clock) =
        looting(vec![round_box(), bandage(), bandage(), rag()], vec![rag()]);
    select(&mut game, BODY, 2);

    shift_x(&mut game);
    tick_and_show(&mut game, &mut clock);

    assert_eq!(on_the_body(&game).len(), 3, "the setup: one item left");
    (game, clock)
}

#[test]
fn a_move_by_keys_ends_the_run_of_quick_moves() {
    let (mut game, mut clock) = after_quick_moving_the_last_row();

    tap_key(&mut game, Key::Enter);
    tap_key(&mut game, Key::ArrowLeft);
    tap_key(&mut game, Key::Enter);
    let by_keys = tick_and_show(&mut game, &mut clock);
    let body = on_the_body(&game);
    let sent = press_quick_move(&mut game, &mut clock);

    assert!(
        matches!(
            by_keys.inventory,
            Some(InventoryCommand::Move {
                to: Place::Body,
                ..
            })
        ),
        "the setup: the held row was placed on the body's list: {:?}",
        by_keys.inventory
    );
    assert_eq!(sent, None, "the focused row is not moved");
    assert_eq!(on_the_body(&game), body);
}

#[test]
fn an_item_action_from_the_menu_ends_the_run_of_quick_moves() {
    let (mut game, mut clock) = after_quick_moving_the_last_row();
    let moved_so_far = on_the_body(&game);
    let row = RowRef {
        item: MenuAction::Item(0),
        list: BODY,
    };
    let take = MenuAction::ItemAction(crate::inventory::ItemAction::Take);

    assert!(game.stage.shell().menu_mut().start_action(&row, &take));
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.answer_menu(&mut ctx);
    tick_and_show(&mut game, &mut clock);
    let body = on_the_body(&game);
    let sent = press_quick_move(&mut game, &mut clock);

    assert!(
        body.len() < moved_so_far.len(),
        "the setup: the action took a row off the body"
    );
    assert_eq!(sent, None, "the focused row is not moved");
    assert_eq!(on_the_body(&game), body);
}

#[test]
fn use_on_the_bar_ends_the_run_of_quick_moves() {
    let (mut game, mut clock) = after_quick_moving_the_third_row();

    tap_key(&mut game, Key::F);
    tick_and_show(&mut game, &mut clock);
    let body = on_the_body(&game);
    let sent = press_quick_move(&mut game, &mut clock);

    assert_eq!(body.len(), 2, "the setup: Use took the last row");
    assert_eq!(sent, None, "the focused row is not moved");
    assert_eq!(on_the_body(&game), body);
}

#[test]
fn a_quick_move_and_a_press_on_empty_space_in_one_batch_leave_no_run() {
    let (mut game, mut clock) = looting(vec![bandage(), rag(), bandage()], vec![]);
    select(&mut game, BODY, 2);
    move_cursor(&mut game, [2.0, 2.0]);
    let left = Input::Mouse(moho_input::key::MouseButton::Left);

    for (input, pressed) in [
        (Input::Key(Key::Shift), true),
        (Input::Key(Key::X), true),
        (Input::Key(Key::X), false),
        (Input::Key(Key::Shift), false),
        (left, true),
        (left, false),
    ] {
        game.stage.shell().route(input, pressed, false);
    }
    let events_clock = GameClock::default();
    let mut ctx = EventContext::new(&events_clock, None, None);
    game.answer_menu(&mut ctx);
    let first = tick_and_show(&mut game, &mut clock);
    let body = on_the_body(&game);
    let sent = press_quick_move(&mut game, &mut clock);

    assert!(
        matches!(first.inventory, Some(InventoryCommand::Move { .. })),
        "the setup: the batch's quick move went: {:?}",
        first.inventory
    );
    assert_eq!(body.len(), 2, "the setup: one row left");
    assert_eq!(sent, None, "the press on empty space came after the move");
    assert_eq!(on_the_body(&game), body);
}
