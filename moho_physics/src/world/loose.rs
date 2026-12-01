use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, NarrowPhase, Pose, RigidBodyBuilder, RigidBodyHandle, RigidBodySet,
};

/// Steepest ground, radians from level, on which a world brakes loose objects until a game
/// calls [`PhysicsWorld::set_rest_slope`].
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// A contact point deeper than this, m, means the object is being pushed out of an overlap,
/// and braking would fight the solver.
const DEEP_CONTACT: f32 = 0.005;

/// A loose object's body and what the brake needs to know about its shape.
#[derive(Clone, Copy, Debug)]
pub(super) struct Loose {
    body: RigidBodyHandle,
    /// Radius of a capsule or cylinder, which can roll about its local Y; `None` for a box.
    roll_radius: Option<f32>,
}

/// Stable, engine-issued name of a loose object.
///
/// Issued in increasing order from zero and never reused, so the same call sequence issues the
/// same ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LooseId(u64);

impl LooseId {
    /// The issue number: how many ids the world had issued before this one.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// The collision shape of a loose object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LooseShape {
    /// A box centred on the body, `half_extents` m from the centre to each face.
    Box { half_extents: Vec3 },
    /// A capsule along the body's local Y: a cylinder of `half_height` capped by hemispheres.
    Capsule { half_height: f32, radius: f32 },
    /// A cylinder along the body's local Y.
    Cylinder { half_height: f32, radius: f32 },
}

/// Everything a game states when it drops a loose object.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LooseSpawn {
    pub shape: LooseShape,
    /// Kilograms.
    pub mass: f32,
    pub friction: f32,
    pub restitution: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    pub position: Vec3,
    pub rotation: Quat,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
}

impl LooseSpawn {
    /// A resting spawn at the origin with friction 0.5, no bounce and no damping.
    pub fn new(shape: LooseShape, mass: f32) -> Self {
        Self {
            shape,
            mass,
            friction: 0.5,
            restitution: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            linear_velocity: Vec3::ZERO,
            angular_velocity: Vec3::ZERO,
        }
    }

    /// Panics on any field that would poison the simulation; see [`PhysicsWorld::spawn_loose`].
    fn assert_valid(&self) {
        assert!(
            self.mass.is_finite() && self.mass > 0.0,
            "mass must be positive and finite, got {}",
            self.mass
        );
        match self.shape {
            LooseShape::Box { half_extents } => assert!(
                half_extents.is_finite() && half_extents.min_element() > 0.0,
                "half extents must be positive and finite, got {half_extents}"
            ),
            LooseShape::Capsule {
                half_height,
                radius,
            }
            | LooseShape::Cylinder {
                half_height,
                radius,
            } => assert!(
                half_height.is_finite() && half_height > 0.0 && radius.is_finite() && radius > 0.0,
                "half height and radius must be positive and finite, got half height \
                 {half_height} and radius {radius}"
            ),
        }
        assert!(
            self.linear_velocity.is_finite() && self.angular_velocity.is_finite(),
            "velocity must be finite, got linear {} and angular {}",
            self.linear_velocity,
            self.angular_velocity
        );
        for (name, value) in [
            ("friction", self.friction),
            ("restitution", self.restitution),
            ("linear damping", self.linear_damping),
            ("angular damping", self.angular_damping),
        ] {
            assert!(
                value.is_finite() && value >= 0.0,
                "{name} must be non-negative and finite, got {value}"
            );
        }
        assert!(
            self.position.is_finite(),
            "position must be finite, got {}",
            self.position
        );
        assert!(
            self.rotation.is_finite() && self.rotation.is_normalized(),
            "rotation must be finite and normalized, got {}",
            self.rotation
        );
    }
}

/// A loose object as the game reads it back: plain data, no engine handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LooseState {
    pub position: Vec3,
    pub rotation: Quat,
    pub linear_velocity: Vec3,
    pub angular_velocity: Vec3,
    pub asleep: bool,
}

/// The id names a loose object that was never spawned or was removed.
#[derive(Debug, PartialEq, thiserror::Error)]
#[error("unknown loose object")]
pub struct UnknownLoose;

impl PhysicsWorld {
    /// Drop a loose object into the world and return its id.
    ///
    /// The object advances inside [`PhysicsWorld::step`] under the world's gravity.
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass that is not positive and finite, a box
    /// half extent, or a capsule or cylinder half height or radius, that is not positive and
    /// finite, a friction, restitution or damping that is negative or not finite, a position or
    /// velocity that is not finite, or a rotation that is not finite or whose squared length is
    /// more than 2e-4 from 1 (glam's `Quat::is_normalized`).
    pub fn spawn_loose(&mut self, spawn: &LooseSpawn) -> LooseId {
        spawn.assert_valid();
        let shape = match spawn.shape {
            LooseShape::Box { half_extents } => {
                ColliderBuilder::cuboid(half_extents.x, half_extents.y, half_extents.z)
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => ColliderBuilder::capsule_y(half_height, radius),
            LooseShape::Cylinder {
                half_height,
                radius,
            } => ColliderBuilder::cylinder(half_height, radius),
        };

        let body = RigidBodyBuilder::dynamic()
            .pose(Pose::from_parts(spawn.position, spawn.rotation))
            .linvel(spawn.linear_velocity)
            .angvel(spawn.angular_velocity)
            .linear_damping(spawn.linear_damping)
            .angular_damping(spawn.angular_damping)
            .build();
        let handle = self.rigid_body_set.insert(body);
        let collider = shape
            .mass(spawn.mass)
            .friction(spawn.friction)
            .restitution(spawn.restitution)
            .build();
        self.collider_set
            .insert_with_parent(collider, handle, &mut self.rigid_body_set);

        let id = LooseId(self.next_loose);
        self.next_loose += 1;
        let roll_radius = match spawn.shape {
            LooseShape::Box { .. } => None,
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => {
                Some(radius)
            }
        };
        self.loose.insert(
            id,
            Loose {
                body: handle,
                roll_radius,
            },
        );
        id
    }

    /// Steepest ground, radians from level against gravity, on which loose objects are braked to
    /// rest. 0 turns the brake off. Default 5 degrees.
    ///
    /// Capsules and cylinders lying on ground this shallow, or shallower, lose spin about their
    /// own axis and speed across it at the rate a slope of exactly this angle would build up,
    /// so they stop instead of rolling forever. Boxes are never braked.
    ///
    /// # Panics
    /// If `slope` is not finite or not in `[0, pi/2)`.
    pub fn set_rest_slope(&mut self, slope: f32) {
        assert!(
            slope.is_finite() && (0.0..std::f32::consts::FRAC_PI_2).contains(&slope),
            "rest slope must be finite and in [0, pi/2), got {slope}"
        );
        self.rest_slope = slope;
    }

    /// The rest slope, radians; see [`PhysicsWorld::set_rest_slope`].
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// The body behind `id`; panics if `id` is not alive. Tests reach the body only here.
    #[cfg(test)]
    pub(super) fn loose_body(&self, id: LooseId) -> rapier3d::prelude::RigidBodyHandle {
        self.loose[&id].body
    }

    /// The object's current state; `None` for an id never spawned or removed.
    pub fn loose(&self, id: LooseId) -> Option<LooseState> {
        let body = self.rigid_body_set.get(self.loose.get(&id)?.body)?;
        Some(LooseState {
            position: body.translation(),
            rotation: *body.rotation(),
            linear_velocity: body.linvel(),
            angular_velocity: body.angvel(),
            asleep: body.is_sleeping(),
        })
    }

    /// Remove the object's body and collider.
    ///
    /// # Errors
    /// [`UnknownLoose`] if `id` was never spawned or was already removed.
    pub fn remove_loose(&mut self, id: LooseId) -> Result<(), UnknownLoose> {
        let loose = self.loose.remove(&id).ok_or(UnknownLoose)?;
        self.rigid_body_set.remove(
            loose.body,
            &mut self.island_manager,
            &mut self.collider_set,
            &mut self.impulse_joint_set,
            &mut self.multibody_joint_set,
            &mut self.soft_body_set,
            true,
        );
        Ok(())
    }

    /// How many loose objects are alive.
    pub fn loose_count(&self) -> usize {
        self.loose.len()
    }

    /// Bleeds the roll of every awake capsule and cylinder lying on near-flat ground, after the
    /// solver has run.
    ///
    /// Rapier has no rolling resistance, so a round shape on flat ground rolls forever and
    /// never sleeps. This applies the deceleration `g * tan(rest_slope)` that a slope of the
    /// rest angle would give, to the spin about the shape's axis (`a * dt / r`) and to the
    /// velocity across it (`a * dt`). Only velocities change, never positions, and the
    /// component along gravity is left to the solver. Sleeping bodies stay asleep.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if gravity == 0.0 || self.rest_slope == 0.0 {
            return;
        }
        let up = -self.gravity / gravity;
        let decel = gravity * self.rest_slope.tan();
        let min_alignment = self.rest_slope.cos();

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let handle = loose.body;
            let body = &self.rigid_body_set[handle];
            if body.is_sleeping()
                || !on_near_flat_ground(
                    &self.rigid_body_set,
                    &self.narrow_phase,
                    handle,
                    up,
                    min_alignment,
                )
            {
                continue;
            }
            let axis = *body.rotation() * Vec3::Y;
            let spin = body.angvel();
            let velocity = body.linvel();

            let new_spin = spin - axis * cut_toward_zero(spin.dot(axis), decel * dt / radius);
            let across = axis.cross(up).normalize_or_zero();
            let new_velocity =
                velocity - across * cut_toward_zero(velocity.dot(across), decel * dt);

            let body = &mut self.rigid_body_set[handle];
            body.set_angvel(new_spin, false);
            body.set_linvel(new_velocity, false);
        }
    }
}

/// Whether the body touches ground whose normal is within `acos(min_alignment)` of `up` and no
/// contact is deeper than [`DEEP_CONTACT`].
///
/// Only points at or inside the surface count as ground: rapier also reports contacts within
/// its prediction distance, which a body just above the floor must not be braked on. Any
/// collider counts, loose or world.
fn on_near_flat_ground(
    bodies: &RigidBodySet,
    narrow_phase: &NarrowPhase,
    handle: RigidBodyHandle,
    up: Vec3,
    min_alignment: f32,
) -> bool {
    let mut on_ground = false;
    for &collider in bodies[handle].colliders() {
        for pair in narrow_phase.contact_pairs_with(collider) {
            // A manifold normal points from the first collider to the second.
            let into_body = if pair.collider2 == collider {
                1.0
            } else {
                -1.0
            };
            for manifold in pair.manifolds() {
                let normal = manifold.data.normal * into_body;
                for point in &manifold.points {
                    if point.dist < -DEEP_CONTACT {
                        return false;
                    }
                    on_ground |= point.dist <= 0.0 && normal.dot(up) >= min_alignment;
                }
            }
        }
    }
    on_ground
}

/// How much to subtract from `value` to move it `by` toward zero without passing it.
fn cut_toward_zero(value: f32, by: f32) -> f32 {
    value.signum() * by.min(value.abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::test_support::{floor_mesh, slab_mesh, slope_mesh, TEST_TAG};
    use crate::world::RayQuery;
    use moho_render_api::{WorldMesh, WorldMeshId};
    use proptest::prelude::*;

    const DT: f32 = 1.0 / 60.0;

    fn world_with_floor(floor: &WorldMesh) -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        world.set_world_mesh(WorldMeshId(0), floor, TEST_TAG);
        world
    }

    fn run(world: &mut PhysicsWorld, ticks: u32) {
        for _ in 0..ticks {
            world.step(DT);
        }
    }

    fn read(world: &PhysicsWorld, id: LooseId) -> LooseState {
        world.loose(id).expect("the object is alive")
    }

    fn cuboid(half_extents: Vec3) -> LooseShape {
        LooseShape::Box { half_extents }
    }

    fn cube(half: f32) -> LooseShape {
        cuboid(Vec3::splat(half))
    }

    const FLAT_BOX: Vec3 = Vec3::new(0.1, 0.05, 0.07);

    fn flat_box_spawn() -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, 2.0, 0.0),
            linear_velocity: Vec3::new(1.5, 0.0, 0.0),
            ..LooseSpawn::new(cuboid(FLAT_BOX), 0.2)
        }
    }

    fn tumbling_spawn(angular: Vec3, horizontal: Vec3, down: f32) -> LooseSpawn {
        LooseSpawn {
            linear_velocity: horizontal - Vec3::Y * down,
            angular_velocity: angular,
            ..flat_box_spawn()
        }
    }

    fn angle_from_vertical_degrees(axis: Vec3) -> f32 {
        axis.dot(Vec3::Y).clamp(-1.0, 1.0).acos().to_degrees()
    }

    /// Whether some local axis is within 0.5 degrees of vertical and the centre sits that
    /// axis's half-extent (within 1 mm) above the floor at y = 0.
    fn rests_on_a_face(state: &LooseState) -> Result<(), String> {
        let faces = [
            (Vec3::X, FLAT_BOX.x),
            (Vec3::Y, FLAT_BOX.y),
            (Vec3::Z, FLAT_BOX.z),
        ];
        for (local, half) in faces {
            let axis = state.rotation * local;
            let tilt = angle_from_vertical_degrees(axis).min(angle_from_vertical_degrees(-axis));
            if tilt <= 0.5 {
                return if (state.position.y - half).abs() <= 0.001 {
                    Ok(())
                } else {
                    Err(format!(
                        "y {} is not {half} above the floor",
                        state.position.y
                    ))
                };
            }
        }
        Err(format!(
            "no local axis is vertical, rotation {:?}",
            state.rotation
        ))
    }

    fn bits(state: &LooseState) -> [u32; 13] {
        let [px, py, pz] = state.position.to_array();
        let [rx, ry, rz, rw] = state.rotation.to_array();
        let [lx, ly, lz] = state.linear_velocity.to_array();
        let [ax, ay, az] = state.angular_velocity.to_array();
        [px, py, pz, rx, ry, rz, rw, lx, ly, lz, ax, ay, az].map(f32::to_bits)
    }

    #[test]
    fn a_dropped_box_comes_to_rest_flat_and_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&flat_box_spawn());

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(
            (state.position.y - 0.05).abs() <= 0.001,
            "the box rests on its half-height, y={}",
            state.position.y
        );
        let tilt = angle_from_vertical_degrees(state.rotation * Vec3::Y);
        assert!(
            tilt <= 0.5,
            "local up is within 0.5 degrees of world up, tilt={tilt}"
        );
        assert!(state.asleep, "the box sleeps after 5 s");
    }

    proptest! {
        #![proptest_config(ProptestConfig {
            cases: 16,
            rng_seed: proptest::test_runner::RngSeed::Fixed(0x776),
            ..ProptestConfig::default()
        })]

        #[test]
        fn a_tumbling_box_rests_on_a_face(
            angular in (-20.0f32..20.0, -20.0f32..20.0, -20.0f32..20.0),
            horizontal in (-5.0f32..5.0, -5.0f32..5.0),
            down in 0.0f32..30.0,
        ) {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let spawn = tumbling_spawn(
                Vec3::new(angular.0, angular.1, angular.2),
                Vec3::new(horizontal.0, 0.0, horizontal.1),
                down,
            );
            let id = world.spawn_loose(&spawn);

            run(&mut world, 300);

            let state = world
                .loose(id)
                .ok_or_else(|| TestCaseError::fail("the spawned box reads back"))?;
            prop_assert!(state.asleep, "asleep after 5 s, state {state:?}");
            if let Err(why) = rests_on_a_face(&state) {
                prop_assert!(false, "{why}, state {state:?}");
            }
        }
    }

    /// Drops a 5 cm cube on `floor` in each row and checks it ends resting on top, asleep.
    fn assert_fast_small_box_rests_on(floor: &WorldMesh) {
        const HALF: f32 = 0.025;
        let rows = [(20.0, 0.0), (2.0, 30.0), (2.0, 100.0)];

        for (height, speed) in rows {
            let mut world = world_with_floor(floor);
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, height, 0.0),
                linear_velocity: Vec3::new(0.0, -speed, 0.0),
                ..LooseSpawn::new(cube(HALF), 0.1)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let y = state.position.y;
            assert!(
                y >= HALF - 0.001,
                "{height} m at {speed} m/s: box ended below the floor, y={y}"
            );
            assert!(
                y <= HALF + 0.001,
                "{height} m at {speed} m/s: box never came down to the floor, y={y}"
            );
            assert!(
                state.asleep,
                "{height} m at {speed} m/s: box is not asleep, state {state:?}"
            );
        }
    }

    #[test]
    fn a_fast_small_box_stays_above_a_thin_slab() {
        assert_fast_small_box_rests_on(&slab_mesh(0.0, 0.05));
    }

    #[test]
    fn a_fast_small_box_stays_above_a_one_sided_quad() {
        assert_fast_small_box_rests_on(&floor_mesh(0.0));
    }

    #[test]
    fn rays_pass_through_a_loose_box() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2, 0.0),
            ..LooseSpawn::new(cube(0.2), 1.0)
        });
        run(&mut world, 60);
        let y = read(&world, id).position.y;
        assert!(
            (y - 0.2).abs() <= 0.001,
            "the box rests on the floor, y={y}"
        );

        let hit = world
            .cast_ray(&RayQuery {
                origin: Vec3::new(0.0, 3.0, 0.0),
                direction: Vec3::NEG_Y,
                max_distance: 10.0,
                ignore: None,
            })
            .expect("the floor is in range");

        assert_eq!(hit.tag, TEST_TAG);
        assert!(
            hit.point.y.abs() <= 0.001,
            "hit the floor, not the box: {hit:?}"
        );
        assert!((hit.distance - 3.0).abs() <= 0.001, "{hit:?}");
    }

    #[test]
    fn the_same_drop_twice_ends_bit_equal() {
        let spawn = tumbling_spawn(Vec3::new(7.0, -3.0, 11.0), Vec3::new(2.0, 0.0, -1.5), 4.0);
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_id = first.spawn_loose(&spawn);
        let second_id = second.spawn_loose(&spawn);

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            let (a, b) = (read(&first, first_id), read(&second, second_id));
            assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
            assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
        }
        assert!(read(&first, first_id).position.y < 1.0, "the box fell");
    }

    #[test]
    fn an_unknown_id_reads_nothing() {
        let spawn = flat_box_spawn();
        let mut larger = PhysicsWorld::new();
        let mut smaller = PhysicsWorld::new();
        larger.spawn_loose(&spawn);
        larger.spawn_loose(&spawn);
        let foreign = larger.spawn_loose(&spawn);
        let own = smaller.spawn_loose(&spawn);
        assert!(smaller.loose(own).is_some(), "a live id reads a pose");

        let from_larger_world = smaller.loose(foreign);
        smaller.remove_loose(own).expect("the object is alive");
        let after_removal = smaller.loose(own);

        assert_eq!(from_larger_world, None);
        assert_eq!(after_removal, None);
    }

    #[test]
    fn removing_a_loose_box_frees_its_body_and_collider() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let (bodies, colliders) = (world.rigid_body_set.len(), world.collider_set.len());
        let id = world.spawn_loose(&flat_box_spawn());
        let other = world.spawn_loose(&flat_box_spawn());
        assert_eq!(world.rigid_body_set.len(), bodies + 2);
        assert_eq!(world.collider_set.len(), colliders + 2);

        let first_removal = world.remove_loose(id);
        let second_removal = world.remove_loose(id);
        world
            .remove_loose(other)
            .expect("the other object is alive");

        assert_eq!(first_removal, Ok(()));
        assert_eq!(second_removal, Err(UnknownLoose));
        assert_eq!(world.rigid_body_set.len(), bodies);
        assert_eq!(world.collider_set.len(), colliders);
    }

    proptest! {
        #[test]
        fn loose_ids_are_issued_in_order_and_never_reused(
            ops in proptest::collection::vec((any::<bool>(), 0usize..8), 0..30)
        ) {
            let mut world = PhysicsWorld::new();
            let mut live: Vec<LooseId> = Vec::new();
            let mut removed: Vec<LooseId> = Vec::new();
            let mut last_issued: Option<LooseId> = None;

            for (spawn, pick) in ops {
                if spawn || live.is_empty() {
                    let id = world.spawn_loose(&flat_box_spawn());
                    prop_assert!(last_issued.is_none_or(|last| id > last), "{id:?} follows {last_issued:?}");
                    prop_assert_eq!(id.get(), (live.len() + removed.len()) as u64);
                    last_issued = Some(id);
                    live.push(id);
                } else {
                    let id = live.remove(pick % live.len());
                    prop_assert_eq!(world.remove_loose(id), Ok(()));
                    removed.push(id);
                }
            }

            prop_assert_eq!(world.loose_count(), live.len());
            for id in &live {
                prop_assert!(world.loose(*id).is_some(), "{id:?} is alive");
            }
            for id in &removed {
                prop_assert!(world.loose(*id).is_none(), "{id:?} was removed");
            }
        }
    }

    #[test]
    fn a_spawn_reads_back_as_given_before_any_step() {
        let shapes = [
            cuboid(Vec3::new(0.1, 0.2, 0.3)),
            LooseShape::Capsule {
                half_height: 0.1,
                radius: 0.04,
            },
            LooseShape::Cylinder {
                half_height: 0.08,
                radius: 0.05,
            },
        ];

        for shape in shapes {
            let mut world = PhysicsWorld::new();
            let spawn = LooseSpawn {
                friction: 0.3,
                restitution: 0.2,
                linear_damping: 0.1,
                angular_damping: 0.4,
                position: Vec3::new(1.0, 2.0, 3.0),
                rotation: Quat::from_axis_angle(Vec3::new(1.0, 2.0, 3.0).normalize(), 0.7),
                linear_velocity: Vec3::new(0.5, -1.0, 2.0),
                angular_velocity: Vec3::new(0.1, 0.2, 0.3),
                ..LooseSpawn::new(shape, 3.5)
            };

            let id = world.spawn_loose(&spawn);

            let state = read(&world, id);
            assert!(
                state.position.abs_diff_eq(spawn.position, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(
                state.rotation.abs_diff_eq(spawn.rotation, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(
                state
                    .linear_velocity
                    .abs_diff_eq(spawn.linear_velocity, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(
                state
                    .angular_velocity
                    .abs_diff_eq(spawn.angular_velocity, 1e-6),
                "{shape:?}: {state:?}"
            );
            assert!(!state.asleep, "{shape:?}: a fresh object is awake");
            let mass = world.rigid_body_set[world.loose_body(id)].mass();
            assert!(
                (mass - 3.5).abs() <= 1e-4,
                "{shape:?}: the body weighs the stated mass, mass={mass}"
            );
        }
    }

    #[test]
    fn loose_boxes_fall_under_the_worlds_gravity() {
        let mut world = PhysicsWorld::new();
        world.set_gravity(9.0);
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 10.0, 0.0),
            ..LooseSpawn::new(cube(0.1), 1.0)
        });

        run(&mut world, 60);

        let y = read(&world, id).position.y;
        assert!(
            (5.2..5.7).contains(&y),
            "a box falls about 4.5 m in 1 s at 9, y={y}"
        );
    }

    /// Height above the resting centre `rest` that the object climbs to after first touching
    /// down, over 3 s.
    fn peak_rebound(world: &mut PhysicsWorld, id: LooseId, rest: f32) -> f32 {
        let mut landed = false;
        let mut peak = 0.0f32;
        for _ in 0..180 {
            world.step(DT);
            let y = read(world, id).position.y;
            landed |= y <= rest + 0.01;
            if landed {
                peak = peak.max(y - rest);
            }
        }
        peak
    }

    #[test]
    fn higher_restitution_bounces_higher() {
        let rebound = |restitution: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                restitution,
                position: Vec3::new(0.0, 2.0, 0.0),
                ..LooseSpawn::new(cube(0.05), 0.2)
            });
            peak_rebound(&mut world, id, 0.05)
        };

        let dead = rebound(0.0);
        let lively = rebound(1.0);

        assert!(dead < 0.05, "a dead box stays down, rebound={dead}");
        assert!(
            lively > dead + 0.2,
            "dead rebound {dead}, lively rebound {lively}"
        );
    }

    #[test]
    fn lower_friction_slides_farther() {
        let slide = |friction: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                friction,
                position: Vec3::new(-5.0, 0.06, 0.0),
                linear_velocity: Vec3::new(4.0, 0.0, 0.0),
                ..LooseSpawn::new(cube(0.05), 0.2)
            });
            run(&mut world, 300);
            read(&world, id).position.x + 5.0
        };

        let grippy = slide(0.9);
        let slick = slide(0.1);

        assert!(
            slick > grippy + 0.3,
            "grippy slid {grippy}, slick slid {slick}"
        );
    }

    fn drifting_world() -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        world.set_gravity(0.0);
        world
    }

    #[test]
    fn linear_damping_slows_a_box_in_the_air() {
        let speed_after_a_second = |linear_damping: f32| {
            let mut world = drifting_world();
            let id = world.spawn_loose(&LooseSpawn {
                linear_damping,
                linear_velocity: Vec3::new(10.0, 0.0, 0.0),
                ..LooseSpawn::new(cube(0.1), 1.0)
            });
            run(&mut world, 60);
            read(&world, id).linear_velocity.length()
        };

        let free = speed_after_a_second(0.0);
        let damped = speed_after_a_second(2.0);

        assert!(free > 9.9, "an undamped box keeps its speed, speed={free}");
        assert!(damped < free - 5.0, "free {free}, damped {damped}");
    }

    #[test]
    fn angular_damping_slows_a_spinning_box() {
        let spin_after_a_second = |angular_damping: f32| {
            let mut world = drifting_world();
            let id = world.spawn_loose(&LooseSpawn {
                angular_damping,
                angular_velocity: Vec3::new(0.0, 5.0, 0.0),
                ..LooseSpawn::new(cube(0.1), 1.0)
            });
            run(&mut world, 60);
            read(&world, id).angular_velocity.length()
        };

        let free = spin_after_a_second(0.0);
        let damped = spin_after_a_second(2.0);

        assert!(free > 4.9, "an undamped box keeps its spin, spin={free}");
        assert!(damped < free - 2.5, "free {free}, damped {damped}");
    }

    fn valid_spawn() -> LooseSpawn {
        LooseSpawn::new(cube(0.1), 1.0)
    }

    /// The panic message of spawning `spawn` into a fresh world; `None` if it did not panic.
    fn spawn_panic_message(spawn: &LooseSpawn) -> Option<String> {
        let mut world = PhysicsWorld::new();
        let payload =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| world.spawn_loose(spawn)))
                .err()?;
        let message = payload
            .downcast_ref::<&str>()
            .map(|text| (*text).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_default();
        Some(message)
    }

    /// Every row must panic with a message containing `expected`.
    fn assert_rows_rejected(rows: &[(String, LooseSpawn)], expected: &str) {
        for (name, spawn) in rows {
            match spawn_panic_message(spawn) {
                None => panic!("{name}: the spawn was accepted"),
                Some(message) => assert!(
                    message.contains(expected),
                    "{name}: panic message {message:?} lacks {expected:?}"
                ),
            }
        }
    }

    const BAD_POSITIVE: [(&str, f32); 4] = [
        ("zero", 0.0),
        ("negative", -0.1),
        ("NaN", f32::NAN),
        ("infinite", f32::INFINITY),
    ];

    const BAD_NON_NEGATIVE: [(&str, f32); 3] = [
        ("negative", -0.1),
        ("NaN", f32::NAN),
        ("infinite", f32::INFINITY),
    ];

    const NON_FINITE: [(&str, f32); 3] = [
        ("NaN", f32::NAN),
        ("+inf", f32::INFINITY),
        ("-inf", f32::NEG_INFINITY),
    ];

    const AXES: [(&str, usize); 3] = [("x", 0), ("y", 1), ("z", 2)];

    fn with_component(base: Vec3, axis: usize, value: f32) -> Vec3 {
        let mut parts = base.to_array();
        parts[axis] = value;
        Vec3::from_array(parts)
    }

    #[test]
    fn spawn_rejects_a_bad_mass() {
        let rows: Vec<_> = BAD_POSITIVE
            .iter()
            .map(|&(name, mass)| (format!("{name} mass"), LooseSpawn::new(cube(0.1), mass)))
            .collect();

        assert_rows_rejected(&rows, "mass must be positive and finite");
    }

    #[test]
    fn spawn_rejects_a_bad_half_extent() {
        let mut rows = Vec::new();
        for (axis_name, axis) in AXES {
            for (name, value) in BAD_POSITIVE {
                let half = with_component(Vec3::splat(0.1), axis, value);
                rows.push((
                    format!("{name} half extent on {axis_name}"),
                    LooseSpawn::new(cuboid(half), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half extents must be positive and finite");
    }

    #[test]
    fn spawn_rejects_a_non_finite_velocity() {
        let mut rows = Vec::new();
        for (axis_name, axis) in AXES {
            for (name, value) in NON_FINITE {
                let bad = with_component(Vec3::ZERO, axis, value);
                rows.push((
                    format!("{name} linear velocity on {axis_name}"),
                    LooseSpawn {
                        linear_velocity: bad,
                        ..valid_spawn()
                    },
                ));
                rows.push((
                    format!("{name} angular velocity on {axis_name}"),
                    LooseSpawn {
                        angular_velocity: bad,
                        ..valid_spawn()
                    },
                ));
            }
        }

        assert_rows_rejected(&rows, "velocity must be finite");
    }

    #[test]
    fn spawn_rejects_a_bad_material_or_damping() {
        type Setter = fn(&mut LooseSpawn, f32);
        let fields: [(&str, &str, Setter); 4] = [
            (
                "friction",
                "friction must be non-negative and finite",
                |s, v| {
                    s.friction = v;
                },
            ),
            (
                "restitution",
                "restitution must be non-negative and finite",
                |s, v| s.restitution = v,
            ),
            (
                "linear damping",
                "damping must be non-negative and finite",
                |s, v| s.linear_damping = v,
            ),
            (
                "angular damping",
                "damping must be non-negative and finite",
                |s, v| s.angular_damping = v,
            ),
        ];

        for (field, expected, set) in fields {
            let rows: Vec<_> = BAD_NON_NEGATIVE
                .iter()
                .map(|&(name, value)| {
                    let mut spawn = valid_spawn();
                    set(&mut spawn, value);
                    (format!("{name} {field}"), spawn)
                })
                .collect();

            assert_rows_rejected(&rows, expected);
        }
    }

    #[test]
    fn spawn_rejects_a_non_finite_pose() {
        let mut position_rows = Vec::new();
        let mut rotation_rows = Vec::new();
        for (axis_name, axis) in AXES {
            for (name, value) in NON_FINITE {
                position_rows.push((
                    format!("{name} position on {axis_name}"),
                    LooseSpawn {
                        position: with_component(Vec3::ZERO, axis, value),
                        ..valid_spawn()
                    },
                ));
            }
        }
        for component in 0..4 {
            for (name, value) in NON_FINITE {
                let mut parts = Quat::IDENTITY.to_array();
                parts[component] = value;
                rotation_rows.push((
                    format!("{name} rotation component {component}"),
                    LooseSpawn {
                        rotation: Quat::from_array(parts),
                        ..valid_spawn()
                    },
                ));
            }
        }

        assert_rows_rejected(&position_rows, "position must be finite");
        assert_rows_rejected(&rotation_rows, "rotation must be finite");
    }

    #[test]
    fn spawn_rejects_a_non_unit_rotation() {
        let rows: Vec<_> = [
            ("zero quaternion", Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)),
            ("length-2 quaternion", Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)),
        ]
        .into_iter()
        .map(|(name, rotation)| {
            (
                name.to_owned(),
                LooseSpawn {
                    rotation,
                    ..valid_spawn()
                },
            )
        })
        .collect();

        assert_rows_rejected(&rows, "rotation must be finite and normalized");
    }

    #[test]
    fn spawn_accepts_a_normalised_non_identity_rotation() {
        let mut world = PhysicsWorld::new();
        let rotation = Quat::from_rotation_y(0.7);
        let spawn = LooseSpawn {
            rotation,
            ..valid_spawn()
        };

        let message = spawn_panic_message(&spawn);
        let id = world.spawn_loose(&spawn);

        assert_eq!(message, None, "a unit rotation is valid");
        let state = read(&world, id);
        assert!(
            state.rotation.abs_diff_eq(rotation, 1e-6),
            "{:?}",
            state.rotation
        );
    }

    #[test]
    fn removing_a_box_wakes_the_box_resting_on_it() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let bottom = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2, 0.0),
            ..LooseSpawn::new(cube(0.2), 1.0)
        });
        let top = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.5, 0.0),
            ..LooseSpawn::new(cube(0.1), 1.0)
        });
        let mut ticks = 0;
        while ticks < 300 && !(read(&world, bottom).asleep && read(&world, top).asleep) {
            world.step(DT);
            ticks += 1;
        }
        assert!(
            read(&world, bottom).asleep && read(&world, top).asleep,
            "both boxes sleep within 300 ticks"
        );

        world.remove_loose(bottom).expect("the bottom box is alive");
        run(&mut world, 60);

        let state = read(&world, top);
        assert!(
            (state.position.y - 0.1).abs() <= 0.005,
            "the top box falls to the floor, y={}",
            state.position.y
        );
    }

    #[test]
    fn spawn_accepts_zero_friction_restitution_and_damping() {
        let mut world = PhysicsWorld::new();
        let spawn = LooseSpawn {
            friction: 0.0,
            restitution: 0.0,
            linear_damping: 0.0,
            angular_damping: 0.0,
            position: Vec3::new(1.0, 2.0, 3.0),
            ..valid_spawn()
        };

        let message = spawn_panic_message(&spawn);
        let id = world.spawn_loose(&spawn);

        assert_eq!(message, None, "zero material values are valid");
        let state = read(&world, id);
        assert!(
            state.position.abs_diff_eq(spawn.position, 1e-6),
            "{state:?}"
        );
    }

    const CAPSULE: LooseShape = LooseShape::Capsule {
        half_height: 0.1,
        radius: 0.04,
    };
    const CYLINDER: LooseShape = LooseShape::Cylinder {
        half_height: 0.08,
        radius: 0.05,
    };

    fn radius_of(shape: LooseShape) -> f32 {
        match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { half_extents } => half_extents.min_element(),
        }
    }

    /// Deterministic generator so every run drops the same objects.
    struct Rng(u64);

    impl Rng {
        fn next_bits(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        /// A value in `[lo, hi)`.
        fn range(&mut self, lo: f32, hi: f32) -> f32 {
            let top = u16::try_from(self.next_bits() >> 48).expect("16 bits fit a u16");
            lo + (hi - lo) * f32::from(top) / 65536.0
        }

        fn vec(&mut self, limit: f32) -> Vec3 {
            Vec3::new(
                self.range(-limit, limit),
                self.range(-limit, limit),
                self.range(-limit, limit),
            )
        }

        fn rotation(&mut self) -> Quat {
            let angle = |rng: &mut Self| rng.range(-3.0, 3.0);
            let (a, b, c) = (angle(self), angle(self), angle(self));
            Quat::from_euler(glam::EulerRot::XYZ, a, b, c)
        }
    }

    /// The lowest point of the object's collider, m.
    fn lowest_point(world: &PhysicsWorld, id: LooseId) -> f32 {
        let body = &world.rigid_body_set[world.loose_body(id)];
        let collider = body.colliders()[0];
        world.collider_set[collider].compute_aabb().mins.y
    }

    /// The deepest overlap, m, between two loose objects in the last narrow phase; 0 if none.
    fn deepest_pair_penetration(world: &PhysicsWorld) -> f32 {
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            let both_loose = [pair.collider1, pair.collider2]
                .iter()
                .all(|handle| world.collider_set[*handle].parent().is_some());
            if !both_loose {
                continue;
            }
            for manifold in pair.manifolds() {
                for point in &manifold.points {
                    deepest = deepest.max(-point.dist);
                }
            }
        }
        deepest
    }

    /// The deepest geometric overlap, m, between two loose objects at their current poses; 0 if
    /// none. Measured with an exact shape query because a manifold keeps the depth of the tick
    /// it was last refreshed, which can overstate a pair that has since separated.
    fn deepest_pair_overlap(world: &PhysicsWorld) -> f32 {
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            let (a, b) = (
                &world.collider_set[pair.collider1],
                &world.collider_set[pair.collider2],
            );
            if a.parent().is_none() || b.parent().is_none() {
                continue;
            }
            let contact = rapier3d::parry::query::contact(
                a.position(),
                a.shape(),
                b.position(),
                b.shape(),
                0.0,
            )
            .expect("capsules, cylinders and boxes support contact queries");
            if let Some(contact) = contact {
                deepest = deepest.max(-contact.dist);
            }
        }
        deepest
    }

    /// The distance of every contact point between a loose object and the world mesh in the
    /// last narrow phase; positive is a predicted contact, not yet touching.
    fn floor_contact_gaps(world: &PhysicsWorld) -> Vec<f32> {
        let mut gaps = Vec::new();
        for pair in world.narrow_phase.contact_pairs() {
            let touches_floor = [pair.collider1, pair.collider2]
                .iter()
                .any(|handle| world.collider_set[*handle].parent().is_none());
            if touches_floor {
                for manifold in pair.manifolds() {
                    gaps.extend(manifold.points.iter().map(|point| point.dist));
                }
            }
        }
        gaps
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        let shapes = [
            ("box", cuboid(FLAT_BOX)),
            ("capsule", CAPSULE),
            ("cylinder", CYLINDER),
        ];
        let mut rng = Rng(0x5eed);

        for (name, shape) in shapes {
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    rotation: rng.rotation(),
                    linear_velocity: Vec3::new(rng.range(-2.0, 2.0), 0.0, rng.range(-2.0, 2.0)),
                    angular_velocity: rng.vec(10.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(&world, id);
                assert!(
                    bottom.abs() <= 0.001,
                    "{name} drop {drop}: bottom {bottom} m off the floor, {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: still awake, {state:?}");
            }
        }
    }

    /// A capsule lying along world X on level ground at `gap` m above the floor, rolling along
    /// +Z at `speed` without slipping.
    fn rolling_capsule(speed: f32, gap: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, 0.04 + gap, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / 0.04, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    /// A capsule that has settled on the floor of `world` and is then set rolling along +Z at
    /// `speed` without slipping, so no landing transient muddies the speed.
    fn settled_then_rolling(world: &mut PhysicsWorld, speed: f32) -> LooseId {
        let id = world.spawn_loose(&rolling_capsule(0.0, 0.0));
        run(world, 10);
        let handle = world.loose_body(id);
        let body = &mut world.rigid_body_set[handle];
        body.set_linvel(Vec3::new(0.0, 0.0, speed), true);
        body.set_angvel(Vec3::new(speed / 0.04, 0.0, 0.0), true);
        id
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = settled_then_rolling(&mut world, 2.0);
        let mut previous = ground_speed(&world, id);

        for tick in 1..=240 {
            world.step(DT);
            let speed = ground_speed(&world, id);
            // Below 0.05 m/s the solver's contact jitter is comparable to the speed itself, so
            // "never rises" is only meaningful above it.
            if previous > 0.05 {
                assert!(
                    speed <= previous + 1e-5,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
            }
            previous = speed;
        }

        assert!(
            ground_speed(&world, id) <= 0.01,
            "still rolling, {:?}",
            read(&world, id)
        );
    }

    #[test]
    fn a_rolling_capsule_stops_within_one_and_a_half_metres() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = settled_then_rolling(&mut world, 2.0);
        let start_z = read(&world, id).position.z;

        run(&mut world, 240);

        let rolled = read(&world, id).position.z - start_z;
        assert!(rolled <= 1.5, "it rolled {rolled} m before stopping");
    }

    fn ground_speed(world: &PhysicsWorld, id: LooseId) -> f32 {
        let velocity = read(world, id).linear_velocity;
        Vec3::new(velocity.x, 0.0, velocity.z).length()
    }

    /// Level-headed ground rising along +Z at `degrees`, over z in [-10, 10].
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = degrees.to_radians().tan() * 10.0;
        world_with_floor(&slope_mesh(-10.0, -rise, 10.0, rise))
    }

    /// `shape` lying with its axis along X on the slope at z = 5, touching the ground.
    fn lying_across_slope(shape: LooseShape, degrees: f32) -> LooseSpawn {
        let angle = degrees.to_radians();
        let z = 5.0;
        let surface = Vec3::new(0.0, angle.tan() * z, z);
        let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
        LooseSpawn {
            position: surface + normal * radius_of(shape),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    /// How far `shape` lying across a `degrees` slope has moved after 270 ticks, and whether
    /// it sleeps.
    fn settle_on_slope(world: &mut PhysicsWorld, shape: LooseShape, degrees: f32) -> (f32, bool) {
        let spawn = lying_across_slope(shape, degrees);
        let id = world.spawn_loose(&spawn);

        run(world, 270);

        let state = read(world, id);
        ((state.position - spawn.position).length(), state.asleep)
    }

    #[test]
    fn the_rest_slope_holds_a_shape_on_gentle_ground() {
        let rows = [
            (CAPSULE, 2.0),
            (CAPSULE, 4.0),
            (CAPSULE, 4.9),
            (CYLINDER, 4.9),
        ];

        for (shape, degrees) in rows {
            let mut world = slope_world(degrees);

            assert_rests_on_slope(&mut world, shape, degrees);
        }
    }

    #[test]
    fn the_rest_slope_lets_a_shape_roll_on_steep_ground() {
        let rows = [(CAPSULE, 5.5), (CYLINDER, 10.0)];

        for (shape, degrees) in rows {
            let mut world = slope_world(degrees);
            let spawn = lying_across_slope(shape, degrees);
            let id = world.spawn_loose(&spawn);

            run(&mut world, 270);

            let rolled = spawn.position.z - read(&world, id).position.z;
            assert!(
                rolled > 1.0,
                "{shape:?} on {degrees} deg rolled only {rolled} m down the slope"
            );
        }
    }

    #[test]
    fn the_rest_slope_is_game_data() {
        let mut steeper = slope_world(8.0);
        steeper.set_rest_slope(10.0f32.to_radians());
        assert_rests_on_slope(&mut steeper, CAPSULE, 8.0);

        let mut off = world_with_floor(&floor_mesh(0.0));
        off.set_rest_slope(0.0);
        let id = settled_then_rolling(&mut off, 2.0);
        run(&mut off, 120);

        let speed = read(&off, id).linear_velocity.length();
        assert!(
            speed > 1.5,
            "with the brake off it keeps rolling, speed {speed}"
        );
    }

    #[test]
    fn the_default_rest_slope_is_five_degrees() {
        let mut world = PhysicsWorld::new();
        let default = world.rest_slope();
        world.set_rest_slope(0.3);

        assert!((default - 5.0f32.to_radians()).abs() <= 1e-6, "{default}");
        assert!((world.rest_slope() - 0.3).abs() <= 1e-6);
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let cases = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.1),
            ("a right angle", std::f32::consts::FRAC_PI_2),
            ("beyond a right angle", 2.0),
        ];

        for (name, slope) in cases {
            let mut world = PhysicsWorld::new();

            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            let Err(payload) = result else {
                panic!("{name}: the rest slope was accepted");
            };
            let message = payload
                .downcast_ref::<&str>()
                .map(|text| (*text).to_owned())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_default();
            assert!(
                message.contains("rest slope must be finite and in [0, pi/2)"),
                "{name}: panic message {message:?} does not name the rest slope range"
            );
        }
    }

    #[test]
    fn set_rest_slope_accepts_the_ends_of_the_range() {
        let just_below_a_right_angle = f32::from_bits(std::f32::consts::FRAC_PI_2.to_bits() - 1);
        assert!(just_below_a_right_angle < std::f32::consts::FRAC_PI_2);

        for slope in [0.0, just_below_a_right_angle] {
            let mut world = PhysicsWorld::new();

            world.set_rest_slope(slope);

            assert_eq!(world.rest_slope().to_bits(), slope.to_bits());
        }
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        let one_step = |slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = settled_then_rolling(&mut world, 2.0);
            let handle = world.loose_body(id);
            world.rigid_body_set[handle].set_linvel(Vec3::new(0.0, 0.3, 2.0), true);
            world.set_rest_slope(slope);
            world.step(DT);
            read(&world, id)
        };

        let braked = one_step(5.0f32.to_radians());
        let free = one_step(0.0);

        assert_eq!(
            braked.linear_velocity.y.to_bits(),
            free.linear_velocity.y.to_bits(),
            "vertical velocity differs"
        );
        assert_eq!(
            braked.position.to_array().map(f32::to_bits),
            free.position.to_array().map(f32::to_bits),
            "the brake moved the body"
        );
        assert!(
            braked.linear_velocity.z < free.linear_velocity.z,
            "the brake did not slow the roll: braked {braked:?}, free {free:?}"
        );
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let LooseShape::Cylinder {
            half_height,
            radius,
        } = CYLINDER
        else {
            unreachable!("CYLINDER is a cylinder");
        };

        for degrees in [10.0f32, 25.0, 45.0] {
            let tilt = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(
                    0.0,
                    half_height * tilt.cos() + radius * tilt.sin() + 0.001,
                    0.0,
                ),
                rotation: Quat::from_rotation_z(tilt),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let from_vertical = angle_from_vertical_degrees(state.rotation * Vec3::Y);
            let lying = (from_vertical - 90.0).abs() <= 1.0;
            let standing = from_vertical <= 1.0 || from_vertical >= 179.0;
            assert!(
                lying || standing,
                "{degrees} deg: stuck {from_vertical} deg from vertical, {state:?}"
            );
            assert!(state.asleep, "{degrees} deg: still awake, {state:?}");
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&rolling_capsule(2.0, 0.019));
        let free_id = free.spawn_loose(&rolling_capsule(2.0, 0.019));

        run(&mut braked, 1);
        let gaps = floor_contact_gaps(&braked);
        assert!(
            gaps.iter().any(|gap| *gap > 0.0),
            "the gap yields no predicted floor contact, gaps {gaps:?}"
        );
        run(&mut braked, 1);
        run(&mut free, 2);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b));
        assert!(a.linear_velocity.z > 1.9, "it is still rolling, {a:?}");
    }

    /// Fails if the `DEEP_CONTACT` guard is removed from the brake.
    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let lying_at = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, 0.04, z),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let first = world.spawn_loose(&lying_at(0.0));
        let second = world.spawn_loose(&lying_at(0.07));

        run(&mut world, 300);

        let depth = deepest_pair_penetration(&world);
        assert!(depth <= 0.005, "the capsules still overlap by {depth} m");
        assert!(read(&world, first).asleep && read(&world, second).asleep);
    }

    fn random_shape(rng: &mut Rng) -> LooseShape {
        match rng.next_bits() % 3 {
            0 => cuboid(Vec3::new(
                rng.range(0.04, 0.08),
                rng.range(0.04, 0.08),
                rng.range(0.04, 0.08),
            )),
            1 => LooseShape::Capsule {
                half_height: rng.range(0.05, 0.09),
                radius: rng.range(0.03, 0.05),
            },
            _ => LooseShape::Cylinder {
                half_height: rng.range(0.04, 0.07),
                radius: rng.range(0.03, 0.05),
            },
        }
    }

    /// Twenty mixed objects in five layers over a 1 m square.
    fn pile(seed: u64) -> Vec<LooseSpawn> {
        let mut rng = Rng(seed);
        (0..20)
            .map(|index| {
                let (layer, slot) = (index / 4, index % 4);
                let shape = random_shape(&mut rng);
                let [layer, slot] = [layer, slot]
                    .map(|n| f32::from(u8::try_from(n).expect("a pile index is below 20")));
                LooseSpawn {
                    position: Vec3::new(
                        -0.375 + 0.25 * slot + rng.range(-0.02, 0.02),
                        0.2 + 0.3 * layer,
                        rng.range(-0.45, 0.45),
                    ),
                    rotation: rng.rotation(),
                    linear_velocity: rng.vec(0.5),
                    angular_velocity: rng.vec(3.0),
                    ..LooseSpawn::new(shape, 0.2)
                }
            })
            .collect()
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [1, 2, 3, 4] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let ids: Vec<_> = pile(seed)
                .iter()
                .map(|spawn| world.spawn_loose(spawn))
                .collect();

            run(&mut world, 600);

            for id in &ids {
                let state = read(&world, *id);
                assert!(state.asleep, "seed {seed}: {id:?} is awake, {state:?}");
                let bottom = lowest_point(&world, *id);
                assert!(
                    bottom >= -0.001,
                    "seed {seed}: {id:?} sank {} m into the floor",
                    -bottom
                );
            }
            let depth = deepest_pair_overlap(&world);
            assert!(depth <= 0.005, "seed {seed}: objects overlap by {depth} m");
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let spawns = pile(7);
        let first_ids: Vec<_> = spawns.iter().map(|s| first.spawn_loose(s)).collect();
        let second_ids: Vec<_> = spawns.iter().map(|s| second.spawn_loose(s)).collect();

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            for (a, b) in first_ids.iter().zip(&second_ids) {
                let (a, b) = (read(&first, *a), read(&second, *b));
                assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
                assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
            }
        }
    }

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        type Make = fn(f32, f32) -> LooseShape;
        let makers: [(&str, Make); 2] = [
            ("capsule", |half_height, radius| LooseShape::Capsule {
                half_height,
                radius,
            }),
            ("cylinder", |half_height, radius| LooseShape::Cylinder {
                half_height,
                radius,
            }),
        ];
        let mut rows = Vec::new();
        for (shape, make) in makers {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} {shape} half height"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} {shape} radius"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    /// Asserts `shape` lying across a `degrees` slope in `world` moves under 2 cm and sleeps.
    fn assert_rests_on_slope(world: &mut PhysicsWorld, shape: LooseShape, degrees: f32) {
        let (moved, asleep) = settle_on_slope(world, shape, degrees);
        assert!(
            moved < 0.02 && asleep,
            "{shape:?} on {degrees} deg: moved {moved}, asleep {asleep}"
        );
    }

    #[test]
    fn the_rest_slope_follows_the_worlds_gravity() {
        let mut resting = slope_world(4.9);
        resting.set_gravity(9.81);
        assert_rests_on_slope(&mut resting, CAPSULE, 4.9);

        let mut rolling = slope_world(5.5);
        rolling.set_gravity(9.81);
        let spawn = lying_across_slope(CAPSULE, 5.5);
        let id = rolling.spawn_loose(&spawn);
        run(&mut rolling, 270);

        let rolled = spawn.position.z - read(&rolling, id).position.z;
        assert!(rolled > 1.0, "the capsule rolled down only {rolled} m");
    }

    #[test]
    fn without_gravity_the_brake_leaves_a_rolling_capsule_alone() {
        let end_state = |slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_gravity(0.0);
            world.set_rest_slope(slope);
            let id = world.spawn_loose(&rolling_capsule(2.0, 0.0));
            run(&mut world, 30);
            read(&world, id)
        };

        let braked = end_state(5.0f32.to_radians());
        let free = end_state(0.0);

        assert_eq!(bits(&braked), bits(&free));
        assert!(braked.linear_velocity.z > 1.9, "{braked:?}");
    }

    #[test]
    fn a_box_is_not_braked() {
        let end_state = |slope: f32| {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_rest_slope(slope);
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.05, 0.0),
                rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
                linear_velocity: Vec3::new(0.0, 0.0, 2.0),
                ..LooseSpawn::new(cuboid(Vec3::new(0.05, 0.1, 0.07)), 0.2)
            });
            run(&mut world, 20);
            read(&world, id)
        };

        let braked = end_state(5.0f32.to_radians());
        let free = end_state(0.0);

        assert_eq!(bits(&braked), bits(&free));
    }

    #[test]
    fn a_capsule_rolling_on_a_box_comes_to_rest_asleep() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.25, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.25, 2.0)), 50.0)
        });
        let capsule = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.5 + 0.04, -1.0),
            ..rolling_capsule(1.0, 0.0)
        });

        run(&mut world, 300);

        let state = read(&world, capsule);
        assert!(state.asleep, "still rolling on the box, {state:?}");
        assert!(state.position.z < 1.9, "it rolled off the box, {state:?}");
    }

    #[test]
    fn an_extreme_rest_slope_stops_a_roll_without_reversing_or_blowing_up() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(f32::from_bits(std::f32::consts::FRAC_PI_2.to_bits() - 1));
        let id = settled_then_rolling(&mut world, 2.0);
        let mut previous = read(&world, id).linear_velocity.z;

        for tick in 1..=300 {
            world.step(DT);
            let state = read(&world, id);
            assert!(
                state.position.is_finite()
                    && state.linear_velocity.is_finite()
                    && state.angular_velocity.is_finite(),
                "tick {tick}: non-finite state {state:?}"
            );
            let now = state.linear_velocity.z;
            assert!(
                previous * now >= 0.0 || now.abs() < 1e-3,
                "tick {tick}: the roll reversed from {previous} to {now}"
            );
            previous = now;
        }

        let state = read(&world, id);
        assert!(state.asleep, "still awake, {state:?}");
    }

    #[test]
    fn a_yawed_capsule_is_held_on_a_gentle_slope() {
        let degrees = 4.9f32;
        let angle = degrees.to_radians();
        let mut world = slope_world(degrees);
        let base = lying_across_slope(CAPSULE, degrees);
        let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
        let spawn = LooseSpawn {
            rotation: Quat::from_axis_angle(normal, 30.0f32.to_radians()) * base.rotation,
            ..base
        };
        let id = world.spawn_loose(&spawn);

        run(&mut world, 270);

        let state = read(&world, id);
        let moved = (state.position - spawn.position).length();
        assert!(
            moved < 0.02 && state.asleep,
            "moved {moved}, asleep {}",
            state.asleep
        );
    }

    #[test]
    fn braking_one_capsule_never_wakes_a_sleeping_one() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let sleeper = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.04, -5.0),
            ..rolling_capsule(0.0, 0.0)
        });
        run(&mut world, 200);
        assert!(
            read(&world, sleeper).asleep,
            "the first capsule never slept"
        );
        let before = read(&world, sleeper);

        let roller = settled_then_rolling(&mut world, 2.0);
        run(&mut world, 240);

        let after = read(&world, sleeper);
        assert!(after.asleep, "the sleeping capsule was woken");
        assert_eq!(bits(&before), bits(&after));
        assert!(
            ground_speed(&world, roller) <= 0.01,
            "the second capsule never stopped"
        );
    }

    #[test]
    fn removing_a_rolling_object_leaves_the_brake_working_on_the_rest() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let removed = settled_then_rolling(&mut world, 2.0);
        let kept = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(1.0, 0.04, 0.0),
            ..rolling_capsule(0.0, 0.0)
        });
        run(&mut world, 10);
        let handle = world.loose_body(kept);
        world.rigid_body_set[handle].set_linvel(Vec3::new(0.0, 0.0, 2.0), true);
        world.rigid_body_set[handle].set_angvel(Vec3::new(2.0 / 0.04, 0.0, 0.0), true);
        let start_z = read(&world, kept).position.z;
        run(&mut world, 10);

        world.remove_loose(removed).expect("the object is alive");
        run(&mut world, 10);
        run(&mut world, 240);

        let state = read(&world, kept);
        assert!(
            state.position.z - start_z <= 1.5,
            "the remaining capsule rolled {} m",
            state.position.z - start_z
        );
        assert!(ground_speed(&world, kept) <= 0.01, "{state:?}");
    }

    /// Which of a capsule and the box it ends up on is spawned first, so the capsule's
    /// collider is the first of the contact pair in one order and the second in the other.
    #[test]
    fn a_capsule_is_braked_on_a_box_whichever_is_spawned_first() {
        for capsule_first in [true, false] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let capsule = LooseSpawn {
                position: Vec3::new(0.0, 0.5 + 0.04, -1.0),
                ..rolling_capsule(1.0, 0.0)
            };
            let slab = LooseSpawn {
                position: Vec3::new(0.0, 0.25, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(2.0, 0.25, 2.0)), 50.0)
            };
            let id = if capsule_first {
                let id = world.spawn_loose(&capsule);
                world.spawn_loose(&slab);
                id
            } else {
                world.spawn_loose(&slab);
                world.spawn_loose(&capsule)
            };

            run(&mut world, 300);

            let state = read(&world, id);
            let rolled = state.position.z - capsule.position.z;
            assert!(
                state.asleep && rolled <= 1.0,
                "capsule first: {capsule_first}, asleep {}, rolled {rolled} m, {state:?}",
                state.asleep
            );
        }
    }

    #[test]
    fn a_capsule_is_braked_on_the_floor_whichever_is_spawned_first() {
        for capsule_first in [true, false] {
            let mut world = PhysicsWorld::new();
            let capsule = rolling_capsule(2.0, 0.0);
            let id = if capsule_first {
                let id = world.spawn_loose(&capsule);
                world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
                id
            } else {
                world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
                world.spawn_loose(&capsule)
            };

            run(&mut world, 300);

            let state = read(&world, id);
            assert!(
                state.asleep && state.position.z <= 2.0,
                "capsule first: {capsule_first}, {state:?}"
            );
        }
    }

    #[test]
    fn the_brake_decelerates_at_g_times_tan_of_the_rest_slope() {
        for gravity in [18.0f32, 9.81] {
            let decel = gravity * 5.0f32.to_radians().tan();
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_gravity(gravity);
            let id = settled_rolling_shape(&mut world, CAPSULE);
            // Setting a roll on a body that sinks into the floor costs it a few tenths of a
            // m/s in the first ticks whatever the brake does; measure after that.
            run(&mut world, 6);
            let (start_z, start_speed) = (read(&world, id).position.z, ground_speed(&world, id));

            run(&mut world, 20);

            let speed = ground_speed(&world, id);
            let expected = start_speed - decel * 20.0 * DT;
            assert!(
                (speed - expected).abs() <= 0.03,
                "gravity {gravity}: speed {speed} after 20 ticks, expected {expected}"
            );

            run(&mut world, 400);

            let travelled = read(&world, id).position.z - start_z;
            let expected = start_speed * start_speed / (2.0 * decel);
            assert!(
                (travelled - expected).abs() <= 0.15 * expected,
                "gravity {gravity}: rolled {travelled} m, expected about {expected}"
            );
        }
    }

    /// A shape of `radius` lying along world X on the floor, settled, then set rolling along +Z
    /// at 2 m/s without slipping.
    fn settled_rolling_shape(world: &mut PhysicsWorld, shape: LooseShape) -> LooseId {
        let radius = radius_of(shape);
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, radius, 0.0),
            rotation: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
            ..LooseSpawn::new(shape, 0.2)
        });
        run(world, 10);
        let handle = world.loose_body(id);
        world.rigid_body_set[handle].set_linvel(Vec3::new(0.0, 0.0, 2.0), true);
        // The shape sinks a few mm into the floor, so it rolls on a slightly smaller radius.
        let rolling_radius = read(world, id).position.y;
        world.rigid_body_set[handle].set_angvel(Vec3::new(2.0 / rolling_radius, 0.0, 0.0), true);
        id
    }

    #[test]
    fn a_braked_roll_keeps_speed_equal_to_spin_times_radius() {
        let shapes = [
            CAPSULE,
            CYLINDER,
            LooseShape::Capsule {
                half_height: 0.2,
                radius: 0.1,
            },
        ];

        for shape in shapes {
            let end_state = |slope: f32| {
                let mut world = world_with_floor(&floor_mesh(0.0));
                world.set_rest_slope(slope);
                let id = settled_rolling_shape(&mut world, shape);
                run(&mut world, 20);
                read(&world, id)
            };
            // A body sunk into the floor never rolls without slip exactly, so the unbraked
            // roll is the reference for how much slip is natural.
            let slip = |state: &LooseState| {
                state.linear_velocity.z - state.angular_velocity.x * radius_of(shape)
            };

            let braked = end_state(5.0f32.to_radians());
            let free = end_state(0.0);

            assert!(
                braked.linear_velocity.z < free.linear_velocity.z - 0.3,
                "{shape:?} was not braked: braked {braked:?}, free {free:?}"
            );
            assert!(
                (slip(&braked) - slip(&free)).abs() <= 0.05,
                "{shape:?} braked slip {} against free slip {}",
                slip(&braked),
                slip(&free)
            );
        }
    }
}
