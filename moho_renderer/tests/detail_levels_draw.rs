//! Scene-level detail-level behaviour through a counting backend: the triangles submitted for
//! drawing when each copy of a model is placed at the level its projected size calls for.

use std::collections::HashMap;

use glam::{Affine3A, Vec3};
use moho_render_api::{
    InstanceGpu, MaterialGpu, MaterialKey, RenderMaterial, Renderable, WorldMesh, WorldMeshId,
};
use moho_renderer::detail::{pick_level, projected_size};
use moho_renderer::{FrameError, Lens, LightingGpu, RendererBackend, Scene, ViewCamera};

const COPIES: usize = 200;
const FAR: f32 = 300.0;
const NEAR: f32 = 10.0;
const RADIUS: f32 = 1.0;
const VERTICAL_FOV: f32 = 70.0 * std::f32::consts::PI / 180.0;
/// Triangles of lod0, lod1 and lod2.
const TRIANGLES: [usize; 3] = [1000, 400, 150];
/// The default switch sizes of levels 1 and 2.
const SWITCHES: [f32; 2] = [0.10, 0.04];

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
            model: glam::Mat4::IDENTITY.to_cols_array_2d(),
            material: material_index,
            object_type: 0,
            padding: [0, 0],
        }
    }
}

/// Counts the triangles of every mesh registered and every instance enqueued for drawing.
struct CountingBackend {
    next_handle: u32,
    triangles_of: HashMap<u32, usize>,
    drawn_triangles: usize,
    drawn_instances: usize,
    /// Instances enqueued for a mesh this backend never registered.
    unknown_instances: usize,
}

impl CountingBackend {
    fn new() -> Self {
        Self {
            next_handle: 100,
            triangles_of: HashMap::new(),
            drawn_triangles: 0,
            drawn_instances: 0,
            unknown_instances: 0,
        }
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
        indices: &[u32],
    ) -> u32 {
        self.next_handle += 1;
        self.triangles_of
            .insert(self.next_handle, indices.len() / 3);
        self.next_handle
    }
    fn unregister_mesh(&mut self, _mesh: u32) {}
    fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), FrameError> {
        Ok(())
    }
    fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
        match self.triangles_of.get(&mesh) {
            Some(triangles) => {
                self.drawn_triangles += triangles * instances.len();
                self.drawn_instances += instances.len();
            }
            None => self.unknown_instances += instances.len(),
        }
    }
    fn submit_frame(&mut self) {}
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
}

/// A mesh of `triangles` separate small triangles.
fn mesh_of_triangles(triangles: usize) -> WorldMesh {
    let mut positions = Vec::with_capacity(triangles * 3);
    for i in 0..triangles {
        let x = i as f32 * 0.001;
        positions.push([x, 0.0, 0.0]);
        positions.push([x + 0.0005, 0.0, 0.0]);
        positions.push([x, 0.0005, 0.0]);
    }
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 0.0, 1.0]; n],
        vec![1.0; n],
        vec![[1.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        (0..n as u32).collect(),
    )
    .expect("fixture mesh is well formed")
}

fn level_mesh_id(level: usize) -> WorldMeshId {
    WorldMeshId(level as u64 + 1)
}

fn camera(vertical_fov: f32) -> ViewCamera {
    let eye = Vec3::ZERO;
    ViewCamera {
        view: glam::camera::rh::view::look_at_mat4(eye, eye + Vec3::NEG_Z, Vec3::Y),
        eye,
        lens: Lens {
            vertical_fov,
            near: 0.1,
        },
    }
}

/// Copy `i` of `COPIES`, spread from `NEAR` to `FAR` metres ahead of the camera.
fn copy_distance(i: usize) -> f32 {
    NEAR + (FAR - NEAR) * i as f32 / (COPIES - 1) as f32
}

/// Triangles submitted for one frame of `COPIES` copies, each placed at the level
/// `choose` gives for its distance; the three levels are registered once.
fn triangles_drawn(choose: impl Fn(f32) -> usize) -> Drawn {
    let mut backend = CountingBackend::new();
    let sphere = backend.register_mesh(&[[0.0; 3]]);
    let cube = backend.register_mesh(&[[0.0; 3]]);
    let mut scene = Scene::new();
    for (level, triangles) in TRIANGLES.into_iter().enumerate() {
        scene
            .world_meshes_mut()
            .upsert_movable(level_mesh_id(level), mesh_of_triangles(triangles));
    }
    for i in 0..COPIES {
        let distance = copy_distance(i);
        let level = choose(distance);
        scene.world_meshes_mut().place(
            level_mesh_id(level),
            Affine3A::from_translation(Vec3::new(0.0, 0.0, -distance)),
            0,
        );
    }

    scene
        .render::<NoActor, NoActor>(&mut backend, &[], &[], sphere, cube, camera(VERTICAL_FOV))
        .expect("the counting backend always begins a frame");

    Drawn {
        triangles: backend.drawn_triangles,
        instances: backend.drawn_instances,
        unknown: backend.unknown_instances,
    }
}

struct Drawn {
    triangles: usize,
    instances: usize,
    unknown: usize,
}

/// A model file with the three-level group `rock_lod0` to `rock_lod2` and no meshes.
fn three_level_model() -> moho_level::Model {
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("detail_levels_draw.gltf");
    let gltf = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [
            { "name": "model", "children": [1, 2, 3] },
            { "name": "rock_lod0" },
            { "name": "rock_lod1" },
            { "name": "rock_lod2" },
        ],
    });
    std::fs::write(&path, gltf.to_string()).expect("the temp dir is writable");
    moho_level::load_model(&path).expect("the group loads")
}

#[test]
fn a_loaded_models_own_switches_pick_every_level_in_order() {
    let model = three_level_model();
    let switches: Vec<f32> = model
        .detail_levels()
        .iter()
        .filter_map(|level| level.switch_size)
        .collect();

    assert_eq!(model.detail_levels().len(), 3);
    assert_eq!(switches.len(), 2, "n - 1 switches for n levels");
    let picks: Vec<usize> = [1.0, 0.5, 0.099, 0.039, 0.001]
        .into_iter()
        .map(|size| pick_level(size, &switches, None))
        .collect();
    assert_eq!(picks, vec![0, 0, 1, 2, 2]);
}

#[test]
fn two_hundred_copies_to_300_m_draw_half_the_triangles() {
    let lod0_only = triangles_drawn(|_| 0);
    let by_size = triangles_drawn(|distance| {
        let size = projected_size(RADIUS, distance, VERTICAL_FOV);
        pick_level(size, &SWITCHES, None)
    });

    assert_eq!(lod0_only.triangles, COPIES * TRIANGLES[0]);
    for drawn in [&lod0_only, &by_size] {
        assert_eq!(drawn.instances, COPIES, "every copy is drawn");
        assert_eq!(drawn.unknown, 0, "no copy draws a mesh nobody registered");
    }
    assert!(
        by_size.triangles * 2 <= lod0_only.triangles,
        "{} triangles against {} at lod0 only",
        by_size.triangles,
        lod0_only.triangles
    );
    // Copy i is 10 + 290 i / 199 m away. Size is 1 / (d tan 35 deg), so lod0 holds to
    // d = 14.28 m (copies 0 to 2), lod1 to d = 35.70 m (copies 3 to 17), lod2 beyond
    // (copies 18 to 199): 3 * 1000 + 15 * 400 + 182 * 150.
    assert_eq!(by_size.triangles, 36_300);
}
