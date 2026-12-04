//! Looting: what the player looks at to use, the bodies enemies leave, and searching and opening
//! them.

#[cfg(test)]
mod body_tests;
#[cfg(test)]
mod control_tests;

use std::collections::BTreeMap;

use glam::Vec3;
use moho_level::anim::Animator;
use moho_physics::first_person_view;
use searchlight_rules::prelude::*;

use super::{Feedback, SearchlightSim};
use crate::input::{InventoryCommand, SearchlightCommand};
use crate::shot::{Strike, passes_within};
use crate::tag::SurfaceTag;

/// How far from the eye a control can be used, in metres.
pub const USE_REACH: f32 = 2.0;

/// Whether a body is being searched or its screen is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LootState {
    Idle,
    /// A search of `body` with `left` of its `total` ticks to go. `total` is the tuning the
    /// search began with, so a later change does not skew the share done.
    Searching {
        body: u16,
        left: u32,
        total: u32,
    },
    /// The screen shows `body`'s contents.
    Open {
        body: u16,
    },
}

/// How far a search has come: `elapsed` of its `total` ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchProgress {
    pub elapsed: u32,
    pub total: u32,
}

/// What a use press acts on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseTarget {
    /// The next-wave style control with this index.
    Control(u16),
    /// The dead enemy with this target number.
    Body(u16),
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
    /// Whether the player has finished searching it, which makes using it again instant.
    pub searched: bool,
}

impl SearchlightSim {
    /// Applies the inventory command, then advances the search or starts one on a use press.
    pub(super) fn step_looting(&mut self, command: &SearchlightCommand) {
        // Any inventory command ends a load first, since it can shift the indices the load holds.
        if command.inventory.is_some() {
            self.loading = None;
        }
        match command.inventory {
            Some(InventoryCommand::Close) => {
                if matches!(self.loot, LootState::Open { .. }) {
                    self.loot = LootState::Idle;
                }
            }
            Some(InventoryCommand::Move { from, to }) => self.move_item(from, to),
            Some(InventoryCommand::Wear { from }) => self.wear(from),
            Some(InventoryCommand::Load { magazine, from }) => {
                self.begin_load(magazine, from, self.load_time(command));
            }
            Some(InventoryCommand::HandReload { from }) => self.begin_hand_reload(from),
            Some(InventoryCommand::Equip { from }) => self.equip(from),
            None => self.step_loading(self.load_time(command)),
        }
        match self.loot {
            LootState::Searching { body, left, total } => {
                if self.body_in_view() != Some(body) {
                    self.loot = LootState::Idle;
                    self.outbox.push(Feedback::SearchCancelled);
                } else if left <= 1 {
                    self.open_body(body);
                } else {
                    self.loot = LootState::Searching {
                        body,
                        left: left - 1,
                        total,
                    };
                }
            }
            LootState::Idle | LootState::Open { .. } if command.use_pressed => {
                if let Some(UseTarget::Body(body)) = self.use_target() {
                    let searched = self.bodies.get(&body).is_some_and(|dead| dead.searched);
                    let ticks = self.config().search_ticks;
                    if searched || ticks == 0 {
                        self.open_body(body);
                    } else {
                        self.loot = LootState::Searching {
                            body,
                            left: ticks,
                            total: ticks,
                        };
                    }
                }
            }
            LootState::Idle | LootState::Open { .. } => {}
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

    /// Whether `point` lies within the search reach of `eye`.
    fn within_search_reach(&self, eye: Vec3, point: Vec3) -> bool {
        point.distance(eye) <= self.config().search_reach
    }

    /// The number of the body being looted, only while it lies within the search reach.
    pub(super) fn looted_in_reach(&self) -> Option<u16> {
        let eye = self.player_eye();
        self.looting().filter(|number| {
            self.bodies
                .get(number)
                .is_some_and(|dead| self.within_search_reach(eye, dead.point))
        })
    }

    /// Whether a body screen is open on a body that lies beyond the search reach.
    pub fn looted_out_of_reach(&self) -> bool {
        self.looting().is_some() && self.looted_in_reach().is_none()
    }

    /// The control the player is looking at within [`USE_REACH`], or `None` when none is, a wall
    /// or body is in front of it, or the player is dead.
    pub fn control_in_reach(&self) -> Option<u16> {
        self.sight().control
    }

    /// What a use press would act on: the control in reach, which has priority, else the body in
    /// view.
    pub fn use_target(&self) -> Option<UseTarget> {
        let sight = self.sight();
        sight
            .control
            .map(UseTarget::Control)
            .or(sight.body.map(UseTarget::Body))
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
        let end = eye + forward * reach;
        let body = self
            .bodies
            .iter()
            .filter(|(_, dead)| {
                self.within_search_reach(eye, dead.point)
                    && passes_within(eye, end, dead.point, radius)
            })
            .map(|(&number, dead)| (number, (dead.point - eye).dot(forward).max(0.0)))
            .filter(|&(_, along)| strike.is_none_or(|strike| strike.distance >= along - radius))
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

    /// The number of the body being searched, if a search is under way.
    pub fn searching(&self) -> Option<u16> {
        match self.loot {
            LootState::Searching { body, .. } => Some(body),
            LootState::Idle | LootState::Open { .. } => None,
        }
    }

    /// How far the search under way has come, if one is.
    pub fn search_progress(&self) -> Option<SearchProgress> {
        match self.loot {
            LootState::Searching { left, total, .. } => Some(SearchProgress {
                elapsed: total.saturating_sub(left),
                total,
            }),
            LootState::Idle | LootState::Open { .. } => None,
        }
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
            LootState::Idle | LootState::Searching { .. } => None,
        }
    }
}
