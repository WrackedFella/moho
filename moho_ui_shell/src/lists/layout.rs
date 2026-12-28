use std::ops::Range;

use super::columns::{self, Extent, Need, Part};
use super::{
    Area, BAND, CardArea, Columns, GridCell, Hit, ItemList, LIST_WIDTH, ListId, ListLayout,
    OpenLists, ROW_HEIGHT, Rect, crosses, fitting, grid, grid_height, header, inside, max_scroll,
    rect_of, row_in_slot, slots, step_of,
};

/// What a column holding `parts` needs across.
fn need_of<A>(lists: &[ItemList<A>], parts: &[Part<'_>]) -> Need {
    let mut need = Need::default();
    for part in parts {
        match part {
            Part::List(index) => {
                let layout = &lists[*index].layout;
                if matches!(layout, ListLayout::Rows) {
                    need.fixed = need.fixed.max(LIST_WIDTH);
                }
                need.cells = need.cells.max(layout.cells_across().unwrap_or(0));
            }
            Part::Card(_) => need.card = true,
        }
    }
    need
}

/// The height `part` asks for at `pitch` points a cell: a slots panel keeps its own height, since
/// it cannot scroll.
fn extent_of<A>(lists: &[ItemList<A>], part: &Part<'_>, pitch: f32) -> Extent {
    match part {
        Part::List(index) => {
            let list = &lists[*index];
            Extent {
                header: header::height(&list.header, grid::TITLE_LINE),
                own: list
                    .layout
                    .is_slots()
                    .then(|| list.layout.panel_size().map_or(1, |(_, rows)| rows) as f32 * pitch),
            }
        }
        Part::Card(shown) => Extent {
            header: header::height(shown, grid::TITLE_LINE),
            own: None,
        },
    }
}

/// The columns of a screen with no frame: its lists side by side under the top band.
fn strip_columns<A>(lists: &[ItemList<A>], size: [f32; 2]) -> Columns {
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
                .cells_across()
                .map_or(LIST_WIDTH, |w| w as f32 * pitch)
        })
        .collect();
    let areas = grid::column_lefts(size[0], &widths)
        .into_iter()
        .zip(widths)
        .map(|(left, width)| Area {
            title: rect_of([left, 0.0], [left + width, BAND]),
            body: rect_of([left, BAND], [left + width, size[1] - BAND]),
        })
        .collect();
    Columns {
        pitch,
        areas,
        framed: None,
        frame_header: None,
        card: None,
        column_of: (0..lists.len()).collect(),
        covered: vec![false; lists.len()],
    }
}

impl<A> OpenLists<A> {
    /// The columns of the screen on a window `size` points across.
    #[expect(clippy::too_many_lines, reason = "existing debt")]
    pub(super) fn columns(&self, size: [f32; 2]) -> Columns {
        let lists = &self.data.lists;
        let Some(frame) = &self.data.frame else {
            return strip_columns(lists, size);
        };
        let arranged = self.arranged();
        let needs: Vec<Need> = arranged.iter().map(|parts| need_of(lists, parts)).collect();
        let pitch = grid::fit_pitch(size[0], needs.len(), frame.max_cell, |cell| {
            needs.iter().map(|need| need.width(cell)).sum()
        });
        let widths: Vec<f32> = needs.iter().map(|need| need.width(pitch)).collect();
        let frame_height = header::height(&frame.header, grid::FRAME_LINE);
        let (outline, wells) = grid::framed_rects(size, frame.height, &widths, frame_height);
        let mut placed: Vec<(usize, Area)> = Vec::with_capacity(lists.len());
        let mut card = None;
        let expanded = self.pin_in_card().is_some();
        let mut column_of = vec![0; lists.len()];
        let mut covered = vec![false; lists.len()];
        for (drawn, (parts, well)) in arranged.iter().zip(&wells).enumerate() {
            let inside = rect_of(
                [
                    well.min[0] + grid::WELL_PADDING,
                    well.min[1] + grid::WELL_PADDING,
                ],
                [
                    well.max[0] - grid::WELL_PADDING,
                    well.max[1] - grid::WELL_PADDING,
                ],
            );
            let header = parts.iter().find_map(|part| match part {
                Part::Card(header) => Some(*header),
                Part::List(_) => None,
            });
            if expanded && let Some(header) = header {
                let none = rect_of(inside.min, inside.min);
                for part in parts {
                    if let Part::List(index) = part {
                        column_of[*index] = drawn;
                        covered[*index] = true;
                        placed.push((
                            *index,
                            Area {
                                title: none,
                                body: none,
                            },
                        ));
                    }
                }
                let cards = columns::expand(
                    inside,
                    header::height(header, grid::TITLE_LINE),
                    self.short_card_height(),
                );
                card = Some(CardArea {
                    title: cards.title,
                    body: cards.pin,
                    rule: cards.rule,
                    short: cards.short,
                });
                continue;
            }
            let extents: Vec<Extent> = parts
                .iter()
                .map(|part| extent_of(lists, part, pitch))
                .collect();
            for (at, (part, area)) in parts
                .iter()
                .zip(columns::stack(inside, &extents))
                .enumerate()
            {
                match part {
                    Part::List(index) => {
                        column_of[*index] = drawn;
                        placed.push((*index, area));
                    }
                    Part::Card(_) => {
                        let rule = (at > 0).then(|| {
                            let y = area.title.min[1] - columns::PART_GAP / 2.0;
                            rect_of([area.title.min[0], y - 0.5], [area.title.max[0], y + 0.5])
                        });
                        card = Some(CardArea {
                            title: area.title,
                            body: area.body,
                            rule,
                            short: None,
                        });
                    }
                }
            }
        }
        placed.sort_by_key(|(index, _)| *index);
        let areas = placed.into_iter().map(|(_, area)| area).collect();
        let frame_header = (frame_height > 0.0).then(|| {
            rect_of(
                [
                    outline.min[0] + grid::FRAME_INSET,
                    outline.min[1] + frame_height - grid::FRAME_LINE,
                ],
                [
                    outline.max[0] - grid::FRAME_INSET,
                    outline.min[1] + frame_height,
                ],
            )
        });
        Columns {
            pitch,
            areas,
            framed: Some((outline, wells)),
            frame_header,
            card,
            column_of,
            covered,
        }
    }

    /// The top of grid row `row` of list `index`, scroll included.
    fn grid_row_top(&self, index: usize, row: u16, columns: &Columns) -> f32 {
        columns.areas[index].top()
            + (f32::from(row) - self.views[index].scroll.get() as f32) * columns.pitch
    }

    /// The box of `cell` on grid list `index`, before clipping.
    pub(super) fn cell_box(&self, index: usize, cell: &GridCell, columns: &Columns) -> Rect {
        let (width, height) = grid::size_of(cell);
        let pitch = columns.pitch;
        let min = [
            columns.areas[index].left() + f32::from(cell.at.column) * pitch,
            self.grid_row_top(index, cell.at.row, columns),
        ];
        rect_of(
            min,
            [
                min[0] + width as f32 * pitch,
                min[1] + height as f32 * pitch,
            ],
        )
    }

    /// The box of row `row` of list `index`, before clipping: its cell on a grid, its slot's cell
    /// on a slots panel, else its line of the list.
    pub(super) fn item_box(&self, index: usize, row: usize, columns: &Columns) -> Rect {
        let list = &self.data.lists[index];
        let item = &list.rows[row];
        let area = &columns.areas[index];
        let line = |top: f32| {
            rect_of(
                [area.left(), top],
                [area.left() + area.width(), top + ROW_HEIGHT],
            )
        };
        match &item.cell {
            _ if list.layout.is_slots() => item
                .slot
                .and_then(|id| list.layout.slot_named(id))
                .map_or_else(
                    || line(area.top()),
                    |(_, place)| self.cell_box(index, &place.cell, columns),
                ),
            Some(cell) if list.layout.is_grid() => self.cell_box(index, cell, columns),
            _ => {
                line(area.top() + ROW_HEIGHT * (row as f32 - self.views[index].scroll.get() as f32))
            }
        }
    }

    /// The height in cells of grid list `index`: its last item's bottom plus its empty rows, and in
    /// a frame at least the rows that fit its body. The scroll limit, the visible band, the place
    /// marker's limit and `replace` all take it from here.
    pub(super) fn grid_rows(&self, index: usize, columns: &Columns) -> u32 {
        let rows = grid_height(&self.data.lists[index]);
        if columns.framed.is_some() {
            rows.max(fitting(columns.areas[index].height(), columns.pitch) as u32)
        } else {
            rows
        }
    }

    /// The visible band of grid list `index`: its column from the top band down to its last row
    /// or the bottom band. It reaches further right when an item runs past the grid's width, so
    /// that the item is drawn where the game put it; in a frame it stops at the body.
    pub(super) fn grid_band(&self, index: usize, columns: &Columns) -> Rect {
        let last_column = self.data.lists[index]
            .rows
            .iter()
            .filter_map(|row| row.cell.as_ref())
            .fold(0, |last, cell| {
                last.max(u32::from(cell.at.column) + grid::size_of(cell).0)
            });
        let area = &columns.areas[index];
        let rows = self.grid_rows(index, columns);
        let bottom = (area.top() + rows as f32 * columns.pitch).min(area.body.max[1]);
        let left = area.left();
        let right = if columns.framed.is_some() {
            area.body.max[0]
        } else {
            (left + last_column as f32 * columns.pitch).max(left + area.width())
        };
        rect_of([left, area.top()], [right, bottom])
    }

    /// The visible band of slots list `index`: its panel from the top band down to its last row
    /// of cells or the bottom band.
    pub(super) fn slots_band(&self, index: usize, columns: &Columns) -> Rect {
        let rows = self.data.lists[index]
            .layout
            .panel_size()
            .map_or(1, |(_, rows)| rows);
        let area = &columns.areas[index];
        let bottom = (area.top() + rows as f32 * columns.pitch).min(area.body.max[1]);
        rect_of([area.left(), area.top()], [area.body.max[0], bottom])
    }

    /// The rows of grid list `index` with a box that crosses `band`, in row order.
    pub(super) fn grid_rows_in_view(
        &self,
        index: usize,
        band: Rect,
        columns: &Columns,
    ) -> Vec<usize> {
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
    pub(super) fn settle(&self, index: usize, size: [f32; 2]) {
        let (Some(list), Some(view)) = (self.data.lists.get(index), self.views.get(index)) else {
            return;
        };
        let columns = self.columns(size);
        if columns.covered[index] {
            return;
        }
        let (pitch, height) = (columns.pitch, columns.areas[index].height());
        let fit = fitting(height, step_of(list, pitch));
        let last = max_scroll(list, height, pitch);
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

    pub(super) fn settle_all(&self, size: [f32; 2]) {
        self.size.set(size);
        for index in 0..self.data.lists.len() {
            self.settle(index, size);
        }
    }

    /// The rows of list `index` fully in view, after `settle_all`.
    pub(super) fn visible(&self, index: usize, columns: &Columns) -> Range<usize> {
        let scroll = self.views[index].scroll.get();
        let fit = fitting(columns.areas[index].height(), ROW_HEIGHT);
        scroll..(scroll + fit).min(self.data.lists[index].rows.len())
    }

    /// What is under `point`: a grid's items first, the later of overlapping ones on top and
    /// wherever they are drawn, then the list column.
    pub(super) fn hit(&self, point: [f32; 2], size: [f32; 2]) -> Option<Hit> {
        self.settle_all(size);
        let columns = self.columns(size);
        for (index, list) in self.data.lists.iter().enumerate() {
            let Some(width) = list.layout.grid_width() else {
                continue;
            };
            // A box that overhangs into another list's column does not take hits from it.
            let in_another_column = columns
                .areas
                .iter()
                .enumerate()
                .any(|(other, area)| other != index && inside(area.body, point));
            if in_another_column || !inside(self.grid_band(index, &columns), point) {
                continue;
            }
            let area = &columns.areas[index];
            let scrolled = self.views[index].scroll.get() as f32 * columns.pitch;
            let at = grid::cell_at(
                [point[0] - area.left(), point[1] - area.top() + scrolled],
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
            .areas
            .iter()
            .position(|area| inside(area.body, point))?;
        let area = &columns.areas[index];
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
                (point[0] - area.left()) / columns.pitch,
                (point[1] - area.top() + scrolled) / columns.pitch,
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
        let row = self.views[index].scroll.get() + ((point[1] - area.top()) / ROW_HEIGHT) as usize;
        Some(Hit {
            list: index,
            row: self.visible(index, &columns).contains(&row).then_some(row),
            at: None,
            slot: None,
        })
    }

    /// The list and row index under `point`, if any.
    pub(crate) fn row_at(&self, point: [f32; 2], size: [f32; 2]) -> Option<(ListId, usize)> {
        let hit = self.hit(point, size)?;
        Some((self.data.lists[hit.list].id, hit.row?))
    }

    /// The rectangles of every list's title and visible rows, list by list; a grid's visible band
    /// stands for its rows.
    pub(crate) fn visible_rows(&self, size: [f32; 2]) -> Vec<Rect> {
        self.settle_all(size);
        let columns = self.columns(size);
        let count = self.data.lists.len();
        let mut rects = Vec::new();
        for index in 0..count {
            if columns.covered[index] {
                continue;
            }
            let area = &columns.areas[index];
            let left = area.left();
            rects.push(area.title);
            if self.data.lists[index].layout.is_grid() {
                rects.push(self.grid_band(index, &columns));
                continue;
            }
            if self.data.lists[index].layout.is_slots() {
                rects.push(self.slots_band(index, &columns));
                continue;
            }
            let scroll = self.views[index].scroll.get();
            for row in self.visible(index, &columns) {
                let top = area.top() + ROW_HEIGHT * (row - scroll) as f32;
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
