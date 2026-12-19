use moho_core::assets::AssetRoots;
use searchlight_rules::prelude::HeldClip;
use serde_json::{Value, json};

use crate::assets_root;

/// The stride speed, in metres per second, each forward gait clip of the placeholder mannequin is
/// keyed to, slowest first: the one place the tests read the numbers from. The mannequin generator
/// keys the clips to the same speeds, the jog and the run to the speeds the player jogs and
/// sprints at.
pub(crate) const KEYED_STRIDES: [(HeldClip, &str, f32); 4] = [
    (HeldClip::Walk, "rifle_walk", 1.9),
    (HeldClip::JogSlow, "rifle_jog_slow", 3.75),
    (HeldClip::Jog, "rifle_jog", crate::tuning::SHIPPED_JOG_SPEED),
    (
        HeldClip::Run,
        "rifle_run",
        crate::tuning::SHIPPED_SPRINT_SPEED,
    ),
];

/// The placeholder body at `name` with its clip `clip` played `factor` times slower, so its stride
/// speed is `factor` times smaller.
pub(crate) fn model_with_clip_stretched(name: &str, clip: &str, factor: f32) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let mut gltf = Gltf::parse(&bytes);
    gltf.stretch_clip_time(clip, factor);
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, gltf.pack()).expect("temp body");
    moho_level::load_model(&path).expect("the edited body loads")
}

/// The placeholder body at `name` with every animation called `clip` taken out, so the body lacks
/// that clip. A body that never had it comes back unchanged.
pub(crate) fn model_without_clip(name: &str, clips: &[&str]) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let edited = edit_glb_json(&bytes, |json| {
        json["animations"]
            .as_array_mut()
            .expect("animations")
            .retain(|animation| {
                !clips
                    .iter()
                    .any(|clip| animation["name"].as_str() == Some(clip))
            });
    });
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, edited).expect("temp body");
    moho_level::load_model(&path).expect("the edited body loads")
}

/// The stride speeds of `model`, measured as [`crate::body::check`] does at load.
pub(crate) fn measured_gaits(model: &moho_level::Model) -> searchlight_rules::prelude::Gaits {
    crate::body::gaits(model).expect("the body's strides are measured")
}

/// The asset roots every test uses: the committed placeholders alone, never a named folder.
pub(crate) fn placeholder_assets() -> AssetRoots {
    AssetRoots::placeholders(&assets_root()).expect("the committed placeholder folder exists")
}

/// The glTF binary `bytes` with its JSON chunk edited by `edit`; the BIN chunk is kept.
pub(crate) fn edit_glb_json(bytes: &[u8], edit: impl FnOnce(&mut serde_json::Value)) -> Vec<u8> {
    fn word(bytes: &[u8], at: usize) -> usize {
        let word: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
        u32::from_le_bytes(word) as usize
    }
    let json_len = word(bytes, 12);
    let mut json: serde_json::Value =
        serde_json::from_slice(&bytes[20..20 + json_len]).expect("JSON chunk");
    let bin_at = 20 + json_len;
    let bin_len = word(bytes, bin_at);
    let bin = &bytes[bin_at + 8..bin_at + 8 + bin_len];

    edit(&mut json);

    let mut json = serde_json::to_vec(&json).expect("JSON serializes");
    while !json.len().is_multiple_of(4) {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut out = b"glTF".to_vec();
    out.extend(2u32.to_le_bytes());
    out.extend(u32::try_from(total).expect("small file").to_le_bytes());
    out.extend(u32::try_from(json.len()).expect("small file").to_le_bytes());
    out.extend(b"JSON");
    out.extend(json);
    out.extend(u32::try_from(bin.len()).expect("small file").to_le_bytes());
    out.extend(b"BIN\0");
    out.extend(bin);
    out
}

/// A glTF binary split into its JSON and BIN chunks, so a test can edit either.
pub(crate) struct Gltf {
    pub(crate) json: Value,
    pub(crate) bin: Vec<u8>,
}

fn word(bytes: &[u8], at: usize) -> usize {
    let word: [u8; 4] = bytes[at..at + 4].try_into().expect("four bytes");
    u32::from_le_bytes(word) as usize
}

impl Gltf {
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let json_len = word(bytes, 12);
        let json = serde_json::from_slice(&bytes[20..20 + json_len]).expect("JSON chunk");
        let bin_at = 20 + json_len;
        let bin_len = word(bytes, bin_at);
        let bin = bytes[bin_at + 8..bin_at + 8 + bin_len].to_vec();
        Self { json, bin }
    }

    pub(crate) fn pack(&self) -> Vec<u8> {
        let mut json = serde_json::to_vec(&self.json).expect("JSON serializes");
        while !json.len().is_multiple_of(4) {
            json.push(b' ');
        }
        let total = 12 + 8 + json.len() + 8 + self.bin.len();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(total).expect("small file").to_le_bytes());
        out.extend(u32::try_from(json.len()).expect("small file").to_le_bytes());
        out.extend(b"JSON");
        out.extend(json);
        out.extend(
            u32::try_from(self.bin.len())
                .expect("small file")
                .to_le_bytes(),
        );
        out.extend(b"BIN\0");
        out.extend(&self.bin);
        out
    }

    /// Rewrites the floats of every distinct accessor on the `side` (`input` or `output`) of the
    /// samplers of animation `clip`: `edit` gets them and how many floats make one key.
    fn edit_clip_floats(&mut self, clip: &str, side: &str, edit: impl Fn(&mut Vec<f32>, usize)) {
        let animation = self.json["animations"]
            .as_array()
            .expect("animations")
            .iter()
            .find(|animation| animation["name"] == clip)
            .unwrap_or_else(|| panic!("fixture has no clip {clip}"));
        let mut accessors: Vec<usize> = animation["samplers"]
            .as_array()
            .expect("samplers")
            .iter()
            .map(|sampler| sampler[side].as_u64().expect("accessor") as usize)
            .collect();
        accessors.sort_unstable();
        accessors.dedup();
        for accessor in accessors {
            let description = &self.json["accessors"][accessor];
            let count = description["count"].as_u64().expect("count") as usize;
            let per_key = match description["type"].as_str().expect("type") {
                "SCALAR" => 1,
                "VEC3" => 3,
                "VEC4" => 4,
                other => panic!("accessor type {other}"),
            };
            let view = description["bufferView"].as_u64().expect("bufferView") as usize;
            let start = self.json["bufferViews"][view]["byteOffset"]
                .as_u64()
                .unwrap_or(0) as usize
                + description["byteOffset"].as_u64().unwrap_or(0) as usize;
            let bytes = &mut self.bin[start..start + count * per_key * 4];
            let mut floats: Vec<f32> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|word| f32::from_le_bytes(*word))
                .collect();
            edit(&mut floats, per_key);
            for (word, value) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
                *word = value.to_le_bytes();
            }
        }
    }

    /// Plays animation `clip` `factor` times slower (a factor under 1 plays it faster): every
    /// key time is multiplied by it.
    pub(crate) fn stretch_clip_time(&mut self, clip: &str, factor: f32) {
        self.edit_clip_floats(clip, "input", |times, _| {
            for time in times {
                *time *= factor;
            }
        });
        let animation = self.json["animations"]
            .as_array()
            .expect("animations")
            .iter()
            .find(|animation| animation["name"] == clip)
            .expect("the clip was found a moment ago")
            .clone();
        for sampler in animation["samplers"].as_array().expect("samplers") {
            let accessor = sampler["input"].as_u64().expect("input") as usize;
            for bound in ["min", "max"] {
                if let Some(value) = self.json["accessors"][accessor][bound][0].as_f64() {
                    self.json["accessors"][accessor][bound] = json!([value * f64::from(factor)]);
                }
            }
        }
    }

    /// Plays animation `clip` backwards: the keys of every channel in the opposite order.
    pub(crate) fn reverse_clip(&mut self, clip: &str) {
        self.edit_clip_floats(clip, "output", |values, per_key| {
            let mut keys: Vec<Vec<f32>> = values.chunks(per_key).map(<[f32]>::to_vec).collect();
            keys.reverse();
            *values = keys.concat();
        });
    }

    /// A copy of animation `from` called `to`, which replaces any animation of that name.
    pub(crate) fn copy_clip(&mut self, from: &str, to: &str) {
        let animations = self.json["animations"].as_array_mut().expect("animations");
        let mut copy = animations
            .iter()
            .find(|animation| animation["name"] == from)
            .unwrap_or_else(|| panic!("fixture has no clip {from}"))
            .clone();
        animations.retain(|animation| animation["name"] != to);
        copy["name"] = json!(to);
        animations.push(copy);
    }

    pub(crate) fn node(&self, name: &str) -> usize {
        self.json["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .position(|node| node["name"] == name)
            .unwrap_or_else(|| panic!("fixture has no node {name}"))
    }

    pub(crate) fn rename_node(&mut self, from: &str, to: &str) {
        let node = self.node(from);
        self.json["nodes"][node]["name"] = json!(to);
    }

    pub(crate) fn push_child(&mut self, parent: usize, child: usize) {
        let node = self.json["nodes"][parent]
            .as_object_mut()
            .expect("node object");
        node.entry("children")
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .expect("children")
            .push(json!(child));
    }
}
