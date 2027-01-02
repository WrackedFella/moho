//! The inventory screen's data: the lists the shell draws, built from what the sim holds. The
//! screen only shows and asks; the sim owns the items and applies every move.

use moho_ui_shell::ListId;

mod bar;
mod commands;
pub mod game_roles;
mod gear;
mod header;
mod loot;
mod names;
#[cfg(test)]
mod occupant_tests;
#[cfg(test)]
mod quick_move_tests;
mod rows;
#[cfg(test)]
mod test_fixtures;
#[cfg(test)]
mod tests;

pub use bar::{default_action, key_bar_entries};
pub use commands::{
    ItemAction, drop_command, equip_command, hand_reload_command, load_command, place_of,
    put_in_slot_command, quick_move_command, source_of,
};
pub use gear::{gear_lists, gear_lists_in_hand, gear_lists_loading, remove_load_actions};
pub use header::{LoadHeader, load_header, with_weights};
pub use loot::loot_lists;
pub(crate) use names::label_of;
pub use rows::occupant_at;

/// Cells across the inventory and a container on every screen.
pub(crate) const GRID_WIDTH: u16 = 8;

/// The worn rig and backpack; nothing in it moves.
pub const EQUIPMENT: ListId = ListId(0);
/// The magazines in the rig's slots.
pub const MAGAZINE_SLOTS: ListId = ListId(1);
/// Everything carried that is not held, worn or in a slot.
pub const INVENTORY: ListId = ListId(2);
/// The body being looted.
pub const BODY: ListId = ListId(3);
/// The weapons worn in the primary, secondary and sidearm slots, the held one marked; a
/// magazine dropped on any row reloads the held weapon.
pub const WEAPONS: ListId = ListId(4);
/// Alias of [`WEAPONS`] for tests.
#[cfg(test)]
pub const HANDS: ListId = WEAPONS;

/// The status line for a move onto the hands of anything but a magazine that fits the weapon in hand.
pub const NOT_A_MAGAZINE_FOR_THIS_WEAPON: &str = "Not a magazine for this weapon";
/// The status line for a pick on a row that is not a magazine.
pub const PICK_A_MAGAZINE: &str = "Pick a magazine";
/// The status line for a Put in a slot with no free slot of the magazine's kind, and for an
/// Equip with no free slot of the weapon's kind.
pub const NO_FREE_SLOT: &str = "No free slot";
/// The status line for an Equip on a row that is not a weapon.
pub const PICK_A_WEAPON: &str = "Pick a weapon";
/// The status line when a pick on the body list is made after the body moved out of reach.
pub const OUT_OF_REACH: &str = "Body out of reach";
