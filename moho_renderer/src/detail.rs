//! Detail by projected size: how a narrower field of view stretches the distances at which
//! detail is chosen, so a scope shows pieces farther at about the same cost.

use crate::scatter::FadeBand;

/// How much a view of vertical field of view `fov` magnifies one of `reference_fov`:
/// `tan(reference_fov / 2) / tan(fov / 2)`, never below 1 (a wider view is not shrunk).
pub fn zoom(reference_fov: f32, fov: f32) -> f32 {
    let _ = (reference_fov, fov);
    todo!("zoom factor")
}

/// `distance_band` with both ends multiplied by `zoom`.
pub fn reach(distance_band: FadeBand, zoom: f32) -> FadeBand {
    let _ = (distance_band, zoom);
    todo!("scale the band")
}

#[cfg(test)]
mod tests;
