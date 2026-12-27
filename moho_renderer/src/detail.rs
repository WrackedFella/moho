//! Detail by projected size: how a narrower field of view stretches the distances at which
//! detail is chosen, so a scope shows pieces farther at about the same cost.

use crate::scatter::FadeBand;

/// The largest zoom [`zoom`] returns. It bounds the reach, and so the cells walked in a
/// frame, however narrow the field of view.
pub const MAX_ZOOM: f32 = 64.0;

/// How much a view of vertical field of view `fov` magnifies one of `reference_fov`:
/// `tan(reference_fov / 2) / tan(fov / 2)`, never below 1 (a wider view is not shrunk) and
/// never above [`MAX_ZOOM`]. A field of view or reference that is not finite and positive
/// is no zoom (1).
pub fn zoom(reference_fov: f32, fov: f32) -> f32 {
    let valid = |angle: f32| angle.is_finite() && angle > 0.0;
    if !valid(reference_fov) || !valid(fov) {
        return 1.0;
    }
    let ratio = (reference_fov / 2.0).tan() / (fov / 2.0).tan();
    if ratio.is_nan() {
        return 1.0;
    }
    ratio.clamp(1.0, MAX_ZOOM)
}

/// `distance_band` with both ends multiplied by `zoom`. A zoom that would leave the band
/// invalid (not finite and positive, or overflowing) returns `distance_band` unchanged.
pub fn reach(distance_band: FadeBand, zoom: f32) -> FadeBand {
    FadeBand::new(distance_band.start() * zoom, distance_band.end() * zoom).unwrap_or(distance_band)
}

#[cfg(test)]
mod tests;
