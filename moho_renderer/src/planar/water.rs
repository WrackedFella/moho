//! Water surfaces: which planes draw as water this frame, what each one's uniform carries
//! and whether the scene copy they read is needed.

use super::FrameView;
use super::select::{MAX_PLANAR_PASSES, visible_planes};
use crate::gpu_types::WaterSurfaceGpu;
use glam::{Mat4, Vec3};
use moho_render_api::{ReflectiveKind, ReflectivePlane, WaterLook};

/// One water plane to draw this frame and where its reflection comes from.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) struct WaterDraw {
    /// Index into the frame's planes.
    pub plane: usize,
    /// The planar pass slot that shows this plane's reflection; `None` draws the sky.
    pub slot: Option<usize>,
}

/// The water planes to draw, in plane order: every water plane the camera is in front of
/// and that is not wholly outside the view, whatever the mirror quality. `planar` is the
/// plane indices that got a planar pass, in slot order.
pub(crate) fn water_draws(
    planes: &[ReflectivePlane],
    eye: Vec3,
    view_proj: Mat4,
    planar: &[usize],
) -> Vec<WaterDraw> {
    visible_planes(planes, eye, view_proj)
        .filter(|(_, plane)| matches!(plane.kind(), ReflectiveKind::Water(_)))
        .map(|(plane, _)| WaterDraw {
            plane,
            slot: planar.iter().position(|&selected| selected == plane),
        })
        .collect()
}

/// Whether the HDR colour and depth copies the water pass reads must be made this frame.
pub(crate) fn needs_scene_copy(draws: &[WaterDraw]) -> bool {
    !draws.is_empty()
}

/// The uniform the water shader reads for `plane` drawn with `look` at ripple `clock`
/// seconds, reflecting planar slot `slot` or the sky when `None`.
pub(crate) fn surface_uniform(
    plane: &ReflectivePlane,
    look: &WaterLook,
    clock: f32,
    slot: Option<usize>,
) -> WaterSurfaceGpu {
    let xyz_w = |v: Vec3, w: f32| v.extend(w).to_array();
    WaterSurfaceGpu {
        origin_clock: xyz_w(plane.origin(), clock),
        right_half: xyz_w(plane.right() * plane.half_extents()[0], 0.0),
        up_half: xyz_w(plane.up() * plane.half_extents()[1], 0.0),
        normal_slot: xyz_w(plane.normal(), slot.map_or(-1.0, |slot| slot as f32)),
        shallow_clarity: xyz_w(Vec3::from(look.shallow), look.clarity),
        deep_shore: xyz_w(Vec3::from(look.deep), look.shore_fade),
        ripple: [
            look.ripple_strength,
            look.ripple_scale,
            look.ripple_speed,
            0.0,
        ],
    }
}

/// Six vertices per surface, built in the vertex shader from its [`WaterSurfaceGpu`].
const SURFACE_VERTICES: u32 = 6;

/// Surfaces the uniform buffer holds before it first grows.
const INITIAL_CAPACITY: usize = 4;

/// The frame's main colour and depth, which the water pass copies and then draws over.
#[derive(Copy, Clone)]
pub(crate) struct SceneTargets<'a> {
    pub hdr_texture: &'a wgpu::Texture,
    pub hdr_view: &'a wgpu::TextureView,
    pub depth_texture: &'a wgpu::Texture,
    pub depth_view: &'a wgpu::TextureView,
}

/// Copies of the main pass's colour and depth, taken so the water pass can read what it
/// also draws over and depth-tests against.
struct SceneCopy {
    colour: wgpu::Texture,
    colour_view: wgpu::TextureView,
    depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
    size: (u32, u32),
}

impl SceneCopy {
    fn new(device: &wgpu::Device, (width, height): (u32, u32)) -> Self {
        let make = |label, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let colour = make("water-scene-colour", crate::tone_map::HDR_FORMAT);
        let depth = make("water-scene-depth", crate::pipeline::DEPTH_FORMAT);
        Self {
            colour_view: colour.create_view(&wgpu::TextureViewDescriptor::default()),
            depth_view: depth.create_view(&wgpu::TextureViewDescriptor::default()),
            colour,
            depth,
            size: (width, height),
        }
    }
}

/// The water pass: the scene copies, one dynamic-offset uniform per visible water plane and
/// the pipeline that draws them over the HDR target. Group 0 is the main camera bind group;
/// group 1 is the surface uniform, the scene copies, a planar reflection and the sampler.
pub(crate) struct WaterSystem {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    scene: SceneCopy,
    /// The inverse of the main view-projection, for rebuilding world points from depth.
    view_buffer: wgpu::Buffer,
    surfaces: wgpu::Buffer,
    /// Bytes between two surfaces in `surfaces`, a multiple of the offset alignment.
    stride: u64,
    capacity: usize,
    /// One group per planar slot, then one for the sky, which binds slot 0's texture unused.
    groups: Vec<wgpu::BindGroup>,
    draws: Vec<WaterDraw>,
    staging: Vec<u8>,
}

impl WaterSystem {
    pub(crate) fn new(
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        surface_size: (u32, u32),
        reflections: [&wgpu::TextureView; MAX_PLANAR_PASSES],
    ) -> Self {
        let texture_entry = |binding, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let uniform_entry = |binding, size: usize, dynamic| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(size as u64),
            },
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water-surface-bgl"),
            entries: &[
                uniform_entry(0, std::mem::size_of::<WaterSurfaceGpu>(), true),
                texture_entry(1, float),
                texture_entry(2, wgpu::TextureSampleType::Depth),
                texture_entry(3, float),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(5, std::mem::size_of::<[[f32; 4]; 4]>(), false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water-surface-pipeline-layout"),
            bind_group_layouts: &[Some(camera_layout), Some(&layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water-surface-shader"),
            source: wgpu::ShaderSource::Wgsl(crate::pipeline::water_surface_shader_source().into()),
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("water-surface-pipeline"),
            layout: Some(&pipeline_layout),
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
                depth_write_enabled: Some(false),
                depth_compare: Some(crate::pipeline::DEPTH_COMPARE),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let alignment = u64::from(device.limits().min_uniform_buffer_offset_alignment);
        let stride =
            (std::mem::size_of::<WaterSurfaceGpu>() as u64).div_ceil(alignment) * alignment;
        let view_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water-scene-view-buffer"),
            size: std::mem::size_of::<[[f32; 4]; 4]>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let surfaces = surface_buffer(device, stride, INITIAL_CAPACITY);
        let scene = SceneCopy::new(device, surface_size);
        let sampler = crate::bloom::linear_clamp_sampler(device, "water-sampler");
        let mut system = Self {
            pipeline,
            layout,
            sampler,
            scene,
            view_buffer,
            surfaces,
            stride,
            capacity: INITIAL_CAPACITY,
            groups: Vec::new(),
            draws: Vec::new(),
            staging: Vec::new(),
        };
        system.rebind(device, reflections);
        system
    }

    /// Rebuild the scene copies for a surface of `size` pixels.
    pub(crate) fn resize(
        &mut self,
        device: &wgpu::Device,
        size: (u32, u32),
        reflections: [&wgpu::TextureView; MAX_PLANAR_PASSES],
    ) {
        self.scene = SceneCopy::new(device, size);
        self.rebind(device, reflections);
    }

    /// Rebuild the bind groups over the planar slots' current `reflections` textures.
    pub(crate) fn rebind(
        &mut self,
        device: &wgpu::Device,
        reflections: [&wgpu::TextureView; MAX_PLANAR_PASSES],
    ) {
        let group = |reflection: &wgpu::TextureView| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water-surface-bind-group"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                            buffer: &self.surfaces,
                            offset: 0,
                            size: wgpu::BufferSize::new(
                                std::mem::size_of::<WaterSurfaceGpu>() as u64
                            ),
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&self.scene.colour_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&self.scene.depth_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(reflection),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: self.view_buffer.as_entire_binding(),
                    },
                ],
            })
        };
        let mut groups: Vec<wgpu::BindGroup> = reflections.iter().map(|r| group(r)).collect();
        groups.push(group(reflections[0]));
        self.groups = groups;
    }

    /// Pick this frame's water from `planes`, `planar` being the plane indices that got a
    /// planar pass in slot order, and write its uniforms for ripple `clock`.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        inputs: WaterInputs<'_>,
        reflections: [&wgpu::TextureView; MAX_PLANAR_PASSES],
    ) {
        let WaterInputs {
            planes,
            frame,
            planar,
            clock,
        } = inputs;
        let view_proj = frame.proj * frame.view;
        self.draws = water_draws(planes, frame.eye, view_proj, planar);
        if !needs_scene_copy(&self.draws) {
            return;
        }
        if self.draws.len() > self.capacity {
            self.capacity = self.draws.len().next_power_of_two();
            self.surfaces = surface_buffer(device, self.stride, self.capacity);
            self.rebind(device, reflections);
        }
        self.staging.clear();
        self.staging
            .resize(self.draws.len() * self.stride as usize, 0);
        for (index, draw) in self.draws.iter().enumerate() {
            let plane = &planes[draw.plane];
            let ReflectiveKind::Water(look) = plane.kind() else {
                unreachable!("water_draws yields water planes only");
            };
            let uniform = surface_uniform(plane, &look, clock, draw.slot);
            let at = index * self.stride as usize;
            self.staging[at..at + std::mem::size_of::<WaterSurfaceGpu>()]
                .copy_from_slice(bytemuck::bytes_of(&uniform));
        }
        queue.write_buffer(&self.surfaces, 0, &self.staging);
        queue.write_buffer(
            &self.view_buffer,
            0,
            bytemuck::bytes_of(&view_proj.inverse().to_cols_array_2d()),
        );
    }

    /// Copy the main colour and depth, then draw every water surface of this frame over
    /// the colour, depth-tested against the depth without writing it. Nothing when no water
    /// is visible, so a frame without water pays for no copy.
    pub(crate) fn render(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: SceneTargets<'_>,
        camera_bind_group: &wgpu::BindGroup,
    ) {
        if !needs_scene_copy(&self.draws) {
            return;
        }
        let (width, height) = self.scene.size;
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let whole = |texture| wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        };
        encoder.copy_texture_to_texture(
            whole(targets.hdr_texture),
            whole(&self.scene.colour),
            extent,
        );
        encoder.copy_texture_to_texture(
            whole(targets.depth_texture),
            whole(&self.scene.depth),
            extent,
        );
        let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("water-surface-rpass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: targets.hdr_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
                depth_slice: None,
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: targets.depth_view,
                depth_ops: None,
                stencil_ops: None,
            }),
            occlusion_query_set: None,
            timestamp_writes: None,
            multiview_mask: None,
        });
        rpass.set_pipeline(&self.pipeline);
        rpass.set_bind_group(0, camera_bind_group, &[]);
        for (index, draw) in self.draws.iter().enumerate() {
            let group = &self.groups[draw.slot.unwrap_or(MAX_PLANAR_PASSES)];
            rpass.set_bind_group(1, group, &[(index as u64 * self.stride) as u32]);
            rpass.draw(0..SURFACE_VERTICES, 0..1);
        }
    }

    /// Forget this frame's water, so a frame without `prepare` draws none.
    pub(crate) fn end_frame(&mut self) {
        self.draws.clear();
    }
}

/// What [`WaterSystem::prepare`] reads of the frame.
pub(crate) struct WaterInputs<'a> {
    pub planes: &'a [ReflectivePlane],
    pub frame: &'a FrameView,
    /// Plane indices that got a planar pass, in slot order.
    pub planar: &'a [usize],
    /// Ripple clock in seconds.
    pub clock: f32,
}

/// A uniform buffer for `capacity` surfaces `stride` bytes apart.
fn surface_buffer(device: &wgpu::Device, stride: u64, capacity: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("water-surface-buffer"),
        size: stride * capacity as u64,
        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::planar::MirrorQuality;
    use crate::planar::select::select_planes;
    use glam::camera::rh::view::look_at_mat4;
    use moho_render_api::{Lens, ReflectiveKind};

    const EYE: Vec3 = Vec3::new(0.0, 1.7, 0.0);

    fn view_proj() -> Mat4 {
        let lens = Lens {
            vertical_fov: 75.0_f32.to_radians(),
            near: 0.05,
        };
        lens.projection(16.0 / 9.0) * look_at_mat4(EYE, EYE + Vec3::NEG_Z, Vec3::Y)
    }

    /// A flat pool surface at height `y`, centred `distance` metres ahead of the eye
    /// (negative: behind it), facing up.
    fn pool(y: f32, distance: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Water(WaterLook::default()),
            Vec3::new(0.0, y, -distance),
            Vec3::Y,
            Vec3::NEG_Z,
            [3.0, 2.0],
        )
        .expect("a valid test plane")
    }

    fn mirror_ahead(distance: f32) -> ReflectivePlane {
        ReflectivePlane::new(
            ReflectiveKind::Mirror,
            Vec3::new(0.0, 1.7, -distance),
            Vec3::Z,
            Vec3::Y,
            [1.0, 1.0],
        )
        .expect("a valid test plane")
    }

    fn draws(planes: &[ReflectivePlane], quality: MirrorQuality) -> Vec<WaterDraw> {
        let planar = select_planes(planes, EYE, view_proj(), quality);
        water_draws(planes, EYE, view_proj(), &planar)
    }

    #[test]
    fn visible_water_is_drawn_at_mirrors_off_with_the_sky_source() {
        let planes = [pool(0.9, 8.0)];

        let drawn = draws(&planes, MirrorQuality::Off);

        assert_eq!(
            drawn,
            vec![WaterDraw {
                plane: 0,
                slot: None
            }],
            "no planar pass, the water still draws"
        );
        let ReflectiveKind::Water(look) = planes[0].kind() else {
            panic!("a water plane");
        };
        let uniform = surface_uniform(&planes[0], &look, 0.0, drawn[0].slot);
        assert_eq!(uniform.normal_slot[3], -1.0, "slot index -1 means the sky");
    }

    #[test]
    fn visible_water_with_a_planar_pass_draws_from_its_slot() {
        let planes = [pool(0.9, 8.0), pool(0.9, 14.0)];

        let drawn = draws(&planes, MirrorQuality::Full);

        assert_eq!(
            drawn,
            vec![
                WaterDraw {
                    plane: 0,
                    slot: Some(0)
                },
                WaterDraw {
                    plane: 1,
                    slot: Some(1)
                },
            ]
        );
    }

    #[test]
    fn water_past_the_planar_cap_still_draws_from_the_sky() {
        let planes = [pool(0.9, 30.0), pool(0.9, 8.0), mirror_ahead(12.0)];

        let drawn = draws(&planes, MirrorQuality::Full);

        assert_eq!(
            drawn,
            vec![
                WaterDraw {
                    plane: 0,
                    slot: None
                },
                WaterDraw {
                    plane: 1,
                    slot: Some(0)
                },
            ],
            "the mirror and the near water took the two passes; the far water has none; \
             the mirror is not water"
        );
    }

    #[test]
    fn water_selected_second_reports_slot_one() {
        let planes = [mirror_ahead(5.0), pool(0.9, 8.0)];
        let planar = select_planes(&planes, EYE, view_proj(), MirrorQuality::Full);

        let drawn = water_draws(&planes, EYE, view_proj(), &planar);

        assert_eq!(planar, vec![0, 1], "the mirror first, the water second");
        assert_eq!(
            drawn,
            vec![WaterDraw {
                plane: 1,
                slot: Some(1)
            }]
        );
    }

    #[test]
    fn water_behind_the_camera_is_not_drawn() {
        let planes = [pool(0.9, -8.0)];

        let off = draws(&planes, MirrorQuality::Off);
        let full = draws(&planes, MirrorQuality::Full);

        assert!(off.is_empty(), "{off:?}");
        assert!(full.is_empty(), "{full:?}");
    }

    #[test]
    fn water_seen_from_below_is_not_drawn() {
        let planes = [pool(3.0, 8.0)];

        let drawn = draws(&planes, MirrorQuality::Off);

        assert!(drawn.is_empty(), "no underwater view: {drawn:?}");
    }

    #[test]
    fn no_visible_water_skips_the_scene_copy() {
        let none = draws(&[], MirrorQuality::Full);
        let only_a_mirror = draws(&[mirror_ahead(10.0)], MirrorQuality::Full);
        let behind = draws(&[pool(0.9, -8.0)], MirrorQuality::Full);
        let visible = draws(&[pool(0.9, 8.0)], MirrorQuality::Off);

        assert!(!needs_scene_copy(&none));
        assert!(!needs_scene_copy(&only_a_mirror));
        assert!(!needs_scene_copy(&behind));
        assert!(
            needs_scene_copy(&visible),
            "visible water reads the copies, at Mirrors Off too"
        );
    }

    #[test]
    fn surface_uniform_packs_the_look_and_slot() {
        let mut look = WaterLook::default();
        look.shallow = [0.1, 0.2, 0.3];
        look.deep = [0.4, 0.5, 0.6];
        look.clarity = 2.5;
        look.shore_fade = 0.25;
        look.ripple_strength = 0.5;
        look.ripple_scale = 1.25;
        look.ripple_speed = 0.75;
        let plane = ReflectivePlane::new(
            ReflectiveKind::Water(look),
            Vec3::new(-11.0, 0.9, -15.0),
            Vec3::Y,
            Vec3::NEG_Z,
            [3.0, 2.0],
        )
        .expect("a valid pool");

        let planar = surface_uniform(&plane, &look, 12.5, Some(1));
        let sky = surface_uniform(&plane, &look, 12.5, None);

        assert_eq!(planar.origin_clock, [-11.0, 0.9, -15.0, 12.5]);
        assert_eq!(
            planar.right_half[..3],
            [3.0, 0.0, 0.0],
            "right times half u"
        );
        assert_eq!(planar.up_half[..3], [0.0, 0.0, -2.0], "up times half v");
        assert_eq!(planar.normal_slot, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(planar.shallow_clarity, [0.1, 0.2, 0.3, 2.5]);
        assert_eq!(planar.deep_shore, [0.4, 0.5, 0.6, 0.25]);
        assert_eq!(planar.ripple[..3], [0.5, 1.25, 0.75]);
        assert_eq!(sky.normal_slot, [0.0, 1.0, 0.0, -1.0]);
        assert_eq!(
            WaterSurfaceGpu {
                normal_slot: planar.normal_slot,
                ..sky
            },
            planar,
            "the slot is the only difference between the two uniforms"
        );
    }
}
