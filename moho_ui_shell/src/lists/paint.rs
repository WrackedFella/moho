use super::grid;
use super::header::{self, HeaderBox, HeaderPaint, HeaderText, screen_rect};
use super::tabs;
use super::{
    ACTION_WIDTH, Anchor, Caption, CellPaint, ColumnPart, Columns, Corners, Element, FOCUS_STROKE,
    FillPaint, GridCell, HELD_MARK, Header, ItemList, LIST_WIDTH, OpenLists, PaintRole, Palette,
    PanelPart, Purpose, ROW_HEIGHT, ROW_SIZE, Rect, SETTING_SIZE, STROKE, ScreenText, SlotPlace,
    crosses, fitting, list_by_id, rect_of, row_in_slot,
};
use crate::tooltip::Fill;

/// Font size of a list header's title and value, in points.
const LIST_HEADER_SIZE: f32 = 14.0;

/// A flat rectangle in the colour `palette` gives `role`.
fn role_fill(palette: &Palette, rect: Rect, role: PaintRole) -> Fill {
    Fill {
        rect,
        color: palette.color(role),
    }
}

impl<A> OpenLists<A> {
    /// What a framed screen paints behind its lists, in paint order: the frame, then each list's
    /// well; `None` without a frame.
    #[cfg(test)]
    pub(crate) fn backing(&self, palette: &Palette, size: [f32; 2]) -> Option<Vec<Fill>> {
        Self::backing_in(palette, &self.columns(size))
    }

    /// [`backing`](Self::backing) of already laid out `columns`.
    fn backing_in(palette: &Palette, columns: &Columns) -> Option<Vec<Fill>> {
        let (frame, wells) = columns.framed.as_ref()?;
        Some(
            std::iter::once(role_fill(palette, *frame, PaintRole::Frame))
                .chain(
                    wells
                        .iter()
                        .map(|well| role_fill(palette, *well, PaintRole::Well)),
                )
                .collect(),
        )
    }

    /// What a framed screen's grids paint over the wells, in paint order, grid by grid: gridlines,
    /// item fills, then the scrollbar; `None` without a frame.
    #[cfg(test)]
    pub(crate) fn grid_looks(&self, palette: &Palette, size: [f32; 2]) -> Option<Vec<Fill>> {
        self.grid_looks_in(palette, &self.columns(size))
    }

    /// The backing then the grids' look, laying the screen out once; `None` without a frame.
    pub(crate) fn backing_and_looks(&self, palette: &Palette, size: [f32; 2]) -> Option<Vec<Fill>> {
        let columns = self.columns(size);
        let mut fills = Self::backing_in(palette, &columns)?;
        fills.extend(self.grid_looks_in(palette, &columns).unwrap_or_default());
        Some(fills)
    }

    /// [`grid_looks`](Self::grid_looks) of already laid out `columns`.
    fn grid_looks_in(&self, palette: &Palette, columns: &Columns) -> Option<Vec<Fill>> {
        columns.framed.as_ref()?;
        let mut fills = Vec::new();
        for (index, list) in self.data.lists.iter().enumerate() {
            if list.layout.is_grid() && !columns.covered[index] {
                self.grid_look(palette, index, columns, &mut fills);
            }
        }
        let rule = columns.card.and_then(|card| card.rule);
        fills.extend(rule.map(|rule| role_fill(palette, rule, PaintRole::GridLine)));
        Some(fills)
    }

    /// Adds the look of framed grid `index`, flat rectangles in paint order: a line on every cell
    /// edge of the band's whole cells, a fill behind each visible item, then a scrollbar when the
    /// grid is taller than its body.
    fn grid_look(&self, palette: &Palette, index: usize, columns: &Columns, fills: &mut Vec<Fill>) {
        let list = &self.data.lists[index];
        let band = self.grid_band(index, columns);
        let pitch = columns.pitch;
        let whole = |length: f32| (length / pitch + 0.001).floor().max(0.0) as usize;
        let (across, down) = (
            whole(band.max[0] - band.min[0]),
            whole(band.max[1] - band.min[1]),
        );
        let mut push = |rect, role| fills.push(role_fill(palette, rect, role));
        if across > 0 && down > 0 {
            let (left, top) = (band.min[0], band.min[1]);
            let (width, height) = (across as f32 * pitch, down as f32 * pitch);
            for column in 0..=across {
                let x = left + column as f32 * pitch;
                let near = if column == across { x - 1.0 } else { x };
                let line = rect_of([near, top], [near + 1.0, top + height]);
                push(line, PaintRole::GridLine);
            }
            for row in 0..=down {
                let y = top + row as f32 * pitch;
                let near = if row == down { y - 1.0 } else { y };
                let line = rect_of([left, near], [left + width, near + 1.0]);
                push(line, PaintRole::GridLine);
            }
        }
        for row in self.grid_rows_in_view(index, band, columns) {
            let Some(cell) = &list.rows[row].cell else {
                continue;
            };
            let boxed = self.cell_box(index, cell, columns);
            let cut = rect_of(
                [boxed.min[0].max(band.min[0]), boxed.min[1].max(band.min[1])],
                [boxed.max[0].min(band.max[0]), boxed.max[1].min(band.max[1])],
            );
            if cut.max[0] > cut.min[0] && cut.max[1] > cut.min[1] {
                push(cut, PaintRole::CellFill);
            }
        }
        let total = self.grid_rows(index, columns) as usize;
        let fit = fitting(columns.areas[index].height(), pitch);
        if total > fit && band.max[1] > band.min[1] {
            let [left, right] = [
                band.max[0] + grid::SCROLL_GAP,
                band.max[0] + grid::SCROLL_GAP + grid::SCROLL_WIDTH,
            ];
            let scroll = self.views[index].scroll.get();
            let (offset, length) = grid::thumb(band.max[1] - band.min[1], fit, total, scroll);
            push(
                rect_of([left, band.min[1]], [right, band.max[1]]),
                PaintRole::ScrollTrack,
            );
            push(
                rect_of(
                    [left, band.min[1] + offset],
                    [right, band.min[1] + offset + length],
                ),
                PaintRole::ScrollThumb,
            );
        }
    }

    /// The headers of the frame and of every list on a window `size` points across, the frame's
    /// first when it has one; `measure` is the width the shell draws a line of text at.
    pub(crate) fn headers(
        &self,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<HeaderPaint> {
        let columns = self.columns(size);
        let with = tabs::Context {
            window: size,
            measure,
            palette,
        };
        let mut boxes = Vec::new();
        let mut paints = Vec::new();
        if let Some(mut paint) = self.frame_header(&columns, palette, size, measure) {
            if let (Some(frame), Some(line)) = (&self.data.frame, columns.frame_header)
                && let Some(row) = &frame.header.tabs
            {
                let laid = tabs::layout(row, Element::Frame, tabs::under(line), None, &with);
                tabs::merge(&mut paint, laid, &mut boxes);
            }
            paints.push(paint);
        }
        let focused_tab = self.focused_tab();
        for (index, mut paint) in self
            .list_headers(&columns, palette, size, measure)
            .into_iter()
            .enumerate()
        {
            let list = &self.data.lists[index];
            if let Some(row) = &list.header.tabs
                && !columns.covered[index]
            {
                let line = tabs::tab_line(columns.areas[index].title);
                let focus = focused_tab.filter(|_| index == self.focus);
                let laid = tabs::layout(row, Element::List(list.id), line, focus, &with);
                tabs::merge(&mut paint, laid, &mut boxes);
            }
            paints.push(paint);
        }
        if let Some(mut paint) = self.card_header_paint(&columns, palette, size, measure) {
            if let (Some(card), Some(row)) = (
                columns.card,
                self.card_header().and_then(|header| header.tabs.as_ref()),
            ) {
                let line = tabs::tab_line(card.title);
                let laid = tabs::layout(row, Element::Details, line, None, &with);
                tabs::merge(&mut paint, laid, &mut boxes);
            }
            paints.push(paint);
        }
        self.set_tab_boxes(boxes);
        paints
    }

    /// The Details card's header laid out; `None` when the screen has no card.
    fn card_header_paint(
        &self,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Option<HeaderPaint> {
        let band = columns.card?.title;
        let shown = self.card_header()?;
        let line = tabs::title_line(band, shown);
        let at = HeaderBox {
            line,
            window: size,
            title_size: LIST_HEADER_SIZE,
            value_size: LIST_HEADER_SIZE,
        };
        Some(header::layout(shown, &at, measure, palette))
    }

    /// The header of the Details card the screen draws, if its frame names one.
    pub(super) fn card_header(&self) -> Option<&Header> {
        self.data
            .frame
            .as_ref()?
            .columns
            .iter()
            .flat_map(|column| &column.parts)
            .find_map(|part| match part {
                ColumnPart::Details(header) => Some(header),
                ColumnPart::List(_) => None,
            })
    }

    /// The frame's header laid out; `None` when the screen has no frame or the frame's header is
    /// empty.
    fn frame_header(
        &self,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Option<HeaderPaint> {
        let frame = self.data.frame.as_ref()?;
        let line = columns.frame_header?;
        let at = HeaderBox {
            line,
            window: size,
            title_size: ROW_SIZE,
            value_size: SETTING_SIZE,
        };
        Some(header::layout(&frame.header, &at, measure, palette))
    }

    /// Each list's header laid out, in list order: in its well on a framed screen, in the top band
    /// on a strip. On a strip a title alone is centred at `ROW_SIZE`, even when empty; one with
    /// more is laid out at the foot of the band.
    fn list_headers(
        &self,
        columns: &Columns,
        palette: &Palette,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<HeaderPaint> {
        let framed = self.data.frame.is_some();
        let normal = palette.color(PaintRole::Text);
        self.data
            .lists
            .iter()
            .zip(&columns.areas)
            .enumerate()
            .map(|(index, (list, area))| {
                if columns.covered[index] {
                    return HeaderPaint {
                        texts: Vec::new(),
                        bars: Vec::new(),
                    };
                }
                let shown = &list.header;
                let band = area.title;
                let line = tabs::title_line(band, shown);
                let at = HeaderBox {
                    line,
                    window: size,
                    title_size: LIST_HEADER_SIZE,
                    value_size: LIST_HEADER_SIZE,
                };
                let focused = index == self.focus && self.header_has_focus();
                let prompts = if focused {
                    self.header_prompts(line, palette, size)
                } else {
                    Vec::new()
                };
                if !framed && shown.is_title_alone() && prompts.is_empty() {
                    let centre = [
                        band.min[0] + area.width() / 2.0 - size[0] / 2.0,
                        (band.min[1] + band.max[1]) / 2.0 - size[1] / 2.0,
                    ];
                    return HeaderPaint {
                        texts: vec![HeaderText {
                            text: ScreenText {
                                text: shown.title.clone(),
                                anchor: Anchor::Center,
                                offset: centre,
                                size: ROW_SIZE,
                                color: if focused {
                                    palette.color(PaintRole::TextFocused)
                                } else {
                                    normal
                                },
                                clip: None,
                            },
                            widest: area.width(),
                            cut: false,
                        }],
                        bars: Vec::new(),
                    };
                }
                if focused {
                    return header::layout_focused(shown, &at, prompts, measure, palette);
                }
                header::layout(shown, &at, measure, palette)
            })
            .collect()
    }

    /// The text of every list on a window `size` points across: each header in the top band, or in
    /// its well's header on a framed screen with the frame's, and the visible rows. A framed
    /// screen's action labels are in its tooltips, not here.
    pub(crate) fn texts(&self, palette: &Palette, size: [f32; 2]) -> Vec<ScreenText> {
        self.texts_with(palette, size, true)
    }

    /// [`texts`](Self::texts) without the headers' texts, which paint through
    /// [`headers`](Self::headers) so they can be cut at their widest width.
    pub(crate) fn body_texts(&self, palette: &Palette, size: [f32; 2]) -> Vec<ScreenText> {
        self.texts_with(palette, size, false)
    }

    #[expect(clippy::too_many_lines, reason = "existing debt")]
    fn texts_with(&self, palette: &Palette, size: [f32; 2], headers: bool) -> Vec<ScreenText> {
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
        let framed = self.data.frame.is_some();
        let mut texts = Vec::new();
        // Placing a header's texts takes no measure, so none is given.
        let no_measure = |_: &str, _: f32| 0.0;
        let shown_headers = |paint: &HeaderPaint| {
            paint
                .texts
                .iter()
                .map(|shown| shown.text.clone())
                .collect::<Vec<_>>()
        };
        if headers {
            let frame = self.frame_header(&columns, palette, size, &no_measure);
            texts.extend(frame.iter().flat_map(shown_headers));
        }
        let list_headers = if headers {
            self.list_headers(&columns, palette, size, &no_measure)
        } else {
            Vec::new()
        };
        for (index, list) in self.data.lists.iter().enumerate() {
            let area = &columns.areas[index];
            let left = area.left();
            let view = &self.views[index];
            if let Some(paint) = list_headers.get(index) {
                texts.extend(shown_headers(paint));
            }
            if list.layout.is_grid() || list.layout.is_slots() || columns.covered[index] {
                continue;
            }
            for row in self.visible(index, &columns) {
                let y =
                    area.top() + ROW_HEIGHT * (row - view.scroll.get()) as f32 + ROW_HEIGHT / 2.0;
                let focused = self.rows_have_focus(index) && row == view.focus;
                let color = if focused { focus } else { normal };
                let item = &list.rows[row];
                let label = self.row_label(list, row);
                let cut = |text: ScreenText| {
                    if !framed {
                        return text;
                    }
                    let line = rect_of(
                        [left, y - ROW_HEIGHT / 2.0],
                        [left + area.width(), y + ROW_HEIGHT / 2.0],
                    );
                    ScreenText {
                        clip: Some(screen_rect(line)),
                        ..text
                    }
                };
                texts.push(cut(text(label, Anchor::Left, left, y, SETTING_SIZE, color)));
                if let Some(count) = item.count {
                    texts.push(cut(text(
                        count.to_string(),
                        Anchor::Right,
                        left + LIST_WIDTH - size[0],
                        y,
                        SETTING_SIZE,
                        color,
                    )));
                }
            }
        }
        if headers {
            let card = self.card_header_paint(&columns, palette, size, &no_measure);
            texts.extend(card.iter().flat_map(shown_headers));
        }
        if framed {
            return texts;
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
            if columns.covered[index] {
                continue;
            }
            if list.layout.is_slots() {
                self.slot_cells(palette, index, &columns, &mut cells);
                continue;
            }
            if !list.layout.is_grid() {
                continue;
            }
            let band = self.grid_band(index, &columns);
            let placing = index == self.focus && self.holding_to_move();
            let in_view = self.grid_rows_in_view(index, band, &columns);
            // A target scrolled out of view is not drawn, so the marker stands in for it.
            let target = if placing {
                self.target_row().filter(|row| in_view.contains(row))
            } else {
                None
            };
            for row in in_view {
                let Some(cell) = &list.rows[row].cell else {
                    continue;
                };
                let focused = if placing {
                    target == Some(row)
                } else {
                    self.rows_have_focus(index) && row == self.views[index].focus
                };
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
                    overlay: list.rows[row].overlay.clone(),
                });
            }
            if placing && target.is_none() {
                let (width, height) = self.held_size();
                let marker = GridCell {
                    at: self.marker.at,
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
                    overlay: None,
                });
            }
        }
        cells
    }

    /// Adds the boxes of slots list `index` in part order: a slot's stroke and label take the
    /// slot roles, an empty slot shows its own text, and a caption is its text in the caption
    /// role with no stroke.
    fn slot_cells(
        &self,
        palette: &Palette,
        index: usize,
        columns: &Columns,
        cells: &mut Vec<CellPaint>,
    ) {
        let list = &self.data.lists[index];
        let band = self.slots_band(index, columns);
        let mut slots_seen = 0;
        for part in list.layout.parts() {
            let rect = self.cell_box(index, part.cell(), columns);
            let visible = crosses(rect, band);
            let paint = match part {
                PanelPart::Slot(place) => {
                    let focused =
                        self.rows_have_focus(index) && slots_seen == self.views[index].focus;
                    slots_seen += 1;
                    visible.then(|| self.slot_paint(palette, list, place, focused, rect, band))
                }
                PanelPart::Caption(caption) => {
                    visible.then(|| caption_paint(palette, caption, rect, band))
                }
            };
            cells.extend(paint);
        }
    }

    /// The box of `place` in `rect`, clipped to `clip`: its stroke, label and corners.
    fn slot_paint(
        &self,
        palette: &Palette,
        list: &ItemList<A>,
        place: &SlotPlace,
        focused: bool,
        rect: Rect,
        clip: Rect,
    ) -> CellPaint {
        let color = palette.color(if focused {
            PaintRole::SlotFocused
        } else {
            PaintRole::Slot
        });
        let (label, text_color, corners, overlay) = match row_in_slot(list, place.id) {
            Some(row) => (
                self.row_label(list, row),
                color,
                list.rows[row].corners.clone(),
                list.rows[row].overlay.clone(),
            ),
            None => (
                place.empty.clone(),
                palette.color(PaintRole::SlotEmptyText),
                Corners::default(),
                None,
            ),
        };
        CellPaint {
            rect,
            clip,
            color,
            text_color,
            width: if focused { FOCUS_STROKE } else { STROKE },
            label: Some(label),
            corners,
            overlay,
        }
    }

    /// The fill behind the selected item on a window `size` points across; `None` when nothing is
    /// selected or the item is out of view.
    pub(crate) fn selection_paint(&self, size: [f32; 2]) -> Option<FillPaint> {
        let selected = self.selected?;
        self.settle_all(size);
        let (index, list) = list_by_id(&self.data.lists, selected.list)?;
        let row = list.rows.get(selected.row)?;
        let columns = self.columns(size);
        if columns.covered[index] {
            return None;
        }
        let boxed =
            |rect: Rect, band: Rect| crosses(rect, band).then_some(FillPaint { rect, clip: band });
        if list.layout.is_slots() {
            let (_, place) = list.layout.slot_named(row.slot?)?;
            let rect = self.cell_box(index, &place.cell, &columns);
            return boxed(rect, self.slots_band(index, &columns));
        }
        if list.layout.is_grid() {
            let rect = self.cell_box(index, row.cell.as_ref()?, &columns);
            return boxed(rect, self.grid_band(index, &columns));
        }
        if !self.visible(index, &columns).contains(&selected.row) {
            return None;
        }
        let area = &columns.areas[index];
        let top = area.top() + ROW_HEIGHT * (selected.row - self.views[index].scroll.get()) as f32;
        let left = area.left();
        let rect = Rect {
            min: [left, top],
            max: [left + area.width(), top + ROW_HEIGHT],
        };
        Some(FillPaint { rect, clip: rect })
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
}

/// The box of `caption` in `rect`, clipped to `clip`: its text in the caption role, no stroke.
fn caption_paint(palette: &Palette, caption: &Caption, rect: Rect, clip: Rect) -> CellPaint {
    let color = palette.color(PaintRole::SlotCaption);
    CellPaint {
        rect,
        clip,
        color,
        text_color: color,
        width: 0.0,
        label: Some(caption.text.clone()),
        corners: Corners::default(),
        overlay: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use moho_input::key::Key;

    use super::super::fixtures::{
        CELL, COLOR, FOCUS, LOAD, LOAD_LABEL, PICKING_LOAD_FROM_MAGAZINE, SIZE, TOP, acting,
        action_picked, box_of, boxes, caption_part, cell_of, drag, find, focused_cells, gcell,
        grid_list, hold, in_slot, is_shown, list, lists_of, load, marked, marked_cells, marker,
        on_grid, over_cell, placements, placing_stack, press, pressed_empty, presses, rect, row,
        row_y, rows_named, selected, slot_part, slots_list, stack_of, unload, y_of,
    };
    use super::super::{ItemLists, ListId, ListRow, Place, SlotId};
    use crate::menu::MenuStack;
    use crate::text::Anchor;

    /// The text of an empty slot, as the default palette has it.
    const EMPTY_TEXT: [u8; 4] = PaintRole::SlotEmptyText.default_color();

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
                    overlay: None,
                },
                CellPaint {
                    rect: rect([640.0, 104.0], [736.0, 200.0]),
                    clip: band,
                    color: COLOR,
                    text_color: COLOR,
                    width: 1.0,
                    label: Some("Medkit".to_owned()),
                    corners: Corners::default(),
                    overlay: None,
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
        let on_the_overlap = stack.take_events();
        press(&mut stack, Key::Escape);
        stack.click(over_cell(544.0, CELL, 4, 0), SIZE, false);
        let past_the_width = stack.take_events();

        assert_eq!(
            drawn,
            [
                box_of(544.0, CELL, &gcell(0, 0, 2, 2)),
                box_of(544.0, CELL, &gcell(1, 1, 2, 1)),
                box_of(544.0, CELL, &gcell(3, 0, 3, 1)),
            ],
            "every item is drawn where the game put it, in the order given"
        );
        assert_eq!(
            on_the_overlap,
            [selected(2, 1)],
            "the later item is the one hit"
        );
        assert_eq!(
            past_the_width,
            [selected(3, 1)],
            "an item past the width is hit where drawn"
        );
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
            (
                vec![pressed_empty(Some(2))],
                vec![PICKING_LOAD_FROM_MAGAZINE.to_owned()]
            ),
            "an empty cell is only reported and keeps picking"
        );
        assert_eq!(events, [action_picked(LOAD, 10, 1, Some((20, 2)))]);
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

        hold(&mut stack, over_cell(616.0, CELL, 0, 0));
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
        stack.scroll(3.0, [0.0, 0.0], SIZE);
        let _ = stack.texts(SIZE);
        let _ = stack.visible_rows(SIZE);

        assert_eq!(stack.cells(SIZE), [], "no box, and no place marker");
        assert_eq!(stack.take_events(), [pressed_empty(Some(1))]);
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
            picked.push(stack.take_events());
            press(&mut stack, Key::Escape);
        }

        // 8 + 8 + 9 columns at 36 points, 320 for the slots and 3 gaps of 64: 1412 wide.
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[0].rect, box_of(-66.0, 36.0, &gcell(0, 0, 1, 1)));
        assert_eq!(cells[1].rect, box_of(286.0, 36.0, &gcell(0, 0, 1, 1)));
        assert_eq!(cells[2].rect, box_of(638.0, 36.0, &gcell(0, 0, 1, 1)));
        assert_eq!(
            picked,
            [[selected(1, 1)], [selected(2, 2)], [selected(3, 3)]]
        );
    }

    #[test]
    fn a_click_above_the_visible_band_misses_an_item_that_straddles_its_top_edge() {
        let mut rows = vec![on_grid("Tall", 1, gcell(0, 0, 1, 3))];
        rows.extend((3..30u16).map(|i| on_grid("Fill", u32::from(i) + 1, gcell(0, i, 1, 1))));
        let mut stack = stack_of(vec![grid_list(1, "Pack", 1, rows)]);
        let _ = stack.cells(SIZE);

        stack.scroll(1.0, [0.0, 0.0], SIZE);
        let tall = cell_of(&stack, "Tall");
        stack.click([640.0, 30.0], SIZE, false);
        let in_the_title_band = stack.take_events();
        stack.click([640.0, TOP], SIZE, false);
        let on_the_edge = stack.take_events();
        stack.click([640.0, 100.0], SIZE, false);
        let on_the_visible_part = stack.take_events();

        assert_eq!(
            tall.rect.min[1],
            TOP - CELL,
            "the box starts above the band"
        );
        assert_eq!(tall.clip.min[1], TOP, "and is clipped to it");
        assert_eq!(in_the_title_band, [pressed_empty(None)]);
        assert_eq!(on_the_edge, [pressed_empty(None)]);
        assert_eq!(on_the_visible_part, [selected(1, 1)]);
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
        let on_the_overlap = stack.take_events();
        press(&mut stack, Key::Escape);
        stack.click(over_cell(568.0, CELL, 0, 0), SIZE, false);
        let on_the_first = stack.take_events();

        assert_eq!(
            drawn,
            [
                ("X".to_owned(), box_of(568.0, CELL, &gcell(0, 0, 2, 2))),
                ("Y".to_owned(), box_of(568.0, CELL, &gcell(1, 1, 2, 1))),
            ],
            "both are drawn where the game put them, in the order given"
        );
        assert_eq!(
            on_the_overlap,
            [selected(2, 1)],
            "the later slot is the one hit"
        );
        assert_eq!(on_the_first, [selected(1, 1)]);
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

        assert_eq!(
            stack.take_events(),
            [pressed_empty(Some(1)), pressed_empty(Some(1))]
        );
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

        drag(&mut stack, in_a, in_b);

        assert_eq!(
            placements(&mut stack),
            [(7, ListId(41), ListId(42), Some(Place::Slot(SlotId(1))))]
        );
    }

    /// The caption "Magazines" over four one-cell slots: four cells across, left edge 544.
    fn magazines_stack() -> MenuStack<u32> {
        stack_of(vec![slots_list(
            1,
            "Gear",
            vec![
                caption_part("Magazines", (0, 0), (4, 1)),
                slot_part(1, (0, 1), (1, 1), "Mag 1 (empty)"),
                slot_part(2, (1, 1), (1, 1), "Mag 2 (empty)"),
                slot_part(3, (2, 1), (1, 1), "Mag 3 (empty)"),
                slot_part(4, (3, 1), (1, 1), "Mag 4 (empty)"),
            ],
            vec![],
        )])
    }

    #[test]
    fn a_caption_draws_its_text_centred_in_its_place_with_no_stroke() {
        let mut skinned = magazines_stack();
        let plain = magazines_stack();
        let caption = [9, 8, 7, 255];
        skinned.palette_mut().set(PaintRole::SlotCaption, caption);

        let labels: Vec<String> = boxes(&plain, SIZE)
            .into_iter()
            .map(|(label, _)| label)
            .collect();
        let drawn = cell_of(&plain, "Magazines");
        let skinned_caption = cell_of(&skinned, "Magazines");

        assert_eq!(
            labels,
            [
                "Magazines",
                "Mag 1 (empty)",
                "Mag 2 (empty)",
                "Mag 3 (empty)",
                "Mag 4 (empty)"
            ],
            "the caption is drawn in part order with the slots"
        );
        assert_eq!(
            drawn.rect,
            box_of(544.0, CELL, &gcell(0, 0, 4, 1)),
            "the text is centred in the cell the game placed it in"
        );
        assert_eq!(drawn.width, 0.0, "no stroke");
        assert_eq!(drawn.corners, Corners::default());
        assert_eq!(
            drawn.text_color, COLOR,
            "with no skin the caption is today's text colour"
        );
        assert_eq!(skinned_caption.text_color, caption, "the SlotCaption role");
    }

    #[test]
    fn a_slots_list_of_only_captions_draws_them_and_survives_input() {
        let only_captions = || {
            lists_of(vec![slots_list(
                1,
                "Gear",
                vec![caption_part("Magazines", (0, 0), (1, 1))],
                vec![in_slot("Orphan", 1, 1)],
            )])
        };
        let mut stack = MenuStack::new();
        stack.push_lists(only_captions());
        let point = [SIZE[0] / 2.0, TOP + CELL / 2.0];

        for key in [
            Key::ArrowLeft,
            Key::ArrowRight,
            Key::ArrowUp,
            Key::ArrowDown,
            Key::Enter,
            Key::Space,
            Key::Escape,
        ] {
            press(&mut stack, key);
        }
        stack.hover(point, SIZE);
        stack.click(point, SIZE, false);
        stack.left_release(point, SIZE);
        stack.click(point, SIZE, true);
        stack.right_click(point, SIZE);
        stack.set_lists(only_captions());
        press(&mut stack, Key::Enter);

        assert_eq!(
            stack.take_events(),
            [pressed_empty(Some(1)), pressed_empty(Some(1))]
        );
        assert_eq!(boxes(&stack, SIZE).len(), 1);
        assert_eq!(cell_of(&stack, "Magazines").width, 0.0);
        assert_eq!(focused_cells(&stack), Vec::<String>::new());
        assert_eq!(marked(&stack), Vec::<String>::new());
    }

    /// A caption first, then three one-cell slots on the row below it.
    fn captioned_row(parts_before: Vec<PanelPart>) -> ItemLists<u32> {
        let mut parts = parts_before;
        parts.extend([
            slot_part(1, (0, 1), (1, 1), "One (empty)"),
            slot_part(2, (1, 1), (1, 1), "Two (empty)"),
            slot_part(3, (2, 1), (1, 1), "Three (empty)"),
        ]);
        lists_of(vec![slots_list(1, "Gear", parts, vec![])])
    }

    #[test]
    fn a_caption_before_the_focused_slot_leaves_focus_and_stroke_on_that_slot() {
        let mut stack = MenuStack::new();
        stack.push_lists(captioned_row(vec![caption_part(
            "Magazines",
            (0, 0),
            (3, 1),
        )]));
        let caption = [9, 8, 7, 255];
        stack.palette_mut().set(PaintRole::SlotCaption, caption);

        press(&mut stack, Key::ArrowRight);
        let drawn: Vec<_> = stack
            .cells(SIZE)
            .into_iter()
            .map(|cell| (cell.label.unwrap_or_default(), cell.color, cell.width))
            .collect();

        assert_eq!(
            drawn,
            [
                ("Magazines".to_owned(), caption, 0.0),
                ("One (empty)".to_owned(), COLOR, STROKE),
                ("Two (empty)".to_owned(), FOCUS, FOCUS_STROKE),
                ("Three (empty)".to_owned(), COLOR, STROKE),
            ]
        );
    }

    #[test]
    fn set_lists_inserting_a_caption_before_the_focused_slot_keeps_that_slot_focused() {
        let mut stack = MenuStack::new();
        stack.push_lists(captioned_row(vec![]));
        presses(&mut stack, Key::ArrowRight, 2);
        let before = focused_cells(&stack);

        stack.set_lists(captioned_row(vec![caption_part(
            "Magazines",
            (0, 0),
            (3, 1),
        )]));
        let with_caption = focused_cells(&stack);
        stack.set_lists(captioned_row(vec![]));
        let without = focused_cells(&stack);

        assert_eq!(before, ["Three (empty)"]);
        assert_eq!(
            with_caption,
            ["Three (empty)"],
            "the focus counts slots, not parts"
        );
        assert_eq!(without, ["Three (empty)"]);
    }

    #[test]
    fn setting_slot_caption_recolours_captions_only() {
        let mut stack = magazines_stack();
        let before = stack.cells(SIZE);
        let texts_before = stack.texts(SIZE);

        stack
            .palette_mut()
            .set(PaintRole::SlotCaption, [9, 8, 7, 255]);
        let after = stack.cells(SIZE);

        let unchanged = |cells: &[CellPaint]| -> Vec<CellPaint> {
            cells
                .iter()
                .filter(|cell| cell.label.as_deref() != Some("Magazines"))
                .cloned()
                .collect()
        };
        assert_eq!(after.len(), before.len());
        assert_eq!(
            unchanged(&after),
            unchanged(&before),
            "the slots keep their colours"
        );
        assert_eq!(stack.texts(SIZE), texts_before, "so do the titles");
        assert_eq!(
            cell_of(&stack, "Magazines").text_color,
            [9, 8, 7, 255],
            "the caption takes the new colour"
        );
        assert_ne!(
            cell_of(&magazines_stack(), "Magazines").text_color,
            [9, 8, 7, 255]
        );
    }
}
