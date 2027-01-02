//! The renderer's form of a set of surface looks: the rows the shader reads and the
//! texture array layers.

use bytemuck::{Pod, Zeroable};
use moho_render_api::{Rgba8Image, SurfaceLooks};
use std::sync::Arc;
use wgpu::util::DeviceExt;

/// Bit position of a look's index in an instance's `object_type`.
pub(crate) const LOOK_SHIFT: u32 = 16;

/// The `layer` of a look without a texture.
pub(crate) const NO_LAYER: u32 = u32::MAX;

/// One look as the fragment shader's `SurfaceLook` reads it.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub(crate) struct LookRow {
    colour: [f32; 3],
    layer: u32,
    per_metre: f32,
    padding: [f32; 3],
}

/// A row for each look, in name order.
pub(crate) fn rows(looks: &SurfaceLooks) -> Vec<LookRow> {
    let mut next_layer = 0;
    looks
        .iter()
        .map(|look| {
            let (layer, per_metre) = match &look.texture {
                Some(texture) => {
                    let layer = next_layer;
                    next_layer += 1;
                    (layer, 1.0 / texture.metres)
                }
                None => (NO_LAYER, 1.0),
            };
            LookRow {
                colour: look.colour,
                layer,
                per_metre,
                padding: [0.0; 3],
            }
        })
        .collect()
}

/// The textures of the looks that have one, in layer order.
pub(crate) fn layers(looks: &SurfaceLooks) -> Vec<Arc<Rgba8Image>> {
    looks
        .iter()
        .filter_map(|look| look.texture.as_ref())
        .map(|texture| Arc::clone(&texture.image))
        .collect()
}

/// `object_type` with the look index carried in its bits from [`LOOK_SHIFT`] up.
pub(crate) fn object_type_with_look(object_type: u32, look: u32) -> u32 {
    object_type | (look << LOOK_SHIFT)
}

/// The GPU side of the looks: group 3 of the surface pipelines. With no looks, or none
/// textured, a blank row and a 1x1 layer fill the bindings.
pub(crate) struct LookTable {
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bind_group: wgpu::BindGroup,
    /// Held so the bind group's resources live as long as it does.
    _buffer: wgpu::Buffer,
    _texture: wgpu::Texture,
}

impl LookTable {
    /// A table holding no looks, bound through `layout`.
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: wgpu::BindGroupLayout,
    ) -> Self {
        let sampler = device.create_sampler(&crate::textures::sampler_descriptor());
        Self::build(device, queue, layout, sampler, &SurfaceLooks::default())
    }

    /// Replace every look with `looks`, uploading the rows and every texture whole.
    pub(crate) fn replace(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        looks: &SurfaceLooks,
    ) {
        *self = Self::build(
            device,
            queue,
            self.layout.clone(),
            self.sampler.clone(),
            looks,
        );
    }

    pub(crate) fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }

    fn build(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layout: wgpu::BindGroupLayout,
        sampler: wgpu::Sampler,
        looks: &SurfaceLooks,
    ) -> Self {
        let mut rows = rows(looks);
        if rows.is_empty() {
            rows.push(LookRow {
                colour: [0.0; 3],
                layer: NO_LAYER,
                per_metre: 1.0,
                padding: [0.0; 3],
            });
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("surface-look-rows"),
            contents: bytemuck::cast_slice(&rows),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let mut images = layers(looks);
        if images.is_empty() {
            let blank = Rgba8Image::new([1, 1], vec![[255; 4]]).expect("1x1 with one pixel");
            images.push(Arc::new(blank));
        }
        let texture = upload_layers(device, queue, &images);
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("surface-look-bind-group"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });
        Self {
            layout,
            sampler,
            bind_group,
            _buffer: buffer,
            _texture: texture,
        }
    }
}

/// One array texture holding `images` (all one square size, as a `SurfaceLooks` set
/// guarantees), one layer each, with the full mip chain.
fn upload_layers(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    images: &[Arc<Rgba8Image>],
) -> wgpu::Texture {
    let mut descriptor = crate::textures::texture_descriptor(&images[0]);
    descriptor.label = Some("surface-look-textures");
    descriptor.size.depth_or_array_layers =
        u32::try_from(images.len()).expect("a set holds at most MAX_LOOKS layers");
    let texture = device.create_texture(&descriptor);
    for (layer, image) in (0u32..).zip(images) {
        for (level, mip) in (0u32..).zip(crate::textures::mip_chain(image)) {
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
    texture
}

#[cfg(test)]
mod tests;
