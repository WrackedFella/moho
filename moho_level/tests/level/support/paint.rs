//! Writes levels of unit quads whose materials carry ground paint, as `.glb` (images in the
//! BIN chunk) or `.gltf` (images in the `.bin` file beside it).

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use tempfile::TempDir;

use super::pad4;
use super::textured::ImageData;

/// Paint coordinates of the quad's four corners: the paint map's `(u, v)` is the corner's
/// `(x, z)`, so a world point over the quad reads the paint at its own position.
pub const PAINT_UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];

/// One quad, on the second UV set `uv1` and the first `uv0`, in its own node.
#[derive(Clone)]
pub struct PaintPrim {
    /// Index into [`PaintModel::materials`].
    pub material: Option<usize>,
    pub uv0: Option<Vec<[f32; 2]>>,
    pub uv1: Option<Vec<[f32; 2]>>,
    /// Put the quad under a node scaled by -1 along X, which mirrors it.
    pub mirror: bool,
    /// The glTF primitive mode: 4 for triangles, 1 for lines.
    pub mode: u32,
}

impl PaintPrim {
    /// A quad of material `material` with [`PAINT_UVS`] on `TEXCOORD_1`.
    pub fn painted(material: usize) -> Self {
        Self {
            material: Some(material),
            uv0: None,
            uv1: Some(PAINT_UVS.to_vec()),
            mirror: false,
            mode: 4,
        }
    }
}

/// Quads, and the materials and images they refer to. Quad `i` sits at `x = 2 * i` under its
/// own node. Image `i` is shown by texture `i`.
pub struct PaintModel {
    pub prims: Vec<PaintPrim>,
    pub materials: Vec<Value>,
    pub images: Vec<ImageData>,
}

/// The ground names, in list order, that the tests use: the first `count` of them.
pub fn ground_names(count: usize) -> Vec<&'static str> {
    [
        "grass", "dirt", "stone", "sand", "snow", "mud", "clay", "moss",
    ][..count]
        .to_vec()
}

/// A material named `name` whose extras list `grounds`, with weights in texture `base` on
/// texture coordinate set `.1` and, if given, in texture `emissive` likewise.
pub fn paint_material(
    name: &str,
    grounds: Value,
    base: Option<(usize, u32)>,
    emissive: Option<(usize, u32)>,
) -> Value {
    let mut material = json!({ "name": name, "extras": { "moho_grounds": grounds } });
    if let Some((texture, set)) = base {
        material["pbrMetallicRoughness"] =
            json!({ "baseColorTexture": { "index": texture, "texCoord": set } });
    }
    if let Some((texture, set)) = emissive {
        material["emissiveTexture"] = json!({ "index": texture, "texCoord": set });
    }
    material
}

/// A material laid out like paint, with no `moho_grounds` key.
pub fn lost_material(name: &str, base: (usize, u32)) -> Value {
    let mut material = paint_material(name, json!(null), Some(base), None);
    material
        .as_object_mut()
        .expect("material is an object")
        .remove("extras");
    material
}

fn push_vec<const N: usize>(bytes: &mut Vec<u8>, values: &[[f32; N]]) {
    for v in values {
        for c in v {
            bytes.extend_from_slice(&c.to_le_bytes());
        }
    }
}

fn add_view(blob: &mut Vec<u8>, views: &mut Vec<Value>, bytes: &[u8]) -> usize {
    pad4(blob, 0);
    views.push(json!({ "buffer": 0, "byteOffset": blob.len(), "byteLength": bytes.len() }));
    blob.extend_from_slice(bytes);
    views.len() - 1
}

/// The glTF `images` entry for image `i`, with embedded bytes added to the blob.
fn image_json(blob: &mut Vec<u8>, views: &mut Vec<Value>, i: usize, image: &ImageData) -> Value {
    let name = format!("image{i}");
    match image {
        ImageData::File { uri, .. } => json!({ "name": name, "uri": uri }),
        ImageData::Embedded(bytes) => {
            let view = add_view(blob, views, bytes);
            let mime = if bytes.starts_with(&[0xFF, 0xD8]) {
                "image/jpeg"
            } else {
                "image/png"
            };
            json!({ "name": name, "bufferView": view, "mimeType": mime })
        }
        ImageData::EmbeddedAs { bytes, mime } => {
            let view = add_view(blob, views, bytes);
            json!({ "name": name, "bufferView": view, "mimeType": mime })
        }
        _ => panic!("the paint builder writes only file and embedded images"),
    }
}

/// The glTF JSON without a buffer uri, and the binary blob.
fn build(model: &PaintModel) -> (Value, Vec<u8>) {
    let positions = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 0.0, 1.0],
        [0.0, 0.0, 1.0],
    ];
    let mut blob = Vec::new();
    let mut views = Vec::new();
    let mut accessors = Vec::new();
    let mut meshes = Vec::new();
    let mut nodes = Vec::new();

    let mut add_accessor = |blob: &mut Vec<u8>, bytes: &[u8], mut accessor: Value| -> usize {
        let view = add_view(blob, &mut views, bytes);
        accessor["bufferView"] = json!(view);
        accessors.push(accessor);
        accessors.len() - 1
    };

    for (i, prim) in model.prims.iter().enumerate() {
        let mut bytes = Vec::new();
        push_vec(&mut bytes, &positions);
        let position = add_accessor(
            &mut blob,
            &bytes,
            json!({
                "componentType": 5126, "count": 4, "type": "VEC3",
                "min": [0.0, 0.0, 0.0], "max": [1.0, 0.0, 1.0],
            }),
        );
        bytes.clear();
        push_vec(&mut bytes, &[[0.0, 1.0, 0.0]; 4]);
        let normal = add_accessor(
            &mut blob,
            &bytes,
            json!({ "componentType": 5126, "count": 4, "type": "VEC3" }),
        );
        let mut attributes = json!({ "POSITION": position, "NORMAL": normal });
        for (set, uvs) in [&prim.uv0, &prim.uv1].into_iter().enumerate() {
            if let Some(uvs) = uvs {
                bytes.clear();
                push_vec(&mut bytes, uvs);
                let accessor = add_accessor(
                    &mut blob,
                    &bytes,
                    json!({ "componentType": 5126, "count": uvs.len(), "type": "VEC2" }),
                );
                attributes[format!("TEXCOORD_{set}")] = json!(accessor);
            }
        }
        let indices: Vec<u8> = [0u32, 2, 1, 0, 3, 2]
            .iter()
            .flat_map(|index| index.to_le_bytes())
            .collect();
        let indices = add_accessor(
            &mut blob,
            &indices,
            json!({ "componentType": 5125, "count": 6, "type": "SCALAR" }),
        );
        let mut primitive =
            json!({ "attributes": attributes, "indices": indices, "mode": prim.mode });
        if let Some(material) = prim.material {
            primitive["material"] = json!(material);
        }
        meshes.push(json!({ "primitives": [primitive] }));
        let mut node = json!({ "mesh": i, "translation": [2.0 * i as f32, 0.0, 0.0] });
        if prim.mirror {
            node["scale"] = json!([-1.0, 1.0, 1.0]);
        }
        nodes.push(node);
    }

    let images: Vec<Value> = model
        .images
        .iter()
        .enumerate()
        .map(|(i, image)| image_json(&mut blob, &mut views, i, image))
        .collect();
    pad4(&mut blob, 0);

    let mut doc = json!({
        "asset": { "version": "2.0" },
        "scene": 0,
        "scenes": [{ "nodes": (0..model.prims.len()).collect::<Vec<_>>() }],
        "nodes": nodes,
        "meshes": meshes,
        "accessors": accessors,
        "bufferViews": views,
        "buffers": [{ "byteLength": blob.len() }],
    });
    if !model.materials.is_empty() {
        doc["materials"] = json!(model.materials);
    }
    if !images.is_empty() {
        let textures: Vec<Value> = (0..images.len())
            .map(|source| json!({ "source": source }))
            .collect();
        doc["images"] = json!(images);
        doc["textures"] = json!(textures);
    }
    (doc, blob)
}

fn write_image_files(dir: &Path, model: &PaintModel) {
    for image in &model.images {
        if let ImageData::File {
            written: Some((name, bytes)),
            ..
        } = image
        {
            fs::write(dir.join(name), bytes).expect("write image file");
        }
    }
}

/// Write `level.gltf`, `level.gltf.bin` and the model's image files into a fresh temp dir.
pub fn write_gltf(model: &PaintModel) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let (mut doc, blob) = build(model);
    doc["buffers"][0]["uri"] = json!("level.gltf.bin");
    let path = dir.path().join("level.gltf");
    fs::write(&path, serde_json::to_vec_pretty(&doc).expect("json")).expect("write gltf");
    fs::write(dir.path().join("level.gltf.bin"), blob).expect("write bin");
    write_image_files(dir.path(), model);
    (dir, path)
}

/// Write `level.glb` (JSON chunk plus BIN chunk holding the embedded images) and the model's
/// image files into a fresh temp dir.
pub fn write_glb(model: &PaintModel) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().expect("temp dir");
    let (doc, mut blob) = build(model);
    let mut json_chunk = serde_json::to_vec(&doc).expect("json");
    pad4(&mut json_chunk, b' ');
    pad4(&mut blob, 0);

    let total = 12 + 8 + json_chunk.len() + 8 + blob.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json_chunk.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"JSON");
    glb.extend_from_slice(&json_chunk);
    glb.extend_from_slice(&(blob.len() as u32).to_le_bytes());
    glb.extend_from_slice(b"BIN\0");
    glb.extend_from_slice(&blob);

    let path = dir.path().join("level.glb");
    fs::write(&path, glb).expect("write glb");
    write_image_files(dir.path(), model);
    (dir, path)
}
