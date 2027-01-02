//! Menu screens a game describes as data: labelled buttons the engine draws and drives with the
//! mouse and keyboard. Screens stack, each keeping its own focus. The stack never changes itself:
//! a choice becomes a [`MenuEvent`] the game answers by pushing or popping.

mod bar;
mod bindings;
mod changed;
#[cfg(test)]
mod changed_tests;
#[cfg(test)]
mod fixtures;
mod input;
mod paint;
mod settings_rows;
mod stack;
mod waiting;

use std::cell::Cell;
use std::collections::BTreeMap;

use moho_input::bindings::{ActionMode, Binding, Input, Modifiers, Trigger};

use crate::key_bar::KeyBarEntry;
use crate::lists::{Element, ItemLists, ListId, OpenLists, Pin, Place, Popup, RowRef};
use crate::paint_role::Palette;
use crate::settings::{EngineSetting, EngineSettings, GameChoice, GameSlider};

use self::bindings::{columns, nearest_column};

/// One screen: an optional title, a column of items and the action Escape chooses.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuScreen<A> {
    pub title: Option<String>,
    pub items: Vec<MenuItem<A>>,
    /// What Escape chooses on this screen; `None` makes Escape do nothing.
    pub back: Option<A>,
    /// The values the screen's settings rows start from; `None` on a screen without them.
    pub settings: Option<EngineSettings>,
    /// The key bar along the bottom of the screen, in order; empty draws nothing and takes no
    /// input.
    pub bar: Vec<KeyBarEntry<A>>,
}

impl<A> Default for MenuScreen<A> {
    fn default() -> Self {
        Self {
            title: None,
            items: Vec::new(),
            back: None,
            settings: None,
            bar: Vec::new(),
        }
    }
}

/// One row of a screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuItem<A> {
    /// A labelled button that chooses `action`. A greyed button takes the focus and chooses
    /// nothing.
    Button {
        label: String,
        action: A,
        greyed: bool,
    },
    /// One of the engine's settings rows, changing the values staged on its screen.
    Setting(EngineSetting),
    /// Hands the game the staged settings values.
    Apply,
    /// A rebindable action: its label, two binding slots and the game's refusal note, if any.
    Control {
        label: String,
        action: A,
        slots: [Option<Binding>; 2],
        note: Option<String>,
        /// The details chevron; `None` draws no chevron and shows every binding.
        chevron: Option<Chevron>,
        /// The hold/toggle checkbox state; `None` draws no checkbox.
        mode: Option<ActionMode>,
        /// Whether the game holds a change to this row that is not applied; the row is marked.
        changed: bool,
    },
    /// One slot's kind and modifier pickers, shown under an open action.
    Details {
        action: A,
        slot: Slot,
        trigger: Trigger,
        modifiers: Modifiers,
    },
    /// A game's own slider row, staged and applied beside the engine's rows.
    GameSlider(GameSlider),
    /// A game's own choice row, staged and applied beside the engine's rows.
    GameChoice(GameChoice),
}

/// Whether a [`MenuItem::Control`] row's details are shown under it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chevron {
    Closed,
    Open,
}

/// A column of a [`MenuItem::Control`] row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Primary,
    Secondary,
}

/// What the player did to the open screens, for the game to answer.
#[derive(Clone, Debug, PartialEq)]
pub enum MenuEvent<A> {
    /// The player chose an item, or pressed Escape on a screen with a back action.
    Chosen(A),
    /// The player applied the settings staged on the top screen.
    SettingsApplied(EngineSettings),
    /// The player applied the game's own rows: every row's value by its key (a choice row's is
    /// the position of its option, 0 for the first).
    GameSettingsApplied(BTreeMap<String, i32>),
    /// The player pressed `input` while capturing `slot` of `action`.
    Captured { action: A, slot: Slot, input: Input },
    /// The player cleared `slot` of `action`.
    Cleared { action: A, slot: Slot },
    /// The player asked to move `item` from list `from` to list `to` of the open item lists.
    /// `at` is where the item goes: the cell its top-left goes to when `to` is a grid, the slot
    /// when `to` is a slots list, `None` on a rows list; `from` and `to` differ unless `at` is
    /// `Some` (a move within one grid, or between two slots of one panel). The game applies or
    /// refuses the move and answers with [`MenuStack::set_lists`].
    MoveRequested {
        item: A,
        from: ListId,
        to: ListId,
        at: Option<Place>,
        /// The item of list `to` the player let go over, the one outlined; never `item` itself.
        onto: Option<A>,
    },
    /// The player picked `action` on the row `item` of list `list`, or the game started it with
    /// [`MenuStack::start_action`]. `target` is the second row the player picked, `Some` exactly
    /// when the action needs another row. The game applies or refuses it and answers with
    /// [`MenuStack::set_lists`].
    ActionPicked {
        action: A,
        item: A,
        list: ListId,
        target: Option<RowRef<A>>,
    },
    /// The player toggled the details chevron of `action`.
    DetailsToggled { action: A },
    /// The player stepped a picker of `slot` of `action`; the slot's new kind and modifiers.
    Picked {
        action: A,
        slot: Slot,
        trigger: Trigger,
        modifiers: Modifiers,
    },
    /// The player flipped the hold/toggle checkbox of `action` to `mode`.
    ModeChosen { action: A, mode: ActionMode },
    /// The player chose the key bar entry of `action`, by its key or a click. `focused` is the
    /// focused row of the focused list on a lists screen, `None` on an empty list and always
    /// `None` on a menu screen. The screen is unchanged; the game answers as it sees fit.
    ///
    /// After a tap or a hold of a key, `focused` and `selected` name the rows at the press. A
    /// hold arrives in [`MenuStack::advance`], with no input.
    BarChosen {
        action: A,
        focused: Option<RowRef<A>>,
        /// The selected row of a lists screen, `None` when nothing is selected and always `None`
        /// on a menu screen.
        selected: Option<RowRef<A>>,
    },
    /// The player chose the prompt of `on`, by its key or a click. `focused` is as in
    /// [`MenuEvent::BarChosen`]; `None` while a list's header has the focus.
    PromptChosen {
        action: A,
        on: Element,
        focused: Option<RowRef<A>>,
    },
    /// The player picked tab `tab`, an index into the tabs of `on`'s header.
    TabChosen { on: Element, tab: usize },
    /// The selected row of the open item lists changed: `Some` names the row now selected, `None`
    /// means nothing is. Sent for every change, whatever caused it (a press, an arrow, or
    /// `set_lists` moving or dropping the selected item); never for a change of index alone.
    SelectionChanged { selected: Option<RowRef<A>> },
    /// A left press on the open item lists landed on nothing the screen acts on. `list` names the
    /// list whose empty space it hit (below a rows list's last row, a grid cell or band with no
    /// item, a slots gap or an empty slot); `None` is outside every list (the title band, the
    /// bottom band away from the bar's entries, gaps between columns, no column).
    PressedEmpty { list: Option<ListId> },
    /// The row the open item lists carry changed: `Some` names the row now carried, `None` means
    /// nothing is. Sent once for every change, whatever started or ended the carry.
    CarryChanged { carried: Option<RowRef<A>> },
}

/// An axis-aligned rectangle in logical points from the window's top left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

/// Font size of every row and title.
pub(crate) const ROW_SIZE: f32 = 36.0;
/// Distance between row centres, in logical points; the bands are this tall and touch.
const ROW_PITCH: f32 = 56.0;
/// Width of a row's clickable band, centred on the window.
const ROW_WIDTH: f32 = 240.0;

/// Stroke width of a key bar entry's box, in points.
const BAR_STROKE: f32 = 1.0;

/// Font size of a settings row's label and value, which share a 240-point band.
pub(crate) const SETTING_SIZE: f32 = 18.0;

/// Height of a [`MenuItem::Control`] row.
pub(crate) const CONTROL_HEIGHT: f32 = 32.0;
/// Width of a [`MenuItem::Control`] row: a label column, then two equal slot cells.
const CONTROL_WIDTH: f32 = 640.0;
const LABEL_WIDTH: f32 = 240.0;
const CELL_WIDTH: f32 = (CONTROL_WIDTH - LABEL_WIDTH) / 2.0;
/// Free space kept above and below the rows of a column that scrolls; the title sits in the top.
pub(crate) const BAND: f32 = ROW_PITCH;
const PROTECTED_NOTE: &str = "That input can't be bound";
/// Window size assumed until a screen has been laid out once.
pub(crate) const DEFAULT_SIZE: [f32; 2] = [1280.0, 720.0];

/// Width of the chevron cell at the start of a row's label column.
const CHEVRON_WIDTH: f32 = 24.0;
/// Width of the hold/toggle checkbox column right of the secondary cell.
const MODE_WIDTH: f32 = 128.0;

/// A place the focus can be on a row. On a `Control` row `First` and `Second` are its slots;
/// on a `Details` row they are the kind and the modifier pickers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Column {
    Chevron,
    First,
    Second,
    Mode,
}

/// A screen, the row that has the focus on it and the settings values staged on it.
#[derive(Debug)]
struct Open<A> {
    screen: MenuScreen<A>,
    focus: usize,
    /// A copy of the screen's `settings` that the rows edit until Apply.
    staged: Option<EngineSettings>,
    /// The game rows the player changed, by key; a row without an entry shows its own `value`.
    game_staged: BTreeMap<String, i32>,
    /// The column of the focused row the focus is on.
    column: Column,
    /// Whether the next press is a binding for the focused slot.
    capturing: bool,
    /// The shell's refusal of a captured input, shown on the focused row.
    shell_note: Option<String>,
    /// Whether moving the focus or starting a capture has hidden the game's notes.
    notes_hidden: bool,
    /// The first visible row. Cells so that laying out, which sees the window size, can settle it.
    scroll: Cell<usize>,
    /// Set by a focus change; the next layout scrolls the focused row into view.
    reveal: Cell<bool>,
    /// The window size of the last layout, for the wheel, which knows none.
    size: Cell<[f32; 2]>,
    /// The fraction of a row the wheel has scrolled and not yet shown.
    remainder: f32,
}

impl<A> Open<A> {
    fn new(screen: MenuScreen<A>) -> Self {
        let staged = screen.settings;
        Self {
            screen,
            focus: 0,
            staged,
            game_staged: BTreeMap::new(),
            column: Column::First,
            capturing: false,
            shell_note: None,
            notes_hidden: false,
            scroll: Cell::new(0),
            reveal: Cell::new(false),
            size: Cell::new(DEFAULT_SIZE),
            remainder: 0.0,
        }
    }

    /// Moves the focus, hiding the notes when it moved.
    fn set_focus(&mut self, row: usize, column: Column) {
        let column = nearest_column(self.screen.items.get(row), column);
        if (row, column) != (self.focus, self.column) {
            self.focus = row;
            self.column = column;
            self.shell_note = None;
            self.notes_hidden = true;
            self.reveal.set(true);
        }
    }

    fn focused_is_control(&self) -> bool {
        matches!(
            self.screen.items.get(self.focus),
            Some(MenuItem::Control { .. })
        )
    }

    /// Starts capturing the focused slot when the focus is on a slot of a `Control` row.
    fn start_capture(&mut self) {
        if self.focused_is_control() && self.column.slot().is_some() {
            self.capturing = true;
            self.shell_note = None;
            self.notes_hidden = true;
        }
    }

    /// Settles the scroll for a window `size` points across: clamps it so no row is wasted past
    /// the end, then brings the focused row into view if the focus moved.
    fn settle(&self, size: [f32; 2]) {
        self.size.set(size);
        let items = &self.screen.items;
        let viewport = viewport(size);
        let mut scroll = self.scroll.get().min(max_scroll(items, viewport));
        if self.reveal.take() {
            if self.focus < scroll {
                scroll = self.focus;
            } else {
                while scroll < self.focus
                    && scroll + fitting_from(items, scroll, viewport) <= self.focus
                {
                    scroll += 1;
                }
            }
        }
        self.scroll.set(scroll);
    }

    /// The row rectangles at the settled scroll, rows above the view included.
    fn rects(&self, size: [f32; 2]) -> Vec<Rect> {
        self.settle(size);
        rects(&self.screen.items, self.scroll.get(), size)
    }

    /// The rows fully in view, as a range of row indices.
    fn visible(&self, size: [f32; 2]) -> std::ops::Range<usize> {
        let scroll = self.scroll.get();
        scroll..scroll + fitting_from(&self.screen.items, scroll, viewport(size))
    }

    /// The visible row strictly under `point`, with its rectangle.
    fn row_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<(usize, Rect)> {
        let rects = self.rects(size);
        self.visible(size)
            .map(|row| (row, rects[row]))
            .find(|(_, r)| {
                point[0] > r.min[0]
                    && point[0] < r.max[0]
                    && point[1] > r.min[1]
                    && point[1] < r.max[1]
            })
    }

    /// The column of row `row` (laid out in `rect`) that holds `x`; `None` over a label or on a
    /// row without columns.
    fn column_at(&self, row: usize, rect: Rect, x: f32) -> Option<Column> {
        let item = self.screen.items.get(row)?;
        let has = columns(item);
        let across = x - rect.min[0];
        let column = if across < CHEVRON_WIDTH && has.contains(&Column::Chevron) {
            Column::Chevron
        } else if across < LABEL_WIDTH {
            return None;
        } else if across < LABEL_WIDTH + CELL_WIDTH {
            Column::First
        } else if across < CONTROL_WIDTH {
            Column::Second
        } else {
            Column::Mode
        };
        has.contains(&column).then_some(column)
    }

    /// Left and Right: walk the focused row's columns, or step a settings row.
    fn step(&mut self, direction: i8) {
        let has = self.screen.items.get(self.focus).map(columns);
        match has {
            Some(has) if !has.is_empty() => {
                let at = has.iter().position(|c| *c == self.column).unwrap_or(0);
                let to = if direction < 0 {
                    at.saturating_sub(1)
                } else {
                    (at + 1).min(has.len() - 1)
                };
                self.set_focus(self.focus, has[to]);
            }
            _ => self.nudge(self.focus, direction),
        }
    }
}

/// One entry of the stack: a menu screen or an item lists screen.
#[derive(Debug)]
enum Layer<A> {
    Menu(Open<A>),
    Lists(OpenLists<A>),
}

/// The open screens, bottom to top, and the events not yet taken.
#[derive(Debug)]
pub struct MenuStack<A> {
    screens: Vec<Layer<A>>,
    events: Vec<MenuEvent<A>>,
    /// The slider row of the top screen a held mouse button is dragging.
    dragging: Option<usize>,
    /// The colour of every part of the screens, kept for the stack's lifetime.
    palette: Palette,
    /// The Ctrl, Shift and Alt keys held, as far as the stack has seen.
    modifiers: Modifiers,
    /// The keys down that could still be a tap or a hold, oldest first.
    waiting: Vec<waiting::Waiting<A>>,
    /// How long a key must stay down to be a hold, kept for the stack's lifetime.
    hold_time: std::time::Duration,
}

impl<A> Default for MenuStack<A> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A> MenuStack<A> {
    pub fn new() -> Self {
        Self {
            screens: Vec::new(),
            events: Vec::new(),
            dragging: None,
            palette: Palette::default(),
            modifiers: Modifiers::NONE,
            waiting: Vec::new(),
            hold_time: waiting::DEFAULT_HOLD_TIME,
        }
    }

    /// The colour of every part of the screens.
    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    /// The colour of every part of the screens, for the game to recolour; it survives push, pop
    /// and clear.
    pub fn palette_mut(&mut self) -> &mut Palette {
        &mut self.palette
    }

    /// The data of the top screen when it is an item lists screen.
    pub fn top_lists(&self) -> Option<&ItemLists<A>> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => Some(open.data()),
            _ => None,
        }
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging.is_some()
    }

    /// Whether the top screen is waiting for a key or button to bind.
    pub(crate) fn is_capturing(&self) -> bool {
        matches!(self.screens.last(), Some(Layer::Menu(open)) if open.capturing)
    }

    pub fn is_open(&self) -> bool {
        !self.screens.is_empty()
    }

    /// The top screen when it is a menu screen; `None` while an item lists screen is on top.
    pub fn top(&self) -> Option<&MenuScreen<A>> {
        match self.screens.last() {
            Some(Layer::Menu(open)) => Some(&open.screen),
            _ => None,
        }
    }

    /// How many events wait for `take_events`.
    pub(crate) fn pending_events(&self) -> usize {
        self.events.len()
    }

    /// Whether the top screen is an item lists screen with a row held.
    pub(crate) fn lists_holding(&self) -> bool {
        matches!(self.screens.last(), Some(Layer::Lists(open)) if open.is_holding())
    }

    /// Whether the top screen is an item lists screen with an action waiting for its second item.
    pub(crate) fn lists_picking(&self) -> bool {
        matches!(self.screens.last(), Some(Layer::Lists(open)) if open.is_picking())
    }

    /// Whether the top screen is an item lists screen with a left press pending: pressed on an
    /// item and neither dragged nor released yet.
    pub(crate) fn lists_pressing(&self) -> bool {
        matches!(self.screens.last(), Some(Layer::Lists(open)) if open.is_pressing())
    }

    /// The events since the last call, oldest first.
    pub fn take_events(&mut self) -> Vec<MenuEvent<A>> {
        std::mem::take(&mut self.events)
    }
}

impl<A> MenuStack<A> {
    /// Pins `pin` on the top lists screen, replacing any pin there. Does nothing when the top
    /// screen is not a lists screen or its list holds no row with its item.
    pub fn pin_tooltip(&mut self, pin: Pin<A>)
    where
        A: PartialEq,
    {
        if let Some(Layer::Lists(open)) = self.screens.last_mut() {
            open.pin(pin);
        }
    }

    /// Starts `action` on the row `on` of the top lists screen, as if the player had picked it
    /// from that row's action list. Returns whether it started.
    pub fn start_action(&mut self, on: &RowRef<A>, action: &A) -> bool
    where
        A: Clone + PartialEq,
    {
        self.through_lists(|open| match open.start_action(on, action) {
            Some(events) => (true, events),
            None => (false, Vec::new()),
        })
        .unwrap_or(false)
    }

    /// Runs `call` on the top lists screen, if it is one, and queues what it made. Every call
    /// that can change what is carried goes through here, except `set_lists`: new lists move
    /// rows to new indexes, so `replace` follows the item and reports only that it is gone. The
    /// game is told of each change once, and before the events of what caused it (a move, an action, a cleared selection):
    /// the game answers those with new lists, which it must not build while it still thinks the
    /// item is carried.
    pub(crate) fn through_lists<R>(
        &mut self,
        call: impl FnOnce(&mut OpenLists<A>) -> (R, Vec<MenuEvent<A>>),
    ) -> Option<R>
    where
        A: Clone,
    {
        self.through_lists_by(OpenLists::carry_key, call)
    }

    /// `through_lists`, with the carry compared by `key`. The key by list and row index needs no
    /// more than `Clone`; a call whose item type is also `PartialEq` can compare the named row,
    /// so that moving the carry to another row of an equal item tells nothing.
    fn through_lists_by<R, K: PartialEq>(
        &mut self,
        key: impl Fn(&OpenLists<A>) -> K,
        call: impl FnOnce(&mut OpenLists<A>) -> (R, Vec<MenuEvent<A>>),
    ) -> Option<R>
    where
        A: Clone,
    {
        let Some(Layer::Lists(open)) = self.screens.last_mut() else {
            return None;
        };
        let before = key(open);
        let (result, events) = call(open);
        if key(open) != before {
            self.events.push(MenuEvent::CarryChanged {
                carried: open.carried_row(),
            });
        }
        if open.actions_open() {
            // An action list owns every key, so no key down before it opened is a tap or a hold.
            self.waiting.clear();
        }
        self.events.extend(events);
        Some(result)
    }

    /// Carries the row `on`, as Enter on it does. Returns whether it is carried.
    ///
    /// The row takes the focus and must be shown by its list. An open action list closes, a
    /// waiting action is replaced and the selection stays. The screen is unchanged when it is
    /// not carried.
    pub fn pick_up(&mut self, on: &RowRef<A>) -> bool
    where
        A: Clone + PartialEq,
    {
        self.through_lists_by(OpenLists::carried_row, |open| {
            (open.pick_up(on), Vec::new())
        })
        .unwrap_or(false)
    }

    /// Opens the action list of the row `on`, as a right click on it does. Returns whether the
    /// list is open.
    ///
    /// The row takes the focus and must be shown by its list and offer actions; the selection
    /// stays. An open action list is replaced, a mouse press still down is forgotten. Nothing
    /// opens while a row is carried or an action waits for its second row. The screen is
    /// unchanged when it returns `false`.
    pub fn open_actions(&mut self, on: &RowRef<A>) -> bool
    where
        A: Clone + PartialEq,
    {
        self.through_lists(|open| (open.open_actions_on(on), Vec::new()))
            .unwrap_or(false)
    }

    /// Places the carried item, or picks the second row of a waiting action, as Enter does.
    /// Returns whether the hold ended: placed, picked or let go. A waiting action with nowhere
    /// to go goes on waiting and gives `false`.
    pub fn place(&mut self) -> bool
    where
        A: Clone,
    {
        self.through_lists(|open| {
            let (done, event) = open.place();
            (done, event.into_iter().collect())
        })
        .unwrap_or(false)
    }

    /// Puts the carried item back, or ends an action's wait, as Escape does, without choosing
    /// the screen's back action. Returns whether there was anything to put back or end.
    pub fn put_back(&mut self) -> bool
    where
        A: Clone,
    {
        self.through_lists(|open| (open.put_down(), Vec::new()))
            .unwrap_or(false)
    }

    /// Removes the top lists screen's pin, if any.
    pub fn unpin_tooltip(&mut self) {
        if let Some(Layer::Lists(open)) = self.screens.last_mut() {
            open.unpin();
        }
    }

    /// Hides the focused row's tooltip and compared tooltip until the focus moves to another row.
    pub fn hide_focused_tooltips(&mut self) {
        if let Some(Layer::Lists(open)) = self.screens.last_mut() {
            open.hide_focused_tooltips();
        }
    }

    /// Which of the game's popups the top lists screen draws now; `None` on a menu screen.
    pub fn popup(&self) -> Option<Popup> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.popup(),
            _ => None,
        }
    }
}

/// What a visible menu row is to a reader of the screen: where it is, its name and its kind.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RowNode {
    pub(crate) rect: Rect,
    pub(crate) label: String,
    pub(crate) role: RowRole,
    /// False for a greyed key bar entry, which a reader announces as unavailable.
    pub(crate) enabled: bool,
}

/// The kind of control a row reads as, with the state a reader needs.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum RowRole {
    Button,
    Checkbox { checked: bool },
    Slider { value: f64 },
    Choice { shown: String },
}

/// The first visible row and the unshown fraction of a row after the wheel scrolls `rows` rows
/// from `scroll` with `remainder` pending, kept within `0..=last`.
pub(crate) fn wheel(scroll: usize, remainder: f32, rows: f32, last: usize) -> (usize, f32) {
    let target = (scroll as f32 + remainder + rows).clamp(0.0, last as f32);
    let whole = target.floor();
    (whole as usize, target - whole)
}

/// Height available to rows: the window less a title band above and below.
pub(crate) fn viewport(size: [f32; 2]) -> f32 {
    size[1] - 2.0 * BAND
}

fn item_height<A>(item: &MenuItem<A>) -> f32 {
    match item {
        MenuItem::Control { .. } | MenuItem::Details { .. } => CONTROL_HEIGHT,
        _ => ROW_PITCH,
    }
}

/// The width of `item`'s row; `with_checkbox` is whether some `Control` row of the screen has
/// the checkbox column, which widens every `Control` and `Details` row to hold it.
fn item_width<A>(item: &MenuItem<A>, with_checkbox: bool) -> f32 {
    match item {
        MenuItem::Control { .. } | MenuItem::Details { .. } if with_checkbox => {
            CONTROL_WIDTH + MODE_WIDTH
        }
        MenuItem::Control { .. } | MenuItem::Details { .. } => CONTROL_WIDTH,
        _ => ROW_WIDTH,
    }
}

/// How many whole rows from `from` on fit in `viewport` points.
fn fitting_from<A>(items: &[MenuItem<A>], from: usize, viewport: f32) -> usize {
    let mut used = 0.0;
    items
        .iter()
        .skip(from)
        .take_while(|item| {
            used += item_height(item);
            used <= viewport
        })
        .count()
}

/// The last first-visible row that leaves no gap after the final row; 0 when everything fits.
fn max_scroll<A>(items: &[MenuItem<A>], viewport: f32) -> usize {
    let mut used = 0.0;
    let fitting = items
        .iter()
        .rev()
        .take_while(|item| {
            used += item_height(item);
            used <= viewport
        })
        .count();
    items.len().saturating_sub(fitting.max(1))
}

/// The rectangles of `items` with row `scroll` first in view; rows above it lie above the title
/// band. A column that fits is centred vertically, any other starts at the band.
fn rects<A>(items: &[MenuItem<A>], scroll: usize, size: [f32; 2]) -> Vec<Rect> {
    let total: f32 = items.iter().map(item_height).sum();
    let top = if total <= viewport(size) {
        size[1] / 2.0 - total / 2.0
    } else {
        BAND - items.iter().take(scroll).map(item_height).sum::<f32>()
    };
    let with_checkbox = items
        .iter()
        .any(|item| matches!(item, MenuItem::Control { mode: Some(_), .. }));
    let mut y = top;
    items
        .iter()
        .map(|item| {
            let (height, width) = (item_height(item), item_width(item, with_checkbox));
            let rect = Rect {
                min: [size[0] / 2.0 - width / 2.0, y],
                max: [size[0] / 2.0 + width / 2.0, y + height],
            };
            y += height;
            rect
        })
        .collect()
}

/// The row rectangles of `screen` on a window `size` points across at scroll 0, top to bottom:
/// buttons and settings 240 by 56 points, control and details rows 640 by 32 (768 when a control
/// row has the checkbox column), centred on the window. The column is centred vertically when it
/// fits and starts at the title band when it does not.
pub fn layout<A>(screen: &MenuScreen<A>, size: [f32; 2]) -> Vec<Rect> {
    rects(&screen.items, 0, size)
}
