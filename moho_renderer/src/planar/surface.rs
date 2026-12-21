//! The mirror surface pass: the reflective rectangle drawn over the main pass's colour.

use crate::gpu_types::PlaneSurfaceGpu;
use moho_render_api::ReflectivePlane;

/// What a mirror surface shows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceSource {
    /// The sky along the reflected view vector (quality Off).
    Sky,
    /// The slot's planar reflection texture.
    Planar,
}

/// The uniform the surface shader reads for `plane`: its origin, `right * half_u`,
/// `up * half_v`, and `params.x` set to 0 for [`SurfaceSource::Sky`], 1 for
/// [`SurfaceSource::Planar`].
pub(crate) fn surface_uniform(plane: &ReflectivePlane, source: SurfaceSource) -> PlaneSurfaceGpu {
    let flag = match source {
        SurfaceSource::Sky => 0.0,
        SurfaceSource::Planar => 1.0,
    };
    PlaneSurfaceGpu {
        origin: plane.origin().extend(0.0).to_array(),
        right_half: (plane.right() * plane.half_extents()[0])
            .extend(0.0)
            .to_array(),
        up_half: (plane.up() * plane.half_extents()[1])
            .extend(0.0)
            .to_array(),
        params: [flag, 0.0, 0.0, 0.0],
    }
}

/// Six vertices per surface, built in the vertex shader from its [`PlaneSurfaceGpu`].
const SURFACE_VERTICES: u32 = 6;

/// The pipeline that draws mirror surfaces into the HDR target, depth-tested against and
/// writing the main depth. Group 0 is the main camera bind group; group 1 is one surface's
/// uniform, reflection texture and sampler.
pub(crate) struct SurfacePipeline {
    pipeline: wgpu::RenderPipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

impl SurfacePipeline {
    pub(crate) fn new(device: &wgpu::Device, camera_layout: &wgpu::BindGroupLayout) -> Self {
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mirror-surface-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(
                            std::mem::size_of::<PlaneSurfaceGpu>() as u64,
                        ),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mirror-surface-pipeline-layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mirror-surface-shader"),
            source: wgpu::ShaderSource::Wgsl(
                crate::pipeline::mirror_surface_shader_source().into(),
            ),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mirror-surface-pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: wgpu::PipelineCompilationOptions::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: crate::tone_map::HDR_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..wgpu::PrimitiveState::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: crate::pipeline::DEPTH_FORMAT,
                depth_write_enabled: Some(true),
                depth_compare: Some(crate::pipeline::DEPTH_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        Self {
            pipeline,
            bind_group_layout,
        }
    }

    /// The group-1 bind group of one surface: its `uniform` and the `reflection` it samples.
    pub(crate) fn bind_group(
        &self,
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
        reflection: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mirror-surface-bind-group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(reflection),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// Record one pass over the main pass's colour and depth, drawing one surface per
    /// group-1 bind group in `surfaces`.
    pub(crate) fn render<'a>(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        [hdr, depth]: [&wgpu::TextureView; 2],
        camera_bind_group: &wgpu::BindGroup,
        surfaces: impl Iterator<Item = &'a wgpu::BindGroup>,
    ) {
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("mirror-surface-rpass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: hdr,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, camera_bind_group, &[]);
        for surface in surfaces {
            rpass.set_bind_group(1, surface, &[]);
            rpass.draw(0..SURFACE_VERTICES, 0..1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Vec3;
    use moho_render_api::ReflectiveKind;

    fn plane() -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(3.5, 2.0, 11.74),
            Vec3::NEG_Z,
            Vec3::Y,
            [2.5, 1.5],
        )
        .expect("a valid test plane")
    }

    #[test]
    fn surface_uniform_carries_the_source_flag() {
        let sky = surface_uniform(&plane(), SurfaceSource::Sky);
        let planar = surface_uniform(&plane(), SurfaceSource::Planar);

        assert_eq!(sky.params[0], 0.0);
        assert_eq!(planar.params[0], 1.0);
    }

    #[test]
    fn mirror_surface_shader_validates_and_matches_the_uniform_layout() {
        let source = crate::pipeline::mirror_surface_shader_source();

        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("mirror surface shader: {e:?}"));

        let entry_points: Vec<&str> = module
            .entry_points
            .iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(entry_points, ["vs_main", "fs_main"]);
        let span = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("PlaneSurface"))
            .map(|(_, t)| match &t.inner {
                naga::TypeInner::Struct { span, .. } => *span as usize,
                other => panic!("PlaneSurface is {other:?}"),
            })
            .expect("the shader declares PlaneSurface");
        assert_eq!(span, std::mem::size_of::<PlaneSurfaceGpu>());
    }

    #[test]
    fn surface_uniform_carries_the_scaled_rectangle_axes() {
        let plane = plane();

        let gpu = surface_uniform(&plane, SurfaceSource::Planar);

        let xyz = |v: [f32; 4]| Vec3::new(v[0], v[1], v[2]);
        assert_eq!(xyz(gpu.origin), plane.origin());
        assert_eq!(
            xyz(gpu.right_half),
            plane.up().cross(plane.normal()) * 2.5,
            "right times the first half extent"
        );
        assert_eq!(
            xyz(gpu.up_half),
            plane.up() * 1.5,
            "up times the second half extent"
        );
    }
}
