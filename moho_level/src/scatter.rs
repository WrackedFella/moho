//! Scatter: small repeated pieces placed over level surfaces from rules the game supplies.

use glam::{Affine3A, Vec3};
use moho_render_api::WorldMesh;
use serde::Deserialize;
use thiserror::Error;

/// The most pieces per m² a rule may ask for.
pub const MAX_DENSITY: f32 = 100.0;

/// Side of a placement cell on the ground plane, in metres.
pub const SCATTER_CELL_METRES: f32 = 16.0;

/// What a scatter piece does to the sim; only `None` is placed at run time.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Interaction {
    #[default]
    None,
    Solid,
    Soft,
    Loose,
}

/// One piece a rule places.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScatterPiece {
    pub model: String,
}

/// Why a rule was refused.
#[derive(Debug, Error, PartialEq)]
#[non_exhaustive]
pub enum ScatterRuleError {
    #[error("density {0} must be finite and in (0, 100]")]
    BadDensity(f32),
    #[error("a rule needs exactly one piece, found {0}")]
    PieceCount(usize),
}

#[derive(Deserialize)]
struct RawRule {
    material: String,
    density: f32,
    pieces: Vec<ScatterPiece>,
    #[serde(default)]
    interaction: Interaction,
}

/// A scatter rule: which material, how dense, which piece.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(try_from = "RawRule")]
pub struct ScatterRule {
    material: String,
    density: f32,
    pieces: Vec<ScatterPiece>,
    interaction: Interaction,
}

impl TryFrom<RawRule> for ScatterRule {
    type Error = ScatterRuleError;

    fn try_from(_raw: RawRule) -> Result<Self, Self::Error> {
        todo!()
    }
}

impl ScatterRule {
    pub fn material(&self) -> &str {
        todo!()
    }

    pub fn density(&self) -> f32 {
        todo!()
    }

    pub fn pieces(&self) -> &[ScatterPiece] {
        todo!()
    }

    pub fn interaction(&self) -> Interaction {
        todo!()
    }
}

/// A cell of the ground grid: `floor(x / 16)`, `floor(z / 16)`.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CellCoord {
    pub x: i32,
    pub z: i32,
}

/// A level surface scatter can land on.
pub struct ScatterSurface<'a> {
    pub key: u32,
    pub mesh: &'a WorldMesh,
    pub material: &'a str,
}

/// One placed piece.
#[derive(Copy, Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ScatterInstance {
    pub position: Vec3,
    pub yaw: f32,
    pub scale: f32,
    pub rank: f32,
}

impl ScatterInstance {
    pub fn transform(&self) -> Affine3A {
        todo!()
    }
}

/// Every instance of one piece of one rule.
#[derive(Clone, Debug, PartialEq)]
pub struct PieceSet {
    pub rule: String,
    pub piece: usize,
    pub instances: Vec<ScatterInstance>,
}

/// Rules and surfaces indexed by cell; places pieces per cell.
///
/// Placed pieces are presentation, never saved: neither [`PieceSet`] nor
/// [`ScatterInstance`] implements `Serialize`.
///
/// ```
/// fn needs_serialize<T: serde::Serialize>() {}
/// needs_serialize::<String>();
/// let _ = std::any::type_name::<moho_level::PieceSet>();
/// let _ = std::any::type_name::<moho_level::ScatterInstance>();
/// ```
///
/// ```compile_fail
/// fn needs_serialize<T: serde::Serialize>() {}
/// needs_serialize::<moho_level::PieceSet>();
/// ```
///
/// ```compile_fail
/// fn needs_serialize<T: serde::Serialize>() {}
/// needs_serialize::<moho_level::ScatterInstance>();
/// ```
pub struct ScatterField {
    _private: (),
}

impl ScatterField {
    pub fn new<'a>(
        _surfaces: impl IntoIterator<Item = ScatterSurface<'a>>,
        _rules: impl IntoIterator<Item = (&'a str, &'a ScatterRule)>,
        _seed: u64,
        _density_scale: f32,
    ) -> Self {
        todo!()
    }

    pub fn cells(&self) -> impl Iterator<Item = CellCoord> + '_ {
        std::iter::empty()
    }

    pub fn cell_bounds(&self, _cell: CellCoord) -> Option<(Vec3, Vec3)> {
        todo!()
    }

    pub fn place_cell(&self, _cell: CellCoord) -> Vec<PieceSet> {
        todo!()
    }

    pub fn place_all(&self) -> Vec<PieceSet> {
        todo!()
    }

    pub fn skipped_rules(&self) -> impl Iterator<Item = &str> + '_ {
        std::iter::empty()
    }
}

#[cfg(test)]
mod tests;
