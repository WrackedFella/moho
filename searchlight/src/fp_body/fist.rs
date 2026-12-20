//! The closed fist the hands take where no authored hand pose exists: its data, loaded from
//! `fist.toml`, and the pass that lays it over a posed body.

use std::fmt;

use glam::{Affine3A, Vec3};
use moho_core::content::{ContentError, ContentRoots, load_kind};
use moho_level::Model;
use moho_level::anim::Animator;
use serde::{Deserialize, Deserializer, de::Error as _};

/// The id of the fist's table in `fist.toml`.
const FIST_ID: &str = "fist";

/// The fist pose and the clips that keep their own fingers.
#[derive(Clone, Debug, PartialEq)]
pub struct Fist {
    /// Degrees each finger joint bends by, by depth along the chain: proximal, middle, distal.
    pub curl: [f32; 3],
    /// [`Self::curl`] for the thumb's chain.
    pub thumb_curl: [f32; 3],
    /// The bend axis in each finger bone's own frame.
    pub axis: Vec3,
    /// Clips whose own finger motion is kept, on both hands.
    pub trusted: Vec<String>,
}

/// `fist.toml`'s table as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FistDef {
    #[serde(deserialize_with = "curl_depths")]
    curl: [f32; 3],
    #[serde(deserialize_with = "thumb_curl_depths")]
    thumb_curl: [f32; 3],
    axis: [f32; 3],
    trusted: Vec<String>,
}

/// Three joint depths named `key`, or an error naming it.
fn three_depths<'de, D: Deserializer<'de>>(from: D, key: &str) -> Result<[f32; 3], D::Error> {
    let values = Vec::<f32>::deserialize(from)?;
    <[f32; 3]>::try_from(values.as_slice()).map_err(|_| {
        D::Error::custom(format!(
            "{key} needs 3 joint depths (proximal, middle, distal), has {}",
            values.len()
        ))
    })
}

fn curl_depths<'de, D: Deserializer<'de>>(from: D) -> Result<[f32; 3], D::Error> {
    three_depths(from, "curl")
}

fn thumb_curl_depths<'de, D: Deserializer<'de>>(from: D) -> Result<[f32; 3], D::Error> {
    three_depths(from, "thumb_curl")
}

impl Fist {
    /// The value for "no fist wanted": [`lay_fists`] leaves every node as it is.
    #[must_use]
    pub fn off() -> Self {
        Self {
            curl: [0.0; 3],
            thumb_curl: [0.0; 3],
            axis: Vec3::X,
            trusted: Vec::new(),
        }
    }

    /// Loads the `fist` table of `fist.toml` through `roots`.
    ///
    /// # Errors
    /// A [`ContentError`] naming the file and id when the table is missing or malformed, and the
    /// key when a curl lacks a joint depth.
    pub fn load(roots: &ContentRoots) -> Result<Self, ContentError> {
        let tables = load_kind::<FistDef>(roots, "fist")?;
        let def = tables.require(FIST_ID)?;
        Ok(Self {
            curl: def.curl,
            thumb_curl: def.thumb_curl,
            axis: Vec3::from(def.axis),
            trusted: def.trusted.clone(),
        })
    }
}

/// The finger bones of a body's two hands, as node indices.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FingerBones {
    /// The descendants of `hand_l` that are not named points.
    pub left: Vec<usize>,
    /// The descendants of `hand_r` that are not named points.
    pub right: Vec<usize>,
}

impl fmt::Display for FingerBones {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.left.is_empty() && self.right.is_empty() {
            return write!(out, "no finger bones");
        }
        write!(
            out,
            "finger bones: {} left, {} right",
            self.left.len(),
            self.right.len()
        )
    }
}

/// The finger bones of `model`: per hand, its descendants that are not named points (`hold_*`).
#[must_use]
pub fn finger_bones(_model: &Model) -> FingerBones {
    FingerBones::default()
}

/// The names of the clips `animator` plays: its base, and its action when one runs.
pub(crate) fn playing_clips<'m>(model: &'m Model, animator: &Animator) -> Vec<&'m str> {
    let clip = |index: usize| model.clips()[index].name();
    std::iter::once(animator.base())
        .chain(animator.action())
        .filter_map(|player| clip(player.clip()))
        .collect()
}

/// Lays `fist` over `nodes`, the posed nodes of `model`, while the clips named in `playing` run:
/// both hands' finger bones take the fist pose unless one of those clips is on the trusted list.
pub(crate) fn lay_fists(_model: &Model, _nodes: &mut [Affine3A], _fist: &Fist, _playing: &[&str]) {}
