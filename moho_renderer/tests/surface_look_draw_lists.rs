//! How named surfaces move between the draw lists as meshes and looks are replaced.

use moho_render_api::{
    InstanceGpu, MaterialGpu, SurfaceLook, SurfaceLooks, WorldMesh, WorldMeshId,
};
use moho_renderer::{FrameError, RendererBackend, ViewCamera, WorldMeshes};
use std::collections::BTreeMap;

const A: WorldMeshId = WorldMeshId(1);
const B: WorldMeshId = WorldMeshId(2);
const C: WorldMeshId = WorldMeshId(3);
const D: WorldMeshId = WorldMeshId(4);

/// Uploads get handles 101, 102, ... and every `set_surface_looks` call is recorded.
#[derive(Default)]
struct Recorder {
    uploaded: u32,
    looks_calls: Vec<SurfaceLooks>,
}

impl RendererBackend for Recorder {
    fn update_lighting(&mut self, _lighting: moho_renderer::LightingGpu) {}
    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        0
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
        self.uploaded += 1;
        100 + self.uploaded
    }
    fn unregister_mesh(&mut self, _mesh: u32) {}
    fn add_point_light(
        &mut self,
        _position: glam::Vec3,
        _color: glam::Vec3,
        _intensity: f32,
        _range: f32,
    ) -> u32 {
        0
    }
    fn remove_light(&mut self, _id: u32) -> bool {
        true
    }
    fn set_light_position(&mut self, _id: u32, _position: glam::Vec3) {}
    fn set_light_enabled(&mut self, _id: u32, _enabled: bool) {}
    fn set_shadow_quality(&mut self, quality: u8) -> u8 {
        quality
    }
    fn set_ssao_quality(&mut self, _quality: u8) {}
    fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), FrameError> {
        Ok(())
    }
    fn set_surface_looks(&mut self, looks: &SurfaceLooks) {
        self.looks_calls.push(looks.clone());
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
    fn submit_frame(&mut self) {}
    fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
}

fn triangle() -> WorldMesh {
    WorldMesh::new(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        vec![[0.0, 1.0, 0.0]; 3],
        vec![1.0; 3],
        vec![[1.0; 3]; 3],
        vec![1.0; 3],
        vec![0; 3],
        vec![0, 1, 2],
    )
    .expect("well-formed triangle")
}

fn empty_mesh() -> WorldMesh {
    WorldMesh::new(vec![], vec![], vec![], vec![], vec![], vec![], vec![]).expect("an empty mesh")
}

fn looks(entries: &[(&str, [f32; 3])]) -> SurfaceLooks {
    let map: BTreeMap<String, SurfaceLook> = entries
        .iter()
        .map(|(name, colour)| (name.to_string(), SurfaceLook::new(*colour)))
        .collect();
    SurfaceLooks::new(map).expect("a valid set")
}

fn surface_meshes(meshes: &WorldMeshes) -> Vec<u32> {
    meshes.surface_draws().map(|(mesh, _, _)| mesh).collect()
}

fn textured_meshes(meshes: &WorldMeshes) -> Vec<u32> {
    meshes.textured_draws().map(|(mesh, _, _)| mesh).collect()
}

/// A world with the look "grass" applied and flushed.
fn with_grass(backend: &mut Recorder) -> WorldMeshes {
    let mut meshes = WorldMeshes::new();
    meshes.set_surface_looks(looks(&[("grass", [0.1, 0.6, 0.1])]));
    meshes.flush(backend);
    meshes
}

#[test]
fn replacing_a_named_surface_with_a_plain_mesh_drops_the_name() {
    let mut backend = Recorder::default();
    let mut meshes = with_grass(&mut backend);
    meshes.upsert_surface(A, triangle(), "grass", 3);
    meshes.flush(&mut backend);
    assert_eq!(surface_meshes(&meshes).len(), 1, "named at first");

    meshes.upsert(A, triangle(), 3);
    meshes.flush(&mut backend);

    assert!(surface_meshes(&meshes).is_empty());
    assert_eq!(
        textured_meshes(&meshes).len(),
        1,
        "drawn once, as a plain mesh"
    );
}

#[test]
fn looks_set_twice_before_a_flush_reach_the_backend_once_and_apply_at_the_flush() {
    let mut backend = Recorder::default();
    let mut meshes = WorldMeshes::new();
    meshes.upsert_surface(A, triangle(), "grass", 3);
    meshes.flush(&mut backend);
    assert!(surface_meshes(&meshes).is_empty(), "no looks at first");
    let calls_before = backend.looks_calls.len();

    meshes.set_surface_looks(looks(&[("rock", [0.4; 3])]));
    meshes.set_surface_looks(looks(&[("grass", [0.1, 0.6, 0.1])]));
    let before_flush = surface_meshes(&meshes);
    meshes.flush(&mut backend);

    assert!(
        before_flush.is_empty(),
        "the previous set holds until the flush"
    );
    assert_eq!(
        backend.looks_calls.len(),
        calls_before + 1,
        "one call for both"
    );
    let given = backend.looks_calls.last().expect("a call");
    assert_eq!(given.index_of("grass"), Some(0), "the last set won");
    assert_eq!(given.index_of("rock"), None, "the first was replaced");
    assert_eq!(surface_meshes(&meshes).len(), 1, "applied at the flush");
}

#[test]
fn a_set_applied_earlier_still_draws_until_the_next_set_is_flushed() {
    let mut backend = Recorder::default();
    let mut meshes = with_grass(&mut backend);
    meshes.upsert_surface(A, triangle(), "grass", 3);
    meshes.flush(&mut backend);

    meshes.set_surface_looks(looks(&[("rock", [0.4; 3])]));

    assert_eq!(surface_meshes(&meshes).len(), 1, "still the grass look");
    assert!(textured_meshes(&meshes).is_empty());
}

#[test]
fn each_static_mesh_is_in_exactly_one_list_and_a_movable_in_neither_surface_list() {
    let mut backend = Recorder::default();
    let mut meshes = with_grass(&mut backend);
    meshes.upsert_surface(A, triangle(), "grass", 3);
    meshes.upsert_surface(B, triangle(), "moss", 3);
    meshes.upsert(C, triangle(), 3);
    meshes.upsert_movable(D, triangle());
    meshes.flush(&mut backend);
    meshes.place(D, glam::Affine3A::IDENTITY, 3);

    let surface = surface_meshes(&meshes);
    let mut textured = textured_meshes(&meshes);
    textured.sort_unstable();

    assert_eq!(surface, vec![101], "a, and only once");
    assert_eq!(
        textured,
        vec![102, 103, 104],
        "b and c once each, and d where it is placed"
    );
}

#[test]
fn an_empty_named_mesh_removes_the_live_one() {
    let mut backend = Recorder::default();
    let mut meshes = with_grass(&mut backend);
    meshes.upsert_surface(A, triangle(), "grass", 3);
    meshes.flush(&mut backend);
    assert_eq!(meshes.live_len(), 1);

    meshes.upsert_surface(A, empty_mesh(), "grass", 3);
    meshes.flush(&mut backend);

    assert!(surface_meshes(&meshes).is_empty());
    assert!(textured_meshes(&meshes).is_empty());
    assert_eq!(meshes.live_len(), 0);
}
