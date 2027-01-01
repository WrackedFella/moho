//! Carrying an item: what the game can ask (pick up, place, put back) through the same paths as
//! the keys, and the way the carried row is named so that `MenuStack` can tell when it changed.

use super::{
    ListId, MenuEvent, OpenLists, Place, Purpose, RowRef, find_row, list_by_id, row_shown,
};

impl<A> OpenLists<A> {
    /// The list and row index of the row carried to move, if any. A waiting action holds a row
    /// too, but nothing is carried then.
    pub(crate) fn carry_key(&self) -> Option<(ListId, usize)> {
        self.held
            .as_ref()
            .filter(|held| matches!(held.purpose, Purpose::Move))
            .map(|held| (held.list, held.row))
    }

    /// Lets go of what is held, as Escape does, and says whether there was anything. A wait for a
    /// second item ends, with its source row focused again.
    pub(crate) fn put_down(&mut self) -> bool {
        if self.held.is_none() {
            return false;
        }
        self.release();
        true
    }
}

impl<A: Clone> OpenLists<A> {
    /// The carried row, named by its item and list.
    pub(crate) fn carried_row(&self) -> Option<RowRef<A>> {
        let (list, row) = self.carry_key()?;
        let (_, found) = list_by_id(&self.data.lists, list)?;
        Some(RowRef {
            item: found.rows.get(row)?.item.clone(),
            list,
        })
    }

    /// What Enter does on the rows: picks up the focused row, places what is held on the focused
    /// list, or picks the second row of a waiting action. The mouse press behind a hold is
    /// forgotten when the hold ends or starts, so the next pointer move does not pick the item up
    /// again.
    pub(super) fn enter_on_rows(&mut self) -> Option<MenuEvent<A>> {
        let was_held = self.held.is_some();
        let grab = self.grab.take();
        let row = self.focus_row(self.focus);
        let at = if !self.holding_to_move() {
            None
        } else if self.focused_grid_extent().is_some() {
            Some(Place::Cell(self.marker.at))
        } else {
            self.focused_slot(self.focus).map(Place::Slot)
        };
        let event = self.press_on(self.focus, row, at, Some(self.marker.aim));
        if was_held && self.held.is_some() {
            self.grab = grab;
        }
        event
    }

    /// Places the carried item, or picks the second row of a waiting action, as Enter does, and
    /// says whether anything was placed or picked. With nothing held, or nowhere to place it,
    /// nothing changes.
    pub(crate) fn place(&mut self) -> (bool, Option<MenuEvent<A>>) {
        if self.held.is_none() {
            return (false, None);
        }
        let event = self.enter_on_rows();
        (self.held.is_none(), event)
    }
}

impl<A: Clone + PartialEq> OpenLists<A> {
    /// Carries the row `on` as Enter on it does: it takes the focus, an open action list closes,
    /// a waiting action or another carry is replaced, and the selection stays. `false`, with the
    /// screen unchanged, when the row is not there or its list does not show it.
    pub(crate) fn pick_up(&mut self, on: &RowRef<A>) -> bool {
        let Some((list, row)) = find_row(&self.data.lists, on) else {
            return false;
        };
        if !row_shown(&self.data.lists[list], &self.data.lists[list].rows[row]) {
            return false;
        }
        self.grab = None;
        self.actions = None;
        self.set_focus(list, row);
        self.hold_to_move(on.list, row);
        true
    }
}
