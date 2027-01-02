//! Times the load of a 1 km x 1 km level with about 50,000 baked solid pieces, and the build of
//! their collision: the level and its bake read, each piece model's collision shape, then one
//! merged mesh per cell. The bake itself is made first and not timed.
//!
//! Run with `cargo run --release -p moho_level --example baked_solids_load`.

use std::io::Write;
use std::path::Path;
use std::time::Instant;

use glam::Vec3;
use moho_level::{AgentProfile, NavMesh, load, load_model, piece_collision, solid_cells};
use moho_physics::{HitTag, PhysicsWorld};
use moho_render_api::{WorldMesh, WorldMeshId};
use serde_json::{Value, json};

const RULE: &str = "[rock]\nmaterial = \"stone\"\ndensity = 0.025\ninteraction = \"solid\"\n\
                    pieces = [{ model = \"rock.glb\" }]\n";

/// A glTF binary of a box from `min` to `max` on a node called `name`; `material` names the
/// mesh's material; an empty `player_spawn` node comes with it.
fn box_glb(name: &str, (min, max): (Vec3, Vec3), material: Option<&str>) -> Vec<u8> {
    let corners: [[f32; 3]; 8] = std::array::from_fn(|corner| {
        let pick = |bit: usize, low: f32, high: f32| if corner & bit == 0 { low } else { high };
        [
            pick(1, min.x, max.x),
            pick(2, min.y, max.y),
            pick(4, min.z, max.z),
        ]
    });
    let indices: [u32; 36] = [
        0, 2, 3, 0, 3, 1, 4, 5, 7, 4, 7, 6, 0, 4, 6, 0, 6, 2, 1, 3, 7, 1, 7, 5, 0, 1, 5, 0, 5, 4,
        2, 6, 7, 2, 7, 3,
    ];
    let mut bin = Vec::new();
    for corner in corners {
        bin.extend(corner.iter().flat_map(|v| v.to_le_bytes()));
    }
    for _ in corners {
        bin.extend([0.0_f32, 1.0, 0.0].iter().flat_map(|v| v.to_le_bytes()));
    }
    bin.extend(indices.iter().flat_map(|i| i.to_le_bytes()));
    let mut primitive = json!({ "attributes": { "POSITION": 0, "NORMAL": 1 }, "indices": 2 });
    let mut doc = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0, 1] }],
        "nodes": [{ "name": name, "mesh": 0 }, { "name": "player_spawn" }],
        "accessors": [
            { "bufferView": 0, "componentType": 5126, "count": 8, "type": "VEC3",
              "min": [min.x, min.y, min.z], "max": [max.x, max.y, max.z] },
            { "bufferView": 1, "componentType": 5126, "count": 8, "type": "VEC3" },
            { "bufferView": 2, "componentType": 5125, "count": 36, "type": "SCALAR" },
        ],
        "bufferViews": [
            { "buffer": 0, "byteOffset": 0, "byteLength": 96 },
            { "buffer": 0, "byteOffset": 96, "byteLength": 96 },
            { "buffer": 0, "byteOffset": 192, "byteLength": 144 },
        ],
        "buffers": [{ "byteLength": bin.len() }],
    });
    if let Some(material) = material {
        primitive["material"] = json!(0);
        doc["materials"] = json!([{ "name": material }]);
    }
    doc["meshes"] = json!([{ "primitives": [primitive] }]);
    pack(&doc, &bin)
}

fn pack(doc: &Value, bin: &[u8]) -> Vec<u8> {
    let mut json = serde_json::to_vec(doc).expect("json");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total = u32::try_from(12 + 8 + json.len() + 8 + bin.len()).expect("a small file");
    let mut out = b"glTF".to_vec();
    out.extend(2_u32.to_le_bytes());
    out.extend(total.to_le_bytes());
    out.extend(u32::try_from(json.len()).expect("small").to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend(u32::try_from(bin.len()).expect("small").to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

fn main() {
    let dir = tempfile::tempdir().expect("temp dir");
    let level = dir.path().join("level.glb");
    let floor = (
        Vec3::new(-500.0, -1.0, -500.0),
        Vec3::new(500.0, 0.0, 500.0),
    );
    std::fs::write(&level, box_glb("floor", floor, Some("stone"))).expect("write level");
    let rock = (Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 1.0, 0.5));
    std::fs::write(dir.path().join("rock.glb"), box_glb("rock", rock, None)).expect("write rock");
    std::fs::write(dir.path().join("scatter.toml"), RULE).expect("write rules");
    let args = [
        level.to_str().expect("utf-8").to_owned(),
        dir.path().to_str().expect("utf-8").to_owned(),
    ];
    let (mut bake_out, mut bake_err) = (Vec::new(), Vec::new());
    let code = moho_level::bake::run(&args, &mut bake_out, &mut bake_err);
    assert_eq!(
        code,
        std::process::ExitCode::SUCCESS,
        "{}",
        String::from_utf8_lossy(&bake_err)
    );

    let mut out = std::io::stdout().lock();
    let started = Instant::now();
    let loaded = load(&level).expect("the level loads");
    let load_time = started.elapsed();
    let bake = loaded.scatter.as_ref().expect("the level has a bake");

    let started = Instant::now();
    let shape =
        piece_collision(&load_model(Path::new(&dir.path().join("rock.glb"))).expect("rock"));
    let shapes_time = started.elapsed();
    let started = Instant::now();
    let cells = solid_cells(bake, &|_, _| &shape);
    let cells_time = started.elapsed();

    let started = Instant::now();
    let mut world = PhysicsWorld::new();
    world.set_world_mesh(WorldMeshId(0), &loaded.meshes[0].mesh, HitTag(0));
    for (index, (_, mesh)) in cells.iter().enumerate() {
        world.set_world_mesh(WorldMeshId(1 + index as u64), mesh, HitTag(0));
    }
    world.step(1.0 / 60.0);
    let register_time = started.elapsed();

    let profile = AgentProfile {
        radius: 0.4,
        height: 1.8,
        max_climb: 0.5,
        max_slope: std::f32::consts::FRAC_PI_4,
    };
    let started = Instant::now();
    let nav = NavMesh::build(
        std::iter::once(&loaded.meshes[0].mesh).chain(cells.iter().map(|(_, mesh)| mesh)),
        profile,
    );
    let nav_time = started.elapsed();

    let triangles: usize = cells.iter().map(|(_, mesh)| mesh.indices().len() / 3).sum();
    let largest = cells
        .iter()
        .map(|(_, mesh): &(_, WorldMesh)| mesh.indices().len() / 3);
    writeln!(
        out,
        "level and bake of {} pieces loaded in {load_time:?}",
        bake.pieces.len()
    )
    .expect("write stdout");
    writeln!(out, "piece collision shape built in {shapes_time:?}").expect("write stdout");
    writeln!(
        out,
        "{} cell meshes of {triangles} triangles built in {cells_time:?} (largest {})",
        cells.len(),
        largest.max().unwrap_or(0)
    )
    .expect("write stdout");
    writeln!(
        out,
        "floor and cells registered with physics and stepped once in {register_time:?}"
    )
    .expect("write stdout");
    writeln!(
        out,
        "navmesh over the floor and cells {} in {nav_time:?}",
        match &nav {
            Ok(_) => "built".to_owned(),
            Err(error) => format!("refused ({error})"),
        }
    )
    .expect("write stdout");
}
