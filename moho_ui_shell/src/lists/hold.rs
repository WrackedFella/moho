use super::grid;
use super::{
    Grab, GridPos, Held, Hit, ListId, Marker, MenuEvent, OpenLists, Place, Purpose, RowRef,
    list_by_id, top_item_at,
};

/// How far the pointer travels from a press, in logical points, before the press is a drag. It is
/// egui's own click distance, so the shell and egui widgets split click from drag alike.
const DRAG_DISTANCE: f32 = 6.0;

/// Whether `to` is `DRAG_DISTANCE` or more from `from`.
pub(crate) fn moved_far(from: [f32; 2], to: [f32; 2]) -> bool {
    let (across, down) = (to[0] - from[0], to[1] - from[1]);
    across * across + down * down >= DRAG_DISTANCE * DRAG_DISTANCE
}

impl<A> OpenLists<A> {
    /// Whether a left press on an item is pending: neither dragged nor released yet.
    pub(crate) fn is_pressing(&self) -> bool {
        self.grab.is_some() && self.held.is_none()
    }

    /// Holds row `row` of list `list` to move it, with the place marker on its top-left cell;
    /// nothing happens when the list or row is not there.
    pub(super) fn hold_to_move(&mut self, list: ListId, row: usize) {
        let Some((_, found)) = list_by_id(&self.data.lists, list) else {
            return;
        };
        let Some(item) = found.rows.get(row) else {
            return;
        };
        if let Some(cell) = &item.cell {
            self.marker = Marker::on(cell.at);
        }
        self.held = Some(Held {
            list,
            row,
            purpose: Purpose::Move,
        });
    }

    /// Turns the pending grab into a drag once `point` is `DRAG_DISTANCE` or more from the press.
    /// Does nothing with a row already held or no press pending.
    pub(super) fn promote_grab(&mut self, point: [f32; 2]) {
        if self.held.is_none()
            && let Some(grab) = self.grab
            && moved_far(grab.point, point)
        {
            self.hold_to_move(grab.list, grab.row);
        }
    }

    /// The size in cells of the item being held to move, 1 by 1 when it has no cell.
    pub(super) fn held_size(&self) -> (u32, u32) {
        self.held
            .as_ref()
            .and_then(|held| {
                let (_, list) = list_by_id(&self.data.lists, held.list)?;
                list.rows.get(held.row)?.cell.as_ref().map(grid::size_of)
            })
            .unwrap_or((1, 1))
    }

    /// Whether an item is held to move, not for an action.
    pub(super) fn holding_to_move(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| matches!(held.purpose, Purpose::Move))
    }

    /// The row of the focused grid the held item is over, the one to outline and to name in the
    /// move: the top item covering the marker's aim, except the held one. Worked out on each ask,
    /// so an item the game removed is no longer the target.
    pub(super) fn target_row(&self) -> Option<usize> {
        if !self.holding_to_move() {
            return None;
        }
        let held = self.held.as_ref()?;
        let list = self.data.lists.get(self.focus)?;
        if !list.layout.is_grid() {
            return None;
        }
        self.seen_item_at(
            self.focus,
            self.marker.aim,
            (held.list == list.id).then_some(held.row),
        )
    }

    /// The row of grid `index` on top at cell `aim`, leaving out row `except`, when it is in view:
    /// an item scrolled out of view is not outlined, so it is not named either.
    pub(super) fn seen_item_at(
        &self,
        index: usize,
        aim: GridPos,
        except: Option<usize>,
    ) -> Option<usize> {
        let row = top_item_at(self.data.lists.get(index)?, aim, except)?;
        let columns = self.columns(self.size.get());
        let band = self.grid_band(index, &columns);
        self.grid_rows_in_view(index, band, &columns)
            .contains(&row)
            .then_some(row)
    }

    /// Whether an action waits for its second item.
    pub(crate) fn is_picking(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| matches!(held.purpose, Purpose::Action { .. }))
    }

    /// Whether a row is held.
    pub(crate) fn is_holding(&self) -> bool {
        self.held.is_some()
    }

    /// Lets go of the held row; a target pick focuses its source row again.
    pub(crate) fn release(&mut self) {
        self.grab = None;
        if let Some(held) = self.held.take()
            && matches!(held.purpose, Purpose::Action { .. })
            && let Some((index, _)) = list_by_id(&self.data.lists, held.list)
        {
            self.set_focus(index, held.row);
        }
    }
}

impl<A: Clone> OpenLists<A> {
    /// A left press at `point`, and the events it makes in order.
    ///
    /// With nothing held, a press on an item selects and focuses it and starts a pending grab,
    /// which `hover` or the release turns into a drag; a press on the empty space of a list
    /// clears the selection, and one outside every list changes nothing. Either of those two ends
    /// with a `PressedEmpty` naming the list, or none; so does a press on a list's empty space
    /// during a target pick, which keeps waiting. A press with a row held places it on the list
    /// column under the point, and keeps the selection.
    ///
    /// A `double` press on a row selects it, lets go of any hold and picks that row's first
    /// action.
    pub(crate) fn click(
        &mut self,
        point: [f32; 2],
        size: [f32; 2],
        double: bool,
    ) -> Vec<MenuEvent<A>> {
        if self.on_pin(point) {
            return Vec::new();
        }
        self.grab = None;
        if self.actions.is_some() {
            let at = self.action_at(point, size);
            if let (Some(at), Some(open)) = (at, &mut self.actions) {
                open.focus = at;
                return self.pick_action().into_iter().collect();
            }
            self.actions = None;
            return Vec::new();
        }
        let Some(hit) = self.hit(point, size) else {
            return vec![MenuEvent::PressedEmpty { list: None }];
        };
        if double && let Some(row) = hit.row {
            self.held = None;
            let mut events = self.focus_and_select(hit.list, row);
            self.open_actions();
            events.extend(self.pick_action());
            return events;
        }
        let empty = MenuEvent::PressedEmpty {
            list: Some(self.data.lists[hit.list].id),
        };
        if let Some(held) = &self.held {
            let picking = matches!(held.purpose, Purpose::Action { .. });
            let placed = self.press_on(hit.list, hit.row, Self::place_of(&hit, None), hit.at);
            let waiting = picking && hit.row.is_none();
            return placed.into_iter().chain(waiting.then_some(empty)).collect();
        }
        let Some(row) = hit.row else {
            return self.select(None).into_iter().chain([empty]).collect();
        };
        self.set_focus(hit.list, row);
        let origin = self.data.lists[hit.list].rows[row]
            .cell
            .as_ref()
            .map(|cell| cell.at);
        self.grab = Some(Grab {
            list: self.data.lists[hit.list].id,
            row,
            at: hit.at,
            offset: match (hit.at, origin) {
                (Some(at), Some(origin)) => at.back_by(origin),
                _ => GridPos { column: 0, row: 0 },
            },
            point,
        });
        self.select(Some((hit.list, row))).into_iter().collect()
    }

    /// Focuses and selects the item under `point` as a plain press would, leaving no press
    /// pending. `None`, with nothing changed, when a plain press there would not select an item: a
    /// pinned tooltip, an open action list, a held row, empty space or nothing is under it.
    pub(crate) fn select_under(
        &mut self,
        point: [f32; 2],
        size: [f32; 2],
    ) -> Option<Vec<MenuEvent<A>>> {
        if self.on_pin(point) || self.actions.is_some() || self.held.is_some() {
            return None;
        }
        let hit = self.hit(point, size)?;
        let row = hit.row?;
        self.grab = None;
        Some(self.focus_and_select(hit.list, row))
    }

    /// Focuses `row` of `list` and selects it, reporting the change.
    fn focus_and_select(&mut self, list: usize, row: usize) -> Vec<MenuEvent<A>> {
        self.set_focus(list, row);
        self.select(Some((list, row))).into_iter().collect()
    }

    /// The left button let go at `point`. After a press on an item, a release `DRAG_DISTANCE` or
    /// more from it with no drag begun starts the drag there. A release of a drag on another
    /// row, cell or list places the row there as a click would, keeping the cell it was grabbed
    /// by on a grid; a release on the pressed spot or outside every list lets go. Without a press
    /// on an item it does nothing.
    pub(crate) fn left_release(&mut self, point: [f32; 2], size: [f32; 2]) -> Option<MenuEvent<A>> {
        let grab = self.grab?;
        if self.actions.is_some() {
            self.grab = None;
            return None;
        }
        self.promote_grab(point);
        self.grab = None;
        if !self.holding_to_move() {
            return None;
        }
        let hit = if self.on_pin(point) {
            None
        } else {
            self.hit(point, size)
        };
        let Some(hit) = hit else {
            self.release();
            return None;
        };
        let on_the_pressed_spot = self.data.lists[hit.list].id == grab.list
            && hit.row == Some(grab.row)
            && hit.at == grab.at;
        if on_the_pressed_spot {
            self.release();
            return None;
        }
        if self.data.lists[hit.list].layout.is_slots() && hit.slot.is_none() {
            self.release();
            return None;
        }
        self.press_on(
            hit.list,
            hit.row,
            Self::place_of(&hit, Some(grab.offset)),
            hit.at,
        )
    }

    /// Where a press on `hit` puts a held item: the cell under it, less `offset` columns and
    /// rows, or the slot under it.
    fn place_of(hit: &Hit, offset: Option<GridPos>) -> Option<Place> {
        hit.at
            .map(|at| Place::Cell(offset.map_or(at, |offset| at.back_by(offset))))
            .or(hit.slot.map(|(_, id)| Place::Slot(id)))
    }

    /// Enter or a click on list `index`, over `row` if any and, on a grid, the cell `aim` pointed
    /// at, with the held item's corner going to `at`: picks `row` up with nothing held, lets go
    /// on the held row's own list or cell, and otherwise asks to move the held row here, naming
    /// the item it lands on: on a grid the top one covering `aim`, else the one in `row`; never
    /// the held item.
    pub(super) fn press_on(
        &mut self,
        index: usize,
        row: Option<usize>,
        at: Option<Place>,
        aim: Option<GridPos>,
    ) -> Option<MenuEvent<A>> {
        let id = self.data.lists.get(index)?.id;
        let Some(held) = self.held.take() else {
            let row = row?;
            let list = &self.data.lists[index];
            if list.layout.is_grid() && list.rows.get(row)?.cell.is_none() {
                return None;
            }
            self.hold_to_move(id, row);
            return None;
        };
        if matches!(held.purpose, Purpose::Action { .. }) && row.is_none() {
            self.held = Some(held);
            return None;
        }
        if let Purpose::Action { action, .. } = held.purpose {
            let row = row?;
            if (held.list, held.row) == (id, row) {
                return None;
            }
            let (_, from) = list_by_id(&self.data.lists, held.list)?;
            let item = from.rows.get(held.row)?.item.clone();
            let target = RowRef {
                item: self.data.lists[index].rows[row].item.clone(),
                list: id,
            };
            return Some(MenuEvent::ActionPicked {
                action,
                item,
                list: held.list,
                target: Some(target),
            });
        }
        let layout = &self.data.lists[index].layout;
        let placed = layout.is_grid() || layout.is_slots();
        let target = if placed {
            let Some(target) = at else {
                self.held = Some(held);
                return None;
            };
            Some(target)
        } else {
            None
        };
        let (_, from) = list_by_id(&self.data.lists, held.list)?;
        let moved = from.rows.get(held.row)?;
        let own = if layout.is_slots() {
            moved.slot.map(Place::Slot)
        } else {
            moved.cell.as_ref().map(|cell| Place::Cell(cell.at))
        };
        if held.list == id && (!placed || own == target) {
            return None;
        }
        let list = &self.data.lists[index];
        let except = (held.list == id).then_some(held.row);
        let onto = if layout.is_grid() {
            aim.and_then(|aim| self.seen_item_at(index, aim, except))
        } else {
            row.filter(|&row| Some(row) != except)
        };
        Some(MenuEvent::MoveRequested {
            item: moved.item.clone(),
            from: held.list,
            to: id,
            at: target,
            onto: onto.map(|row| list.rows[row].item.clone()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moho_input::bindings::Input;
    use moho_input::key::Key;
    use proptest::prelude::{prop_assert_eq, proptest};

    use super::super::fixtures::{
        CELL, COLOR, FOCUS, LOAD, LOAD_LABEL, Moved, PICKING_LOAD_FROM_MAGAZINE, SIZE, TOP, UNLOAD,
        acting, action_picked, backpack, bandage, box_of, boxes, caption_part,
        captioned_gear_stack, carried, cell_of, cleared, corner_text, drag, drag_in, dropped, find,
        focused, focused_cells, focused_labels, gcell, gear_parts, gear_stack, gear_stack_with,
        grid_list, hold, in_slot, is_shown, list, lists_of, load, magazine, marked, marked_cells,
        marker, marker_box, moves, on_grid, over, over_cell, over_in, over_slot, placements,
        placing_stack, pos, press, pressed_empty, presses, quiet, rb_stack, rect, rig, row, row_y,
        rows_named, selected, slot_part, slots_list, stack_of, unload, with_back, with_corners,
        y_of,
    };
    use super::super::{
        CellPaint, Corners, ItemList, ItemLists, ListId, ListRow, PanelPart, Pin, SlotId,
    };
    use crate::menu::MenuStack;
    use crate::text::Anchor;

    const WIDE: [f32; 2] = [1600.0, 720.0];

    const INVENTORY_LEFT: f32 = 32.0;
    const CRATE_LEFT: f32 = 480.0;
    const SLOTS_LEFT: f32 = 928.0;

    const GEAR_GRID_LEFT: f32 = 344.0;

    /// A point over the medkit of the gear screen's inventory grid.
    fn over_medkit() -> [f32; 2] {
        over_cell(GEAR_GRID_LEFT, CELL, 4, 0)
    }

    /// A 4-wide grid (list 1, left edge 352) holding the medkit, beside a rows list (2, left 736).
    fn grid_and_slots() -> MenuStack<u32> {
        stack_of(vec![
            grid_list(1, "Pack", 4, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
            list(2, "Slots", vec![row("Mag", None, None, 2)]),
        ])
    }

    /// One 8-wide grid (list 1, left edge 448) of mixed sizes:
    ///
    /// ```text
    ///   col  0 1 2 3 4 5 6
    ///  row 0 A A . B . D D
    ///  row 1 A A . C
    ///  row 2 . . . C
    ///  row 3 E E E C
    /// ```
    fn mixed_grid() -> MenuStack<u32> {
        stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![
                on_grid("A", 1, gcell(0, 0, 2, 2)),
                on_grid("B", 2, gcell(3, 0, 1, 1)),
                on_grid("C", 3, gcell(3, 1, 1, 3)),
                on_grid("D", 4, gcell(5, 0, 2, 1)),
                on_grid("E", 5, gcell(0, 3, 3, 1)),
            ],
        )])
    }

    /// A grid 3 wide (list 1, left edge 376) with the medkit at 0,0 and a bandage at 2,0, beside
    /// a rows list.
    fn holding_stack() -> MenuStack<u32> {
        stack_of(vec![
            grid_list(
                1,
                "Pack",
                3,
                vec![
                    on_grid("Medkit", 1, gcell(0, 0, 1, 1)),
                    on_grid("Bandage", 2, gcell(2, 0, 1, 1)),
                ],
            ),
            list(2, "Slots", vec![row("Row", None, None, 3)]),
        ])
    }

    #[test]
    fn pick_up_then_place_by_key_or_click_requests_a_move_and_changes_no_rows() {
        let data = lists_of(vec![
            list(
                5,
                "Carried",
                vec![
                    row("Bandage", Some(3), None, 10),
                    row("Rounds", Some(60), None, 11),
                ],
            ),
            list(6, "Container", vec![row("Rifle", Some(1), None, 20)]),
        ]);
        let mut stack = MenuStack::new();
        stack.push_lists(data.clone());

        stack.on_key(Input::Key(Key::Enter), true, true);
        stack.on_key(Input::Key(Key::Enter), false, false);
        let repeat_and_release = (moves(&mut stack), marked(&stack));
        press(&mut stack, Key::Enter);
        let picked = (moves(&mut stack), marked(&stack), stack.texts(SIZE));
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);
        let placed = (moves(&mut stack), marked(&stack));
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);
        let placed_back = (moves(&mut stack), marked(&stack));
        stack.click([640.0, row_y(0)], SIZE, false);
        stack.click([5.0, 5.0], SIZE, false);
        stack.click(over(0, 2, 5), SIZE, false);
        let misses = (moves(&mut stack), marked(&stack));
        stack.click(over(0, 2, 1), SIZE, false);
        let pressed = (moves(&mut stack), marked(&stack));
        let nudged_over = [over(0, 2, 1)[0] + 10.0, over(0, 2, 1)[1]];
        stack.hover(nudged_over, SIZE);
        let dragged_up = (moves(&mut stack), marked(&stack));
        stack.left_release(over(1, 2, 5), SIZE);
        let dragged_down_to_the_empty_space = (moves(&mut stack), marked(&stack));
        drag(&mut stack, over(1, 2, 0), over(0, 2, 0));
        let dragged_across_rows = (moves(&mut stack), marked(&stack));

        assert_eq!(repeat_and_release, (vec![], vec![]));
        assert_eq!(picked.0, []);
        assert_eq!(picked.1, ["» Bandage"], "the held row's label has a prefix");
        assert_eq!(
            find(&picked.2, "» Bandage").anchor,
            Anchor::Left,
            "the held label stays a left-aligned label"
        );
        assert!(is_shown(&picked.2, "3"), "the count is still drawn");
        assert_eq!(placed, (vec![(10, ListId(5), ListId(6))], vec![]));
        assert_eq!(placed_back, (vec![(20, ListId(6), ListId(5))], vec![]));
        assert_eq!(misses, (vec![], vec![]));
        assert_eq!(pressed, (vec![], vec![]), "a press alone picks nothing up");
        assert_eq!(dragged_up, (vec![], vec!["» Rounds".to_owned()]));
        assert_eq!(
            dragged_down_to_the_empty_space,
            (vec![(11, ListId(5), ListId(6))], vec![])
        );
        assert_eq!(
            dragged_across_rows,
            (vec![(20, ListId(6), ListId(5))], vec![])
        );
        assert_eq!(stack.top_lists(), Some(&data), "the shell moves no row");
    }

    #[test]
    fn a_held_row_stays_held_while_focus_moves() {
        let mut stack = stack_of(vec![list(0, "A", rows_named("a", 3, 10))]);

        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowDown);
        let texts = stack.texts(SIZE);

        assert_eq!(marked(&stack), ["» a00"]);
        assert_eq!(find(&texts, "» a00").color, COLOR);
        assert_eq!(focused(&texts), ["a01"]);
    }

    #[test]
    fn placing_on_its_own_list_escape_or_right_click_releases_the_hold_and_requests_nothing() {
        let mut stack = MenuStack::new();
        stack.push_lists(with_back(
            vec![
                list(1, "A", rows_named("a", 3, 10)),
                list(2, "B", rows_named("b", 2, 20)),
            ],
            99,
        ));
        let mut after = Vec::new();
        let mut held_then = |stack: &mut MenuStack<u32>, release: &dyn Fn(&mut MenuStack<u32>)| {
            press(stack, Key::Enter);
            let was_held = marked(stack).len();
            release(stack);
            after.push((was_held, marked(stack), stack.take_events()));
        };

        held_then(&mut stack, &|s| press(s, Key::Enter));
        held_then(&mut stack, &|s| press(s, Key::Escape));
        held_then(&mut stack, &|s| s.right_click(over(1, 2, 0), SIZE));
        held_then(&mut stack, &|s| s.right_click([5.0, 5.0], SIZE));
        held_then(&mut stack, &|s| s.click(over(0, 2, 2), SIZE, false));
        held_then(&mut stack, &|s| s.click(over(0, 2, 7), SIZE, false));
        let nothing_held = (stack.take_events(), marked(&stack));
        stack.right_click(over(0, 2, 0), SIZE);
        let right_click_with_nothing_held = (stack.take_events(), marked(&stack));
        press(&mut stack, Key::Escape);
        let escape_with_nothing_held = stack.take_events();

        for (case, (was_held, still_marked, events)) in after.iter().enumerate() {
            assert_eq!(*was_held, 1, "case {case} held a row");
            assert_eq!(*still_marked, Vec::<String>::new(), "case {case}");
            assert!(
                matches!(
                    &events[..],
                    [
                        MenuEvent::CarryChanged { carried: Some(_) },
                        MenuEvent::CarryChanged { carried: None }
                    ]
                ),
                "case {case} requests nothing: the game hears only of the carry and its end, got \
                 {events:?}"
            );
        }
        assert_eq!(nothing_held, (vec![], vec![]));
        assert_eq!(right_click_with_nothing_held, (vec![], vec![]));
        assert_eq!(escape_with_nothing_held, [MenuEvent::Chosen(99)]);
    }

    #[test]
    fn a_held_row_can_be_placed_on_an_empty_list() {
        let mut stack = stack_of(vec![
            list(1, "Pack", rows_named("a", 2, 10)),
            list(2, "Ground", Vec::new()),
        ]);

        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);
        let by_key = (moves(&mut stack), marked(&stack));
        drag(&mut stack, over(0, 2, 0), over(1, 2, 0));
        let by_drag = (moves(&mut stack), marked(&stack));

        assert_eq!(by_key, (vec![(11, ListId(1), ListId(2))], vec![]));
        assert_eq!(by_drag, (vec![(10, ListId(1), ListId(2))], vec![]));
    }

    #[test]
    fn three_lists_lay_out_left_to_right_and_moves_name_source_and_destination() {
        let mut stack = stack_of(vec![
            list(7, "Rig", vec![row("Magazine", Some(2), None, 1)]),
            list(4, "Backpack", vec![row("Bandage", Some(3), None, 2)]),
            list(9, "Body", vec![row("Pistol", Some(1), None, 3)]),
        ]);

        let texts = stack.texts(SIZE);
        presses(&mut stack, Key::ArrowRight, 2);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);
        drag(&mut stack, over(2, 3, 0), over(0, 3, 0));
        let requested = moves(&mut stack);

        for (title, label, count, left) in [
            ("Rig", "Magazine", "2", 96.0),
            ("Backpack", "Bandage", "3", 480.0),
            ("Body", "Pistol", "1", 864.0),
        ] {
            let centre = left + 160.0;
            assert_eq!(find(&texts, title).anchor, Anchor::Center, "{title}");
            assert_eq!(
                SIZE[0] / 2.0 + find(&texts, title).offset[0],
                centre,
                "{title}"
            );
            assert_eq!(find(&texts, label).offset[0], left, "{label}");
            assert_eq!(
                find(&texts, count).offset[0],
                left + 320.0 - SIZE[0],
                "{count}"
            );
        }
        assert_eq!(
            requested,
            [(3, ListId(9), ListId(4)), (3, ListId(9), ListId(7))]
        );
    }

    #[test]
    fn with_four_lists_every_ordered_pair_is_one_pick_and_one_place() {
        let lists = || -> Vec<ItemList<u32>> {
            (0..4)
                .map(|i| {
                    list(
                        40 + i,
                        &format!("List {i}"),
                        vec![row(&format!("row {i}"), None, None, i + 1)],
                    )
                })
                .collect()
        };
        let pairs: Vec<(usize, usize)> = (0..4)
            .flat_map(|from| (0..4).map(move |to| (from, to)))
            .filter(|(from, to)| from != to)
            .collect();
        let expected: Vec<Moved> = pairs
            .iter()
            .map(|&(from, to)| {
                (
                    from as u32 + 1,
                    ListId(40 + from as u32),
                    ListId(40 + to as u32),
                )
            })
            .collect();
        let mut by_key = stack_of(lists());
        let mut by_click = stack_of(lists());

        let mut at = 0;
        for &(from, to) in &pairs {
            presses(&mut by_key, Key::ArrowRight, (from + 4 - at) % 4);
            press(&mut by_key, Key::Enter);
            presses(&mut by_key, Key::ArrowRight, (to + 4 - from) % 4);
            press(&mut by_key, Key::Enter);
            at = to;
            drag_in(
                &mut by_click,
                WIDE,
                over_in(WIDE[0], from, 4, 0),
                over_in(WIDE[0], to, 4, 0),
            );
        }

        assert_eq!(pairs.len(), 12);
        assert_eq!(moves(&mut by_key), expected);
        assert_eq!(moves(&mut by_click), expected);
        assert_eq!(marked(&by_key), Vec::<String>::new());
    }

    #[test]
    fn scroll_moves_the_focused_list_and_keeps_the_remainder() {
        let mut stack = stack_of(vec![
            list(1, "A", rows_named("R", 40, 100)),
            list(2, "B", rows_named("S", 40, 200)),
        ]);

        stack.scroll(0.5, [0.0, 0.0], SIZE);
        let half = stack.texts(SIZE);
        stack.scroll(0.5, [0.0, 0.0], SIZE);
        let whole = stack.texts(SIZE);
        press(&mut stack, Key::ArrowRight);
        stack.scroll(3.0, [0.0, 0.0], SIZE);
        let second_list = stack.texts(SIZE);
        stack.scroll(-100.0, [0.0, 0.0], SIZE);
        let back_to_top = stack.texts(SIZE);
        stack.scroll(1000.0, [0.0, 0.0], SIZE);
        let at_the_end = stack.texts(SIZE);

        assert_eq!(y_of(find(&half, "R00")), row_y(0));
        assert!(!is_shown(&whole, "R00"));
        assert_eq!(y_of(find(&whole, "R01")), row_y(0));
        assert_eq!(y_of(find(&whole, "S00")), row_y(0), "the other list stays");
        assert_eq!(y_of(find(&second_list, "S03")), row_y(0));
        assert_eq!(y_of(find(&second_list, "R01")), row_y(0));
        assert_eq!(y_of(find(&back_to_top, "S00")), row_y(0));
        assert_eq!(y_of(find(&at_the_end, "S21")), row_y(0));
        assert!(!is_shown(&at_the_end, "S20"));
        assert_eq!(y_of(find(&at_the_end, "S39")), 648.0);
    }

    #[test]
    fn placing_a_held_item_reports_its_list_and_cell() {
        let medkit = over_cell(INVENTORY_LEFT, CELL, 4, 0);
        let targets = [
            (
                "an empty cell of the crate grid",
                over_cell(CRATE_LEFT, CELL, 3, 0),
                (ListId(20), Some(Place::Cell(pos(3, 0)))),
            ),
            (
                "the spare row of the crate grid",
                over_cell(CRATE_LEFT, CELL, 5, 1),
                (ListId(20), Some(Place::Cell(pos(5, 1)))),
            ),
            (
                "another cell of the inventory grid",
                over_cell(INVENTORY_LEFT, CELL, 6, 1),
                (ListId(10), Some(Place::Cell(pos(6, 1)))),
            ),
            (
                "the magazine slot list",
                [SLOTS_LEFT + 160.0, row_y(0)],
                (ListId(30), None),
            ),
        ];

        for (name, target, (to, at)) in targets {
            let mut by_click = placing_stack();
            hold(&mut by_click, medkit);
            by_click.click(target, SIZE, false);
            let mut by_enter = placing_stack();
            hold(&mut by_enter, medkit);
            by_enter.hover(target, SIZE);
            press(&mut by_enter, Key::Enter);

            for (how, stack) in [("click", &mut by_click), ("Enter", &mut by_enter)] {
                assert_eq!(
                    placements(stack),
                    [(2, ListId(10), to, at)],
                    "placing on {name} by {how}"
                );
                assert_eq!(marked_cells(stack), Vec::<String>::new(), "{name} by {how}");
            }
        }
    }

    #[test]
    fn placing_over_another_item_is_reported() {
        let mut stack = placing_stack();
        let before = stack.top_lists().cloned();

        hold(&mut stack, over_cell(INVENTORY_LEFT, CELL, 4, 0));
        let held = marked_cells(&stack);
        stack.click(over_cell(INVENTORY_LEFT, CELL, 1, 0), SIZE, false);
        let on_the_rifle = placements(&mut stack);
        hold(&mut stack, over_cell(INVENTORY_LEFT, CELL, 4, 0));
        stack.click(over_cell(CRATE_LEFT, CELL, 0, 0), SIZE, false);
        let on_the_bandage = placements(&mut stack);

        assert_eq!(held, ["» Medkit"], "the medkit is picked up");
        assert_eq!(
            on_the_rifle,
            [(2, ListId(10), ListId(10), Some(Place::Cell(pos(1, 0))))]
        );
        assert_eq!(
            on_the_bandage,
            [(2, ListId(10), ListId(20), Some(Place::Cell(pos(0, 0))))]
        );
        assert_eq!(
            stack.top_lists().cloned(),
            before,
            "the shell moves nothing"
        );
    }

    #[test]
    fn placing_on_its_own_cell_lets_go_and_sends_nothing() {
        let mut stack = placing_stack();

        hold(&mut stack, over_cell(INVENTORY_LEFT, CELL, 4, 0));
        let held = marked_cells(&stack);
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        let medkit = (placements(&mut stack), marked_cells(&stack));
        hold(&mut stack, over_cell(INVENTORY_LEFT, CELL, 0, 0));
        stack.hover(over_cell(INVENTORY_LEFT, CELL, 0, 0), SIZE);
        press(&mut stack, Key::Enter);
        let rifle = (placements(&mut stack), marked_cells(&stack));

        assert_eq!(held, ["» Medkit"]);
        assert_eq!(medkit, (vec![], vec![]));
        assert_eq!(
            rifle,
            (vec![], vec![]),
            "Enter at the marker on its own cell"
        );
    }

    #[test]
    fn arrows_move_focus_to_the_nearest_item_in_that_direction() {
        let mut stack = mixed_grid();
        let mut visited = vec![focused_cells(&stack)];

        for key in [
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowUp,
            Key::ArrowRight,
            Key::ArrowRight,
            Key::ArrowDown,
        ] {
            press(&mut stack, key);
            visited.push(focused_cells(&stack));
        }

        assert_eq!(
            visited,
            [["A"], ["B"], ["C"], ["E"], ["A"], ["B"], ["D"], ["C"]]
        );
    }

    #[test]
    fn while_holding_arrows_step_the_marker_one_cell_over_empty_cells_and_the_spare_row() {
        let mut stack = holding_stack();
        let marker_at = |stack: &MenuStack<u32>| marker(stack).map(|marker| marker.rect);
        let cell_at = |column, row| Some(box_of(376.0, CELL, &gcell(column, row, 1, 1)));

        press(&mut stack, Key::Enter);
        let mut steps = vec![marker_at(&stack)];
        for key in [
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowLeft,
            Key::ArrowUp,
            Key::ArrowUp,
        ] {
            press(&mut stack, key);
            steps.push(marker_at(&stack));
        }
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);

        assert_eq!(
            steps,
            [
                cell_at(0, 0),
                cell_at(1, 0),
                cell_at(1, 1),
                cell_at(1, 1),
                cell_at(2, 1),
                cell_at(1, 1),
                cell_at(1, 0),
                cell_at(1, 0),
            ],
            "one cell a press, down to the spare row and no further"
        );
        assert_eq!(
            placements(&mut stack),
            [(1, ListId(1), ListId(1), Some(Place::Cell(pos(2, 0))))],
            "Enter places at the marker"
        );
    }

    #[test]
    fn the_place_marker_shows_the_held_items_size() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![on_grid("Rifle", 1, gcell(0, 0, 3, 2))],
        )]);

        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);

        assert_eq!(
            marker(&stack),
            Some(CellPaint {
                rect: box_of(448.0, CELL, &gcell(1, 0, 3, 2)),
                clip: rect([448.0, TOP], [832.0, TOP + 3.0 * CELL]),
                color: FOCUS,
                text_color: FOCUS,
                width: 2.0,
                label: None,
                corners: Corners::default(),
                overlay: None,
            })
        );
        assert_eq!(marked_cells(&stack), ["» Rifle"]);
    }

    #[test]
    fn the_place_marker_carries_no_corners() {
        let corners = Corners {
            bottom_right: corner_text("x14", [255, 255, 255, 255]),
            ..Corners::default()
        };
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![with_corners(
                on_grid("Rifle", 1, gcell(0, 0, 3, 2)),
                corners.clone(),
            )],
        )]);

        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);

        assert_eq!(
            marker(&stack).map(|marker| marker.corners),
            Some(Corners::default())
        );
        assert_eq!(
            cell_of(&stack, "» Rifle").corners,
            corners,
            "the held item keeps its own corners"
        );
    }

    #[test]
    fn a_click_on_an_empty_cell_with_nothing_held_does_nothing() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![
                on_grid("A", 1, gcell(0, 0, 1, 1)),
                on_grid("B", 2, gcell(2, 0, 1, 1)),
            ],
        )]);

        stack.hover(over_cell(448.0, CELL, 2, 0), SIZE);
        let on_b = (focused_cells(&stack), stack.cells(SIZE));
        stack.hover(over_cell(448.0, CELL, 5, 0), SIZE);
        let hovered_empty = (focused_cells(&stack), stack.cells(SIZE));
        stack.click(over_cell(448.0, CELL, 5, 0), SIZE, false);
        stack.click(over_cell(448.0, CELL, 5, 1), SIZE, false);
        let clicked_empty = (focused_cells(&stack), stack.cells(SIZE));

        assert_eq!(on_b.0, ["B"], "hovering an item focuses it");
        assert_eq!(on_b.1.len(), 2);
        assert_eq!(
            hovered_empty, on_b,
            "hovering an empty cell keeps the focus"
        );
        assert_eq!(clicked_empty, on_b, "a click there picks nothing up");
        assert_eq!(
            stack.take_events(),
            [pressed_empty(Some(1)), pressed_empty(Some(1))]
        );
    }

    #[test]
    fn moving_between_a_grid_and_a_rows_list_reports_a_cell_only_for_the_grid() {
        let slot = [736.0 + 160.0, row_y(0)];
        let mut to_rows = grid_and_slots();
        hold(&mut to_rows, over_cell(352.0, CELL, 0, 0));
        to_rows.click(slot, SIZE, false);
        let to_rows_by_click = placements(&mut to_rows);
        let mut to_rows_by_key = grid_and_slots();
        press(&mut to_rows_by_key, Key::Enter);
        to_rows_by_key.hover(slot, SIZE);
        press(&mut to_rows_by_key, Key::Enter);
        let mut from_rows = grid_and_slots();
        hold(&mut from_rows, slot);
        from_rows.click(over_cell(352.0, CELL, 2, 1), SIZE, false);
        let from_rows_by_click = placements(&mut from_rows);
        let mut from_rows_by_key = grid_and_slots();
        press(&mut from_rows_by_key, Key::ArrowRight);
        press(&mut from_rows_by_key, Key::Enter);
        press(&mut from_rows_by_key, Key::ArrowLeft);
        press(&mut from_rows_by_key, Key::ArrowDown);
        press(&mut from_rows_by_key, Key::Enter);

        let to_rows_expected = [(1, ListId(1), ListId(2), None)];
        assert_eq!(to_rows_by_click, to_rows_expected);
        assert_eq!(placements(&mut to_rows_by_key), to_rows_expected);
        assert_eq!(
            from_rows_by_click,
            [(2, ListId(2), ListId(1), Some(Place::Cell(pos(2, 1))))]
        );
        assert_eq!(
            placements(&mut from_rows_by_key),
            [(2, ListId(2), ListId(1), Some(Place::Cell(pos(0, 1))))],
            "entering the grid puts the marker on its item, and Down steps it to the spare row"
        );
    }

    #[test]
    fn a_grid_of_width_zero_places_on_its_own_spare_row_in_column_zero() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            0,
            vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))],
        )]);

        hold(&mut stack, over_cell(616.0, CELL, 0, 0));
        stack.click(over_cell(616.0, CELL, 0, 1), SIZE, false);

        assert_eq!(
            placements(&mut stack),
            [(1, ListId(1), ListId(1), Some(Place::Cell(pos(0, 1))))]
        );
    }

    /// Two 4-wide grids, 48 points a cell, left edges 416 and 672: the first holds the medkit at
    /// 0,0 and a box at 2,1 (three rows with the spare), the second `second`.
    fn two_grids(second: Vec<ListRow<u32>>) -> MenuStack<u32> {
        stack_of(vec![
            grid_list(
                1,
                "Pack",
                4,
                vec![
                    on_grid("Medkit", 1, gcell(0, 0, 1, 1)),
                    on_grid("Box", 2, gcell(2, 1, 1, 1)),
                ],
            ),
            grid_list(2, "Crate", 4, second),
        ])
    }

    #[test]
    fn the_marker_stops_at_the_top_and_the_spare_row_and_left_of_column_0_enters_the_next_list() {
        let mut stack = two_grids(vec![on_grid("X", 3, gcell(1, 1, 1, 1))]);
        let at = |left, column, row| Some(box_of(left, CELL, &gcell(column, row, 1, 1)));

        press(&mut stack, Key::Enter);
        presses(&mut stack, Key::ArrowUp, 2);
        let top = marker_box(&stack);
        presses(&mut stack, Key::ArrowDown, 5);
        let bottom = marker_box(&stack);
        press(&mut stack, Key::ArrowLeft);
        let entered = marker_box(&stack);

        assert_eq!(top, at(416.0, 0, 0));
        assert_eq!(bottom, at(416.0, 0, 2), "the spare row is the last");
        assert_eq!(entered, None, "X is outlined instead of a marker");
        assert_eq!(focused_cells(&stack), ["X"]);
    }

    #[test]
    fn entering_an_empty_grid_while_holding_puts_the_marker_on_its_first_cell() {
        let mut stack = two_grids(Vec::new());

        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        let marker_cell = marker_box(&stack);
        press(&mut stack, Key::Enter);

        assert_eq!(marker_cell, Some(box_of(672.0, CELL, &gcell(0, 0, 1, 1))));
        assert_eq!(
            placements(&mut stack),
            [(1, ListId(1), ListId(2), Some(Place::Cell(pos(0, 0))))]
        );
    }

    #[test]
    fn letting_go_of_a_held_grid_item_removes_the_place_marker() {
        let build = || {
            stack_of(vec![grid_list(
                1,
                "Pack",
                4,
                vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))],
            )])
        };
        let mut by_escape = build();
        let mut by_right_click = build();
        let mut by_own_cell = build();
        for stack in [&mut by_escape, &mut by_right_click, &mut by_own_cell] {
            press(stack, Key::Enter);
        }
        let held = marker(&by_escape).is_some();

        press(&mut by_escape, Key::Escape);
        by_right_click.right_click(over_cell(544.0, CELL, 3, 1), SIZE);
        by_own_cell.click(over_cell(544.0, CELL, 0, 0), SIZE, false);

        assert!(held, "the marker shows while held");
        for (how, stack) in [
            ("Escape", &mut by_escape),
            ("right click", &mut by_right_click),
            ("own cell", &mut by_own_cell),
        ] {
            assert_eq!(marker(stack), None, "after {how}");
            assert_eq!(marked_cells(stack), Vec::<String>::new(), "after {how}");
            assert_eq!(placements(stack), [], "after {how}");
        }
    }

    #[test]
    fn a_drag_places_the_item_where_the_button_is_let_go() {
        let medkit = over_cell(INVENTORY_LEFT, CELL, 4, 0);
        let targets = [
            (
                "an empty cell of the crate grid",
                over_cell(CRATE_LEFT, CELL, 3, 0),
                (ListId(20), Some(Place::Cell(pos(3, 0)))),
            ),
            (
                "another cell of the inventory grid",
                over_cell(INVENTORY_LEFT, CELL, 6, 1),
                (ListId(10), Some(Place::Cell(pos(6, 1)))),
            ),
            (
                "the magazine slot list",
                [SLOTS_LEFT + 160.0, row_y(0)],
                (ListId(30), None),
            ),
        ];

        for (name, target, (to, at)) in targets {
            let mut stack = placing_stack();
            stack.click(medkit, SIZE, false);
            stack.hover(target, SIZE);
            stack.left_release(target, SIZE);

            assert_eq!(
                placements(&mut stack),
                [(2, ListId(10), to, at)],
                "dragging onto {name}"
            );
            assert_eq!(marked_cells(&stack), Vec::<String>::new(), "{name}");
            assert_eq!(marked(&stack), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn a_drag_between_row_lists_requests_the_move() {
        let build = || {
            stack_of(vec![
                list(0, "Player", rows_named("p", 3, 10)),
                list(1, "Crate", rows_named("c", 2, 20)),
            ])
        };
        let mut over_a_row = build();
        let mut over_the_empty_part = build();

        over_a_row.click(over(0, 2, 1), SIZE, false);
        over_a_row.left_release(over(1, 2, 0), SIZE);
        over_the_empty_part.click(over(0, 2, 1), SIZE, false);
        over_the_empty_part.left_release(over(1, 2, 5), SIZE);

        for (how, stack) in [
            ("a row", &mut over_a_row),
            ("the empty part", &mut over_the_empty_part),
        ] {
            assert_eq!(moves(stack), [(11, ListId(0), ListId(1))], "over {how}");
            assert_eq!(marked(stack), Vec::<String>::new(), "over {how}");
        }
    }

    #[test]
    fn a_drag_keeps_the_cell_the_item_was_grabbed_by() {
        let inventory = |column, row| over_cell(INVENTORY_LEFT, CELL, column, row);
        let drag = |grabbed: [f32; 2], released: [f32; 2]| {
            let mut stack = placing_stack();
            stack.click(grabbed, SIZE, false);
            stack.left_release(released, SIZE);
            placements(&mut stack)
        };
        let mut tall = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![on_grid("Crate", 1, gcell(0, 0, 2, 3))],
        )]);
        tall.click(over_cell(448.0, CELL, 1, 2), SIZE, false);
        tall.left_release(over_cell(448.0, CELL, 5, 3), SIZE);

        let by_the_third_cell = drag(inventory(2, 0), inventory(4, 1));
        let into_the_crate = drag(inventory(2, 0), over_cell(CRATE_LEFT, CELL, 5, 1));
        let past_the_left_edge = drag(inventory(2, 0), inventory(1, 1));
        let by_a_tall_items_cell = placements(&mut tall);

        assert_eq!(
            by_the_third_cell,
            [(1, ListId(10), ListId(10), Some(Place::Cell(pos(2, 1))))],
            "the rifle's third cell is under the pointer"
        );
        assert_eq!(
            into_the_crate,
            [(1, ListId(10), ListId(20), Some(Place::Cell(pos(3, 1))))]
        );
        assert_eq!(
            past_the_left_edge,
            [(1, ListId(10), ListId(10), Some(Place::Cell(pos(0, 1))))],
            "the corner stops at column 0"
        );
        assert_eq!(
            by_a_tall_items_cell,
            [(1, ListId(1), ListId(1), Some(Place::Cell(pos(4, 1))))],
            "the offset is kept in both directions"
        );
    }

    #[test]
    fn the_place_marker_follows_a_drag_with_the_grab_offset() {
        let mut stack = placing_stack();
        stack.click(over_cell(INVENTORY_LEFT, CELL, 2, 0), SIZE, false);

        stack.hover(over_cell(CRATE_LEFT, CELL, 5, 1), SIZE);
        let following = marker_box(&stack);
        stack.hover(over_cell(CRATE_LEFT, CELL, 1, 0), SIZE);
        let at_the_edge = marker_box(&stack);

        assert_eq!(
            following,
            Some(box_of(CRATE_LEFT, CELL, &gcell(3, 1, 4, 1))),
            "the rifle's size, its third cell under the pointer"
        );
        assert_eq!(
            at_the_edge,
            Some(box_of(CRATE_LEFT, CELL, &gcell(0, 0, 4, 1))),
            "the marker's corner stops at column 0"
        );
    }

    #[test]
    fn a_release_on_the_pressed_item_holds_nothing_and_a_click_places_a_key_held_row() {
        let mut grid = placing_stack();
        let mut rows = stack_of(vec![
            list(0, "Player", rows_named("p", 3, 10)),
            list(1, "Crate", rows_named("c", 2, 20)),
        ]);
        let third_cell = over_cell(INVENTORY_LEFT, CELL, 2, 0);

        grid.click(third_cell, SIZE, false);
        grid.left_release(third_cell, SIZE);
        let after_the_click = (quiet(grid.take_events()), marked_cells(&grid));
        hold(&mut grid, third_cell);
        grid.hover(over_cell(CRATE_LEFT, CELL, 5, 1), SIZE);
        let marker_on_hover = marker_box(&grid);
        grid.click(over_cell(CRATE_LEFT, CELL, 5, 1), SIZE, false);
        hold(&mut rows, over(0, 2, 0));
        rows.click(over(1, 2, 0), SIZE, false);

        assert_eq!(
            after_the_click,
            (vec![], vec![]),
            "a press and release on the item is a click: nothing is held"
        );
        assert_eq!(
            marker_on_hover,
            Some(box_of(CRATE_LEFT, CELL, &gcell(5, 1, 4, 1))),
            "a click, not a drag, puts the clicked cell at the corner"
        );
        assert_eq!(
            placements(&mut grid),
            [(1, ListId(10), ListId(20), Some(Place::Cell(pos(5, 1))))],
            "the click that follows places with no grab offset"
        );
        assert_eq!(moves(&mut rows), [(10, ListId(0), ListId(1))]);
    }

    #[test]
    fn a_release_outside_every_list_lets_go_and_sends_nothing() {
        let mut stack = placing_stack();
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);

        stack.left_release([5.0, 5.0], SIZE);
        let after = (
            quiet(stack.take_events()),
            marked_cells(&stack),
            marker_box(&stack),
        );
        stack.click(over_cell(CRATE_LEFT, CELL, 3, 0), SIZE, false);

        assert_eq!(after, (vec![], vec![], None));
        assert_eq!(
            (quiet(stack.take_events()), marked_cells(&stack)),
            (vec![], vec![]),
            "nothing is held to place"
        );
    }

    #[test]
    fn a_drag_onto_a_covered_cell_is_reported() {
        let mut onto_the_rifle = placing_stack();
        let mut onto_the_bandage = placing_stack();
        let before = onto_the_rifle.top_lists().cloned();

        onto_the_rifle.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        onto_the_rifle.left_release(over_cell(INVENTORY_LEFT, CELL, 1, 0), SIZE);
        onto_the_bandage.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        onto_the_bandage.left_release(over_cell(CRATE_LEFT, CELL, 0, 0), SIZE);

        assert_eq!(
            placements(&mut onto_the_rifle),
            [(2, ListId(10), ListId(10), Some(Place::Cell(pos(1, 0))))]
        );
        assert_eq!(
            placements(&mut onto_the_bandage),
            [(2, ListId(10), ListId(20), Some(Place::Cell(pos(0, 0))))]
        );
        assert_eq!(onto_the_rifle.top_lists().cloned(), before, "nothing moved");
    }

    #[test]
    fn a_double_click_picks_the_items_first_action_and_leaves_nothing_held() {
        let at = over(0, 2, 0);
        let mut by_itself = stack_of(vec![
            rig(vec![magazine(vec![unload(), load()]), bandage()]),
            backpack(),
        ]);
        let mut by_target = rb_stack();

        by_itself.click(at, SIZE, false);
        by_itself.click(at, SIZE, true);
        by_target.click(at, SIZE, false);
        by_target.click(at, SIZE, true);
        let picking = (by_target.take_events(), marked(&by_target));
        by_target.click(over(1, 2, 0), SIZE, false);

        assert_eq!(
            (by_itself.take_events(), marked(&by_itself)),
            (
                vec![selected(10, 7), action_picked(UNLOAD, 10, 7, None)],
                vec![]
            ),
            "the row is selected once, then an action that needs nothing is sent at once"
        );
        assert_eq!(
            picking,
            (
                vec![selected(10, 7)],
                vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()]
            ),
            "an action that needs a row starts the pick"
        );
        assert_eq!(
            by_target.take_events(),
            [action_picked(LOAD, 10, 7, Some((20, 8)))],
            "picking the target selects nothing"
        );
    }

    #[test]
    fn a_double_click_on_an_item_without_actions_sends_nothing_and_holds_nothing() {
        let at = over(0, 2, 1);
        let mut after_a_press = rb_stack();
        let mut on_its_own = rb_stack();

        after_a_press.click(at, SIZE, false);
        after_a_press.click(at, SIZE, true);
        on_its_own.click(at, SIZE, true);

        for (how, stack) in [
            ("after a press", &mut after_a_press),
            ("on its own", &mut on_its_own),
        ] {
            assert_eq!(
                stack.take_events(),
                [selected(11, 7)],
                "double click {how} only selects the row"
            );
            assert_eq!(marked(stack), Vec::<String>::new(), "double click {how}");
        }
    }

    #[test]
    fn a_release_with_nothing_grabbed_does_nothing() {
        let mut stack = placing_stack();

        stack.left_release(over_cell(CRATE_LEFT, CELL, 3, 0), SIZE);
        let idle = (stack.take_events(), marked_cells(&stack));
        press(&mut stack, Key::Enter);
        stack.left_release(over_cell(CRATE_LEFT, CELL, 3, 0), SIZE);
        let held_by_key = (stack.take_events(), marked_cells(&stack));

        assert_eq!(idle, (vec![], vec![]));
        assert_eq!(
            held_by_key,
            (vec![carried(1, 10)], vec!["» Rifle".to_owned()]),
            "a hold made with the keyboard is not a drag: only its start is told"
        );
    }

    #[test]
    fn set_lists_dropping_the_held_item_ends_the_grab() {
        let lists = |with_medkit: bool| {
            let mut inventory = vec![on_grid("Rifle", 1, gcell(0, 0, 4, 1))];
            if with_medkit {
                inventory.push(on_grid("Medkit", 2, gcell(4, 0, 1, 1)));
            }
            lists_of(vec![
                grid_list(10, "Inventory", 8, inventory),
                grid_list(20, "Crate", 8, vec![on_grid("Gauze", 5, gcell(2, 0, 1, 1))]),
            ])
        };
        let mut kept = MenuStack::new();
        kept.push_lists(lists(true));
        let mut dropped = MenuStack::new();
        dropped.push_lists(lists(true));
        // Two 8-wide grids lay out with their left edges at 224 and 672.
        for stack in [&mut kept, &mut dropped] {
            stack.click(over_cell(224.0, CELL, 4, 0), SIZE, false);
            stack.hover(over_cell(224.0, CELL, 7, 0), SIZE);
        }

        kept.set_lists(lists(true));
        dropped.set_lists(lists(false));
        kept.left_release(over_cell(672.0, CELL, 3, 0), SIZE);
        dropped.left_release(over_cell(224.0, CELL, 1, 0), SIZE);

        assert_eq!(
            placements(&mut kept),
            [(2, ListId(10), ListId(20), Some(Place::Cell(pos(3, 0))))],
            "the grab survives new data that keeps the item"
        );
        assert_eq!(
            (quiet(dropped.take_events()), marked_cells(&dropped)),
            (vec![], vec![]),
            "a release after the item is gone picks nothing up"
        );
    }

    #[test]
    fn a_release_while_the_action_list_is_open_does_nothing() {
        let mut stack = rb_stack();
        stack.hover(over(0, 2, 0), SIZE);
        stack.open_focused_actions();
        let opened = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        stack.left_release(over(1, 2, 0), SIZE);

        assert!(opened, "the action list opened");
        assert_eq!(stack.take_events(), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
        assert!(
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            "the release leaves the action list open"
        );
    }

    /// The `placing_stack` lists with the inventory's rows in the order and number given.
    fn placing_lists(inventory: Vec<ListRow<u32>>) -> ItemLists<u32> {
        lists_of(vec![
            grid_list(10, "Inventory", 8, inventory),
            grid_list(
                20,
                "Crate",
                8,
                vec![on_grid("Bandage", 3, gcell(0, 0, 1, 1))],
            ),
            list(30, "Slots", vec![row("Mag", None, None, 4)]),
        ])
    }

    #[test]
    fn a_click_outside_every_list_ends_the_grab_so_its_release_keeps_the_hold() {
        let mut stack = placing_stack();

        stack.click(over_cell(INVENTORY_LEFT, CELL, 0, 0), SIZE, false);
        stack.hover(over_cell(INVENTORY_LEFT, CELL, 2, 0), SIZE);
        let dragging = marked_cells(&stack);
        stack.click([5.0, 5.0], SIZE, false);
        stack.left_release([5.0, 5.0], SIZE);

        assert_eq!(
            dragging,
            ["» Rifle"],
            "the pointer moving away starts the drag"
        );
        assert_eq!(marked_cells(&stack), ["» Rifle"], "the hold is kept");
        assert_eq!(quiet(stack.take_events()), []);
    }

    #[test]
    fn a_keyboard_hold_after_the_grab_ended_is_not_a_drag() {
        let mut stack = placing_stack();
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);

        stack.set_lists(placing_lists(vec![on_grid("Rifle", 1, gcell(0, 0, 4, 1))]));
        press(&mut stack, Key::Enter);
        let held = marked_cells(&stack);
        stack.left_release(over_cell(CRATE_LEFT, CELL, 3, 0), SIZE);

        assert_eq!(held, ["» Rifle"], "Enter picked up the rifle");
        assert_eq!(quiet(stack.take_events()), [], "the release moves nothing");
        assert_eq!(marked_cells(&stack), ["» Rifle"], "the hold stays");
    }

    #[test]
    fn reordering_rows_mid_drag_keeps_the_grab_on_the_pressed_item() {
        let mut stack = placing_stack();
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        stack.hover(over_cell(CRATE_LEFT, CELL, 4, 0), SIZE);

        stack.set_lists(placing_lists(vec![
            on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
            on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
        ]));
        let held = marked_cells(&stack);
        stack.left_release(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE);

        assert_eq!(held, ["» Medkit"], "the drag follows the pressed item");
        assert_eq!(quiet(stack.take_events()), []);
        assert_eq!(
            marked_cells(&stack),
            Vec::<String>::new(),
            "a release on the pressed item lets go"
        );
    }

    /// A 4-wide grid (left edge 352, right edge 544) with a wide item that runs to 640, beside a
    /// rows list whose column starts at 608.
    fn overhanging_grid() -> MenuStack<u32> {
        stack_of(vec![
            grid_list(1, "Pack", 4, vec![on_grid("Big", 1, gcell(3, 0, 3, 2))]),
            list(2, "Slots", rows_named("s", 3, 10)),
        ])
    }

    #[test]
    fn an_item_past_its_grids_width_does_not_take_hits_from_the_next_lists_column() {
        let mut over_the_column = overhanging_grid();
        let mut in_the_gap = overhanging_grid();
        let second_row = [620.0, row_y(1)];

        over_the_column.hover(second_row, SIZE);
        let hovered = focused_labels(&over_the_column);
        over_the_column.click(second_row, SIZE, false);
        in_the_gap.click([560.0, row_y(1)], SIZE, false);

        assert_eq!(hovered, "s01", "the rows list's column wins where it is");
        assert_eq!(over_the_column.take_events(), [selected(11, 2)]);
        assert_eq!(
            in_the_gap.take_events(),
            [selected(1, 1)],
            "the overhang still hits where no list's column is"
        );
    }

    #[test]
    fn set_lists_moving_the_focused_cell_far_away_brings_it_into_view() {
        let moved = |row: u16| {
            let mut rows: Vec<_> = (1..40u16)
                .map(|i| on_grid(&format!("r{i:02}"), u32::from(i) + 1, gcell(0, i, 1, 1)))
                .collect();
            rows.insert(0, on_grid("r00", 1, gcell(0, row, 1, 1)));
            lists_of(vec![grid_list(1, "Pack", 1, rows)])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(moved(0));
        let _ = stack.cells(SIZE);

        stack.set_lists(moved(30));

        let focused = cell_of(&stack, "r00");
        assert_eq!(focused.color, FOCUS);
        assert!(
            focused.rect.min[1] >= TOP && focused.rect.max[1] <= 664.0,
            "the focused item is in view: {:?}",
            focused.rect
        );
    }

    #[test]
    fn rows_at_the_largest_index_neither_overflow_nor_wrap_the_marker() {
        let last = u16::MAX;
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![on_grid("Far", 1, gcell(0, last, 1, 1))],
        )]);

        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::ArrowUp);
        press(&mut stack, Key::ArrowDown);
        let marker = marker(&stack).expect("the item is held");
        press(&mut stack, Key::Enter);

        assert!(
            marker.rect.min[1] >= TOP && marker.rect.max[1] <= 664.0,
            "the marker stays on row 65535 and in view: {:?}",
            marker.rect
        );
        assert_eq!(placements(&mut stack), [], "its own cell");
    }

    #[test]
    fn set_lists_clamps_the_marker_to_a_grid_taller_than_the_largest_index() {
        let grid = |row| {
            lists_of(vec![grid_list(
                1,
                "Pack",
                4,
                vec![on_grid("Far", 1, gcell(0, row, 1, 1))],
            )])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(grid(u16::MAX));
        press(&mut stack, Key::Enter);

        stack.set_lists(grid(u16::MAX));

        assert!(marker(&stack).is_some(), "still held");
        press(&mut stack, Key::Enter);
        assert_eq!(
            placements(&mut stack),
            [],
            "the marker is still on the item's own cell, not wrapped to row 0"
        );
    }

    #[test]
    fn a_hidden_grid_row_with_actions_opens_no_actions_and_sends_nothing() {
        let hidden = acting(row("Hidden", None, None, 9), vec![unload()]);
        let mut stack = stack_of(vec![grid_list(1, "Pack", 4, vec![hidden])]);
        let at = over_cell(544.0, CELL, 0, 0);

        stack.open_focused_actions();
        let after_the_call = is_shown(&stack.texts(SIZE), "Unload");
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::Enter);
        stack.right_click(at, SIZE);
        stack.click(at, SIZE, false);
        let after_all = is_shown(&stack.texts(SIZE), "Unload");

        assert!(
            !after_the_call,
            "opening the actions does nothing on a row the grid hides"
        );
        assert!(!after_all);
        assert_eq!(stack.cells(SIZE), []);
        assert_eq!(stack.take_events(), [pressed_empty(Some(1))]);
    }

    #[test]
    fn each_slot_draws_at_its_place_and_size_at_the_screen_pitch() {
        let panel = |id: u32| {
            slots_list(
                id,
                "Gear",
                vec![
                    slot_part(1, (0, 0), (1, 2), "A"),
                    slot_part(2, (1, 0), (2, 2), "B"),
                    slot_part(3, (3, 1), (1, 1), "C"),
                ],
                vec![],
            )
        };
        let alone = stack_of(vec![panel(1)]);
        let beside_grids = stack_of(vec![
            panel(1),
            grid_list(2, "One", 8, vec![]),
            grid_list(3, "Two", 8, vec![]),
            grid_list(4, "Three", 8, vec![]),
        ]);
        let expected = |left: f32, pitch: f32| {
            vec![
                ("A".to_owned(), box_of(left, pitch, &gcell(0, 0, 1, 2))),
                ("B".to_owned(), box_of(left, pitch, &gcell(1, 0, 2, 2))),
                ("C".to_owned(), box_of(left, pitch, &gcell(3, 1, 1, 1))),
            ]
        };

        // Four cells across at 48 points, centred: left edge 544.
        assert_eq!(boxes(&alone, SIZE), expected(544.0, 48.0), "alone");
        // 28 columns share 1088 points: 38 each, and the panel is 152 wide at the left edge 12.
        assert_eq!(
            boxes(&beside_grids, SIZE),
            expected(12.0, 38.0),
            "the panel's columns join the grids' in the pitch"
        );
    }

    #[test]
    fn placing_on_a_slot_requests_a_move_to_that_slot() {
        let target = over_slot(0, 1);
        let mut by_click = gear_stack();
        hold(&mut by_click, over_medkit());
        by_click.click(target, SIZE, false);
        let mut by_enter = gear_stack();
        hold(&mut by_enter, over_medkit());
        by_enter.hover(target, SIZE);
        press(&mut by_enter, Key::Enter);

        for (how, stack) in [("click", &mut by_click), ("Enter", &mut by_enter)] {
            assert_eq!(
                placements(stack),
                [(2, ListId(10), ListId(40), Some(Place::Slot(SlotId(2))))],
                "placing on the empty slot by {how}"
            );
            assert_eq!(marked_cells(stack), Vec::<String>::new(), "by {how}");
        }
    }

    #[test]
    fn dragging_onto_a_slot_requests_a_move_to_that_slot() {
        let target = over_slot(0, 1);
        let mut stack = gear_stack();

        stack.click(over_medkit(), SIZE, false);
        stack.hover(target, SIZE);
        stack.left_release(target, SIZE);

        assert_eq!(
            placements(&mut stack),
            [(2, ListId(10), ListId(40), Some(Place::Slot(SlotId(2))))]
        );
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
    }

    #[test]
    fn placing_on_an_occupied_slot_requests_the_same_move() {
        let target = over_slot(1, 1);
        let mut by_click = gear_stack();
        hold(&mut by_click, over_medkit());
        by_click.click(target, SIZE, false);
        let mut by_enter = gear_stack();
        hold(&mut by_enter, over_medkit());
        by_enter.hover(target, SIZE);
        press(&mut by_enter, Key::Enter);

        for (how, stack) in [("click", &mut by_click), ("Enter", &mut by_enter)] {
            assert_eq!(
                placements(stack),
                [(2, ListId(10), ListId(40), Some(Place::Slot(SlotId(3))))],
                "placing on the vest's slot by {how}"
            );
            assert_eq!(marked_cells(stack), Vec::<String>::new(), "by {how}");
        }
    }

    #[test]
    fn placing_a_slotted_item_on_a_grid_requests_a_move_to_the_cell() {
        let target = over_cell(GEAR_GRID_LEFT, CELL, 6, 1);
        let mut by_click = gear_stack();
        hold(&mut by_click, over_slot(1, 1));
        let held = marked_cells(&by_click);
        by_click.click(target, SIZE, false);
        let mut by_enter = gear_stack();
        hold(&mut by_enter, over_slot(1, 1));
        by_enter.hover(target, SIZE);
        press(&mut by_enter, Key::Enter);

        assert_eq!(held, ["» Vest"], "the vest is picked up from its slot");
        for (how, stack) in [("click", &mut by_click), ("Enter", &mut by_enter)] {
            assert_eq!(
                placements(stack),
                [(10, ListId(40), ListId(10), Some(Place::Cell(pos(6, 1))))],
                "placing on the grid by {how}"
            );
            assert_eq!(marked_cells(stack), Vec::<String>::new(), "by {how}");
        }
    }

    #[test]
    fn holding_then_arrows_and_enter_place_on_an_empty_slot() {
        let mut stack = gear_stack();

        hold(&mut stack, over_medkit());
        presses(&mut stack, Key::ArrowRight, 4);
        let entered = (focused_cells(&stack), marker(&stack));
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::ArrowLeft);
        let on_the_empty_slot = (focused_cells(&stack), marker(&stack));
        press(&mut stack, Key::Enter);

        assert_eq!(
            entered,
            (vec!["Helmet (empty)".to_owned()], None),
            "the held item enters the panel on its focused slot, which is empty, with no marker"
        );
        assert_eq!(
            on_the_empty_slot,
            (vec!["Long gun 1 (empty)".to_owned()], None)
        );
        assert_eq!(
            placements(&mut stack),
            [(2, ListId(10), ListId(40), Some(Place::Slot(SlotId(2))))]
        );
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
    }

    #[test]
    fn placing_on_its_own_slot_lets_go_and_sends_nothing() {
        let mut by_click = gear_stack();
        let mut by_enter = gear_stack();

        hold(&mut by_click, over_slot(1, 1));
        let held = marked_cells(&by_click);
        by_click.click(over_slot(1, 1), SIZE, false);
        hold(&mut by_enter, over_slot(1, 1));
        by_enter.hover(over_slot(1, 1), SIZE);
        press(&mut by_enter, Key::Enter);

        assert_eq!(held, ["» Vest"]);
        for (how, stack) in [("click", &mut by_click), ("Enter", &mut by_enter)] {
            assert_eq!(placements(stack), [], "by {how}");
            assert_eq!(marked_cells(stack), Vec::<String>::new(), "by {how}");
        }
    }

    #[test]
    fn moving_between_two_slots_of_one_panel_names_the_target_slot() {
        let mut stack = gear_stack();

        hold(&mut stack, over_slot(1, 1));
        stack.click(over_slot(2, 1), SIZE, false);

        assert_eq!(
            placements(&mut stack),
            [(10, ListId(40), ListId(40), Some(Place::Slot(SlotId(4))))]
        );
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
    }

    #[test]
    fn a_click_on_a_gap_keeps_the_hold_and_a_drag_released_there_lets_go() {
        // The corners of the cross are gaps.
        let mut clicked = gear_stack();
        let mut dragged = gear_stack();

        hold(&mut clicked, over_medkit());
        let held = marked_cells(&clicked);
        clicked.click(over_slot(0, 0), SIZE, false);
        let after_click = (placements(&mut clicked), marked_cells(&clicked));
        dragged.click(over_medkit(), SIZE, false);
        dragged.hover(over_slot(2, 2), SIZE);
        dragged.left_release(over_slot(2, 2), SIZE);
        let after_drag = (placements(&mut dragged), marked_cells(&dragged));

        assert_eq!(held, ["» Medkit"]);
        assert_eq!(
            after_click,
            (vec![], vec!["» Medkit".to_owned()]),
            "a click over a gap keeps the hold"
        );
        assert_eq!(after_drag, (vec![], vec![]), "a drag let go over a gap");
    }

    #[test]
    fn enter_on_an_empty_slot_with_nothing_held_sends_nothing_and_holds_nothing() {
        let mut stack = gear_stack();
        stack.hover(over_slot(1, 0), SIZE);
        let focused = focused_cells(&stack);

        press(&mut stack, Key::Enter);

        assert_eq!(focused, ["Helmet (empty)"]);
        assert_eq!(stack.take_events(), []);
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn dragging_from_one_slot_onto_another_names_the_target_slot() {
        let build = || gear_stack_with(vec![in_slot("Vest", 10, 3), in_slot("Carbine", 11, 2)]);
        let targets = [
            ("an empty slot", over_slot(1, 2), 5),
            ("a full slot", over_slot(0, 1), 2),
        ];

        for (name, target, slot) in targets {
            let mut stack = build();
            stack.click(over_slot(1, 1), SIZE, false);
            stack.hover(target, SIZE);
            stack.left_release(target, SIZE);

            assert_eq!(
                placements(&mut stack),
                [(10, ListId(40), ListId(40), Some(Place::Slot(SlotId(slot))))],
                "dragging onto {name}"
            );
            assert_eq!(marked_cells(&stack), Vec::<String>::new(), "{name}");
        }
    }

    #[test]
    fn dragging_from_a_grid_cell_over_a_slot_gap_lets_go_with_no_event() {
        let mut stack = gear_stack();

        stack.click(over_cell(GEAR_GRID_LEFT, CELL, 1, 0), SIZE, false);
        stack.hover(over_slot(0, 0), SIZE);
        let held = marked_cells(&stack);
        stack.left_release(over_slot(0, 0), SIZE);
        let after = (placements(&mut stack), marked_cells(&stack));
        stack.click(over_slot(0, 0), SIZE, false);
        stack.click(over_slot(1, 0), SIZE, false);
        let later = placements(&mut stack);

        assert_eq!(held, ["» Rifle"]);
        assert_eq!(after, (vec![], vec![]));
        assert_eq!(later, [], "nothing is held any more");
    }

    #[test]
    fn a_held_item_whose_slot_is_removed_by_set_lists_does_not_panic_and_placing_still_names_the_item()
     {
        let rows = || vec![in_slot("Vest", 10, 3), in_slot("Carbine", 11, 2)];
        let without_armor = || {
            let parts: Vec<PanelPart> = gear_parts()
                .into_iter()
                .filter(|part| !matches!(part, PanelPart::Slot(place) if place.id == SlotId(3)))
                .collect();
            lists_of(vec![
                grid_list(
                    10,
                    "Inventory",
                    8,
                    vec![
                        on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                        on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
                    ],
                ),
                slots_list(40, "Gear", parts, rows()),
            ])
        };
        let mut by_click = gear_stack_with(rows());
        let mut by_enter = gear_stack_with(rows());
        for stack in [&mut by_click, &mut by_enter] {
            hold(stack, over_slot(1, 1));
            stack.set_lists(without_armor());
        }

        by_click.click(over_slot(1, 0), SIZE, false);
        press(&mut by_enter, Key::Enter);

        let named = Some(Place::Slot(SlotId(1)));
        assert_eq!(
            placements(&mut by_click),
            [(10, ListId(40), ListId(40), named)],
            "the item is still named, and the target is the slot clicked"
        );
        // Armor's index now holds Long gun 2, so Enter places the vest there.
        assert_eq!(
            placements(&mut by_enter),
            [(10, ListId(40), ListId(40), Some(Place::Slot(SlotId(4))))],
            "Enter names the item and the slot the clamped focus is on"
        );
    }

    #[test]
    fn down_from_armor_passes_the_caption_to_mag_1() {
        // One cell across at 48 points, centred: left edge 616.
        let mut stack = stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                slot_part(3, (0, 0), (1, 1), "Armor (empty)"),
                caption_part("Magazines", (0, 1), (1, 1)),
                slot_part(6, (0, 2), (1, 1), "Mag 1 (empty)"),
            ],
            vec![],
        )]);
        let start = focused_cells(&stack);

        press(&mut stack, Key::ArrowDown);
        let after_down = focused_cells(&stack);
        stack.hover(over_cell(616.0, CELL, 0, 0), SIZE);
        let over_armor = focused_cells(&stack);
        stack.hover(over_cell(616.0, CELL, 0, 1), SIZE);
        let over_the_caption = focused_cells(&stack);
        stack.hover(over_cell(616.0, CELL, 0, 2), SIZE);
        let over_mag_1 = focused_cells(&stack);
        stack.hover(over_cell(616.0, CELL, 0, 1), SIZE);
        press(&mut stack, Key::ArrowUp);
        let after_up = focused_cells(&stack);

        assert_eq!(start, ["Armor (empty)"]);
        assert_eq!(after_down, ["Mag 1 (empty)"], "Down passes the caption");
        assert_eq!(over_armor, ["Armor (empty)"], "the hover reaches the slots");
        assert_eq!(
            over_the_caption,
            ["Armor (empty)"],
            "hovering the caption keeps the focus"
        );
        assert_eq!(over_mag_1, ["Mag 1 (empty)"]);
        assert_eq!(after_up, ["Armor (empty)"], "Up passes it back");
    }

    #[test]
    fn a_drag_released_over_a_caption_lets_go_and_sends_nothing() {
        let mut stack = captioned_gear_stack();

        stack.click(over_medkit(), SIZE, false);
        stack.hover(over_slot(0, 0), SIZE);
        let held = marked_cells(&stack);
        stack.left_release(over_slot(0, 0), SIZE);
        let after = (placements(&mut stack), marked_cells(&stack));

        assert_eq!(held, ["» Medkit"]);
        assert_eq!(
            after,
            (vec![], vec![]),
            "the drag is cancelled as over empty space"
        );
    }

    #[test]
    fn a_click_on_a_caption_while_holding_keeps_the_hold() {
        let mut stack = captioned_gear_stack();

        hold(&mut stack, over_medkit());
        stack.click(over_slot(0, 0), SIZE, false);
        let after = (placements(&mut stack), marked_cells(&stack));

        assert_eq!(
            after,
            (vec![], vec!["» Medkit".to_owned()]),
            "a caption is a gap: no move, and the item stays held"
        );
    }

    #[test]
    fn a_caption_drawn_over_a_slot_does_not_take_the_click_or_the_drag_release() {
        let covered = || {
            let mut parts = gear_parts();
            parts.push(caption_part("Armor notes", (1, 1), (1, 1)));
            stack_of(vec![
                grid_list(
                    10,
                    "Inventory",
                    8,
                    vec![
                        on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                        on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
                    ],
                ),
                slots_list(40, "Gear", parts, vec![in_slot("Vest", 10, 3)]),
            ])
        };
        let mut clicked = covered();
        let mut dragged = covered();
        let mut picked = covered();

        hold(&mut clicked, over_medkit());
        clicked.click(over_slot(1, 1), SIZE, false);
        dragged.click(over_medkit(), SIZE, false);
        dragged.hover(over_slot(1, 1), SIZE);
        dragged.left_release(over_slot(1, 1), SIZE);
        picked.click(over_slot(1, 1), SIZE, false);

        let to_armor = [(2, ListId(10), ListId(40), Some(Place::Slot(SlotId(3))))];
        assert_eq!(placements(&mut clicked), to_armor, "click");
        assert_eq!(placements(&mut dragged), to_armor, "drag release");
        assert_eq!(
            (picked.take_events(), marked_cells(&picked)),
            (vec![selected(10, 40)], vec![]),
            "a click selects the vest and picks nothing up"
        );
    }

    #[test]
    fn a_click_on_a_row_selects_it_draws_the_fill_and_holds_nothing() {
        let mut stack = rb_stack();
        let before = stack.selection_paint(SIZE);

        stack.click(over(0, 2, 1), SIZE, false);

        assert_eq!(before, None, "a screen opens with nothing selected");
        assert_eq!(stack.take_events(), [selected(11, 7)]);
        assert_eq!(
            stack.selection_paint(SIZE).map(|fill| fill.rect),
            Some(rect([288.0, 88.0], [608.0, 120.0])),
            "the row's band, list width by row height"
        );
        assert_eq!(marked(&stack), Vec::<String>::new(), "no row is held");
        assert_eq!(focused_labels(&stack), "Bandage,3", "the click focuses it");
    }

    #[test]
    fn a_click_on_another_lists_row_moves_the_selection_and_requests_no_move() {
        let mut stack = rb_stack();

        stack.click(over(0, 2, 1), SIZE, false);
        stack.click(over(1, 2, 0), SIZE, false);

        assert_eq!(stack.take_events(), [selected(11, 7), selected(20, 8)]);
        assert_eq!(
            stack.selection_paint(SIZE).map(|fill| fill.rect),
            Some(rect([672.0, 56.0], [992.0, 88.0])),
            "the fill follows to the second list's first row"
        );
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn clicking_the_selected_row_again_tells_the_game_nothing() {
        let mut stack = rb_stack();

        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);

        assert_eq!(
            stack.take_events(),
            [selected(11, 7)],
            "one event for the change, none for the second click"
        );
    }

    #[test]
    fn press_then_release_over_another_list_selects_then_requests_the_move() {
        let mut stack = rb_stack();

        stack.click(over(0, 2, 1), SIZE, false);
        stack.hover(over(1, 2, 0), SIZE);
        stack.left_release(over(1, 2, 0), SIZE);

        assert_eq!(
            stack.take_events(),
            [
                selected(11, 7),
                carried(11, 7),
                dropped(),
                MenuEvent::MoveRequested {
                    item: 11,
                    from: ListId(7),
                    to: ListId(8),
                    at: None,
                    onto: Some(20),
                }
            ]
        );
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn a_press_below_the_last_row_or_on_an_empty_grid_cell_or_slot_clears_the_selection() {
        let cases = [
            (
                "rows",
                rb_stack(),
                over(0, 2, 1),
                selected(11, 7),
                over(0, 2, 5),
            ),
            (
                "grid",
                placing_stack(),
                over_cell(INVENTORY_LEFT, CELL, 4, 0),
                selected(2, 10),
                over_cell(INVENTORY_LEFT, CELL, 6, 1),
            ),
            (
                "slots",
                gear_stack(),
                over_slot(1, 1),
                selected(10, 40),
                over_slot(1, 0),
            ),
        ];

        for (layout, mut stack, item, selects, empty) in cases {
            stack.click(item, SIZE, false);
            let selecting = stack.take_events();
            stack.left_release(item, SIZE);
            stack.click(empty, SIZE, false);
            let MenuEvent::SelectionChanged {
                selected: Some(selected_row),
            } = &selects
            else {
                unreachable!("every case selects a row")
            };
            let in_list = Some(selected_row.list);

            assert_eq!(
                selecting,
                std::slice::from_ref(&selects),
                "{layout}: the item is selected"
            );
            assert_eq!(
                stack.take_events(),
                [cleared(), MenuEvent::PressedEmpty { list: in_list }],
                "{layout}: empty space clears"
            );
            assert_eq!(stack.selection_paint(SIZE), None, "{layout}: no fill");
            assert_eq!(marked_cells(&stack), Vec::<String>::new(), "{layout}");
        }
    }

    #[test]
    fn a_press_in_the_title_band_a_column_gap_or_the_bottom_band_keeps_the_selection() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);
        stack.take_events();

        stack.click([300.0, 30.0], SIZE, false);
        stack.click([640.0, row_y(1)], SIZE, false);
        stack.click([300.0, 700.0], SIZE, false);

        assert_eq!(
            stack.take_events(),
            [
                pressed_empty(None),
                pressed_empty(None),
                pressed_empty(None)
            ],
            "the game is told only of the empty presses"
        );
        assert_eq!(stack.selection_paint(SIZE), fill, "the fill stays");
        assert!(fill.is_some(), "a row was selected to begin with");
    }

    #[test]
    fn a_click_selects_on_rows_grid_and_slots() {
        let layouts = [
            (
                "rows",
                rb_stack as fn() -> MenuStack<u32>,
                over(0, 2, 1),
                over(1, 2, 0),
                selected(11, 7),
            ),
            (
                "grid",
                placing_stack as fn() -> MenuStack<u32>,
                over_cell(INVENTORY_LEFT, CELL, 4, 0),
                over_cell(CRATE_LEFT, CELL, 3, 0),
                selected(2, 10),
            ),
            (
                "slots",
                gear_stack as fn() -> MenuStack<u32>,
                over_slot(1, 1),
                over_cell(GEAR_GRID_LEFT, CELL, 6, 1),
                selected(10, 40),
            ),
        ];

        for (layout, build, item, elsewhere, selects) in layouts {
            let mut clicked = build();
            clicked.click(item, SIZE, false);
            let mut dragged = build();
            drag(&mut dragged, item, elsewhere);
            let mut double_clicked = build();
            double_clicked.click(item, SIZE, true);

            assert_eq!(
                clicked.take_events(),
                std::slice::from_ref(&selects),
                "{layout}: click"
            );
            assert_eq!(
                dragged.take_events().first(),
                Some(&selects),
                "{layout}: drag"
            );
            assert_eq!(
                double_clicked.take_events().first(),
                Some(&selects),
                "{layout}: double click"
            );
        }
    }

    #[test]
    fn a_press_held_still_or_moved_under_6_points_is_a_click_and_6_or_more_starts_the_drag() {
        let press = [440.0, row_y(0)];
        let moved = |by: [f32; 2]| {
            let mut stack = rb_stack();
            stack.click(press, SIZE, false);
            stack.hover([press[0] + by[0], press[1] + by[1]], SIZE);
            marked(&stack)
        };

        let still = moved([0.0, 0.0]);
        let three_four_five = moved([3.0, 4.0]);
        let four_four = moved([4.0, 4.0]);
        let just_under = moved([5.9, 0.0]);
        let exactly_six = moved([6.0, 0.0]);
        let six_up = moved([0.0, -6.0]);
        let diagonal = moved([4.5, 4.5]);
        let far = moved([30.0, 0.0]);

        let none = Vec::<String>::new();
        assert_eq!(still, none);
        assert_eq!(three_four_five, none, "5 points");
        assert_eq!(four_four, none, "5.66 points: the distance is Euclidean");
        assert_eq!(just_under, none);
        for (name, drag) in [
            ("exactly 6", exactly_six),
            ("6 up", six_up),
            ("a diagonal of 6.4", diagonal),
            ("30", far),
        ] {
            assert_eq!(drag, ["» Magazine"], "{name} points start the drag");
        }
    }

    proptest! {
        #[test]
        fn the_drag_starts_exactly_when_the_pointer_is_6_points_from_the_press(
            near in 0.0f32..5.9,
            away in 6.0f32..40.0,
        ) {
            let press = [440.0, row_y(0)];
            let marks = |by: f32| {
                let mut stack = rb_stack();
                stack.click(press, SIZE, false);
                stack.hover([press[0] + by, press[1]], SIZE);
                marked(&stack)
            };

            prop_assert_eq!(marks(near), Vec::<String>::new());
            prop_assert_eq!(marks(away), vec!["» Magazine".to_owned()]);
        }
    }

    #[test]
    fn a_release_6_points_away_without_hover_drags() {
        let press = [440.0, row_y(0)];
        let mut far = rb_stack();
        let mut near = rb_stack();

        far.click(over(0, 2, 0), SIZE, false);
        far.left_release(over(1, 2, 0), SIZE);
        near.click(press, SIZE, false);
        near.left_release([press[0] + 5.0, press[1]], SIZE);

        assert_eq!(
            far.take_events(),
            [
                selected(10, 7),
                MenuEvent::MoveRequested {
                    item: 10,
                    from: ListId(7),
                    to: ListId(8),
                    at: None,
                    onto: Some(20),
                }
            ]
        );
        assert_eq!(
            (near.take_events(), marked(&near)),
            (vec![selected(10, 7)], vec![]),
            "under 6 points the release only ends the click"
        );
    }

    fn medkit_and_bandage_beside_a_crate(first: &[(&str, u32)]) -> ItemLists<u32> {
        lists_of(vec![
            list(
                1,
                "Pack",
                first
                    .iter()
                    .map(|&(label, item)| row(label, None, None, item))
                    .collect(),
            ),
            list(2, "Crate", vec![row("Stone", None, None, 20)]),
        ])
    }

    #[test]
    fn an_item_gone_under_a_pending_press_starts_no_drag_and_clears_the_selection_once() {
        let mut stack = MenuStack::new();
        stack.push_lists(medkit_and_bandage_beside_a_crate(&[
            ("Medkit", 10),
            ("Bandage", 11),
        ]));

        stack.click(over(0, 2, 0), SIZE, false);
        stack.set_lists(medkit_and_bandage_beside_a_crate(&[("Bandage", 11)]));
        stack.hover(over(1, 2, 0), SIZE);
        stack.left_release(over(1, 2, 0), SIZE);

        assert_eq!(stack.take_events(), [selected(10, 1), cleared()]);
        assert_eq!(marked(&stack), Vec::<String>::new());
        assert_eq!(stack.selection_paint(SIZE), None);
    }

    #[test]
    fn a_release_far_off_after_the_item_gone_under_a_pending_press_requests_nothing() {
        let mut stack = MenuStack::new();
        stack.push_lists(medkit_and_bandage_beside_a_crate(&[
            ("Medkit", 10),
            ("Bandage", 11),
        ]));

        stack.click(over(0, 2, 0), SIZE, false);
        stack.set_lists(medkit_and_bandage_beside_a_crate(&[("Bandage", 11)]));
        stack.left_release(over(1, 2, 0), SIZE);

        assert_eq!(stack.take_events(), [selected(10, 1), cleared()]);
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn a_pending_press_follows_its_item_to_another_index_of_its_own_list() {
        let mut stack = MenuStack::new();
        stack.push_lists(medkit_and_bandage_beside_a_crate(&[
            ("Medkit", 10),
            ("Bandage", 11),
        ]));

        stack.click(over(0, 2, 0), SIZE, false);
        stack.set_lists(medkit_and_bandage_beside_a_crate(&[
            ("Bandage", 11),
            ("Medkit", 10),
        ]));
        stack.left_release(over(1, 2, 0), SIZE);

        assert_eq!(
            stack.take_events(),
            [
                selected(10, 1),
                MenuEvent::MoveRequested {
                    item: 10,
                    from: ListId(1),
                    to: ListId(2),
                    at: None,
                    onto: Some(20),
                }
            ],
            "the medkit is dragged, not the bandage that now sits at its old index"
        );
    }

    #[test]
    fn escape_or_a_right_press_while_pressing_an_item_drops_the_grab_and_keeps_the_selection() {
        type Interrupt = fn(&mut MenuStack<u32>);
        let cases: [(&str, Interrupt); 2] = [
            ("Escape", |stack| press(stack, Key::Escape)),
            ("right press", |stack| {
                stack.right_click(over(0, 2, 0), SIZE);
            }),
        ];

        for (name, interrupt) in cases {
            let mut hovered = MenuStack::new();
            hovered.push_lists(medkit_and_bandage_beside_a_crate(&[("Medkit", 10)]));
            let mut released = MenuStack::new();
            released.push_lists(medkit_and_bandage_beside_a_crate(&[("Medkit", 10)]));

            hovered.click(over(0, 2, 0), SIZE, false);
            interrupt(&mut hovered);
            hovered.hover(over(1, 2, 0), SIZE);
            released.click(over(0, 2, 0), SIZE, false);
            interrupt(&mut released);
            released.left_release(over(1, 2, 0), SIZE);

            for (how, stack) in [("hover", &mut hovered), ("release", &mut released)] {
                assert_eq!(
                    stack.take_events(),
                    [selected(10, 1)],
                    "{name} then {how}: no move, selection kept"
                );
                assert_eq!(marked(stack), Vec::<String>::new(), "{name} then {how}");
                assert!(stack.selection_paint(SIZE).is_some(), "{name} then {how}");
            }
        }
    }

    #[test]
    fn a_drag_released_on_its_own_spot_lets_go_and_sends_nothing() {
        let medkit = over_cell(INVENTORY_LEFT, CELL, 4, 0);
        let mut grid = placing_stack();
        let mut rows = rb_stack();

        grid.click(medkit, SIZE, false);
        grid.hover(over_cell(INVENTORY_LEFT, CELL, 7, 0), SIZE);
        let grid_held = marked_cells(&grid);
        grid.hover(medkit, SIZE);
        grid.left_release(medkit, SIZE);
        rows.click(over(0, 2, 0), SIZE, false);
        rows.hover(over(0, 2, 1), SIZE);
        let rows_held = marked(&rows);
        rows.hover(over(0, 2, 0), SIZE);
        rows.left_release(over(0, 2, 0), SIZE);

        assert_eq!(grid_held, ["» Medkit"], "the drag began");
        assert_eq!(rows_held, ["» Magazine"], "the drag began");
        assert_eq!(
            grid.take_events(),
            [selected(2, 10), carried(2, 10), dropped()]
        );
        assert_eq!(
            rows.take_events(),
            [selected(10, 7), carried(10, 7), dropped()]
        );
        assert_eq!(marked_cells(&grid), Vec::<String>::new());
        assert_eq!(marked(&rows), Vec::<String>::new());
        assert_eq!(marker_box(&grid), None);
    }

    #[test]
    fn picking_an_another_row_target_keeps_the_selection() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);

        stack.right_click(over(0, 2, 0), SIZE);
        press(&mut stack, Key::Enter);
        stack.click(over(1, 2, 0), SIZE, false);

        assert_eq!(
            stack.take_events(),
            [selected(11, 7), action_picked(LOAD, 10, 7, Some((20, 8)))],
            "the target is the action's argument: selecting it would retarget the game"
        );
        assert_eq!(stack.selection_paint(SIZE), fill);
    }

    #[test]
    fn a_press_that_picks_from_or_closes_the_action_list_keeps_the_selection() {
        let mut picking = rb_stack();
        let mut closing = rb_stack();
        for stack in [&mut picking, &mut closing] {
            stack.click(over(0, 2, 1), SIZE, false);
            stack.left_release(over(0, 2, 1), SIZE);
            stack.take_events();
            stack.right_click(over(0, 2, 0), SIZE);
        }

        picking.click([172.0, row_y(1)], SIZE, false);
        closing.click(over(1, 2, 0), SIZE, false);

        assert_eq!(
            picking.take_events(),
            [action_picked(UNLOAD, 10, 7, None)],
            "picking an action selects nothing"
        );
        assert_eq!(
            closing.take_events(),
            [],
            "closing the list selects nothing"
        );
        for stack in [&picking, &closing] {
            assert_eq!(
                stack.selection_paint(SIZE).map(|fill| fill.rect),
                Some(rect([288.0, 88.0], [608.0, 120.0]))
            );
        }
    }

    #[test]
    fn a_click_placing_a_key_held_row_requests_the_move_and_keeps_the_selection() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);

        hold(&mut stack, over(0, 2, 0));
        stack.click(over(1, 2, 0), SIZE, false);

        assert_eq!(
            stack.take_events(),
            [
                selected(11, 7),
                carried(10, 7),
                dropped(),
                MenuEvent::MoveRequested {
                    item: 10,
                    from: ListId(7),
                    to: ListId(8),
                    at: None,
                    onto: Some(20),
                }
            ],
            "the press placed the row and selected nothing"
        );
        assert_eq!(stack.selection_paint(SIZE), fill);
    }

    #[test]
    fn a_press_in_the_title_band_a_column_gap_or_no_column_is_pressed_empty_in_no_list() {
        let mut stack = rb_stack();

        for point in [
            [300.0, 30.0],
            [640.0, row_y(1)],
            [100.0, row_y(1)],
            [300.0, 700.0],
        ] {
            stack.click(point, SIZE, false);
            let events = stack.take_events();

            assert_eq!(events, [pressed_empty(None)], "{point:?}");
        }
    }

    #[test]
    fn a_press_below_the_last_row_is_pressed_empty_in_that_list() {
        let mut stack = rb_stack();

        stack.click(over(0, 2, 5), SIZE, false);
        let first = stack.take_events();
        stack.click(over(1, 2, 5), SIZE, false);
        let second = stack.take_events();

        assert_eq!(first, [pressed_empty(Some(7))]);
        assert_eq!(second, [pressed_empty(Some(8))]);
    }

    #[test]
    fn a_press_on_a_row_grid_item_or_filled_slot_is_not_empty() {
        let cases = [
            (
                "rows",
                rb_stack(),
                over(0, 2, 1),
                selected(11, 7),
                over(0, 2, 5),
                7,
            ),
            (
                "one cell item",
                placing_stack(),
                over_cell(INVENTORY_LEFT, CELL, 4, 0),
                selected(2, 10),
                over_cell(INVENTORY_LEFT, CELL, 6, 1),
                10,
            ),
            (
                "tail of a wide item",
                placing_stack(),
                over_cell(INVENTORY_LEFT, CELL, 3, 0),
                selected(1, 10),
                over_cell(INVENTORY_LEFT, CELL, 6, 1),
                10,
            ),
            (
                "filled slot",
                gear_stack(),
                over_slot(1, 1),
                selected(10, 40),
                over_slot(1, 0),
                40,
            ),
        ];

        for (layout, mut stack, item, selects, empty, list) in cases {
            stack.click(item, SIZE, false);
            let pressed = stack.take_events();
            stack.left_release(item, SIZE);
            stack.click(item, SIZE, true);
            let doubled = stack.take_events();
            stack.click(empty, SIZE, false);
            let control = stack.take_events();

            assert_eq!(pressed, [selects], "{layout}: the press selects only");
            assert!(
                !doubled
                    .iter()
                    .any(|event| matches!(event, MenuEvent::PressedEmpty { .. })),
                "{layout}: a double press on the item: {doubled:?}"
            );
            assert_eq!(
                control,
                [cleared(), pressed_empty(Some(list))],
                "{layout}: the empty space beside it is empty"
            );
        }
    }

    #[test]
    fn a_press_on_the_painted_pin_is_not_empty() {
        let measure = |text: &str, _: f32| text.chars().count() as f32 * 10.0;
        let pinned = || {
            let mut stack = rb_stack();
            stack.pin_tooltip(Pin {
                at: RowRef {
                    item: 10,
                    list: ListId(7),
                },
                caption: None,
                tooltip: "x".repeat(40).as_str().into(),
            });
            stack
        };
        let mut stack = pinned();
        let panel = stack.tooltips(SIZE, &measure)[0].panel;
        let on_pin = [
            (panel.min[0] + panel.max[0]) / 2.0,
            (panel.min[1] + panel.max[1]) / 2.0,
        ];
        let mut control = rb_stack();

        control.click(on_pin, SIZE, false);
        let without_the_pin = control.take_events();
        stack.click(on_pin, SIZE, false);
        let on_the_pin = stack.take_events();
        stack.click([100.0, row_y(1)], SIZE, false);
        let beside_it = stack.take_events();

        assert_ne!(without_the_pin, [], "the point is over a list or empty");
        assert_eq!(on_the_pin, [], "the pin takes the press");
        assert_eq!(beside_it, [pressed_empty(None)], "off the pin it is empty");
    }

    #[test]
    fn a_press_on_or_outside_an_open_action_list_is_not_empty() {
        let opened = || {
            let mut stack = rb_stack();
            stack.right_click(over(0, 2, 0), SIZE);
            stack.take_events();
            stack
        };
        let mut picking = opened();
        let mut closing = opened();
        let mut closing_outside_lists = opened();

        picking.click([172.0, row_y(1)], SIZE, false);
        closing.click(over(1, 2, 5), SIZE, false);
        closing_outside_lists.click([100.0, 30.0], SIZE, false);
        closing.click(over(1, 2, 5), SIZE, false);

        assert_eq!(
            picking.take_events(),
            [action_picked(UNLOAD, 10, 7, None)],
            "picking an action"
        );
        assert_eq!(
            closing.take_events(),
            [pressed_empty(Some(8))],
            "the first press only closed the list, the second is empty"
        );
        assert_eq!(
            closing_outside_lists.take_events(),
            [],
            "closing press outside every list"
        );
    }

    #[test]
    fn a_press_outside_every_list_keeps_the_selection_and_is_pressed_empty() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        let fill = stack.selection_paint(SIZE);
        stack.take_events();

        stack.click([300.0, 30.0], SIZE, false);

        assert_eq!(stack.take_events(), [pressed_empty(None)]);
        assert_eq!(stack.selection_paint(SIZE), fill, "the fill stays");
        assert!(fill.is_some(), "a row was selected to begin with");
    }

    #[test]
    fn a_press_outside_every_list_with_a_key_hold_keeps_the_hold_and_is_pressed_empty() {
        let mut stack = rb_stack();
        hold(&mut stack, over(0, 2, 0));
        stack.take_events();

        stack.click([300.0, 30.0], SIZE, false);

        assert_eq!(stack.take_events(), [pressed_empty(None)]);
        assert_eq!(marked(&stack), ["» Magazine"], "the row is still held");
    }

    #[test]
    fn a_press_on_an_empty_grid_cell_or_empty_slot_is_pressed_empty_in_that_list() {
        let cases = [
            (
                "grid cell",
                placing_stack(),
                over_cell(INVENTORY_LEFT, CELL, 6, 1),
                10,
            ),
            (
                "second grid",
                placing_stack(),
                over_cell(CRATE_LEFT, CELL, 3, 0),
                20,
            ),
            ("empty slot", gear_stack(), over_slot(1, 0), 40),
            ("gap between slots", gear_stack(), over_slot(0, 0), 40),
        ];

        for (layout, mut stack, at, list) in cases {
            stack.click(at, SIZE, false);

            assert_eq!(stack.take_events(), [pressed_empty(Some(list))], "{layout}");
        }
    }

    #[test]
    fn a_press_on_empty_list_space_sends_selection_cleared_then_pressed_empty() {
        let mut stack = rb_stack();
        stack.click(over(0, 2, 1), SIZE, false);
        stack.left_release(over(0, 2, 1), SIZE);
        stack.take_events();

        stack.click(over(1, 2, 5), SIZE, false);

        assert_eq!(
            stack.take_events(),
            [cleared(), pressed_empty(Some(8))],
            "the clear first, the press last"
        );
    }

    #[test]
    fn a_press_placing_a_key_held_row_on_empty_list_space_is_a_move_not_empty() {
        let mut stack = rb_stack();
        hold(&mut stack, over(0, 2, 0));
        stack.take_events();

        stack.click(over(1, 2, 5), SIZE, false);
        let placing = stack.take_events();
        stack.click(over(1, 2, 5), SIZE, false);
        let after = stack.take_events();

        assert_eq!(
            placing,
            [
                dropped(),
                MenuEvent::MoveRequested {
                    item: 10,
                    from: ListId(7),
                    to: ListId(8),
                    at: None,
                    onto: None,
                }
            ],
            "the press placed the row there"
        );
        assert_eq!(after, [pressed_empty(Some(8))], "nothing is held any more");
    }

    #[test]
    fn a_press_on_empty_list_space_during_a_target_pick_is_pressed_empty_and_the_pick_waits() {
        let mut stack = rb_stack();
        stack.right_click(over(0, 2, 0), SIZE);
        press(&mut stack, Key::Enter);
        stack.take_events();

        stack.click(over(1, 2, 5), SIZE, false);

        assert_eq!(stack.take_events(), [pressed_empty(Some(8))]);
        assert!(
            is_shown(&stack.texts(SIZE), PICKING_LOAD_FROM_MAGAZINE),
            "the pick goes on"
        );
    }
}
