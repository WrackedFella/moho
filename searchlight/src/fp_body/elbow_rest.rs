//! Where an arm's elbow rests: swung toward a rest direction, stopped by the surface below it.

use glam::Vec3;

/// The radius of the ball dropped to find the surface under an elbow, in metres.
pub(crate) const ELBOW_BALL_RADIUS: f32 = 0.05;

/// The direction of the elbow of an arm from `shoulder` to `wrist`, square to that line, given as
/// a finite, non-zero vector.
///
/// NOT IMPLEMENTED: returns a zero vector.
pub(crate) fn elbow_rest(
    _shoulder: Vec3,
    _wrist: Vec3,
    _upper_len: f32,
    _fore_len: f32,
    _rest_dir: Vec3,
    _surface_height: Option<f32>,
) -> Vec3 {
    Vec3::ZERO
}

/// The height an elbow rests at, from a ball dropped `reach` metres of `max_distance` from height
/// `from_y`; `None` when nothing was below (the full distance) or the ball started against
/// something (0).
///
/// NOT IMPLEMENTED: always `None`.
pub(crate) fn surface_from_reach(_from_y: f32, _reach: f32, _max_distance: f32) -> Option<f32> {
    None
}

/// The surface heights the two elbows rest on, held by the stage and advanced once a frame: a
/// fall is capped at a speed, a rise is followed at once.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ElbowSurfaces {
    held: [Option<f32>; 2],
}

impl ElbowSurfaces {
    /// Takes this frame's `reads`, `[left, right]`, and gives the heights to rest on, a fall
    /// limited to `drop_speed` metres per second over `seconds`.
    ///
    /// NOT IMPLEMENTED: gives `reads` back unchanged.
    pub(crate) fn advance(
        &mut self,
        reads: [Option<f32>; 2],
        _seconds: f32,
        _drop_speed: f32,
    ) -> [Option<f32>; 2] {
        self.held = reads;
        self.held
    }

    /// Forgets the held heights, as when the body stops being prone.
    pub(crate) fn reset(&mut self) {
        self.held = [None; 2];
    }
}
