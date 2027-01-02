//! The surface looks on the GPU: one table of looks and one texture array, bound for every
//! draw of a surface with a look.

use crate::textures::{mip_chain, sampler_descriptor, texture_descriptor};
use moho_render_api::{InstanceGpu, Rgba8Image, SurfaceLooks};
use wgpu::util::DeviceExt;

/// First bit of an instance's `object_type` that holds its look's index; the bits below keep
/// the object type and its flags. Mirrors `LOOK_SHIFT` in `surface_look.wgsl`.
pub(crate) const LOOK_SHIFT: u32 = 16;
/// `layer` of a look without a texture.
const NO_LAYER: u32 = u32::MAX;

/// A look as `surface_look.wgsl` reads it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
struct SurfaceLookGpu {
    colour: [f32; 3],
    tiles_per_metre: f32,
    layer: u32,
    padding: [u32; 3],
}

/// `instance` drawn with the look at index `look`.
pub(crate) fn with_look(mut instance: InstanceGpu, look: u32) -> InstanceGpu {
    instance.object_type |= look << LOOK_SHIFT;
    instance
}

/// The table's rows in look order, and the images of the array's layers in layer order.
fn rows_and_layers(looks: &SurfaceLooks) -> (Vec<SurfaceLookGpu>, Vec<&Rgba8Image>) {
    let mut layers = Vec::new();
    let rows = looks
        .iter()
        .map(|look| {
            let (layer, tiles_per_metre) = match &look.texture {
                Some(texture) => {
                    layers.push(texture.image.as_ref());
                    (layers.len() as u32 - 1, 1.0 / texture.metres)
                }
                None => (NO_LAYER, 0.0),
            };
            SurfaceLookGpu {
                colour: look.colour,
                tiles_per_metre,
                layer,
                padding: [0; 3],
            }
        })
        .collect();
    (rows, layers)
}

pub(crate) struct SurfaceLookTable {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bind_group: wgpu::BindGroup,
}

impl SurfaceLookTable {
    /// A table holding no looks, bound through `layout` (group 3 of the surface pipelines).
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: wgpu::BindGroupLayout,
    ) -> Self {
        let sampler = device.create_sampler(&sampler_descriptor());
        let bind_group = upload(device, queue, &layout, &sampler, &SurfaceLooks::default());
        Self {
            layout,
            sampler,
            bind_group,
        }
    }

    /// Replace every look.
    pub(crate) fn set(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, looks: &SurfaceLooks) {
        self.bind_group = upload(device, queue, &self.layout, &self.sampler, looks);
    }

    pub(crate) fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    layout: &wgpu::BindGroupLayout,
    sampler: &wgpu::Sampler,
    looks: &SurfaceLooks,
) -> wgpu::BindGroup {
    let (mut rows, mut layers) = rows_and_layers(looks);
    // A binding cannot be empty: with no looks, or none textured, nothing reads these.
    let blank = Rgba8Image::new([1, 1], vec![[255; 4]]).expect("1x1 with one pixel");
    if rows.is_empty() {
        rows.push(bytemuck::Zeroable::zeroed());
    }
    if layers.is_empty() {
        layers.push(&blank);
    }
    let table = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("surface-looks"),
        contents: bytemuck::cast_slice(&rows),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let mut descriptor = texture_descriptor(layers[0]);
    descriptor.label = Some("surface-look-textures");
    descriptor.size.depth_or_array_layers = layers.len() as u32;
    let texture = device.create_texture(&descriptor);
    for (layer, image) in (0u32..).zip(&layers) {
        for (level, mip) in (0u32..).zip(mip_chain(image)) {
            let [width, height] = mip.size();
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: level,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                mip.pixels().as_flattened(),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * width),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    });
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("surface-looks-bind-group"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: table.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&view),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

#[cfg(test)]
mod tests;
