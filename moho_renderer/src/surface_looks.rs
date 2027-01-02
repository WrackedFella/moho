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

impl LookRow {
    fn untextured(colour: [f32; 3]) -> Self {
        Self {
            colour,
            layer: NO_LAYER,
            per_metre: 1.0,
            padding: [0.0; 3],
        }
    }
}

/// A row for each look, in name order.
pub(crate) fn rows(looks: &SurfaceLooks) -> Vec<LookRow> {
    let mut next_layer = 0;
    looks
        .iter()
        .map(|look| match &look.texture {
            Some(texture) => {
                let layer = next_layer;
                next_layer += 1;
                LookRow {
                    layer,
                    per_metre: 1.0 / texture.metres,
                    ..LookRow::untextured(look.colour)
                }
            }
            None => LookRow::untextured(look.colour),
        })
        .collect()
}

/// The rows of [`rows`] with every texture dropped: the same looks in the same order with
/// their colours, for a set whose textures the GPU has no memory for.
pub(crate) fn rows_without_textures(looks: &SurfaceLooks) -> Vec<LookRow> {
    looks
        .iter()
        .map(|look| LookRow::untextured(look.colour))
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
        let mut images = layers(looks);
        if images.is_empty() {
            images.push(blank_image());
        }
        let texture = if let Some(texture) = create_layers(device, &images) {
            write_layers(queue, &texture, &images);
            texture
        } else {
            tracing::error!(
                textures = images.len(),
                side = images[0].size()[0],
                "no GPU memory for the surface look textures; the looks apply with their colours only"
            );
            rows = rows_without_textures(looks);
            let blank = [blank_image()];
            let texture = create_layers(device, &blank)
                .expect("a 1x1 single-layer texture fits in GPU memory");
            write_layers(queue, &texture, &blank);
            texture
        };
        if rows.is_empty() {
            rows.push(LookRow::untextured([0.0; 3]));
        }
        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("surface-look-rows"),
            contents: bytemuck::cast_slice(&rows),
            usage: wgpu::BufferUsages::STORAGE,
        });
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

fn blank_image() -> Arc<Rgba8Image> {
    Arc::new(Rgba8Image::new([1, 1], vec![[255; 4]]).expect("1x1 with one pixel"))
}

/// An empty array texture sized for `images` (all one square size, as a `SurfaceLooks`
/// set guarantees), one layer each, with the full mip chain; `None` when the device is
/// out of memory. The error scope is closed before any pixel is written, so a failed
/// allocation never reaches wgpu's uncaptured-error handler, which panics.
fn create_layers(device: &wgpu::Device, images: &[Arc<Rgba8Image>]) -> Option<wgpu::Texture> {
    let mut descriptor = crate::textures::texture_descriptor(&images[0]);
    descriptor.label = Some("surface-look-textures");
    descriptor.size.depth_or_array_layers =
        u32::try_from(images.len()).expect("a set holds at most MAX_LOOKS layers");
    let scope = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let texture = device.create_texture(&descriptor);
    let failure = crate::block_on::block_on(scope.pop());
    failure.is_none().then_some(texture)
}

fn write_layers(queue: &wgpu::Queue, texture: &wgpu::Texture, images: &[Arc<Rgba8Image>]) {
    for (layer, image) in (0u32..).zip(images) {
        crate::textures::write_mips(queue, texture, image, layer);
    }
}

#[cfg(test)]
mod tests;
