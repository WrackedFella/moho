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

/// The placeholder body at `name` with `degrees` of twist about the vertical swung into the
/// `spine_01` of each clip in `clips`, once to each side over the clip's loop: the placeholder's
/// own clips leave the chest square.
pub(crate) fn model_with_chest_twist(
    name: &str,
    clips: &[&str],
    degrees: f32,
) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let mut gltf = Gltf::parse(&bytes);
    for clip in clips {
        gltf.twist_node_in_clip(clip, "spine_01", degrees);
    }
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, gltf.pack()).expect("temp body");
    moho_level::load_model(&path).expect("the edited body loads")
}

/// [`model_with_chest_twist`] on a body whose `spine_01` also rests turned `rest_degrees` about the
/// vertical, as a rig exported with a twisted chest bone would be.
pub(crate) fn model_with_chest_rest_twist(
    name: &str,
    clips: &[&str],
    degrees: f32,
    rest_degrees: f32,
) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let mut gltf = Gltf::parse(&bytes);
    for clip in clips {
        gltf.twist_node_about(clip, "spine_01", rest_degrees, degrees);
    }
    gltf.twist_node_about("rifle_idle", "spine_01", rest_degrees, 0.0);
    let spine = gltf.node("spine_01");
    gltf.json["nodes"][spine]["rotation"] =
        json!(glam::Quat::from_rotation_y(rest_degrees.to_radians()).to_array());
    let dir = tempfile::tempdir().expect("temp folder");
    let path = dir.path().join("body.glb");
    std::fs::write(&path, gltf.pack()).expect("temp body");
    moho_level::load_model(&path).expect("the edited body loads")
}

/// [`model_with_chest_twist`] on a body whose `rifle_idle` and `clips` all hold `spine_01` turned
/// `stance_degrees` about the vertical, the gait clips swinging `swing_degrees` either side of it.
/// The bone itself rests square, so the stance is a turn past rest.
pub(crate) fn model_with_stance_turn(
    name: &str,
    clips: &[&str],
    swing_degrees: f32,
    stance_degrees: f32,
) -> moho_level::Model {
    let bytes = std::fs::read(assets_root().join(name)).expect("the placeholder body");
    let mut gltf = Gltf::parse(&bytes);
    for clip in clips {
        gltf.twist_node_about(clip, "spine_01", stance_degrees, swing_degrees);
    }
    gltf.twist_node_about("rifle_idle", "spine_01", stance_degrees, 0.0);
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

    /// The floats of accessor `accessor`.
    fn accessor_floats(&self, accessor: usize) -> Vec<f32> {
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
        self.bin[start..start + count * per_key * 4]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| f32::from_le_bytes(*word))
            .collect()
    }

    /// Turns the rotation keys of `node` in animation `clip` about the vertical by
    /// `degrees × sin(2π × time / duration)`, so the node twists once to each side over the loop
    /// and is square at both ends. The keys go into a new accessor, so a rotation accessor the
    /// clip shares with another channel is left as it was.
    pub(crate) fn twist_node_in_clip(&mut self, clip: &str, node: &str, degrees: f32) {
        self.twist_node_about(clip, node, 0.0, degrees);
    }

    /// [`Self::twist_node_in_clip`] about `about_degrees` instead of square: the node is turned
    /// `about_degrees + degrees × sin(2π × time / duration)` about the vertical.
    pub(crate) fn twist_node_about(
        &mut self,
        clip: &str,
        node: &str,
        about_degrees: f32,
        degrees: f32,
    ) {
        let target = self.node(node);
        let animations = self.json["animations"].as_array().expect("animations");
        let index = animations
            .iter()
            .position(|animation| animation["name"] == clip)
            .unwrap_or_else(|| panic!("fixture has no clip {clip}"));
        let animation = &animations[index];
        let sampler = animation["channels"]
            .as_array()
            .expect("channels")
            .iter()
            .find(|channel| {
                channel["target"]["node"].as_u64() == Some(target as u64)
                    && channel["target"]["path"] == "rotation"
            })
            .unwrap_or_else(|| panic!("clip {clip} has no rotation channel on {node}"))["sampler"]
            .as_u64()
            .expect("sampler") as usize;
        let times = self.accessor_floats(
            animation["samplers"][sampler]["input"]
                .as_u64()
                .expect("input") as usize,
        );
        let keys = self.accessor_floats(
            animation["samplers"][sampler]["output"]
                .as_u64()
                .expect("output") as usize,
        );
        let end = *times.last().expect("a clip has keys");

        let mut twisted = Vec::with_capacity(keys.len());
        let mut previous: Option<glam::Quat> = None;
        for (time, key) in times.iter().zip(keys.chunks(4)) {
            let angle = about_degrees.to_radians()
                + degrees.to_radians() * (std::f32::consts::TAU * time / end).sin();
            let mut turned = glam::Quat::from_rotation_y(angle)
                * glam::Quat::from_xyzw(key[0], key[1], key[2], key[3]);
            if previous.is_some_and(|previous| previous.dot(turned) < 0.0) {
                turned = -turned;
            }
            previous = Some(turned);
            twisted.extend(turned.to_array());
        }

        let offset = self.bin.len();
        for value in &twisted {
            self.bin.extend(value.to_le_bytes());
        }
        let view = self.json["bufferViews"]
            .as_array()
            .expect("bufferViews")
            .len();
        self.json["bufferViews"]
            .as_array_mut()
            .expect("bufferViews")
            .push(json!({"buffer": 0, "byteOffset": offset, "byteLength": twisted.len() * 4}));
        let accessor = self.json["accessors"].as_array().expect("accessors").len();
        self.json["accessors"]
            .as_array_mut()
            .expect("accessors")
            .push(json!({
                "bufferView": view,
                "componentType": 5126,
                "count": twisted.len() / 4,
                "type": "VEC4",
            }));
        self.json["buffers"][0]["byteLength"] = json!(self.bin.len());
        self.json["animations"][index]["samplers"][sampler]["output"] = json!(accessor);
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
