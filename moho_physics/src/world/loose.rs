use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{ColliderBuilder, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle};
use std::f32::consts::FRAC_PI_2;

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

/// Steepest ground, radians from level, on which loose objects are braked to rest: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// How deep, m, a contact may be before the brake leaves the body to the solver, which is
/// pushing it out; braking then would freeze the overlap.
const DEEP_CONTACT: f32 = 0.005;

/// A loose object's body, and the radius it rolls on if its shape rolls.
pub(super) struct Loose {
    body: RigidBodyHandle,
    roll_radius: Option<f32>,
}

/// Moves `value` toward zero by `amount`, stopping at zero.
fn toward_zero(value: f32, amount: f32) -> f32 {
    value.signum() * (value.abs() - amount).max(0.0)
}

impl LooseShape {
    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
        }
    }

    fn collider(self) -> ColliderBuilder {
        match self {
            Self::Box { half_extents } => {
                ColliderBuilder::cuboid(half_extents.x, half_extents.y, half_extents.z)
            }
            Self::Capsule {
                half_height,
                radius,
            } => ColliderBuilder::capsule_y(half_height, radius),
            Self::Cylinder {
                half_height,
                radius,
            } => ColliderBuilder::cylinder(half_height, radius),
        }
    }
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
                "half height and radius must be positive and finite, got half height {half_height} and radius {radius}"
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
    /// Characters do not ignore loose objects: a loose box blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the box because the solver treats the
    /// character as infinitely heavy. Rays skip loose boxes because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass or half extent that is not positive and
    /// finite, a friction, restitution or damping that is negative or not finite, a position or
    /// velocity that is not finite, or a rotation that is not finite or whose squared length is
    /// more than 2e-4 from 1 (glam's `Quat::is_normalized`).
    pub fn spawn_loose(&mut self, spawn: &LooseSpawn) -> LooseId {
        spawn.assert_valid();

        let body = RigidBodyBuilder::dynamic()
            .pose(Pose::from_parts(spawn.position, spawn.rotation))
            .linvel(spawn.linear_velocity)
            .angvel(spawn.angular_velocity)
            .linear_damping(spawn.linear_damping)
            .angular_damping(spawn.angular_damping)
            .build();
        let handle = self.rigid_body_set.insert(body);
        let collider = spawn
            .shape
            .collider()
            .mass(spawn.mass)
            .friction(spawn.friction)
            .restitution(spawn.restitution)
            .build();
        self.collider_set
            .insert_with_parent(collider, handle, &mut self.rigid_body_set);

        let id = LooseId(self.next_loose);
        self.next_loose += 1;
        self.loose.insert(
            id,
            Loose {
                body: handle,
                roll_radius: spawn.shape.roll_radius(),
            },
        );
        id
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
        let handle = self.loose.remove(&id).ok_or(UnknownLoose)?.body;
        self.rigid_body_set.remove(
            handle,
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

    /// Steepest ground, radians from level against gravity, on which loose objects are braked
    /// to rest. 0 turns the brake off. Default 5 degrees.
    ///
    /// # Panics
    /// If `slope` is not finite or not in `[0, π/2)`.
    pub fn set_rest_slope(&mut self, slope: f32) {
        assert!(
            slope.is_finite() && (0.0..FRAC_PI_2).contains(&slope),
            "rest slope must be finite and in [0, pi/2), got {slope}"
        );
        self.rest_slope = slope;
    }

    /// Slows rolling loose objects that touch near-flat ground, on velocities only.
    ///
    /// Strength is `g tan(rest slope)`, the pull that holds a sliding object on the rest slope,
    /// cut from the spin about the shape's axis (scaled by its radius) and from the travel across
    /// the axis along the ground, so rolling stays rolling while it slows. Skips sleeping
    /// bodies, which are never woken, and bodies being pushed out of a deep overlap.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let gravity = self.gravity.length();
        if self.rest_slope <= 0.0 || gravity <= 0.0 {
            return;
        }
        let up = -self.gravity / gravity;
        let cut = gravity * self.rest_slope.tan() * dt;
        let min_up = self.rest_slope.cos();

        let braked: Vec<_> = self
            .loose
            .values()
            .filter_map(|loose| {
                let radius = loose.roll_radius?;
                let body = self.rigid_body_set.get(loose.body)?;
                if body.is_sleeping() || !self.rests_on_near_flat_ground(body, up, min_up) {
                    return None;
                }
                let axis = body.rotation() * Vec3::Y;
                let spin = body.angvel();
                let spin_along = spin.dot(axis);
                let spin = spin - axis * (spin_along - toward_zero(spin_along, cut / radius));
                let mut velocity = body.linvel();
                let roll = axis.cross(up).normalize_or_zero();
                let travel = velocity.dot(roll);
                velocity -= roll * (travel - toward_zero(travel, cut));
                Some((loose.body, velocity, spin))
            })
            .collect();

        for (handle, velocity, spin) in braked {
            if let Some(body) = self.rigid_body_set.get_mut(handle) {
                body.set_linvel(velocity, false);
                body.set_angvel(spin, false);
            }
        }
    }

    /// Whether some contact at or inside the surface pushes the body up within `min_up` (the
    /// cosine of the rest slope) of `up`, and none is deeper than [`DEEP_CONTACT`].
    fn rests_on_near_flat_ground(&self, body: &RigidBody, up: Vec3, min_up: f32) -> bool {
        let mut on_ground = false;
        for &collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(collider) {
                if !pair.has_any_active_contact() {
                    continue;
                }
                let into_body = if pair.collider1 == collider {
                    -1.0
                } else {
                    1.0
                };
                for manifold in pair.manifolds() {
                    let normal = manifold.data.normal * into_body;
                    for point in &manifold.points {
                        if point.dist < -DEEP_CONTACT {
                            return false;
                        }
                        on_ground |= point.dist <= 0.0 && normal.dot(up) >= min_up;
                    }
                }
            }
        }
        on_ground
    }

    /// The steepest ground, radians from level, on which loose objects are braked to rest.
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::test_support::{floor_mesh, slab_mesh, slope_mesh, TEST_TAG};
    use crate::world::RayQuery;
    use moho_render_api::{WorldMesh, WorldMeshId};
    use proptest::prelude::*;
    use std::f32::consts::FRAC_PI_2;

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

    fn capsule(half_height: f32, radius: f32) -> LooseShape {
        LooseShape::Capsule {
            half_height,
            radius,
        }
    }

    fn cylinder(half_height: f32, radius: f32) -> LooseShape {
        LooseShape::Cylinder {
            half_height,
            radius,
        }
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
            ..LooseSpawn::new(cuboid(Vec3::new(0.1, 0.2, 0.3)), 3.5)
        };

        let id = world.spawn_loose(&spawn);

        let state = read(&world, id);
        assert!(
            state.position.abs_diff_eq(spawn.position, 1e-6),
            "{state:?}"
        );
        assert!(
            state.rotation.abs_diff_eq(spawn.rotation, 1e-6),
            "{state:?}"
        );
        assert!(
            state
                .linear_velocity
                .abs_diff_eq(spawn.linear_velocity, 1e-6),
            "{state:?}"
        );
        assert!(
            state
                .angular_velocity
                .abs_diff_eq(spawn.angular_velocity, 1e-6),
            "{state:?}"
        );
        assert!(!state.asleep, "a fresh object is awake");
        let mass = world.rigid_body_set[world.loose[&id].body].mass();
        assert!(
            (mass - 3.5).abs() <= 1e-4,
            "the body weighs the stated mass, mass={mass}"
        );
        for shape in [capsule(0.2, 0.05), cylinder(0.2, 0.05)] {
            let round_trip = LooseSpawn { shape, ..spawn };

            let id = world.spawn_loose(&round_trip);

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
            let mass = world.rigid_body_set[world.loose[&id].body].mass();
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

    #[test]
    fn spawn_rejects_a_bad_capsule_or_cylinder() {
        type MakeShape = fn(f32, f32) -> LooseShape;
        let kinds: [(&str, MakeShape); 2] = [("capsule", capsule), ("cylinder", cylinder)];
        let mut rows = Vec::new();
        for (kind, make) in kinds {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} {kind} half height"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} {kind} radius"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    const GRAVITY: f32 = 18.0;

    /// A rolling shape with the radius it rolls on.
    struct Roller {
        shape: LooseShape,
        radius: f32,
    }

    const CAPSULE: Roller = Roller {
        shape: LooseShape::Capsule {
            half_height: 0.1,
            radius: 0.04,
        },
        radius: 0.04,
    };

    const CYLINDER: Roller = Roller {
        shape: LooseShape::Cylinder {
            half_height: 0.08,
            radius: 0.05,
        },
        radius: 0.05,
    };

    fn gravity_world(floor: &WorldMesh) -> PhysicsWorld {
        let mut world = world_with_floor(floor);
        world.set_gravity(GRAVITY);
        world
    }

    /// A small deterministic generator (xorshift32), so every drop is the same on every run.
    struct Seeded(u32);

    impl Seeded {
        fn new(seed: u32) -> Self {
            Self(seed.wrapping_mul(2_654_435_761) | 1)
        }

        fn unit(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            (self.0 >> 8) as f32 / (1u32 << 24) as f32
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * self.unit()
        }

        fn vec3(&mut self, low: f32, high: f32) -> Vec3 {
            Vec3::new(
                self.range(low, high),
                self.range(low, high),
                self.range(low, high),
            )
        }

        fn rotation(&mut self) -> Quat {
            let angles = self.vec3(-3.0, 3.0);
            Quat::from_euler(glam::EulerRot::XYZ, angles.x, angles.y, angles.z)
        }
    }

    /// The lowest point of the shape in its current pose, y in metres.
    fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
        let along = |local: Vec3| (state.rotation * local).y.abs();
        let reach = match shape {
            LooseShape::Box { half_extents } => {
                along(Vec3::X) * half_extents.x
                    + along(Vec3::Y) * half_extents.y
                    + along(Vec3::Z) * half_extents.z
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => half_height * along(Vec3::Y) + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let axis_y = along(Vec3::Y);
                half_height * axis_y + radius * (1.0 - axis_y * axis_y).max(0.0).sqrt()
            }
        };
        state.position.y - reach
    }

    /// `roller` lying along X on level ground at y = 0, rolling along +Z at `speed`.
    fn rolling_on_flat_ground(roller: &Roller, speed: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, roller.radius, 0.0),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / roller.radius, 0.0, 0.0),
            ..LooseSpawn::new(roller.shape, 0.2)
        }
    }

    fn horizontal_speed(state: &LooseState) -> f32 {
        Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z).length()
    }

    /// A plane through (z = 0, y = 10 tan `degrees`) that falls toward -Z, 20 m long.
    fn slope_of(degrees: f32) -> WorldMesh {
        let rise = 20.0 * degrees.to_radians().tan();
        slope_mesh(-10.0, 0.0, 10.0, rise)
    }

    /// `roller` at rest on [`slope_of`] `degrees` at z = 0, its axis across the slope.
    fn lying_across_slope(roller: &Roller, degrees: f32) -> LooseSpawn {
        let angle = degrees.to_radians();
        let surface = Vec3::new(0.0, 10.0 * angle.tan(), 0.0);
        let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
        LooseSpawn {
            position: surface + normal * roller.radius,
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            ..LooseSpawn::new(roller.shape, 0.2)
        }
    }

    fn assert_all_comes_to_rest_on_flat_ground(name: &str, shape: LooseShape) {
        for seed in 0..8 {
            let mut rng = Seeded::new(seed);
            let mut world = gravity_world(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 1.0, 0.0),
                rotation: rng.rotation(),
                linear_velocity: rng.vec3(-2.0, 2.0) * Vec3::new(1.0, 0.0, 1.0),
                angular_velocity: rng.vec3(-15.0, 15.0),
                ..LooseSpawn::new(shape, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let bottom = lowest_point(shape, &state);
            assert!(
                bottom.abs() <= 0.001,
                "{name} seed {seed}: bottom is {bottom} from the floor, state {state:?}"
            );
            assert!(state.asleep, "{name} seed {seed}: not asleep, {state:?}");
        }
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        assert_all_comes_to_rest_on_flat_ground("box", cuboid(FLAT_BOX));
        assert_all_comes_to_rest_on_flat_ground("capsule", CAPSULE.shape);
        assert_all_comes_to_rest_on_flat_ground("cylinder", CYLINDER.shape);
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = gravity_world(&floor_mesh(0.0));
        let spawn = rolling_on_flat_ground(&CAPSULE, 2.0);
        let id = world.spawn_loose(&spawn);
        let mut previous = horizontal_speed(&read(&world, id));

        for tick in 1..=300 {
            world.step(DT);

            let speed = horizontal_speed(&read(&world, id));
            // Below 1 mm/s the capsule has stopped and rapier's solver jitters it by about 1e-4.
            assert!(
                previous < 1e-3 || speed <= previous + 1e-5,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        let travelled = (state.position - spawn.position).length();
        assert!(state.asleep, "the capsule stops: {state:?}");
        assert!(
            travelled <= 1.5,
            "it rests within 1.5 m, travelled {travelled}"
        );
    }

    #[test]
    fn the_rest_slope_decides() {
        let rests = [
            ("capsule", CAPSULE, 2.0),
            ("capsule", CAPSULE, 4.9),
            ("cylinder", CYLINDER, 4.9),
        ];
        let rolls = [("capsule", CAPSULE, 5.5), ("cylinder", CYLINDER, 10.0)];

        for (name, roller, degrees) in rests {
            let (spawn, state) = settle_on_slope(&roller, degrees);

            let moved = (state.position - spawn.position).length();
            assert!(
                moved < 0.02,
                "{name} on {degrees} degrees moved {moved}, state {state:?}"
            );
            assert!(state.asleep, "{name} on {degrees} degrees: {state:?}");
        }
        for (name, roller, degrees) in rolls {
            let (spawn, state) = settle_on_slope(&roller, degrees);

            let downhill = spawn.position.z - state.position.z;
            assert!(
                downhill > 1.0,
                "{name} on {degrees} degrees rolled only {downhill} down, state {state:?}"
            );
        }
    }

    /// Lays `roller` across a slope of `degrees` in a default world and runs it 5 s.
    fn settle_on_slope(roller: &Roller, degrees: f32) -> (LooseSpawn, LooseState) {
        let mut world = gravity_world(&slope_of(degrees));
        let spawn = lying_across_slope(roller, degrees);
        let id = world.spawn_loose(&spawn);

        run(&mut world, 300);

        (spawn, read(&world, id))
    }

    #[test]
    fn the_default_rest_slope_is_five_degrees() {
        let world = PhysicsWorld::new();

        let slope = world.rest_slope();

        assert!(
            (slope - 5.0f32.to_radians()).abs() <= 1e-6,
            "rest slope {slope}"
        );
    }

    #[test]
    fn a_steeper_rest_slope_holds_a_capsule_on_eight_degrees() {
        let mut world = gravity_world(&slope_of(8.0));
        world.set_rest_slope(10.0f32.to_radians());
        let spawn = lying_across_slope(&CAPSULE, 8.0);
        let id = world.spawn_loose(&spawn);

        run(&mut world, 300);

        let held = read(&world, id);
        let moved = (held.position - spawn.position).length();
        assert!(moved < 0.02, "moved {moved} on 8 degrees, state {held:?}");
        assert!(held.asleep, "sleeps on 8 degrees with a 10 degree slope");
    }

    #[test]
    fn a_rest_slope_of_zero_leaves_a_rolling_capsule_rolling() {
        let mut world = gravity_world(&floor_mesh(0.0));
        world.set_rest_slope(0.0);
        let id = world.spawn_loose(&rolling_on_flat_ground(&CAPSULE, 2.0));

        run(&mut world, 120);

        let state = read(&world, id);
        assert!(
            horizontal_speed(&state) > 1.0,
            "still rolling with the brake off: {state:?}"
        );
        assert!(!state.asleep, "still rolling, not asleep: {state:?}");
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let rows = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.1),
            ("a right angle", FRAC_PI_2),
            ("past a right angle", 2.0),
        ];

        for (name, slope) in rows {
            let mut world = PhysicsWorld::new();

            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }));

            assert!(result.is_err(), "{name}: the rest slope was accepted");
        }
    }

    #[test]
    fn set_rest_slope_accepts_zero_and_a_slope_below_a_right_angle() {
        let mut world = PhysicsWorld::new();

        world.set_rest_slope(0.0);
        let zero = world.rest_slope();
        world.set_rest_slope(1.5);
        let steep = world.rest_slope();

        assert_eq!(zero, 0.0);
        assert_eq!(steep, 1.5);
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        let mut braked = gravity_world(&floor_mesh(0.0));
        let mut free = gravity_world(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.5, 0.0),
            ..rolling_on_flat_ground(&CAPSULE, 2.0)
        };
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);
        let mut ticks = 0;

        loop {
            braked.step(DT);
            free.step(DT);
            ticks += 1;

            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(
                a.linear_velocity.y.to_bits(),
                b.linear_velocity.y.to_bits(),
                "vertical velocity differs after {ticks} ticks"
            );
            if lowest_point(CAPSULE.shape, &b) <= 0.0 {
                break;
            }
            assert!(ticks < 100, "the capsule never landed: {b:?}");
        }

        assert!(ticks > 10, "the drop took {ticks} ticks");
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let Roller { shape, radius } = CYLINDER;
        let LooseShape::Cylinder { half_height, .. } = shape else {
            unreachable!("CYLINDER is a cylinder");
        };

        for degrees in (10..=45).step_by(5) {
            let tilt = (degrees as f32).to_radians();
            let rim_height = half_height * tilt.cos() + radius * tilt.sin();
            let mut world = gravity_world(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, rim_height + 0.001, 0.0),
                rotation: Quat::from_rotation_z(tilt),
                ..LooseSpawn::new(shape, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let axis_y = (state.rotation * Vec3::Y).y.abs();
            assert!(state.asleep, "{degrees} degrees: not asleep, {state:?}");
            assert!(
                axis_y >= 0.998 || axis_y <= 0.05,
                "{degrees} degrees: froze at an angle, axis y {axis_y}, {state:?}"
            );
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let mut braked = gravity_world(&floor_mesh(0.0));
        let mut free = gravity_world(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, CAPSULE.radius + 0.019, 0.0),
            ..rolling_on_flat_ground(&CAPSULE, 2.0)
        };
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 2);
        run(&mut free, 2);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b), "a predicted contact is not ground");
        assert!(a.position.y > CAPSULE.radius, "still in the air: {a:?}");
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = gravity_world(&floor_mesh(0.0));
        let offset = CAPSULE.radius - 0.005;
        let side_by_side = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, CAPSULE.radius, z),
            rotation: Quat::from_rotation_z(FRAC_PI_2),
            ..LooseSpawn::new(CAPSULE.shape, 0.2)
        };
        let first = world.spawn_loose(&side_by_side(-offset));
        let second = world.spawn_loose(&side_by_side(offset));

        run(&mut world, 300);

        let (a, b) = (read(&world, first), read(&world, second));
        let depth = deepest_overlap_between_loose(&world);
        assert!(depth <= 0.005, "still {depth} m deep into each other");
        assert!(a.asleep && b.asleep, "both sleep: {a:?} {b:?}");
    }

    #[test]
    fn a_box_sliding_on_flat_ground_is_not_braked() {
        let mut braked = gravity_world(&floor_mesh(0.0));
        let mut free = gravity_world(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, FLAT_BOX.y, 0.0),
            linear_velocity: Vec3::new(2.0, 0.0, 0.0),
            ..LooseSpawn::new(cuboid(FLAT_BOX), 0.2)
        };
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        for tick in 1..=30 {
            braked.step(DT);
            free.step(DT);

            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
        }

        let slid = read(&braked, braked_id).position.x;
        assert!(slid > 0.1, "the box slid, x={slid}");
    }

    #[test]
    fn zero_gravity_means_no_brake() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        braked.set_gravity(0.0);
        free.set_gravity(0.0);
        free.set_rest_slope(0.0);
        let spawn = rolling_on_flat_ground(&CAPSULE, 2.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 60);
        run(&mut free, 60);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b), "state bits differ");
        assert!(
            a.position.to_array().iter().all(|part| part.is_finite()),
            "{a:?}"
        );
        assert!(horizontal_speed(&a) > 1.0, "still rolling: {a:?}");
    }

    #[test]
    fn a_capsule_rolling_on_a_loose_box_comes_to_rest() {
        let mut world = gravity_world(&floor_mesh(0.0));
        let slab = Vec3::new(0.5, 0.1, 0.5);
        let under = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, slab.y, 0.0),
            ..LooseSpawn::new(cuboid(slab), 5.0)
        });
        let rolling = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 2.0 * slab.y + CAPSULE.radius, 0.0),
            ..rolling_on_flat_ground(&CAPSULE, 0.5)
        });

        run(&mut world, 300);

        let (box_state, capsule_state) = (read(&world, under), read(&world, rolling));
        let rest_height = 2.0 * slab.y + CAPSULE.radius;
        assert!(
            (capsule_state.position.y - rest_height).abs() <= 0.005,
            "the capsule stays on the box: {capsule_state:?}"
        );
        assert!(capsule_state.asleep, "the capsule stops: {capsule_state:?}");
        assert!(box_state.asleep, "the box sleeps: {box_state:?}");
    }

    /// Twenty objects of every shape dropped over a 1 m square, from 0.25 m up in 0.2 m steps.
    fn drop_pile(world: &mut PhysicsWorld, seed: u32) -> Vec<(LooseId, LooseShape)> {
        let mut rng = Seeded::new(seed);
        (0..20)
            .map(|i| {
                let shape = match i % 3 {
                    0 => cuboid(rng.vec3(0.03, 0.08)),
                    1 => capsule(rng.range(0.04, 0.1), rng.range(0.03, 0.05)),
                    _ => cylinder(rng.range(0.04, 0.08), rng.range(0.03, 0.06)),
                };
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(
                        rng.range(-0.5, 0.5),
                        0.25 + 0.2 * i as f32,
                        rng.range(-0.5, 0.5),
                    ),
                    rotation: rng.rotation(),
                    linear_velocity: rng.vec3(-0.5, 0.5),
                    angular_velocity: rng.vec3(-5.0, 5.0),
                    ..LooseSpawn::new(shape, 0.2)
                });
                (id, shape)
            })
            .collect()
    }

    /// The deepest penetration, m, between two loose objects in the last step's contacts.
    fn deepest_overlap_between_loose(world: &PhysicsWorld) -> f32 {
        let is_loose = |handle: rapier3d::prelude::ColliderHandle| {
            world.collider_set[handle].parent().is_some()
        };
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            if !(is_loose(pair.collider1) && is_loose(pair.collider2)) {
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

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [1, 2, 3, 4] {
            let mut world = gravity_world(&floor_mesh(0.0));
            let pile = drop_pile(&mut world, seed);

            run(&mut world, 600);

            for (id, shape) in &pile {
                let state = read(&world, *id);
                assert!(
                    state.asleep,
                    "seed {seed}: {id:?} {shape:?} is awake, {state:?}"
                );
                let bottom = lowest_point(*shape, &state);
                assert!(
                    bottom >= -0.001,
                    "seed {seed}: {id:?} {shape:?} sank {bottom} into the floor"
                );
            }
            let overlap = deepest_overlap_between_loose(&world);
            assert!(
                overlap <= 0.005,
                "seed {seed}: objects overlap by {overlap}"
            );
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let mut first = gravity_world(&floor_mesh(0.0));
        let mut second = gravity_world(&floor_mesh(0.0));
        let first_pile = drop_pile(&mut first, 1);
        let second_pile = drop_pile(&mut second, 1);

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            for ((a_id, _), (b_id, _)) in first_pile.iter().zip(&second_pile) {
                let (a, b) = (read(&first, *a_id), read(&second, *b_id));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick}: {a_id:?} state bits differ"
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick}: {a_id:?} asleep differs");
            }
        }
        assert!(
            first_pile
                .iter()
                .any(|(id, _)| read(&first, *id).position.y < 0.5),
            "the pile fell"
        );
    }

    fn is_finite(state: &LooseState) -> bool {
        bits(state)
            .iter()
            .all(|&pattern| f32::from_bits(pattern).is_finite())
    }

    #[test]
    fn an_upright_spinning_capsule_loses_its_spin_and_sleeps() {
        let mut world = gravity_world(&floor_mesh(0.0));
        let LooseShape::Capsule { half_height, .. } = CAPSULE.shape else {
            unreachable!("CAPSULE is a capsule");
        };
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, half_height + CAPSULE.radius, 0.0),
            angular_velocity: Vec3::new(0.0, 5.0, 0.0),
            ..LooseSpawn::new(CAPSULE.shape, 0.2)
        });
        let mut previous_spin = 5.0f32;

        for tick in 1..=300 {
            world.step(DT);

            let state = read(&world, id);
            assert!(is_finite(&state), "tick {tick}: {state:?}");
            let spin = state.angular_velocity.y.abs();
            assert!(
                previous_spin < 1e-3 || spin <= previous_spin + 1e-5,
                "tick {tick}: spin rose from {previous_spin} to {spin}"
            );
            previous_spin = spin;
        }

        let state = read(&world, id);
        assert!(state.asleep, "the capsule stops spinning: {state:?}");
    }

    #[test]
    fn a_rest_slope_just_under_a_right_angle_stops_a_rolling_capsule_cleanly() {
        let mut world = gravity_world(&floor_mesh(0.0));
        world.set_rest_slope(1.5);
        let id = world.spawn_loose(&rolling_on_flat_ground(&CAPSULE, 2.0));
        let mut previous = 2.0f32;

        for tick in 1..=60 {
            world.step(DT);

            let state = read(&world, id);
            assert!(is_finite(&state), "tick {tick}: {state:?}");
            let speed = horizontal_speed(&state);
            assert!(
                previous < 1e-3 || speed <= previous + 1e-5,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        assert!(
            state.asleep || horizontal_speed(&state) < 1e-3,
            "the capsule stops: {state:?}"
        );
    }

    #[test]
    fn a_capsule_pressed_into_a_ceiling_is_not_braked() {
        use crate::world::test_support::ceiling_mesh;
        let underside = 1.0;
        let mut braked = gravity_world(&ceiling_mesh(underside, -10.0, 10.0));
        let mut free = gravity_world(&ceiling_mesh(underside, -10.0, 10.0));
        free.set_rest_slope(0.0);
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, underside - CAPSULE.radius + 0.001, 0.0),
            ..rolling_on_flat_ground(&CAPSULE, 2.0)
        };
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 2);
        run(&mut free, 2);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b), "a ceiling is not ground");
        assert!(
            a.linear_velocity.y < spawn.linear_velocity.y - 0.1,
            "the capsule fell away, so the run had a ceiling contact or gravity: {a:?}"
        );
    }

    #[test]
    fn the_brake_never_reverses_an_upright_capsules_spin() {
        let LooseShape::Capsule { half_height, .. } = CAPSULE.shape else {
            unreachable!("CAPSULE is a capsule");
        };

        for sign in [1.0f32, -1.0] {
            let mut world = gravity_world(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, half_height + CAPSULE.radius, 0.0),
                angular_velocity: Vec3::new(0.0, 5.0 * sign, 0.0),
                ..LooseSpawn::new(CAPSULE.shape, 0.2)
            });

            for tick in 1..=120 {
                world.step(DT);

                let spin = read(&world, id).angular_velocity.y * sign;
                assert!(
                    spin >= -1e-4,
                    "spin {sign}: tick {tick}: reversed to {}",
                    spin * sign
                );
            }
        }
    }

    #[test]
    fn the_brake_never_reverses_a_rolling_capsule() {
        let mut world = gravity_world(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_on_flat_ground(&CAPSULE, 2.0));

        for tick in 1..=300 {
            world.step(DT);

            let state = read(&world, id);
            assert!(
                state.linear_velocity.z >= -1e-4,
                "tick {tick}: rolled backwards, {state:?}"
            );
            assert!(
                state.angular_velocity.x >= -1e-3,
                "tick {tick}: spin reversed, {state:?}"
            );
        }
    }

    #[test]
    fn a_capsule_spawned_before_the_box_under_it_comes_to_rest() {
        let mut world = gravity_world(&floor_mesh(0.0));
        let slab = Vec3::new(0.5, 0.1, 0.5);
        let top = 2.0 * slab.y;
        let rolling = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, top + CAPSULE.radius + 0.001, 0.0),
            ..rolling_on_flat_ground(&CAPSULE, 0.5)
        });
        let under = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, slab.y, 0.0),
            ..LooseSpawn::new(cuboid(slab), 5.0)
        });

        run(&mut world, 300);

        let (box_state, capsule_state) = (read(&world, under), read(&world, rolling));
        assert!(
            (capsule_state.position.y - (top + CAPSULE.radius)).abs() <= 0.005,
            "the capsule stays on the box: {capsule_state:?}"
        );
        assert!(capsule_state.asleep, "the capsule stops: {capsule_state:?}");
        assert!(box_state.asleep, "the box sleeps: {box_state:?}");
    }
}
