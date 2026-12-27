//! The scatter detail setting through a counting backend: how many pieces each level draws,
//! how far, and that changing it places and uploads nothing again.

use std::collections::BTreeSet;
use std::ops::Range;
use std::sync::Arc;

use glam::{Affine3A, Mat4, Vec3};
use moho_level::{CellCoord, ScatterField, ScatterRule, ScatterSurface};
use moho_render_api::{
    InstanceGpu, MaterialGpu, MaterialKey, RenderMaterial, Renderable, WorldMesh, WorldMeshId,
};
use moho_renderer::{
    FadeBand, FrameError, Lens, LightingGpu, RendererBackend, ScatterDetail, ScatterPieceDraw,
    Scene, ViewCamera,
};

const PIECE_MESH: WorldMeshId = WorldMeshId(7 << 32);
const PIECE_MATERIAL: u32 = 7;
const PIECE_RADIUS: f32 = 0.5;
const REFERENCE_FOV: f32 = 1.0;
/// Where the camera stands on the strip: 6 m before its first cell, 0.5 m up.
const STRIP_EYE: Vec3 = Vec3::new(8.0, 0.5, 6.0);
const LEVELS: [ScatterDetail; 4] = [
    ScatterDetail::Low,
    ScatterDetail::Medium,
    ScatterDetail::High,
    ScatterDetail::Ultra,
];
/// How many strip cells each level reaches from [`STRIP_EYE`]: the first cell's near edge is
/// 6 m away and each next is 16 m farther, less the piece radius, against the fade end (30,
/// 45, 60 and 90 m), each by at least 4.5 m.
const STRIP_CELLS: [i32; 4] = [2, 3, 4, 6];

#[derive(Copy, Clone, Debug)]
struct FlatMaterial;

impl RenderMaterial for FlatMaterial {
    fn to_gpu(&self) -> MaterialGpu {
        MaterialGpu {
            albedo: [0.5; 4],
            params: [0.0; 4],
        }
    }

    fn dedup_key(&self) -> MaterialKey {
        MaterialKey {
            variant: 0,
            albedo_bits: [0; 3],
            fuzz_bits: 0,
            ref_idx_bits: 0,
            extra_bits: [0; 3],
        }
    }
}

/// An actor type the tests never instantiate; `Scene::render` needs the type parameters.
#[derive(Copy, Clone, Debug)]
struct NoActor;

impl Renderable for NoActor {
    type Material = FlatMaterial;

    fn material(&self) -> &FlatMaterial {
        &FlatMaterial
    }

    fn to_instance_with_material(&self, material_index: u32) -> InstanceGpu {
        InstanceGpu {
            model: Mat4::IDENTITY.to_cols_array_2d(),
            material: material_index,
            object_type: 0,
            padding: [0, 0],
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct RetainedDraw {
    frame: usize,
    set: u32,
    range: Range<u32>,
}

struct Upload {
    frame: usize,
    set: u32,
    instances: Vec<InstanceGpu>,
}

/// Records the retained-set calls; every other call is accepted and ignored.
struct CountingBackend {
    frame: usize,
    next_handle: u32,
    next_set: u32,
    uploads: Vec<Upload>,
    draws: Vec<RetainedDraw>,
    fades: Vec<(f32, f32)>,
    freed: Vec<(usize, u32)>,
}

impl CountingBackend {
    fn new() -> Self {
        Self {
            frame: 0,
            next_handle: 100,
            next_set: 1,
            uploads: Vec::new(),
            draws: Vec::new(),
            fades: Vec::new(),
            freed: Vec::new(),
        }
    }

    fn uploads_in(&self, frame: usize) -> Vec<&Upload> {
        self.uploads.iter().filter(|u| u.frame == frame).collect()
    }

    fn draws_in(&self, frame: usize) -> Vec<&RetainedDraw> {
        self.draws.iter().filter(|d| d.frame == frame).collect()
    }

    fn pieces_in(&self, frame: usize) -> u32 {
        self.draws_in(frame)
            .iter()
            .map(|d| d.range.end - d.range.start)
            .sum()
    }

    /// The instance matrices a frame's draws submit, as raw bytes.
    fn drawn_models_in(&self, frame: usize) -> BTreeSet<Vec<u8>> {
        self.draws_in(frame)
            .into_iter()
            .flat_map(|draw| {
                let upload = self
                    .uploads
                    .iter()
                    .find(|u| u.set == draw.set)
                    .expect("each draw names a set uploaded earlier");
                upload.instances[draw.range.start as usize..draw.range.end as usize]
                    .iter()
                    .map(|instance| bytemuck::bytes_of(&instance.model).to_vec())
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl RendererBackend for CountingBackend {
    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn register_indexed_mesh(
        &mut self,
        _vertices: &[[f32; 3]],
        _normals: &[[f32; 3]],
        _ao: &[f32],
        _geometry_type: &[u32],
        _light_level: &[f32],
        _block_light_rgb: &[[f32; 3]],
        _sky_exposed: &[f32],
        _material: &[u32],
        _indices: &[u32],
    ) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn unregister_mesh(&mut self, _mesh: u32) {}
    fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), FrameError> {
        Ok(())
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
    fn submit_frame(&mut self) {
        self.frame += 1;
    }
    fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
    fn update_lighting(&mut self, _lighting: LightingGpu) {}
    fn add_point_light(
        &mut self,
        _position: Vec3,
        _color: Vec3,
        _intensity: f32,
        _range: f32,
    ) -> u32 {
        0
    }
    fn remove_light(&mut self, _id: u32) -> bool {
        true
    }
    fn set_light_position(&mut self, _id: u32, _position: Vec3) {}
    fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
    fn set_shadow_quality(&mut self, quality: u8) -> u8 {
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}

    fn register_instances(&mut self, instances: &[InstanceGpu]) -> u32 {
        let set = self.next_set;
        self.next_set += 1;
        self.uploads.push(Upload {
            frame: self.frame,
            set,
            instances: instances.to_vec(),
        });
        set
    }
    fn unregister_instances(&mut self, set: u32) {
        self.freed.push((self.frame, set));
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, set: u32, range: Range<u32>) {
        self.draws.push(RetainedDraw {
            frame: self.frame,
            set,
            range,
        });
    }
    fn set_scatter_fade(&mut self, start: f32, end: f32) {
        self.fades.push((start, end));
    }
}

/// A flat quad whose corner is `origin`, `width` along +X and `depth` along +Z, facing up.
fn flat_quad(origin: Vec3, width: f32, depth: f32) -> WorldMesh {
    let positions = vec![
        [origin.x, origin.y, origin.z],
        [origin.x + width, origin.y, origin.z],
        [origin.x + width, origin.y, origin.z + depth],
        [origin.x, origin.y, origin.z + depth],
    ];
    mesh_of(positions, vec![0, 2, 1, 0, 3, 2])
}

fn mesh_of(positions: Vec<[f32; 3]>, indices: Vec<u32>) -> WorldMesh {
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[1.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        indices,
    )
    .expect("fixture mesh is well formed")
}

fn grass_rule() -> ScatterRule {
    serde_json::from_str(
        r#"{"material":"grass","density":2.0,"pieces":[{"model":"scatter/grass_clump.glb"}]}"#,
    )
    .expect("a valid rule")
}

/// A field over `grass`, placed at the density the game places it at.
fn placed_field(grass: &WorldMesh, seed: u64) -> Arc<ScatterField> {
    let rule = grass_rule();
    Arc::new(ScatterField::new(
        [ScatterSurface {
            key: 0,
            mesh: grass,
            material: "grass",
        }],
        [("grass", &rule)],
        seed,
        ScatterDetail::PLACED_DENSITY_SCALE,
    ))
}

/// Grass 15 m wide and 400 m long running away down -Z from z = 0: one column of cells, the
/// first covering z in [-16, 0], the next [-32, -16], and so on.
fn strip_field(seed: u64) -> Arc<ScatterField> {
    placed_field(&flat_quad(Vec3::new(0.5, 0.0, -400.0), 15.0, 400.0), seed)
}

/// The strip with a rule so sparse that a cell holds a few pieces, some with none below a share.
fn sparse_strip_field(seed: u64) -> Arc<ScatterField> {
    let rule: ScatterRule = serde_json::from_str(
        r#"{"material":"grass","density":0.005,"pieces":[{"model":"scatter/grass_clump.glb"}]}"#,
    )
    .expect("a valid rule");
    let grass = flat_quad(Vec3::new(0.5, 0.0, -400.0), 15.0, 400.0);
    Arc::new(ScatterField::new(
        [ScatterSurface {
            key: 0,
            mesh: &grass,
            material: "grass",
        }],
        [("grass", &rule)],
        seed,
        ScatterDetail::PLACED_DENSITY_SCALE,
    ))
}

/// Grass 160 m by 160 m from the origin.
fn plane_field() -> Arc<ScatterField> {
    placed_field(&flat_quad(Vec3::ZERO, 160.0, 160.0), 0x5EED)
}

fn camera(eye: Vec3, toward: Vec3) -> ViewCamera {
    ViewCamera {
        view: glam::camera::rh::view::look_at_mat4(eye, eye + toward, Vec3::Y),
        eye,
        lens: Lens {
            vertical_fov: REFERENCE_FOV,
            near: 0.1,
        },
    }
}

fn along_strip() -> ViewCamera {
    camera(STRIP_EYE, Vec3::NEG_Z)
}

fn across_the_plane() -> ViewCamera {
    camera(Vec3::new(2.0, 1.7, 2.0), Vec3::new(1.0, 0.0, 1.0))
}

struct Rig {
    scene: Scene,
    backend: CountingBackend,
    sphere: u32,
    cube: u32,
}

impl Rig {
    /// A scene with the grass piece and `field`, at `detail` when given and the layer's
    /// default otherwise.
    fn new(field: Arc<ScatterField>, detail: Option<ScatterDetail>) -> Self {
        let mut backend = CountingBackend::new();
        let sphere = backend.register_mesh(&[[0.0; 3]]);
        let cube = backend.register_mesh(&[[0.0; 3]]);
        let mut scene = Scene::new();
        scene.world_meshes_mut().upsert_movable(
            PIECE_MESH,
            mesh_of(
                vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.5, 0.0]],
                vec![0, 1, 2],
            ),
        );
        let pieces = vec![ScatterPieceDraw {
            rule: "grass".to_owned(),
            piece: 0,
            parts: vec![(
                PIECE_MESH,
                Affine3A::from_translation(Vec3::new(0.0, 0.25, 0.0)),
                PIECE_MATERIAL,
            )],
            radius: PIECE_RADIUS,
        }];
        let layer = scene.scatter_mut();
        layer.set_field(field, pieces);
        layer.set_reference_fov(REFERENCE_FOV);
        if let Some(detail) = detail {
            layer.set_detail(detail);
        }
        Self {
            scene,
            backend,
            sphere,
            cube,
        }
    }

    fn set_detail(&mut self, detail: ScatterDetail) {
        self.scene.scatter_mut().set_detail(detail);
    }

    fn render(&mut self, camera: ViewCamera) {
        self.scene
            .render::<NoActor, NoActor>(&mut self.backend, &[], &[], self.sphere, self.cube, camera)
            .expect("the counting backend always begins a frame");
    }
}

/// How many pieces of strip cell `k` (1 is z in [-16, 0]) rank below `share`.
fn pieces_below(field: &ScatterField, k: i32, share: f32) -> u32 {
    let sets = field.place_cell(CellCoord { x: 0, z: -k });
    assert_eq!(sets.len(), 1, "cell {k} holds the grass piece set");
    sets[0]
        .instances
        .iter()
        .filter(|piece| piece.rank < share)
        .count() as u32
}

/// The pieces of one level on the fixture plane and the fade end the backend was sent.
fn plane_view(level: ScatterDetail) -> (u32, f32) {
    let mut rig = Rig::new(plane_field(), Some(level));

    rig.render(across_the_plane());

    let (_, end) = *rig.backend.fades.last().expect("the band is sent");
    (rig.backend.pieces_in(0), end)
}

#[test]
fn raising_detail_never_lowers_count_or_fade() {
    let steps = [
        (ScatterDetail::Low, ScatterDetail::Medium),
        (ScatterDetail::Medium, ScatterDetail::High),
        (ScatterDetail::High, ScatterDetail::Ultra),
    ];

    for (lower, higher) in steps {
        let (lower_pieces, lower_end) = plane_view(lower);
        let (higher_pieces, higher_end) = plane_view(higher);

        assert!(
            higher_pieces >= lower_pieces,
            "{lower:?} draws {lower_pieces} pieces, {higher:?} only {higher_pieces}"
        );
        assert!(
            higher_pieces > lower_pieces,
            "{higher:?} shows no more than {lower:?}: {higher_pieces} pieces"
        );
        assert!(
            higher.fade().end() >= lower.fade().end(),
            "{higher:?} fades out sooner than {lower:?}"
        );
        assert!(
            higher.fade().start() >= lower.fade().start(),
            "{higher:?} starts fading sooner than {lower:?}"
        );
        assert!(
            higher_end > lower_end,
            "the band sent for {higher:?} ends at {higher_end}, not past {lower:?}'s {lower_end}"
        );
    }
}

#[test]
fn each_level_sends_its_fade_band_to_the_backend() {
    let bands = [(20.0, 30.0), (30.0, 45.0), (40.0, 60.0), (60.0, 90.0)];

    for (level, band) in LEVELS.into_iter().zip(bands) {
        let mut rig = Rig::new(strip_field(7), Some(level));

        rig.render(along_strip());

        assert_eq!(rig.backend.fades.last(), Some(&band), "{level:?}");
    }
}

#[test]
fn a_layer_never_given_a_detail_draws_every_placed_piece_in_the_default_band() {
    let field = strip_field(7);
    let mut rig = Rig::new(field.clone(), None);

    rig.render(along_strip());

    let mut expected: Vec<u32> = (1..=4).map(|k| pieces_below(&field, k, 1.0)).collect();
    expected.sort_unstable();
    let mut drawn: Vec<u32> = rig
        .backend
        .draws_in(0)
        .iter()
        .map(|d| d.range.end)
        .collect();
    drawn.sort_unstable();
    assert_eq!(rig.backend.fades.last(), Some(&(40.0, 60.0)));
    assert_eq!(drawn, expected, "cells 1 to 4, whole");
}

#[test]
fn each_level_draws_the_lowest_ranked_share_of_each_cell_in_reach() {
    let field = strip_field(7);
    let shares = [0.25, 0.375, 0.5, 1.0];

    for ((level, share), cells) in LEVELS.into_iter().zip(shares).zip(STRIP_CELLS) {
        let mut rig = Rig::new(field.clone(), Some(level));

        rig.render(along_strip());

        let mut expected: Vec<u32> = (1..=cells)
            .map(|k| pieces_below(&field, k, share))
            .collect();
        expected.sort_unstable();
        let mut drawn: Vec<u32> = rig
            .backend
            .draws_in(0)
            .iter()
            .map(|draw| {
                assert_eq!(draw.range.start, 0, "{level:?} draws a prefix");
                draw.range.end
            })
            .collect();
        drawn.sort_unstable();
        assert_eq!(drawn, expected, "{level:?}: one prefix per cell in reach");
    }
}

#[test]
fn low_still_draws_pieces() {
    let field = strip_field(7);
    let mut rig = Rig::new(field.clone(), Some(ScatterDetail::Low));

    rig.render(along_strip());

    let drawn = rig.backend.pieces_in(0);
    let whole_cells: u32 = (1..=STRIP_CELLS[0])
        .map(|k| pieces_below(&field, k, 1.0))
        .sum();
    assert!(drawn > 0, "Low drew nothing");
    assert!(
        rig.backend.draws_in(0).iter().all(|d| d.range.end > 0),
        "a Low draw of an empty range"
    );
    assert!(
        drawn < whole_cells,
        "Low drew {drawn} of {whole_cells} pieces: it is thinned, not whole"
    );
}

#[test]
fn dropping_to_low_draws_a_subset_of_ultra() {
    let mut rig = Rig::new(strip_field(7), Some(ScatterDetail::Ultra));

    rig.render(along_strip());
    rig.set_detail(ScatterDetail::Low);
    rig.render(along_strip());

    let ultra = rig.backend.drawn_models_in(0);
    let low = rig.backend.drawn_models_in(1);
    assert!(!low.is_empty(), "Low drew nothing");
    assert!(
        low.is_subset(&ultra),
        "{} pieces at Low are at no place they were at Ultra",
        low.difference(&ultra).count()
    );
    assert!(
        low.len() < ultra.len(),
        "Low draws {} pieces, no fewer than Ultra's {}",
        low.len(),
        ultra.len()
    );
}

#[test]
fn changing_detail_uploads_nothing_for_built_cells() {
    let mut rig = Rig::new(strip_field(7), Some(ScatterDetail::Ultra));

    rig.render(along_strip());
    rig.set_detail(ScatterDetail::High);
    rig.render(along_strip());
    rig.set_detail(ScatterDetail::Low);
    rig.render(along_strip());

    assert_eq!(rig.backend.uploads_in(0).len(), 6, "Ultra builds six cells");
    assert!(
        rig.backend.uploads_in(1).is_empty(),
        "High re-uploaded the cells it shares with Ultra"
    );
    assert!(
        rig.backend.uploads_in(2).is_empty(),
        "Low re-uploaded the cells it shares with High"
    );
    let (ultra, high, low) = (
        rig.backend.pieces_in(0),
        rig.backend.pieces_in(1),
        rig.backend.pieces_in(2),
    );
    assert!(
        low > 0 && low < high && high < ultra,
        "pieces drawn at Ultra, High, Low: {ultra}, {high}, {low}"
    );
}

#[test]
fn raising_detail_builds_only_the_new_cells_and_draws_the_built_ones_whole() {
    let field = strip_field(7);
    let mut rig = Rig::new(field.clone(), Some(ScatterDetail::Low));

    rig.render(along_strip());
    let low_sets: Vec<u32> = rig.backend.uploads_in(0).iter().map(|u| u.set).collect();
    rig.set_detail(ScatterDetail::Ultra);
    rig.render(along_strip());
    rig.render(along_strip());

    assert_eq!(low_sets.len(), 2, "Low builds the two cells in its band");
    assert!(
        rig.backend.uploads_in(1).len() <= 4,
        "{} cells built in one frame, past the per-frame cap",
        rig.backend.uploads_in(1).len()
    );
    assert!(
        rig.backend.uploads_in(2).is_empty(),
        "a third frame still builds cells"
    );
    let mut built_cells_drawn: Vec<u32> = rig
        .backend
        .draws_in(1)
        .iter()
        .filter(|d| low_sets.contains(&d.set))
        .map(|d| {
            assert_eq!(d.range.start, 0);
            d.range.end
        })
        .collect();
    built_cells_drawn.sort_unstable();
    let mut whole: Vec<u32> = (1..=2).map(|k| pieces_below(&field, k, 1.0)).collect();
    whole.sort_unstable();
    assert_eq!(
        built_cells_drawn, whole,
        "the cells Low built are drawn whole at Ultra, without a new upload"
    );
    let mut every_cell: Vec<u32> = rig
        .backend
        .draws_in(2)
        .iter()
        .map(|d| d.range.end)
        .collect();
    every_cell.sort_unstable();
    let mut expected: Vec<u32> = (1..=6).map(|k| pieces_below(&field, k, 1.0)).collect();
    expected.sort_unstable();
    assert_eq!(every_cell, expected, "all six cells drawn after two frames");
}

/// The strip cell (1 is z in [-16, 0]) an upload's instances stand in.
fn cell_of(upload: &Upload) -> i32 {
    let z = upload.instances[0].model[3][2];
    (-z / 16.0).ceil() as i32
}

#[test]
fn dropping_to_low_frees_the_cells_past_its_margin_and_raising_rebuilds_only_those() {
    let mut rig = Rig::new(strip_field(7), Some(ScatterDetail::Ultra));

    rig.render(along_strip());
    rig.set_detail(ScatterDetail::Low);
    rig.render(along_strip());
    let freed_cells: Vec<i32> = {
        let mut cells: Vec<i32> = rig
            .backend
            .freed
            .iter()
            .map(|&(frame, set)| {
                assert_eq!(frame, 1, "nothing is freed before Low");
                cell_of(rig.backend.uploads.iter().find(|u| u.set == set).unwrap())
            })
            .collect();
        cells.sort_unstable();
        cells
    };
    rig.set_detail(ScatterDetail::Ultra);
    rig.render(along_strip());

    assert_eq!(rig.backend.uploads_in(0).len(), 6);
    assert_eq!(
        freed_cells,
        [4, 5, 6],
        "cells 4 to 6 lie 53.5 m or more out, past Low's 30 m end and one 16 m cell"
    );
    assert!(rig.backend.uploads_in(1).is_empty());
    let mut rebuilt: Vec<i32> = rig
        .backend
        .uploads_in(2)
        .iter()
        .map(|u| cell_of(u))
        .collect();
    rebuilt.sort_unstable();
    assert_eq!(rebuilt, [4, 5, 6], "only the freed cells are built again");
    assert_eq!(rig.backend.draws_in(2).len(), 6);
}

#[test]
fn setting_the_same_detail_twice_changes_nothing_from_setting_it_once() {
    let mut once = Rig::new(strip_field(7), Some(ScatterDetail::High));
    let mut twice = Rig::new(strip_field(7), Some(ScatterDetail::High));
    twice.set_detail(ScatterDetail::High);

    once.render(along_strip());
    twice.render(along_strip());

    let ends = |rig: &Rig| -> Vec<u32> {
        rig.backend
            .draws_in(0)
            .iter()
            .map(|d| d.range.end)
            .collect()
    };
    assert_eq!(ends(&once), ends(&twice));
    assert_eq!(once.backend.fades, twice.backend.fades);
    assert_eq!(once.backend.uploads.len(), twice.backend.uploads.len());
}

#[test]
fn a_custom_fade_after_set_detail_replaces_the_band_and_keeps_the_levels_share() {
    let field = strip_field(7);
    let mut rig = Rig::new(field.clone(), Some(ScatterDetail::Low));
    rig.scene
        .scatter_mut()
        .set_fade(FadeBand::new(35.0, 50.0).expect("a valid band"));

    rig.render(along_strip());

    let mut expected: Vec<u32> = (1..=3).map(|k| pieces_below(&field, k, 0.25)).collect();
    expected.sort_unstable();
    let mut drawn: Vec<u32> = rig
        .backend
        .draws_in(0)
        .iter()
        .map(|d| d.range.end)
        .collect();
    drawn.sort_unstable();
    assert_eq!(rig.backend.fades.last(), Some(&(35.0, 50.0)));
    assert_eq!(drawn, expected, "cells 1 to 3 within 50 m, at Low's share");
}

#[test]
fn a_cell_with_nothing_below_a_levels_share_submits_no_draw_at_that_level() {
    let below = |field: &ScatterField, k: i32, share: f32| -> u32 {
        field
            .place_cell(CellCoord { x: 0, z: -k })
            .iter()
            .flat_map(|set| &set.instances)
            .filter(|piece| piece.rank < share)
            .count() as u32
    };
    let (seed, field) = (0..2000)
        .map(|seed| (seed, sparse_strip_field(seed)))
        .find(|(_, field)| (1..=2).any(|k| below(field, k, 1.0) > 0 && below(field, k, 0.25) == 0))
        .expect("some seed leaves a cell of the first two empty at Low but not at Ultra");
    let mut low = Rig::new(field.clone(), Some(ScatterDetail::Low));
    let mut ultra = Rig::new(field.clone(), Some(ScatterDetail::Ultra));

    low.render(along_strip());
    ultra.render(along_strip());

    let cells_with = |cells: i32, share: f32| -> usize {
        (1..=cells).filter(|&k| below(&field, k, share) > 0).count()
    };
    assert!(
        low.backend.draws_in(0).iter().all(|d| d.range.end > 0),
        "seed {seed}: a zero-length draw at Low"
    );
    assert_eq!(
        low.backend.draws_in(0).len(),
        cells_with(2, 0.25),
        "seed {seed}"
    );
    assert!(cells_with(2, 0.25) < cells_with(2, 1.0), "seed {seed}");
    assert_eq!(
        ultra.backend.draws_in(0).len(),
        cells_with(6, 1.0),
        "seed {seed}"
    );
}
