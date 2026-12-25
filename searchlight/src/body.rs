//! The character body the game uses, and a check that says whether a body is one it can use.

use std::fmt;
use std::path::{Path, PathBuf};

use glam::Affine3A;
use moho_core::assets::{AssetError, AssetRoots};
use moho_level::anim::{ClipError, ClipPlayer, Playback};
use moho_level::humanoid::{Bone, Humanoid, load_humanoid};
use moho_level::{LevelError, MeshSkin, Model, load_model};
use searchlight_rules::Stage;
use searchlight_rules::prelude::{Gaits, HeldClip};
use thiserror::Error;

use crate::TICK_HZ;

/// How far the standing head may sit from the standing eye, in metres.
const HEAD_TOLERANCE: f32 = 0.05;

/// The full body, as an asset name.
pub const BODY: &str = "characters/mannequin/mannequin.glb";

/// The headless first-person body, as an asset name.
pub const PLAYER_BODY: &str = "characters/mannequin/mannequin_fp.glb";

/// The head, as an asset name.
pub const HEAD: &str = "characters/mannequin/head.glb";

/// The rifle the player holds, as an asset name: points `grip_r`, `grip_l`, `muzzle`, `sight` and
/// `magazine`.
pub const RIFLE: &str = "weapons/rifle/rifle.glb";

/// The rifle's magazine, as an asset name: a point `attach` that sits on the rifle's `magazine`.
pub const MAGAZINE: &str = "weapons/rifle/magazine.glb";

/// The upper-body clip a reload `stage` plays.
#[must_use]
pub const fn reload_clip(stage: Stage) -> &'static str {
    match stage {
        Stage::Remove => "rifle_mag_out",
        Stage::Seat => "rifle_mag_in",
        Stage::Charge => "rifle_charge",
    }
}

/// The clip played over the upper body while the player checks the magazine.
pub const CHECK_CLIP: &str = "rifle_check";

/// The clips every body carries.
pub const CLIPS: [&str; 14] = [
    "idle",
    "walk",
    "run",
    "crouch_idle",
    "crouch_walk",
    "prone_idle",
    "crawl",
    "rifle_idle",
    "rifle_walk",
    reload_clip(Stage::Remove),
    reload_clip(Stage::Seat),
    reload_clip(Stage::Charge),
    CHECK_CLIP,
    "death",
];

/// The forward gait clips a body may lack, slowest first: each plays for a band of speeds above
/// the required `rifle_walk`, and a body without one plays its neighbours over that band.
pub const GAIT_CLIPS: [&str; 3] = ["rifle_jog_slow", "rifle_jog", "rifle_run"];

/// The carry clips a body may lack: the rifle lowered, held at low-ready and raised, played over
/// the upper body. A body without them keeps the rifle shouldered and the report lists them.
pub const ACTION_CLIPS: [&str; 3] = ["rifle_lower", "rifle_lowready", "rifle_raise"];

/// The stock Universal Animation Library clips a body may carry, unedited: the pistol set, the
/// two turns and the drink. Each present one is played through like the required clips; a body
/// without them, such as the placeholders, is still usable and the report lists what it holds.
pub const STOCK_CLIPS: [&str; 9] = [
    "Pistol_Idle_Loop",
    "Pistol_Aim_Up",
    "Pistol_Aim_Neutral",
    "Pistol_Aim_Down",
    "Pistol_Reload",
    "Pistol_Shoot",
    "Turn90_L",
    "Turn90_R",
    "Drink",
];

/// The required forward walk clip, whose stride speed every body must have.
const WALK_CLIP: &str = "rifle_walk";

/// How high a foot bone may be, in metres above the floor of the body's space, and still be
/// planted: the mannequin's flat ankle is 0.08 m up.
const CONTACT_HEIGHT: f32 = 0.12;

/// The slowest planted-foot speed, in metres per second, that counts as a stride: a foot that
/// stands still or creeps (a standing clip, a clip played in slow motion) gives no usable rate,
/// and no walk is slower.
const MIN_STRIDE_SPEED: f32 = 0.05;

/// The ground speed, in metres per second, the planted foot of `clip` of `model` moves back at
/// over one loop of the clip, measured in the body's space: the lower foot, while it is under a
/// contact height. That height is absolute in the body's space, measured from the model's floor
/// at y = 0, so a clip with its pelvis raised off the floor has no planted foot. `None` when
/// `model` lacks the clip, no foot of it is ever planted, or the planted foot moves back at under
/// 0.05 m/s (standing still, or moving forward).
#[must_use]
pub fn stride_speed(model: &Model, clip: &str) -> Option<f32> {
    let humanoid = Humanoid::of(model).ok()?;
    let feet = [humanoid.node(Bone::FootL), humanoid.node(Bone::FootR)];
    let mut player = ClipPlayer::new(model, clip, Playback::Loop).ok()?;
    let dt = 1.0 / TICK_HZ as f32;
    let steps = (model.clips()[player.clip()].duration() / dt).round() as usize;
    // The lower foot, with its height and its place along the body.
    let lower = |player: &ClipPlayer| {
        let pose = player.pose(model);
        let spots = feet.map(|foot| pose.nodes()[foot].translation);
        let foot = usize::from(spots[1].y < spots[0].y);
        (foot, spots[foot].y, spots[foot].z)
    };
    let mut before = lower(&player);
    let (mut backward, mut samples) = (0.0, 0_u32);
    for _ in 0..steps {
        player.advance(model, dt);
        let now = lower(&player);
        if now.0 == before.0 && now.1 <= CONTACT_HEIGHT && before.1 <= CONTACT_HEIGHT {
            backward += (before.2 - now.2) / dt;
            samples += 1;
        }
        before = now;
    }
    let speed = backward / samples.max(1) as f32;
    (samples > 0 && speed.is_finite() && speed >= MIN_STRIDE_SPEED).then_some(speed)
}

/// `rifle_walk` has no planted foot to measure a stride from.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("{clip} has no planted foot to measure a stride from")]
pub struct UnmeasurableStride {
    /// The clip.
    pub clip: &'static str,
}

/// The stride speed of each forward gait clip of `model`, measured when the body loads. A gait
/// clip the body lacks, or whose stride can't be measured, is left out, as if the body lacked it.
///
/// # Errors
/// [`UnmeasurableStride`] naming `rifle_walk` when its stride can't be measured.
pub fn gaits(model: &Model) -> Result<Gaits, UnmeasurableStride> {
    let walk = stride_speed(model, WALK_CLIP).ok_or(UnmeasurableStride { clip: WALK_CLIP })?;
    let [jog_slow, jog, run] = GAIT_CLIPS.map(|clip| stride_speed(model, clip));
    // `stride_speed` returns only finite speeds of at least `MIN_STRIDE_SPEED`, so none is refused.
    Ok(Gaits::new(walk, jog_slow, jog, run).expect("measured strides are finite and positive"))
}

/// The report line for the stock clips `model` holds, and those it lacks when it holds some.
fn write_stock(f: &mut fmt::Formatter<'_>, model: &Model) -> fmt::Result {
    let (held, missing): (Vec<_>, Vec<_>) = STOCK_CLIPS
        .into_iter()
        .partition(|clip| model.clip(clip).is_some());
    writeln!(
        f,
        "  {} of {} stock clips: {}",
        held.len(),
        STOCK_CLIPS.len(),
        if held.is_empty() {
            "none".to_owned()
        } else {
            held.join(", ")
        }
    )?;
    if !held.is_empty() && !missing.is_empty() {
        writeln!(f, "  stock clips missing: {}", missing.join(", "))?;
    }
    Ok(())
}

/// The report lines for the action clips `model` lacks, one each.
fn write_actions(f: &mut fmt::Formatter<'_>, model: &Model) -> fmt::Result {
    for clip in ACTION_CLIPS
        .into_iter()
        .filter(|clip| model.clip(clip).is_none())
    {
        writeln!(f, "  action clip missing: {clip}")?;
    }
    Ok(())
}

/// The report lines for the gait clips of one body: those missing first, then the strides.
fn write_gaits(f: &mut fmt::Formatter<'_>, gaits: &Gaits) -> fmt::Result {
    let held = [HeldClip::JogSlow, HeldClip::Jog, HeldClip::Run];
    for (clip, held) in GAIT_CLIPS.into_iter().zip(held) {
        if gaits.stride(held).is_none() {
            writeln!(
                f,
                "  gait clip missing, or no planted foot to measure: {clip}"
            )?;
        }
    }
    let strides: Vec<String> = [WALK_CLIP]
        .into_iter()
        .chain(GAIT_CLIPS)
        .zip([HeldClip::Walk].into_iter().chain(held))
        .filter_map(|(clip, held)| {
            gaits
                .stride(held)
                .map(|speed| format!("{clip} {speed:.2} m/s"))
        })
        .collect();
    writeln!(f, "  strides: {}", strides.join(", "))
}

/// What the check found in a body the game can use.
#[derive(Debug)]
pub struct BodyReport {
    body: PathBuf,
    player_body: PathBuf,
    head: PathBuf,
    head_height: f32,
    eye_height: f32,
    /// The checked first-person body, so the game need not load it again.
    player_model: Model,
    /// The checked full body, which enemies are drawn as.
    full_model: Model,
    player_gaits: Gaits,
    full_gaits: Gaits,
}

impl BodyReport {
    /// The stride speeds measured on the first-person body, [`PLAYER_BODY`].
    pub fn player_gaits(&self) -> &Gaits {
        &self.player_gaits
    }

    /// The stride speeds measured on the full body, [`BODY`].
    pub fn full_gaits(&self) -> &Gaits {
        &self.full_gaits
    }

    /// The checked first-person body, [`PLAYER_BODY`], with the stride speeds measured on it.
    pub fn into_player_body(self) -> (Model, Gaits) {
        (self.player_model, self.player_gaits)
    }

    /// The checked bodies, so the game need not load or measure them again: the first-person body
    /// ([`PLAYER_BODY`]), the full body ([`BODY`]) and the stride speeds measured on each.
    pub fn into_bodies(self) -> (Model, Model, BodyGaits) {
        let gaits = BodyGaits {
            player: self.player_gaits,
            full: self.full_gaits,
        };
        (self.player_model, self.full_model, gaits)
    }
}

/// The stride speeds [`check`] measured on each body, which the sim holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodyGaits {
    /// On the first-person body, [`PLAYER_BODY`].
    pub player: Gaits,
    /// On the full body, [`BODY`].
    pub full: Gaits,
}

impl fmt::Display for BodyReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, source, gaits, model) in [
            (BODY, &self.body, &self.full_gaits, &self.full_model),
            (
                PLAYER_BODY,
                &self.player_body,
                &self.player_gaits,
                &self.player_model,
            ),
        ] {
            writeln!(f, "{name}: {}", source.display())?;
            writeln!(
                f,
                "  {} bones, {} clips: {}",
                Bone::ALL.len(),
                CLIPS.len(),
                CLIPS.join(", ")
            )?;
            write_stock(f, model)?;
            write_actions(f, model)?;
            write_gaits(f, gaits)?;
        }
        writeln!(f, "{HEAD}: {}", self.head.display())?;
        write!(
            f,
            "standing head height {:.2} m against eye {:.2} m",
            self.head_height, self.eye_height
        )
    }
}

/// Why a body is one the game can't use; each variant names the asset file.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum BodyError {
    /// No folder holds the file.
    #[error("{file}: {source}")]
    Resolve {
        /// The asset name.
        file: &'static str,
        /// Why it did not resolve.
        source: AssetError,
    },
    /// The loader refused the file, or it lacks a humanoid bone.
    #[error("{file}: {source}")]
    Load {
        /// The asset name.
        file: &'static str,
        /// What the loader said.
        source: LevelError,
    },
    /// A bone name resolves to a node that is not a joint of the rig.
    #[error("{file}: {bone} is not a joint")]
    NotJoint {
        /// The asset name.
        file: &'static str,
        /// The bone's node name.
        bone: &'static str,
    },
    /// A required clip is missing.
    #[error("{file}: {source}")]
    Clip {
        /// The asset name.
        file: &'static str,
        /// Which clip and why.
        source: ClipError,
    },
    /// The required walk has no planted foot to measure a stride from.
    #[error("{file}: clip {clip} has no planted foot to measure a stride from")]
    Stride {
        /// The asset name.
        file: &'static str,
        /// The clip's name.
        clip: &'static str,
    },
    /// A clip's duration or one of its poses is not finite.
    #[error("{file}: clip {clip} gives a non-finite pose at {time} s")]
    NonFinitePose {
        /// The asset name.
        file: &'static str,
        /// The clip's name.
        clip: &'static str,
        /// The time the pose was taken at.
        time: f32,
    },
    /// An unskinned mesh sits on no bone.
    #[error("{file}: the mesh on node {node} is on no bone")]
    DetachedMesh {
        /// The asset name.
        file: &'static str,
        /// The mesh node's name, or its index when it has none.
        node: String,
    },
    /// The headless body carries the head or neck.
    #[error("{file}: the headless body has a mesh on {bone}")]
    HeadInHeadlessBody {
        /// The asset name.
        file: &'static str,
        /// `head` or `neck_01`.
        bone: &'static str,
    },
    /// The head model has no `attach` node.
    #[error("{file}: no node named attach")]
    NoAttach {
        /// The asset name.
        file: &'static str,
    },
    /// A model lacks a point another part is placed by.
    #[error("{file}: no point named {point}")]
    NoPoint {
        /// The asset name.
        file: &'static str,
        /// The point's node name.
        point: &'static str,
    },
    /// The standing head is not under the standing eye.
    #[error(
        "{file}: the head height {height:.2} m is not within {HEAD_TOLERANCE} m of the eye {eye:.2} m"
    )]
    HeadHeight {
        /// The asset name.
        file: &'static str,
        /// The head bone's height in `idle` at time 0.
        height: f32,
        /// The height the camera sits at.
        eye: f32,
    },
}

/// Checks the three character files `assets` resolves, and that the standing head of the
/// full body sits within 0.05 m of `eye_height`.
///
/// # Errors
/// [`BodyError`] naming the file and the fault.
pub fn check(assets: &AssetRoots, eye_height: f32) -> Result<BodyReport, BodyError> {
    let body = resolve(assets, BODY)?;
    let player_body = resolve(assets, PLAYER_BODY)?;
    let head = resolve(assets, HEAD)?;

    let (model, humanoid) = check_rig(BODY, &body)?;
    let (player_model, player_humanoid) = check_rig(PLAYER_BODY, &player_body)?;
    check_headless(PLAYER_BODY, &player_model, player_humanoid)?;
    let measured = |file, model: &Model| {
        gaits(model).map_err(|UnmeasurableStride { clip }| BodyError::Stride { file, clip })
    };
    let player_gaits = measured(PLAYER_BODY, &player_model)?;
    let full_gaits = measured(BODY, &model)?;

    let head_model = load_model(&head).map_err(|source| BodyError::Load { file: HEAD, source })?;
    if head_model.node("attach").is_none() {
        return Err(BodyError::NoAttach { file: HEAD });
    }

    let head_height = standing_head_height(BODY, &model, humanoid)?;
    if (head_height - eye_height).abs() > HEAD_TOLERANCE {
        return Err(BodyError::HeadHeight {
            file: BODY,
            height: head_height,
            eye: eye_height,
        });
    }
    Ok(BodyReport {
        body,
        player_body,
        head,
        head_height,
        eye_height,
        player_gaits,
        full_gaits,
        player_model,
        full_model: model,
    })
}

/// The model `file` from the highest folder of `assets` holding it.
///
/// # Errors
/// [`BodyError::Resolve`] or [`BodyError::Load`] naming `file`.
pub fn load(assets: &AssetRoots, file: &'static str) -> Result<Model, BodyError> {
    let path = resolve(assets, file)?;
    load_model(&path).map_err(|source| BodyError::Load { file, source })
}

fn resolve(assets: &AssetRoots, file: &'static str) -> Result<PathBuf, BodyError> {
    assets
        .resolve(Path::new(file))
        .map_err(|source| BodyError::Resolve { file, source })
}

/// Loads a body and checks its bones, clips and meshes.
fn check_rig(file: &'static str, path: &Path) -> Result<(Model, Humanoid), BodyError> {
    let (model, humanoid) =
        load_humanoid(path).map_err(|source| BodyError::Load { file, source })?;
    check_joints(file, &model, humanoid)?;
    for clip in CLIPS {
        play_clip(file, &model, clip)?;
    }
    for clip in GAIT_CLIPS {
        if model.clip(clip).is_some() {
            play_clip(file, &model, clip)?;
        }
    }
    for clip in ACTION_CLIPS.into_iter().chain(STOCK_CLIPS) {
        if model.clip(clip).is_some() {
            play_clip(file, &model, clip)?;
        }
    }
    check_no_detached_mesh(file, &model, humanoid)?;
    Ok((model, humanoid))
}

/// Every resolved bone node is a joint of a skin, or, in a body with no skin, carries no
/// mesh. A mesh node named like a bone and ahead of it would otherwise win the name lookup.
fn check_joints(file: &'static str, model: &Model, humanoid: Humanoid) -> Result<(), BodyError> {
    for bone in Bone::ALL {
        let node = humanoid.node(bone);
        let is_joint = if model.skins().is_empty() {
            model.meshes().iter().all(|mesh| mesh.node != node)
        } else {
            model.skins().iter().any(|skin| skin.joints.contains(&node))
        };
        if !is_joint {
            return Err(BodyError::NotJoint {
                file,
                bone: bone.name(),
            });
        }
    }
    Ok(())
}

/// Plays `clip` from 0 to its duration in sim ticks; every pose must be finite.
fn play_clip(file: &'static str, model: &Model, clip: &'static str) -> Result<(), BodyError> {
    let mut player = ClipPlayer::new(model, clip, Playback::Once)
        .map_err(|source| BodyError::Clip { file, source })?;
    let duration = model.clips()[player.clip()].duration();
    if !duration.is_finite() {
        return Err(BodyError::NonFinitePose {
            file,
            clip,
            time: duration,
        });
    }
    let tick = 1.0 / TICK_HZ as f32;
    loop {
        let pose = player.pose(model);
        if !pose.nodes().iter().all(Affine3A::is_finite) {
            return Err(BodyError::NonFinitePose {
                file,
                clip,
                time: player.time(),
            });
        }
        if player.is_finished(model) {
            return Ok(());
        }
        player.advance(model, tick);
    }
}

/// Whether `node` is `ancestor` or sits below it.
pub(crate) fn is_under(model: &Model, node: usize, ancestor: usize) -> bool {
    let mut at = Some(node);
    while let Some(current) = at {
        if current == ancestor {
            return true;
        }
        at = model.nodes()[current].parent;
    }
    false
}

/// Every mesh is skinned or sits under `pelvis`.
fn check_no_detached_mesh(
    file: &'static str,
    model: &Model,
    humanoid: Humanoid,
) -> Result<(), BodyError> {
    let pelvis = humanoid.node(Bone::Pelvis);
    for mesh in model.meshes() {
        if mesh.skin.is_none() && !is_under(model, mesh.node, pelvis) {
            let node = node_name(model, mesh.node);
            return Err(BodyError::DetachedMesh { file, node });
        }
    }
    Ok(())
}

/// `model`'s node `index` by name, or as `#index` when it has none.
pub(crate) fn node_name(model: &Model, index: usize) -> String {
    model.nodes()[index]
        .name
        .clone()
        .unwrap_or_else(|| format!("#{index}"))
}

/// The bones the first-person body must not show.
const HIDDEN_BONES: [Bone; 2] = [Bone::Head, Bone::Neck];

/// No vertex is weighted on the head or neck and no unskinned mesh sits under either.
fn check_headless(file: &'static str, model: &Model, humanoid: Humanoid) -> Result<(), BodyError> {
    for mesh in model.meshes() {
        let shown = match &mesh.skin {
            Some(skin) => weighted_hidden_bone(model, humanoid, skin),
            None => HIDDEN_BONES
                .into_iter()
                .find(|&bone| is_under(model, mesh.node, humanoid.node(bone))),
        };
        if let Some(bone) = shown {
            return Err(BodyError::HeadInHeadlessBody {
                file,
                bone: bone.name(),
            });
        }
    }
    Ok(())
}

/// The first head or neck bone that some vertex of `skin` weighs on.
fn weighted_hidden_bone(model: &Model, humanoid: Humanoid, skin: &MeshSkin) -> Option<Bone> {
    let joints = &model.skins()[skin.skin].joints;
    skin.joints
        .iter()
        .zip(&skin.weights)
        .flat_map(|(influences, weights)| influences.iter().zip(weights))
        .filter(|&(_, &weight)| weight > 0.0)
        .find_map(|(&joint, _)| {
            let node = joints[usize::from(joint)];
            HIDDEN_BONES
                .into_iter()
                .find(|&bone| humanoid.node(bone) == node)
        })
}

/// The head bone's model-space height in `idle` at time 0.
fn standing_head_height(
    file: &'static str,
    model: &Model,
    humanoid: Humanoid,
) -> Result<f32, BodyError> {
    let idle = ClipPlayer::new(model, "idle", Playback::Once)
        .map_err(|source| BodyError::Clip { file, source })?;
    Ok(humanoid.bone(&idle.pose(model), Bone::Head).translation.y)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use moho_core::assets::AssetRoots;
    use serde_json::{Value, json};
    use tempfile::TempDir;

    use super::*;
    use crate::assets_root;
    use crate::test_support::{Gltf, KEYED_STRIDES};
    use crate::tuning::SHIPPED_BODY;
    use searchlight_rules::prelude::HeldClip;

    impl Gltf {
        fn rename_clip(&mut self, from: &str, to: &str) {
            let clip = self.json["animations"]
                .as_array_mut()
                .expect("animations")
                .iter_mut()
                .find(|clip| clip["name"] == from)
                .unwrap_or_else(|| panic!("fixture has no clip {from}"));
            clip["name"] = json!(to);
        }

        /// Inserts `node` at index `at`, renumbering every reference, and makes it the
        /// first root of the scene.
        fn insert_root_node(&mut self, at: usize, node: Value) {
            fn bump(value: &mut Value, at: usize) {
                if let Some(index) = value.as_u64().filter(|&index| index as usize >= at) {
                    *value = json!(index + 1);
                }
            }
            for scene in self.json["scenes"].as_array_mut().expect("scenes") {
                scene["nodes"]
                    .as_array_mut()
                    .expect("scene nodes")
                    .iter_mut()
                    .for_each(|n| bump(n, at));
            }
            for existing in self.json["nodes"].as_array_mut().expect("nodes") {
                if let Some(children) = existing.get_mut("children") {
                    children
                        .as_array_mut()
                        .expect("children")
                        .iter_mut()
                        .for_each(|n| bump(n, at));
                }
            }
            for skin in self
                .json
                .get_mut("skins")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
            {
                skin["joints"]
                    .as_array_mut()
                    .expect("joints")
                    .iter_mut()
                    .for_each(|n| bump(n, at));
                bump(&mut skin["skeleton"], at);
            }
            for clip in self.json["animations"].as_array_mut().expect("animations") {
                for channel in clip["channels"].as_array_mut().expect("channels") {
                    bump(&mut channel["target"]["node"], at);
                }
            }
            self.json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .insert(at, node);
            self.json["scenes"][0]["nodes"]
                .as_array_mut()
                .expect("scene nodes")
                .insert(0, json!(at));
        }

        /// The node carrying the body mesh and its skin.
        fn skinned_node(&self) -> usize {
            self.json["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| node.get("skin").is_some())
                .expect("fixture has a skinned node")
        }

        /// Takes the skin away and hangs the body mesh under `pelvis`.
        fn make_unskinned(&mut self) {
            let mesh_node = self.skinned_node();
            self.json
                .as_object_mut()
                .expect("root object")
                .remove("skins");
            self.json["nodes"][mesh_node]
                .as_object_mut()
                .expect("node object")
                .remove("skin");
            self.json["scenes"][0]["nodes"]
                .as_array_mut()
                .expect("scene nodes")
                .retain(|root| root != mesh_node);
            let pelvis = self.node("pelvis");
            self.push_child(pelvis, mesh_node);
        }

        /// Gives the body mesh's first vertex all its weight on `joint`.
        fn weight_first_vertex_on(&mut self, joint: u8) {
            let mesh = self.json["nodes"][self.skinned_node()]["mesh"]
                .as_u64()
                .expect("mesh index") as usize;
            let attributes = &self.json["meshes"][mesh]["primitives"][0]["attributes"];
            let joints = attributes["JOINTS_0"].as_u64().expect("joints") as usize;
            let weights = attributes["WEIGHTS_0"].as_u64().expect("weights") as usize;
            let start = |accessor: usize| {
                let view = self.json["accessors"][accessor]["bufferView"]
                    .as_u64()
                    .expect("bufferView") as usize;
                self.json["bufferViews"][view]["byteOffset"]
                    .as_u64()
                    .unwrap_or(0) as usize
            };
            let (joints, weights) = (start(joints), start(weights));
            self.bin[joints..joints + 4].copy_from_slice(&[joint, 0, 0, 0]);
            for (slot, weight) in [1.0f32, 0.0, 0.0, 0.0].into_iter().enumerate() {
                let at = weights + slot * 4;
                self.bin[at..at + 4].copy_from_slice(&weight.to_le_bytes());
            }
        }
    }

    /// An art folder holding the placeholder files, `edit` applied to each of `edited`.
    fn art_editing(edited: &[&str], edit: impl Fn(&mut Gltf)) -> TempDir {
        let dir = tempfile::tempdir().expect("temp folder");
        for name in [BODY, PLAYER_BODY, HEAD] {
            let bytes = fs::read(assets_root().join(name)).expect("placeholder file");
            let bytes = if edited.contains(&name) {
                let mut gltf = Gltf::parse(&bytes);
                edit(&mut gltf);
                gltf.pack()
            } else {
                bytes
            };
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().expect("parent")).expect("art folders");
            fs::write(path, bytes).expect("art file");
        }
        dir
    }

    fn check_over(folder: Option<&Path>) -> Result<BodyReport, BodyError> {
        let mut roots = AssetRoots::placeholders(&assets_root()).expect("placeholders");
        if let Some(folder) = folder {
            roots = roots.with_folder(folder).expect("art folder");
        }
        check(&roots, SHIPPED_BODY.standing.eye_height)
    }

    fn file_name(asset: &str) -> &str {
        Path::new(asset)
            .file_name()
            .and_then(|name| name.to_str())
            .expect("asset file name")
    }

    /// Asserts the check refuses `folder`, with a message naming `file` and `named`.
    fn assert_refused(folder: &TempDir, file: &str, named: &str) {
        let error = check_over(Some(folder.path())).expect_err("the body is refused");

        let message = error.to_string();
        assert!(message.contains(file_name(file)), "{message}");
        assert!(message.contains(named), "{message}");
    }

    #[test]
    fn placeholders_pass_on_the_box_mannequin() {
        let report = check_over(None).expect("the box mannequin passes");

        let shown = report.to_string();
        for name in [BODY, PLAYER_BODY, HEAD] {
            let source = assets_root().join(name);
            assert!(shown.contains(&source.display().to_string()), "{shown}");
        }
    }

    #[test]
    fn report_names_sources_bones_clips_and_head_height() {
        let art = art_editing(&[], |_| {});

        let report = check_over(Some(art.path())).expect("a usable body passes");

        let shown = report.to_string();
        for name in [BODY, PLAYER_BODY, HEAD] {
            let source = art.path().join(name);
            assert!(shown.contains(&source.display().to_string()), "{shown}");
        }
        assert!(
            !shown.contains(&assets_root().join(BODY).display().to_string()),
            "{shown}"
        );
        assert!(shown.contains("16"), "{shown}");
        for clip in CLIPS {
            assert!(shown.contains(clip), "{clip} in {shown}");
        }
        assert!(shown.contains("head height"), "{shown}");
        assert!(
            shown.contains(&format!("{:.2}", SHIPPED_BODY.standing.eye_height)),
            "{shown}"
        );
    }

    #[test]
    fn missing_bone_is_named() {
        let art = art_editing(&[BODY], |gltf| gltf.rename_node("hand_r", "hand_right"));

        assert_refused(&art, BODY, "hand_r");
    }

    #[test]
    fn missing_clip_is_named() {
        let art = art_editing(&[BODY], |gltf| gltf.rename_clip("crawl", "crawl_slowly"));

        assert_refused(&art, BODY, "crawl");
    }

    #[test]
    fn a_body_missing_a_reload_clip_is_refused_naming_it() {
        for clip in [
            "rifle_mag_out",
            "rifle_mag_in",
            "rifle_charge",
            "rifle_check",
        ] {
            let art = art_editing(&[BODY], |gltf| gltf.rename_clip(clip, "renamed"));

            assert_refused(&art, BODY, clip);
        }
    }

    #[test]
    fn bone_name_on_a_non_joint_is_refused() {
        let art = art_editing(&[BODY], |gltf| {
            gltf.insert_root_node(1, json!({ "name": "head", "mesh": 0 }));
        });

        assert_refused(&art, BODY, "head is not a joint");
    }

    #[test]
    fn head_mesh_in_headless_body_is_refused() {
        let art = art_editing(&[PLAYER_BODY], |gltf| {
            let head = gltf.node("head");
            let cap = gltf.json["nodes"].as_array().expect("nodes").len();
            gltf.json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(json!({ "name": "cap", "mesh": 0 }));
            gltf.push_child(head, cap);
        });

        assert_refused(&art, PLAYER_BODY, "head");
    }

    #[test]
    fn head_weighted_vertex_in_headless_body_is_refused() {
        let art = art_editing(&[PLAYER_BODY], |gltf| gltf.weight_first_vertex_on(3));

        assert_refused(&art, PLAYER_BODY, "head");
    }

    #[test]
    fn neck_weighted_vertex_in_headless_body_is_refused() {
        let art = art_editing(&[PLAYER_BODY], |gltf| gltf.weight_first_vertex_on(2));

        assert_refused(&art, PLAYER_BODY, "neck_01");
    }

    #[test]
    fn head_far_from_eye_is_refused() {
        let art = art_editing(&[BODY], |gltf| {
            let neck = gltf.node("neck_01");
            gltf.json["nodes"][neck]["translation"] = json!([0.0, 0.3, 0.0]);
        });

        assert_refused(&art, BODY, "the head height");
    }

    #[test]
    fn mesh_on_no_bone_is_refused() {
        let art = art_editing(&[BODY], |gltf| {
            let end = gltf.json["nodes"].as_array().expect("nodes").len();
            gltf.insert_root_node(end, json!({ "name": "sash", "mesh": 0 }));
        });

        assert_refused(&art, BODY, "the mesh");
    }

    #[test]
    fn unskinned_bone_parented_body_passes() {
        let art = art_editing(&[BODY, PLAYER_BODY], Gltf::make_unskinned);

        let result = check_over(Some(art.path()));

        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn bone_name_on_a_mesh_node_in_unskinned_body_is_refused() {
        let art = art_editing(&[BODY], |gltf| {
            gltf.make_unskinned();
            gltf.insert_root_node(1, json!({ "name": "head", "mesh": 0 }));
        });

        assert_refused(&art, BODY, "head is not a joint");
    }

    impl Gltf {
        /// Sets the influences of the body mesh's first vertex.
        fn set_first_vertex_influences(&mut self, joints: [u8; 4], weights: [f32; 4]) {
            let mesh = self.json["nodes"][self.skinned_node()]["mesh"]
                .as_u64()
                .expect("mesh index") as usize;
            let attributes = &self.json["meshes"][mesh]["primitives"][0]["attributes"];
            let joints_accessor = attributes["JOINTS_0"].as_u64().expect("joints") as usize;
            let weights_accessor = attributes["WEIGHTS_0"].as_u64().expect("weights") as usize;
            let start = |accessor: usize| {
                let view = self.json["accessors"][accessor]["bufferView"]
                    .as_u64()
                    .expect("bufferView") as usize;
                self.json["bufferViews"][view]["byteOffset"]
                    .as_u64()
                    .unwrap_or(0) as usize
            };
            let (joints_at, weights_at) = (start(joints_accessor), start(weights_accessor));
            self.bin[joints_at..joints_at + 4].copy_from_slice(&joints);
            for (slot, weight) in weights.into_iter().enumerate() {
                let at = weights_at + slot * 4;
                self.bin[at..at + 4].copy_from_slice(&weight.to_le_bytes());
            }
        }
    }

    #[test]
    fn head_without_attach_is_refused() {
        let art = art_editing(&[HEAD], |gltf| gltf.rename_node("attach", "mount"));

        assert_refused(&art, HEAD, "attach");
    }

    #[test]
    fn zero_weight_on_head_in_headless_body_passes() {
        let art = art_editing(&[PLAYER_BODY], |gltf| {
            gltf.set_first_vertex_influences([0, 3, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        });

        let result = check_over(Some(art.path()));

        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn unskinned_part_on_a_bone_of_a_skinned_body_passes() {
        let art = art_editing(&[BODY], |gltf| {
            let hand = gltf.node("hand_r");
            let strap = gltf.json["nodes"].as_array().expect("nodes").len();
            gltf.json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(json!({ "name": "strap", "mesh": 0 }));
            gltf.push_child(hand, strap);
        });

        let result = check_over(Some(art.path()));

        assert!(result.is_ok(), "{:?}", result.err());
    }

    impl Gltf {
        fn set_neck_height(&mut self, height: f64) {
            let neck = self.node("neck_01");
            self.json["nodes"][neck]["translation"] = json!([0.0, height, 0.0]);
        }

        /// Writes a NaN over the first key of a rotation channel of `clip`.
        fn poison_rotation_of(&mut self, clip: &str) {
            let animation = self.json["animations"]
                .as_array()
                .expect("animations")
                .iter()
                .find(|animation| animation["name"] == clip)
                .expect("fixture has the clip")
                .clone();
            let channel = animation["channels"]
                .as_array()
                .expect("channels")
                .iter()
                .find(|channel| channel["target"]["path"] == "rotation")
                .expect("clip has a rotation channel");
            let sampler = channel["sampler"].as_u64().expect("sampler") as usize;
            let accessor = animation["samplers"][sampler]["output"]
                .as_u64()
                .expect("output") as usize;
            let view = self.json["accessors"][accessor]["bufferView"]
                .as_u64()
                .expect("bufferView") as usize;
            let at = self.json["bufferViews"][view]["byteOffset"]
                .as_u64()
                .unwrap_or(0) as usize;
            self.bin[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        }
    }

    fn refusal_message(art: &TempDir) -> String {
        check_over(Some(art.path()))
            .expect_err("the body is refused")
            .to_string()
    }

    #[test]
    fn head_ten_cm_under_eye_is_refused() {
        let art = art_editing(&[BODY], |gltf| gltf.set_neck_height(0.33));

        assert_refused(&art, BODY, "the head height");
    }

    #[test]
    fn head_just_inside_tolerance_passes() {
        let art = art_editing(&[BODY], |gltf| gltf.set_neck_height(0.46));

        let result = check_over(Some(art.path()));

        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn head_weighted_vertex_names_head_not_neck() {
        let art = art_editing(&[PLAYER_BODY], |gltf| gltf.weight_first_vertex_on(3));

        let message = refusal_message(&art);

        assert!(message.contains("mesh on head"), "{message}");
        assert!(!message.contains("neck_01"), "{message}");
    }

    #[test]
    fn unskinned_mesh_under_head_names_head() {
        let art = art_editing(&[PLAYER_BODY], |gltf| {
            let head = gltf.node("head");
            let cap = gltf.json["nodes"].as_array().expect("nodes").len();
            gltf.json["nodes"]
                .as_array_mut()
                .expect("nodes")
                .push(json!({ "name": "cap", "mesh": 0 }));
            gltf.push_child(head, cap);
        });

        let message = refusal_message(&art);

        assert!(message.contains("mesh on head"), "{message}");
        assert!(!message.contains("neck_01"), "{message}");
    }

    #[test]
    fn missing_bone_is_named_not_echoed() {
        let art = art_editing(&[BODY], |gltf| gltf.rename_node("hand_r", "wrist_r"));

        assert_refused(&art, BODY, "hand_r");
    }

    #[test]
    fn missing_clip_is_named_not_echoed() {
        let art = art_editing(&[BODY], |gltf| gltf.rename_clip("crawl", "slither"));

        assert_refused(&art, BODY, "crawl");
    }

    impl Gltf {
        /// Lifts the pelvis of the animation `clip` a metre, so no foot of it is near the floor:
        /// in place, or, with `copy_as`, on a copy that goes by that name and replaces any
        /// animation the body already has by it.
        fn raise_pelvis_of(&mut self, clip: &str, copy_as: Option<&str>) {
            if let Some(name) = copy_as {
                self.remove_clips(&[name]);
            }
            let animations = self.json["animations"].as_array_mut().expect("animations");
            let source = animations
                .iter()
                .position(|animation| animation["name"] == clip)
                .unwrap_or_else(|| panic!("fixture has no clip {clip}"));
            let target = match copy_as {
                Some(name) => {
                    let mut copy = animations[source].clone();
                    copy["name"] = json!(name);
                    animations.push(copy);
                    animations.len() - 1
                }
                None => source,
            };
            let animation = &self.json["animations"][target];
            let channel = animation["channels"]
                .as_array()
                .expect("channels")
                .iter()
                .find(|channel| channel["target"]["path"] == "translation")
                .expect("the clip moves the pelvis");
            let sampler = channel["sampler"].as_u64().expect("sampler") as usize;
            let accessor = animation["samplers"][sampler]["output"]
                .as_u64()
                .expect("output") as usize;
            let count = self.json["accessors"][accessor]["count"]
                .as_u64()
                .expect("count") as usize;
            let view = self.json["accessors"][accessor]["bufferView"]
                .as_u64()
                .expect("bufferView") as usize;
            let start = self.json["bufferViews"][view]["byteOffset"]
                .as_u64()
                .unwrap_or(0) as usize
                + self.json["accessors"][accessor]["byteOffset"]
                    .as_u64()
                    .unwrap_or(0) as usize;
            let mut raised = Vec::new();
            for float in 0..count * 3 {
                let at = start + float * 4;
                let value = f32::from_le_bytes(self.bin[at..at + 4].try_into().expect("a float"));
                let value = if float % 3 == 1 { value + 1.0 } else { value };
                raised.extend(value.to_le_bytes());
            }
            while !self.bin.len().is_multiple_of(4) {
                self.bin.push(0);
            }
            let offset = self.bin.len();
            self.bin.extend(&raised);
            self.json["buffers"][0]["byteLength"] = json!(self.bin.len());
            let views = self.json["bufferViews"]
                .as_array_mut()
                .expect("bufferViews");
            views.push(json!({ "buffer": 0, "byteOffset": offset, "byteLength": raised.len() }));
            let new_view = views.len() - 1;
            let mut copy = self.json["accessors"][accessor].clone();
            let object = copy.as_object_mut().expect("accessor object");
            for key in ["byteOffset", "min", "max"] {
                object.remove(key);
            }
            copy["bufferView"] = json!(new_view);
            let accessors = self.json["accessors"].as_array_mut().expect("accessors");
            accessors.push(copy);
            let new_accessor = accessors.len() - 1;
            self.json["animations"][target]["samplers"][sampler]["output"] = json!(new_accessor);
        }

        /// Takes every animation called one of `clips` out.
        fn remove_clips(&mut self, clips: &[&str]) {
            self.json["animations"]
                .as_array_mut()
                .expect("animations")
                .retain(|animation| !clips.iter().any(|clip| animation["name"] == *clip));
        }
    }

    fn model_of(file: &str) -> Model {
        load_model(&assets_root().join(file)).unwrap_or_else(|error| panic!("{file}: {error}"))
    }

    fn assert_keyed(gaits: &Gaits, context: &str) {
        for (held, clip, keyed) in KEYED_STRIDES {
            let measured = gaits.stride(held);
            assert!(
                measured.is_some_and(|speed| (speed - keyed).abs() <= 0.02 * keyed),
                "{context}: {clip} strides at {measured:?}, keyed to {keyed}"
            );
        }
    }

    /// The first line of the report that names `clip`.
    fn report_line_naming(shown: &str, clip: &str) -> String {
        shown
            .lines()
            .find(|line| line.contains(clip))
            .unwrap_or_else(|| panic!("the report never names {clip}: {shown}"))
            .to_owned()
    }

    #[test]
    fn stride_speed_of_the_mannequin_clips_is_their_keyed_speed() {
        for file in [BODY, PLAYER_BODY] {
            let model = model_of(file);

            for (_, clip, keyed) in KEYED_STRIDES {
                let measured = stride_speed(&model, clip);

                assert!(
                    measured.is_some_and(|speed| (speed - keyed).abs() <= 0.02 * keyed),
                    "{file}: {clip} strides at {measured:?}, keyed to {keyed}"
                );
            }
        }
    }

    #[test]
    fn a_clip_with_no_planted_foot_has_no_stride_speed_and_its_neighbours_still_do() {
        let art = art_editing(&[BODY], |gltf| {
            gltf.raise_pelvis_of("rifle_walk", Some("rifle_jog"));
        });
        let model = load_model(&art.path().join(BODY)).expect("the edited body loads");

        let airborne = stride_speed(&model, "rifle_jog");
        let walk = stride_speed(&model, "rifle_walk");

        assert_eq!(
            airborne, None,
            "a body a metre off the floor plants no foot"
        );
        assert!(walk.is_some_and(|speed| speed > 0.0), "{walk:?}");
    }

    #[test]
    fn the_check_measures_each_gait_clip_of_each_body() {
        let report = check_over(None).expect("the box mannequin passes");

        assert_keyed(report.player_gaits(), PLAYER_BODY);
        assert_keyed(report.full_gaits(), BODY);
    }

    #[test]
    fn a_gait_clip_with_no_planted_foot_is_reported_and_treated_as_missing() {
        let art = art_editing(&[BODY, PLAYER_BODY], |gltf| {
            gltf.raise_pelvis_of("rifle_walk", Some("rifle_jog"));
        });

        let report = check_over(Some(art.path())).expect("an optional gait clip never refuses");

        let line = report_line_naming(&report.to_string(), "rifle_jog");
        assert!(line.contains("missing"), "{line}");
        for gaits in [report.player_gaits(), report.full_gaits()] {
            assert_eq!(gaits.stride(HeldClip::Jog), None);
            assert!(gaits.stride(HeldClip::Walk).is_some());
        }
    }

    #[test]
    fn a_body_without_an_optional_gait_clip_is_reported_missing_and_not_refused() {
        let optional = [
            ("rifle_jog_slow", HeldClip::JogSlow),
            ("rifle_jog", HeldClip::Jog),
            ("rifle_run", HeldClip::Run),
        ];

        for (clip, held) in optional {
            let art = art_editing(&[BODY, PLAYER_BODY], |gltf| gltf.remove_clips(&[clip]));

            let report = check_over(Some(art.path()))
                .unwrap_or_else(|error| panic!("without {clip} the body is refused: {error}"));

            let line = report_line_naming(&report.to_string(), clip);
            assert!(line.contains("missing"), "{clip}: {line}");
            for gaits in [report.player_gaits(), report.full_gaits()] {
                assert_eq!(gaits.stride(held), None, "{clip}");
                for (other, other_held) in optional.into_iter().filter(|(name, _)| *name != clip) {
                    assert!(
                        gaits.stride(other_held).is_some(),
                        "without {clip}, {other} is still measured"
                    );
                }
            }
        }
    }

    type Edit = Box<dyn Fn(&mut Gltf)>;

    /// Ways to leave a clip's planted foot with no usable backward speed: standing still, moving
    /// forward, and creeping back far under the 0.05 m/s floor.
    fn unusable_strides(clip: &'static str) -> [(&'static str, Edit); 3] {
        [
            (
                "a planted foot that stands still",
                Box::new(move |gltf| gltf.copy_clip("rifle_idle", clip)),
            ),
            (
                "a planted foot that moves forward",
                Box::new(move |gltf| gltf.reverse_clip(clip)),
            ),
            (
                "a planted foot creeping back at a few millimetres a second",
                Box::new(move |gltf| gltf.stretch_clip_time(clip, 1000.0)),
            ),
        ]
    }

    #[test]
    fn a_gait_clip_whose_planted_foot_does_not_move_back_has_no_stride_and_is_reported_missing() {
        for (what, edit) in unusable_strides("rifle_jog") {
            let art = art_editing(&[BODY, PLAYER_BODY], edit);
            let model = load_model(&art.path().join(BODY)).expect("the edited body loads");

            let stride = stride_speed(&model, "rifle_jog");
            let report = check_over(Some(art.path()))
                .unwrap_or_else(|error| panic!("{what}: the body is refused: {error}"));

            assert_eq!(stride, None, "{what}");
            let line = report_line_naming(&report.to_string(), "rifle_jog");
            assert!(line.contains("missing"), "{what}: {line}");
            for gaits in [report.player_gaits(), report.full_gaits()] {
                assert_eq!(gaits.stride(HeldClip::Jog), None, "{what}");
            }
        }
    }

    #[test]
    fn a_rifle_walk_whose_planted_foot_does_not_move_back_is_refused_naming_the_clip() {
        for (what, edit) in unusable_strides("rifle_walk") {
            let art = art_editing(&[BODY], edit);

            let error = check_over(Some(art.path())).expect_err(what);

            let message = error.to_string();
            assert!(message.contains(file_name(BODY)), "{what}: {message}");
            assert!(message.contains("rifle_walk"), "{what}: {message}");
        }
    }

    #[test]
    fn a_body_whose_rifle_walk_has_no_planted_foot_is_refused_naming_the_clip() {
        for file in [BODY, PLAYER_BODY] {
            let art = art_editing(&[file], |gltf| gltf.raise_pelvis_of("rifle_walk", None));

            assert_refused(&art, file, "rifle_walk");
        }
    }

    #[test]
    fn non_finite_pose_is_refused() {
        let art = art_editing(&[BODY], |gltf| gltf.poison_rotation_of("run"));

        let message = refusal_message(&art);

        assert!(message.contains(file_name(BODY)), "{message}");
        assert!(message.contains("clip run"), "{message}");
        assert!(message.contains("non-finite"), "{message}");
    }

    #[test]
    fn a_gait_clip_with_a_non_finite_pose_is_refused_naming_it() {
        for file in [BODY, PLAYER_BODY] {
            let art = art_editing(&[file], |gltf| gltf.poison_rotation_of("rifle_jog"));

            let message = refusal_message(&art);

            assert!(message.contains(file_name(file)), "{message}");
            assert!(message.contains("clip rifle_jog"), "{message}");
            assert!(message.contains("non-finite"), "{message}");
        }
    }

    #[test]
    fn placeholders_hold_no_stock_clips_and_the_report_says_so() {
        let report = check_over(None).expect("placeholders pass");

        let shown = report.to_string();
        assert_eq!(
            shown.matches("0 of 9 stock clips: none").count(),
            2,
            "{shown}"
        );
        assert!(!shown.contains("stock clips missing"), "{shown}");
    }

    #[test]
    fn the_report_lists_the_stock_clips_a_body_holds_and_those_it_lacks() {
        let art = art_editing(&[BODY, PLAYER_BODY], |gltf| {
            gltf.rename_clip("rifle_run", "Pistol_Reload");
            gltf.rename_clip("rifle_jog", "Drink");
        });

        let shown = check_over(Some(art.path()))
            .expect("stock clips are optional")
            .to_string();

        assert_eq!(
            shown
                .matches("2 of 9 stock clips: Pistol_Reload, Drink")
                .count(),
            2,
            "{shown}"
        );
        let missing = report_line_naming(&shown, "stock clips missing");
        assert!(missing.contains("Pistol_Idle_Loop"), "{missing}");
        assert!(!missing.contains("Drink"), "{missing}");
    }

    const ACTION: [&str; 3] = ["rifle_lower", "rifle_lowready", "rifle_raise"];

    #[test]
    fn a_body_missing_an_action_clip_passes_and_the_report_lists_it() {
        for clip in ACTION {
            let art = art_editing(&[BODY, PLAYER_BODY], |gltf| gltf.remove_clips(&[clip]));

            let report = check_over(Some(art.path()))
                .unwrap_or_else(|error| panic!("without {clip} the body is refused: {error}"));

            let shown = report.to_string();
            let missing = |name: &str| {
                shown
                    .lines()
                    .filter(|line| line.contains(name) && line.contains("missing"))
                    .count()
            };
            assert_eq!(missing(clip), 2, "{clip} once for each body in {shown}");
            let placeholder = model_of(PLAYER_BODY);
            for other in ACTION.into_iter().filter(|other| *other != clip) {
                if placeholder.clip(other).is_some() {
                    assert_eq!(
                        missing(other),
                        0,
                        "{other} is held but the report lists it: {shown}"
                    );
                }
            }
        }
    }

    #[test]
    fn an_action_clip_with_a_non_finite_pose_is_refused_naming_it() {
        for file in [BODY, PLAYER_BODY] {
            for clip in ACTION {
                let art = art_editing(&[file], |gltf| {
                    gltf.rename_clip("rifle_run", clip);
                    gltf.poison_rotation_of(clip);
                });

                let message = check_over(Some(art.path()))
                    .err()
                    .unwrap_or_else(|| panic!("{file}: {clip} with a non-finite pose passes"))
                    .to_string();

                assert!(message.contains(file_name(file)), "{message}");
                assert!(message.contains(&format!("clip {clip}")), "{message}");
                assert!(message.contains("non-finite"), "{message}");
            }
        }
    }

    #[test]
    fn a_stock_clip_with_a_non_finite_pose_is_refused_naming_it() {
        for file in [BODY, PLAYER_BODY] {
            let art = art_editing(&[file], |gltf| {
                gltf.rename_clip("rifle_run", "Turn90_L");
                gltf.poison_rotation_of("Turn90_L");
            });

            let message = refusal_message(&art);

            assert!(message.contains(file_name(file)), "{message}");
            assert!(message.contains("clip Turn90_L"), "{message}");
            assert!(message.contains("non-finite"), "{message}");
        }
    }
}
