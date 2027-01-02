//! The renderer's form of a set of surface looks: the rows the shader reads and the
//! texture array layers.

use bytemuck::{Pod, Zeroable};
use moho_render_api::{Rgba8Image, SurfaceLooks};
use std::sync::Arc;

/// Bit position of a look's index in an instance's `object_type`.
pub(crate) const LOOK_SHIFT: u32 = 16;

/// The `layer` of a look without a texture.
pub(crate) const NO_LAYER: u32 = u32::MAX;

/// One look as the fragment shader's `SurfaceLook` reads it.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub(crate) struct LookRow {
    colour: [f32; 3],
    layer: u32,
    per_metre: f32,
    padding: [f32; 3],
}

/// A row for each look, in name order.
pub(crate) fn rows(looks: &SurfaceLooks) -> Vec<LookRow> {
    let _ = looks;
    todo!("surface_looks::rows")
}

/// The textures of the looks that have one, in layer order.
pub(crate) fn layers(looks: &SurfaceLooks) -> Vec<Arc<Rgba8Image>> {
    let _ = looks;
    todo!("surface_looks::layers")
}

/// `object_type` with the look index carried in its bits from [`LOOK_SHIFT`] up.
pub(crate) fn object_type_with_look(object_type: u32, look: u32) -> u32 {
    let _ = (object_type, look);
    todo!("surface_looks::object_type_with_look")
}

#[cfg(test)]
mod tests;
