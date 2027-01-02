//! Which draws a scene submits for level surfaces whose names have, lack, gain and lose a look.

use glam::Vec3;
use moho_render_api::{
    InstanceGpu, MaterialGpu, MaterialKey, RenderMaterial, Renderable, SurfaceLook, SurfaceLooks,
    WorldMesh, WorldMeshId,
};
use moho_renderer::{FrameError, Lens, LightingGpu, RendererBackend, Scene, ViewCamera};

const FIELD: WorldMeshId = WorldMeshId(1);
const WALL: WorldMeshId = WorldMeshId(2);
const SECOND_FIELD: WorldMeshId = WorldMeshId(3);

/// An actor type the tests never instantiate; `Scene::render` needs the type parameters.
#[derive(Copy, Clone, Debug)]
struct NoActor;

impl RenderMaterial for NoActor {
    fn to_gpu(&self) -> MaterialGpu {
        unreachable!("no actor is drawn")
    }
    fn dedup_key(&self) -> MaterialKey {
        unreachable!("no actor is drawn")
    }
}

impl Renderable for NoActor {
    type Material = Self;
    fn material(&self) -> &Self {
        self
    }
    fn to_instance_with_material(&self, _material_index: u32) -> InstanceGpu {
        unreachable!("no actor is drawn")
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Call {
    Register { mesh: u32, material: u32 },
    Unregister { mesh: u32 },
    Draw { mesh: u32, material: u32 },
    SurfaceDraw { mesh: u32, colour: [f32; 3] },
}

/// Records what the scene asks for, resolving a look's index against the last set given.
#[derive(Default)]
struct Recorder {
    looks: SurfaceLooks,
    next_mesh: u32,
    calls: Vec<Call>,
}

impl RendererBackend for Recorder {
    fn set_surface_looks(&mut self, looks: &SurfaceLooks) {
        self.looks = looks.clone();
    }
    fn enqueue_surface_draw(&mut self, mesh: u32, look: u32, instances: &[InstanceGpu]) {
        let look = self
            .looks
            .iter()
            .nth(look as usize)
            .expect("a look of the set");
        for instance in instances {
            assert_eq!(instance.model, glam::Mat4::IDENTITY.to_cols_array_2d());
            let colour = look.colour;
            self.calls.push(Call::SurfaceDraw { mesh, colour });
        }
    }
    fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
        for instance in instances {
            let material = instance.material;
            self.calls.push(Call::Draw { mesh, material });
        }
    }
    fn unregister_mesh(&mut self, mesh: u32) {
        self.calls.push(Call::Unregister { mesh });
    }

    fn resize(&mut self, _width: u32, _height: u32) {}
    fn register_mesh(&mut self, _vertices: &[[f32; 3]]) -> u32 {
        unreachable!("world meshes are indexed")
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
        material: &[u32],
        _indices: &[u32],
    ) -> u32 {
        self.next_mesh += 1;
        self.calls.push(Call::Register {
            mesh: self.next_mesh,
            material: material[0],
        });
        self.next_mesh
    }
    fn begin_frame(&mut self, _camera: ViewCamera) -> Result<(), FrameError> {
        Ok(())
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

fn triangle() -> WorldMesh {
    WorldMesh::new(
        vec![[0.0; 3], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        vec![[0.0, 1.0, 0.0]; 3],
        vec![1.0; 3],
        vec![[1.0; 3]; 3],
        vec![1.0; 3],
        vec![0; 3],
        vec![0, 1, 2],
    )
    .expect("the fixture mesh is well formed")
}

fn looks<const N: usize>(colours: [(&str, [f32; 3]); N]) -> SurfaceLooks {
    let looks = colours.map(|(name, colour)| (name.to_owned(), SurfaceLook::new(colour)));
    SurfaceLooks::new(looks.into_iter().collect()).expect("valid looks")
}

fn frame(scene: &mut Scene, recorder: &mut Recorder) -> Vec<Call> {
    let camera = ViewCamera {
        view: glam::camera::rh::view::look_at_mat4(Vec3::ONE, Vec3::ZERO, Vec3::Y),
        eye: Vec3::ONE,
        lens: Lens {
            vertical_fov: 1.0,
            near: 0.1,
        },
    };
    recorder.calls.clear();
    scene
        .render::<NoActor, NoActor>(recorder, &[], &[], 90, 91, camera)
        .expect("the recorder never fails a frame");
    recorder.calls.clone()
}

const GREEN: [f32; 3] = [0.0, 1.0, 0.0];
const GREY: [f32; 3] = [0.5; 3];
const BROWN: [f32; 3] = [0.4, 0.2, 0.0];

/// A grass field and a rock wall.
fn level() -> Scene {
    let mut scene = Scene::default();
    let meshes = scene.world_meshes_mut();
    meshes.upsert_surface(FIELD, triangle(), "grass", 11);
    meshes.upsert_surface(WALL, triangle(), "rock", 12);
    scene
}

#[test]
fn each_surface_draws_once_with_the_look_of_its_own_name() {
    let mut scene = level();
    let green_and_grey = looks([("grass", GREEN), ("rock", GREY)]);
    scene.world_meshes_mut().set_surface_looks(green_and_grey);

    let calls = frame(&mut scene, &mut Recorder::default());

    assert_eq!(
        calls[2..],
        [
            Call::SurfaceDraw {
                mesh: 1,
                colour: GREEN
            },
            Call::SurfaceDraw {
                mesh: 2,
                colour: GREY
            },
        ]
    );
}

#[test]
fn a_surface_without_a_look_submits_what_a_plain_mesh_does() {
    let mut named = level();
    let sand = looks([("sand", GREY)]);
    named.world_meshes_mut().set_surface_looks(sand);
    let mut plain = Scene::default();
    plain.world_meshes_mut().upsert(FIELD, triangle(), 11);
    plain.world_meshes_mut().upsert(WALL, triangle(), 12);

    let (named, plain) = (
        frame(&mut named, &mut Recorder::default()),
        frame(&mut plain, &mut Recorder::default()),
    );

    assert_eq!(named, plain);
    assert!(
        named.contains(&Call::Draw {
            mesh: 1,
            material: 11
        }),
        "{named:?}"
    );
}

#[test]
fn replacing_a_look_recolours_every_surface_with_it_and_uploads_no_mesh() {
    let mut scene = level();
    let mut recorder = Recorder::default();
    let meshes = scene.world_meshes_mut();
    meshes.upsert_surface(SECOND_FIELD, triangle(), "grass", 13);
    meshes.set_surface_looks(looks([("grass", GREEN)]));
    frame(&mut scene, &mut recorder);

    // "dirt" sorts before "grass", so the looks' order changes too.
    let browner = looks([("dirt", GREY), ("grass", BROWN)]);
    scene.world_meshes_mut().set_surface_looks(browner);
    let calls = frame(&mut scene, &mut recorder);

    assert_eq!(
        calls,
        [
            Call::Draw {
                mesh: 2,
                material: 12
            },
            Call::SurfaceDraw {
                mesh: 1,
                colour: BROWN
            },
            Call::SurfaceDraw {
                mesh: 3,
                colour: BROWN
            },
        ]
    );
}

#[test]
fn a_look_taken_away_gives_the_surface_its_own_material_back() {
    let mut scene = level();
    let mut recorder = Recorder::default();
    let grass = looks([("grass", GREEN)]);
    scene.world_meshes_mut().set_surface_looks(grass);
    frame(&mut scene, &mut recorder);

    scene
        .world_meshes_mut()
        .set_surface_looks(SurfaceLooks::default());
    let calls = frame(&mut scene, &mut recorder);

    assert_eq!(
        calls,
        [
            Call::Draw {
                mesh: 1,
                material: 11
            },
            Call::Draw {
                mesh: 2,
                material: 12
            },
        ]
    );
}
