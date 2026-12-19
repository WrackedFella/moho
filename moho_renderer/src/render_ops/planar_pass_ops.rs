//! Planar reflection passes: the main pass's scene drawn again from each mirrored camera.

use crate::shadow::ShadowSystem;
use crate::textures::TextureTable;
use crate::types::{DrawKey, GpuInstance, MeshEntry};
use wgpu::{BindGroup, Buffer, CommandEncoder, RenderPipeline, TextureView};

/// What every planar pass draws, as the main pass draws it: the skybox, then this frame's
/// pending draws lit with this frame's shadow maps.
pub(crate) struct SceneDraws<'a> {
    pub skybox_pipeline: &'a RenderPipeline,
    pub skybox_vertex_buffer: &'a Buffer,
    pub skybox_vertex_count: u32,
    pub shadow: &'a ShadowSystem,
    pub instance_buffer: &'a Buffer,
    pub pending_draws: &'a [(DrawKey, Vec<GpuInstance>)],
    pub textures: &'a TextureTable,
    pub mesh_table: &'a [Option<MeshEntry>],
    pub offsets: &'a [usize],
    pub arena: Option<&'a Buffer>,
}

/// One planar pass's targets and camera.
pub(crate) struct PlanarTarget<'a> {
    pub colour: &'a TextureView,
    pub depth: &'a TextureView,
    pub camera_bind_group: &'a BindGroup,
}

/// Record one pass per target, clearing its colour and depth and drawing `draws` with
/// `mirrored_pipeline` (the main pipeline with clockwise front faces).
pub(crate) fn render_planar_passes<'a>(
    encoder: &mut CommandEncoder,
    targets: impl Iterator<Item = PlanarTarget<'a>>,
    mirrored_pipeline: &RenderPipeline,
    draws: &SceneDraws,
) {
    for target in targets {
        crate::render_ops::main_pass_ops::render_main_pass(
            encoder,
            target.colour,
            target.depth,
            draws.skybox_pipeline,
            draws.skybox_vertex_buffer,
            draws.skybox_vertex_count,
            mirrored_pipeline,
            target.camera_bind_group,
            draws.shadow,
            draws.instance_buffer,
            draws.pending_draws,
            draws.textures,
            draws.mesh_table,
            draws.offsets,
            draws.arena,
        );
    }
}
