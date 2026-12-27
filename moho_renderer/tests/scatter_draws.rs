//! Scene-level scatter behaviour through a counting backend: what is uploaded, freed and
//! submitted for drawing as the camera moves.

use std::ops::Range;
use std::sync::Arc;

use glam::{Affine3A, Mat4, Quat, Vec3};
use moho_level::{CellCoord, ScatterField, ScatterRule, ScatterSurface};
use moho_render_api::{
    InstanceGpu, MaterialGpu, MaterialKey, RenderMaterial, Renderable, WorldMesh, WorldMeshId,
};
use moho_renderer::{
    FadeBand, FrameError, Lens, LightingGpu, RendererBackend, ScatterPieceDraw, Scene, ViewCamera,
};

/// Bit 8 of `object_type`: the instance fades with distance.
const OBJECT_FADES: u32 = 0x100;
const PIECE_MESH: WorldMeshId = WorldMeshId(7 << 32);
const PIECE_MATERIAL: u32 = 7;
const PIECE_RADIUS: f32 = 0.5;
const REFERENCE_FOV: f32 = 1.0;
/// Where the camera stands on the strip: 10 m before its first cell, 0.5 m up.
const STRIP_EYE: Vec3 = Vec3::new(8.0, 0.5, 10.0);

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
    mesh: u32,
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
    mesh_handles: Vec<u32>,
    uploads: Vec<Upload>,
    freed: Vec<(usize, u32)>,
    draws: Vec<RetainedDraw>,
    fades: Vec<(f32, f32)>,
}

impl CountingBackend {
    fn new() -> Self {
        Self {
            frame: 0,
            next_handle: 100,
            next_set: 1,
            mesh_handles: Vec::new(),
            uploads: Vec::new(),
            freed: Vec::new(),
            draws: Vec::new(),
            fades: Vec::new(),
        }
    }

    fn uploads_in(&self, frame: usize) -> Vec<&Upload> {
        self.uploads.iter().filter(|u| u.frame == frame).collect()
    }

    fn draws_in(&self, frame: usize) -> Vec<&RetainedDraw> {
        self.draws.iter().filter(|d| d.frame == frame).collect()
    }

    fn freed_in(&self, frame: usize) -> Vec<u32> {
        let mut sets: Vec<u32> = self
            .freed
            .iter()
            .filter(|(f, _)| *f == frame)
            .map(|(_, set)| *set)
            .collect();
        sets.sort_unstable();
        sets
    }

    fn pieces_in(&self, frame: usize) -> u32 {
        self.draws_in(frame)
            .iter()
            .map(|d| d.range.end - d.range.start)
            .sum()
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
        self.mesh_handles.push(self.next_handle);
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
    fn enqueue_retained_draw(&mut self, mesh: u32, set: u32, range: Range<u32>) {
        self.draws.push(RetainedDraw {
            frame: self.frame,
            mesh,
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
    let corners = vec![
        [origin.x, origin.y, origin.z],
        [origin.x + width, origin.y, origin.z],
        [origin.x + width, origin.y, origin.z + depth],
        [origin.x, origin.y, origin.z + depth],
    ];
    mesh_of(corners, vec![0, 2, 1, 0, 3, 2])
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

fn field_over(grass: &WorldMesh) -> Arc<ScatterField> {
    field_over_seeded(grass, 0x5EED)
}

fn field_over_seeded(grass: &WorldMesh, seed: u64) -> Arc<ScatterField> {
    let rule = grass_rule();
    Arc::new(ScatterField::new(
        [ScatterSurface {
            key: 0,
            mesh: grass,
            material: "grass",
        }],
        [("grass", &rule)],
        seed,
        1.0,
    ))
}

/// Grass 15 m wide and 400 m long running away down -Z from z = 0: one column of cells, the
/// first covering z in [-16, 0], the next [-32, -16], and so on.
fn strip_field() -> Arc<ScatterField> {
    field_over(&flat_quad(Vec3::new(0.5, 0.0, -400.0), 15.0, 400.0))
}

/// Grass 160 m by 160 m from the origin, with the spawn at its corner.
fn plane_field() -> Arc<ScatterField> {
    field_over(&flat_quad(Vec3::ZERO, 160.0, 160.0))
}

fn pieces_in_cell(field: &ScatterField, x: i32, z: i32) -> u32 {
    let sets = field.place_cell(CellCoord { x, z });
    assert_eq!(sets.len(), 1, "cell ({x}, {z}) holds the grass piece set");
    sets[0].instances.len() as u32
}

/// Pieces of the strip's cells `first..=last` counted away from the origin (1 is z in
/// [-16, 0]).
fn strip_pieces(field: &ScatterField, first: i32, last: i32) -> u32 {
    (first..=last).map(|k| pieces_in_cell(field, 0, -k)).sum()
}

fn camera(eye: Vec3, toward: Vec3, vertical_fov: f32) -> ViewCamera {
    ViewCamera {
        view: glam::camera::rh::view::look_at_mat4(eye, eye + toward, Vec3::Y),
        eye,
        lens: Lens {
            vertical_fov,
            near: 0.1,
        },
    }
}

fn along_strip(eye: Vec3) -> ViewCamera {
    camera(eye, Vec3::NEG_Z, REFERENCE_FOV)
}

/// The vertical field of view of a view `factor` times as magnified as the reference.
fn fov_zoomed_by(factor: f32) -> f32 {
    2.0 * ((REFERENCE_FOV / 2.0).tan() / factor).atan()
}

struct Rig {
    scene: Scene,
    backend: CountingBackend,
    sphere: u32,
    cube: u32,
}

const SECOND_PIECE_MESH: WorldMeshId = WorldMeshId((7 << 32) + 1);
const SECOND_PIECE_MATERIAL: u32 = 9;

/// The one part of the default piece: a node offset 0.25 m up inside the placed piece.
fn default_part() -> Affine3A {
    Affine3A::from_translation(Vec3::new(0.0, 0.25, 0.0))
}

/// A part with an offset along X and a turn, so the order of the two transforms shows.
fn offset_turned_part() -> Affine3A {
    Affine3A::from_rotation_translation(Quat::from_rotation_y(0.7), Vec3::new(1.5, 0.25, 0.0))
}

fn piece_with(parts: Vec<(WorldMeshId, Affine3A, u32)>) -> Vec<ScatterPieceDraw> {
    vec![ScatterPieceDraw {
        rule: "grass".to_owned(),
        piece: 0,
        parts,
        radius: PIECE_RADIUS,
    }]
}

fn default_pieces() -> Vec<ScatterPieceDraw> {
    piece_with(vec![(PIECE_MESH, default_part(), PIECE_MATERIAL)])
}

fn blade() -> WorldMesh {
    mesh_of(
        vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.5, 0.0]],
        vec![0, 1, 2],
    )
}

impl Rig {
    /// A scene with the grass piece's mesh and `field` set, a 40 to 60 m band and the
    /// reference field of view.
    fn new(field: Arc<ScatterField>) -> Self {
        Self::build(field, default_pieces(), REFERENCE_FOV, Some((40.0, 60.0)))
    }

    /// Like [`Self::new`] with `parts` as the piece.
    fn with_parts(field: Arc<ScatterField>, parts: Vec<(WorldMeshId, Affine3A, u32)>) -> Self {
        Self::build(field, piece_with(parts), REFERENCE_FOV, Some((40.0, 60.0)))
    }

    /// A scene with `pieces` over `field`, the game's unzoomed view `reference_fov` and
    /// `band` when given (the layer's default otherwise).
    fn build(
        field: Arc<ScatterField>,
        pieces: Vec<ScatterPieceDraw>,
        reference_fov: f32,
        band: Option<(f32, f32)>,
    ) -> Self {
        let mut backend = CountingBackend::new();
        let sphere = backend.register_mesh(&[[0.0; 3]]);
        let cube = backend.register_mesh(&[[0.0; 3]]);
        let mut scene = Scene::new();
        for (mesh, _, _) in pieces.iter().flat_map(|piece| &piece.parts) {
            scene.world_meshes_mut().upsert_movable(*mesh, blade());
        }
        let layer = scene.scatter_mut();
        layer.set_field(field, pieces);
        if let Some((start, end)) = band {
            layer.set_fade(FadeBand::new(start, end).expect("a valid band"));
        }
        layer.set_reference_fov(reference_fov);
        Self {
            scene,
            backend,
            sphere,
            cube,
        }
    }

    fn render(&mut self, camera: ViewCamera) {
        self.scene
            .render::<NoActor, NoActor>(&mut self.backend, &[], &[], self.sphere, self.cube, camera)
            .expect("the counting backend always begins a frame");
    }

    fn piece_handle(&self) -> u32 {
        self.backend.mesh_handles[0]
    }
}

fn sorted<T: Ord>(mut items: Vec<T>) -> Vec<T> {
    items.sort();
    items
}

type Model = [[f32; 4]; 4];

/// The instance matrices of strip cell `k` as the layer uploads them for a part: in rank
/// order, each the placed piece's transform applied to the part (the part is a node inside
/// the piece).
fn expected_models(field: &ScatterField, k: i32, part: Affine3A) -> Vec<Model> {
    let mut instances = field.place_cell(CellCoord { x: 0, z: -k })[0]
        .instances
        .clone();
    instances.sort_by(|a, b| a.rank.total_cmp(&b.rank));
    instances
        .iter()
        .map(|i| Mat4::from(i.transform() * part).to_cols_array_2d())
        .collect()
}

fn models_match(models: &[Model], upload: &Upload) -> bool {
    models.len() == upload.instances.len()
        && models.iter().zip(&upload.instances).all(|(m, i)| {
            m.iter()
                .flatten()
                .zip(i.model.iter().flatten())
                .all(|(x, y)| (x - y).abs() < 1e-4)
        })
}

/// The strip cells (counted from the origin, 1 first) whose instances `upload` holds for
/// `part`.
fn strip_cell_of(
    field: &ScatterField,
    upload: &Upload,
    part: Affine3A,
    cells: Range<i32>,
) -> Option<i32> {
    cells
        .into_iter()
        .find(|&k| models_match(&expected_models(field, k, part), upload))
}

#[test]
fn facing_the_grass_within_the_band_submits_each_cell_in_reach() {
    let field = strip_field();
    let mut rig = Rig::new(field.clone());

    rig.render(along_strip(STRIP_EYE));

    let draws = rig.backend.draws_in(0);
    assert_eq!(draws.len(), 4, "cells 1 to 4 are within 60 m of the eye");
    assert!(draws.iter().all(|d| d.mesh == rig.piece_handle()));
    for draw in &draws {
        let upload = rig
            .backend
            .uploads_in(0)
            .into_iter()
            .find(|u| u.set == draw.set)
            .expect("each draw names a set uploaded this frame");
        assert_eq!(draw.range, 0..upload.instances.len() as u32);
    }
    let expected = sorted((1..=4).map(|k| pieces_in_cell(&field, 0, -k)).collect());
    let drawn = sorted(draws.iter().map(|d| d.range.end).collect());
    assert_eq!(drawn, expected, "every piece of each of the four cells");
}

#[test]
fn facing_away_from_the_grass_submits_no_scatter() {
    let mut rig = Rig::new(strip_field());

    rig.render(camera(STRIP_EYE, Vec3::Z, REFERENCE_FOV));

    assert_eq!(rig.backend.draws, Vec::new());
}

#[test]
fn standing_80_m_away_submits_no_scatter() {
    let mut rig = Rig::new(strip_field());

    rig.render(along_strip(Vec3::new(8.0, 0.5, 80.0)));

    assert_eq!(rig.backend.draws, Vec::new());
    assert!(
        rig.backend.uploads.is_empty(),
        "cells past the band are not built"
    );
}

#[test]
fn a_still_camera_uploads_instances_only_on_the_first_frame() {
    let mut rig = Rig::new(strip_field());

    for _ in 0..60 {
        rig.render(along_strip(STRIP_EYE));
    }

    assert_eq!(
        rig.backend.uploads_in(0).len(),
        4,
        "one set per cell in reach"
    );
    assert_eq!(
        rig.backend.uploads.len(),
        4,
        "no frame after the first uploads anything"
    );
    for frame in 0..60 {
        assert_eq!(rig.backend.draws_in(frame).len(), 4, "frame {frame}");
    }
    assert!(rig.backend.freed.is_empty());
}

#[test]
fn a_built_cell_uploads_its_instances_sorted_by_rank_with_the_fade_bit() {
    let field = strip_field();
    let part = offset_turned_part();
    let mut rig = Rig::with_parts(field.clone(), vec![(PIECE_MESH, part, PIECE_MATERIAL)]);
    let expected: Vec<Vec<[[f32; 4]; 4]>> =
        (1..=4).map(|k| expected_models(&field, k, part)).collect();

    rig.render(along_strip(STRIP_EYE));

    let mut matched: Vec<usize> = Vec::new();
    for upload in rig.backend.uploads_in(0) {
        assert!(
            upload
                .instances
                .iter()
                .all(|i| i.material == PIECE_MATERIAL)
        );
        assert!(
            upload
                .instances
                .iter()
                .all(|i| i.object_type & OBJECT_FADES == OBJECT_FADES),
            "every instance carries the fade bit"
        );
        let cell = expected
            .iter()
            .position(|models| models_match(models, upload))
            .expect("the upload is one cell's instances, in rank order, each the placed piece's transform times the part's");
        matched.push(cell);
    }
    assert_eq!(sorted(matched), vec![0, 1, 2, 3], "each cell uploaded once");
}

#[test]
fn a_4x_zoom_draws_pieces_at_four_times_the_fade_distance() {
    let field = strip_field();
    let mut unzoomed = Rig::new(field.clone());
    let mut zoomed = Rig::new(field.clone());

    unzoomed.render(along_strip(STRIP_EYE));
    zoomed.render(camera(STRIP_EYE, Vec3::NEG_Z, fov_zoomed_by(4.0)));

    let (start, end) = *unzoomed.backend.fades.last().expect("the band is sent");
    assert_eq!((start, end), (40.0, 60.0));
    let (start, end) = *zoomed
        .backend
        .fades
        .last()
        .expect("the zoomed band is sent");
    assert!((start - 160.0).abs() < 0.05, "start {start}");
    assert!((end - 240.0).abs() < 0.05, "end {end}");
    assert_eq!(
        unzoomed.backend.pieces_in(0),
        strip_pieces(&field, 1, 4),
        "unzoomed reaches cells 1 to 4 (up to 58 m)"
    );
    assert_eq!(zoomed.backend.draws_in(0).len(), 15);
    assert_eq!(
        zoomed.backend.pieces_in(0),
        strip_pieces(&field, 1, 15),
        "zoomed reaches cells 1 to 15 (up to 234 m) and not cell 16 (250 m)"
    );
}

#[test]
fn a_4x_zoom_submits_every_piece_in_reach() {
    let field = plane_field();
    let spawn = Vec3::new(2.0, 1.7, 2.0);
    let diagonal = Vec3::new(1.0, 0.0, 1.0);
    let mut unzoomed = Rig::new(field.clone());
    let mut zoomed = Rig::new(field.clone());

    unzoomed.render(camera(spawn, diagonal, REFERENCE_FOV));
    zoomed.render(camera(spawn, diagonal, fov_zoomed_by(4.0)));

    let (plain, scoped) = (unzoomed.backend.pieces_in(0), zoomed.backend.pieces_in(0));
    assert!(plain > 0, "the spawn view sees grass");
    assert!(
        scoped > plain,
        "the zoomed view reaches farther: {scoped} pieces against {plain}"
    );
    let narrow = fov_zoomed_by(4.0);
    let mut fixed_band = Rig::build(
        field.clone(),
        default_pieces(),
        narrow,
        Some((160.0, 240.0)),
    );
    fixed_band.render(camera(spawn, diagonal, narrow));
    let uploaded = |rig: &Rig| {
        sorted(
            rig.backend
                .uploads_in(0)
                .iter()
                .map(|u| bytemuck_bytes(&u.instances))
                .collect(),
        )
    };
    let drawn_sizes = |rig: &Rig| {
        sorted(
            rig.backend
                .draws_in(0)
                .iter()
                .map(|d| d.range.clone().count())
                .collect(),
        )
    };
    assert_eq!(
        drawn_sizes(&zoomed),
        drawn_sizes(&fixed_band),
        "a 4x zoom draws the same cells, whole, as a 160 to 240 m band at that view"
    );
    assert_eq!(zoomed.backend.pieces_in(0), fixed_band.backend.pieces_in(0));
    assert_eq!(uploaded(&zoomed), uploaded(&fixed_band));
    for draw in zoomed.backend.draws_in(0) {
        let upload = zoomed
            .backend
            .uploads_in(0)
            .into_iter()
            .find(|u| u.set == draw.set)
            .expect("each draw names a set uploaded this frame");
        assert_eq!(
            draw.range,
            0..upload.instances.len() as u32,
            "a drawn cell submits all of its pieces, none thinned out"
        );
    }
}

#[test]
fn a_cell_left_and_reentered_uploads_the_same_instances() {
    let mut rig = Rig::new(strip_field());
    let bytes = |rig: &Rig, frames: Range<usize>| -> Vec<Vec<u8>> {
        sorted(
            rig.backend
                .uploads
                .iter()
                .filter(|u| frames.contains(&u.frame))
                .map(|u| bytemuck_bytes(&u.instances))
                .collect(),
        )
    };

    rig.render(along_strip(STRIP_EYE));
    rig.render(along_strip(Vec3::new(8.0, 0.5, 300.0)));
    for _ in 0..3 {
        rig.render(along_strip(STRIP_EYE));
    }

    let first = bytes(&rig, 0..1);
    let again = bytes(&rig, 2..5);
    assert_eq!(first.len(), 4);
    assert_eq!(again, first, "the rebuilt cells hold the same instances");
}

fn bytemuck_bytes(instances: &[InstanceGpu]) -> Vec<u8> {
    bytemuck::cast_slice::<InstanceGpu, u8>(instances).to_vec()
}

#[test]
fn cells_out_of_reach_are_freed() {
    let mut rig = Rig::new(strip_field());

    rig.render(along_strip(STRIP_EYE));
    let built = sorted(rig.backend.uploads_in(0).iter().map(|u| u.set).collect());
    rig.render(along_strip(Vec3::new(8.0, 0.5, 300.0)));

    assert_eq!(built.len(), 4);
    assert_eq!(rig.backend.freed_in(0), Vec::<u32>::new());
    assert_eq!(rig.backend.freed_in(1), built, "every built set is freed");
    assert_eq!(rig.backend.draws_in(1), Vec::<&RetainedDraw>::new());
}

#[test]
fn a_cell_just_past_the_band_stays_built_and_is_not_drawn() {
    let mut rig = Rig::new(strip_field());

    rig.render(along_strip(STRIP_EYE));
    rig.render(along_strip(Vec3::new(8.0, 0.5, 20.0)));

    assert_eq!(
        rig.backend.draws_in(1).len(),
        3,
        "cell 4 is 68 m away, past the 60 m end"
    );
    assert_eq!(
        rig.backend.freed,
        Vec::new(),
        "68 m is inside the one-cell margin"
    );
    assert_eq!(rig.backend.uploads_in(1).len(), 0);
}

#[test]
fn clear_frees_every_set() {
    let mut rig = Rig::new(strip_field());

    rig.render(along_strip(STRIP_EYE));
    let built = sorted(rig.backend.uploads_in(0).iter().map(|u| u.set).collect());
    rig.scene.scatter_mut().clear();
    rig.render(along_strip(STRIP_EYE));

    assert_eq!(built.len(), 4);
    assert_eq!(rig.backend.freed_in(1), built);
    assert_eq!(rig.backend.draws_in(1), Vec::<&RetainedDraw>::new());
    assert!(rig.backend.uploads_in(1).is_empty());
}

#[test]
fn a_disabled_layer_submits_and_uploads_nothing_until_enabled_again() {
    let mut rig = Rig::new(strip_field());
    rig.scene.scatter_mut().set_enabled(false);

    rig.render(along_strip(STRIP_EYE));
    let off = (rig.backend.draws.len(), rig.backend.uploads.len());
    rig.scene.scatter_mut().set_enabled(true);
    rig.render(along_strip(STRIP_EYE));

    assert_eq!(off, (0, 0));
    assert_eq!(rig.backend.draws_in(1).len(), 4);
}

#[test]
fn set_field_replacing_a_built_field_frees_the_old_sets_and_uploads_the_new() {
    let mut rig = Rig::new(strip_field());
    let other = field_over_seeded(&flat_quad(Vec3::new(0.5, 0.0, -400.0), 15.0, 400.0), 0xBEEF);

    rig.render(along_strip(STRIP_EYE));
    let old = sorted(rig.backend.uploads_in(0).iter().map(|u| u.set).collect());
    let old_bytes = sorted(
        rig.backend
            .uploads_in(0)
            .iter()
            .map(|u| bytemuck_bytes(&u.instances))
            .collect(),
    );
    rig.scene.scatter_mut().set_field(other, default_pieces());
    rig.render(along_strip(STRIP_EYE));

    let new = sorted(rig.backend.uploads_in(1).iter().map(|u| u.set).collect());
    let new_bytes = sorted(
        rig.backend
            .uploads_in(1)
            .iter()
            .map(|u| bytemuck_bytes(&u.instances))
            .collect(),
    );
    assert_eq!(old.len(), 4);
    assert_eq!(rig.backend.freed_in(1), old, "every old set is freed");
    assert_eq!(new.len(), 4, "the new field's cells are built");
    assert!(new.iter().all(|set| !old.contains(set)));
    assert_ne!(new_bytes, old_bytes, "the new field places its own pieces");
    let drawn = sorted(rig.backend.draws_in(1).iter().map(|d| d.set).collect());
    assert_eq!(drawn, new, "only the new sets are drawn");
}

#[test]
fn freeing_while_zoomed_uses_the_zoomed_end() {
    let mut rig = Rig::new(strip_field());
    let scoped = camera(STRIP_EYE, Vec3::NEG_Z, fov_zoomed_by(4.0));

    rig.render(scoped);
    rig.render(scoped);

    assert_eq!(
        rig.backend.uploads_in(0).len(),
        15,
        "cells 1 to 15 are built"
    );
    assert_eq!(
        rig.backend.freed_in(1),
        Vec::<u32>::new(),
        "cells inside the zoomed end are kept"
    );
    assert!(rig.backend.uploads_in(1).is_empty());
    assert_eq!(rig.backend.draws_in(1).len(), 15);
}

#[test]
fn a_piece_of_two_parts_draws_each_part_with_its_own_mesh_transform_and_material() {
    let field = strip_field();
    let (first, second) = (default_part(), offset_turned_part());
    let mut rig = Rig::with_parts(
        field.clone(),
        vec![
            (PIECE_MESH, first, PIECE_MATERIAL),
            (SECOND_PIECE_MESH, second, SECOND_PIECE_MATERIAL),
        ],
    );

    rig.render(along_strip(STRIP_EYE));

    let uploads = rig.backend.uploads_in(0);
    let of_material = |material: u32| -> Vec<&Upload> {
        uploads
            .iter()
            .copied()
            .filter(|u| u.instances.iter().all(|i| i.material == material))
            .collect()
    };
    for (material, part) in [(PIECE_MATERIAL, first), (SECOND_PIECE_MATERIAL, second)] {
        let cells: Vec<Option<i32>> = of_material(material)
            .iter()
            .map(|u| strip_cell_of(&field, u, part, 1..5))
            .collect();
        assert_eq!(
            sorted(cells),
            vec![Some(1), Some(2), Some(3), Some(4)],
            "one set per cell for the part with material {material}, under its own transform"
        );
    }
    assert_eq!(rig.backend.draws_in(0).len(), 8, "two parts in four cells");
    let meshes_of = |material: u32| -> Vec<u32> {
        let sets: Vec<u32> = of_material(material).iter().map(|u| u.set).collect();
        rig.backend
            .draws_in(0)
            .iter()
            .filter(|d| sets.contains(&d.set))
            .map(|d| d.mesh)
            .collect()
    };
    let (first_meshes, second_meshes) =
        (meshes_of(PIECE_MATERIAL), meshes_of(SECOND_PIECE_MATERIAL));
    assert_eq!(first_meshes.len(), 4);
    assert!(first_meshes.windows(2).all(|w| w[0] == w[1]));
    assert_eq!(second_meshes.len(), 4);
    assert!(second_meshes.windows(2).all(|w| w[0] == w[1]));
    assert_ne!(
        first_meshes[0], second_meshes[0],
        "each part has its own mesh"
    );
}

#[test]
fn a_camera_jumping_several_cells_builds_four_nearest_in_view_first() {
    let field = strip_field();
    let mut rig = Rig::new(field.clone());

    rig.render(along_strip(STRIP_EYE));
    rig.render(along_strip(Vec3::new(8.0, 0.5, -200.0)));

    let cells = sorted(
        rig.backend
            .uploads_in(1)
            .iter()
            .map(|u| strip_cell_of(&field, u, default_part(), 1..30))
            .collect(),
    );
    assert_eq!(
        cells,
        vec![Some(13), Some(14), Some(15), Some(16)],
        "of cells 9 to 17 in reach, the four nearest ahead of the camera"
    );
}

#[test]
fn scoping_in_raises_the_build_cap_to_sixteen() {
    let field = strip_field();
    let mut rig = Rig::new(field.clone());
    let scoped = camera(STRIP_EYE, Vec3::NEG_Z, fov_zoomed_by(4.0));

    rig.render(along_strip(STRIP_EYE));
    rig.render(scoped);
    rig.render(scoped);

    let cells = sorted(
        rig.backend
            .uploads_in(1)
            .iter()
            .map(|u| strip_cell_of(&field, u, default_part(), 1..30))
            .collect(),
    );
    assert_eq!(
        cells,
        (5..=15).map(Some).collect::<Vec<_>>(),
        "all eleven new cells in reach build on the frame the zoom rises"
    );
    assert!(rig.backend.uploads_in(2).is_empty());
}

#[test]
fn without_set_fade_the_default_band_is_40_to_60_m() {
    let mut rig = Rig::build(strip_field(), default_pieces(), REFERENCE_FOV, None);

    rig.render(along_strip(STRIP_EYE));

    assert_eq!(rig.backend.fades.last(), Some(&(40.0, 60.0)));
}

#[test]
fn a_camera_with_a_degenerate_field_of_view_renders_within_the_zoom_cap() {
    for vertical_fov in [0.0, 1e-6] {
        let mut rig = Rig::new(strip_field());

        rig.render(camera(STRIP_EYE, Vec3::NEG_Z, vertical_fov));

        for &(start, end) in &rig.backend.fades {
            assert!(start.is_finite() && end.is_finite(), "fov {vertical_fov}");
            assert!(end <= 64.0 * 60.0, "fov {vertical_fov}: band end {end}");
        }
        assert!(
            rig.backend.uploads.len() <= 64 * 4 + 8,
            "fov {vertical_fov}: {} cells built, more than a 64x reach holds",
            rig.backend.uploads.len()
        );
    }
}

/// A backend with no retained sets: `register_instances` returns 0, as the trait default does,
/// and the calls are counted.
struct NoRetainedSets {
    inner: CountingBackend,
    registers: usize,
    draws_of_set_zero: usize,
}

impl RendererBackend for NoRetainedSets {
    fn resize(&mut self, width: u32, height: u32) {
        self.inner.resize(width, height);
    }
    fn register_mesh(&mut self, vertices: &[[f32; 3]]) -> u32 {
        self.inner.register_mesh(vertices)
    }
    fn register_indexed_mesh(
        &mut self,
        vertices: &[[f32; 3]],
        normals: &[[f32; 3]],
        ao: &[f32],
        geometry_type: &[u32],
        light_level: &[f32],
        block_light_rgb: &[[f32; 3]],
        sky_exposed: &[f32],
        material: &[u32],
        indices: &[u32],
    ) -> u32 {
        self.inner.register_indexed_mesh(
            vertices,
            normals,
            ao,
            geometry_type,
            light_level,
            block_light_rgb,
            sky_exposed,
            material,
            indices,
        )
    }
    fn unregister_mesh(&mut self, mesh: u32) {
        self.inner.unregister_mesh(mesh);
    }
    fn begin_frame(&mut self, camera: ViewCamera) -> Result<(), FrameError> {
        self.inner.begin_frame(camera)
    }
    fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
        self.inner.enqueue_draw(mesh, instances);
    }
    fn submit_frame(&mut self) {
        self.inner.submit_frame();
    }
    fn set_materials(&mut self, materials: &[MaterialGpu]) {
        self.inner.set_materials(materials);
    }
    fn update_lighting(&mut self, lighting: LightingGpu) {
        self.inner.update_lighting(lighting);
    }
    fn add_point_light(&mut self, position: Vec3, color: Vec3, intensity: f32, range: f32) -> u32 {
        self.inner
            .add_point_light(position, color, intensity, range)
    }
    fn remove_light(&mut self, id: u32) -> bool {
        self.inner.remove_light(id)
    }
    fn set_light_position(&mut self, id: u32, position: Vec3) {
        self.inner.set_light_position(id, position);
    }
    fn set_light_enabled(&mut self, id: u32, enabled: bool) {
        self.inner.set_light_enabled(id, enabled);
    }
    fn set_shadow_quality(&mut self, quality: u8) -> u8 {
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}

    fn register_instances(&mut self, _instances: &[InstanceGpu]) -> u32 {
        self.registers += 1;
        0
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, set: u32, _range: Range<u32>) {
        if set == 0 {
            self.draws_of_set_zero += 1;
        }
    }
}

#[test]
fn a_backend_without_retained_sets_is_registered_once_per_cell_and_given_no_draws() {
    let mut rig = Rig::new(strip_field());
    let mut backend = NoRetainedSets {
        inner: CountingBackend::new(),
        registers: 0,
        draws_of_set_zero: 0,
    };
    let sphere = backend.register_mesh(&[[0.0; 3]]);
    let cube = backend.register_mesh(&[[0.0; 3]]);

    for _ in 0..60 {
        rig.scene
            .render::<NoActor, NoActor>(
                &mut backend,
                &[],
                &[],
                sphere,
                cube,
                along_strip(STRIP_EYE),
            )
            .expect("the backend always begins a frame");
    }

    assert_eq!(backend.registers, 4, "one register per cell in reach, once");
    assert_eq!(backend.draws_of_set_zero, 0, "set 0 means no set");
}
