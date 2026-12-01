use super::PhysicsWorld;
use glam::{Quat, Vec3};
use rapier3d::prelude::{
    ColliderBuilder, ColliderHandle, Pose, RigidBody, RigidBodyBuilder, RigidBodyHandle,
};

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

    /// The radius a shape rolls on, `None` for a box.
    fn roll_radius(self) -> Option<f32> {
        match self {
            Self::Box { .. } => None,
            Self::Capsule { radius, .. } | Self::Cylinder { radius, .. } => Some(radius),
        }
    }
}

/// A loose object's engine-side record.
pub(super) struct Loose {
    pub(super) body: RigidBodyHandle,
    pub(super) roll_radius: Option<f32>,
}

/// The rest slope of a world that never calls [`PhysicsWorld::set_rest_slope`]: 5 degrees.
pub(super) const DEFAULT_REST_SLOPE: f32 = 5.0 * std::f32::consts::PI / 180.0;

/// How deep, m, a contact may go before the brake leaves its body alone so the solver can push
/// the overlap apart.
const DEEP_CONTACT: f32 = 0.005;

/// What a body's contacts from the last step say about braking it.
#[derive(Default)]
struct GroundContact {
    /// Some contact point is at or inside the surface, on a normal within the rest slope of up.
    on_flat_ground: bool,
    /// Some contact point is deeper than [`DEEP_CONTACT`].
    being_separated: bool,
}

/// The spin and linear velocity of `body` after one tick of braking: spin about its axis cut by
/// `strength / radius` and travel along `axis x up` cut by `strength`, each to zero at most.
fn rolling_cut(body: &RigidBody, up: Vec3, strength: f32, radius: f32) -> (Vec3, Vec3) {
    let axis = body.rotation() * Vec3::Y;
    let spin = body.angvel();
    let velocity = body.linvel();
    let spin_about_axis = spin.dot(axis);
    let spin_cut = spin_about_axis.signum() * spin_about_axis.abs().min(strength / radius);
    let new_velocity = match axis.cross(up).try_normalize() {
        Some(across) => {
            let along = velocity.dot(across);
            velocity - across * (along.signum() * along.abs().min(strength))
        }
        None => velocity,
    };
    (spin - axis * spin_cut, new_velocity)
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
                "half height and radius must be positive and finite, got {half_height} and {radius}"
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
    /// The object advances inside [`PhysicsWorld::step`] under the world's gravity. A capsule
    /// or cylinder lying on ground within the rest slope of level is braked to a stop; see
    /// [`PhysicsWorld::set_rest_slope`].
    ///
    /// Characters do not ignore loose objects: a loose box blocks a character or is stepped
    /// onto like geometry, and any overlap shoves the box because the solver treats the
    /// character as infinitely heavy. Rays skip loose boxes because their colliders carry no
    /// tag.
    ///
    /// # Panics
    /// If the spawn would poison the simulation: a mass, half extent, half height or radius that
    /// is not positive and finite, a friction, restitution or damping that is negative or not
    /// finite, a position or velocity that is not finite, or a rotation that is not finite or
    /// whose squared length is more than 2e-4 from 1 (glam's `Quat::is_normalized`).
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

    /// Steepest ground, radians from level against gravity, on which loose objects are
    /// braked to rest. 0 turns the brake off. Default 5 degrees.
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

    /// The rest slope in radians; see [`PhysicsWorld::set_rest_slope`].
    pub fn rest_slope(&self) -> f32 {
        self.rest_slope
    }

    /// Slows every awake rolling loose object that touches near-flat ground, on velocities only.
    ///
    /// "Near flat" is a contact point at or inside the surface whose normal is within the rest
    /// slope of up (against gravity). The brake cuts spin about the shape's axis by
    /// `a * dt / r` and travel across the axis and up by `a * dt`, with `a = g * tan(rest slope)`,
    /// the pull that holds a sliding object on that slope. Tipping, vertical motion and boxes
    /// are left alone, as is any body with a contact deeper than [`DEEP_CONTACT`]: braking
    /// would zero the velocity the solver uses to push overlapping bodies apart and freeze the
    /// overlap.
    pub(super) fn brake_rolling(&mut self, dt: f32) {
        let pull = self.gravity.length();
        if self.rest_slope <= 0.0 || pull <= 0.0 {
            return;
        }
        let up = -self.gravity / pull;
        let flat_dot = self.rest_slope.cos();
        let strength = pull * self.rest_slope.tan() * dt;

        for loose in self.loose.values() {
            let Some(radius) = loose.roll_radius else {
                continue;
            };
            let body = &self.rigid_body_set[loose.body];
            if body.is_sleeping() {
                continue;
            }
            let contact = self.ground_contact(body.colliders()[0], up, flat_dot);
            if !contact.on_flat_ground || contact.being_separated {
                continue;
            }

            let (spin, velocity) = rolling_cut(body, up, strength, radius);
            let body = &mut self.rigid_body_set[loose.body];
            body.set_angvel(spin, false);
            body.set_linvel(velocity, false);
        }
    }

    /// Classifies the contacts `collider` made in the last step: whether it rests on ground
    /// whose normal is within `acos(flat_dot)` of `up`, and whether any contact is deep enough
    /// that the solver is still pushing it out of an overlap.
    fn ground_contact(&self, collider: ColliderHandle, up: Vec3, flat_dot: f32) -> GroundContact {
        let mut contact = GroundContact::default();
        for pair in self.narrow_phase.contact_pairs_with(collider) {
            let into_body_sign = if pair.collider1 == collider {
                -1.0
            } else {
                1.0
            };
            for manifold in pair.manifolds() {
                let into_body = manifold.data.normal * into_body_sign;
                for point in &manifold.points {
                    if point.dist > 0.0 {
                        continue;
                    }
                    contact.being_separated |= point.dist < -DEEP_CONTACT;
                    contact.on_flat_ground |= into_body.dot(up) >= flat_dot;
                }
            }
        }
        contact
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
    use crate::world::RayQuery;
    use crate::world::test_support::{TEST_TAG, floor_mesh, slab_mesh};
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
                half_height: 0.15,
                radius: 0.06,
            },
            LooseShape::Cylinder {
                half_height: 0.12,
                radius: 0.07,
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
            let body = &world.rigid_body_set[world.loose[&id].body];
            assert!(
                (body.mass() - 3.5).abs() <= 1e-4,
                "{shape:?}: the body weighs the stated mass, mass={}",
                body.mass()
            );
            let collider = &world.collider_set[body.colliders()[0]];
            assert!(
                (collider.friction() - 0.3).abs() <= 1e-6
                    && (collider.restitution() - 0.2).abs() <= 1e-6,
                "{shape:?}: the collider carries the stated material"
            );
            match shape {
                LooseShape::Box { half_extents } => {
                    let cuboid = collider.shape().as_cuboid().expect("a cuboid collider");
                    assert!(
                        cuboid.half_extents.abs_diff_eq(half_extents, 1e-6),
                        "half extents {:?}",
                        cuboid.half_extents
                    );
                }
                LooseShape::Capsule {
                    half_height,
                    radius,
                } => {
                    let capsule = collider.shape().as_capsule().expect("a capsule collider");
                    assert!(
                        capsule
                            .segment
                            .a
                            .abs_diff_eq(Vec3::new(0.0, -half_height, 0.0), 1e-6),
                        "the capsule's axis is local Y, segment {:?}",
                        capsule.segment
                    );
                    assert!(
                        capsule
                            .segment
                            .b
                            .abs_diff_eq(Vec3::new(0.0, half_height, 0.0), 1e-6),
                        "the capsule's axis is local Y, segment {:?}",
                        capsule.segment
                    );
                    assert!((capsule.radius - radius).abs() <= 1e-6);
                }
                LooseShape::Cylinder {
                    half_height,
                    radius,
                } => {
                    let cylinder = collider.shape().as_cylinder().expect("a cylinder collider");
                    assert!((cylinder.half_height - half_height).abs() <= 1e-6);
                    assert!((cylinder.radius - radius).abs() <= 1e-6);
                }
            }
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

    mod rolling {
        use super::*;
        use crate::world::test_support::slope_mesh;
        use rapier3d::prelude::ColliderHandle;
        use std::f32::consts::{FRAC_PI_2, TAU};

        const CAPSULE: LooseShape = LooseShape::Capsule {
            half_height: 0.1,
            radius: 0.04,
        };
        const CYLINDER: LooseShape = LooseShape::Cylinder {
            half_height: 0.08,
            radius: 0.05,
        };
        const CAPSULE_RADIUS: f32 = 0.04;
        const CYLINDER_HALF_HEIGHT: f32 = 0.08;
        const CYLINDER_RADIUS: f32 = 0.05;

        /// Local Y (the shape's axis) laid along world X, so the shape rolls along z.
        fn lying() -> Quat {
            Quat::from_rotation_z(FRAC_PI_2)
        }

        /// A small deterministic generator, so the seeded scenarios replay exactly.
        struct Rng(u64);

        impl Rng {
            fn new(seed: u64) -> Self {
                Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
            }

            /// Uniform in `[0, 1)`.
            fn unit(&mut self) -> f32 {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                ((self.0 >> 40) as u32) as f32 / 16_777_216.0
            }

            fn between(&mut self, low: f32, high: f32) -> f32 {
                low + (high - low) * self.unit()
            }
        }

        fn collider_of(world: &PhysicsWorld, id: LooseId) -> ColliderHandle {
            world.rigid_body_set[world.loose[&id].body].colliders()[0]
        }

        /// Height of the lowest point of the object's bounding box.
        fn bottom(world: &PhysicsWorld, id: LooseId) -> f32 {
            world.collider_set[collider_of(world, id)]
                .compute_aabb()
                .mins
                .y
        }

        /// How deep the two objects overlap at their current poses, by a geometric query rather
        /// than the narrow phase (whose manifolds go stale once a pair sleeps); 0 if they only
        /// touch or are apart.
        fn penetration(world: &PhysicsWorld, a: LooseId, b: LooseId) -> f32 {
            let (first, second) = (
                &world.collider_set[collider_of(world, a)],
                &world.collider_set[collider_of(world, b)],
            );
            let contact = rapier3d::parry::query::contact(
                first.position(),
                first.shape(),
                second.position(),
                second.shape(),
                0.0,
            )
            .expect("box, capsule and cylinder pairs are supported");
            contact.map_or(0.0, |contact| (-contact.dist).max(0.0))
        }

        fn horizontal_speed(state: &LooseState) -> f32 {
            Vec3::new(state.linear_velocity.x, 0.0, state.linear_velocity.z).length()
        }

        fn horizontal_distance(from: Vec3, to: Vec3) -> f32 {
            Vec3::new(to.x - from.x, 0.0, to.z - from.z).length()
        }

        /// A capsule lying across the flat floor of `world`, rolling along +z at `speed`.
        fn spawn_rolling_capsule(world: &mut PhysicsWorld, height: f32, speed: f32) -> LooseId {
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, height, 0.0),
                rotation: lying(),
                linear_velocity: Vec3::new(0.0, 0.0, speed),
                angular_velocity: Vec3::new(speed / CAPSULE_RADIUS, 0.0, 0.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            })
        }

        /// A world whose only ground is a plane rising `degrees` toward +z, with `shape`
        /// (rolling radius `radius`) lying across it with its axis along x, at rest on the
        /// surface above the origin.
        fn lying_on_slope(
            shape: LooseShape,
            radius: f32,
            degrees: f32,
        ) -> (PhysicsWorld, LooseId, Vec3) {
            let angle = degrees.to_radians();
            let mut world = PhysicsWorld::new();
            let mesh = slope_mesh(-10.0, 0.0, 10.0, 20.0 * angle.tan());
            world.set_world_mesh(WorldMeshId(0), &mesh, TEST_TAG);
            let surface = Vec3::new(0.0, 10.0 * angle.tan(), 0.0);
            let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
            let start = surface + normal * radius;
            let id = world.spawn_loose(&LooseSpawn {
                position: start,
                rotation: lying(),
                ..LooseSpawn::new(shape, 0.2)
            });
            (world, id, start)
        }

        /// Runs 5 s and asserts the object moved under 2 cm from `start` and sleeps.
        fn assert_rests_in_place(world: &mut PhysicsWorld, id: LooseId, start: Vec3, what: &str) {
            run(world, 300);

            let state = read(world, id);
            let moved = horizontal_distance(start, state.position);
            assert!(moved < 0.02, "{what} moved {moved} m");
            assert!(state.asleep, "{what} is awake");
        }

        /// Runs `ticks` and asserts the object rolled more than 1 m from `start`.
        fn assert_rolls_away(
            world: &mut PhysicsWorld,
            id: LooseId,
            start: Vec3,
            ticks: u32,
            what: &str,
        ) {
            run(world, ticks);

            let rolled = horizontal_distance(start, read(world, id).position);
            assert!(rolled > 1.0, "{what} rolled only {rolled} m");
        }

        #[test]
        fn the_default_rest_slope_is_five_degrees() {
            let world = PhysicsWorld::new();

            let slope = world.rest_slope();

            assert!((slope - 5.0f32.to_radians()).abs() <= 1e-6, "slope={slope}");
        }

        #[test]
        fn each_shape_comes_to_rest_asleep() {
            let shapes = [
                ("box", cuboid(FLAT_BOX)),
                ("capsule", CAPSULE),
                ("cylinder", CYLINDER),
            ];

            for (name, shape) in shapes {
                for seed in 0..8u64 {
                    let mut rng = Rng::new(seed);
                    let mut world = world_with_floor(&floor_mesh(0.0));
                    let id = world.spawn_loose(&LooseSpawn {
                        position: Vec3::new(0.0, 1.0, 0.0),
                        linear_velocity: Vec3::new(
                            rng.between(-3.0, 3.0),
                            0.0,
                            rng.between(-3.0, 3.0),
                        ),
                        angular_velocity: Vec3::new(
                            rng.between(-15.0, 15.0),
                            rng.between(-15.0, 15.0),
                            rng.between(-15.0, 15.0),
                        ),
                        ..LooseSpawn::new(shape, 0.2)
                    });

                    run(&mut world, 300);

                    assert!(
                        read(&world, id).asleep,
                        "{name} seed {seed}: still awake after 5 s"
                    );
                    let low = bottom(&world, id);
                    assert!(
                        low.abs() <= 0.001,
                        "{name} seed {seed}: bottom {low} m is not on the floor"
                    );
                }
            }
        }

        #[test]
        fn a_rolling_capsule_slows_every_tick_and_stops() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = spawn_rolling_capsule(&mut world, CAPSULE_RADIUS, 2.0);
            let mut previous = horizontal_speed(&read(&world, id));

            for tick in 1..=300 {
                world.step(DT);
                let speed = horizontal_speed(&read(&world, id));
                assert!(
                    speed <= previous + 1e-4,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
                previous = speed;
            }

            let state = read(&world, id);
            let travelled = horizontal_distance(Vec3::new(0.0, 0.0, 0.0), state.position);
            assert!(state.asleep, "the capsule is still awake, {state:?}");
            assert!(travelled <= 1.5, "rolled {travelled} m before resting");
            assert!(
                travelled >= 0.5,
                "rolled only {travelled} m: the brake is far too hard"
            );
        }

        #[test]
        fn shapes_at_or_below_the_default_rest_slope_stay_put() {
            let rows = [
                (CAPSULE, CAPSULE_RADIUS, 2.0),
                (CAPSULE, CAPSULE_RADIUS, 4.9),
                (CYLINDER, CYLINDER_RADIUS, 4.9),
            ];

            for (shape, radius, degrees) in rows {
                let (mut world, id, start) = lying_on_slope(shape, radius, degrees);

                assert_rests_in_place(
                    &mut world,
                    id,
                    start,
                    &format!("{shape:?} on {degrees} degrees"),
                );
            }
        }

        #[test]
        fn shapes_above_the_default_rest_slope_roll_down() {
            let rows = [
                (CAPSULE, CAPSULE_RADIUS, 5.5),
                (CYLINDER, CYLINDER_RADIUS, 10.0),
            ];

            for (shape, radius, degrees) in rows {
                let (mut world, id, start) = lying_on_slope(shape, radius, degrees);

                assert_rolls_away(
                    &mut world,
                    id,
                    start,
                    270,
                    &format!("{shape:?} on {degrees} degrees"),
                );
            }
        }

        #[test]
        fn a_10_degree_rest_slope_holds_a_capsule_on_8_degrees() {
            let (mut world, id, start) = lying_on_slope(CAPSULE, CAPSULE_RADIUS, 8.0);
            world.set_rest_slope(10.0f32.to_radians());

            assert_rests_in_place(&mut world, id, start, "the capsule on 8 degrees");
        }

        #[test]
        fn a_zero_rest_slope_lets_a_rolling_capsule_keep_rolling() {
            let mut flat = world_with_floor(&floor_mesh(0.0));
            flat.set_rest_slope(0.0);
            let id = spawn_rolling_capsule(&mut flat, CAPSULE_RADIUS, 2.0);

            run(&mut flat, 120);

            let state = read(&flat, id);
            // Measured with the brake off: 1.75 m/s and 3.50 m after 120 ticks, awake. The
            // first ticks cost the capsule 0.25 m/s as the contact settles.
            assert!(
                horizontal_speed(&state) > 1.5,
                "the capsule slowed with the brake off, {state:?}"
            );
            assert!(
                state.position.z > 3.0,
                "the capsule stopped short with the brake off, {state:?}"
            );
            assert!(!state.asleep, "the capsule fell asleep with the brake off");
        }

        fn rest_slope_is_rejected(slope: f32) -> bool {
            let mut world = PhysicsWorld::new();
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                world.set_rest_slope(slope);
            }))
            .is_err()
        }

        #[test]
        fn set_rest_slope_rejects_out_of_range() {
            let rows = [
                ("NaN", f32::NAN),
                ("+inf", f32::INFINITY),
                ("-inf", f32::NEG_INFINITY),
                ("negative", -0.1),
                ("tiny negative", -f32::MIN_POSITIVE),
                ("pi/2", FRAC_PI_2),
                ("above pi/2", 2.0),
                ("huge", f32::MAX),
            ];

            for (name, slope) in rows {
                assert!(rest_slope_is_rejected(slope), "{name} was accepted");
            }
        }

        #[test]
        fn set_rest_slope_accepts_zero_and_just_below_a_right_angle() {
            let mut world = PhysicsWorld::new();
            let below = FRAC_PI_2 - 0.001;

            world.set_rest_slope(0.0);
            let zero = world.rest_slope();
            world.set_rest_slope(below);

            assert_eq!(zero, 0.0);
            assert_eq!(world.rest_slope(), below);
        }

        /// Drops `shape` (axis horizontal, rolling sideways at 1 m/s, restitution 0.5) for 60
        /// ticks, through the first touch and bounce, with the default rest slope and with the
        /// brake off. Returns each tick's vertical velocity in both worlds and the height of the
        /// brake-off object's lowest point.
        fn vertical_velocities_through_a_bounce(
            shape: LooseShape,
            roll_radius: Option<f32>,
        ) -> Vec<(f32, f32, f32)> {
            let spawn = LooseSpawn {
                position: Vec3::new(0.0, 0.3, 0.0),
                rotation: lying(),
                restitution: 0.5,
                linear_velocity: Vec3::new(0.0, 0.0, 1.0),
                angular_velocity: Vec3::new(roll_radius.map_or(0.0, |r| 1.0 / r), 0.0, 0.0),
                ..LooseSpawn::new(shape, 0.2)
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = braked.spawn_loose(&spawn);
            let free_id = free.spawn_loose(&spawn);

            (0..60)
                .map(|_| {
                    braked.step(DT);
                    free.step(DT);
                    (
                        read(&braked, braked_id).linear_velocity.y,
                        read(&free, free_id).linear_velocity.y,
                        bottom(&free, free_id),
                    )
                })
                .collect()
        }

        #[test]
        fn the_brake_never_touches_vertical_velocity() {
            let shapes = [
                ("box", cuboid(FLAT_BOX), None),
                ("capsule", CAPSULE, Some(CAPSULE_RADIUS)),
                ("cylinder", CYLINDER, Some(CYLINDER_RADIUS)),
            ];

            for (name, shape, roll_radius) in shapes {
                let ticks = vertical_velocities_through_a_bounce(shape, roll_radius);

                let bounce = ticks
                    .iter()
                    .map(|&(_, free, _)| free)
                    .fold(f32::MIN, f32::max);
                assert!(bounce > 0.5, "{name}: no bounce happened, peak {bounce}");
                let first_contact = ticks
                    .iter()
                    .position(|&(_, _, low)| low <= 0.001)
                    .expect("the object reaches the floor");
                assert!(first_contact > 0, "{name}: it starts on the floor");
                for (tick, &(braked, free, _)) in ticks.iter().enumerate() {
                    // After the touch, braking the roll changes the solver's contact response
                    // (measured up to 0.145 m/s); the brake itself never writes vertical velocity.
                    let bit_equal = roll_radius.is_none() || tick < first_contact;
                    if bit_equal {
                        assert_eq!(
                            braked.to_bits(),
                            free.to_bits(),
                            "{name} tick {tick}: vertical velocity {braked} braked, {free} free"
                        );
                    } else {
                        assert!(
                            (braked - free).abs() <= 0.2,
                            "{name} tick {tick}: vertical velocity {braked} braked, {free} free"
                        );
                    }
                }
            }
        }

        #[test]
        fn a_tilted_cylinder_tips_over_instead_of_freezing_on_its_rim() {
            for degrees in [10.0f32, 15.0, 20.0, 27.0, 30.0, 35.0, 40.0, 45.0] {
                let tilt = degrees.to_radians();
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(
                        0.0,
                        CYLINDER_HALF_HEIGHT * tilt.cos() + CYLINDER_RADIUS * tilt.sin() + 0.0005,
                        0.0,
                    ),
                    rotation: Quat::from_rotation_z(tilt),
                    ..LooseSpawn::new(CYLINDER, 0.2)
                });

                run(&mut world, 300);

                let state = read(&world, id);
                let axis = state.rotation * Vec3::Y;
                let from_vertical =
                    angle_from_vertical_degrees(axis).min(angle_from_vertical_degrees(-axis));
                let standing = from_vertical <= 0.5;
                let lying_flat = axis.y.abs() <= 0.5f32.to_radians().sin();
                assert!(
                    standing || lying_flat,
                    "{degrees} degrees: froze at {from_vertical} degrees from vertical"
                );
                let rest_height = if standing {
                    CYLINDER_HALF_HEIGHT
                } else {
                    CYLINDER_RADIUS
                };
                assert!(
                    (state.position.y - rest_height).abs() <= 0.001,
                    "{degrees} degrees: centre at {} not {rest_height}",
                    state.position.y
                );
                assert!(state.asleep, "{degrees} degrees: still awake");
            }
        }

        #[test]
        fn a_shape_just_above_the_floor_is_not_braked() {
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let height = CAPSULE_RADIUS + 0.019;
            let braked_id = spawn_rolling_capsule(&mut braked, height, 2.0);
            let free_id = spawn_rolling_capsule(&mut free, height, 2.0);

            run(&mut braked, 2);
            run(&mut free, 2);

            assert!(
                bottom(&braked, braked_id) > 0.0,
                "the capsule touched the floor, so it is no longer a near miss"
            );
            assert_eq!(
                bits(&read(&braked, braked_id)),
                bits(&read(&free, free_id)),
                "a predicted contact was braked"
            );
        }

        #[test]
        fn the_brake_strength_follows_the_gravity_input() {
            let (mut resting, rest_id, rest_start) = lying_on_slope(CAPSULE, CAPSULE_RADIUS, 4.9);
            resting.set_gravity(9.0);
            let (mut rolling, roll_id, roll_start) = lying_on_slope(CAPSULE, CAPSULE_RADIUS, 5.5);
            rolling.set_gravity(9.0);

            assert_rests_in_place(
                &mut resting,
                rest_id,
                rest_start,
                "the capsule on 4.9 degrees at gravity 9",
            );
            assert_rolls_away(
                &mut rolling,
                roll_id,
                roll_start,
                270,
                "the capsule on 5.5 degrees at gravity 9",
            );
        }

        #[test]
        fn zero_gravity_means_no_brake_and_no_blow_up() {
            let spawn = |world: &mut PhysicsWorld| {
                world.set_gravity(0.0);
                world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, CAPSULE_RADIUS - 0.001, 0.0),
                    rotation: lying(),
                    linear_velocity: Vec3::new(0.0, 0.0, 2.0),
                    angular_velocity: Vec3::new(2.0 / CAPSULE_RADIUS, 0.0, 0.0),
                    ..LooseSpawn::new(CAPSULE, 0.2)
                })
            };
            let mut braked = world_with_floor(&floor_mesh(0.0));
            let mut free = world_with_floor(&floor_mesh(0.0));
            free.set_rest_slope(0.0);
            let braked_id = spawn(&mut braked);
            let free_id = spawn(&mut free);

            for tick in 1..=30 {
                braked.step(DT);
                free.step(DT);
                let (a, b) = (read(&braked, braked_id), read(&free, free_id));
                assert!(
                    a.position.is_finite() && a.linear_velocity.is_finite(),
                    "tick {tick}: {a:?}"
                );
                assert_eq!(bits(&a), bits(&b), "tick {tick}: the brake acted");
            }
        }

        #[test]
        fn a_capsule_rolling_across_a_loose_box_top_comes_to_rest() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let slab = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.05, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(0.5, 0.05, 0.5)), 5.0)
            });
            let capsule = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS, -0.2),
                rotation: lying(),
                linear_velocity: Vec3::new(0.0, 0.0, 1.0),
                angular_velocity: Vec3::new(1.0 / CAPSULE_RADIUS, 0.0, 0.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, capsule);
            assert!(state.asleep, "the capsule is awake on the box, {state:?}");
            assert!(
                state.position.z < 0.5 && state.position.y > 0.1,
                "the capsule left the box top, {state:?}"
            );
            assert!(read(&world, slab).asleep, "the box is awake");
        }

        #[test]
        fn the_brake_spares_overlapping_bodies() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let offset = CAPSULE_RADIUS - 0.005;
            let [left, right] = [-offset, offset].map(|z| {
                world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(0.0, CAPSULE_RADIUS, z),
                    rotation: lying(),
                    ..LooseSpawn::new(CAPSULE, 0.2)
                })
            });

            run(&mut world, 300);

            let depth = penetration(&world, left, right);
            assert!(depth <= 0.005, "the capsules ended {depth} m deep");
            assert!(read(&world, left).asleep, "the left capsule is awake");
            assert!(read(&world, right).asleep, "the right capsule is awake");
            let gap = (read(&world, right).position - read(&world, left).position).length();
            assert!(
                gap >= 2.0 * CAPSULE_RADIUS - 0.005,
                "the centres are only {gap} m apart"
            );
        }

        /// Twenty objects of all three shapes dropped from staggered heights over a 1 m square.
        fn pile_spawns(seed: u64) -> Vec<LooseSpawn> {
            let mut rng = Rng::new(seed);
            let mut spawns = Vec::new();
            for i in 0..20u32 {
                let shape = match i % 3 {
                    0 => cuboid(Vec3::new(
                        rng.between(0.03, 0.08),
                        rng.between(0.03, 0.08),
                        rng.between(0.03, 0.08),
                    )),
                    1 => LooseShape::Capsule {
                        half_height: rng.between(0.04, 0.1),
                        radius: rng.between(0.02, 0.04),
                    },
                    _ => LooseShape::Cylinder {
                        half_height: rng.between(0.03, 0.08),
                        radius: rng.between(0.03, 0.05),
                    },
                };
                let axis = Vec3::new(
                    rng.between(-1.0, 1.0),
                    rng.between(-1.0, 1.0),
                    rng.between(-1.0, 1.0),
                )
                .try_normalize()
                .unwrap_or(Vec3::Y);
                spawns.push(LooseSpawn {
                    position: Vec3::new(
                        rng.between(-0.5, 0.5),
                        0.3 + 0.25 * i as f32,
                        rng.between(-0.5, 0.5),
                    ),
                    rotation: Quat::from_axis_angle(axis, rng.between(0.0, TAU)),
                    ..LooseSpawn::new(shape, rng.between(0.1, 0.4))
                });
            }
            spawns
        }

        fn dropped_pile(seed: u64) -> (PhysicsWorld, Vec<LooseId>) {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let ids = pile_spawns(seed)
                .iter()
                .map(|spawn| world.spawn_loose(spawn))
                .collect();
            (world, ids)
        }

        #[test]
        fn a_pile_of_every_shape_settles() {
            for seed in [0x773, 0x777, 0x1337, 0x00C0_FFEE] {
                let (mut world, ids) = dropped_pile(seed);

                run(&mut world, 600);

                for &id in &ids {
                    assert!(
                        read(&world, id).asleep,
                        "seed {seed:#x}: {id:?} is awake after 10 s"
                    );
                    let low = bottom(&world, id);
                    assert!(
                        low >= -0.001,
                        "seed {seed:#x}: {id:?} is {} m into the floor",
                        -low
                    );
                }
                for (n, &a) in ids.iter().enumerate() {
                    for &b in &ids[n + 1..] {
                        let depth = penetration(&world, a, b);
                        assert!(
                            depth <= 0.005,
                            "seed {seed:#x}: {a:?} and {b:?} overlap by {depth} m"
                        );
                    }
                }
            }
        }

        #[test]
        fn the_same_pile_twice_ends_bit_equal() {
            let (mut first, first_ids) = dropped_pile(0x773);
            let (mut second, second_ids) = dropped_pile(0x773);

            for tick in 1..=600 {
                first.step(DT);
                second.step(DT);
                for (&a, &b) in first_ids.iter().zip(&second_ids) {
                    let (a, b) = (read(&first, a), read(&second, b));
                    assert_eq!(bits(&a), bits(&b), "tick {tick}: state bits differ");
                    assert_eq!(a.asleep, b.asleep, "tick {tick}: asleep differs");
                }
            }
            assert!(
                first_ids
                    .iter()
                    .all(|&id| read(&first, id).position.y < 3.0),
                "the pile fell"
            );
        }

        fn run_at(world: &mut PhysicsWorld, ticks: u32, dt: f32) {
            for _ in 0..ticks {
                world.step(dt);
            }
        }

        /// A capsule lying across a plane rising `angle` radians toward +z, at rest on it.
        fn capsule_on_slope_radians(angle: f32) -> (PhysicsWorld, LooseId, Vec3) {
            let mut world = PhysicsWorld::new();
            let mesh = slope_mesh(-10.0, 0.0, 10.0, 20.0 * angle.tan());
            world.set_world_mesh(WorldMeshId(0), &mesh, TEST_TAG);
            let surface = Vec3::new(0.0, 10.0 * angle.tan(), 0.0);
            let normal = Vec3::new(0.0, angle.cos(), -angle.sin());
            let start = surface + normal * CAPSULE_RADIUS;
            let id = world.spawn_loose(&LooseSpawn {
                position: start,
                rotation: lying(),
                ..LooseSpawn::new(CAPSULE, 0.2)
            });
            (world, id, start)
        }

        #[test]
        fn a_capsule_on_a_slope_of_exactly_the_rest_slope_stays_put() {
            let angle = PhysicsWorld::new().rest_slope();
            let (mut world, id, start) = capsule_on_slope_radians(angle);

            assert_rests_in_place(&mut world, id, start, "the capsule on the rest slope");
        }

        #[test]
        fn a_capsule_yawed_off_the_axes_slows_every_tick_and_stops() {
            let rotation = Quat::from_rotation_y(37.0f32.to_radians()) * lying();
            let axis = rotation * Vec3::Y;
            let direction = axis.cross(Vec3::Y).normalize();
            let velocity = direction * 2.0;
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, CAPSULE_RADIUS, 0.0),
                rotation,
                linear_velocity: velocity,
                angular_velocity: Vec3::Y.cross(velocity) / CAPSULE_RADIUS,
                ..LooseSpawn::new(CAPSULE, 0.2)
            });
            let mut previous = horizontal_speed(&read(&world, id));

            for tick in 1..=300 {
                world.step(DT);
                let speed = horizontal_speed(&read(&world, id));
                assert!(
                    speed <= previous + 1e-4,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
                previous = speed;
            }

            let state = read(&world, id);
            let travelled = horizontal_distance(Vec3::new(0.0, 0.0, 0.0), state.position);
            assert!(state.asleep, "the capsule is still awake, {state:?}");
            assert!(travelled <= 1.5, "rolled {travelled} m before resting");
            assert!(travelled >= 0.5, "rolled only {travelled} m");
        }

        #[test]
        fn the_rest_slope_rule_holds_at_120_hz() {
            let dt = 1.0 / 120.0;
            let (mut resting, rest_id, rest_start) = lying_on_slope(CAPSULE, CAPSULE_RADIUS, 4.9);
            let (mut rolling, roll_id, roll_start) = lying_on_slope(CAPSULE, CAPSULE_RADIUS, 5.5);

            run_at(&mut resting, 600, dt);
            run_at(&mut rolling, 360, dt);

            let state = read(&resting, rest_id);
            let moved = horizontal_distance(rest_start, state.position);
            assert!(moved < 0.02, "the capsule on 4.9 degrees moved {moved} m");
            assert!(state.asleep, "the capsule on 4.9 degrees is awake");
            let rolled = horizontal_distance(roll_start, read(&rolling, roll_id).position);
            assert!(rolled > 1.0, "the capsule on 5.5 degrees rolled {rolled} m");
        }

        #[test]
        fn a_rolling_capsule_stops_in_the_same_distance_at_either_tick_rate() {
            let stopping_distance = |dt: f32, ticks: u32| {
                let mut world = world_with_floor(&floor_mesh(0.0));
                let id = spawn_rolling_capsule(&mut world, CAPSULE_RADIUS, 2.0);
                run_at(&mut world, ticks, dt);
                assert!(read(&world, id).asleep, "dt {dt}: still awake");
                horizontal_distance(Vec3::ZERO, read(&world, id).position)
            };

            let at_60 = stopping_distance(1.0 / 60.0, 300);
            let at_120 = stopping_distance(1.0 / 120.0, 600);

            assert!(
                // Measured 1.054 m and 1.274 m. With the brake off the contact settle alone
                // costs 12.5% of the speed in 0.2 s at 60 Hz and 0.8% at 120 Hz, which is
                // the whole gap: 1.274 m is the v^2/2a theory for the full 2 m/s.
                (at_120 - at_60).abs() <= 0.25 * at_60,
                "stopped after {at_60} m at 60 Hz and {at_120} m at 120 Hz"
            );
        }

        #[test]
        fn switching_the_brake_on_mid_roll_slows_the_capsule_to_rest() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            world.set_rest_slope(0.0);
            let id = spawn_rolling_capsule(&mut world, CAPSULE_RADIUS, 2.0);
            run(&mut world, 30);
            assert!(
                horizontal_speed(&read(&world, id)) > 1.5,
                "the capsule rolls on with the brake off"
            );

            world.set_rest_slope(DEFAULT_REST_SLOPE);
            let mut previous = horizontal_speed(&read(&world, id));
            for tick in 1..=300 {
                world.step(DT);
                let speed = horizontal_speed(&read(&world, id));
                assert!(
                    speed <= previous + 1e-4,
                    "tick {tick}: speed rose from {previous} to {speed}"
                );
                previous = speed;
            }

            assert!(read(&world, id).asleep, "the capsule never came to rest");
        }

        #[test]
        fn despawning_a_rolling_capsule_leaves_the_other_braked() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let [doomed, kept] = [-0.5, 0.5].map(|x| {
                world.spawn_loose(&LooseSpawn {
                    position: Vec3::new(x, CAPSULE_RADIUS, 0.0),
                    rotation: lying(),
                    linear_velocity: Vec3::new(0.0, 0.0, 2.0),
                    angular_velocity: Vec3::new(2.0 / CAPSULE_RADIUS, 0.0, 0.0),
                    ..LooseSpawn::new(CAPSULE, 0.2)
                })
            });
            run(&mut world, 20);

            world.remove_loose(doomed).expect("the capsule is alive");
            run(&mut world, 120);

            let state = read(&world, kept);
            assert!(state.asleep, "the other capsule is awake, {state:?}");
            assert!(world.loose(doomed).is_none());
        }

        /// Whether `id`'s collider is the first collider of some pair that has contact points.
        fn is_first_collider_of_a_touching_pair(world: &PhysicsWorld, id: LooseId) -> bool {
            let collider = collider_of(world, id);
            world.narrow_phase.contact_pairs_with(collider).any(|pair| {
                pair.collider1 == collider && pair.manifolds().iter().any(|m| !m.points.is_empty())
            })
        }

        #[test]
        fn a_capsule_spawned_before_the_floor_is_still_braked() {
            let mut world = PhysicsWorld::new();
            let id = spawn_rolling_capsule(&mut world, CAPSULE_RADIUS, 2.0);
            world.set_world_mesh(WorldMeshId(0), &floor_mesh(0.0), TEST_TAG);
            world.step(DT);
            assert!(
                is_first_collider_of_a_touching_pair(&world, id),
                "the capsule is not collider1 of its ground pair, so this test covers nothing"
            );

            run(&mut world, 299);

            let state = read(&world, id);
            let travelled = horizontal_distance(Vec3::ZERO, state.position);
            assert!(state.asleep, "the capsule is still awake, {state:?}");
            assert!(travelled <= 1.5, "rolled {travelled} m before resting");
            assert!(travelled >= 0.5, "rolled only {travelled} m");
        }

        #[test]
        fn a_capsule_spawned_before_the_box_it_rolls_on_is_still_braked() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let capsule = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS, -0.2),
                rotation: lying(),
                linear_velocity: Vec3::new(0.0, 0.0, 1.0),
                angular_velocity: Vec3::new(1.0 / CAPSULE_RADIUS, 0.0, 0.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            });
            world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.05, 0.0),
                ..LooseSpawn::new(cuboid(Vec3::new(0.5, 0.05, 0.5)), 5.0)
            });
            world.step(DT);
            assert!(
                is_first_collider_of_a_touching_pair(&world, capsule),
                "the capsule is not collider1 of its box pair, so this test covers nothing"
            );

            run(&mut world, 299);

            let state = read(&world, capsule);
            assert!(state.asleep, "the capsule is awake on the box, {state:?}");
            assert!(
                state.position.z < 0.5 && state.position.y > 0.1,
                "the capsule left the box top, {state:?}"
            );
        }

        #[test]
        fn a_standing_cylinder_spins_down_in_place() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let start = Vec3::new(0.0, CYLINDER_HALF_HEIGHT, 0.0);
            let id = world.spawn_loose(&LooseSpawn {
                position: start,
                angular_velocity: Vec3::new(0.0, 10.0, 0.0),
                ..LooseSpawn::new(CYLINDER, 0.2)
            });

            run(&mut world, 300);

            let state = read(&world, id);
            assert!(state.position.is_finite(), "{state:?}");
            assert!(state.asleep, "the cylinder is awake, {state:?}");
            let moved = horizontal_distance(start, state.position);
            assert!(moved < 0.01, "the cylinder walked {moved} m");
        }

        #[test]
        fn an_upright_capsule_slides_without_being_deflected() {
            let mut world = world_with_floor(&floor_mesh(0.0));
            let id = world.spawn_loose(&LooseSpawn {
                position: Vec3::new(0.0, 0.1 + CAPSULE_RADIUS, 0.0),
                linear_velocity: Vec3::new(1.0, 0.0, 0.0),
                ..LooseSpawn::new(CAPSULE, 0.2)
            });

            for tick in 1..=60 {
                world.step(DT);
                let velocity = read(&world, id).linear_velocity;
                assert!(
                    velocity.is_finite() && velocity.z.abs() < 1e-3,
                    "tick {tick}: velocity {velocity:?} was deflected"
                );
            }
        }

        #[test]
        fn spawn_rejects_a_bad_capsule_or_cylinder() {
            type Make = fn(f32, f32) -> LooseShape;
            let makes: [(&str, Make); 2] = [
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
            for (shape_name, make) in makes {
                for (name, value) in BAD_POSITIVE {
                    rows.push((
                        format!("{name} {shape_name} half height"),
                        LooseSpawn::new(make(value, 0.05), 1.0),
                    ));
                    rows.push((
                        format!("{name} {shape_name} radius"),
                        LooseSpawn::new(make(0.1, value), 1.0),
                    ));
                }
            }

            assert_rows_rejected(&rows, "half height and radius must be positive and finite");
        }
    }
}
