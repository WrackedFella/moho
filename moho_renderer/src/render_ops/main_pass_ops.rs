//! Main color pass rendering operations.
//!
//! This module handles rendering the main color pass with skybox and scene geometry.

use crate::render_ops::planar_pass_ops::SceneDraws;
use crate::shadow::ShadowSystem;
use crate::textures::TextureTable;
use crate::types::{DrawKey, GpuInstance, MeshEntry};
use wgpu::{BindGroup, Buffer, CommandEncoder, RenderPipeline, TextureView};

/// Render a scene pass into the single colour target `hdr_view`, as the planar passes do.
///
/// This creates a single render pass that:
/// 1. Clears color to black and depth to the reversed-Z far value
/// 2. Renders the skybox at maximum depth (behind everything)
/// 3. Renders all pending mesh instances with shadow mapping
///
/// # Arguments
/// * `encoder` - Command encoder for recording the render pass
/// * `hdr_view` - HDR target view to render into
/// * `depth_view` - Depth texture view for depth testing
/// * `skybox_pipeline` - Pipeline for rendering skybox
/// * `skybox_vertex_buffer` - Vertex buffer containing skybox geometry
/// * `skybox_vertex_count` - Number of skybox vertices to draw
/// * `main_pipeline` - Main rendering pipeline
/// * `camera_bind_group` - Bind group 0 (camera uniforms)
/// * `shadow_system` - Shadow system for bind group 1 (shadows)
/// * `instance_buffer` - Instance buffer containing all instance data
/// * `pending_draws` - List of (draw key, instances) to render; the key's texture is
///   bound as group 2, set again only when it differs from the previous draw's
/// * `textures` - Table the texture handles index
/// * `mesh_table` - Table of registered meshes
/// * `offsets` - Instance offsets into instance buffer for each draw
/// * `arena` - Frame vertex arena that skinned draws read their vertices from
#[allow(clippy::too_many_arguments)] // Render operations naturally have many parameters
pub fn render_main_pass(
    encoder: &mut CommandEncoder,
    hdr_view: &TextureView,
    depth_view: &TextureView,
    skybox_pipeline: &RenderPipeline,
    skybox_vertex_buffer: &Buffer,
    skybox_vertex_count: u32,
    main_pipeline: &RenderPipeline,
    camera_bind_group: &BindGroup,
    shadow_system: &ShadowSystem,
    instance_buffer: &Buffer,
    pending_draws: &[(DrawKey, Vec<GpuInstance>)],
    textures: &TextureTable,
    mesh_table: &[Option<MeshEntry>],
    offsets: &[usize],
    arena: Option<&Buffer>,
) {
    record_scene_pass(
        encoder,
        &[cleared(hdr_view, wgpu::Color::BLACK)],
        depth_view,
        main_pipeline,
        camera_bind_group,
        &SceneDraws {
            skybox_pipeline,
            skybox_vertex_buffer,
            skybox_vertex_count,
            shadow: shadow_system,
            instance_buffer,
            pending_draws,
            textures,
            mesh_table,
            offsets,
            arena,
        },
    );
}

/// Render the main pass: `draws` into the HDR colour and the two surface attachments
/// (`[hdr, surface_a, surface_b]`; the surfaces are cleared to 0, which marks a pixel that
/// does not reflect), depth-tested against `depth_view`.
pub(crate) fn render_main_pass_with_surfaces(
    encoder: &mut CommandEncoder,
    [hdr, surface_a, surface_b]: [&TextureView; 3],
    depth_view: &TextureView,
    main_pipeline: &RenderPipeline,
    camera_bind_group: &BindGroup,
    draws: &SceneDraws,
) {
    record_scene_pass(
        encoder,
        &[
            cleared(hdr, wgpu::Color::BLACK),
            cleared(surface_a, wgpu::Color::TRANSPARENT),
            cleared(surface_b, wgpu::Color::TRANSPARENT),
        ],
        depth_view,
        main_pipeline,
        camera_bind_group,
        draws,
    );
}

/// A colour attachment cleared to `colour` and stored.
fn cleared(view: &TextureView, colour: wgpu::Color) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(colour),
            store: wgpu::StoreOp::Store,
        },
        depth_slice: None,
    })
}

fn record_scene_pass(
    encoder: &mut CommandEncoder,
    color_attachments: &[Option<wgpu::RenderPassColorAttachment>],
    depth_view: &TextureView,
    main_pipeline: &RenderPipeline,
    camera_bind_group: &BindGroup,
    draws: &SceneDraws,
) {
    let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("batched-rpass"),
        color_attachments,
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: depth_view,
            depth_ops: Some(wgpu::Operations {
                load: wgpu::LoadOp::Clear(crate::pipeline::DEPTH_CLEAR),
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        occlusion_query_set: None,
        timestamp_writes: None,
        multiview_mask: None,
    });

    // Render skybox first (at maximum depth, behind everything)
    rpass.set_pipeline(draws.skybox_pipeline);
    rpass.set_bind_group(0, camera_bind_group, &[]);
    rpass.set_vertex_buffer(0, draws.skybox_vertex_buffer.slice(..));
    rpass.draw(0..draws.skybox_vertex_count, 0..1);

    // Then render main scene
    rpass.set_pipeline(main_pipeline);
    rpass.set_bind_group(0, camera_bind_group, &[]);
    rpass.set_bind_group(1, &draws.shadow.csm_shadow_bind_group, &[]);

    // Iterate draws and issue draw calls
    let mut bound_texture = None;
    for (i, (key, insts)) in draws.pending_draws.iter().enumerate() {
        if !key.passes.in_main_pass() {
            continue;
        }
        let idx = key.mesh as usize;
        if idx >= draws.mesh_table.len() {
            continue;
        }
        if let Some(me) = &draws.mesh_table[idx] {
            let Some(vertices) = key.vertex_slice(me, draws.arena) else {
                continue;
            };
            if bound_texture != Some(key.texture) {
                rpass.set_bind_group(2, draws.textures.bind_group(key.texture), &[]);
                bound_texture = Some(key.texture);
            }
            rpass.set_vertex_buffer(0, vertices);

            let offset_instances = draws.offsets[i];
            let actual_instance_count = insts.len();

            if actual_instance_count > 0 {
                let offset_bytes =
                    (offset_instances * std::mem::size_of::<GpuInstance>()) as wgpu::BufferAddress;
                let end_bytes = ((offset_instances + actual_instance_count)
                    * std::mem::size_of::<GpuInstance>())
                    as wgpu::BufferAddress;
                rpass.set_vertex_buffer(1, draws.instance_buffer.slice(offset_bytes..end_bytes));

                let instance_count_u32 = actual_instance_count as u32;
                if let Some(idx_buf) = &me.index_buffer {
                    rpass.set_index_buffer(idx_buf.slice(..), wgpu::IndexFormat::Uint32);
                    rpass.draw_indexed(0..me.index_count, 0, 0..instance_count_u32);
                } else {
                    rpass.draw(0..me.vertex_count, 0..instance_count_u32);
                }
            }
        }
    }
}
