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
    /// Degrees each finger joint bends by, by depth along the chain: proximal, middle, distal.
    pub curl: [f32; 3],
    /// [`Self::curl`] for the thumb's chain.
    pub thumb_curl: [f32; 3],
    /// The bend axis in each finger bone's own frame.
    pub axis: Vec3,
    /// Clips whose own finger motion is kept, on both hands.
    pub trusted: Vec<String>,
    /// Whether the fist applies at all: true of every loaded fist, even one with no curl, false
    /// of [`Fist::off`].
    pub enabled: bool,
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
    axis: [f32; 3],
    trusted: Vec<String>,
}

/// The bend axis, or an error saying it is not a direction.
fn bend_axis<'de, D: Deserializer<'de>>(from: D) -> Result<[f32; 3], D::Error> {
    let axis = <[f32; 3]>::deserialize(from)?;
    if axis.iter().all(|c| c.is_finite()) && Vec3::from(axis).length() > 0.0 {
        Ok(axis)
    } else {
        Err(D::Error::custom("axis must be finite and not zero"))
    }
}

/// Three finite joint depths named `key`, or an error naming it.
fn three_depths<'de, D: Deserializer<'de>>(from: D, key: &str) -> Result<[f32; 3], D::Error> {
    let values = Vec::<f32>::deserialize(from)?;
    let depths = <[f32; 3]>::try_from(values.as_slice()).map_err(|_| {
        D::Error::custom(format!(
            "{key} needs 3 joint depths (proximal, middle, distal), has {}",
            values.len()
        ))
    })?;
    if depths.iter().all(|degrees| degrees.is_finite()) {
        Ok(depths)
    } else {
        Err(D::Error::custom(format!("{key} must be finite")))
    }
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
            enabled: false,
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
            enabled: true,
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

/// `animator`'s pose of `model` with `fist` laid over the hands' fingers: [`lay_fists`] while
/// the clips it plays run.
pub(crate) fn posed_nodes(model: &Model, animator: &Animator, fist: &Fist) -> Vec<Affine3A> {
    let mut nodes = animator.pose(model).nodes().to_vec();
    lay_fists_for(model, &mut nodes, fist, animator);
    nodes
}

/// [`lay_fists`] over `nodes`, the nodes of `model` as `animator` poses it, for the clips it plays.
pub(crate) fn lay_fists_for(
    model: &Model,
    nodes: &mut [Affine3A],
    fist: &Fist,
    animator: &Animator,
) {
    lay_fists(model, nodes, fist, &playing_clips(model, animator));
}

/// Lays `fist` over `nodes`, the posed nodes of `model`, while the clips named in `playing` run:
/// both hands' finger bones take the fist pose unless one of those clips is on the trusted list.
/// [`Fist::off`] and a trusted clip leave every node as it is; a hold point on a finger bone follows
/// it rigidly, and the hands' own points never move.
pub(crate) fn lay_fists(model: &Model, nodes: &mut [Affine3A], fist: &Fist, playing: &[&str]) {
    if !fist.enabled
        || playing
            .iter()
            .any(|clip| fist.trusted.iter().any(|trusted| trusted == clip))
    {
        return;
    }
    lay_over(model.nodes(), nodes, fist);
}

/// The fist laid over `posed`, the model-space transforms of `bones`, in any node order.
pub(super) fn lay_over(bones: &[ModelNode], posed: &mut [Affine3A], fist: &Fist) {
    // A loaded fist's axis is finite and not zero ([`Fist::load`]); the default only covers a
    // value built by hand.
    let axis = fist.axis.normalize_or(Vec3::X);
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
                fist.thumb_curl
            } else {
                fist.curl
            };
            let curl = curls[(under.depth - 1).min(curls.len() - 1)];
            let turn = Quat::from_axis_angle(axis, curl.to_radians());
            posed[parent] * bone.local * Affine3A::from_quat(turn)
        } else {
            posed[parent] * bone.local
        };
    }
}
