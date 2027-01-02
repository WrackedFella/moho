//! Item lists a game describes as data: any number of scrollable lists of rows (label and count)
//! side by side, with a move action between them. The shell owns focus, keys, layout and drawing;
//! the game decides what a move does and answers with new data.

use std::cell::{Cell, RefCell};

use crate::image::ScreenImageId;
use crate::key_bar::KeyBarEntry;
use crate::menu::{
    BAND, CONTROL_HEIGHT, DEFAULT_SIZE, MenuEvent, ROW_SIZE, Rect, SETTING_SIZE, wheel,
};
use crate::paint_role::{PaintRole, Palette};
use crate::text::{Anchor, ScreenText};
use crate::tooltip::{self, Compared, Role, Shown, Side, Tooltip, TooltipPaint};

mod actions;
mod bar;
#[cfg(test)]
mod bound_click_tests;
mod carry;
#[cfg(test)]
mod carry_tests;
mod columns;
#[cfg(test)]
mod columns_card_tests;
#[cfg(test)]
mod columns_edge_tests;
#[cfg(test)]
mod columns_tests;
#[cfg(test)]
mod expanded_tests;
#[cfg(test)]
mod fitting_tests;
#[cfg(test)]
mod fixtures;
mod focus;
#[cfg(test)]
mod frame_tests;
mod greyed;
mod grid;
#[cfg(test)]
mod grid_look_tests;
mod header;
#[cfg(test)]
mod header_tests;
mod hold;
pub(crate) use header::HeaderPaint;
pub use header::{Header, HeaderValue};
pub(crate) use hold::moved_far;
mod layout;
#[cfg(test)]
mod open_actions_tests;
pub(crate) mod overlay;
#[cfg(test)]
mod overlay_tests;
mod paint;
#[cfg(test)]
mod pin_tests;
mod prompts;
#[cfg(test)]
mod prompts_tests;
mod replace;
mod slots;
#[cfg(test)]
mod start_action_tests;
mod tabs;
#[cfg(test)]
mod tabs_tests;
#[cfg(test)]
mod tap_hold_tests;
#[cfg(test)]
mod target_tests;
mod tooltips;
pub use tabs::{Tab, Tabs};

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
    /// What the screen does with the inputs it does not use.
    pub input: InputPassing,
    /// The frame the lists are drawn in, each in a well; `None` draws them as a strip under the
    /// window's top band.
    pub frame: Option<Frame>,
    /// Choices that parts of the screen offer while they have the player's attention.
    pub prompts: Vec<Prompt<A>>,
}

impl<A> Default for ItemLists<A> {
    fn default() -> Self {
        Self {
            lists: Vec::new(),
            back: None,
            bar: Vec::new(),
            input: InputPassing::TakeAll,
            frame: None,
            prompts: Vec::new(),
        }
    }
}

/// A choice a part of an item screen offers while it has the player's attention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Prompt<A> {
    pub on: Element,
    pub entry: KeyBarEntry<A>,
}

/// A part of an item screen that has a header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Element {
    List(ListId),
    Details,
    /// The frame's header. It offers tabs only, no prompts.
    Frame,
}

/// The size of a framed item screen. Its width follows from its lists.
// not Eq: a frame will carry float fields
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    /// The largest cell size, in points; cells shrink below it to fit the window.
    pub max_cell: u16,
    /// The height in points, cut to the window less the band above and below.
    pub height: u16,
    pub header: Header,
    /// The columns, left to right; empty gives each list a column of its own, in list order.
    ///
    /// The screen's lists stay a flat set named by id; columns only say where each is drawn. A
    /// container can close while its screen is open, so every mismatch has a defined result:
    /// - a part naming a list that is not on the screen is skipped;
    /// - a column left with no part is not drawn;
    /// - a list that no column names gets a column of its own after the others, in list order;
    /// - a list named more than once is drawn at the first place only;
    /// - only the first [`ColumnPart::Details`] is used.
    pub columns: Vec<Column>,
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            max_cell: 60,
            height: 780,
            header: Header::default(),
            columns: Vec::new(),
        }
    }
}

/// One column of a framed screen: its parts, top to bottom.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub parts: Vec<ColumnPart>,
}

/// One thing a column holds. A part that does not match the screen is skipped, never an error:
/// see [`Frame::columns`] for each case.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ColumnPart {
    /// The list with this id, skipped when the screen has none and when an earlier part named it.
    List(ListId),
    /// Shows the focused row's tooltip, under this header, in a fixed place that takes no focus.
    /// Only the first one on the screen is used. A compared tooltip still goes beside its item.
    Details(Header),
}

/// What a screen does with the inputs it does not use (ADR-0047).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum InputPassing {
    /// Takes every key and button.
    #[default]
    TakeAll,
    /// The screen sits over a running game: inputs it does not use go on to the game
    /// (`Routing::Game`).
    PassUnused,
}

/// One titled list of rows.
#[derive(Clone, Debug, PartialEq)]
pub struct ItemList<A> {
    pub id: ListId,
    pub header: Header,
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
    Grid {
        width: u16,
        /// Rows of empty cells after the last item, for the player to scroll to and drop on. In a
        /// frame the grid also fills its well.
        empty_rows: u16,
    },
    /// A panel of parts placed in cells at the screen's grid pitch.
    Slots { parts: Vec<PanelPart> },
}

/// One thing placed on a slots panel.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PanelPart {
    Slot(SlotPlace),
    /// Text placed on the panel like a slot; it takes no focus and no item.
    Caption(Caption),
}

impl PanelPart {
    /// The place and size in cells of this part.
    fn cell(&self) -> &GridCell {
        match self {
            Self::Slot(place) => &place.cell,
            Self::Caption(caption) => &caption.cell,
        }
    }
}

/// Text placed on a slots panel.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Caption {
    pub text: String,
    /// Its place and size in cells; the text is centred in it and cut with an ellipsis to fit.
    pub cell: GridCell,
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
    /// The overlay laid over the box; the painter lays it out, since only it can measure text.
    pub overlay: Option<Overlay>,
}

/// A filled rectangle the shell draws behind the selected item, clipped to `clip`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FillPaint {
    pub rect: Rect,
    /// The list's visible band; the fill is drawn clipped to it.
    pub clip: Rect,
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
    /// Laid over the item's cell or slot; a rows list ignores it.
    pub overlay: Option<Overlay>,
}

/// A see-through fill over an item's cell with an icon and a few words on it; the item's name
/// stays readable.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overlay {
    pub icon: Option<CellIcon>,
    pub text: String,
}

/// An image the game uploaded, and the role that colours it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CellIcon {
    pub image: ScreenImageId,
    /// Multiplies the image's colours, so white art takes the role's colour. `None` leaves them.
    pub role: Option<PaintRole>,
}

impl<A> ListRow<A> {
    /// A row with no count, tooltip, actions, cell, slot, corners or overlay.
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
            overlay: None,
        }
    }
}

/// One action a row offers: its label, what the game is told and whether it needs a second row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowAction<A> {
    pub label: String,
    pub action: A,
    pub target: ActionTarget<A>,
}

/// What an action needs besides its own row.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionTarget<A> {
    /// Nothing: picking the action is enough.
    Itself,
    /// A second row, picked after the action.
    AnotherRow,
    /// A second row, as `AnotherRow`, and the rows that fit.
    FittingRow(Vec<RowRef<A>>),
}

/// A row named by its item and the list it is in.
#[derive(Clone, Debug, PartialEq)]
pub struct RowRef<A> {
    pub item: A,
    pub list: ListId,
}

/// A tooltip the game keeps beside one row of a lists screen until it unpins it.
///
/// On a screen with a Details card the pin is drawn in the card instead, which then takes its
/// whole column: the column's lists are covered (not drawn, not hit, and Left and Right skip
/// them, though a covered list keeps its state and its focus), the pin's caption heads the card,
/// and the focused row's own card docks at the column's foot unless that row is the pinned one.
#[derive(Clone, Debug, PartialEq)]
pub struct Pin<A> {
    /// The row, by item and list; the pin follows the item within that list.
    pub at: RowRef<A>,
    /// The pin's first line, in `TooltipCaption`, when `Some`.
    pub caption: Option<String>,
    pub tooltip: Tooltip,
}

/// A popup of the game's that the top lists screen draws now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Popup {
    /// The game's pinned tooltip.
    Pinned,
    /// The focused row's compared tooltip.
    Compared,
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

/// The selected row: its list and its index there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selected {
    list: ListId,
    row: usize,
}

/// Where a left press landed on an item, until the button is let go: the spot it landed on and, on
/// a grid, how far into the item the pressed cell is. It becomes a drag, holding the row, once
/// the pointer is `DRAG_DISTANCE` away.
#[derive(Clone, Copy, Debug)]
struct Grab {
    list: ListId,
    row: usize,
    /// The cell pressed, when the list is a grid.
    at: Option<GridPos>,
    /// Columns and rows from the item's top-left cell to the pressed cell.
    offset: GridPos,
    /// Where the press landed.
    point: [f32; 2],
}

/// Where a held item would land on a grid. In a drag by another cell than the item's corner, and
/// at the grid's edge where the corner stops, the corner is not the cell pointed at, so both are
/// kept; the marker is always replaced whole so that they cannot drift apart.
#[derive(Clone, Copy, Debug)]
struct Marker {
    /// Where the item's top-left cell would go.
    at: GridPos,
    /// The cell pointed at, which names the item the move lands on.
    aim: GridPos,
}

impl Marker {
    /// A marker whose corner is the cell pointed at, as by the keys.
    fn on(cell: GridPos) -> Self {
        Self {
            at: cell,
            aim: cell,
        }
    }
}

/// Width of the action list.
const ACTION_WIDTH: f32 = 200.0;

/// An item lists screen: the game's data, and the focus, scroll and held row the shell keeps.
#[derive(Debug)]
pub(crate) struct OpenLists<A> {
    /// Boxed so that a lists screen stays about the size of a menu screen.
    data: Box<ItemLists<A>>,
    /// One per list of `data`, in the same order.
    views: Vec<View>,
    /// The index of the focused list.
    focus: usize,
    /// Whether the focused list's header has the focus rather than one of its rows. Only read
    /// through `header_has_focus`, which also checks the header still has something to choose.
    header_focus: bool,
    /// The tab the focused header's focus is on; `None` until moved, which means the tab the
    /// focus starts on. Only read through `focused_tab`.
    tab_focus: Option<usize>,
    /// Where each tab was last painted, for clicks and pointing; the painter knows the text
    /// widths, so only it can lay a row out.
    tab_boxes: RefCell<Vec<tabs::TabBox>>,
    held: Option<Held<A>>,
    /// Set by a left press on an item; ends at the next release.
    grab: Option<Grab>,
    selected: Option<Selected>,
    /// Where a held item would be placed on the focused grid; used only while an item is held to
    /// move.
    marker: Marker,
    actions: Option<OpenActions>,
    /// The tooltip the game pinned, if any.
    pinned: Option<Pinned>,
    /// The focused (list, row) when the game hid its tooltips; cleared when the focus moves off it.
    tips_hidden: Option<(ListId, usize)>,
    /// The window size of the last layout, for the wheel, which knows none.
    size: Cell<[f32; 2]>,
}

/// The game's pinned tooltip: its row by list and index there, and what it shows.
#[derive(Debug)]
struct Pinned {
    list: ListId,
    row: usize,
    caption: Option<String>,
    tooltip: Tooltip,
    /// The pin's panel as last painted; `None` until painted and while not drawn.
    rect: Cell<Option<Rect>>,
}

/// What is drawn beside the lists: the one popup the screen shows at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Beside {
    /// Nothing: the game hid the focused row's tooltips.
    Nothing,
    /// An action list is open and takes the place of every tooltip.
    Actions,
    /// The game's pin.
    Pin,
    /// The focused row's own tooltips.
    Focused,
}

/// How many whole rows of `step` points fit in a body `height` points tall; at least one.
fn fitting(height: f32, step: f32) -> usize {
    (height / step).floor().max(1.0) as usize
}

/// The last first-visible row of `list` in a body `height` points tall, where a grid's rows are
/// `pitch` points tall.
fn max_scroll<A>(list: &ItemList<A>, height: f32, pitch: f32) -> usize {
    if list.layout.is_slots() {
        return 0;
    }
    let rows = if list.layout.is_grid() {
        grid_height(list) as usize
    } else {
        list.rows.len()
    };
    rows.saturating_sub(fitting(height, step_of(list, pitch)))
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
    fn is_rows(&self) -> bool {
        matches!(self, Self::Rows)
    }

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
            Self::Grid { width, .. } => Some(u32::from((*width).max(1))),
        }
    }

    /// The cells across a grid or a slots panel; `None` for a rows list.
    fn cells_across(&self) -> Option<u32> {
        self.grid_width()
            .or_else(|| self.panel_size().map(|(columns, _)| columns))
    }

    /// The empty rows after a grid's last item; 0 for other layouts.
    fn empty_rows(&self) -> u16 {
        match self {
            Self::Grid { empty_rows, .. } => *empty_rows,
            Self::Rows | Self::Slots { .. } => 0,
        }
    }

    /// The parts of a slots panel, in part order; empty for other layouts.
    fn parts(&self) -> &[PanelPart] {
        match self {
            Self::Slots { parts } => parts,
            Self::Rows | Self::Grid { .. } => &[],
        }
    }

    /// The slots of a slots panel, in part order, captions skipped; empty for other layouts.
    fn slots(&self) -> impl Iterator<Item = &SlotPlace> + Clone {
        self.parts().iter().filter_map(|part| match part {
            PanelPart::Slot(place) => Some(place),
            PanelPart::Caption(_) => None,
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

    /// The size in cells of a slots panel, counting its captions like its slots; `None` for other
    /// layouts.
    fn panel_size(&self) -> Option<(u32, u32)> {
        self.is_slots()
            .then(|| slots::extent(self.parts().iter().map(PanelPart::cell)))
    }
}

/// The row of `list` that sits in slot `id`: the last one naming it, which is drawn on top.
fn row_in_slot<A>(list: &ItemList<A>, id: SlotId) -> Option<usize> {
    list.rows.iter().rposition(|row| row.slot == Some(id))
}

/// The row of grid `list` on top at cell `at`: the last one whose box covers it, leaving out row
/// `except`.
fn top_item_at<A>(list: &ItemList<A>, at: GridPos, except: Option<usize>) -> Option<usize> {
    (0..list.rows.len()).rev().find(|&row| {
        Some(row) != except
            && list.rows[row]
                .cell
                .as_ref()
                .is_some_and(|cell| grid::covers(cell, at))
    })
}

/// The columns of a lists screen on a window of some size: the cell size every grid shares and
/// each list's area, in list order.
struct Columns {
    pitch: f32,
    areas: Vec<Area>,
    /// The frame and each column's well, left to right, when the screen is framed.
    framed: Option<(Rect, Vec<Rect>)>,
    /// The title line of the frame's header, when the frame has one.
    frame_header: Option<Rect>,
    /// Where the Details card sits, when the screen has one.
    card: Option<CardArea>,
    /// The index among the drawn columns of the column each list is in, in list order.
    column_of: Vec<usize>,
    /// Whether each list is covered by the pin in the Details card, in list order.
    covered: Vec<bool>,
}

/// Where the Details card sits: its header's band, its body, and the rule above it when a part
/// is above.
#[derive(Clone, Copy)]
struct CardArea {
    title: Rect,
    body: Rect,
    rule: Option<Rect>,
    /// The foot of the column where the focused row's own card sits under an expanded pin.
    short: Option<Rect>,
}

/// Where one list sits: its header band (its within line, when it has one, and its title line) and,
/// below it, its body down to the bottom band, or to the well's padding on a framed screen. Both
/// span the list's column.
#[derive(Clone, Copy)]
struct Area {
    title: Rect,
    body: Rect,
}

impl Area {
    /// The left edge of the column.
    fn left(&self) -> f32 {
        self.body.min[0]
    }

    /// The top of the body.
    fn top(&self) -> f32 {
        self.body.min[1]
    }

    /// The width of the column.
    fn width(&self) -> f32 {
        self.body.max[0] - self.body.min[0]
    }

    /// The height of the body.
    fn height(&self) -> f32 {
        self.body.max[1] - self.body.min[1]
    }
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

/// The height in cells of grid `list`: its last item's bottom plus its empty rows, at least one.
fn grid_height<A>(list: &ItemList<A>) -> u32 {
    grid::rows_with(
        list.rows.iter().filter_map(|row| row.cell.as_ref()),
        list.layout.empty_rows(),
    )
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

/// The index of the list and of the row that `at` names.
fn find_row<A: PartialEq>(lists: &[ItemList<A>], at: &RowRef<A>) -> Option<(usize, usize)> {
    let (index, list) = list_by_id(lists, at.list)?;
    let row = list.rows.iter().position(|row| row.item == at.item)?;
    Some((index, row))
}

/// Whether `list` shows `row`: a grid needs the row's cell, a slots panel a slot it has, and
/// a rows list shows every row.
fn row_shown<A>(list: &ItemList<A>, row: &ListRow<A>) -> bool {
    if list.layout.is_slots() {
        row.slot
            .is_some_and(|id| list.layout.slot_named(id).is_some())
    } else if list.layout.is_grid() {
        row.cell.is_some()
    } else {
        true
    }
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
            data: Box::new(data),
            views,
            focus: 0,
            header_focus: false,
            tab_focus: None,
            tab_boxes: RefCell::new(Vec::new()),
            held: None,
            grab: None,
            selected: None,
            marker: Marker::on(GridPos { column: 0, row: 0 }),
            actions: None,
            pinned: None,
            tips_hidden: None,
            size: Cell::new(DEFAULT_SIZE),
        };
        open.skip_hidden_rows();
        open
    }

    pub(crate) fn data(&self) -> &ItemLists<A> {
        &self.data
    }
}

impl<A: Clone> OpenLists<A> {
    /// The selected row, named by its item and list; `None` when nothing is selected.
    pub(crate) fn selected_ref(&self) -> Option<RowRef<A>> {
        let selected = self.selected?;
        self.row_ref(selected.list, selected.row)
    }

    /// Row `row` of list `list`, named by its item and list; `None` when either is gone.
    pub(crate) fn row_ref(&self, list: ListId, row: usize) -> Option<RowRef<A>> {
        let (_, found) = list_by_id(&self.data.lists, list)?;
        Some(RowRef {
            item: found.rows.get(row)?.item.clone(),
            list,
        })
    }

    /// Selects row `to` (list index, row index), or clears the selection; the event names the new
    /// selection, and is sent only when it is not the one already there.
    fn select(&mut self, to: Option<(usize, usize)>) -> Option<MenuEvent<A>> {
        let now = to.map(|(list, row)| Selected {
            list: self.data.lists[list].id,
            row,
        });
        let same = self.selected == now;
        self.selected = now;
        (!same).then(|| MenuEvent::SelectionChanged {
            selected: self.selected_ref(),
        })
    }
}
