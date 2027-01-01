//! The shipped timings and reaches of the HUD strips, magazine checks, ammo-box loading and body
//! reach.

/// Ticks the rig strip stays up after a reload or switch.
pub const STRIP_FADE_TICKS: u32 = 180;

/// Ticks a magazine check's reading stays up: 2 s.
pub const CHECK_SHOW_TICKS: u32 = 120;

/// Ticks one round takes to load from an ammo box: 0.75 s.
pub const LOAD_TICKS: u32 = 45;

/// How far from the eye a body can be searched, in metres, measured to the nearest point of the
/// lines the body lies along (to its floor point when it has no shape). The eye stands 1.63 m over
/// the floor, so this reaches about 1.9 m along it.
pub const SEARCH_REACH: f32 = 2.5;

/// How close to the use ray one of a body's lines must pass for the body to be in view, in metres:
/// the skin is never more than 0.29 m from the nearest line.
pub const BODY_RADIUS: f32 = 0.3;
