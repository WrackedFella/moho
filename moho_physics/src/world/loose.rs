use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, NarrowPhase, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle,
};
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

impl LooseShape {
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

    /// The radius a shape rolls on about its local Y axis; `None` for a box, which does not roll.
    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
        }
    }
}

/// What the world keeps per loose object.
pub(super) struct Loose {
    body: RigidBodyHandle,
    roll_radius: Option<f32>,
}

/// Steepest ground, radians from level, on which loose objects are braked to rest by default.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0_f32.to_radians();

/// Contacts deeper than this, in metres, mean the solver is still pushing two bodies apart, so
/// the brake leaves the body alone rather than freeze the overlap.
const DEEP_CONTACT: f32 = 0.005;

/// `value` moved toward zero by `by`, stopping at zero.
fn shrink(value: f32, by: f32) -> f32 {
    value.signum() * (value.abs() - by).max(0.0)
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
                half_height.is_finite() && radius.is_finite() && half_height > 0.0 && radius > 0.0,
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
    /// Characters do not ignore loose objects: a loose box blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the box because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// Capsules and cylinders that rest on ground within the world's rest slope of level are
    /// braked until they stop; see [`PhysicsWorld::set_rest_slope`].
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, half extent, half height or radius that
    /// is not positive and finite, a friction, restitution or damping that is negative or not finite, a position or
    /// velocity that is not finite, or a rotation that is not finite or whose squared length is
    /// more than 2e-4 from 1 (glam's `Quat::is_normalized`).
    pub fn spawn_loose(&mut self, spawn: &LooseSpawn) -> LooseId {
        spawn.assert_valid();
        let builder = spawn.shape.collider();

        let body = RigidBodyBuilder::dynamic()
            .pose(Pose::from_parts(spawn.position, spawn.rotation))
            .linvel(spawn.linear_velocity)
            .angvel(spawn.angular_velocity)
            .linear_damping(spawn.linear_damping)
            .angular_damping(spawn.angular_damping)
            .build();
        let handle = self.rigid_body_set.insert(body);
        let collider = builder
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

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked to rest. 0 turns the brake off. Default 5°.
    ///
    /// # Panics
    /// If `slope` is not finite or not in `[0, π/2)`.
    pub fn set_rest_slope(&mut self, slope: f32) {
        assert!(
            slope.is_finite() && (0.0..FRAC_PI_2).contains(&slope),
            "rest slope must be in [0, pi/2) radians, got {slope}"
        );
        self.rest_slope = slope;
    }

    /// The rest slope, radians; see [`PhysicsWorld::set_rest_slope`].
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// Bleeds the rolling motion of every awake capsule and cylinder that rests on near-flat
    /// ground, so rolling shapes stop where a sliding one would. Runs after the step, on
    /// velocities only, so the solver's contact and position correction is untouched.
    ///
    /// The pull `g * tan(rest slope)` is exactly what holds a sliding object on the rest slope,
    /// so one number gives "under the slope everything stops, over it nothing is braked" at any
    /// gravity. Spin and travel are cut at matching rates (`v = w * r`) so a rolling body keeps
    /// rolling while it slows and both reach zero together. Tipping, in the plane of the axis
    /// and up, is not braked.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let Some(up) = (-self.gravity).try_normalize() else {
            return;
        };
        if self.rest_slope <= 0.0 {
            return;
        }
        let cut = self.gravity.length() * self.rest_slope.tan() * dt;
        let min_cos = self.rest_slope.cos();

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let Some(body) = self.rigid_body_set.get_mut(loose.body) else {
                continue;
            };
            if body.is_sleeping() || !on_near_flat_ground(&self.narrow_phase, body, up, min_cos) {
                continue;
            }
            let axis = *body.rotation() * Vec3::Y;
            let Some(travel) = axis.cross(up).try_normalize() else {
                continue;
            };
            let (linvel, angvel) = (body.linvel(), body.angvel());
            let along = linvel.dot(travel);
            let spin = angvel.dot(axis);
            body.set_linvel(linvel - travel * (along - shrink(along, cut)), false);
            body.set_angvel(angvel - axis * (spin - shrink(spin, cut / radius)), false);
        }
    }
}

/// Whether the body touches some surface at or inside it whose normal is within the rest slope
/// of `up`, and no contact is deeper than [`DEEP_CONTACT`].
fn on_near_flat_ground(
    narrow_phase: &NarrowPhase,
    body: &RigidBody,
    up: Vec3,
    min_cos: f32,
) -> bool {
    let mut grounded = false;
    for &collider in body.colliders() {
        for pair in narrow_phase.contact_pairs_with(collider) {
            let sign = if pair.collider1 == collider {
                -1.0
            } else {
                1.0
            };
            for manifold in pair.manifolds() {
                let normal = manifold.data.normal * sign;
                for point in &manifold.points {
                    if point.dist < -DEEP_CONTACT {
                        return false;
                    }
                    grounded |= point.dist <= 0.0 && normal.dot(up) >= min_cos;
                }
            }
        }
    }
    grounded
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::test_support::{floor_mesh, slab_mesh, TEST_TAG};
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
        assert_round_shapes_read_back_as_given();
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

    use crate::world::test_support::slope_mesh;
    use std::f32::consts::FRAC_PI_2;

    const CAPSULE: LooseShape = LooseShape::Capsule {
        half_height: 0.1,
        radius: 0.04,
    };
    const CYLINDER: LooseShape = LooseShape::Cylinder {
        half_height: 0.08,
        radius: 0.05,
    };

    /// Lying on its side with the axis along world X, so it rolls along Z.
    fn lying() -> Quat {
        Quat::from_rotation_z(FRAC_PI_2)
    }

    fn radius_of(shape: LooseShape) -> f32 {
        match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { .. } => panic!("a box has no radius"),
        }
    }

    /// Deterministic xorshift, so every run drops the same objects.
    struct Rng(u32);

    impl Rng {
        fn next_u32(&mut self) -> u32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 17;
            self.0 ^= self.0 << 5;
            self.0
        }

        fn range(&mut self, low: f32, high: f32) -> f32 {
            low + (high - low) * (self.next_u32() >> 8) as f32 / (1u32 << 24) as f32
        }

        fn vec3(&mut self, low: f32, high: f32) -> Vec3 {
            Vec3::new(
                self.range(low, high),
                self.range(low, high),
                self.range(low, high),
            )
        }

        fn rotation(&mut self) -> Quat {
            let axis = loop {
                let candidate = self.vec3(-1.0, 1.0);
                if candidate.length() > 0.1 {
                    break candidate.normalize();
                }
            };
            Quat::from_axis_angle(axis, self.range(0.0, std::f32::consts::TAU))
        }
    }

    /// The lowest point of the shape at `state`, in world Y.
    fn lowest_point(shape: LooseShape, state: &LooseState) -> f32 {
        let reach = match shape {
            LooseShape::Box { half_extents } => {
                let basis = glam::Mat3::from_quat(state.rotation);
                basis.x_axis.y.abs() * half_extents.x
                    + basis.y_axis.y.abs() * half_extents.y
                    + basis.z_axis.y.abs() * half_extents.z
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => half_height * (state.rotation * Vec3::Y).y.abs() + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let along = (state.rotation * Vec3::Y).y.abs();
                half_height * along + radius * (1.0 - along * along).max(0.0).sqrt()
            }
        };
        state.position.y - reach
    }

    fn rolling_capsule_spawn(speed: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, 0.04, 0.0),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / 0.04, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        }
    }

    /// A world whose ground rises along +Z at `degrees` through the origin.
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = 10.0 * degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, -rise, 10.0, rise))
    }

    /// `shape` touching the slope at the origin, axis across the slope, at rest.
    fn lying_on_slope(shape: LooseShape, degrees: f32) -> LooseSpawn {
        let angle = degrees.to_radians();
        let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
        LooseSpawn {
            position: normal * radius_of(shape),
            rotation: lying(),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    /// Runs `ticks` and returns the farthest the object got from `from`, and its final state.
    fn farthest_from(
        world: &mut PhysicsWorld,
        id: LooseId,
        from: Vec3,
        ticks: u32,
    ) -> (f32, LooseState) {
        let mut farthest = 0.0f32;
        for _ in 0..ticks {
            world.step(DT);
            farthest = farthest.max(read(world, id).position.distance(from));
        }
        (farthest, read(world, id))
    }

    fn panics<R>(action: impl FnOnce() -> R) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).is_err()
    }

    /// The deepest penetration, in metres, among contacts between two loose objects.
    fn deepest_overlap(world: &PhysicsWorld) -> f32 {
        let floors: Vec<_> = world.world_mesh_colliders.values().copied().collect();
        let mut deepest = 0.0f32;
        for pair in world.narrow_phase.contact_pairs() {
            if floors.contains(&pair.collider1) || floors.contains(&pair.collider2) {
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

    /// The distance of every contact point between a loose object and the world mesh.
    fn floor_contact_dists(world: &PhysicsWorld) -> Vec<f32> {
        let floors: Vec<_> = world.world_mesh_colliders.values().copied().collect();
        let mut dists = Vec::new();
        for pair in world.narrow_phase.contact_pairs() {
            if !(floors.contains(&pair.collider1) || floors.contains(&pair.collider2)) {
                continue;
            }
            for manifold in pair.manifolds() {
                dists.extend(manifold.points.iter().map(|point| point.dist));
            }
        }
        dists
    }

    fn assert_round_shapes_read_back_as_given() {
        for shape in [CAPSULE, CYLINDER] {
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
            let mass = world
                .rigid_body_set
                .iter()
                .next()
                .expect("the world holds the one body")
                .1
                .mass();
            assert!(
                (mass - 3.5).abs() <= 1e-4,
                "{shape:?}: the body weighs the stated mass, mass={mass}"
            );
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
        for (shape_name, make) in makers {
            for (name, value) in BAD_POSITIVE {
                rows.push((
                    format!("{name} half height on a {shape_name}"),
                    LooseSpawn::new(make(value, 0.05), 1.0),
                ));
                rows.push((
                    format!("{name} radius on a {shape_name}"),
                    LooseSpawn::new(make(0.1, value), 1.0),
                ));
            }
        }

        assert_rows_rejected(&rows, "half height and radius must be positive and finite");
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        let shapes = [
            ("box", cuboid(FLAT_BOX)),
            ("capsule", CAPSULE),
            ("cylinder", CYLINDER),
        ];

        for (name, shape) in shapes {
            let mut rng = Rng(0x707);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    linear_velocity: Vec3::new(rng.range(-3.0, 3.0), 0.0, rng.range(-3.0, 3.0)),
                    angular_velocity: rng.vec3(-20.0, 20.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let bottom = lowest_point(shape, &state);
                assert!(
                    bottom.abs() <= 0.001,
                    "{name} drop {drop}: bottom is {bottom} from the floor, {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: not asleep, {state:?}");
            }
        }
    }

    /// Below this horizontal speed, m/s, the solver's lateral noise dominates and is not rolling.
    const REST_NOISE: f32 = 1e-3;

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_capsule_spawn(2.0));
        let horizontal = |world: &PhysicsWorld| {
            let velocity = read(world, id).linear_velocity;
            glam::Vec2::new(velocity.x, velocity.z).length()
        };
        let start = read(&world, id).position;
        let mut speed = horizontal(&world);

        for tick in 1..=300 {
            world.step(DT);
            let now = horizontal(&world);
            assert!(
                now <= speed.max(REST_NOISE) + 1e-5,
                "tick {tick}: speed rose from {speed} to {now}"
            );
            speed = now;
        }

        let state = read(&world, id);
        let travelled =
            glam::Vec2::new(state.position.x - start.x, state.position.z - start.z).length();
        assert!(
            travelled <= 1.5,
            "it rests within 1.5 m, travelled {travelled}"
        );
        assert!(state.asleep, "it comes to rest, {state:?}");
    }

    #[test]
    fn the_rest_slope_decides() {
        let rows = [
            ("capsule", CAPSULE, 2.0, true),
            ("capsule", CAPSULE, 4.9, true),
            ("cylinder", CYLINDER, 4.9, true),
            ("capsule", CAPSULE, 5.5, false),
            ("cylinder", CYLINDER, 10.0, false),
        ];

        for (name, shape, degrees, rests) in rows {
            let mut world = slope_world(degrees);
            let spawn = lying_on_slope(shape, degrees);
            let id = world.spawn_loose(&spawn);

            let (farthest, state) = farthest_from(&mut world, id, spawn.position, 300);

            if rests {
                assert!(
                    farthest < 0.02,
                    "{name} on {degrees} degrees moved {farthest} m"
                );
                assert!(state.asleep, "{name} on {degrees} degrees is awake");
            } else {
                assert!(
                    farthest > 1.0,
                    "{name} on {degrees} degrees rolled only {farthest} m"
                );
            }
        }
    }

    #[test]
    fn the_rest_slope_is_game_data() {
        let mut steep_rest = slope_world(8.0);
        steep_rest.set_rest_slope(10.0f32.to_radians());
        let spawn = lying_on_slope(CAPSULE, 8.0);
        let on_slope = steep_rest.spawn_loose(&spawn);
        let mut flat = world_with_floor(&floor_mesh(0.0));
        flat.set_rest_slope(0.0);
        let rolling = flat.spawn_loose(&rolling_capsule_spawn(2.0));

        let (farthest, settled) = farthest_from(&mut steep_rest, on_slope, spawn.position, 300);
        run(&mut flat, 120);

        assert!((steep_rest.rest_slope() - 10.0f32.to_radians()).abs() < 1e-6);
        assert_eq!(flat.rest_slope(), 0.0);
        assert!(
            farthest < 0.02,
            "the capsule moved {farthest} m on 8 degrees"
        );
        assert!(settled.asleep, "the capsule sleeps on 8 degrees");
        let after = read(&flat, rolling);
        assert!(
            after.linear_velocity.length() > 1.5,
            "with the brake off it keeps rolling, {after:?}"
        );
        assert!(!after.asleep, "it is still rolling");
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let bad = [
            ("NaN", f32::NAN),
            ("infinite", f32::INFINITY),
            ("negative infinite", f32::NEG_INFINITY),
            ("negative", -0.1),
            ("a right angle", FRAC_PI_2),
            ("past a right angle", 2.0),
        ];
        for (name, slope) in bad {
            let mut world = PhysicsWorld::new();

            let rejected = panics(|| world.set_rest_slope(slope));

            assert!(rejected, "{name} was accepted");
        }

        let mut world = PhysicsWorld::new();
        world.set_rest_slope(0.0);
        assert_eq!(world.rest_slope(), 0.0, "zero turns the brake off");
        world.set_rest_slope(1.5);
        assert_eq!(world.rest_slope(), 1.5, "just under a right angle is valid");
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let spawn = LooseSpawn {
            restitution: 0.5,
            position: Vec3::new(5.0, 1.0, -8.0),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, 2.0),
            angular_velocity: Vec3::new(2.0 / 0.04, 0.0, 0.0),
            ..LooseSpawn::new(CAPSULE, 0.2)
        };
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);
        let mut touched_down = false;

        for tick in 1..=120 {
            braked.step(DT);
            free.step(DT);
            let (a, b) = (read(&braked, braked_id), read(&free, free_id));
            assert_eq!(
                a.linear_velocity.y.to_bits(),
                b.linear_velocity.y.to_bits(),
                "tick {tick}: vertical velocity differs, {a:?} vs {b:?}"
            );
            if floor_contact_dists(&free).iter().any(|gap| *gap <= 0.0) {
                assert!(
                    b.linear_velocity.y.abs() > 1.0,
                    "tick {tick}: the first touchdown has a vertical velocity to protect, {b:?}"
                );
                touched_down = true;
                break;
            }
        }

        assert!(touched_down, "the capsule touched down within 2 s");
    }

    #[test]
    fn a_box_sliding_on_the_floor_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.05, 0.0),
            linear_velocity: Vec3::new(1.5, 0.0, 0.0),
            ..LooseSpawn::new(cuboid(FLAT_BOX), 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 120);
        run(&mut free, 120);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b), "boxes do not roll, {a:?} vs {b:?}");
        assert!(a.position.x > 0.1, "the box slid, {a:?}");
    }

    #[test]
    fn zero_gravity_means_no_brake() {
        let spawn = rolling_capsule_spawn(2.0);
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        braked.set_gravity(0.0);
        free.set_gravity(0.0);
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 60);
        run(&mut free, 60);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert!(
            a.linear_velocity.is_finite() && a.angular_velocity.is_finite(),
            "{a:?}"
        );
        assert_eq!(bits(&a), bits(&b), "{a:?} vs {b:?}");
    }

    #[test]
    fn a_capsule_rolling_on_a_box_comes_to_rest() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.2, 0.0),
            ..LooseSpawn::new(cuboid(Vec3::new(1.5, 0.2, 2.0)), 500.0)
        });
        let start = Vec3::new(0.0, 0.44, -0.9);
        // At 1 m/s the capsule sinks about 2 mm into a convex support; at 2 m/s it sinks over
        // 6 mm whatever the box weighs, which the brake's 5 mm guard rightly treats as separating.
        let id = world.spawn_loose(&LooseSpawn {
            position: start,
            ..rolling_capsule_spawn(1.0)
        });

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(
            state.position.distance(start) <= 1.5,
            "it rests within 1.5 m, {state:?}"
        );
        assert!(state.position.y > 0.4, "it stays on the box, {state:?}");
        assert!(state.asleep, "it comes to rest on the box, {state:?}");
    }

    #[test]
    fn the_rest_slope_follows_the_gravity_input() {
        let rows = [(4.9, true), (5.5, false)];

        for (degrees, rests) in rows {
            let mut world = slope_world(degrees);
            world.set_gravity(9.0);
            let spawn = lying_on_slope(CAPSULE, degrees);
            let id = world.spawn_loose(&spawn);

            let (farthest, state) = farthest_from(&mut world, id, spawn.position, 300);

            if rests {
                assert!(
                    farthest < 0.02,
                    "at gravity 9, {degrees} degrees moved {farthest} m"
                );
                assert!(state.asleep, "at gravity 9, {degrees} degrees is awake");
            } else {
                assert!(
                    farthest > 1.0,
                    "at gravity 9, {degrees} degrees rolled only {farthest} m"
                );
            }
        }
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let (half_height, radius) = (0.08, 0.05);
        for degrees in [10.0f32, 20.0, 27.0, 35.0, 45.0] {
            let tilt = degrees.to_radians();
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(
                    0.0,
                    half_height * tilt.cos() + radius * tilt.sin() + 0.0005,
                    0.0,
                ),
                rotation: Quat::from_rotation_x(tilt),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let upright = (state.rotation * Vec3::Y).y.abs();
            let lying_flat = upright <= 0.5f32.to_radians().sin();
            let standing = upright >= 0.5f32.to_radians().cos();
            assert!(
                lying_flat || standing,
                "{degrees} degrees: frozen on its rim, {state:?}"
            );
            let rest_height = if standing { half_height } else { radius };
            assert!(
                (state.position.y - rest_height).abs() <= 0.001,
                "{degrees} degrees: y {} is not {rest_height}",
                state.position.y
            );
            assert!(state.asleep, "{degrees} degrees: not asleep, {state:?}");
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, 0.04 + 0.019, 0.0),
            ..rolling_capsule_spawn(2.0)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 2);
        run(&mut free, 2);

        let gaps = floor_contact_dists(&braked);
        assert!(
            !gaps.is_empty() && gaps.iter().all(|gap| *gap > 0.0),
            "the capsule has a predicted floor contact and none at or inside the surface: {gaps:?}"
        );
        assert_eq!(
            bits(&read(&braked, braked_id)),
            bits(&read(&free, free_id)),
            "a predicted contact is not ground"
        );
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let pair: Vec<_> = [-0.035, 0.035]
            .into_iter()
            .map(|z| {
                world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 0.04, z),
                    rotation: lying(),
                    ..LooseSpawn::new(CAPSULE, 0.2)
                })
            })
            .collect();

        run(&mut world, 300);

        let overlap = deepest_overlap(&world);
        assert!(
            overlap <= 0.005,
            "the capsules still overlap by {overlap} m"
        );
        for id in pair {
            assert!(read(&world, id).asleep, "{id:?} is not asleep");
        }
    }

    /// Where each of five objects in a layer sits over the 1 m square: the corners and the
    /// middle, at least 0.42 m apart, so with jitter and an object's reach of at most 0.13 m
    /// none starts overlapped.
    const SLOTS: [(f32, f32); 5] = [
        (-0.3, -0.3),
        (0.3, -0.3),
        (0.3, 0.3),
        (-0.3, 0.3),
        (0.0, 0.0),
    ];

    /// Twenty objects of all three shapes in four layers of five, 0.27 m apart from 0.2 to 1.01 m
    /// over a 1 m square (more than an object's 0.26 m reach, so none starts overlapped), with
    /// seeded jitter and rotation, so the layers land on each other at under 6.1 m/s.
    fn pile_spawns(seed: u32) -> Vec<LooseSpawn> {
        let mut rng = Rng(seed);
        (0..20)
            .map(|index| {
                let shape = match index % 3 {
                    0 => cuboid(Vec3::new(
                        rng.range(0.03, 0.06),
                        rng.range(0.03, 0.06),
                        rng.range(0.03, 0.06),
                    )),
                    1 => LooseShape::Capsule {
                        half_height: rng.range(0.04, 0.08),
                        radius: rng.range(0.03, 0.05),
                    },
                    _ => LooseShape::Cylinder {
                        half_height: rng.range(0.04, 0.08),
                        radius: rng.range(0.03, 0.05),
                    },
                };
                let (slot, layer) = (index % 5, (index / 5) as f32);
                let (x, z) = SLOTS[slot];
                LooseSpawn {
                    position: Vec3::new(
                        x + rng.range(-0.05, 0.05),
                        0.2 + 0.27 * layer,
                        z + rng.range(-0.05, 0.05),
                    ),
                    rotation: rng.rotation(),
                    ..LooseSpawn::new(shape, 0.2)
                }
            })
            .collect()
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [0x11, 0x22, 0x33, 0x44] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let spawns = pile_spawns(seed);
            let ids: Vec<_> = spawns.iter().map(|s| world.spawn_loose(s)).collect();

            run(&mut world, 600);

            for (index, (id, spawn)) in ids.iter().zip(&spawns).enumerate() {
                let state = read(&world, *id);
                assert!(
                    state.asleep,
                    "seed {seed:#x} object {index}: awake, {state:?}"
                );
                let bottom = lowest_point(spawn.shape, &state);
                assert!(
                    bottom >= -0.001,
                    "seed {seed:#x} object {index}: {bottom} m into the floor"
                );
            }
            let overlap = deepest_overlap(&world);
            assert!(
                overlap <= 0.005,
                "seed {seed:#x}: two objects overlap by {overlap} m"
            );
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let spawns = pile_spawns(0x55);
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_ids: Vec<_> = spawns.iter().map(|s| first.spawn_loose(s)).collect();
        let second_ids: Vec<_> = spawns.iter().map(|s| second.spawn_loose(s)).collect();

        for tick in 1..=600 {
            first.step(DT);
            second.step(DT);
            for (index, (a, b)) in first_ids.iter().zip(&second_ids).enumerate() {
                let (a, b) = (read(&first, *a), read(&second, *b));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick} object {index}: state bits differ"
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick} object {index}: asleep");
            }
        }
        assert!(
            first_ids
                .iter()
                .any(|id| read(&first, *id).position.y < 1.0),
            "the pile fell"
        );
    }

    /// A capsule rolling at 2 m/s on flat ground, stepped three ticks so it has contacts, then
    /// braked once by hand: the states just before and just after.
    fn one_brake(gravity: f32, degrees: f32, dt: f32) -> (LooseState, LooseState) {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_gravity(gravity);
        world.set_rest_slope(degrees.to_radians());
        let id = world.spawn_loose(&rolling_capsule_spawn(2.0));
        run(&mut world, 3);
        let before = read(&world, id);

        world.brake_rolling(dt);

        (before, read(&world, id))
    }

    #[test]
    fn one_brake_cuts_travel_by_the_pull_and_spin_by_the_pull_over_the_radius() {
        for (gravity, degrees) in [(18.0f32, 5.0f32), (9.0, 10.0), (18.0, 2.0), (30.0, 3.0)] {
            let pull = gravity * degrees.to_radians().tan() * DT;

            let (before, after) = one_brake(gravity, degrees, DT);

            let (axis, travel) = rolling_axes(&before);
            let along = |state: &LooseState| state.linear_velocity.dot(travel);
            let spin = |state: &LooseState| state.angular_velocity.dot(axis);
            let slowed = along(&before).abs() - along(&after).abs();
            assert!(
                (slowed - pull).abs() <= 1e-5,
                "g {gravity}, {degrees} degrees: travel cut {slowed}, expected {pull}"
            );
            assert_eq!(along(&before).signum(), along(&after).signum());
            let unspun = spin(&before).abs() - spin(&after).abs();
            assert!(
                (unspun - pull / 0.04).abs() <= 1e-3,
                "g {gravity}, {degrees} degrees: spin cut {unspun}, expected {}",
                pull / 0.04
            );
            assert_eq!(spin(&before).signum(), spin(&after).signum());
            let rest_of = |state: &LooseState| {
                (
                    state.linear_velocity - travel * along(state),
                    state.angular_velocity - axis * spin(state),
                )
            };
            let ((linear_before, angular_before), (linear_after, angular_after)) =
                (rest_of(&before), rest_of(&after));
            assert!(linear_before.abs_diff_eq(linear_after, 1e-5));
            assert!(angular_before.abs_diff_eq(angular_after, 1e-4));
        }
    }

    /// The shape's axis and the direction it rolls along on flat ground.
    fn rolling_axes(state: &LooseState) -> (Vec3, Vec3) {
        let axis = state.rotation * Vec3::Y;
        (axis, axis.cross(Vec3::Y).normalize())
    }

    #[test]
    fn a_brake_larger_than_the_motion_stops_it_exactly() {
        let (before, after) = one_brake(18.0, 5.0, 10.0);

        let (axis, travel) = rolling_axes(&before);
        assert!(before.linear_velocity.dot(travel).abs() > 1.0);
        assert!(before.angular_velocity.dot(axis).abs() > 1.0);
        assert!(after.linear_velocity.dot(travel).abs() <= 1e-4, "{after:?}");
        assert!(after.angular_velocity.dot(axis).abs() <= 1e-4, "{after:?}");
    }

    #[test]
    fn a_capsule_is_braked_on_a_box_whichever_collider_comes_first() {
        for capsule_first in [true, false] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let capsule = LooseSpawn {
                position: Vec3::new(0.0, 0.44, -0.9),
                ..rolling_capsule_spawn(1.0)
            };
            let support = LooseSpawn {
                position: Vec3::new(0.0, 0.2, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(1.5, 0.2, 2.0)), 500.0)
            };
            let id = if capsule_first {
                let id = world.spawn_loose(&capsule);
                world.spawn_loose(&support);
                id
            } else {
                world.spawn_loose(&support);
                world.spawn_loose(&capsule)
            };

            run(&mut world, 300);

            let state = read(&world, id);
            assert!(
                state.position.distance(capsule.position) <= 1.5 && state.position.y > 0.4,
                "capsule first {capsule_first}: it rests on the box, {state:?}"
            );
            assert!(state.asleep, "capsule first {capsule_first}: {state:?}");
        }
    }

    fn is_finite(state: &LooseState) -> bool {
        state.position.is_finite()
            && state.rotation.is_finite()
            && state.linear_velocity.is_finite()
            && state.angular_velocity.is_finite()
    }

    #[test]
    fn a_spinning_cylinder_standing_on_its_end_settles() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.081, 0.0),
            linear_velocity: Vec3::new(1.0, 0.0, 0.0),
            angular_velocity: Vec3::new(0.0, 6.0, 0.0),
            ..LooseSpawn::new(CYLINDER, 0.2)
        });

        run(&mut world, 600);

        let state = read(&world, id);
        assert!(is_finite(&state), "{state:?}");
        let bottom = lowest_point(CYLINDER, &state);
        assert!(bottom.abs() <= 0.001, "bottom {bottom}, {state:?}");
        assert!(state.asleep, "not asleep, {state:?}");
    }

    #[test]
    fn a_rest_slope_just_under_a_right_angle_stays_finite_and_sleeps() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.set_rest_slope(1.5);
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.04, 0.0),
            rotation: lying(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });

        for tick in 1..=120 {
            world.step(DT);
            let state = read(&world, id);
            assert!(is_finite(&state), "tick {tick}: {state:?}");
        }
        run(&mut world, 180);

        let state = read(&world, id);
        assert!(is_finite(&state), "{state:?}");
        assert!(state.asleep, "not asleep, {state:?}");
    }

    #[test]
    fn a_sleeping_capsule_is_not_woken_by_the_brake() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.04, 0.0),
            rotation: lying(),
            ..LooseSpawn::new(CAPSULE, 0.2)
        });
        run(&mut world, 300);
        let asleep = read(&world, id);
        assert!(asleep.asleep, "it sleeps first, {asleep:?}");

        run(&mut world, 60);

        let after = read(&world, id);
        assert!(after.asleep, "it stays asleep, {after:?}");
        assert_eq!(bits(&asleep), bits(&after));
    }

    #[test]
    fn two_capsules_rolling_head_on_come_to_rest() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let starts = [Vec3::new(0.0, 0.04, -0.5), Vec3::new(0.0, 0.04, 0.5)];
        let ids: Vec<_> = [1.5f32, -1.5]
            .into_iter()
            .zip(starts)
            .map(|(speed, position)| {
                world.spawn_loose(&LooseSpawn {
                    position,
                    ..rolling_capsule_spawn(speed)
                })
            })
            .collect();

        run(&mut world, 300);

        for (id, start) in ids.iter().zip(starts) {
            let state = read(&world, *id);
            assert!(is_finite(&state), "{state:?}");
            assert!(state.asleep, "not asleep, {state:?}");
            assert!(
                state.position.distance(start) < 1.5,
                "moved too far, {state:?}"
            );
        }
        let overlap = deepest_overlap(&world);
        assert!(overlap <= 0.005, "the capsules overlap by {overlap} m");
    }

    #[test]
    fn removing_a_neighbour_mid_roll_leaves_the_other_to_rest() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let [removed, kept] = [-0.5f32, 0.5].map(|x| {
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(x, 0.04, 0.0),
                ..rolling_capsule_spawn(1.5)
            })
        });
        run(&mut world, 10);

        world.remove_loose(removed).expect("it is alive");
        run(&mut world, 290);

        let state = read(&world, kept);
        assert!(is_finite(&state), "{state:?}");
        assert!(state.asleep, "not asleep, {state:?}");
        assert!(state.position.z <= 1.5, "rolled too far, {state:?}");
    }
}
