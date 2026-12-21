//! The closed fist the hands take where no authored hand pose exists: its data, loaded from
//! `fist.toml`, and the pass that lays it over a posed body.

use std::fmt;

use glam::{Affine3A, Quat, Vec3};
use moho_core::content::{ContentError, ContentRoots, load_kind};
use moho_level::anim::Animator;
use moho_level::humanoid::Bone;
use moho_level::{Model, ModelNode};
use serde::{Deserialize, Deserializer, de::Error as _};

const FIST_ID: &str = "fist";

/// The fist pose and the clips that keep their own fingers.
#[derive(Clone, Debug, PartialEq)]
pub struct Fist {
    curl: [f32; 3],
    thumb_curl: [f32; 3],
    axis: Vec3,
    trusted: Vec<String>,
}

/// Why a fist's numbers are refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum FistError {
    /// A curl holds a value that is not finite.
    #[error("{key} must be finite")]
    CurlNotFinite {
        /// The key that holds it: `curl` or `thumb_curl`.
        key: &'static str,
    },
    /// The bend axis is not a finite, non-zero direction.
    #[error("axis must be finite and not zero")]
    AxisNotDirection,
}

/// `depths` when every joint's bend is finite.
fn check_curl(key: &'static str, depths: [f32; 3]) -> Result<[f32; 3], FistError> {
    if depths.iter().all(|degrees| degrees.is_finite()) {
        Ok(depths)
    } else {
        Err(FistError::CurlNotFinite { key })
    }
}

/// `axis` as a unit direction, when it is finite and not zero.
fn check_axis(axis: Vec3) -> Result<Vec3, FistError> {
    let unit = axis.normalize_or_zero();
    if axis.is_finite() && unit != Vec3::ZERO {
        Ok(unit)
    } else {
        Err(FistError::AxisNotDirection)
    }
}

/// `fist.toml`'s table as written.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FistDef {
    #[serde(deserialize_with = "curl_depths")]
    curl: [f32; 3],
    #[serde(deserialize_with = "thumb_curl_depths")]
    thumb_curl: [f32; 3],
    #[serde(deserialize_with = "bend_axis")]
    axis: Vec3,
    trusted: Vec<String>,
}

/// The bend axis as a unit direction, or an error saying it is not one.
fn bend_axis<'de, D: Deserializer<'de>>(from: D) -> Result<Vec3, D::Error> {
    let axis = <[f32; 3]>::deserialize(from)?;
    check_axis(Vec3::from(axis)).map_err(D::Error::custom)
}

/// Three finite joint depths named `key`, or an error naming it.
fn three_depths<'de, D: Deserializer<'de>>(
    from: D,
    key: &'static str,
) -> Result<[f32; 3], D::Error> {
    let values = Vec::<f32>::deserialize(from)?;
    let depths = <[f32; 3]>::try_from(values.as_slice()).map_err(|_| {
        D::Error::custom(format!(
            "{key} needs 3 joint depths (proximal, middle, distal), has {}",
            values.len()
        ))
    })?;
    check_curl(key, depths).map_err(D::Error::custom)
}

fn curl_depths<'de, D: Deserializer<'de>>(from: D) -> Result<[f32; 3], D::Error> {
    three_depths(from, "curl")
}

fn thumb_curl_depths<'de, D: Deserializer<'de>>(from: D) -> Result<[f32; 3], D::Error> {
    three_depths(from, "thumb_curl")
}

impl Fist {
    /// A fist of `curl` degrees per finger joint (proximal, middle, distal), `thumb_curl` for the
    /// thumb's chain, bending about `axis` in each finger bone's own frame, that keeps the
    /// fingers of the clips in `trusted`. The axis is stored as a unit direction.
    ///
    /// # Errors
    /// A [`FistError`] when a curl is not finite, or the axis is not finite or is zero.
    pub fn new(
        curl: [f32; 3],
        thumb_curl: [f32; 3],
        axis: Vec3,
        trusted: Vec<String>,
    ) -> Result<Self, FistError> {
        Ok(Self {
            curl: check_curl("curl", curl)?,
            thumb_curl: check_curl("thumb_curl", thumb_curl)?,
            axis: check_axis(axis)?,
            trusted,
        })
    }

    /// This fist keeping the fingers of the clips in `trusted` instead.
    #[must_use]
    pub fn with_trusted(self, trusted: Vec<String>) -> Self {
        Self { trusted, ..self }
    }

    /// Degrees each finger joint bends by, by depth along the chain: proximal, middle, distal.
    #[must_use]
    pub fn curl(&self) -> [f32; 3] {
        self.curl
    }

    /// [`Self::curl`] for the thumb's chain.
    #[must_use]
    pub fn thumb_curl(&self) -> [f32; 3] {
        self.thumb_curl
    }

    /// The bend axis in each finger bone's own frame, a unit vector.
    #[must_use]
    pub fn axis(&self) -> Vec3 {
        self.axis
    }

    /// Clips whose own finger motion is kept, on both hands.
    #[must_use]
    pub fn trusted(&self) -> &[String] {
        &self.trusted
    }

    /// Loads the `fist` table of `fist.toml` through `roots`.
    ///
    /// # Errors
    /// A [`ContentError`] naming the file and id when the table is missing or malformed, and the
    /// key when a curl lacks a joint depth.
    pub fn load(roots: &ContentRoots) -> Result<Self, ContentError> {
        let tables = load_kind::<FistDef>(roots, "fist")?;
        let def = tables.require(FIST_ID)?;
        // The table's checks ran while it was read, and are the ones `new` makes.
        Ok(Self {
            curl: def.curl,
            thumb_curl: def.thumb_curl,
            axis: def.axis,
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

/// What the fist pass knows of a node under a hand.
#[derive(Clone, Copy, Debug)]
struct Under {
    left: bool,
    /// A finger bone, not a named point.
    finger: bool,
    /// In the thumb's chain.
    thumb: bool,
    /// How many finger bones lie between the hand and this one, itself included.
    depth: usize,
    /// Whether the fist moves this node: a finger bone, or a point on one.
    moves: bool,
}

/// The prefix of the named points a body is held by, which are never fingers.
const POINT_PREFIX: &str = "hold_";

fn is_point(node: &ModelNode) -> bool {
    node.name
        .as_deref()
        .is_some_and(|name| name.starts_with(POINT_PREFIX))
}

/// Whether `name` contains "thumb" in any ASCII case.
fn names_a_thumb(name: &str) -> bool {
    name.as_bytes()
        .windows(5)
        .any(|window| window.eq_ignore_ascii_case(b"thumb"))
}

/// The indices of `nodes` with every node after its parent, whatever order the array is in.
fn parents_first(nodes: &[ModelNode]) -> Vec<usize> {
    let depth = |start: usize| {
        let mut depth = 0;
        let mut at = nodes[start].parent;
        while let Some(parent) = at.filter(|_| depth < nodes.len()) {
            depth += 1;
            at = nodes[parent].parent;
        }
        depth
    };
    let mut order: Vec<usize> = (0..nodes.len()).collect();
    order.sort_by_cached_key(|&index| depth(index));
    order
}

/// What each of `nodes` is under its hands, found by structure: the children of `hand_l` and
/// `hand_r` that are not named points are finger bones, and so are their descendants; a named
/// point is moved only when it hangs from a finger bone. `order` is [`parents_first`] of `nodes`.
fn under_hands(nodes: &[ModelNode], order: &[usize]) -> Vec<Option<Under>> {
    let hands = [(Bone::HandL, true), (Bone::HandR, false)].map(|(hand, left)| {
        let name = hand.name();
        (
            nodes.iter().position(|n| n.name.as_deref() == Some(name)),
            left,
        )
    });
    let mut under: Vec<Option<Under>> = vec![None; nodes.len()];
    for &index in order {
        let node = &nodes[index];
        let Some(parent) = node.parent else {
            continue;
        };
        let point = is_point(node);
        under[index] =
            if let Some(&(_, left)) = hands.iter().find(|(hand, _)| *hand == Some(parent)) {
                Some(Under {
                    left,
                    finger: !point,
                    thumb: !point && node.name.as_deref().is_some_and(names_a_thumb),
                    depth: usize::from(!point),
                    moves: !point,
                })
            } else {
                under[parent].map(|above| Under {
                    left: above.left,
                    finger: !point,
                    thumb: above.thumb,
                    depth: if point { above.depth } else { above.depth + 1 },
                    moves: !point || above.moves,
                })
            };
    }
    under
}

/// What `check_body` prints of `model`'s fingers: [`finger_bones`], and when a chain runs past
/// the three joints a curl is given for, the deepest chain and what the extra joints do.
#[must_use]
pub fn finger_report(model: &Model) -> String {
    finger_report_of(model.nodes())
}

/// [`finger_report`] over `nodes`, which may list a child before its parent.
pub(super) fn finger_report_of(nodes: &[ModelNode]) -> String {
    let report = finger_bones_of(nodes).to_string();
    let deepest = under_hands(nodes, &parents_first(nodes))
        .into_iter()
        .flatten()
        .filter(|under| under.finger)
        .map(|under| under.depth)
        .max()
        .unwrap_or(0);
    if deepest > CURL_DEPTHS {
        format!(
            "{report}; the deepest chain has {deepest} joints, the joints past {CURL_DEPTHS} take the distal curl"
        )
    } else {
        report
    }
}

/// The joint depths a curl is given for: proximal, middle, distal.
const CURL_DEPTHS: usize = 3;

/// The finger bones of `model`: per hand, its descendants that are not named points (`hold_*`).
#[must_use]
pub fn finger_bones(model: &Model) -> FingerBones {
    finger_bones_of(model.nodes())
}

/// [`finger_bones`] over `nodes`, which may list a child before its parent.
pub(super) fn finger_bones_of(nodes: &[ModelNode]) -> FingerBones {
    let mut bones = FingerBones::default();
    for (index, under) in under_hands(nodes, &parents_first(nodes))
        .into_iter()
        .enumerate()
    {
        match under {
            Some(under) if under.finger && under.left => bones.left.push(index),
            Some(under) if under.finger => bones.right.push(index),
            _ => {}
        }
    }
    bones
}

/// The names of the clips `animator` plays: its base, and its action when one runs.
fn playing_clips<'m>(model: &'m Model, animator: &Animator) -> Vec<&'m str> {
    let clip = |index: usize| model.clips()[index].name();
    std::iter::once(animator.base())
        .chain(animator.action())
        .filter_map(|player| clip(player.clip()))
        .collect()
}

/// `animator`'s pose of `model` with `fist`, when there is one, laid over the hands' fingers:
/// [`lay_fists`] while the clips it plays run.
pub(crate) fn posed_nodes(
    model: &Model,
    animator: &Animator,
    fist: Option<&Fist>,
) -> Vec<Affine3A> {
    let mut nodes = animator.pose(model).nodes().to_vec();
    lay_fists_for(model, &mut nodes, fist, animator);
    nodes
}

/// [`lay_fists`] over `nodes`, the nodes of `model` as `animator` poses it, for the clips it plays.
/// Without a `fist` every node stays as it is.
pub(crate) fn lay_fists_for(
    model: &Model,
    nodes: &mut [Affine3A],
    fist: Option<&Fist>,
    animator: &Animator,
) {
    if let Some(fist) = fist {
        lay_fists(model, nodes, fist, &playing_clips(model, animator));
    }
}

/// Lays `fist` over `nodes`, the posed nodes of `model`, while the clips named in `playing` run:
/// both hands' finger bones take the fist pose unless one of those clips is on the trusted list.
/// A trusted clip leaves every node as it is; a hold point on a finger bone follows
/// it rigidly, and the hands' own points never move.
pub(crate) fn lay_fists(model: &Model, nodes: &mut [Affine3A], fist: &Fist, playing: &[&str]) {
    if playing
        .iter()
        .any(|clip| fist.trusted().iter().any(|trusted| trusted == clip))
    {
        return;
    }
    lay_over(model.nodes(), nodes, fist);
}

/// The fist laid over `posed`, the model-space transforms of `bones`, in any node order.
pub(super) fn lay_over(bones: &[ModelNode], posed: &mut [Affine3A], fist: &Fist) {
    // A loaded fist's axis is finite and not zero ([`Fist::load`]); the default only covers a
    // value built by hand.
    let axis = fist.axis();
    let order = parents_first(bones);
    let under = under_hands(bones, &order);
    for index in order {
        let Some(under) = under[index].filter(|under| under.moves) else {
            continue;
        };
        let bone = &bones[index];
        let parent = bone.parent.expect("a node under a hand has a parent");
        posed[index] = if under.finger {
            let curls = if under.thumb {
                fist.thumb_curl()
            } else {
                fist.curl()
            };
            let curl = curls[(under.depth - 1).min(curls.len() - 1)];
            let turn = Quat::from_axis_angle(axis, curl.to_radians());
            posed[parent] * bone.local * Affine3A::from_quat(turn)
        } else {
            posed[parent] * bone.local
        };
    }
}
