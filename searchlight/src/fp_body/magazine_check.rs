//! The magazine check as a frame draws it: the marks of `rifle_check` and where the magazine is
//! drawn while it runs.

use glam::Affine3A;

use super::{FramePose, GrabOffset, HeldModels, MissingPoint, place_magazine};

/// The `draw` mark of `rifle_check`: the fraction of the clip at which the off hand takes the
/// magazine from the well.
const CHECK_DRAW: f32 = 0.20;

/// The `reseat` mark of `rifle_check`: the fraction of the clip at which the magazine is back in
/// the well.
const CHECK_RESEAT: f32 = 0.80;

/// The marks of the `rifle_check` clip, as fractions of it: the off hand draws the magazine from
/// the well at `draw` and puts it back at `reseat`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CheckMarks {
    /// The fraction at which the magazine leaves the well for the off hand.
    pub draw: f32,
    /// The fraction at which the magazine is back in the well.
    pub reseat: f32,
}

/// The marks of the check clip, part of the asset contract with the art.
#[must_use]
pub fn check_marks() -> CheckMarks {
    CheckMarks {
        draw: CHECK_DRAW,
        reseat: CHECK_RESEAT,
    }
}

/// The magazine check as a frame draws it: how far into the clip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckView {
    /// The ticks the check has run.
    pub elapsed: u32,
    /// The ticks the check takes.
    pub ticks: u32,
}

impl GrabOffset {
    /// The offset the body's `rifle_check` has at its `draw` mark, as [`Self::load`] takes the
    /// remove clip's at its `grab` mark.
    ///
    /// # Errors
    /// [`MissingPoint`] naming the point a model lacks.
    ///
    /// # Panics
    /// When the body lacks `rifle_check`; [`crate::body::check`] refuses such a body.
    pub fn load_check(held: &HeldModels) -> Result<Self, MissingPoint> {
        Self::at_mark(held, crate::body::CHECK_CLIP, CHECK_DRAW)
    }
}

/// Where the magazine is drawn in `pose` during a check, or `None` when none is: in the well
/// until the clip's `draw` mark, in the off hand at `grab` from the hand until its `reseat`
/// mark, in the well after, and in the well when no check runs and the rifle holds one.
///
/// # Errors
/// [`MissingPoint`] naming the point a model lacks.
pub fn check_magazine_place(
    held: &HeldModels,
    grab: &GrabOffset,
    pose: &FramePose,
    check: Option<CheckView>,
    rifle_holds_magazine: bool,
    rifle_root: Affine3A,
) -> Result<Option<Affine3A>, MissingPoint> {
    let hand_has_it = check.is_some_and(|view| {
        let elapsed = view.elapsed as f32;
        let ticks = view.ticks as f32;
        elapsed >= CHECK_DRAW * ticks && elapsed < CHECK_RESEAT * ticks
    });
    place_magazine(
        held,
        grab,
        pose,
        hand_has_it,
        (rifle_holds_magazine, rifle_root),
    )
}
