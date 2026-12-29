//! A row of tabs under a header's title: the data a game gives, how the row is laid out, which tab
//! a step or a pick lands on, and which header a tab key turns.

use moho_input::bindings::{Binding, Input, Modifiers};

use super::header::{Header, HeaderPaint, HeaderText, screen_rect};
use super::{
    Anchor, Element, MenuEvent, OpenLists, PaintRole, Palette, Rect, ScreenText, inside, rect_of,
};
use crate::key_bar::{KeyBarEntry, bar_uses, chosen};
use crate::tooltip::{BarPaint, Fill};

/// The height of the line a row of tabs takes under a header's title line, in points.
const TAB_LINE: f32 = 28.0;
/// Font size of a tab's label and of the key labels at the row's ends, in points.
const TAB_SIZE: f32 = 14.0;
/// Space between two neighbours of the row, in points.
const TAB_GAP: f32 = 18.0;
/// The height of the line under the current tab, in points.
const UNDERLINE: f32 = 2.0;

/// A row of tabs under a header's title. The game shows what the current one stands for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tabs {
    pub tabs: Vec<Tab>,
    /// The index of the current tab. `None` is the one way to say no tab is current; a `Some` past
    /// the end draws no tab as current and never panics, because the game can shorten its row
    /// between frames.
    pub current: Option<usize>,
    /// Pick the tab before or after the current one; the ends join and greyed tabs are passed over.
    pub previous: Vec<Binding>,
    pub next: Vec<Binding>,
}

/// One tab of a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tab {
    pub label: String,
    pub greyed: bool,
}

impl From<&str> for Tab {
    fn from(label: &str) -> Self {
        Self::from(label.to_owned())
    }
}

impl From<String> for Tab {
    fn from(label: String) -> Self {
        Self {
            label,
            greyed: false,
        }
    }
}

impl Tabs {
    /// The current tab when it is in the row.
    fn current_index(&self) -> Option<usize> {
        self.current.filter(|at| *at < self.tabs.len())
    }

    /// Whether tab `at` is in the row and not greyed, so the focus can stand on it.
    pub(super) fn selectable(&self, at: usize) -> bool {
        self.tabs.get(at).is_some_and(|tab| !tab.greyed)
    }

    /// Whether picking tab `at` would change something: it is selectable and not the current one.
    pub(super) fn pickable(&self, at: usize) -> bool {
        self.selectable(at) && self.current_index() != Some(at)
    }

    /// Whether some tab could be picked.
    pub(super) fn can_pick(&self) -> bool {
        (0..self.tabs.len()).any(|at| self.pickable(at))
    }

    /// The tab the focus starts on: the current one, else the first that is selectable.
    fn start(&self) -> Option<usize> {
        self.current_index()
            .filter(|at| self.selectable(*at))
            .or_else(|| (0..self.tabs.len()).find(|at| self.selectable(*at)))
    }

    /// The tab the previous or next key picks: the first selectable one that way from the
    /// current, the ends joined; with no current tab the first (next) or last (previous). `None`
    /// when no tab but the current one is selectable.
    fn step(&self, forward: bool) -> Option<usize> {
        let len = self.tabs.len();
        let Some(current) = self.current_index() else {
            let mut all = 0..len;
            return if forward {
                all.find(|at| self.selectable(*at))
            } else {
                all.rev().find(|at| self.selectable(*at))
            };
        };
        (1..len)
            .map(|by| {
                if forward {
                    (current + by) % len
                } else {
                    (current + len - by) % len
                }
            })
            .find(|at| self.selectable(*at))
    }

    /// The selectable tab after (`forward`) or before `from`, without wrapping.
    fn walk(&self, from: usize, forward: bool) -> Option<usize> {
        if forward {
            (from + 1..self.tabs.len()).find(|at| self.selectable(*at))
        } else {
            (0..from.min(self.tabs.len()))
                .rev()
                .find(|at| self.selectable(*at))
        }
    }

    /// Whether a key of the row is `input`, with `held` modifiers down: `Some(true)` for next,
    /// `Some(false)` for previous.
    fn key(&self, input: Input, held: Modifiers) -> Option<bool> {
        let of = |bindings: &[Binding]| {
            let entry = KeyBarEntry {
                bindings: bindings.to_vec(),
                ..KeyBarEntry::new(String::new(), ())
            };
            chosen([&entry], input, held).is_some()
        };
        if of(&self.next) {
            Some(true)
        } else {
            of(&self.previous).then_some(false)
        }
    }

    /// Whether some key of the row, or a modifier one of them needs, is `input`.
    fn uses(&self, input: Input) -> bool {
        let entries = [&self.previous, &self.next].map(|bindings| KeyBarEntry {
            bindings: bindings.clone(),
            ..KeyBarEntry::new(String::new(), ())
        });
        bar_uses(&entries, input)
    }
}

impl Header {
    /// Whether the header has a row of tabs to draw.
    pub(crate) fn has_tabs(&self) -> bool {
        self.tabs.as_ref().is_some_and(|tabs| !tabs.tabs.is_empty())
    }
}

/// The height of the row `header` carries: a line, or nothing without tabs.
pub(super) fn row_height(header: &Header) -> f32 {
    if header.has_tabs() { TAB_LINE } else { 0.0 }
}

/// The title line of `header` in its `band`: the band's foot less the row of tabs.
pub(super) fn title_line(band: Rect, header: &Header) -> Rect {
    super::grid::title_line(rect_of(
        band.min,
        [band.max[0], band.max[1] - row_height(header)],
    ))
}

/// The line the tabs of `header` take at the foot of its `band`.
pub(super) fn tab_line(band: Rect) -> Rect {
    rect_of([band.min[0], band.max[1] - TAB_LINE], band.max)
}

/// The line under a header's title `line`, where its tabs go when the band is not known.
pub(super) fn under(line: Rect) -> Rect {
    rect_of(
        [line.min[0], line.max[1]],
        [line.max[0], line.max[1] + TAB_LINE],
    )
}

/// Where one tab was last painted.
#[derive(Clone, Copy, Debug)]
pub(super) struct TabBox {
    on: Element,
    tab: usize,
    rect: Rect,
    selectable: bool,
}

/// What a row of tabs paints: its texts, the line under the current tab and where each tab is.
#[derive(Debug, Default)]
pub(super) struct Row {
    texts: Vec<HeaderText>,
    underline: Option<BarPaint>,
    boxes: Vec<TabBox>,
}

/// What a row is laid out with.
pub(super) struct Context<'a> {
    pub window: [f32; 2],
    pub measure: &'a dyn Fn(&str, f32) -> f32,
    pub palette: &'a Palette,
}

/// The text of the first of `bindings`, as the controls page labels it.
fn key_label(bindings: &[Binding]) -> Option<String> {
    bindings.first().map(|binding| binding.label())
}

/// Lays `tabs` of the header `on` out along `line`: the previous key's label, the tabs, the next
/// key's label, left to right [`TAB_GAP`] apart. When they do not fit the tabs share what the
/// keys and gaps leave equally and each is cut with an ellipsis; the keys keep their width.
/// `focused` is the tab in the focus colour.
pub(super) fn layout(
    tabs: &Tabs,
    on: Element,
    line: Rect,
    focused: Option<usize>,
    with: &Context<'_>,
) -> Row {
    let mut row = Row::default();
    if tabs.tabs.is_empty() {
        return row;
    }
    let measure = |text: &str| (with.measure)(text, TAB_SIZE);
    let keys = [key_label(&tabs.previous), key_label(&tabs.next)];
    let key_widths: Vec<Option<f32>> = keys.iter().map(|key| key.as_deref().map(measure)).collect();
    let wholes: Vec<f32> = tabs.tabs.iter().map(|tab| measure(&tab.label)).collect();
    let count = tabs.tabs.len() + keys.iter().flatten().count();
    let gaps = TAB_GAP * (count - 1) as f32;
    let ends: f32 = key_widths.iter().flatten().sum();
    let width = line.max[0] - line.min[0];
    let room = width - ends - gaps;
    let share =
        (wholes.iter().sum::<f32>() > room).then(|| (room / tabs.tabs.len() as f32).max(0.0));
    let middle = (line.min[1] + line.max[1]) / 2.0;
    let text =
        |label: &str, x: f32, drawn: f32, widest: f32, color: [u8; 4], whole: f32| HeaderText {
            text: ScreenText {
                text: label.to_owned(),
                anchor: Anchor::Left,
                offset: [x, middle - with.window[1] / 2.0],
                size: TAB_SIZE,
                color,
                clip: Some(screen_rect(rect_of(
                    [x, line.min[1]],
                    [x + drawn, line.max[1]],
                ))),
            },
            widest,
            cut: widest < whole,
        };
    let palette = with.palette;
    let key_color = palette.color(PaintRole::KeyBarEntry);
    let mut x = line.min[0];
    if let (Some(label), Some(Some(whole))) = (&keys[0], key_widths.first()) {
        row.texts
            .push(text(label, x, *whole, *whole, key_color, *whole));
        x += whole + TAB_GAP;
    }
    for (at, tab) in tabs.tabs.iter().enumerate() {
        let whole = wholes[at];
        let (widest, drawn) = share.map_or((whole, whole), |share| (share, share.min(whole)));
        let role = if tab.greyed {
            PaintRole::TabGreyed
        } else if tabs.current_index() == Some(at) {
            PaintRole::TabCurrent
        } else {
            PaintRole::Tab
        };
        let color = if focused == Some(at) {
            palette.color(PaintRole::TextFocused)
        } else {
            palette.color(role)
        };
        row.texts
            .push(text(&tab.label, x, drawn, widest, color, whole));
        row.boxes.push(TabBox {
            on,
            tab: at,
            rect: rect_of([x, line.min[1]], [x + drawn, line.max[1]]),
            selectable: !tab.greyed,
        });
        if tabs.current_index() == Some(at) {
            let fill = Fill {
                rect: rect_of([x, line.max[1] - UNDERLINE], [x + drawn, line.max[1]]),
                color: palette.color(PaintRole::TabCurrent),
            };
            row.underline = Some(BarPaint {
                track: fill,
                fill,
                spans: Vec::new(),
                marks: Vec::new(),
            });
        }
        x += drawn + TAB_GAP;
    }
    if let (Some(label), Some(Some(whole))) = (&keys[1], key_widths.get(1)) {
        row.texts
            .push(text(label, x, *whole, *whole, key_color, *whole));
    }
    row
}

/// Adds `row` to `paint` and its boxes to `boxes`. The line under the current tab is a bar of one
/// flat rectangle, painted with the header's other bars.
pub(super) fn merge(paint: &mut HeaderPaint, row: Row, boxes: &mut Vec<TabBox>) {
    paint.texts.extend(row.texts);
    paint.bars.extend(row.underline);
    boxes.extend(row.boxes);
}

impl<A> OpenLists<A> {
    /// The rows of tabs on the screen with the part each belongs to, the focused list's first,
    /// then the card's, then the frame's: the order a tab key looks them up in.
    fn tab_rows(&self) -> Vec<(Element, &Tabs)> {
        let focused = self
            .data
            .lists
            .get(self.focus)
            .and_then(|list| Some((Element::List(list.id), list.header.tabs.as_deref()?)));
        let card = self
            .card_header()
            .and_then(|header| Some((Element::Details, header.tabs.as_deref()?)));
        let frame = self
            .data
            .frame
            .as_ref()
            .and_then(|frame| Some((Element::Frame, frame.header.tabs.as_deref()?)));
        focused.into_iter().chain(card).chain(frame).collect()
    }

    /// The row of tabs of the part `on`.
    fn tabs_of(&self, on: Element) -> Option<&Tabs> {
        match on {
            Element::List(id) => super::list_by_id(&self.data.lists, id)?
                .1
                .header
                .tabs
                .as_deref(),
            Element::Details => self.card_header()?.tabs.as_deref(),
            Element::Frame => self.data.frame.as_ref()?.header.tabs.as_deref(),
        }
    }

    /// Whether `input` is a tab key of some header on the screen, or a modifier one needs, so
    /// that it never reaches the game only because of what the headers show now.
    pub(crate) fn tabs_use(&self, input: Input) -> bool {
        let lists = self
            .data
            .lists
            .iter()
            .filter_map(|list| list.header.tabs.as_deref());
        let card = self.card_header().and_then(|header| header.tabs.as_deref());
        let frame = self
            .data
            .frame
            .as_ref()
            .and_then(|frame| frame.header.tabs.as_deref());
        lists.chain(card).chain(frame).any(|tabs| tabs.uses(input))
    }

    /// Whether list `index`'s header has a tab the player could pick.
    pub(super) fn header_has_pickable_tab(&self, index: usize) -> bool {
        self.data
            .lists
            .get(index)
            .and_then(|list| list.header.tabs.as_deref())
            .is_some_and(Tabs::can_pick)
    }

    /// The tab the focused header's focus is on, while a header with a tab to stand on has it.
    pub(super) fn focused_tab(&self) -> Option<usize> {
        if !self.header_has_focus() {
            return None;
        }
        let tabs = self.data.lists.get(self.focus)?.header.tabs.as_deref()?;
        self.tab_focus
            .filter(|at| tabs.selectable(*at))
            .or_else(|| tabs.start())
    }

    /// Starts the focus of a header just entered on its first tab.
    pub(super) fn reset_tab_focus(&mut self) {
        self.tab_focus = None;
    }

    /// Left or Right on a focused header: moves the tab focus to the next selectable tab that way
    /// and says whether it did. At either end it does not, and the arrow leaves the header.
    pub(super) fn step_tab_focus(&mut self, forward: bool) -> bool {
        let Some(at) = self.focused_tab() else {
            return false;
        };
        let next = self
            .data
            .lists
            .get(self.focus)
            .and_then(|list| list.header.tabs.as_deref())
            .and_then(|tabs| tabs.walk(at, forward));
        if next.is_some() {
            self.tab_focus = next;
        }
        next.is_some()
    }

    /// Whether the focus is on a tab, so a Left or Right is the tabs'.
    pub(super) fn has_tab_focus(&self) -> bool {
        self.focused_tab().is_some()
    }

    /// The tab under `point`, of the last paint, that the focus can stand on: its list's index
    /// and its place.
    pub(super) fn tab_under(&self, point: [f32; 2]) -> Option<(usize, usize)> {
        if self.under_floating_pin(point) {
            return None;
        }
        let found = self
            .tab_boxes
            .borrow()
            .iter()
            .find(|found| found.selectable && inside(found.rect, point))
            .copied()?;
        let Element::List(id) = found.on else {
            return None;
        };
        let (index, _) = super::list_by_id(&self.data.lists, id)?;
        Some((index, found.tab))
    }

    /// Points the tab focus at `tab`.
    pub(super) fn set_tab_focus(&mut self, tab: usize) {
        self.tab_focus = Some(tab);
    }

    /// Replaces the tab places with those of the paint just made.
    pub(super) fn set_tab_boxes(&self, boxes: Vec<TabBox>) {
        *self.tab_boxes.borrow_mut() = boxes;
    }

    /// The event of picking tab `tab` of the part `on`; `None` when that changes nothing.
    fn pick(&self, on: Element, tab: usize) -> Option<MenuEvent<A>> {
        self.tabs_of(on)?
            .pickable(tab)
            .then_some(MenuEvent::TabChosen { on, tab })
    }

    /// What Enter does on a focused header: picks the focused tab, if the focus is on one.
    pub(crate) fn enter_tab(&self) -> Taken<A> {
        let Some(tab) = self.focused_tab() else {
            return Taken::Off;
        };
        let Some(list) = self.data.lists.get(self.focus) else {
            return Taken::Off;
        };
        Taken::of(self.pick(Element::List(list.id), tab))
    }

    /// What a click at `point` does: picks the tab painted last under it. Nothing is taken when
    /// the point is on no tab or an action list is open.
    pub(crate) fn click_tab(&self, point: [f32; 2]) -> Taken<A> {
        if self.actions.is_some() || self.under_floating_pin(point) {
            return Taken::Off;
        }
        let found = self
            .tab_boxes
            .borrow()
            .iter()
            .find(|found| inside(found.rect, point))
            .copied();
        found.map_or(Taken::Off, |found| {
            Taken::of(self.pick(found.on, found.tab))
        })
    }

    /// What the tab key `input` does, with `held` modifiers down: the first row of tabs using it,
    /// the focused list's, the card's, then the frame's, decides.
    pub(crate) fn tab_event(&self, input: Input, held: Modifiers) -> Taken<A> {
        self.tab_rows()
            .into_iter()
            .find_map(|(on, tabs)| {
                let forward = tabs.key(input, held)?;
                Some(Taken::of(
                    tabs.step(forward).and_then(|tab| self.pick(on, tab)),
                ))
            })
            .unwrap_or(Taken::Off)
    }
}

/// What the tabs did with an input.
#[derive(Debug)]
pub(crate) enum Taken<A> {
    /// The input is not the tabs'.
    Off,
    /// The input is the tabs', and picking changes nothing.
    Unchanged,
    /// The input picked a tab.
    Picked(MenuEvent<A>),
}

impl<A> Taken<A> {
    fn of(event: Option<MenuEvent<A>>) -> Self {
        event.map_or(Self::Unchanged, Self::Picked)
    }

    /// Whether the tabs took the input, so nothing else acts on it.
    pub(crate) fn is_taken(&self) -> bool {
        !matches!(self, Self::Off)
    }

    /// The event of picking, if the input picked a tab.
    pub(crate) fn event(self) -> Option<MenuEvent<A>> {
        match self {
            Self::Picked(event) => Some(event),
            Self::Off | Self::Unchanged => None,
        }
    }
}
