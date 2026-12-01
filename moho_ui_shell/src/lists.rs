//! Item lists a game describes as data: any number of scrollable lists of rows (label and count)
//! side by side, with a move action between them. The shell owns focus, keys, layout and drawing;
//! the game decides what a move does and answers with new data.

use std::cell::Cell;
use std::ops::Range;

use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};

use crate::key_bar::KeyBarEntry;
use crate::menu::{
    BAND, CONTROL_HEIGHT, DEFAULT_SIZE, MenuEvent, ROW_SIZE, Rect, SETTING_SIZE, viewport, wheel,
};
use crate::paint_role::{PaintRole, Palette};
use crate::text::{Anchor, ScreenText};
use crate::tooltip::{self, Compared, Role, Shown, Side, Tooltip, TooltipPaint};

mod grid;
mod slots;

use grid::Direction;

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
    /// The key bar along the bottom of the screen, in order; empty draws nothing and takes no
    /// input.
    pub bar: Vec<KeyBarEntry<A>>,
}

impl<A> Default for ItemLists<A> {
    fn default() -> Self {
        Self {
            lists: Vec::new(),
            back: None,
            bar: Vec::new(),
        }
    }
}

/// One titled list of rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemList<A> {
    pub id: ListId,
    pub title: String,
    /// How the list draws its rows: one per line, as boxes on a grid, or in slots.
    pub layout: ListLayout,
    pub rows: Vec<ListRow<A>>,
}

/// How a list lays out its rows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum ListLayout {
    /// One row per line.
    #[default]
    Rows,
    /// Boxes over a grid `width` cells wide; a width of 0 lays out as 1.
    Grid { width: u16 },
    /// A panel of parts placed in cells at the screen's grid pitch.
    Slots { parts: Vec<PanelPart> },
}

/// One thing placed on a slots panel.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PanelPart {
    Slot(SlotPlace),
}

/// A place that holds at most one item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SlotPlace {
    pub id: SlotId,
    /// Its place and size in cells; sizes of 0 lay out as 1, as on a grid.
    pub cell: GridCell,
    /// Shown while no row names this slot.
    pub empty: String,
}

/// The name of a slot on its panel; the game picks it and keeps it while the slot is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct SlotId(pub u32);

/// Where a move puts its item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Place {
    /// The cell of a grid the item's top-left goes to.
    Cell(GridPos),
    /// A slot of a slots panel.
    Slot(SlotId),
}

/// A cell of a grid: its column and its row, counted from the top left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridPos {
    pub column: u16,
    pub row: u16,
}

impl GridPos {
    /// This cell moved back by `by` columns and rows, stopping at column 0 and row 0.
    fn back_by(self, by: Self) -> Self {
        Self {
            column: self.column.saturating_sub(by.column),
            row: self.row.saturating_sub(by.row),
        }
    }
}

/// A box in cells: its top-left cell and its size (0 lays out as 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridCell {
    pub at: GridPos,
    pub width: u16,
    pub height: u16,
}

/// The texts an item shows at the four corners of its cell or slot; a corner without one shows
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Corners {
    pub top_left: Option<CornerText>,
    pub top_right: Option<CornerText>,
    pub bottom_left: Option<CornerText>,
    pub bottom_right: Option<CornerText>,
}

/// One corner's text and its colour, straight-alpha sRGBA like `ScreenText::color`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CornerText {
    pub text: String,
    pub color: [u8; 4],
}

/// One box the shell draws for a grid item, or for the place marker.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CellPaint {
    pub rect: Rect,
    /// The grid's visible band; the box is drawn clipped to it.
    pub clip: Rect,
    pub color: [u8; 4],
    /// The colour of the label.
    pub text_color: [u8; 4],
    /// Stroke width in points.
    pub width: f32,
    /// The text centred in the box; `None` on the place marker.
    pub label: Option<String>,
    /// The texts at the box's corners; the place marker has none.
    pub corners: Corners,
}

/// One row of a list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListRow<A> {
    pub label: String,
    /// Drawn right-aligned when `Some`.
    pub count: Option<u32>,
    /// The game's tooltip shown beside the row while it is focused.
    pub tooltip: Option<Tooltip>,
    /// Shown beyond `tooltip`, on the side away from the row; the game decides what it compares.
    pub compared: Option<Compared>,
    /// What the game is told when the row is moved.
    pub item: A,
    /// The actions the player can pick on this row; empty when the row has none.
    pub actions: Vec<RowAction<A>>,
    /// Where the row sits when its list is a grid; a rows list ignores it, and a grid does not
    /// show a row without one.
    pub cell: Option<GridCell>,
    /// The slot the row sits in when its list is slots; other layouts ignore it.
    pub slot: Option<SlotId>,
    /// The game's small texts at the item's four corners, on a grid cell or a slot.
    pub corners: Corners,
}

impl<A> ListRow<A> {
    /// A row with no count, tooltip, actions, cell, slot or corners.
    pub fn new(label: impl Into<String>, item: A) -> Self {
        Self {
            label: label.into(),
            count: None,
            tooltip: None,
            compared: None,
            item,
            actions: Vec::new(),
            cell: None,
            slot: None,
            corners: Corners::default(),
        }
    }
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
pub(crate) const TOOLTIP_GAP: f32 = 16.0;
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

/// Where a left press picked a row up, until the button is let go: the spot it landed on and, on
/// a grid, how far into the item the pressed cell is.
#[derive(Clone, Copy, Debug)]
struct Grab {
    list: ListId,
    row: usize,
    /// The cell pressed, when the list is a grid.
    at: Option<GridPos>,
    /// Columns and rows from the item's top-left cell to the pressed cell.
    offset: GridPos,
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
    /// Set by a left press that picks a row up; ends at the next release.
    grab: Option<Grab>,
    /// The cell a held item would be placed at on the focused grid; used only while an item is
    /// held to move.
    marker: GridPos,
    actions: Option<OpenActions>,
    /// The window size of the last layout, for the wheel, which knows none.
    size: Cell<[f32; 2]>,
}

/// How many whole rows of `step` points fit in a window `size` points tall; at least one.
fn fitting(size: [f32; 2], step: f32) -> usize {
    (viewport(size) / step).floor().max(1.0) as usize
}

/// The last first-visible row of `list` in a window `size` points tall, where a grid's rows are
/// `pitch` points tall.
fn max_scroll<A>(list: &ItemList<A>, size: [f32; 2], pitch: f32) -> usize {
    if list.layout.is_slots() {
        return 0;
    }
    let rows = if list.layout.is_grid() {
        grid_height(list) as usize
    } else {
        list.rows.len()
    };
    rows.saturating_sub(fitting(size, step_of(list, pitch)))
}

/// The height of one row of `list`: `pitch` on a grid, a row's height on a rows list.
fn step_of<A>(list: &ItemList<A>, pitch: f32) -> f32 {
    if list.layout.is_grid() {
        pitch
    } else {
        ROW_HEIGHT
    }
}

/// Stroke width of an item's box, in points.
const STROKE: f32 = 1.0;
/// Stroke width of the focused item's box and of the place marker.
const FOCUS_STROKE: f32 = 2.0;

impl ListLayout {
    fn is_grid(&self) -> bool {
        matches!(self, Self::Grid { .. })
    }

    fn is_slots(&self) -> bool {
        matches!(self, Self::Slots { .. })
    }

    /// The columns of a grid, at least one; `None` for a rows list.
    fn grid_width(&self) -> Option<u32> {
        match self {
            Self::Rows | Self::Slots { .. } => None,
            Self::Grid { width } => Some(u32::from((*width).max(1))),
        }
    }

    /// The slots of a slots panel, in part order; empty for other layouts.
    fn slots(&self) -> impl DoubleEndedIterator<Item = &SlotPlace> + ExactSizeIterator + Clone {
        let parts: &[PanelPart] = match self {
            Self::Slots { parts } => parts,
            Self::Rows | Self::Grid { .. } => &[],
        };
        parts.iter().map(|part| {
            let PanelPart::Slot(place) = part;
            place
        })
    }

    /// The slot at `index` among a slots panel's, in part order.
    fn slot_at(&self, index: usize) -> Option<&SlotPlace> {
        self.slots().nth(index)
    }

    /// The index and place of the slot named `id`.
    fn slot_named(&self, id: SlotId) -> Option<(usize, &SlotPlace)> {
        self.slots().enumerate().find(|(_, place)| place.id == id)
    }

    /// The size in cells of a slots panel; `None` for other layouts.
    fn panel_size(&self) -> Option<(u32, u32)> {
        self.is_slots()
            .then(|| slots::extent(self.slots().map(|place| &place.cell)))
    }
}

/// The row of `list` that sits in slot `id`: the last one naming it, which is drawn on top.
fn row_in_slot<A>(list: &ItemList<A>, id: SlotId) -> Option<usize> {
    list.rows.iter().rposition(|row| row.slot == Some(id))
}

/// The columns of a lists screen on a window of some size: the cell size every grid shares and
/// each list's left edge and width, in list order.
struct Columns {
    pitch: f32,
    lefts: Vec<f32>,
    widths: Vec<f32>,
}

/// What is under a point of the screen: a list, the row there if any and, on a grid, the cell.
struct Hit {
    list: usize,
    row: Option<usize>,
    /// The cell under the point when its list is a grid and the point is on a cell of it.
    at: Option<GridPos>,
    /// The slot under the point, as its index among the panel's slots and its id, when its list
    /// is a slots panel and the point is on a slot of it.
    slot: Option<(usize, SlotId)>,
}

/// The index of the last of `count` cells (at least one), kept within a cell index's range.
fn last_index(count: u32) -> u16 {
    u16::try_from(count.saturating_sub(1)).unwrap_or(u16::MAX)
}

/// The height in cells of grid `list`, spare row included.
fn grid_height<A>(list: &ItemList<A>) -> u32 {
    grid::height_in_cells(list.rows.iter().filter_map(|row| row.cell.as_ref()))
}

/// The rectangle with corners `min` and `max`.
fn rect_of(min: [f32; 2], max: [f32; 2]) -> Rect {
    Rect { min, max }
}

/// Whether `item` reaches into the vertical extent of `band`.
fn crosses(item: Rect, band: Rect) -> bool {
    item.max[1] > band.min[1] && item.min[1] < band.max[1]
}

/// Whether `point` is strictly inside `rect`.
fn inside(rect: Rect, point: [f32; 2]) -> bool {
    point[0] > rect.min[0]
        && point[0] < rect.max[0]
        && point[1] > rect.min[1]
        && point[1] < rect.max[1]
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
        let views = data.lists.iter().map(|_| View::default()).collect();
        let mut open = Self {
            data,
            views,
            focus: 0,
            held: None,
            grab: None,
            marker: GridPos { column: 0, row: 0 },
            actions: None,
            size: Cell::new(DEFAULT_SIZE),
        };
        open.skip_hidden_rows();
        open
    }

    /// Moves the focus of each grid off a row with no cell, which the grid does not show, to the
    /// first row that has one.
    fn skip_hidden_rows(&mut self) {
        for (list, view) in self.data.lists.iter().zip(&mut self.views) {
            if list.layout.is_grid()
                && list
                    .rows
                    .get(view.focus)
                    .is_some_and(|row| row.cell.is_none())
                && let Some(shown) = list.rows.iter().position(|row| row.cell.is_some())
            {
                view.focus = shown;
            }
        }
    }

    /// The columns of the focused grid and its rows, or `None` if the focused list is not a grid.
    fn focused_grid_extent(&self) -> Option<(u32, u32)> {
        let list = self.data.lists.get(self.focus)?;
        let width = list.layout.grid_width()?;
        Some((width, grid_height(list)))
    }

    /// Puts the marker where a held item entering the focused list would sit: on its focused
    /// item's top left, or the first cell.
    fn enter_focused_list(&mut self) {
        let Some(list) = self.data.lists.get(self.focus) else {
            return;
        };
        if list.layout.is_grid() {
            self.marker = list
                .rows
                .get(self.views[self.focus].focus)
                .and_then(|row| row.cell.as_ref())
                .map_or(GridPos { column: 0, row: 0 }, |cell| cell.at);
        }
    }

    pub(crate) fn data(&self) -> &ItemLists<A> {
        &self.data
    }

    /// Replaces the screen's key bar.
    pub(crate) fn set_bar(&mut self, bar: Vec<KeyBarEntry<A>>) {
        self.data.bar = bar;
    }

    /// Whether a row's action list is open.
    pub(crate) fn actions_open(&self) -> bool {
        self.actions.is_some()
    }

    /// The focused row of the focused list; `None` when that list is empty.
    pub(crate) fn focused_row(&self) -> Option<RowRef<A>>
    where
        A: Clone,
    {
        let list = self.data.lists.get(self.focus)?;
        let row = &list.rows[self.focus_row(self.focus)?];
        Some(RowRef {
            item: row.item.clone(),
            list: list.id,
        })
    }

    /// The focused row of list `index`: on a slots panel the row in the focused slot, if any.
    fn focus_row(&self, index: usize) -> Option<usize> {
        let list = self.data.lists.get(index)?;
        let focus = self.views.get(index)?.focus;
        if list.layout.is_slots() {
            return row_in_slot(list, self.focused_place(index)?.id);
        }
        (focus < list.rows.len()).then_some(focus)
    }

    /// The focused slot of list `index`, if it is a slots panel with one.
    fn focused_place(&self, index: usize) -> Option<&SlotPlace> {
        self.data
            .lists
            .get(index)?
            .layout
            .slot_at(self.views.get(index)?.focus)
    }

    /// The id of the focused slot of list `index`, if it is a slots panel with one.
    fn focused_slot(&self, index: usize) -> Option<SlotId> {
        Some(self.focused_place(index)?.id)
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
                    let places = if list.layout.is_slots() {
                        list.layout.slots().len()
                    } else {
                        list.rows.len()
                    };
                    let clamped = before.focus.min(places.saturating_sub(1));
                    let followed = list.layout.grid_width().and_then(|_| {
                        let item = &was.rows.get(before.focus)?.item;
                        list.rows.iter().position(|row| row.item == *item)
                    });
                    let followed_slot = was
                        .layout
                        .slot_at(before.focus)
                        .and_then(|was| list.layout.slot_named(was.id))
                        .map(|(at, _)| at);
                    let moved = followed.is_some_and(|row| {
                        row != before.focus
                            || was.rows.get(before.focus).map(|was| &was.cell)
                                != Some(&list.rows[row].cell)
                    });
                    View {
                        focus: followed.or(followed_slot).unwrap_or(clamped),
                        scroll: Cell::new(before.scroll.get()),
                        reveal: Cell::new(before.reveal.get() || moved),
                        remainder: before.remainder,
                    }
                }
                None => View::default(),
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
        self.grab = self.grab.take().and_then(|grab| {
            let held = self.held.as_ref()?;
            matches!(held.purpose, Purpose::Move).then_some(Grab {
                row: held.row,
                ..grab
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
        self.skip_hidden_rows();
        if let Some((width, height)) = self.focused_grid_extent() {
            self.marker = GridPos {
                column: self.marker.column.min(last_index(width)),
                row: self.marker.row.min(last_index(height)),
            };
        }
    }

    /// The columns of the screen on a window `size` points across.
    fn columns(&self, size: [f32; 2]) -> Columns {
        let lists = &self.data.lists;
        let grid_columns: u32 = lists
            .iter()
            .filter_map(|list| list.layout.grid_width())
            .sum();
        let panel_columns: u32 = lists
            .iter()
            .filter_map(|list| list.layout.panel_size())
            .map(|(columns, _)| columns)
            .sum();
        let rows_lists = lists
            .iter()
            .filter(|list| matches!(list.layout, ListLayout::Rows))
            .count();
        let pitch = grid::pitch(
            size[0],
            rows_lists,
            lists.len().saturating_sub(1),
            grid_columns + panel_columns,
        );
        let widths: Vec<f32> = lists
            .iter()
            .map(|list| {
                list.layout
                    .grid_width()
                    .or_else(|| list.layout.panel_size().map(|(columns, _)| columns))
                    .map_or(LIST_WIDTH, |w| w as f32 * pitch)
            })
            .collect();
        Columns {
            pitch,
            lefts: grid::column_lefts(size[0], &widths),
            widths,
        }
    }

    /// The top of grid row `row` of list `index`, scroll included.
    fn grid_row_top(&self, index: usize, row: u16, pitch: f32) -> f32 {
        BAND + (f32::from(row) - self.views[index].scroll.get() as f32) * pitch
    }

    /// The box of `cell` on grid list `index`, before clipping.
    fn cell_box(&self, index: usize, cell: &GridCell, columns: &Columns) -> Rect {
        let (width, height) = grid::size_of(cell);
        let pitch = columns.pitch;
        let min = [
            columns.lefts[index] + f32::from(cell.at.column) * pitch,
            self.grid_row_top(index, cell.at.row, pitch),
        ];
        rect_of(
            min,
            [
                min[0] + width as f32 * pitch,
                min[1] + height as f32 * pitch,
            ],
        )
    }

    /// The visible band of grid list `index`: its column from the top band down to its last row
    /// or the bottom band. It reaches further right when an item runs past the grid's width, so
    /// that the item is drawn where the game put it.
    fn grid_band(&self, index: usize, size: [f32; 2], columns: &Columns) -> Rect {
        let (last_row, last_column) = self.data.lists[index]
            .rows
            .iter()
            .filter_map(|row| row.cell.as_ref())
            .fold((0, 0), |(rows, columns), cell| {
                let (width, height) = grid::size_of(cell);
                (
                    rows.max(u32::from(cell.at.row) + height),
                    columns.max(u32::from(cell.at.column) + width),
                )
            });
        let bottom = (BAND + (last_row + 1) as f32 * columns.pitch).min(BAND + viewport(size));
        let left = columns.lefts[index];
        let right = (left + last_column as f32 * columns.pitch).max(left + columns.widths[index]);
        rect_of([left, BAND], [right, bottom])
    }

    /// The visible band of slots list `index`: its panel from the top band down to its last row
    /// of cells or the bottom band.
    fn slots_band(&self, index: usize, size: [f32; 2], columns: &Columns) -> Rect {
        let rows = self.data.lists[index]
            .layout
            .panel_size()
            .map_or(1, |(_, rows)| rows);
        let bottom = (BAND + rows as f32 * columns.pitch).min(BAND + viewport(size));
        let left = columns.lefts[index];
        rect_of([left, BAND], [left + columns.widths[index], bottom])
    }

    /// The rows of grid list `index` with a box that crosses `band`, in row order.
    fn grid_rows_in_view(&self, index: usize, band: Rect, columns: &Columns) -> Vec<usize> {
        self.data.lists[index]
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                row.cell
                    .as_ref()
                    .is_some_and(|cell| crosses(self.cell_box(index, cell, columns), band))
            })
            .map(|(row, _)| row)
            .collect()
    }

    /// The size in cells of the item being held to move, 1 by 1 when it has no cell.
    fn held_size(&self) -> (u32, u32) {
        self.held
            .as_ref()
            .and_then(|held| {
                let (_, list) = list_by_id(&self.data.lists, held.list)?;
                list.rows.get(held.row)?.cell.as_ref().map(grid::size_of)
            })
            .unwrap_or((1, 1))
    }

    /// Whether an item is held to move, not for an action.
    fn holding_to_move(&self) -> bool {
        self.held
            .as_ref()
            .is_some_and(|held| matches!(held.purpose, Purpose::Move))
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
        let top = match &row.cell {
            _ if list.layout.is_slots() => row
                .slot
                .and_then(|id| list.layout.slot_named(id))
                .map_or(BAND, |(_, place)| {
                    self.cell_box(index, &place.cell, &columns).min[1]
                }),
            Some(cell) if list.layout.is_grid() => self.cell_box(index, cell, &columns).min[1],
            _ => {
                let scroll = self.views[index].scroll.get();
                BAND + ROW_HEIGHT * (open.row as f32 - scroll as f32)
            }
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
        self.action_rects(size)
            .iter()
            .position(|rect| inside(*rect, point))
    }

    /// Opens the actions of the focused row, if it has any.
    fn open_actions(&mut self) {
        let Some(list) = self.data.lists.get(self.focus) else {
            return;
        };
        let Some(row) = self.focus_row(self.focus) else {
            return;
        };
        if list.rows.get(row).is_some_and(|row| {
            !row.actions.is_empty() && (row.cell.is_some() || !list.layout.is_grid())
        }) {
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

    /// Focuses slot `slot` of slots list `list`, empty or not.
    fn set_focus_slot(&mut self, list: usize, slot: usize) {
        self.focus = list;
        let view = &mut self.views[list];
        view.focus = slot;
        view.reveal.set(true);
    }

    /// The grid row and height in cells that a reveal of grid list `index` brings into view: the
    /// place marker while an item is held to move on the focused list, otherwise the focused item.
    fn reveal_target(&self, index: usize) -> Option<(u32, u32)> {
        if index == self.focus && self.holding_to_move() {
            return Some((u32::from(self.marker.row), self.held_size().1));
        }
        let cell = self.data.lists[index]
            .rows
            .get(self.views[index].focus)?
            .cell
            .as_ref()?;
        Some((u32::from(cell.at.row), grid::size_of(cell).1))
    }

    /// Clamps the scroll of list `index` for a window `size` points across, then brings its
    /// focused row into view if the focus moved.
    fn settle(&self, index: usize, size: [f32; 2]) {
        let (Some(list), Some(view)) = (self.data.lists.get(index), self.views.get(index)) else {
            return;
        };
        let pitch = self.columns(size).pitch;
        let fit = fitting(size, step_of(list, pitch));
        let last = max_scroll(list, size, pitch);
        let mut scroll = view.scroll.get().min(last);
        if list.layout.is_slots() {
            view.reveal.set(false);
            view.scroll.set(0);
            return;
        }
        if view.reveal.take() {
            let target = if list.layout.is_grid() {
                self.reveal_target(index)
            } else {
                Some((view.focus as u32, 1))
            };
            if let Some((top, height)) = target {
                scroll = grid::reveal(scroll as u32, top, height, fit as u32) as usize;
            }
        }
        view.scroll.set(scroll.min(last));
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
        scroll..(scroll + fitting(size, ROW_HEIGHT)).min(self.data.lists[index].rows.len())
    }

    /// What is under `point`: a grid's items first, the later of overlapping ones on top and
    /// wherever they are drawn, then the list column.
    fn hit(&self, point: [f32; 2], size: [f32; 2]) -> Option<Hit> {
        self.settle_all(size);
        if point[1] <= BAND || point[1] >= size[1] - BAND {
            return None;
        }
        let columns = self.columns(size);
        for (index, list) in self.data.lists.iter().enumerate() {
            let Some(width) = list.layout.grid_width() else {
                continue;
            };
            // A box that overhangs into another list's column does not take hits from it.
            let in_another_column = columns.lefts.iter().zip(&columns.widths).enumerate().any(
                |(other, (left, width))| {
                    other != index && point[0] > *left && point[0] < left + width
                },
            );
            if in_another_column || !inside(self.grid_band(index, size, &columns), point) {
                continue;
            }
            let scrolled = self.views[index].scroll.get() as f32 * columns.pitch;
            let at = grid::cell_at(
                [point[0] - columns.lefts[index], point[1] - BAND + scrolled],
                columns.pitch,
            );
            let row = list.rows.iter().rposition(|row| {
                row.cell
                    .as_ref()
                    .is_some_and(|cell| inside(self.cell_box(index, cell, &columns), point))
            });
            let at = at.filter(|at| row.is_some() || u32::from(at.column) < width);
            return Some(Hit {
                list: index,
                row,
                at,
                slot: None,
            });
        }
        let index = columns
            .lefts
            .iter()
            .zip(&columns.widths)
            .position(|(left, width)| point[0] > *left && point[0] < left + width)?;
        let list = &self.data.lists[index];
        if list.layout.is_grid() {
            return Some(Hit {
                list: index,
                row: None,
                at: None,
                slot: None,
            });
        }
        if list.layout.is_slots() {
            let scrolled = self.views[index].scroll.get() as f32 * columns.pitch;
            let in_cells = [
                (point[0] - columns.lefts[index]) / columns.pitch,
                (point[1] - BAND + scrolled) / columns.pitch,
            ];
            let slot = slots::slot_under(list.layout.slots().map(|place| &place.cell), in_cells)
                .and_then(|at| Some((at, list.layout.slot_at(at)?.id)));
            return Some(Hit {
                list: index,
                row: slot.and_then(|(_, id)| row_in_slot(list, id)),
                at: None,
                slot,
            });
        }
        let row = self.views[index].scroll.get() + ((point[1] - BAND) / ROW_HEIGHT) as usize;
        Some(Hit {
            list: index,
            row: self.visible(index, size).contains(&row).then_some(row),
            at: None,
            slot: None,
        })
    }

    /// Whether a row is held.
    pub(crate) fn is_holding(&self) -> bool {
        self.held.is_some()
    }

    /// The list and row index under `point`, if any.
    pub(crate) fn row_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<(ListId, usize)> {
        let hit = self.hit(point, size)?;
        Some((self.data.lists[hit.list].id, hit.row?))
    }

    /// Focuses row `row` of list `list`; on a slots panel, the slot the row sits in.
    fn set_focus(&mut self, list: usize, row: usize) {
        let focus = if self.data.lists[list].layout.is_slots() {
            let id = self.data.lists[list].rows.get(row).and_then(|row| row.slot);
            id.and_then(|id| self.data.lists[list].layout.slot_named(id))
                .map(|(at, _)| at)
        } else {
            Some(row)
        };
        self.focus = list;
        let view = &mut self.views[list];
        if let Some(focus) = focus {
            view.focus = focus;
        }
        view.reveal.set(true);
    }

    /// Focuses the row under `point`; a point over no row keeps the focus. While an item is held
    /// to move, a point over a grid cell also focuses that grid and moves the place marker there.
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
        if let Some((slot, _)) = hit.slot {
            self.set_focus_slot(hit.list, slot);
        } else if let Some(row) = hit.row {
            self.set_focus(hit.list, row);
        }
        if self.holding_to_move()
            && let Some(at) = hit.at
        {
            if hit.row.is_none() {
                self.set_focus_list(hit.list);
            }
            self.marker = self.grab.map_or(at, |grab| at.back_by(grab.offset));
            self.views[hit.list].reveal.set(true);
        }
    }

    /// Focuses list `index`, keeping its focused row.
    fn set_focus_list(&mut self, index: usize) {
        self.focus = index;
        self.views[index].reveal.set(true);
    }

    /// Scrolls the focused list by `rows` rows, keeping a fractional remainder.
    pub(crate) fn scroll(&mut self, rows: f32) {
        if self.actions.is_some() {
            return;
        }
        let size = self.size.get();
        self.settle(self.focus, size);
        let pitch = self.columns(size).pitch;
        let (Some(list), Some(view)) = (
            self.data.lists.get(self.focus),
            self.views.get_mut(self.focus),
        ) else {
            return;
        };
        let last = max_scroll(list, size, pitch);
        let (scroll, remainder) = wheel(view.scroll.get(), view.remainder, rows, last);
        view.scroll.set(scroll);
        view.remainder = remainder;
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

    /// The tooltips of the focused row on a window `size` points across, the row's own first and
    /// its compared one beyond it; none while an action list is open or when the row has none.
    /// `measure` is the width the shell draws a line of text at.
    pub(crate) fn tooltips(
        &self,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<TooltipPaint> {
        self.settle_all(size);
        let index = self.focus;
        let (Some(list), None) = (self.data.lists.get(index), self.actions) else {
            return Vec::new();
        };
        let Some(row) = self.focus_row(index).map(|row| &list.rows[row]) else {
            return Vec::new();
        };
        let columns = self.columns(size);
        let view = &self.views[index];
        let (left, width) = (columns.lefts[index], columns.widths[index]);
        let centre = if list.layout.is_slots() {
            let Some(place) = self.focused_place(index) else {
                return Vec::new();
            };
            let at = self.cell_box(index, &place.cell, &columns);
            crosses(at, self.slots_band(index, size, &columns))
                .then(|| at.min[1].max(BAND) + ROW_HEIGHT / 2.0)
        } else if list.layout.is_grid() {
            row.cell.as_ref().and_then(|cell| {
                let at = self.cell_box(index, cell, &columns);
                crosses(at, self.grid_band(index, size, &columns))
                    .then(|| at.min[1].max(BAND) + ROW_HEIGHT / 2.0)
            })
        } else {
            self.visible(index, size).contains(&view.focus).then(|| {
                BAND + ROW_HEIGHT * (view.focus - view.scroll.get()) as f32 + ROW_HEIGHT / 2.0
            })
        };
        let Some(centre) = centre else {
            return Vec::new();
        };
        let item = rect_of(
            [left, centre - ROW_HEIGHT / 2.0],
            [left + width, centre + ROW_HEIGHT / 2.0],
        );
        let own = row.tooltip.as_ref().map(|tooltip| Shown {
            role: Role::Inner,
            caption: None,
            tooltip,
        });
        let compared = row.compared.as_ref().map(|compared| Shown {
            role: Role::Compared,
            caption: Some(&compared.caption),
            tooltip: &compared.tooltip,
        });
        let tips: Vec<Shown<'_>> = own.into_iter().chain(compared).collect();
        let side = if index == 0 { Side::Left } else { Side::Right };
        tooltip::place(item, side, &tips, size, measure, palette)
    }

    /// The text of every list on a window `size` points across: each title in the top band and
    /// the visible rows.
    pub(crate) fn texts(&self, palette: &Palette, size: [f32; 2]) -> Vec<ScreenText> {
        self.settle_all(size);
        let columns = self.columns(size);
        let normal = palette.color(PaintRole::Text);
        let focus = palette.color(PaintRole::TextFocused);
        let text = |text: String, anchor, x: f32, y: f32, text_size, color| ScreenText {
            text,
            anchor,
            offset: [x, y - size[1] / 2.0],
            size: text_size,
            color,
            clip: None,
        };
        let mut texts = Vec::new();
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
                normal,
            ));
            if list.layout.is_grid() || list.layout.is_slots() {
                continue;
            }
            for row in self.visible(index, size) {
                let y = BAND + ROW_HEIGHT * (row - view.scroll.get()) as f32 + ROW_HEIGHT / 2.0;
                let focused = index == self.focus && row == view.focus;
                let color = if focused { focus } else { normal };
                let item = &list.rows[row];
                let label = self.row_label(list, row);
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
            }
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
                let color = if at == open.focus { focus } else { normal };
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

    /// The boxes of every grid's visible items and the place marker, on a window `size` points
    /// across.
    pub(crate) fn cells(&self, palette: &Palette, size: [f32; 2]) -> Vec<CellPaint> {
        self.settle_all(size);
        let columns = self.columns(size);
        let mut cells = Vec::new();
        for (index, list) in self.data.lists.iter().enumerate() {
            if list.layout.is_slots() {
                self.slot_cells(palette, index, size, &columns, &mut cells);
                continue;
            }
            if !list.layout.is_grid() {
                continue;
            }
            let band = self.grid_band(index, size, &columns);
            for row in self.grid_rows_in_view(index, band, &columns) {
                let Some(cell) = &list.rows[row].cell else {
                    continue;
                };
                let focused = index == self.focus && row == self.views[index].focus;
                let color = palette.color(if focused {
                    PaintRole::CellFocused
                } else {
                    PaintRole::Cell
                });
                cells.push(CellPaint {
                    rect: self.cell_box(index, cell, &columns),
                    clip: band,
                    color,
                    text_color: color,
                    width: if focused { FOCUS_STROKE } else { STROKE },
                    label: Some(self.row_label(list, row)),
                    corners: list.rows[row].corners.clone(),
                });
            }
            if index == self.focus && self.holding_to_move() {
                let (width, height) = self.held_size();
                let marker = GridCell {
                    at: self.marker,
                    width: width as u16,
                    height: height as u16,
                };
                let color = palette.color(PaintRole::CellFocused);
                cells.push(CellPaint {
                    rect: self.cell_box(index, &marker, &columns),
                    clip: band,
                    color,
                    text_color: color,
                    width: FOCUS_STROKE,
                    label: None,
                    corners: Corners::default(),
                });
            }
        }
        cells
    }

    /// Adds the boxes of slots list `index` in part order: a slot's stroke and label take the
    /// slot roles, an empty slot shows its own text.
    fn slot_cells(
        &self,
        palette: &Palette,
        index: usize,
        size: [f32; 2],
        columns: &Columns,
        cells: &mut Vec<CellPaint>,
    ) {
        let list = &self.data.lists[index];
        let band = self.slots_band(index, size, columns);
        for (at, place) in list.layout.slots().enumerate() {
            let rect = self.cell_box(index, &place.cell, columns);
            if !crosses(rect, band) {
                continue;
            }
            let focused = index == self.focus && at == self.views[index].focus;
            let color = palette.color(if focused {
                PaintRole::SlotFocused
            } else {
                PaintRole::Slot
            });
            let (label, text_color, corners) = match row_in_slot(list, place.id) {
                Some(row) => (
                    self.row_label(list, row),
                    color,
                    list.rows[row].corners.clone(),
                ),
                None => (
                    place.empty.clone(),
                    palette.color(PaintRole::SlotEmptyText),
                    Corners::default(),
                ),
            };
            cells.push(CellPaint {
                rect,
                clip: band,
                color,
                text_color,
                width: if focused { FOCUS_STROKE } else { STROKE },
                label: Some(label),
                corners,
            });
        }
    }

    /// The label of row `row` of `list`, marked while it is held.
    fn row_label(&self, list: &ItemList<A>, row: usize) -> String {
        let item = &list.rows[row];
        let held = self
            .held
            .as_ref()
            .filter(|held| held.list == list.id && held.row == row);
        match held.map(|held| &held.purpose) {
            Some(Purpose::Action { label: action, .. }) => {
                format!("{HELD_MARK}{action}: {}", item.label)
            }
            Some(Purpose::Move) => format!("{HELD_MARK}{}", item.label),
            None => item.label.clone(),
        }
    }

    /// The rectangles of every list's title and visible rows, list by list; a grid's visible band
    /// stands for its rows.
    pub(crate) fn visible_rows(&self, size: [f32; 2]) -> Vec<Rect> {
        self.settle_all(size);
        let columns = self.columns(size);
        let count = self.data.lists.len();
        let mut rects = Vec::new();
        for index in 0..count {
            let left = columns.lefts[index];
            rects.push(Rect {
                min: [left, 0.0],
                max: [left + columns.widths[index], BAND],
            });
            if self.data.lists[index].layout.is_grid() {
                rects.push(self.grid_band(index, size, &columns));
                continue;
            }
            if self.data.lists[index].layout.is_slots() {
                rects.push(self.slots_band(index, size, &columns));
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
    /// On a rows list Up and Down move the focus and wrap, and Left and Right switch list and
    /// wrap. On a grid an arrow jumps to the nearest item that way, or with an item held steps the
    /// place marker one cell; Up and Down never wrap or leave the grid, and Left or Right with no
    /// item (or, held, no cell) that way switches list. A non-repeat Enter picks up or places; a
    /// non-repeat Escape lets go of the held row or chooses the back action; a non-repeat right
    /// click lets go.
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
                let row = self.focus_row(self.focus);
                let at = if !self.holding_to_move() {
                    None
                } else if self.focused_grid_extent().is_some() {
                    Some(Place::Cell(self.marker))
                } else {
                    self.focused_slot(self.focus).map(Place::Slot)
                };
                return self.press_on(self.focus, row, at);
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
    ///
    /// A `double` press on a row lets go of any hold and picks that row's first action.
    pub(crate) fn click(
        &mut self,
        point: [f32; 2],
        size: [f32; 2],
        double: bool,
    ) -> Option<MenuEvent<A>> {
        self.grab = None;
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
        if double && let Some(row) = hit.row {
            self.held = None;
            self.set_focus(hit.list, row);
            self.open_actions();
            return self.pick_action();
        }
        let was_held = self.held.is_some();
        if !was_held {
            self.set_focus(hit.list, hit.row?);
        }
        let placed = self.press_on(hit.list, hit.row, Self::place_of(&hit, None));
        if !was_held
            && self.holding_to_move()
            && let Some(row) = hit.row
        {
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
            });
        }
        placed
    }

    /// The left button let go at `point`. After a press that picked a row up, a release on
    /// another row, cell or list places the row there as a click would, keeping the cell it was
    /// grabbed by on a grid; a release on the pressed spot keeps the hold; a release outside
    /// every list lets go. Without such a press it does nothing.
    pub(crate) fn left_release(&mut self, point: [f32; 2], size: [f32; 2]) -> Option<MenuEvent<A>> {
        let grab = self.grab.take()?;
        if self.actions.is_some() || !self.holding_to_move() {
            return None;
        }
        let Some(hit) = self.hit(point, size) else {
            self.release();
            return None;
        };
        let on_the_pressed_spot = self.data.lists[hit.list].id == grab.list
            && hit.row == Some(grab.row)
            && hit.at == grab.at;
        if on_the_pressed_spot {
            return None;
        }
        if self.data.lists[hit.list].layout.is_slots() && hit.slot.is_none() {
            self.release();
            return None;
        }
        self.press_on(hit.list, hit.row, Self::place_of(&hit, Some(grab.offset)))
    }

    /// Where a press on `hit` puts a held item: the cell under it, less `offset` columns and
    /// rows, or the slot under it.
    fn place_of(hit: &Hit, offset: Option<GridPos>) -> Option<Place> {
        hit.at
            .map(|at| Place::Cell(offset.map_or(at, |offset| at.back_by(offset))))
            .or(hit.slot.map(|(_, id)| Place::Slot(id)))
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

    fn step_list(&mut self, forward: bool) {
        let count = self.data.lists.len();
        if count > 0 {
            self.set_focus_list(wrap(self.focus, count, forward));
            if self.holding_to_move() {
                self.enter_focused_list();
            }
        }
    }

    /// An arrow key. On a rows list Up and Down step the row and Left and Right the list. On a
    /// grid they jump to the nearest item, or with an item held to move step the place marker.
    fn arrow(&mut self, direction: Direction) {
        if self
            .data
            .lists
            .get(self.focus)
            .is_some_and(|list| list.layout.is_slots())
        {
            if !self.step_slot(direction) && matches!(direction, Direction::Left | Direction::Right)
            {
                self.step_list(direction == Direction::Right);
            }
            return;
        }
        let Some(extent) = self.focused_grid_extent() else {
            match direction {
                Direction::Up | Direction::Down => self.step_row(direction == Direction::Down),
                Direction::Left | Direction::Right => self.step_list(direction == Direction::Right),
            }
            return;
        };
        if self.holding_to_move() {
            self.step_marker(direction, extent);
        } else if !self.step_item(direction)
            && matches!(direction, Direction::Left | Direction::Right)
        {
            self.step_list(direction == Direction::Right);
        }
    }

    /// Moves the focus of the focused grid to the nearest item in `direction`; false when there
    /// is none.
    fn step_item(&mut self, direction: Direction) -> bool {
        let list = &self.data.lists[self.focus];
        let view = &mut self.views[self.focus];
        let Some(from) = list.rows.get(view.focus).and_then(|row| row.cell.as_ref()) else {
            return false;
        };
        let others: Vec<(usize, &GridCell)> = list
            .rows
            .iter()
            .enumerate()
            .filter(|(row, _)| *row != view.focus)
            .filter_map(|(row, item)| Some((row, item.cell.as_ref()?)))
            .collect();
        let Some(found) = grid::nearest(from, others.iter().map(|(_, cell)| *cell), direction)
        else {
            return false;
        };
        view.focus = others[found].0;
        view.reveal.set(true);
        true
    }

    /// Moves the focus of the focused slots panel to the nearest slot in `direction`; false when
    /// there is none.
    fn step_slot(&mut self, direction: Direction) -> bool {
        let list = &self.data.lists[self.focus];
        let view = &mut self.views[self.focus];
        let cells = list.layout.slots().map(|place| &place.cell);
        let Some(found) = slots::nearest(cells, view.focus, direction) else {
            return false;
        };
        view.focus = found;
        view.reveal.set(true);
        true
    }

    /// Steps the place marker one cell within the focused grid, `extent` columns and rows in all;
    /// leaving by a side goes to the neighbouring list.
    fn step_marker(&mut self, direction: Direction, (width, height): (u32, u32)) {
        let GridPos { column, row } = self.marker;
        match direction {
            Direction::Left if column == 0 => return self.step_list(false),
            Direction::Right if u32::from(column) + 1 >= width => return self.step_list(true),
            Direction::Left => self.marker.column = column - 1,
            Direction::Right => self.marker.column = column + 1,
            Direction::Up => self.marker.row = row.saturating_sub(1),
            Direction::Down => {
                self.marker.row = row.saturating_add(1).min(last_index(height));
            }
        }
        self.views[self.focus].reveal.set(true);
    }

    /// Enter or a click on list `index`, over `row` if any and, on a grid, the cell `at`: picks
    /// `row` up with nothing held, lets go on the held row's own list or cell, and otherwise asks
    /// to move the held row here.
    fn press_on(
        &mut self,
        index: usize,
        row: Option<usize>,
        at: Option<Place>,
    ) -> Option<MenuEvent<A>> {
        let id = self.data.lists.get(index)?.id;
        let Some(held) = self.held.take() else {
            let row = row?;
            let list = &self.data.lists[index];
            let cell = &list.rows.get(row)?.cell;
            if list.layout.is_grid() && cell.is_none() {
                return None;
            }
            if let Some(cell) = cell {
                self.marker = cell.at;
            }
            self.held = Some(Held {
                list: id,
                row,
                purpose: Purpose::Move,
            });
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
        Some(MenuEvent::MoveRequested {
            item: moved.item.clone(),
            from: held.list,
            to: id,
            at: target,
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
    use crate::menu::{MenuEvent, MenuStack};
    use crate::text::{Anchor, ScreenText};

    const SIZE: [f32; 2] = [1280.0, 720.0];
    const WIDE: [f32; 2] = [1600.0, 720.0];
    const COLOR: [u8; 4] = PaintRole::Text.default_color();
    const FOCUS: [u8; 4] = PaintRole::TextFocused.default_color();

    /// A requested move as `(item, from, to)`.
    type Moved = (u32, ListId, ListId);

    fn row(label: &str, count: Option<u32>, tooltip: Option<&str>, item: u32) -> ListRow<u32> {
        ListRow {
            label: label.to_owned(),
            count,
            tooltip: tooltip.map(Tooltip::from),
            compared: None,
            item,
            actions: vec![],
            cell: None,
            slot: None,
            corners: Corners::default(),
        }
    }

    fn list(id: u32, title: &str, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
        ItemList {
            id: ListId(id),
            title: title.to_owned(),
            layout: ListLayout::Rows,
            rows,
        }
    }

    fn lists_of(lists: Vec<ItemList<u32>>) -> ItemLists<u32> {
        ItemLists {
            lists,
            back: None,
            bar: Vec::new(),
        }
    }

    fn with_back(lists: Vec<ItemList<u32>>, back: u32) -> ItemLists<u32> {
        ItemLists {
            lists,
            back: Some(back),
            bar: Vec::new(),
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

    /// Every text of the tooltips shown, in paint order, measured at 10 points a character.
    fn tip_texts(stack: &MenuStack<u32>) -> Vec<ScreenText> {
        stack
            .tooltips(SIZE, &|text, _| text.chars().count() as f32 * 10.0)
            .into_iter()
            .flat_map(|paint| paint.texts)
            .collect()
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
        stack.click([640.0, row_y(0)], SIZE, false);
        stack.click([5.0, 5.0], SIZE, false);
        stack.click(over(0, 2, 5), SIZE, false);
        let misses = (moves(&mut stack), marked(&stack));
        stack.click(over(0, 2, 1), SIZE, false);
        let clicked_up = (moves(&mut stack), marked(&stack));
        stack.click(over(1, 2, 5), SIZE, false);
        let clicked_down_on_the_empty_space = (moves(&mut stack), marked(&stack));
        stack.click(over(1, 2, 0), SIZE, false);
        stack.click(over(0, 2, 0), SIZE, false);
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
        stack.click(over(0, 2, 0), SIZE, false);
        stack.click(over(1, 2, 0), SIZE, false);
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
        stack.click(over(2, 3, 0), SIZE, false);
        stack.click(over(0, 3, 0), SIZE, false);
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
            by_click.click(over_in(WIDE[0], from, 4, 0), WIDE, false);
            by_click.click(over_in(WIDE[0], to, 4, 0), WIDE, false);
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
            tip_texts(stack)
                .into_iter()
                .filter(|t| {
                    TIPS.iter()
                        .any(|tip| tip.lines().next() == Some(t.text.as_str()))
                })
                .inspect(|t| {
                    assert!(
                        [
                            PaintRole::Text,
                            PaintRole::TextFocused,
                            PaintRole::TextWarning
                        ]
                        .map(PaintRole::default_color)
                        .contains(&t.color),
                        "{t:?}"
                    );
                })
                .map(|t| (t.text, t.anchor, t.offset))
                .collect()
        };
        let left_of_first = |row: usize, tip: &str| {
            (
                tip.lines().next().unwrap_or_default().to_owned(),
                Anchor::Right,
                [288.0 - 16.0 - 1280.0, row_y(row) - 360.0],
            )
        };
        let right_of_last = |row: usize, tip: &str| {
            (
                tip.lines().next().unwrap_or_default().to_owned(),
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

        let texts = tip_texts(&stack);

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
        let tips_on_empty = tip_texts(&stack);
        for key in [Key::Enter, Key::ArrowUp, Key::ArrowDown] {
            press(&mut stack, key);
        }
        stack.click(over(0, 2, 0), SIZE, false);
        stack.right_click(over(0, 2, 0), SIZE);
        stack.scroll(3.0);
        let after_keys = (moves(&mut stack), marked(&stack), tip_texts(&stack));
        press(&mut stack, Key::ArrowRight);
        let on_rifle = tip_texts(&stack);
        press(&mut stack, Key::ArrowLeft);
        let back_on_empty = tip_texts(&stack);
        press(&mut stack, Key::Enter);

        assert!(!is_shown(&tips_on_empty, "Semi-auto."));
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
        stack.click(over(0, 1, 0), SIZE, false);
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
        let closed_tips = tip_texts(&by_space);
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
            is_shown(&closed_tips, "Holds 30."),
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
        by_click.click([172.0, row_y(1)], SIZE, false);
        let by_click_texts = by_click.texts(SIZE);
        let by_click_events = by_click.take_events();
        let mut on_the_flask = MenuStack::new();
        on_the_flask.push_lists(data.clone());
        on_the_flask.right_click(over(1, 2, 1), SIZE);
        on_the_flask.click([1108.0, row_y(1)], SIZE, false);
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
        by_click.click([172.0, row_y(0)], SIZE, false);
        let click_started = (by_click.take_events(), marked(&by_click));
        by_click.click(over(1, 2, 0), SIZE, false);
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
        let by_click_on_a_row = closed_by(&|stack| stack.click(over(1, 2, 0), SIZE, false));
        let by_click_on_nothing = closed_by(&|stack| stack.click([5.0, 5.0], SIZE, false));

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
        by_click.click([172.0, row_y(0)], SIZE, false);
        by_click.click(over(0, 2, 1), SIZE, false);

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
        let by_click = released_by(&|stack| stack.click(over(0, 2, 0), SIZE, false));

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
        stack.click(over(1, 2, 0), SIZE, false);
        stack.click([5.0, 5.0], SIZE, false);
        stack.click(over(0, 2, 7), SIZE, false);
        let on_no_row = (marked(&stack), stack.take_events());
        stack.click(over(0, 2, 1), SIZE, false);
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
            let closed = tip_texts(&stack);
            press(&mut stack, Key::Space);
            let open = stack.texts(SIZE);
            let open_tips = tip_texts(&stack);
            press(&mut stack, Key::Escape);
            let again = tip_texts(&stack);

            assert!(is_shown(&closed, tip), "{tip} shows while closed");
            assert_eq!(
                shape(&open, "Unload"),
                (anchor, [x, row_y(0) - 360.0], 18.0, FOCUS),
                "list {at}"
            );
            assert!(!is_shown(&open_tips, tip), "{tip} is hidden while open");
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

    /// Points per grid cell on every screen below that fits its grids at the ceiling.
    const CELL: f32 = 48.0;
    /// The top of a grid's first row, under the title band.
    const TOP: f32 = 56.0;

    /// A requested move as `(item, from, to, at)`.
    type Placed = (u32, ListId, ListId, Option<Place>);

    fn gcell(column: u16, row: u16, width: u16, height: u16) -> GridCell {
        GridCell {
            at: pos(column, row),
            width,
            height,
        }
    }

    fn pos(column: u16, row: u16) -> GridPos {
        GridPos { column, row }
    }

    fn on_grid(label: &str, item: u32, cell: GridCell) -> ListRow<u32> {
        ListRow {
            cell: Some(cell),
            ..row(label, None, None, item)
        }
    }

    fn grid_list(id: u32, title: &str, width: u16, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
        ItemList {
            layout: ListLayout::Grid { width },
            ..list(id, title, rows)
        }
    }

    fn rect(min: [f32; 2], max: [f32; 2]) -> Rect {
        Rect { min, max }
    }

    /// The box of `cell` on a grid whose left edge is `left`, at `pitch` points a cell, unscrolled.
    fn box_of(left: f32, pitch: f32, cell: &GridCell) -> Rect {
        let min = [
            left + f32::from(cell.at.column) * pitch,
            TOP + f32::from(cell.at.row) * pitch,
        ];
        rect(
            min,
            [
                min[0] + f32::from(cell.width) * pitch,
                min[1] + f32::from(cell.height) * pitch,
            ],
        )
    }

    /// A point over the middle of the cell at `column` and `row` of a grid at `left`.
    fn over_cell(left: f32, pitch: f32, column: u16, row: u16) -> [f32; 2] {
        [
            left + (f32::from(column) + 0.5) * pitch,
            TOP + (f32::from(row) + 0.5) * pitch,
        ]
    }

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

    /// The labels of the boxes drawn in the focus colour; the place marker has none.
    fn focused_cells(stack: &MenuStack<u32>) -> Vec<String> {
        stack
            .cells(SIZE)
            .into_iter()
            .filter(|cell| cell.color == FOCUS)
            .filter_map(|cell| cell.label)
            .collect()
    }

    fn cell_labels(stack: &MenuStack<u32>) -> Vec<String> {
        stack
            .cells(SIZE)
            .into_iter()
            .filter_map(|cell| cell.label)
            .collect()
    }

    /// The place marker: the one box with no label.
    fn marker(stack: &MenuStack<u32>) -> Option<CellPaint> {
        stack
            .cells(SIZE)
            .into_iter()
            .find(|cell| cell.label.is_none())
    }

    /// The box labelled `label`.
    fn cell_of(stack: &MenuStack<u32>, label: &str) -> CellPaint {
        stack
            .cells(SIZE)
            .into_iter()
            .find(|cell| cell.label.as_deref() == Some(label))
            .unwrap_or_else(|| panic!("no cell {label:?}"))
    }

    /// The inventory (list 10, 8 wide) and crate (list 20, 8 wide) grids and the slots rows list
    /// (30) at 1280 wide: 16 columns at 48 points, so the lists start at 32, 480 and 928.
    fn placing_stack() -> MenuStack<u32> {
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
            grid_list(
                20,
                "Crate",
                8,
                vec![on_grid("Bandage", 3, gcell(0, 0, 1, 1))],
            ),
            list(30, "Slots", vec![row("Mag", None, None, 4)]),
        ])
    }

    const INVENTORY_LEFT: f32 = 32.0;
    const CRATE_LEFT: f32 = 480.0;
    const SLOTS_LEFT: f32 = 928.0;

    #[test]
    fn a_rows_list_ignores_its_rows_cells_and_draws_as_before() {
        let stack = stack_of(vec![
            list(
                1,
                "Slots",
                vec![
                    ListRow {
                        cell: Some(gcell(3, 3, 2, 2)),
                        ..row("Rifle", Some(1), None, 1)
                    },
                    ListRow {
                        cell: Some(gcell(0, 0, 1, 1)),
                        ..row("Medkit", None, None, 2)
                    },
                ],
            ),
            grid_list(
                2,
                "Crate",
                4,
                vec![on_grid("Bandage", 3, gcell(0, 0, 1, 1))],
            ),
        ]);

        let texts = stack.texts(SIZE);
        let cells = stack.cells(SIZE);

        // A 320-point rows list and a 4-column grid at 48 points: 576 wide, starting at 352.
        assert_eq!(find(&texts, "Rifle").offset[0], 352.0);
        assert_eq!(find(&texts, "Rifle").anchor, Anchor::Left);
        assert_eq!(y_of(find(&texts, "Rifle")), row_y(0));
        assert_eq!(y_of(find(&texts, "Medkit")), row_y(1));
        assert_eq!(find(&texts, "1").anchor, Anchor::Right);
        assert_eq!(
            cells
                .iter()
                .map(|cell| cell.label.as_deref())
                .collect::<Vec<_>>(),
            [Some("Bandage")],
            "only the grid's item is a box; the rows list's cells are ignored"
        );
        assert_eq!(cells[0].rect, box_of(736.0, CELL, &gcell(0, 0, 1, 1)));
    }

    #[test]
    fn a_grid_draws_each_item_as_a_labelled_box_over_its_cells_plus_one_spare_row() {
        let stack = stack_of(vec![grid_list(
            1,
            "Inventory",
            8,
            vec![
                on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                on_grid("Medkit", 2, gcell(4, 1, 2, 2)),
            ],
        )]);
        // 8 columns at 48 points are 384 wide and centred: left edge 448; 3 rows and a spare row.
        let band = rect([448.0, TOP], [832.0, TOP + 4.0 * CELL]);

        let cells = stack.cells(SIZE);
        let texts = stack.texts(SIZE);
        let rows = stack.visible_rows(SIZE);

        assert_eq!(
            cells,
            [
                CellPaint {
                    rect: rect([448.0, 56.0], [640.0, 104.0]),
                    clip: band,
                    color: FOCUS,
                    text_color: FOCUS,
                    width: 2.0,
                    label: Some("Rifle".to_owned()),
                    corners: Corners::default(),
                },
                CellPaint {
                    rect: rect([640.0, 104.0], [736.0, 200.0]),
                    clip: band,
                    color: COLOR,
                    text_color: COLOR,
                    width: 1.0,
                    label: Some("Medkit".to_owned()),
                    corners: Corners::default(),
                },
            ]
        );
        assert_eq!(find(&texts, "Inventory").anchor, Anchor::Center);
        assert_eq!(find(&texts, "Inventory").offset[0], 0.0);
        assert!(
            !is_shown(&texts, "Rifle") && !is_shown(&texts, "Medkit"),
            "the labels are drawn in the boxes: {texts:?}"
        );
        assert!(
            rows.contains(&band),
            "the panel encloses the grid: {rows:?}"
        );
    }

    #[test]
    fn three_grids_and_a_rows_list_show_side_by_side_in_the_games_order() {
        // Inventory 8, breakdown 5 and crate 8 columns: 21 in all, the budget at 1280 wide.
        let stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))],
            ),
            grid_list(
                2,
                "Breakdown",
                5,
                vec![on_grid("Round", 2, gcell(0, 0, 1, 1))],
            ),
            grid_list(3, "Crate", 8, vec![on_grid("Medkit", 3, gcell(0, 0, 1, 1))]),
            list(4, "Slots", vec![row("Mag", None, None, 4)]),
        ]);

        for (size, pitch, lefts) in [
            (SIZE, 36.0, [6.0, 358.0, 602.0, 954.0]),
            ([1920.0, 1080.0], 48.0, [200.0, 648.0, 952.0, 1400.0]),
        ] {
            let cells = stack.cells(size);
            let texts = stack.texts(size);

            let boxes: Vec<_> = cells.iter().map(|cell| cell.rect).collect();
            let expected: Vec<_> = lefts[..3]
                .iter()
                .map(|left| box_of(*left, pitch, &gcell(0, 0, 1, 1)))
                .collect();
            assert_eq!(boxes, expected, "boxes at {size:?}");
            let widths = [8.0 * pitch, 5.0 * pitch, 8.0 * pitch];
            for ((title, left), width) in ["Inventory", "Breakdown", "Crate"]
                .into_iter()
                .zip(lefts)
                .zip(widths)
            {
                assert_eq!(
                    find(&texts, title).offset[0],
                    left + width / 2.0 - size[0] / 2.0,
                    "{title} at {size:?}"
                );
            }
            let slot = find(&texts, "Mag");
            assert_eq!(slot.anchor, Anchor::Left);
            assert_eq!(slot.offset[0], lefts[3], "the rows list at {size:?}");
            assert_eq!(slot.offset[1] + size[1] / 2.0, 72.0);
        }
    }

    #[test]
    fn set_lists_with_new_cell_positions_moves_each_item_and_keeps_focus_on_its_item() {
        let rows_at = |medkit: GridCell, rifle: GridCell, medkit_first: bool| {
            let rifle = on_grid("Rifle", 1, rifle);
            let medkit = on_grid("Medkit", 2, medkit);
            let rows = if medkit_first {
                vec![medkit, rifle]
            } else {
                vec![rifle, medkit]
            };
            lists_of(vec![grid_list(1, "Inventory", 8, rows)])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(rows_at(gcell(4, 0, 1, 1), gcell(0, 0, 4, 1), false));
        stack.hover(over_cell(448.0, CELL, 4, 0), SIZE);
        let before = focused_cells(&stack);

        stack.set_lists(rows_at(gcell(0, 2, 1, 1), gcell(4, 1, 4, 1), true));

        assert_eq!(before, ["Medkit"], "the medkit has the focus");
        let medkit = cell_of(&stack, "Medkit");
        let rifle = cell_of(&stack, "Rifle");
        assert_eq!(medkit.rect, box_of(448.0, CELL, &gcell(0, 2, 1, 1)));
        assert_eq!(rifle.rect, box_of(448.0, CELL, &gcell(4, 1, 4, 1)));
        assert_eq!(
            (medkit.color, rifle.color),
            (FOCUS, COLOR),
            "the focus stays on the medkit, which moved in the rows"
        );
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
            by_click.click(medkit, SIZE, false);
            by_click.click(target, SIZE, false);
            let mut by_enter = placing_stack();
            by_enter.click(medkit, SIZE, false);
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

    /// The labels of the boxes that start with the hold marker.
    fn marked_cells(stack: &MenuStack<u32>) -> Vec<String> {
        cell_labels(stack)
            .into_iter()
            .filter(|label| label.starts_with("» "))
            .collect()
    }

    #[test]
    fn placing_over_another_item_is_reported() {
        let mut stack = placing_stack();
        let before = stack.top_lists().cloned();

        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        let held = marked_cells(&stack);
        stack.click(over_cell(INVENTORY_LEFT, CELL, 1, 0), SIZE, false);
        let on_the_rifle = placements(&mut stack);
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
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

        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        let held = marked_cells(&stack);
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);
        let medkit = (placements(&mut stack), marked_cells(&stack));
        stack.click(over_cell(INVENTORY_LEFT, CELL, 0, 0), SIZE, false);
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
    fn overlapping_and_out_of_width_cells_draw_as_given_and_the_later_one_is_hit() {
        // 4 columns at 48 points, centred: left edge 544.
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                on_grid("A", 1, gcell(0, 0, 2, 2)),
                on_grid("B", 2, gcell(1, 1, 2, 1)),
                on_grid("C", 3, gcell(3, 0, 3, 1)),
            ],
        )]);

        let drawn: Vec<_> = stack
            .cells(SIZE)
            .into_iter()
            .map(|cell| cell.rect)
            .collect();
        stack.click(over_cell(544.0, CELL, 1, 1), SIZE, false);
        let on_the_overlap = marked_cells(&stack);
        press(&mut stack, Key::Escape);
        stack.click(over_cell(544.0, CELL, 4, 0), SIZE, false);
        let past_the_width = marked_cells(&stack);

        assert_eq!(
            drawn,
            [
                box_of(544.0, CELL, &gcell(0, 0, 2, 2)),
                box_of(544.0, CELL, &gcell(1, 1, 2, 1)),
                box_of(544.0, CELL, &gcell(3, 0, 3, 1)),
            ],
            "every item is drawn where the game put it, in the order given"
        );
        assert_eq!(on_the_overlap, ["» B"], "the later item is the one hit");
        assert_eq!(
            past_the_width,
            ["» C"],
            "an item past the width is hit where drawn"
        );
    }

    #[test]
    fn hovering_a_cell_shows_its_tooltip_beside_its_grid() {
        // Two 8-column grids at 48 points: 832 wide with the gap, so they start at 224 and 672.
        let tipped = |label: &str, item: u32, cell: GridCell, tip: &str| ListRow {
            tooltip: Some(tip.into()),
            ..on_grid(label, item, cell)
        };
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![tipped("Bandage", 1, gcell(2, 1, 1, 1), "Stops bleeding.")],
            ),
            grid_list(
                2,
                "Crate",
                8,
                vec![tipped("Rifle", 2, gcell(0, 0, 2, 1), "Loaded.")],
            ),
        ]);

        stack.hover(over_cell(224.0, CELL, 2, 1), SIZE);
        let on_the_bandage = tip_texts(&stack);
        stack.hover(over_cell(672.0, CELL, 1, 0), SIZE);
        let on_the_rifle = tip_texts(&stack);

        let tip = find(&on_the_bandage, "Stops bleeding.");
        assert_eq!(
            (tip.anchor, tip.offset[0]),
            (Anchor::Right, 224.0 - 16.0 - SIZE[0])
        );
        let item_top = TOP + CELL;
        assert!(
            (item_top..=item_top + CELL).contains(&y_of(tip)),
            "the tooltip is level with the item: {}",
            y_of(tip)
        );
        assert!(!is_shown(&on_the_bandage, "Loaded."));
        let tip = find(&on_the_rifle, "Loaded.");
        assert_eq!(
            (tip.anchor, tip.offset[0]),
            (Anchor::Left, 672.0 + 384.0 + 16.0)
        );
        assert!(
            (TOP..=TOP + CELL).contains(&y_of(tip)),
            "the tooltip is level with the item: {}",
            y_of(tip)
        );
        assert!(!is_shown(&on_the_rifle, "Stops bleeding."));
    }

    #[test]
    fn a_target_pick_from_a_cell_targets_an_item_in_another_grid() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![acting(
                    on_grid("Magazine", 10, gcell(0, 0, 1, 1)),
                    vec![load(), unload()],
                )],
            ),
            grid_list(2, "Crate", 8, vec![on_grid("Rifle", 20, gcell(2, 0, 2, 1))]),
        ]);

        stack.right_click(over_cell(224.0, CELL, 0, 0), SIZE);
        let open = stack.texts(SIZE);
        press(&mut stack, Key::Enter);
        let picking = marked_cells(&stack);
        stack.click(over_cell(672.0, CELL, 5, 1), SIZE, false);
        let after_empty = (stack.take_events(), marked_cells(&stack));
        stack.click(over_cell(672.0, CELL, 3, 0), SIZE, false);
        let events = stack.take_events();

        let load_text = find(&open, LOAD_LABEL);
        assert_eq!(
            (load_text.anchor, load_text.offset[0]),
            (Anchor::Right, 224.0 - 16.0 - SIZE[0])
        );
        assert!(is_shown(&open, "Unload"));
        assert_eq!(picking, [PICKING_LOAD_FROM_MAGAZINE]);
        assert_eq!(
            after_empty,
            (vec![], vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()]),
            "an empty cell does nothing and keeps picking"
        );
        assert_eq!(events, [action_picked(LOAD, 10, 1, Some((20, 2)))]);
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
    fn left_or_right_past_a_grids_edge_goes_to_the_neighbouring_list() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Pack",
                4,
                vec![
                    on_grid("Lone", 1, gcell(0, 0, 1, 1)),
                    on_grid("Solo", 2, gcell(1, 0, 1, 1)),
                ],
            ),
            list(2, "Slots", vec![row("Row", None, None, 3)]),
        ]);

        press(&mut stack, Key::ArrowRight);
        let within = (focused_cells(&stack), focused(&stack.texts(SIZE)).len());
        press(&mut stack, Key::ArrowRight);
        let past_the_edge = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowRight);
        let wrapped = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowLeft);
        let back = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowLeft);
        let left_again = (focused_cells(&stack), focused_labels(&stack));

        assert_eq!(within, (vec!["Solo".to_owned()], 0));
        assert_eq!(past_the_edge, (vec![], "Row".to_owned()));
        assert_eq!(wrapped, (vec!["Solo".to_owned()], String::new()));
        assert_eq!(
            back,
            (vec!["Lone".to_owned()], String::new()),
            "Left within the grid goes to the item on its left"
        );
        assert_eq!(
            left_again,
            (vec![], "Row".to_owned()),
            "Left past the grid's edge wraps to the neighbouring list"
        );
    }

    #[test]
    fn up_or_down_with_nothing_beyond_keeps_focus() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Pack",
                4,
                vec![
                    on_grid("Top", 1, gcell(0, 0, 1, 1)),
                    on_grid("Bottom", 2, gcell(0, 1, 1, 1)),
                ],
            ),
            list(2, "Slots", vec![row("Row", None, None, 3)]),
        ]);

        press(&mut stack, Key::ArrowUp);
        let up_from_top = (focused_cells(&stack), focused_labels(&stack));
        press(&mut stack, Key::ArrowDown);
        let down = focused_cells(&stack);
        press(&mut stack, Key::ArrowDown);
        let down_from_bottom = (focused_cells(&stack), focused_labels(&stack));

        assert_eq!(up_from_top, (vec!["Top".to_owned()], String::new()));
        assert_eq!(down, ["Bottom"]);
        assert_eq!(down_from_bottom, (vec!["Bottom".to_owned()], String::new()));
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
            })
        );
        assert_eq!(marked_cells(&stack), ["» Rifle"]);
    }

    fn corner_text(text: &str, color: [u8; 4]) -> Option<CornerText> {
        Some(CornerText {
            text: text.to_owned(),
            color,
        })
    }

    fn with_corners(row: ListRow<u32>, corners: Corners) -> ListRow<u32> {
        ListRow { corners, ..row }
    }

    #[test]
    fn a_changed_corner_text_redraws_and_keeps_focus_on_its_cell() {
        let orange = [255, 140, 0, 255];
        let magazine = |text: &str| Corners {
            bottom_left: corner_text(text, orange),
            ..Corners::default()
        };
        let pack = |text: &str| {
            lists_of(vec![grid_list(
                1,
                "Pack",
                8,
                vec![
                    on_grid("Rifle", 1, gcell(0, 0, 2, 1)),
                    with_corners(on_grid("Mag", 2, gcell(2, 0, 1, 1)), magazine(text)),
                ],
            )])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(pack("17/30"));
        stack.hover(over_cell(448.0, CELL, 2, 0), SIZE);
        let before = cell_of(&stack, "Mag").corners;

        stack.set_lists(pack("16/30"));
        let after = cell_of(&stack, "Mag").corners;

        assert_eq!(before, magazine("17/30"));
        assert_eq!(after, magazine("16/30"), "the new text is drawn");
        assert_eq!(
            focused_cells(&stack),
            ["Mag"],
            "the focus stays on the cell"
        );
    }

    #[test]
    fn a_focused_cell_keeps_its_corner_colours() {
        let yellow = [255, 220, 0, 255];
        let white = [255, 255, 255, 255];
        let corners = Corners {
            top_right: corner_text("85%", yellow),
            bottom_right: corner_text("3", white),
            ..Corners::default()
        };
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![
                with_corners(on_grid("A", 1, gcell(0, 0, 1, 1)), corners.clone()),
                with_corners(on_grid("B", 2, gcell(2, 0, 1, 1)), corners.clone()),
            ],
        )]);

        let on_a = (cell_of(&stack, "A"), cell_of(&stack, "B"));
        stack.hover(over_cell(448.0, CELL, 2, 0), SIZE);
        let on_b = (cell_of(&stack, "A"), cell_of(&stack, "B"));

        assert_eq!(on_a.0.color, FOCUS);
        assert_eq!(on_b.1.color, FOCUS);
        for cell in [&on_a.0, &on_a.1, &on_b.0, &on_b.1] {
            assert_eq!(cell.corners, corners, "focus never changes a corner colour");
        }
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
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn a_grid_row_without_a_cell_is_not_shown_and_focus_skips_it() {
        let hidden = row("Hidden", None, None, 9);
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            8,
            vec![
                on_grid("A", 1, gcell(0, 0, 1, 1)),
                hidden,
                on_grid("B", 2, gcell(2, 0, 1, 1)),
            ],
        )]);

        let shown = cell_labels(&stack);
        press(&mut stack, Key::ArrowRight);
        let right = focused_cells(&stack);
        press(&mut stack, Key::ArrowLeft);
        let left = focused_cells(&stack);

        assert_eq!(shown, ["A", "B"]);
        assert!(!is_shown(&stack.texts(SIZE), "Hidden"));
        assert_eq!(right, ["B"]);
        assert_eq!(left, ["A"]);
    }

    #[test]
    fn switching_a_list_between_rows_and_grid_keeps_focus_on_its_item() {
        let mut stack = stack_of(vec![list(
            1,
            "Pack",
            vec![
                row("r1", None, None, 1),
                row("r2", None, None, 2),
                row("r3", None, None, 3),
            ],
        )]);
        press(&mut stack, Key::ArrowDown);
        press(&mut stack, Key::ArrowDown);
        let as_rows = focused_labels(&stack);

        stack.set_lists(lists_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                on_grid("r3", 3, gcell(0, 0, 1, 1)),
                on_grid("r1", 1, gcell(1, 0, 1, 1)),
                on_grid("r2", 2, gcell(2, 0, 1, 1)),
            ],
        )]));

        assert_eq!(as_rows, "r3");
        assert_eq!(
            focused_cells(&stack),
            ["r3"],
            "the focus follows the item, not its index"
        );
    }

    /// One 40-row grid, 1 column wide (48 points a cell), with an item `r00` to `r39` on each row.
    fn forty_rows() -> MenuStack<u32> {
        stack_of(vec![grid_list(
            1,
            "Pack",
            1,
            (0..40u16)
                .map(|i| on_grid(&format!("r{i:02}"), u32::from(i) + 1, gcell(0, i, 1, 1)))
                .collect(),
        )])
    }

    #[test]
    fn a_forty_row_grid_scrolls_to_keep_the_focused_item_in_view() {
        let mut stack = forty_rows();
        let at_start = stack.cells(SIZE);

        presses(&mut stack, Key::ArrowDown, 30);
        let cells = stack.cells(SIZE);

        // 12 whole rows fit in the 608 points between the bands; row 30 ends the view.
        assert_eq!(
            at_start[0].rect,
            box_of(616.0, CELL, &gcell(0, 0, 1, 1)),
            "one column at 48 points, centred: left edge 616"
        );
        let focused = cells
            .iter()
            .find(|cell| cell.label.as_deref() == Some("r30"))
            .expect("the focused item is drawn");
        assert_eq!(focused.color, FOCUS);
        assert_eq!(
            focused.rect.min[1],
            TOP + 11.0 * CELL,
            "its row is the last whole one"
        );
        assert_eq!(focused.clip, rect([616.0, TOP], [664.0, 664.0]));
        assert!(
            cells
                .iter()
                .all(|cell| cell.rect.max[1] > TOP && cell.rect.min[1] < 664.0),
            "only items in view are drawn: {cells:?}"
        );
        assert!(cells.len() <= 13, "{} boxes", cells.len());
    }

    #[test]
    fn the_wheel_scrolls_a_grid_by_grid_rows() {
        let mut stack = forty_rows();
        let _ = stack.cells(SIZE);

        stack.scroll(3.0);
        let after_three = cell_of(&stack, "r03").rect;
        let row_two_is_out = !cell_labels(&stack).contains(&"r02".to_owned());
        let fourth = cell_of(&stack, "r04").rect;
        stack.scroll(0.5);
        let after_half = cell_of(&stack, "r04").rect;
        stack.scroll(0.5);
        let after_a_whole = cell_of(&stack, "r04").rect;
        stack.scroll(1000.0);
        let at_the_end = cell_of(&stack, "r39").rect;

        assert_eq!(after_three.min[1], TOP, "row 3 is the first in view");
        assert!(row_two_is_out);
        assert_eq!(after_half, fourth, "half a row stays pending");
        assert_eq!(after_a_whole.min[1], TOP, "two halves are a row");
        assert_eq!(
            at_the_end.min[1],
            TOP + 10.0 * CELL,
            "the last row and the spare row end the view: 41 rows, 12 in view"
        );
    }

    /// A 4-wide grid (list 1, left edge 352) holding the medkit, beside a rows list (2, left 736).
    fn grid_and_slots() -> MenuStack<u32> {
        stack_of(vec![
            grid_list(1, "Pack", 4, vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]),
            list(2, "Slots", vec![row("Mag", None, None, 2)]),
        ])
    }

    #[test]
    fn moving_between_a_grid_and_a_rows_list_reports_a_cell_only_for_the_grid() {
        let slot = [736.0 + 160.0, row_y(0)];
        let mut to_rows = grid_and_slots();
        to_rows.click(over_cell(352.0, CELL, 0, 0), SIZE, false);
        to_rows.click(slot, SIZE, false);
        let to_rows_by_click = placements(&mut to_rows);
        let mut to_rows_by_key = grid_and_slots();
        press(&mut to_rows_by_key, Key::Enter);
        to_rows_by_key.hover(slot, SIZE);
        press(&mut to_rows_by_key, Key::Enter);
        let mut from_rows = grid_and_slots();
        from_rows.click(slot, SIZE, false);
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
    fn a_grid_of_width_zero_is_one_column_wide() {
        // One column at 48 points, centred: left edge 616.
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            0,
            vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))],
        )]);

        stack.click(over_cell(616.0, CELL, 0, 0), SIZE, false);
        stack.click(over_cell(616.0, CELL, 3, 0), SIZE, false);
        stack.click(over_cell(616.0, CELL, 3, 1), SIZE, false);
        let beyond_the_width = placements(&mut stack);
        let mut marker_boxes = Vec::new();
        for key in [Key::ArrowRight, Key::ArrowLeft, Key::ArrowRight] {
            press(&mut stack, key);
            marker_boxes.push(marker(&stack).map(|marker| marker.rect));
        }

        assert_eq!(beyond_the_width, []);
        assert_eq!(
            marker_boxes,
            [Some(box_of(616.0, CELL, &gcell(0, 0, 1, 1))); 3],
            "the marker cannot leave column 0"
        );
        assert_eq!(placements(&mut stack), [], "nothing was placed");
        let own = stack.cells(SIZE);
        assert_eq!(own[0].clip.max[0], 616.0 + CELL);
    }

    #[test]
    fn a_grid_of_width_zero_places_on_its_own_spare_row_in_column_zero() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            0,
            vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))],
        )]);

        stack.click(over_cell(616.0, CELL, 0, 0), SIZE, false);
        stack.click(over_cell(616.0, CELL, 0, 1), SIZE, false);

        assert_eq!(
            placements(&mut stack),
            [(1, ListId(1), ListId(1), Some(Place::Cell(pos(0, 1))))]
        );
    }

    #[test]
    fn set_lists_focus_never_lands_on_a_row_without_a_cell() {
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                on_grid("A", 1, gcell(0, 0, 1, 1)),
                on_grid("C", 3, gcell(2, 0, 1, 1)),
            ],
        )]);

        stack.set_lists(lists_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![
                row("Hidden", None, None, 9),
                on_grid("C", 3, gcell(2, 0, 1, 1)),
            ],
        )]));
        let after_removal = focused_cells(&stack);

        assert_eq!(after_removal, ["C"], "the focus skips the hidden row 0");
    }

    #[test]
    fn a_grid_of_rows_without_cells_survives_every_input() {
        let hidden = |item| row("Hidden", None, None, item);
        let mut stack = stack_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![on_grid("A", 1, gcell(0, 0, 1, 1))],
        )]);
        stack.set_lists(lists_of(vec![grid_list(
            1,
            "Pack",
            4,
            vec![hidden(1), hidden(2)],
        )]));
        let at = over_cell(544.0, CELL, 0, 0);

        for key in [
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::Enter,
            Key::Space,
            Key::Enter,
            Key::ArrowDown,
        ] {
            press(&mut stack, key);
        }
        stack.hover(at, SIZE);
        stack.click(at, SIZE, false);
        stack.right_click(at, SIZE);
        stack.scroll(3.0);
        let _ = stack.texts(SIZE);
        let _ = stack.visible_rows(SIZE);

        assert_eq!(stack.cells(SIZE), [], "no box, and no place marker");
        assert_eq!(stack.take_events(), []);
    }

    #[test]
    fn past_the_budget_the_pitch_is_the_floor_and_clicks_land_where_the_cells_are_drawn() {
        let one = |label: &str, item| vec![on_grid(label, item, gcell(0, 0, 1, 1))];
        let mut stack = stack_of(vec![
            grid_list(1, "A", 8, one("a", 1)),
            grid_list(2, "B", 8, one("b", 2)),
            grid_list(3, "C", 9, one("c", 3)),
            list(4, "Slots", vec![row("Mag", None, None, 4)]),
        ]);

        let cells = stack.cells(SIZE);
        let mut picked = Vec::new();
        for cell in &cells {
            let centre = [
                (cell.rect.min[0] + cell.rect.max[0]) / 2.0,
                (cell.rect.min[1] + cell.rect.max[1]) / 2.0,
            ];
            stack.click(centre, SIZE, false);
            picked.push(marked_cells(&stack));
            press(&mut stack, Key::Escape);
        }

        // 8 + 8 + 9 columns at 36 points, 320 for the slots and 3 gaps of 64: 1412 wide.
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[0].rect, box_of(-66.0, 36.0, &gcell(0, 0, 1, 1)));
        assert_eq!(cells[1].rect, box_of(286.0, 36.0, &gcell(0, 0, 1, 1)));
        assert_eq!(cells[2].rect, box_of(638.0, 36.0, &gcell(0, 0, 1, 1)));
        assert_eq!(picked, [["» a"], ["» b"], ["» c"]]);
    }

    #[test]
    fn a_click_above_the_visible_band_misses_an_item_that_straddles_its_top_edge() {
        let mut rows = vec![on_grid("Tall", 1, gcell(0, 0, 1, 3))];
        rows.extend((3..30u16).map(|i| on_grid("Fill", u32::from(i) + 1, gcell(0, i, 1, 1))));
        let mut stack = stack_of(vec![grid_list(1, "Pack", 1, rows)]);
        let _ = stack.cells(SIZE);

        stack.scroll(1.0);
        let tall = cell_of(&stack, "Tall");
        stack.click([640.0, 30.0], SIZE, false);
        let in_the_title_band = marked_cells(&stack);
        stack.click([640.0, TOP], SIZE, false);
        let on_the_edge = marked_cells(&stack);
        stack.click([640.0, 100.0], SIZE, false);
        let on_the_visible_part = marked_cells(&stack);

        assert_eq!(
            tall.rect.min[1],
            TOP - CELL,
            "the box starts above the band"
        );
        assert_eq!(tall.clip.min[1], TOP, "and is clipped to it");
        assert_eq!(in_the_title_band, Vec::<String>::new());
        assert_eq!(on_the_edge, Vec::<String>::new());
        assert_eq!(on_the_visible_part, ["» Tall"]);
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

    fn marker_box(stack: &MenuStack<u32>) -> Option<Rect> {
        marker(stack).map(|marker| marker.rect)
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
        assert_eq!(entered, at(672.0, 1, 1), "on the neighbour's focused item");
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
    fn set_lists_shrinking_a_grid_clamps_the_marker_and_a_vanished_held_item_sends_nothing() {
        let grid = |rows| lists_of(vec![grid_list(1, "Pack", 4, rows)]);
        let tall = || {
            vec![
                on_grid("Medkit", 1, gcell(0, 0, 1, 1)),
                on_grid("Far", 2, gcell(0, 5, 1, 1)),
            ]
        };
        let mut shrunk = MenuStack::new();
        shrunk.push_lists(grid(tall()));
        press(&mut shrunk, Key::Enter);
        presses(&mut shrunk, Key::ArrowDown, 10);
        let on_the_old_bottom = marker_box(&shrunk);
        let mut vanished = MenuStack::new();
        vanished.push_lists(grid(tall()));
        press(&mut vanished, Key::Enter);

        shrunk.set_lists(grid(vec![on_grid("Medkit", 1, gcell(0, 0, 1, 1))]));
        vanished.set_lists(grid(vec![on_grid("Other", 3, gcell(0, 0, 1, 1))]));
        let after_vanishing = (marker_box(&vanished), marked_cells(&vanished));
        press(&mut vanished, Key::Enter);

        assert_eq!(
            on_the_old_bottom,
            Some(box_of(544.0, CELL, &gcell(0, 6, 1, 1)))
        );
        assert_eq!(
            marker_box(&shrunk),
            Some(box_of(544.0, CELL, &gcell(0, 1, 1, 1))),
            "the new grid has two rows"
        );
        assert_eq!(marked_cells(&shrunk), ["» Medkit"]);
        assert_eq!(after_vanishing, (None, vec![]));
        assert_eq!(
            placements(&mut vanished),
            [],
            "the hold is gone with its item"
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
    fn a_release_on_the_pressed_item_keeps_it_held_and_click_click_still_places() {
        let mut grid = placing_stack();
        let mut rows = stack_of(vec![
            list(0, "Player", rows_named("p", 3, 10)),
            list(1, "Crate", rows_named("c", 2, 20)),
        ]);
        let third_cell = over_cell(INVENTORY_LEFT, CELL, 2, 0);

        grid.click(third_cell, SIZE, false);
        grid.left_release(third_cell, SIZE);
        let held = marked_cells(&grid);
        let quiet = grid.take_events();
        grid.hover(over_cell(CRATE_LEFT, CELL, 5, 1), SIZE);
        let marker_on_hover = marker_box(&grid);
        grid.click(over_cell(CRATE_LEFT, CELL, 5, 1), SIZE, false);
        rows.click(over(0, 2, 0), SIZE, false);
        rows.left_release(over(0, 2, 0), SIZE);
        let held_row = marked(&rows);
        rows.click(over(1, 2, 0), SIZE, false);

        assert_eq!(held, ["» Rifle"], "the release keeps the hold");
        assert_eq!(quiet, []);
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
        assert_eq!(held_row, ["» p00"]);
        assert_eq!(moves(&mut rows), [(10, ListId(0), ListId(1))]);
    }

    #[test]
    fn a_release_outside_every_list_lets_go_and_sends_nothing() {
        let mut stack = placing_stack();
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);

        stack.left_release([5.0, 5.0], SIZE);
        let after = (
            stack.take_events(),
            marked_cells(&stack),
            marker_box(&stack),
        );
        stack.click(over_cell(CRATE_LEFT, CELL, 3, 0), SIZE, false);

        assert_eq!(after, (vec![], vec![], None));
        assert_eq!(
            (stack.take_events(), marked_cells(&stack)),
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
            (vec![action_picked(UNLOAD, 10, 7, None)], vec![]),
            "an action that needs nothing is sent at once"
        );
        assert_eq!(
            picking,
            (vec![], vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()]),
            "an action that needs a row starts the pick"
        );
        assert_eq!(
            by_target.take_events(),
            [action_picked(LOAD, 10, 7, Some((20, 8)))]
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
            assert_eq!(stack.take_events(), [], "double click {how}");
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
            (vec![], vec!["» Rifle".to_owned()]),
            "a hold made with the keyboard is not a drag"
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
        kept.click(over_cell(224.0, CELL, 4, 0), SIZE, false);
        dropped.click(over_cell(224.0, CELL, 4, 0), SIZE, false);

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
            (dropped.take_events(), marked_cells(&dropped)),
            (vec![], vec![]),
            "a release after the item is gone picks nothing up"
        );
    }

    #[test]
    fn a_release_while_the_action_list_is_open_does_nothing() {
        let mut stack = rb_stack();
        stack.hover(over(0, 2, 0), SIZE);
        press(&mut stack, Key::Space);
        let opened = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        stack.left_release(over(1, 2, 0), SIZE);

        assert!(opened, "Space opened the action list");
        assert_eq!(stack.take_events(), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
        assert!(
            is_shown(&stack.texts(SIZE), LOAD_LABEL),
            "the release leaves the action list open"
        );
    }

    #[test]
    fn a_release_over_a_tooltip_counts_as_outside_and_cancels() {
        let mut stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![ListRow {
                    tooltip: Some("Stops bleeding.".into()),
                    ..on_grid("Bandage", 1, gcell(2, 1, 1, 1))
                }],
            ),
            grid_list(2, "Crate", 8, vec![]),
        ]);
        stack.click(over_cell(224.0, CELL, 2, 1), SIZE, false);
        let tooltip_shown = is_shown(&tip_texts(&stack), "Stops bleeding.");

        stack.left_release([150.0, TOP + CELL + 24.0], SIZE);

        assert!(tooltip_shown, "the tooltip is beside the grid");
        assert_eq!(stack.take_events(), []);
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
        assert_eq!(marker_box(&stack), None);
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
        stack.click([5.0, 5.0], SIZE, false);
        stack.left_release([5.0, 5.0], SIZE);

        assert_eq!(marked_cells(&stack), ["» Rifle"], "the hold is kept");
        assert_eq!(stack.take_events(), []);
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
        assert_eq!(stack.take_events(), [], "the release moves nothing");
        assert_eq!(marked_cells(&stack), ["» Rifle"], "the hold stays");
    }

    #[test]
    fn reordering_rows_mid_drag_keeps_the_grab_on_the_pressed_item() {
        let mut stack = placing_stack();
        stack.click(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE, false);

        stack.set_lists(placing_lists(vec![
            on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
            on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
        ]));
        stack.left_release(over_cell(INVENTORY_LEFT, CELL, 4, 0), SIZE);

        assert_eq!(stack.take_events(), []);
        assert_eq!(
            marked_cells(&stack),
            ["» Medkit"],
            "a release on the pressed item keeps the hold"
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
        assert_eq!(marked(&over_the_column), ["» s01"]);
        assert_eq!(
            marked_cells(&in_the_gap),
            ["» Big"],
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

        press(&mut stack, Key::Space);
        let after_space = is_shown(&stack.texts(SIZE), "Unload");
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::Enter);
        stack.right_click(at, SIZE);
        stack.click(at, SIZE, false);
        let after_all = is_shown(&stack.texts(SIZE), "Unload");

        assert!(!after_space, "Space opens nothing on a row the grid hides");
        assert!(!after_all);
        assert_eq!(stack.cells(SIZE), []);
        assert_eq!(stack.take_events(), []);
    }

    use moho_input::bindings::Binding;

    use crate::menu::{RowNode, RowRole};

    /// The middle of the first of two bar entries on `SIZE`: 192 wide from x 448, in the 32-point
    /// strip centred in the bottom band.
    const FIRST_ENTRY: [f32; 2] = [544.0, 692.0];
    /// What the Details entry chooses.
    const DETAILS: u32 = 100;
    /// What the Close entry chooses.
    const CLOSE: u32 = 101;

    fn bar_entry(label: &str, bindings: Vec<Binding>, action: u32) -> KeyBarEntry<u32> {
        KeyBarEntry {
            label: label.to_owned(),
            bindings,
            greyed: false,
            action,
        }
    }

    /// Details on D, then Close on Tab.
    fn details_and_close() -> Vec<KeyBarEntry<u32>> {
        vec![
            bar_entry("Details", vec![Binding::key(Key::D)], DETAILS),
            bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
        ]
    }

    fn barred(lists: Vec<ItemList<u32>>, bar: Vec<KeyBarEntry<u32>>) -> ItemLists<u32> {
        ItemLists {
            bar,
            ..lists_of(lists)
        }
    }

    fn barred_stack(lists: Vec<ItemList<u32>>, bar: Vec<KeyBarEntry<u32>>) -> MenuStack<u32> {
        let mut stack = MenuStack::new();
        stack.push_lists(barred(lists, bar));
        stack
    }

    /// The event for choosing bar entry `action` with `focused` as `(item, list)`.
    fn bar_chosen(action: u32, focused: Option<(u32, u32)>) -> MenuEvent<u32> {
        MenuEvent::BarChosen {
            action,
            focused: focused.map(|(item, list)| RowRef {
                item,
                list: ListId(list),
            }),
        }
    }

    /// The bar choices since the last call; every other event is dropped.
    fn bar_choices(stack: &mut MenuStack<u32>) -> Vec<MenuEvent<u32>> {
        stack
            .take_events()
            .into_iter()
            .filter(|event| matches!(event, MenuEvent::BarChosen { .. }))
            .collect()
    }

    /// Two lists of three rows: list 1 holds items 10, 11, 12 and list 2 holds 20, 21, 22.
    fn two_lists() -> Vec<ItemList<u32>> {
        vec![
            list(1, "A", rows_named("a", 3, 10)),
            list(2, "B", rows_named("b", 3, 20)),
        ]
    }

    #[test]
    fn a_lists_screen_draws_its_bar_entries_in_order_along_the_bottom() {
        let stack = barred_stack(two_lists(), details_and_close());

        let cells = stack.bar_cells(SIZE);

        assert_eq!(cells.len(), 2, "{cells:?}");
        assert_eq!(cells[0].label.as_deref(), Some("Details [D]"));
        assert_eq!(cells[1].label.as_deref(), Some("Close [Tab]"));
        assert_eq!(
            cells[0].rect,
            Rect {
                min: [448.0, 676.0],
                max: [640.0, 708.0],
            }
        );
        assert_eq!(
            cells[1].rect,
            Rect {
                min: [640.0, 676.0],
                max: [832.0, 708.0],
            }
        );
        assert!(
            cells
                .iter()
                .all(|cell| cell.color == COLOR && cell.width == 1.0)
        );
    }

    #[test]
    fn a_bar_choice_names_the_focused_row_of_the_focused_list() {
        let mut stack = barred_stack(two_lists(), details_and_close());

        press(&mut stack, Key::ArrowRight);
        presses(&mut stack, Key::ArrowDown, 2);
        press(&mut stack, Key::D);

        assert_eq!(
            stack.take_events(),
            [bar_chosen(DETAILS, Some((22, 2)))],
            "the third row of the second list"
        );
    }

    #[test]
    fn a_bar_click_names_the_focused_row_too() {
        let mut stack = barred_stack(two_lists(), details_and_close());

        press(&mut stack, Key::ArrowDown);
        stack.click(FIRST_ENTRY, SIZE, false);

        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((11, 1)))]);
    }

    #[test]
    fn a_bar_choice_on_an_empty_focused_list_names_no_row() {
        let lists = vec![
            list(1, "A", rows_named("a", 2, 10)),
            list(2, "B", Vec::new()),
        ];
        let mut stack = barred_stack(lists, details_and_close());

        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::D);
        stack.click(FIRST_ENTRY, SIZE, false);

        assert_eq!(
            stack.take_events(),
            [bar_chosen(DETAILS, None), bar_chosen(DETAILS, None)]
        );
    }

    #[test]
    fn a_bar_choice_changes_nothing_and_new_data_keeps_the_focus() {
        let data = barred(two_lists(), details_and_close());
        let mut stack = MenuStack::new();
        stack.push_lists(data.clone());
        press(&mut stack, Key::ArrowRight);
        press(&mut stack, Key::ArrowDown);
        let before = focused_labels(&stack);

        press(&mut stack, Key::D);
        let chosen = stack.take_events();
        let after = (stack.top_lists().cloned(), focused_labels(&stack));
        let renamed = ItemLists {
            lists: vec![
                list(1, "A", rows_named("a", 3, 10)),
                list(2, "B", rows_named("x", 3, 20)),
            ],
            ..data.clone()
        };
        stack.set_lists(renamed);
        let answered = focused_labels(&stack);
        stack.pop();

        assert_eq!(before, "b01");
        assert_eq!(chosen, [bar_chosen(DETAILS, Some((21, 2)))]);
        assert_eq!(
            after,
            (Some(data), "b01".to_owned()),
            "data and focus unchanged"
        );
        assert_eq!(
            answered, "x01",
            "the focused row is kept across the new data"
        );
        assert!(!stack.is_open(), "the choice pushed no screen");
    }

    #[test]
    fn the_bar_takes_no_key_or_click_while_actions_are_open() {
        let mut stack = barred_stack(rig_and_backpack(), details_and_close());
        press(&mut stack, Key::Space);
        let opened = is_shown(&stack.texts(SIZE), LOAD_LABEL);

        press(&mut stack, Key::D);
        let by_key = bar_choices(&mut stack);
        let still_open = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        stack.click(FIRST_ENTRY, SIZE, false);
        let by_click = bar_choices(&mut stack);
        let closed_by_the_click = !is_shown(&stack.texts(SIZE), LOAD_LABEL);
        press(&mut stack, Key::D);
        let live_again = bar_choices(&mut stack);

        assert!(opened);
        assert_eq!(by_key, [], "the open action list owns every key");
        assert!(still_open, "a bar key does not close the actions");
        assert_eq!(by_click, [], "a click outside the actions only closes them");
        assert!(closed_by_the_click);
        assert_eq!(live_again, [bar_chosen(DETAILS, Some((10, 7)))]);
    }

    #[test]
    fn a_bar_choice_while_holding_keeps_the_hold() {
        let mut stack = barred_stack(
            vec![list(1, "A", rows_named("a", 3, 10))],
            details_and_close(),
        );
        press(&mut stack, Key::Enter);
        press(&mut stack, Key::ArrowDown);

        press(&mut stack, Key::D);
        stack.click(FIRST_ENTRY, SIZE, false);

        assert_eq!(
            stack.take_events(),
            [
                bar_chosen(DETAILS, Some((11, 1))),
                bar_chosen(DETAILS, Some((11, 1)))
            ],
            "the focused row, not the held one"
        );
        assert_eq!(marked(&stack), ["» a00"], "the row is still held");
    }

    #[test]
    fn a_bar_choice_during_a_target_pick_keeps_the_pick() {
        let mut stack = barred_stack(rig_and_backpack(), details_and_close());
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Enter);
        let picking = is_shown(&stack.texts(SIZE), PICKING_LOAD_FROM_MAGAZINE);

        press(&mut stack, Key::D);

        assert!(picking, "the load action waits for a target");
        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((10, 7)))]);
        assert!(
            is_shown(&stack.texts(SIZE), PICKING_LOAD_FROM_MAGAZINE),
            "the pick goes on"
        );
    }

    #[test]
    fn space_bound_on_the_bar_still_opens_the_rows_actions() {
        let bar = vec![
            bar_entry("Sort", vec![Binding::key(Key::Space)], DETAILS),
            bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
        ];
        let mut stack = barred_stack(rig_and_backpack(), bar);

        press(&mut stack, Key::Space);
        let opened = is_shown(&stack.texts(SIZE), LOAD_LABEL);
        let by_space = bar_choices(&mut stack);
        press(&mut stack, Key::Space);
        press(&mut stack, Key::Tab);

        assert!(opened, "Space opened the row's action list");
        assert_eq!(by_space, [], "Sort is not chosen");
        assert_eq!(
            stack.take_events(),
            [bar_chosen(CLOSE, Some((10, 7)))],
            "the bar works once the actions are closed"
        );
    }

    #[test]
    fn the_screens_own_keys_win_over_the_bar_on_a_lists_screen() {
        let reserved = [
            Input::Key(Key::ArrowUp),
            Input::Key(Key::ArrowDown),
            Input::Key(Key::ArrowLeft),
            Input::Key(Key::ArrowRight),
            Input::Key(Key::Enter),
            Input::Key(Key::Escape),
            Input::Key(Key::Space),
            Input::Mouse(MouseButton::Left),
            Input::Mouse(MouseButton::Right),
        ];
        for input in reserved {
            let bar = vec![
                bar_entry("Sort", vec![Binding::from(input)], DETAILS),
                bar_entry("Close", vec![Binding::key(Key::Tab)], CLOSE),
            ];
            let mut stack = barred_stack(rig_and_backpack(), bar);

            stack.on_key(input, true, false);
            let reserved_press = bar_choices(&mut stack);
            press(&mut stack, Key::Escape);
            press(&mut stack, Key::Tab);
            let control = bar_choices(&mut stack);

            assert_eq!(reserved_press, [], "{input:?} belongs to the screen");
            assert!(
                matches!(control[..], [MenuEvent::BarChosen { action: CLOSE, .. }]),
                "{input:?}: the bar is live again: {control:?}"
            );
        }
    }

    #[test]
    fn backspace_is_not_reserved_on_a_lists_screen_so_a_bar_entry_can_take_it() {
        let bar = vec![bar_entry(
            "Sort",
            vec![Binding::key(Key::Backspace)],
            DETAILS,
        )];
        let mut stack = barred_stack(two_lists(), bar);

        press(&mut stack, Key::Backspace);

        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((10, 1)))]);
    }

    #[test]
    fn a_lists_screen_exposes_its_bar_entries_as_button_nodes() {
        let mut bar = details_and_close();
        bar[0].greyed = true;
        let stack = barred_stack(two_lists(), bar);

        let nodes = stack.row_nodes(SIZE);

        assert_eq!(
            nodes,
            [
                RowNode {
                    rect: Rect {
                        min: [448.0, 676.0],
                        max: [640.0, 708.0],
                    },
                    label: "Details [D]".to_owned(),
                    role: RowRole::Button,
                    enabled: false,
                },
                RowNode {
                    rect: Rect {
                        min: [640.0, 676.0],
                        max: [832.0, 708.0],
                    },
                    label: "Close [Tab]".to_owned(),
                    role: RowRole::Button,
                    enabled: true,
                },
            ]
        );
    }

    #[test]
    fn a_greyed_entry_on_a_lists_screen_ignores_its_key_and_click() {
        let mut bar = details_and_close();
        bar[0].greyed = true;
        let mut stack = barred_stack(two_lists(), bar);

        press(&mut stack, Key::D);
        stack.click(FIRST_ENTRY, SIZE, false);
        let greyed = stack.take_events();
        press(&mut stack, Key::Tab);
        let enabled = stack.take_events();

        assert_eq!(
            greyed,
            [],
            "nothing is chosen and the click is not passed on"
        );
        assert_eq!(enabled, [bar_chosen(CLOSE, Some((10, 1)))]);
    }

    #[test]
    fn a_middle_mouse_binding_chooses_its_entry_once_on_a_lists_screen() {
        let middle = Input::Mouse(MouseButton::Middle);
        let bar = vec![bar_entry(
            "Sort",
            vec![Binding::mouse(MouseButton::Middle)],
            DETAILS,
        )];
        let mut stack = barred_stack(two_lists(), bar);

        stack.on_key(middle, true, false);
        stack.on_key(middle, true, true);
        stack.on_key(middle, false, false);

        assert_eq!(stack.take_events(), [bar_chosen(DETAILS, Some((10, 1)))]);
    }

    #[test]
    fn grid_boxes_and_the_marker_take_the_cell_roles_not_the_text_roles() {
        let cell = [11, 22, 33, 255];
        let focused_cell = [44, 55, 66, 255];
        let mut stack = placing_stack();
        stack.palette_mut().set(PaintRole::Cell, cell);
        stack
            .palette_mut()
            .set(PaintRole::CellFocused, focused_cell);
        stack.palette_mut().set(PaintRole::Text, [77, 88, 99, 255]);
        stack
            .palette_mut()
            .set(PaintRole::TextFocused, [99, 88, 77, 255]);

        let colours = ["Rifle", "Medkit", "Bandage"].map(|label| cell_of(&stack, label).color);
        press(&mut stack, Key::Enter);
        let marker_colour = marker(&stack).map(|marker| marker.color);

        assert_eq!(colours, [focused_cell, cell, cell]);
        assert_eq!(marker_colour, Some(focused_cell), "the place marker");
    }

    #[test]
    fn list_texts_take_the_text_roles_not_the_cell_roles() {
        let mut stack = stack_of(vec![list(1, "A", rows_named("a", 2, 10))]);
        stack.palette_mut().set(PaintRole::Cell, [11, 22, 33, 255]);
        stack
            .palette_mut()
            .set(PaintRole::CellFocused, [44, 55, 66, 255]);

        let texts = stack.texts(SIZE);

        assert_eq!(find(&texts, "A").color, COLOR);
        assert_eq!(find(&texts, "a00").color, FOCUS);
        assert_eq!(find(&texts, "a01").color, COLOR);
    }

    /// The text of an empty slot, as the default palette has it.
    const EMPTY_TEXT: [u8; 4] = PaintRole::SlotEmptyText.default_color();
    const UNEQUIP: u32 = 3;

    fn slot_part(
        id: u32,
        (column, row): (u16, u16),
        (width, height): (u16, u16),
        empty: &str,
    ) -> PanelPart {
        PanelPart::Slot(SlotPlace {
            id: SlotId(id),
            cell: gcell(column, row, width, height),
            empty: empty.to_owned(),
        })
    }

    fn slots_list(
        id: u32,
        title: &str,
        parts: Vec<PanelPart>,
        rows: Vec<ListRow<u32>>,
    ) -> ItemList<u32> {
        ItemList {
            layout: ListLayout::Slots { parts },
            ..list(id, title, rows)
        }
    }

    fn in_slot(label: &str, item: u32, slot: u32) -> ListRow<u32> {
        ListRow {
            slot: Some(SlotId(slot)),
            ..row(label, None, None, item)
        }
    }

    fn unequip() -> RowAction<u32> {
        action("Unequip", UNEQUIP, ActionTarget::Itself)
    }

    /// The five slots of a cross, "Armor" in the centre: Helmet 1, Long gun 1 2, Armor 3,
    /// Long gun 2 4 and Backpack 5, each one cell.
    fn gear_parts() -> Vec<PanelPart> {
        vec![
            slot_part(1, (1, 0), (1, 1), "Helmet (empty)"),
            slot_part(2, (0, 1), (1, 1), "Long gun 1 (empty)"),
            slot_part(3, (1, 1), (1, 1), "Armor (empty)"),
            slot_part(4, (2, 1), (1, 1), "Long gun 2 (empty)"),
            slot_part(5, (1, 2), (1, 1), "Backpack (empty)"),
        ]
    }

    /// The inventory grid (list 10, 8 wide: Rifle 1 and Medkit 2) beside the gear panel (list 40,
    /// three cells wide) holding `rows`. Eleven columns at 48 points: the lists start at 344 and
    /// 792.
    fn gear_stack_with(rows: Vec<ListRow<u32>>) -> MenuStack<u32> {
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
            slots_list(40, "Gear", gear_parts(), rows),
        ])
    }

    /// The gear screen with a vest in the Armor slot.
    fn gear_stack() -> MenuStack<u32> {
        gear_stack_with(vec![in_slot("Vest", 10, 3)])
    }

    /// The gear screen with every slot full, each item named after its slot.
    fn full_gear_stack() -> MenuStack<u32> {
        gear_stack_with(vec![
            in_slot("Helmet", 31, 1),
            in_slot("Long gun 1", 32, 2),
            in_slot("Armor", 33, 3),
            in_slot("Long gun 2", 34, 4),
            in_slot("Backpack", 35, 5),
        ])
    }

    const GEAR_GRID_LEFT: f32 = 344.0;
    const GEAR_SLOTS_LEFT: f32 = 792.0;

    /// A point over the middle of the gear panel's cell at `column` and `row`.
    fn over_slot(column: u16, row: u16) -> [f32; 2] {
        over_cell(GEAR_SLOTS_LEFT, CELL, column, row)
    }

    /// A point over the medkit of the gear screen's inventory grid.
    fn over_medkit() -> [f32; 2] {
        over_cell(GEAR_GRID_LEFT, CELL, 4, 0)
    }

    /// The labels and rectangles of the boxes drawn, in order.
    fn boxes(stack: &MenuStack<u32>, size: [f32; 2]) -> Vec<(String, Rect)> {
        stack
            .cells(size)
            .into_iter()
            .map(|cell| (cell.label.unwrap_or_default(), cell.rect))
            .collect()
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
    fn a_grid_a_slots_panel_and_a_rows_list_lay_out_left_to_right() {
        let stack = stack_of(vec![
            grid_list(
                1,
                "Inventory",
                8,
                vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))],
            ),
            slots_list(
                2,
                "Gear",
                vec![slot_part(1, (0, 0), (3, 1), "Backpack (empty)")],
                vec![],
            ),
            list(3, "Slots", vec![row("Mag", None, None, 4)]),
        ]);

        // 11 grid and panel columns share the 832 points the rows list and gaps leave: 48 each.
        // The lists start at 152, 600 and 808.
        let drawn = boxes(&stack, SIZE);
        let texts = stack.texts(SIZE);

        assert_eq!(
            drawn,
            [
                ("Rifle".to_owned(), box_of(152.0, 48.0, &gcell(0, 0, 1, 1))),
                (
                    "Backpack (empty)".to_owned(),
                    box_of(600.0, 48.0, &gcell(0, 0, 3, 1))
                ),
            ]
        );
        assert_eq!(find(&texts, "Gear").anchor, Anchor::Center);
        assert_eq!(
            find(&texts, "Gear").offset[0],
            600.0 + 72.0 - SIZE[0] / 2.0,
            "the title is centred over the panel"
        );
        assert_eq!(find(&texts, "Mag").anchor, Anchor::Left);
        assert_eq!(find(&texts, "Mag").offset[0], 808.0);
    }

    #[test]
    fn an_empty_slot_draws_its_empty_text_in_the_empty_role() {
        let stack = stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                slot_part(1, (0, 0), (2, 1), "Backpack (empty)"),
                slot_part(2, (0, 1), (1, 1), "Helmet (empty)"),
            ],
            vec![],
        )]);

        let drawn: Vec<_> = stack
            .cells(SIZE)
            .into_iter()
            .map(|cell| (cell.label.unwrap_or_default(), cell.color, cell.text_color))
            .collect();

        assert_eq!(
            drawn,
            [
                ("Backpack (empty)".to_owned(), FOCUS, EMPTY_TEXT),
                ("Helmet (empty)".to_owned(), COLOR, EMPTY_TEXT),
            ],
            "the box takes the slot's stroke and the text its own role, focused or not"
        );
    }

    #[test]
    fn a_full_slot_shows_label_corners_tooltip_and_opens_actions() {
        let corners = Corners {
            top_left: corner_text("A", [255, 220, 0, 255]),
            bottom_right: corner_text("x2", [255, 255, 255, 255]),
            ..Corners::default()
        };
        let carbine = ListRow {
            tooltip: Some("Short barrel.".into()),
            actions: vec![unequip()],
            corners: corners.clone(),
            ..in_slot("Carbine", 11, 2)
        };
        let mut stack = gear_stack_with(vec![carbine]);

        stack.hover(over_slot(0, 1), SIZE);
        let slot = cell_of(&stack, "Carbine");
        let tipped = tip_texts(&stack);
        press(&mut stack, Key::Space);
        let open = stack.texts(SIZE);
        let open_tips = tip_texts(&stack);
        press(&mut stack, Key::Enter);

        assert_eq!(slot.rect, box_of(GEAR_SLOTS_LEFT, CELL, &gcell(0, 1, 1, 1)));
        assert_eq!((slot.color, slot.text_color), (FOCUS, FOCUS));
        assert_eq!(slot.corners, corners);
        let tip = find(&tipped, "Short barrel.");
        assert_eq!(
            (tip.anchor, tip.offset[0]),
            (Anchor::Left, GEAR_SLOTS_LEFT + 144.0 + 16.0),
            "the tooltip is beside the panel"
        );
        assert!(
            (TOP + CELL..=TOP + 2.0 * CELL).contains(&y_of(tip)),
            "the tooltip is level with the slot: {}",
            y_of(tip)
        );
        assert!(is_shown(&open, "Unequip"), "Space opens the actions");
        assert!(
            !is_shown(&open_tips, "Short barrel."),
            "they take the tooltip's place"
        );
        assert_eq!(stack.take_events(), [action_picked(UNEQUIP, 11, 40, None)]);
    }

    #[test]
    fn placing_on_a_slot_requests_a_move_to_that_slot() {
        let target = over_slot(0, 1);
        let mut by_click = gear_stack();
        by_click.click(over_medkit(), SIZE, false);
        by_click.click(target, SIZE, false);
        let mut by_enter = gear_stack();
        by_enter.click(over_medkit(), SIZE, false);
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
        by_click.click(over_medkit(), SIZE, false);
        by_click.click(target, SIZE, false);
        let mut by_enter = gear_stack();
        by_enter.click(over_medkit(), SIZE, false);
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
        by_click.click(over_slot(1, 1), SIZE, false);
        let held = marked_cells(&by_click);
        by_click.click(target, SIZE, false);
        let mut by_enter = gear_stack();
        by_enter.click(over_slot(1, 1), SIZE, false);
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
    fn a_double_click_on_a_full_slot_picks_its_first_action() {
        let carbine = ListRow {
            actions: vec![unequip(), unload()],
            ..in_slot("Carbine", 11, 2)
        };
        let mut stack = gear_stack_with(vec![carbine]);
        let mut on_an_empty_slot = gear_stack();

        stack.click(over_slot(0, 1), SIZE, true);
        on_an_empty_slot.click(over_slot(1, 0), SIZE, true);

        assert_eq!(stack.take_events(), [action_picked(UNEQUIP, 11, 40, None)]);
        assert_eq!(marked_cells(&stack), Vec::<String>::new());
        assert_eq!(on_an_empty_slot.take_events(), []);
        assert_eq!(marked_cells(&on_an_empty_slot), Vec::<String>::new());
    }

    #[test]
    fn arrows_from_the_cross_centre_focus_the_nearest_slot_that_way() {
        let cases = [
            (Key::ArrowLeft, "Long gun 1"),
            (Key::ArrowRight, "Long gun 2"),
            (Key::ArrowUp, "Helmet"),
            (Key::ArrowDown, "Backpack"),
        ];

        for (key, slot) in cases {
            let mut stack = full_gear_stack();
            stack.hover(over_slot(1, 1), SIZE);
            let before = focused_cells(&stack);

            press(&mut stack, key);

            assert_eq!(before, ["Armor"], "{key:?}");
            assert_eq!(focused_cells(&stack), [slot], "{key:?}");
        }
    }

    #[test]
    fn up_from_the_top_slot_and_down_from_the_bottom_slot_keep_focus() {
        let mut at_the_top = full_gear_stack();
        let mut at_the_bottom = full_gear_stack();
        at_the_top.hover(over_slot(1, 0), SIZE);
        at_the_bottom.hover(over_slot(1, 2), SIZE);

        press(&mut at_the_top, Key::ArrowUp);
        press(&mut at_the_bottom, Key::ArrowDown);

        assert_eq!(focused_cells(&at_the_top), ["Helmet"]);
        assert_eq!(focused_cells(&at_the_bottom), ["Backpack"]);
    }

    #[test]
    fn left_from_the_leftmost_slot_focuses_the_grid_on_the_left() {
        let mut stack = full_gear_stack();
        stack.hover(over_slot(0, 1), SIZE);
        let before = focused_cells(&stack);

        press(&mut stack, Key::ArrowLeft);

        assert_eq!(before, ["Long gun 1"]);
        assert_eq!(focused_cells(&stack), ["Rifle"]);
    }

    #[test]
    fn set_lists_with_a_slot_removed_draws_the_new_places_and_keeps_focus_by_slot_id() {
        let panel = |parts: Vec<PanelPart>, rows: Vec<ListRow<u32>>| {
            lists_of(vec![slots_list(1, "Gear", parts, rows)])
        };
        // One cell wide: the panel is 48 across, centred: left edge 616.
        let mut stack = MenuStack::new();
        stack.push_lists(panel(
            vec![
                slot_part(1, (0, 0), (1, 1), "A (empty)"),
                slot_part(2, (0, 1), (1, 1), "B (empty)"),
                slot_part(3, (0, 2), (1, 1), "C (empty)"),
            ],
            vec![in_slot("A", 1, 1), in_slot("B", 2, 2), in_slot("C", 3, 3)],
        ));
        stack.hover([616.0 + 24.0, TOP + 1.5 * CELL], SIZE);
        let before = focused_cells(&stack);

        stack.set_lists(panel(
            vec![
                slot_part(2, (0, 0), (1, 1), "B (empty)"),
                slot_part(3, (0, 1), (1, 1), "C (empty)"),
            ],
            vec![in_slot("B", 2, 2), in_slot("C", 3, 3)],
        ));

        assert_eq!(before, ["B"]);
        assert_eq!(
            boxes(&stack, SIZE),
            [
                ("B".to_owned(), box_of(616.0, CELL, &gcell(0, 0, 1, 1))),
                ("C".to_owned(), box_of(616.0, CELL, &gcell(0, 1, 1, 1))),
            ],
            "the new places, and nothing where the removed slot was"
        );
        assert_eq!(
            focused_cells(&stack),
            ["B"],
            "the focus follows the slot's id, not its index"
        );
    }

    #[test]
    fn overlapping_slots_both_draw_and_the_later_one_is_hit() {
        // Three cells across at 48 points, centred: left edge 568.
        let mut stack = stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                slot_part(1, (0, 0), (2, 2), "X (empty)"),
                slot_part(2, (1, 1), (2, 1), "Y (empty)"),
            ],
            vec![in_slot("X", 1, 1), in_slot("Y", 2, 2)],
        )]);

        let drawn = boxes(&stack, SIZE);
        stack.click(over_cell(568.0, CELL, 1, 1), SIZE, false);
        let on_the_overlap = marked_cells(&stack);
        press(&mut stack, Key::Escape);
        stack.click(over_cell(568.0, CELL, 0, 0), SIZE, false);
        let on_the_first = marked_cells(&stack);

        assert_eq!(
            drawn,
            [
                ("X".to_owned(), box_of(568.0, CELL, &gcell(0, 0, 2, 2))),
                ("Y".to_owned(), box_of(568.0, CELL, &gcell(1, 1, 2, 1))),
            ],
            "both are drawn where the game put them, in the order given"
        );
        assert_eq!(on_the_overlap, ["» Y"], "the later slot is the one hit");
        assert_eq!(on_the_first, ["» X"]);
    }

    #[test]
    fn a_gear_panel_and_an_eight_column_grid_fit_1280_wide() {
        let stack = stack_of(vec![
            grid_list(
                10,
                "Inventory",
                8,
                vec![
                    on_grid("Rifle", 1, gcell(0, 0, 4, 1)),
                    on_grid("Medkit", 2, gcell(4, 0, 1, 1)),
                ],
            ),
            slots_list(
                40,
                "Gear",
                vec![
                    slot_part(1, (0, 0), (1, 3), "Long gun 1 (empty)"),
                    slot_part(2, (1, 0), (2, 2), "Armor (empty)"),
                    slot_part(3, (3, 0), (1, 3), "Long gun 2 (empty)"),
                    slot_part(4, (0, 3), (1, 1), "Pouch 1 (empty)"),
                    slot_part(5, (1, 3), (1, 1), "Pouch 2 (empty)"),
                    slot_part(6, (2, 3), (1, 1), "Pouch 3 (empty)"),
                    slot_part(7, (3, 3), (1, 1), "Pouch 4 (empty)"),
                ],
                vec![in_slot("Carbine", 11, 1)],
            ),
        ]);

        let cells = stack.cells(SIZE);
        let bands = stack.visible_rows(SIZE);

        assert_eq!(
            cells.len(),
            2 + 7,
            "the grid's two items and the panel's seven slots are drawn"
        );
        for rect in cells.iter().map(|cell| cell.rect).chain(bands) {
            assert!(
                rect.min[0] >= 0.0 && rect.max[0] <= SIZE[0],
                "{rect:?} runs off the 0..{} window",
                SIZE[0]
            );
        }
    }

    #[test]
    fn holding_then_arrows_and_enter_place_on_an_empty_slot() {
        let mut stack = gear_stack();

        stack.click(over_medkit(), SIZE, false);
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

        by_click.click(over_slot(1, 1), SIZE, false);
        let held = marked_cells(&by_click);
        by_click.click(over_slot(1, 1), SIZE, false);
        by_enter.click(over_slot(1, 1), SIZE, false);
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

        stack.click(over_slot(1, 1), SIZE, false);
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

        clicked.click(over_medkit(), SIZE, false);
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
    fn a_row_with_no_or_an_unknown_slot_is_not_drawn() {
        let mut stack = stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                slot_part(1, (0, 0), (1, 1), "Helmet (empty)"),
                slot_part(3, (1, 0), (1, 1), "Armor (empty)"),
            ],
            vec![
                row("Free", None, None, 1),
                in_slot("Ghost", 2, 99),
                in_slot("Vest", 3, 3),
            ],
        )]);

        let labels: Vec<String> = boxes(&stack, SIZE)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        let texts = stack.texts(SIZE);
        press(&mut stack, Key::Enter);

        assert_eq!(labels, ["Helmet (empty)", "Vest"]);
        assert!(
            !is_shown(&texts, "Free") && !is_shown(&texts, "Ghost"),
            "{texts:?}"
        );
        assert_eq!(
            marked_cells(&stack),
            Vec::<String>::new(),
            "the focused empty slot picks up no hidden row"
        );
    }

    #[test]
    fn slot_boxes_take_the_slot_roles_not_the_cell_roles() {
        let slot = [11, 22, 33, 255];
        let focused_slot = [44, 55, 66, 255];
        let empty = [77, 88, 99, 255];
        let mut stack = stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                slot_part(1, (0, 0), (1, 1), "Helmet (empty)"),
                slot_part(2, (1, 0), (1, 1), "Armor (empty)"),
                slot_part(3, (2, 0), (1, 1), "Pouch (empty)"),
            ],
            vec![in_slot("Helm", 1, 1), in_slot("Vest", 2, 2)],
        )]);
        stack.palette_mut().set(PaintRole::Slot, slot);
        stack
            .palette_mut()
            .set(PaintRole::SlotFocused, focused_slot);
        stack.palette_mut().set(PaintRole::SlotEmptyText, empty);
        stack.palette_mut().set(PaintRole::Cell, [1, 2, 3, 255]);
        stack
            .palette_mut()
            .set(PaintRole::CellFocused, [4, 5, 6, 255]);

        let drawn: Vec<_> = stack
            .cells(SIZE)
            .into_iter()
            .map(|cell| (cell.label.unwrap_or_default(), cell.color, cell.text_color))
            .collect();

        assert_eq!(
            drawn,
            [
                ("Helm".to_owned(), focused_slot, focused_slot),
                ("Vest".to_owned(), slot, slot),
                ("Pouch (empty)".to_owned(), slot, empty),
            ]
        );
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
    fn space_and_right_click_on_an_empty_slot_open_no_actions() {
        let mut by_space = gear_stack();
        let mut by_click = gear_stack();
        let closed = by_space.visible_rows(SIZE);
        by_space.hover(over_slot(1, 0), SIZE);

        press(&mut by_space, Key::Space);
        by_click.right_click(over_slot(1, 0), SIZE);

        for (how, stack) in [("Space", &mut by_space), ("right click", &mut by_click)] {
            assert_eq!(stack.visible_rows(SIZE), closed, "{how}: no action list");
            assert_eq!(stack.take_events(), [], "{how}");
        }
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
        let held = marked_cells(&stack);
        stack.hover(over_slot(0, 0), SIZE);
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
    fn a_slots_list_with_no_parts_draws_nothing_and_survives_input() {
        let empty = || {
            lists_of(vec![slots_list(
                1,
                "Gear",
                vec![],
                vec![in_slot("Orphan", 1, 1)],
            )])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(empty());
        let point = [SIZE[0] / 2.0, TOP + CELL / 2.0];

        for key in [
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::Enter,
            Key::Space,
        ] {
            press(&mut stack, key);
        }
        stack.hover(point, SIZE);
        stack.click(point, SIZE, false);
        stack.click(point, SIZE, true);
        stack.right_click(point, SIZE);
        stack.set_lists(empty());
        press(&mut stack, Key::Enter);

        assert_eq!(stack.take_events(), []);
        assert_eq!(stack.cells(SIZE), []);
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    #[test]
    fn the_same_slot_id_in_two_slots_lists_is_told_apart_by_the_list() {
        let panel = |id: u32, label: &str, item: u32| {
            slots_list(
                id,
                label,
                vec![slot_part(1, (0, 0), (1, 1), "empty")],
                vec![in_slot(label, item, 1)],
            )
        };
        let mut stack = stack_of(vec![panel(41, "A item", 7), panel(42, "B item", 8)]);
        // Two one-cell panels at 48 points: the lists start at 560 and 672.
        let in_a = [560.0 + 24.0, TOP + 24.0];
        let in_b = [672.0 + 24.0, TOP + 24.0];

        stack.click(in_a, SIZE, false);
        stack.click(in_b, SIZE, false);

        assert_eq!(
            placements(&mut stack),
            [(7, ListId(41), ListId(42), Some(Place::Slot(SlotId(1))))]
        );
    }

    #[test]
    fn right_from_the_rightmost_slot_focuses_a_rows_list_on_the_right_and_stays_with_none() {
        let full = || {
            vec![
                in_slot("Helmet", 31, 1),
                in_slot("Long gun 1", 32, 2),
                in_slot("Armor", 33, 3),
                in_slot("Long gun 2", 34, 4),
                in_slot("Backpack", 35, 5),
            ]
        };
        let mut beside_rows = stack_of(vec![
            slots_list(40, "Gear", gear_parts(), full()),
            list(50, "Rows", rows_named("r", 2, 60)),
        ]);
        let mut alone = stack_of(vec![slots_list(40, "Gear", gear_parts(), full())]);
        // The panel and a rows list start at 376; alone the panel starts at 568.
        beside_rows.hover([376.0 + 2.5 * CELL, TOP + 1.5 * CELL], SIZE);
        alone.hover(over_cell(568.0, CELL, 2, 1), SIZE);

        press(&mut beside_rows, Key::ArrowRight);
        press(&mut alone, Key::ArrowRight);
        let beside = (focused_cells(&beside_rows), focused_labels(&beside_rows));
        let stayed = focused_cells(&alone);
        alone.hover(over_cell(568.0, CELL, 1, 0), SIZE);
        press(&mut alone, Key::ArrowUp);
        let top = focused_cells(&alone);
        alone.hover(over_cell(568.0, CELL, 1, 2), SIZE);
        press(&mut alone, Key::ArrowDown);
        let bottom = focused_cells(&alone);

        assert_eq!(beside, (vec![], "r00".to_owned()));
        assert_eq!(stayed, ["Long gun 2"]);
        assert_eq!(
            (top, bottom),
            (vec!["Helmet".to_owned()], vec!["Backpack".to_owned()])
        );
    }

    #[test]
    fn a_held_item_whose_slot_is_removed_by_set_lists_does_not_panic_and_placing_still_names_the_item()
     {
        let rows = || vec![in_slot("Vest", 10, 3), in_slot("Carbine", 11, 2)];
        let without_armor = || {
            let parts: Vec<PanelPart> = gear_parts()
                .into_iter()
                .filter(|part| {
                    let PanelPart::Slot(place) = part;
                    place.id != SlotId(3)
                })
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
            stack.click(over_slot(1, 1), SIZE, false);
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

    mod tooltips {
        use super::*;
        use crate::tooltip::{Compared, TooltipPaint};

        const TIP_SIZE: f32 = SETTING_SIZE;
        const TEXT: [u8; 4] = PaintRole::TooltipText.default_color();
        const CAPTION: [u8; 4] = PaintRole::TooltipCaption.default_color();

        /// A fixed-advance stand-in for the shell's text measure: 10 points a character.
        fn ten(text: &str, _size: f32) -> f32 {
            text.chars().count() as f32 * 10.0
        }

        fn shown(stack: &MenuStack<u32>) -> Vec<TooltipPaint> {
            stack.tooltips(SIZE, &ten)
        }

        fn lines(paint: &TooltipPaint) -> Vec<&str> {
            paint.texts.iter().map(|text| text.text.as_str()).collect()
        }

        fn versus(caption: &str, tip: &str) -> Option<Compared> {
            Some(Compared {
                caption: caption.to_owned(),
                tooltip: tip.into(),
            })
        }

        fn tipped(row: ListRow<u32>, tip: &str, compared: Option<Compared>) -> ListRow<u32> {
            ListRow {
                tooltip: Some(tip.into()),
                compared,
                ..row
            }
        }

        /// A grid at 224 (cells 48 points) with a bandage at column 2 and a plain item at column 4
        /// of row 1, beside an empty crate grid.
        fn bandage_stack(bandage: ListRow<u32>) -> MenuStack<u32> {
            stack_of(vec![
                grid_list(
                    1,
                    "Inventory",
                    8,
                    vec![
                        ListRow {
                            cell: Some(gcell(2, 1, 1, 1)),
                            ..bandage
                        },
                        on_grid("Stone", 2, gcell(4, 1, 1, 1)),
                    ],
                ),
                grid_list(2, "Crate", 8, vec![]),
            ])
        }

        fn on_bandage() -> [f32; 2] {
            over_cell(224.0, CELL, 2, 1)
        }

        fn on_stone() -> [f32; 2] {
            over_cell(224.0, CELL, 4, 1)
        }

        fn bandage(compared: Option<Compared>) -> ListRow<u32> {
            tipped(row("Bandage", None, None, 1), "Stops bleeding.", compared)
        }

        #[test]
        fn hovering_a_cell_with_a_compared_tooltip_shows_both() {
            let short = tipped(
                row("Bandage", None, None, 1),
                "Wrap",
                versus("Worn", "Gauze"),
            );
            let mut stack = bandage_stack(short);

            stack.hover(on_bandage(), SIZE);
            let both = shown(&stack);

            assert_eq!(both.len(), 2, "the cell's tooltip and the compared one");
            assert_eq!(lines(&both[0]), ["Wrap"]);
            assert_eq!(lines(&both[1]), ["Worn", "Gauze"], "headed by the caption");
            let own = &both[0].texts[0];
            assert_eq!(
                (own.anchor, own.offset[0]),
                (Anchor::Right, 224.0 - 16.0 - SIZE[0]),
                "the cell's own tooltip is where it was, left of the first list"
            );
            let item_top = TOP + CELL;
            assert!(
                (item_top..=item_top + CELL).contains(&y_of(own)),
                "level with the cell: {}",
                y_of(own)
            );
            let caption = &both[1].texts[0];
            assert_eq!(caption.color, CAPTION);
            assert_eq!(both[1].texts[1].color, TEXT);
            assert_eq!(caption.anchor, Anchor::Right);
            assert_eq!(y_of(caption), y_of(own), "the first lines are level");
            assert!(
                caption.offset[0] + SIZE[0] <= both[0].panel.min[0],
                "the compared tooltip is beyond the cell's, away from the list: {caption:?} {:?}",
                both[0].panel
            );
            assert!(both[1].panel.max[0] <= both[0].panel.min[0]);
        }

        #[test]
        fn a_pair_too_wide_for_the_left_of_the_first_list_goes_right_of_the_cell() {
            let mut stack = bandage_stack(bandage(versus("Equipped (primary)", "Gauze")));

            stack.hover(on_bandage(), SIZE);
            let both = shown(&stack);

            assert_eq!(both.len(), 2);
            assert_eq!(lines(&both[0]), ["Stops bleeding."]);
            assert_eq!(lines(&both[1]), ["Equipped (primary)", "Gauze"]);
            let own = &both[0].texts[0];
            let grid_right = 224.0 + 8.0 * CELL;
            assert_eq!(
                (own.anchor, own.offset[0]),
                (Anchor::Left, grid_right + 16.0),
                "both go to the other side of the grid, the row's own first"
            );
            let caption = &both[1].texts[0];
            assert_eq!(caption.anchor, Anchor::Left);
            assert!(
                caption.offset[0] >= both[0].panel.max[0],
                "the compared tooltip is beyond the row's own, away from the cell"
            );
            assert!(both[0].panel.max[0] <= both[1].panel.min[0]);
            assert_eq!(y_of(caption), y_of(own), "the first lines are level");
            for paint in &both {
                assert!(paint.panel.min[0] >= 0.0 && paint.panel.max[0] <= SIZE[0]);
            }
        }

        #[test]
        fn a_multi_line_tooltip_draws_every_line_of_the_focused_row_only() {
            let mut stack = stack_of(vec![
                list(
                    0,
                    "Carried",
                    vec![
                        row("Bandage", None, Some("Clean cloth.\nStops bleeding."), 1),
                        row("Rounds", None, Some("Loose rounds."), 2),
                    ],
                ),
                list(1, "Container", rows_named("c", 1, 10)),
            ]);

            let on_bandage = shown(&stack);
            press(&mut stack, Key::ArrowDown);
            let on_rounds = shown(&stack);

            assert_eq!(on_bandage.len(), 1);
            let texts = &on_bandage[0].texts;
            assert_eq!(
                texts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(),
                ["Clean cloth.", "Stops bleeding."]
            );
            assert_eq!(texts[0].offset, [288.0 - 16.0 - SIZE[0], row_y(0) - 360.0]);
            assert_eq!(
                (texts[1].anchor, texts[1].offset[0]),
                (texts[0].anchor, texts[0].offset[0])
            );
            assert_eq!(texts[1].offset[1] - texts[0].offset[1], 24.0);
            assert_eq!(lines(&on_rounds[0]), ["Loose rounds."]);
            assert_eq!(on_rounds.len(), 1);
        }

        #[test]
        fn a_tooltip_with_no_parts_and_no_compared_one_shows_nothing() {
            let empty = ListRow {
                tooltip: Some(Tooltip::default()),
                ..row("Bandage", None, None, 1)
            };
            let mut stack = bandage_stack(empty);

            stack.hover(on_bandage(), SIZE);

            assert_eq!(shown(&stack), [], "no empty panel");
        }

        #[test]
        fn a_slots_row_with_a_tooltip_with_no_parts_shows_nothing() {
            let empty = ListRow {
                tooltip: Some(Tooltip::default()),
                ..in_slot("Carbine", 11, 2)
            };
            let mut stack = gear_stack_with(vec![empty]);

            stack.hover(over_slot(0, 1), SIZE);

            assert_eq!(shown(&stack), []);
        }

        #[test]
        fn a_cell_without_a_compared_tooltip_shows_only_its_own() {
            let mut stack = bandage_stack(bandage(None));

            stack.hover(on_bandage(), SIZE);
            let only = shown(&stack);

            assert_eq!(only.len(), 1);
            assert_eq!(lines(&only[0]), ["Stops bleeding."]);
        }

        #[test]
        fn moving_focus_or_opening_actions_hides_both_tooltips() {
            let with_actions = acting(
                bandage(versus("Equipped (primary)", "Gauze")),
                vec![unload()],
            );
            let mut stack = bandage_stack(with_actions);

            stack.hover(on_bandage(), SIZE);
            let on_it = shown(&stack).len();
            stack.hover([0.0, 0.0], SIZE);
            let pointer_in_empty_space = shown(&stack).len();
            stack.hover(on_stone(), SIZE);
            let on_a_plain_cell = shown(&stack);
            stack.hover(on_bandage(), SIZE);
            press(&mut stack, Key::ArrowRight);
            let moved_by_key = shown(&stack);
            stack.hover(on_bandage(), SIZE);
            let back = shown(&stack).len();
            press(&mut stack, Key::Space);
            let with_actions_open = shown(&stack);

            assert_eq!(on_it, 2);
            assert_eq!(
                pointer_in_empty_space, 2,
                "the focus stays, so the tooltips do"
            );
            assert_eq!(on_a_plain_cell, []);
            assert_eq!(moved_by_key, []);
            assert_eq!(back, 2);
            assert_eq!(with_actions_open, []);
        }

        #[test]
        fn a_one_line_tooltip_draws_its_text_where_it_did() {
            let mut stack = stack_of(vec![
                list(
                    0,
                    "Carried",
                    vec![
                        row("Bandage", Some(3), Some("Clean cloth."), 1),
                        row("Rounds", Some(60), None, 2),
                    ],
                ),
                list(
                    1,
                    "Container",
                    vec![
                        row("Rifle", Some(1), None, 3),
                        row("Flask", Some(1), Some("Water."), 4),
                    ],
                ),
            ]);
            let text = |text: &str, anchor, x, row: usize| ScreenText {
                text: text.to_owned(),
                anchor,
                offset: [x, row_y(row) - 360.0],
                size: TIP_SIZE,
                color: COLOR,
                clip: None,
            };

            let on_bandage = shown(&stack);
            press(&mut stack, Key::ArrowRight);
            press(&mut stack, Key::ArrowDown);
            let on_flask = shown(&stack);

            assert_eq!(on_bandage.len(), 1);
            assert_eq!(
                on_bandage[0].texts,
                [text(
                    "Clean cloth.",
                    Anchor::Right,
                    288.0 - 16.0 - SIZE[0],
                    0
                )]
            );
            assert_eq!(on_flask.len(), 1);
            assert_eq!(
                on_flask[0].texts,
                [text("Water.", Anchor::Left, 992.0 + 16.0, 1)]
            );
        }

        #[test]
        fn a_row_with_only_a_compared_tooltip_shows_it_in_the_inner_place() {
            let only_compared = ListRow {
                compared: versus("Equipped", "Gauze"),
                ..row("Bandage", None, None, 1)
            };
            let stack = stack_of(vec![
                list(0, "Carried", vec![only_compared]),
                list(1, "Container", rows_named("c", 1, 10)),
            ]);

            let one = shown(&stack);

            assert_eq!(one.len(), 1, "no gap for the missing tooltip");
            assert_eq!(lines(&one[0]), ["Equipped", "Gauze"]);
            let caption = &one[0].texts[0];
            assert_eq!(
                (caption.anchor, caption.offset),
                (Anchor::Right, [288.0 - 16.0 - SIZE[0], row_y(0) - 360.0]),
                "where a tooltip of the row's own would go"
            );
            assert_eq!(caption.color, CAPTION);
        }

        #[test]
        fn a_focused_slots_row_shows_its_compared_tooltip() {
            let carbine = tipped(
                in_slot("Carbine", 11, 2),
                "Short barrel.",
                versus("Equipped", "Pistol"),
            );
            let mut stack = gear_stack_with(vec![carbine]);

            stack.hover(over_slot(0, 1), SIZE);
            let both = shown(&stack);
            stack.hover(over_slot(1, 0), SIZE);
            let on_an_empty_slot = shown(&stack);

            assert_eq!(both.len(), 2);
            assert_eq!(lines(&both[0]), ["Short barrel."]);
            assert_eq!(lines(&both[1]), ["Equipped", "Pistol"]);
            let own = &both[0].texts[0];
            assert_eq!(
                (own.anchor, own.offset[0]),
                (Anchor::Left, GEAR_SLOTS_LEFT + 144.0 + 16.0),
                "beside the panel"
            );
            assert!(
                both[1].texts[0].offset[0] >= both[0].panel.max[0],
                "the compared tooltip is beyond the slot's own, away from the panel"
            );
            assert_eq!(on_an_empty_slot, [], "an empty slot has no row to show");
        }
    }
}
