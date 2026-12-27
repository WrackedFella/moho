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

/// How far a size must pass a switch, as a fraction of the switch, before the level changes.
pub const MARGIN: f32 = 0.15;

/// Height on screen as a fraction of the viewport: `2r / (2 d tan(fov/2))`. Narrower FOV,
/// bigger size.
///
/// A distance that is not above 0, or a field of view that is not in (0, π), gives
/// [`f32::INFINITY`]: the copy is at the camera or the view is degenerate, so it draws at the
/// finest level instead of picking a coarse one from a NaN or negative size.
pub fn projected_size(radius: f32, distance: f32, vertical_fov: f32) -> f32 {
    let valid_distance = distance > 0.0;
    let valid_fov = vertical_fov > 0.0 && vertical_fov < std::f32::consts::PI;
    if !valid_distance || !valid_fov {
        return f32::INFINITY;
    }
    2.0 * radius / (2.0 * distance * (vertical_fov / 2.0).tan())
}

/// The level for `size`, kept at `previous` unless `size` leaves the switch by more than
/// [`MARGIN`] either side. `switches[i]` is the size below which level `i + 1` replaces
/// level `i`, so a model of `n` levels has `n - 1` descending switches; a loaded model's are
/// `model.detail_levels().iter().filter_map(|level| level.switch_size)` (level 0 has none),
/// collected into a slice. Without `previous`,
/// a size exactly at a switch is the finer level. A `previous` past the coarsest level is
/// the coarsest. A NaN `size` is level 0, the finest.
pub fn pick_level(size: f32, switches: &[f32], previous: Option<usize>) -> usize {
    if size.is_nan() {
        return 0;
    }
    let Some(previous) = previous else {
        return switches.iter().filter(|&&switch| size < switch).count();
    };
    let level = previous.min(switches.len());
    let coarser = switches[level..]
        .iter()
        .take_while(|&&switch| size < switch * (1.0 - MARGIN))
        .count();
    let level = level + coarser;
    let finer = switches[..level]
        .iter()
        .rev()
        .take_while(|&&switch| size > switch * (1.0 + MARGIN))
        .count();
    level - finer
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod pick_tests;
