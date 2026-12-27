//! Scatter on screen: retained per-cell instance sets, chosen and culled each frame.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::{Affine3A, Mat4};
use moho_level::{CellCoord, ScatterField, ScatterInstance};
use moho_render_api::{InstanceGpu, ViewCamera, WorldMeshId};

use crate::gpu_types::OBJECT_FADES;
use crate::{RendererBackend, WorldMeshes, detail};
use cull::{Bounds, MAX_CELL_BUILDS_PER_FRAME, SCOPING_IN_CELL_BUILDS_PER_FRAME};

mod cull;

/// The aspect (width over height) the culling frustum is built with. The scene does not
/// know the surface's, so it takes the widest it supports: a narrower view only draws a
/// few cells beside it that the GPU clips.
const CULL_ASPECT: f32 = 32.0 / 9.0;

/// One (rule, piece) of the field as the game draws it.
#[derive(Clone, Debug)]
pub struct ScatterPieceDraw {
    pub rule: String,
    pub piece: usize,
    /// The game's movable meshes with their node transform and material.
    pub parts: Vec<(WorldMeshId, Affine3A, u32)>,
    /// Piece bound in metres; grows cell boxes for culling.
    pub radius: f32,
}

/// The distance band, in metres, over which scatter dissolves: opaque below `start`, gone
/// at `end`.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FadeBand {
    start: f32,
    end: f32,
}

/// Why a [`FadeBand`] was refused.
#[derive(Debug, thiserror::Error, PartialEq)]
#[non_exhaustive]
pub enum FadeBandError {
    /// The ends are not finite, or `0 <= start < end` does not hold.
    #[error("fade band {start}..{end} must be finite with 0 <= start < end")]
    Invalid { start: f32, end: f32 },
}

impl FadeBand {
    /// A band from `start` to `end`; both finite with `0 <= start < end`.
    pub fn new(start: f32, end: f32) -> Result<Self, FadeBandError> {
        if start.is_finite() && end.is_finite() && 0.0 <= start && start < end {
            Ok(Self { start, end })
        } else {
            Err(FadeBandError::Invalid { start, end })
        }
    }

    pub fn start(&self) -> f32 {
        self.start
    }

    pub fn end(&self) -> f32 {
        self.end
    }
}

impl Default for FadeBand {
    /// 40 to 60 m.
    fn default() -> Self {
        Self {
            start: 40.0,
            end: 60.0,
        }
    }
}

/// How much scatter is drawn, and how far: the graphics setting for the scatter layer.
///
/// The field is placed once at [`Self::PLACED_DENSITY_SCALE`]; a lower level draws the
/// lowest-ranked share of each cell, so its pieces are a subset of the next level's.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ScatterDetail {
    Low,
    Medium,
    #[default]
    High,
    Ultra,
}

impl ScatterDetail {
    /// The density scale the game builds its field with: the densest level's.
    pub const PLACED_DENSITY_SCALE: f32 = 2.0;

    /// Every level, lowest first: the order of [`BuiltPart`]'s counts.
    pub(crate) const ALL: [Self; 4] = [Self::Low, Self::Medium, Self::High, Self::Ultra];

    /// The multiple of a rule's density this level draws.
    pub fn density_scale(self) -> f32 {
        match self {
            Self::Low => 0.5,
            Self::Medium => 0.75,
            Self::High => 1.0,
            Self::Ultra => Self::PLACED_DENSITY_SCALE,
        }
    }

    /// The distance band this level fades over.
    pub fn fade(self) -> FadeBand {
        let (start, end) = match self {
            Self::Low => (20.0, 30.0),
            Self::Medium => (30.0, 45.0),
            Self::High => (40.0, 60.0),
            Self::Ultra => (60.0, 90.0),
        };
        FadeBand { start, end }
    }

    /// The level for a prefs quality, 1 (Low) to 4 (Ultra); 0 and values above 4 clamp.
    pub fn from_quality(quality: u32) -> Self {
        match quality {
            0 | 1 => Self::Low,
            2 => Self::Medium,
            3 => Self::High,
            _ => Self::Ultra,
        }
    }

    /// The share of a placed cell this level draws.
    fn share(self) -> f32 {
        self.density_scale() / Self::PLACED_DENSITY_SCALE
    }
}

#[derive(Debug)]
struct BuiltPart {
    mesh: WorldMeshId,
    set: u32,
    /// Every placed instance of the set.
    count: u32,
    /// How many instances each level draws, by [`ScatterDetail`] order.
    level_counts: [u32; 4],
}

impl BuiltPart {
    /// The instances to draw at `detail`; all of them while no level is set.
    fn drawn_at(&self, detail: Option<ScatterDetail>) -> u32 {
        detail.map_or(self.count, |level| self.level_counts[level as usize])
    }
}

#[derive(Debug)]
struct BuiltCell {
    bounds: Bounds,
    parts: Vec<BuiltPart>,
}

/// Scatter cells built from a field, drawn through retained instance sets.
pub struct ScatterLayer {
    field: Option<Arc<ScatterField>>,
    pieces: Vec<ScatterPieceDraw>,
    /// The largest piece radius, which grows every cell box.
    grow: f32,
    fade: FadeBand,
    /// `None` until a game sets one: every placed piece is drawn.
    detail: Option<ScatterDetail>,
    enabled: bool,
    reference_fov: Option<f32>,
    built: BTreeMap<CellCoord, BuiltCell>,
    /// Sets of a replaced or cleared field, freed on the next frame.
    retired: Vec<u32>,
    /// No frame has built from the field yet, so every cell in reach builds at once.
    fresh: bool,
    last_zoom: f32,
    /// This frame's draws as (mesh, set, instance count).
    draws: Vec<(WorldMeshId, u32, u32)>,
    instance_scratch: Vec<InstanceGpu>,
    logged_view: bool,
    warned_missing_piece: bool,
    warned_missing_mesh: bool,
}

impl Default for ScatterLayer {
    fn default() -> Self {
        Self {
            field: None,
            pieces: Vec::new(),
            grow: 0.0,
            fade: FadeBand::default(),
            detail: None,
            enabled: true,
            reference_fov: None,
            built: BTreeMap::new(),
            retired: Vec::new(),
            fresh: false,
            last_zoom: 1.0,
            draws: Vec::new(),
            instance_scratch: Vec::new(),
            logged_view: false,
            warned_missing_piece: false,
            warned_missing_mesh: false,
        }
    }
}

impl std::fmt::Debug for ScatterLayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScatterLayer")
            .field("enabled", &self.enabled)
            .field("fade", &self.fade)
            .field("built_cells", &self.built.len())
            .finish_non_exhaustive()
    }
}

impl ScatterLayer {
    /// Replace the field and its pieces; sets built from the old field are freed on the
    /// next frame.
    pub fn set_field(&mut self, field: Arc<ScatterField>, pieces: Vec<ScatterPieceDraw>) {
        self.retire_all();
        self.grow = pieces.iter().map(|p| p.radius).fold(0.0, f32::max);
        self.field = Some(field);
        self.pieces = pieces;
        self.fresh = true;
        self.logged_view = false;
        self.warned_missing_piece = false;
        self.warned_missing_mesh = false;
    }

    /// Remove the field; every built set is freed on the next frame.
    pub fn clear(&mut self) {
        self.retire_all();
        self.field = None;
        self.pieces.clear();
    }

    /// Set the fade band at the reference zoom; 40 to 60 m by default.
    pub fn set_fade(&mut self, band: FadeBand) {
        self.fade = band;
    }

    /// Set how much scatter is drawn and how far: the level's share of each cell's pieces and
    /// its fade band, which replaces any set by [`Self::set_fade`]. Built cells are kept.
    pub fn set_detail(&mut self, detail: ScatterDetail) {
        self.detail = Some(detail);
        self.fade = detail.fade();
    }

    /// Draw scatter (the default) or not.
    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// The game's unzoomed vertical field of view, in radians.
    pub fn set_reference_fov(&mut self, vertical_fov: f32) {
        self.reference_fov = Some(vertical_fov);
    }

    fn retire_all(&mut self) {
        let built = std::mem::take(&mut self.built);
        self.retired.extend(
            built
                .into_values()
                .flat_map(|cell| cell.parts)
                .map(|p| p.set),
        );
        self.draws.clear();
    }

    /// Free retired and out-of-reach sets, build the cells that came into reach and choose
    /// this frame's draws from `camera`. Call before the backend's `begin_frame`.
    pub(crate) fn update(&mut self, backend: &mut dyn RendererBackend, camera: ViewCamera) {
        for set in self.retired.drain(..) {
            backend.unregister_instances(set);
        }
        self.draws.clear();
        if !self.enabled {
            return;
        }
        let Some(field) = self.field.clone() else {
            return;
        };
        let Some(projection) = camera.lens.try_projection(CULL_ASPECT) else {
            return;
        };
        let frustum = crate::lights::extract_frustum_planes(&(projection * camera.view));
        let zoom = self.reference_fov.map_or(1.0, |reference| {
            detail::zoom(reference, camera.lens.vertical_fov)
        });
        let band = detail::reach(self.fade, zoom);
        backend.set_scatter_fade(band.start(), band.end());
        let (eye, grow, end) = (camera.eye, self.grow, band.end());

        let far: Vec<CellCoord> = self
            .built
            .iter()
            .filter(|(_, cell)| cull::should_free(eye, cell.bounds, grow, end))
            .map(|(coord, _)| *coord)
            .collect();
        for coord in far {
            if let Some(cell) = self.built.remove(&coord) {
                for part in cell.parts {
                    backend.unregister_instances(part.set);
                }
            }
        }

        let candidates: Vec<(CellCoord, Bounds)> = cull::cells_within(eye, end + grow)
            .into_iter()
            .filter(|coord| !self.built.contains_key(coord))
            .filter_map(|coord| field.cell_bounds(coord).map(|bounds| (coord, bounds)))
            .filter(|&(_, bounds)| cull::in_reach(eye, bounds, grow, end))
            .collect();
        let cap = if self.fresh {
            candidates.len()
        } else if zoom > self.last_zoom {
            SCOPING_IN_CELL_BUILDS_PER_FRAME
        } else {
            MAX_CELL_BUILDS_PER_FRAME
        };
        for coord in cull::build_order(eye, &frustum, &candidates, grow, cap) {
            let bounds = candidates
                .iter()
                .find(|(candidate, _)| *candidate == coord)
                .map(|&(_, bounds)| bounds)
                .expect("build_order returns only candidates");
            self.build(&field, coord, bounds, backend);
        }
        self.fresh = false;
        self.last_zoom = zoom;

        let mut cells_drawn = 0usize;
        let detail = self.detail;
        for cell in self.built.values() {
            if cull::is_drawn(&frustum, eye, cell.bounds, grow, end) {
                cells_drawn += 1;
                self.draws.extend(
                    cell.parts
                        .iter()
                        .map(|p| (p.mesh, p.set, p.drawn_at(detail)))
                        .filter(|&(_, _, count)| count > 0),
                );
            }
        }
        if !self.logged_view && !self.draws.is_empty() {
            self.logged_view = true;
            let pieces: u64 = self
                .draws
                .iter()
                .map(|&(_, _, count)| u64::from(count))
                .sum();
            tracing::debug!(
                pieces,
                cells = cells_drawn,
                draws = self.draws.len(),
                "scatter pieces in view"
            );
        }
    }

    /// Place `coord`'s pieces and upload one set per (piece, part).
    fn build(
        &mut self,
        field: &ScatterField,
        coord: CellCoord,
        bounds: Bounds,
        backend: &mut dyn RendererBackend,
    ) {
        let mut parts = Vec::new();
        for mut set in field.place_cell(coord) {
            let Some(piece) = self
                .pieces
                .iter()
                .find(|p| p.rule == set.rule && p.piece == set.piece)
            else {
                if !self.warned_missing_piece {
                    self.warned_missing_piece = true;
                    tracing::warn!(
                        rule = %set.rule,
                        piece = set.piece,
                        "scatter set has no piece to draw; its pieces are not drawn"
                    );
                }
                continue;
            };
            set.instances.sort_by(|a, b| a.rank.total_cmp(&b.rank));
            let ranks: Vec<f32> = set.instances.iter().map(|i| i.rank).collect();
            let level_counts = cull::level_counts(&ranks);
            for &(mesh, part, material) in &piece.parts {
                fill_instances(&mut self.instance_scratch, &set.instances, part, material);
                let count = u32::try_from(self.instance_scratch.len())
                    .expect("a 16 m cell holds far fewer than u32::MAX pieces");
                let set = backend.register_instances(&self.instance_scratch);
                // Set 0 is "no set": the backend keeps nothing, so there is nothing to draw
                // or free. The cell still counts as built, so it is not registered again.
                if set != 0 {
                    parts.push(BuiltPart {
                        mesh,
                        set,
                        count,
                        level_counts,
                    });
                }
            }
        }
        self.built.insert(coord, BuiltCell { bounds, parts });
    }

    /// Queue this frame's draws chosen by [`Self::update`]. Call after `begin_frame`.
    pub(crate) fn submit(&mut self, backend: &mut dyn RendererBackend, meshes: &WorldMeshes) {
        for &(mesh, set, count) in &self.draws {
            let Some(handle) = meshes.handle(mesh) else {
                if !self.warned_missing_mesh {
                    self.warned_missing_mesh = true;
                    tracing::warn!(
                        mesh = mesh.0,
                        "scatter part mesh is not uploaded; its pieces are not drawn"
                    );
                }
                continue;
            };
            backend.enqueue_retained_draw(handle, set, 0..count);
        }
    }
}

/// `out` = one fading instance per placed piece, at the piece's transform applied to the
/// part's node transform.
fn fill_instances(
    out: &mut Vec<InstanceGpu>,
    pieces: &[ScatterInstance],
    part: Affine3A,
    material: u32,
) {
    out.clear();
    out.extend(pieces.iter().map(|piece| InstanceGpu {
        model: Mat4::from(piece.transform() * part).to_cols_array_2d(),
        material,
        object_type: OBJECT_FADES,
        padding: [0, 0],
    }));
}

#[cfg(test)]
mod detail_tests;
#[cfg(test)]
mod tests;
