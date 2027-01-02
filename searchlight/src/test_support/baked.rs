use glam::Vec3;
use moho_core::assets::AssetRoots;
use moho_level::{BakeStamp, BakedPiece, BakedRule, Interaction, LevelHash, ScatterBake};
use tempfile::TempDir;

use super::Gltf;

/// The bytes of a glTF binary holding a box from `min` to `max` on the node `mesh_node`, plus one
/// empty node for each of `markers`, all at the origin.
pub(crate) fn box_glb(mesh_node: &str, min: Vec3, max: Vec3, markers: &[&str]) -> Vec<u8> {
    let corners: [[f32; 3]; 8] = [
        [min.x, min.y, min.z],
        [max.x, min.y, min.z],
        [max.x, max.y, min.z],
        [min.x, max.y, min.z],
        [min.x, min.y, max.z],
        [max.x, min.y, max.z],
        [max.x, max.y, max.z],
        [min.x, max.y, max.z],
    ];
    let indices: [u32; 36] = [
        0, 3, 2, 0, 2, 1, 4, 5, 6, 4, 6, 7, 0, 4, 7, 0, 7, 3, 1, 2, 6, 1, 6, 5, 0, 1, 5, 0, 5, 4,
        3, 7, 6, 3, 6, 2,
    ];
    let mut bin = Vec::new();
    for corner in corners {
        for value in corner {
            bin.extend(value.to_le_bytes());
        }
    }
    for _ in corners {
        for value in [0.0_f32, 1.0, 0.0] {
            bin.extend(value.to_le_bytes());
        }
    }
    for index in indices {
        bin.extend(index.to_le_bytes());
    }
    let mut nodes = vec![serde_json::json!({ "name": mesh_node, "mesh": 0 })];
    nodes.extend(
        markers
            .iter()
            .map(|marker| serde_json::json!({ "name": marker })),
    );
    let roots: Vec<usize> = (0..nodes.len()).collect();
    let json = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": roots }],
        "nodes": nodes,
        "meshes": [{ "primitives": [{
            "attributes": { "POSITION": 0, "NORMAL": 1 },
            "indices": 2,
            "mode": 4,
        }] }],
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
    Gltf { json, bin }.pack()
}

/// A glTF binary with one node, `rock`, and no mesh at all: a model with no vertices.
pub(crate) fn empty_glb() -> Vec<u8> {
    let json = serde_json::json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "name": "rock" }],
    });
    Gltf {
        json,
        bin: Vec::new(),
    }
    .pack()
}

/// A glTF binary of a 2 m cube from y = 0 up, centred on x and z, on the node `rock`.
pub(crate) fn rock_glb() -> Vec<u8> {
    box_glb(
        "rock",
        Vec3::new(-1.0, 0.0, -1.0),
        Vec3::new(1.0, 2.0, 1.0),
        &[],
    )
}

/// A folder holding `rock.glb`, as the game's placeholder assets.
pub(crate) fn rock_assets() -> (TempDir, AssetRoots) {
    let dir = tempfile::tempdir().expect("temp folder");
    std::fs::write(dir.path().join("rock.glb"), rock_glb()).expect("write the rock");
    let assets = AssetRoots::placeholders(dir.path()).expect("the folder exists");
    (dir, assets)
}

/// A bake of one solid rule whose pieces are the models `models`, with `pieces`.
pub(crate) fn solid_bake(models: &[&str], pieces: Vec<BakedPiece>) -> ScatterBake {
    ScatterBake {
        version: moho_level::bake::BAKE_VERSION,
        stamp: BakeStamp {
            rules: [0; 32],
            geometry: LevelHash::from_bytes([0; 32]),
        },
        seed: 0,
        rules: vec![BakedRule {
            id: "rock".into(),
            interaction: Interaction::Solid,
            models: models.iter().map(|&model| model.to_owned()).collect(),
        }],
        pieces,
    }
}
