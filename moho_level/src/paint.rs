//! Painted ground: weight maps a level's materials carry, and the weights at a point.

use std::sync::Arc;

use glam::Vec3;
use moho_render_api::{Rgba8Image, WorldMesh};

/// The most grounds one mesh can name: four per weight map, two maps.
pub const MAX_GROUNDS: usize = 8;

/// What a level mesh's material says about painted ground.
#[derive(Debug, Clone)]
pub enum MeshPaint {
    Unpainted,
    Painted(Arc<GroundPaint>),
    /// Laid out like paint, but the ground list is missing.
    PossiblyLost,
}

/// The ground names and weight maps of one material.
#[derive(Debug)]
pub struct GroundPaint {
    grounds: Vec<String>,
    first: Rgba8Image,
    second: Option<Rgba8Image>,
}

impl GroundPaint {
    /// Paint from decoded maps: `first` holds grounds 1 to 4, `second` grounds 5 to 8.
    pub(crate) fn from_maps(
        grounds: Vec<String>,
        first: Rgba8Image,
        second: Option<Rgba8Image>,
    ) -> Self {
        Self {
            grounds,
            first,
            second,
        }
    }

    pub fn grounds(&self) -> &[String] {
        &self.grounds
    }

    pub fn weights_at(
        &self,
        mesh: &WorldMesh,
        triangle: usize,
        point: Vec3,
    ) -> Option<GroundWeights<'_>> {
        let _ = (&self.first, &self.second, mesh, triangle, point);
        todo!("GroundPaint::weights_at")
    }
}

/// How strongly each named ground is painted at one point; the weights add up to 1.
#[derive(Clone, Copy, Debug)]
pub struct GroundWeights<'a> {
    names: &'a [String],
    weights: [f32; MAX_GROUNDS],
}

impl<'a> GroundWeights<'a> {
    /// The weight of `ground`; `None` when it is not on this mesh's list.
    pub fn weight(&self, ground: &str) -> Option<f32> {
        let _ = (ground, &self.weights);
        todo!("GroundWeights::weight")
    }

    /// The strongest ground, the first listed among equals.
    pub fn strongest(&self) -> &'a str {
        let _ = self.names;
        todo!("GroundWeights::strongest")
    }

    /// Every ground with its weight, in list order.
    pub fn iter(&self) -> impl Iterator<Item = (&'a str, f32)> + use<'a> {
        let _ = self.names;
        std::iter::empty()
    }
}

#[cfg(test)]
mod tests;
