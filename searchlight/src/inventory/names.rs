//! How rows read: display names looked up from the item definitions.

use searchlight_rules::prelude::*;

/// `text` with its first letter in upper case.
pub(super) fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters
        .next()
        .map(|first| first.to_uppercase().chain(letters).collect())
        .unwrap_or_default()
}

/// The label of a free magazine slot of kind `kind`, such as "Rifle slot · Empty".
fn free_slot_label(kind: &SlotKind) -> String {
    format!("{} slot · Empty", capitalised(kind.as_str()))
}

/// The display name of item `id`, the one name lookup every screen uses.
///
/// # Panics
/// If `lookup` has no definition of `id`: the loader defines every item a screen can show.
pub(crate) fn label_of<'a>(lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>, id: &ItemId) -> String {
    defined(lookup, id).name.clone()
}

/// The definition of item `id`.
///
/// # Panics
/// If `lookup` has no definition of `id`: the loader defines every item a screen can show.
fn defined<'a>(lookup: impl Fn(&ItemId) -> Option<&'a ItemDef>, id: &ItemId) -> &'a ItemDef {
    lookup(id).unwrap_or_else(|| {
        panic!("every item on a screen is defined in the carry config; {id} is not")
    })
}

/// What a row shows, before a name is looked up for it.
pub(super) enum Shown<'a> {
    Item(&'a ItemId),
    /// An ammo box of the round.
    Box(&'a ItemId),
    /// A weapon, by its own item when it has one.
    Weapon(Option<&'a ItemId>),
    FreeSlot(&'a SlotKind),
}

/// How rows read: the item id of the rifle an [`Item::Weapon`] row stands for, and the
/// definitions the display names come from.
pub(super) struct Names<'n, 'd> {
    weapon: &'n ItemId,
    lookup: &'n dyn Fn(&ItemId) -> Option<&'d ItemDef>,
}

impl<'n, 'd> Names<'n, 'd> {
    pub(super) fn new(
        weapon: &'n ItemId,
        lookup: &'n impl Fn(&ItemId) -> Option<&'d ItemDef>,
    ) -> Self {
        Self { weapon, lookup }
    }

    pub(super) fn label(&self, shown: &Shown<'_>) -> String {
        match shown {
            Shown::Item(id) => label_of(self.lookup, id),
            Shown::Box(round) => format!("{} box", label_of(self.lookup, round)),
            // A weapon whose own item has no definition reads as the screen's weapon item.
            Shown::Weapon(item) => match item.filter(|item| (self.lookup)(item).is_some()) {
                Some(own) => label_of(self.lookup, own),
                None => label_of(self.lookup, self.weapon),
            },
            Shown::FreeSlot(kind) => free_slot_label(kind),
        }
    }

    pub(super) fn item(&self, id: &ItemId) -> String {
        self.label(&Shown::Item(id))
    }

    /// What the arrangement reads of `shown`: its definition's size and class, its label as name.
    ///
    /// # Panics
    /// If `shown` is a free slot, which no grid holds, or its item has no definition.
    pub(super) fn grid_item(&self, shown: &Shown<'_>) -> GridItem {
        let id = match shown {
            Shown::Item(id) | Shown::Box(id) => id,
            // A weapon whose own item has no definition is read as the screen's weapon item.
            Shown::Weapon(item) => item
                .filter(|item| (self.lookup)(item).is_some())
                .unwrap_or(self.weapon),
            Shown::FreeSlot(_) => unreachable!("a free slot is never on a grid"),
        };
        let def = defined(self.lookup, id);
        GridItem {
            size: def.size,
            class: def.class,
            name: self.label(shown),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_free_slot_label_capitalises_any_kind_without_panicking() {
        let label = |kind: &str| free_slot_label(&SlotKind::new(kind));

        assert_eq!(label("pistol"), "Pistol slot · Empty");
        assert_eq!(label("écu"), "Écu slot · Empty");
        assert_eq!(label("ß"), "SS slot · Empty");
        assert_eq!(label(""), " slot · Empty");
    }
}
