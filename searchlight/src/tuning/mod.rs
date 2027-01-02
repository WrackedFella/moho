//! The simulation's tuning, with the rifle's numbers taken from its definition.
//!
//! The shipped numbers live by system: `body` (bodies and the player's sheet), `movement`
//! (paces, lean, stances), `screens` (timings and reaches of the HUD and reaches to bodies) and
//! `config` (the builders that assemble a `SimConfig`). A new constant goes in its system's
//! file and is re-exported here.

mod body;
mod config;
mod movement;
mod screens;

#[cfg(test)]
mod config_tests;
pub use body::{
    ElbowRest, LowStance, SHIPPED_BODY, SHIPPED_CARRY, SHIPPED_CHARGE_POSE, SHIPPED_CHEST_SHARE,
    SHIPPED_CONVERGENCE, SHIPPED_CROUCHED_ELBOW_REST, SHIPPED_ELBOW_DROP_SPEED,
    SHIPPED_ELBOW_REFERENCE, SHIPPED_ELBOW_REST, SHIPPED_HELD_BODY, SHIPPED_LOW_READY,
    SHIPPED_LOW_STANCE, SHIPPED_PLAYER, SHIPPED_PRONE_CHARGE_POSE, SHIPPED_PRONE_ELBOW_REST,
    SHIPPED_SPRINT_POSE, SHIPPED_WORK_POSE, SHIPPED_WRIST_BEND, WORK_LOWER_TICKS,
    WORK_RETURN_TICKS, WristBend, charge_pose_for, low_ready_for, low_stance_for,
};
pub use config::{shipped, shipped_with_enemy, shipped_with_gives};
#[cfg(test)]
pub use config::{tuning, with_enemy_kit};
pub use movement::{
    SHIPPED_JOG_SPEED, SHIPPED_LADDER, SHIPPED_LEAN, SHIPPED_SPRINT_SPEED, SHIPPED_STANCE,
    SHIPPED_WALK_SPEED,
};
pub use screens::{BODY_RADIUS, CHECK_SHOW_TICKS, LOAD_TICKS, SEARCH_REACH, STRIP_FADE_TICKS};
