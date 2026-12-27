//! The prompts a part of an item screen offers: which of them are live, the boxes they take and how
//! the player chooses one.
//!
//! A prompt is a key bar entry, so its text, greying, hiding and key matching are the bar's. What
//! differs is when it counts: only the prompts of the part that has the player's attention are
//! live, and only live ones are drawn, clicked or matched by their key.

use moho_input::bindings::{Input, Modifiers};

use super::grid::TITLE_LINE;
use super::header::{HeaderText, screen_rect};
use super::tooltips::own_shown;
use super::{
    Anchor, Area, Columns, Element, ListLayout, MenuEvent, OpenLists, PaintRole, Palette, Prompt,
    Rect, ScreenText, Shown, TooltipPaint, inside, list_by_id, rect_of, tooltip,
};
use crate::key_bar::{KeyBarEntry, bar_uses, chosen, entry_text};

/// Font size of a prompt, in points.
const PROMPT_SIZE: f32 = 14.0;
/// The height of the line the card keeps at its foot for its prompts, in points.
const PROMPT_LINE: f32 = 28.0;
/// The widest a prompt's box is, in points; prompts that would not fit share the line.
const PROMPT_WIDTH: f32 = 192.0;

/// One prompt that is drawn: its place in `ItemLists::prompts` and its box.
#[derive(Clone, Copy, Debug)]
struct Placed {
    index: usize,
    rect: Rect,
}

/// The line of a list's header where its title sits, in the header's band.
pub(super) fn header_line(area: &Area) -> Rect {
    rect_of(
        [area.title.min[0], area.title.max[1] - TITLE_LINE],
        [area.title.max[0], area.title.max[1]],
    )
}

/// The line at the foot of the card part `rect`, which holds its prompts.
fn foot_line(rect: Rect) -> Rect {
    rect_of(
        [rect.min[0], (rect.max[1] - PROMPT_LINE).max(rect.min[1])],
        rect.max,
    )
}

/// The boxes of `count` prompts side by side along `line`, first to last from the left, packed
/// against the right end when `to_the_right` and the left end otherwise.
fn boxes(line: Rect, count: usize, to_the_right: bool) -> Vec<Rect> {
    if count == 0 {
        return Vec::new();
    }
    let width = PROMPT_WIDTH
        .min((line.max[0] - line.min[0]) / count as f32)
        .max(0.0);
    let start = if to_the_right {
        line.max[0] - width * count as f32
    } else {
        line.min[0]
    };
    (0..count)
        .map(|at| {
            let left = start + width * at as f32;
            rect_of([left, line.min[1]], [left + width, line.max[1]])
        })
        .collect()
}

/// The rect of the whole Details card, for pointing at it.
pub(super) fn card_rect(columns: &Columns) -> Option<Rect> {
    let card = columns.card?;
    let foot = card.short.map_or(card.body.max[1], |short| short.max[1]);
    Some(rect_of(card.title.min, [card.body.max[0], foot]))
}

impl<A> OpenLists<A> {
    /// Whether the part `element` names is on the screen; a prompt naming one that is not is
    /// skipped.
    fn on_screen(&self, element: Element) -> bool {
        match element {
            Element::List(id) => list_by_id(&self.data.lists, id).is_some(),
            Element::Details => self.card_header().is_some(),
        }
    }

    /// The prompts on `element`, in screen order, with their place in `ItemLists::prompts`.
    fn prompts_on(&self, element: Element) -> Vec<(usize, &Prompt<A>)> {
        if !self.on_screen(element) {
            return Vec::new();
        }
        self.data
            .prompts
            .iter()
            .enumerate()
            .filter(|(_, prompt)| prompt.on == element)
            .collect()
    }

    /// Whether list `index`'s header has a prompt the player could choose: one that is not greyed,
    /// hidden or not.
    ///
    /// This is the one place that says what a header offers; a header that offers something else
    /// (tabs) adds its case here.
    fn header_offers(&self, index: usize) -> bool {
        self.data.lists.get(index).is_some_and(|list| {
            self.prompts_on(Element::List(list.id))
                .iter()
                .any(|(_, prompt)| !prompt.entry.greyed)
        })
    }

    /// Whether the header of list `index` can take the focus: it offers something to choose, can
    /// be seen, and nothing is held or being picked from.
    pub(super) fn header_can_focus(&self, index: usize) -> bool {
        let Some(list) = self.data.lists.get(index) else {
            return false;
        };
        self.held.is_none()
            && self.actions.is_none()
            && !list.header.is_empty()
            && !self.covered_lists().get(index).copied().unwrap_or(false)
            && self.header_offers(index)
    }

    /// Whether the focused list's header has the focus, so that none of its rows does.
    pub(super) fn header_has_focus(&self) -> bool {
        self.header_focus && self.header_can_focus(self.focus)
    }

    /// Whether the rows of list `index` have the focus: it is the focused list and its header
    /// does not hold it.
    pub(super) fn rows_have_focus(&self, index: usize) -> bool {
        index == self.focus && !self.header_has_focus()
    }

    /// Gives the focus to the header of list `index`, focusing that list.
    pub(super) fn enter_header(&mut self, index: usize) {
        if index == self.focus {
            self.note_focus();
        } else {
            self.set_focus_list(index);
        }
        self.header_focus = true;
    }

    /// Whether the Details card shows text, so a prompt on it has something to go with.
    fn card_has_text(&self) -> bool {
        if self.card_header().is_none() {
            return false;
        }
        if self.pin_in_card().is_some() {
            return true;
        }
        self.data
            .lists
            .get(self.focus)
            .zip(self.focus_row(self.focus))
            .and_then(|(list, row)| list.rows[row].tooltip.as_ref())
            .is_some_and(|tip| tooltip::draws(&own_shown(tip)))
    }

    /// The part whose prompts are live: the focused header's while a header has the focus,
    /// otherwise the card's while it has text; none while an action list is open.
    pub(super) fn live_element(&self) -> Option<Element> {
        if self.actions.is_some() {
            return None;
        }
        if self.header_has_focus() {
            return Some(Element::List(self.data.lists.get(self.focus)?.id));
        }
        self.card_has_text().then_some(Element::Details)
    }

    /// The prompts on `element` that are drawn, each with its box along `line`.
    fn placed(&self, element: Element, line: Rect) -> Vec<Placed> {
        let shown: Vec<usize> = self
            .prompts_on(element)
            .into_iter()
            .filter(|(_, prompt)| !prompt.entry.hidden)
            .map(|(index, _)| index)
            .collect();
        boxes(line, shown.len(), matches!(element, Element::List(_)))
            .into_iter()
            .zip(shown)
            .map(|(rect, index)| Placed { index, rect })
            .collect()
    }

    /// `placed` as text anchored `anchor` in its box.
    fn prompt_text(
        &self,
        placed: Placed,
        anchor: Anchor,
        palette: &Palette,
        size: [f32; 2],
    ) -> ScreenText {
        let entry = &self.data.prompts[placed.index].entry;
        let role = if entry.greyed {
            PaintRole::KeyBarEntryGreyed
        } else {
            PaintRole::KeyBarEntry
        };
        let rect = placed.rect;
        let x = match anchor {
            Anchor::Right => rect.max[0] - size[0],
            _ => rect.min[0],
        };
        ScreenText {
            text: entry_text(entry),
            anchor,
            offset: [x, (rect.min[1] + rect.max[1]) / 2.0 - size[1] / 2.0],
            size: PROMPT_SIZE,
            color: palette.color(role),
            clip: Some(screen_rect(rect)),
        }
    }

    /// The prompts of the focused header, laid out along its header's `line` as header texts.
    pub(super) fn header_prompts(
        &self,
        line: Rect,
        palette: &Palette,
        size: [f32; 2],
    ) -> Vec<HeaderText> {
        let Some(list) = self.data.lists.get(self.focus) else {
            return Vec::new();
        };
        self.placed(Element::List(list.id), line)
            .into_iter()
            .map(|placed| HeaderText {
                text: self.prompt_text(placed, Anchor::Right, palette, size),
                widest: placed.rect.max[0] - placed.rect.min[0],
                cut: true,
            })
            .collect()
    }

    /// The part of the card that holds its prompts: the focused row's short card under an
    /// expanded pin, else the whole card; `None` unless the card's prompts are live.
    fn card_prompt_target(&self, columns: &Columns) -> Option<Rect> {
        if self.live_element() != Some(Element::Details) {
            return None;
        }
        let card = columns.card?;
        Some(card.short.unwrap_or(card.body))
    }

    /// The height the card's prompts take at the foot of the card: a line when some are drawn.
    pub(super) fn card_prompt_room(&self) -> f32 {
        let drawn = self.live_element() == Some(Element::Details)
            && self
                .prompts_on(Element::Details)
                .iter()
                .any(|(_, prompt)| !prompt.entry.hidden);
        if drawn { PROMPT_LINE } else { 0.0 }
    }

    /// The card part `rect` filled with `tip`; when it holds the card's prompts its text gives up
    /// the foot line to them.
    pub(super) fn card_fill(
        &self,
        rect: Rect,
        tip: Option<&Shown<'_>>,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> TooltipPaint {
        let line = foot_line(rect);
        let placed = if self.card_prompt_target(columns) == Some(rect) {
            self.placed(Element::Details, line)
        } else {
            Vec::new()
        };
        if placed.is_empty() {
            return tooltip::fill(rect, tip, size, measure, palette);
        }
        let above = rect_of(rect.min, [rect.max[0], line.min[1]]);
        let mut paint = tooltip::fill(above, tip, size, measure, palette);
        paint.panel = rect;
        paint.texts.extend(
            placed
                .into_iter()
                .map(|placed| self.prompt_text(placed, Anchor::Left, palette, size)),
        );
        paint
    }

    /// Whether `input`, with its modifier, is a key of some prompt on the screen, live or not, so
    /// that it never reaches the game only because the focus moved.
    pub(crate) fn prompts_use(&self, input: Input) -> bool
    where
        A: Clone,
    {
        let entries: Vec<KeyBarEntry<A>> = self
            .data
            .prompts
            .iter()
            .filter(|prompt| self.on_screen(prompt.on))
            .map(|prompt| prompt.entry.clone())
            .collect();
        bar_uses(&entries, input)
    }
}

impl<A: Clone> OpenLists<A> {
    /// The event of choosing prompt `index` of `ItemLists::prompts`.
    fn chosen_event(&self, index: usize) -> MenuEvent<A> {
        let prompt = &self.data.prompts[index];
        MenuEvent::PromptChosen {
            action: prompt.entry.action.clone(),
            on: prompt.on,
            focused: self.focused_row(),
        }
    }

    /// The event of the live prompt `input` chooses while `held` modifiers are down, if any. A
    /// hidden prompt is live and matched; a greyed one is not.
    pub(crate) fn prompt_event(&self, input: Input, held: Modifiers) -> Option<MenuEvent<A>> {
        let live = self.prompts_on(self.live_element()?);
        let entries: Vec<KeyBarEntry<A>> = live
            .iter()
            .map(|(_, prompt)| prompt.entry.clone())
            .collect();
        let at = chosen(&entries, input, held)?;
        Some(self.chosen_event(live[at].0))
    }

    /// The event of a click at `point` on a window `size` points across when it lands on a live
    /// prompt that is drawn and not greyed.
    pub(crate) fn click_prompt(&self, point: [f32; 2], size: [f32; 2]) -> Option<MenuEvent<A>> {
        self.settle_all(size);
        let columns = self.columns(size);
        let (element, line) = match self.live_element()? {
            element @ Element::List(_) => (element, header_line(columns.areas.get(self.focus)?)),
            Element::Details => (
                Element::Details,
                foot_line(self.card_prompt_target(&columns)?),
            ),
        };
        let under = self
            .placed(element, line)
            .into_iter()
            .find(|placed| inside(placed.rect, point))?;
        (!self.data.prompts[under.index].entry.greyed).then(|| self.chosen_event(under.index))
    }
}

impl<A> OpenLists<A> {
    /// Whether rows list `index` lays its rows out one per line, so its focus wraps.
    pub(super) fn is_rows_list(&self, index: usize) -> bool {
        self.data
            .lists
            .get(index)
            .is_some_and(|list| matches!(list.layout, ListLayout::Rows))
    }
}
