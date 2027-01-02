use super::loose::{blocking_push, clamp_to_budget, is_loose, is_shoved_aside, shove_aside, LOOSE};
use super::query::{encode_tag, HitTag};
use super::slide::{shape_of, WorldQueries};
use super::PhysicsWorld;
use crate::movement::{
    self, Anchor, CharacterBody, CharacterCommand, CharacterEffect, CharacterQueries, HullPose,
    Impact, MoveSettings, Push, Stance, Tuning,
};
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    Collider, ColliderBuilder, ColliderHandle, Group, InteractionGroups, InteractionTestMode, Pose,
    QueryFilter, QueryPipeline, RigidBodyBuilder, RigidBodyHandle, SharedShape,
};
use serde::{Deserialize, Serialize};

/// Collision filter of a character's capsule and of its movement queries: it meets every
/// collider except loose objects, which it neither blocks on nor pushes.
const CHARACTER_GROUPS: InteractionGroups = InteractionGroups::new(
    Group::ALL,
    Group::ALL.difference(LOOSE),
    InteractionTestMode::And,
);

/// Query filter of a walker with push settings: it meets every collider, loose objects too; a
/// predicate then hides the loose ones it only shoves aside (ADR-0022).
const PUSHER_GROUPS: InteractionGroups =
    InteractionGroups::new(Group::ALL, Group::ALL, InteractionTestMode::And);

/// Opaque identity of one character in a [`PhysicsWorld`].
///
/// Only meaningful to the world that issued it: another world may resolve it to
/// one of its own characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CharacterHandle(pub(super) RigidBodyHandle);

/// Snapshot of one character's simulation state.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterState {
    /// Capsule centre, world space.
    pub position: Vec3,
    /// Velocity in m/s; along the ground while grounded.
    pub velocity: Vec3,
    /// Facing in radians; 0 faces +Z.
    pub yaw: f32,
    /// Look angle in radians, positive up, within `PITCH_LIMIT`.
    pub pitch: f32,
    /// Standing on walkable ground after the last tick.
    pub grounded: bool,
    /// The last tick's command had jump down; a held jump needs a release before the next
    /// take-off unless the settings allow autohop.
    pub jump_held: bool,
    /// The eye's offset from `position`, set by the step every tick.
    pub eye: Vec3,
    /// The stance whose hull is in use; the target of the leg in progress.
    pub stance: Stance,
    /// The stance the leg in progress started from.
    pub from: Stance,
    /// Ticks into the leg, clamped at `crouch_ticks`.
    pub progress: u16,
    /// The end of the hull the leg in progress keeps still.
    pub anchor: Anchor,
    /// The lean reached, -1 (left) to 1 (right), before the wall clamp.
    pub lean: f32,
    /// The view roll after the wall clamp, radians, positive to the right.
    pub roll: f32,
}

/// One character's simulation state as plain data, for a line's save (ADR-0040 rule 4).
/// Holds no engine handle: the line keys it by its own id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterRecord {
    pub state: CharacterState,
    /// Effects queued for the next step, in queue order.
    pub effects: Vec<CharacterEffect>,
}

/// A character's starting state and shape: where it stands, which way it faces, its hull.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct CharacterSpawn {
    /// Capsule centre, world space.
    pub position: Vec3,
    /// Facing in radians; 0 faces +Z.
    pub yaw: f32,
    /// Look angle in radians, positive up.
    pub pitch: f32,
    /// Hull and eye height.
    pub body: CharacterBody,
}

impl CharacterState {
    /// The eye's position in world space.
    pub fn eye_position(&self) -> Vec3 {
        self.position + self.eye
    }
}

impl From<Vec3> for CharacterSpawn {
    fn from(position: Vec3) -> Self {
        Self {
            position,
            yaw: 0.0,
            pitch: 0.0,
            body: CharacterBody::default(),
        }
    }
}

/// A box in the character's body frame, rotated by its facing about +Y, offset from the
/// capsule centre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitVolume {
    /// Box centre relative to the capsule centre, in the body frame.
    pub offset: Vec3,
    /// Rotation in the body frame, applied before `offset`.
    pub rotation: Quat,
    /// Box half-sizes along the body frame's axes.
    pub half_extents: Vec3,
    /// Tag reported when a ray hits this volume.
    pub tag: HitTag,
}

/// The handle names a character that was removed.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("unknown character")]
pub struct UnknownCharacter;

/// Per-character state; the capsule's body handle is the map key.
pub(super) struct Character {
    collider: ColliderHandle,
    body: CharacterBody,
    /// Hit volume colliders, in the order the game last set them.
    volumes: Vec<ColliderHandle>,
    velocity: Vec3,
    yaw: f32,
    pitch: f32,
    grounded: bool,
    jump_held: bool,
    /// The eye's offset from the body, as the last step or the spawn set it.
    eye: Vec3,
    stance: Stance,
    from: Stance,
    progress: u16,
    anchor: Anchor,
    lean: f32,
    roll: f32,
    /// Changes from outside the step, applied in order by the next `move_character`.
    effects: Vec<CharacterEffect>,
}

impl Character {
    /// This character's state with the body at `position`.
    fn state(&self, position: Vec3) -> CharacterState {
        CharacterState {
            position,
            velocity: self.velocity,
            yaw: self.yaw,
            pitch: self.pitch,
            grounded: self.grounded,
            jump_held: self.jump_held,
            eye: self.eye,
            stance: self.stance,
            from: self.from,
            progress: self.progress,
            anchor: self.anchor,
            lean: self.lean,
            roll: self.roll,
        }
    }

    /// Keep everything of `state` except the position, which lives on the body.
    fn store(&mut self, state: &CharacterState) {
        self.velocity = state.velocity;
        self.yaw = state.yaw;
        self.pitch = state.pitch;
        self.grounded = state.grounded;
        self.jump_held = state.jump_held;
        self.eye = state.eye;
        self.stance = state.stance;
        self.from = state.from;
        self.progress = state.progress;
        self.anchor = state.anchor;
        self.lean = state.lean;
        self.roll = state.roll;
    }
}

impl PhysicsWorld {
    /// Move the character's body to `position`, facing `yaw`, as both the next and the current
    /// pose so the value is available immediately.
    fn place_body(&mut self, handle: CharacterHandle, position: Vec3, yaw: f32) {
        let body = &mut self.rigid_body_set[handle.0];
        let pose = Pose::from_parts(position, Quat::from_rotation_y(yaw));
        body.set_next_kinematic_position(pose);
        body.set_position(pose, false);
    }

    /// Add a kinematic character to the world, with the hull `spawn.body` describes.
    ///
    /// # Panics
    /// On an impossible hull ([`CharacterBody::validate`]).
    pub fn add_character(&mut self, spawn: impl Into<CharacterSpawn>) -> CharacterHandle {
        let spawn = spawn.into();
        spawn.body.validate();
        let position = spawn.position;
        let (body_handle, collider) =
            self.insert_character_body(position, spawn.yaw, &spawn.body, Stance::Stand);

        let handle = CharacterHandle(body_handle);
        self.characters.insert(
            handle,
            Character {
                collider,
                body: spawn.body,
                volumes: Vec::new(),
                velocity: Vec3::ZERO,
                yaw: spawn.yaw,
                pitch: spawn
                    .pitch
                    .clamp(-movement::PITCH_LIMIT, movement::PITCH_LIMIT),
                grounded: false,
                jump_held: false,
                eye: spawn.body.standing.eye_offset(),
                stance: Stance::Stand,
                from: Stance::Stand,
                progress: 0,
                anchor: Anchor::Feet,
                lean: 0.0,
                roll: 0.0,
                effects: Vec::new(),
            },
        );

        tracing::info!(pos = ?position, "Character controller spawned");
        handle
    }

    /// Replace all of the character's hit volumes with `volumes`.
    ///
    /// Rays cast after the call see the new volumes, poses, shapes and tags together, even
    /// before the next step. They follow the body, never block movement or props, and are
    /// removed with the character. An unchanged count updates the colliders in place, a
    /// changed count rebuilds them; either way the poses are placed at the body's pose as it
    /// stands now.
    ///
    /// # Errors
    /// [`UnknownCharacter`] if `handle` was removed.
    pub fn set_hit_volumes(
        &mut self,
        handle: CharacterHandle,
        volumes: &[HitVolume],
    ) -> Result<(), UnknownCharacter> {
        let character = self.characters.get_mut(&handle).ok_or(UnknownCharacter)?;

        if character.volumes.len() != volumes.len() {
            for stale in character.volumes.drain(..) {
                self.collider_set.remove(
                    stale,
                    &mut self.island_manager,
                    &mut self.rigid_body_set,
                    &mut self.soft_body_set,
                    true,
                );
            }
            for _ in volumes {
                let collider = ColliderBuilder::cuboid(1.0, 1.0, 1.0)
                    .sensor(true)
                    .collision_groups(InteractionGroups::none())
                    .build();
                let inserted = self.collider_set.insert_with_parent(
                    collider,
                    handle.0,
                    &mut self.rigid_body_set,
                );
                character.volumes.push(inserted);
            }
        }

        let body = *self.rigid_body_set[handle.0].position();
        for (&collider, volume) in character.volumes.iter().zip(volumes) {
            let beside_body = Pose::from_parts(volume.offset, volume.rotation);
            let collider = &mut self.collider_set[collider];
            collider.set_position_wrt_parent(beside_body);
            // The world pose is what rays read; left alone it would follow only at the next
            // step, leaving the new shape at the old place.
            collider.set_position(body * beside_body);
            collider.set_shape(SharedShape::cuboid(
                volume.half_extents.x,
                volume.half_extents.y,
                volume.half_extents.z,
            ));
            collider.user_data = encode_tag(volume.tag);
        }
        self.index_for_queries();
        Ok(())
    }

    /// Remove the character's body and capsule.
    ///
    /// # Errors
    /// [`UnknownCharacter`] if `handle` was already removed.
    pub fn remove_character(&mut self, handle: CharacterHandle) -> Result<(), UnknownCharacter> {
        self.characters.remove(&handle).ok_or(UnknownCharacter)?;
        self.remove_body(handle.0);
        Ok(())
    }

    /// Run one tick of movement for the character and return the impacts it took.
    ///
    /// Sensors, hit volumes among them, never block the slide.
    ///
    /// With [`MoveSettings::push`] set, loose objects heavier than its shove mass block the
    /// slide, and the push impulses (blocking and shove-aside) are applied after the step
    /// returns, so the walker never moves a body inside the step (ADR-0022). Without it,
    /// walkers ignore loose objects.
    ///
    /// # Errors
    /// [`UnknownCharacter`] if `handle` was removed.
    pub fn move_character(
        &mut self,
        handle: CharacterHandle,
        command: &CharacterCommand,
        settings: &MoveSettings,
        dt: f32,
    ) -> Result<Vec<Impact>, UnknownCharacter> {
        let character = self.characters.get_mut(&handle).ok_or(UnknownCharacter)?;
        let collider_handle = character.collider;
        let effects = std::mem::take(&mut character.effects);
        let body = character.body;
        let pose = *self.rigid_body_set[handle.0].position();
        let mut state = character.state(pose.translation);
        let stance = state.stance;

        let impacts = self.with_blocking_queries(handle, settings, |queries| {
            let world = WorldQueries {
                queries,
                dt,
                own_pose: body.pose(stance),
                own_shape: self.collider_set[collider_handle].shape(),
            };
            movement::step(
                &mut state,
                command,
                &effects,
                &Tuning {
                    body,
                    settings: *settings,
                    gravity: settings.gravity.unwrap_or(self.gravity()),
                },
                dt,
                &world,
            )
        });

        self.characters
            .get_mut(&handle)
            .expect("the handle was found at the start of this call")
            .store(&state);
        if state.stance != stance {
            self.collider_set[collider_handle].set_shape(shape_of(body.pose(state.stance)));
        }
        self.place_body(handle, state.position, state.yaw);
        if let Some(push) = settings.push {
            self.walker_pushes(collider_handle, &push, dt, &impacts, &state);
        }
        Ok(impacts)
    }

    /// Hand loose objects the walker's push, after the step has moved it (ADR-0022): each
    /// impact on a loose collider gets a [`blocking_push`] along its normal, no object taking
    /// more than `max_force × dt` in all, then every light object overlapping the hull at its
    /// new pose is [shoved aside](shove_aside). Impulses go in impact order, then ascending
    /// collider handle, so the same call sequence pushes the same way.
    fn walker_pushes(
        &mut self,
        hull: ColliderHandle,
        push: &Push,
        dt: f32,
        impacts: &[Impact],
        state: &CharacterState,
    ) {
        let mut given: Vec<(ColliderHandle, f32)> = Vec::new();
        for impact in impacts {
            let collider = impact.collider.0;
            if !is_loose(&self.collider_set[collider]) {
                continue;
            }
            let toward = -impact.normal;
            let body = self.loose_contact(collider);
            let impulse =
                blocking_push(push, dt, body.mass, impact.speed, body.velocity.dot(toward));
            let index = given
                .iter()
                .position(|&(c, _)| c == collider)
                .unwrap_or_else(|| {
                    given.push((collider, 0.0));
                    given.len() - 1
                });
            let impulse = clamp_to_budget(push, dt, given[index].1, impulse);
            given[index].1 += impulse;
            self.impulse_loose(collider, toward * impulse);
        }

        let hull = &self.collider_set[hull];
        let pose = Pose::from_parts(state.position, Quat::from_rotation_y(state.yaw));
        let light = |_: ColliderHandle, collider: &Collider| is_shoved_aside(collider, push);
        let filter = QueryFilter::default()
            .groups(PUSHER_GROUPS)
            .exclude_sensors()
            .predicate(&light);
        let queries = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.rigid_body_set,
            &self.collider_set,
            filter,
        );
        let mut overlapping: Vec<ColliderHandle> = queries
            .intersect_shape(pose, hull.shape())
            .map(|(collider, _)| collider)
            .collect();
        overlapping.sort_by_key(|collider| collider.into_raw_parts());
        for collider in overlapping {
            let body = self.loose_contact(collider);
            let impulse = shove_aside(
                push,
                dt,
                body.mass,
                body.velocity,
                body.position - state.position,
                state.velocity,
            );
            self.impulse_loose(collider, impulse);
        }
    }

    /// Queue `effect` to apply at the start of the character's next step.
    ///
    /// # Errors
    /// [`UnknownCharacter`] if `handle` was removed.
    pub fn queue_effect(
        &mut self,
        handle: CharacterHandle,
        effect: CharacterEffect,
    ) -> Result<(), UnknownCharacter> {
        self.characters
            .get_mut(&handle)
            .ok_or(UnknownCharacter)?
            .effects
            .push(effect);
        Ok(())
    }

    /// Run `read` on the world's queries as the character's movement sees them: without its own
    /// capsule and hit volumes, nor any other character's hit volumes; capsules still meet
    /// capsules. A walker with push settings also meets loose objects heavier than its shove
    /// mass, which block it like walls (ADR-0022).
    fn with_blocking_queries<R>(
        &self,
        handle: CharacterHandle,
        settings: &MoveSettings,
        read: impl FnOnce(&QueryPipeline<'_>) -> R,
    ) -> R {
        let blocks = |_: ColliderHandle, collider: &Collider| {
            settings
                .push
                .is_none_or(|push| !is_shoved_aside(collider, &push))
        };
        let mut filter = QueryFilter::default()
            .groups(CHARACTER_GROUPS)
            .exclude_rigid_body(handle.0)
            .exclude_sensors();
        if settings.push.is_some() {
            filter = filter.groups(PUSHER_GROUPS).predicate(&blocks);
        }
        let queries = self.broad_phase.as_query_pipeline(
            self.narrow_phase.query_dispatcher(),
            &self.rigid_body_set,
            &self.collider_set,
            filter,
        );
        read(&queries)
    }

    /// Whether the character fits with its feet at `feet` in `stance`, facing as it does now,
    /// by the rules its movement follows: the level, other characters and the loose objects
    /// `settings` don't ignore or shove aside block it; the character itself never does. A
    /// `feet` that is not finite fits nowhere. A stance the body lacks falls back as in the
    /// step: prone to crouched, crouched to standing.
    ///
    /// Reads the world as the last [`PhysicsWorld::step`] left it, like [`Self::cast_ray`] and
    /// the movement itself, and changes nothing.
    ///
    /// # Errors
    /// [`UnknownCharacter`] if `handle` was removed.
    pub fn character_fits(
        &self,
        handle: CharacterHandle,
        stance: Stance,
        feet: Vec3,
        settings: &MoveSettings,
    ) -> Result<bool, UnknownCharacter> {
        if !feet.is_finite() {
            self.characters.get(&handle).ok_or(UnknownCharacter)?;
            return Ok(false);
        }
        self.probe(
            handle,
            stance,
            feet,
            settings,
            |world, pose, centre, yaw| world.fits(pose, centre, yaw),
        )
    }

    /// How far, in metres, the character gets from `feet` along `path` in `stance` before
    /// something stops it: the length of `path` when nothing does. The hull is swept at its
    /// true size and stops a skin short of what it meets, as the step's own sweeps do; a path
    /// that starts where the character does not fit, that has no length or that is not
    /// finite, like a `feet` that is not, reaches 0. Downwards it measures a drop. The path is
    /// a straight line: a step the character would walk up counts as a stop. Blocking is as
    /// for [`Self::character_fits`].
    ///
    /// Reads the world as the last [`PhysicsWorld::step`] left it, like [`Self::cast_ray`] and
    /// the movement itself, and changes nothing.
    ///
    /// # Errors
    /// [`UnknownCharacter`] if `handle` was removed.
    pub fn character_reach(
        &self,
        handle: CharacterHandle,
        stance: Stance,
        feet: Vec3,
        path: Vec3,
        settings: &MoveSettings,
    ) -> Result<f32, UnknownCharacter> {
        if !feet.is_finite() || !path.is_finite() {
            self.characters.get(&handle).ok_or(UnknownCharacter)?;
            return Ok(0.0);
        }
        self.probe(
            handle,
            stance,
            feet,
            settings,
            |world, pose, centre, yaw| world.reach(pose, centre, yaw, path),
        )
    }

    /// Ask `question` about the hull the character has in `stance` with its feet at `feet`,
    /// facing as it does now, on the world as its step sees it but moving nothing.
    fn probe<R>(
        &self,
        handle: CharacterHandle,
        stance: Stance,
        feet: Vec3,
        settings: &MoveSettings,
        question: impl FnOnce(&WorldQueries<'_>, HullPose, Vec3, f32) -> R,
    ) -> Result<R, UnknownCharacter> {
        let character = self.characters.get(&handle).ok_or(UnknownCharacter)?;
        let pose = character.body.pose(stance);
        let centre = feet + Vec3::Y * character.body.centre_above_feet(stance);
        Ok(self.with_blocking_queries(handle, settings, |queries| {
            let world = WorldQueries {
                queries,
                dt: 0.0,
                own_pose: character.body.pose(character.stance),
                own_shape: self.collider_set[character.collider].shape(),
            };
            question(&world, pose, centre, character.yaw)
        }))
    }

    /// The character's current state, or `None` for an unknown handle.
    pub fn character(&self, handle: CharacterHandle) -> Option<CharacterState> {
        let character = self.characters.get(&handle)?;
        Some(character.state(self.rigid_body_set[handle.0].position().translation))
    }

    /// The character's record, or `None` for an unknown handle.
    pub fn character_record(&self, handle: CharacterHandle) -> Option<CharacterRecord> {
        let character = self.characters.get(&handle)?;
        Some(CharacterRecord {
            state: self.character(handle)?,
            effects: character.effects.clone(),
        })
    }

    /// Put a character back from its record, with the hull `body` it had when saved, and
    /// return its new handle. The world is ready for the next tick: the character reads back
    /// `record` exactly, and its first move sees every collider already in the world. Counts
    /// no tick and moves no dynamic body.
    ///
    /// Set the world's geometry first; a mesh set after the restore enters at the next step.
    /// Hit volumes are not in the record: set them again after the restore.
    ///
    /// # Panics
    /// On an impossible hull ([`CharacterBody::validate`]), as `add_character` does.
    pub fn restore_character(
        &mut self,
        record: &CharacterRecord,
        body: CharacterBody,
    ) -> CharacterHandle {
        body.validate();
        let state = &record.state;
        let (body_handle, collider) =
            self.insert_character_body(state.position, state.yaw, &body, state.stance);
        let handle = CharacterHandle(body_handle);
        self.characters.insert(
            handle,
            Character {
                collider,
                body,
                volumes: Vec::new(),
                velocity: state.velocity,
                yaw: state.yaw,
                pitch: state.pitch,
                grounded: state.grounded,
                jump_held: state.jump_held,
                eye: state.eye,
                stance: state.stance,
                from: state.from,
                progress: state.progress,
                anchor: state.anchor,
                lean: state.lean,
                roll: state.roll,
                effects: record.effects.clone(),
            },
        );
        self.index_for_queries();
        handle
    }

    /// Insert a kinematic body at `position` facing `yaw`, with a frictionless capsule of the
    /// hull `body` has in `stance`.
    fn insert_character_body(
        &mut self,
        position: Vec3,
        yaw: f32,
        body: &CharacterBody,
        stance: Stance,
    ) -> (RigidBodyHandle, ColliderHandle) {
        let rigid_body = RigidBodyBuilder::kinematic_position_based()
            .pose(Pose::from_parts(position, Quat::from_rotation_y(yaw)))
            .build();
        let body_handle = self.rigid_body_set.insert(rigid_body);
        let collider = ColliderBuilder::new(shape_of(body.pose(stance)))
            .collision_groups(CHARACTER_GROUPS)
            .friction(0.0)
            .build();
        let collider =
            self.collider_set
                .insert_with_parent(collider, body_handle, &mut self.rigid_body_set);
        (body_handle, collider)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::TEST_TAG;
    use super::super::test_support::{
        ceiling_mesh, corner_mesh, crouching_body, doorway_mesh, floor_mesh, prone_body, quad_mesh,
        seam_floor_meshes, slope_mesh, stairs_mesh, step_box_mesh, test_settings, wall_mesh,
        x_wall_mesh,
    };
    use super::super::{HitTag, RayHit, RayQuery};
    use super::*;
    use crate::movement::{Hull, HullShape, Stature};
    use crate::ColliderId;
    use moho_render_api::{WorldMesh, WorldMeshId};

    const DT: f32 = 1.0 / 60.0;

    /// Half of the 60 degree inside corner the corner tests run into.
    const CORNER_HALF_ANGLE: f32 = std::f32::consts::FRAC_PI_6;

    fn state(world: &PhysicsWorld, handle: CharacterHandle) -> CharacterState {
        world.character(handle).expect("character is live")
    }

    fn idle() -> CharacterCommand {
        CharacterCommand::default()
    }

    fn frictionless() -> MoveSettings {
        MoveSettings {
            friction: 0.0,
            ..test_settings()
        }
    }

    fn move_idle(world: &mut PhysicsWorld, handle: CharacterHandle) -> Vec<Impact> {
        world
            .move_character(handle, &idle(), &test_settings(), DT)
            .expect("character is live")
    }

    fn settle_on_floor(world: &mut PhysicsWorld, handles: &[CharacterHandle]) {
        for _ in 0..60 {
            for &handle in handles {
                move_idle(world, handle);
            }
            world.step(DT);
        }
    }

    /// Floor at y = 0 and a character standing on it at the origin.
    fn standing_on_floor() -> (PhysicsWorld, CharacterHandle) {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 1.2, 0.0));
        settle_on_floor(&mut world, &[h]);
        (world, h)
    }

    /// Idles for `ticks`, collecting every impact with a speed above numeric noise.
    fn run(
        world: &mut PhysicsWorld,
        handle: CharacterHandle,
        settings: &MoveSettings,
        ticks: usize,
    ) -> Vec<Impact> {
        let mut impacts = Vec::new();
        for _ in 0..ticks {
            let tick = world
                .move_character(handle, &idle(), settings, DT)
                .expect("character is live");
            impacts.extend(tick.into_iter().filter(|i| i.speed > 1e-3));
            world.step(DT);
        }
        impacts
    }

    /// Like [`run`] with `command`, also returning the position after every tick.
    fn trace(
        world: &mut PhysicsWorld,
        handle: CharacterHandle,
        command: &CharacterCommand,
        settings: &MoveSettings,
        ticks: usize,
    ) -> (Vec<Impact>, Vec<Vec3>) {
        let mut impacts = Vec::new();
        let mut path = Vec::new();
        for _ in 0..ticks {
            let tick = world
                .move_character(handle, command, settings, DT)
                .expect("character is live");
            impacts.extend(tick.into_iter().filter(|i| i.speed > 1e-3));
            world.step(DT);
            path.push(state(world, handle).position);
        }
        (impacts, path)
    }

    /// A straight climb of a 0.45 m step: no sideways drift, no backward step, no tick
    /// that jumps further than the walk or the step-up reach, never above the step top.
    fn assert_clean_climb(start: Vec3, path: &[Vec3], speed: f32) {
        let mut previous = start;
        for (tick, position) in path.iter().enumerate() {
            let advance = position.z - previous.z;
            assert!(position.x.abs() < 1e-3, "tick {tick}: {position:?}");
            assert!(
                advance >= -1e-4,
                "tick {tick} went back: {previous:?} -> {position:?}"
            );
            assert!(
                advance <= speed * DT + 0.25,
                "tick {tick} advanced {advance}: {previous:?} -> {position:?}"
            );
            assert!(
                position.y <= 0.45 + 1.15 + 0.05,
                "tick {tick} rose above the step top: {position:?}"
            );
            previous = *position;
        }
    }

    #[test]
    fn move_character_in_open_air_reports_no_impacts_and_falls() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));

        let moved = world.move_character(h, &idle(), &test_settings(), DT);

        assert_eq!(moved, Ok(Vec::new()));
        assert!(state(&world, h).position.y < 10.0);
    }

    #[test]
    fn test_character_controller_falls_to_floor() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));

        for _ in 0..120 {
            move_idle(&mut world, h);
            world.step(DT);
        }

        let pos = state(&world, h).position;
        assert!(
            (1.1..1.3).contains(&pos.y),
            "Capsule centre should rest at half-height plus radius, y={}",
            pos.y
        );
        assert!(state(&world, h).grounded);
    }

    fn teleport(world: &mut PhysicsWorld, handle: CharacterHandle, position: Vec3) {
        world
            .queue_effect(
                handle,
                CharacterEffect::Teleport {
                    position,
                    keep_velocity: false,
                },
            )
            .unwrap();
    }

    #[test]
    fn teleport_effect_moves_the_character_on_the_next_tick_and_stops_falling() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        for _ in 0..10 {
            move_idle(&mut world, h);
        }
        let speed = state(&world, h).velocity.y;
        assert!(
            (speed + 3.0).abs() < 1e-4,
            "10 airborne frames at -18 should give -3.0, v={speed}"
        );
        let before = state(&world, h);
        let target = Vec3::new(3.0, 20.0, -4.0);

        let queued = world.queue_effect(
            h,
            CharacterEffect::Teleport {
                position: target,
                keep_velocity: false,
            },
        );

        assert_eq!(queued, Ok(()));
        assert_eq!(state(&world, h), before, "queueing changes nothing yet");
        move_idle(&mut world, h);
        let after = state(&world, h);
        assert!(
            after.position.distance(target) < 0.01,
            "one tick of falling from the target, {:?}",
            after.position
        );
        assert!(
            (after.velocity.y + 18.0 * DT).abs() < 1e-4,
            "the fall restarted from rest, v={}",
            after.velocity.y
        );
    }

    #[test]
    fn test_character_horizontal_movement() {
        let (mut world, h) = standing_on_floor();
        world
            .queue_effect(
                h,
                CharacterEffect::SetLook {
                    yaw: std::f32::consts::FRAC_PI_2,
                    pitch: 0.0,
                },
            )
            .unwrap();
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(4.0, 0.0, 0.0)))
            .unwrap();
        let start = state(&world, h).position;
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        for _ in 0..30 {
            world
                .move_character(h, &forward, &test_settings(), DT)
                .unwrap();
            world.step(DT);

            let y = state(&world, h).position.y;
            assert!(
                (1.1..1.3).contains(&y),
                "capsule centre left the floor, y={y}"
            );
            assert!(state(&world, h).grounded, "character lost ground contact");
        }

        let end = state(&world, h).position;
        assert!(
            (end.x - start.x - 2.0).abs() < 0.05,
            "30 frames at 4 m/s should move 2.0 m, start={}, end={}",
            start.x,
            end.x
        );
    }

    #[test]
    fn landing_character_stops_vertical_velocity() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 3.0, 0.0));

        for _ in 0..60 {
            move_idle(&mut world, h);
            world.step(DT);
        }

        assert!(state(&world, h).grounded);
        assert_eq!(state(&world, h).velocity.y, 0.0);
    }

    #[test]
    fn airborne_character_falls_by_integrated_gravity() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));

        for _ in 0..10 {
            move_idle(&mut world, h);
            world.step(DT);
        }

        let y = state(&world, h).position.y;
        assert!(
            (y - 9.75).abs() < 1e-4,
            "10 frames of -18 m/s^2 should drop g*t^2/2 = 0.25 m, y={y}"
        );
    }

    #[test]
    fn a_settings_gravity_overrides_the_world() {
        let mut world = PhysicsWorld::new();
        world.set_gravity(20.32);
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        let settings = MoveSettings {
            gravity: Some(9.0),
            ..test_settings()
        };

        world
            .move_character(h, &idle(), &settings, DT)
            .expect("character is live");

        let vy = state(&world, h).velocity.y;
        assert!(
            (vy + 9.0 * DT).abs() < 1e-5,
            "one airborne tick at the override's 9 m/s², vy={vy}"
        );
    }

    /// Settles on a floor at `dt`, jumps once at 6.5 m/s under 18 m/s^2, and returns how high
    /// the centre got above its resting height.
    fn jump_peak(dt: f32) -> f32 {
        let settings = MoveSettings {
            jump_speed: 6.5,
            max_velocity: 90.0,
            ..test_settings()
        };
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 1.2, 0.0));
        for _ in 0..(1.0 / dt) as usize {
            world
                .move_character(h, &idle(), &settings, dt)
                .expect("character is live");
            world.step(dt);
        }
        let rest = state(&world, h).position.y;
        assert!(state(&world, h).grounded, "settled before the jump");
        let jump = CharacterCommand {
            jump: true,
            ..idle()
        };

        let mut peak = rest;
        for tick in 0..(2.0 / dt) as usize {
            let command = if tick == 0 { jump } else { idle() };
            world
                .move_character(h, &command, &settings, dt)
                .expect("character is live");
            world.step(dt);
            peak = peak.max(state(&world, h).position.y);
        }

        peak - rest
    }

    #[test]
    fn jump_peaks_at_v_squared_over_2g_at_60_hz() {
        let height = jump_peak(1.0 / 60.0);

        assert!((height - 1.1736).abs() < 0.01, "peak {height}, want 1.1736");
    }

    #[test]
    fn jump_peaks_at_v_squared_over_2g_at_120_hz() {
        let height = jump_peak(1.0 / 120.0);

        assert!((height - 1.1736).abs() < 0.01, "peak {height}, want 1.1736");
    }

    /// Moves one tick under `command` and returns the vertical speed it gave a character
    /// that ends the tick rising; a landing's stop is not a gain.
    fn tick_gain(
        world: &mut PhysicsWorld,
        handle: CharacterHandle,
        command: &CharacterCommand,
        settings: &MoveSettings,
    ) -> f32 {
        let before = state(world, handle).velocity.y;
        world
            .move_character(handle, command, settings, DT)
            .expect("character is live");
        world.step(DT);
        let after = state(world, handle).velocity.y;
        if after > 0.0 {
            after - before
        } else {
            0.0
        }
    }

    #[test]
    fn holding_jump_through_a_landing_does_not_jump_again() {
        let settings = test_settings();
        let (mut world, h) = standing_on_floor();
        let held = CharacterCommand {
            jump: true,
            ..idle()
        };
        let take_off = settings.jump_speed / 2.0;

        let take_offs = (0..120)
            .filter(|_| tick_gain(&mut world, h, &held, &settings) > take_off)
            .count();

        assert_eq!(take_offs, 1, "one jump, none on the landing");
        assert!(state(&world, h).grounded, "back on the floor");
        let released = tick_gain(&mut world, h, &idle(), &settings);
        let pressed = tick_gain(&mut world, h, &held, &settings);
        assert!(released < take_off, "a release is not a jump: {released}");
        assert!(pressed > take_off, "the new press jumps: {pressed}");
    }

    #[test]
    fn autohop_jumps_again_on_the_landing_tick() {
        let settings = MoveSettings {
            autohop: true,
            crouch_ticks: 0,
            prone_ticks: 0,
            lean_ticks: 0,
            ..test_settings()
        };
        let (mut world, h) = standing_on_floor();
        let held = CharacterCommand {
            jump: true,
            ..idle()
        };
        tick_gain(&mut world, h, &held, &settings);
        assert!(!state(&world, h).grounded, "the first tick took off");
        let mut landed = false;
        for _ in 0..120 {
            tick_gain(&mut world, h, &held, &settings);
            if state(&world, h).grounded {
                landed = true;
                break;
            }
        }
        assert!(landed, "the jump comes down within two seconds");

        tick_gain(&mut world, h, &held, &settings);

        let after = state(&world, h);
        assert!(!after.grounded, "left the floor again: {after:?}");
        assert!(
            (after.velocity.y - (settings.jump_speed - 18.0 * DT)).abs() < 1e-3,
            "left with the jump speed: {:?}",
            after.velocity
        );
    }

    #[test]
    fn fall_of_5_m_lands_on_the_tick_nearest_sqrt_2h_over_g() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 5.0 + 1.15, 0.0));
        world.step(DT);

        let mut landed_on = None;
        for tick in 1..=120 {
            move_idle(&mut world, h);
            world.step(DT);
            if state(&world, h).grounded {
                landed_on = Some(tick);
                break;
            }
        }

        assert_eq!(landed_on, Some(45), "sqrt(2*5/18)*60 = 44.7");
    }

    #[test]
    fn moving_one_character_leaves_the_other_in_place() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let first = world.add_character(Vec3::new(-4.0, 1.2, 0.0));
        let second = world.add_character(Vec3::new(4.0, 1.2, 0.0));
        settle_on_floor(&mut world, &[first, second]);
        let first_before = state(&world, first).position;
        let second_before = state(&world, second);
        world
            .queue_effect(
                first,
                CharacterEffect::AddVelocity(Vec3::new(3.0, 0.0, 0.0)),
            )
            .unwrap();
        let second_before_move = state(&world, second);

        world
            .move_character(first, &idle(), &frictionless(), DT)
            .unwrap();
        world.step(DT);

        let first_after = state(&world, first).position;
        assert!(
            (first_after.x - first_before.x - 3.0 * DT).abs() < 1e-3,
            "first should move 0.05 m along X, before={first_before}, after={first_after}"
        );
        assert_eq!(state(&world, second), second_before);
        assert_eq!(second_before_move, second_before);
    }

    #[test]
    fn each_character_keeps_its_own_grounded_state() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let standing = world.add_character(Vec3::new(-4.0, 1.2, 0.0));
        settle_on_floor(&mut world, &[standing]);
        let airborne = world.add_character(Vec3::new(4.0, 8.0, 0.0));

        move_idle(&mut world, standing);
        move_idle(&mut world, airborne);
        world.step(DT);

        assert!(state(&world, standing).grounded);
        assert!(!state(&world, airborne).grounded);
    }

    #[test]
    fn removing_a_character_refuses_its_moves_and_keeps_the_others() {
        let mut world = PhysicsWorld::new();
        let first = world.add_character(Vec3::new(-4.0, 10.0, 0.0));
        let second = world.add_character(Vec3::new(4.0, 10.0, 0.0));

        let removed = world.remove_character(first);
        let moved_second = world.move_character(second, &idle(), &test_settings(), DT);
        let moved_first = world.move_character(first, &idle(), &test_settings(), DT);

        assert_eq!(removed, Ok(()));
        assert!(moved_second.is_ok());
        assert!(
            state(&world, second).position.y < 10.0,
            "second still falls"
        );
        assert_eq!(moved_first, Err(UnknownCharacter));
        assert_eq!(world.character(first), None);
    }

    #[test]
    fn stale_handle_does_not_reach_a_new_character() {
        let mut world = PhysicsWorld::new();
        let old = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        world.remove_character(old).unwrap();
        let new_position = Vec3::new(5.0, 10.0, 0.0);
        let new = world.add_character(new_position);

        let moved = world.move_character(
            old,
            &CharacterCommand {
                forward: 1.0,
                ..idle()
            },
            &test_settings(),
            DT,
        );
        world.step(DT);

        assert_ne!(old, new);
        assert_eq!(moved, Err(UnknownCharacter));
        assert_eq!(
            world.character(new),
            Some(CharacterState {
                position: new_position,
                velocity: Vec3::ZERO,
                yaw: 0.0,
                pitch: 0.0,
                grounded: false,
                jump_held: false,
                eye: Vec3::new(0.0, -crate::movement::SKIN, 0.0),
                stance: Stance::Stand,
                from: Stance::Stand,
                progress: 0,
                anchor: Anchor::Feet,
                lean: 0.0,
                roll: 0.0,
            })
        );
    }

    #[test]
    fn removing_a_character_removes_its_body_and_capsule() {
        let mut world = PhysicsWorld::new();
        let bodies = world.rigid_body_set.len();
        let colliders = world.collider_set.len();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        assert_eq!(world.rigid_body_set.len(), bodies + 1);
        assert_eq!(world.collider_set.len(), colliders + 1);

        world.remove_character(h).unwrap();

        assert_eq!(world.rigid_body_set.len(), bodies);
        assert_eq!(world.collider_set.len(), colliders);
    }

    #[test]
    fn removing_a_character_twice_is_refused() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        world.remove_character(h).unwrap();

        let again = world.remove_character(h);

        assert_eq!(again, Err(UnknownCharacter));
    }

    #[test]
    fn teleporting_one_character_keeps_the_others_fall_speed() {
        let mut world = PhysicsWorld::new();
        let first = world.add_character(Vec3::new(-4.0, 10.0, 0.0));
        let second = world.add_character(Vec3::new(4.0, 10.0, 0.0));
        for _ in 0..10 {
            move_idle(&mut world, first);
            move_idle(&mut world, second);
        }

        teleport(&mut world, first, Vec3::new(0.0, 20.0, 0.0));
        move_idle(&mut world, first);
        move_idle(&mut world, second);

        let kept = state(&world, second).velocity.y;
        assert!(
            (kept + 3.3).abs() < 1e-4,
            "second keeps falling, -3.0 and one more tick of gravity, v={kept}"
        );
        let restarted = state(&world, first).velocity.y;
        assert!(
            (restarted + 0.3).abs() < 1e-4,
            "first restarted from rest, v={restarted}"
        );
    }

    #[test]
    fn effects_for_one_character_leave_the_others_alone() {
        let mut world = PhysicsWorld::new();
        let first = world.add_character(Vec3::new(-4.0, 10.0, 0.0));
        let second = world.add_character(Vec3::new(4.0, 10.0, 0.0));

        let queued_first = world.queue_effect(
            first,
            CharacterEffect::AddVelocity(Vec3::new(0.0, 8.0, 0.0)),
        );
        let queued_second = world.queue_effect(
            second,
            CharacterEffect::SetVelocity(Vec3::new(0.0, 0.0, -2.0)),
        );

        assert_eq!((queued_first, queued_second), (Ok(()), Ok(())));
        assert_eq!(state(&world, first).velocity, Vec3::ZERO, "not yet applied");
        assert_eq!(
            state(&world, second).velocity,
            Vec3::ZERO,
            "not yet applied"
        );
        move_idle(&mut world, second);
        move_idle(&mut world, first);
        let lifted = state(&world, first).velocity;
        let set = state(&world, second).velocity;
        assert!(
            (lifted - Vec3::new(0.0, 8.0 - 18.0 * DT, 0.0)).length() < 1e-4,
            "first gets only its own: {lifted:?}"
        );
        assert!(
            (set - Vec3::new(0.0, -18.0 * DT, -2.0)).length() < 1e-4,
            "second gets only its own: {set:?}"
        );
    }

    #[test]
    fn queued_velocities_accumulate() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));

        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(1.0, 2.0, 3.0)))
            .unwrap();
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(1.0, 0.0, -1.0)))
            .unwrap();
        move_idle(&mut world, h);

        let velocity = state(&world, h).velocity;
        assert!(
            (velocity - Vec3::new(2.0, 2.0 - 18.0 * DT, 2.0)).length() < 1e-4,
            "{velocity:?}"
        );
    }

    #[test]
    fn queued_effects_apply_in_queue_order() {
        let add = CharacterEffect::AddVelocity(Vec3::new(1.0, 0.0, 0.0));
        let set = CharacterEffect::SetVelocity(Vec3::new(0.0, 0.0, 6.0));
        let big_add = CharacterEffect::AddVelocity(Vec3::new(3.0, 4.0, 5.0));
        let to = CharacterEffect::Teleport {
            position: Vec3::new(1.0, 20.0, 1.0),
            keep_velocity: false,
        };
        let gravity = -18.0 * DT;
        let cases = [
            (
                "add then teleport",
                [big_add, to],
                Vec3::new(0.0, gravity, 0.0),
            ),
            ("add then set", [add, set], Vec3::new(0.0, gravity, 6.0)),
            ("set then add", [set, add], Vec3::new(1.0, gravity, 6.0)),
        ];

        for (what, queue, expected) in cases {
            let mut world = PhysicsWorld::new();
            let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
            for effect in queue {
                world.queue_effect(h, effect).unwrap();
            }

            move_idle(&mut world, h);

            let after = state(&world, h);
            assert!(
                (after.velocity - expected).length() < 1e-4,
                "{what}: {:?}, expected {expected:?}",
                after.velocity
            );
            if what == "add then teleport" {
                assert_eq!(
                    (after.position.x, after.position.z),
                    (1.0, 1.0),
                    "{what}: at the teleport target"
                );
            }
        }
    }

    #[test]
    fn effect_queued_after_the_move_applies_on_the_next_tick() {
        let (mut world, h) = standing_on_floor();
        move_idle(&mut world, h);
        let after_move = state(&world, h);

        let queued = world.queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(5.0, 0.0, 0.0)));

        assert_eq!(queued, Ok(()));
        assert_eq!(state(&world, h), after_move, "queueing changes nothing");
        world
            .move_character(h, &idle(), &frictionless(), DT)
            .unwrap();
        world.step(DT);
        let next = state(&world, h);
        assert!(
            (next.velocity.x - 5.0).abs() < 1e-3,
            "the next tick carries it: {:?}",
            next.velocity
        );
        assert!(
            (next.position.x - after_move.position.x - 5.0 * DT).abs() < 1e-3,
            "and asks its motion: {:?} from {:?}",
            next.position,
            after_move.position
        );
    }

    /// 300 ticks of commands with effects queued along the way, ending on a floor with a step.
    fn mixed_script() -> Vec<(CharacterCommand, Vec<CharacterEffect>)> {
        (0..300_u32)
            .map(|tick| {
                let command = CharacterCommand {
                    forward: if tick % 90 < 60 { 1.0 } else { 0.0 },
                    right: if tick % 110 < 20 { 0.5 } else { 0.0 },
                    yaw_delta: if tick % 40 < 10 { 0.03 } else { -0.01 },
                    pitch_delta: 0.0,
                    jump: tick % 70 == 5,
                    ..CharacterCommand::default()
                };
                let effects = match tick {
                    20 => vec![CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 2.0))],
                    60 => vec![CharacterEffect::SetLook {
                        yaw: 0.2,
                        pitch: 0.1,
                    }],
                    100 => vec![
                        CharacterEffect::AddVelocity(Vec3::new(5.0, 0.0, 0.0)),
                        CharacterEffect::Teleport {
                            position: Vec3::new(0.0, 1.5, -4.0),
                            keep_velocity: false,
                        },
                    ],
                    150 => vec![CharacterEffect::SetVelocity(Vec3::new(1.0, 0.0, 2.0))],
                    200 => vec![CharacterEffect::Teleport {
                        position: Vec3::new(2.0, 3.0, 0.0),
                        keep_velocity: true,
                    }],
                    250 => vec![
                        CharacterEffect::AddVelocity(Vec3::new(-3.0, 4.0, 0.0)),
                        CharacterEffect::SetLook {
                            yaw: -1.0,
                            pitch: 0.0,
                        },
                    ],
                    _ => Vec::new(),
                };
                (command, effects)
            })
            .collect()
    }

    #[test]
    fn a_queued_teleport_moves_the_body_only_on_the_next_move() {
        let (mut world, h) = standing_on_floor();
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.25, 0.4, 0.15), TORSO),
        );
        world.step(DT);
        let old = state(&world, h).position;
        let target = Vec3::new(6.0, 1.2, 5.0);
        let torso_at = |world: &PhysicsWorld, at: Vec3| {
            cast(world, at + Vec3::new(-3.0, 0.1, 0.0), Vec3::X, None).map(|hit| hit.tag)
        };

        teleport(&mut world, h, target);
        world.step(DT);

        assert_eq!(torso_at(&world, old), Some(TORSO), "still at the old place");
        assert_eq!(torso_at(&world, target), None, "not yet at the target");
        move_idle(&mut world, h);
        world.step(DT);
        assert_eq!(torso_at(&world, old), None, "gone from the old place");
        assert_eq!(torso_at(&world, target), Some(TORSO), "now at the target");
    }

    type Script = Vec<(CharacterCommand, Vec<CharacterEffect>)>;

    fn floor_and_step_world() -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, 0.45), TEST_TAG);
        world
    }

    fn recorded_spawn() -> CharacterSpawn {
        CharacterSpawn {
            position: Vec3::new(0.0, 1.5, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            body: CharacterBody::default(),
        }
    }

    /// Runs `script` for the recorded character alone in a fresh world, effects queued right
    /// before the tick's move, and returns every tick's position.
    fn replay(script: &Script) -> Vec<Vec3> {
        let mut world = floor_and_step_world();
        let h = world.add_character(recorded_spawn());
        script
            .iter()
            .map(|(command, effects)| {
                for effect in effects {
                    world.queue_effect(h, *effect).unwrap();
                }
                world
                    .move_character(h, command, &strategy_settings(), DT)
                    .unwrap();
                world.step(DT);
                state(&world, h).position
            })
            .collect()
    }

    /// The recorded character's positions in a busy world: a second character with effects of
    /// its own moves first each tick, the recorded one carries a hit volume that rays query,
    /// and its effects are queued right after the previous tick's move.
    fn record(script: &Script) -> Vec<Vec3> {
        let mut world = floor_and_step_world();
        let other = world.add_character(Vec3::new(-8.0, 1.2, -8.0));
        let h = world.add_character(recorded_spawn());
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.2, 0.15, 0.2), HEAD),
        );
        let others_effects = |tick: usize| match tick {
            10 => vec![CharacterEffect::SetVelocity(Vec3::new(0.0, 0.0, 1.5))],
            50 => vec![CharacterEffect::Teleport {
                position: Vec3::new(-8.0, 1.5, -6.0),
                keep_velocity: false,
            }],
            120 => vec![CharacterEffect::AddVelocity(Vec3::new(0.0, 5.0, 0.0))],
            200 => vec![CharacterEffect::SetLook {
                yaw: 1.0,
                pitch: 0.0,
            }],
            _ => Vec::new(),
        };
        for effect in &script[0].1 {
            world.queue_effect(h, *effect).unwrap();
        }
        let mut positions = Vec::new();
        for (tick, (command, _)) in script.iter().enumerate() {
            for effect in others_effects(tick) {
                world.queue_effect(other, effect).unwrap();
            }
            world
                .move_character(other, &idle(), &strategy_settings(), DT)
                .unwrap();
            world
                .move_character(h, command, &strategy_settings(), DT)
                .unwrap();
            if let Some((_, next)) = script.get(tick + 1) {
                for effect in next {
                    world.queue_effect(h, *effect).unwrap();
                }
            }
            world.step(DT);
            let position = state(&world, h).position;
            let head = cast(
                &world,
                position + Vec3::new(-3.0, 0.7, 0.0),
                Vec3::X,
                Some(other),
            )
            .unwrap_or_else(|| panic!("tick {tick}: the ray found no head at {position:?}"));
            assert_eq!(head.tag, HEAD, "tick {tick}");
            positions.push(position);
        }
        positions
    }

    fn assert_same_positions(actual: &[Vec3], expected: &[Vec3]) {
        assert_eq!(actual.len(), expected.len(), "tick counts");
        let diverged = actual
            .iter()
            .zip(expected)
            .position(|(a, e)| a.to_array().map(f32::to_bits) != e.to_array().map(f32::to_bits));
        if let Some(tick) = diverged {
            panic!(
                "first divergence at tick {tick}: {:?}, recorded {:?}",
                actual[tick], expected[tick]
            );
        }
    }

    #[test]
    fn replaying_commands_and_effects_reproduces_positions_exactly() {
        let script = mixed_script();
        let recording = record(&script);
        let bytes = postcard::to_allocvec(&script).expect("the script serialises");
        let replayed: Script = postcard::from_bytes(&bytes).expect("the script deserialises");

        let rerun = replay(&replayed);

        assert_eq!(rerun.len(), 300);
        assert_same_positions(&rerun, &recording);
        let lowest = recording.iter().map(|p| p.y).fold(f32::MAX, f32::min);
        assert!(
            lowest > 1.0,
            "the script stays on the floor, lowest y {lowest}"
        );
        assert!(
            recording.iter().any(|p| (p.y - (0.45 + 1.15)).abs() < 0.1),
            "some tick rests at step-top height"
        );
        let without_effects: Script = script.iter().map(|(c, _)| (*c, Vec::new())).collect();
        assert_ne!(
            replay(&without_effects),
            recording,
            "the effects changed where the character went"
        );
        assert!(
            recording[100].distance(Vec3::new(0.0, 1.5, -4.0)) < 0.5,
            "the tick-100 teleport took hold: {:?}",
            recording[100]
        );
    }

    #[test]
    fn debug_output_counts_live_characters() {
        let mut world = PhysicsWorld::new();
        let first = world.add_character(Vec3::new(-4.0, 10.0, 0.0));
        world.add_character(Vec3::new(4.0, 10.0, 0.0));
        world.remove_character(first).unwrap();

        let shown = format!("{world:?}");

        assert_eq!(shown, "PhysicsWorld { characters: 1, .. }");
    }

    #[test]
    fn queueing_for_a_removed_character_is_refused() {
        let mut world = PhysicsWorld::new();
        let old = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        let effect = CharacterEffect::AddVelocity(Vec3::new(9.0, 0.0, 0.0));
        world.queue_effect(old, effect).unwrap();
        world.remove_character(old).unwrap();
        let new = world.add_character(Vec3::new(0.0, 10.0, 0.0));

        let queued = world.queue_effect(old, effect);
        move_idle(&mut world, new);

        assert_eq!(queued, Err(UnknownCharacter));
        let velocity = state(&world, new).velocity;
        assert!(
            (velocity - Vec3::new(0.0, -18.0 * DT, 0.0)).length() < 1e-4,
            "nothing queued for the removed character reaches the new one: {velocity:?}"
        );
    }

    #[test]
    fn set_look_effect_sets_facing_on_the_next_tick_and_keeps_velocity() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(1.0, 0.0, 0.0)))
            .unwrap();
        world
            .queue_effect(
                h,
                CharacterEffect::SetLook {
                    yaw: 0.7,
                    pitch: -0.3,
                },
            )
            .unwrap();
        let before = state(&world, h);

        move_idle(&mut world, h);

        let after = state(&world, h);
        assert_eq!(
            (before.yaw, before.pitch),
            (0.0, 0.0),
            "not applied at queue time"
        );
        assert_eq!((after.yaw, after.pitch), (0.7, -0.3));
        assert_eq!(after.velocity.x, 1.0);
        assert!((after.position.x - DT).abs() < 1e-5, "{:?}", after.position);
    }

    #[test]
    fn spawn_look_is_the_characters_initial_facing() {
        let mut world = PhysicsWorld::new();
        let position = Vec3::new(1.0, 10.0, 2.0);

        let h = world.add_character(CharacterSpawn {
            position,
            yaw: 0.7,
            pitch: -0.3,
            body: CharacterBody::default(),
        });
        let plain = world.add_character(position);

        assert_eq!(
            world.character(h),
            Some(CharacterState {
                position,
                velocity: Vec3::ZERO,
                yaw: 0.7,
                pitch: -0.3,
                grounded: false,
                jump_held: false,
                eye: Vec3::new(0.0, -crate::movement::SKIN, 0.0),
                stance: Stance::Stand,
                from: Stance::Stand,
                progress: 0,
                anchor: Anchor::Feet,
                lean: 0.0,
                roll: 0.0,
            })
        );
        assert_eq!(state(&world, plain).yaw, 0.0, "a bare position faces 0");
    }

    #[test]
    fn spawn_pitch_is_clamped() {
        let mut world = PhysicsWorld::new();
        let spawn = |pitch| CharacterSpawn {
            position: Vec3::new(0.0, 10.0, 0.0),
            yaw: 0.0,
            pitch,
            body: CharacterBody::default(),
        };

        let up = world.add_character(spawn(3.0));
        let down = world.add_character(spawn(-3.0));

        assert_eq!(state(&world, up).pitch, crate::movement::PITCH_LIMIT);
        assert_eq!(state(&world, down).pitch, -crate::movement::PITCH_LIMIT);
    }

    #[test]
    fn spawn_round_trips_through_postcard() {
        let spawn = CharacterSpawn {
            position: Vec3::new(1.0, 2.0, 3.0),
            yaw: 0.5,
            pitch: -0.25,
            body: round_cylinder_body(),
        };

        let bytes = postcard::to_allocvec(&spawn).expect("the spawn serialises");

        let back: CharacterSpawn = postcard::from_bytes(&bytes).expect("the spawn deserialises");
        assert_eq!(back, spawn);
    }

    #[test]
    fn move_character_applies_look_delta_to_the_stored_facing() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
        let turn = CharacterCommand {
            yaw_delta: 0.4,
            pitch_delta: 0.2,
            ..idle()
        };

        world
            .move_character(h, &turn, &test_settings(), DT)
            .unwrap();

        let after = state(&world, h);
        assert!((after.yaw - 0.4).abs() < 1e-6, "{after:?}");
        assert!((after.pitch - 0.2).abs() < 1e-6, "{after:?}");
    }

    #[test]
    fn running_into_a_wall_clears_speed_into_it_and_reports_one_impact() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &wall_mesh(5.0), TEST_TAG);
        let wall = world
            .world_mesh_collider(WorldMeshId(1))
            .expect("wall registered");
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 10.0)))
            .unwrap();

        let impacts = run(&mut world, h, &frictionless(), 40);

        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert_eq!(impacts[0].collider, wall);
        assert!((impacts[0].speed - 10.0).abs() < 1e-2, "{:?}", impacts[0]);
        assert!(impacts[0].normal.distance(Vec3::new(0.0, 0.0, -1.0)) < 1e-2);
        let after = state(&world, h);
        assert!(after.velocity.z <= 1e-3, "{:?}", after.velocity);
        assert!(after.position.z < 5.0, "{:?}", after.position);
    }

    #[test]
    fn running_at_45_degrees_keeps_speed_along_the_wall() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &wall_mesh(2.0), TEST_TAG);
        let along = 4.0 * std::f32::consts::FRAC_1_SQRT_2;
        world
            .queue_effect(
                h,
                CharacterEffect::AddVelocity(Vec3::new(along, 0.0, along)),
            )
            .unwrap();

        let impacts = run(&mut world, h, &frictionless(), 90);

        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert!((impacts[0].speed - 2.83).abs() < 1e-2, "{:?}", impacts[0]);
        let after = state(&world, h);
        assert!(
            (after.velocity.x - 2.83).abs() < 1e-2,
            "{:?}",
            after.velocity
        );
        assert!(after.velocity.z.abs() < 1e-2, "{:?}", after.velocity);
        assert!(after.position.x > 2.0, "kept sliding: {:?}", after.position);
    }

    /// A standing character, a floor and a 60 degree inside corner with its apex at `apex_z`.
    /// Returns the colliders of the +X wall and the -X wall.
    fn world_with_corner(apex_z: f32) -> (PhysicsWorld, CharacterHandle, [ColliderId; 2]) {
        let (mut world, h) = standing_on_floor();
        let [plus_x, minus_x] = corner_mesh(Vec3::new(0.0, 0.0, apex_z), CORNER_HALF_ANGLE);
        world.set_world_mesh(WorldMeshId(1), &plus_x, TEST_TAG);
        world.set_world_mesh(WorldMeshId(2), &minus_x, TEST_TAG);
        let walls = [WorldMeshId(1), WorldMeshId(2)].map(|id| {
            world
                .world_mesh_collider(id)
                .expect("corner wall registered")
        });
        (world, h, walls)
    }

    /// Normals of the walls from [`corner_mesh`], in the same order.
    fn corner_normals() -> [Vec3; 2] {
        let (sin, cos) = CORNER_HALF_ANGLE.sin_cos();
        [Vec3::new(-cos, 0.0, -sin), Vec3::new(cos, 0.0, -sin)]
    }

    #[test]
    fn running_into_a_60_degree_corner_stops_with_one_impact_per_wall() {
        let (mut world, h, walls) = world_with_corner(5.0);
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 10.0)))
            .unwrap();

        let impacts = run(&mut world, h, &frictionless(), 60);

        for wall in walls {
            let count = impacts.iter().filter(|i| i.collider == wall).count();
            assert_eq!(count, 1, "wall {wall:?} in {impacts:?}");
        }
        assert_eq!(impacts.len(), 2, "{impacts:?}");
        let after = state(&world, h);
        assert!(
            after.position.z > 2.0 && after.position.z < 5.0,
            "reached the corner: {:?}",
            after.position
        );
        for normal in corner_normals() {
            let into = -after.velocity.dot(normal);
            assert!(
                into <= 1e-3,
                "speed into {normal:?} is {into}: {:?}",
                after.velocity
            );
        }
        assert!(
            after.velocity.with_y(0.0).length() <= 1e-3,
            "stopped in the corner: {:?}",
            after.velocity
        );
    }

    #[test]
    fn holding_forward_into_a_corner_reports_at_most_one_impact_per_wall_per_tick() {
        let (mut world, h, walls) = world_with_corner(3.0);
        let forward = CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        };
        let mut impacts_in_the_corner = 0;

        for tick in 0..120 {
            let impacts = world
                .move_character(h, &forward, &test_settings(), DT)
                .expect("character is live");
            world.step(DT);

            for wall in walls {
                let count = impacts.iter().filter(|i| i.collider == wall).count();
                assert!(
                    count <= 1,
                    "tick {tick}: wall {wall:?} reported {count} times in {impacts:?}"
                );
            }
            impacts_in_the_corner += impacts.len();
        }

        assert!(impacts_in_the_corner > 0, "never reached the corner");
        assert!(state(&world, h).position.z < 3.0);
    }

    #[test]
    fn a_1000_m_s_character_stops_at_a_1_m_wall() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(5.0, 1.0, 10.0), TEST_TAG);
        world
            .queue_effect(h, CharacterEffect::SetVelocity(Vec3::new(0.0, 0.0, 1000.0)))
            .unwrap();

        let impacts = run(&mut world, h, &frictionless(), 60);

        let after = state(&world, h);
        assert!(
            after.position.z < 5.0 && after.position.z > 3.0,
            "ended beside the near face: {:?}",
            after.position
        );
        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert!(
            (impacts[0].speed - 90.0).abs() < 1e-2,
            "the slide ran at max_velocity: {:?}",
            impacts[0]
        );
    }

    #[test]
    fn landing_reports_fall_speed_and_zeroes_vertical_velocity() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let floor = world
            .world_mesh_collider(WorldMeshId(0))
            .expect("floor registered");
        let h = world.add_character(Vec3::new(0.0, 3.0, 0.0));
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, -12.0, 0.0)))
            .unwrap();
        let no_gravity = MoveSettings {
            gravity: Some(0.0),
            ..test_settings()
        };

        let impacts = run(&mut world, h, &no_gravity, 30);

        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert_eq!(impacts[0].collider, floor);
        assert!((impacts[0].speed - 12.0).abs() < 1e-2, "{:?}", impacts[0]);
        assert!(impacts[0].normal.distance(Vec3::Y) < 1e-2);
        let after = state(&world, h);
        assert_eq!(after.velocity.y, 0.0);
        assert!(after.grounded);
    }

    #[test]
    fn added_velocity_moves_then_friction_stops() {
        let (mut world, h) = standing_on_floor();
        let start = state(&world, h).position;
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(5.0, 0.0, 0.0)))
            .unwrap();

        move_idle(&mut world, h);
        world.step(DT);
        let after_one = state(&world, h);
        let impacts = run(&mut world, h, &test_settings(), 150);

        let end = state(&world, h);
        assert!(
            (after_one.velocity.x - (5.0 - 5.0 * 4.0 * DT)).abs() < 1e-2,
            "{:?}",
            after_one.velocity
        );
        assert!(after_one.position.x > start.x, "moves along +X");
        assert!(end.velocity.length() < 1e-3, "{:?}", end.velocity);
        let travelled = end.position.x - start.x;
        assert!((0.8..1.6).contains(&travelled), "travelled {travelled}");
        assert!(end.position.z.abs() < 1e-2 && (end.position.y - start.y).abs() < 0.05);
        assert!(impacts.is_empty(), "{impacts:?}");
    }

    #[test]
    fn stepping_up_a_half_metre_step_keeps_speed_and_reports_no_impact() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, 0.45), TEST_TAG);
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 3.0)))
            .unwrap();

        let start = state(&world, h).position;

        let (impacts, path) = trace(&mut world, h, &idle(), &frictionless(), 60);

        assert!(impacts.is_empty(), "{impacts:?}");
        assert_clean_climb(start, &path, 3.0);
        let after = state(&world, h);
        assert!(
            after.position.z > 2.5,
            "climbed onto the step: {:?}",
            after.position
        );
        assert!(
            (after.position.y - (0.45 + 1.15)).abs() < 0.1,
            "standing on the step: {:?}",
            after.position
        );
        assert!(
            (after.velocity.z - 3.0).abs() < 1e-2,
            "{:?}",
            after.velocity
        );
        assert!(after.grounded);
    }

    #[test]
    fn step_taller_than_the_autostep_blocks_and_reports_one_impact() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, 0.7), TEST_TAG);
        let step = world
            .world_mesh_collider(WorldMeshId(1))
            .expect("step registered");
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 3.0)))
            .unwrap();

        let impacts = run(&mut world, h, &frictionless(), 60);

        let after = state(&world, h);
        assert!(
            after.position.y < 1.5,
            "did not climb: {:?}",
            after.position
        );
        assert!(after.position.z < 2.0, "{:?}", after.position);
        assert!(after.velocity.z.abs() < 1e-2, "{:?}", after.velocity);
        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert_eq!(impacts[0].collider, step);
        assert!((impacts[0].speed - 3.0).abs() < 0.05, "{:?}", impacts[0]);
    }

    #[test]
    fn jumping_into_a_low_ceiling_reports_the_hit_and_stops_rising() {
        let (mut world, h) = standing_on_floor();
        let ceiling = quad_mesh(
            &[
                [-10.0, 2.8, -10.0],
                [10.0, 2.8, -10.0],
                [10.0, 2.8, 10.0],
                [-10.0, 2.8, 10.0],
            ],
            &[0, 1, 2, 0, 2, 3],
        );
        world.set_world_mesh(WorldMeshId(1), &ceiling, TEST_TAG);
        let ceiling_collider = world
            .world_mesh_collider(WorldMeshId(1))
            .expect("ceiling registered");
        let jump = CharacterCommand {
            jump: true,
            ..idle()
        };
        let mut hits: Vec<(usize, Impact)> = Vec::new();
        let mut vy_after_hit = None;

        for tick in 0..120 {
            let command = if tick == 0 { jump } else { idle() };
            let impacts = world
                .move_character(h, &command, &test_settings(), DT)
                .unwrap();
            world.step(DT);
            if vy_after_hit.is_none() && !hits.is_empty() {
                vy_after_hit = Some(state(&world, h).velocity.y);
            }
            hits.extend(
                impacts
                    .into_iter()
                    .filter(|i| i.speed > 1e-3)
                    .map(|i| (tick, i)),
            );
        }

        let ceiling_hits: Vec<_> = hits
            .iter()
            .filter(|(_, i)| i.collider == ceiling_collider)
            .collect();
        assert_eq!(ceiling_hits.len(), 1, "{hits:?}");
        assert!(ceiling_hits[0].1.normal.y < -0.9, "{:?}", ceiling_hits[0]);
        assert!(ceiling_hits[0].1.speed > 0.0);
        let vy = vy_after_hit.expect("a hit was recorded before the last tick");
        assert!(vy <= 0.0, "no longer rising after the hit: {vy}");
        let end = state(&world, h);
        assert!(end.grounded, "{end:?}");
        assert!((1.1..1.3).contains(&end.position.y), "{:?}", end.position);
    }

    #[test]
    fn walking_off_a_ledge_falls_without_an_impact_and_keeps_horizontal_speed() {
        let mut world = PhysicsWorld::new();
        let ledge = quad_mesh(
            &[
                [-10.0, 0.0, -10.0],
                [10.0, 0.0, -10.0],
                [10.0, 0.0, 1.0],
                [-10.0, 0.0, 1.0],
            ],
            &[0, 2, 1, 0, 3, 2],
        );
        world.set_world_mesh(WorldMeshId(0), &ledge, TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 1.2, 0.0));
        settle_on_floor(&mut world, &[h]);
        assert!(state(&world, h).grounded);
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 3.0)))
            .unwrap();
        let mut impacts = Vec::new();
        let mut left_ground = false;

        for _ in 0..40 {
            let tick = world
                .move_character(h, &idle(), &frictionless(), DT)
                .unwrap();
            world.step(DT);
            impacts.extend(tick.into_iter().filter(|i| i.speed > 1e-3));
            left_ground |= !state(&world, h).grounded;
        }

        let after = state(&world, h);
        assert!(left_ground, "walked off the edge: {after:?}");
        assert!(!after.grounded, "{after:?}");
        assert!(after.velocity.y < 0.0, "{:?}", after.velocity);
        assert!(
            (after.velocity.z - 3.0).abs() < 1e-2,
            "{:?}",
            after.velocity
        );
        assert!(impacts.is_empty(), "{impacts:?}");
    }

    #[test]
    fn upward_knockback_lifts_a_grounded_character_and_landing_reports_it() {
        let (mut world, h) = standing_on_floor();
        let floor = world
            .world_mesh_collider(WorldMeshId(0))
            .expect("floor registered");
        let start_y = state(&world, h).position.y;
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 5.0, 0.0)))
            .unwrap();

        let first = world
            .move_character(h, &idle(), &test_settings(), DT)
            .unwrap();
        world.step(DT);

        let lifted = state(&world, h);
        assert!(first.iter().all(|i| i.speed <= 1e-3), "{first:?}");
        assert!(!lifted.grounded, "{lifted:?}");
        assert!(lifted.position.y > start_y, "{lifted:?}");
        let impacts = run(&mut world, h, &test_settings(), 119);
        let end = state(&world, h);
        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert_eq!(impacts[0].collider, floor);
        assert!((impacts[0].speed - 5.0).abs() < 0.5, "{:?}", impacts[0]);
        assert!(end.grounded, "{end:?}");
    }

    fn strategy_settings() -> MoveSettings {
        MoveSettings {
            max_speed: 4.0,
            ground_accel: 360.0,
            friction: 60.0,
            stop_speed: 1.0,
            air_accel: 360.0,
            air_speed_cap: 6.0,
            gravity: Some(18.0),
            jump_speed: 8.0,
            max_velocity: 90.0,
            autohop: true,
            crouch_ticks: 0,
            prone_ticks: 0,
            lean_ticks: 0,
            push: None,
        }
    }

    /// Holds `command` for `ticks`, collecting impacts faster than 1 m/s.
    fn hold(
        world: &mut PhysicsWorld,
        handle: CharacterHandle,
        command: &CharacterCommand,
        ticks: usize,
    ) -> Vec<Impact> {
        let mut impacts = Vec::new();
        for _ in 0..ticks {
            let tick = world
                .move_character(handle, command, &strategy_settings(), DT)
                .expect("character is live");
            impacts.extend(tick.into_iter().filter(|i| i.speed > 1.0));
            world.step(DT);
        }
        impacts
    }

    #[test]
    fn walking_up_stairs_reaches_the_top_without_impacts() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(
            WorldMeshId(1),
            &stairs_mesh(5, 0.2, 0.3, 2.0, 4.0),
            TEST_TAG,
        );
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        let impacts = hold(&mut world, h, &forward, 75);

        let after = state(&world, h);
        assert!(impacts.is_empty(), "{impacts:?}");
        assert!(
            (after.position.y - (1.0 + 1.15)).abs() < 0.1,
            "{:?}",
            after.position
        );
        assert!(after.position.z > 2.0 + 4.0 * 0.3, "{:?}", after.position);
        assert!(after.grounded, "{after:?}");
    }

    fn searchlight_settings() -> MoveSettings {
        MoveSettings {
            max_speed: 6.0,
            ground_accel: 80.0,
            friction: 10.0,
            stop_speed: 1.0,
            air_accel: 20.0,
            air_speed_cap: 1.0,
            gravity: Some(18.0),
            jump_speed: 6.5,
            max_velocity: 90.0,
            autohop: false,
            crouch_ticks: 0,
            prone_ticks: 0,
            lean_ticks: 0,
            push: None,
        }
    }

    /// A character resting on the world at `at`, facing `yaw` and carrying `velocity`.
    fn resting_then_moving(
        world: &mut PhysicsWorld,
        at: Vec3,
        yaw: f32,
        velocity: Vec3,
    ) -> CharacterHandle {
        resting_then_moving_as(world, at, yaw, velocity, CharacterBody::default())
    }

    /// [`resting_then_moving`] for a character of `body`.
    fn resting_then_moving_as(
        world: &mut PhysicsWorld,
        at: Vec3,
        yaw: f32,
        velocity: Vec3,
        body: CharacterBody,
    ) -> CharacterHandle {
        let h = world.add_character(CharacterSpawn {
            position: at,
            yaw,
            pitch: 0.0,
            body,
        });
        settle_on_floor(world, &[h]);
        assert!(state(world, h).grounded, "resting before the test starts");
        world
            .queue_effect(h, CharacterEffect::AddVelocity(velocity))
            .unwrap();
        h
    }

    /// One tick of `command` at searchlight's settings: the state after it and its impacts.
    fn searchlight_tick(
        world: &mut PhysicsWorld,
        handle: CharacterHandle,
        command: &CharacterCommand,
    ) -> (CharacterState, Vec<Impact>) {
        let impacts = world
            .move_character(handle, command, &searchlight_settings(), DT)
            .expect("character is live");
        world.step(DT);
        let impacts = impacts.into_iter().filter(|i| i.speed > 1e-3).collect();
        (state(world, handle), impacts)
    }

    /// Walks down five `rise` m steps (0.3 m treads) from the top landing at 2, 4 and 6 m/s and
    /// from 20 start positions 1.37 cm apart, so the ticks meet the nosings at every phase.
    fn assert_descends_stairs_grounded(rise: f32) {
        for speed in [2.0, 4.0, 6.0] {
            for k in 0..20 {
                assert_descends_stairs_grounded_from(rise, speed, 4.0 + k as f32 * 0.0137);
            }
        }
    }

    /// Walks from the landing at `start_z` at `speed` facing -Z down to the bottom floor,
    /// asserting it is grounded after every tick and takes no impact.
    fn assert_descends_stairs_grounded_from(rise: f32, speed: f32, start_z: f32) {
        assert_body_descends_stairs_grounded_from(
            CharacterBody::default(),
            &searchlight_settings(),
            rise,
            speed,
            start_z,
        );
    }

    /// [`assert_descends_stairs_grounded_from`] for a character of `body` moving by `settings`,
    /// whose centre rests half its hull length above the surface it stands on.
    fn assert_body_descends_stairs_grounded_from(
        body: CharacterBody,
        settings: &MoveSettings,
        rise: f32,
        speed: f32,
        start_z: f32,
    ) {
        let half_length = body.standing.hull.length / 2.0;
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(
            WorldMeshId(1),
            &stairs_mesh(5, rise, 0.3, 2.0, 4.0),
            TEST_TAG,
        );
        let landing_y = 5.0 * rise + half_length;
        let h = resting_then_moving_as(
            &mut world,
            Vec3::new(0.0, landing_y + 0.05, start_z),
            std::f32::consts::PI,
            Vec3::new(0.0, 0.0, -speed),
            body,
        );
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };
        let what = format!("rise {rise}, {speed} m/s, start z {start_z}");
        let mut reached_the_bottom = false;

        for tick in 0..1500 {
            let impacts: Vec<Impact> = world
                .move_character(h, &forward, settings, DT)
                .expect("character is live")
                .into_iter()
                .filter(|i| i.speed > 1e-3)
                .collect();
            world.step(DT);
            let now = state(&world, h);

            assert!(now.grounded, "{what}, tick {tick}: airborne, {now:?}");
            assert!(
                impacts.is_empty(),
                "{what}, tick {tick}: {impacts:?}, {now:?}"
            );
            if now.position.z < 1.0 {
                reached_the_bottom = true;
                break;
            }
        }

        let end = state(&world, h);
        assert!(reached_the_bottom, "{what}: never got down: {end:?}");
        assert!(
            (end.position.y - half_length).abs() < 0.1,
            "{what}: standing on the bottom floor: {end:?}"
        );
    }

    #[test]
    fn walking_down_0_2_m_stairs_stays_grounded_without_impacts() {
        assert_descends_stairs_grounded(0.2);
    }

    #[test]
    fn walking_down_0_3_m_stairs_stays_grounded_without_impacts() {
        assert_descends_stairs_grounded(0.3);
    }

    #[test]
    fn walking_down_0_45_m_stairs_stays_grounded_without_impacts() {
        assert_descends_stairs_grounded(0.45);
    }

    fn body_of(shape: HullShape, radius: f32, length: f32, eye_height: f32) -> CharacterBody {
        CharacterBody {
            standing: Stature {
                hull: Hull {
                    shape,
                    radius,
                    length,
                },
                eye_height,
            },
            crouched: None,
            prone: None,
            lean: crate::movement::Lean::default(),
        }
    }

    /// Source's player: 0.81 m wide, 1.83 m tall, eye at 1.63 m.
    fn source_body() -> CharacterBody {
        body_of(HullShape::Capsule, 0.405, 1.83, 1.63)
    }

    /// Source's size with a flat base: its edges are rounded by 0.1 m.
    fn round_cylinder_body() -> CharacterBody {
        body_of(
            HullShape::RoundCylinder { rounding: 0.1 },
            0.405,
            1.83,
            1.63,
        )
    }

    /// A character of `body` settled on a floor 1.5 m before a `width` m wide, `height` m high
    /// doorway, sent through it at 4 m/s with no friction for 60 ticks (4 m).
    fn walk_at_a_doorway(
        body: CharacterBody,
        width: f32,
        height: f32,
    ) -> (Vec<Impact>, CharacterState) {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &doorway_mesh(width, height), TEST_TAG);
        let h = world.add_character(CharacterSpawn {
            position: Vec3::new(0.0, body.standing.hull.length / 2.0 + 0.2, -1.5),
            body,
            ..CharacterSpawn::from(Vec3::ZERO)
        });
        settle_on_floor(&mut world, &[h]);
        assert!(state(&world, h).grounded, "standing before the doorway");
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 4.0)))
            .unwrap();

        let impacts = run(&mut world, h, &frictionless(), 60);

        (impacts, state(&world, h))
    }

    fn walk_at_the_doorway(body: CharacterBody) -> (Vec<Impact>, CharacterState) {
        walk_at_a_doorway(body, 1.2, 1.9)
    }

    #[test]
    fn the_default_body_walks_through_a_0_7_m_doorway_without_impact() {
        let (impacts, end) = walk_at_a_doorway(CharacterBody::default(), 0.7, 2.5);

        assert!(impacts.is_empty(), "{impacts:?}");
        assert!(end.position.z > 1.0, "walked through: {end:?}");
    }

    #[test]
    fn a_0_81_m_wide_hull_is_blocked_by_a_0_7_m_doorway() {
        let (impacts, end) = walk_at_a_doorway(source_body(), 0.7, 2.5);

        // Wider than the opening, it meets both jambs: at most one impact each.
        assert!((1..=2).contains(&impacts.len()), "{impacts:?}");
        assert!(end.position.z < 0.0, "stopped before the wall: {end:?}");
    }

    #[test]
    fn a_round_cylinder_hull_walks_through_a_0_9_m_doorway_without_impact() {
        let (impacts, end) = walk_at_a_doorway(round_cylinder_body(), 0.9, 2.5);

        assert!(impacts.is_empty(), "{impacts:?}");
        assert!(end.position.z > 1.0, "walked through: {end:?}");
    }

    #[test]
    fn a_1_83_m_hull_walks_through_a_1_9_m_doorway_without_impact() {
        let (impacts, end) = walk_at_the_doorway(source_body());

        assert!(impacts.is_empty(), "{impacts:?}");
        assert!(end.position.z > 1.0, "walked through: {end:?}");
        assert!(end.grounded, "{end:?}");
    }

    #[test]
    fn a_2_3_m_hull_is_blocked_by_a_1_9_m_doorway_with_one_impact() {
        let tall = body_of(HullShape::Capsule, 0.3, 2.3, 1.15);

        let (impacts, end) = walk_at_the_doorway(tall);

        assert_eq!(impacts.len(), 1, "{impacts:?}");
        assert!(impacts[0].speed > 3.0, "{:?}", impacts[0]);
        assert!(end.position.z < 0.0, "stopped before the wall: {end:?}");
    }

    #[test]
    fn the_eye_sits_at_the_games_height_above_the_feet() {
        let cases = [
            source_body(),
            round_cylinder_body(),
            body_of(HullShape::Capsule, 0.3, 2.3, 2.0),
        ];
        for body in cases {
            let Stature { hull, eye_height } = body.standing;
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            let h = world.add_character(CharacterSpawn {
                position: Vec3::new(0.0, hull.length / 2.0 + 0.2, 0.0),
                body,
                ..CharacterSpawn::from(Vec3::ZERO)
            });

            settle_on_floor(&mut world, &[h]);

            let rest = state(&world, h);
            assert!(rest.grounded, "{body:?}: {rest:?}");
            assert!(
                (rest.position.y + rest.eye.y - eye_height).abs() < 5e-4,
                "{body:?}: the eye is {eye_height} m above the floor, got {rest:?}"
            );
            assert!(
                (rest.eye.y - (eye_height - hull.length / 2.0 - crate::movement::SKIN)).abs()
                    < 1e-4
                    && rest.eye.x == 0.0
                    && rest.eye.z == 0.0,
                "{body:?}: eye offset from the centre, {:?}",
                rest.eye
            );
        }
    }

    #[test]
    fn a_fresh_character_has_its_eye_before_any_step() {
        let cases = [
            (CharacterBody::default(), -crate::movement::SKIN),
            (source_body(), 1.63 - 0.915 - crate::movement::SKIN),
            (round_cylinder_body(), 1.63 - 0.915 - crate::movement::SKIN),
            (
                body_of(HullShape::Capsule, 0.3, 2.3, 2.0),
                2.0 - 1.15 - crate::movement::SKIN,
            ),
        ];
        for (body, offset) in cases {
            let mut world = PhysicsWorld::new();

            let h = world.add_character(CharacterSpawn {
                body,
                ..CharacterSpawn::from(Vec3::new(0.0, 5.0, 0.0))
            });

            let fresh = state(&world, h);
            assert!(
                (fresh.eye.y - offset).abs() < 1e-4 && fresh.eye.x == 0.0 && fresh.eye.z == 0.0,
                "{body:?}: eye offset {offset} before any step, got {:?}",
                fresh.eye
            );
        }
    }

    #[test]
    fn two_characters_of_different_bodies_each_rest_at_their_own_height_and_eye() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let tall = world.add_character(CharacterSpawn {
            body: CharacterBody::default(),
            ..CharacterSpawn::from(Vec3::new(-3.0, 1.35, 0.0))
        });
        let short = world.add_character(CharacterSpawn {
            body: source_body(),
            ..CharacterSpawn::from(Vec3::new(3.0, 1.1, 0.0))
        });

        settle_on_floor(&mut world, &[tall, short]);

        let (tall, short) = (state(&world, tall), state(&world, short));
        assert!(tall.grounded && short.grounded, "{tall:?} {short:?}");
        assert!((tall.position.y - 1.15).abs() < 0.05, "{tall:?}");
        assert!((short.position.y - 0.915).abs() < 0.05, "{short:?}");
        assert!(
            (tall.eye.y + crate::movement::SKIN).abs() < 1e-4,
            "{tall:?}"
        );
        assert!(
            (short.eye.y - (0.715 - crate::movement::SKIN)).abs() < 1e-4,
            "{short:?}"
        );
    }

    #[test]
    fn the_default_body_is_todays_capsule_and_eye() {
        let body = CharacterBody::default();
        let (world, h) = standing_on_floor();

        assert_eq!(
            body.standing,
            Stature {
                hull: Hull {
                    shape: HullShape::Capsule,
                    radius: 0.3,
                    length: 2.3,
                },
                eye_height: 1.15,
            }
        );
        assert_eq!(CharacterSpawn::from(Vec3::ONE).body, body);
        let rest = state(&world, h);
        assert!(
            (rest.eye - Vec3::new(0.0, -crate::movement::SKIN, 0.0)).length() < 1e-4,
            "eye a skin below the centre, {:?}",
            rest.eye
        );
    }

    #[test]
    fn round_cylinder_hull_walks_down_0_3_m_stairs_grounded() {
        for speed in [2.0, 4.0, 6.0] {
            for k in 0..20 {
                assert_body_descends_stairs_grounded_from(
                    round_cylinder_body(),
                    &searchlight_settings(),
                    0.3,
                    speed,
                    4.0 + k as f32 * 0.0137,
                );
            }
        }
    }

    /// A round-cylinder character dropped 0.05 m above a 0.3 m high step whose front edge is at
    /// z = 1, with its centre `past` m beyond that edge, idling for 120 ticks.
    fn idle_past_a_nosing(past: f32) -> CharacterState {
        let (mut world, h) = round_cylinder_on_a_nosing(past);

        for _ in 0..120 {
            searchlight_tick(&mut world, h, &idle());
        }

        state(&world, h)
    }

    /// The settled round-cylinder character of [`idle_past_a_nosing`], before its idle ticks.
    fn round_cylinder_on_a_nosing(past: f32) -> (PhysicsWorld, CharacterHandle) {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-3.0, 4.0, 0.3), TEST_TAG);
        let h = resting_then_moving_as(
            &mut world,
            Vec3::new(0.0, 0.3 + 0.915 + 0.05, 1.0 + past),
            0.0,
            Vec3::ZERO,
            round_cylinder_body(),
        );
        (world, h)
    }

    #[test]
    fn round_cylinder_hull_stands_on_a_nosing_within_its_flat_base() {
        let past = 0.25;

        let end = idle_past_a_nosing(past);

        assert!(end.grounded, "{end:?}");
        assert!(
            (end.position.y - (0.3 + 0.915)).abs() < 0.03,
            "still on the step top, its flat base over the nosing: {end:?}"
        );
        assert!(
            (end.position.z - (1.0 + past)).abs() < 0.01,
            "did not roll off the nosing: {end:?}"
        );
    }

    /// Drops the round-cylinder character nominally `past` m past the nosing and idles it for
    /// 120 ticks, asserting grounded and no impact on every tick after it lands; returns its
    /// distance past the nosing on the landing tick, checked against `window`, and the end state.
    fn round_cylinder_idles_past_a_nosing(
        past: f32,
        window: std::ops::Range<f32>,
    ) -> (f32, CharacterState) {
        let (mut world, h, landed, ticks) =
            land_on_a_nosing(round_cylinder_body(), 0.3 + 0.915 + 0.05, past, window);

        for tick in ticks..120 {
            let (now, impacts) = searchlight_tick(&mut world, h, &idle());

            assert!(now.grounded, "tick {tick}: airborne, {now:?}");
            assert!(impacts.is_empty(), "tick {tick}: {impacts:?}, {now:?}");
        }

        (landed, state(&world, h))
    }

    #[test]
    fn round_cylinder_hull_rolls_off_past_its_flat_base() {
        // Its flat base reaches 0.376 m; a capsule-formula margin would be 0.286 m.
        let (_, end) = round_cylinder_idles_past_a_nosing(0.39, 0.377..0.5);

        assert!(
            (end.position.y - 0.915).abs() < 0.03,
            "rolled onto the floor, not resting on the rim at 1.17: {end:?}"
        );
    }

    #[test]
    fn round_cylinder_hull_stays_between_a_capsules_margin_and_its_flat_base() {
        let (settled, end) = round_cylinder_idles_past_a_nosing(0.36, 0.287..0.376);

        assert!(end.position.y > 1.1, "still on the step: {end:?}");
        assert!(
            (end.position.z - (1.0 + settled)).abs() < 0.01,
            "did not roll: {end:?}"
        );
    }

    fn add_with_body(body: CharacterBody) {
        let mut world = PhysicsWorld::new();
        world.add_character(CharacterSpawn {
            body,
            ..CharacterSpawn::from(Vec3::new(0.0, 5.0, 0.0))
        });
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_zero_radius() {
        add_with_body(body_of(HullShape::Capsule, 0.0, 1.83, 1.63));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_negative_radius() {
        add_with_body(body_of(HullShape::Capsule, -0.3, 1.83, 1.63));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_zero_length() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: 0.1 },
            0.3,
            0.0,
            0.0,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_negative_length() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: 0.1 },
            0.3,
            -1.83,
            1.0,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_an_infinite_radius() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: 0.1 },
            f32::INFINITY,
            1.83,
            1.63,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_an_infinite_length() {
        add_with_body(body_of(HullShape::Capsule, 0.405, f32::INFINITY, 1.63));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_capsule_as_long_as_its_diameter() {
        add_with_body(body_of(HullShape::Capsule, 0.4, 0.8, 0.5));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_capsule_shorter_than_its_diameter() {
        add_with_body(body_of(HullShape::Capsule, 0.4, 0.5, 0.3));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_zero_rounding() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: 0.0 },
            0.405,
            1.83,
            1.63,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_negative_rounding() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: -0.1 },
            0.405,
            1.83,
            1.63,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_rounding_beyond_the_radius() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: 0.5 },
            0.405,
            1.83,
            1.63,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_hull_is_refused_with_a_round_cylinder_as_long_as_its_rounding_diameter() {
        add_with_body(body_of(
            HullShape::RoundCylinder { rounding: 0.3 },
            0.3,
            0.6,
            0.5,
        ));
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_crouched_hull_is_refused() {
        let mut body = crouching_body();
        body.crouched = Some(Stature {
            hull: Hull {
                shape: HullShape::Capsule,
                radius: 0.38,
                length: 0.6,
            },
            eye_height: 0.5,
        });

        add_with_body(body);
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn a_prone_hull_that_is_not_a_capsule_is_refused() {
        let mut body = prone_body();
        body.prone = Some(Stature {
            hull: Hull {
                shape: HullShape::RoundCylinder { rounding: 0.2 },
                radius: 0.3,
                length: 1.8,
            },
            eye_height: 0.35,
        });

        add_with_body(body);
    }

    #[test]
    #[should_panic(expected = "hull")]
    fn an_impossible_prone_hull_is_refused() {
        let mut body = prone_body();
        body.prone = Some(Stature {
            hull: Hull {
                shape: HullShape::Capsule,
                radius: 0.3,
                length: 0.5,
            },
            eye_height: 0.35,
        });

        add_with_body(body);
    }

    #[test]
    #[should_panic(expected = "prone")]
    fn a_body_that_goes_prone_but_cannot_crouch_is_refused() {
        let body = CharacterBody {
            crouched: None,
            ..prone_body()
        };

        add_with_body(body);
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_negative_upright_distance() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(-0.1, 0.2),
                    prone: reach(0.1, 0.3),
                    head_radius: 0.1,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_negative_prone_distance() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(0.3, 0.2),
                    prone: reach(-0.1, 0.3),
                    head_radius: 0.1,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_non_finite_distance() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(f32::INFINITY, 0.2),
                    prone: reach(0.1, 0.3),
                    head_radius: 0.1,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_non_finite_upright_roll() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(0.3, f32::NAN),
                    prone: reach(0.1, 0.3),
                    head_radius: 0.1,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_non_finite_prone_roll() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(0.3, 0.2),
                    prone: reach(0.1, f32::INFINITY),
                    head_radius: 0.1,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_negative_head_radius() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(0.3, 0.2),
                    prone: reach(0.1, 0.3),
                    head_radius: -0.1,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_non_finite_head_radius() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(0.3, 0.2),
                    prone: reach(0.1, 0.3),
                    head_radius: f32::NAN,
                }
            },
            ..source_body()
        });
    }

    #[test]
    #[should_panic(expected = "lean")]
    fn an_impossible_lean_is_refused_with_a_reach_and_no_head_radius() {
        add_with_body(CharacterBody {
            lean: {
                let reach = |distance, roll| crate::movement::LeanReach { distance, roll };
                crate::movement::Lean {
                    upright: reach(0.3, 0.2),
                    prone: reach(0.1, 0.3),
                    head_radius: 0.0,
                }
            },
            ..source_body()
        });
    }

    #[test]
    fn a_lean_with_no_reach_needs_no_head_radius() {
        add_with_body(CharacterBody {
            lean: crate::movement::Lean::default(),
            ..source_body()
        });
    }

    #[test]
    fn a_hull_at_the_limits_is_accepted() {
        let at_the_limits = [
            body_of(HullShape::Capsule, 0.4, 0.81, 0.5),
            body_of(
                HullShape::RoundCylinder { rounding: 0.405 },
                0.405,
                1.83,
                1.63,
            ),
            body_of(
                HullShape::RoundCylinder { rounding: 0.001 },
                0.405,
                1.83,
                1.63,
            ),
            body_of(HullShape::RoundCylinder { rounding: 0.3 }, 0.3, 0.61, 0.5),
        ];

        for body in at_the_limits {
            add_with_body(body);
        }
    }

    /// A rectangle spanning x in [-10, 10] and z in [`z_from`, `z_to`] at height `y`, facing up.
    fn level_strip(y: f32, z_from: f32, z_to: f32) -> WorldMesh {
        quad_mesh(
            &[
                [-10.0, y, z_from],
                [10.0, y, z_from],
                [10.0, y, z_to],
                [-10.0, y, z_to],
            ],
            &[0, 2, 1, 0, 3, 2],
        )
    }

    #[test]
    fn walker_with_its_centre_over_a_ledge_edge_stays_grounded() {
        // Floor to z = 0.9, then a lip 6 cm lower to z = 1.0, then void.
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &level_strip(0.0, -10.0, 0.9), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &level_strip(-0.06, 0.9, 1.0), TEST_TAG);
        let h = world.add_character(Vec3::new(0.0, 1.2, 0.6));
        settle_on_floor(&mut world, &[h]);
        let resting = state(&world, h);
        assert!(resting.grounded);
        // One tick that carries the centre 0.2 m past the lip's edge: the rim there hangs
        // 0.14 m above the lip, more than the 0.1 m `GROUND_SNAP`, so only the ground
        // query keeps the walker standing.
        let past_the_edge = 1.2;
        let speed = (past_the_edge - resting.position.z) / DT;
        let lunge = MoveSettings {
            max_speed: speed,
            ground_accel: 2.0 * speed / DT,
            friction: 0.0,
            ..test_settings()
        };
        let carry = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        let impacts = world
            .move_character(h, &carry, &lunge, DT)
            .expect("character is live");
        world.step(DT);

        let now = state(&world, h);
        assert!(
            (now.position.z - past_the_edge).abs() < 1e-3,
            "carried over the edge: {now:?}"
        );
        assert!(now.grounded, "{now:?}");
        assert!(impacts.is_empty(), "{impacts:?}");
        // Rim resting on the lip's edge a skin's width away, 6 cm below the floor:
        // -0.06 + 0.85 + sqrt((0.3 + 0.0115)^2 - 0.2^2) = 1.029. Lowering onto the lip's plane
        // instead would end near 1.09.
        assert!(
            (1.015..1.05).contains(&now.position.y),
            "lowered until the capsule meets the lip's edge: {now:?}"
        );
    }

    #[test]
    fn walking_off_a_drop_taller_than_the_step_height_falls() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-6.0, 6.0, 0.6), TEST_TAG);
        let floor = world
            .world_mesh_collider(WorldMeshId(0))
            .expect("floor registered");
        let platform_y = 0.6 + 1.15;
        let h = resting_then_moving(
            &mut world,
            Vec3::new(0.0, platform_y + 0.05, -3.0),
            0.0,
            Vec3::new(0.0, 0.0, 6.0),
        );
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };
        let mut left_the_ground_at = None;
        let mut impacts = Vec::new();

        for _ in 0..90 {
            let (now, tick_impacts) = searchlight_tick(&mut world, h, &forward);
            impacts.extend(tick_impacts);
            if left_the_ground_at.is_none() && !now.grounded {
                left_the_ground_at = Some(now);
            }
        }

        let left = left_the_ground_at.expect("walked off a 0.6 m drop and never fell");
        assert!(
            left.position.z <= 0.3 + 0.1 + 1e-3,
            "airborne within a tick of the capsule clearing the edge: {left:?}"
        );
        assert!(
            left.position.y > platform_y - 0.2,
            "not lowered down the drop before falling: {left:?}"
        );
        let landing = impacts
            .iter()
            .find(|i| i.collider == floor)
            .expect("the fall lands on the floor with an impact");
        assert!(landing.speed > 3.0, "{landing:?}");
    }

    #[test]
    fn jumping_on_a_stair_is_airborne_on_that_tick() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(
            WorldMeshId(1),
            &stairs_mesh(5, 0.2, 0.3, 2.0, 4.0),
            TEST_TAG,
        );
        let h = resting_then_moving(
            &mut world,
            Vec3::new(0.0, 1.0 + 1.15 + 0.05, 3.3),
            std::f32::consts::PI,
            Vec3::ZERO,
        );
        let before = state(&world, h);
        let jump = CharacterCommand {
            forward: 1.0,
            jump: true,
            ..idle()
        };

        let (after, _) = searchlight_tick(&mut world, h, &jump);

        assert!(!after.grounded, "{after:?}");
        assert!(
            (after.velocity.y - (6.5 - 18.0 * DT)).abs() < 0.05,
            "{:?}",
            after.velocity
        );
        assert!(after.position.y > before.position.y, "{before:?} {after:?}");
    }

    #[test]
    fn crossing_a_seam_between_two_meshes_stays_grounded() {
        for offset in 0..10 {
            let mut world = PhysicsWorld::new();
            for (id, mesh) in seam_floor_meshes(0.025).iter().enumerate() {
                world.set_world_mesh(WorldMeshId(id as u64), mesh, TEST_TAG);
            }
            let start = Vec3::new(0.0, 1.2, -1.5 + offset as f32 * 0.01);
            let h = resting_then_moving(&mut world, start, 0.0, Vec3::new(0.0, 0.0, 6.0));
            let forward = CharacterCommand {
                forward: 1.0,
                ..idle()
            };

            for tick in 0..30 {
                let (now, impacts) = searchlight_tick(&mut world, h, &forward);

                assert!(
                    now.grounded,
                    "offset {offset}, tick {tick}: airborne, {now:?}"
                );
                assert!(
                    impacts.is_empty(),
                    "offset {offset}, tick {tick}: {impacts:?}"
                );
            }
            assert!(state(&world, h).position.z > 1.0, "crossed the seam");
        }
    }

    /// Where a settled capsule's centre sits on level ground at y = 0.
    fn rest_height_on_floor() -> f32 {
        let (world, h) = standing_on_floor();
        state(&world, h).position.y
    }

    /// Forward for `ticks`, asserting after every tick: grounded, within 1.5 cm of the floor rest
    /// height (contact noise on plain floor is about 3 mm), vertical speed
    /// under 1 cm/s and no impact.
    fn assert_walk_stays_grounded_and_level(
        world: &mut PhysicsWorld,
        h: CharacterHandle,
        ticks: usize,
        what: &str,
    ) {
        let rest = rest_height_on_floor();
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };
        for tick in 0..ticks {
            let (now, impacts) = searchlight_tick(world, h, &forward);

            assert!(now.grounded, "{what}, tick {tick}: airborne, {now:?}");
            assert!(
                (now.position.y - rest).abs() < 0.015,
                "{what}, tick {tick}: not level (rest {rest}), {now:?}"
            );
            assert!(
                now.velocity.y.abs() < 0.01,
                "{what}, tick {tick}: gained vertical speed, {now:?}"
            );
            assert!(
                impacts.is_empty(),
                "{what}, tick {tick}: {impacts:?}, {now:?}"
            );
        }
    }

    #[test]
    fn crossing_a_seam_between_two_meshes_keeps_the_walker_level() {
        for offset in 0..10 {
            let mut world = PhysicsWorld::new();
            for (id, mesh) in seam_floor_meshes(0.025).iter().enumerate() {
                world.set_world_mesh(WorldMeshId(id as u64), mesh, TEST_TAG);
            }
            let start = Vec3::new(0.0, 1.2, -1.5 + offset as f32 * 0.01);
            let h = resting_then_moving(&mut world, start, 0.0, Vec3::new(0.0, 0.0, 6.0));

            assert_walk_stays_grounded_and_level(
                &mut world,
                h,
                30,
                &format!("start offset {offset}"),
            );

            assert!(state(&world, h).position.z > 1.0, "crossed the seam");
        }
    }

    #[test]
    fn walking_along_a_seam_with_the_centre_over_the_gap_stays_grounded_and_level() {
        let mut world = PhysicsWorld::new();
        for (id, mesh) in seam_floor_meshes(0.025).iter().enumerate() {
            world.set_world_mesh(WorldMeshId(id as u64), mesh, TEST_TAG);
        }
        // Yaw pi/2 faces +X, along the seam.
        let h = resting_then_moving(
            &mut world,
            Vec3::new(-1.0, 1.2, 0.0),
            std::f32::consts::FRAC_PI_2,
            Vec3::new(6.0, 0.0, 0.0),
        );

        assert_walk_stays_grounded_and_level(&mut world, h, 20, "along the seam");

        let end = state(&world, h).position;
        assert!(end.x > 0.9, "walked about 2 m along the seam: {end:?}");
        assert!(end.z.abs() < 0.05, "stayed over the gap: {end:?}");
    }

    #[test]
    fn walking_down_stairs_diagonally_stays_grounded_without_impacts() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(
            WorldMeshId(1),
            &stairs_mesh(5, 0.3, 0.3, 2.0, 4.0),
            TEST_TAG,
        );
        // Yaw 5/4 pi heads toward -Z and -X at 45 degrees to the stairs.
        let yaw = std::f32::consts::PI * 1.25;
        let (sin, cos) = yaw.sin_cos();
        let h = resting_then_moving(
            &mut world,
            Vec3::new(3.0, 5.0 * 0.3 + 1.15 + 0.05, 6.5),
            yaw,
            Vec3::new(sin, 0.0, cos) * 6.0,
        );
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };
        let mut reached_the_bottom = false;

        for tick in 0..200 {
            let (now, impacts) = searchlight_tick(&mut world, h, &forward);

            assert!(now.grounded, "tick {tick}: airborne, {now:?}");
            assert!(impacts.is_empty(), "tick {tick}: {impacts:?}, {now:?}");
            if now.position.z < 1.0 {
                reached_the_bottom = true;
                break;
            }
        }

        let end = state(&world, h);
        assert!(reached_the_bottom, "never got down: {end:?}");
        assert!(
            (end.position.y - rest_height_on_floor()).abs() < 0.1,
            "standing on the bottom floor: {end:?}"
        );
    }

    #[test]
    fn walking_off_a_ledge_within_the_step_height_steps_down_without_impact() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-6.0, 6.0, 0.4), TEST_TAG);
        let h = resting_then_moving(
            &mut world,
            Vec3::new(0.0, 0.4 + 1.15 + 0.05, -3.0),
            0.0,
            Vec3::new(0.0, 0.0, 6.0),
        );
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        for tick in 0..60 {
            let (now, impacts) = searchlight_tick(&mut world, h, &forward);

            assert!(now.grounded, "tick {tick}: airborne, {now:?}");
            assert!(impacts.is_empty(), "tick {tick}: {impacts:?}, {now:?}");
        }

        let end = state(&world, h);
        assert!(end.position.z > 2.0, "walked well past the edge: {end:?}");
        assert!(
            (end.position.y - rest_height_on_floor()).abs() < 0.02,
            "stepped down onto the floor: {end:?}"
        );
    }

    /// A 0.3 m step over a floor, nosing at z = 1, with a settled walker whose centre is `past` m
    /// beyond the nosing, placed with its rim just above the nosing (0.85 + sqrt((0.3 + 0.0115)^2
    /// - past^2) above the step top).
    fn walker_on_a_nosing(past: f32) -> (PhysicsWorld, CharacterHandle) {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-3.0, 4.0, 0.3), TEST_TAG);
        let on_the_nosing_y = 0.3 + 0.85 + (0.3115_f32 * 0.3115 - past * past).sqrt();
        let h = resting_then_moving(
            &mut world,
            Vec3::new(0.0, on_the_nosing_y + 0.003, 1.0 + past),
            0.0,
            Vec3::ZERO,
        );
        (world, h)
    }

    /// [`walker_on_a_nosing`] after 120 idle ticks.
    fn idle_on_a_nosing(past: f32) -> CharacterState {
        let (mut world, h) = walker_on_a_nosing(past);

        for _ in 0..120 {
            searchlight_tick(&mut world, h, &idle());
        }
        state(&world, h)
    }

    #[test]
    fn an_idle_walker_within_the_flat_base_stays_on_a_nosing() {
        let end = idle_on_a_nosing(0.1);

        assert!(end.grounded, "{end:?}");
        assert!(
            (end.position.y - (0.3 + 1.15)).abs() < 0.03,
            "still on the step top: {end:?}"
        );
    }

    #[test]
    fn an_idle_walker_past_the_flat_base_rolls_off_a_nosing() {
        for past in [0.22, 0.25, 0.28] {
            let (mut world, h) = walker_on_a_nosing(past);

            for tick in 0..120 {
                let (now, impacts) = searchlight_tick(&mut world, h, &idle());

                assert!(
                    now.grounded,
                    "{past} m past, tick {tick}: airborne, {now:?}"
                );
                assert!(
                    impacts.is_empty(),
                    "{past} m past, tick {tick}: {impacts:?}, {now:?}"
                );
            }

            let end = state(&world, h);
            assert!(
                (end.position.y - rest_height_on_floor()).abs() < 0.03,
                "{past} m past: stands on the lower floor: {end:?}"
            );
            assert!(
                (1.31..1.45).contains(&end.position.z),
                "{past} m past: rolled off just clear of the step's foot: {end:?}"
            );
            assert!(
                end.velocity.with_y(0.0).length() < 0.01,
                "{past} m past: the top-up moves the position, not the velocity: {end:?}"
            );
        }
    }

    #[test]
    fn a_walker_walking_back_onto_the_step_from_a_perch_reports_no_impact() {
        for past in [0.213, 0.223, 0.258] {
            for speed in [0.25, 1.0, 3.0] {
                for yaw in [std::f32::consts::PI, 3.0 * std::f32::consts::FRAC_PI_4] {
                    let (mut world, h, landed, _) = land_on_a_nosing(
                        CharacterBody::default(),
                        capsule_on_the_nosing_y(past),
                        past,
                        past..past + 0.02,
                    );
                    assert!(landed > 0.2121, "perched past the margin: {landed}");
                    world
                        .queue_effect(h, CharacterEffect::SetLook { yaw, pitch: 0.0 })
                        .unwrap();
                    let settings = MoveSettings {
                        max_speed: speed,
                        ..searchlight_settings()
                    };
                    let forward = CharacterCommand {
                        forward: 1.0,
                        ..idle()
                    };
                    let start = state(&world, h).position;

                    for tick in 0..30 {
                        let impacts = world
                            .move_character(h, &forward, &settings, DT)
                            .expect("character is live");
                        world.step(DT);

                        let impacts: Vec<_> =
                            impacts.into_iter().filter(|i| i.speed > 1e-3).collect();
                        assert!(
                            impacts.is_empty(),
                            "{past} m past, {speed} m/s, yaw {yaw}, tick {tick}: {impacts:?}"
                        );
                    }

                    let end = state(&world, h);
                    assert!(
                        end.position.y > 0.3 + 1.0 && end.position.z < start.z,
                        "{past} m past, {speed} m/s, yaw {yaw}: walked back onto the step top: \
                         {start:?} to {end:?}"
                    );
                }
            }
        }
    }

    /// Drops a character of `body` from `y` onto the 0.3 m step of [`walker_on_a_nosing`] with its
    /// centre nominally `past` m beyond the nosing, idling until its first grounded tick. Returns
    /// the world, the character, its distance past the nosing on that tick (checked against
    /// `window`: a walker that perches can already be rolling off by the time it has settled) and
    /// the ticks run.
    fn land_on_a_nosing(
        body: CharacterBody,
        y: f32,
        past: f32,
        window: std::ops::Range<f32>,
    ) -> (PhysicsWorld, CharacterHandle, f32, usize) {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-3.0, 4.0, 0.3), TEST_TAG);
        let h = world.add_character(CharacterSpawn {
            position: Vec3::new(0.0, y, 1.0 + past),
            yaw: 0.0,
            pitch: 0.0,
            body,
        });

        for tick in 1..=60 {
            let (now, _) = searchlight_tick(&mut world, h, &idle());
            if now.grounded {
                let landed = now.position.z - 1.0;
                assert!(
                    window.contains(&landed),
                    "landed {landed} m past, not in {window:?}"
                );
                return (world, h, landed, tick);
            }
        }
        panic!("never landed");
    }

    /// The capsule's rest height with its rim just above the nosing, `past` m beyond it.
    fn capsule_on_the_nosing_y(past: f32) -> f32 {
        0.3 + 0.85 + (0.3115_f32 * 0.3115 - past * past).sqrt() + 0.003
    }

    /// The perch margin is the flat base radius, 0.3 * sin 45 = 0.2121 m. The outside case lands
    /// between it and 0.3115 * sin 45 = 0.2203 m, where a rule keyed to the nosing's normal being
    /// non-walkable would start rolling, so only the flat base separates the two. Landing drifts
    /// a walker about 4.5 mm outward, so the distance is read on the landing tick.
    #[test]
    fn the_perch_margin_is_the_flat_base_radius() {
        let (mut inside_world, inside_h, inside_past, inside_ticks) = land_on_a_nosing(
            CharacterBody::default(),
            capsule_on_the_nosing_y(0.200),
            0.200,
            0.19..0.2121,
        );
        let (mut outside_world, outside_h, outside_past, outside_ticks) = land_on_a_nosing(
            CharacterBody::default(),
            capsule_on_the_nosing_y(0.213),
            0.213,
            0.2121..0.2203,
        );

        for _ in inside_ticks..120 {
            searchlight_tick(&mut inside_world, inside_h, &idle());
        }
        for _ in outside_ticks..120 {
            searchlight_tick(&mut outside_world, outside_h, &idle());
        }

        let inside = state(&inside_world, inside_h);
        let outside = state(&outside_world, outside_h);
        assert!(
            inside.position.y > 0.3 + 1.0 && (inside.position.z - (1.0 + inside_past)).abs() < 0.01,
            "inside the flat base: still perched on the nosing: {inside:?}"
        );
        assert!(
            (outside.position.y - rest_height_on_floor()).abs() < 0.03,
            "{outside_past} m past, outside the flat base: rolled onto the floor: {outside:?}"
        );
    }

    #[test]
    fn walking_down_stairs_slowly_stays_grounded_without_impacts() {
        for rise in [0.2, 0.3, 0.45] {
            for speed in [0.25, 0.5, 1.0, 1.5] {
                // Slow walkers take many ticks, so fewer phases; the faster runs take 10.
                let phases = if speed < 1.0 { 2 } else { 10 };
                let settings = MoveSettings {
                    max_speed: speed,
                    ..searchlight_settings()
                };
                for k in 0..phases {
                    assert_body_descends_stairs_grounded_from(
                        CharacterBody::default(),
                        &settings,
                        rise,
                        speed,
                        3.4 + k as f32 * 0.0137 * (20 / phases) as f32,
                    );
                }
            }
        }
    }

    #[test]
    fn a_walker_against_a_steep_face_is_not_pushed() {
        let rise = 60.0_f32.to_radians().tan();
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        // A 60 degree face rising from the floor at z = 1; the capsule's rounded base meets it
        // at z = 0.820, counting the skin offset.
        world.set_world_mesh(
            WorldMeshId(1),
            &slope_mesh(1.0, 0.0, 3.0, 2.0 * rise),
            TEST_TAG,
        );
        let h = resting_then_moving(
            &mut world,
            Vec3::new(0.0, rest_height_on_floor(), 0.84),
            0.0,
            Vec3::ZERO,
        );
        let settled = state(&world, h).position;

        for tick in 0..120 {
            let (now, impacts) = searchlight_tick(&mut world, h, &idle());

            assert!(now.grounded, "tick {tick}: airborne, {now:?}");
            assert!(impacts.is_empty(), "tick {tick}: {impacts:?}, {now:?}");
            assert!(
                (now.position - settled).length() < 0.002,
                "tick {tick}: pushed off the settled {settled:?}: {now:?}"
            );
        }
    }

    /// A floor and a face of `degrees` rising toward -Z from it at z = 0, and a walker spawned
    /// a hair above the face at x = -5 (clear of the quad's diagonal), z = -2.
    fn walker_on_a_face(degrees: f32) -> (PhysicsWorld, CharacterHandle) {
        let angle = degrees.to_radians();
        let rise = angle.tan();
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(
            WorldMeshId(1),
            &slope_mesh(-4.0, 4.0 * rise, 0.0, 0.0),
            TEST_TAG,
        );
        let surface = 2.0 * rise;
        let y = surface + 0.3115 / angle.cos() + 0.55 + 0.002;
        let h = world.add_character(Vec3::new(-5.0, y, -2.0));
        (world, h)
    }

    /// Z below which a walker is still over the face, not yet on the floor.
    const OVER_THE_FACE_Z: f32 = -0.35;

    #[test]
    fn an_idle_walker_on_a_steep_face_slides_down_it() {
        for degrees in [46.0_f32, 50.0, 60.0] {
            let (mut world, h) = walker_on_a_face(degrees);
            let mut ticks_over_the_face = 0;

            for tick in 0..120 {
                let (now, _) = searchlight_tick(&mut world, h, &idle());

                if now.position.z < OVER_THE_FACE_Z {
                    ticks_over_the_face += 1;
                    assert!(
                        !now.grounded,
                        "{degrees} degrees, tick {tick}: grounded on the face, {now:?}"
                    );
                }
            }

            let end = state(&world, h);
            assert!(
                ticks_over_the_face > 0,
                "{degrees} degrees: never on the face"
            );
            assert!(end.grounded, "{degrees} degrees: {end:?}");
            assert!(end.position.z > 0.0, "{degrees} degrees: {end:?}");
            assert!(
                (end.position.y - rest_height_on_floor()).abs() < 0.02,
                "{degrees} degrees: ends on the floor, {end:?}"
            );
        }
    }

    #[test]
    fn an_idle_walker_stands_on_a_44_degree_slope() {
        let (mut world, h) = walker_on_a_face(44.0);
        let mut settled = None;

        for tick in 0..120 {
            let (now, _) = searchlight_tick(&mut world, h, &idle());

            assert!(
                tick == 0 || now.grounded,
                "44 degrees, tick {tick}: airborne, {now:?}"
            );
            // An early tick pops an idle walker on a 40-44 degree slope, so stillness is
            // measured from after it.
            if tick == 30 {
                settled = Some(now.position);
            }
        }

        let settled = settled.expect("tick 30 ran");
        let held = state(&world, h);
        assert!(
            held.position.distance(settled) < 0.005,
            "44 degrees: crept from {settled:?}, {held:?}"
        );
        assert!(
            held.position.z < OVER_THE_FACE_Z,
            "44 degrees: slid off, {held:?}"
        );
    }

    #[test]
    fn a_walker_cannot_walk_up_a_60_degree_face() {
        let rise = 60.0_f32.to_radians().tan();
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(
            WorldMeshId(1),
            &slope_mesh(1.0, 0.0, 3.0, 2.0 * rise),
            TEST_TAG,
        );
        let rest = rest_height_on_floor();
        let h = resting_then_moving(&mut world, Vec3::new(0.0, rest, 0.0), 0.0, Vec3::ZERO);
        let forward = CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        };
        let mut highest = rest;

        for tick in 0..60 {
            let (now, _) = searchlight_tick(&mut world, h, &forward);

            highest = highest.max(now.position.y);
            assert!(now.grounded, "tick {tick}: airborne, {now:?}");
            assert!(
                (now.position.y - rest).abs() < 0.01,
                "tick {tick}: off the floor height, {now:?}"
            );
        }

        assert!(
            highest <= rest + crate::movement::STEP_HEIGHT,
            "climbed to {highest} from {rest}"
        );
        let end = state(&world, h);
        assert!(end.position.z > 0.75, "never reached the face: {end:?}");
    }

    #[test]
    fn an_idle_walker_past_its_flat_base_on_a_cliff_edge_falls() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-3.0, 3.0, 2.0), TEST_TAG);
        let y = 2.0 + 0.85 + (0.3115_f32 * 0.3115 - 0.25 * 0.25).sqrt() + 0.003;
        let h = world.add_character(Vec3::new(0.0, y, 0.25));

        for _ in 0..120 {
            searchlight_tick(&mut world, h, &idle());
        }

        let end = state(&world, h);
        assert!(end.grounded, "{end:?}");
        assert!(
            (end.position.y - rest_height_on_floor()).abs() < 0.02,
            "stands on the floor below, not the edge: {end:?}"
        );
    }

    #[test]
    fn running_off_a_plateau_onto_a_60_degree_slope_goes_airborne_and_keeps_its_speed() {
        const PLATEAU: f32 = 3.0;
        let run = PLATEAU / 60.0_f32.to_radians().tan();
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(
            WorldMeshId(1),
            &slope_mesh(-10.0, PLATEAU, 0.0, PLATEAU),
            TEST_TAG,
        );
        world.set_world_mesh(
            WorldMeshId(2),
            &slope_mesh(0.0, PLATEAU, run, 0.0),
            TEST_TAG,
        );
        let h = resting_then_moving(
            &mut world,
            Vec3::new(-5.0, PLATEAU + rest_height_on_floor(), -3.0),
            0.0,
            Vec3::ZERO,
        );
        let forward = CharacterCommand {
            forward: 1.0,
            ..CharacterCommand::default()
        };
        let past_the_crest = 0.3115 + 0.02;
        let mut first_past = None;

        for tick in 0..120 {
            let (now, _) = searchlight_tick(&mut world, h, &forward);

            match first_past {
                None if now.position.z > past_the_crest => {
                    first_past = Some(tick);
                    assert!(
                        !now.grounded,
                        "tick {tick}: snapped onto the steep face, {now:?}"
                    );
                    assert!(
                        (now.velocity.with_y(0.0).length() - 6.0).abs() < 0.1,
                        "tick {tick}: lost its speed leaving the crest, {now:?}"
                    );
                }
                Some(first) if tick - first <= 10 => {
                    assert!(
                        !now.grounded,
                        "tick {tick}: grounded over the face, {now:?}"
                    );
                }
                _ => {}
            }
        }

        assert!(first_past.is_some(), "never passed the crest");
    }

    #[test]
    fn a_character_standing_on_another_characters_head_stays_grounded() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let lower = world.add_character(Vec3::new(0.0, 1.2, 0.0));
        settle_on_floor(&mut world, &[lower]);
        let base = state(&world, lower).position;
        let upper = world.add_character(base + Vec3::Y * (2.3 + 0.0115));
        let mut at_tick_10 = Vec3::ZERO;
        let mut trajectory = Vec::new();

        for tick in 0..60 {
            searchlight_tick(&mut world, lower, &idle());
            let (now, _) = searchlight_tick(&mut world, upper, &idle());

            trajectory.push(now.position);
            if tick == 10 {
                at_tick_10 = now.position;
            }
        }

        let end = state(&world, upper);
        assert!(
            end.grounded,
            "not grounded; trajectory every 10 ticks {:?}, {end:?}",
            trajectory.iter().step_by(10).collect::<Vec<_>>()
        );
        assert!(
            end.position.y > base.y + 2.0,
            "fell off the head: {end:?}, lower at {base:?}"
        );
        assert!(
            end.position.distance(at_tick_10) < 0.02,
            "crept from {at_tick_10:?}: {end:?}"
        );
    }

    #[test]
    fn walking_into_a_step_at_45_degrees_climbs_it() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, 0.45), TEST_TAG);
        world
            .queue_effect(
                h,
                CharacterEffect::SetLook {
                    yaw: std::f32::consts::FRAC_PI_4,
                    pitch: 0.0,
                },
            )
            .unwrap();
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        let start = state(&world, h).position;

        let impacts = hold(&mut world, h, &forward, 120);

        let after = state(&world, h);
        assert!(impacts.is_empty(), "{impacts:?}");
        assert!(
            (after.position.y - (0.45 + 1.15)).abs() < 0.1,
            "{:?}",
            after.position
        );
        assert!(after.grounded, "{after:?}");
        let travelled = after.position - start;
        assert!(
            travelled.x > 0.5 && (travelled.x - travelled.z).abs() < 0.5,
            "kept its 45 degree heading: {travelled:?}"
        );
    }

    /// Stands the character against the riser of a step of `height`, jumps with forward
    /// held, and returns the state before and after that one tick.
    fn jump_pressed_against_step(height: f32) -> (CharacterState, CharacterState) {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, height), TEST_TAG);
        let rest_y = state(&world, h).position.y;
        teleport(&mut world, h, Vec3::new(0.0, rest_y, 2.0 - 0.3 - 0.03));
        for _ in 0..10 {
            world
                .move_character(h, &idle(), &strategy_settings(), DT)
                .unwrap();
            world.step(DT);
        }
        let before = state(&world, h);
        let jump = CharacterCommand {
            forward: 1.0,
            jump: true,
            ..idle()
        };

        world
            .move_character(h, &jump, &strategy_settings(), DT)
            .unwrap();
        world.step(DT);

        (before, state(&world, h))
    }

    fn assert_rose_by_jump_velocity(before: &CharacterState, after: &CharacterState) {
        assert!(before.grounded, "pressed against the riser: {before:?}");
        assert!(
            (after.velocity.y - (8.0 - 18.0 / 60.0)).abs() < 1e-3,
            "{:?}",
            after.velocity
        );
        assert!(!after.grounded, "{after:?}");
        assert!(
            ((after.position.y - before.position.y) - (8.0 - 18.0 / 60.0) / 60.0).abs() < 1e-2,
            "before {:?}, after {:?}",
            before.position,
            after.position
        );
    }

    #[test]
    fn jumping_while_pressed_against_a_step_rises_on_the_first_tick() {
        let (before, after) = jump_pressed_against_step(0.7);

        assert_rose_by_jump_velocity(&before, &after);
    }

    #[test]
    fn walking_onto_a_half_metre_step_reports_no_impact_and_keeps_walking_speed() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, 0.45), TEST_TAG);
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };
        let start = state(&world, h).position;
        let mut fastest: f32 = 0.0;
        let mut path = Vec::new();
        let mut impacts = Vec::new();

        for _ in 0..60 {
            let (tick_impacts, tick_path) = trace(&mut world, h, &forward, &strategy_settings(), 1);
            impacts.extend(tick_impacts.into_iter().filter(|i| i.speed > 0.5));
            path.extend(tick_path);
            let v = state(&world, h).velocity;
            fastest = fastest.max(Vec3::new(v.x, 0.0, v.z).length());
        }
        assert_clean_climb(start, &path, 4.0);

        let after = state(&world, h);
        assert!(impacts.is_empty(), "{impacts:?}");
        assert!(fastest <= 4.0 + 1e-3, "fastest horizontal speed {fastest}");
        assert!(
            (after.position.y - (0.45 + 1.15)).abs() < 0.1,
            "{:?}",
            after.position
        );
        assert!(after.grounded, "{after:?}");
    }

    #[test]
    fn airborne_character_is_not_stepped_onto_a_ledge() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 6.0, 0.45), TEST_TAG);
        let step = world
            .world_mesh_collider(WorldMeshId(1))
            .expect("step registered");
        let h = world.add_character(Vec3::new(0.0, 1.15 + 0.1, 2.0 - 0.3 - 0.03));
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, -1.0, 3.0)))
            .unwrap();
        world.step(DT);
        assert!(!state(&world, h).grounded);

        let (impacts, path) = trace(&mut world, h, &idle(), &frictionless(), 1);

        assert!(
            path[0].y < 0.45 + 1.15 - 0.2,
            "not lifted onto the step: {:?}",
            path[0]
        );
        assert!(
            impacts
                .iter()
                .any(|i| i.collider == step && i.normal.z < -0.5),
            "riser impact expected: {impacts:?}"
        );
    }

    #[test]
    fn landing_while_pressed_into_a_wall_reports_the_fall_speed() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        world.set_world_mesh(WorldMeshId(1), &wall_mesh(0.35), TEST_TAG);
        let floor = world
            .world_mesh_collider(WorldMeshId(0))
            .expect("floor registered");
        let h = world.add_character(Vec3::new(0.0, 3.0, 0.0));
        world
            .queue_effect(h, CharacterEffect::AddVelocity(Vec3::new(0.0, -12.0, 0.0)))
            .unwrap();
        world.step(DT);
        let no_gravity = MoveSettings {
            gravity: Some(0.0),
            ..test_settings()
        };
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        let (impacts, _) = trace(&mut world, h, &forward, &no_gravity, 30);

        let floor_hits: Vec<_> = impacts.iter().filter(|i| i.collider == floor).collect();
        assert_eq!(floor_hits.len(), 1, "{impacts:?}");
        assert!(
            (floor_hits[0].speed - 12.0).abs() < 1e-2,
            "{:?}",
            floor_hits[0]
        );
        let after = state(&world, h);
        assert_eq!(after.velocity.y, 0.0);
        assert!(after.grounded, "{after:?}");
    }

    /// Slow enough to see every tick of a leg, fast enough to settle in a test.
    fn stance_settings() -> MoveSettings {
        MoveSettings {
            crouch_ticks: 8,
            prone_ticks: 20,
            lean_ticks: 0,
            ..test_settings()
        }
    }

    fn stance_command(forward: f32, stance: Stance) -> CharacterCommand {
        CharacterCommand {
            forward,
            stance,
            ..CharacterCommand::default()
        }
    }

    fn tick_with(
        world: &mut PhysicsWorld,
        h: CharacterHandle,
        command: &CharacterCommand,
    ) -> CharacterState {
        world
            .move_character(h, command, &stance_settings(), DT)
            .expect("character is live");
        world.step(DT);
        state(world, h)
    }

    /// A floor at y = 0 and a character of `body` 1 m above it at the origin facing `yaw`,
    /// standing on the floor and settled.
    fn stood_on_a_floor(body: CharacterBody, yaw: f32) -> (PhysicsWorld, CharacterHandle) {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(CharacterSpawn {
            position: Vec3::new(0.0, 1.0, 0.0),
            yaw,
            pitch: 0.0,
            body,
        });
        settle_on_floor(&mut world, &[h]);
        (world, h)
    }

    /// Holds `stance` long enough for every leg to finish and the character to rest; prone
    /// goes through crouch, as its legs do.
    fn rest_in_stance(world: &mut PhysicsWorld, h: CharacterHandle, stance: Stance) {
        let route: &[Stance] = match stance {
            Stance::Stand => &[Stance::Stand],
            Stance::Crouch => &[Stance::Crouch],
            Stance::Prone => &[Stance::Crouch, Stance::Prone],
        };
        for &step in route {
            for _ in 0..80 {
                tick_with(world, h, &stance_command(0.0, step));
            }
        }
        let rest = state(world, h);
        assert_eq!((rest.stance, rest.from), (stance, stance), "{rest:?}");
        assert!(rest.grounded, "{rest:?}");
    }

    #[test]
    fn a_resting_eye_is_at_the_authored_height_above_the_floor() {
        let cases = [
            ("standing Source hull", source_body(), Stance::Stand, 1.63),
            (
                "standing round cylinder",
                round_cylinder_body(),
                Stance::Stand,
                1.63,
            ),
            ("crouched", crouching_body(), Stance::Crouch, 0.95),
            ("prone capsule", prone_body(), Stance::Prone, 0.35),
        ];
        for (name, body, stance, eye) in cases {
            let (mut world, h) = stood_on_a_floor(body, 0.0);

            rest_in_stance(&mut world, h, stance);

            let rest = tick_with(&mut world, h, &stance_command(0.0, stance));
            assert!(
                (rest.eye_position().y - eye).abs() < 5e-4,
                "{name}: the eye is {} above the floor, not {eye}",
                rest.eye_position().y
            );
        }
    }

    #[test]
    fn a_crawling_prone_eye_stays_at_its_height_at_every_yaw() {
        for yaw in [0.0, 0.5, 1.0, std::f32::consts::FRAC_PI_2] {
            let (mut world, h) = stood_on_a_floor(prone_body(), yaw);
            rest_in_stance(&mut world, h, Stance::Prone);

            for tick in 0..120 {
                let crawling = tick_with(&mut world, h, &stance_command(1.0, Stance::Prone));

                assert!(
                    (crawling.eye_position().y - 0.35).abs() < 5e-4,
                    "yaw {yaw} tick {tick}: the eye is {} above the floor, not 0.35",
                    crawling.eye_position().y
                );
            }
        }
    }

    #[test]
    fn the_centre_less_centre_above_feet_is_on_the_floor_in_every_stance() {
        for stance in [Stance::Stand, Stance::Crouch, Stance::Prone] {
            let body = prone_body();
            let (mut world, h) = stood_on_a_floor(body, 0.0);
            rest_in_stance(&mut world, h, stance);

            let rest = tick_with(&mut world, h, &stance_command(0.0, stance));

            let feet = rest.position.y - body.centre_above_feet(stance);
            assert!(
                feet.abs() < 5e-4,
                "{stance:?}: the feet are {feet} above the floor: {rest:?}"
            );
        }
    }

    #[test]
    fn a_volume_posed_from_the_feet_point_rests_on_the_floor() {
        for stance in [Stance::Stand, Stance::Crouch, Stance::Prone] {
            let body = prone_body();
            let (mut world, h) = stood_on_a_floor(body, 0.0);
            let half_extents = Vec3::new(0.2, 0.1, 0.2);
            let boot = volume(
                Vec3::new(0.0, half_extents.y - body.centre_above_feet(stance), 0.0),
                half_extents,
                HEAD,
            );
            set_one_volume(&mut world, h, boot);
            rest_in_stance(&mut world, h, stance);

            let rest = tick_with(&mut world, h, &stance_command(0.0, stance));

            let along_the_floor = |height: f32| {
                cast(
                    &world,
                    Vec3::new(rest.position.x - 3.0, height, rest.position.z),
                    Vec3::X,
                    None,
                )
            };
            let just_above = along_the_floor(5e-4);
            let just_below = along_the_floor(-5e-4);
            assert_eq!(
                just_above.map(|hit| hit.tag),
                Some(HEAD),
                "{stance:?}: a ray 0.5 mm above the floor misses the boot: {rest:?}"
            );
            assert_ne!(
                just_below.map(|hit| hit.tag),
                Some(HEAD),
                "{stance:?}: a ray 0.5 mm below the floor hits the boot: {rest:?}"
            );
        }
    }

    /// Holds `stance` for 80 ticks, whatever the body makes of it, and returns the state after one more.
    fn hold_the_request(
        world: &mut PhysicsWorld,
        h: CharacterHandle,
        stance: Stance,
    ) -> CharacterState {
        for _ in 0..80 {
            tick_with(world, h, &stance_command(0.0, stance));
        }
        tick_with(world, h, &stance_command(0.0, stance))
    }

    #[test]
    fn a_body_that_cannot_crouch_asked_to_crouch_rests_as_standing_on_the_floor() {
        let body = CharacterBody {
            crouched: None,
            ..crouching_body()
        };
        let (mut world, h) = stood_on_a_floor(body, 0.0);

        let rest = hold_the_request(&mut world, h, Stance::Crouch);

        assert_eq!(rest.stance, Stance::Stand, "{rest:?}");
        assert!(
            (rest.eye_position().y - 1.63).abs() < 5e-4,
            "the eye is {} above the floor, not 1.63",
            rest.eye_position().y
        );
        assert!(
            (rest.position.y - body.centre_above_feet(Stance::Stand)).abs() < 5e-4,
            "the centre is {} above the floor: {rest:?}",
            rest.position.y
        );
    }

    #[test]
    fn a_body_that_cannot_go_prone_asked_to_lie_down_rests_crouched_on_the_floor() {
        let body = crouching_body();
        let (mut world, h) = stood_on_a_floor(body, 0.0);

        let rest = hold_the_request(&mut world, h, Stance::Prone);

        assert_eq!(rest.stance, Stance::Crouch, "{rest:?}");
        assert!(
            (rest.eye_position().y - 0.95).abs() < 5e-4,
            "the eye is {} above the floor, not 0.95",
            rest.eye_position().y
        );
        assert!(
            (rest.position.y - body.centre_above_feet(Stance::Crouch)).abs() < 5e-4,
            "the centre is {} above the floor: {rest:?}",
            rest.position.y
        );
    }

    #[test]
    fn a_head_anchored_stand_hangs_the_eye_its_authored_depth_and_a_skin_below_the_hull_top() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(CharacterSpawn {
            position: Vec3::new(0.0, 10.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            body: crouching_body(),
        });
        for _ in 0..10 {
            tick_with(&mut world, h, &stance_command(0.0, Stance::Crouch));
        }

        let mut checked = 0;
        for tick in 1..=10 {
            let leg = tick_with(&mut world, h, &stance_command(0.0, Stance::Stand));

            assert!(
                !leg.grounded,
                "tick {tick}: the leg was meant to run in the air"
            );
            assert_eq!(leg.anchor, Anchor::Head, "tick {tick}");
            let length = if leg.stance == Stance::Stand {
                1.83
            } else {
                1.1
            };
            let done = if leg.from == Stance::Stand {
                1.0
            } else {
                f32::from(leg.progress) / 8.0
            };
            let depth = 0.15 + (0.2 - 0.15) * done;
            let below_the_top = leg.position.y + length / 2.0 - leg.eye_position().y;
            assert!(
                (below_the_top - (depth + crate::movement::SKIN)).abs() < 1e-4,
                "tick {tick}: the eye hangs {below_the_top} below the top, expected {} ({leg:?})",
                depth + crate::movement::SKIN
            );
            checked += 1;
        }
        assert_eq!(checked, 10);
        rest_in_stance(&mut world, h, Stance::Stand);

        let rest = tick_with(&mut world, h, &stance_command(0.0, Stance::Stand));

        assert!(
            (rest.eye_position().y - 1.63).abs() < 5e-4,
            "the eye is {} above the floor, not 1.63",
            rest.eye_position().y
        );
    }

    #[test]
    fn leaning_and_coming_back_leaves_the_eye_at_its_height_above_the_floor() {
        use crate::movement::{Lean, LeanReach};
        let body = CharacterBody {
            lean: Lean {
                upright: LeanReach {
                    distance: 0.35,
                    roll: 0.2,
                },
                prone: LeanReach {
                    distance: 0.15,
                    roll: 0.3,
                },
                head_radius: 0.1,
            },
            ..crouching_body()
        };
        let (mut world, h) = stood_on_a_floor(body, 0.0);
        let settings = MoveSettings {
            lean_ticks: 6,
            ..stance_settings()
        };
        let lean = |amount: f32| CharacterCommand {
            lean: amount,
            ..idle()
        };
        let mut eyes = Vec::new();
        let mut step = |world: &mut PhysicsWorld, amount: f32| {
            world
                .move_character(h, &lean(amount), &settings, DT)
                .expect("character is live");
            world.step(DT);
            let after = state(world, h);
            eyes.push((after.lean, after.eye_position()));
        };

        for _ in 0..12 {
            step(&mut world, 1.0);
        }
        for _ in 0..12 {
            step(&mut world, 0.0);
        }

        assert!(
            eyes.iter().any(|(lean, _)| lean.abs() > 0.99),
            "setup: the character leaned fully"
        );
        assert_eq!(
            eyes.last().map(|(lean, _)| *lean),
            Some(0.0),
            "setup: it came back"
        );
        for (tick, (lean, eye)) in eyes.iter().enumerate() {
            assert!(
                (eye.y - 1.63).abs() < 5e-4,
                "tick {tick} (lean {lean}): the eye is {} above the floor, not 1.63",
                eye.y
            );
        }
    }

    #[test]
    fn an_airborne_head_anchored_crouch_ends_at_the_crouched_eye_above_the_feet() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(CharacterSpawn {
            position: Vec3::new(0.0, 3.0, 0.0),
            yaw: 0.0,
            pitch: 0.0,
            body: crouching_body(),
        });

        let mut crouching = state(&world, h);
        for _ in 0..10 {
            crouching = tick_with(&mut world, h, &stance_command(0.0, Stance::Crouch));
        }
        assert!(
            !crouching.grounded,
            "the crouch ran in the air: {crouching:?}"
        );
        assert_eq!(crouching.stance, Stance::Crouch, "{crouching:?}");
        rest_in_stance(&mut world, h, Stance::Crouch);

        let rest = tick_with(&mut world, h, &stance_command(0.0, Stance::Crouch));

        assert!(
            (rest.eye_position().y - 0.95).abs() < 5e-4,
            "the eye is {} above the floor, not 0.95: {rest:?}",
            rest.eye_position().y
        );
    }

    const HEAD: HitTag = HitTag(10);
    const TORSO: HitTag = HitTag(11);
    const ARM: HitTag = HitTag(12);

    fn volume(offset: Vec3, half_extents: Vec3, tag: HitTag) -> HitVolume {
        HitVolume {
            offset,
            rotation: Quat::IDENTITY,
            half_extents,
            tag,
        }
    }

    fn set_volumes(world: &mut PhysicsWorld, handle: CharacterHandle, volumes: &[HitVolume]) {
        world
            .set_hit_volumes(handle, volumes)
            .expect("character is live");
    }

    fn set_one_volume(world: &mut PhysicsWorld, handle: CharacterHandle, volume: HitVolume) {
        set_volumes(world, handle, &[volume]);
    }

    fn cast(
        world: &PhysicsWorld,
        origin: Vec3,
        direction: Vec3,
        ignore: Option<CharacterHandle>,
    ) -> Option<RayHit> {
        world.cast_ray(&RayQuery {
            origin,
            direction,
            max_distance: 20.0,
            ignore,
        })
    }

    /// A head above a torso, both centred on the character.
    fn attach_head_and_torso(world: &mut PhysicsWorld, handle: CharacterHandle) {
        set_volumes(
            world,
            handle,
            &[
                volume(Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.2, 0.15, 0.2), HEAD),
                volume(Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.25, 0.4, 0.15), TORSO),
            ],
        );
    }

    #[test]
    fn ray_at_head_height_hits_the_head_volume() {
        let (mut world, h) = standing_on_floor();
        attach_head_and_torso(&mut world, h);
        world.step(DT);
        let at = state(&world, h).position;

        let head = cast(&world, at + Vec3::new(-3.0, 0.7, 0.0), Vec3::X, None);
        let torso = cast(&world, at + Vec3::new(-3.0, 0.1, 0.0), Vec3::X, None);

        let head = head.expect("a ray level with the head hits it");
        assert_eq!(head.tag, HEAD);
        assert!((head.distance - 2.8).abs() < 0.02, "{head:?}");
        assert_eq!(torso.map(|hit| hit.tag), Some(TORSO));
    }

    #[test]
    fn a_ray_hits_volumes_set_with_a_changed_count_before_any_step() {
        let (mut world, h) = standing_on_floor();
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.7, 0.0), Vec3::splat(0.2), HEAD),
        );
        world.step(DT);
        let at = state(&world, h).position;

        attach_head_and_torso(&mut world, h);
        let head = cast(&world, at + Vec3::new(-3.0, 0.7, 0.0), Vec3::X, None);
        let torso = cast(&world, at + Vec3::new(-3.0, 0.1, 0.0), Vec3::X, None);

        assert_eq!(head.map(|hit| hit.tag), Some(HEAD));
        assert_eq!(torso.map(|hit| hit.tag), Some(TORSO));
    }

    #[test]
    fn a_same_count_update_moves_poses_and_shapes_together_before_any_step() {
        let (mut world, h) = standing_on_floor();
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.7, 0.0), Vec3::splat(0.2), HEAD),
        );
        world.step(DT);
        let at = state(&world, h).position;

        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.25, 0.05, 0.15), HEAD),
        );
        let old_place = cast(&world, at + Vec3::new(-3.0, 0.7, 0.0), Vec3::X, None);
        let new_place = cast(&world, at + Vec3::new(-3.0, 0.1, 0.0), Vec3::X, None);

        assert_eq!(old_place.map(|hit| hit.tag), None);
        assert_eq!(new_place.map(|hit| hit.tag), Some(HEAD));
    }

    #[test]
    fn volumes_follow_the_character_when_it_moves() {
        let (mut world, h) = standing_on_floor();
        attach_head_and_torso(&mut world, h);
        world.step(DT);
        let start = state(&world, h).position;
        let walk_east = CharacterCommand {
            forward: 1.0,
            yaw_delta: std::f32::consts::FRAC_PI_2,
            ..idle()
        };
        let forward = CharacterCommand {
            yaw_delta: 0.0,
            ..walk_east
        };

        let mut command = walk_east;
        for _ in 0..200 {
            if state(&world, h).position.x >= start.x + 3.0 {
                break;
            }
            world
                .move_character(h, &command, &test_settings(), DT)
                .unwrap();
            world.step(DT);
            command = forward;
        }

        let at = state(&world, h).position;
        assert!(at.x >= start.x + 3.0, "walked 3 m along X: {at:?}");
        let new_head = cast(&world, at + Vec3::new(0.0, 0.7, -3.0), Vec3::Z, None);
        let old_head = cast(&world, start + Vec3::new(0.0, 0.7, -3.0), Vec3::Z, None);
        assert_eq!(new_head.map(|hit| hit.tag), Some(HEAD), "at {at:?}");
        assert_eq!(old_head, None, "nothing is left where the head was");
    }

    #[test]
    fn ray_through_a_gap_between_volumes_hits_the_wall() {
        let (mut world, h) = standing_on_floor();
        world.set_world_mesh(WorldMeshId(1), &wall_mesh(3.0), TEST_TAG);
        set_volumes(
            &mut world,
            h,
            &[
                volume(Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.25, 0.4, 0.15), TORSO),
                volume(Vec3::new(0.7, 0.1, 0.0), Vec3::new(0.1, 0.4, 0.15), ARM),
            ],
        );
        world.step(DT);
        let at = state(&world, h).position;

        let through_gap = cast(&world, at + Vec3::new(0.45, 0.1, -3.0), Vec3::Z, None);
        let through_arm = cast(&world, at + Vec3::new(0.7, 0.1, -3.0), Vec3::Z, None);

        let through_gap = through_gap.expect("the wall is behind the gap");
        assert_eq!(through_gap.tag, TEST_TAG);
        assert!((through_gap.point.z - 3.0).abs() < 1e-3, "{through_gap:?}");
        assert_eq!(through_arm.map(|hit| hit.tag), Some(ARM));
    }

    #[test]
    fn ray_ignoring_the_shooter_hits_the_other_characters_torso() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let shooter = world.add_character(Vec3::new(0.0, 1.2, -2.0));
        let target = world.add_character(Vec3::new(0.0, 1.2, 2.0));
        settle_on_floor(&mut world, &[shooter, target]);
        set_volumes(
            &mut world,
            shooter,
            &[volume(
                Vec3::new(0.0, 0.7, 0.0),
                Vec3::new(0.2, 0.3, 0.2),
                HEAD,
            )],
        );
        set_volumes(
            &mut world,
            target,
            &[
                volume(Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.25, 0.4, 0.15), TORSO),
                volume(Vec3::new(0.0, 0.95, 0.0), Vec3::new(0.2, 0.2, 0.2), ARM),
            ],
        );
        world.step(DT);
        let muzzle = state(&world, shooter).position + Vec3::new(0.0, 0.45, 0.0);

        let ignoring = cast(&world, muzzle, Vec3::Z, Some(shooter));

        let ignoring = ignoring.expect("the target's torso is in line");
        assert_eq!(ignoring.tag, TORSO);
        assert!((ignoring.distance - 3.85).abs() < 0.02, "{ignoring:?}");
    }

    #[test]
    fn overlapping_volumes_do_not_stop_a_walking_character() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let walker = world.add_character(Vec3::new(0.0, 1.2, -1.5));
        let standing = world.add_character(Vec3::new(0.0, 1.2, 1.5));
        settle_on_floor(&mut world, &[walker, standing]);
        let reach = Vec3::new(0.3, 0.4, 0.3);
        set_volumes(
            &mut world,
            walker,
            &[volume(Vec3::new(0.0, 0.0, 0.8), reach, ARM)],
        );
        set_volumes(
            &mut world,
            standing,
            &[volume(Vec3::new(0.0, 0.0, -0.8), reach, ARM)],
        );
        world.step(DT);
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        trace(&mut world, walker, &forward, &test_settings(), 150);

        let gap = state(&world, standing).position.z - state(&world, walker).position.z;
        assert!(
            (gap - 0.6).abs() < 0.08,
            "capsules of radius 0.3 meet with centres 0.6 apart, gap={gap}"
        );
    }

    #[test]
    fn removing_a_character_removes_its_volumes() {
        let mut world = PhysicsWorld::new();
        let colliders = world.collider_set.len();
        let h = world.add_character(Vec3::new(0.0, 1.2, 0.0));
        attach_head_and_torso(&mut world, h);
        world.step(DT);
        let head_ray = |world: &PhysicsWorld| cast(world, Vec3::new(-3.0, 1.9, 0.0), Vec3::X, None);
        assert_eq!(head_ray(&world).map(|hit| hit.tag), Some(HEAD));

        world.remove_character(h).unwrap();
        world.step(DT);

        assert_eq!(head_ray(&world), None);
        assert_eq!(world.collider_set.len(), colliders);
    }

    #[test]
    fn replaced_volumes_are_hit_where_the_game_put_them() {
        let (mut world, h) = standing_on_floor();
        let size = Vec3::new(0.2, 0.15, 0.2);
        set_volumes(
            &mut world,
            h,
            &[volume(Vec3::new(0.0, 0.7, 0.0), size, HEAD)],
        );
        world.step(DT);
        let at = state(&world, h).position;

        set_volumes(
            &mut world,
            h,
            &[volume(Vec3::new(0.35, 0.7, 0.0), size, HEAD)],
        );
        world.step(DT);
        let new_head = cast(&world, at + Vec3::new(0.35, 0.7, -3.0), Vec3::Z, None);
        let old_head = cast(&world, at + Vec3::new(0.0, 0.7, -3.0), Vec3::Z, None);

        assert_eq!(new_head.map(|hit| hit.tag), Some(HEAD), "at {at:?}");
        assert_eq!(old_head, None, "nothing is left where the head was");
    }

    #[test]
    fn a_rotated_volume_lies_along_its_rotation() {
        let (mut world, h) = standing_on_floor();
        let centre = Vec3::new(0.0, 0.1, 0.0);
        let mut torso = volume(centre, Vec3::new(0.25, 0.4, 0.15), TORSO);
        torso.rotation = Quat::from_rotation_x(std::f32::consts::FRAC_PI_2);
        set_volumes(&mut world, h, &[torso]);
        world.step(DT);
        let at = state(&world, h).position;
        let below = Vec3::new(0.0, -0.8, 0.0);

        let through_centre = cast(&world, at + below, Vec3::Y, None);
        let along_long_axis = cast(&world, at + below + Vec3::new(0.0, 0.0, 0.3), Vec3::Y, None);
        let past_long_axis = cast(&world, at + below + Vec3::new(0.0, 0.0, 0.5), Vec3::Y, None);

        let through_centre = through_centre.expect("a ray through the centre hits the torso");
        assert_eq!(through_centre.tag, TORSO);
        assert!(
            (through_centre.point.y - (at.y + centre.y - 0.15)).abs() < 0.02,
            "the 0.4 half-extent lies along Z, so the box is 0.15 deep in Y: {through_centre:?}"
        );
        assert_eq!(
            along_long_axis.map(|hit| hit.tag),
            Some(TORSO),
            "0.3 m along Z is inside the rotated long axis"
        );
        assert_eq!(past_long_axis, None, "0.5 m along Z is beyond it");
    }

    #[test]
    fn volumes_turn_with_the_body() {
        let (mut world, h) = standing_on_floor();
        set_volumes(
            &mut world,
            h,
            &[volume(
                Vec3::new(0.4, 0.0, 0.0),
                Vec3::new(0.1, 0.3, 0.1),
                ARM,
            )],
        );
        world.step(DT);
        let at = state(&world, h).position;
        let from_original_side = at + Vec3::new(3.0, 0.0, 0.0);
        let from_opposite_side = at + Vec3::new(-3.0, 0.0, 0.0);
        let before = cast(&world, from_original_side, -Vec3::X, None);
        assert_eq!(before.map(|hit| hit.tag), Some(ARM), "arm starts at +X");

        let turn = CharacterCommand {
            yaw_delta: std::f32::consts::PI,
            ..idle()
        };
        world
            .move_character(h, &turn, &test_settings(), DT)
            .unwrap();
        world.step(DT);

        // Reaches only to the capsule centre: the capsule never stops a ray, so a longer ray
        // would go on to the arm on the far side.
        let after_original = world.cast_ray(&RayQuery {
            origin: from_original_side,
            direction: -Vec3::X,
            max_distance: 3.0,
            ignore: None,
        });
        let after_opposite = cast(&world, from_opposite_side, Vec3::X, None)
            .expect("the arm is now on the opposite side");
        assert_eq!(after_opposite.tag, ARM);
        assert!(
            (after_opposite.point.x - (at.x - 0.5)).abs() < 0.02,
            "{after_opposite:?}"
        );
        assert_eq!(after_original, None, "the arm left its original side");
    }

    #[test]
    fn replacing_with_fewer_volumes_removes_the_rest() {
        let (mut world, h) = standing_on_floor();
        let head = volume(Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.2, 0.15, 0.2), HEAD);
        let torso = volume(Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.25, 0.4, 0.15), TORSO);
        let colliders = world.collider_set.len();
        set_volumes(&mut world, h, &[head, torso]);
        world.step(DT);
        let at = state(&world, h).position;
        let head_ray = |world: &PhysicsWorld| {
            cast(world, at + Vec3::new(-3.0, 0.7, 0.0), Vec3::X, None).map(|hit| hit.tag)
        };
        let torso_ray = |world: &PhysicsWorld| {
            cast(world, at + Vec3::new(-3.0, 0.1, 0.0), Vec3::X, None).map(|hit| hit.tag)
        };
        assert_eq!(head_ray(&world), Some(HEAD));
        assert_eq!(world.collider_set.len(), colliders + 2);

        set_volumes(&mut world, h, &[torso]);
        world.step(DT);

        assert_eq!(head_ray(&world), None, "the head is gone");
        assert_eq!(torso_ray(&world), Some(TORSO), "the torso stays");
        assert_eq!(world.collider_set.len(), colliders + 1);
    }

    #[test]
    fn reposing_the_same_number_of_volumes_keeps_their_colliders() {
        let (mut world, h) = standing_on_floor();
        let head = volume(Vec3::new(0.0, 0.7, 0.0), Vec3::new(0.2, 0.15, 0.2), HEAD);
        set_volumes(&mut world, h, &[head]);
        let before = world.characters[&h].volumes.clone();

        let leaned = volume(Vec3::new(0.35, 0.7, 0.0), Vec3::new(0.2, 0.15, 0.2), HEAD);
        set_volumes(&mut world, h, &[leaned]);

        assert_eq!(world.characters[&h].volumes, before);
    }

    #[test]
    fn setting_volumes_on_a_removed_character_is_refused() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 1.2, 0.0));
        world.remove_character(h).unwrap();
        let colliders = world.collider_set.len();

        let set = world.set_hit_volumes(h, &[volume(Vec3::ZERO, Vec3::splat(0.2), HEAD)]);

        assert_eq!(set, Err(UnknownCharacter));
        assert_eq!(world.collider_set.len(), colliders);
    }

    #[test]
    fn a_characters_own_volumes_do_not_block_its_movement() {
        let (mut world, h) = standing_on_floor();
        let start = state(&world, h).position;
        set_volumes(
            &mut world,
            h,
            &[volume(
                Vec3::new(0.0, 0.0, 0.52),
                Vec3::new(0.2, 0.3, 0.2),
                ARM,
            )],
        );
        world.step(DT);
        let forward = CharacterCommand {
            forward: 1.0,
            ..idle()
        };

        trace(&mut world, h, &forward, &test_settings(), 30);

        let advanced = state(&world, h).position.z - start.z;
        assert!(
            advanced > 1.5,
            "30 ticks at 4 m/s covers about 1.9 m, advanced={advanced}"
        );
    }

    #[test]
    fn a_falling_prop_passes_through_a_hit_volume() {
        let mut world = PhysicsWorld::new();
        let h = world.add_character(Vec3::new(0.0, 5.0, 0.0));
        set_volumes(
            &mut world,
            h,
            &[volume(
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(1.0, 0.5, 1.0),
                TORSO,
            )],
        );
        // Beside the capsule, so only the volume is under the prop.
        let prop = world.add_dynamic_sphere(Vec3::new(2.0, 8.0, 0.0), 0.2);

        for _ in 0..90 {
            world.step(DT);
        }

        let y = world.body_position(prop).expect("prop is live").y;
        assert!(
            y < 4.0,
            "the prop fell through the volume (4.5..5.5), y={y}"
        );
    }

    #[test]
    fn ray_starting_inside_an_unignored_volume_hits_it_at_zero_distance() {
        let (mut world, h) = standing_on_floor();
        attach_head_and_torso(&mut world, h);
        world.step(DT);
        let inside = state(&world, h).position + Vec3::new(0.0, 0.7, 0.0);

        let hit = cast(&world, inside, Vec3::X, None);

        let hit = hit.expect("a muzzle inside a volume hits it");
        assert_eq!(hit.tag, HEAD);
        assert!(hit.distance.abs() < 1e-4, "{hit:?}");
    }

    /// An arm at +X before any turn, with the rays that find it on either side.
    fn arm_on_plus_x() -> (PhysicsWorld, CharacterHandle) {
        let (mut world, h) = standing_on_floor();
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.4, 0.0, 0.0), Vec3::new(0.1, 0.3, 0.1), ARM),
        );
        world.step(DT);
        (world, h)
    }

    /// The x of the arm's face seen from -X, or `None` when no arm is on that side.
    fn arm_face_from_minus_x(world: &PhysicsWorld, h: CharacterHandle) -> Option<f32> {
        let at = state(world, h).position;
        let hit = world.cast_ray(&RayQuery {
            origin: at + Vec3::new(-3.0, 0.0, 0.0),
            direction: Vec3::X,
            max_distance: 3.0,
            ignore: None,
        })?;
        (hit.tag == ARM).then_some(hit.point.x - at.x)
    }

    #[test]
    fn spawn_look_turns_the_volumes_before_any_tick() {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
        let h = world.add_character(CharacterSpawn {
            position: Vec3::new(0.0, 1.2, 0.0),
            yaw: std::f32::consts::PI,
            pitch: 0.0,
            body: CharacterBody::default(),
        });
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.4, 0.0, 0.0), Vec3::new(0.1, 0.3, 0.1), ARM),
        );
        world.step(DT);

        let face = arm_face_from_minus_x(&world, h).expect("the arm turned to -X");
        assert!((face + 0.5).abs() < 0.02, "face at {face}");
    }

    #[test]
    fn teleporting_keeps_the_volumes_facing() {
        let (mut world, h) = arm_on_plus_x();
        world
            .queue_effect(
                h,
                CharacterEffect::SetLook {
                    yaw: std::f32::consts::PI,
                    pitch: 0.0,
                },
            )
            .unwrap();
        teleport(&mut world, h, Vec3::new(2.0, 1.2, 0.0));

        move_idle(&mut world, h);
        world.step(DT);

        let face = arm_face_from_minus_x(&world, h).expect("the arm stays at -X");
        assert!((face + 0.5).abs() < 0.02, "face at {face}");
    }

    #[test]
    fn looking_up_does_not_tilt_the_volumes() {
        let (mut world, h) = standing_on_floor();
        attach_head_and_torso(&mut world, h);
        world.step(DT);
        let look_up = CharacterCommand {
            pitch_delta: 1.0,
            ..idle()
        };

        world
            .move_character(h, &look_up, &test_settings(), DT)
            .unwrap();
        world.step(DT);

        assert!(state(&world, h).pitch > 0.5, "{:?}", state(&world, h));
        let at = state(&world, h).position;
        let head = cast(&world, at + Vec3::new(-3.0, 0.7, 0.0), Vec3::X, None);
        let head = head.expect("the head stays level with where it was");
        assert_eq!(head.tag, HEAD);
        assert!((head.distance - 2.8).abs() < 0.02, "{head:?}");
    }

    #[test]
    fn set_look_then_a_command_turn_in_the_same_tick_compose() {
        let (mut world, h) = standing_on_floor();
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.0, 0.4), Vec3::new(0.1, 0.3, 0.1), ARM),
        );
        world
            .queue_effect(
                h,
                CharacterEffect::SetLook {
                    yaw: 1.0,
                    pitch: 0.0,
                },
            )
            .unwrap();
        let turn = CharacterCommand {
            yaw_delta: 0.25,
            ..idle()
        };

        world
            .move_character(h, &turn, &test_settings(), DT)
            .unwrap();
        world.step(DT);

        let after = state(&world, h);
        assert!((after.yaw - 1.25).abs() < 1e-6, "{after:?}");
        let facing = Vec3::new(1.25_f32.sin(), 0.0, 1.25_f32.cos());
        let hit = cast(&world, after.position + facing * 3.0, -facing, None)
            .expect("the forward arm swung to yaw 1.25");
        assert_eq!(hit.tag, ARM);
        let reach = (hit.point - after.position).dot(facing);
        assert!((reach - 0.5).abs() < 0.02, "arm face at {reach}: {hit:?}");
    }

    #[test]
    fn a_quarter_turn_swings_a_forward_volume_toward_plus_x() {
        let (mut world, h) = standing_on_floor();
        set_one_volume(
            &mut world,
            h,
            volume(Vec3::new(0.0, 0.0, 0.4), Vec3::new(0.1, 0.3, 0.1), ARM),
        );

        world
            .queue_effect(
                h,
                CharacterEffect::SetLook {
                    yaw: std::f32::consts::FRAC_PI_2,
                    pitch: 0.0,
                },
            )
            .unwrap();
        move_idle(&mut world, h);
        world.step(DT);

        let at = state(&world, h).position;
        let hit = cast(&world, at + Vec3::new(3.0, 0.0, 0.0), -Vec3::X, None)
            .expect("yaw pi/2 faces +X, so the forward arm is there");
        assert_eq!(hit.tag, ARM);
        assert!((hit.point.x - (at.x + 0.5)).abs() < 0.02, "{hit:?}");
    }

    mod take_off {
        use super::*;
        use crate::world::test_support::slope_mesh;

        const SLOPE_DEGREES: f32 = 25.0;
        const SPEED: f32 = 4.0;
        const AIRBORNE_TICKS: usize = 4;

        fn gravity() -> f32 {
            test_settings().gravity.expect("test settings set gravity")
        }

        fn rise_per_run() -> f32 {
            SLOPE_DEGREES.to_radians().tan()
        }

        /// The vertical speed of a walker moving at `SPEED` along a slope of `SLOPE_DEGREES`.
        fn slope_climb() -> f32 {
            SPEED * rise_per_run()
        }

        fn forward() -> CharacterCommand {
            CharacterCommand {
                forward: 1.0,
                ..idle()
            }
        }

        fn tick(
            world: &mut PhysicsWorld,
            handle: CharacterHandle,
            command: &CharacterCommand,
        ) -> CharacterState {
            world
                .move_character(handle, command, &test_settings(), DT)
                .expect("character is live");
            world.step(DT);
            state(world, handle)
        }

        fn assert_close(actual: Vec3, expected: Vec3, context: &str) {
            assert!(
                actual.distance(expected) < 1e-2,
                "{context}: expected {expected:?}, got {actual:?}"
            );
        }

        fn rest_at(world: &mut PhysicsWorld, at: Vec3, yaw: f32) -> CharacterHandle {
            let h = world.add_character(CharacterSpawn {
                position: at,
                yaw,
                pitch: 0.0,
                body: CharacterBody::default(),
            });
            for _ in 0..60 {
                tick(world, h, &idle());
            }
            assert!(state(world, h).grounded, "resting on the ground");
            h
        }

        fn run_steadily(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            ticks: usize,
        ) -> CharacterState {
            for _ in 0..ticks {
                tick(world, h, &forward());
            }
            let now = state(world, h);
            assert!(now.grounded, "{now:?}");
            assert!(
                (now.velocity.with_y(0.0).length() - SPEED).abs() < 1e-2,
                "running at speed: {now:?}"
            );
            now
        }

        /// Runs forward until a tick ends airborne; returns the state after the last tick that
        /// ended grounded and the state after the tick that left the ground.
        fn run_off_the_edge(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
        ) -> (CharacterState, CharacterState) {
            let mut last_grounded = state(world, h);
            for _ in 0..300 {
                let now = tick(world, h, &forward());
                if !now.grounded {
                    return (last_grounded, now);
                }
                last_grounded = now;
            }
            panic!("never left the ground: {:?}", state(world, h));
        }

        /// With no input only gravity changes the velocity, by `gravity * dt` each tick.
        fn assert_only_gravity_acts(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            from: CharacterState,
        ) {
            let mut previous = from;
            for n in 0..AIRBORNE_TICKS {
                let now = tick(world, h, &idle());

                assert!(!now.grounded, "airborne tick {n}: {now:?}");
                assert_close(
                    now.velocity,
                    previous.velocity - Vec3::Y * gravity() * DT,
                    &format!("airborne tick {n}"),
                );
                previous = now;
            }
        }

        /// Jumps with forward held from `before` and checks the take-off keeps its velocity.
        fn assert_jump_keeps_velocity_plus_impulse(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            before: CharacterState,
        ) {
            let jump = CharacterCommand {
                jump: true,
                ..forward()
            };

            let after = tick(world, h, &jump);

            assert!(!after.grounded, "{after:?}");
            assert_close(
                after.velocity,
                before.velocity + Vec3::Y * (test_settings().jump_speed - gravity() * DT),
                "first airborne tick",
            );
            assert_only_gravity_acts(world, h, after);
        }

        /// Walking off an edge keeps the velocity of the last grounded tick, then gravity acts.
        fn assert_walk_off_keeps_velocity(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
        ) -> CharacterState {
            let (last_grounded, left_ground) = run_off_the_edge(world, h);

            assert_close(left_ground.velocity, last_grounded.velocity, "take-off");
            assert_only_gravity_acts(world, h, left_ground);
            last_grounded
        }

        #[test]
        fn flat_jump_keeps_ground_velocity_plus_impulse() {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            let h = rest_at(&mut world, Vec3::new(0.0, 1.2, 0.0), 0.0);
            let before = run_steadily(&mut world, h, 30);

            assert_jump_keeps_velocity_plus_impulse(&mut world, h, before);

            assert_close(
                before.velocity,
                Vec3::new(0.0, 0.0, SPEED),
                "ground velocity",
            );
        }

        #[test]
        fn upslope_jump_keeps_slope_velocity_plus_impulse() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(
                WorldMeshId(0),
                &slope_mesh(-10.0, -10.0 * rise, 10.0, 10.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, -5.0 * rise + 1.5, -5.0), 0.0);
            let before = run_steadily(&mut world, h, 30);
            assert!(
                (before.velocity.y - slope_climb()).abs() < 0.15,
                "a walker climbing the slope rises with it: {:?}",
                before.velocity
            );

            assert_jump_keeps_velocity_plus_impulse(&mut world, h, before);
        }

        #[test]
        fn walking_off_a_slope_side_keeps_velocity() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(
                WorldMeshId(0),
                &slope_mesh(-10.0, -10.0 * rise, 10.0, 10.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(
                &mut world,
                Vec3::new(7.0, 1.5, 0.0),
                std::f32::consts::FRAC_PI_2,
            );

            let last_grounded = assert_walk_off_keeps_velocity(&mut world, h);

            assert_close(
                last_grounded.velocity,
                Vec3::new(SPEED, 0.0, 0.0),
                "contour velocity",
            );
        }

        #[test]
        fn walking_off_a_downhill_edge_keeps_its_descent() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(
                WorldMeshId(0),
                &slope_mesh(-8.0, 8.0 * rise, 0.0, 0.0),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, 6.0 * rise + 1.5, -6.0), 0.0);

            let last_grounded = assert_walk_off_keeps_velocity(&mut world, h);

            assert!(
                (last_grounded.velocity.y + slope_climb()).abs() < 0.15,
                "descending with the slope: {:?}",
                last_grounded.velocity
            );
            assert!(
                (last_grounded.velocity.z - SPEED).abs() < 1e-2,
                "{:?}",
                last_grounded.velocity
            );
        }

        #[test]
        fn walking_off_a_ledge_keeps_level_velocity() {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &slope_mesh(-10.0, 0.0, 1.0, 0.0), TEST_TAG);
            let h = rest_at(&mut world, Vec3::new(0.0, 1.2, -4.0), 0.0);

            let last_grounded = assert_walk_off_keeps_velocity(&mut world, h);

            assert_close(
                last_grounded.velocity,
                Vec3::new(0.0, 0.0, SPEED),
                "level velocity",
            );
        }

        #[test]
        fn running_off_a_ramp_top_rises_before_falling() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(WorldMeshId(0), &slope_mesh(-10.0, 0.0, 0.0, 0.0), TEST_TAG);
            world.set_world_mesh(
                WorldMeshId(1),
                &slope_mesh(0.0, 0.0, 6.0, 6.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, 1.2, -4.0), 0.0);
            let mut path = Vec::new();
            for _ in 0..300 {
                let now = tick(&mut world, h, &forward());
                path.push((now.grounded, now.position));
            }

            let crest_z = 6.0;
            let take_off = path
                .iter()
                .position(|&(grounded, position)| !grounded && position.z > 0.5)
                .expect("left the ramp's top");
            let launch = path[take_off].1;

            assert!(
                (launch.z - crest_z).abs() < 0.5,
                "left the ground at the crest, not before it: {launch:?}"
            );
            assert!(
                path.iter()
                    .filter(|&&(_, p)| p.z > 0.5 && p.z < crest_z - 0.5)
                    .all(|&(grounded, _)| grounded),
                "stayed on the ramp until the crest"
            );
            let after = &path[take_off..];
            assert!(
                after.windows(2).take(3).all(|w| w[1].1.y > w[0].1.y),
                "keeps rising past the crest: {:?}",
                &after[..4]
            );
            let peak = after.iter().map(|&(_, p)| p.y).fold(f32::MIN, f32::max);
            assert!(
                peak - launch.y < 0.3,
                "a ramp launch rises about climb^2 / 2g = 0.1 m, not a jump's height: {}",
                peak - launch.y
            );
            let end = &path[path.len() - 2..];
            assert!(
                end[1].1.y < end[0].1.y && end[1].1.y < peak - 1.0,
                "then gravity brings it down: peak {peak}, end {end:?}"
            );
        }

        fn record(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            command: &CharacterCommand,
            ticks: usize,
        ) -> Vec<CharacterState> {
            (0..ticks).map(|_| tick(world, h, command)).collect()
        }

        /// Fails with the ticks around the first one that left the ground.
        fn assert_grounded_throughout(trace: &[CharacterState]) {
            if let Some(first) = trace.iter().position(|s| !s.grounded) {
                let from = first.saturating_sub(3);
                let window: Vec<_> = trace[from..(first + 4).min(trace.len())]
                    .iter()
                    .enumerate()
                    .map(|(n, s)| (from + n, s.grounded, s.position, s.velocity))
                    .collect();
                panic!("left the ground at tick {first}: {window:#?}");
            }
        }

        fn assert_velocity_y_where(
            trace: &[CharacterState],
            from_z: f32,
            expected: f32,
            what: &str,
        ) {
            let checked: Vec<_> = trace.iter().filter(|s| s.position.z > from_z).collect();
            assert!(!checked.is_empty(), "{what}: never got past z = {from_z}");
            for s in checked {
                assert!(
                    (s.velocity.y - expected).abs() < 0.15,
                    "{what}: expected velocity.y {expected}, got {:?} at {:?}",
                    s.velocity,
                    s.position
                );
            }
        }

        #[test]
        fn running_up_a_ramp_onto_a_plateau_stays_grounded() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(WorldMeshId(0), &slope_mesh(-10.0, 0.0, 0.0, 0.0), TEST_TAG);
            world.set_world_mesh(
                WorldMeshId(1),
                &slope_mesh(0.0, 0.0, 6.0, 6.0 * rise),
                TEST_TAG,
            );
            world.set_world_mesh(
                WorldMeshId(2),
                &slope_mesh(6.0, 6.0 * rise, 20.0, 6.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, 1.2, -4.0), 0.0);
            let floor_rest = state(&world, h).position.y;

            let trace = record(&mut world, h, &forward(), 240);

            assert_grounded_throughout(&trace);
            let standing = 6.0 * rise + floor_rest;
            let on_plateau: Vec<_> = trace.iter().filter(|s| s.position.z > 9.0).collect();
            assert!(!on_plateau.is_empty(), "never reached the plateau");
            for s in on_plateau {
                assert!(s.velocity.y.abs() < 0.05, "{s:?}");
                assert!(
                    s.position.y < standing + 0.02,
                    "hopped at the join: standing {standing}, {s:?}"
                );
            }
        }

        #[test]
        fn running_over_a_hill_crest_stays_grounded() {
            let mut world = PhysicsWorld::new();
            let rise = 20.0_f32.to_radians().tan();
            world.set_world_mesh(
                WorldMeshId(0),
                &slope_mesh(-8.0, 0.0, 0.0, 8.0 * rise),
                TEST_TAG,
            );
            world.set_world_mesh(
                WorldMeshId(1),
                &slope_mesh(0.0, 8.0 * rise, 10.0, -2.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, 2.0 * rise + 1.5, -6.0), 0.0);

            let trace = record(&mut world, h, &forward(), 220);

            assert_grounded_throughout(&trace);
            assert_velocity_y_where(&trace, 1.5, -SPEED * rise, "down the far side");
        }

        #[test]
        fn walking_from_level_ground_onto_a_downslope_stays_grounded() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(WorldMeshId(0), &slope_mesh(-10.0, 0.0, 0.0, 0.0), TEST_TAG);
            world.set_world_mesh(
                WorldMeshId(1),
                &slope_mesh(0.0, 0.0, 12.0, -12.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, 1.2, -4.0), 0.0);

            let trace = record(&mut world, h, &forward(), 200);

            assert_grounded_throughout(&trace);
            assert_velocity_y_where(&trace, 1.5, -slope_climb(), "on the downslope");
        }

        #[test]
        fn upslope_walker_releasing_input_stops_on_the_slope() {
            let mut world = PhysicsWorld::new();
            let rise = rise_per_run();
            world.set_world_mesh(
                WorldMeshId(0),
                &slope_mesh(-10.0, -10.0 * rise, 10.0, 10.0 * rise),
                TEST_TAG,
            );
            let h = rest_at(&mut world, Vec3::new(0.0, -5.0 * rise + 1.5, -5.0), 0.0);
            run_steadily(&mut world, h, 30);

            let trace = record(&mut world, h, &idle(), 120);

            assert_grounded_throughout(&trace);
            let end = trace.last().unwrap();
            assert!(end.velocity.length() < 1e-3, "{end:?}");
            let settled = &trace[trace.len() - 20..];
            for s in settled {
                assert!(
                    s.position.distance(end.position) < 1e-3,
                    "drifting: {:?} vs {:?}",
                    s.position,
                    end.position
                );
            }
        }
    }

    /// Tests of crouching under a 1.2 m ceiling (searchlight-sized capsule: 1.83 m standing,
    /// 1.1 m crouched).
    mod ceiling {
        use super::*;

        /// The ceiling's underside, above the floor.
        const LOW: f32 = 1.2;
        /// Skin the slide keeps from a surface; the hull may sit this close.
        const SKIN: f32 = 0.0115;
        const RADIUS: f32 = 0.405;

        fn settings() -> MoveSettings {
            MoveSettings {
                crouch_ticks: 8,
                ..test_settings()
            }
        }

        fn command(forward: f32, stance: Stance) -> CharacterCommand {
            CharacterCommand {
                forward,
                stance,
                ..CharacterCommand::default()
            }
        }

        /// A floor, a ceiling slab over z in [`z_from`, `z_to`] and a crouch-capable
        /// character standing at the origin.
        fn under_a_ceiling(z_from: f32, z_to: f32) -> (PhysicsWorld, CharacterHandle) {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            world.set_world_mesh(WorldMeshId(1), &ceiling_mesh(LOW, z_from, z_to), TEST_TAG);
            let h = world.add_character(CharacterSpawn {
                position: Vec3::new(0.0, 1.0, 0.0),
                yaw: 0.0,
                pitch: 0.0,
                body: crouching_body(),
            });
            settle_on_floor(&mut world, &[h]);
            (world, h)
        }

        /// One tick; the state after it and the impacts above numeric noise.
        fn tick(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            command: &CharacterCommand,
        ) -> (CharacterState, Vec<Impact>) {
            let impacts = world
                .move_character(h, command, &settings(), DT)
                .expect("character is live")
                .into_iter()
                .filter(|i| i.speed > 1e-3)
                .collect();
            world.step(DT);
            (state(world, h), impacts)
        }

        fn crouch_in_place(world: &mut PhysicsWorld, h: CharacterHandle) {
            for _ in 0..12 {
                tick(world, h, &command(0.0, Stance::Crouch));
            }
        }

        #[test]
        fn a_crouched_character_walks_under_a_1_2_m_ceiling() {
            let (mut world, h) = under_a_ceiling(2.0, 6.0);
            crouch_in_place(&mut world, h);
            let crouched = state(&world, h);

            let mut impacts = Vec::new();
            let mut path = Vec::new();
            for _ in 0..130 {
                let (after, hit) = tick(&mut world, h, &command(1.0, Stance::Crouch));
                impacts.extend(hit);
                path.push(after);
            }

            assert_eq!(crouched.stance, Stance::Crouch, "it crouched in the open");
            assert_eq!(impacts, Vec::new(), "it brushed the ceiling or its edge");
            assert!(
                path.iter().any(|s| (3.0..5.0).contains(&s.position.z)),
                "it was never under the ceiling"
            );
            let last = path.last().expect("the walk ran");
            assert!(
                last.position.z > 7.0,
                "it came out past the ceiling: {last:?}"
            );
            assert!(path.iter().all(|s| s.stance == Stance::Crouch));
        }

        #[test]
        fn standing_under_a_low_ceiling_is_refused_until_clear() {
            let (mut world, h) = under_a_ceiling(3.0, 6.0);
            crouch_in_place(&mut world, h);
            let mut under = state(&world, h);
            for _ in 0..200 {
                if under.position.z >= 4.5 {
                    break;
                }
                under = tick(&mut world, h, &command(1.0, Stance::Crouch)).0;
            }
            let crouched_centre = under.position.y;
            assert_eq!(under.stance, Stance::Crouch);
            assert!(under.position.z >= 4.5, "setup: {under:?}");

            let mut refused = Vec::new();
            for _ in 0..20 {
                refused.push(tick(&mut world, h, &command(0.0, Stance::Stand)).0);
            }
            let mut previous = *refused.last().expect("the stand was asked");
            let mut stood_at = None;
            let mut walked = Vec::new();
            for _ in 0..200 {
                let (after, _) = tick(&mut world, h, &command(1.0, Stance::Stand));
                walked.push((previous.position.z, after));
                if after.stance == Stance::Stand {
                    stood_at = Some(previous.position.z);
                    break;
                }
                previous = after;
            }

            assert!(
                refused.iter().all(|s| s.stance == Stance::Crouch),
                "it stood up under the ceiling: {refused:?}"
            );
            assert!(
                refused
                    .iter()
                    .all(|s| (s.position.y - crouched_centre).abs() < 0.05),
                "the crouched hull moved: {refused:?}"
            );
            let clear = 6.0 + RADIUS;
            let stood_at = stood_at.expect("it never stood after walking out");
            assert!(
                stood_at > clear,
                "it stood with the hull still under the edge: from z {stood_at}"
            );
            assert!(
                stood_at < clear + 4.0 * DT + 0.01,
                "it stayed crouched for a tick past the edge: stood from z {stood_at}"
            );
            let stood = walked.last().expect("it walked").1;
            assert!(
                stood.position.y > crouched_centre + 0.3,
                "the standing hull is taller: {stood:?}"
            );
        }

        #[test]
        fn crouching_on_the_tick_of_the_edge_passes_under_it() {
            let (mut world, h) = under_a_ceiling(3.0, 6.0);
            let run = command(1.0, Stance::Stand);
            let mut at_edge = state(&world, h);
            for _ in 0..200 {
                if at_edge.position.z + RADIUS + SKIN + 4.0 * DT >= 3.0 {
                    break;
                }
                let (after, impacts) = tick(&mut world, h, &run);
                assert_eq!(impacts, Vec::new(), "it hit the edge early: {after:?}");
                at_edge = after;
            }
            assert!(
                at_edge.position.z + RADIUS < 3.0,
                "setup: the standing hull is not yet at the edge: {at_edge:?}"
            );

            let (crouching, impacts) = tick(&mut world, h, &command(1.0, Stance::Crouch));

            assert_eq!(impacts, Vec::new(), "the crouch tick hit the edge");
            assert_eq!(crouching.stance, Stance::Crouch);
            assert!(
                crouching.position.z - at_edge.position.z > 0.9 * 4.0 * DT,
                "the slide was stopped at the edge: {at_edge:?} -> {crouching:?}"
            );
            let mut under = crouching;
            for _ in 0..40 {
                let (after, impacts) = tick(&mut world, h, &command(1.0, Stance::Crouch));
                assert_eq!(impacts, Vec::new(), "{after:?}");
                under = after;
            }
            assert!(under.position.z > 3.5, "it went under: {under:?}");
        }
    }

    /// The collider takes the crouched shape.
    mod reshape {
        use super::*;

        #[test]
        fn a_crouched_character_is_stood_on_at_its_crouched_top() {
            let settings = MoveSettings {
                crouch_ticks: 8,
                ..test_settings()
            };
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            let spawn = |y| CharacterSpawn {
                position: Vec3::new(0.0, y, 0.0),
                yaw: 0.0,
                pitch: 0.0,
                body: crouching_body(),
            };
            let below = world.add_character(spawn(1.0));
            let above = world.add_character(spawn(6.0));
            let crouch = CharacterCommand {
                stance: Stance::Crouch,
                ..CharacterCommand::default()
            };

            for _ in 0..200 {
                world
                    .move_character(below, &crouch, &settings, DT)
                    .expect("character is live");
                world
                    .move_character(above, &idle(), &settings, DT)
                    .expect("character is live");
                world.step(DT);
            }

            let rider = state(&world, above);
            assert!(
                (1.9..2.3).contains(&rider.position.y),
                "it rests at the crouched top (1.1) plus its half height (0.915), not the standing top: {rider:?}"
            );
            assert_eq!(state(&world, below).stance, Stance::Crouch);
        }
    }

    /// A crouching body with a 1.8 m prone hull lying along the facing.
    mod prone {
        use super::*;
        use std::f32::consts::FRAC_PI_2;

        /// The prone hull's radius, which is also how high its centre rides above the floor.
        const RADIUS: f32 = 0.3;
        /// Half the prone hull's length.
        const HALF: f32 = 0.9;
        /// Skin the slide keeps from a surface.
        const SKIN: f32 = 0.0115;

        fn settings() -> MoveSettings {
            MoveSettings {
                crouch_ticks: 8,
                prone_ticks: 20,
                lean_ticks: 0,
                ..test_settings()
            }
        }

        fn command(forward: f32, stance: Stance) -> CharacterCommand {
            CharacterCommand {
                forward,
                stance,
                ..CharacterCommand::default()
            }
        }

        /// A floor and `meshes`, with a character on the floor at the origin facing `yaw`.
        fn on_a_floor_with(meshes: &[WorldMesh], yaw: f32) -> (PhysicsWorld, CharacterHandle) {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            for (id, mesh) in meshes.iter().enumerate() {
                world.set_world_mesh(WorldMeshId(id as u64 + 1), mesh, TEST_TAG);
            }
            let h = world.add_character(CharacterSpawn {
                position: Vec3::new(0.0, 1.0, 0.0),
                yaw,
                pitch: 0.0,
                body: prone_body(),
            });
            settle_on_floor(&mut world, &[h]);
            (world, h)
        }

        /// One tick; the state after it and the impacts above numeric noise.
        fn tick(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            command: &CharacterCommand,
        ) -> (CharacterState, Vec<Impact>) {
            let impacts = world
                .move_character(h, command, &settings(), DT)
                .expect("character is live")
                .into_iter()
                .filter(|i| i.speed > 1e-3)
                .collect();
            world.step(DT);
            (state(world, h), impacts)
        }

        /// Holds `stance` until the character has settled in it; panics if it never does.
        fn settle_in(world: &mut PhysicsWorld, h: CharacterHandle, stance: Stance) {
            for _ in 0..80 {
                let (after, _) = tick(world, h, &command(0.0, stance));
                if after.stance == stance && after.from == stance {
                    return;
                }
            }
            panic!(
                "the character never settled in {stance:?}: {:?}",
                state(world, h)
            );
        }

        fn lie_down(world: &mut PhysicsWorld, h: CharacterHandle) {
            settle_in(world, h, Stance::Crouch);
            settle_in(world, h, Stance::Prone);
        }

        #[test]
        fn going_prone_facing_a_close_wall_is_refused() {
            for wall in [0.5, 0.8] {
                let (mut world, h) = on_a_floor_with(&[wall_mesh(wall)], 0.0);
                settle_in(&mut world, h, Stance::Crouch);
                let crouched = state(&world, h);

                let after: Vec<_> = (0..40)
                    .map(|_| tick(&mut world, h, &command(0.0, Stance::Prone)).0)
                    .collect();

                assert!(
                    after.iter().all(|s| s.stance == Stance::Crouch),
                    "wall {wall} m ahead: {after:?}"
                );
                let last = after.last().expect("it ticked");
                assert!(
                    (last.position - crouched.position).length() < 0.01,
                    "wall {wall} m ahead: {last:?}"
                );
            }
        }

        #[test]
        fn a_wall_beside_a_prone_character_never_blocks_its_crawl() {
            let (mut world, h) = on_a_floor_with(&[x_wall_mesh(0.5)], 0.0);
            lie_down(&mut world, h);

            let mut impacts = Vec::new();
            for _ in 0..80 {
                impacts.extend(tick(&mut world, h, &command(1.0, Stance::Prone)).1);
            }

            let crawled = state(&world, h);
            assert_eq!(
                impacts,
                Vec::new(),
                "the side wall at 0.5 m blocked the crawl"
            );
            assert_eq!(crawled.stance, Stance::Prone);
            assert!(crawled.position.z > 3.0, "{crawled:?}");
        }

        #[test]
        fn the_prone_head_end_stops_at_a_wall_ahead() {
            let (mut world, h) = on_a_floor_with(&[wall_mesh(3.0)], 0.0);
            lie_down(&mut world, h);

            for _ in 0..120 {
                tick(&mut world, h, &command(1.0, Stance::Prone));
            }

            let at_the_wall = state(&world, h);
            assert_eq!(at_the_wall.stance, Stance::Prone);
            assert!(
                (at_the_wall.position.z - (3.0 - HALF - SKIN)).abs() < 0.02,
                "the head end stops at the wall, not the centre's radius: {at_the_wall:?}"
            );
        }

        #[test]
        fn a_prone_character_crawls_off_a_nosing_and_stays_grounded() {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            world.set_world_mesh(WorldMeshId(1), &step_box_mesh(-3.0, 4.0, 0.3), TEST_TAG);
            let h = world.add_character(CharacterSpawn {
                position: Vec3::new(0.0, 1.8, 0.0),
                yaw: 0.0,
                pitch: 0.0,
                body: prone_body(),
            });
            settle_on_floor(&mut world, &[h]);
            lie_down(&mut world, h);

            let path: Vec<_> = (0..60)
                .map(|_| tick(&mut world, h, &command(1.0, Stance::Prone)).0)
                .collect();

            let last = path.last().expect("it ticked");
            assert!(last.position.z > 2.0, "it is stuck at the nosing: {last:?}");
            assert!(path.iter().all(|s| s.grounded), "{path:?}");
            assert!((last.position.y - RADIUS).abs() < 0.05, "{last:?}");
            assert!(path.iter().all(|s| s.stance == Stance::Prone));
        }

        #[test]
        fn a_prone_character_crawls_up_a_0_3_m_step_grounded() {
            let (mut world, h) = on_a_floor_with(&[step_box_mesh(1.0, 3.0, 0.3)], 0.0);
            lie_down(&mut world, h);

            let path: Vec<_> = (0..90)
                .map(|_| tick(&mut world, h, &command(1.0, Stance::Prone)).0)
                .collect();

            // The step's top runs from z 1 to 4; read it mid-top, past the riser.
            let on_top = path
                .iter()
                .find(|s| s.position.z > 2.5)
                .expect("it is stuck at the riser");
            assert!(path.iter().all(|s| s.grounded), "{path:?}");
            assert!(
                (on_top.position.y - (RADIUS + 0.3)).abs() < 0.05,
                "{on_top:?}"
            );
        }

        #[test]
        fn a_prone_turn_into_a_wall_is_clamped() {
            let (mut world, h) = on_a_floor_with(&[x_wall_mesh(0.6)], 0.0);
            lie_down(&mut world, h);
            let turn = CharacterCommand {
                yaw_delta: FRAC_PI_2,
                ..command(0.0, Stance::Prone)
            };

            let (turned, _) = tick(&mut world, h, &turn);
            let mut later = Vec::new();
            for _ in 0..10 {
                later.push(tick(&mut world, h, &turn).0.yaw);
            }

            // The capsule's segment is 0.6 m either side of the centre, so at `yaw` it reaches
            // 0.6 sin(yaw) + 0.3 toward the wall.
            let reach = |yaw: f32| 0.6 * yaw.sin() + RADIUS;
            assert!(turned.yaw < FRAC_PI_2, "{turned:?}");
            assert!(
                turned.yaw > 0.45,
                "it turns as far as four bisections find (28 degrees), not a hair: {turned:?}"
            );
            assert!(
                reach(turned.yaw) < 0.6,
                "the hull overlaps the wall: {turned:?}"
            );
            for yaw in later {
                assert!(reach(yaw) < 0.6, "it turned into the wall: yaw {yaw}");
            }
        }

        #[test]
        fn the_prone_eye_is_at_the_games_height() {
            let (mut world, h) = on_a_floor_with(&[], 0.0);
            lie_down(&mut world, h);

            let (prone, _) = tick(&mut world, h, &command(0.0, Stance::Prone));

            let eye = prone.eye_position();
            assert!(
                (eye.y - 0.35).abs() < 5e-4,
                "the eye is 0.35 m above the ground: {eye:?}"
            );
            assert!(
                (eye.z - prone.position.z - (HALF - RADIUS)).abs() < 1e-3,
                "the eye is at the head end of the hull: {prone:?}"
            );
            assert!((eye.x - prone.position.x).abs() < 1e-3, "{prone:?}");
        }

        #[test]
        fn a_prone_character_crawls_grounded_at_any_yaw() {
            for yaw in [0.0, 0.5, 1.0, FRAC_PI_2] {
                let (mut world, h) = on_a_floor_with(&[], yaw);
                lie_down(&mut world, h);
                let start = state(&world, h);
                let facing = Vec3::new(yaw.sin(), 0.0, yaw.cos());

                let path: Vec<_> = (0..60)
                    .map(|_| tick(&mut world, h, &command(1.0, Stance::Prone)).0)
                    .collect();

                for s in &path {
                    assert!(s.grounded, "yaw {yaw}: {s:?}");
                    assert_eq!(s.stance, Stance::Prone, "yaw {yaw}");
                    assert!(
                        (s.position.y - RADIUS).abs() < 0.05,
                        "yaw {yaw}: the lying centre rides a radius above the floor: {s:?}"
                    );
                    assert!((s.yaw - yaw).abs() < 1e-5, "yaw {yaw}: {s:?}");
                }
                let moved = path.last().expect("it ticked").position - start.position;
                assert!(moved.dot(facing) > 2.0, "yaw {yaw}: crawled {moved:?}");
                assert!(
                    (moved - facing * moved.dot(facing)).with_y(0.0).length() < 0.1,
                    "yaw {yaw}: drifted sideways {moved:?}"
                );
            }
        }

        #[test]
        fn standing_from_prone_under_a_low_ceiling_stops_at_crouch() {
            let (mut world, h) = on_a_floor_with(&[ceiling_mesh(1.2, 2.0, 8.0)], 0.0);
            lie_down(&mut world, h);
            let mut under = state(&world, h);
            for _ in 0..200 {
                if under.position.z >= 4.5 {
                    break;
                }
                under = tick(&mut world, h, &command(1.0, Stance::Prone)).0;
            }
            assert!(
                under.position.z >= 4.5,
                "setup: it crawled under: {under:?}"
            );

            let after: Vec<_> = (0..60)
                .map(|_| tick(&mut world, h, &command(0.0, Stance::Stand)).0)
                .collect();

            let last = after.last().expect("it ticked");
            assert_eq!((last.stance, last.from), (Stance::Crouch, Stance::Crouch));
            assert!(
                after.iter().all(|s| s.stance != Stance::Stand),
                "it stood up under the ceiling: {after:?}"
            );
            assert!(last.position.y < 0.7, "the crouched centre: {last:?}");
        }
    }

    mod lean {
        use super::super::super::test_support::x_wall_mesh_reversed;
        use super::*;
        use crate::movement::{Lean, LeanReach};

        const UPRIGHT_DISTANCE: f32 = 0.35;
        const PRONE_DISTANCE: f32 = 0.15;
        const HEAD_RADIUS: f32 = 0.1;
        const EPS: f32 = 2e-3;

        fn upright_roll() -> f32 {
            12.0_f32.to_radians()
        }

        fn prone_roll() -> f32 {
            20.0_f32.to_radians()
        }

        fn reach() -> Lean {
            Lean {
                upright: LeanReach {
                    distance: UPRIGHT_DISTANCE,
                    roll: upright_roll(),
                },
                prone: LeanReach {
                    distance: PRONE_DISTANCE,
                    roll: prone_roll(),
                },
                head_radius: HEAD_RADIUS,
            }
        }

        /// The searchlight-sized body that crouches and goes prone, and leans.
        fn leaning_body() -> CharacterBody {
            CharacterBody {
                lean: reach(),
                ..prone_body()
            }
        }

        /// A 0.1 m radius hull, slim enough to stand with a wall 0.15 m from its eye and the
        /// hull clear of that wall.
        fn slim_body() -> CharacterBody {
            CharacterBody {
                standing: Stature {
                    hull: Hull {
                        shape: HullShape::Capsule,
                        radius: 0.1,
                        length: 1.83,
                    },
                    eye_height: 1.63,
                },
                crouched: None,
                prone: None,
                lean: reach(),
            }
        }

        fn settings() -> MoveSettings {
            MoveSettings {
                crouch_ticks: 8,
                prone_ticks: 20,
                lean_ticks: 6,
                ..test_settings()
            }
        }

        fn command(stance: Stance, lean: f32) -> CharacterCommand {
            CharacterCommand {
                stance,
                lean,
                ..CharacterCommand::default()
            }
        }

        fn world_with(
            meshes: &[WorldMesh],
            body: CharacterBody,
        ) -> (PhysicsWorld, CharacterHandle) {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            for (id, mesh) in meshes.iter().enumerate() {
                world.set_world_mesh(WorldMeshId(id as u64 + 1), mesh, TEST_TAG);
            }
            let h = world.add_character(CharacterSpawn {
                position: Vec3::new(0.0, 1.0, 0.0),
                yaw: 0.0,
                pitch: 0.0,
                body,
            });
            (world, h)
        }

        /// One tick; the state after it and the impacts above numeric noise.
        fn tick(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            command: &CharacterCommand,
        ) -> (CharacterState, Vec<Impact>) {
            let impacts = world
                .move_character(h, command, &settings(), DT)
                .expect("character is live")
                .into_iter()
                .filter(|i| i.speed > 1e-3)
                .collect();
            world.step(DT);
            (state(world, h), impacts)
        }

        fn hold(
            world: &mut PhysicsWorld,
            h: CharacterHandle,
            command: &CharacterCommand,
            ticks: usize,
        ) -> CharacterState {
            let mut last = state(world, h);
            for _ in 0..ticks {
                last = tick(world, h, command).0;
            }
            last
        }

        #[test]
        fn a_full_lean_shifts_and_rolls_the_eye_in_each_stance() {
            let cases = [
                (Stance::Stand, UPRIGHT_DISTANCE, upright_roll()),
                (Stance::Crouch, UPRIGHT_DISTANCE, upright_roll()),
                (Stance::Prone, PRONE_DISTANCE, prone_roll()),
            ];
            for (stance, distance, roll) in cases {
                let (mut world, h) = world_with(&[], leaning_body());
                set_one_volume(
                    &mut world,
                    h,
                    volume(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.45, 0.8, 0.2), HEAD),
                );
                let upright = hold(&mut world, h, &command(stance, 0.0), 80);
                assert_eq!(
                    (upright.stance, upright.from),
                    (stance, stance),
                    "setup: settled"
                );

                let leaned = hold(&mut world, h, &command(stance, 1.0), 20);

                let shift = leaned.eye_position() - upright.eye_position();
                let right = Vec3::new(-1.0, 0.0, 0.0);
                assert!(
                    shift.distance(right * distance) < EPS,
                    "{stance:?}: the eye moved {shift:?}, expected {:?}",
                    right * distance
                );
                assert!(
                    (leaned.roll - roll).abs() < EPS,
                    "{stance:?}: roll {}, expected {roll}",
                    leaned.roll
                );
                assert!(
                    leaned.position.distance(upright.position) < EPS,
                    "{stance:?}: the hull moved"
                );
            }
        }

        #[test]
        fn another_characters_hit_volume_on_the_lean_path_does_not_stop_the_lean() {
            let (mut world, h) = world_with(&[], leaning_body());
            let other = world.add_character(Vec3::new(-1.0, 1.0, 0.0));
            set_one_volume(
                &mut world,
                other,
                volume(Vec3::new(0.7, 0.7, 0.0), Vec3::splat(0.3), HEAD),
            );
            let upright = hold(&mut world, h, &command(Stance::Stand, 0.0), 30);

            let leaned = hold(&mut world, h, &command(Stance::Stand, 1.0), 20);

            let shift = leaned.eye_position() - upright.eye_position();
            assert!(
                shift.distance(Vec3::new(-UPRIGHT_DISTANCE, 0.0, 0.0)) < EPS,
                "the eye moved {shift:?}"
            );
        }

        #[test]
        fn a_wall_stops_the_lean_short() {
            let (mut world, h) = world_with(&[x_wall_mesh(0.15)], slim_body());
            let upright = hold(&mut world, h, &command(Stance::Stand, 0.0), 30);

            let leaned = hold(&mut world, h, &command(Stance::Stand, -1.0), 20);

            let eye = leaned.eye_position().x;
            assert!(
                eye + HEAD_RADIUS < 0.15 - 1e-3,
                "the eye's ball is not clear of the wall: eye at x {eye}"
            );
            assert!(
                eye - upright.eye_position().x > 0.02,
                "it leaned toward the wall until stopped: eye at x {eye}"
            );
            assert!(
                (leaned.roll / -upright_roll() - leaned.eye.x / UPRIGHT_DISTANCE).abs() < EPS,
                "the roll shrinks with the clamp: roll {}, eye {:?}",
                leaned.roll,
                leaned.eye
            );
            assert!(
                (leaned.lean + 1.0).abs() < EPS,
                "the lean reached stays full: {}",
                leaned.lean
            );
        }

        #[test]
        fn a_body_with_no_lean_reach_never_moves_its_eye_or_rolls() {
            let body = CharacterBody {
                lean: Lean::default(),
                ..prone_body()
            };
            let run = |lean: f32| {
                let (mut world, h) = world_with(&[], body);
                hold(&mut world, h, &command(Stance::Stand, lean), 30)
            };

            let upright = run(0.0);

            for lean in [1.0, -1.0] {
                let leaned = run(lean);
                assert_eq!(
                    leaned.eye.to_array().map(f32::to_bits),
                    upright.eye.to_array().map(f32::to_bits),
                    "lean {lean}"
                );
                assert_eq!(leaned.roll, 0.0, "lean {lean}");
            }
        }

        const SETTLED_TICKS: usize = 10;

        #[test]
        fn leaning_never_moves_the_hull() {
            let commands: Vec<CharacterCommand> = (0..90)
                .map(|tick| CharacterCommand {
                    forward: if tick < 30 { 0.0 } else { 0.5 },
                    ..command(Stance::Stand, 0.0)
                })
                .collect();
            let run = |lean: f32| {
                let (mut world, h) = world_with(&[x_wall_mesh_reversed(-0.15)], slim_body());
                let mut positions = Vec::new();
                let mut impacts = Vec::new();
                let mut last = state(&world, h);
                for (index, command) in commands.iter().enumerate() {
                    let (after, hit) = tick(&mut world, h, &CharacterCommand { lean, ..*command });
                    positions.push(after.position);
                    // The spawn drops onto the floor in the first ticks; that landing is not the wall.
                    if index >= SETTLED_TICKS {
                        impacts.extend(hit);
                    }
                    last = after;
                }
                (positions, impacts, last)
            };

            let (upright, upright_impacts, _) = run(0.0);
            let (leaning, leaning_impacts, last) = run(1.0);

            assert!(
                last.lean > 0.99 && last.roll > 0.0,
                "setup: it leaned {last:?}"
            );
            assert!(last.position.z > 1.0, "setup: it walked {last:?}");
            assert!(
                last.eye.x > -UPRIGHT_DISTANCE + 0.1,
                "setup: the wall clamped the lean {last:?}"
            );
            assert_eq!(leaning.len(), upright.len());
            let diverged = leaning.iter().zip(&upright).position(|(a, b)| {
                a.to_array().map(f32::to_bits) != b.to_array().map(f32::to_bits)
            });
            assert_eq!(diverged, None, "the leaning hull went a different way");
            assert!(upright_impacts.is_empty(), "setup: {upright_impacts:?}");
            assert!(leaning_impacts.is_empty(), "{leaning_impacts:?}");
        }

        type Script = Vec<CharacterCommand>;

        /// 300 ticks of leans in both directions, reversals, a half lean and stance legs that
        /// overlap them, walking for a stretch.
        fn script() -> Script {
            (0..300)
                .map(|tick| {
                    let stance = match tick {
                        40..90 => Stance::Crouch,
                        90..180 => Stance::Prone,
                        180..210 => Stance::Crouch,
                        _ => Stance::Stand,
                    };
                    let lean = match tick {
                        20..80 => 1.0,
                        80..140 => -1.0,
                        160..200 => 1.0,
                        200..260 => -1.0,
                        260..300 => 0.5,
                        _ => 0.0,
                    };
                    let forward = if (100..170).contains(&tick) { 0.4 } else { 0.0 };
                    CharacterCommand {
                        forward,
                        ..command(stance, lean)
                    }
                })
                .collect()
        }

        /// What the game reads from a character each tick, as raw bits.
        type Reading = ([u32; 3], u32, u32);

        fn reading(s: &CharacterState) -> Reading {
            (
                s.eye_position().to_array().map(f32::to_bits),
                s.roll.to_bits(),
                s.lean.to_bits(),
            )
        }

        /// A wall 0.42 m to the character's left: standing, a full lean runs into it.
        fn walled_world(
            extra_character: bool,
        ) -> (PhysicsWorld, CharacterHandle, Option<CharacterHandle>) {
            let (mut world, h) = world_with(&[x_wall_mesh(0.42)], leaning_body());
            let other = extra_character.then(|| world.add_character(Vec3::new(-6.0, 1.2, -6.0)));
            (world, h, other)
        }

        fn run(
            script: &[CharacterCommand],
            extra_character: bool,
        ) -> (Vec<Reading>, Vec<CharacterState>) {
            let (mut world, h, other) = walled_world(extra_character);
            let mut readings = Vec::new();
            let mut states = Vec::new();
            for command in script {
                if let Some(other) = other {
                    world
                        .move_character(other, &idle(), &settings(), DT)
                        .expect("the other character is live");
                }
                world
                    .move_character(h, command, &settings(), DT)
                    .expect("character is live");
                world.step(DT);
                let after = state(&world, h);
                readings.push(reading(&after));
                states.push(after);
            }
            (readings, states)
        }

        #[test]
        fn replaying_leans_and_stances_reproduces_eye_and_roll_exactly() {
            let script = script();
            let bytes = postcard::to_allocvec(&script).expect("the script serialises");
            let decoded: Script = postcard::from_bytes(&bytes).expect("the script deserialises");
            let (recorded, states) = run(&script, true);

            let (replayed, _) = run(&decoded, true);

            assert_eq!(recorded.len(), 300);
            let diverged = recorded.iter().zip(&replayed).position(|(a, b)| a != b);
            assert_eq!(diverged, None, "the replay diverged from the recording");
            assert!(
                states.iter().any(|s| s.lean > 0.99 && s.roll > 0.1),
                "the script never leaned right"
            );
            assert!(
                states.iter().any(|s| s.lean < -0.99 && s.roll < -0.1),
                "the script never leaned left"
            );
            assert!(
                states
                    .iter()
                    .any(|s| s.stance == Stance::Prone && s.lean.abs() > 0.99),
                "the script never leaned prone"
            );
            assert!(
                states
                    .iter()
                    .any(|s| s.lean.abs() > 0.1 && s.lean.abs() < 0.9),
                "the script was never part-way through a lean"
            );
            assert!(
                states.iter().any(|s| s.stance == Stance::Stand
                    && s.lean < -0.99
                    && (0.2..0.34).contains(&s.eye.x)),
                "the wall never clamped a full left lean"
            );
        }
    }

    mod restore {
        use super::*;
        use crate::movement::{Lean, LeanReach};
        use crate::world::{LooseId, LooseShape, LooseSpawn, LooseState};
        use proptest::prelude::*;

        type Pattern<'a> = &'a dyn Fn(usize) -> CharacterCommand;

        const TICKS: usize = 300;

        /// A body that crouches, goes prone and leans.
        fn body() -> CharacterBody {
            CharacterBody {
                lean: Lean {
                    upright: LeanReach {
                        distance: 0.3,
                        roll: 0.2,
                    },
                    prone: LeanReach {
                        distance: 0.2,
                        roll: 0.15,
                    },
                    head_radius: 0.1,
                },
                ..prone_body()
            }
        }

        fn settings() -> MoveSettings {
            MoveSettings {
                autohop: false,
                crouch_ticks: 12,
                prone_ticks: 12,
                lean_ticks: 8,
                ..strategy_settings()
            }
        }

        /// A floor, a low step, a wall ahead and a ceiling too low to stand under, behind.
        fn geometry_world() -> PhysicsWorld {
            let mut world = PhysicsWorld::new();
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            world.set_world_mesh(WorldMeshId(1), &step_box_mesh(2.0, 2.0, 0.45), TEST_TAG);
            world.set_world_mesh(WorldMeshId(2), &wall_mesh(9.0), TEST_TAG);
            world.set_world_mesh(WorldMeshId(3), &ceiling_mesh(1.3, -8.0, -1.0), TEST_TAG);
            world
        }

        fn spawn_at(world: &mut PhysicsWorld, position: Vec3) -> CharacterHandle {
            world.add_character(CharacterSpawn {
                position,
                yaw: 0.0,
                pitch: 0.0,
                body: body(),
            })
        }

        fn tick(world: &mut PhysicsWorld, handle: CharacterHandle, command: &CharacterCommand) {
            world
                .move_character(handle, command, &settings(), DT)
                .expect("character is live");
            world.step(DT);
        }

        fn walk(_: usize) -> CharacterCommand {
            CharacterCommand {
                forward: 1.0,
                ..idle()
            }
        }

        /// Walks, turns, jumps, changes stance and leans, so the 300 ticks meet the step, the
        /// wall and the ceiling.
        fn tail(t: usize) -> CharacterCommand {
            CharacterCommand {
                forward: if t % 150 < 120 { 1.0 } else { -0.5 },
                right: if t % 70 < 15 { 0.6 } else { 0.0 },
                yaw_delta: if t % 90 < 30 { 0.05 } else { -0.02 },
                pitch_delta: 0.0,
                jump: t % 61 == 7,
                stance: [Stance::Stand, Stance::Crouch, Stance::Stand, Stance::Prone][(t / 40) % 4],
                lean: [0.0, 1.0, -1.0, 0.5][(t / 25) % 4],
                carry: None,
            }
        }

        /// A world with the geometry and one character that ran `setup` for `ticks` and then had
        /// `effects` queued.
        fn saved(
            setup: Pattern,
            ticks: usize,
            effects: &[CharacterEffect],
        ) -> (PhysicsWorld, CharacterHandle) {
            let mut world = geometry_world();
            let h = spawn_at(&mut world, Vec3::new(0.0, 0.95, 0.0));
            for t in 0..ticks {
                tick(&mut world, h, &setup(t));
            }
            for effect in effects {
                world.queue_effect(h, *effect).expect("character is live");
            }
            (world, h)
        }

        /// Restores the character's record into a fresh world and runs both worlds for
        /// `TICKS` ticks of `commands`, requiring equal state after every tick.
        fn assert_steps_on_bit_equal(
            original: &mut PhysicsWorld,
            handle: CharacterHandle,
            commands: Pattern,
        ) {
            let record = original
                .character_record(handle)
                .expect("character is live");
            let mut fresh = geometry_world();
            let restored = fresh.restore_character(&record, body());
            assert_eq!(
                fresh.character_record(restored),
                Some(record),
                "the restore reads back the record"
            );

            let mut travelled = 0.0;
            for t in 0..TICKS {
                let before = state(original, handle).position;
                tick(original, handle, &commands(t));
                tick(&mut fresh, restored, &commands(t));
                let expected = state(original, handle);
                assert_eq!(state(&fresh, restored), expected, "tick {t} diverged");
                travelled += expected.position.distance(before);
            }

            assert!(travelled > 10.0, "the run went nowhere: {travelled} m");
        }

        fn horizontal_speed(state: &CharacterState) -> f32 {
            state.velocity.with_y(0.0).length()
        }

        #[test]
        fn restored_walking_character_steps_on_bit_equal() {
            let (mut world, h) = saved(&walk, 15, &[]);
            let at_k = state(&world, h);
            assert!(at_k.grounded, "{at_k:?}");
            assert!(horizontal_speed(&at_k) > 1.0, "{at_k:?}");

            assert_steps_on_bit_equal(&mut world, h, &tail);
        }

        #[test]
        fn restored_airborne_character_with_jump_held_steps_on_bit_equal() {
            let setup = |t: usize| CharacterCommand {
                jump: t >= 10,
                forward: 1.0,
                ..idle()
            };
            let (mut world, h) = saved(&setup, 16, &[]);
            let at_k = state(&world, h);
            assert!(!at_k.grounded, "{at_k:?}");
            assert!(at_k.jump_held, "{at_k:?}");
            let held = |t: usize| CharacterCommand {
                jump: t < 90 || tail(t).jump,
                ..tail(t)
            };

            assert_steps_on_bit_equal(&mut world, h, &held);
        }

        #[test]
        fn restored_mid_crouch_character_steps_on_bit_equal() {
            let setup = |t: usize| CharacterCommand {
                stance: if t >= 10 {
                    Stance::Crouch
                } else {
                    Stance::Stand
                },
                ..idle()
            };
            let (mut world, h) = saved(&setup, 15, &[]);
            let at_k = state(&world, h);
            assert_eq!(at_k.stance, Stance::Crouch);
            assert!(
                0 < at_k.progress && at_k.progress < settings().crouch_ticks,
                "{at_k:?}"
            );

            assert_steps_on_bit_equal(&mut world, h, &tail);
        }

        #[test]
        fn restored_prone_character_steps_on_bit_equal() {
            let setup = |t: usize| CharacterCommand {
                stance: if t >= 10 {
                    Stance::Prone
                } else {
                    Stance::Stand
                },
                ..idle()
            };
            let (mut world, h) = saved(&setup, 50, &[]);
            let at_k = state(&world, h);
            assert_eq!(at_k.stance, Stance::Prone);
            assert_eq!(at_k.from, Stance::Prone, "the leg into prone is over");
            assert_eq!(at_k.progress, settings().prone_ticks);
            assert!(at_k.grounded, "{at_k:?}");

            assert_steps_on_bit_equal(&mut world, h, &tail);
        }

        #[test]
        fn restored_leaning_character_steps_on_bit_equal() {
            let setup = |t: usize| CharacterCommand {
                lean: if t >= 10 { 1.0 } else { 0.0 },
                ..idle()
            };
            let (mut world, h) = saved(&setup, 14, &[]);
            let at_k = state(&world, h);
            assert!(at_k.lean != 0.0, "{at_k:?}");

            assert_steps_on_bit_equal(&mut world, h, &tail);
        }

        #[test]
        fn restored_character_with_queued_effects_steps_on_bit_equal() {
            let queued = [
                CharacterEffect::SetVelocity(Vec3::new(0.0, 0.0, -3.0)),
                CharacterEffect::AddVelocity(Vec3::new(2.0, 0.0, 0.0)),
            ];
            let (mut world, h) = saved(&walk, 15, &queued);
            let record = world.character_record(h).expect("character is live");
            assert_eq!(record.effects, queued, "two effects, in queue order");

            assert_steps_on_bit_equal(&mut world, h, &tail);
        }

        #[test]
        fn restored_crouched_character_keeps_its_hull_under_a_low_ceiling() {
            let mut world = geometry_world();
            let h = spawn_at(&mut world, Vec3::new(0.0, 0.95, -9.5));
            let crouched_walk = CharacterCommand {
                forward: 1.0,
                stance: Stance::Crouch,
                ..idle()
            };
            for _ in 0..60 {
                tick(&mut world, h, &crouched_walk);
            }
            let saved = state(&world, h);
            assert_eq!(saved.stance, Stance::Crouch);
            assert!(
                (-7.0..-2.0).contains(&saved.position.z) && saved.position.y < 1.0,
                "not under the ceiling: {saved:?}"
            );
            let record = world.character_record(h).expect("character is live");
            let mut fresh = geometry_world();
            let restored = fresh.restore_character(&record, body());

            for t in 0..40 {
                tick(&mut world, h, &crouched_walk);
                tick(&mut fresh, restored, &crouched_walk);
                assert_eq!(
                    state(&fresh, restored),
                    state(&world, h),
                    "tick {t} diverged"
                );
            }

            let end = state(&fresh, restored);
            assert_eq!(end.stance, Stance::Crouch);
            assert!(end.position.z - saved.position.z > 1.0, "{end:?}");
            assert!(end.position.y < 1.0, "{end:?}");
        }

        #[test]
        fn restored_character_stays_grounded_on_its_first_tick() {
            let (mut world, h) = saved(&|_| idle(), 60, &[]);
            let standing = state(&world, h);
            assert!(standing.grounded, "{standing:?}");
            let record = world.character_record(h).expect("character is live");
            let mut fresh = geometry_world();
            let restored = fresh.restore_character(&record, body());

            fresh
                .move_character(restored, &idle(), &settings(), DT)
                .expect("character is live");
            world
                .move_character(h, &idle(), &settings(), DT)
                .expect("character is live");

            let after = state(&fresh, restored);
            assert!(after.grounded, "{after:?}");
            assert!(after.position.y >= standing.position.y - 1e-3, "{after:?}");
            assert_eq!(after, state(&world, h));
        }

        fn fixture() -> CharacterRecord {
            CharacterRecord {
                state: CharacterState {
                    position: Vec3::new(1.5, 2.25, -3.0),
                    velocity: Vec3::new(0.5, -1.0, 2.0),
                    yaw: 0.75,
                    pitch: -0.25,
                    grounded: true,
                    jump_held: true,
                    eye: Vec3::new(0.125, 0.5, -0.0625),
                    stance: Stance::Prone,
                    from: Stance::Crouch,
                    progress: 7,
                    anchor: Anchor::Head,
                    lean: -0.5,
                    roll: 0.125,
                },
                effects: vec![
                    CharacterEffect::AddVelocity(Vec3::new(1.0, 2.0, 3.0)),
                    CharacterEffect::Teleport {
                        position: Vec3::new(4.0, 5.0, 6.0),
                        keep_velocity: true,
                    },
                ],
            }
        }

        const PINNED: &[u8] = &[
            0, 0, 192, 63, 0, 0, 16, 64, 0, 0, 64, 192, 0, 0, 0, 63, 0, 0, 128, 191, 0, 0, 0, 64,
            0, 0, 64, 63, 0, 0, 128, 190, 1, 1, 0, 0, 0, 62, 0, 0, 0, 63, 0, 0, 128, 189, 2, 1, 7,
            1, 0, 0, 0, 191, 0, 0, 0, 62, 2, 0, 0, 0, 128, 63, 0, 0, 0, 64, 0, 0, 64, 64, 2, 0, 0,
            128, 64, 0, 0, 160, 64, 0, 0, 192, 64, 1,
        ];

        #[test]
        fn character_record_bytes_are_pinned() {
            let bytes = postcard::to_allocvec(&fixture()).expect("the record serialises");

            assert_eq!(bytes, PINNED);
            let decoded: CharacterRecord =
                postcard::from_bytes(PINNED).expect("the pinned bytes deserialise");
            assert_eq!(decoded, fixture());
        }

        fn vec3() -> impl Strategy<Value = Vec3> {
            (-50.0f32..50.0, -50.0f32..50.0, -50.0f32..50.0)
                .prop_map(|(x, y, z)| Vec3::new(x, y, z))
        }

        fn any_stance() -> impl Strategy<Value = Stance> {
            prop_oneof![
                Just(Stance::Stand),
                Just(Stance::Crouch),
                Just(Stance::Prone)
            ]
        }

        fn any_effect() -> impl Strategy<Value = CharacterEffect> {
            prop_oneof![
                vec3().prop_map(CharacterEffect::AddVelocity),
                vec3().prop_map(CharacterEffect::SetVelocity),
                (vec3(), any::<bool>()).prop_map(|(position, keep_velocity)| {
                    CharacterEffect::Teleport {
                        position,
                        keep_velocity,
                    }
                }),
                (-7.0f32..7.0, -3.0f32..3.0)
                    .prop_map(|(yaw, pitch)| CharacterEffect::SetLook { yaw, pitch }),
            ]
        }

        /// Finite fields, some outside what a step would leave: the restore copies verbatim.
        fn any_record() -> impl Strategy<Value = CharacterRecord> {
            let motion = (vec3(), vec3(), vec3());
            let look = (-7.0f32..7.0, -3.0f32..3.0);
            let flags = (any::<bool>(), any::<bool>());
            let leg = (any_stance(), any_stance(), any::<u16>());
            let anchor = prop_oneof![Just(Anchor::Feet), Just(Anchor::Head)];
            let lean = (-2.0f32..2.0, -1.0f32..1.0);
            let effects = proptest::collection::vec(any_effect(), 0..4);
            (motion, look, flags, leg, anchor, lean, effects).prop_map(
                |(
                    (position, velocity, eye),
                    (yaw, pitch),
                    (grounded, jump_held),
                    (stance, from, progress),
                    anchor,
                    (lean, roll),
                    effects,
                )| CharacterRecord {
                    state: CharacterState {
                        position,
                        velocity,
                        yaw,
                        pitch,
                        grounded,
                        jump_held,
                        eye,
                        stance,
                        from,
                        progress,
                        anchor,
                        lean,
                        roll,
                    },
                    effects,
                },
            )
        }

        proptest! {
            #[test]
            fn restore_then_record_round_trips(record in any_record()) {
                let mut world = PhysicsWorld::new();

                let h = world.restore_character(&record, body());

                prop_assert_eq!(world.character(h), Some(record.state));
                prop_assert_eq!(world.character_record(h), Some(record));
            }
        }

        #[test]
        fn characters_restored_in_reverse_order_step_on_bit_equal() {
            let positions = [
                Vec3::new(-1.6, 0.95, 6.0),
                Vec3::new(0.0, 0.95, 6.0),
                Vec3::new(1.6, 0.95, 6.0),
            ];
            let sideways = [-1.0_f32, 0.0, 1.0];
            let command = |who: usize, t: usize| CharacterCommand {
                right: sideways[who],
                forward: if who == 1 { 0.5 } else { 0.0 },
                yaw_delta: if t % 80 < 20 { 0.03 * who as f32 } else { 0.0 },
                ..idle()
            };
            let mut original = geometry_world();
            let handles = positions.map(|position| spawn_at(&mut original, position));
            for t in 0..30 {
                for (who, &h) in handles.iter().enumerate() {
                    original
                        .move_character(h, &command(who, t), &settings(), DT)
                        .expect("character is live");
                }
                original.step(DT);
            }
            let closest = (0..3)
                .flat_map(|a| (a + 1..3).map(move |b| (a, b)))
                .map(|(a, b)| {
                    let (pa, pb) = (state(&original, handles[a]), state(&original, handles[b]));
                    pa.position.with_y(0.0).distance(pb.position.with_y(0.0))
                })
                .fold(f32::MAX, f32::min);
            let touching = 2.0 * body().standing.hull.radius;
            assert!(
                closest <= touching + 0.05,
                "the capsules never touched: {closest} m apart, touching at {touching} m"
            );
            let records = handles.map(|h| original.character_record(h).expect("live"));
            let mut fresh = geometry_world();
            let mut restored = Vec::new();
            for record in records.iter().rev() {
                restored.push(fresh.restore_character(record, body()));
            }
            restored.reverse();

            for t in 30..30 + TICKS {
                for (who, &handle) in handles.iter().enumerate() {
                    original
                        .move_character(handle, &command(who, t), &settings(), DT)
                        .expect("character is live");
                }
                original.step(DT);
                for (who, &handle) in restored.iter().enumerate() {
                    fresh
                        .move_character(handle, &command(who, t), &settings(), DT)
                        .expect("character is live");
                }
                fresh.step(DT);
                for who in 0..3 {
                    assert_eq!(
                        state(&fresh, restored[who]),
                        state(&original, handles[who]),
                        "character {who} diverged at tick {t}"
                    );
                }
            }
        }

        #[test]
        fn restoring_beside_loose_objects_leaves_them_untouched() {
            let (source, source_h) = saved(&walk, 15, &[]);
            let record = CharacterRecord {
                state: state(&source, source_h),
                effects: Vec::new(),
            };
            let drop_pile = || {
                let mut world = geometry_world();
                let ids: Vec<LooseId> = [0.5, 1.5, 2.5]
                    .into_iter()
                    .map(|y| {
                        world.spawn_loose(&LooseSpawn {
                            position: Vec3::new(-6.0, y, 6.0),
                            ..LooseSpawn::new(
                                LooseShape::Box {
                                    half_extents: Vec3::splat(0.25),
                                },
                                1.0,
                            )
                        })
                    })
                    .collect();
                for _ in 0..10 {
                    world.step(DT);
                }
                (world, ids)
            };
            let loose_states = |world: &PhysicsWorld, ids: &[LooseId]| -> Vec<LooseState> {
                ids.iter().map(|&id| world.loose(id).unwrap()).collect()
            };
            let (mut world, pile) = drop_pile();
            let (mut twin, twin_pile) = drop_pile();
            let before = loose_states(&world, &pile);
            assert!(
                before.iter().any(|s| !s.asleep),
                "a loose body is awake at the restore: {before:?}"
            );

            let h = world.restore_character(&record, body());

            assert_eq!(
                loose_states(&world, &pile),
                before,
                "the restore moved or woke a loose object"
            );
            assert_eq!(world.character(h), Some(record.state));
            for t in 0..60 {
                tick(&mut world, h, &idle());
                twin.step(DT);
                assert_eq!(
                    loose_states(&world, &pile),
                    loose_states(&twin, &twin_pile),
                    "tick {t}: the restore changed the pile"
                );
            }
        }

        #[test]
        fn character_record_of_a_removed_character_is_none() {
            let mut world = PhysicsWorld::new();
            let h = world.add_character(Vec3::new(0.0, 10.0, 0.0));
            assert!(world.character_record(h).is_some(), "live to start with");
            world.remove_character(h).expect("character is live");

            let record = world.character_record(h);

            assert_eq!(record, None);
        }

        #[test]
        #[should_panic(expected = "hull")]
        fn restore_character_panics_on_an_impossible_hull() {
            let mut impossible = body();
            impossible.standing.hull.radius = 0.0;
            let mut world = PhysicsWorld::new();

            world.restore_character(&fixture(), impossible);
        }

        fn airborne_record() -> CharacterRecord {
            let (world, h) = saved(&walk, 15, &[]);
            CharacterRecord {
                state: CharacterState {
                    position: Vec3::new(0.5, 3.0, -0.5),
                    yaw: 2.5,
                    pitch: 0.7,
                    grounded: false,
                    ..state(&world, h)
                },
                effects: vec![
                    CharacterEffect::SetVelocity(Vec3::new(0.0, 1.0, 2.0)),
                    CharacterEffect::AddVelocity(Vec3::new(1.0, 0.0, 0.0)),
                    CharacterEffect::SetLook {
                        yaw: -1.0,
                        pitch: 0.2,
                    },
                ],
            }
        }

        #[test]
        fn a_turned_restore_with_pending_effects_records_back_and_drains_on_the_next_move() {
            let record = airborne_record();
            let mut second = geometry_world();
            let h = second.restore_character(&record, body());
            assert_eq!(second.character_record(h), Some(record.clone()));

            second
                .move_character(h, &tail(0), &settings(), DT)
                .expect("character is live");
            second.step(DT);

            let drained = second.character_record(h).expect("character is live");
            assert_eq!(drained.effects, Vec::new());
            let mut third = geometry_world();
            let again = third.restore_character(&drained, body());
            for t in 1..61 {
                tick(&mut second, h, &tail(t));
                tick(&mut third, again, &tail(t));
                assert_eq!(state(&third, again), state(&second, h), "tick {t} diverged");
            }
        }

        #[test]
        fn removing_a_restored_character_frees_its_body_and_a_second_restore_reads_back() {
            let record = airborne_record();
            let mut world = geometry_world();
            let bodies = world.rigid_body_set.len();
            let colliders = world.collider_set.len();
            let h = world.restore_character(&record, body());
            assert_eq!(world.rigid_body_set.len(), bodies + 1);
            assert_eq!(world.collider_set.len(), colliders + 1);

            world.remove_character(h).expect("character is live");

            assert_eq!(world.rigid_body_set.len(), bodies);
            assert_eq!(world.collider_set.len(), colliders);
            assert_eq!(world.character_record(h), None);
            let again = world.restore_character(&record, body());
            assert_ne!(again, h);
            assert_eq!(world.character_record(again), Some(record));
            assert_eq!(world.character_record(h), None, "the old handle stays dead");
        }

        #[test]
        fn restoring_one_record_twice_gives_two_characters_that_step_finite() {
            let record = airborne_record();
            let mut world = geometry_world();

            let first = world.restore_character(&record, body());
            let second = world.restore_character(&record, body());

            assert_ne!(first, second);
            assert_eq!(world.character_record(first), Some(record.clone()));
            assert_eq!(world.character_record(second), Some(record));
            for t in 0..60 {
                tick(&mut world, first, &tail(t));
                tick(&mut world, second, &tail(t));
                for h in [first, second] {
                    let now = state(&world, h);
                    assert!(
                        now.position.is_finite() && now.velocity.is_finite(),
                        "tick {t}: {now:?}"
                    );
                }
            }
        }

        /// A body whose every stance fits under the 1.3 m ceiling of [`geometry_world`].
        fn short_body() -> CharacterBody {
            let capsule = |radius, length, eye_height| Stature {
                hull: Hull {
                    shape: HullShape::Capsule,
                    radius,
                    length,
                },
                eye_height,
            };
            CharacterBody {
                standing: capsule(0.3, 1.1, 0.9),
                crouched: Some(capsule(0.3, 1.0, 0.8)),
                prone: Some(capsule(0.25, 1.6, 0.3)),
                lean: Lean::default(),
            }
        }

        #[test]
        fn the_hull_given_to_restore_drives_the_capsule_in_every_stance() {
            for (stance, centre) in [
                (Stance::Stand, 0.55),
                (Stance::Crouch, 0.5),
                (Stance::Prone, 0.25),
            ] {
                let record = CharacterRecord {
                    state: CharacterState {
                        position: Vec3::new(0.0, centre + 0.05, -7.0),
                        velocity: Vec3::ZERO,
                        yaw: 0.0,
                        pitch: 0.0,
                        grounded: true,
                        jump_held: false,
                        eye: Vec3::ZERO,
                        stance,
                        from: stance,
                        progress: 12,
                        anchor: Anchor::Feet,
                        lean: 0.0,
                        roll: 0.0,
                    },
                    effects: vec![CharacterEffect::AddVelocity(Vec3::new(0.0, 0.0, 1.0))],
                };
                let mut world = geometry_world();

                let h = world.restore_character(&record, short_body());

                assert_eq!(
                    world.character_record(h),
                    Some(record),
                    "{stance:?} reads back"
                );
                let command = CharacterCommand {
                    forward: 1.0,
                    stance,
                    ..idle()
                };
                for _ in 0..30 {
                    tick(&mut world, h, &command);
                }
                let end = state(&world, h);
                assert_eq!(end.stance, stance);
                assert!(
                    end.position.z > -6.0 && end.position.y < 1.2 && end.grounded,
                    "{stance:?} did not walk under the ceiling: {end:?}"
                );
            }
        }

        /// A world with a box sliding along the floor toward x = 0 at 3 m/s, stepped `steps`.
        fn world_with_sliding_box(steps: usize) -> (PhysicsWorld, LooseId) {
            let mut world = geometry_world();
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(-4.0, 0.3, 6.0),
                linear_velocity: Vec3::new(3.0, 0.0, 0.0),
                ..LooseSpawn::new(
                    LooseShape::Box {
                        half_extents: Vec3::splat(0.25),
                    },
                    1.0,
                )
            });
            for _ in 0..steps {
                world.step(DT);
            }
            (world, id)
        }

        #[test]
        fn a_restored_character_stops_a_sliding_box_exactly_as_an_unsaved_one_does() {
            let (mut unsaved, unsaved_box) = world_with_sliding_box(0);
            let walker = spawn_at(&mut unsaved, Vec3::new(0.0, 0.95, 6.0));
            for _ in 0..20 {
                tick(&mut unsaved, walker, &idle());
            }
            let record = unsaved.character_record(walker).expect("character is live");
            let (mut restored_world, restored_box) = world_with_sliding_box(20);
            let restored = restored_world.restore_character(&record, body());
            assert_eq!(
                unsaved.loose(unsaved_box),
                restored_world.loose(restored_box),
                "the boxes were alike before the restore"
            );

            let mut furthest = f32::MIN;
            for t in 0..120 {
                tick(&mut unsaved, walker, &idle());
                tick(&mut restored_world, restored, &idle());
                assert_eq!(
                    restored_world.loose(restored_box),
                    unsaved.loose(unsaved_box),
                    "tick {t}: the box diverged"
                );
                assert_eq!(
                    state(&restored_world, restored),
                    state(&unsaved, walker),
                    "tick {t}: the character diverged"
                );
                let at = restored_world.loose(restored_box).expect("box is live");
                furthest = furthest.max(at.position.x);
            }

            assert!(
                furthest < -0.4,
                "the box went through the restored character: reached x = {furthest}"
            );
        }
    }

    #[test]
    fn a_dynamic_prop_still_blocks_a_character() {
        let walk_forward = |prop: bool| {
            let (mut world, h) = standing_on_floor();
            if prop {
                world.add_dynamic_cuboid(Vec3::new(0.0, 0.5, 2.0), 0.5, 0.5, 0.25);
            }
            let forward = CharacterCommand {
                forward: 1.0,
                ..idle()
            };
            for _ in 0..90 {
                world
                    .move_character(h, &forward, &test_settings(), DT)
                    .expect("character is live");
                world.step(DT);
            }
            state(&world, h).position.z
        };

        let free = walk_forward(false);
        let blocked = walk_forward(true);

        assert!(
            blocked < free - 1.0,
            "the prop should stop the walk short: free {free}, with the prop {blocked}"
        );
    }
}
