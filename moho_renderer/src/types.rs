use std::ops::Range;

/// Vertex data for rendering.
///
/// Field order here is load-bearing: `pipeline::create_main_render_pipeline`'s
/// `vertex_attr_array!` computes each attribute's byte offset by summing the
/// preceding attributes' sizes in the order they're listed, so that list must
/// match this struct's field order exactly (no gaps) for the GPU to read the
/// right bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub ao: f32,
    pub geometry_type: u32,
    pub light_level: f32,
    /// Per-vertex RGB block-light, each channel 0..=1 (raw value / 15).
    pub block_light_rgb: [f32; 3],
    /// Per-vertex sky-exposure factor (0.0 = underground, 1.0 = open sky).
    pub sky_exposed: f32,
    /// Material-table index; `NO_VERTEX_MATERIAL` defers to the instance's material.
    pub material: u32,
    /// Base-colour texture coordinates; `[0, 0]` samples white on the default texture.
    pub uv: [f32; 2],
}

/// Vertex `material` value meaning "draw in the instance's material".
pub(crate) const NO_VERTEX_MATERIAL: u32 = u32::MAX;

/// GPU-side per-instance data: model matrix + material index + object type
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GpuInstance {
    pub model: [[f32; 4]; 4],
    pub material: u32,
    pub object_type: u32,
    pub padding: [u32; 2],
}

/// Where a draw reads its vertices from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VertexSource {
    /// The mesh's own vertex buffer.
    Mesh,
    /// The frame vertex arena, from vertex `first_vertex`: the mesh skinned in a placement's pose.
    Arena { first_vertex: u32 },
}

impl VertexSource {
    /// The bytes of the frame arena holding `vertex_count` vertices of this source; `None`
    /// for a draw that reads the mesh buffer.
    pub(crate) fn arena_bytes(&self, vertex_count: u32) -> Option<Range<u64>> {
        match *self {
            Self::Mesh => None,
            Self::Arena { first_vertex } => {
                let stride = size_of::<Vertex>() as u64;
                let start = u64::from(first_vertex) * stride;
                Some(start..start + u64::from(vertex_count) * stride)
            }
        }
    }
}

/// Which passes a draw is in. An enum rather than two flags, so "in no pass" cannot be
/// expressed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Passes {
    /// Drawn in view and casts a shadow.
    Both,
    /// Drawn in view, casts no shadow.
    MainOnly,
    /// Casts a shadow, not drawn in view.
    ShadowOnly,
    /// Drawn and casting a shadow everywhere but in the main view itself.
    HiddenInMainView,
}

impl Passes {
    /// Whether a draw of this kind is recorded in `pass`. Reflections draw what the main view
    /// draws and what it leaves out. Matches on the pass with no catch-all, so a pass added
    /// later must say what it leaves out.
    pub(crate) fn drawn_in(self, pass: DrawPass) -> bool {
        match pass {
            DrawPass::Main => matches!(self, Self::Both | Self::MainOnly),
            DrawPass::Shadow => !matches!(self, Self::MainOnly),
            DrawPass::PlanarReflection => !matches!(self, Self::ShadowOnly),
        }
    }
}

/// A pass the renderer records draws in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawPass {
    Main,
    Shadow,
    PlanarReflection,
}

impl DrawPass {
    /// Whether retained instance sets (scatter) are drawn in this pass: the main pass only.
    pub(crate) fn draws_retained_sets(self) -> bool {
        matches!(self, Self::Main)
    }
}

/// A queued draw of `range` of a retained instance set with `mesh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RetainedDraw {
    pub(crate) mesh: u32,
    pub(crate) set: u32,
    pub(crate) range: Range<u32>,
    /// How many ordinary draws were queued before this one; it is recorded after them and
    /// before the next, so a scene queued opaque, scatter, transparent draws in that order.
    pub(crate) after: usize,
}

/// Why a retained draw was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RetainedDrawRefusal {
    /// The set is not registered.
    UnknownSet,
    /// The range is reversed or ends past the set's `count`.
    RangePastSet { count: u32 },
}

/// Check `range` against the set it draws: `set_count` is the set's instance count, or
/// `None` when the set is not registered.
pub(crate) fn check_retained_range(
    set_count: Option<u32>,
    range: &Range<u32>,
) -> Result<(), RetainedDrawRefusal> {
    let count = set_count.ok_or(RetainedDrawRefusal::UnknownSet)?;
    if range.start > range.end || range.end > count {
        return Err(RetainedDrawRefusal::RangePastSet { count });
    }
    Ok(())
}

/// The end of the run of `retained[recorded..]` due before ordinary draw `draw_index`
/// (those queued after at most `draw_index` ordinary draws). Retained draws are queued in
/// order, so `after` never decreases along the slice. Pass `usize::MAX` for those left
/// once every ordinary draw is recorded.
pub(crate) fn retained_due(retained: &[RetainedDraw], recorded: usize, draw_index: usize) -> usize {
    recorded
        + retained[recorded..]
            .iter()
            .take_while(|draw| draw.after <= draw_index)
            .count()
}

/// How a draw's colour is worked out in the main pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shading {
    /// From the instance's material and the draw's base-colour texture.
    Material,
    /// From the look whose index the instance's `object_type` carries.
    SurfaceLook,
}

/// What a queued draw binds: its mesh (always the index buffer), the vertex source, the
/// base-colour texture of the main pass and how it is shaded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrawKey {
    pub(crate) mesh: u32,
    pub(crate) texture: u32,
    pub(crate) source: VertexSource,
    pub(crate) passes: Passes,
    pub(crate) shading: Shading,
}

impl DrawKey {
    /// A draw of `mesh` reading the arena from vertex `first_vertex`.
    pub(crate) fn skinned(mesh: u32, texture: u32, first_vertex: u32) -> Self {
        Self {
            mesh,
            texture,
            source: VertexSource::Arena { first_vertex },
            passes: Passes::Both,
            shading: Shading::Material,
        }
    }

    /// The vertices this draw reads: the mesh's buffer, or its slice of `arena`. `None` when
    /// the draw reads the arena and there is none.
    pub(crate) fn vertex_slice<'a>(
        &self,
        mesh: &'a MeshEntry,
        arena: Option<&'a wgpu::Buffer>,
    ) -> Option<wgpu::BufferSlice<'a>> {
        match self.source.arena_bytes(mesh.vertex_count) {
            None => Some(mesh.buffer.slice(..)),
            Some(bytes) => arena.map(|arena| arena.slice(bytes)),
        }
    }
}

/// Per-mesh GPU data with optional index buffer
#[derive(Debug)]
pub struct MeshEntry {
    pub buffer: wgpu::Buffer,
    pub vertex_count: u32,
    pub index_buffer: Option<wgpu::Buffer>,
    pub index_count: u32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pipeline::MAIN_VERTEX_ATTRIBUTES;
    use std::mem::{offset_of, size_of};

    #[test]
    fn each_kind_of_draw_is_recorded_in_its_own_passes() {
        let kinds = [
            (Passes::Both, [true, true, true]),
            (Passes::MainOnly, [true, false, true]),
            (Passes::ShadowOnly, [false, true, false]),
            (Passes::HiddenInMainView, [false, true, true]),
        ];
        let passes = [DrawPass::Main, DrawPass::Shadow, DrawPass::PlanarReflection];

        for (kind, drawn) in kinds {
            for (pass, expected) in passes.into_iter().zip(drawn) {
                assert_eq!(kind.drawn_in(pass), expected, "{kind:?} in {pass:?}");
            }
        }
    }

    #[test]
    fn retained_sets_draw_in_the_main_pass_and_neither_shadow_nor_reflection() {
        let passes = [
            (DrawPass::Main, true),
            (DrawPass::Shadow, false),
            (DrawPass::PlanarReflection, false),
        ];

        for (pass, retained) in passes {
            assert_eq!(pass.draws_retained_sets(), retained, "{pass:?}");
        }
    }

    fn retained_after(after: usize) -> RetainedDraw {
        RetainedDraw {
            mesh: 0,
            set: 1,
            range: 0..1,
            after,
        }
    }

    #[test]
    fn retained_draws_are_due_before_the_ordinary_draw_at_their_boundary() {
        let retained = [retained_after(0), retained_after(2), retained_after(2)];

        assert_eq!(retained_due(&retained, 0, 0), 1);
        assert_eq!(retained_due(&retained, 1, 1), 1);
        assert_eq!(retained_due(&retained, 1, 2), 3);
    }

    #[test]
    fn retained_draws_queued_after_every_ordinary_draw_are_due_only_at_the_end() {
        let retained = [retained_after(3)];

        assert_eq!(retained_due(&retained, 0, 2), 0);
        assert_eq!(retained_due(&retained, 0, usize::MAX), 1);
    }

    #[test]
    fn retained_due_with_nothing_queued_is_the_recorded_count() {
        assert_eq!(retained_due(&[], 0, usize::MAX), 0);
    }

    #[test]
    fn a_retained_range_within_the_set_is_accepted() {
        for range in [0..4, 1..3, 4..4, 0..0] {
            assert_eq!(check_retained_range(Some(4), &range), Ok(()), "{range:?}");
        }
    }

    #[test]
    fn a_retained_range_past_the_set_is_refused() {
        assert_eq!(
            check_retained_range(Some(4), &(0..5)),
            Err(RetainedDrawRefusal::RangePastSet { count: 4 })
        );
        assert_eq!(
            check_retained_range(Some(4), &(5..6)),
            Err(RetainedDrawRefusal::RangePastSet { count: 4 })
        );
    }

    #[test]
    fn a_reversed_retained_range_is_refused() {
        let range = Range { start: 3, end: 1 };

        assert_eq!(
            check_retained_range(Some(4), &range),
            Err(RetainedDrawRefusal::RangePastSet { count: 4 })
        );
    }

    #[test]
    fn a_retained_range_of_an_unregistered_set_is_refused() {
        assert_eq!(
            check_retained_range(None, &(0..1)),
            Err(RetainedDrawRefusal::UnknownSet)
        );
    }

    #[test]
    fn vertex_layout_matches_the_main_pipeline_attributes() {
        let fields = [
            (
                0,
                offset_of!(Vertex, position),
                wgpu::VertexFormat::Float32x3,
            ),
            (1, offset_of!(Vertex, normal), wgpu::VertexFormat::Float32x3),
            (2, offset_of!(Vertex, ao), wgpu::VertexFormat::Float32),
            (
                3,
                offset_of!(Vertex, geometry_type),
                wgpu::VertexFormat::Uint32,
            ),
            (
                10,
                offset_of!(Vertex, light_level),
                wgpu::VertexFormat::Float32,
            ),
            (
                11,
                offset_of!(Vertex, block_light_rgb),
                wgpu::VertexFormat::Float32x3,
            ),
            (
                12,
                offset_of!(Vertex, sky_exposed),
                wgpu::VertexFormat::Float32,
            ),
            (13, offset_of!(Vertex, material), wgpu::VertexFormat::Uint32),
            (14, offset_of!(Vertex, uv), wgpu::VertexFormat::Float32x2),
        ];

        let attributes: Vec<_> = MAIN_VERTEX_ATTRIBUTES
            .iter()
            .map(|a| (a.shader_location, a.offset as usize, a.format))
            .collect();

        assert_eq!(
            size_of::<Vertex>(),
            64,
            "documented in the GPU ABI reference"
        );
        assert_eq!(offset_of!(Vertex, uv), 56, "the uv closes the vertex");
        assert_eq!(attributes, fields);
    }
}
