//! Looting and using: the control or body the player looks at, opening a body on a press and
//! the screen that shows its remains.

use std::collections::BTreeMap;

use glam::Vec3;
use moho_level::anim::Animator;
use moho_physics::first_person_view;
use searchlight_rules::prelude::*;

use super::{Feedback, SearchlightSim};
use crate::input::{InventoryCommand, SearchlightCommand};
use crate::shot::Strike;
use crate::tag::SurfaceTag;

mod body_shape;

use body_shape::{Segment, body_segments};

#[cfg(test)]
mod search_area_tests;

/// How far from the eye a control can be used, in metres.
pub const USE_REACH: f32 = 2.0;

/// Whether a body's screen is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LootState {
    Idle,
    /// The screen shows `body`'s contents.
    Open {
        body: u16,
    },
}

/// What a use press acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseTarget {
    /// The next-wave style control with this index.
    Control(u16),
    /// The dead enemy with this target number.
    Body(u16),
    /// The ladder with this index.
    Ladder(u16),
}

/// What the player looks at within reach of using it.
#[derive(Default)]
struct Sight {
    control: Option<u16>,
    body: Option<u16>,
}

/// A dead enemy's remains lying where it fell, until the run restarts.
#[derive(Clone, Debug, PartialEq)]
pub struct DeadBody {
    /// The floor point the enemy died at.
    pub point: Vec3,
    /// The way the enemy faced when it died, in radians.
    pub yaw: f32,
    /// The body playing `death` once and then holding its last pose; `None` for a sim with no
    /// enemy body.
    pub animator: Option<Animator>,
    /// What it carried and wore, less what the player has taken.
    pub remains: Remains,
    /// The enemy's grade, or `None` for a target that had none.
    pub grade: Option<Grade>,
    /// Whether the player has opened it.
    pub searched: bool,
}

impl SearchlightSim {
    /// Applies the inventory command, then opens the body in view on a use press.
    pub(super) fn step_looting(&mut self, command: &SearchlightCommand) {
        match command.inventory {
            Some(InventoryCommand::Close) => {
                self.stop_loading();
                if matches!(self.loot, LootState::Open { .. }) {
                    self.loot = LootState::Idle;
                }
            }
            Some(InventoryCommand::Move { from, to }) => self.move_item(from, to),
            Some(InventoryCommand::Wear { from }) => self.wear(from),
            Some(InventoryCommand::Load { magazine, from }) => {
                self.begin_load(magazine, from, self.load_time(command));
            }
            Some(InventoryCommand::HandReload { from }) => {
                self.stop_loading();
                self.begin_hand_reload(from);
            }
            Some(InventoryCommand::Equip { from }) => self.equip(from),
            None => self.step_loading(self.load_time(command)),
        }
        if command.use_pressed {
            match self.use_target() {
                Some(UseTarget::Body(body)) => self.open_body(body),
                Some(UseTarget::Ladder(ladder)) => self.get_on_ladder(ladder),
                Some(UseTarget::Control(_)) | None => {}
            }
        }
        if !matches!(self.loot, LootState::Idle) {
            self.stop_loading();
        }
    }

    /// Marks `body` searched and opens its screen.
    fn open_body(&mut self, body: u16) {
        if let Some(dead) = self.bodies.get_mut(&body) {
            dead.searched = true;
        }
        self.loot = LootState::Open { body };
        self.outbox.push(Feedback::SearchOpened { body });
    }

    /// The lines `dead` lies along now.
    fn segments_of(&self, dead: &DeadBody) -> Vec<Segment> {
        body_segments(dead, self.origin.0.enemy_model.as_deref())
    }

    /// Whether the nearest of `lines` lies within the search reach of `eye`.
    fn within_search_reach(&self, eye: Vec3, lines: &[Segment]) -> bool {
        let eye = Segment { from: eye, to: eye };
        lines
            .iter()
            .any(|&line| eye.closest_to(line).1 <= self.config().search_reach)
    }

    /// The number of the body being looted, only while it lies within the search reach.
    pub(super) fn looted_in_reach(&self) -> Option<u16> {
        let eye = self.player_eye();
        self.looting().filter(|number| {
            self.bodies
                .get(number)
                .is_some_and(|dead| self.within_search_reach(eye, &self.segments_of(dead)))
        })
    }

    /// Whether a body screen is open on a body that lies beyond the search reach.
    pub fn looted_out_of_reach(&self) -> bool {
        self.looting().is_some() && self.looted_in_reach().is_none()
    }

    /// The control the player is looking at within [`USE_REACH`], or `None` when none is, a wall
    /// or body is in front of it, or the player is dead.
    pub fn control_in_reach(&self) -> Option<u16> {
        if self.ladder.is_some() {
            return None;
        }
        self.sight().control
    }

    /// What a use press would act on: the control in reach, which has priority, then the body in
    /// view, then the ladder in reach. Nothing while on a ladder.
    pub fn use_target(&self) -> Option<UseTarget> {
        if self.ladder.is_some() {
            return None;
        }
        let sight = self.sight();
        sight
            .control
            .map(UseTarget::Control)
            .or(sight.body.map(UseTarget::Body))
            .or_else(|| self.ladder_in_reach().map(UseTarget::Ladder))
    }

    /// The control and the body the player looks at, from one ray as long as either's reach.
    fn sight(&self) -> Sight {
        let (reach, radius) = (self.config().search_reach, self.config().body_radius);
        let Some((eye, forward, strike)) = self.use_ray(USE_REACH.max(reach)) else {
            return Sight::default();
        };
        let control = strike
            .filter(|strike| strike.distance <= USE_REACH)
            .and_then(|strike| match strike.tag {
                SurfaceTag::Control(index) => Some(index),
                _ => None,
            });
        let seen = strike.map_or(reach, |strike| strike.distance.min(reach));
        let look = Segment {
            from: eye,
            to: eye + forward * seen,
        };
        let body = self
            .bodies
            .iter()
            .filter_map(|(&number, dead)| {
                let lines = self.segments_of(dead);
                if !self.within_search_reach(eye, &lines) {
                    return None;
                }
                lines
                    .into_iter()
                    .map(|line| look.closest_to(line))
                    .filter(|&(_, gap)| gap <= radius)
                    .map(|(along, _)| along * seen)
                    .min_by(f32::total_cmp)
                    .map(|along| (number, along))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(number, _)| number);
        Sight { control, body }
    }

    /// Where the player looks from and along, and what the world strikes within `range` of it
    /// on that line; `None` while the player is dead.
    pub(super) fn use_ray(&self, range: f32) -> Option<(Vec3, Vec3, Option<Strike>)> {
        if self.player_body.is_dead() {
            return None;
        }
        let state = self.player();
        let forward = first_person_view(&state, &state, 1.0, (0.0, 0.0)).forward;
        let eye = self.leaned_eye(&state);
        let strike = self.shot_along(eye, forward, range);
        Some((eye, forward, strike))
    }

    /// The body the player is looking at within the search reach, or `None` when none is, a
    /// wall or control is nearer, or the player is dead.
    pub fn body_in_view(&self) -> Option<u16> {
        self.sight().body
    }

    /// The bodies enemies left, by target number.
    pub fn bodies(&self) -> &BTreeMap<u16, DeadBody> {
        &self.bodies
    }

    /// What the body whose screen is open holds, if any.
    pub fn looted_remains(&self) -> Option<&Remains> {
        self.looting()
            .and_then(|number| self.bodies.get(&number))
            .map(|dead| &dead.remains)
    }

    /// The grade of the enemy whose body is open; `None` when no body is open or the body was
    /// not an enemy's.
    pub fn looted_grade(&self) -> Option<Grade> {
        self.looting()
            .and_then(|number| self.bodies.get(&number))
            .and_then(|dead| dead.grade)
    }

    /// What the open body's remains weigh, in kilograms, summed as the player's load is; `None`
    /// when no body is open.
    ///
    /// # Panics
    /// If the remains hold an item the carry config has no definition of.
    pub fn looted_weight(&self) -> Option<f32> {
        let carry = &self.config().carry;
        self.looted_remains().map(|remains| {
            weigh(remains_items(remains, &carry.weapon), |id| {
                carry.items.get(id)
            })
            .expect("every item the body holds is defined in the carry config")
        })
    }

    /// The number of the body whose screen is open, if any.
    pub fn looting(&self) -> Option<u16> {
        match self.loot {
            LootState::Open { body } => Some(body),
            LootState::Idle => None,
        }
    }
}
