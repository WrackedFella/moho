//! A mesh placed as hidden in the main view reaches the backend through its own draw, one
//! frame at a time, and is never part of the ordinary textured draws.

use glam::Vec3;
use moho_render_api::{InstanceGpu, MaterialGpu, Rgba8Image, TextureId, WorldMesh, WorldMeshId};
use moho_renderer::{FrameError, Lens, RendererBackend, Scene, ViewCamera};

const HEAD: WorldMeshId = WorldMeshId(1);
const NECK: WorldMeshId = WorldMeshId(2);
const SKIN: TextureId = TextureId(1);
const FUR: TextureId = TextureId(2);
const NOT_UPLOADED: TextureId = TextureId(99);

/// One recorded draw: `(mesh handle, texture handle, instances)`.
type Draw = (u32, u32, Vec<InstanceGpu>);

/// Records the draws of each kind; uploads get distinct handles so they can be told apart.
#[derive(Default)]
struct Recorder {
    /// Mesh handle of each upload, in upload order.
    meshes: Vec<u32>,
    /// Texture handle of each upload, in upload order.
    textures: Vec<u32>,
    textured: Vec<Draw>,
    hidden: Vec<Draw>,
    plain: Vec<(u32, Vec<InstanceGpu>)>,
    refuse_next_frame: bool,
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
        let handle = 100 + self.meshes.len() as u32;
        self.meshes.push(handle);
        handle
    }
    fn register_texture(&mut self, _image: &Rgba8Image) -> u32 {
        let handle = 50 + self.textures.len() as u32;
        self.textures.push(handle);
        handle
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
        if std::mem::take(&mut self.refuse_next_frame) {
            return Err(FrameError::SurfaceUnavailable);
        }
        Ok(())
    }
    fn enqueue_draw(&mut self, mesh: u32, instances: &[InstanceGpu]) {
        self.plain.push((mesh, instances.to_vec()));
    }
    fn enqueue_textured_draw(&mut self, mesh: u32, texture: u32, instances: &[InstanceGpu]) {
        self.textured.push((mesh, texture, instances.to_vec()));
    }
    fn enqueue_hidden_in_main_view_draw(
        &mut self,
        mesh: u32,
        texture: u32,
        instances: &[InstanceGpu],
    ) {
        self.hidden.push((mesh, texture, instances.to_vec()));
    }
    fn submit_frame(&mut self) {}
    fn set_materials(&mut self, _materials: &[MaterialGpu]) {}
}

impl Recorder {
    fn next_frame(&mut self) {
        self.textured.clear();
        self.hidden.clear();
        self.plain.clear();
    }

    fn mesh(&self, n: usize) -> u32 {
        self.meshes[n]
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

fn image(red: u8) -> Rgba8Image {
    Rgba8Image::new([1, 1], vec![[red, 0, 0, 255]]).expect("one pixel")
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

fn at(x: f32) -> glam::Affine3A {
    glam::Affine3A::from_translation(Vec3::new(x, 0.0, 0.0))
}

/// A scene with a head (textured `SKIN`) and a neck uploaded, and `SKIN` and `FUR` too.
fn scene_with_head_and_neck() -> Scene {
    let mut scene = Scene::new();
    let meshes = scene.world_meshes_mut();
    meshes.upsert_movable(HEAD, triangle());
    meshes.upsert_movable(NECK, triangle());
    meshes.upsert_texture(SKIN, image(10));
    meshes.upsert_texture(FUR, image(20));
    scene
}

fn render(scene: &mut Scene, backend: &mut Recorder) -> Result<(), FrameError> {
    scene.render::<Prop, Prop>(backend, &[], &[], 0, 0, camera())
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
            model: glam::Mat4::IDENTITY.to_cols_array_2d(),
            material: material_index,
            object_type: 1,
            padding: [0, 0],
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

/// The x of each instance of each draw, with its mesh and texture handles.
fn xs(draws: &[Draw]) -> Vec<(u32, u32, Vec<f32>)> {
    draws
        .iter()
        .map(|(mesh, texture, instances)| {
            (
                *mesh,
                *texture,
                instances.iter().map(|i| i.model[3][0]).collect(),
            )
        })
        .collect()
}

#[test]
fn a_characters_head_and_neck_are_hidden_while_another_with_the_same_meshes_is_drawn() {
    let mut scene = scene_with_head_and_neck();
    let mut backend = Recorder::default();
    let meshes = scene.world_meshes_mut();
    meshes.place_hidden_in_main_view(HEAD, at(1.0), 0, Some(SKIN));
    meshes.place_hidden_in_main_view(NECK, at(1.0), 0, None);
    meshes.place_textured(HEAD, at(2.0), 0, SKIN);
    meshes.place(NECK, at(2.0), 0);

    render(&mut scene, &mut backend).expect("the recorder accepts the frame");

    let (head, neck) = (backend.mesh(0), backend.mesh(1));
    let (skin, white) = (backend.textures[0], 0);
    assert_eq!(
        xs(&backend.hidden),
        vec![(head, skin, vec![1.0]), (neck, white, vec![1.0])],
        "the first character's head, with its texture, and neck"
    );
    assert_eq!(
        xs(&backend.textured),
        vec![(head, skin, vec![2.0]), (neck, white, vec![2.0])],
        "the second character's head and neck are drawn as placed"
    );
    assert!(
        backend
            .plain
            .iter()
            .all(|(_, instances)| instances.is_empty()),
        "a hidden placement never falls back to an ordinary draw"
    );
}

#[test]
fn the_hidden_head_follows_the_view_to_another_character() {
    let mut scene = scene_with_head_and_neck();
    let mut backend = Recorder::default();
    let meshes = scene.world_meshes_mut();
    meshes.place_hidden_in_main_view(HEAD, at(1.0), 0, Some(SKIN));
    meshes.place_textured(HEAD, at(2.0), 0, SKIN);
    render(&mut scene, &mut backend).expect("the recorder accepts the frame");
    let (head, skin) = (backend.mesh(0), backend.textures[0]);
    let first_frame = (xs(&backend.hidden), xs(&backend.textured));
    backend.next_frame();

    let meshes = scene.world_meshes_mut();
    meshes.place_textured(HEAD, at(1.0), 0, SKIN);
    meshes.place_hidden_in_main_view(HEAD, at(2.0), 0, Some(SKIN));
    render(&mut scene, &mut backend).expect("the recorder accepts the frame");

    assert_eq!(
        first_frame,
        (vec![(head, skin, vec![1.0])], vec![(head, skin, vec![2.0])]),
        "first frame: the first character's head is hidden"
    );
    assert_eq!(
        xs(&backend.hidden),
        vec![(head, skin, vec![2.0])],
        "next frame: the second character's head is hidden"
    );
    assert_eq!(
        xs(&backend.textured),
        vec![(head, skin, vec![1.0])],
        "next frame: the first character's head is drawn again"
    );
}

#[test]
fn hidden_placements_of_one_mesh_share_a_draw_per_texture() {
    let mut scene = scene_with_head_and_neck();
    let mut backend = Recorder::default();
    let meshes = scene.world_meshes_mut();
    meshes.place_hidden_in_main_view(HEAD, at(1.0), 0, Some(SKIN));
    meshes.place_hidden_in_main_view(HEAD, at(2.0), 0, Some(SKIN));
    meshes.place_hidden_in_main_view(HEAD, at(3.0), 0, Some(FUR));
    meshes.place_hidden_in_main_view(HEAD, at(4.0), 0, Some(NOT_UPLOADED));
    meshes.place_hidden_in_main_view(HEAD, at(5.0), 0, None);
    meshes.place_hidden_in_main_view(WorldMeshId(50), at(6.0), 0, Some(SKIN));

    render(&mut scene, &mut backend).expect("the recorder accepts the frame");

    let head = backend.mesh(0);
    let (skin, fur) = (backend.textures[0], backend.textures[1]);
    assert_eq!(
        xs(&backend.hidden),
        vec![
            (head, skin, vec![1.0, 2.0]),
            (head, fur, vec![3.0]),
            (head, 0, vec![4.0, 5.0]),
        ],
        "one draw per texture; an unknown texture is white; an unknown mesh is skipped"
    );
}

#[test]
fn a_hidden_placement_lasts_one_frame_even_a_refused_one() {
    let mut scene = scene_with_head_and_neck();
    let mut backend = Recorder::default();
    scene
        .world_meshes_mut()
        .place_hidden_in_main_view(HEAD, at(1.0), 0, Some(SKIN));
    backend.refuse_next_frame = true;
    let refused = render(&mut scene, &mut backend);
    let after_refused = backend.hidden.len();

    render(&mut scene, &mut backend).expect("the recorder accepts the frame");
    let after_unplaced = backend.hidden.len();
    scene
        .world_meshes_mut()
        .place_hidden_in_main_view(HEAD, at(2.0), 0, Some(SKIN));
    render(&mut scene, &mut backend).expect("the recorder accepts the frame");
    let after_placed = backend.hidden.len();
    render(&mut scene, &mut backend).expect("the recorder accepts the frame");

    assert!(refused.is_err(), "the first frame is refused");
    assert_eq!(after_refused, 0, "a refused frame draws nothing");
    assert_eq!(
        after_unplaced, 0,
        "the refused frame used the placement up; the next frame has none"
    );
    assert_eq!(after_placed, 1, "a fresh placement is drawn in its frame");
    assert_eq!(
        backend.hidden.len(),
        after_placed,
        "and is gone the frame after"
    );
}

#[test]
fn one_mesh_placed_both_ways_in_a_frame_is_listed_and_enqueued_once_in_each_kind() {
    let mut scene = scene_with_head_and_neck();
    let mut backend = Recorder::default();
    scene.world_meshes_mut().flush(&mut backend);
    let meshes = scene.world_meshes_mut();
    meshes.place_textured(HEAD, at(2.0), 0, SKIN);
    meshes.place_hidden_in_main_view(HEAD, at(1.0), 0, Some(SKIN));

    let listed_textured: Vec<f32> = scene
        .world_meshes_mut()
        .textured_draws()
        .map(|(_, _, i)| i.model[3][0])
        .collect();
    let listed_hidden: Vec<f32> = scene
        .world_meshes_mut()
        .hidden_in_main_view_draws()
        .map(|(_, _, i)| i.model[3][0])
        .collect();
    render(&mut scene, &mut backend).expect("the recorder accepts the frame");

    let (head, skin) = (backend.mesh(0), backend.textures[0]);
    assert_eq!(listed_textured, vec![2.0], "only the ordinary placement");
    assert_eq!(listed_hidden, vec![1.0], "only the hidden placement");
    assert_eq!(xs(&backend.textured), vec![(head, skin, vec![2.0])]);
    assert_eq!(xs(&backend.hidden), vec![(head, skin, vec![1.0])]);
}

#[test]
fn a_hidden_placement_of_a_removed_mesh_draws_nothing_and_does_not_panic() {
    let mut scene = scene_with_head_and_neck();
    let mut backend = Recorder::default();
    scene.world_meshes_mut().flush(&mut backend);
    let meshes = scene.world_meshes_mut();
    meshes.place_hidden_in_main_view(HEAD, at(1.0), 0, Some(SKIN));
    meshes.place_hidden_in_main_view(NECK, at(1.0), 0, None);
    meshes.remove(HEAD);

    render(&mut scene, &mut backend).expect("the recorder accepts the frame");

    let neck = backend.mesh(1);
    assert_eq!(
        xs(&backend.hidden),
        vec![(neck, 0, vec![1.0])],
        "the removed head is skipped, the live neck is drawn"
    );
    assert_eq!(
        scene.world_meshes_mut().hidden_in_main_view_draws().count(),
        0,
        "the frame used the placements up"
    );
}
