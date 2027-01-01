//! The one list of the numbers the game gives `GameRole`, so two roles never share one. A new
//! role takes the next free number here.
//!
//! The shell draws a role in the text colour until the game sets it on the palette; the
//! inventory screen sets these at open, from the HUD's load colours.

use moho_ui_shell::{GameRole, PaintRole};

/// The weight bar's fill while the load slows the player or stops the sprint (0).
pub const LOAD_YELLOW: PaintRole = PaintRole::Game(GameRole(0));
/// The weight bar's fill while the player cannot move (1).
pub const LOAD_RED: PaintRole = PaintRole::Game(GameRole(1));
