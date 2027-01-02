//! Which items a screen greys while an action waits for its second item.

use moho_input::key::Key;

use super::fixtures::{
    LOAD, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, acting, action, action_picked, bandage,
    caption_part, cell_of, gcell, gear_parts, grid_list, in_slot, is_shown, list, lists_of, load,
    magazine, marked, on_grid, over, press, rig, row, slot_part, slots_list, stack_of, unload,
};
use super::{ActionTarget, FillPaint, ItemLists, ListId, RowAction, RowRef};
use crate::menu::{MenuStack, Rect};

/// One thing the player or the game does to a screen.
type Step = fn(&mut MenuStack<u32>);

/// The row of item `item` in list `list`, as an action names a row that fits.
fn fits(item: u32, list: u32) -> RowRef<u32> {
    RowRef {
        item,
        list: ListId(list),
    }
}

/// "Load", which needs a second row and says which rows fit.
fn load_fitting(names: Vec<RowRef<u32>>) -> RowAction<u32> {
    action(LOAD_LABEL, LOAD, ActionTarget::FittingRow(names))
}

/// "Load" fitting the ammo box of the backpack only.
fn load_fitting_the_ammo_box() -> RowAction<u32> {
    load_fitting(vec![fits(30, 8)])
}

/// The rig (list 7: the magazine, which offers `load` and Unload, and a bandage) beside the
/// backpack (list 8: rounds, an ammo box and a flask).
fn loading_lists(load: RowAction<u32>) -> ItemLists<u32> {
    lists_of(vec![
        rig(vec![magazine(vec![load, unload()]), bandage()]),
        list(
            8,
            "Backpack",
            vec![
                row("Rounds", Some(60), None, 20),
                row("Ammo box", Some(1), None, 30),
                acting(row("Flask", Some(1), None, 21), vec![unload()]),
            ],
        ),
    ])
}

fn loading_stack(load: RowAction<u32>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(loading_lists(load));
    stack
}

/// Starts Load on the magazine the way a player does from its action list.
fn start_from_the_action_list(stack: &mut MenuStack<u32>) {
    stack.open_focused_actions();
    press(stack, Key::Enter);
}

/// Starts Load on the magazine the way the game does when a key bar entry is chosen.
fn start_from_the_key_bar(stack: &mut MenuStack<u32>) {
    assert!(
        stack.start_action(&fits(10, 7), &LOAD),
        "Load starts on the magazine"
    );
}

/// The rectangles of the fills over the greyed items, left to right and top to bottom.
fn greyed_rects(stack: &MenuStack<u32>) -> Vec<Rect> {
    sorted(stack.greyed_paint(SIZE).into_iter().map(|fill| fill.rect))
}

fn sorted(rects: impl IntoIterator<Item = Rect>) -> Vec<Rect> {
    let mut rects: Vec<Rect> = rects.into_iter().collect();
    rects.sort_by(|a, b| {
        a.min[0]
            .total_cmp(&b.min[0])
            .then(a.min[1].total_cmp(&b.min[1]))
    });
    rects
}

/// The line of row `row` of list `index` among `of` rows lists.
fn row_box(index: usize, of: usize, row: usize) -> Rect {
    let [x, y] = over(index, of, row);
    Rect {
        min: [x - 160.0, y - 16.0],
        max: [x + 160.0, y + 16.0],
    }
}

/// `rect` with `by` points taken off every side.
fn inset(rect: Rect, by: f32) -> Rect {
    Rect {
        min: [rect.min[0] + by, rect.min[1] + by],
        max: [rect.max[0] - by, rect.max[1] - by],
    }
}

#[test]
fn a_waiting_pick_greys_every_item_that_does_not_fit_but_its_own() {
    let starts: [(&str, Step); 2] = [
        ("the action list", start_from_the_action_list),
        ("the key bar", start_from_the_key_bar),
    ];

    for (place, start) in starts {
        let mut stack = loading_stack(load_fitting_the_ammo_box());
        let before = greyed_rects(&stack);

        start(&mut stack);
        let greyed = greyed_rects(&stack);

        assert_eq!(before, [], "{place}: nothing is greyed before the pick");
        assert_eq!(
            marked(&stack),
            [PICKING_LOAD_FROM_MAGAZINE],
            "{place}: the pick waits"
        );
        assert_eq!(
            greyed,
            sorted([row_box(0, 2, 1), row_box(1, 2, 0), row_box(1, 2, 2)]),
            "{place}: the bandage, the rounds and the flask, in every list; not the magazine \
             that is loaded nor the ammo box that fits"
        );
    }
}

#[test]
fn a_grid_and_a_slots_panel_grey_whole_boxes_and_empty_slots() {
    let mut parts = gear_parts();
    parts.push(caption_part("Magazines", (0, 0), (1, 1)));
    let mut stack = stack_of(vec![
        grid_list(
            10,
            "Inventory",
            8,
            vec![
                acting(
                    on_grid("Magazine", 10, gcell(0, 0, 1, 1)),
                    vec![load_fitting(vec![fits(30, 10)])],
                ),
                on_grid("Rifle", 1, gcell(1, 0, 4, 1)),
                on_grid("Ammo box", 30, gcell(5, 0, 2, 1)),
            ],
        ),
        slots_list(40, "Gear", parts, vec![in_slot("Vest", 11, 3)]),
    ]);
    let boxed = |stack: &MenuStack<u32>, label: &str| {
        let cell = cell_of(stack, label);
        FillPaint {
            rect: cell.rect,
            clip: cell.clip,
        }
    };

    assert!(stack.start_action(&fits(10, 10), &LOAD));
    let mut greyed = stack.greyed_paint(SIZE);
    let mut expected: Vec<FillPaint> = [
        "Rifle",
        "Vest",
        "Helmet (empty)",
        "Long gun 1 (empty)",
        "Long gun 2 (empty)",
        "Backpack (empty)",
    ]
    .into_iter()
    .map(|label| boxed(&stack, label))
    .collect();

    for fills in [&mut greyed, &mut expected] {
        fills.sort_by(|a, b| {
            a.rect.min[0]
                .total_cmp(&b.rect.min[0])
                .then(a.rect.min[1].total_cmp(&b.rect.min[1]))
        });
    }
    assert_eq!(
        greyed, expected,
        "the rifle's whole box and each slot, full or empty, cut to their own bands; no empty \
         grid cell, no caption, not the magazine nor the ammo box"
    );
}

#[test]
fn nothing_is_greyed_once_the_pick_ends() {
    let ends: [(&str, Step); 3] = [
        ("choosing the ammo box", |stack| {
            stack.click(over(1, 2, 1), SIZE, false);
        }),
        ("Escape", |stack| press(stack, Key::Escape)),
        ("closing the screen", |stack| {
            stack.pop();
            stack.push_lists(loading_lists(load_fitting_the_ammo_box()));
        }),
    ];

    for (how, end) in ends {
        let mut stack = loading_stack(load_fitting_the_ammo_box());
        start_from_the_action_list(&mut stack);
        let waiting = greyed_rects(&stack).len();

        end(&mut stack);

        assert_eq!(waiting, 3, "{how}: items were greyed while the pick waited");
        assert_eq!(greyed_rects(&stack), [], "{how}");
    }
}

#[test]
fn an_item_held_to_move_is_not_greyed_after_a_pick_ends() {
    let mut stack = loading_stack(load_fitting_the_ammo_box());
    start_from_the_action_list(&mut stack);
    let waiting = greyed_rects(&stack).len();

    press(&mut stack, Key::Escape);
    press(&mut stack, Key::Enter);

    assert_eq!(waiting, 3, "items were greyed while the pick waited");
    assert_eq!(
        marked(&stack),
        ["» Magazine"],
        "the magazine is held to move"
    );
    assert_eq!(greyed_rects(&stack), [], "a drag or a move greys nothing");
}

#[test]
fn a_greyed_item_can_still_be_picked() {
    let cases: [(&str, Step, Rect, (u32, u32)); 3] = [
        (
            "the bandage by key",
            |stack| {
                press(stack, Key::ArrowDown);
                press(stack, Key::Enter);
            },
            row_box(0, 2, 1),
            (11, 7),
        ),
        (
            "the bandage by click",
            |stack| {
                stack.click(over(0, 2, 1), SIZE, false);
            },
            row_box(0, 2, 1),
            (11, 7),
        ),
        (
            "the rounds in the other list by click",
            |stack| {
                stack.click(over(1, 2, 0), SIZE, false);
            },
            row_box(1, 2, 0),
            (20, 8),
        ),
    ];

    for (case, choose, box_of_choice, (item, list)) in cases {
        let mut stack = loading_stack(load_fitting_the_ammo_box());
        start_from_the_action_list(&mut stack);
        let greyed = greyed_rects(&stack);
        stack.take_events();

        choose(&mut stack);

        assert!(
            greyed.contains(&box_of_choice),
            "{case}: the chosen item is greyed: {greyed:?}"
        );
        assert_eq!(
            stack.take_events(),
            [action_picked(LOAD, 10, 7, Some((item, list)))],
            "{case}: the game is told, so it can say why not"
        );
        assert_eq!(greyed_rects(&stack), [], "{case}: the pick ended");
    }
}

#[test]
fn new_lists_change_what_is_greyed_while_the_pick_waits() {
    let mut stack = loading_stack(load_fitting_the_ammo_box());
    start_from_the_action_list(&mut stack);
    let ammo_box_fits = greyed_rects(&stack);
    let picking = || vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()];

    stack.set_lists(loading_lists(load_fitting(vec![])));
    let nothing_fits = greyed_rects(&stack);
    let still_waiting = marked(&stack);
    stack.set_lists(loading_lists(load_fitting(vec![fits(21, 8)])));
    let flask_fits = greyed_rects(&stack);
    stack.set_lists(loading_lists(load()));
    let does_not_say = greyed_rects(&stack);
    let waiting_without_marks = marked(&stack);
    stack.set_lists(lists_of(vec![
        rig(vec![magazine(vec![unload()]), bandage()]),
        list(8, "Backpack", vec![row("Ammo box", Some(1), None, 30)]),
    ]));
    let action_gone = greyed_rects(&stack);

    assert_eq!(
        ammo_box_fits,
        sorted([row_box(0, 2, 1), row_box(1, 2, 0), row_box(1, 2, 2)])
    );
    assert_eq!(
        nothing_fits,
        sorted([
            row_box(0, 2, 1),
            row_box(1, 2, 0),
            row_box(1, 2, 1),
            row_box(1, 2, 2)
        ]),
        "the ammo box no longer fits and is greyed at once"
    );
    assert_eq!(still_waiting, picking(), "the screen is still waiting");
    assert_eq!(
        flask_fits,
        sorted([row_box(0, 2, 1), row_box(1, 2, 0), row_box(1, 2, 1)])
    );
    assert_eq!(does_not_say, [], "an action that names none greys none");
    assert_eq!(waiting_without_marks, picking(), "and still waits");
    assert_eq!(action_gone, [], "a pick whose action is gone has ended");
    assert_eq!(stack.take_events(), []);
}

#[test]
fn an_action_that_does_not_say_what_fits_greys_nothing() {
    let mut says_nothing = loading_stack(load());
    let mut says_none_fit = loading_stack(load_fitting(vec![]));

    start_from_the_action_list(&mut says_nothing);
    start_from_the_action_list(&mut says_none_fit);

    assert_eq!(marked(&says_nothing), [PICKING_LOAD_FROM_MAGAZINE]);
    assert_eq!(greyed_rects(&says_nothing), []);
    assert_eq!(
        greyed_rects(&says_none_fit),
        sorted([
            row_box(0, 2, 1),
            row_box(1, 2, 0),
            row_box(1, 2, 1),
            row_box(1, 2, 2)
        ]),
        "an empty list of fitting rows is not the same: every item but the magazine is greyed"
    );
}

#[test]
fn a_name_fits_only_in_its_own_list() {
    let mut stack = MenuStack::new();
    stack.push_lists(lists_of(vec![
        rig(vec![
            magazine(vec![
                load_fitting(vec![fits(11, 8), fits(99, 7), fits(20, 99)]),
                unload(),
            ]),
            bandage(),
        ]),
        list(
            8,
            "Backpack",
            vec![
                row("Rounds", Some(60), None, 20),
                row("Gauze", Some(2), None, 11),
            ],
        ),
    ]));

    start_from_the_action_list(&mut stack);

    assert_eq!(
        greyed_rects(&stack),
        sorted([row_box(0, 2, 1), row_box(1, 2, 0)]),
        "item 11 fits in the backpack, where the gauze is, not in the rig, where the bandage \
         is; the rounds are named in a list that is not there, and item 99 is nowhere"
    );
    assert_eq!(marked(&stack), [PICKING_LOAD_FROM_MAGAZINE]);
}

#[test]
fn a_focused_greyed_box_keeps_its_outline_clear() {
    let mut stack = stack_of(vec![grid_list(
        10,
        "Inventory",
        8,
        vec![
            acting(
                on_grid("Magazine", 10, gcell(0, 0, 1, 1)),
                vec![load_fitting(vec![fits(30, 10)])],
            ),
            on_grid("Bandage", 11, gcell(1, 0, 1, 1)),
            on_grid("Ammo box", 30, gcell(2, 0, 1, 1)),
        ],
    )]);
    let bandage_fill = |stack: &MenuStack<u32>| {
        let cell = cell_of(stack, "Bandage");
        (cell.width, cell.rect, cell.clip)
    };

    assert!(stack.start_action(&fits(10, 10), &LOAD));
    let (_, whole, band) = bandage_fill(&stack);
    let unfocused = stack.greyed_paint(SIZE);
    press(&mut stack, Key::ArrowRight);
    let (outline, _, _) = bandage_fill(&stack);
    let focused = stack.greyed_paint(SIZE);
    press(&mut stack, Key::ArrowRight);
    let moved_on = stack.greyed_paint(SIZE);

    assert_eq!(
        unfocused,
        [FillPaint {
            rect: whole,
            clip: band
        }]
    );
    assert!(outline > 0.0, "the focused box has an outline");
    assert_eq!(
        focused,
        [FillPaint {
            rect: inset(whole, outline),
            clip: band
        }],
        "the fill stops inside the outline, so the player sees where the focus is"
    );
    assert_eq!(
        moved_on,
        [FillPaint {
            rect: whole,
            clip: band
        }],
        "and covers the whole box again when the focus moves on"
    );
}

#[test]
fn rows_out_of_view_are_not_greyed() {
    let rows = (0..40)
        .map(|index| {
            let row = row(&format!("r{index:02}"), None, None, index);
            if index == 0 {
                acting(row, vec![load_fitting(vec![])])
            } else {
                row
            }
        })
        .collect();
    let mut stack = stack_of(vec![list(1, "A", rows)]);

    assert!(stack.start_action(&fits(0, 1), &LOAD));
    let texts = stack.texts(SIZE);
    let shown = (1..40)
        .filter(|index| is_shown(&texts, &format!("r{index:02}")))
        .count();
    let greyed = greyed_rects(&stack);

    assert!(
        0 < shown && shown < 39,
        "the list is longer than the window: {shown}"
    );
    assert_eq!(greyed.len(), shown, "a fill for each other row in view");
    for rect in greyed {
        assert!(
            rect.min[1] >= 56.0 && rect.max[1] <= SIZE[1] - 56.0,
            "{rect:?} is outside the list's band"
        );
    }
}

/// "Pack" (list 1: Rifle 1, Medkit 2) with the Details card under it, and "Crate" (list 2:
/// Magazine 4 whose Load fits the bandage 6 only, Stone 5, Bandage 6), in a frame.
fn framed_loading() -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(super::Frame {
            columns: vec![
                super::Column {
                    parts: vec![
                        super::ColumnPart::List(ListId(1)),
                        super::ColumnPart::Details(super::Header::from("Details")),
                    ],
                },
                super::Column {
                    parts: vec![super::ColumnPart::List(ListId(2))],
                },
            ],
            ..super::Frame::default()
        }),
        ..lists_of(vec![
            list(
                1,
                "Pack",
                vec![row("Rifle", None, None, 1), row("Medkit", None, None, 2)],
            ),
            list(
                2,
                "Crate",
                vec![
                    acting(
                        row("Magazine", None, None, 4),
                        vec![load_fitting(vec![fits(6, 2)])],
                    ),
                    row("Stone", None, None, 5),
                    row("Bandage", None, None, 6),
                ],
            ),
        ])
    });
    stack
}

#[test]
fn a_list_covered_by_the_pin_card_is_not_greyed_but_an_uncovered_one_is() {
    let mut open = framed_loading();
    let mut pinned = framed_loading();
    pinned.pin_tooltip(super::Pin {
        at: fits(1, 1),
        caption: Some("Rifle".to_owned()),
        tooltip: "Long note.".into(),
    });

    assert!(open.start_action(&fits(4, 2), &LOAD));
    assert!(pinned.start_action(&fits(4, 2), &LOAD));
    let all = greyed_rects(&open);
    let under_the_pin = greyed_rects(&pinned);

    assert_eq!(all.len(), 3, "the rifle, the medkit and the stone: {all:?}");
    let crate_left = all.iter().map(|rect| rect.min[0]).fold(f32::MIN, f32::max);
    assert_eq!(under_the_pin.len(), 1, "{under_the_pin:?}");
    assert_eq!(
        under_the_pin[0].min[0], crate_left,
        "only the stone of the uncovered crate"
    );
}

#[test]
fn new_lists_without_the_action_end_the_pick_but_with_another_target_keep_it() {
    let mut gone = loading_stack(load_fitting_the_ammo_box());
    let mut row_gone = loading_stack(load_fitting_the_ammo_box());
    let mut plain = loading_stack(load_fitting_the_ammo_box());
    for stack in [&mut gone, &mut row_gone, &mut plain] {
        start_from_the_action_list(stack);
        assert!(stack.lists_picking());
    }

    gone.set_lists(lists_of(vec![
        rig(vec![magazine(vec![unload()]), bandage()]),
        list(8, "Backpack", vec![row("Ammo box", None, None, 30)]),
    ]));
    row_gone.set_lists(lists_of(vec![rig(vec![bandage()])]));
    plain.set_lists(loading_lists(load()));

    for (case, stack) in [("no action", &gone), ("no source row", &row_gone)] {
        assert!(!stack.lists_picking(), "{case}: the pick ended");
        assert_eq!(greyed_rects(stack), [], "{case}: no stale marks");
    }
    assert!(
        plain.lists_picking(),
        "a plain second-item action still waits"
    );
    assert_eq!(greyed_rects(&plain), []);
}

#[test]
fn only_rows_named_under_the_held_action_fit() {
    let source = acting(
        row("Source", None, None, 1),
        vec![
            load_fitting(vec![fits(2, 1), fits(3, 1)]),
            action("Dump", 7, ActionTarget::FittingRow(vec![fits(3, 1)])),
        ],
    );
    let build = || {
        stack_of(vec![list(
            1,
            "A",
            vec![
                source.clone(),
                row("A", None, None, 2),
                row("B", None, None, 3),
                row("C", None, None, 4),
            ],
        )])
    };
    let (mut load, mut dump) = (build(), build());

    assert!(load.start_action(&fits(1, 1), &LOAD));
    assert!(dump.start_action(&fits(1, 1), &7));

    assert_eq!(
        greyed_rects(&load),
        [row_box(0, 1, 3)],
        "A and B fit; only C is greyed, not the source"
    );
    assert_eq!(
        greyed_rects(&dump),
        sorted([row_box(0, 1, 1), row_box(0, 1, 3)]),
        "the held action's own names: B only"
    );
}

#[test]
fn a_grid_scrolled_greys_what_crosses_its_band_and_nothing_wholly_outside() {
    let mut rows = vec![
        on_grid("Tall", 2, gcell(0, 0, 1, 3)),
        acting(
            on_grid("Source", 1, gcell(1, 0, 1, 1)),
            vec![load_fitting(vec![])],
        ),
    ];
    rows.extend((0..20).map(|i| on_grid("Filler", 10 + i, gcell(0, 3 + i as u16, 1, 1))));
    let mut stack = stack_of(vec![grid_list(1, "Pack", 8, rows)]);
    assert!(stack.start_action(&fits(1, 1), &LOAD));
    let _ = stack.cells(SIZE);

    stack.scroll(1.0, [0.0, 0.0], SIZE);
    let fills = stack.greyed_paint(SIZE);

    // The tall item starts one row above the band; fillers run from row 3 down to the row that
    // the band's foot cuts (row 13); the next (row 14) is wholly below.
    assert_eq!(fills.len(), 1 + 11, "{fills:?}");
    assert_eq!(fills[0].rect.min[1], 56.0 - 48.0);
    for fill in &fills {
        assert_eq!(fill.clip, fills[0].clip, "one band");
        assert_eq!((fill.clip.min[1], fill.clip.max[1]), (56.0, 664.0));
        assert!(
            fill.rect.max[1] > fill.clip.min[1] && fill.rect.min[1] < fill.clip.max[1],
            "{fill:?} crosses the band"
        );
    }
    let last = fills
        .iter()
        .map(|fill| fill.rect.max[1])
        .fold(f32::MIN, f32::max);
    assert!(
        last > 664.0,
        "the last box is cut by the band's foot: {last}"
    );
}

/// A row of four slots: the magazine (whose Load fits the rifle, item 11) in the first, the rifle
/// in the second, a vest in the third and the fourth empty.
fn slots_loading() -> MenuStack<u32> {
    let mut magazine_in_slot = in_slot("Magazine", 10, 1);
    magazine_in_slot.actions = vec![load_fitting(vec![fits(11, 40)])];
    stack_of(vec![slots_list(
        40,
        "Gear",
        vec![
            slot_part(1, (0, 0), (1, 1), "One (empty)"),
            slot_part(2, (1, 0), (1, 1), "Two (empty)"),
            slot_part(3, (2, 0), (1, 1), "Three (empty)"),
            slot_part(4, (3, 0), (1, 1), "Four (empty)"),
        ],
        vec![
            magazine_in_slot,
            in_slot("Rifle", 11, 2),
            in_slot("Vest", 12, 3),
        ],
    )])
}

fn slot_fill(stack: &MenuStack<u32>, label: &str) -> FillPaint {
    let cell = cell_of(stack, label);
    FillPaint {
        rect: cell.rect,
        clip: cell.clip,
    }
}

#[test]
fn a_slotted_item_that_fits_or_is_the_source_is_not_greyed_but_other_slots_are() {
    let mut stack = slots_loading();

    assert!(stack.start_action(&fits(10, 40), &LOAD));
    let greyed = stack.greyed_paint(SIZE);

    assert_eq!(
        greyed,
        [slot_fill(&stack, "Vest"), slot_fill(&stack, "Four (empty)")],
        "the vest and the empty slot, not the magazine's own slot nor the rifle's"
    );
}

#[test]
fn a_focused_greyed_slot_keeps_its_outline_clear() {
    let mut stack = slots_loading();
    assert!(stack.start_action(&fits(10, 40), &LOAD));

    press(&mut stack, Key::ArrowRight);
    press(&mut stack, Key::ArrowRight);
    let focused = stack.greyed_paint(SIZE);
    let vest = cell_of(&stack, "Vest");
    press(&mut stack, Key::ArrowRight);
    let moved_on = stack.greyed_paint(SIZE);

    assert!(vest.width > 1.0, "the vest's slot is focused: {vest:?}");
    assert_eq!(
        focused,
        [
            FillPaint {
                rect: inset(vest.rect, vest.width),
                clip: vest.clip
            },
            slot_fill(&stack, "Four (empty)"),
        ]
    );
    let four = cell_of(&stack, "Four (empty)");
    assert_eq!(
        moved_on,
        [
            slot_fill(&stack, "Vest"),
            FillPaint {
                rect: inset(four.rect, four.width),
                clip: four.clip
            }
        ],
        "the fill covers the vest whole once the focus moves to the empty slot"
    );
}
