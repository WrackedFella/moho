use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{ColliderBuilder, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle};

/// Steepest ground, radians from level, on which loose objects are braked to rest: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0_f32.to_radians();

/// How far, in metres, a contact may be inside the surface before the brake stands down and
/// lets the solver push the bodies apart.
const DEEP_CONTACT: f32 = 0.005;

/// A loose object's body and what the brake needs to know about its shape.
pub(super) struct Loose {
    body: RigidBodyHandle,
    /// Radius of a capsule or cylinder; `None` for a box, which is never braked.
    roll_radius: Option<f32>,
}

/// `velocity` with its part along `direction` cut by `cut` toward zero, never past it.
fn brake_linear(velocity: Vec3, direction: Vec3, cut: f32) -> Vec3 {
    let direction = direction.normalize_or_zero();
    let along = velocity.dot(direction);
    velocity - direction * (along - shrink(along, cut))
}

/// `spin` with its part about `axis` cut by `cut` toward zero, never past it.
fn brake_spin(spin: Vec3, axis: Vec3, cut: f32) -> Vec3 {
    let about = spin.dot(axis);
    spin - axis * (about - shrink(about, cut))
}

fn shrink(value: f32, cut: f32) -> f32 {
    value.signum() * (value.abs() - cut).max(0.0)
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
    ///
    /// It rolls, so it is braked to rest on near-flat ground; see
    /// [`PhysicsWorld::set_rest_slope`].
    Capsule { half_height: f32, radius: f32 },
    /// A cylinder along the body's local Y.
    ///
    /// It rolls, so it is braked to rest on near-flat ground; see
    /// [`PhysicsWorld::set_rest_slope`].
    Cylinder { half_height: f32, radius: f32 },
}

impl LooseShape {
    fn assert_valid(self) {
        match self {
            Self::Box { half_extents } => assert!(
                half_extents.is_finite() && half_extents.min_element() > 0.0,
                "half extents must be positive and finite, got {half_extents}"
            ),
            Self::Capsule {
                half_height,
                radius,
            }
            | Self::Cylinder {
                half_height,
                radius,
            } => assert!(
                half_height.is_finite() && half_height > 0.0 && radius.is_finite() && radius > 0.0,
                "half height and radius must be positive and finite, got {half_height} and {radius}"
            ),
        }
    }

    /// The radius a shape rolls on about its local Y; `None` for a box, which does not roll.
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
        self.shape.assert_valid();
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
    /// A capsule or cylinder that touches ground within the world's rest slope of level is
    /// braked until it stops: its spin about its own axis and its travel across that axis
    /// shrink each step by the pull that holds a sliding object on the rest slope. Tipping,
    /// falls and bounces are not braked, and boxes are never braked. On steeper ground nothing
    /// changes and the object rolls down. See [`PhysicsWorld::set_rest_slope`].
    ///
    /// Characters do not ignore loose objects: a loose object blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the object because the solver treats the
    /// character as infinitely heavy. Rays skip loose objects because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass or half extent that is not positive and
    /// finite (for a capsule or cylinder, the half height and radius), a friction, restitution
    /// or damping that is negative or not finite, a position or velocity that is not finite, or
    /// a rotation that is not finite or whose squared length is more than 2e-4 from 1 (glam's
    /// `Quat::is_normalized`).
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
        let roll_radius = spawn.shape.roll_radius();
        self.loose.insert(
            id,
            Loose {
                body: handle,
                roll_radius,
            },
        );
        id
    }

    /// Set the steepest ground, in radians from level against gravity, on which loose capsules
    /// and cylinders are braked to rest; 0 turns the brake off. The default is 5 degrees.
    ///
    /// "Level" follows the gravity input, not world Y; with zero gravity nothing is braked.
    /// Ground counts only where a contact point touches the surface (a predicted contact up to
    /// 2 cm away does not), and the brake stands down while any contact is more than 5 mm deep
    /// so the solver can push overlapping bodies apart. Any surface counts, including another
    /// loose object.
    ///
    /// # Panics
    /// If `slope` is not finite or not in `[0, π/2)`.
    pub fn set_rest_slope(&mut self, slope: f32) {
        assert!(
            slope.is_finite() && (0.0..std::f32::consts::FRAC_PI_2).contains(&slope),
            "rest slope must be finite and in [0, pi/2), got {slope}"
        );
        self.rest_slope = slope;
    }

    /// The steepest ground, in radians from level, on which loose objects are braked to rest.
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// Brake every awake loose capsule and cylinder that lies on near-flat ground.
    ///
    /// Runs after the step on velocities only, reading the contacts the step just computed.
    /// Each body reads only its own contacts and writes only its own velocity, so the result
    /// does not depend on iteration order.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let Some(up) = (-self.gravity).try_normalize() else {
            return;
        };
        if self.rest_slope <= 0.0 {
            return;
        }
        let cut = self.gravity.length() * self.rest_slope.tan() * dt;
        let min_alignment = self.rest_slope.cos();
        let updates: Vec<_> = self
            .loose
            .values()
            .filter_map(|loose| {
                let radius = loose.roll_radius?;
                let body = self.rigid_body_set.get(loose.body)?;
                if body.is_sleeping() || !self.on_near_flat_ground(body, up, min_alignment) {
                    return None;
                }
                let axis = *body.rotation() * Vec3::Y;
                let linear = brake_linear(body.linvel(), axis.cross(up), cut);
                let angular = brake_spin(body.angvel(), axis, cut / radius);
                Some((loose.body, linear, angular))
            })
            .collect();
        for (handle, linear, angular) in updates {
            if let Some(body) = self.rigid_body_set.get_mut(handle) {
                body.set_linvel(linear, false);
                body.set_angvel(angular, false);
            }
        }
    }

    /// Whether `body` touches some surface within the rest slope of level and no contact is
    /// deep enough that the solver is still pushing it out.
    fn on_near_flat_ground(&self, body: &RigidBody, up: Vec3, min_alignment: f32) -> bool {
        let mut grounded = false;
        for &collider in body.colliders() {
            for pair in self.narrow_phase.contact_pairs_with(collider) {
                let into_body = if pair.collider1 == collider {
                    -1.0
                } else {
                    1.0
                };
                for manifold in pair.manifolds() {
                    if manifold
                        .points
                        .iter()
                        .any(|point| point.dist < -DEEP_CONTACT)
                    {
                        return false;
                    }
                    let touching = manifold.points.iter().any(|point| point.dist <= 0.0);
                    let normal = manifold.data.normal * into_body;
                    grounded |= touching && normal.dot(up) >= min_alignment;
                }
            }
        }
        grounded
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::test_support::{floor_mesh, slab_mesh, slope_mesh, TEST_TAG};
    use crate::world::RayQuery;
    use moho_render_api::{WorldMesh, WorldMeshId};
    use proptest::prelude::*;
    use rapier3d::prelude::ColliderHandle;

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
        for shape in [cuboid(Vec3::new(0.1, 0.2, 0.3)), capsule(), cylinder()] {
            assert_spawn_reads_back(shape);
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

    const REST_SLOPE_DEFAULT_DEGREES: f32 = 5.0;
    const CAPSULE_RADIUS: f32 = 0.04;
    const CYLINDER_RADIUS: f32 = 0.05;

    fn capsule() -> LooseShape {
        LooseShape::Capsule {
            half_height: 0.1,
            radius: CAPSULE_RADIUS,
        }
    }

    fn cylinder() -> LooseShape {
        LooseShape::Cylinder {
            half_height: 0.08,
            radius: CYLINDER_RADIUS,
        }
    }

    fn flat_box() -> LooseShape {
        cuboid(FLAT_BOX)
    }

    fn all_shapes() -> [(&'static str, LooseShape); 3] {
        [
            ("box", flat_box()),
            ("capsule", capsule()),
            ("cylinder", cylinder()),
        ]
    }

    fn radius_of(shape: LooseShape) -> f32 {
        match shape {
            LooseShape::Capsule { radius, .. } | LooseShape::Cylinder { radius, .. } => radius,
            LooseShape::Box { .. } => panic!("a box has no radius"),
        }
    }

    /// A small deterministic generator so seeded scenarios replay exactly.
    struct Lcg(u64);

    impl Lcg {
        fn unit(&mut self) -> f32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 40) as f32 / (1u64 << 24) as f32
        }

        fn signed(&mut self, range: f32) -> f32 {
            (self.unit() * 2.0 - 1.0) * range
        }

        fn vec(&mut self, range: f32) -> Vec3 {
            Vec3::new(self.signed(range), self.signed(range), self.signed(range))
        }

        fn rotation(&mut self) -> Quat {
            let axis = self.vec(1.0).try_normalize().unwrap_or(Vec3::Y);
            Quat::from_axis_angle(axis, self.unit() * std::f32::consts::TAU)
        }
    }

    /// How far the shape's lowest point sits below its centre when turned by `rotation`.
    fn extent_below_centre(shape: LooseShape, rotation: Quat) -> f32 {
        match shape {
            LooseShape::Box { half_extents } => {
                let axes = glam::Mat3::from_quat(rotation);
                axes.x_axis.y.abs() * half_extents.x
                    + axes.y_axis.y.abs() * half_extents.y
                    + axes.z_axis.y.abs() * half_extents.z
            }
            LooseShape::Capsule {
                half_height,
                radius,
            } => (rotation * Vec3::Y).y.abs() * half_height + radius,
            LooseShape::Cylinder {
                half_height,
                radius,
            } => {
                let along = (rotation * Vec3::Y).y.abs();
                along * half_height + radius * (1.0 - along * along).max(0.0).sqrt()
            }
        }
    }

    fn bottom(shape: LooseShape, state: &LooseState) -> f32 {
        state.position.y - extent_below_centre(shape, state.rotation)
    }

    /// The deepest overlap, in metres, between two loose objects in the last step's contacts.
    fn deepest_pair_overlap(world: &PhysicsWorld) -> f32 {
        let has_body = |handle: ColliderHandle| world.collider_set[handle].parent().is_some();
        world
            .narrow_phase
            .contact_pairs()
            .filter(|pair| has_body(pair.collider1) && has_body(pair.collider2))
            .flat_map(|pair| pair.manifolds().iter())
            .flat_map(|manifold| manifold.points.iter())
            .map(|point| -point.dist)
            .fold(0.0, f32::max)
    }

    /// Whether the last step's contacts hold a point on a loose object that is not yet touching
    /// (`dist > 0`, a predicted contact).
    fn has_predicted_contact(world: &PhysicsWorld) -> bool {
        let has_body = |handle: ColliderHandle| world.collider_set[handle].parent().is_some();
        world
            .narrow_phase
            .contact_pairs()
            .filter(|pair| has_body(pair.collider1) || has_body(pair.collider2))
            .flat_map(|pair| pair.manifolds().iter())
            .flat_map(|manifold| manifold.points.iter())
            .any(|point| point.dist > 0.0)
    }

    fn panics(action: impl FnOnce()) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)).is_err()
    }

    /// A capsule or cylinder turned so its axis runs along world X.
    fn lying() -> Quat {
        Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)
    }

    /// A shape on its side with its centre at height `y`, rolling along +Z at `speed` without
    /// slipping.
    fn rolling_spawn(shape: LooseShape, y: f32, speed: f32) -> LooseSpawn {
        LooseSpawn {
            position: Vec3::new(0.0, y, 0.0),
            rotation: lying(),
            linear_velocity: Vec3::new(0.0, 0.0, speed),
            angular_velocity: Vec3::new(speed / radius_of(shape), 0.0, 0.0),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    /// Ground that falls toward +Z at `degrees`, passing through the origin.
    fn slope_world(degrees: f32) -> PhysicsWorld {
        let rise = 10.0 * degrees.to_radians().tan();
        world_with_floor(&slope_mesh(-10.0, rise, 10.0, -rise))
    }

    /// A shape lying across the slope of [`slope_world`], touching it at rest.
    fn lying_on_slope(shape: LooseShape, degrees: f32) -> LooseSpawn {
        let angle = degrees.to_radians();
        let normal = Vec3::new(0.0, angle.cos(), angle.sin());
        LooseSpawn {
            position: normal * radius_of(shape),
            rotation: lying(),
            ..LooseSpawn::new(shape, 0.2)
        }
    }

    fn horizontal_speed(state: &LooseState) -> f32 {
        state.linear_velocity.with_y(0.0).length()
    }

    #[test]
    fn each_shape_comes_to_rest_asleep() {
        for (name, shape) in all_shapes() {
            let mut rng = Lcg(0x804);
            for drop in 0..8 {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, 1.0, 0.0),
                    rotation: rng.rotation(),
                    linear_velocity: Vec3::new(rng.signed(2.0), 0.0, rng.signed(2.0)),
                    angular_velocity: rng.vec(15.0),
                    ..LooseSpawn::new(shape, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let low = bottom(shape, &state);
                assert!(
                    low.abs() <= 0.001,
                    "{name} drop {drop}: bottom is {low} from the floor, {state:?}"
                );
                assert!(state.asleep, "{name} drop {drop}: not asleep, {state:?}");
            }
        }
    }

    #[test]
    fn a_rolling_capsule_slows_every_tick_and_stops() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_spawn(capsule(), CAPSULE_RADIUS, 2.0));
        let mut previous = horizontal_speed(&read(&world, id));

        for tick in 1..=600 {
            world.step(DT);
            let speed = horizontal_speed(&read(&world, id));
            assert!(
                speed <= previous + 2e-3,
                "tick {tick}: speed rose from {previous} to {speed}"
            );
            previous = speed;
        }

        let state = read(&world, id);
        let travelled = state.position.with_y(0.0).length();
        assert!(state.asleep, "the capsule is asleep, {state:?}");
        assert!(
            (0.5..=1.5).contains(&travelled),
            "the capsule rolled {travelled} m before stopping"
        );
    }

    #[test]
    fn the_rest_slope_decides() {
        let rows = [
            (capsule(), 2.0, true),
            (capsule(), 4.9, true),
            (cylinder(), 4.9, true),
            (capsule(), 5.5, false),
            (cylinder(), 10.0, false),
        ];

        for (shape, degrees, rests) in rows {
            let mut world = slope_world(degrees);
            let start = lying_on_slope(shape, degrees);
            let id = world.spawn_loose(&start);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = (state.position - start.position).length();
            let row = format!("{shape:?} on {degrees} degrees");
            assert!(
                (world.rest_slope() - REST_SLOPE_DEFAULT_DEGREES.to_radians()).abs() <= 1e-6,
                "{row}: the default rest slope is 5 degrees, got {}",
                world.rest_slope()
            );
            if rests {
                assert!(moved < 0.02, "{row}: moved {moved} m, {state:?}");
                assert!(state.asleep, "{row}: not asleep, {state:?}");
            } else {
                assert!(moved > 1.0, "{row}: moved only {moved} m, {state:?}");
            }
        }
    }

    #[test]
    fn the_rest_slope_is_game_data() {
        let mut steep_default = slope_world(8.0);
        let rolls = steep_default.spawn_loose(&lying_on_slope(capsule(), 8.0));
        let mut raised = slope_world(8.0);
        let start = lying_on_slope(capsule(), 8.0);
        let sleeps = raised.spawn_loose(&start);
        let mut off = world_with_floor(&floor_mesh(0.0));
        let rolling = off.spawn_loose(&rolling_spawn(capsule(), CAPSULE_RADIUS, 2.0));

        raised.set_rest_slope(10f32.to_radians());
        off.set_rest_slope(0.0);
        run(&mut steep_default, 300);
        run(&mut raised, 300);
        run(&mut off, 120);

        assert_eq!(raised.rest_slope(), 10f32.to_radians());
        assert_eq!(off.rest_slope(), 0.0);
        let rolled = read(&steep_default, rolls).position - start.position;
        assert!(
            rolled.length() > 1.0,
            "at the default 5 degrees an 8 degree slope rolls, moved {rolled}"
        );
        let raised_state = read(&raised, sleeps);
        let moved = (raised_state.position - start.position).length();
        assert!(
            moved < 0.02,
            "at 10 degrees the capsule holds on 8, moved {moved}"
        );
        assert!(raised_state.asleep, "asleep on 8 degrees, {raised_state:?}");
        let off_state = read(&off, rolling);
        // Contact settling at gravity 18 costs a freshly placed capsule about 12% of its speed
        // (2 to 1.745 m/s); the 5 degree brake would have stopped it by now.
        assert!(
            horizontal_speed(&off_state) >= 1.5,
            "with no brake the capsule keeps rolling, {off_state:?}"
        );
        assert!(!off_state.asleep, "still awake, {off_state:?}");
    }

    #[test]
    fn set_rest_slope_rejects_out_of_range() {
        let rejected = [
            ("NaN", f32::NAN),
            ("+inf", f32::INFINITY),
            ("-inf", f32::NEG_INFINITY),
            ("negative", -0.1),
            ("exactly a quarter turn", std::f32::consts::FRAC_PI_2),
            ("past a quarter turn", 2.0),
        ];
        for (name, slope) in rejected {
            let mut world = PhysicsWorld::new();

            let panicked = panics(|| world.set_rest_slope(slope));

            assert!(panicked, "{name} rest slope was accepted");
        }

        for slope in [0.0, 0.5, 1.5] {
            let mut world = PhysicsWorld::new();

            world.set_rest_slope(slope);

            assert_eq!(world.rest_slope(), slope);
        }
    }

    #[test]
    fn the_brake_never_touches_vertical_velocity() {
        for (name, shape) in [("capsule", capsule()), ("cylinder", cylinder())] {
            let spawn = LooseSpawn {
                position: Vec3::new(0.0, 0.5, 0.0),
                rotation: lying(),
                ..LooseSpawn::new(shape, 0.2)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);
            let mut compared = 0;
            let mut fastest_fall = 0.0f32;
            let mut landed_on = None;

            for tick in 1..=120 {
                braked.step(DT);
                free.step(DT);
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                // The brake first acts at the end of the tick the shape touches down, and
                // reaches the vertical velocity only through the next solve.
                if landed_on.is_none_or(|landed| tick <= landed + 1) {
                    assert_eq!(
                        a.linear_velocity.y.to_bits(),
                        b.linear_velocity.y.to_bits(),
                        "{name} tick {tick}: vertical velocity differs"
                    );
                } else {
                    // Measured worst difference after touchdown: 1e-3 m/s.
                    let diff = (a.linear_velocity.y - b.linear_velocity.y).abs();
                    assert!(
                        diff <= 0.01,
                        "{name} tick {tick}: vertical velocity differs by {diff}"
                    );
                }
                compared += 1;
                fastest_fall = fastest_fall.min(a.linear_velocity.y);
                if landed_on.is_none() && bottom(shape, &a) <= 0.0 {
                    landed_on = Some(tick);
                }
                if landed_on.is_some_and(|landed| tick >= landed + 20) {
                    break;
                }
            }

            assert!(landed_on.is_some(), "{name} never reached the floor");
            assert!(compared >= 30, "{name}: only {compared} ticks compared");
            assert!(
                fastest_fall < -1.0,
                "{name} never fell fast, vy={fastest_fall}"
            );
        }
    }

    #[test]
    fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
        let tolerance = 0.5f32.to_radians();
        for degrees in [10.0f32, 15.0, 20.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
            let shape = cylinder();
            let LooseShape::Cylinder {
                half_height,
                radius,
            } = shape
            else {
                unreachable!("cylinder() builds a cylinder")
            };
            let rotation = Quat::from_rotation_z(degrees.to_radians());
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, extent_below_centre(shape, rotation) + 0.0005, 0.0),
                rotation,
                ..LooseSpawn::new(shape, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            let along = (state.rotation * Vec3::Y).y.abs();
            let (resting, expected_y) = if along >= tolerance.cos() {
                ("standing", half_height)
            } else if along <= tolerance.sin() {
                ("lying", radius)
            } else {
                panic!("{degrees} degrees: froze tilted, axis.y={along}, {state:?}");
            };
            assert!(
                (state.position.y - expected_y).abs() <= 0.001,
                "{degrees} degrees: {resting} at y={}, expected {expected_y}",
                state.position.y
            );
            assert!(state.asleep, "{degrees} degrees: not asleep, {state:?}");
        }
    }

    #[test]
    fn a_shape_just_above_the_floor_is_not_braked() {
        let spawn = rolling_spawn(capsule(), CAPSULE_RADIUS + 0.019, 2.0);
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 1);
        assert!(
            has_predicted_contact(&braked),
            "the capsule is within the prediction distance but not touching"
        );
        run(&mut braked, 1);
        run(&mut free, 2);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert_eq!(bits(&a), bits(&b), "the brake acted on a hovering capsule");
        assert!(
            bottom(capsule(), &a) > 0.0,
            "the capsule is still in the air, {a:?}"
        );
        assert!(horizontal_speed(&a) >= 1.99, "still rolling, {a:?}");
    }

    #[test]
    fn the_brake_spares_overlapping_bodies() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let spawn_at = |z: f32| LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, z),
            rotation: lying(),
            ..LooseSpawn::new(capsule(), 0.2)
        };
        let gap = 2.0 * CAPSULE_RADIUS - 0.01;
        let ids = [
            world.spawn_loose(&spawn_at(-gap / 2.0)),
            world.spawn_loose(&spawn_at(gap / 2.0)),
        ];

        run(&mut world, 300);

        let overlap = deepest_pair_overlap(&world);
        assert!(
            overlap <= 0.005,
            "the capsules still overlap by {overlap} m"
        );
        for id in ids {
            let state = read(&world, id);
            assert!(state.asleep, "not asleep, {state:?}");
        }
    }

    #[test]
    fn a_rolling_capsule_in_zero_gravity_is_not_braked() {
        let spawn = rolling_spawn(capsule(), CAPSULE_RADIUS, 2.0);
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
            a.position.is_finite()
                && a.rotation.is_finite()
                && a.linear_velocity.is_finite()
                && a.angular_velocity.is_finite(),
            "the state stays finite, {a:?}"
        );
        assert_eq!(bits(&a), bits(&b), "the brake acted without gravity");
        assert!(horizontal_speed(&a) >= 1.9, "still rolling, {a:?}");
    }

    #[test]
    fn the_rest_slope_follows_the_gravity_input() {
        let rows = [(4.9, true), (5.5, false)];

        for (degrees, rests) in rows {
            let mut world = slope_world(degrees);
            world.set_gravity(9.0);
            let start = lying_on_slope(capsule(), degrees);
            let id = world.spawn_loose(&start);

            run(&mut world, 300);

            let state = read(&world, id);
            let moved = (state.position - start.position).length();
            if rests {
                assert!(moved < 0.02, "{degrees} degrees: moved {moved} m");
                assert!(state.asleep, "{degrees} degrees: not asleep, {state:?}");
            } else {
                assert!(moved > 1.0, "{degrees} degrees: moved only {moved} m");
            }
        }
    }

    #[test]
    fn a_capsule_rolling_on_a_box_stops_on_top_of_it() {
        const HALF: Vec3 = Vec3::new(0.5, 0.1, 0.5);
        let mut world = world_with_floor(&floor_mesh(0.0));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, HALF.y, 0.0),
            ..LooseSpawn::new(cuboid(HALF), 5.0)
        });
        let id = world.spawn_loose(&rolling_spawn(
            capsule(),
            2.0 * HALF.y + CAPSULE_RADIUS,
            0.3,
        ));

        run(&mut world, 300);

        let state = read(&world, id);
        assert!(state.asleep, "the capsule is asleep, {state:?}");
        assert!(
            state.position.x.abs() <= HALF.x && state.position.z.abs() <= HALF.z,
            "the capsule is still over the box, {state:?}"
        );
        assert!(
            (state.position.y - (2.0 * HALF.y + CAPSULE_RADIUS)).abs() <= 0.001,
            "the capsule rests on the box top, {state:?}"
        );
    }

    #[test]
    fn an_upright_capsule_spins_down_without_going_non_finite() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS, 0.0),
            angular_velocity: Vec3::new(0.0, 6.0, 0.0),
            ..LooseSpawn::new(capsule(), 0.2)
        });
        let mut previous = 6.0;

        for tick in 1..=30 {
            world.step(DT);
            let state = read(&world, id);
            assert!(
                state.position.is_finite()
                    && state.rotation.is_finite()
                    && state.linear_velocity.is_finite()
                    && state.angular_velocity.is_finite(),
                "tick {tick}: state is not finite, {state:?}"
            );
            let spin = (state.rotation * Vec3::Y).dot(state.angular_velocity);
            assert!(
                spin <= previous + 1e-4,
                "tick {tick}: spin rose from {previous} to {spin}"
            );
            previous = spin;
        }

        assert!(previous <= 1.0, "the braked spin is down to {previous}");
    }

    #[test]
    fn a_capsule_sliding_along_its_axis_is_not_braked() {
        let spawn = LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
            rotation: lying(),
            linear_velocity: Vec3::X,
            ..LooseSpawn::new(capsule(), 0.2)
        };
        let mut braked = world_with_floor(&floor_mesh(0.0));
        let mut free = world_with_floor(&floor_mesh(0.0));
        free.set_rest_slope(0.0);
        let braked_id = braked.spawn_loose(&spawn);
        let free_id = free.spawn_loose(&spawn);

        run(&mut braked, 30);
        run(&mut free, 30);

        let (a, b) = (read(&braked, braked_id), read(&free, free_id));
        assert!(
            (a.linear_velocity.x - b.linear_velocity.x).abs() <= 1e-3,
            "braked {}, free {}",
            a.linear_velocity.x,
            b.linear_velocity.x
        );
    }

    #[test]
    fn turning_the_brake_off_mid_roll_stops_the_braking_at_once() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_spawn(capsule(), CAPSULE_RADIUS, 2.0));
        run(&mut world, 30);
        let braked_drop = DEFAULT_REST_SLOPE.tan() * world.gravity() * DT;
        let mut previous = horizontal_speed(&read(&world, id));
        world.set_rest_slope(0.0);

        for tick in 1..=30 {
            world.step(DT);
            let speed = horizontal_speed(&read(&world, id));
            assert!(
                previous - speed < 0.5 * braked_drop,
                "tick {tick}: speed fell from {previous} to {speed}"
            );
            previous = speed;
        }
    }

    #[test]
    fn the_brake_never_wakes_a_sleeping_capsule() {
        let mut world = world_with_floor(&floor_mesh(0.0));
        let sleeper = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
            rotation: lying(),
            ..LooseSpawn::new(capsule(), 0.2)
        });
        run(&mut world, 120);
        let before = read(&world, sleeper);
        assert!(before.asleep, "the capsule is asleep before the other one");
        let roller = world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, CAPSULE_RADIUS, 0.5),
            ..rolling_spawn(capsule(), CAPSULE_RADIUS, 2.0)
        });

        run(&mut world, 60);

        let after = read(&world, sleeper);
        assert!(after.asleep, "the brake woke the sleeper, {after:?}");
        assert_eq!(bits(&before), bits(&after), "the sleeper moved");
        let rolled = read(&world, roller);
        assert!(
            horizontal_speed(&rolled) < 1.5,
            "the other capsule was braked, {rolled:?}"
        );
    }

    #[test]
    fn raising_the_rest_slope_holds_a_capsule_on_a_steeper_slope() {
        let outcome = |rest_degrees: f32| {
            let mut world = slope_world(6.0);
            world.set_rest_slope(rest_degrees.to_radians());
            let start = lying_on_slope(capsule(), 6.0);
            let id = world.spawn_loose(&start);
            run(&mut world, 300);
            let state = read(&world, id);
            ((state.position - start.position).length(), state.asleep)
        };

        let (held_moved, held_asleep) = outcome(7.0);
        let (rolled_moved, _) = outcome(5.0);

        assert!(held_moved < 0.02, "at 7 degrees it moved {held_moved} m");
        assert!(held_asleep, "at 7 degrees it sleeps");
        assert!(rolled_moved > 1.0, "at 5 degrees it moved {rolled_moved} m");
    }

    #[test]
    fn a_capsule_spawned_before_the_box_it_lands_on_stops_on_top_of_it() {
        const HALF: Vec3 = Vec3::new(0.5, 0.1, 0.5);
        let top = 2.0 * HALF.y + CAPSULE_RADIUS;
        let mut world = world_with_floor(&floor_mesh(0.0));
        let id = world.spawn_loose(&rolling_spawn(capsule(), top + 0.3, 0.3));
        world.spawn_loose(&LooseSpawn {
            position: Vec3::new(0.0, HALF.y, 0.0),
            ..LooseSpawn::new(cuboid(HALF), 5.0)
        });

        run(&mut world, 300);

        let loose_pairs: Vec<_> = world
            .narrow_phase
            .contact_pairs()
            .filter(|pair| {
                [pair.collider1, pair.collider2]
                    .iter()
                    .all(|handle| world.collider_set[*handle].parent().is_some())
            })
            .collect();
        assert!(!loose_pairs.is_empty(), "the capsule touches the box");
        assert!(
            loose_pairs
                .iter()
                .all(|pair| world.collider_set[pair.collider1]
                    .shape()
                    .as_capsule()
                    .is_some()),
            "the capsule is the first collider of its contact with the box"
        );
        let state = read(&world, id);
        assert!(state.asleep, "the capsule is asleep, {state:?}");
        assert!(
            state.position.x.abs() <= HALF.x && state.position.z.abs() <= HALF.z,
            "the capsule is still over the box, {state:?}"
        );
        assert!(
            (state.position.y - top).abs() <= 0.001,
            "the capsule rests on the box top, {state:?}"
        );
    }

    /// Twenty objects of all shapes dropped over a 1 m square, in a seeded random order of pose.
    fn pile_spawns(seed: u64) -> Vec<LooseSpawn> {
        let shapes = all_shapes();
        let mut rng = Lcg(seed);
        (0..20)
            .map(|index| LooseSpawn {
                position: Vec3::new(rng.signed(0.5), 0.3 + 0.3 * index as f32, rng.signed(0.5)),
                rotation: rng.rotation(),
                linear_velocity: rng.vec(1.0).with_y(0.0),
                angular_velocity: rng.vec(5.0),
                ..LooseSpawn::new(shapes[index % shapes.len()].1, 0.2)
            })
            .collect()
    }

    #[test]
    fn a_pile_of_every_shape_settles() {
        for seed in [1, 2, 3, 4] {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let spawns = pile_spawns(seed);
            let ids: Vec<_> = spawns.iter().map(|s| world.spawn_loose(s)).collect();

            run(&mut world, 600);

            for (index, (id, spawn)) in ids.iter().zip(&spawns).enumerate() {
                let state = read(&world, *id);
                let low = bottom(spawn.shape, &state);
                assert!(
                    state.asleep,
                    "seed {seed} object {index} ({:?}): not asleep, {state:?}",
                    spawn.shape
                );
                assert!(
                    low >= -0.001,
                    "seed {seed} object {index} ({:?}): {low} m into the floor",
                    spawn.shape
                );
            }
            let overlap = deepest_pair_overlap(&world);
            assert!(
                overlap <= 0.005,
                "seed {seed}: worst overlap between objects is {overlap} m"
            );
        }
    }

    #[test]
    fn the_same_pile_twice_ends_bit_equal() {
        let spawns = pile_spawns(7);
        let mut first = world_with_floor(&floor_mesh(0.0));
        let mut second = world_with_floor(&floor_mesh(0.0));
        let first_ids: Vec<_> = spawns.iter().map(|s| first.spawn_loose(s)).collect();
        let second_ids: Vec<_> = spawns.iter().map(|s| second.spawn_loose(s)).collect();

        for tick in 1..=300 {
            first.step(DT);
            second.step(DT);
            for (index, (a, b)) in first_ids.iter().zip(&second_ids).enumerate() {
                let (a, b) = (read(&first, *a), read(&second, *b));
                assert_eq!(
                    bits(&a),
                    bits(&b),
                    "tick {tick} object {index}: bits differ"
                );
                assert_eq!(a.asleep, b.asleep, "tick {tick} object {index}: asleep");
            }
        }

        let lowest = first_ids
            .iter()
            .map(|id| read(&first, *id).position.y)
            .fold(f32::MAX, f32::min);
        assert!(
            lowest < 0.5,
            "the pile fell to the floor, lowest y={lowest}"
        );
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

    /// Spawning `shape` with every field set reads back as given, with the stated mass.
    fn assert_spawn_reads_back(shape: LooseShape) {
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
            .map(|(_, body)| body.mass())
            .expect("the spawn made a body");
        assert!(
            (mass - 3.5).abs() <= 1e-4,
            "{shape:?}: the body weighs the stated mass, mass={mass}"
        );
    }
}
