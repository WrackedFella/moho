//! Detail by projected size: how a narrower field of view stretches the distances at which
//! detail is chosen, so a scope shows pieces farther at about the same cost.

use crate::scatter::FadeBand;

/// How much a view of vertical field of view `fov` magnifies one of `reference_fov`:
/// `tan(reference_fov / 2) / tan(fov / 2)`, never below 1 (a wider view is not shrunk).
pub fn zoom(reference_fov: f32, fov: f32) -> f32 {
    // `f32::max` returns 1 for a NaN ratio, so a degenerate field of view is no zoom.
    ((reference_fov / 2.0).tan() / (fov / 2.0).tan()).max(1.0)
}

/// `distance_band` with both ends multiplied by `zoom`. A zoom that would leave the band
/// invalid (not finite and positive, or overflowing) returns `distance_band` unchanged.
pub fn reach(distance_band: FadeBand, zoom: f32) -> FadeBand {
    FadeBand::new(distance_band.start() * zoom, distance_band.end() * zoom).unwrap_or(distance_band)
}

#[cfg(test)]
mod tests;
