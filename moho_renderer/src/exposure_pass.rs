//! Luminance histogram pass and its non-blocking readback.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::exposure::{HISTOGRAM_BINS, HISTOGRAM_MAX_LOG2, HISTOGRAM_MIN_LOG2};

/// Staging buffers the histogram is read back through.
pub(crate) const READBACK_SLOTS: usize = 3;

/// Size of the histogram buffer: one `u32` count per bin.
const HISTOGRAM_BYTES: u64 = (HISTOGRAM_BINS * std::mem::size_of::<u32>()) as u64;

/// Threads per workgroup side (`@workgroup_size` in `luminance_histogram.wgsl`).
const WORKGROUP_SIDE: u32 = 16;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Free,
    /// Holds the acquire sequence number, so the newest ready slot can be told apart.
    InFlight(u64),
    Ready(u64),
}

/// Bookkeeping for the readback staging slots: each is free, in flight (copied into, not
/// yet mapped) or ready (mapped, holding a histogram).
pub(crate) struct ReadbackRing {
    slots: [Slot; READBACK_SLOTS],
    next_sequence: u64,
    /// Sequence of the histogram last handed back; older ones that become ready later are stale.
    last_taken: Option<u64>,
}

impl ReadbackRing {
    /// A ring with every slot free.
    pub(crate) fn new() -> Self {
        Self {
            slots: [Slot::Free; READBACK_SLOTS],
            next_sequence: 0,
            last_taken: None,
        }
    }

    /// Takes a free slot to copy this frame's histogram into and marks it in flight;
    /// `None` when every slot is busy, so the frame skips the copy instead of stalling.
    pub(crate) fn acquire(&mut self) -> Option<usize> {
        let slot = self.slots.iter().position(|&s| s == Slot::Free)?;
        self.slots[slot] = Slot::InFlight(self.next_sequence);
        self.next_sequence += 1;
        Some(slot)
    }

    /// Marks an in-flight `slot` as mapped and ready to read.
    pub(crate) fn mark_ready(&mut self, slot: usize) {
        debug_assert!(
            matches!(self.slots[slot], Slot::InFlight(_)),
            "only an in-flight slot is mapped; slot {slot} was not in flight"
        );
        if let Slot::InFlight(sequence) = self.slots[slot] {
            self.slots[slot] = Slot::Ready(sequence);
        }
    }

    /// Frees an in-flight `slot` whose mapping failed, so it can be copied into again.
    pub(crate) fn release(&mut self, slot: usize) {
        if let Slot::InFlight(_) = self.slots[slot] {
            self.slots[slot] = Slot::Free;
        }
    }

    /// Hands back the ready slot acquired most recently, and frees it along with every
    /// older ready slot; `None` when none is ready or every ready one is older than the
    /// histogram already handed back (a map callback can land out of order).
    pub(crate) fn take_newest(&mut self) -> Option<usize> {
        let newest = (0..READBACK_SLOTS)
            .filter_map(|slot| match self.slots[slot] {
                Slot::Ready(sequence) => Some((sequence, slot)),
                _ => None,
            })
            .max();
        for slot in &mut self.slots {
            if let Slot::Ready(_) = slot {
                *slot = Slot::Free;
            }
        }
        let (sequence, slot) = newest?;
        if self.last_taken.is_some_and(|taken| sequence < taken) {
            return None;
        }
        self.last_taken = Some(sequence);
        Some(slot)
    }
}

/// What a staging slot's map callback reported, read back on the render thread.
const MAP_PENDING: u8 = 0;
const MAP_DONE: u8 = 1;
const MAP_FAILED: u8 = 2;

/// The luminance histogram compute pass over the HDR target, and the staging ring that
/// reads its result back without stalling the frame.
pub(crate) struct ExposurePass {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    bind_group: wgpu::BindGroup,
    histogram: wgpu::Buffer,
    staging: [wgpu::Buffer; READBACK_SLOTS],
    ring: ReadbackRing,
    /// Set by each slot's map callback (`MAP_*`), which may run on any thread.
    map_results: Arc<[AtomicU8; READBACK_SLOTS]>,
}

impl ExposurePass {
    /// Builds the pass reading the HDR target viewed by `hdr`.
    pub(crate) fn new(device: &wgpu::Device, hdr: &wgpu::TextureView) -> Self {
        let bind_group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("luminance-histogram-bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: false },
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(HISTOGRAM_BYTES),
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("luminance-histogram-pipeline-layout"),
            bind_group_layouts: &[Some(&bind_group_layout)],
            immediate_size: 0,
        });
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("luminance-histogram-shader"),
            source: wgpu::ShaderSource::Wgsl(
                crate::pipeline::luminance_histogram_shader_source().into(),
            ),
        });
        let constants = [
            ("histogram_bins", HISTOGRAM_BINS as f64),
            ("histogram_min_log2", f64::from(HISTOGRAM_MIN_LOG2)),
            ("histogram_max_log2", f64::from(HISTOGRAM_MAX_LOG2)),
        ];
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("luminance-histogram-pipeline"),
            layout: Some(&layout),
            module: &shader,
            entry_point: Some("cs_histogram"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants: &constants,
                ..Default::default()
            },
            cache: None,
        });
        let histogram = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("luminance-histogram"),
            size: HISTOGRAM_BYTES,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let staging = std::array::from_fn(|_| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("luminance-histogram-readback"),
                size: HISTOGRAM_BYTES,
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });
        let bind_group = Self::create_bind_group(device, &bind_group_layout, hdr, &histogram);
        Self {
            pipeline,
            bind_group_layout,
            bind_group,
            histogram,
            staging,
            ring: ReadbackRing::new(),
            map_results: Arc::new(std::array::from_fn(|_| AtomicU8::new(MAP_PENDING))),
        }
    }

    fn create_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        hdr: &wgpu::TextureView,
        histogram: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("luminance-histogram-bind-group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(hdr),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: histogram.as_entire_binding(),
                },
            ],
        })
    }

    /// Points the pass at a recreated HDR target.
    pub(crate) fn rebind(&mut self, device: &wgpu::Device, hdr: &wgpu::TextureView) {
        self.bind_group =
            Self::create_bind_group(device, &self.bind_group_layout, hdr, &self.histogram);
    }

    /// When a staging slot is free, records the histogram of a `width` x `height` HDR target
    /// and its copy into that slot, mapped once the encoder's commands are submitted; with
    /// every slot in flight the frame records nothing, since no result could be read.
    pub(crate) fn record(
        &mut self,
        encoder: &mut wgpu::CommandEncoder,
        (width, height): (u32, u32),
    ) {
        let Some(slot) = self.ring.acquire() else {
            tracing::trace!("every histogram readback slot is in flight; skipping the pass");
            return;
        };
        encoder.clear_buffer(&self.histogram, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("luminance-histogram-pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.dispatch_workgroups(
                width.div_ceil(WORKGROUP_SIDE),
                height.div_ceil(WORKGROUP_SIDE),
                1,
            );
        }
        let staging = &self.staging[slot];
        encoder.copy_buffer_to_buffer(&self.histogram, 0, staging, 0, HISTOGRAM_BYTES);
        let map_results = Arc::clone(&self.map_results);
        encoder.map_buffer_on_submit(staging, wgpu::MapMode::Read, .., move |result| {
            let state = match result {
                Ok(()) => MAP_DONE,
                Err(error) => {
                    tracing::warn!(%error, slot, "histogram readback failed to map");
                    MAP_FAILED
                }
            };
            map_results[slot].store(state, Ordering::Release);
        });
    }

    /// The newest histogram mapped since the last call, unmapping every mapped slot;
    /// `None` when none has arrived. Map callbacks run only in `Device::poll` or
    /// `Queue::submit`, so poll the device first.
    pub(crate) fn take_histogram(&mut self) -> Option<[u32; HISTOGRAM_BINS]> {
        let mut mapped = [false; READBACK_SLOTS];
        for (slot, result) in self.map_results.iter().enumerate() {
            match result.swap(MAP_PENDING, Ordering::Acquire) {
                MAP_DONE => {
                    self.ring.mark_ready(slot);
                    mapped[slot] = true;
                }
                MAP_FAILED => self.ring.release(slot),
                _ => {}
            }
        }
        let histogram = self.ring.take_newest().and_then(|newest| {
            match self.staging[newest].slice(..).get_mapped_range() {
                Ok(view) => Some(bytemuck::pod_read_unaligned(&view)),
                Err(error) => {
                    tracing::warn!(%error, slot = newest, "histogram readback was not readable");
                    None
                }
            }
        });
        for (slot, buffer) in self.staging.iter().enumerate() {
            if mapped[slot] {
                buffer.unmap();
            }
        }
        histogram
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_skips_when_every_slot_is_in_flight() {
        let mut ring = ReadbackRing::new();
        let claimed: Vec<_> = (0..READBACK_SLOTS).map(|_| ring.acquire()).collect();

        let fourth = ring.acquire();

        assert!(claimed.iter().all(Option::is_some), "{claimed:?}");
        let mut slots: Vec<_> = claimed.into_iter().flatten().collect();
        slots.sort_unstable();
        slots.dedup();
        assert_eq!(
            slots.len(),
            READBACK_SLOTS,
            "each acquire gets its own slot"
        );
        assert_eq!(fourth, None, "no free slot: skip the copy");
        assert_eq!(ring.take_newest(), None, "in flight is not ready");
    }

    #[test]
    fn ring_hands_back_the_newest_ready_slot() {
        let mut ring = ReadbackRing::new();
        let oldest = ring.acquire().expect("free slot");
        let newer = ring.acquire().expect("free slot");
        let in_flight = ring.acquire().expect("free slot");
        ring.mark_ready(oldest);
        ring.mark_ready(newer);

        let taken = ring.take_newest();

        assert_eq!(taken, Some(newer));
        assert_eq!(
            ring.take_newest(),
            None,
            "nothing stale is handed back twice"
        );
        let freed: Vec<_> = (0..2).filter_map(|_| ring.acquire()).collect();
        assert_eq!(freed.len(), 2, "both ready slots are free again");
        assert!(!freed.contains(&in_flight), "the in-flight slot stays busy");
        assert_eq!(ring.acquire(), None);
    }

    #[test]
    fn ring_frees_a_slot_whose_mapping_failed() {
        let mut ring = ReadbackRing::new();
        let slots: Vec<_> = (0..READBACK_SLOTS).filter_map(|_| ring.acquire()).collect();
        assert_eq!(ring.acquire(), None);

        ring.release(slots[1]);

        assert_eq!(
            ring.acquire(),
            Some(slots[1]),
            "the failed slot is reusable"
        );
        assert_eq!(ring.acquire(), None, "the others stay in flight");
    }

    #[test]
    fn ring_release_leaves_a_ready_slot_alone() {
        let mut ring = ReadbackRing::new();
        let slot = ring.acquire().expect("free slot");
        ring.mark_ready(slot);

        ring.release(slot);

        assert_eq!(ring.take_newest(), Some(slot), "still ready after release");
    }

    #[test]
    fn ring_discards_a_histogram_older_than_the_one_already_taken() {
        let mut ring = ReadbackRing::new();
        let older = ring.acquire().expect("free slot");
        let newer = ring.acquire().expect("free slot");
        ring.mark_ready(newer);
        assert_eq!(ring.take_newest(), Some(newer));

        ring.mark_ready(older);

        assert_eq!(
            ring.take_newest(),
            None,
            "a stale histogram is not handed back"
        );
        let freed: Vec<_> = (0..READBACK_SLOTS).filter_map(|_| ring.acquire()).collect();
        assert_eq!(freed.len(), READBACK_SLOTS, "the stale slot is free again");
    }
}
