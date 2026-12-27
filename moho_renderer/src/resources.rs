//! Resource management for the renderer.
//!
//! This module handles:
//! - Buffer creation (camera, lighting, material, instance, vertex)
//! - Bind group creation
//! - Texture creation (depth texture)
//! - Initial resource allocation
//!
//! # Architecture
//!
//! The `ResourcePool` struct encapsulates all GPU resources needed by the renderer.
//! It's created during initialization and provides methods to create and manage
//! buffers, textures, and bind groups throughout the renderer's lifetime.

use wgpu::util::DeviceExt;

use crate::MaterialGpu;
use crate::gpu_types::LightingGpu;
use crate::types::GpuInstance;
use moho_render_api::MarkerGpu;

/// Encapsulates all GPU resources for the renderer.
///
/// This struct holds buffers, textures, and bind groups created during initialization.
/// Resources can be recreated or resized as needed during the renderer's lifetime.
#[derive(Debug)]
pub struct ResourcePool {
    /// Camera uniform buffer (view + projection matrices)
    pub(crate) camera_buffer: wgpu::Buffer,

    /// Lighting uniform buffer (sun/moon/ambient lighting)
    pub(crate) lighting_buffer: wgpu::Buffer,

    /// Material storage buffer (array of materials)
    pub(crate) material_buffer: wgpu::Buffer,

    /// Camera bind group (combines camera, materials, and lighting)
    pub(crate) camera_bind_group: wgpu::BindGroup,

    /// Depth texture for depth testing
    pub(crate) depth_texture: wgpu::Texture,

    /// Depth texture view for rendering
    pub(crate) depth_texture_view: wgpu::TextureView,

    /// Instance buffer (per-instance data)
    pub(crate) instance_buffer: wgpu::Buffer,

    /// Current capacity of instance buffer
    pub(crate) instance_capacity: usize,

    /// Skybox vertex buffer (fullscreen quad)
    pub(crate) skybox_vertex_buffer: wgpu::Buffer,

    /// Number of vertices in skybox
    pub(crate) skybox_vertex_count: u32,

    pub(crate) marker_buffers: MarkerBuffers,
}

/// GPU buffers of the marker pass: one shared unit cube with face and edge
/// index lists, and a growable per-frame instance buffer.
#[derive(Debug)]
pub(crate) struct MarkerBuffers {
    pub(crate) cube_vertices: wgpu::Buffer,
    pub(crate) cube_indices: wgpu::Buffer,
    pub(crate) edge_indices: wgpu::Buffer,
    pub(crate) instances: wgpu::Buffer,
    capacity: usize,
}

impl MarkerBuffers {
    const INITIAL_CAPACITY: usize = 16;

    pub(crate) fn new(device: &wgpu::Device) -> Self {
        let cube_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("marker-cube-vertices"),
            contents: bytemuck::cast_slice(crate::markers::UNIT_CUBE_VERTICES),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let cube_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("marker-cube-indices"),
            contents: bytemuck::cast_slice(crate::markers::UNIT_CUBE_INDICES),
            usage: wgpu::BufferUsages::INDEX,
        });
        let edge_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("marker-edge-indices"),
            contents: bytemuck::cast_slice(crate::markers::UNIT_CUBE_EDGES),
            usage: wgpu::BufferUsages::INDEX,
        });
        Self {
            cube_vertices,
            cube_indices,
            edge_indices,
            instances: Self::allocate(device, Self::INITIAL_CAPACITY),
            capacity: Self::INITIAL_CAPACITY,
        }
    }

    fn allocate(device: &wgpu::Device, capacity: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("marker-instance-buffer"),
            size: (capacity * std::mem::size_of::<MarkerGpu>()) as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Write `markers` into the instance buffer, reallocating (doubling) only
    /// when they no longer fit.
    pub(crate) fn upload(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        markers: &[MarkerGpu],
    ) {
        if markers.len() > self.capacity {
            self.capacity = crate::MeshRenderer::next_capacity(self.capacity, markers.len());
            self.instances = Self::allocate(device, self.capacity);
        }
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(markers));
    }
}

/// Instance sets uploaded once and kept until freed, each in its own buffer. A set's
/// handle is its slot plus one, so 0 never names a set.
#[derive(Debug, Default)]
pub(crate) struct RetainedSets {
    sets: HandleSlots<RetainedSet>,
}

#[derive(Debug)]
pub(crate) struct RetainedSet {
    pub(crate) buffer: wgpu::Buffer,
    pub(crate) count: u32,
}

impl RetainedSets {
    /// Upload `instances` into a new buffer and return its handle; 0 (no set) for none.
    pub(crate) fn register(&mut self, device: &wgpu::Device, instances: &[GpuInstance]) -> u32 {
        if instances.is_empty() {
            return 0;
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("retained-instance-set"),
            contents: bytemuck::cast_slice(instances),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        self.sets.insert(RetainedSet {
            buffer,
            count: u32::try_from(instances.len()).expect("an instance set fits a u32 count"),
        })
    }

    /// Free the set `handle` names; a handle that names no live set is ignored.
    pub(crate) fn unregister(&mut self, handle: u32) {
        self.sets.remove(handle);
    }

    /// The live set `handle` names.
    pub(crate) fn get(&self, handle: u32) -> Option<&RetainedSet> {
        self.sets.get(handle)
    }
}

/// Values behind handles that are a slot plus one (0 names nothing); a freed slot is
/// reused by the next insert.
#[derive(Debug)]
struct HandleSlots<T> {
    slots: Vec<Option<T>>,
    free: Vec<usize>,
}

impl<T> Default for HandleSlots<T> {
    fn default() -> Self {
        Self {
            slots: Vec::new(),
            free: Vec::new(),
        }
    }
}

impl<T> HandleSlots<T> {
    fn insert(&mut self, value: T) -> u32 {
        let slot = if let Some(slot) = self.free.pop() {
            self.slots[slot] = Some(value);
            slot
        } else {
            self.slots.push(Some(value));
            self.slots.len() - 1
        };
        u32::try_from(slot + 1).expect("fewer than u32::MAX values are live")
    }

    fn remove(&mut self, handle: u32) {
        let Some(slot) = (handle as usize).checked_sub(1) else {
            return;
        };
        if let Some(entry) = self.slots.get_mut(slot)
            && entry.take().is_some()
        {
            self.free.push(slot);
        }
    }

    fn get(&self, handle: u32) -> Option<&T> {
        let slot = (handle as usize).checked_sub(1)?;
        self.slots.get(slot)?.as_ref()
    }
}

impl ResourcePool {
    /// Create a new resource pool with all initial resources.
    ///
    /// This creates:
    /// - Camera buffer (80 bytes for view/proj matrices)
    /// - Lighting buffer (144 bytes: sun/moon/ambient and the sky palette, with defaults)
    /// - Material buffer (32 bytes for 1 initial white material)
    /// - Camera bind group (combines above 3 buffers)
    /// - Depth texture (matches surface dimensions)
    /// - Instance buffer (1 element to avoid special cases)
    /// - Skybox vertex buffer (6 vertices for fullscreen quad)
    ///
    /// # Arguments
    ///
    /// * `device` - The wgpu device to create resources on
    /// * `camera_bgl` - The camera bind group layout
    /// * `depth_format` - The depth texture format
    /// * `surface_width` - Width of the rendering surface
    /// * `surface_height` - Height of the rendering surface
    pub fn new(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        depth_format: wgpu::TextureFormat,
        surface_width: u32,
        surface_height: u32,
    ) -> Self {
        use crate::gpu_types::DynamicLightsGpu;
        // Create buffers
        let camera_buffer = Self::create_camera_buffer(device);
        let lighting_buffer = Self::create_lighting_buffer(device);
        let material_buffer = Self::create_initial_material_buffer(device);

        // Create placeholder SSAO texture and sampler for initial bind group
        // (Will be replaced when SSAO system is initialized)
        let placeholder_ssao_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("placeholder-ssao-texture"),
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
        });
        let placeholder_ssao_view =
            placeholder_ssao_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let placeholder_ssao_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("placeholder-ssao-sampler"),
            address_mode_u: wgpu::AddressMode::ClampToEdge,
            address_mode_v: wgpu::AddressMode::ClampToEdge,
            address_mode_w: wgpu::AddressMode::ClampToEdge,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Nearest,
            ..Default::default()
        });

        // Create placeholder dynamic lights buffer (will be replaced when renderer initializes light manager)
        let placeholder_dynamic_lights = DynamicLightsGpu::default();
        let placeholder_dynamic_lights_buffer =
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("placeholder-dynamic-lights-buffer"),
                contents: bytemuck::bytes_of(&placeholder_dynamic_lights),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            });

        // Create camera bind group
        let camera_bind_group = Self::create_camera_bind_group(
            device,
            camera_bgl,
            &camera_buffer,
            &material_buffer,
            &lighting_buffer,
            &placeholder_ssao_view,
            &placeholder_ssao_sampler,
            &placeholder_dynamic_lights_buffer,
        );

        // Create depth texture
        let (depth_texture, depth_texture_view) =
            Self::create_depth_texture(device, depth_format, surface_width, surface_height);

        // Create instance buffer
        let (instance_buffer, instance_capacity) = Self::create_initial_instance_buffer(device);

        // Create skybox vertex buffer
        let (skybox_vertex_buffer, skybox_vertex_count) = Self::create_skybox_vertex_buffer(device);

        Self {
            camera_buffer,
            lighting_buffer,
            material_buffer,
            camera_bind_group,
            depth_texture,
            depth_texture_view,
            instance_buffer,
            instance_capacity,
            skybox_vertex_buffer,
            skybox_vertex_count,
            marker_buffers: MarkerBuffers::new(device),
        }
    }

    /// Create the camera uniform buffer.
    ///
    /// Size: 80 bytes (mat4x4 view + mat4x4 proj + vec4 cam_pos = 16+16+4 floats = 36 floats but padded to 20 floats for alignment)
    fn create_camera_buffer(device: &wgpu::Device) -> wgpu::Buffer {
        let camera_size = std::mem::size_of::<[f32; 20]>() as u64;
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera-buffer"),
            size: camera_size as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Create the lighting uniform buffer with default lighting.
    ///
    /// Size: `size_of::<LightingGpu>()`.
    fn create_lighting_buffer(device: &wgpu::Device) -> wgpu::Buffer {
        let initial_lighting = LightingGpu::default();
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("lighting-buffer"),
            contents: bytemuck::bytes_of(&initial_lighting),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        })
    }

    /// Create the initial material storage buffer with one white material.
    ///
    /// This creates a single-element material buffer so we can create the bind group
    /// immediately. It will be replaced when the app uploads real materials.
    ///
    /// Size: 32 bytes per material (2 vec4s: albedo + params)
    fn create_initial_material_buffer(device: &wgpu::Device) -> wgpu::Buffer {
        let initial_material = MaterialGpu {
            albedo: [1.0, 1.0, 1.0, 0.0],
            params: [0.0, 0.0, 0.0, 0.0],
        };
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("material-buffer-initial"),
            contents: bytemuck::bytes_of(&initial_material),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        })
    }

    /// Create the camera bind group.
    ///
    /// This combines buffers and SSAO textures:
    /// - Binding 0: Camera uniform buffer
    /// - Binding 1: Material storage buffer
    /// - Binding 2: Lighting uniform buffer
    /// - Binding 3: SSAO texture (placeholder initially)
    /// - Binding 4: SSAO sampler (placeholder initially)
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn create_camera_bind_group(
        device: &wgpu::Device,
        camera_bgl: &wgpu::BindGroupLayout,
        camera_buffer: &wgpu::Buffer,
        material_buffer: &wgpu::Buffer,
        lighting_buffer: &wgpu::Buffer,
        ssao_texture_view: &wgpu::TextureView,
        ssao_sampler: &wgpu::Sampler,
        dynamic_lights_buffer: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            layout: camera_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: camera_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: material_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: lighting_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(ssao_texture_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::Sampler(ssao_sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: dynamic_lights_buffer.as_entire_binding(),
                },
            ],
            label: Some("camera-bind-group"),
        })
    }

    /// Create the depth texture and view.
    ///
    /// Format: Depth32Float, reversed (near at 1, infinity at 0), no stencil
    /// Usage: Render attachment + texture binding (for SSAO) + copy source (for the water
    /// pass's scene depth copy)
    pub(crate) fn create_depth_texture(
        device: &wgpu::Device,
        depth_format: wgpu::TextureFormat,
        width: u32,
        height: u32,
    ) -> (wgpu::Texture, wgpu::TextureView) {
        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("depth-texture"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: depth_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let depth_view = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());
        (depth_texture, depth_view)
    }

    /// Create the initial instance buffer with one element.
    ///
    /// This creates a tiny initial buffer to avoid special cases in the rendering code.
    /// It will be resized as needed when instances are uploaded.
    ///
    /// Returns: (buffer, capacity)
    fn create_initial_instance_buffer(device: &wgpu::Device) -> (wgpu::Buffer, usize) {
        let initial_instance = GpuInstance {
            model: [[0.0; 4]; 4],
            material: 0,
            object_type: 0,
            padding: [0, 0],
        };
        let instance_buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("instance-buffer-initial"),
            contents: bytemuck::cast_slice(&[initial_instance]),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        });
        (instance_buf, 1)
    }

    /// Create the skybox vertex buffer.
    ///
    /// Generates a fullscreen quad (two triangles covering the screen) for skybox rendering.
    /// The skybox shader will project this into a sphere using the inverse view-projection matrix.
    ///
    /// Returns: (buffer, vertex_count)
    fn create_skybox_vertex_buffer(device: &wgpu::Device) -> (wgpu::Buffer, u32) {
        let (skybox_vertices, skybox_vertex_count) = Self::generate_skybox_quad();
        tracing::info!(
            count = skybox_vertex_count,
            "Generated skybox fullscreen quad vertices"
        );
        let skybox_vertex_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skybox-vertex-buffer"),
            contents: bytemuck::cast_slice(&skybox_vertices),
            usage: wgpu::BufferUsages::VERTEX,
        });
        (skybox_vertex_buffer, skybox_vertex_count)
    }

    /// Generate a fullscreen quad for skybox rendering.
    ///
    /// Returns vertices in clip space coordinates [-1, 1] covering the entire screen.
    /// Two triangles are used to form the quad.
    ///
    /// Returns: (vertices, vertex_count)
    fn generate_skybox_quad() -> (Vec<[f32; 3]>, u32) {
        let vertices = vec![
            // First triangle (bottom-left, top-left, bottom-right)
            [-1.0, -1.0, 0.0], // Bottom-left
            [-1.0, 1.0, 0.0],  // Top-left
            [1.0, -1.0, 0.0],  // Bottom-right
            // Second triangle (bottom-right, top-left, top-right)
            [1.0, -1.0, 0.0], // Bottom-right
            [-1.0, 1.0, 0.0], // Top-left
            [1.0, 1.0, 0.0],  // Top-right
        ];
        let vertex_count = vertices.len() as u32;
        (vertices, vertex_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_slots_hand_out_slot_plus_one_so_zero_names_nothing() {
        let mut slots = HandleSlots::default();

        let first = slots.insert("a");
        let second = slots.insert("b");

        assert_eq!((first, second), (1, 2));
        assert_eq!(slots.get(0), None);
        assert_eq!(slots.get(first), Some(&"a"));
        assert_eq!(slots.get(second), Some(&"b"));
    }

    #[test]
    fn handle_slots_reuse_a_freed_slot_for_the_next_insert() {
        let mut slots = HandleSlots::default();
        let first = slots.insert("a");
        let second = slots.insert("b");

        slots.remove(first);
        let third = slots.insert("c");

        assert_eq!(third, first);
        assert_eq!(slots.get(third), Some(&"c"));
        assert_eq!(slots.get(second), Some(&"b"));
        assert_eq!(slots.insert("d"), 3);
    }

    #[test]
    fn handle_slots_return_none_for_a_freed_or_unknown_handle() {
        let mut slots = HandleSlots::default();
        let handle = slots.insert("a");

        slots.remove(handle);

        assert_eq!(slots.get(handle), None);
        assert_eq!(slots.get(99), None);
    }

    #[test]
    fn handle_slots_free_a_slot_once_when_removed_twice() {
        let mut slots = HandleSlots::default();
        let first = slots.insert("a");

        slots.remove(first);
        slots.remove(first);
        slots.remove(0);
        slots.remove(99);
        let a = slots.insert("b");
        let b = slots.insert("c");

        assert_eq!((a, b), (1, 2));
        assert_eq!(slots.get(a), Some(&"b"));
    }

    #[test]
    fn test_skybox_quad_generation() {
        let (vertices, count) = ResourcePool::generate_skybox_quad();

        assert_eq!(count, 6, "Skybox quad should have 6 vertices (2 triangles)");
        assert_eq!(vertices.len(), 6);
        let corners = [
            [-1.0, -1.0, 0.0],
            [-1.0, 1.0, 0.0],
            [1.0, -1.0, 0.0],
            [1.0, 1.0, 0.0],
        ];
        for v in &vertices {
            assert!(corners.contains(v), "{v:?} is not a clip-space corner");
        }
        let omitted: Vec<[f32; 3]> = vertices
            .chunks(3)
            .map(|tri| {
                assert!(
                    tri[0] != tri[1] && tri[1] != tri[2] && tri[0] != tri[2],
                    "triangle {tri:?} repeats a corner"
                );
                *corners
                    .iter()
                    .find(|c| !tri.contains(c))
                    .expect("a triangle of distinct corners omits exactly one")
            })
            .collect();
        assert_eq!(omitted.len(), 2);
        assert!(
            omitted[0][0] != omitted[1][0] && omitted[0][1] != omitted[1][1],
            "omitted corners {omitted:?} must be diagonally opposite"
        );
    }
}
