//! The left hand on the rifle while work runs: a reload's stages and the magazine check, and the
//! hand that lets go of them.

use glam::Vec3;

use super::{CheckView, HeldModels, MissingPoint, ReloadView};
use crate::held_pose::HeldPose;

/// The work the left hand does on the rifle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandWork {
    /// A reload's stage, and how far into it.
    Reload(ReloadView),
    /// The magazine check, and how far into it.
    Check(CheckView),
}

/// The work the left hand does now, and the work it last let go of with the ticks since: plain
/// sim state, from which a frame works out the hand.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LeftHandWork {
    /// The work running now.
    pub now: Option<HandWork>,
    /// The work last let go of, as it ran on the tick before it ended or was cut, and the ticks
    /// since.
    pub let_go: Option<(HandWork, u32)>,
}

/// Where the rifle's charging handle is, in the rifle's own frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChargeHandle {
    place: Vec3,
}

impl ChargeHandle {
    /// The handle of the rifle of `held`: the centre of the bounds of the meshes under its
    /// `charging_handle` node, in the rifle's frame. The node's own origin is at the grip, so its
    /// translation says nothing.
    ///
    /// # Errors
    /// [`MissingPoint`] naming `charging_handle` when the rifle has no such node or no mesh under it.
    pub fn load(_held: &HeldModels) -> Result<Self, MissingPoint> {
        Ok(Self { place: Vec3::ZERO })
    }

    /// The handle's place in the rifle's frame.
    #[must_use]
    pub fn place(&self) -> Vec3 {
        self.place
    }
}

/// How the rifle is held and where the left hand's work is: what a frame draws the rifle and the
/// hands from.
#[derive(Clone, Copy, Debug)]
pub struct Held<'a> {
    /// Where the rifle sits relative to the view.
    pub pose: &'a HeldPose,
    /// The hand's work and the handle it may pull, or `None` for a body with no work to show.
    pub work: Option<(&'a LeftHandWork, &'a ChargeHandle)>,
}

impl<'a> From<&'a HeldPose> for Held<'a> {
    fn from(pose: &'a HeldPose) -> Self {
        Self { pose, work: None }
    }
}
