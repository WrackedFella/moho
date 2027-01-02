//! Planar reflection passes: the main pass's scene drawn again from each mirrored camera.

use crate::render_ops::main_pass_ops::ScenePipelines;
use crate::resources::RetainedSets;
use crate::shadow::ShadowSystem;
use crate::textures::TextureTable;
use crate::types::{DrawKey, GpuInstance, MeshEntry, RetainedDraw};
use wgpu::{BindGroup, Buffer, CommandEncoder, RenderPipeline, TextureView};

/// What every planar pass draws, as the main pass draws it: the skybox, then this frame's
/// pending draws lit with this frame's shadow maps. The shadow passes read their draws from
/// it too. The retained draws are recorded only in a pass that draws retained sets
/// ([`crate::types::DrawPass::draws_retained_sets`]).
pub(crate) struct SceneDraws<'a> {
    pub skybox_pipeline: &'a RenderPipeline,
    pub skybox_vertex_buffer: &'a Buffer,
    pub skybox_vertex_count: u32,
    pub shadow: &'a ShadowSystem,
    pub instance_buffer: &'a Buffer,
    pub pending_draws: &'a [(DrawKey, Vec<GpuInstance>)],
    pub textures: &'a TextureTable,
    pub looks: &'a BindGroup,
    pub mesh_table: &'a [Option<MeshEntry>],
    pub offsets: &'a [usize],
    pub arena: Option<&'a Buffer>,
    pub retained: &'a [RetainedDraw],
    pub retained_sets: &'a RetainedSets,
}

/// One planar pass's targets and camera.
pub(crate) struct PlanarTarget<'a> {
    pub colour: &'a TextureView,
    pub depth: &'a TextureView,
    pub camera_bind_group: &'a BindGroup,
}

/// Record one pass per target, clearing its colour and depth and drawing `draws` with
/// `mirrored` (the main pass's pipelines with clockwise front faces).
pub(crate) fn render_planar_passes<'a>(
    encoder: &mut CommandEncoder,
    targets: impl Iterator<Item = PlanarTarget<'a>>,
    mirrored: ScenePipelines,
    draws: &SceneDraws,
) {
    for target in targets {
        crate::render_ops::main_pass_ops::render_planar_pass(
            encoder,
            target.colour,
            target.depth,
            mirrored,
            target.camera_bind_group,
            draws,
        );
    }
}
