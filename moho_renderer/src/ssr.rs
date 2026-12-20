//! Screen-space reflections: quality levels, the trace target's size, the camera uniform, the
//! pure hit rule the trace shader mirrors, the main pass's surface attachments, and the GPU
//! passes that trace and composite the reflections.

use glam::{Mat4, Vec3};

use crate::gpu_types::{LightingGpu, SsrGpu};
use crate::tone_map::HDR_FORMAT;

/// March steps per ray at High.
const HIGH_STEPS: u32 = 64;
/// March steps per ray at Low.
const LOW_STEPS: u32 = 32;
/// Metres a reflected ray marches before it gives up.
const MAX_DISTANCE: f32 = 16.0;
/// Metres behind the depth buffer's surface a step still counts as a hit.
const THICKNESS: f32 = 0.5;

/// Format of the main pass's first surface attachment: world normal octahedral-encoded
/// (xy), reflection roughness (z), AO (w).
pub(crate) const SURFACE_A_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// Format of the main pass's second surface attachment: reflection F0 (rgb), sky exposure
/// (a). F0 = 0 marks a pixel that does not reflect.
pub(crate) const SURFACE_B_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// How much of the screen-space reflection work runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SsrQuality {
    Off,
    Low,
    High,
}

impl SsrQuality {
    /// Maps the stored setting: 0 Off, 1 Low, 2 High; any other value gives High.
    pub(crate) fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::Off,
            1 => Self::Low,
            _ => Self::High,
        }
    }

    /// March steps per ray; none when Off.
    fn steps(self) -> u32 {
        match self {
            Self::Off => 0,
            Self::Low => LOW_STEPS,
            Self::High => HIGH_STEPS,
        }
    }

    /// The quality as the shaders read it from `params.w`.
    fn code(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Low => 1.0,
            Self::High => 2.0,
        }
    }
}

/// Size of the trace target for a `width` x `height` frame: full size at High, half size
/// (at least 1x1) at Low, none when Off.
pub(crate) fn trace_extent(width: u32, height: u32, quality: SsrQuality) -> Option<(u32, u32)> {
    match quality {
        SsrQuality::Off => None,
        SsrQuality::Low => Some(((width / 2).max(1), (height / 2).max(1))),
        SsrQuality::High => Some((width, height)),
    }
}

/// The uniform the trace and composite passes read for the camera the main pass used.
pub(crate) fn ssr_uniform(
    view_proj: Mat4,
    cam_pos: Vec3,
    view_height: Option<f32>,
    quality: SsrQuality,
) -> SsrGpu {
    SsrGpu {
        view_proj: view_proj.to_cols_array_2d(),
        inv_view_proj: view_proj.inverse().to_cols_array_2d(),
        cam_pos: cam_pos
            .extend(crate::gpu_types::view_height_uniform(view_height))
            .to_array(),
        params: [
            quality.steps() as f32,
            MAX_DISTANCE,
            THICKNESS,
            quality.code(),
        ],
    }
}

/// CPU reference of the hit rule in `shaders/ssr_trace.wgsl`: whether one march step hits the
/// surface the depth buffer holds. `depth` is the buffer value (reversed-Z: 0 is the sky),
/// `surface_distance` the buffer surface's distance from the eye in metres, `ray_distance`
/// the step's distance from the eye, and `thickness` how far behind the surface a step still
/// counts.
#[cfg(test)]
pub(crate) fn step_hits(
    depth: f32,
    surface_distance: f32,
    ray_distance: f32,
    thickness: f32,
) -> bool {
    let behind = ray_distance - surface_distance;
    depth > 0.0 && behind >= 0.0 && behind < thickness
}

/// One full-screen pass of the reflection system.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SsrPass {
    Trace,
    Composite,
}

/// The two surface attachments the main pass writes beside its colour, sized to the frame.
pub(crate) struct SurfaceTargets {
    _a: wgpu::Texture,
    a: wgpu::TextureView,
    _b: wgpu::Texture,
    b: wgpu::TextureView,
}

impl SurfaceTargets {
    pub(crate) fn new(device: &wgpu::Device, (width, height): (u32, u32)) -> Self {
        let create = |label, format| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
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
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            (texture, view)
        };
        let (a_texture, a) = create("ssr-surface-a", SURFACE_A_FORMAT);
        let (b_texture, b) = create("ssr-surface-b", SURFACE_B_FORMAT);
        Self {
            _a: a_texture,
            a,
            _b: b_texture,
            b,
        }
    }

    /// The `[surface_a, surface_b]` views, in attachment order.
    pub(crate) fn views(&self) -> [&wgpu::TextureView; 2] {
        [&self.a, &self.b]
    }
}

/// What the reflection passes read: the main pass's colour, depth and surface attachments,
/// and the lighting uniform the sky term comes from.
pub(crate) struct SsrInputs<'a> {
    pub hdr: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub surfaces: &'a SurfaceTargets,
    pub lighting: &'a wgpu::Buffer,
}

/// The GPU reflection passes: trace into a texture, then composite into the HDR target.
/// With quality Off there is no trace texture and nothing is recorded.
pub(crate) struct SsrSystem {
    trace: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    trace_layout: wgpu::BindGroupLayout,
    composite_layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    sampler: wgpu::Sampler,
    quality: SsrQuality,
    /// `passes(quality)`, kept so a frame does not rebuild it.
    passes: Vec<SsrPass>,
    size: (u32, u32),
    frame: Option<SsrFrame>,
}

/// The trace texture of one frame size and quality, with the bind groups reading it.
struct SsrFrame {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    trace_bind_group: wgpu::BindGroup,
    composite_bind_group: wgpu::BindGroup,
}

fn uniform_entry(binding: u32, size: usize) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(size as u64),
        },
        count: None,
    }
}

fn texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

const LOADED: wgpu::TextureSampleType = wgpu::TextureSampleType::Float { filterable: false };

impl SsrSystem {
    /// The passes a frame runs at `quality`, in order; none when Off.
    pub(crate) fn passes(quality: SsrQuality) -> Vec<SsrPass> {
        match quality {
            SsrQuality::Off => Vec::new(),
            SsrQuality::Low | SsrQuality::High => vec![SsrPass::Trace, SsrPass::Composite],
        }
    }

    /// Builds the passes for a `size` frame whose main pass wrote `inputs`.
    pub(crate) fn new(
        device: &wgpu::Device,
        inputs: &SsrInputs,
        size: (u32, u32),
        quality: SsrQuality,
    ) -> Self {
        let depth = wgpu::TextureSampleType::Depth;
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr-trace-bgl"),
            entries: &[
                uniform_entry(0, std::mem::size_of::<SsrGpu>()),
                texture_entry(1, depth),
                texture_entry(2, LOADED),
                texture_entry(3, LOADED),
                texture_entry(4, LOADED),
            ],
        });
        let composite_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ssr-composite-bgl"),
            entries: &[
                uniform_entry(0, std::mem::size_of::<SsrGpu>()),
                texture_entry(1, depth),
                texture_entry(2, LOADED),
                texture_entry(3, LOADED),
                texture_entry(4, wgpu::TextureSampleType::Float { filterable: true }),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                uniform_entry(6, std::mem::size_of::<LightingGpu>()),
            ],
        });
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let trace = full_screen_pipeline(
            device,
            "ssr-trace",
            &crate::pipeline::ssr_trace_shader_source(),
            &trace_layout,
            None,
        );
        // The composite's negative term relies on float targets not clamping blend results.
        // Its alpha output is 0, so the additive blend leaves the HDR alpha as it was.
        let composite = full_screen_pipeline(
            device,
            "ssr-composite",
            &crate::pipeline::ssr_composite_shader_source(),
            &composite_layout,
            Some(wgpu::BlendState {
                color: additive,
                alpha: additive,
            }),
        );
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ssr-uniform"),
            size: std::mem::size_of::<SsrGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut system = Self {
            trace,
            composite,
            trace_layout,
            composite_layout,
            uniform,
            sampler: crate::bloom::linear_clamp_sampler(device, "ssr-trace-sampler"),
            quality,
            passes: Self::passes(quality),
            size,
            frame: None,
        };
        system.rebuild(device, inputs);
        system
    }

    pub(crate) fn quality(&self) -> SsrQuality {
        self.quality
    }

    /// Recreates the trace texture and bind groups for a resized frame.
    pub(crate) fn resize(&mut self, device: &wgpu::Device, inputs: &SsrInputs, size: (u32, u32)) {
        self.size = size;
        self.rebuild(device, inputs);
    }

    /// Recreates the trace texture for `quality`; Off frees it.
    pub(crate) fn set_quality(
        &mut self,
        device: &wgpu::Device,
        inputs: &SsrInputs,
        quality: SsrQuality,
    ) {
        self.quality = quality;
        self.passes = Self::passes(quality);
        self.rebuild(device, inputs);
    }

    /// Writes the camera the main pass draws with this frame.
    pub(crate) fn write_camera(
        &self,
        queue: &wgpu::Queue,
        view_proj: Mat4,
        cam_pos: Vec3,
        view_height: Option<f32>,
    ) {
        let gpu = ssr_uniform(view_proj, cam_pos, view_height, self.quality);
        queue.write_buffer(&self.uniform, 0, bytemuck::bytes_of(&gpu));
    }

    fn rebuild(&mut self, device: &wgpu::Device, inputs: &SsrInputs) {
        self.frame = trace_extent(self.size.0, self.size.1, self.quality)
            .map(|extent| self.create_frame(device, inputs, extent));
    }

    fn create_frame(
        &self,
        device: &wgpu::Device,
        inputs: &SsrInputs,
        (width, height): (u32, u32),
    ) -> SsrFrame {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ssr-trace"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: HDR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let [surface_a, surface_b] = inputs.surfaces.views();
        let view_entry = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let uniform = wgpu::BindGroupEntry {
            binding: 0,
            resource: self.uniform.as_entire_binding(),
        };
        let trace_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssr-trace-bind-group"),
            layout: &self.trace_layout,
            entries: &[
                uniform.clone(),
                view_entry(1, inputs.depth),
                view_entry(2, inputs.hdr),
                view_entry(3, surface_a),
                view_entry(4, surface_b),
            ],
        });
        let composite_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ssr-composite-bind-group"),
            layout: &self.composite_layout,
            entries: &[
                uniform,
                view_entry(1, inputs.depth),
                view_entry(2, surface_a),
                view_entry(3, surface_b),
                view_entry(4, &view),
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(&self.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: inputs.lighting.as_entire_binding(),
                },
            ],
        });
        SsrFrame {
            _texture: texture,
            view,
            trace_bind_group,
            composite_bind_group,
        }
    }

    /// Records this quality's passes: the trace into the trace texture, then the composite
    /// onto `hdr`. Nothing when Off.
    pub(crate) fn render(&self, encoder: &mut wgpu::CommandEncoder, hdr: &wgpu::TextureView) {
        let Some(frame) = &self.frame else {
            return;
        };
        for pass in &self.passes {
            let (label, pipeline, bind_group, target, load) = match pass {
                SsrPass::Trace => (
                    "ssr-trace-rpass",
                    &self.trace,
                    &frame.trace_bind_group,
                    &frame.view,
                    wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                ),
                SsrPass::Composite => (
                    "ssr-composite-rpass",
                    &self.composite,
                    &frame.composite_bind_group,
                    hdr,
                    wgpu::LoadOp::Load,
                ),
            };
            let mut rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some(label),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                depth_stencil_attachment: None,
                occlusion_query_set: None,
                timestamp_writes: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(pipeline);
            rpass.set_bind_group(0, bind_group, &[]);
            rpass.draw(0..3, 0..1);
        }
    }
}

/// A full-screen-triangle pipeline drawing `source`'s `fs_main` into an HDR target.
fn full_screen_pipeline(
    device: &wgpu::Device,
    label: &str,
    source: &str,
    bind_group_layout: &wgpu::BindGroupLayout,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[Some(bind_group_layout)],
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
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
                format: HDR_FORMAT,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    /// A reversed-Z infinite perspective camera at `eye` looking at the origin.
    fn camera_view_proj(eye: Vec3) -> Mat4 {
        let view = glam::camera::rh::view::look_at_mat4(eye, Vec3::ZERO, Vec3::Y);
        let proj =
            glam::camera::rh::proj::directx::perspective_infinite_reverse(1.0, 16.0 / 9.0, 0.1);
        proj * view
    }

    #[test]
    fn high_traces_at_full_size() {
        assert_eq!(
            trace_extent(1920, 1080, SsrQuality::High),
            Some((1920, 1080))
        );
        assert_eq!(trace_extent(7, 3, SsrQuality::High), Some((7, 3)));
    }

    #[test]
    fn low_traces_at_half_size_floored_to_one() {
        assert_eq!(trace_extent(1920, 1080, SsrQuality::Low), Some((960, 540)));
        assert_eq!(trace_extent(7, 3, SsrQuality::Low), Some((3, 1)));
        assert_eq!(trace_extent(1, 1, SsrQuality::Low), Some((1, 1)));
        assert_eq!(trace_extent(1, 800, SsrQuality::Low), Some((1, 400)));
    }

    #[test]
    fn off_has_no_trace_target() {
        assert_eq!(trace_extent(1920, 1080, SsrQuality::Off), None);
        assert_eq!(trace_extent(1, 1, SsrQuality::Off), None);
    }

    #[test]
    fn from_u8_maps_the_stored_setting() {
        assert_eq!(SsrQuality::from_u8(0), SsrQuality::Off);
        assert_eq!(SsrQuality::from_u8(1), SsrQuality::Low);
        assert_eq!(SsrQuality::from_u8(2), SsrQuality::High);
        assert_eq!(SsrQuality::from_u8(3), SsrQuality::High);
        assert_eq!(SsrQuality::from_u8(u8::MAX), SsrQuality::High);
    }

    #[test]
    fn off_skips_both_passes() {
        assert_eq!(SsrSystem::passes(SsrQuality::Off), vec![]);
    }

    #[test]
    fn low_and_high_trace_then_composite() {
        for quality in [SsrQuality::Low, SsrQuality::High] {
            assert_eq!(
                SsrSystem::passes(quality),
                vec![SsrPass::Trace, SsrPass::Composite],
                "{quality:?}"
            );
        }
    }

    #[test]
    fn sky_depth_never_hits() {
        for ray_distance in [0.1, 10.0, 1.0e6] {
            for thickness in [0.0, 0.5, 100.0] {
                assert!(
                    !step_hits(0.0, f32::MAX, ray_distance, thickness),
                    "ray at {ray_distance} m, thickness {thickness}"
                );
                assert!(
                    !step_hits(-0.0, 10.0, ray_distance, thickness),
                    "negative zero depth is still the sky"
                );
            }
        }
    }

    #[test]
    fn a_step_just_behind_a_surface_hits_and_one_in_front_or_far_behind_does_not() {
        let depth = 0.05;

        assert!(
            step_hits(depth, 10.0, 10.2, 0.5),
            "behind by less than thickness"
        );
        assert!(!step_hits(depth, 10.0, 9.0, 0.5), "in front of the surface");
        assert!(
            !step_hits(depth, 10.0, 11.0, 0.5),
            "behind by more than thickness"
        );
    }

    #[test]
    fn uniform_carries_the_camera_position_and_the_height_cut() {
        let view_proj = Mat4::IDENTITY;

        let capped = ssr_uniform(
            view_proj,
            Vec3::new(1.0, 2.0, 3.0),
            Some(12.5),
            SsrQuality::High,
        );
        let uncapped = ssr_uniform(view_proj, Vec3::new(1.0, 2.0, 3.0), None, SsrQuality::High);

        assert_eq!(capped.cam_pos, [1.0, 2.0, 3.0, 12.5]);
        assert_eq!(
            uncapped.cam_pos,
            [1.0, 2.0, 3.0, crate::gpu_types::view_height_uniform(None)]
        );
    }

    #[test]
    fn uniform_view_proj_is_the_camera_matrix_the_main_pass_used() {
        let view_proj = camera_view_proj(Vec3::new(3.0, 2.0, 5.0));

        let uniform = ssr_uniform(view_proj, Vec3::new(3.0, 2.0, 5.0), None, SsrQuality::Low);

        assert_eq!(uniform.view_proj, view_proj.to_cols_array_2d());
    }

    proptest! {
        /// The trace reconstructs world positions with `inv_view_proj`, so it must undo the
        /// `view_proj` the main pass projected with.
        #[test]
        fn uniform_inverse_round_trips_a_world_point(
            x in -20.0f32..20.0,
            y in -20.0f32..20.0,
            z in -20.0f32..20.0,
        ) {
            let eye = Vec3::new(3.0, 2.0, 5.0);
            let view_proj = camera_view_proj(eye);
            let point = Vec3::new(x, y, z);
            let uniform = ssr_uniform(view_proj, eye, None, SsrQuality::High);
            let inverse = Mat4::from_cols_array_2d(&uniform.inv_view_proj);
            let clip = view_proj * point.extend(1.0);
            prop_assume!(clip.w.abs() > 0.5);

            let back = inverse * clip;
            let world = back.truncate() / back.w;

            prop_assert!(
                world.abs_diff_eq(point, 5.0e-2),
                "{world:?} != {point:?}"
            );
        }
    }
}
