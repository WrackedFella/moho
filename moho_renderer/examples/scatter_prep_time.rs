//! CPU frame-prep time of scatter: choosing, building, freeing and culling cells and
//! queueing their draws, for a view of at least 20,000 pieces, through a backend that
//! does no GPU work. Run in release:
//!
//! ```text
//! cargo run --release -p moho_renderer --example scatter_prep_time
//! ```
//!
//! Reports the mean and worst frame for a still camera, a walking camera and the same
//! still view at 4x zoom, each with scatter on and off. Exits with failure when the view
//! holds fewer than 20,000 pieces, so the measurement is never of a smaller scene.

use std::io::Write;
use std::ops::Range;
use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{Affine3A, Mat4, Vec3};
use moho_level::{ScatterField, ScatterRule, ScatterSurface};
use moho_render_api::{
    InstanceGpu, MaterialGpu, MaterialKey, RenderMaterial, Renderable, WorldMesh, WorldMeshId,
};
use moho_renderer::{
    FrameError, Lens, LightingGpu, RendererBackend, ScatterPieceDraw, Scene, ViewCamera,
};

const PIECES_IN_VIEW: u64 = 20_000;
const REFERENCE_FOV: f32 = 1.0;
const FIELD_METRES: f32 = 400.0;
/// Pieces per m², as Searchlight's grass rule.
const DENSITY: f32 = 4.0;
/// Parts per piece, as a clump of a few meshes.
const PARTS: u64 = 3;
const WARM_UP_FRAMES: usize = 30;
const MEASURED_FRAMES: usize = 600;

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

/// An actor type never instantiated; `Scene::render` needs the type parameters.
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

/// Accepts every call and does no work; counts the pieces queued in the last frame.
#[derive(Default)]
struct NullBackend {
    next_handle: u32,
    pieces: u64,
}

impl RendererBackend for NullBackend {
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
        self.pieces = 0;
        Ok(())
    }
    fn enqueue_draw(&mut self, _mesh: u32, _instances: &[InstanceGpu]) {}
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
    fn register_instances(&mut self, _instances: &[InstanceGpu]) -> u32 {
        self.next_handle += 1;
        self.next_handle
    }
    fn enqueue_retained_draw(&mut self, _mesh: u32, _set: u32, range: Range<u32>) {
        self.pieces += u64::from(range.end - range.start);
    }
}

fn flat_quad(width: f32) -> WorldMesh {
    let positions = vec![
        [0.0, 0.0, 0.0],
        [width, 0.0, 0.0],
        [width, 0.0, width],
        [0.0, 0.0, width],
    ];
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; 4],
        vec![1.0; 4],
        vec![[1.0; 3]; 4],
        vec![1.0; 4],
        vec![0; 4],
        vec![0, 2, 1, 0, 3, 2],
    )
    .expect("the quad is well formed")
}

fn blade() -> WorldMesh {
    WorldMesh::new(
        vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.5, 0.0]],
        vec![[0.0, 0.0, 1.0]; 3],
        vec![1.0; 3],
        vec![[1.0; 3]; 3],
        vec![1.0; 3],
        vec![0; 3],
        vec![0, 1, 2],
    )
    .expect("the blade is well formed")
}

fn scene() -> Scene {
    let rule: ScatterRule = serde_json::from_str(&format!(
        r#"{{"material":"grass","density":{DENSITY},"pieces":[{{"model":"grass.glb"}}]}}"#
    ))
    .expect("a valid rule");
    let ground = flat_quad(FIELD_METRES);
    let field = Arc::new(ScatterField::new(
        [ScatterSurface {
            key: 0,
            mesh: &ground,
            material: "grass",
        }],
        [("grass", &rule)],
        0,
        1.0,
    ));
    let parts: Vec<(WorldMeshId, Affine3A, u32)> = (0..PARTS)
        .map(|part| (WorldMeshId((7 << 32) + part), Affine3A::IDENTITY, 1))
        .collect();
    let mut scene = Scene::new();
    for (mesh, _, _) in &parts {
        scene.world_meshes_mut().upsert_movable(*mesh, blade());
    }
    let layer = scene.scatter_mut();
    layer.set_field(
        field,
        vec![ScatterPieceDraw {
            rule: "grass".to_owned(),
            piece: 0,
            parts,
            radius: 0.5,
        }],
    );
    layer.set_reference_fov(REFERENCE_FOV);
    scene
}

fn camera(eye: Vec3, vertical_fov: f32) -> ViewCamera {
    ViewCamera {
        view: glam::camera::rh::view::look_at_mat4(eye, eye + Vec3::new(1.0, -0.05, 1.0), Vec3::Y),
        eye,
        lens: Lens {
            vertical_fov,
            near: 0.1,
        },
    }
}

struct Timing {
    mean: Duration,
    worst: Duration,
    pieces: u64,
}

/// Time `MEASURED_FRAMES` renders after a warm-up, the camera at `eye_at(frame)`.
fn time_frames(on: bool, vertical_fov: f32, eye_at: impl Fn(usize) -> Vec3) -> Timing {
    let mut scene = scene();
    scene.scatter_mut().set_enabled(on);
    let mut backend = NullBackend::default();
    let render = |scene: &mut Scene, backend: &mut NullBackend, frame: usize| {
        scene
            .render::<NoActor, NoActor>(
                backend,
                &[],
                &[],
                0,
                0,
                camera(eye_at(frame), vertical_fov),
            )
            .expect("the null backend always begins a frame");
    };
    for frame in 0..WARM_UP_FRAMES {
        render(&mut scene, &mut backend, frame);
    }
    let mut total = Duration::ZERO;
    let mut worst = Duration::ZERO;
    for frame in WARM_UP_FRAMES..WARM_UP_FRAMES + MEASURED_FRAMES {
        let started = Instant::now();
        render(&mut scene, &mut backend, frame);
        let took = started.elapsed();
        total += took;
        worst = worst.max(took);
    }
    Timing {
        mean: total / MEASURED_FRAMES as u32,
        worst,
        pieces: backend.pieces / PARTS,
    }
}

fn main() -> ExitCode {
    let spawn = Vec3::new(120.0, 1.7, 120.0);
    let still = |_frame: usize| spawn;
    // 1.5 m/s at 60 frames a second, across cell borders.
    let walking = |frame: usize| spawn + Vec3::new(1.0, 0.0, 1.0) * (frame as f32 * 0.025);
    let zoomed_fov = 2.0 * ((REFERENCE_FOV / 2.0).tan() / 4.0).atan();

    let mut stdout = std::io::stdout();
    let mut in_view = 0;
    for (label, fov, eye_at) in [
        ("still", REFERENCE_FOV, &still as &dyn Fn(usize) -> Vec3),
        ("walking", REFERENCE_FOV, &walking),
        ("still 4x zoom", zoomed_fov, &still),
    ] {
        for on in [true, false] {
            let timing = time_frames(on, fov, eye_at);
            if on && label == "still" {
                in_view = timing.pieces;
            }
            let written = writeln!(
                stdout,
                "{label:<14} scatter {:<3}  pieces {:>7}  mean {:>8.1} us  worst {:>8.1} us",
                if on { "on" } else { "off" },
                timing.pieces,
                timing.mean.as_secs_f64() * 1e6,
                timing.worst.as_secs_f64() * 1e6,
            );
            if written.is_err() {
                return ExitCode::FAILURE;
            }
        }
    }
    if in_view < PIECES_IN_VIEW {
        eprintln!("the still view holds {in_view} pieces, fewer than {PIECES_IN_VIEW}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
