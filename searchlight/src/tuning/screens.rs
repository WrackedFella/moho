//! The shipped timings and reaches of the HUD strips, magazine checks, ammo-box loading and body
//! searches.

/// Ticks the rig strip stays up after a reload or switch.
pub const STRIP_FADE_TICKS: u32 = 180;

/// Ticks a magazine check's reading stays up: 2 s.
pub const CHECK_SHOW_TICKS: u32 = 120;

/// Ticks one round takes to load from an ammo box: 0.75 s.
pub const LOAD_TICKS: u32 = 45;

/// Ticks a search of a dead enemy takes: 1.5 s.
pub const SEARCH_TICKS: u32 = 90;

/// How far from the eye a body can be searched, in metres: the eye stands 1.63 m over the floor
/// point a body lies at, so this reaches about 1.9 m along the floor.
pub const SEARCH_REACH: f32 = 2.5;

/// How close to the use ray a body's point must pass for the body to be in view, in metres.
pub const BODY_RADIUS: f32 = 0.8;
