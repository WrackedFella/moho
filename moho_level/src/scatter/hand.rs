//! Hand-placed and hand-cleared scatter: marker nodes in the level that add one gameplay piece
//! or keep generated pieces out of a box.
//!
//! A **place** marker has the extra `moho_scatter` (a rule id) and optionally `moho_piece` (an
//! index into the rule's pieces, default 0). A **clear** marker has `moho_scatter_clear` set
//! to `true`; its unit box, scaled and placed by the node's transform, is a keep-out volume for
//! generated pieces. Clears never remove hand pieces.

use std::f32::consts::TAU;

use glam::{Mat3, Mat4, Quat, Vec3};
use thiserror::Error;

use super::bake::{BakedPiece, gameplay_rules};
use super::{CellCoord, MAX_COORDINATE, ScatterRule, cell_index};
use crate::LevelMarker;

const PLACE_KEY: &str = "moho_scatter";
const PIECE_KEY: &str = "moho_piece";
const CLEAR_KEY: &str = "moho_scatter_clear";

/// Why a marker was refused.
#[derive(Debug, Error, PartialEq, Eq)]
#[non_exhaustive]
pub enum HandMarkerReason {
    #[error("rule {0:?} does not exist")]
    UnknownRule(String),
    #[error("rule {0:?} is cosmetic; only solid, soft and loose rules can be placed by hand")]
    CosmeticRule(String),
    #[error("rule {0:?} is past the 65536 gameplay rules a bake can number")]
    RuleIndexOverflow(String),
    #[error("moho_piece {0:?} is not a whole number of at most 65535")]
    BadPieceIndex(String),
    #[error("moho_piece {index} is past the {count} pieces of rule {rule:?}")]
    PieceOutOfRange {
        rule: String,
        index: u16,
        count: usize,
    },
    #[error("moho_scatter_clear must be true, found {0:?}")]
    BadClear(String),
    #[error("it has both moho_scatter and moho_scatter_clear")]
    PlacesAndClears,
    #[error("its scale must be finite and above zero, with a finite rotation and position")]
    BadScale,
    #[error(
        "it lies outside the scatter range of -{limit} m up to {limit} m on X and Z",
        limit = MAX_COORDINATE
    )]
    OutOfBounds,
}

/// A marker that cannot be read as a place or clear marker.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("marker \"{marker}\": {reason}")]
#[non_exhaustive]
pub struct HandMarkerError {
    /// The marker's node name.
    pub marker: String,
    pub reason: HandMarkerReason,
}

/// The place and clear markers of a level.
#[derive(Debug, Clone, PartialEq)]
pub struct HandMarkers {
    pieces: Vec<BakedPiece>,
    /// World-to-box transforms: a point is cleared when one maps it into `[-0.5, 0.5]^3`.
    clears: Vec<Mat4>,
}

impl HandMarkers {
    /// Reads the place and clear markers of `markers`; others are ignored. A piece's rule index
    /// is the rule's position among the gameplay rules of `rules` in id order, as in the bake.
    ///
    /// # Errors
    /// [`HandMarkerError`] naming the first marker that is malformed or names a missing,
    /// cosmetic or too-small rule.
    pub fn from_markers(
        markers: &[LevelMarker],
        rules: &[(&str, &ScatterRule)],
    ) -> Result<Self, HandMarkerError> {
        let gameplay = gameplay_rules(rules);
        let mut hand = Self {
            pieces: Vec::new(),
            clears: Vec::new(),
        };
        for marker in markers {
            let fail = |reason| HandMarkerError {
                marker: marker.name.clone(),
                reason,
            };
            let place = marker.properties.get(PLACE_KEY);
            let clear = marker.properties.get(CLEAR_KEY);
            match (place, clear) {
                (Some(_), Some(_)) => return Err(fail(HandMarkerReason::PlacesAndClears)),
                (Some(rule), None) => {
                    hand.pieces
                        .push(place_piece(marker, rule, rules, &gameplay).map_err(fail)?);
                }
                (None, Some(value)) => {
                    if value != "true" {
                        return Err(fail(HandMarkerReason::BadClear(value.clone())));
                    }
                    hand.clears.push(world_to_box(marker.world).map_err(fail)?);
                }
                (None, None) => {}
            }
        }
        Ok(hand)
    }

    /// Whether `point` lies in a clear box; the box's faces count as inside.
    #[must_use]
    pub fn is_cleared(&self, point: Vec3) -> bool {
        self.clears.iter().any(|to_box| {
            let local = to_box.transform_point3(point);
            local.abs().max_element() <= 0.5
        })
    }

    /// The hand pieces, in marker order.
    #[must_use]
    pub fn pieces(&self) -> &[BakedPiece] {
        &self.pieces
    }
}

/// The least volume a clear box may have, as a fraction of an unslanted box with the same
/// edges. Rounding leaves a box that a parent flattened slightly above zero.
const MIN_BOX_FILL: f32 = 1e-6;

/// The inverse of a clear box's transform. Refuses a box that is flat or not finite, judging
/// `world` itself: the marker's split-up scale hides a parent that flattens a turned box.
fn world_to_box(world: Mat4) -> Result<Mat4, HandMarkerReason> {
    let edges = Mat3::from_mat4(world);
    let unslanted = edges.x_axis.length() * edges.y_axis.length() * edges.z_axis.length();
    if world.is_finite() && edges.determinant().abs() > MIN_BOX_FILL * unslanted {
        Ok(world.inverse())
    } else {
        Err(HandMarkerReason::BadScale)
    }
}

/// Refuses a place marker whose largest `scale` is not above zero, or whose position, rotation
/// or scale is not finite.
fn check_scale(marker: &LevelMarker, scale: f32) -> Result<(), HandMarkerReason> {
    let finite =
        marker.position.is_finite() && marker.rotation.is_finite() && marker.scale.is_finite();
    if scale > 0.0 && finite {
        Ok(())
    } else {
        Err(HandMarkerReason::BadScale)
    }
}

fn place_piece(
    marker: &LevelMarker,
    rule_id: &str,
    rules: &[(&str, &ScatterRule)],
    gameplay: &[(&str, &ScatterRule)],
) -> Result<BakedPiece, HandMarkerReason> {
    let Ok(rule_index) = gameplay.binary_search_by(|(id, _)| id.cmp(&rule_id)) else {
        return Err(if rules.iter().any(|(id, _)| *id == rule_id) {
            HandMarkerReason::CosmeticRule(rule_id.to_owned())
        } else {
            HandMarkerReason::UnknownRule(rule_id.to_owned())
        });
    };
    let rule_number = u16::try_from(rule_index)
        .map_err(|_| HandMarkerReason::RuleIndexOverflow(rule_id.to_owned()))?;
    let rule = gameplay[rule_index].1;
    let piece = match marker.properties.get(PIECE_KEY) {
        None => 0,
        Some(text) => {
            let bad = || HandMarkerReason::BadPieceIndex(text.clone());
            if !text.bytes().all(|b| b.is_ascii_digit()) {
                return Err(bad());
            }
            text.parse::<u16>().map_err(|_| bad())?
        }
    };
    if usize::from(piece) >= rule.pieces().len() {
        return Err(HandMarkerReason::PieceOutOfRange {
            rule: rule_id.to_owned(),
            index: piece,
            count: rule.pieces().len(),
        });
    }
    let scale = marker.scale.max_element();
    check_scale(marker, scale)?;
    let within = |value: f32| (-MAX_COORDINATE..MAX_COORDINATE).contains(&value);
    if !(within(marker.position.x) && within(marker.position.z)) {
        return Err(HandMarkerReason::OutOfBounds);
    }
    let yaw = upright_heading(marker.rotation);
    Ok(BakedPiece {
        rule: rule_number,
        piece,
        cell: CellCoord {
            x: cell_index(marker.position.x),
            z: cell_index(marker.position.z),
        },
        position: marker.position,
        yaw,
        scale,
    })
}

/// Squared length of the quaternion's (y, w) part below which the marker is
/// within about 0.1° of upside down and has no heading.
const UPSIDE_DOWN_EPSILON: f32 = 1e-6;

/// The heading left after the rotation is stood upright by the shortest turn:
/// the twist about +Y, in `[0, TAU)`. A marker flipped upside down has none
/// and gets 0.
fn upright_heading(rotation: Quat) -> f32 {
    let q = rotation.normalize();
    if q.y * q.y + q.w * q.w <= UPSIDE_DOWN_EPSILON {
        return 0.0;
    }
    let yaw = (2.0 * q.y.atan2(q.w)).rem_euclid(TAU);
    if yaw >= TAU { 0.0 } else { yaw }
}
