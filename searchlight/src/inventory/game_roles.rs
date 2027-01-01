//! The numbers the inventory screens give `GameRole`: one list, so two roles never share one.

use moho_ui_shell::{GameRole, PaintRole};

/// The weight bar's fill while the load slows the player or stops the sprint.
pub const LOAD_YELLOW: PaintRole = PaintRole::Game(GameRole(0));
/// The weight bar's fill while the player cannot move.
pub const LOAD_RED: PaintRole = PaintRole::Game(GameRole(1));
