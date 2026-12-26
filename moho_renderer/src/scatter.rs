//! Scatter on screen: retained per-cell instance sets, chosen and culled each frame.

use std::sync::Arc;

use glam::Affine3A;
use moho_level::ScatterField;
use moho_render_api::WorldMeshId;

mod cull;

/// One (rule, piece) of the field as the game draws it.
#[derive(Clone, Debug)]
pub struct ScatterPieceDraw {
    pub rule: String,
    pub piece: usize,
    /// The game's movable meshes with their node transform and material.
    pub parts: Vec<(WorldMeshId, Affine3A, u32)>,
    /// Piece bound in metres; grows cell boxes for culling.
    pub radius: f32,
}

/// The distance band, in metres, over which scatter dissolves: opaque below `start`, gone
/// at `end`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FadeBand {
    start: f32,
    end: f32,
}

/// Why a [`FadeBand`] was refused.
#[derive(Debug, thiserror::Error, PartialEq)]
#[non_exhaustive]
pub enum FadeBandError {
    /// The ends are not finite, or `0 <= start < end` does not hold.
    #[error("fade band {start}..{end} must be finite with 0 <= start < end")]
    Invalid { start: f32, end: f32 },
}

impl FadeBand {
    /// A band from `start` to `end`; both finite with `0 <= start < end`.
    pub fn new(start: f32, end: f32) -> Result<Self, FadeBandError> {
        let _ = (start, end);
        todo!("validate the band")
    }

    pub fn start(&self) -> f32 {
        self.start
    }

    pub fn end(&self) -> f32 {
        self.end
    }
}

/// Scatter cells built from a field, drawn through retained instance sets.
#[derive(Default)]
pub struct ScatterLayer {}

impl std::fmt::Debug for ScatterLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScatterLayer").finish_non_exhaustive()
    }
}

impl ScatterLayer {
    /// Replace the field and its pieces; sets built from the old field are freed on the
    /// next frame.
    pub fn set_field(&mut self, field: Arc<ScatterField>, pieces: Vec<ScatterPieceDraw>) {
        let _ = (field, pieces);
        todo!("set the field")
    }

    /// Remove the field; every built set is freed on the next frame.
    pub fn clear(&mut self) {
        todo!("clear the field")
    }

    /// Set the fade band at the reference zoom; 40 to 60 m by default.
    pub fn set_fade(&mut self, band: FadeBand) {
        let _ = band;
        todo!("set the band")
    }

    /// Draw scatter (the default) or not.
    pub fn set_enabled(&mut self, on: bool) {
        let _ = on;
        todo!("enable")
    }

    /// The game's unzoomed vertical field of view, in radians.
    pub fn set_reference_fov(&mut self, vertical_fov: f32) {
        let _ = vertical_fov;
        todo!("set the reference fov")
    }
}

#[cfg(test)]
mod tests;
