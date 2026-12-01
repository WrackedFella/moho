//! Platform-free rules for the FPS line: items, magazine, rifle, loadout, body damage, lean, accuracy,
//! enemy grades, the grade mix of each wave and the groups enemies wake in.

mod accuracy;
mod ballistics;
mod body;
mod carried;
mod firearm;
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

pub use accuracy::{Accuracy, AccuracyTuning, Kick, disc_offset};
pub use ballistics::{
    Ballistics, Flight, FlightBounds, GravityScale, GravityScaleError, MAX_GRAVITY_SCALE,
    MIN_SPEED, RoundStats, STANDARD_GRAVITY, arrival_damage,
};
pub use body::{Body, BodyPart, BodyProfile, HitReport};
pub use carried::{Carried, loadout_items, remains_items};
pub use firearm::{Firearm, FirearmError, Shot};
pub use gait::{Gait, GaitSpeeds};
pub use grade::{Grade, GradeDials, UnknownGrade};
pub use grid::{GridItem, Placed, arrange};
pub use group::{
    CalloutKind, Group, GroupEvent, GroupId, Groups, Known, KnownSource, MemberId, PLAYER_SLOTS,
    PlayerSlot, Wake, WakeTuning, effective_grade, group_sizes,
};
pub use held_body::{HeldBodyTuning, HeldClip, body_pitch, head_spot, held_clip, pin_offset};
pub use inventory::{
    AmmoBox, AmmoBoxError, EquipRefused, HandReloadRefused, Item, MoveRefused, Place, Remains,
    Source, WearRefused,
};
pub use item::{
    BackpackSpec, Caliber, ItemClass, ItemDef, ItemDefError, ItemId, ItemKind, ItemStat, Lifecycle,
    MagazineSpec, MagazineWell, RigSpec, RoundSpec, Size, SlotKind,
};
pub use kit::check_launch;
pub use kit::{Kit, KitDef, KitError, KitItem, KitMagazine, KitWeapon, KitWeapons};
pub use load::{
    LoadState, LoadThresholds, LoadThresholdsError, load, load_contributions, load_state, weigh,
};
pub use loadout::{LoadRefused, LoadStep, Loadout, WeaponSlot, Worn};
pub use magazine::{Magazine, MagazineError, MagazineLevel, MagazineReading};
pub use mix::{GradeMix, GradeMixError, WaveGrades};
pub use muzzle::{Convergence, MuzzleError, MuzzleOffset, aim_point};
pub use posture::{
    BODY_RIGHT, Lean, LeanReach, LeanSide, LeanTuning, PartOffset, PartPose, RoomCorner, Stance,
    StanceIntent, StanceKey, StanceTuning, blended_pose, cap_turn, hands_busy, lean_room,
    leaned_parts, pose, refused,
};
pub use rig::Rig;
pub use stamina::{SprintIntent, Stamina, StaminaTuning};
pub use stats::{
    Contribution, PlayerDef, PlayerDefError, SourceLabel, Stat, UnknownItem, Verb,
    equipment_contributions, explain, resolve,
};
pub use weapon::{FireBehaviour, FirearmDef, VelocityFactor, VelocityFactorError, WeaponSlotKind};
