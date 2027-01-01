//! Which items of a lists screen are greyed while an action waits for its second item, and the
//! fills that grey them.

use super::paint::fill_in;
use super::{
    ActionTarget, FOCUS_STROKE, FillPaint, ItemList, ListId, OpenLists, Purpose, Rect, RowRef,
    list_by_id, rect_of, row_in_slot,
};

/// The waiting action's source row, by list and index, and the rows it says fit.
struct Waiting<'a, A> {
    source: (ListId, usize),
    fitting: &'a [RowRef<A>],
}

impl<A: PartialEq> Waiting<'_, A> {
    /// Whether row `row` of `list` is not the source and not named as fitting.
    fn greys(&self, list: &ItemList<A>, row: usize) -> bool {
        (list.id, row) != self.source
            && !self
                .fitting
                .iter()
                .any(|name| name.list == list.id && name.item == list.rows[row].item)
    }
}

/// `rect` with `by` points taken off every side.
fn inset(rect: Rect, by: f32) -> Rect {
    rect_of(
        [rect.min[0] + by, rect.min[1] + by],
        [rect.max[0] - by, rect.max[1] - by],
    )
}

impl<A: PartialEq> OpenLists<A> {
    /// The waiting action when it names the rows that fit; looked up on its row in the current
    /// data, so new lists need no step of their own.
    fn waiting(&self) -> Option<Waiting<'_, A>> {
        let held = self.held.as_ref()?;
        let Purpose::Action { action, .. } = &held.purpose else {
            return None;
        };
        let (_, list) = list_by_id(&self.data.lists, held.list)?;
        let row = list.rows.get(held.row)?;
        match &row.actions.iter().find(|a| a.action == *action)?.target {
            ActionTarget::FittingRow(fitting) => Some(Waiting {
                source: (held.list, held.row),
                fitting,
            }),
            ActionTarget::Itself | ActionTarget::AnotherRow => None,
        }
    }

    /// The fills over the items in view that do not fit the waiting action, on a window `size`
    /// points across, list by list. A box's fill stops inside the outline of a focused one. Empty
    /// slots are greyed, empty grid cells are not. Empty while no action waits or it names no
    /// rows that fit.
    pub(crate) fn greyed_paint(&self, size: [f32; 2]) -> Vec<FillPaint> {
        let Some(waiting) = self.waiting() else {
            return Vec::new();
        };
        self.settle_all(size);
        let columns = self.columns(size);
        let mut fills = Vec::new();
        for (index, list) in self.data.lists.iter().enumerate() {
            if columns.covered[index] {
                continue;
            }
            let focused =
                |row: usize| self.rows_have_focus(index) && row == self.views[index].focus;
            let mut boxed = |rect: Rect, band: Rect, focused: bool| {
                let rect = if focused {
                    inset(rect, FOCUS_STROKE)
                } else {
                    rect
                };
                fills.extend(fill_in(rect, band));
            };
            if list.layout.is_slots() {
                let band = self.slots_band(index, &columns);
                for (at, place) in list.layout.slots().enumerate() {
                    let item = row_in_slot(list, place.id);
                    if item.is_none_or(|row| waiting.greys(list, row)) {
                        let rect = self.cell_box(index, &place.cell, &columns);
                        boxed(rect, band, focused(at));
                    }
                }
            } else if list.layout.is_grid() {
                let band = self.grid_band(index, &columns);
                for row in self.grid_rows_in_view(index, band, &columns) {
                    if let Some(cell) = &list.rows[row].cell
                        && waiting.greys(list, row)
                    {
                        let rect = self.cell_box(index, cell, &columns);
                        boxed(rect, band, focused(row));
                    }
                }
            } else {
                for row in self.visible(index, &columns) {
                    if waiting.greys(list, row) {
                        let line = self.item_box(index, row, &columns);
                        boxed(line, line, false);
                    }
                }
            }
        }
        fills
    }
}
