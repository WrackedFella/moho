//! Main color pass rendering operations.
//!
//! This module handles rendering the main color pass with skybox and scene geometry.

use crate::render_ops::planar_pass_ops::{SceneDraws, ShadingPipelines};
use crate::resources::RetainedSets;
use crate::types::{DrawPass, GpuInstance, MeshEntry, RetainedDraw, Shading, retained_due};
use wgpu::{BindGroup, CommandEncoder, TextureView};

/// What the pass has bound so far, so a pipeline or texture is set only when a draw differs.
struct Bound {
    shading: Shading,
    texture: Option<u32>,
}

impl Bound {
    /// Set the pipeline of `shading` unless it is the one bound. The looks are bound with the
    /// surface pipeline, whose layout adds them as group 3.
    fn shading(
        &mut self,
        rpass: &mut wgpu::RenderPass<'_>,
        pipelines: &ShadingPipelines,
        draws: &SceneDraws,
        shading: Shading,
    ) {
        if self.shading == shading {
            return;
        }
        rpass.set_pipeline(pipelines.get(shading));
        if shading == Shading::SurfaceLook {
            rpass.set_bind_group(3, draws.look_bind_group, &[]);
        }
        self.shading = shading;
    }
}

/// Render a planar scene pass: `draws` into the single colour target `colour` (cleared to
/// black), depth-tested against `depth_view` (cleared to the reversed-Z far value), with
/// the skybox first and then every pending draw in the main pass.
pub(crate) fn render_planar_pass(
    encoder: &mut CommandEncoder,
    colour: &TextureView,
    depth_view: &TextureView,
    pipelines: &ShadingPipelines,
    camera_bind_group: &BindGroup,
    draws: &SceneDraws,
) {
    record_scene_pass(
        encoder,
        &[cleared(colour, wgpu::Color::BLACK)],
        depth_view,
        pipelines,
        camera_bind_group,
        draws,
        DrawPass::PlanarReflection,
    );
}

/// Render the main pass: `draws` into the HDR colour and the two surface attachments
/// (`[hdr, surface_a, surface_b]`; the surfaces are cleared to 0, which marks a pixel that
/// does not reflect), depth-tested against `depth_view`.
pub(crate) fn render_main_pass_with_surfaces(
    encoder: &mut CommandEncoder,
    [hdr, surface_a, surface_b]: [&TextureView; 3],
    depth_view: &TextureView,
    pipelines: &ShadingPipelines,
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
        pipelines,
        camera_bind_group,
        draws,
        DrawPass::Main,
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
    pipelines: &ShadingPipelines,
    camera_bind_group: &BindGroup,
    draws: &SceneDraws,
    pass: DrawPass,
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
    rpass.set_pipeline(&pipelines.material);
    rpass.set_bind_group(0, camera_bind_group, &[]);
    rpass.set_bind_group(1, &draws.shadow.csm_shadow_bind_group, &[]);

    // Iterate draws and issue draw calls
    let mut bound = Bound {
        shading: Shading::Material,
        texture: None,
    };
    let mut recorded_retained = 0;
    for (i, (key, insts)) in draws.pending_draws.iter().enumerate() {
        let due = retained_due(draws.retained, recorded_retained, i);
        record_retained_run(
            &mut rpass,
            pass,
            (pipelines, draws),
            &draws.retained[recorded_retained..due],
            &mut bound,
        );
        recorded_retained = due;
        if !key.passes.drawn_in(pass) {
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
            bound.shading(&mut rpass, pipelines, draws, key.shading);
            if bound.texture != Some(key.texture) {
                rpass.set_bind_group(2, draws.textures.bind_group(key.texture), &[]);
                bound.texture = Some(key.texture);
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

    record_retained_run(
        &mut rpass,
        pass,
        (pipelines, draws),
        &draws.retained[recorded_retained..],
        &mut bound,
    );
}

/// Record `run` of retained draws with the material pipeline and the white texture bound,
/// noting both in `bound`; nothing when `pass` draws no retained sets or `run` is empty.
fn record_retained_run(
    rpass: &mut wgpu::RenderPass<'_>,
    pass: DrawPass,
    (pipelines, draws): (&ShadingPipelines, &SceneDraws),
    run: &[RetainedDraw],
    bound: &mut Bound,
) {
    if !pass.draws_retained_sets() || run.is_empty() {
        return;
    }
    bound.shading(rpass, pipelines, draws, Shading::Material);
    if bound.texture != Some(crate::textures::WHITE_TEXTURE) {
        rpass.set_bind_group(
            2,
            draws.textures.bind_group(crate::textures::WHITE_TEXTURE),
            &[],
        );
        bound.texture = Some(crate::textures::WHITE_TEXTURE);
    }
    record_retained_draws(rpass, pass, run, draws.retained_sets, draws.mesh_table);
}

/// Record `retained` into `rpass` when `pass` draws retained sets; nothing otherwise. Each
/// draw reads its mesh's own vertices and its set's buffer; a mesh or set freed since it
/// was queued is skipped.
pub(crate) fn record_retained_draws(
    rpass: &mut wgpu::RenderPass<'_>,
    pass: DrawPass,
    retained: &[RetainedDraw],
    sets: &RetainedSets,
    mesh_table: &[Option<MeshEntry>],
) {
    if !pass.draws_retained_sets() {
        return;
    }
    for draw in retained {
        let Some(Some(mesh)) = mesh_table.get(draw.mesh as usize) else {
            continue;
        };
        let Some(set) = sets.get(draw.set) else {
            continue;
        };
        rpass.set_vertex_buffer(0, mesh.buffer.slice(..));
        rpass.set_vertex_buffer(1, set.buffer.slice(..));
        if let Some(index_buffer) = &mesh.index_buffer {
            rpass.set_index_buffer(index_buffer.slice(..), wgpu::IndexFormat::Uint32);
            rpass.draw_indexed(0..mesh.index_count, 0, draw.range.clone());
        } else {
            rpass.draw(0..mesh.vertex_count, draw.range.clone());
        }
    }
}
