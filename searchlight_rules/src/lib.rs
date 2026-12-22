//! Platform-free rules for the FPS line: items, magazine, rifle, loadout, body damage, lean, accuracy,
//! enemy grades, the grade mix of each wave and the groups enemies wake in.
//!
//! Each rules module is re-exported whole: `pub` inside a module means exported from the crate
//! root, and `pub(crate)` means internal.

mod accuracy;
mod ballistics;
mod body;
mod carried;
mod carry;
mod firearm;
mod fresh;
mod gait;
mod grade;
mod grid;
mod group;
mod held_body;
mod inventory;
mod item;
mod kit;
mod load;
mod loadout;
mod magazine;
mod mix;
mod muzzle;
mod posture;
mod reload;
mod rig;
mod stamina;
mod stats;
#[cfg(test)]
mod test_support;
mod weapon;

/// The crate's whole public surface, for `use searchlight_rules::prelude::*;`.
///
/// It mirrors the crate root, so a type made public there reaches every consumer without an
/// edit to the consumer's imports.
pub mod prelude {
    pub use super::*;
}

pub use accuracy::*;
pub use ballistics::*;
pub use body::*;
pub use carried::*;
pub use carry::*;
pub use firearm::*;
pub use fresh::*;
pub use gait::*;
pub use grade::*;
pub use grid::*;
pub use group::*;
pub use held_body::*;
pub use inventory::*;
pub use item::*;
pub use kit::*;
pub use load::*;
pub use loadout::*;
pub use magazine::*;
pub use mix::*;
pub use muzzle::*;
pub use posture::*;
pub use reload::*;
pub use rig::*;
pub use stamina::*;
pub use stats::*;
pub use weapon::*;
