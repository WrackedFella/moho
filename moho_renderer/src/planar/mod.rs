//! Planar reflections: the scene drawn again from a camera mirrored in a reflective plane.

pub(crate) mod math;
pub(crate) mod select;
pub(crate) mod surface;

use crate::render_ops::planar_pass_ops::PlanarTarget;
use glam::{Mat4, Vec3};
use moho_render_api::ReflectivePlane;
use select::{MAX_PLANAR_PASSES, select_planes};
use surface::{SurfacePipeline, SurfaceSource, surface_uniform};
use wgpu::util::DeviceExt;

/// The main camera of the frame being drawn, as `begin_frame` received it.
#[derive(Copy, Clone, Debug)]
pub(crate) struct FrameView {
    pub view: Mat4,
    pub proj: Mat4,
    pub eye: Vec3,
    /// View-height cut, from `view_height_uniform`.
    pub cut: f32,
}

/// The buffers a planar camera bind group shares with the main one.
#[derive(Copy, Clone)]
pub(crate) struct SharedCameraBuffers<'a> {
    pub material: &'a wgpu::Buffer,
    pub lighting: &'a wgpu::Buffer,
    pub dynamic_lights: &'a wgpu::Buffer,
}

/// The planar passes and mirror surfaces: [`MAX_PLANAR_PASSES`] slots, each with its own
/// reflection target, mirrored camera and surface uniform, filled per frame by
/// [`prepare`](Self::prepare) from the frame's nearest visible mirrors.
pub(crate) struct PlanarSystem {
    quality: MirrorQuality,
    surface_size: (u32, u32),
    slots: [PlanarSlot; MAX_PLANAR_PASSES],
    /// Bound as the planar passes' screen AO: reflections take no screen AO.
    _white_ao: wgpu::Texture,
    white_ao_view: wgpu::TextureView,
    sampler: wgpu::Sampler,
    surface: SurfacePipeline,
    /// Slots that draw a planar pass this frame.
    passes: usize,
    /// Slots whose surface draws this frame.
    surfaces: usize,
}

/// One planar pass and the mirror surface that shows it.
struct PlanarSlot {
    camera_buffer: wgpu::Buffer,
    camera_bind_group: wgpu::BindGroup,
    surface_buffer: wgpu::Buffer,
    surface_bind_group: wgpu::BindGroup,
    targets: SlotTargets,
}

struct SlotTargets {
    _colour: wgpu::Texture,
    colour_view: wgpu::TextureView,
    _depth: wgpu::Texture,
    depth_view: wgpu::TextureView,
}

impl SlotTargets {
    fn new(device: &wgpu::Device, (width, height): (u32, u32)) -> Self {
        let texture = |label, format, usage| {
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
                usage,
                view_formats: &[],
            })
        };
        let colour = texture(
            "planar-colour",
            crate::tone_map::HDR_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = texture(
            "planar-depth",
            crate::pipeline::DEPTH_FORMAT,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        Self {
            colour_view: colour.create_view(&wgpu::TextureViewDescriptor::default()),
            depth_view: depth.create_view(&wgpu::TextureViewDescriptor::default()),
            _colour: colour,
            _depth: depth,
        }
    }
}

impl PlanarSystem {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        camera_layout: &wgpu::BindGroupLayout,
        shared: SharedCameraBuffers,
        surface_size: (u32, u32),
    ) -> Self {
        let quality = MirrorQuality::Full;
        let white_ao = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("planar-white-ao"),
                size: wgpu::Extent3d {
                    width: 1,
                    height: 1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &[255; 4],
        );
        let white_ao_view = white_ao.create_view(&wgpu::TextureViewDescriptor::default());
        let sampler = crate::bloom::linear_clamp_sampler(device, "planar-sampler");
        let surface = SurfacePipeline::new(device, camera_layout);
        let size = target_size(quality, surface_size);
        let slots = std::array::from_fn(|_| {
            let camera_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("planar-camera-buffer"),
                size: std::mem::size_of::<crate::gpu_types::CameraGpu>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let surface_buffer = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mirror-surface-buffer"),
                size: std::mem::size_of::<crate::gpu_types::PlaneSurfaceGpu>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let targets = SlotTargets::new(device, size);
            PlanarSlot {
                camera_bind_group: camera_bind_group(
                    device,
                    camera_layout,
                    &camera_buffer,
                    shared,
                    &white_ao_view,
                    &sampler,
                ),
                surface_bind_group: surface.bind_group(
                    device,
                    &surface_buffer,
                    &targets.colour_view,
                    &sampler,
                ),
                camera_buffer,
                surface_buffer,
                targets,
            }
        });
        Self {
            quality,
            surface_size,
            slots,
            _white_ao: white_ao,
            white_ao_view,
            sampler,
            surface,
            passes: 0,
            surfaces: 0,
        }
    }

    /// Set the mirror detail from a `set_mirror_quality` level, reallocating the reflection
    /// targets when it changes.
    pub(crate) fn set_quality(&mut self, device: &wgpu::Device, level: u8) {
        let quality = MirrorQuality::from_level(level);
        if quality == self.quality {
            return;
        }
        tracing::info!(?quality, "mirror quality set");
        self.quality = quality;
        self.recreate_targets(device);
    }

    /// Resize the reflection targets for a surface of `size` pixels.
    pub(crate) fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        self.surface_size = size;
        self.recreate_targets(device);
    }

    fn recreate_targets(&mut self, device: &wgpu::Device) {
        let size = target_size(self.quality, self.surface_size);
        for slot in &mut self.slots {
            slot.targets = SlotTargets::new(device, size);
            slot.surface_bind_group = self.surface.bind_group(
                device,
                &slot.surface_buffer,
                &slot.targets.colour_view,
                &self.sampler,
            );
        }
    }

    /// Rebuild the planar camera bind groups after a shared buffer was replaced.
    pub(crate) fn rebind_cameras(
        &mut self,
        device: &wgpu::Device,
        camera_layout: &wgpu::BindGroupLayout,
        shared: SharedCameraBuffers,
    ) {
        for slot in &mut self.slots {
            slot.camera_bind_group = camera_bind_group(
                device,
                camera_layout,
                &slot.camera_buffer,
                shared,
                &self.white_ao_view,
                &self.sampler,
            );
        }
    }

    /// Pick this frame's mirrors from `planes` and write their cameras and surface uniforms.
    /// Returns the view-projection of each planar pass, for light culling.
    ///
    /// At quality Off no pass draws; the mirrors the camera can see still draw their
    /// surfaces, showing the sky.
    pub(crate) fn prepare(
        &mut self,
        queue: &wgpu::Queue,
        planes: &[ReflectivePlane],
        frame: &FrameView,
    ) -> Vec<Mat4> {
        let view_proj = frame.proj * frame.view;
        let passes = select_planes(planes, frame.eye, view_proj, self.quality);
        let (shown, source) = if self.quality == MirrorQuality::Off {
            let visible = select_planes(planes, frame.eye, view_proj, MirrorQuality::Full);
            (visible, SurfaceSource::Sky)
        } else {
            (passes, SurfaceSource::Planar)
        };

        let mut view_projs = Vec::with_capacity(shown.len());
        for (slot, &index) in self.slots.iter().zip(&shown) {
            let plane = &planes[index];
            queue.write_buffer(
                &slot.surface_buffer,
                0,
                bytemuck::bytes_of(&surface_uniform(plane, source)),
            );
            if source == SurfaceSource::Planar {
                let view = math::mirrored_view(frame.view, plane);
                let proj =
                    math::oblique_projection(frame.proj, math::clip_plane_in_view(view, plane));
                let eye = math::reflection(plane).transform_point3(frame.eye);
                crate::render_ops::camera_ops::update_camera_uniforms(
                    queue,
                    &slot.camera_buffer,
                    view,
                    proj,
                    eye,
                    frame.cut,
                );
                view_projs.push(proj * view);
            }
        }
        self.surfaces = shown.len();
        self.passes = view_projs.len();
        view_projs
    }

    /// This frame's planar pass targets, one per selected mirror.
    pub(crate) fn pass_targets(&self) -> impl Iterator<Item = PlanarTarget<'_>> {
        self.slots[..self.passes].iter().map(|slot| PlanarTarget {
            colour: &slot.targets.colour_view,
            depth: &slot.targets.depth_view,
            camera_bind_group: &slot.camera_bind_group,
        })
    }

    /// Record the surface pass over the main pass's `hdr` colour and `depth`, when any
    /// mirror is shown this frame.
    pub(crate) fn render_surfaces(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        targets: [&wgpu::TextureView; 2],
        camera_bind_group: &wgpu::BindGroup,
    ) {
        if self.surfaces == 0 {
            return;
        }
        self.surface.render(
            encoder,
            targets,
            camera_bind_group,
            self.slots[..self.surfaces]
                .iter()
                .map(|slot| &slot.surface_bind_group),
        );
    }

    /// Forget this frame's selection, so a frame without `prepare` draws no mirror.
    pub(crate) fn end_frame(&mut self) {
        self.passes = 0;
        self.surfaces = 0;
    }
}

/// The reflection target size: the quality's slot size, or one pixel at Off, where the
/// surfaces still bind a texture but never sample it.
fn target_size(quality: MirrorQuality, surface: (u32, u32)) -> (u32, u32) {
    quality.slot_size(surface).unwrap_or((1, 1))
}

/// A planar camera bind group in the main camera layout: its own camera buffer, the shared
/// materials, lighting and dynamic lights, and `ao` as the screen AO.
fn camera_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    camera_buffer: &wgpu::Buffer,
    shared: SharedCameraBuffers,
    ao: &wgpu::TextureView,
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("planar-camera-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: camera_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: shared.material.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: shared.lighting.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(ao),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: shared.dynamic_lights.as_entire_binding(),
            },
        ],
    })
}

/// How much detail the mirrors draw with.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum MirrorQuality {
    /// No reflection pass; a mirror shows the sky reflection only.
    Off,
    /// Reflection textures at half the surface size in each dimension.
    Half,
    /// Reflection textures at the surface size.
    Full,
}

impl MirrorQuality {
    /// The quality a `set_mirror_quality` level names: 0 Off, 1 Half, 2 Full, others Full.
    pub(crate) fn from_level(level: u8) -> Self {
        match level {
            0 => Self::Off,
            1 => Self::Half,
            _ => Self::Full,
        }
    }

    /// The reflection texture size for a surface of `surface` pixels; `None` when Off.
    /// Half rounds down and never gives a zero dimension.
    pub(crate) fn slot_size(self, surface: (u32, u32)) -> Option<(u32, u32)> {
        let (width, height) = surface;
        match self {
            Self::Off => None,
            Self::Half => Some(((width / 2).max(1), (height / 2).max(1))),
            Self::Full => Some((width, height)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_quality_halves_the_slot_size() {
        let surface = (1920, 1080);

        let full = MirrorQuality::Full.slot_size(surface);
        let half = MirrorQuality::Half.slot_size(surface);
        let tiny = MirrorQuality::Half.slot_size((1, 1));

        assert_eq!(full, Some((1920, 1080)));
        assert_eq!(half, Some((960, 540)));
        assert_eq!(tiny, Some((1, 1)), "a slot is never zero-sized");
        assert_eq!(
            MirrorQuality::Off.slot_size(surface),
            None,
            "Off allocates no slot"
        );
    }

    #[test]
    fn levels_map_0_off_1_half_2_full_and_others_full() {
        assert_eq!(MirrorQuality::from_level(0), MirrorQuality::Off);
        assert_eq!(MirrorQuality::from_level(1), MirrorQuality::Half);
        assert_eq!(MirrorQuality::from_level(2), MirrorQuality::Full);
        assert_eq!(MirrorQuality::from_level(3), MirrorQuality::Full);
        assert_eq!(MirrorQuality::from_level(u8::MAX), MirrorQuality::Full);
    }
}
