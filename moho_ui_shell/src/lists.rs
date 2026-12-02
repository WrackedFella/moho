//! Item lists a game describes as data: any number of scrollable lists of rows (label and count)
//! side by side, with a move action between them. The shell owns focus, keys, layout and drawing;
//! the game decides what a move does and answers with new data.

mod grid;

use std::cell::Cell;
use std::ops::Range;

use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};

use self::grid::Direction;
use crate::menu::{
    BAND, COLOR, CONTROL_HEIGHT, DEFAULT_SIZE, FOCUS_COLOR, MenuEvent, ROW_SIZE, Rect,
    SETTING_SIZE, viewport, wheel,
};
use crate::text::{Anchor, ScreenText};

/// The name of a list on a lists screen. The game picks it (normally its container id) and keeps
/// it for as long as that container is shown; ids are unique on a screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ListId(pub u32);

/// A screen of lists side by side, and the action Escape chooses.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemLists<A> {
    /// The lists, left to right.
    pub lists: Vec<ItemList<A>>,
    /// What Escape chooses on this screen; `None` makes Escape do nothing.
    pub back: Option<A>,
}

/// One titled list of rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemList<A> {
    pub id: ListId,
    pub title: String,
    pub rows: Vec<ListRow<A>>,
    /// How the list is drawn: one row per item, or a grid of cells.
    pub layout: ListLayout,
}

/// How a list is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListLayout {
    /// One row per item.
    #[default]
    Rows,
    /// A grid `width` cells wide; a width of 0 lays out as 1.
    Grid { width: u16 },
}

/// A cell position in a grid: its column and row, counted from the top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridPos {
    pub column: u16,
    pub row: u16,
}

/// Where an item sits in a grid and how many cells it covers; a size of 0 lays out as 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GridCell {
    pub at: GridPos,
    pub width: u16,
    pub height: u16,
}

/// One box of a grid, as the backdrop strokes it: its rectangle, the band it is clipped to, its
/// stroke colour and width, and its label (`None` for the place marker).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CellPaint {
    pub rect: Rect,
    pub clip: Rect,
    pub color: [u8; 4],
    pub width: f32,
    pub label: Option<String>,
}

/// One row of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListRow<A> {
    pub label: String,
    /// Drawn right-aligned when `Some`.
    pub count: Option<u32>,
    /// The game's text shown beside the row while it is focused.
    pub tooltip: Option<String>,
    /// What the game is told when the row is moved.
    pub item: A,
    /// The actions the player can pick on this row; empty when the row has none.
    pub actions: Vec<RowAction<A>>,
    /// Where the row sits when its list is a grid; a rows list ignores it. In a grid, `None`
    /// means the row is not shown and focus skips it.
    pub cell: Option<GridCell>,
}

/// One action a row offers: its label, what the game is told and whether it needs a second row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowAction<A> {
    pub label: String,
    pub action: A,
    pub target: ActionTarget,
}

/// What an action needs besides its own row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionTarget {
    /// Nothing: picking the action is enough.
    Itself,
    /// A second row, picked after the action.
    AnotherRow,
}

/// A row named by its item and the list it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct RowRef<A> {
    pub item: A,
    pub list: ListId,
}

const LIST_WIDTH: f32 = 320.0;
const LIST_GAP: f32 = 64.0;
/// Space between a list and the tooltip beside it.
const TOOLTIP_GAP: f32 = 16.0;
const ROW_HEIGHT: f32 = CONTROL_HEIGHT;
/// Starts the label of the row the player has picked up.
const HELD_MARK: &str = "» ";

/// What the shell keeps for one list: its focused row and how far it is scrolled.
#[derive(Debug, Default)]
struct View {
    focus: usize,
    /// The first visible row. A cell so that laying out, which sees the window size, can settle it.
    scroll: Cell<usize>,
    /// Set by a focus change; the next layout scrolls the focused row into view.
    reveal: Cell<bool>,
    /// The fraction of a row the wheel has scrolled and not yet shown.
    remainder: f32,
}

/// The row the player has picked up: its list and its index there, and why.
#[derive(Clone, Debug)]
struct Held<A> {
    list: ListId,
    row: usize,
    purpose: Purpose<A>,
}

/// What a held row is for.
#[derive(Clone, Debug)]
enum Purpose<A> {
    /// To be placed on another list.
    Move,
    /// A target pick for `action`, whose label is `label`.
    Action { action: A, label: String },
}

/// The open action list of a row: its list, its row index there and its focused action.
#[derive(Clone, Copy, Debug)]
struct OpenActions {
    list: ListId,
    row: usize,
    focus: usize,
}

/// Width of the action list.
const ACTION_WIDTH: f32 = 200.0;

/// An item lists screen: the game's data, and the focus, scroll and held row the shell keeps.
#[derive(Debug)]
pub(crate) struct OpenLists<A> {
    data: ItemLists<A>,
    /// One per list of `data`, in the same order.
    views: Vec<View>,
    /// The index of the focused list.
    focus: usize,
    held: Option<Held<A>>,
    actions: Option<OpenActions>,
    /// The window size of the last layout, for the wheel, which knows none.
    size: Cell<[f32; 2]>,
    /// The cell the held item's top-left goes to; meaningful only while an item is held to move
    /// and the focused list is a grid.
    marker: GridPos,
}

/// Where each list's column is on a window: its left edge and width, and the side of one grid
/// cell, which every grid shares.
struct Columns {
    lefts: Vec<f32>,
    widths: Vec<f32>,
    pitch: f32,
}

/// How many whole rows fit in a window `size` points tall; at least one.
fn fitting(size: [f32; 2]) -> usize {
    (viewport(size) / ROW_HEIGHT).floor().max(1.0) as usize
}

/// How many whole grid rows of `pitch` points fit in a window `size` points tall; at least one.
fn grid_fit(size: [f32; 2], pitch: f32) -> usize {
    (viewport(size) / pitch).floor().max(1.0) as usize
}

/// The width in cells of `list` when it is a grid; 0 lays out as 1.
fn grid_width<A>(list: &ItemList<A>) -> Option<u16> {
    match list.layout {
        ListLayout::Rows => None,
        ListLayout::Grid { width } => Some(width.max(1)),
    }
}

fn is_grid<A>(list: &ItemList<A>) -> bool {
    grid_width(list).is_some()
}

/// The height in cells of a grid `list`: the lowest item's bottom and one spare row.
fn grid_height<A>(list: &ItemList<A>) -> usize {
    grid::rows(list.rows.iter().filter_map(|row| row.cell.as_ref())) as usize
}

/// The row a list opens with focused: the first one that is shown.
fn first_shown<A>(list: &ItemList<A>) -> usize {
    if !is_grid(list) {
        return 0;
    }
    list.rows
        .iter()
        .position(|row| row.cell.is_some())
        .unwrap_or(0)
}

/// `focus`, or the first shown row when `focus` is a grid row that is not shown.
fn shown_focus<A>(list: &ItemList<A>, focus: usize) -> usize {
    let hidden = is_grid(list) && list.rows.get(focus).is_some_and(|r| r.cell.is_none());
    if hidden { first_shown(list) } else { focus }
}

/// The size of a cell's item in cells; 0 lays out as 1.
fn cell_size(cell: &GridCell) -> (u16, u16) {
    (cell.width.max(1), cell.height.max(1))
}

/// Whether `cell` covers the grid position `pos`.
fn covers(cell: &GridCell, pos: GridPos) -> bool {
    let (width, height) = cell_size(cell);
    (cell.at.column..cell.at.column.saturating_add(width)).contains(&pos.column)
        && (cell.at.row..cell.at.row.saturating_add(height)).contains(&pos.row)
}

/// What the pointer is over: a list column, the row of the item under it and, on a grid, the cell.
struct Hit {
    list: usize,
    row: Option<usize>,
    cell: Option<GridPos>,
}

/// The list named `id` and its index.
fn list_by_id<A>(lists: &[ItemList<A>], id: ListId) -> Option<(usize, &ItemList<A>)> {
    lists.iter().enumerate().find(|(_, list)| list.id == id)
}

/// The index one step on from `at` among `count`, wrapping at either end; `count` is not 0.
fn wrap(at: usize, count: usize, forward: bool) -> usize {
    if forward {
        (at + 1) % count
    } else {
        (at + count - 1) % count
    }
}

fn ids_are_unique<A>(data: &ItemLists<A>) -> bool {
    data.lists
        .iter()
        .enumerate()
        .all(|(at, list)| data.lists[..at].iter().all(|other| other.id != list.id))
}

impl<A> OpenLists<A> {
    pub(crate) fn new(data: ItemLists<A>) -> Self {
        debug_assert!(ids_are_unique(&data), "list ids are unique on a screen");
        let views = data
            .lists
            .iter()
            .map(|list| View {
                focus: first_shown(list),
                ..View::default()
            })
            .collect();
        Self {
            data,
            views,
            focus: 0,
            held: None,
            actions: None,
            size: Cell::new(DEFAULT_SIZE),
            marker: GridPos { column: 0, row: 0 },
        }
    }

    /// The columns of the lists on a window `size` points across: rows lists are 320 points
    /// wide, a grid is its width in cells of one shared pitch, and columns are 64 points apart.
    fn columns(&self, size: [f32; 2]) -> Columns {
        let pitch = self.pitch(size);
        let widths: Vec<f32> = self
            .data
            .lists
            .iter()
            .map(|list| grid_width(list).map_or(LIST_WIDTH, |w| f32::from(w) * pitch))
            .collect();
        Columns {
            lefts: grid::column_lefts(size[0], &widths),
            widths,
            pitch,
        }
    }

    /// The side of one grid cell on a window `size` points across, shared by every grid.
    fn pitch(&self, size: [f32; 2]) -> f32 {
        let lists = &self.data.lists;
        let grid_columns: u32 = lists.iter().filter_map(grid_width).map(u32::from).sum();
        if grid_columns == 0 {
            return grid::MAX_PITCH;
        }
        let row_lists = lists.iter().filter(|l| !is_grid(l)).count();
        grid::pitch(size[0], row_lists, lists.len() - 1, grid_columns)
    }

    /// The size in cells of the held item; 1 by 1 when it has no cell or nothing is held.
    fn held_size(&self) -> (u16, u16) {
        self.held
            .as_ref()
            .and_then(|held| {
                let (_, from) = list_by_id(&self.data.lists, held.list)?;
                from.rows.get(held.row)?.cell.as_ref().map(cell_size)
            })
            .unwrap_or((1, 1))
    }

    /// How many rows of list `index` fit in the band (grid rows for a grid) and how many it has.
    fn extent(&self, index: usize, size: [f32; 2]) -> (usize, usize) {
        let list = &self.data.lists[index];
        if is_grid(list) {
            (grid_fit(size, self.pitch(size)), grid_height(list))
        } else {
            (fitting(size), list.rows.len())
        }
    }

    /// Whether an item is held to be moved.
    fn holds_move(&self) -> bool {
        matches!(
            self.held,
            Some(Held {
                purpose: Purpose::Move,
                ..
            })
        )
    }

    pub(crate) fn data(&self) -> &ItemLists<A> {
        &self.data
    }

    /// Replaces the data. Each list keeps its focused row (clamped) and scroll by id, the focus
    /// stays on its list while the id is present, and the hold stays while its list and a row
    /// with the held item remain.
    pub(crate) fn replace(&mut self, data: ItemLists<A>)
    where
        A: PartialEq,
    {
        debug_assert!(ids_are_unique(&data), "list ids are unique on a screen");
        let old = std::mem::replace(&mut self.data, data);
        let old_views = std::mem::take(&mut self.views);
        self.views = self
            .data
            .lists
            .iter()
            .map(|list| match list_by_id(&old.lists, list.id) {
                Some((at, was)) => {
                    let before = &old_views[at];
                    let clamped = before.focus.min(list.rows.len().saturating_sub(1));
                    // A grid keeps focus on its item; rows keep the clamped index.
                    let focus = if is_grid(list) {
                        was.rows
                            .get(before.focus)
                            .and_then(|row| list.rows.iter().position(|r| r.item == row.item))
                            .unwrap_or(clamped)
                    } else {
                        clamped
                    };
                    View {
                        focus: shown_focus(list, focus),
                        scroll: Cell::new(before.scroll.get()),
                        reveal: Cell::new(
                            before.reveal.get() || (is_grid(list) && focus != before.focus),
                        ),
                        remainder: before.remainder,
                    }
                }
                None => View {
                    focus: first_shown(list),
                    ..View::default()
                },
            })
            .collect();
        let last = self.data.lists.len().saturating_sub(1);
        self.focus = old
            .lists
            .get(self.focus)
            .and_then(|focused| list_by_id(&self.data.lists, focused.id))
            .map_or_else(
                || {
                    let moved = self.focus.min(last);
                    if let Some(view) = self.views.get(moved) {
                        view.reveal.set(true);
                    }
                    moved
                },
                |(at, _)| at,
            );
        let held = self.held.take();
        self.held = held.and_then(|held| {
            let (_, before) = list_by_id(&old.lists, held.list)?;
            let item = &before.rows.get(held.row)?.item;
            let (_, now) = list_by_id(&self.data.lists, held.list)?;
            let row = now.rows.iter().position(|row| row.item == *item)?;
            let mut purpose = held.purpose;
            if let Purpose::Action { action, label } = &mut purpose {
                let current = now.rows[row].actions.iter().find(|a| a.action == *action)?;
                label.clone_from(&current.label);
            }
            Some(Held {
                row,
                purpose,
                ..held
            })
        });
        let open = self.actions.take();
        self.actions = open.and_then(|open| {
            let (_, before) = list_by_id(&old.lists, open.list)?;
            let old_row = before.rows.get(open.row)?;
            let focused = &old_row.actions.get(open.focus)?.action;
            let (_, now) = list_by_id(&self.data.lists, open.list)?;
            let row = now
                .rows
                .iter()
                .position(|row| row.item == old_row.item && !row.actions.is_empty())?;
            let actions = &now.rows[row].actions;
            let focus = actions
                .iter()
                .position(|a| a.action == *focused)
                .unwrap_or_else(|| open.focus.min(actions.len() - 1));
            Some(OpenActions {
                list: open.list,
                row,
                focus,
            })
        });
        if let Some(list) = self.data.lists.get(self.focus)
            && let Some(width) = grid_width(list)
        {
            let height = u16::try_from(grid_height(list)).unwrap_or(u16::MAX);
            self.marker.column = self.marker.column.min(width - 1);
            self.marker.row = self.marker.row.min(height - 1);
        }
    }

    /// Where the open action list is on a window `size` points across: the left edge of its
    /// column, the top of its first action and how many actions it has.
    fn action_layout(&self, size: [f32; 2]) -> Option<(f32, f32, usize)> {
        let open = self.actions?;
        let (index, list) = list_by_id(&self.data.lists, open.list)?;
        let row = list.rows.get(open.row)?;
        let count = row.actions.len();
        let columns = self.columns(size);
        let left = columns.lefts[index];
        let x = if index == 0 {
            left - TOOLTIP_GAP - ACTION_WIDTH
        } else {
            left + columns.widths[index] + TOOLTIP_GAP
        };
        let scroll = self.views[index].scroll.get();
        let top = match (grid_width(list), &row.cell) {
            (Some(_), cell) => {
                let cell_row = cell.as_ref().map_or(0, |cell| usize::from(cell.at.row));
                BAND + columns.pitch * (cell_row as f32 - scroll as f32)
            }
            (None, _) => BAND + ROW_HEIGHT * (open.row as f32 - scroll as f32),
        };
        let height = ROW_HEIGHT * count as f32;
        let bottom = size[1] - BAND;
        Some((x, top.min(bottom - height).max(BAND), count))
    }

    /// The rectangles of the open action list's actions, if one is open.
    fn action_rects(&self, size: [f32; 2]) -> Vec<Rect> {
        let Some((x, top, count)) = self.action_layout(size) else {
            return Vec::new();
        };
        (0..count)
            .map(|i| Rect {
                min: [x, top + ROW_HEIGHT * i as f32],
                max: [x + ACTION_WIDTH, top + ROW_HEIGHT * (i + 1) as f32],
            })
            .collect()
    }

    /// The action under `point` in the open action list.
    fn action_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<usize> {
        self.settle_all(size);
        self.action_rects(size).iter().position(|r| {
            point[0] > r.min[0] && point[0] < r.max[0] && point[1] > r.min[1] && point[1] < r.max[1]
        })
    }

    /// Opens the actions of the focused row, if it has any.
    fn open_actions(&mut self) {
        let Some(list) = self.data.lists.get(self.focus) else {
            return;
        };
        let row = self.views[self.focus].focus;
        let shown = |item: &ListRow<A>| !is_grid(list) || item.cell.is_some();
        if list
            .rows
            .get(row)
            .is_some_and(|item| shown(item) && !item.actions.is_empty())
        {
            self.actions = Some(OpenActions {
                list: list.id,
                row,
                focus: 0,
            });
        }
    }

    /// A right press at `point`: closes the actions, lets go of a held row, or focuses the row
    /// under `point` and opens its actions.
    pub(crate) fn right_click(&mut self, point: [f32; 2], size: [f32; 2]) {
        if self.actions.take().is_some() {
            return;
        }
        if self.held.is_some() {
            self.release();
            return;
        }
        if let Some(Hit {
            list,
            row: Some(row),
            ..
        }) = self.hit(point, size)
        {
            self.set_focus(list, row);
            self.open_actions();
        }
    }

    /// The rows list `index` shows a focus change or the place marker in: from the top of the
    /// focused item to its bottom, or the marker's rows while an item is held to move.
    fn reveal_span(&self, index: usize) -> (usize, usize) {
        let list = &self.data.lists[index];
        let focus = self.views[index].focus;
        if !is_grid(list) {
            return (focus, focus + 1);
        }
        if self.holds_move() && index == self.focus {
            let top = usize::from(self.marker.row);
            return (top, top + usize::from(self.held_size().1));
        }
        list.rows
            .get(focus)
            .and_then(|row| row.cell.as_ref())
            .map_or((0, 1), |cell| {
                let top = usize::from(cell.at.row);
                (top, top + usize::from(cell_size(cell).1))
            })
    }

    /// Clamps the scroll of list `index` for a window `size` points across, then brings its
    /// focused row into view if the focus moved.
    fn settle(&self, index: usize, size: [f32; 2]) {
        let Some(view) = self.views.get(index) else {
            return;
        };
        let (fit, total) = self.extent(index, size);
        let last = total.saturating_sub(fit);
        let mut scroll = view.scroll.get().min(last);
        if view.reveal.take() {
            let (top, bottom) = self.reveal_span(index);
            if top < scroll {
                scroll = top;
            } else if bottom > scroll + fit {
                scroll = (bottom - fit).min(top);
            }
        }
        view.scroll.set(scroll);
    }

    fn settle_all(&self, size: [f32; 2]) {
        self.size.set(size);
        for index in 0..self.data.lists.len() {
            self.settle(index, size);
        }
    }

    /// The rows of list `index` fully in view, after `settle_all`.
    fn visible(&self, index: usize, size: [f32; 2]) -> Range<usize> {
        let scroll = self.views[index].scroll.get();
        scroll..(scroll + fitting(size)).min(self.data.lists[index].rows.len())
    }

    /// The list column under `point`, the visible row there and, on a grid, the cell, if any.
    fn hit(&self, point: [f32; 2], size: [f32; 2]) -> Option<Hit> {
        self.settle_all(size);
        if point[1] <= BAND || point[1] >= size[1] - BAND {
            return None;
        }
        let columns = self.columns(size);
        let index = (0..self.data.lists.len()).find(|&index| {
            let left = columns.lefts[index];
            point[0] > left && point[0] < left + columns.widths[index]
        })?;
        let list = &self.data.lists[index];
        let scroll = self.views[index].scroll.get();
        if !is_grid(list) {
            let row = scroll + ((point[1] - BAND) / ROW_HEIGHT) as usize;
            return Some(Hit {
                list: index,
                row: self.visible(index, size).contains(&row).then_some(row),
                cell: None,
            });
        }
        let (fit, total) = self.extent(index, size);
        let down = ((point[1] - BAND) / columns.pitch) as usize;
        let cell_under = || {
            if down >= fit.min(total) {
                return None;
            }
            Some(GridPos {
                column: u16::try_from(((point[0] - columns.lefts[index]) / columns.pitch) as usize)
                    .ok()?,
                row: u16::try_from(scroll + down).ok()?,
            })
        };
        let cell = cell_under();
        // The later of overlapping items is the one drawn on top.
        let row = cell.and_then(|pos| {
            list.rows
                .iter()
                .rposition(|row| row.cell.as_ref().is_some_and(|cell| covers(cell, pos)))
        });
        Some(Hit {
            list: index,
            row,
            cell,
        })
    }

    fn set_focus(&mut self, list: usize, row: usize) {
        self.focus = list;
        let view = &mut self.views[list];
        view.focus = row;
        view.reveal.set(true);
    }

    /// Focuses the row under `point`; a point over no row keeps the focus.
    pub(crate) fn hover(&mut self, point: [f32; 2], size: [f32; 2]) {
        if self.actions.is_some() {
            if let Some(at) = self.action_at(point, size)
                && let Some(open) = &mut self.actions
            {
                open.focus = at;
            }
            return;
        }
        let Some(hit) = self.hit(point, size) else {
            return;
        };
        if let Some(row) = hit.row {
            self.set_focus(hit.list, row);
        }
        if let Some(cell) = hit.cell
            && self.holds_move()
        {
            self.focus = hit.list;
            self.marker = cell;
        }
    }

    /// Scrolls the focused list by `rows` rows, keeping a fractional remainder.
    pub(crate) fn scroll(&mut self, rows: f32) {
        if self.actions.is_some() {
            return;
        }
        let size = self.size.get();
        self.settle(self.focus, size);
        if self.focus >= self.data.lists.len() {
            return;
        }
        let (fit, total) = self.extent(self.focus, size);
        let last = total.saturating_sub(fit);
        let Some(view) = self.views.get_mut(self.focus) else {
            return;
        };
        let (scroll, remainder) = wheel(view.scroll.get(), view.remainder, rows, last);
        view.scroll.set(scroll);
        view.remainder = remainder;
    }

    /// Lets go of the held row; a target pick focuses its source row again.
    pub(crate) fn release(&mut self) {
        if let Some(held) = self.held.take()
            && matches!(held.purpose, Purpose::Action { .. })
            && let Some((index, _)) = list_by_id(&self.data.lists, held.list)
        {
            self.set_focus(index, held.row);
        }
    }

    /// The text of every list on a window `size` points across: each title in the top band, the
    /// visible rows and the focused row's tooltip.
    pub(crate) fn texts(&self, size: [f32; 2]) -> Vec<ScreenText> {
        self.settle_all(size);
        let columns = self.columns(size);
        let text = |text: String, anchor, x: f32, y: f32, text_size, color| ScreenText {
            text,
            anchor,
            offset: [x, y - size[1] / 2.0],
            size: text_size,
            color,
        };
        let mut texts = Vec::new();
        let mut tooltip = None;
        for (index, list) in self.data.lists.iter().enumerate() {
            let left = columns.lefts[index];
            let width = columns.widths[index];
            let view = &self.views[index];
            texts.push(text(
                list.title.clone(),
                Anchor::Center,
                left + width / 2.0 - size[0] / 2.0,
                BAND / 2.0,
                ROW_SIZE,
                COLOR,
            ));
            if is_grid(list) {
                // A grid's boxes carry their own labels, drawn by the backdrop; only the focused
                // item's tooltip is text.
                let (fit, total) = self.extent(index, size);
                let scroll = view.scroll.get();
                if index == self.focus
                    && self.actions.is_none()
                    && let Some(item) = list.rows.get(view.focus)
                    && let Some(cell) = &item.cell
                    && let Some(tip) = &item.tooltip
                {
                    let top = usize::from(cell.at.row);
                    if (scroll..scroll + fit.min(total)).contains(&top) {
                        let y = BAND + columns.pitch * (top - scroll) as f32 + ROW_HEIGHT / 2.0;
                        tooltip = Some((index == 0, left, width, y, tip.clone()));
                    }
                }
                continue;
            }
            for row in self.visible(index, size) {
                let y = BAND + ROW_HEIGHT * (row - view.scroll.get()) as f32 + ROW_HEIGHT / 2.0;
                let focused = index == self.focus && row == view.focus;
                let color = if focused { FOCUS_COLOR } else { COLOR };
                let item = &list.rows[row];
                let label = self.label_of(list, row);
                texts.push(text(label, Anchor::Left, left, y, SETTING_SIZE, color));
                if let Some(count) = item.count {
                    texts.push(text(
                        count.to_string(),
                        Anchor::Right,
                        left + LIST_WIDTH - size[0],
                        y,
                        SETTING_SIZE,
                        color,
                    ));
                }
                if focused
                    && self.actions.is_none()
                    && let Some(tip) = &item.tooltip
                {
                    tooltip = Some((index == 0, left, width, y, tip.clone()));
                }
            }
        }
        if let Some((first, left, width, y, tip)) = tooltip {
            let (anchor, x) = if first {
                (Anchor::Right, left - TOOLTIP_GAP - size[0])
            } else {
                (Anchor::Left, left + width + TOOLTIP_GAP)
            };
            texts.push(text(tip, anchor, x, y, SETTING_SIZE, COLOR));
        }
        if let (Some(open), Some((x, top, _))) = (self.actions, self.action_layout(size))
            && let Some((index, list)) = list_by_id(&self.data.lists, open.list)
            && let Some(row) = list.rows.get(open.row)
        {
            let (anchor, x) = if index == 0 {
                (Anchor::Right, x + ACTION_WIDTH - size[0])
            } else {
                (Anchor::Left, x)
            };
            for (at, action) in row.actions.iter().enumerate() {
                let color = if at == open.focus { FOCUS_COLOR } else { COLOR };
                let y = top + ROW_HEIGHT * at as f32 + ROW_HEIGHT / 2.0;
                texts.push(text(
                    action.label.clone(),
                    anchor,
                    x,
                    y,
                    SETTING_SIZE,
                    color,
                ));
            }
        }
        texts
    }

    /// The label of row `row` of `list`, marked while it is the held one.
    fn label_of(&self, list: &ItemList<A>, row: usize) -> String {
        let held = self
            .held
            .as_ref()
            .filter(|held| held.list == list.id && held.row == row);
        let item = &list.rows[row];
        match held.map(|held| &held.purpose) {
            Some(Purpose::Action { label: action, .. }) => {
                format!("{HELD_MARK}{action}: {}", item.label)
            }
            Some(Purpose::Move) => format!("{HELD_MARK}{}", item.label),
            None => item.label.clone(),
        }
    }

    /// The boxes of the grid items in view on a window `size` points across, and the place marker
    /// while an item is held to move.
    pub(crate) fn cells(&self, size: [f32; 2]) -> Vec<CellPaint> {
        self.settle_all(size);
        let columns = self.columns(size);
        let mut paints = Vec::new();
        for (index, list) in self.data.lists.iter().enumerate() {
            if !is_grid(list) {
                continue;
            }
            let view = &self.views[index];
            let scroll = view.scroll.get();
            let (fit, total) = self.extent(index, size);
            let shown = fit.min(total);
            let left = columns.lefts[index];
            let pitch = columns.pitch;
            let band = Rect {
                min: [left, BAND],
                max: [left + columns.widths[index], BAND + pitch * shown as f32],
            };
            let boxed = |at: GridPos, (width, height): (u16, u16)| Rect {
                min: [
                    left + pitch * f32::from(at.column),
                    BAND + pitch * (f32::from(at.row) - scroll as f32),
                ],
                max: [
                    left + pitch * (f32::from(at.column) + f32::from(width)),
                    BAND + pitch * (f32::from(at.row) + f32::from(height) - scroll as f32),
                ],
            };
            for (row, item) in list.rows.iter().enumerate() {
                let Some(cell) = &item.cell else {
                    continue;
                };
                let top = usize::from(cell.at.row);
                let bottom = top + usize::from(cell_size(cell).1);
                if top >= scroll + shown || bottom <= scroll {
                    continue;
                }
                let focused = index == self.focus && row == view.focus;
                paints.push(CellPaint {
                    rect: boxed(cell.at, cell_size(cell)),
                    clip: band,
                    color: if focused { FOCUS_COLOR } else { COLOR },
                    width: if focused { 2.0 } else { 1.0 },
                    label: Some(self.label_of(list, row)),
                });
            }
            if index == self.focus && self.holds_move() {
                paints.push(CellPaint {
                    rect: boxed(self.marker, self.held_size()),
                    clip: band,
                    color: FOCUS_COLOR,
                    width: 2.0,
                    label: None,
                });
            }
        }
        paints
    }

    /// The rectangles of every list's title and visible rows, list by list; a grid's is its
    /// visible band.
    pub(crate) fn visible_rows(&self, size: [f32; 2]) -> Vec<Rect> {
        self.settle_all(size);
        let columns = self.columns(size);
        let mut rects = Vec::new();
        for (index, list) in self.data.lists.iter().enumerate() {
            let left = columns.lefts[index];
            let right = left + columns.widths[index];
            rects.push(Rect {
                min: [left, 0.0],
                max: [right, BAND],
            });
            if is_grid(list) {
                let (fit, total) = self.extent(index, size);
                rects.push(Rect {
                    min: [left, BAND],
                    max: [right, BAND + columns.pitch * fit.min(total) as f32],
                });
                continue;
            }
            let scroll = self.views[index].scroll.get();
            for row in self.visible(index, size) {
                let top = BAND + ROW_HEIGHT * (row - scroll) as f32;
                rects.push(Rect {
                    min: [left, top],
                    max: [left + LIST_WIDTH, top + ROW_HEIGHT],
                });
            }
        }
        rects.extend(self.action_rects(size));
        rects
    }
}

impl<A: Clone> OpenLists<A> {
    /// Up and Down move the focus in the focused list and wrap; Left and Right switch list and
    /// wrap; a non-repeat Enter picks up or places; a non-repeat Escape lets go of the held row
    /// or chooses the back action; a non-repeat right click lets go.
    pub(crate) fn on_key(&mut self, input: Input, repeat: bool) -> Option<MenuEvent<A>> {
        if self.actions.is_some() {
            return self.on_key_in_actions(input, repeat);
        }
        match input {
            Input::Key(Key::Space) if !repeat && self.held.is_none() => self.open_actions(),
            Input::Key(Key::ArrowDown) => self.arrow(Direction::Down),
            Input::Key(Key::ArrowUp) => self.arrow(Direction::Up),
            Input::Key(Key::ArrowLeft) => self.arrow(Direction::Left),
            Input::Key(Key::ArrowRight) => self.arrow(Direction::Right),
            Input::Key(Key::Enter) if !repeat => {
                let list = self.data.lists.get(self.focus)?;
                let grid = is_grid(list);
                if grid && self.holds_move() {
                    return self.press_on(self.focus, None, Some(self.marker));
                }
                let row = self
                    .views
                    .get(self.focus)
                    .map(|view| view.focus)
                    .filter(|&row| {
                        list.rows
                            .get(row)
                            .is_some_and(|item| !grid || item.cell.is_some())
                    });
                return self.press_on(self.focus, row, None);
            }
            Input::Key(Key::Escape) if !repeat => {
                return if self.held.is_some() {
                    self.release();
                    None
                } else {
                    self.data.back.clone().map(MenuEvent::Chosen)
                };
            }
            Input::Mouse(MouseButton::Right) if !repeat => self.release(),
            _ => {}
        }
        None
    }

    /// A left press at `point`: picks up the row under it, or places the held row on the list
    /// column under it.
    pub(crate) fn click(&mut self, point: [f32; 2], size: [f32; 2]) -> Option<MenuEvent<A>> {
        if self.actions.is_some() {
            let at = self.action_at(point, size);
            if let (Some(at), Some(open)) = (at, &mut self.actions) {
                open.focus = at;
                return self.pick_action();
            }
            self.actions = None;
            return None;
        }
        let hit = self.hit(point, size)?;
        if self.held.is_none() {
            self.set_focus(hit.list, hit.row?);
        }
        self.press_on(hit.list, hit.row, hit.cell)
    }

    /// The keys while the action list is open: Up and Down move among the actions and wrap, a
    /// non-repeat Enter picks the focused one, and a non-repeat Escape, Space or right click
    /// closes the list. Nothing else does anything.
    fn on_key_in_actions(&mut self, input: Input, repeat: bool) -> Option<MenuEvent<A>> {
        let count = self.action_count();
        match input {
            Input::Key(Key::ArrowDown | Key::ArrowUp) if count > 0 => {
                if let Some(open) = &mut self.actions {
                    open.focus = wrap(open.focus, count, input == Input::Key(Key::ArrowDown));
                }
            }
            Input::Key(Key::Enter) if !repeat => return self.pick_action(),
            Input::Key(Key::Escape | Key::Space) | Input::Mouse(MouseButton::Right) if !repeat => {
                self.actions = None;
            }
            _ => {}
        }
        None
    }

    /// How many actions the open action list has.
    fn action_count(&self) -> usize {
        self.actions
            .and_then(|open| {
                let (_, list) = list_by_id(&self.data.lists, open.list)?;
                Some(list.rows.get(open.row)?.actions.len())
            })
            .unwrap_or(0)
    }

    /// Picks the focused action and closes the list: an `Itself` action is sent at once, an
    /// `AnotherRow` action holds the row to ask for a second one.
    fn pick_action(&mut self) -> Option<MenuEvent<A>> {
        let open = self.actions.take()?;
        let (_, list) = list_by_id(&self.data.lists, open.list)?;
        let row = list.rows.get(open.row)?;
        let picked = row.actions.get(open.focus)?;
        match picked.target {
            ActionTarget::Itself => Some(MenuEvent::ActionPicked {
                action: picked.action.clone(),
                item: row.item.clone(),
                list: open.list,
                target: None,
            }),
            ActionTarget::AnotherRow => {
                self.held = Some(Held {
                    list: open.list,
                    row: open.row,
                    purpose: Purpose::Action {
                        action: picked.action.clone(),
                        label: picked.label.clone(),
                    },
                });
                None
            }
        }
    }

    fn step_row(&mut self, forward: bool) {
        let Some(len) = self.data.lists.get(self.focus).map(|list| list.rows.len()) else {
            return;
        };
        if len > 0 {
            let view = &mut self.views[self.focus];
            view.focus = wrap(view.focus, len, forward);
            view.reveal.set(true);
        }
    }

    /// Moves to the neighbouring list, wrapping. While an item is held to move and the list is a
    /// grid, the marker goes to the grid's focused item's top-left, or 0,0 when it has none.
    fn step_list(&mut self, forward: bool) {
        let count = self.data.lists.len();
        if count > 0 {
            self.focus = wrap(self.focus, count, forward);
            self.views[self.focus].reveal.set(true);
            if self.holds_move() {
                let list = &self.data.lists[self.focus];
                self.marker = list
                    .rows
                    .get(self.views[self.focus].focus)
                    .and_then(|row| row.cell.as_ref())
                    .map_or(GridPos { column: 0, row: 0 }, |cell| cell.at);
            }
        }
    }

    /// An arrow key: on a grid it moves focus to the nearest item that way, or the place marker
    /// while an item is held to move; on rows it moves the focused row or list.
    fn arrow(&mut self, direction: Direction) {
        let Some(list) = self.data.lists.get(self.focus) else {
            return;
        };
        let Some(width) = grid_width(list) else {
            match direction {
                Direction::Down => self.step_row(true),
                Direction::Up => self.step_row(false),
                Direction::Left => self.step_list(false),
                Direction::Right => self.step_list(true),
            }
            return;
        };
        if self.holds_move() {
            let height = u16::try_from(grid_height(list)).unwrap_or(u16::MAX);
            let at = self.marker;
            match direction {
                Direction::Left if at.column == 0 => self.step_list(false),
                Direction::Right if at.column.saturating_add(1) >= width => self.step_list(true),
                Direction::Left => self.marker.column -= 1,
                Direction::Right => self.marker.column += 1,
                Direction::Up => self.marker.row = at.row.saturating_sub(1),
                Direction::Down if at.row.saturating_add(1) < height => self.marker.row += 1,
                Direction::Down => {}
            }
        } else {
            let cells: Vec<Option<GridCell>> = list.rows.iter().map(|r| r.cell.clone()).collect();
            let from = self.views[self.focus].focus;
            match grid::nearest(&cells, from, direction) {
                Some(row) => self.views[self.focus].focus = row,
                None => match direction {
                    Direction::Left => self.step_list(false),
                    Direction::Right => self.step_list(true),
                    Direction::Up | Direction::Down => {}
                },
            }
        }
        self.views[self.focus].reveal.set(true);
    }

    /// Enter or a click on list `index`, over `row` and, on a grid, `cell`, if any: picks `row`
    /// up with nothing held, lets go on the held row's own list or own cell, and otherwise asks
    /// to move the held row here.
    fn press_on(
        &mut self,
        index: usize,
        row: Option<usize>,
        cell: Option<GridPos>,
    ) -> Option<MenuEvent<A>> {
        let id = self.data.lists.get(index)?.id;
        let Some(held) = self.held.take() else {
            let row = row?;
            if let Some(cell) = &self.data.lists[index].rows[row].cell {
                self.marker = cell.at;
            }
            self.held = Some(Held {
                list: id,
                row,
                purpose: Purpose::Move,
            });
            return None;
        };
        if let Purpose::Action { action, .. } = &held.purpose {
            let Some(row) = row else {
                self.held = Some(held);
                return None;
            };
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
                action: action.clone(),
                item,
                list: held.list,
                target: Some(target),
            });
        }
        let (_, from) = list_by_id(&self.data.lists, held.list)?;
        let source = from.rows.get(held.row)?;
        if is_grid(&self.data.lists[index]) {
            let Some(at) = cell else {
                self.held = Some(held);
                return None;
            };
            if held.list == id && source.cell.as_ref().is_some_and(|own| own.at == at) {
                return None;
            }
            return Some(MenuEvent::MoveRequested {
                item: source.item.clone(),
                from: held.list,
                to: id,
                at: Some(at),
            });
        }
        if held.list == id {
            return None;
        }
        Some(MenuEvent::MoveRequested {
            item: source.item.clone(),
            from: held.list,
            to: id,
            at: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use moho_input::bindings::Input;
    use moho_input::key::Key;
    use proptest::prelude::{prop, prop_assert, proptest};
    use proptest::test_runner::TestCaseError;

    use super::*;
    use crate::menu::{MenuEvent, MenuStack, TEXT_COLORS};
    use crate::text::{Anchor, ScreenText};

    const SIZE: [f32; 2] = [1280.0, 720.0];
    const WIDE: [f32; 2] = [1600.0, 720.0];
    const COLOR: [u8; 4] = TEXT_COLORS[0];
    const FOCUS: [u8; 4] = TEXT_COLORS[1];

    /// A requested move as `(item, from, to)`.
    type Moved = (u32, ListId, ListId);

    fn row(label: &str, count: Option<u32>, tooltip: Option<&str>, item: u32) -> ListRow<u32> {
        ListRow {
            label: label.to_owned(),
            count,
            tooltip: tooltip.map(str::to_owned),
            item,
            actions: vec![],
            cell: None,
        }
    }

    fn list(id: u32, title: &str, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
        ItemList {
            id: ListId(id),
            title: title.to_owned(),
            rows,
            layout: ListLayout::Rows,
        }
    }

    fn lists_of(lists: Vec<ItemList<u32>>) -> ItemLists<u32> {
        ItemLists { lists, back: None }
    }

    fn with_back(lists: Vec<ItemList<u32>>, back: u32) -> ItemLists<u32> {
        ItemLists {
            lists,
            back: Some(back),
        }
    }

    fn stack_of(lists: Vec<ItemList<u32>>) -> MenuStack<u32> {
        let mut stack = MenuStack::new();
        stack.push_lists(lists_of(lists));
        stack
    }

    /// Bare rows named `<prefix>00`, `<prefix>01`, ... with items `first`, `first + 1`, ...
    fn rows_named(prefix: &str, count: usize, first: u32) -> Vec<ListRow<u32>> {
        (0..count)
            .map(|i| row(&format!("{prefix}{i:02}"), None, None, first + i as u32))
            .collect()
    }

    fn press(stack: &mut MenuStack<u32>, key: Key) {
        stack.on_key(Input::Key(key), true, false);
    }

    fn presses(stack: &mut MenuStack<u32>, key: Key, times: usize) {
        for _ in 0..times {
            press(stack, key);
        }
    }

    /// The move requests since the last call; any other event fails the test.
    fn moves(stack: &mut MenuStack<u32>) -> Vec<Moved> {
        stack
            .take_events()
            .into_iter()
            .map(|event| match event {
                MenuEvent::MoveRequested { item, from, to, .. } => (item, from, to),
                other => panic!("expected only move requests, got {other:?}"),
            })
            .collect()
    }

    /// The vertical centre of a text, whatever its anchor.
    fn y_of(text: &ScreenText) -> f32 {
        SIZE[1] / 2.0 + text.offset[1]
    }

    fn find<'a>(texts: &'a [ScreenText], text: &str) -> &'a ScreenText {
        texts
            .iter()
            .find(|t| t.text == text)
            .unwrap_or_else(|| panic!("no text {text:?} among {texts:?}"))
    }

    fn is_shown(texts: &[ScreenText], text: &str) -> bool {
        texts.iter().any(|t| t.text == text)
    }

    /// The labels drawn in the focus colour.
    fn focused(texts: &[ScreenText]) -> Vec<&str> {
        texts
            .iter()
            .filter(|t| t.color == FOCUS)
            .map(|t| t.text.as_str())
            .collect()
    }

    /// The texts of the held row: those that start with the hold marker.
    fn marked(stack: &MenuStack<u32>) -> Vec<String> {
        stack
            .texts(SIZE)
            .into_iter()
            .filter(|t| t.text.starts_with("» "))
            .map(|t| t.text)
            .collect()
    }

    fn focused_labels(stack: &MenuStack<u32>) -> String {
        focused(&stack.texts(SIZE)).join(",")
    }

    /// The centre of row `index` of any list: rows start at the top band, 32 points each.
    fn row_y(index: usize) -> f32 {
        56.0 + 32.0 * index as f32 + 16.0
    }

    /// The left edge of list `index` of `of` lists in a window `width` wide: 320 wide, 64 apart,
    /// centred on the window.
    fn list_left_in(width: f32, index: usize, of: usize) -> f32 {
        let total = 320.0 * of as f32 + 64.0 * (of as f32 - 1.0);
        width / 2.0 - total / 2.0 + 384.0 * index as f32
    }

    /// A point over the middle of row `row` of list `index` of `of` lists, in a window `width`
    /// wide.
    fn over_in(width: f32, index: usize, of: usize, row: usize) -> [f32; 2] {
        [list_left_in(width, index, of) + 160.0, row_y(row)]
    }

    fn over(index: usize, of: usize, row: usize) -> [f32; 2] {
        over_in(SIZE[0], index, of, row)
    }

    #[test]
    fn a_row_draws_its_label_left_and_its_count_right() {
        let stack = stack_of(vec![
            list(
                0,
                "Carried",
                vec![
                    row("Bandage", Some(3), None, 1),
                    row("Rounds", Some(60), None, 2),
                    row("Note", None, None, 3),
                ],
            ),
            list(1, "Container", vec![row("Rifle", Some(1), None, 4)]),
        ]);

        let texts = stack.texts(SIZE);

        let at = |anchor, x: f32, row: usize, color| (anchor, [x, row_y(row) - 360.0], 18.0, color);
        let shape = |text: &str| {
            let t = find(&texts, text);
            (t.anchor, t.offset, t.size, t.color)
        };
        assert_eq!(shape("Bandage"), at(Anchor::Left, 288.0, 0, FOCUS));
        assert_eq!(shape("3"), at(Anchor::Right, 608.0 - 1280.0, 0, FOCUS));
        assert_eq!(shape("Rounds"), at(Anchor::Left, 288.0, 1, COLOR));
        assert_eq!(shape("60"), at(Anchor::Right, 608.0 - 1280.0, 1, COLOR));
        assert_eq!(shape("Note"), at(Anchor::Left, 288.0, 2, COLOR));
        let on_note_row = texts.iter().filter(|t| y_of(t) == row_y(2)).count();
        assert_eq!(on_note_row, 1, "a row without a count draws only its label");
        assert_eq!(shape("Rifle"), at(Anchor::Left, 672.0, 0, COLOR));
        assert_eq!(shape("1"), at(Anchor::Right, 992.0 - 1280.0, 0, COLOR));
    }

    #[test]
    fn each_title_is_centred_over_its_list_in_the_top_band() {
        let stack = stack_of(vec![
            list(0, "Carried", rows_named("a", 1, 1)),
            list(1, "Container", rows_named("b", 1, 2)),
        ]);

        let texts = stack.texts(SIZE);

        for (title, centre) in [("Carried", 448.0), ("Container", 832.0)] {
            let t = find(&texts, title);
            assert_eq!(t.anchor, Anchor::Center, "{title}");
            assert_eq!(SIZE[0] / 2.0 + t.offset[0], centre, "{title}");
            assert!((0.0..56.0).contains(&y_of(t)), "{title} at {}", y_of(t));
            assert_eq!(t.color, COLOR, "{title}");
        }
    }

    #[test]
    fn down_to_the_last_row_scrolls_it_into_view() {
        let mut stack = stack_of(vec![list(0, "Carried", rows_named("Row ", 40, 0))]);

        presses(&mut stack, Key::ArrowDown, 18);
        let at_the_bottom_edge = stack.texts(SIZE);
        press(&mut stack, Key::ArrowDown);
        let one_past = stack.texts(SIZE);
        presses(&mut stack, Key::ArrowDown, 20);
        let last = stack.texts(SIZE);

        assert_eq!(y_of(find(&at_the_bottom_edge, "Row 00")), row_y(0));
        assert_eq!(y_of(find(&at_the_bottom_edge, "Row 18")), row_y(18));
        assert!(!is_shown(&one_past, "Row 00"));
        assert_eq!(y_of(find(&one_past, "Row 19")), row_y(18));
        assert_eq!(y_of(find(&last, "Row 39")), 648.0);
        assert_eq!(find(&last, "Row 39").color, FOCUS);
        assert!(!is_shown(&last, "Row 00"));
        assert!(!is_shown(&last, "Row 20"));
    }

    /// What the property test expects the shell to show: each list's id, row count and focused
    /// row, and the focused list.
    #[derive(Clone, Debug)]
    struct Model {
        lists: Vec<(u32, usize, usize)>,
        at: usize,
        next_id: u32,
    }

    impl Model {
        fn new(counts: &[usize]) -> Self {
            Self {
                lists: counts
                    .iter()
                    .enumerate()
                    .map(|(i, &rows)| (i as u32, rows, 0))
                    .collect(),
                at: 0,
                next_id: counts.len() as u32,
            }
        }

        fn data(&self) -> ItemLists<u32> {
            lists_of(
                self.lists
                    .iter()
                    .map(|&(id, rows, _)| {
                        list(
                            id,
                            &format!("T{id}"),
                            rows_named(&format!("L{id} R"), rows, 1000 * id),
                        )
                    })
                    .collect(),
            )
        }

        fn step_row(&mut self, forward: bool) {
            if let Some((_, rows, at)) = self.lists.get_mut(self.at)
                && *rows > 0
            {
                *at = if forward {
                    (*at + 1) % *rows
                } else {
                    (*at + *rows - 1) % *rows
                };
            }
        }

        fn step_list(&mut self, forward: bool) {
            let len = self.lists.len();
            if len > 0 {
                self.at = if forward {
                    (self.at + 1) % len
                } else {
                    (self.at + len - 1) % len
                };
            }
        }

        fn remove(&mut self, arg: usize) {
            if self.lists.is_empty() {
                return;
            }
            let gone = arg % self.lists.len();
            self.lists.remove(gone);
            if gone < self.at {
                self.at -= 1;
            }
            self.at = self.at.min(self.lists.len().saturating_sub(1));
        }

        fn add(&mut self, rows: usize) {
            if self.lists.len() < 6 {
                self.lists.push((self.next_id, rows, 0));
                self.next_id += 1;
            }
        }

        fn check(&self, stack: &MenuStack<u32>, size: [f32; 2]) -> Result<(), TestCaseError> {
            let Some(&(id, rows, at)) = self.lists.get(self.at) else {
                return Ok(());
            };
            if rows == 0 {
                return Ok(());
            }
            let label = format!("L{id} R{at:02}");
            let texts = stack.texts(size);
            let shown = texts.iter().find(|t| t.text == label);
            prop_assert!(shown.is_some(), "{label} is not drawn");
            let y = size[1] / 2.0 + shown.map_or(0.0, |t| t.offset[1]);
            prop_assert!(
                (56.0 + 16.0..=size[1] - 56.0 - 16.0).contains(&y),
                "{label} is centred at {y} in a window {} tall",
                size[1]
            );
            Ok(())
        }
    }

    proptest! {
        #[test]
        fn the_focused_row_is_always_visible(
            counts in prop::collection::vec(0usize..=100, 1..=4),
            steps in prop::collection::vec((0u8..6, 0usize..=100), 0..80),
            height in 480.0f32..=1440.0,
        ) {
            let size = [1280.0, height];
            let mut model = Model::new(&counts);
            let mut stack = MenuStack::new();
            stack.push_lists(model.data());
            model.check(&stack, size)?;

            for (op, arg) in steps {
                match op {
                    0 => {
                        model.step_row(false);
                        press(&mut stack, Key::ArrowUp);
                    }
                    1 => {
                        model.step_row(true);
                        press(&mut stack, Key::ArrowDown);
                    }
                    2 => {
                        model.step_list(false);
                        press(&mut stack, Key::ArrowLeft);
                    }
                    3 => {
                        model.step_list(true);
                        press(&mut stack, Key::ArrowRight);
                    }
                    4 => {
                        model.remove(arg);
                        stack.set_lists(model.data());
                    }
                    _ => {
                        model.add(arg);
                        stack.set_lists(model.data());
                    }
                }
                model.check(&stack, size)?;
            }
        }
    }

    #[test]
    fn up_and_down_wrap_within_the_focused_list() {
        let mut stack = stack_of(vec![list(0, "Carried", rows_named("a", 3, 10))]);

        press(&mut stack, Key::ArrowUp);
        let up_from_the_first = focused_labels(&stack);
        press(&mut stack, Key::ArrowDown);
        let down_from_the_last = focused_labels(&stack);
        stack.on_key(Input::Key(Key::ArrowDown), true, true);
        let a_repeat_still_moves = focused_labels(&stack);

        assert_eq!(up_from_the_first, "a02");
        assert_eq!(down_from_the_last, "a00");
        assert_eq!(a_repeat_still_moves, "a01");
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
        stack.click([640.0, row_y(0)], SIZE);
        stack.click([5.0, 5.0], SIZE);
        stack.click(over(0, 2, 5), SIZE);
        let misses = (moves(&mut stack), marked(&stack));
        stack.click(over(0, 2, 1), SIZE);
        let clicked_up = (moves(&mut stack), marked(&stack));
        stack.click(over(1, 2, 5), SIZE);
        let clicked_down_on_the_empty_space = (moves(&mut stack), marked(&stack));
        stack.click(over(1, 2, 0), SIZE);
        stack.click(over(0, 2, 0), SIZE);
        let clicked_across_rows = (moves(&mut stack), marked(&stack));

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
        assert_eq!(clicked_up, (vec![], vec!["» Rounds".to_owned()]));
        assert_eq!(
            clicked_down_on_the_empty_space,
            (vec![(11, ListId(5), ListId(6))], vec![])
        );
        assert_eq!(
            clicked_across_rows,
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
        held_then(&mut stack, &|s| s.click(over(0, 2, 2), SIZE));
        held_then(&mut stack, &|s| s.click(over(0, 2, 7), SIZE));
        let nothing_held = (stack.take_events(), marked(&stack));
        stack.right_click(over(0, 2, 0), SIZE);
        let right_click_with_nothing_held = (stack.take_events(), marked(&stack));
        press(&mut stack, Key::Escape);
        let escape_with_nothing_held = stack.take_events();

        for (case, (was_held, still_marked, events)) in after.iter().enumerate() {
            assert_eq!(*was_held, 1, "case {case} held a row");
            assert_eq!(*still_marked, Vec::<String>::new(), "case {case}");
            assert_eq!(*events, [], "case {case} requests nothing");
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
        stack.click(over(0, 2, 0), SIZE);
        stack.click(over(1, 2, 0), SIZE);
        let by_click = (moves(&mut stack), marked(&stack));

        assert_eq!(by_key, (vec![(11, ListId(1), ListId(2))], vec![]));
        assert_eq!(by_click, (vec![(10, ListId(1), ListId(2))], vec![]));
    }

    #[test]
    fn set_lists_keeps_the_hold_only_while_its_list_and_item_remain() {
        let rows_of = |items: &[u32], count: Option<u32>| -> Vec<ListRow<u32>> {
            items
                .iter()
                .map(|&item| row(&format!("k{item}"), count, None, item))
                .collect()
        };
        let a = |items: &[u32], count| list(1, "A", rows_of(items, count));
        let b = || list(2, "B", rows_of(&[20, 21], None));
        let held = || {
            let mut stack = stack_of(vec![a(&[10, 11, 12], None), b()]);
            press(&mut stack, Key::ArrowDown);
            press(&mut stack, Key::Enter);
            stack
        };

        let mut moved_and_reordered = held();
        moved_and_reordered.set_lists(lists_of(vec![
            list(3, "C", rows_of(&[30], None)),
            a(&[11, 10, 12], None),
            b(),
        ]));
        let still_held = marked(&moved_and_reordered);
        press(&mut moved_and_reordered, Key::ArrowRight);
        press(&mut moved_and_reordered, Key::Enter);
        let placed = moves(&mut moved_and_reordered);

        let mut recounted = held();
        recounted.set_lists(lists_of(vec![a(&[10, 11, 12], Some(9)), b()]));
        let held_with_a_new_count = marked(&recounted);

        let mut list_gone = held();
        list_gone.set_lists(lists_of(vec![b()]));
        let after_list_gone = marked(&list_gone);
        press(&mut list_gone, Key::Enter);
        let picks_not_places = (moves(&mut list_gone), marked(&list_gone));

        let mut item_gone = held();
        item_gone.set_lists(lists_of(vec![a(&[10, 12], None), b()]));
        let after_item_gone = marked(&item_gone);
        press(&mut item_gone, Key::ArrowRight);
        press(&mut item_gone, Key::Enter);
        let picks_not_places_either = (moves(&mut item_gone), marked(&item_gone));

        assert_eq!(still_held, ["» k11"]);
        assert_eq!(placed, [(11, ListId(1), ListId(2))]);
        assert_eq!(held_with_a_new_count, ["» k11"]);
        assert_eq!(after_list_gone, Vec::<String>::new());
        assert_eq!(picks_not_places, (vec![], vec!["» k20".to_owned()]));
        assert_eq!(after_item_gone, Vec::<String>::new());
        assert_eq!(picks_not_places_either, (vec![], vec!["» k20".to_owned()]));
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
        stack.click(over(2, 3, 0), SIZE);
        stack.click(over(0, 3, 0), SIZE);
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
            by_click.click(over_in(WIDE[0], from, 4, 0), WIDE);
            by_click.click(over_in(WIDE[0], to, 4, 0), WIDE);
        }

        assert_eq!(pairs.len(), 12);
        assert_eq!(moves(&mut by_key), expected);
        assert_eq!(moves(&mut by_click), expected);
        assert_eq!(marked(&by_key), Vec::<String>::new());
    }

    #[test]
    fn left_and_right_switch_list_and_each_keeps_its_focus() {
        let mut stack = stack_of(vec![
            list(1, "A", rows_named("a", 3, 10)),
            list(2, "B", rows_named("b", 2, 20)),
            list(3, "C", rows_named("c", 1, 30)),
        ]);
        let mut shown = vec![focused_labels(&stack)];

        for key in [
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowRight,
            Key::ArrowLeft,
            Key::ArrowLeft,
        ] {
            press(&mut stack, key);
            shown.push(focused_labels(&stack));
        }
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);

        assert_eq!(
            shown,
            ["a00", "a01", "b00", "b01", "c00", "a01", "c00", "b01"]
        );
        assert_eq!(moves(&mut stack), [(21, ListId(2), ListId(1))]);
    }

    #[test]
    fn only_the_focused_rows_tooltip_is_drawn_outside_its_list() {
        const TIPS: [&str; 4] = [
            "Clean cloth.\nStops bleeding.",
            "Loose rifle rounds.",
            "Semi-auto.\nNeeds rounds.",
            "Water.",
        ];
        let mut stack = stack_of(vec![
            list(
                0,
                "Carried",
                vec![
                    row("Bandage", Some(3), Some(TIPS[0]), 1),
                    row("Rounds", Some(60), Some(TIPS[1]), 2),
                    row("Note", None, None, 3),
                ],
            ),
            list(
                1,
                "Container",
                vec![
                    row("Rifle", Some(1), Some(TIPS[2]), 4),
                    row("Flask", Some(1), Some(TIPS[3]), 5),
                ],
            ),
        ]);
        let tips = |stack: &MenuStack<u32>| -> Vec<(String, Anchor, [f32; 2])> {
            stack
                .texts(SIZE)
                .into_iter()
                .filter(|t| TIPS.contains(&t.text.as_str()))
                .inspect(|t| assert!(TEXT_COLORS.contains(&t.color), "{t:?}"))
                .map(|t| (t.text, t.anchor, t.offset))
                .collect()
        };
        let left_of_first = |row: usize, tip: &str| {
            (
                tip.to_owned(),
                Anchor::Right,
                [288.0 - 16.0 - 1280.0, row_y(row) - 360.0],
            )
        };
        let right_of_last = |row: usize, tip: &str| {
            (
                tip.to_owned(),
                Anchor::Left,
                [992.0 + 16.0, row_y(row) - 360.0],
            )
        };

        let on_bandage = tips(&stack);
        press(&mut stack, Key::ArrowDown);
        let on_rounds = tips(&stack);
        press(&mut stack, Key::ArrowDown);
        let on_note = tips(&stack);
        press(&mut stack, Key::ArrowRight);
        let on_rifle = tips(&stack);
        press(&mut stack, Key::ArrowDown);
        let on_flask = tips(&stack);
        stack.hover(over(0, 2, 1), SIZE);
        let hovering_rounds = tips(&stack);

        assert_eq!(on_bandage, [left_of_first(0, TIPS[0])]);
        assert_eq!(on_rounds, [left_of_first(1, TIPS[1])]);
        assert_eq!(on_note, []);
        assert_eq!(on_rifle, [right_of_last(0, TIPS[2])]);
        assert_eq!(on_flask, [right_of_last(1, TIPS[3])]);
        assert_eq!(hovering_rounds, [left_of_first(1, TIPS[1])]);
    }

    #[test]
    fn a_middle_lists_tooltip_grows_right_from_its_own_edge() {
        let stack = {
            let mut stack = stack_of(vec![
                list(1, "A", rows_named("a", 1, 1)),
                list(2, "B", vec![row("b", None, Some("Middle"), 2)]),
                list(3, "C", rows_named("c", 1, 3)),
            ]);
            press(&mut stack, Key::ArrowRight);
            stack
        };

        let texts = stack.texts(SIZE);

        let tip = find(&texts, "Middle");
        assert_eq!(tip.anchor, Anchor::Left);
        assert_eq!(tip.offset, [800.0 + 16.0, row_y(0) - 360.0]);
    }

    #[test]
    fn hover_focuses_the_row_and_list_under_the_cursor_and_a_miss_keeps_it() {
        let mut stack = stack_of(vec![
            list(1, "A", rows_named("a", 3, 10)),
            list(2, "B", rows_named("b", 3, 20)),
        ]);

        stack.hover(over(1, 2, 2), SIZE);
        let on_b2 = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        let held_b2 = marked(&stack);
        stack.hover([640.0, row_y(0)], SIZE);
        stack.hover([0.0, 0.0], SIZE);
        stack.hover([448.0, 20.0], SIZE);
        let after_misses = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        let own_list_releases = (moves(&mut stack), marked(&stack));
        stack.hover(over(0, 2, 1), SIZE);
        let on_a1 = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        stack.hover(over(1, 2, 0), SIZE);
        let on_b0 = focused_labels(&stack);
        press(&mut stack, Key::Enter);

        assert_eq!(on_b2, "b02");
        assert_eq!(held_b2, ["» b02"]);
        assert_eq!(after_misses, "» b02", "a miss keeps the focus where it was");
        assert_eq!(own_list_releases, (vec![], vec![]));
        assert_eq!(on_a1, "a01");
        assert_eq!(on_b0, "b00");
        assert_eq!(moves(&mut stack), [(11, ListId(1), ListId(2))]);
    }

    #[test]
    fn a_focused_empty_list_draws_no_tooltip_and_enter_with_nothing_held_requests_nothing() {
        let mut stack = stack_of(vec![
            list(1, "Empty", Vec::new()),
            list(
                2,
                "Container",
                vec![row("Rifle", Some(1), Some("Semi-auto."), 4)],
            ),
        ]);

        let on_empty = stack.texts(SIZE);
        for key in [Key::Enter, Key::ArrowUp, Key::ArrowDown] {
            press(&mut stack, key);
        }
        stack.click(over(0, 2, 0), SIZE);
        stack.right_click(over(0, 2, 0), SIZE);
        stack.scroll(3.0);
        let after_keys = (moves(&mut stack), marked(&stack), stack.texts(SIZE));
        press(&mut stack, Key::ArrowRight);
        let on_rifle = stack.texts(SIZE);
        press(&mut stack, Key::ArrowLeft);
        let back_on_empty = stack.texts(SIZE);
        press(&mut stack, Key::Enter);

        assert!(!is_shown(&on_empty, "Semi-auto."));
        assert!(
            is_shown(&on_empty, "Empty"),
            "an empty list keeps its title"
        );
        assert_eq!(after_keys.0, []);
        assert_eq!(after_keys.1, Vec::<String>::new());
        assert!(!is_shown(&after_keys.2, "Semi-auto."));
        assert!(is_shown(&on_rifle, "Semi-auto."));
        assert!(!is_shown(&back_on_empty, "Semi-auto."));
        assert_eq!(moves(&mut stack), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn set_lists_keeps_focus_and_scroll_by_list_id_when_lists_come_and_go() {
        let long = |id: u32, prefix: &str| list(id, prefix, rows_named(prefix, 40, 1000 * id));
        let rig = || long(1, "r");
        let backpack = || long(2, "b");
        let body = || long(3, "d");
        let ground = || long(4, "g");
        let mut stack = stack_of(vec![rig(), backpack(), body()]);
        presses(&mut stack, Key::ArrowRight, 2);
        presses(&mut stack, Key::ArrowDown, 25);
        let before = stack.texts(SIZE);

        stack.set_lists(lists_of(vec![rig(), body()]));
        let backpack_dropped = stack.texts(SIZE);
        stack.set_lists(lists_of(vec![rig(), ground(), body()]));
        let ground_added = stack.texts(SIZE);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowLeft);
        let new_list = stack.texts(SIZE);
        press(&mut stack, Key::Enter);

        for texts in [&before, &backpack_dropped, &ground_added] {
            assert_eq!(focused(texts), ["d25"]);
            assert_eq!(y_of(find(texts, "d25")), row_y(18));
            assert_eq!(y_of(find(texts, "d07")), row_y(0), "the scroll is kept");
        }
        assert_eq!(focused(&new_list), ["g00"], "a new id starts on row 0");
        assert_eq!(y_of(find(&new_list, "g00")), row_y(0), "and unscrolled");
        assert_eq!(moves(&mut stack), [(3025, ListId(3), ListId(4))]);
    }

    #[test]
    fn set_lists_reordering_the_lists_keeps_the_held_rows_list_by_id() {
        let mut stack = stack_of(vec![
            list(8, "A", rows_named("a", 1, 10)),
            list(3, "B", rows_named("b", 1, 20)),
        ]);
        press(&mut stack, Key::Enter);

        stack.set_lists(lists_of(vec![
            list(3, "B", rows_named("b", 1, 20)),
            list(8, "A", rows_named("a", 1, 10)),
        ]));
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);

        assert_eq!(moves(&mut stack), [(10, ListId(8), ListId(3))]);
    }

    #[test]
    fn set_lists_keeps_a_wheel_scrolled_lists_scroll() {
        let data = || lists_of(vec![list(1, "A", rows_named("R", 40, 100))]);
        let mut stack = MenuStack::new();
        stack.push_lists(data());

        stack.scroll(10.0);
        stack.set_lists(data());
        let kept = stack.texts(SIZE);

        assert!(!is_shown(&kept, "R00"));
        assert_eq!(y_of(find(&kept, "R10")), row_y(0));
        assert_eq!(stack.top_lists(), Some(&data()));
    }

    #[test]
    fn set_lists_clamps_each_kept_lists_focus_and_scroll() {
        let data = |a: usize, b: usize| {
            lists_of(vec![
                list(1, "A", rows_named("a", a, 100)),
                list(2, "B", rows_named("b", b, 200)),
            ])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(data(40, 40));
        presses(&mut stack, Key::ArrowDown, 30);
        press(&mut stack, Key::ArrowRight);
        presses(&mut stack, Key::ArrowDown, 5);

        stack.set_lists(data(25, 3));
        let focused_list = focused_labels(&stack);
        press(&mut stack, Key::ArrowLeft);
        let clamped_to_the_last_row = stack.texts(SIZE);
        stack.set_lists(data(15, 3));
        let scroll_clamped = stack.texts(SIZE);

        assert_eq!(focused_list, "b02");
        assert_eq!(focused(&clamped_to_the_last_row), ["a24"]);
        assert_eq!(y_of(find(&clamped_to_the_last_row, "a24")), 648.0);
        assert_eq!(y_of(find(&clamped_to_the_last_row, "a06")), row_y(0));
        assert_eq!(focused(&scroll_clamped), ["a14"]);
        assert_eq!(y_of(find(&scroll_clamped, "a00")), row_y(0));
        assert_eq!(y_of(find(&scroll_clamped, "a14")), row_y(14));
        assert_eq!(stack.top_lists(), Some(&data(15, 3)));
    }

    #[test]
    fn set_lists_with_the_focused_list_gone_focuses_the_same_position() {
        let list_of = |id: u32| {
            let name = ["", "a", "b", "c", "d"][id as usize];
            list(id, name, rows_named(name, 3, 10 * id))
        };
        let without = |gone: u32| lists_of((1..=4).filter(|&id| id != gone).map(list_of).collect());
        let on = |id: u32, row: usize| {
            let mut stack = stack_of((1..=4).map(list_of).collect());
            presses(&mut stack, Key::ArrowRight, id as usize - 1);
            presses(&mut stack, Key::ArrowDown, row);
            stack
        };

        let mut middle = on(3, 1);
        middle.set_lists(without(3));
        let middle_gone = focused_labels(&middle);

        let mut last = on(4, 2);
        last.set_lists(without(4));
        let last_gone = focused_labels(&last);

        let mut first = on(1, 1);
        first.set_lists(without(1));
        let first_gone = focused_labels(&first);

        let mut before_focus = on(3, 1);
        before_focus.set_lists(without(2));
        let earlier_gone = focused_labels(&before_focus);

        assert_eq!(middle_gone, "d00", "the list now at the same position");
        assert_eq!(last_gone, "c00", "clamped to the last list");
        assert_eq!(first_gone, "b00");
        assert_eq!(
            earlier_gone, "c01",
            "a list before the focus changes nothing"
        );
    }

    #[test]
    fn zero_lists_draw_nothing_and_escape_chooses_back() {
        let mut stack = MenuStack::new();
        stack.push_lists(with_back(Vec::new(), 99));

        let drawn = stack.texts(SIZE);
        for key in [
            Key::ArrowUp,
            Key::ArrowDown,
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::Enter,
        ] {
            press(&mut stack, key);
        }
        stack.click(over(0, 1, 0), SIZE);
        stack.right_click(over(0, 1, 0), SIZE);
        stack.hover(over(0, 1, 0), SIZE);
        stack.scroll(3.0);
        let quiet = stack.take_events();
        press(&mut stack, Key::Escape);
        let escaped = stack.take_events();
        stack.set_lists(with_back(vec![list(1, "A", rows_named("a", 2, 10))], 98));
        press(&mut stack, Key::ArrowDown);
        stack.set_lists(with_back(Vec::new(), 97));
        let emptied = stack.texts(SIZE);
        press(&mut stack, Key::Escape);
        let escaped_again = stack.take_events();
        stack.set_lists(with_back(vec![list(1, "A", rows_named("a", 2, 10))], 98));

        assert_eq!(drawn, []);
        assert_eq!(quiet, []);
        assert_eq!(escaped, [MenuEvent::Chosen(99)]);
        assert_eq!(emptied, []);
        assert_eq!(escaped_again, [MenuEvent::Chosen(97)]);
        assert_eq!(focused_labels(&stack), "a00");
    }

    #[test]
    fn set_lists_with_two_rows_sharing_an_item_moves_the_hold_to_the_first() {
        let data = || {
            lists_of(vec![
                list(
                    1,
                    "A",
                    vec![row("first", None, None, 7), row("second", None, None, 7)],
                ),
                list(2, "B", rows_named("b", 1, 20)),
            ])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(data());
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);
        let before = marked(&stack);

        stack.set_lists(data());
        let after = marked(&stack);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);

        assert_eq!(before, ["» second"]);
        assert_eq!(after, ["» first"]);
        assert_eq!(moves(&mut stack), [(7, ListId(1), ListId(2))]);
    }

    #[test]
    fn set_lists_dropping_the_held_list_and_an_earlier_one_keeps_focus_on_the_focused_id() {
        let list_of = |id: u32| {
            list(
                id,
                &format!("T{id}"),
                rows_named(&format!("r{id}_"), 3, id * 10),
            )
        };
        let mut stack = stack_of([10, 20, 30, 40].map(list_of).to_vec());
        press(&mut stack, Key::Enter);
        presses(&mut stack, Key::ArrowRight, 2);
        press(&mut stack, Key::ArrowDown);

        stack.set_lists(lists_of([20, 30].map(list_of).to_vec()));
        let released = marked(&stack);
        let on_30 = focused_labels(&stack);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);

        assert_eq!(released, Vec::<String>::new());
        assert_eq!(on_30, "r30_01");
        assert_eq!(moves(&mut stack), [(301, ListId(30), ListId(20))]);
    }

    #[test]
    fn set_lists_moving_focus_to_a_wheel_scrolled_list_reveals_its_focused_row() {
        let a = || list(1, "A", rows_named("a", 40, 100));
        let b = || list(2, "B", rows_named("b", 40, 200));
        let mut stack = stack_of(vec![a(), b()]);
        press(&mut stack, Key::ArrowRight);
        stack.scroll(10.0);
        press(&mut stack, Key::ArrowLeft);

        stack.set_lists(lists_of(vec![b()]));
        let texts = stack.texts(SIZE);

        assert_eq!(focused(&texts), ["b00"]);
        assert_eq!(y_of(find(&texts, "b00")), row_y(0));
    }

    #[test]
    fn scroll_moves_the_focused_list_and_keeps_the_remainder() {
        let mut stack = stack_of(vec![
            list(1, "A", rows_named("R", 40, 100)),
            list(2, "B", rows_named("S", 40, 200)),
        ]);

        stack.scroll(0.5);
        let half = stack.texts(SIZE);
        stack.scroll(0.5);
        let whole = stack.texts(SIZE);
        press(&mut stack, Key::ArrowRight);
        stack.scroll(3.0);
        let second_list = stack.texts(SIZE);
        stack.scroll(-100.0);
        let back_to_top = stack.texts(SIZE);
        stack.scroll(1000.0);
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

    use proptest::prelude::{any, prop_assert_eq, prop_assume};
    use proptest::strategy::Strategy;

    /// Needs a second row.
    const LOAD: u32 = 1;
    /// Needs nothing else.
    const UNLOAD: u32 = 2;
    const LOAD_LABEL: &str = "Load from stack";
    const PICKING_LOAD_FROM_MAGAZINE: &str = "» Load from stack: Magazine";

    fn action(label: &str, action: u32, target: ActionTarget) -> RowAction<u32> {
        RowAction {
            label: label.to_owned(),
            action,
            target,
        }
    }

    fn load() -> RowAction<u32> {
        action(LOAD_LABEL, LOAD, ActionTarget::AnotherRow)
    }

    fn unload() -> RowAction<u32> {
        action("Unload", UNLOAD, ActionTarget::Itself)
    }

    fn acting(mut row: ListRow<u32>, actions: Vec<RowAction<u32>>) -> ListRow<u32> {
        row.actions = actions;
        row
    }

    fn magazine(actions: Vec<RowAction<u32>>) -> ListRow<u32> {
        acting(row("Magazine", Some(2), Some("Holds 30."), 10), actions)
    }

    fn bandage() -> ListRow<u32> {
        row("Bandage", Some(3), None, 11)
    }

    /// The rig, list 7: the magazine with both actions, then a bandage with none.
    fn rig(rows: Vec<ListRow<u32>>) -> ItemList<u32> {
        list(7, "Rig", rows)
    }

    /// The backpack, list 8: rounds with no actions, then a flask that can be unloaded.
    fn backpack() -> ItemList<u32> {
        list(
            8,
            "Backpack",
            vec![
                row("Rounds", Some(60), None, 20),
                acting(row("Flask", Some(1), Some("Water."), 21), vec![unload()]),
            ],
        )
    }

    fn rig_and_backpack() -> Vec<ItemList<u32>> {
        vec![
            rig(vec![magazine(vec![load(), unload()]), bandage()]),
            backpack(),
        ]
    }

    fn rig_with(rows: Vec<ListRow<u32>>) -> ItemLists<u32> {
        lists_of(vec![rig(rows), backpack()])
    }

    fn rb_stack() -> MenuStack<u32> {
        stack_of(rig_and_backpack())
    }

    fn action_picked(
        action: u32,
        item: u32,
        list: u32,
        target: Option<(u32, u32)>,
    ) -> MenuEvent<u32> {
        MenuEvent::ActionPicked {
            action,
            item,
            list: ListId(list),
            target: target.map(|(item, list)| RowRef {
                item,
                list: ListId(list),
            }),
        }
    }

    /// What of a text the shell decides: its anchor, offset, font size and colour.
    fn shape(texts: &[ScreenText], text: &str) -> (Anchor, [f32; 2], f32, [u8; 4]) {
        let t = find(texts, text);
        (t.anchor, t.offset, t.size, t.color)
    }

    /// The left of the first list's action list is 16 points off the list: 288 - 16 - 1280.
    const LEFT_OF_FIRST: f32 = -1008.0;
    /// The second of two lists starts at 672 and is 320 wide: 672 + 320 + 16.
    const RIGHT_OF_SECOND: f32 = 1008.0;

    #[test]
    fn space_or_a_right_click_shows_the_rows_actions_in_the_tooltips_place() {
        let mut by_space = rb_stack();
        let closed = by_space.texts(SIZE);
        press(&mut by_space, Key::Space);
        let by_space_texts = by_space.texts(SIZE);
        let mut by_click = rb_stack();
        by_click.right_click(over(0, 2, 0), SIZE);
        let by_click_texts = by_click.texts(SIZE);
        let mut on_the_flask = rb_stack();
        on_the_flask.right_click(over(1, 2, 1), SIZE);
        let flask = on_the_flask.texts(SIZE);

        assert!(!is_shown(&closed, LOAD_LABEL));
        assert!(
            is_shown(&closed, "Holds 30."),
            "the tooltip shows while closed"
        );
        for texts in [&by_space_texts, &by_click_texts] {
            assert_eq!(
                shape(texts, LOAD_LABEL),
                (
                    Anchor::Right,
                    [LEFT_OF_FIRST, row_y(0) - 360.0],
                    18.0,
                    FOCUS
                )
            );
            assert_eq!(
                shape(texts, "Unload"),
                (
                    Anchor::Right,
                    [LEFT_OF_FIRST, row_y(1) - 360.0],
                    18.0,
                    COLOR
                )
            );
        }
        assert_eq!(
            shape(&flask, "Unload"),
            (
                Anchor::Left,
                [RIGHT_OF_SECOND, row_y(1) - 360.0],
                18.0,
                FOCUS
            )
        );
        assert!(
            focused(&flask).contains(&"Flask"),
            "the right click focused the row"
        );
        assert_eq!(by_space.take_events(), []);
        assert_eq!(by_click.take_events(), []);
    }

    #[test]
    fn a_row_with_no_actions_or_an_empty_list_opens_nothing() {
        let mut stack = stack_of(vec![
            rig(vec![magazine(vec![load(), unload()]), bandage()]),
            list(9, "Ground", Vec::new()),
        ]);
        press(&mut stack, Key::ArrowDown);
        let on_bandage = stack.texts(SIZE);

        press(&mut stack, Key::Space);
        let after_space = stack.texts(SIZE);
        stack.right_click(over(0, 2, 1), SIZE);
        let after_right_click = stack.texts(SIZE);
        stack.right_click([5.0, 5.0], SIZE);
        stack.right_click(over(0, 2, 7), SIZE);
        let after_no_row = stack.texts(SIZE);
        press(&mut stack, Key::ArrowRight);
        let on_empty = stack.texts(SIZE);
        press(&mut stack, Key::Space);
        stack.right_click(over(1, 2, 0), SIZE);
        let after_empty = stack.texts(SIZE);
        let silent = stack.take_events();
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::ArrowUp);
        press(&mut stack, Key::Space);
        let on_magazine = stack.texts(SIZE);

        assert_eq!(after_space, on_bandage);
        assert_eq!(after_right_click, on_bandage);
        assert_eq!(after_no_row, on_bandage);
        assert_eq!(after_empty, on_empty);
        assert_eq!(silent, []);
        assert!(
            is_shown(&on_magazine, LOAD_LABEL),
            "the magazine row does open its actions"
        );
    }

    #[test]
    fn picking_an_itself_action_by_key_or_click_sends_action_row_and_list_and_changes_no_rows() {
        let data = lists_of(rig_and_backpack());
        let mut by_key = MenuStack::new();
        by_key.push_lists(data.clone());
        press(&mut by_key, Key::Space);
        press(&mut by_key, Key::ArrowDown);
        let on_unload = find(&by_key.texts(SIZE), "Unload").color;
        by_key.on_key(Input::Key(Key::Enter), true, true);
        let after_repeat = (
            by_key.take_events(),
            is_shown(&by_key.texts(SIZE), "Unload"),
        );
        press(&mut by_key, Key::Enter);
        let by_key_texts = by_key.texts(SIZE);
        let by_key_events = by_key.take_events();
        let mut by_click = MenuStack::new();
        by_click.push_lists(data.clone());
        by_click.right_click(over(0, 2, 0), SIZE);
        by_click.click([172.0, row_y(1)], SIZE);
        let by_click_texts = by_click.texts(SIZE);
        let by_click_events = by_click.take_events();
        let mut on_the_flask = MenuStack::new();
        on_the_flask.push_lists(data.clone());
        on_the_flask.right_click(over(1, 2, 1), SIZE);
        on_the_flask.click([1108.0, row_y(1)], SIZE);
        let flask_events = on_the_flask.take_events();

        assert_eq!(on_unload, FOCUS);
        assert_eq!(after_repeat, (vec![], true), "a repeat picks nothing");
        assert_eq!(by_key_events, [action_picked(UNLOAD, 10, 7, None)]);
        assert_eq!(by_click_events, [action_picked(UNLOAD, 10, 7, None)]);
        assert_eq!(flask_events, [action_picked(UNLOAD, 21, 8, None)]);
        for texts in [&by_key_texts, &by_click_texts] {
            assert!(!is_shown(texts, "Unload"), "picking closes the list");
            assert!(!is_shown(texts, LOAD_LABEL));
        }
        assert_eq!(marked(&by_key), Vec::<String>::new());
        assert_eq!(by_key.top_lists(), Some(&data), "the shell moves no row");
        assert_eq!(by_click.top_lists(), Some(&data));
    }

    #[test]
    fn an_another_row_action_then_a_row_in_another_list_sends_both_rows_and_lists() {
        let data = lists_of(rig_and_backpack());
        let mut by_key = MenuStack::new();
        by_key.push_lists(data.clone());
        press(&mut by_key, Key::Space);
        press(&mut by_key, Key::Enter);
        let started = (
            by_key.take_events(),
            marked(&by_key),
            is_shown(&by_key.texts(SIZE), "Unload"),
        );
        by_key.on_key(Input::Key(Key::Enter), true, true);
        let after_repeat = (by_key.take_events(), marked(&by_key));
        press(&mut by_key, Key::ArrowRight);
        press(&mut by_key, Key::Enter);
        let by_key_done = (by_key.take_events(), marked(&by_key));
        let mut by_click = MenuStack::new();
        by_click.push_lists(data.clone());
        by_click.right_click(over(0, 2, 0), SIZE);
        by_click.click([172.0, row_y(0)], SIZE);
        let click_started = (by_click.take_events(), marked(&by_click));
        by_click.click(over(1, 2, 0), SIZE);
        let by_click_done = (by_click.take_events(), marked(&by_click));

        let picking = vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()];
        assert_eq!(started, (vec![], picking.clone(), false));
        assert_eq!(after_repeat, (vec![], picking.clone()));
        assert_eq!(click_started, (vec![], picking));
        let expected = vec![action_picked(LOAD, 10, 7, Some((20, 8)))];
        assert_eq!(by_key_done, (expected.clone(), vec![]));
        assert_eq!(by_click_done, (expected, vec![]));
        assert_eq!(by_key.top_lists(), Some(&data), "the shell moves no row");
    }

    #[test]
    fn escape_or_right_click_during_a_target_pick_sends_nothing_and_focuses_the_source_row() {
        let cancelled_by = |cancel: &dyn Fn(&mut MenuStack<u32>)| {
            let mut stack = MenuStack::new();
            stack.push_lists(with_back(rig_and_backpack(), 99));
            press(&mut stack, Key::Space);
            press(&mut stack, Key::Enter);
            press(&mut stack, Key::ArrowRight);
            press(&mut stack, Key::ArrowDown);
            let picking = marked(&stack);
            cancel(&mut stack);
            (
                picking,
                marked(&stack),
                stack.take_events(),
                focused_labels(&stack),
            )
        };

        let by_escape = cancelled_by(&|stack| press(stack, Key::Escape));
        let by_right_click = cancelled_by(&|stack| stack.right_click(over(1, 2, 1), SIZE));

        let expected = (
            vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()],
            Vec::<String>::new(),
            vec![],
            "Magazine,2".to_owned(),
        );
        assert_eq!(by_escape, expected);
        assert_eq!(by_right_click, expected);
    }

    /// A row's label, count and tooltip as the property test varies them.
    type Spec = (String, Option<u32>, Option<String>);

    fn specs() -> impl Strategy<Value = Vec<Spec>> {
        prop::collection::vec(
            (
                "[a-z0-9 ]{0,10}",
                prop::option::of(any::<u32>()),
                prop::option::of("[a-z0-9 ]{0,10}"),
            ),
            160,
        )
    }

    /// Lists `0..` of `sizes` rows, every row offering "Act1" (itself) and "Act2" (another row),
    /// whose label, count and tooltip are read from `specs` by position. Items are
    /// `list * 100 + row`.
    fn acting_lists(sizes: &[usize], specs: &[Spec]) -> ItemLists<u32> {
        lists_of(
            sizes
                .iter()
                .enumerate()
                .map(|(at, &rows)| {
                    list(
                        at as u32,
                        &format!("T{at}"),
                        (0..rows)
                            .map(|index| {
                                let (label, count, tip) = &specs[at * 40 + index];
                                let tip = tip.as_ref().map(|tip| format!("t{tip}"));
                                acting(
                                    row(
                                        &format!("r{label}"),
                                        *count,
                                        tip.as_deref(),
                                        (at * 100 + index) as u32,
                                    ),
                                    vec![
                                        action("Act1", 1, ActionTarget::Itself),
                                        action("Act2", 2, ActionTarget::AnotherRow),
                                    ],
                                )
                            })
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    proptest! {
        #[test]
        fn set_lists_with_changed_counts_keeps_an_open_action_list_or_target_pick_and_its_focus(
            sizes in prop::collection::vec(0usize..=40, 1..=4),
            before in specs(),
            after in specs(),
            source in (0usize..4, 0usize..40),
            picking in any::<bool>(),
            moved in (0usize..4, 0usize..45),
        ) {
            let lists = sizes.len();
            let source_list = source.0 % lists;
            prop_assume!(sizes[source_list] > 0);
            let source_row = source.1 % sizes[source_list];
            let source_item = (source_list * 100 + source_row) as u32;
            let mut stack = MenuStack::new();
            stack.push_lists(acting_lists(&sizes, &before));
            presses(&mut stack, Key::ArrowRight, source_list);
            presses(&mut stack, Key::ArrowDown, source_row);
            press(&mut stack, Key::Space);
            press(&mut stack, Key::ArrowDown);
            let mut pick_focus = None;
            if picking {
                press(&mut stack, Key::Enter);
                let to = (source_list + moved.0) % lists;
                presses(&mut stack, Key::ArrowRight, moved.0);
                presses(&mut stack, Key::ArrowDown, moved.1);
                let rows = sizes[to];
                let was = if to == source_list { source_row } else { 0 };
                pick_focus = (rows > 0).then(|| (to, (was + moved.1) % rows));
            }
            let settled = stack.texts(SIZE);
            if !picking {
                prop_assert!(is_shown(&settled, "Act2"), "the action list is open");
                prop_assert_eq!(find(&settled, "Act2").color, FOCUS);
            }
            prop_assert_eq!(stack.take_events(), vec![]);

            stack.set_lists(acting_lists(&sizes, &after));

            prop_assert_eq!(stack.take_events(), vec![]);
            if picking {
                press(&mut stack, Key::Enter);
                let events = stack.take_events();
                match pick_focus {
                    Some((list_at, row_at)) if (list_at, row_at) != (source_list, source_row) => {
                        prop_assert_eq!(
                            events,
                            vec![action_picked(
                                2,
                                source_item,
                                source_list as u32,
                                Some(((list_at * 100 + row_at) as u32, list_at as u32)),
                            )]
                        );
                    }
                    Some(_) => prop_assert_eq!(events, vec![]),
                    None => {
                        prop_assert_eq!(events, vec![]);
                        press(&mut stack, Key::Escape);
                        let label = format!("r{}", after[source_list * 40 + source_row].0);
                        prop_assert!(
                            focused(&stack.texts(SIZE)).contains(&label.as_str()),
                            "Escape focuses the source row, so the pick was still on"
                        );
                    }
                }
            } else {
                let texts = stack.texts(SIZE);
                prop_assert!(is_shown(&texts, "Act1") && is_shown(&texts, "Act2"));
                prop_assert_eq!(find(&texts, "Act2").color, FOCUS);
                press(&mut stack, Key::Enter);
                prop_assert_eq!(stack.take_events(), vec![]);
                let label = format!("r{}", after[source_list * 40 + source_row].0);
                prop_assert_eq!(marked(&stack), vec![format!("» Act2: {label}")]);
            }
        }
    }

    #[test]
    fn set_lists_without_the_source_row_or_its_action_ends_the_pick_and_sends_nothing() {
        let picking = || {
            let mut stack = rb_stack();
            press(&mut stack, Key::Space);
            press(&mut stack, Key::Enter);
            stack
        };
        let cases = [
            ("the list is gone", lists_of(vec![backpack()])),
            ("the row is gone", rig_with(vec![bandage()])),
            (
                "the action is gone",
                rig_with(vec![magazine(vec![unload()]), bandage()]),
            ),
            (
                "the row has no actions",
                rig_with(vec![magazine(vec![]), bandage()]),
            ),
        ];

        let mut kept = picking();
        kept.set_lists(rig_with(vec![magazine(vec![load(), unload()]), bandage()]));
        let kept_marks = marked(&kept);
        for (case, data) in cases {
            let mut stack = picking();
            let before = marked(&stack);
            stack.set_lists(data);
            let after = (marked(&stack), stack.take_events());
            press(&mut stack, Key::Enter);
            press(&mut stack, Key::Enter);
            let later = stack.take_events();

            assert_eq!(before, [PICKING_LOAD_FROM_MAGAZINE], "{case}");
            assert_eq!(after, (vec![], vec![]), "{case}");
            assert_eq!(later, [], "{case}: no later key sends the action");
        }
        assert_eq!(kept_marks, [PICKING_LOAD_FROM_MAGAZINE]);
    }

    #[test]
    fn while_actions_are_open_up_down_wrap_and_left_right_wheel_and_escape_back_do_nothing() {
        let mut stack = MenuStack::new();
        stack.push_lists(with_back(rig_and_backpack(), 99));
        let on_action = |stack: &MenuStack<u32>| -> String {
            let texts = stack.texts(SIZE);
            [LOAD_LABEL, "Unload"]
                .into_iter()
                .filter(|label| find(&texts, label).color == FOCUS)
                .collect::<Vec<_>>()
                .join(",")
        };
        press(&mut stack, Key::Space);
        let mut seen = vec![on_action(&stack)];

        for key in [Key::ArrowUp, Key::ArrowDown, Key::ArrowDown, Key::ArrowDown] {
            press(&mut stack, key);
            seen.push(on_action(&stack));
        }
        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::ArrowRight);
        stack.scroll(5.0);
        let after_inert_keys = (
            on_action(&stack),
            focused(&stack.texts(SIZE)).contains(&"Magazine"),
        );
        let silent = stack.take_events();
        press(&mut stack, Key::Escape);
        let after_escape = (
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            stack.take_events(),
        );
        let mut long = MenuStack::new();
        long.push_lists(lists_of(vec![list(
            1,
            "A",
            (0..40)
                .map(|i| acting(row(&format!("r{i:02}"), None, None, i), vec![unload()]))
                .collect(),
        )]));
        press(&mut long, Key::Space);
        long.scroll(5.0);
        let after_wheel = long.texts(SIZE);

        assert_eq!(
            seen,
            [LOAD_LABEL, "Unload", LOAD_LABEL, "Unload", LOAD_LABEL]
        );
        assert_eq!(after_inert_keys, (LOAD_LABEL.to_owned(), true));
        assert_eq!(silent, []);
        assert_eq!(
            after_escape,
            (false, vec![]),
            "Escape closes and is not back"
        );
        assert_eq!(
            y_of(find(&after_wheel, "r00")),
            row_y(0),
            "the rows did not scroll"
        );
        assert!(is_shown(&after_wheel, "Unload"));
    }

    #[test]
    fn escape_space_right_click_or_a_click_outside_closes_the_actions_and_sends_nothing() {
        let closed_by = |close: &dyn Fn(&mut MenuStack<u32>)| {
            let mut stack = MenuStack::new();
            stack.push_lists(with_back(rig_and_backpack(), 99));
            press(&mut stack, Key::Space);
            let was_open = is_shown(&stack.texts(SIZE), LOAD_LABEL);
            close(&mut stack);
            let texts = stack.texts(SIZE);
            (
                was_open,
                is_shown(&texts, LOAD_LABEL) || is_shown(&texts, "Unload"),
                stack.take_events(),
                marked(&stack),
                focused_labels(&stack),
            )
        };
        let expected = (
            true,
            false,
            vec![],
            Vec::<String>::new(),
            "Magazine,2".to_owned(),
        );

        let by_escape = closed_by(&|stack| press(stack, Key::Escape));
        let by_space = closed_by(&|stack| press(stack, Key::Space));
        let by_right_click = closed_by(&|stack| stack.right_click(over(0, 2, 0), SIZE));
        let by_right_click_elsewhere = closed_by(&|stack| stack.right_click(over(1, 2, 1), SIZE));
        let by_click_on_a_row = closed_by(&|stack| stack.click(over(1, 2, 0), SIZE));
        let by_click_on_nothing = closed_by(&|stack| stack.click([5.0, 5.0], SIZE));

        assert_eq!(by_escape, expected);
        assert_eq!(by_space, expected);
        assert_eq!(by_right_click, expected);
        assert_eq!(by_right_click_elsewhere, expected);
        assert_eq!(by_click_on_a_row, expected);
        assert_eq!(by_click_on_nothing, expected);
    }

    #[test]
    fn set_lists_keeps_the_focused_action_by_value_and_closes_when_the_row_loses_its_actions() {
        let colour_of = |stack: &MenuStack<u32>, label: &str| find(&stack.texts(SIZE), label).color;
        let mut stack = rb_stack();
        press(&mut stack, Key::Space);
        press(&mut stack, Key::ArrowDown);

        stack.set_lists(rig_with(vec![magazine(vec![unload(), load()]), bandage()]));
        let reordered = (
            colour_of(&stack, "Unload"),
            colour_of(&stack, LOAD_LABEL),
            find(&stack.texts(SIZE), "Unload").offset[1],
        );
        stack.set_lists(rig_with(vec![magazine(vec![load()]), bandage()]));
        let clamped = (
            colour_of(&stack, LOAD_LABEL),
            is_shown(&stack.texts(SIZE), "Unload"),
        );
        stack.set_lists(rig_with(vec![magazine(vec![]), bandage()]));
        let lost_actions = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        stack.set_lists(rig_with(vec![magazine(vec![load(), unload()]), bandage()]));
        let not_reopened = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        let mut closed_by_the_data = Vec::new();
        for data in [lists_of(vec![backpack()]), rig_with(vec![bandage()])] {
            let mut other = rb_stack();
            press(&mut other, Key::Space);
            other.set_lists(data);
            closed_by_the_data.push((
                is_shown(&other.texts(SIZE), LOAD_LABEL),
                other.take_events(),
            ));
        }

        assert_eq!(reordered, (FOCUS, COLOR, row_y(0) - 360.0));
        assert_eq!(clamped, (FOCUS, false));
        assert!(!lost_actions);
        assert!(!not_reopened);
        assert_eq!(closed_by_the_data, [(false, vec![]), (false, vec![])]);
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn a_target_in_the_source_rows_own_list_is_valid() {
        let data = lists_of(rig_and_backpack());
        let mut by_key = MenuStack::new();
        by_key.push_lists(data.clone());
        press(&mut by_key, Key::Space);
        press(&mut by_key, Key::Enter);
        press(&mut by_key, Key::ArrowDown);
        press(&mut by_key, Key::Enter);
        let mut by_click = MenuStack::new();
        by_click.push_lists(data);
        by_click.right_click(over(0, 2, 0), SIZE);
        by_click.click([172.0, row_y(0)], SIZE);
        by_click.click(over(0, 2, 1), SIZE);

        let expected = vec![action_picked(LOAD, 10, 7, Some((11, 7)))];
        assert_eq!(by_key.take_events(), expected);
        assert_eq!(by_click.take_events(), expected);
        assert_eq!(marked(&by_key), Vec::<String>::new());
    }

    #[test]
    fn picking_the_source_row_itself_releases_and_sends_nothing() {
        let released_by = |release: &dyn Fn(&mut MenuStack<u32>)| {
            let mut stack = rb_stack();
            press(&mut stack, Key::Space);
            press(&mut stack, Key::Enter);
            let was = marked(&stack);
            release(&mut stack);
            (
                was,
                marked(&stack),
                stack.take_events(),
                is_shown(&stack.texts(SIZE), LOAD_LABEL),
            )
        };
        let expected = (
            vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()],
            Vec::<String>::new(),
            vec![],
            false,
        );

        let by_enter = released_by(&|stack| press(stack, Key::Enter));
        let by_click = released_by(&|stack| stack.click(over(0, 2, 0), SIZE));

        assert_eq!(by_enter, expected);
        assert_eq!(by_click, expected);
    }

    #[test]
    fn enter_on_an_empty_list_or_a_click_on_no_row_keeps_picking() {
        let mut stack = stack_of(vec![
            rig(vec![magazine(vec![load()]), bandage()]),
            list(9, "Ground", Vec::new()),
        ]);
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        let started = marked(&stack);
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::Enter);
        let on_empty_list = (marked(&stack), stack.take_events());
        stack.click(over(1, 2, 0), SIZE);
        stack.click([5.0, 5.0], SIZE);
        stack.click(over(0, 2, 7), SIZE);
        let on_no_row = (marked(&stack), stack.take_events());
        stack.click(over(0, 2, 1), SIZE);
        let placed = (marked(&stack), stack.take_events());

        let picking = vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()];
        assert_eq!(started, picking);
        assert_eq!(on_empty_list, (picking.clone(), vec![]));
        assert_eq!(on_no_row, (picking, vec![]));
        assert_eq!(
            placed,
            (vec![], vec![action_picked(LOAD, 10, 7, Some((11, 7)))])
        );
    }

    #[test]
    fn with_a_move_hold_space_does_nothing_and_a_right_click_releases() {
        let mut stack = rb_stack();
        press(&mut stack, Key::Enter);
        let held = marked(&stack);

        press(&mut stack, Key::Space);
        let after_space = (
            marked(&stack),
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            stack.take_events(),
        );
        stack.right_click(over(0, 2, 0), SIZE);
        let after_right_click = (
            marked(&stack),
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            stack.take_events(),
        );
        press(&mut stack, Key::Space);
        let reopened = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        assert_eq!(held, ["» Magazine"]);
        assert_eq!(after_space, (vec!["» Magazine".to_owned()], false, vec![]));
        assert_eq!(after_right_click, (vec![], false, vec![]));
        assert!(reopened, "with nothing held, Space opens the actions");
    }

    #[test]
    fn the_held_row_shows_the_action_label_only_during_a_target_pick() {
        let mut stack = rb_stack();

        press(&mut stack, Key::Enter);
        let moving = marked(&stack);
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        let picking = marked(&stack);
        let texts = stack.texts(SIZE);

        assert_eq!(moving, ["» Magazine"]);
        assert_eq!(picking, [PICKING_LOAD_FROM_MAGAZINE]);
        let held = find(&texts, PICKING_LOAD_FROM_MAGAZINE);
        assert_eq!(held.anchor, Anchor::Left, "still a left-aligned label");
        assert_eq!(
            held.color, FOCUS,
            "the focused held row keeps the focus colour"
        );
        assert!(is_shown(&texts, "2"), "the count is still drawn");
    }

    #[test]
    fn actions_draw_left_of_the_first_list_and_right_of_others_and_hide_the_tooltip() {
        let three = || {
            stack_of(
                [("a", 1), ("b", 2), ("c", 3)]
                    .map(|(name, item)| {
                        list(
                            item,
                            name,
                            vec![acting(
                                row(name, None, Some(&format!("tip {name}")), item),
                                vec![unload()],
                            )],
                        )
                    })
                    .to_vec(),
            )
        };
        let places = [
            (Anchor::Right, -1200.0, "tip a"),
            (Anchor::Left, 816.0, "tip b"),
            (Anchor::Left, 1200.0, "tip c"),
        ];

        for (at, (anchor, x, tip)) in places.into_iter().enumerate() {
            let mut stack = three();
            presses(&mut stack, Key::ArrowRight, at);
            let closed = stack.texts(SIZE);
            press(&mut stack, Key::Space);
            let open = stack.texts(SIZE);
            press(&mut stack, Key::Escape);
            let again = stack.texts(SIZE);

            assert!(is_shown(&closed, tip), "{tip} shows while closed");
            assert_eq!(
                shape(&open, "Unload"),
                (anchor, [x, row_y(0) - 360.0], 18.0, FOCUS),
                "list {at}"
            );
            assert!(!is_shown(&open, tip), "{tip} is hidden while open");
            assert!(is_shown(&again, tip), "{tip} returns when closed");
        }
    }

    #[test]
    fn an_action_list_near_the_bottom_moves_up_inside_the_band() {
        let mut stack = stack_of(vec![list(
            1,
            "A",
            (0..20)
                .map(|i| {
                    acting(
                        row(&format!("r{i:02}"), None, None, i),
                        vec![load(), unload()],
                    )
                })
                .collect(),
        )]);
        // A single list starts at 480: 480 - 16 - 1280.
        let left = -816.0;
        presses(&mut stack, Key::ArrowDown, 16);
        press(&mut stack, Key::Space);
        let fits = stack.texts(SIZE);
        press(&mut stack, Key::Escape);
        presses(&mut stack, Key::ArrowDown, 2);
        press(&mut stack, Key::Space);
        let too_low = stack.texts(SIZE);

        assert_eq!(
            shape(&fits, LOAD_LABEL),
            (Anchor::Right, [left, 584.0 - 360.0], 18.0, FOCUS)
        );
        assert_eq!(y_of(find(&fits, "Unload")), 616.0);
        assert_eq!(
            shape(&too_low, LOAD_LABEL),
            (Anchor::Right, [left, 616.0 - 360.0], 18.0, FOCUS)
        );
        assert_eq!(
            y_of(find(&too_low, "Unload")),
            648.0,
            "the last action ends at the band's bottom, 664"
        );
        assert_eq!(y_of(find(&too_low, "r18")), row_y(18), "the rows stay put");
    }

    #[test]
    fn hover_focuses_an_action_and_elsewhere_changes_nothing_while_open() {
        let mut stack = rb_stack();
        press(&mut stack, Key::Space);
        let colours = |stack: &MenuStack<u32>| {
            let texts = stack.texts(SIZE);
            (
                find(&texts, LOAD_LABEL).color,
                find(&texts, "Unload").color,
                focused(&texts).contains(&"Magazine"),
            )
        };

        stack.hover([172.0, row_y(1)], SIZE);
        let on_unload = colours(&stack);
        stack.hover(over(1, 2, 1), SIZE);
        stack.hover([5.0, 5.0], SIZE);
        stack.hover(over(0, 2, 7), SIZE);
        let elsewhere = colours(&stack);
        stack.hover([172.0, row_y(0)], SIZE);
        let on_load = colours(&stack);
        stack.hover([172.0, row_y(1)], SIZE);
        press(&mut stack, Key::Enter);

        assert_eq!(on_unload, (COLOR, FOCUS, true));
        assert_eq!(elsewhere, (COLOR, FOCUS, true));
        assert_eq!(on_load, (FOCUS, COLOR, true));
        assert_eq!(stack.take_events(), [action_picked(UNLOAD, 10, 7, None)]);
    }

    #[test]
    fn actions_of_a_row_moved_above_the_scroll_stay_inside_the_band() {
        let rows = |order: Vec<u32>| -> Vec<ListRow<u32>> {
            order
                .into_iter()
                .map(|i| {
                    acting(
                        row(&format!("r{i:02}"), None, None, i),
                        vec![load(), unload()],
                    )
                })
                .collect()
        };
        let mut stack = stack_of(vec![list(1, "A", rows((0..40).collect()))]);
        presses(&mut stack, Key::ArrowDown, 39);
        press(&mut stack, Key::Space);
        stack.texts(SIZE);
        let moved: Vec<u32> = std::iter::once(39).chain(0..39).collect();

        stack.set_lists(lists_of(vec![list(1, "A", rows(moved))]));
        let open = stack.visible_rows(SIZE);
        press(&mut stack, Key::Escape);
        let closed = stack.visible_rows(SIZE);

        let added: Vec<Rect> = open
            .into_iter()
            .filter(|rect| !closed.contains(rect))
            .collect();
        assert_eq!(added.len(), 2, "the action list is still open");
        for rect in added {
            assert!(rect.min[1] >= 56.0, "{rect:?} is above the top band");
            assert!(rect.max[1] <= SIZE[1] - 56.0, "{rect:?} is below the band");
        }
    }

    #[test]
    fn renaming_the_pending_action_changes_the_held_rows_mark() {
        let mut stack = rb_stack();
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        let renamed = action("Load rounds", LOAD, ActionTarget::AnotherRow);

        stack.set_lists(rig_with(vec![magazine(vec![renamed, unload()]), bandage()]));

        assert_eq!(marked(&stack), ["» Load rounds: Magazine"]);
    }

    fn new_row() -> ListRow<u32> {
        row("New", None, None, 12)
    }

    #[test]
    fn a_row_inserted_before_the_magazine_keeps_its_actions_open_on_the_magazine() {
        let mut stack = rb_stack();
        press(&mut stack, Key::Space);

        stack.set_lists(rig_with(vec![
            new_row(),
            magazine(vec![load(), unload()]),
            bandage(),
        ]));
        let texts = stack.texts(SIZE);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);

        assert_eq!(
            shape(&texts, LOAD_LABEL),
            (
                Anchor::Right,
                [LEFT_OF_FIRST, row_y(1) - 360.0],
                18.0,
                FOCUS
            ),
            "the actions follow the magazine to its new row"
        );
        assert_eq!(stack.take_events(), [action_picked(UNLOAD, 10, 7, None)]);
    }

    #[test]
    fn a_row_inserted_before_the_source_row_keeps_the_target_pick_on_the_magazine() {
        let inserted = || rig_with(vec![new_row(), magazine(vec![load(), unload()]), bandage()]);
        let mut cancelled = rb_stack();
        press(&mut cancelled, Key::Space);
        press(&mut cancelled, Key::Enter);
        cancelled.set_lists(inserted());
        let still_picking = marked(&cancelled);
        press(&mut cancelled, Key::Escape);
        let after_escape = (focused_labels(&cancelled), cancelled.take_events());
        let mut placed = rb_stack();
        press(&mut placed, Key::Space);
        press(&mut placed, Key::Enter);
        placed.set_lists(inserted());
        press(&mut placed, Key::ArrowRight);
        press(&mut placed, Key::Enter);

        assert_eq!(still_picking, [PICKING_LOAD_FROM_MAGAZINE]);
        assert_eq!(after_escape, ("Magazine,2".to_owned(), vec![]));
        assert_eq!(
            placed.take_events(),
            [action_picked(LOAD, 10, 7, Some((20, 8)))]
        );
    }

    #[test]
    fn a_right_click_over_another_list_during_a_target_pick_focuses_the_source_row() {
        let mut stack = rb_stack();
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        let picking = marked(&stack);

        stack.right_click(over(1, 2, 1), SIZE);

        assert_eq!(picking, [PICKING_LOAD_FROM_MAGAZINE]);
        assert_eq!(stack.take_events(), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
        assert_eq!(focused_labels(&stack), "Magazine,2");
        assert!(!is_shown(&stack.texts(SIZE), LOAD_LABEL), "nothing opened");
    }

    #[test]
    fn repeats_do_not_open_pick_or_place() {
        let repeat = |stack: &mut MenuStack<u32>, key| stack.on_key(Input::Key(key), true, true);
        let mut stack = rb_stack();

        repeat(&mut stack, Key::Space);
        let repeat_space = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        press(&mut stack, Key::Space);
        repeat(&mut stack, Key::Enter);
        let open_after_repeat = (
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            marked(&stack),
            stack.take_events(),
        );
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowRight);
        repeat(&mut stack, Key::Enter);
        let picking_after_repeat = (marked(&stack), stack.take_events());
        press(&mut stack, Key::Enter);

        assert!(!repeat_space);
        assert_eq!(open_after_repeat, (true, vec![], vec![]));
        assert_eq!(
            picking_after_repeat,
            (vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()], vec![])
        );
        assert_eq!(
            stack.take_events(),
            [action_picked(LOAD, 10, 7, Some((20, 8)))],
            "a real Enter still places"
        );
    }

    #[test]
    fn a_right_click_on_a_row_without_actions_focuses_it_and_on_empty_space_changes_nothing() {
        let mut stack = rb_stack();

        stack.right_click(over(0, 2, 1), SIZE);
        let on_bandage = (focused_labels(&stack), stack.texts(SIZE));
        stack.right_click(over(1, 2, 7), SIZE);
        let on_space = (focused_labels(&stack), stack.texts(SIZE));
        stack.right_click(over(0, 2, 0), SIZE);
        let on_magazine = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        assert_eq!(on_bandage.0, "Bandage,3");
        assert!(!is_shown(&on_bandage.1, LOAD_LABEL));
        assert!(!is_shown(&on_bandage.1, "Unload"));
        assert_eq!(on_space, on_bandage);
        assert!(on_magazine, "a row with actions still opens them");
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn actions_on_a_row_in_a_scrolled_list_lie_inside_the_band() {
        let mut stack = stack_of(vec![list(
            1,
            "A",
            (0..40)
                .map(|i| {
                    acting(
                        row(&format!("r{i:02}"), None, None, i),
                        vec![load(), unload()],
                    )
                })
                .collect(),
        )]);
        stack.scroll(30.0);
        let closed = stack.visible_rows(SIZE);

        let mut extras = Vec::new();
        for visible_row in [0, 9, 18] {
            stack.hover(over(0, 1, visible_row), SIZE);
            press(&mut stack, Key::Space);
            let open = stack.visible_rows(SIZE);
            press(&mut stack, Key::Escape);
            let added: Vec<Rect> = open
                .into_iter()
                .filter(|rect| !closed.contains(rect))
                .collect();
            extras.push((visible_row, added));
        }

        for (visible_row, added) in extras {
            assert_eq!(added.len(), 2, "row {visible_row}");
            for rect in added {
                assert!(rect.min[1] >= 56.0, "row {visible_row}: {rect:?}");
                assert!(rect.max[1] <= SIZE[1] - 56.0, "row {visible_row}: {rect:?}");
            }
        }
    }

    /// The side of a grid cell when the screen holds at most 16 grid columns beside at most one
    /// rows list: the ceiling.
    const CELL: f32 = 48.0;
    /// The top of every grid: the title band.
    const GRID_TOP: f32 = 56.0;

    /// A grid row: `label` and `item`, covering `width` by `height` cells from `column`, `top`.
    fn cell_row(
        label: &str,
        item: u32,
        column: u16,
        top: u16,
        width: u16,
        height: u16,
    ) -> ListRow<u32> {
        ListRow {
            cell: Some(GridCell {
                at: GridPos { column, row: top },
                width,
                height,
            }),
            ..row(label, None, None, item)
        }
    }

    fn with_tooltip(mut item: ListRow<u32>, tooltip: &str) -> ListRow<u32> {
        item.tooltip = Some(tooltip.to_owned());
        item
    }

    fn grid_list(id: u32, title: &str, width: u16, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
        ItemList {
            layout: ListLayout::Grid { width },
            ..list(id, title, rows)
        }
    }

    fn pos(column: u16, row: u16) -> GridPos {
        GridPos { column, row }
    }

    fn rect_of(min: [f32; 2], max: [f32; 2]) -> Rect {
        Rect { min, max }
    }

    /// The centre of cell `column`, `top` of a grid of 48-point cells whose left edge is `left`.
    fn over_cell(left: f32, column: u16, top: u16) -> [f32; 2] {
        [
            left + CELL * f32::from(column) + CELL / 2.0,
            GRID_TOP + CELL * f32::from(top) + CELL / 2.0,
        ]
    }

    /// A requested move as `(item, from, to, at)`.
    type Placed = (u32, ListId, ListId, Option<GridPos>);

    /// The move requests since the last call, with their cells; any other event fails the test.
    fn placements(stack: &mut MenuStack<u32>) -> Vec<Placed> {
        stack
            .take_events()
            .into_iter()
            .map(|event| match event {
                MenuEvent::MoveRequested { item, from, to, at } => (item, from, to, at),
                other => panic!("expected only move requests, got {other:?}"),
            })
            .collect()
    }

    /// The box labelled `label`, held or not.
    fn boxed(stack: &MenuStack<u32>, label: &str) -> CellPaint {
        stack
            .cells(SIZE)
            .into_iter()
            .find(|cell| cell.label.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("no box {label:?} among {:?}", stack.cells(SIZE)))
    }

    /// The labels of the drawn boxes, in paint order; the place marker has none.
    fn box_labels(stack: &MenuStack<u32>) -> Vec<String> {
        stack
            .cells(SIZE)
            .into_iter()
            .filter_map(|cell| cell.label)
            .collect()
    }

    /// The labels of the boxes drawn in the focus colour.
    fn focused_boxes(stack: &MenuStack<u32>) -> Vec<String> {
        stack
            .cells(SIZE)
            .into_iter()
            .filter(|cell| cell.color == FOCUS)
            .filter_map(|cell| cell.label)
            .collect()
    }

    /// The place markers: the boxes without a label.
    fn markers(stack: &MenuStack<u32>) -> Vec<CellPaint> {
        stack
            .cells(SIZE)
            .into_iter()
            .filter(|cell| cell.label.is_none())
            .collect()
    }

    /// The cell a box starts at in a grid of 48-point cells whose left edge is `left`.
    fn cell_at_left(cell: &CellPaint, left: f32) -> (u16, u16) {
        (
            ((cell.rect.min[0] - left) / CELL) as u16,
            ((cell.rect.min[1] - GRID_TOP) / CELL) as u16,
        )
    }

    /// The inventory (list 1) with a rifle and a medkit, the crate (list 2) with a box and the
    /// magazine slots (list 3, rows), side by side: 16 grid columns of 48 points, lefts 32, 480
    /// and 928.
    fn inventory_crate_slots() -> MenuStack<u32> {
        stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![
                    cell_row("Rifle", 10, 0, 0, 4, 1),
                    cell_row("Medkit", 11, 5, 0, 2, 2),
                ],
            ),
            grid_list(2, "Crate", 8, vec![cell_row("Box", 20, 0, 0, 2, 2)]),
            list(3, "Slots", vec![row("Mag", None, None, 30)]),
        ])
    }

    const INVENTORY_LEFT: f32 = 32.0;
    const CRATE_LEFT: f32 = 480.0;
    const SLOTS_LEFT: f32 = 928.0;

    #[test]
    fn a_rows_list_ignores_its_rows_cells_and_draws_as_before() {
        let with_cells = |cell: Option<GridCell>| {
            let rows = ["Rifle", "Medkit"]
                .iter()
                .zip([1, 2])
                .map(|(label, item)| ListRow {
                    cell: cell.clone(),
                    ..row(label, Some(item), None, item)
                })
                .collect();
            stack_of(vec![list(0, "Carried", rows)])
        };
        let placed = Some(GridCell {
            at: pos(3, 4),
            width: 2,
            height: 2,
        });

        let ignored = with_cells(placed);
        let plain = with_cells(None);

        assert_eq!(ignored.texts(SIZE), plain.texts(SIZE));
        assert_eq!(
            ignored.visible_rows(SIZE),
            plain.visible_rows(SIZE),
            "the rows keep their 320-point bands"
        );
        assert_eq!(ignored.cells(SIZE), []);
        assert_eq!(
            shape(&ignored.texts(SIZE), "Rifle"),
            (Anchor::Left, [480.0, row_y(0) - 360.0], 18.0, FOCUS)
        );
    }

    #[test]
    fn a_grid_draws_each_item_as_a_labelled_box_over_its_cells_plus_one_spare_row() {
        let stack = stack_of(vec![grid_list(
            1,
            "Inventory",
            8,
            vec![
                cell_row("Rifle", 10, 0, 0, 4, 2),
                cell_row("Medkit", 11, 5, 1, 2, 2),
            ],
        )]);

        let cells = stack.cells(SIZE);
        let texts = stack.texts(SIZE);

        // Eight 48-point cells centred on 1280 start at 448; the lowest item ends at row 3, so
        // the band is that and one spare row: four rows, 56 to 248.
        let band = rect_of([448.0, 56.0], [832.0, 248.0]);
        let expected = [
            CellPaint {
                rect: rect_of([448.0, 56.0], [640.0, 152.0]),
                clip: band,
                color: FOCUS,
                width: 2.0,
                label: Some("Rifle".to_owned()),
            },
            CellPaint {
                rect: rect_of([688.0, 104.0], [784.0, 200.0]),
                clip: band,
                color: COLOR,
                width: 1.0,
                label: Some("Medkit".to_owned()),
            },
        ];
        assert_eq!(cells, expected);
        let title = find(&texts, "Inventory");
        assert_eq!(
            (title.anchor, SIZE[0] / 2.0 + title.offset[0]),
            (Anchor::Center, 640.0),
            "the title is centred over the grid's column"
        );
        assert!(
            !is_shown(&texts, "Rifle") && !is_shown(&texts, "Medkit"),
            "a box's label is painted with the box, not as a row text"
        );
        assert_eq!(
            stack.visible_rows(SIZE)[1..],
            [band][..],
            "the panel encloses the grid"
        );
    }

    #[test]
    fn a_zero_width_grid_and_zero_sized_cells_lay_out_as_one() {
        let stack = stack_of(vec![grid_list(
            1,
            "Pocket",
            0,
            vec![cell_row("Coin", 1, 0, 0, 0, 0)],
        )]);

        let coin = boxed(&stack, "Coin");

        // One column of 48 points centred on 1280, one cell tall.
        assert_eq!(coin.rect, rect_of([616.0, 56.0], [664.0, 104.0]));
    }

    #[test]
    fn three_grids_and_a_rows_list_show_side_by_side_in_the_games_order() {
        let stack = stack_of(vec![
            grid_list(1, "Inventory", 8, vec![cell_row("Rifle", 10, 0, 0, 1, 1)]),
            grid_list(2, "Breakdown", 5, vec![cell_row("Stack", 20, 0, 0, 1, 1)]),
            grid_list(3, "Crate", 8, vec![cell_row("Box", 30, 0, 0, 1, 1)]),
            list(4, "Slots", vec![row("Mag", None, None, 40)]),
        ]);

        let texts = stack.texts(SIZE);

        // 21 grid columns beside one rows list: (1280 - 320 - 3 * 64) / 21 floors to 36 points.
        // The columns total 1268 points, so the first starts at 6.
        let tops = |label: &str, left: f32| {
            let cell = boxed(&stack, label);
            assert_eq!(
                cell.rect,
                rect_of([left, 56.0], [left + 36.0, 92.0]),
                "{label}"
            );
        };
        tops("Rifle", 6.0);
        tops("Stack", 358.0);
        tops("Box", 602.0);
        for (title, centre) in [
            ("Inventory", 150.0),
            ("Breakdown", 448.0),
            ("Crate", 746.0),
            ("Slots", 1114.0),
        ] {
            assert_eq!(
                SIZE[0] / 2.0 + find(&texts, title).offset[0],
                centre,
                "{title}"
            );
        }
        let mag = find(&texts, "Mag");
        assert_eq!(
            (mag.anchor, mag.offset),
            (Anchor::Left, [954.0, row_y(0) - 360.0]),
            "the rows list keeps its 320 points, last in the game's order"
        );
    }

    #[test]
    fn set_lists_with_new_cell_positions_moves_each_item_and_keeps_focus_on_its_item() {
        let grid = |rows| lists_of(vec![grid_list(1, "Bag", 8, rows)]);
        let mut stack = MenuStack::new();
        stack.push_lists(grid(vec![
            cell_row("A", 1, 0, 0, 1, 1),
            cell_row("B", 2, 2, 0, 1, 1),
            cell_row("C", 3, 4, 0, 1, 1),
        ]));
        press(&mut stack, Key::ArrowRight);
        let before = focused_boxes(&stack);

        stack.set_lists(grid(vec![
            cell_row("C", 3, 0, 1, 1, 1),
            cell_row("A", 1, 1, 3, 1, 1),
            cell_row("B", 2, 6, 2, 2, 1),
        ]));

        assert_eq!(before, ["B"]);
        assert_eq!(
            focused_boxes(&stack),
            ["B"],
            "focus follows the item, not the row index"
        );
        let at = |label: &str, min: [f32; 2], max: [f32; 2]| {
            assert_eq!(boxed(&stack, label).rect, rect_of(min, max), "{label}");
        };
        at("C", [448.0, 104.0], [496.0, 152.0]);
        at("A", [496.0, 200.0], [544.0, 248.0]);
        at("B", [736.0, 152.0], [832.0, 200.0]);
    }

    /// Where to put the medkit: the target's name, the click point, the keys from the medkit's
    /// own cell (5, 0), the list the game is told and the cell.
    type Case = (
        &'static str,
        [f32; 2],
        Vec<(Key, usize)>,
        u32,
        Option<GridPos>,
    );

    #[test]
    fn placing_a_held_item_reports_its_list_and_cell() {
        let medkit = over_cell(INVENTORY_LEFT, 5, 0);
        let cases: [Case; 4] = [
            (
                "an empty cell of the crate",
                over_cell(CRATE_LEFT, 4, 0),
                vec![(Key::ArrowRight, 3), (Key::ArrowRight, 4)],
                2,
                Some(pos(4, 0)),
            ),
            (
                "the spare row of the crate",
                over_cell(CRATE_LEFT, 0, 2),
                vec![(Key::ArrowRight, 3), (Key::ArrowDown, 2)],
                2,
                Some(pos(0, 2)),
            ),
            (
                "another cell of the inventory",
                over_cell(INVENTORY_LEFT, 2, 1),
                vec![(Key::ArrowLeft, 3), (Key::ArrowDown, 1)],
                1,
                Some(pos(2, 1)),
            ),
            (
                "the magazine slots",
                [SLOTS_LEFT + 160.0, row_y(0)],
                vec![(Key::ArrowLeft, 6)],
                3,
                None,
            ),
        ];

        for (target, point, steps, to, at) in cases {
            let expected = vec![(11, ListId(1), ListId(to), at)];

            let mut by_click = inventory_crate_slots();
            by_click.click(medkit, SIZE);
            by_click.click(point, SIZE);
            let mut by_keys = inventory_crate_slots();
            press(&mut by_keys, Key::ArrowRight);
            press(&mut by_keys, Key::Enter);
            for (key, times) in steps {
                presses(&mut by_keys, key, times);
            }
            press(&mut by_keys, Key::Enter);

            assert_eq!(placements(&mut by_click), expected, "{target}, by click");
            assert_eq!(placements(&mut by_keys), expected, "{target}, by keys");
            for (how, stack) in [("click", &by_click), ("keys", &by_keys)] {
                assert_eq!(markers(stack), [], "{target}, by {how}: the hold ends");
                assert!(
                    box_labels(stack)
                        .iter()
                        .all(|label| !label.starts_with("» ")),
                    "{target}, by {how}: no item is still held"
                );
            }
        }
    }

    #[test]
    fn placing_over_another_item_is_reported() {
        let mut by_click = inventory_crate_slots();
        let mut by_keys = inventory_crate_slots();

        by_click.click(over_cell(INVENTORY_LEFT, 5, 1), SIZE);
        by_click.click(over_cell(INVENTORY_LEFT, 1, 0), SIZE);
        let over_the_rifle = placements(&mut by_click);
        by_click.click(over_cell(INVENTORY_LEFT, 6, 0), SIZE);
        by_click.click(over_cell(CRATE_LEFT, 1, 1), SIZE);
        let over_the_box = placements(&mut by_click);
        press(&mut by_keys, Key::ArrowRight);
        press(&mut by_keys, Key::Enter);
        presses(&mut by_keys, Key::ArrowLeft, 5);
        press(&mut by_keys, Key::Enter);
        let by_keys_over_the_rifle = placements(&mut by_keys);

        assert_eq!(
            over_the_rifle,
            [(11, ListId(1), ListId(1), Some(pos(1, 0)))]
        );
        assert_eq!(over_the_box, [(11, ListId(1), ListId(2), Some(pos(1, 1)))]);
        assert_eq!(
            by_keys_over_the_rifle,
            [(11, ListId(1), ListId(1), Some(pos(0, 0)))]
        );
        assert_eq!(
            by_click.top_lists().map(|lists| lists.lists[0].rows.len()),
            Some(2),
            "the shell moves no item"
        );
    }

    #[test]
    fn overlapping_and_out_of_width_cells_draw_as_given_and_the_later_one_is_hit() {
        // A 4-wide grid beside a rows list: 48-point cells, grid left 352, 192 wide.
        let data = || {
            stack_of(vec![
                grid_list(
                    1,
                    "Bag",
                    4,
                    vec![cell_row("A", 1, 0, 0, 3, 2), cell_row("B", 2, 2, 0, 3, 1)],
                ),
                list(2, "Out", vec![row("Slot", None, None, 9)]),
            ])
        };
        let mut over_both = data();
        over_both.click([352.0 + 96.0 + 24.0, 80.0], SIZE);
        over_both.click([768.0, row_y(0)], SIZE);
        let mut over_one = data();
        over_one.click([352.0 + 24.0, 128.0], SIZE);
        over_one.click([768.0, row_y(0)], SIZE);

        let stack = data();

        assert_eq!(
            box_labels(&stack),
            ["A", "B"],
            "the later row is painted on top"
        );
        assert_eq!(
            boxed(&stack, "A").rect,
            rect_of([352.0, 56.0], [496.0, 152.0])
        );
        assert_eq!(
            boxed(&stack, "B").rect,
            rect_of([448.0, 56.0], [592.0, 104.0]),
            "an item past the grid's width is drawn past it"
        );
        assert_eq!(
            placements(&mut over_both),
            [(2, ListId(1), ListId(2), None)],
            "a click on the overlap hits the later item"
        );
        assert_eq!(placements(&mut over_one), [(1, ListId(1), ListId(2), None)]);
    }

    #[test]
    fn hovering_a_cell_shows_its_tooltip_beside_its_grid() {
        let rifle = || with_tooltip(cell_row("Rifle", 1, 0, 0, 3, 1), "Rifle tip");
        let medkit = || with_tooltip(cell_row("Medkit", 2, 3, 1, 2, 2), "Medkit tip");
        // A 6-wide grid first: 48-point cells, 288 wide, left 304; then the rows list.
        let mut grid_first = stack_of(vec![
            grid_list(1, "Bag", 6, vec![rifle(), medkit()]),
            list(2, "Slots", vec![row("Mag", None, None, 9)]),
        ]);
        // The rows list first: the grid starts at 688 and ends at 976.
        let mut grid_second = stack_of(vec![
            list(2, "Slots", vec![row("Mag", None, None, 9)]),
            grid_list(1, "Bag", 6, vec![rifle(), medkit()]),
        ]);

        let on_the_rifle = grid_first.texts(SIZE);
        grid_first.hover(over_cell(304.0, 3, 1), SIZE);
        let on_the_medkit = grid_first.texts(SIZE);
        grid_second.hover(over_cell(688.0, 3, 1), SIZE);
        let second_grid = grid_second.texts(SIZE);

        assert_eq!(
            shape(&on_the_rifle, "Rifle tip").0,
            Anchor::Right,
            "the first list's tooltip grows left"
        );
        assert!(!is_shown(&on_the_medkit, "Rifle tip"));
        let (anchor, offset, _, color) = shape(&on_the_medkit, "Medkit tip");
        assert_eq!(
            (anchor, offset[0], color),
            (Anchor::Right, 304.0 - 16.0 - SIZE[0], COLOR)
        );
        assert!(
            (104.0..=104.0 + 32.0).contains(&(SIZE[1] / 2.0 + offset[1])),
            "the tooltip sits at the medkit's top, 104: {offset:?}"
        );
        let (anchor, offset, _, _) = shape(&second_grid, "Medkit tip");
        assert_eq!(
            (anchor, offset[0]),
            (Anchor::Left, 976.0 + 16.0),
            "a later list's tooltip grows right from the grid's column edge"
        );
    }

    #[test]
    fn a_target_pick_from_a_cell_targets_an_item_in_another_grid() {
        // Two 8-wide grids: 48-point cells, lefts 224 and 672.
        let data = || {
            stack_of(vec![
                grid_list(
                    1,
                    "Inventory",
                    8,
                    vec![acting(cell_row("Rifle", 10, 0, 0, 4, 1), vec![load()])],
                ),
                grid_list(2, "Crate", 8, vec![cell_row("Box", 20, 1, 2, 1, 1)]),
            ])
        };
        let mut by_click = data();
        press(&mut by_click, Key::Space);
        press(&mut by_click, Key::Enter);
        by_click.click(over_cell(672.0, 5, 3), SIZE);
        let on_an_empty_cell = by_click.take_events();
        by_click.click(over_cell(672.0, 1, 2), SIZE);
        let mut by_keys = data();
        press(&mut by_keys, Key::Space);
        press(&mut by_keys, Key::Enter);
        press(&mut by_keys, Key::ArrowRight);
        press(&mut by_keys, Key::Enter);

        assert_eq!(on_an_empty_cell, [], "an empty cell does not end the pick");
        assert_eq!(
            by_click.take_events(),
            [action_picked(LOAD, 10, 1, Some((20, 2)))]
        );
        assert_eq!(
            by_keys.take_events(),
            [action_picked(LOAD, 10, 1, Some((20, 2)))]
        );
    }

    #[test]
    fn arrows_move_focus_to_the_nearest_item_in_that_direction() {
        // Mixed sizes in an 8-wide grid; A is 2x2, C is 2x2, D is 3x1.
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            8,
            vec![
                cell_row("A", 1, 0, 0, 2, 2),
                cell_row("B", 2, 3, 0, 1, 1),
                cell_row("C", 3, 3, 1, 2, 2),
                cell_row("D", 4, 0, 3, 3, 1),
                cell_row("E", 5, 6, 0, 1, 1),
            ],
        )]);
        let mut seen = vec![focused_boxes(&stack)];

        for key in [
            Key::ArrowRight,
            Key::ArrowDown,
            Key::ArrowDown,
            Key::ArrowUp,
            Key::ArrowRight,
            Key::ArrowLeft,
        ] {
            press(&mut stack, key);
            seen.push(focused_boxes(&stack));
        }

        let names: Vec<String> = seen.into_iter().map(|labels| labels.join(",")).collect();
        assert_eq!(
            names,
            ["A", "B", "C", "D", "C", "E", "C"],
            "start A, then Right, Down, Down, Up, Right, Left"
        );
    }

    #[test]
    fn left_or_right_past_a_grids_edge_goes_to_the_neighbouring_list() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Bag",
                6,
                vec![cell_row("A", 1, 0, 0, 1, 1), cell_row("B", 2, 3, 0, 1, 1)],
            ),
            list(
                2,
                "Slots",
                vec![row("S0", None, None, 5), row("S1", None, None, 6)],
            ),
        ]);
        let mut trail = vec![(focused_boxes(&stack), focused(&stack.texts(SIZE)).join(","))];

        for key in [
            Key::ArrowRight,
            Key::ArrowRight,
            Key::ArrowRight,
            Key::ArrowRight,
            Key::ArrowLeft,
            Key::ArrowLeft,
        ] {
            press(&mut stack, key);
            trail.push((focused_boxes(&stack), focused(&stack.texts(SIZE)).join(",")));
        }

        let in_grid = |name: &str| (vec![name.to_owned()], String::new());
        let in_rows = |name: &str| (Vec::<String>::new(), name.to_owned());
        assert_eq!(
            trail,
            [
                in_grid("A"),
                in_grid("B"),
                in_rows("S0"),
                in_grid("B"),
                in_rows("S0"),
                in_grid("B"),
                in_grid("A"),
            ],
            "A; Right to B; Right out to the rows list; Right wraps back to the grid's focused \
             item B; Right out again; Left back to B; Left to A"
        );
    }

    #[test]
    fn up_or_down_with_nothing_beyond_keeps_focus() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            6,
            vec![
                cell_row("A", 1, 0, 0, 1, 1),
                cell_row("B", 2, 4, 0, 1, 1),
                cell_row("C", 3, 0, 2, 1, 1),
            ],
        )]);

        press(&mut stack, Key::ArrowUp);
        let up_from_the_top = focused_boxes(&stack);
        press(&mut stack, Key::ArrowDown);
        let down_to_c = focused_boxes(&stack);
        press(&mut stack, Key::ArrowDown);
        let down_from_the_bottom = focused_boxes(&stack);

        assert_eq!(up_from_the_top, ["A"], "a grid does not wrap vertically");
        assert_eq!(down_to_c, ["C"]);
        assert_eq!(down_from_the_bottom, ["C"]);
    }

    #[test]
    fn while_holding_arrows_step_the_marker_one_cell_over_empty_cells_and_the_spare_row() {
        // A 4-wide grid: 48-point cells, left 544; the medkit is 2x1 so the grid has rows 0 and
        // the spare row 1.
        let data = || {
            stack_of(vec![grid_list(
                1,
                "Bag",
                4,
                vec![cell_row("Medkit", 1, 0, 0, 2, 1)],
            )])
        };
        let mut stack = data();
        press(&mut stack, Key::Enter);
        let mut seen = Vec::new();
        let mut note = |stack: &MenuStack<u32>| {
            let marker = markers(stack);
            assert_eq!(marker.len(), 1, "one marker while holding");
            seen.push(cell_at_left(&marker[0], 544.0));
        };
        note(&stack);

        for key in [
            Key::ArrowDown,
            Key::ArrowDown,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowLeft,
        ] {
            press(&mut stack, key);
            note(&stack);
        }
        let mut placed = data();
        press(&mut placed, Key::Enter);
        press(&mut placed, Key::ArrowDown);
        press(&mut placed, Key::ArrowRight);
        press(&mut placed, Key::Enter);

        assert_eq!(
            seen,
            [(0, 0), (0, 1), (0, 1), (1, 1), (1, 0), (0, 0)],
            "start, Down, Down (the spare row is the last), Right, Up, Left"
        );
        assert_eq!(box_labels(&stack), ["» Medkit"]);
        assert_eq!(stack.take_events(), [], "stepping sends nothing");
        assert_eq!(
            placements(&mut placed),
            [(1, ListId(1), ListId(1), Some(pos(1, 1)))],
            "Enter places at the marker, in the grid it started in"
        );
    }

    #[test]
    fn placing_on_its_own_cell_lets_go_and_sends_nothing() {
        let data = || {
            stack_of(vec![grid_list(
                1,
                "Bag",
                4,
                vec![cell_row("Medkit", 1, 0, 0, 2, 1)],
            )])
        };
        let mut by_keys = data();
        press(&mut by_keys, Key::Enter);
        press(&mut by_keys, Key::Enter);
        let mut by_click = data();
        by_click.click(over_cell(544.0, 0, 0), SIZE);
        by_click.click(over_cell(544.0, 0, 0), SIZE);
        let mut next_cell = data();
        next_cell.click(over_cell(544.0, 0, 0), SIZE);
        next_cell.click(over_cell(544.0, 1, 0), SIZE);

        for (case, stack) in [("keys", &mut by_keys), ("click", &mut by_click)] {
            assert_eq!(stack.take_events(), [], "{case}");
            assert_eq!(markers(stack), [], "{case}: the hold ends");
            assert_eq!(box_labels(stack), ["Medkit"], "{case}");
        }
        assert_eq!(
            placements(&mut next_cell),
            [(1, ListId(1), ListId(1), Some(pos(1, 0)))],
            "another cell of the item's own box is a move one cell right"
        );
    }

    #[test]
    fn the_place_marker_shows_the_held_items_size() {
        // A 6-wide grid: 48-point cells, left 496. The sack is 3x2 at (1, 1).
        let data = || {
            stack_of(vec![grid_list(
                1,
                "Bag",
                6,
                vec![
                    cell_row("Coin", 1, 0, 0, 1, 1),
                    acting(cell_row("Sack", 2, 1, 1, 3, 2), vec![load()]),
                ],
            )])
        };
        let mut holding = data();
        holding.click(over_cell(496.0, 1, 1), SIZE);
        let while_holding = markers(&holding);
        press(&mut holding, Key::Escape);
        let after_letting_go = markers(&holding);
        let mut picking = data();
        picking.hover(over_cell(496.0, 1, 1), SIZE);
        press(&mut picking, Key::Space);
        press(&mut picking, Key::Enter);
        let during_a_target_pick = markers(&picking);

        assert_eq!(while_holding.len(), 1);
        assert_eq!(
            (while_holding[0].rect, while_holding[0].color),
            (rect_of([544.0, 104.0], [688.0, 200.0]), FOCUS)
        );
        assert_eq!(after_letting_go, [], "no marker with nothing held");
        assert_eq!(during_a_target_pick, [], "no marker while picking a target");
    }

    #[test]
    fn a_click_on_an_empty_cell_with_nothing_held_does_nothing() {
        // A 6-wide grid: 48-point cells, left 496.
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            6,
            vec![cell_row("A", 1, 0, 0, 1, 1), cell_row("B", 2, 3, 0, 1, 1)],
        )]);
        stack.hover(over_cell(496.0, 3, 0), SIZE);

        stack.click(over_cell(496.0, 1, 2), SIZE);
        let after_the_click = (focused_boxes(&stack), markers(&stack), stack.take_events());
        press(&mut stack, Key::Enter);

        assert_eq!(after_the_click, (vec!["B".to_owned()], vec![], vec![]));
        assert_eq!(
            box_labels(&stack),
            ["A", "» B"],
            "nothing was held until Enter picked B"
        );
    }

    #[test]
    fn hovering_an_item_focuses_it_and_an_empty_cell_keeps_the_focus_or_moves_the_marker() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            6,
            vec![cell_row("A", 1, 0, 0, 1, 1), cell_row("B", 2, 3, 0, 1, 1)],
        )]);

        stack.hover(over_cell(496.0, 3, 0), SIZE);
        let on_b = focused_boxes(&stack);
        stack.hover(over_cell(496.0, 1, 1), SIZE);
        let on_empty = focused_boxes(&stack);
        press(&mut stack, Key::Enter);
        stack.hover(over_cell(496.0, 4, 1), SIZE);
        let marker = markers(&stack);

        assert_eq!(on_b, ["B"]);
        assert_eq!(on_empty, ["B"], "an empty cell keeps the focus");
        assert_eq!(marker.len(), 1);
        assert_eq!(
            cell_at_left(&marker[0], 496.0),
            (4, 1),
            "while holding, the marker follows the pointer"
        );
    }

    #[test]
    fn a_grid_row_without_a_cell_is_not_shown_and_focus_skips_it() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            6,
            vec![
                row("Hidden", None, None, 9),
                cell_row("A", 1, 0, 0, 1, 1),
                cell_row("B", 2, 3, 0, 1, 1),
            ],
        )]);
        let on_open = focused_boxes(&stack);
        press(&mut stack, Key::ArrowRight);
        let right = focused_boxes(&stack);
        press(&mut stack, Key::ArrowLeft);
        let left = focused_boxes(&stack);

        assert_eq!(box_labels(&stack), ["A", "B"]);
        assert_eq!(
            on_open,
            ["A"],
            "focus starts on the first item that is shown"
        );
        assert_eq!(right, ["B"]);
        assert_eq!(left, ["A"]);
    }

    #[test]
    fn switching_a_list_between_rows_and_grid_keeps_focus_on_its_item() {
        let mut stack = stack_of(vec![list(1, "Bag", rows_named("r", 3, 1))]);
        presses(&mut stack, Key::ArrowDown, 2);
        let in_rows = focused(&stack.texts(SIZE)).join(",");

        stack.set_lists(lists_of(vec![grid_list(
            1,
            "Bag",
            6,
            vec![
                cell_row("r02", 3, 0, 0, 1, 1),
                cell_row("r00", 1, 2, 0, 1, 1),
                cell_row("r01", 2, 4, 0, 1, 1),
            ],
        )]));
        let in_grid = focused_boxes(&stack);
        stack.set_lists(lists_of(vec![list(1, "Bag", rows_named("r", 3, 1))]));
        let back_in_rows = focused(&stack.texts(SIZE)).join(",");

        assert_eq!(in_rows, "r02");
        assert_eq!(
            in_grid,
            ["r02"],
            "the grid follows the item to its new index"
        );
        assert_eq!(
            back_in_rows, "r00",
            "rows keep the clamped index, which the grid left at 0"
        );
    }

    /// 40 one-cell items one above the next in a 4-wide grid: 48-point cells, left 544, 41 rows
    /// with the spare one, 12 of them in the band.
    fn forty_row_grid() -> MenuStack<u32> {
        stack_of(vec![grid_list(
            1,
            "Tall",
            4,
            (0..40)
                .map(|i| cell_row(&format!("i{i:02}"), i + 1, 0, i as u16, 1, 1))
                .collect(),
        )])
    }

    #[test]
    fn a_forty_row_grid_scrolls_to_keep_the_focused_item_in_view() {
        let mut stack = forty_row_grid();
        let first_page = box_labels(&stack);
        presses(&mut stack, Key::ArrowDown, 11);
        let last_of_the_page = (focused_boxes(&stack), boxed(&stack, "i11").rect.min[1]);
        press(&mut stack, Key::ArrowDown);
        let one_past = (box_labels(&stack), boxed(&stack, "i12").rect.min[1]);
        presses(&mut stack, Key::ArrowDown, 27);
        let last = (focused_boxes(&stack), boxed(&stack, "i39").rect.min[1]);

        assert_eq!(
            first_page.len(),
            12,
            "twelve whole rows fit between the bands"
        );
        assert_eq!(first_page.first().map(String::as_str), Some("i00"));
        assert_eq!(
            last_of_the_page,
            (vec!["i11".to_owned()], 56.0 + 11.0 * 48.0)
        );
        assert!(!one_past.0.contains(&"i00".to_owned()), "i00 scrolled out");
        assert_eq!(one_past.1, 56.0 + 11.0 * 48.0, "i12 is on the bottom row");
        assert_eq!(last, (vec!["i39".to_owned()], 56.0 + 11.0 * 48.0));
    }

    #[test]
    fn the_wheel_scrolls_a_grid_by_grid_rows() {
        let mut stack = forty_row_grid();
        let _ = stack.texts(SIZE);

        stack.scroll(3.0);
        let down_three = (
            boxed(&stack, "i03").rect.min[1],
            box_labels(&stack)[0].clone(),
        );
        stack.scroll(-1.0);
        let up_one = boxed(&stack, "i02").rect.min[1];
        stack.scroll(0.5);
        stack.scroll(0.5);
        let two_halves = boxed(&stack, "i03").rect.min[1];
        stack.scroll(1000.0);
        let at_the_end = boxed(&stack, "i39").rect.min[1];

        assert_eq!(down_three, (56.0, "i03".to_owned()));
        assert_eq!(up_one, 56.0);
        assert_eq!(two_halves, 56.0, "two half rows make one row");
        assert_eq!(
            at_the_end,
            56.0 + 10.0 * 48.0,
            "41 rows less the 12 in view: row 29 is on top"
        );
    }

    /// A 4-wide grid holding `Far` at `column`, `top`, then a rows list.
    fn far_item_then_slots(column: u16, top: u16) -> MenuStack<u32> {
        stack_of(vec![
            grid_list(1, "Bag", 4, vec![cell_row("Far", 1, column, top, 1, 1)]),
            list(2, "Slots", vec![row("S0", None, None, 5)]),
        ])
    }

    #[test]
    fn a_marker_in_the_last_u16_column_steps_right_to_the_neighbouring_list_without_overflow() {
        let mut stack = far_item_then_slots(u16::MAX, 0);
        press(&mut stack, Key::Enter);

        press(&mut stack, Key::ArrowRight);

        assert_eq!(focused(&stack.texts(SIZE)), ["S0"]);
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn a_marker_in_the_last_u16_row_stays_put_on_down_without_overflow() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            4,
            vec![cell_row("Far", 1, 0, u16::MAX, 1, 1)],
        )]);
        press(&mut stack, Key::Enter);

        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::Enter);

        assert_eq!(
            stack.take_events(),
            [],
            "the marker is still on the item's own cell, so placing lets go"
        );
        assert_eq!(markers(&stack), []);
    }

    #[test]
    fn a_marker_beyond_the_width_steps_left_one_cell_and_places_as_it_is() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            4,
            vec![cell_row("Far", 1, 10, 0, 1, 1)],
        )]);
        press(&mut stack, Key::Enter);

        press(&mut stack, Key::ArrowLeft);
        press(&mut stack, Key::Enter);

        assert_eq!(
            placements(&mut stack),
            [(1, ListId(1), ListId(1), Some(pos(9, 0)))]
        );
    }

    #[test]
    fn a_marker_in_row_zero_stays_put_on_up_without_underflow() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            4,
            vec![cell_row("Far", 1, 0, 0, 1, 1)],
        )]);
        press(&mut stack, Key::Enter);

        press(&mut stack, Key::ArrowUp);
        press(&mut stack, Key::Enter);

        assert_eq!(
            stack.take_events(),
            [],
            "Up from row 0 stays on the own cell"
        );
    }

    #[test]
    fn actions_do_not_open_on_a_grid_row_without_a_cell() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Bag",
            4,
            vec![acting(row("Hidden", None, None, 9), vec![unload()])],
        )]);

        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);

        assert_eq!(stack.take_events(), []);
        assert!(!is_shown(&stack.texts(SIZE), "Unload"));
    }

    #[test]
    fn set_lists_clamps_the_marker_to_a_smaller_grid_while_holding() {
        let grid = |width, far: (u16, u16)| {
            lists_of(vec![grid_list(
                1,
                "Bag",
                width,
                vec![
                    cell_row("A", 1, 0, 0, 1, 1),
                    cell_row("B", 2, far.0, far.1, 1, 1),
                ],
            )])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(grid(8, (7, 5)));
        stack.click(over_cell(448.0, 7, 5), SIZE);

        stack.set_lists(grid(4, (3, 1)));

        // 4 columns of 48 start at 544; the grid is now 3 rows tall with the spare one.
        let marker = markers(&stack);
        assert_eq!(marker.len(), 1);
        assert_eq!(marker[0].rect, rect_of([688.0, 152.0], [736.0, 200.0]));
        press(&mut stack, Key::Enter);
        assert_eq!(
            placements(&mut stack),
            [(2, ListId(1), ListId(1), Some(pos(3, 2)))],
            "the clamped marker is where Enter places"
        );
    }

    #[test]
    fn while_holding_the_marker_is_kept_in_view_by_scrolling() {
        let mut stack = forty_row_grid();
        press(&mut stack, Key::Enter);
        let _ = stack.cells(SIZE);

        presses(&mut stack, Key::ArrowDown, 15);
        let down = markers(&stack);
        presses(&mut stack, Key::ArrowUp, 15);
        let up = markers(&stack);

        assert_eq!(down.len(), 1);
        assert_eq!(
            down[0].rect,
            rect_of([544.0, 584.0], [592.0, 632.0]),
            "row 15 is on the bottom row of the 12 in view"
        );
        assert_eq!(up[0].rect, rect_of([544.0, 56.0], [592.0, 104.0]));
    }
}
