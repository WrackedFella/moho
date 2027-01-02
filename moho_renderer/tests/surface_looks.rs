//! Named surfaces draw once each with the look of their name, and a look is replaced
//! without uploading a mesh again.

use glam::Vec3;
use moho_render_api::{
    InstanceGpu, MaterialGpu, SurfaceLook, SurfaceLooks, WorldMesh, WorldMeshId,
};
use moho_renderer::{FrameError, Lens, RendererBackend, Scene, ViewCamera};
use std::collections::BTreeMap;

const FIELD: WorldMeshId = WorldMeshId(1);
const SECOND_FIELD: WorldMeshId = WorldMeshId(2);
const WALL: WorldMeshId = WorldMeshId(3);

const IDENTITY: [[f32; 4]; 4] = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

/// What an instance says about its draw: `(model, material, object_type)`.
type Seen = ([[f32; 4]; 4], u32, u32);

/// One recorded draw: `(mesh handle, look or texture handle, instances)`.
type Draw = (u32, u32, Vec<Seen>);

/// Records every kind of draw and every upload.
#[derive(Default)]
struct Recorder {
    uploaded: u32,
    unregistered: u32,
    looks_calls: u32,
    looks: SurfaceLooks,
    surface: Vec<Draw>,
    textured: Vec<Draw>,
    plain: Vec<(u32, Vec<Seen>)>,
}

fn seen(instances: &[InstanceGpu]) -> Vec<Seen> {
    instances
        .iter()
        .map(|i| (i.model, i.material, i.object_type))
        .collect()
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
    fn unregister_mesh(&mut self, _mesh: u32) {
        self.unregistered += 1;
    }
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
        self.looks_calls += 1;
        self.looks = looks.clone();
    }
    fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
        self.plain.push((mesh, seen(instances)));
    }
    fn enqueue_textured_draw(&mut self, mesh: u32, texture: u32, instances: &[InstanceGpu]) {
        self.textured.push((mesh, texture, seen(instances)));
    }
    fn enqueue_surface_draw(&mut self, mesh: u32, look: u32, instances: &[InstanceGpu]) {
        self.surface.push((mesh, look, seen(instances)));
    }
    fn submit_frame(&mut self) {}
    fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
}

impl Recorder {
    fn next_frame(&mut self) {
        self.surface.clear();
        self.textured.clear();
        self.plain.clear();
    }

    /// The handle the backend gave the mesh uploaded `n`th.
    fn mesh(&self, n: u32) -> u32 {
        assert!(n < self.uploaded, "mesh {n} was not uploaded");
        101 + n
    }

    /// Every mesh handle that any kind of draw named, ignoring empty plain draws.
    fn drawn_meshes(&self) -> Vec<u32> {
        let plain = self
            .plain
            .iter()
            .filter(|(_, instances)| !instances.is_empty())
            .map(|(mesh, _)| *mesh);
        let textured = self.textured.iter().map(|(mesh, _, _)| *mesh);
        let surface = self.surface.iter().map(|(mesh, _, _)| *mesh);
        plain.chain(textured).chain(surface).collect()
    }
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

fn looks(entries: &[(&str, [f32; 3])]) -> SurfaceLooks {
    let map: BTreeMap<String, SurfaceLook> = entries
        .iter()
        .map(|(name, colour)| (name.to_string(), SurfaceLook::new(*colour)))
        .collect();
    SurfaceLooks::new(map).expect("a valid set")
}

fn camera() -> ViewCamera {
    ViewCamera {
        view: glam::Mat4::IDENTITY,
        eye: Vec3::new(0.0, 0.0, 5.0),
        lens: Lens {
            vertical_fov: 1.0,
            near: 0.1,
        },
    }
}

fn render(scene: &mut Scene, backend: &mut Recorder) {
    scene
        .render::<Prop, Prop>(backend, &[], &[], 0, 0, camera())
        .expect("the recorder accepts the frame");
}

/// Never constructed: the tests draw no spheres or cubes.
#[derive(Copy, Clone, Debug)]
struct Prop;

impl moho_render_api::Renderable for Prop {
    type Material = Flat;

    fn material(&self) -> &Flat {
        &Flat
    }

    fn to_instance_with_material(&self, material_index: u32) -> InstanceGpu {
        InstanceGpu {
            model: IDENTITY,
            material: material_index,
            object_type: 1,
            ..bytemuck::Zeroable::zeroed()
        }
    }
}

#[derive(Copy, Clone, Debug)]
struct Flat;

impl moho_render_api::RenderMaterial for Flat {
    fn to_gpu(&self) -> MaterialGpu {
        MaterialGpu {
            albedo: [1.0; 4],
            params: [0.0; 4],
        }
    }

    fn dedup_key(&self) -> moho_render_api::MaterialKey {
        moho_render_api::MaterialKey {
            variant: 0,
            albedo_bits: [0; 3],
            fuzz_bits: 0,
            ref_idx_bits: 0,
            extra_bits: [0; 3],
        }
    }
}

const GRASS: [f32; 3] = [0.1, 0.6, 0.1];
const ROCK: [f32; 3] = [0.4, 0.4, 0.4];

/// A grass field, a second grass field and a rock wall, each with material 5.
fn level(scene: &mut Scene) {
    let meshes = scene.world_meshes_mut();
    meshes.upsert_surface(FIELD, triangle(), "grass", 5);
    meshes.upsert_surface(SECOND_FIELD, triangle(), "grass", 5);
    meshes.upsert_surface(WALL, triangle(), "rock", 5);
}

#[test]
fn each_surface_draws_once_with_the_look_of_its_own_name() {
    let mut scene = Scene::new();
    let mut backend = Recorder::default();
    let set = looks(&[("grass", GRASS), ("rock", ROCK)]);
    let (grass, rock) = (
        set.index_of("grass").expect("a grass look"),
        set.index_of("rock").expect("a rock look"),
    );
    scene.world_meshes_mut().set_surface_looks(set);
    level(&mut scene);

    render(&mut scene, &mut backend);

    let at_identity = |material: u32| vec![(IDENTITY, material, 0)];
    assert_eq!(
        backend.surface,
        vec![
            (backend.mesh(0), grass, at_identity(5)),
            (backend.mesh(1), grass, at_identity(5)),
            (backend.mesh(2), rock, at_identity(5)),
        ],
        "each surface once, at identity, with its own look and only that one"
    );
    assert_eq!(
        backend.drawn_meshes().len(),
        3,
        "no surface is drawn a second time as a plain or textured mesh"
    );
    assert_eq!(backend.looks_calls, 1, "the set reaches the backend once");
    assert_eq!(backend.looks.index_of("grass"), Some(grass));
}

#[test]
fn a_surface_without_a_look_submits_what_a_plain_mesh_does() {
    let plain_draws = |build: fn(&mut Scene), with_looks: bool| {
        let mut scene = Scene::new();
        let mut backend = Recorder::default();
        if with_looks {
            scene
                .world_meshes_mut()
                .set_surface_looks(looks(&[("grass", GRASS), ("rock", ROCK)]));
        }
        build(&mut scene);
        render(&mut scene, &mut backend);
        (backend.plain, backend.textured, backend.surface)
    };
    let terrain = |scene: &mut Scene| {
        let meshes = scene.world_meshes_mut();
        meshes.upsert(FIELD, triangle(), 5);
        meshes.upsert(WALL, triangle(), 6);
    };
    let unnamed = |scene: &mut Scene| {
        let meshes = scene.world_meshes_mut();
        meshes.upsert_surface(FIELD, triangle(), "moss", 5);
        meshes.upsert_surface(WALL, triangle(), "sand", 6);
    };

    let plain = plain_draws(terrain, false);
    let terrain_beside_looks = plain_draws(terrain, true);
    let unnamed_beside_looks = plain_draws(unnamed, true);
    let unnamed_without_looks = plain_draws(unnamed, false);

    assert_eq!(plain.1.len(), 2, "the plain meshes draw as textured draws");
    assert!(plain.2.is_empty(), "a plain mesh makes no surface draw");
    assert_eq!(terrain_beside_looks, plain, "terrain is unchanged by looks");
    assert_eq!(
        unnamed_beside_looks, plain,
        "a name without a look is a plain mesh"
    );
    assert_eq!(
        unnamed_without_looks, plain,
        "and so is any name with no looks at all"
    );
}

#[test]
fn replacing_a_look_recolours_every_surface_with_it_and_uploads_no_mesh() {
    let mut scene = Scene::new();
    let mut backend = Recorder::default();
    scene
        .world_meshes_mut()
        .set_surface_looks(looks(&[("grass", GRASS), ("rock", ROCK)]));
    level(&mut scene);
    render(&mut scene, &mut backend);
    let uploaded = backend.uploaded;
    backend.next_frame();
    let new_grass = [0.9, 0.9, 0.2];
    let new_set = looks(&[("alpine", [0.0; 3]), ("grass", new_grass), ("rock", ROCK)]);
    let (grass, rock) = (
        new_set.index_of("grass").expect("a grass look"),
        new_set.index_of("rock").expect("a rock look"),
    );

    scene.world_meshes_mut().set_surface_looks(new_set);
    render(&mut scene, &mut backend);

    let drawn: Vec<(u32, u32)> = backend
        .surface
        .iter()
        .map(|(mesh, look, _)| (*mesh, *look))
        .collect();
    let colour_of = |look: u32| {
        backend
            .looks
            .iter()
            .nth(look as usize)
            .expect("the look exists")
            .colour
    };
    assert_eq!(
        drawn,
        vec![
            (backend.mesh(0), grass),
            (backend.mesh(1), grass),
            (backend.mesh(2), rock)
        ],
        "both grass surfaces follow the new index of grass"
    );
    assert_eq!(
        colour_of(grass),
        new_grass,
        "and the backend holds the new colour"
    );
    assert_eq!(backend.looks_calls, 2, "one upload for each set given");
    assert_eq!(backend.uploaded, uploaded, "no mesh was uploaded again");
    assert_eq!(backend.unregistered, 0, "and none was freed");
}

#[test]
fn a_look_taken_away_gives_the_surface_its_own_material_back() {
    let mut scene = Scene::new();
    let mut backend = Recorder::default();
    scene
        .world_meshes_mut()
        .set_surface_looks(looks(&[("grass", GRASS), ("rock", ROCK)]));
    level(&mut scene);
    render(&mut scene, &mut backend);
    let first_frame = backend.surface.len();
    backend.next_frame();

    scene
        .world_meshes_mut()
        .set_surface_looks(looks(&[("rock", ROCK)]));
    render(&mut scene, &mut backend);

    assert_eq!(first_frame, 3, "every surface had a look at first");
    assert_eq!(
        backend.surface.len(),
        1,
        "only the rock wall still has a look"
    );
    assert_eq!(
        backend.textured,
        vec![
            (backend.mesh(0), 0, vec![(IDENTITY, 5, 0)]),
            (backend.mesh(1), 0, vec![(IDENTITY, 5, 0)]),
        ],
        "the grass fields draw again as plain meshes with their own material"
    );
    assert_eq!(backend.uploaded, 3, "taking a look away uploads no mesh");
}
