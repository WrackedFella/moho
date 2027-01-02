//! A level as the game plays it: its meshes become world colliders, its named markers become
//! spawn, dummy, enemy, waypoint, cover and control points.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use glam::{Quat, Vec3};
use moho_core::assets::AssetRoots;
use moho_level::{
    AgentProfile, CellCoord, Interaction, Level, LevelError, LevelMarker, NavBuildError, NavMesh,
    piece_collision, solid_cells,
};
use moho_physics::PhysicsWorld;
use moho_render_api::{ReflectiveKind, ReflectivePlane, WaterLook, WorldMesh, WorldMeshId};
use searchlight_rules::prelude::*;

use crate::control::ControlAction;
use crate::ladder::Ladder;
use crate::menu_feed::MenuCamera;
use crate::sim::CAPSULE_RADIUS;
use crate::tag::SurfaceTag;
use crate::tuning::SHIPPED_BODY;

/// One nominal tick, enough for a step to index freshly added colliders.
pub(crate) const SETTLE_DT: f32 = 1.0 / 60.0;

/// Metres of room around the level geometry that rounds may still fly in.
pub const FLIGHT_MARGIN: f32 = 100.0;

const PLAYER_SPAWN: &str = "player_spawn";
const DUMMY_PREFIX: &str = "dummy_";
const ENEMY_SPAWN_PREFIX: &str = "enemy_spawn_";
const WAYPOINT_PREFIX: &str = "waypoint_";
const COVER_PREFIX: &str = "cover_";
const CONTROL_PREFIX: &str = "control_";
const MENU_CAMERA_PREFIX: &str = "menu_camera_";
const MIRROR_PREFIX: &str = "mirror_";
const WATER_PREFIX: &str = "water_";
const LADDER_PREFIX: &str = "ladder_";
/// First control mesh id; see [`control_mesh_id`].
const CONTROL_MESH_BASE: u64 = 3 << 32;
/// First baked solid cell mesh id; see [`baked_mesh_id`].
const BAKED_MESH_BASE: u64 = 9 << 32;
/// Width, height and depth of a control's post, in metres.
const CONTROL_POST_SIZE: Vec3 = Vec3::new(0.4, 1.2, 0.4);

/// Why a level cannot be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ArenaError {
    /// The level file did not load.
    #[error(transparent)]
    Level(#[from] LevelError),
    /// A marker the game cannot start without is absent.
    #[error("level has no `{marker}` marker")]
    MissingMarker { marker: String },
    /// A marker that must be unique appears more than once.
    #[error("level has more than one `{marker}` marker")]
    DuplicateMarker { marker: String },
    /// A waypoint's suffix is not a number, or repeats an earlier waypoint's number.
    #[error("level waypoint `{marker}` needs a unique numeric suffix")]
    BadWaypoint { marker: String },
    /// A menu camera's suffix is not a number, or repeats an earlier menu camera's number.
    #[error("level menu camera `{marker}` needs a unique numeric suffix")]
    BadMenuCamera { marker: String },
    /// The walkable area could not be built from the level's meshes.
    #[error(transparent)]
    Nav(#[from] NavBuildError),
    /// The level has enemy spawns, but no enemy spawn has a path to any waypoint.
    #[error("no path from any enemy spawn reaches a waypoint")]
    NoReachableWaypoint,
    /// A `control_NN` marker names no action, or one not on the list, or a give without an
    /// `item` or with a `count` that is not a positive whole number.
    #[error(
        "level control `{marker}` needs an `action` on the list, and a give an `item` and a positive `count`"
    )]
    BadControl { marker: String },
    /// A `mirror_NN` or `water_NN` marker has no `width` or `height` extra, one that is not a
    /// positive number, or a pose or look the engine refuses.
    #[error("level reflective marker `{marker}` needs a positive numeric `width` and `height`")]
    BadReflectiveMarker { marker: String },
    /// A `ladder_NN` marker has no `height` extra of at least 1.5 m, or does not face level.
    #[error("level ladder `{marker}` needs a `height` of at least 1.5 m and a level facing")]
    BadLadder { marker: String },
    /// A baked solid piece's model cannot be found or loaded.
    #[error("baked solid piece model `{model}`: {reason}")]
    BakedPiece { model: String, reason: String },
}

/// The level's markers, grouped by kind. Within a kind, markers keep file order.
#[derive(Debug, Clone, PartialEq)]
pub struct ArenaMarkers {
    /// Where the player starts; exactly one on every level.
    pub player_spawn: LevelMarker,
    /// `dummy_NN`: training dummy positions.
    pub dummies: Vec<LevelMarker>,
    /// `enemy_spawn_NN`.
    pub enemy_spawns: Vec<LevelMarker>,
    /// `waypoint_NN`.
    pub waypoints: Vec<LevelMarker>,
    /// `cover_NN`.
    pub covers: Vec<LevelMarker>,
    /// `control_NN`: placed posts the player can use.
    pub controls: Vec<LevelMarker>,
    /// `menu_camera_NN`: views the main menu shows; optional.
    pub menu_cameras: Vec<LevelMarker>,
    /// `mirror_NN`: flat mirrors the engine draws the room reflected in; optional.
    pub mirrors: Vec<LevelMarker>,
    /// `water_NN`: flat water surfaces the engine draws; optional.
    pub water: Vec<LevelMarker>,
    /// `ladder_NN`: ladders the player can climb; optional.
    pub ladders: Vec<LevelMarker>,
}

impl ArenaMarkers {
    /// Sorts `level`'s markers by kind. A node that matches no marker name is skipped.
    ///
    /// Every level needs exactly one `player_spawn`; `dummy_NN` is optional. A level that
    /// places an enemy spawn needs a `waypoint_NN`, and its waypoint suffixes must be unique
    /// numbers; a level without one takes whatever a borrowed map happens to name.
    ///
    /// # Errors
    /// [`ArenaError::MissingMarker`] or [`ArenaError::DuplicateMarker`] naming `player_spawn`.
    /// With an enemy spawn also:
    /// [`ArenaError::MissingMarker`] naming `waypoint_NN`; [`ArenaError::BadWaypoint`] naming
    /// a waypoint whose suffix is not a number or repeats an earlier one's value.
    /// On any level: [`ArenaError::BadMenuCamera`] naming a menu camera whose suffix is not a
    /// number or repeats an earlier one's value.
    pub fn from_level(level: &Level) -> Result<Self, ArenaError> {
        let mut spawns = Vec::new();
        let mut dummies = Vec::new();
        let mut enemy_spawns = Vec::new();
        let mut waypoints = Vec::new();
        let mut covers = Vec::new();
        let mut controls = Vec::new();
        let mut menu_cameras = Vec::new();
        let mut mirrors = Vec::new();
        let mut water = Vec::new();
        let mut ladders = Vec::new();
        for marker in &level.markers {
            let name = marker.name.as_str();
            let kind = if name == PLAYER_SPAWN {
                &mut spawns
            } else if name.starts_with(DUMMY_PREFIX) {
                &mut dummies
            } else if name.starts_with(ENEMY_SPAWN_PREFIX) {
                &mut enemy_spawns
            } else if name.starts_with(WAYPOINT_PREFIX) {
                &mut waypoints
            } else if name.starts_with(COVER_PREFIX) {
                &mut covers
            } else if name.starts_with(CONTROL_PREFIX) {
                &mut controls
            } else if name.starts_with(MENU_CAMERA_PREFIX) {
                &mut menu_cameras
            } else if name.starts_with(MIRROR_PREFIX) {
                &mut mirrors
            } else if name.starts_with(WATER_PREFIX) {
                &mut water
            } else if name.starts_with(LADDER_PREFIX) {
                &mut ladders
            } else {
                continue;
            };
            kind.push(marker.clone());
        }
        let marker = PLAYER_SPAWN.to_owned();
        let mut spawns = spawns.into_iter();
        let player_spawn = spawns.next().ok_or_else(|| ArenaError::MissingMarker {
            marker: marker.clone(),
        })?;
        if spawns.next().is_some() {
            return Err(ArenaError::DuplicateMarker { marker });
        }
        if !enemy_spawns.is_empty() {
            validate_enemy_spawn_rules(&waypoints)?;
        }
        validate_menu_cameras(&menu_cameras)?;
        Ok(Self {
            player_spawn,
            dummies,
            enemy_spawns,
            waypoints,
            covers,
            controls,
            menu_cameras,
            mirrors,
            water,
            ladders,
        })
    }
}

/// The planes `markers` declare, each of `kind`: a marker's position, `rotation * Z` as the
/// normal, `rotation * Y` as up, and the `width` and `height` extras as the full size in
/// metres.
fn reflective_planes(
    markers: &[LevelMarker],
    kind: ReflectiveKind,
) -> Result<Vec<ReflectivePlane>, ArenaError> {
    markers
        .iter()
        .map(|marker| reflective_plane(marker, kind))
        .collect()
}

/// The number the marker's `key` extra holds, or `None` when it has none or it is not a number.
pub(crate) fn number_extra(marker: &LevelMarker, key: &str) -> Option<f32> {
    marker
        .properties
        .get(key)
        .and_then(|value| value.trim().parse::<f32>().ok())
}

/// The plane one `mirror_NN` or `water_NN` marker declares; see [`reflective_planes`].
fn reflective_plane(
    marker: &LevelMarker,
    kind: ReflectiveKind,
) -> Result<ReflectivePlane, ArenaError> {
    let bad = || ArenaError::BadReflectiveMarker {
        marker: marker.name.clone(),
    };
    let size = |key: &str| number_extra(marker, key).ok_or_else(bad);
    let half_extents = [size("width")? / 2.0, size("height")? / 2.0];
    ReflectivePlane::new(
        kind,
        marker.position,
        marker.rotation * Vec3::Z,
        marker.rotation * Vec3::Y,
        half_extents,
    )
    .map_err(|_| bad())
}

/// Menu camera suffixes must be numbers, each used once.
fn validate_menu_cameras(cameras: &[LevelMarker]) -> Result<(), ArenaError> {
    let mut numbers = Vec::new();
    for marker in cameras {
        let number = menu_camera_number(marker).filter(|n| !numbers.contains(n));
        numbers.push(number.ok_or_else(|| ArenaError::BadMenuCamera {
            marker: marker.name.clone(),
        })?);
    }
    Ok(())
}

/// The `NN` of a `menu_camera_NN` marker, `None` when it is not a number.
fn menu_camera_number(marker: &LevelMarker) -> Option<u32> {
    marker.name[MENU_CAMERA_PREFIX.len()..].parse().ok()
}

/// The rules for a level that places an enemy spawn: a waypoint, and numeric, distinct
/// waypoint suffixes.
fn validate_enemy_spawn_rules(waypoints: &[LevelMarker]) -> Result<(), ArenaError> {
    if waypoints.is_empty() {
        return Err(ArenaError::MissingMarker {
            marker: format!("{WAYPOINT_PREFIX}NN"),
        });
    }
    let mut numbers = Vec::new();
    for marker in waypoints {
        let number = waypoint_number(marker).filter(|n| !numbers.contains(n));
        numbers.push(number.ok_or_else(|| ArenaError::BadWaypoint {
            marker: marker.name.clone(),
        })?);
    }
    Ok(())
}

/// The `NN` of a `waypoint_NN` marker, `None` when it is not a number.
fn waypoint_number(marker: &LevelMarker) -> Option<u32> {
    marker.name[WAYPOINT_PREFIX.len()..].parse().ok()
}

impl ArenaMarkers {
    /// The patrol loop: every `waypoint_NN` position, in numeric order of `NN`.
    pub fn patrol_route(&self) -> Vec<Vec3> {
        self.ordered_waypoints()
            .into_iter()
            .map(|marker| marker.position)
            .collect()
    }

    /// The menu views in numeric order of `NN`; each looks along its marker's rotation of +Z.
    fn menu_cameras(&self) -> Vec<MenuCamera> {
        let mut markers: Vec<&LevelMarker> = self.menu_cameras.iter().collect();
        markers.sort_by_key(|marker| menu_camera_number(marker));
        markers
            .into_iter()
            .map(|marker| MenuCamera {
                eye: marker.position,
                forward: marker.rotation * Vec3::Z,
            })
            .collect()
    }

    fn ordered_waypoints(&self) -> Vec<&LevelMarker> {
        let mut waypoints: Vec<&LevelMarker> = self.waypoints.iter().collect();
        waypoints.sort_by_key(|marker| waypoint_number(marker));
        waypoints
    }
}

/// A post the player can use, standing on a `control_NN` marker.
#[derive(Debug, Clone)]
pub struct ArenaControl {
    pub action: ControlAction,
    pub mesh: WorldMesh,
}

/// Everything a sim needs to start, and to start again: static geometry plus spawn points.
/// The sim holds it behind an `Arc`, so a restart rebuilds from the same data.
#[derive(Debug, Clone)]
pub struct Arena {
    pub meshes: Vec<WorldMesh>,
    /// The glTF material name of each of `meshes`, in the same order.
    pub material_names: Vec<Option<String>>,
    /// Floor point the player starts on.
    pub player_spawn: Vec3,
    /// Floor points of the training dummies.
    pub dummy_spawns: Vec<Vec3>,
    /// Floor points of the enemies.
    pub enemy_spawns: Vec<Vec3>,
    /// The loop every enemy patrols, in order.
    pub route: Vec<Vec3>,
    pub covers: Vec<Vec3>,
    /// The usable posts, in file order; an index is the control's id.
    pub controls: Vec<ArenaControl>,
    /// The views the main menu cuts between, in suffix order.
    pub menu_cameras: Vec<MenuCamera>,
    /// The mirrors, in file order; an index is the plane's id.
    pub mirrors: Vec<ReflectivePlane>,
    /// The water surfaces, in file order.
    pub water: Vec<ReflectivePlane>,
    /// The ladders, in file order; an index is the ladder's id.
    pub ladders: Vec<Ladder>,
    /// Where an enemy of [`nav_profile`] size can walk.
    pub nav: Arc<NavMesh>,
    /// Whether the navmesh could not be built and `nav` is empty (levels without enemy spawns only).
    pub nav_fallback: bool,
    /// The merged collision of the baked solid pieces, one mesh per cell in ascending cell
    /// order; the index is the mesh's [`baked_mesh_id`].
    pub baked_solids: Vec<(CellCoord, WorldMesh)>,
}

/// Extra metres of clearance on top of the capsule radius, so paths do not graze corners.
const NAV_CLEARANCE: f32 = 0.1;

/// The agent the arena's navmesh is built for: the player-sized capsule.
pub fn nav_profile() -> AgentProfile {
    AgentProfile {
        radius: CAPSULE_RADIUS + NAV_CLEARANCE,
        height: SHIPPED_BODY.standing.hull.length,
        max_climb: 0.5,
        max_slope: std::f32::consts::FRAC_PI_4,
    }
}

impl Arena {
    /// The arena `level` and its `markers` describe.
    ///
    /// On a level without enemy spawns a navmesh that cannot be built is a warning and an
    /// empty navmesh ([`Arena::nav_fallback`]).
    ///
    /// The arena has no baked solids, whatever the level's bake holds;
    /// [`Arena::from_level_with_assets`] adds them.
    ///
    /// # Errors
    /// [`ArenaError::BadControl`] naming a control marker with no `action` on the list, or a
    /// give without an `item` or with a bad `count`;
    /// [`ArenaError::BadLadder`] naming a ladder marker with no `height` of at least 1.5 m or
    /// no level facing;
    /// [`ArenaError::Nav`] when the walkable area cannot be built and there are enemy spawns;
    /// [`ArenaError::NoReachableWaypoint`] when there are enemy spawns but no waypoint is
    /// reachable from any of them. A waypoint no enemy spawn reaches is dropped
    /// from the route with a warning.
    pub fn from_level(level: &Level, markers: &ArenaMarkers) -> Result<Self, ArenaError> {
        Self::from_level_with_solids(level, markers, Vec::new())
    }

    /// [`Arena::from_level`] with the baked solid pieces of `level` loaded from `assets`: the
    /// call the game makes for a level it plays.
    ///
    /// # Errors
    /// As [`Arena::from_level`], and [`ArenaError::BakedPiece`] as [`baked_solids`].
    pub fn from_level_with_assets(
        level: &Level,
        markers: &ArenaMarkers,
        assets: &AssetRoots,
    ) -> Result<Self, ArenaError> {
        Self::from_level_with_solids(level, markers, baked_solids(level, assets)?)
    }

    /// [`Arena::from_level`] with the level's baked solid cells (see [`baked_solids`]): they
    /// join the navmesh input and are kept for [`Arena::physics_world`].
    ///
    /// # Errors
    /// As [`Arena::from_level`].
    pub fn from_level_with_solids(
        level: &Level,
        markers: &ArenaMarkers,
        solids: Vec<(CellCoord, WorldMesh)>,
    ) -> Result<Self, ArenaError> {
        let positions = |list: &[LevelMarker]| list.iter().map(|marker| marker.position).collect();
        let meshes: Vec<WorldMesh> = level.meshes.iter().map(|m| m.mesh.clone()).collect();
        let material_names = level.meshes.iter().map(|m| m.material.clone()).collect();
        let controls = markers
            .controls
            .iter()
            .map(|marker| {
                let action =
                    ControlAction::from_properties(&marker.properties).ok_or_else(|| {
                        ArenaError::BadControl {
                            marker: marker.name.clone(),
                        }
                    })?;
                Ok(ArenaControl {
                    action,
                    mesh: control_post(marker.position),
                })
            })
            .collect::<Result<Vec<_>, ArenaError>>()?;
        let nav_input: Vec<WorldMesh> = meshes
            .iter()
            .cloned()
            .chain(controls.iter().map(|control| control.mesh.clone()))
            .chain(solids.iter().map(|(_, mesh)| mesh.clone()))
            .collect();
        let (nav, nav_fallback) = match NavMesh::build(&nav_input, nav_profile()) {
            Ok(nav) => (nav, false),
            Err(error) if markers.enemy_spawns.is_empty() => {
                tracing::warn!(%error, "no walkable area; the level runs without a navmesh");
                (NavMesh::default(), true)
            }
            Err(error) => return Err(error.into()),
        };
        let nav = Arc::new(nav);
        let enemy_spawns: Vec<Vec3> = positions(&markers.enemy_spawns);
        let mut route = Vec::new();
        for waypoint in markers.ordered_waypoints() {
            let reached = enemy_spawns.is_empty()
                || enemy_spawns
                    .iter()
                    .any(|&spawn| nav.path(spawn, waypoint.position).is_some());
            if reached {
                route.push(waypoint.position);
            } else {
                tracing::warn!(
                    waypoint = waypoint.name,
                    "no path reaches the waypoint; the patrol skips it"
                );
            }
        }
        if !enemy_spawns.is_empty() && route.is_empty() {
            return Err(ArenaError::NoReachableWaypoint);
        }
        Ok(Self {
            meshes,
            material_names,
            nav,
            nav_fallback,
            baked_solids: solids,
            player_spawn: markers.player_spawn.position,
            dummy_spawns: positions(&markers.dummies),
            enemy_spawns,
            route,
            covers: positions(&markers.covers),
            controls,
            menu_cameras: markers.menu_cameras(),
            mirrors: reflective_planes(&markers.mirrors, ReflectiveKind::Mirror)?,
            water: reflective_planes(&markers.water, ReflectiveKind::Water(WaterLook::default()))?,
            ladders: markers
                .ladders
                .iter()
                .map(Ladder::from_marker)
                .collect::<Result<_, _>>()?,
        })
    }

    /// The distinct items the controls of this level give, in id order.
    pub fn give_items(&self) -> Vec<ItemId> {
        let items: std::collections::BTreeSet<ItemId> = self
            .controls
            .iter()
            .filter_map(|control| match &control.action {
                ControlAction::Give { item, .. } => Some(item.clone()),
                ControlAction::NextWave
                | ControlAction::SaveCheckpoint
                | ControlAction::ReturnToCheckpoint => None,
            })
            .collect();
        items.into_iter().collect()
    }

    /// The box a round may fly in: every mesh vertex, grown by [`FLIGHT_MARGIN`].
    pub fn flight_bounds(&self) -> FlightBounds {
        FlightBounds::around(
            self.meshes
                .iter()
                .flat_map(|mesh| mesh.positions().iter().map(|&p| Vec3::from(p))),
            FLIGHT_MARGIN,
        )
    }

    /// A physics world whose static colliders are this arena's meshes, tagged
    /// [`SurfaceTag::World`], and its control posts, tagged [`SurfaceTag::Control`] with their
    /// index, stepped once so they are queryable.
    pub fn physics_world(&self) -> PhysicsWorld {
        let mut world = PhysicsWorld::new();
        for (index, mesh) in self.meshes.iter().enumerate() {
            world.set_world_mesh(arena_mesh_id(index), mesh, SurfaceTag::World.into());
        }
        for (index, control) in self.controls.iter().enumerate() {
            let tag = SurfaceTag::Control(
                u16::try_from(index).expect("an arena has fewer than 65536 controls"),
            );
            world.set_world_mesh(control_mesh_id(index), &control.mesh, tag.into());
        }
        register_baked_solids(&mut world, &self.baked_solids);
        world.step(SETTLE_DT);
        world
    }
}

/// Reads the level at `path` and its markers.
///
/// # Errors
/// [`ArenaError::Level`] when the file does not load, else as [`ArenaMarkers::from_level`].
pub fn load(path: &Path) -> Result<(Level, ArenaMarkers), ArenaError> {
    let level = moho_level::load(path)?;
    let markers = ArenaMarkers::from_level(&level)?;
    Ok((level, markers))
}

/// A physics world whose static colliders are `level`'s meshes, all tagged
/// [`SurfaceTag::World`](crate::tag::SurfaceTag::World).
///
/// The world is stepped once so the colliders are queryable before the first tick.
///
/// It holds no baked solids; [`physics_world_with_solids`] adds them.
pub fn physics_world(level: &Level) -> PhysicsWorld {
    physics_world_with_solids(level, &[])
}

/// Loads the model of every baked solid piece of `level` from `assets` and merges the pieces'
/// collision into one mesh per cell, in ascending cell order; empty for a level with no bake.
///
/// # Errors
/// [`ArenaError::BakedPiece`] naming the first piece model `assets` cannot resolve or load, a
/// rule index the bake's rule list lacks (`rule[<index>]`), or a piece index its rule lacks.
pub fn baked_solids(
    level: &Level,
    assets: &AssetRoots,
) -> Result<Vec<(CellCoord, WorldMesh)>, ArenaError> {
    let Some(bake) = &level.scatter else {
        return Ok(Vec::new());
    };
    let mut shapes: BTreeMap<(u16, u16), WorldMesh> = BTreeMap::new();
    for piece in &bake.pieces {
        let rule =
            bake.rules
                .get(usize::from(piece.rule))
                .ok_or_else(|| ArenaError::BakedPiece {
                    model: format!("rule[{}]", piece.rule),
                    reason: "no such rule".to_owned(),
                })?;
        if rule.interaction != Interaction::Solid || shapes.contains_key(&(piece.rule, piece.piece))
        {
            continue;
        }
        let model =
            rule.models
                .get(usize::from(piece.piece))
                .ok_or_else(|| ArenaError::BakedPiece {
                    model: format!("{}[{}]", rule.id, piece.piece),
                    reason: "the rule has no such piece".to_owned(),
                })?;
        let refused = |reason: String| ArenaError::BakedPiece {
            model: model.clone(),
            reason,
        };
        let path = assets
            .resolve(Path::new(model))
            .map_err(|error| refused(error.to_string()))?;
        let loaded = moho_level::load_model(&path).map_err(|error| refused(error.to_string()))?;
        shapes.insert((piece.rule, piece.piece), piece_collision(&loaded));
    }
    Ok(solid_cells(bake, &|rule, piece| {
        shapes
            .get(&(rule, piece))
            .expect("every solid piece's shape was loaded above")
    }))
}

/// [`physics_world`] with the baked solid cells `solids` (see [`baked_solids`]) registered too,
/// as [`Arena::physics_world`] registers its own.
pub fn physics_world_with_solids(level: &Level, solids: &[(CellCoord, WorldMesh)]) -> PhysicsWorld {
    let mut world = PhysicsWorld::new();
    for (index, level_mesh) in level.meshes.iter().enumerate() {
        world.set_world_mesh(
            arena_mesh_id(index),
            &level_mesh.mesh,
            SurfaceTag::World.into(),
        );
    }
    register_baked_solids(&mut world, solids);
    world.step(SETTLE_DT);
    world
}

/// Registers each baked solid cell as world geometry under its [`baked_mesh_id`].
fn register_baked_solids(world: &mut PhysicsWorld, solids: &[(CellCoord, WorldMesh)]) {
    for (index, (_, mesh)) in solids.iter().enumerate() {
        world.set_world_mesh(baked_mesh_id(index), mesh, SurfaceTag::World.into());
    }
}

/// The id under which the physics world knows baked solid cell `index`, clear of the arena's,
/// the controls', the dummies' and the scatter layer's ids. Only physics registers these ids:
/// baked solids are not drawn from their collision meshes (ADR-0025).
pub fn baked_mesh_id(index: usize) -> WorldMeshId {
    WorldMeshId(BAKED_MESH_BASE + index as u64)
}

/// The id under which the physics world and the renderer both know `level.meshes[index]`.
pub fn arena_mesh_id(index: usize) -> WorldMeshId {
    WorldMeshId(index as u64)
}

/// The id under which the physics world and the renderer both know control `index`, clear of
/// the arena's, the dummies' and the enemies' ids.
pub fn control_mesh_id(index: usize) -> WorldMeshId {
    WorldMeshId(CONTROL_MESH_BASE + index as u64)
}

/// A closed box with outward-facing triangles and a normal per face.
pub(crate) fn box_mesh(centre: Vec3, half: Vec3) -> WorldMesh {
    oriented_box_mesh(centre, half, Quat::IDENTITY)
}

/// [`box_mesh`] with its axes turned by `rotation` about its centre.
pub(crate) fn oriented_box_mesh(centre: Vec3, half: Vec3, rotation: Quat) -> WorldMesh {
    // (normal, u, v) with u x v = normal, so (-u-v, +u-v, +u+v, -u+v) winds counter-clockwise
    // seen from outside.
    const FACES: [(Vec3, Vec3, Vec3); 6] = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (Vec3::NEG_X, Vec3::Z, Vec3::Y),
        (Vec3::Y, Vec3::Z, Vec3::X),
        (Vec3::NEG_Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (Vec3::NEG_Z, Vec3::Y, Vec3::X),
    ];
    let mut positions = Vec::with_capacity(24);
    let mut normals = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (normal, u, v) in FACES {
        let first = positions.len() as u32;
        let (du, dv) = (u * half, v * half);
        let face_centre = centre + rotation * (normal * half);
        for corner in [-du - dv, du - dv, du + dv, -du + dv] {
            positions.push((face_centre + rotation * corner).to_array());
            normals.push((rotation * normal).to_array());
        }
        indices.extend([first, first + 1, first + 2, first, first + 2, first + 3]);
    }
    let count = positions.len();
    WorldMesh::new(
        positions,
        normals,
        vec![1.0; count],
        vec![[0.0; 3]; count],
        vec![1.0; count],
        vec![0; count],
        indices,
    )
    .expect("a box has matching channels and whole triangles")
}

/// The post standing on a control's marker.
fn control_post(floor_point: Vec3) -> WorldMesh {
    let half = CONTROL_POST_SIZE / 2.0;
    box_mesh(floor_point + Vec3::Y * half.y, half)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;

    use glam::{Mat4, Quat, Vec3};
    use moho_level::{LevelMesh, MeshPaint};
    use moho_physics::RayQuery;
    use moho_render_api::{ReflectiveKind, WaterLook};

    use super::*;
    use crate::tag::SurfaceTag;
    use crate::test_support::{box_mesh, logged, mode_marker};

    fn marker(name: &str, position: Vec3) -> LevelMarker {
        LevelMarker {
            name: name.to_owned(),
            position,
            rotation: Quat::IDENTITY,
            scale: Vec3::ONE,
            world: Mat4::from_translation(position),
            properties: BTreeMap::new(),
        }
    }

    /// A level file with `names` as markers.
    fn level_of(names: &[&str]) -> Level {
        Level {
            scatter: None,
            meshes: Vec::new(),
            markers: names
                .iter()
                .enumerate()
                .map(|(i, n)| marker(n, Vec3::new(i as f32, 0.0, 0.0)))
                .collect(),
        }
    }

    fn shipped_arena() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb")
    }

    #[test]
    fn the_nav_profile_is_the_player_capsule_with_clearance_and_the_specified_limits() {
        let profile = nav_profile();

        assert!(
            (profile.radius - (CAPSULE_RADIUS + 0.1)).abs() < 1e-6,
            "{profile:?}"
        );
        assert!((profile.height - 1.83).abs() < 1e-6, "{profile:?}");
        assert!((profile.max_climb - 0.5).abs() < 1e-6, "{profile:?}");
        assert!(
            (profile.max_slope - std::f32::consts::FRAC_PI_4).abs() < 1e-6,
            "{profile:?}"
        );
    }

    #[test]
    fn the_nav_agent_is_as_tall_as_the_hull() {
        let hull = crate::tuning::SHIPPED_BODY.standing.hull.length;

        let profile = nav_profile();

        assert!((profile.height - hull).abs() < 1e-6, "{profile:?}");
    }

    #[test]
    fn the_shipped_arena_navmesh_joins_every_spawn_and_waypoint() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");
        let arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");
        let places: Vec<(String, Vec3)> =
            std::iter::once(("player spawn".to_owned(), arena.player_spawn))
                .chain(
                    arena
                        .enemy_spawns
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (format!("enemy spawn {i}"), *p)),
                )
                .chain(
                    arena
                        .route
                        .iter()
                        .enumerate()
                        .map(|(i, p)| (format!("waypoint {i}"), *p)),
                )
                .collect();

        let unjoined: Vec<&str> = places
            .iter()
            .filter(|(_, place)| arena.nav.path(arena.player_spawn, *place).is_none())
            .map(|(name, _)| name.as_str())
            .collect();
        let legs: Vec<usize> = (0..arena.route.len())
            .filter(|&i| {
                let next = arena.route[(i + 1) % arena.route.len()];
                arena.nav.path(arena.route[i], next).is_none()
            })
            .collect();

        assert_eq!(
            arena.route,
            markers.patrol_route(),
            "load dropped a shipped waypoint no enemy spawn reaches"
        );
        assert!(places.len() > 2, "the arena has too few places to join");
        assert_eq!(
            unjoined,
            Vec::<&str>::new(),
            "no path from the player spawn"
        );
        assert_eq!(
            legs,
            Vec::<usize>::new(),
            "no path from waypoint to the next"
        );
    }

    #[test]
    fn the_shipped_arena_has_one_player_spawn_and_dummies() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");

        assert_eq!(markers.player_spawn.name, "player_spawn");
        assert!(!markers.dummies.is_empty(), "no dummies");
        assert!(!markers.enemy_spawns.is_empty(), "no enemy spawns");
        assert!(!markers.waypoints.is_empty(), "no waypoints");
        assert!(!markers.covers.is_empty(), "no cover points");
        assert!(!level.meshes.is_empty(), "no geometry");
        let player_spawns = level
            .markers
            .iter()
            .filter(|m| m.name == "player_spawn")
            .count();
        assert_eq!(player_spawns, 1);
    }

    #[test]
    fn the_shipped_arena_has_enough_enemy_spawns_for_the_first_wave() {
        let (_, markers) = load(&shipped_arena()).expect("the shipped arena loads");

        let first_wave = crate::wave::WaveTuning::default().first_size();
        let groups = searchlight_rules::group_sizes(first_wave).len();

        assert!(
            markers.enemy_spawns.len() >= groups,
            "{} enemy spawns for a first wave of {first_wave} in {groups} groups",
            markers.enemy_spawns.len()
        );
    }

    #[test]
    fn every_enemy_marker_of_the_shipped_arena_has_room_for_a_group_of_four() {
        use crate::sim::{SearchlightSim, Start};
        use crate::test_support::{mag, rifle_from, test_config};

        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");
        let arena = std::sync::Arc::new(
            Arena::from_level(&level, &markers).expect("the shipped arena builds"),
        );

        let without_room: Vec<usize> = (0..arena.enemy_spawns.len())
            .filter(|&marker| {
                let config = test_config(rifle_from(mag(30, 30)), vec![]);
                let mut sim =
                    SearchlightSim::with_start(std::sync::Arc::clone(&arena), config, Start::Empty);
                sim.spawn_group(marker, &[Grade::Experienced; 4]).is_err()
            })
            .collect();

        assert_eq!(
            without_room,
            Vec::<usize>::new(),
            "markers too tight for four"
        );
    }

    #[test]
    fn the_shipped_arena_has_an_enemy_spawn_and_a_waypoint_loop() {
        let (_, markers) = load(&shipped_arena()).expect("the shipped arena loads");

        let route = markers.patrol_route();

        assert!(!markers.enemy_spawns.is_empty(), "no enemy spawn");
        assert!(route.len() >= 3, "a loop needs three waypoints: {route:?}");
        let numbered: Vec<Vec3> = (1..=route.len())
            .map(|n| {
                let name = format!("waypoint_{n:02}");
                markers
                    .waypoints
                    .iter()
                    .find(|m| m.name == name)
                    .unwrap_or_else(|| panic!("no {name}"))
                    .position
            })
            .collect();
        assert_eq!(route, numbered);
    }

    #[test]
    fn an_enemy_spawn_without_waypoints_is_an_error_naming_it() {
        let level = level_of(&["player_spawn", "dummy_01", "enemy_spawn_01"]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::MissingMarker { marker } if marker.starts_with("waypoint_")),
            "{error:?}"
        );
        assert!(error.to_string().contains("waypoint_"));
    }

    #[test]
    fn waypoints_without_enemy_spawns_are_not_an_error() {
        let level = level_of(&["player_spawn", "dummy_01", "waypoint_01"]);

        let markers = ArenaMarkers::from_level(&level);

        assert!(markers.is_ok(), "{markers:?}");
    }

    #[test]
    fn the_patrol_route_follows_waypoint_numbers_not_file_order() {
        let mut level = level_of(&["player_spawn", "dummy_01", "enemy_spawn_01"]);
        for (name, x) in [
            ("waypoint_10", 10.0),
            ("waypoint_02", 2.0),
            ("waypoint_01", 1.0),
        ] {
            level.markers.push(marker(name, Vec3::new(x, 0.0, 0.0)));
        }

        let markers = ArenaMarkers::from_level(&level).expect("a valid arena");

        let xs: Vec<f32> = markers.patrol_route().iter().map(|p| p.x).collect();
        assert_eq!(xs, [1.0, 2.0, 10.0]);
    }

    #[test]
    fn a_waypoint_with_a_non_numeric_suffix_is_an_error_naming_it() {
        let level = level_of(&[
            "player_spawn",
            "dummy_01",
            "enemy_spawn_01",
            "waypoint_01",
            "waypoint_a",
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(error.to_string().contains("waypoint_a"), "{error}");
    }

    #[test]
    fn two_waypoints_with_the_same_number_are_an_error_naming_the_later_one() {
        let level = level_of(&[
            "player_spawn",
            "dummy_01",
            "enemy_spawn_01",
            "waypoint_1",
            "waypoint_01",
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(error.to_string().contains("waypoint_01"), "{error}");
    }

    #[test]
    fn missing_or_duplicate_spawn_is_an_error_naming_it() {
        let twice = level_of(&["player_spawn", "player_spawn", "dummy_01"]);
        let empty = level_of(&[]);
        let waves_without_a_spawn = level_of(&["enemy_spawn_01", "waypoint_01"]);

        let duplicate = ArenaMarkers::from_level(&twice).unwrap_err();
        let missing = ArenaMarkers::from_level(&empty).unwrap_err();
        let missing_with_waves = ArenaMarkers::from_level(&waves_without_a_spawn).unwrap_err();

        assert!(
            matches!(&duplicate, ArenaError::DuplicateMarker { marker } if marker == "player_spawn"),
            "{duplicate:?}"
        );
        for error in [&missing, &missing_with_waves] {
            assert!(
                matches!(error, ArenaError::MissingMarker { marker } if marker == "player_spawn"),
                "{error:?}"
            );
            assert!(error.to_string().contains("player_spawn"), "{error}");
        }
        assert!(duplicate.to_string().contains("player_spawn"));
    }

    #[test]
    fn two_player_spawns_on_a_level_with_enemy_spawns_are_a_duplicate_error() {
        let level = level_of(&[
            "player_spawn",
            "player_spawn",
            "enemy_spawn_01",
            "waypoint_01",
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::DuplicateMarker { marker } if marker == "player_spawn"),
            "{error:?}"
        );
    }

    #[test]
    fn a_stale_level_node_does_not_stand_in_for_a_missing_player_spawn() {
        let mut level = level_of(&["enemy_spawn_01", "waypoint_01"]);
        level.markers.push(stale_marker(Some("arena")));
        level.markers.push(stale_marker(None));

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::MissingMarker { marker } if marker == "player_spawn"),
            "{error:?}"
        );
    }

    #[test]
    fn a_bad_waypoint_among_enemy_spawns_is_a_bad_waypoint_error_naming_the_first_offender() {
        let level = level_of(&[
            "player_spawn",
            "enemy_spawn_01",
            "waypoint_01",
            "waypoint_a",
            "waypoint_1",
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::BadWaypoint { marker } if marker == "waypoint_a"),
            "{error:?}"
        );
    }

    #[test]
    fn a_duplicate_waypoint_number_is_a_bad_waypoint_error_naming_the_later_one() {
        let level = level_of(&[
            "player_spawn",
            "enemy_spawn_01",
            "waypoint_1",
            "waypoint_01",
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::BadWaypoint { marker } if marker == "waypoint_01"),
            "{error:?}"
        );
    }

    #[test]
    fn a_level_without_dummies_loads() {
        let level = level_of(&["player_spawn", "enemy_spawn_01", "waypoint_01"]);

        let markers = ArenaMarkers::from_level(&level).expect("a level needs no dummy");

        assert!(markers.dummies.is_empty());
    }

    #[test]
    fn markers_are_kept_by_kind_in_file_order() {
        let level = level_of(&[
            "waypoint_02",
            "dummy_02",
            "player_spawn",
            "cover_01",
            "enemy_spawn_01",
            "dummy_01",
            "waypoint_01",
            "some_decoration",
            "enemy_spawn_02",
        ]);

        let markers = ArenaMarkers::from_level(&level).expect("a valid arena");

        let names =
            |list: &[LevelMarker]| -> Vec<String> { list.iter().map(|m| m.name.clone()).collect() };
        assert_eq!(markers.player_spawn.name, "player_spawn");
        assert_eq!(names(&markers.dummies), ["dummy_02", "dummy_01"]);
        assert_eq!(names(&markers.waypoints), ["waypoint_02", "waypoint_01"]);
        assert_eq!(
            names(&markers.enemy_spawns),
            ["enemy_spawn_01", "enemy_spawn_02"]
        );
        assert_eq!(names(&markers.covers), ["cover_01"]);
    }

    #[test]
    fn the_shipped_proving_ground_has_a_firing_line_and_places_no_enemy_spawn() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/proving_ground.glb");

        let (level, markers) = load(&path).expect("the shipped proving ground loads");

        assert!(!level.meshes.is_empty(), "no geometry");
        assert_eq!(markers.player_spawn.name, "player_spawn");
        let player_spawns = level
            .markers
            .iter()
            .filter(|m| m.name == "player_spawn")
            .count();
        assert_eq!(player_spawns, 1, "one firing line spawn");
        assert!(markers.enemy_spawns.is_empty(), "no one attacks here");
        assert!(markers.waypoints.is_empty());
        assert!(markers.covers.is_empty());
    }

    #[test]
    fn without_enemy_spawns_a_non_numeric_waypoint_loads() {
        let level = level_of(&["player_spawn", "waypoint_a", "waypoint_b"]);

        let markers = ArenaMarkers::from_level(&level).expect("a borrowed node name is fine");

        assert_eq!(markers.waypoints.len(), 2);
    }

    /// A `searchlight_level` node as an older level file carries it; `mode` is its `mode` extra.
    fn stale_marker(mode: Option<&str>) -> LevelMarker {
        match mode {
            Some(mode) => mode_marker(mode),
            None => marker("searchlight_level", Vec3::ZERO),
        }
    }

    #[test]
    fn an_old_mode_marker_has_no_effect() {
        let variants: [(&str, Vec<Option<&str>>); 5] = [
            ("arena", vec![Some("arena")]),
            ("sandbox", vec![Some("sandbox")]),
            ("an unknown value", vec![Some("creative")]),
            ("no mode extra", vec![None]),
            ("two nodes", vec![Some("arena"), Some("sandbox")]),
        ];

        for (name, stale) in variants {
            let mut level = level_of(&["player_spawn"]);
            level.markers.extend(stale.into_iter().map(stale_marker));

            let mut loaded = None;
            let log = logged(|| loaded = Some(ArenaMarkers::from_level(&level)));

            let markers = loaded
                .expect("from_level ran")
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(markers.player_spawn.name, "player_spawn", "{name}");
            assert!(!log.contains("WARN"), "{name}: {log}");
        }
    }

    #[test]
    fn an_old_arena_marker_without_a_dummy_still_loads() {
        let mut level = level_of(&["player_spawn"]);
        level.markers.push(stale_marker(Some("arena")));

        let markers = ArenaMarkers::from_level(&level).expect("the marker has no effect");

        assert!(markers.dummies.is_empty());
    }

    #[test]
    fn an_old_sandbox_marker_with_an_enemy_spawn_keeps_the_route_and_still_checks_it() {
        let mut reachable = island_level(&[("waypoint_01", ON_FLOOR)]);
        reachable.markers.push(stale_marker(Some("sandbox")));
        let mut stranded = island_level(&[("waypoint_01", ON_ISLAND)]);
        stranded.markers.push(stale_marker(Some("sandbox")));

        let kept = build(&reachable).expect("the route is built despite the marker");
        let error = build(&stranded).unwrap_err();

        assert_eq!(kept.route, [ON_FLOOR]);
        assert!(
            matches!(error, ArenaError::NoReachableWaypoint),
            "{error:?}"
        );
    }

    /// A level whose floor is wider than the navmesh's cell budget allows.
    fn too_wide_for_a_navmesh(names: &[&str]) -> Level {
        let mut level = level_of(names);
        level.meshes.push(LevelMesh {
            mesh: box_mesh(
                Vec3::new(-500.0, -1.0, -500.0),
                Vec3::new(500.0, 0.0, 500.0),
            ),
            material: None,
            paint: MeshPaint::Unpainted,
        });
        level
    }

    #[test]
    fn without_enemy_spawns_a_failed_navmesh_loads_with_no_walkable_area() {
        let level = too_wide_for_a_navmesh(&["player_spawn"]);
        let markers = ArenaMarkers::from_level(&level).expect("valid markers");

        let mut arena = None;
        let log = logged(|| arena = Some(Arena::from_level(&level, &markers)));

        let arena = arena
            .expect("from_level ran")
            .expect("a level without enemy spawns survives a navmesh failure");
        assert!(arena.nav_fallback);
        assert!(
            arena
                .nav
                .path(Vec3::new(-5.0, 0.0, 0.0), Vec3::new(5.0, 0.0, 0.0))
                .is_none(),
            "the fallback navmesh walks nowhere"
        );
        assert_eq!(arena.meshes.len(), 1, "the geometry still loads");
        assert!(log.contains("WARN"), "{log}");
    }

    #[test]
    fn with_enemy_spawns_a_failed_navmesh_is_an_error() {
        let level =
            too_wide_for_a_navmesh(&["player_spawn", "dummy_01", "enemy_spawn_01", "waypoint_01"]);
        let markers = ArenaMarkers::from_level(&level).expect("valid markers");

        let error = Arena::from_level(&level, &markers).unwrap_err();

        assert!(matches!(error, ArenaError::Nav(_)), "{error:?}");
    }

    #[test]
    fn a_level_whose_navmesh_builds_does_not_fall_back() {
        let level = island_level(&[("waypoint_01", ON_FLOOR)]);

        let arena = build(&level).expect("the level builds");

        assert!(!arena.nav_fallback);
    }

    /// A 20 m floor with a 3 m tall island, too high to climb, in one corner.
    /// `waypoints` are `(name, position)` pairs; the enemy spawns on the floor.
    fn island_level(waypoints: &[(&str, Vec3)]) -> Level {
        let solid = |min: Vec3, max: Vec3| LevelMesh {
            mesh: box_mesh(min, max),
            material: None,
            paint: MeshPaint::Unpainted,
        };
        let mut markers = vec![
            marker("player_spawn", Vec3::new(-5.0, 0.0, -5.0)),
            marker("dummy_01", Vec3::new(-5.0, 0.0, 5.0)),
            marker("enemy_spawn_01", Vec3::new(0.0, 0.0, 0.0)),
        ];
        markers.extend(waypoints.iter().map(|&(name, at)| marker(name, at)));
        Level {
            scatter: None,
            meshes: vec![
                solid(Vec3::new(-10.0, -1.0, -10.0), Vec3::new(10.0, 0.0, 10.0)),
                solid(Vec3::new(4.0, 0.0, -8.0), Vec3::new(8.0, 3.0, -4.0)),
            ],
            markers,
        }
    }

    const ON_FLOOR: Vec3 = Vec3::new(-5.0, 0.0, 5.0);
    const OTHER_ON_FLOOR: Vec3 = Vec3::new(5.0, 0.0, 5.0);
    const ON_ISLAND: Vec3 = Vec3::new(6.0, 3.0, -6.0);

    fn build(level: &Level) -> Result<Arena, ArenaError> {
        let markers = ArenaMarkers::from_level(level).expect("a valid marker set");
        Arena::from_level(level, &markers)
    }

    #[test]
    fn arena_meshes_keep_their_gltf_material_names() {
        let mut level = island_level(&[("waypoint_01", ON_FLOOR)]);
        level.meshes[0].material = Some("floor".to_owned());

        let arena = build(&level).expect("the level builds");

        assert_eq!(
            arena.material_names,
            [Some("floor".to_owned()), None],
            "one name per mesh, in mesh order"
        );
    }

    #[test]
    fn a_waypoint_no_spawn_reaches_is_dropped_from_the_route() {
        let level = island_level(&[
            ("waypoint_03", OTHER_ON_FLOOR),
            ("waypoint_02", ON_ISLAND),
            ("waypoint_01", ON_FLOOR),
        ]);

        let arena = build(&level).expect("two waypoints are reachable");

        let spawn = arena.enemy_spawns[0];
        assert!(
            arena.nav.path(spawn, ON_ISLAND).is_none(),
            "the island must be unreachable for this test to mean anything"
        );
        assert_eq!(arena.route, [ON_FLOOR, OTHER_ON_FLOOR]);
    }

    #[test]
    fn dropping_a_waypoint_warns_with_its_name() {
        let level = island_level(&[
            ("waypoint_01", ON_FLOOR),
            ("waypoint_02", ON_ISLAND),
            ("waypoint_03", OTHER_ON_FLOOR),
        ]);

        let log = logged(|| {
            build(&level).expect("two waypoints are reachable");
        });

        assert!(log.contains("WARN"), "{log}");
        assert!(log.contains("waypoint_02"), "{log}");
        assert!(!log.contains("waypoint_01"), "{log}");
        assert!(!log.contains("waypoint_03"), "{log}");
    }

    #[test]
    fn a_route_with_every_waypoint_reachable_is_kept_whole_and_silent() {
        let level = island_level(&[("waypoint_02", OTHER_ON_FLOOR), ("waypoint_01", ON_FLOOR)]);

        let mut arena = None;
        let log = logged(|| arena = Some(build(&level).expect("both are reachable")));

        assert_eq!(arena.expect("built").route, [ON_FLOOR, OTHER_ON_FLOOR]);
        assert!(!log.contains("WARN"), "{log}");
    }

    #[test]
    fn with_enemy_spawns_unreachable_waypoints_are_an_error() {
        let level = island_level(&[("waypoint_01", ON_ISLAND)]);

        let error = build(&level).unwrap_err();

        assert!(
            matches!(error, ArenaError::NoReachableWaypoint),
            "{error:?}"
        );
    }

    #[test]
    fn waypoints_are_not_checked_when_there_are_no_enemy_spawns() {
        let mut level = island_level(&[("waypoint_01", ON_ISLAND)]);
        level.markers.retain(|m| m.name != "enemy_spawn_01");

        let arena = build(&level).expect("nothing walks the route");

        assert_eq!(arena.route, [ON_ISLAND]);
    }

    /// A 20 m floor, a player spawn, a dummy and one `control_NN` marker per entry of
    /// `controls`: its name, its `action` property (if any) and where it stands.
    fn control_level(controls: &[(&str, Option<&str>, Vec3)]) -> Level {
        let mut markers = vec![
            marker("player_spawn", Vec3::new(-5.0, 0.0, -5.0)),
            marker("dummy_01", Vec3::new(-5.0, 0.0, 5.0)),
        ];
        for &(name, action, at) in controls {
            let mut control = marker(name, at);
            if let Some(action) = action {
                control
                    .properties
                    .insert("action".to_owned(), action.to_owned());
            }
            markers.push(control);
        }
        Level {
            scatter: None,
            meshes: vec![LevelMesh {
                mesh: box_mesh(Vec3::new(-10.0, -1.0, -10.0), Vec3::new(10.0, 0.0, 10.0)),
                material: None,
                paint: MeshPaint::Unpainted,
            }],
            markers,
        }
    }

    /// The error loading `level` ends in, from either stage.
    fn refusal(level: &Level) -> ArenaError {
        match ArenaMarkers::from_level(level) {
            Err(error) => error,
            Ok(markers) => match Arena::from_level(level, &markers) {
                Err(error) => error,
                Ok(_) => panic!("the level loaded, but it should have been refused"),
            },
        }
    }

    #[test]
    fn a_control_naming_an_unknown_action_is_refused() {
        let level = control_level(&[
            ("control_01", Some("next_wave"), Vec3::new(3.0, 0.0, 3.0)),
            ("control_02", Some("open_door"), Vec3::new(-3.0, 0.0, 3.0)),
        ]);

        let error = refusal(&level);

        assert!(
            matches!(&error, ArenaError::BadControl { marker } if marker == "control_02"),
            "{error:?}"
        );
        assert!(error.to_string().contains("control_02"), "{error}");
    }

    #[test]
    fn a_control_with_no_action_is_refused() {
        let level = control_level(&[
            ("control_01", Some("next_wave"), Vec3::new(3.0, 0.0, 3.0)),
            ("control_02", None, Vec3::new(-3.0, 0.0, 3.0)),
        ]);

        let error = refusal(&level);

        assert!(
            matches!(&error, ArenaError::BadControl { marker } if marker == "control_02"),
            "{error:?}"
        );
        assert!(error.to_string().contains("control_02"), "{error}");
    }

    #[test]
    fn a_control_marker_gives_a_collider_tagged_with_its_index() {
        let level = control_level(&[
            ("control_01", Some("next_wave"), Vec3::new(3.0, 0.0, 3.0)),
            ("control_02", Some("next_wave"), Vec3::new(-3.0, 0.0, 3.0)),
        ]);
        let markers = ArenaMarkers::from_level(&level).expect("a valid marker set");
        let arena = Arena::from_level(&level, &markers).expect("the controls are valid");

        let world = arena.physics_world();
        let strike = |x: f32| {
            world.cast_ray(&RayQuery {
                origin: Vec3::new(x, 0.6, 0.0),
                direction: Vec3::Z,
                max_distance: 20.0,
                ignore: None,
            })
        };
        let (first, second) = (strike(3.0), strike(-3.0));

        assert_eq!(arena.controls.len(), 2);
        assert!(
            arena
                .controls
                .iter()
                .all(|control| control.action == ControlAction::NextWave)
        );
        let first = first.expect("the first post stops the ray");
        let second = second.expect("the second post stops the ray");
        assert_eq!(SurfaceTag::try_from(first.tag), Ok(SurfaceTag::Control(0)));
        assert_eq!(SurfaceTag::try_from(second.tag), Ok(SurfaceTag::Control(1)));
        assert!(
            (first.distance - 2.8).abs() < 1e-2,
            "a 0.4 m post stands on the marker: {first:?}"
        );
    }

    #[test]
    fn the_shipped_arena_has_a_next_wave_control() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");

        let arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");

        assert!(
            arena
                .controls
                .iter()
                .any(|control| control.action == ControlAction::NextWave),
            "{} controls",
            arena.controls.len()
        );
    }

    /// [`control_level`] with, per `(name, properties, position)` entry, a control marker
    /// carrying exactly those properties.
    type PropertyControl<'a> = (&'a str, &'a [(&'a str, &'a str)], Vec3);

    fn property_level(controls: &[PropertyControl]) -> Level {
        let mut level = control_level(&[]);
        for &(name, properties, at) in controls {
            let mut control = marker(name, at);
            for &(key, value) in properties {
                control.properties.insert(key.to_owned(), value.to_owned());
            }
            level.markers.push(control);
        }
        level
    }

    const GIVE_MAGAZINE: &[(&str, &str)] = &[("action", "give"), ("item", "mag_rifle")];

    fn give_of(item: &str, count: u32) -> ControlAction {
        ControlAction::Give {
            item: ItemId::new(item),
            count: std::num::NonZeroU32::new(count).expect("a test count is positive"),
        }
    }

    #[test]
    fn a_give_control_loads_with_its_item_and_count() {
        let level = property_level(&[
            ("control_01", GIVE_MAGAZINE, Vec3::new(3.0, 0.0, 3.0)),
            (
                "control_02",
                &[
                    ("action", "give"),
                    ("item", "round_rifle_ap"),
                    ("count", "2"),
                ],
                Vec3::new(-3.0, 0.0, 3.0),
            ),
            (
                "control_03",
                &[("action", "next_wave")],
                Vec3::new(0.0, 0.0, 3.0),
            ),
        ]);

        let arena = build(&level).expect("the controls are valid");

        let actions: Vec<ControlAction> = arena.controls.iter().map(|c| c.action.clone()).collect();
        assert_eq!(
            actions,
            [
                give_of("mag_rifle", 1),
                give_of("round_rifle_ap", 2),
                ControlAction::NextWave
            ]
        );
    }

    #[test]
    fn a_give_control_without_item_or_with_count_zero_is_refused() {
        let bad: [(&str, &[(&str, &str)]); 4] = [
            ("no item", &[("action", "give")]),
            (
                "count zero",
                &[("action", "give"), ("item", "mag_rifle"), ("count", "0")],
            ),
            (
                "count not a number",
                &[("action", "give"), ("item", "mag_rifle"), ("count", "lots")],
            ),
            (
                "count negative",
                &[("action", "give"), ("item", "mag_rifle"), ("count", "-2")],
            ),
        ];

        for (why, properties) in bad {
            let level = property_level(&[
                ("control_01", GIVE_MAGAZINE, Vec3::new(3.0, 0.0, 3.0)),
                ("control_02", properties, Vec3::new(-3.0, 0.0, 3.0)),
            ]);

            let error = refusal(&level);

            assert!(
                matches!(&error, ArenaError::BadControl { marker } if marker == "control_02"),
                "{why}: {error:?}"
            );
            assert!(error.to_string().contains("control_02"), "{why}: {error}");
        }
    }

    #[test]
    fn a_give_control_with_a_padded_item_or_a_signed_count_is_refused() {
        let bad: [&[(&str, &str)]; 3] = [
            &[("action", "give"), ("item", "   ")],
            &[("action", "give"), ("item", " mag_rifle")],
            &[("action", "give"), ("item", "mag_rifle"), ("count", "+2")],
        ];

        for properties in bad {
            let level = property_level(&[("control_01", properties, Vec3::new(3.0, 0.0, 3.0))]);

            let error = refusal(&level);

            assert!(
                matches!(&error, ArenaError::BadControl { marker } if marker == "control_01"),
                "{properties:?}: {error:?}"
            );
        }
    }

    #[test]
    fn a_level_lists_the_distinct_items_its_controls_give_in_id_order() {
        let level = property_level(&[
            (
                "control_01",
                &[("action", "give"), ("item", "round_rifle_ap")],
                Vec3::new(3.0, 0.0, 3.0),
            ),
            ("control_02", GIVE_MAGAZINE, Vec3::new(1.0, 0.0, 3.0)),
            (
                "control_03",
                &[
                    ("action", "give"),
                    ("item", "round_rifle_ap"),
                    ("count", "4"),
                ],
                Vec3::new(-1.0, 0.0, 3.0),
            ),
            (
                "control_04",
                &[("action", "next_wave")],
                Vec3::new(-3.0, 0.0, 3.0),
            ),
        ]);

        let arena = build(&level).expect("the controls are valid");

        assert_eq!(
            arena.give_items(),
            [ItemId::new("mag_rifle"), ItemId::new("round_rifle_ap")]
        );
        assert!(
            build(&control_level(&[]))
                .expect("no controls")
                .give_items()
                .is_empty()
        );
    }

    #[test]
    fn the_shipped_arena_has_the_three_spawners() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");

        let arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");

        let mut gives: Vec<(String, u32)> = arena
            .controls
            .iter()
            .filter_map(|control| match &control.action {
                ControlAction::Give { item, count } => Some((item.to_string(), count.get())),
                ControlAction::NextWave
                | ControlAction::SaveCheckpoint
                | ControlAction::ReturnToCheckpoint => None,
            })
            .collect();
        gives.sort();
        assert_eq!(
            gives,
            [
                ("mag_rifle".to_owned(), 1),
                ("round_rifle_ap".to_owned(), 1),
                ("round_rifle_ball".to_owned(), 1),
            ]
        );
        assert_eq!(
            arena.give_items(),
            [
                ItemId::new("mag_rifle"),
                ItemId::new("round_rifle_ap"),
                ItemId::new("round_rifle_ball"),
            ]
        );
    }

    /// The kind of each shipped item, as a short name, by id.
    fn shipped_kinds() -> BTreeMap<String, &'static str> {
        let roots = moho_core::content::ContentRoots::base(&crate::content_root())
            .expect("the shipped content folder");
        let items = moho_core::content::load_kind::<searchlight_rules::ItemDef>(&roots, "items")
            .expect("the shipped items.toml loads");
        crate::test_support::shipped_item_ids()
            .into_iter()
            .map(|id| {
                let kind = match &items.require(&id).expect("a listed item is defined").kind {
                    searchlight_rules::ItemKind::Weapon(_) => "weapon",
                    searchlight_rules::ItemKind::Magazine(_) => "magazine",
                    searchlight_rules::ItemKind::Round(_) => "round",
                    searchlight_rules::ItemKind::Rig(_)
                    | searchlight_rules::ItemKind::Backpack(_) => "gear",
                    searchlight_rules::ItemKind::Plain => "supply",
                };
                (id, kind)
            })
            .collect()
    }

    /// The spawn and every give post of the shipped proving ground with its item, by row then
    /// column (z then x).
    fn proving_ground_posts() -> (Vec3, Vec<(Vec3, String)>) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/proving_ground.glb");
        let (_, markers) = load(&path).expect("the shipped proving ground loads");
        let mut posts: Vec<(Vec3, String)> = markers
            .controls
            .iter()
            .filter_map(
                |marker| match ControlAction::from_properties(&marker.properties)? {
                    ControlAction::Give { item, .. } => Some((marker.position, item.to_string())),
                    ControlAction::NextWave
                    | ControlAction::SaveCheckpoint
                    | ControlAction::ReturnToCheckpoint => None,
                },
            )
            .collect();
        posts.sort_by(|a, b| a.0.z.total_cmp(&b.0.z).then(a.0.x.total_cmp(&b.0.x)));
        (markers.player_spawn.position, posts)
    }

    #[test]
    fn the_proving_ground_posts_stand_in_rows_one_metre_apart() {
        let (_, posts) = proving_ground_posts();
        let kinds = shipped_kinds();
        let mut rows: Vec<(f32, Vec<(f32, &str)>)> = Vec::new();
        for (position, item) in &posts {
            let kind = kinds
                .get(item)
                .unwrap_or_else(|| panic!("a post names {item}, which the catalogue lacks"));
            match rows.last_mut() {
                Some((z, row)) if (*z - position.z).abs() < 0.01 => row.push((position.x, kind)),
                _ => rows.push((position.z, vec![(position.x, kind)])),
            }
        }

        assert!(!rows.is_empty(), "the proving ground has no armoury");
        let row_kinds: Vec<Vec<&str>> = rows
            .iter()
            .map(|(_, row)| row.iter().map(|&(_, kind)| kind).collect())
            .collect();
        for (z, row) in &rows {
            for pair in row.windows(2) {
                assert!(
                    (pair[1].0 - pair[0].0 - 1.0).abs() < 0.01,
                    "row at z = {z}: posts {} m apart, not 1",
                    pair[1].0 - pair[0].0
                );
            }
        }
        for pair in rows.windows(2) {
            assert!(
                (pair[1].0 - pair[0].0 - 2.0).abs() < 0.01,
                "rows at z = {} and {} are not 2 m apart",
                pair[0].0,
                pair[1].0
            );
        }
        for kinds_in_row in &row_kinds {
            assert!(
                kinds_in_row.iter().all(|kind| *kind == kinds_in_row[0]),
                "a row mixes kinds: {kinds_in_row:?}"
            );
        }
        let mut row_names: Vec<&str> = row_kinds.iter().map(|row| row[0]).collect();
        row_names.sort_unstable();
        row_names.dedup();
        assert_eq!(
            row_names.len(),
            row_kinds.len(),
            "one row per kind, but kinds repeat across rows: {row_kinds:?}"
        );
    }

    #[test]
    fn the_proving_ground_posts_stand_behind_the_firing_line_within_walking_distance() {
        let (spawn, posts) = proving_ground_posts();

        assert!(!posts.is_empty(), "the proving ground has no armoury");
        for (position, item) in &posts {
            assert!(
                position.z < spawn.z && position.x > spawn.x,
                "{item} at {position:?} is not behind the firing line, east of the spawn"
            );
            assert!(
                (position.x - spawn.x).hypot(position.z - spawn.z) <= 15.0,
                "{item} at {position:?} is more than 15 m from the spawn"
            );
        }
    }

    /// A 20 m floor, a player spawn and one marker per `(name, position, rotation)` entry.
    fn camera_level(cameras: &[(&str, Vec3, Quat)]) -> Level {
        let mut level = control_level(&[]);
        for &(name, position, rotation) in cameras {
            let mut camera = marker(name, position);
            camera.rotation = rotation;
            level.markers.push(camera);
        }
        level
    }

    fn assert_close(actual: Vec3, expected: Vec3, what: &str) {
        assert!(
            (actual - expected).length() < 1e-5,
            "{what}: {actual} is not {expected}"
        );
    }

    #[test]
    fn menu_cameras_are_read_in_suffix_order_with_their_facing() {
        let level = camera_level(&[
            ("menu_camera_2", Vec3::new(2.0, 1.7, 0.0), Quat::IDENTITY),
            (
                "menu_camera_10",
                Vec3::new(10.0, 1.7, 0.0),
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
            ),
            (
                "menu_camera_1",
                Vec3::new(1.0, 1.7, 0.0),
                Quat::from_rotation_x(std::f32::consts::FRAC_PI_6),
            ),
        ]);

        let arena = build(&level).expect("the level builds");

        let eyes: Vec<Vec3> = arena.menu_cameras.iter().map(|c| c.eye).collect();
        assert_eq!(
            eyes,
            [
                Vec3::new(1.0, 1.7, 0.0),
                Vec3::new(2.0, 1.7, 0.0),
                Vec3::new(10.0, 1.7, 0.0)
            ],
            "numeric order of the suffix, not file order or text order"
        );
        assert_close(
            arena.menu_cameras[0].forward,
            Vec3::new(0.0, -0.5, 0.866_025_4),
            "pitched down 30 degrees",
        );
        assert_close(arena.menu_cameras[1].forward, Vec3::Z, "no turn");
        assert_close(arena.menu_cameras[2].forward, Vec3::X, "turned 90 degrees");
    }

    #[test]
    fn a_menu_cameras_roll_does_not_change_where_it_looks() {
        let level = camera_level(&[(
            "menu_camera_1",
            Vec3::new(0.0, 1.7, 0.0),
            Quat::from_rotation_z(1.0),
        )]);

        let arena = build(&level).expect("the level builds");

        assert_close(arena.menu_cameras[0].forward, Vec3::Z, "a rolled camera");
    }

    #[test]
    fn a_repeated_menu_camera_suffix_is_refused() {
        let level = camera_level(&[
            ("menu_camera_1", Vec3::ZERO, Quat::IDENTITY),
            ("menu_camera_2", Vec3::ZERO, Quat::IDENTITY),
            ("menu_camera_01", Vec3::ZERO, Quat::IDENTITY),
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::BadMenuCamera { marker } if marker == "menu_camera_01"),
            "{error:?}"
        );
        assert!(error.to_string().contains("menu_camera_01"), "{error}");
    }

    #[test]
    fn a_menu_camera_with_a_non_numeric_suffix_is_refused() {
        let level = camera_level(&[
            ("menu_camera_1", Vec3::ZERO, Quat::IDENTITY),
            ("menu_camera_north", Vec3::ZERO, Quat::IDENTITY),
        ]);

        let error = ArenaMarkers::from_level(&level).unwrap_err();

        assert!(
            matches!(&error, ArenaError::BadMenuCamera { marker } if marker == "menu_camera_north"),
            "{error:?}"
        );
    }

    #[test]
    fn a_level_without_menu_cameras_loads_with_none() {
        let level = camera_level(&[]);

        let arena = build(&level).expect("menu cameras are optional");

        assert!(arena.menu_cameras.is_empty());
    }

    #[test]
    fn the_shipped_arena_has_three_menu_cameras() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");

        let arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");

        assert_eq!(arena.menu_cameras.len(), 3);
        for camera in &arena.menu_cameras {
            assert!(
                (camera.forward.length() - 1.0).abs() < 1e-4,
                "{camera:?} does not face a unit direction"
            );
        }
        let eyes: Vec<Vec3> = arena.menu_cameras.iter().map(|c| c.eye).collect();
        assert!(
            eyes.iter()
                .enumerate()
                .all(|(i, a)| eyes[..i].iter().all(|b| a != b)),
            "the three views must differ: {eyes:?}"
        );
    }

    #[test]
    fn the_shipped_proving_ground_has_no_menu_cameras() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/proving_ground.glb");
        let (level, markers) = load(&path).expect("the shipped proving ground loads");

        let arena = Arena::from_level(&level, &markers).expect("the proving ground builds");

        assert!(arena.menu_cameras.is_empty());
    }

    /// A `mirror_NN` marker at `position` turned by `rotation`, with a `width` and `height`
    /// extra where given.
    fn mirror_marker(
        name: &str,
        position: Vec3,
        rotation: Quat,
        width: Option<&str>,
        height: Option<&str>,
    ) -> LevelMarker {
        let mut mirror = marker(name, position);
        mirror.rotation = rotation;
        mirror.world = Mat4::from_rotation_translation(rotation, position);
        for (key, value) in [("width", width), ("height", height)] {
            if let Some(value) = value {
                mirror.properties.insert(key.to_owned(), value.to_owned());
            }
        }
        mirror
    }

    /// A 20 m floor, a player spawn and the given mirror markers.
    fn mirror_level(mirrors: Vec<LevelMarker>) -> Level {
        let mut level = control_level(&[]);
        level.markers.extend(mirrors);
        level
    }

    fn assert_plane(plane: &ReflectivePlane, origin: Vec3, normal: Vec3, up: Vec3, half: [f32; 2]) {
        assert_eq!(plane.kind(), ReflectiveKind::Mirror);
        assert_close(plane.origin(), origin, "origin");
        assert_close(plane.normal(), normal, "normal");
        assert_close(plane.up(), up, "up");
        assert!(
            (plane.half_extents()[0] - half[0]).abs() < 1e-5
                && (plane.half_extents()[1] - half[1]).abs() < 1e-5,
            "half extents {:?} are not {half:?}",
            plane.half_extents()
        );
    }

    #[test]
    fn mirror_markers_are_sorted_into_their_own_kind() {
        let level = mirror_level(vec![
            mirror_marker("mirror_01", Vec3::X, Quat::IDENTITY, Some("1"), Some("1")),
            mirror_marker("mirror_02", Vec3::Y, Quat::IDENTITY, Some("1"), Some("1")),
        ]);

        let markers = ArenaMarkers::from_level(&level).expect("a valid marker set");

        let names: Vec<&str> = markers.mirrors.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(names, ["mirror_01", "mirror_02"]);
        assert_eq!(markers.dummies.len(), 1, "no mirror is a dummy");
        assert!(markers.controls.is_empty());
    }

    #[test]
    fn a_mirror_marker_becomes_a_plane_from_its_pose_and_size() {
        let level = mirror_level(vec![
            mirror_marker(
                "mirror_01",
                Vec3::new(1.0, 2.0, 3.0),
                Quat::from_rotation_y(std::f32::consts::FRAC_PI_2),
                Some("4.0"),
                Some("3.0"),
            ),
            mirror_marker(
                "mirror_02",
                Vec3::new(-2.0, 1.0, 0.5),
                Quat::from_rotation_y(std::f32::consts::PI),
                Some("1.0"),
                Some("0.5"),
            ),
        ]);

        let arena = build(&level).expect("both mirrors are sized");

        assert_eq!(arena.mirrors.len(), 2);
        assert_plane(
            &arena.mirrors[0],
            Vec3::new(1.0, 2.0, 3.0),
            Vec3::X,
            Vec3::Y,
            [2.0, 1.5],
        );
        assert_plane(
            &arena.mirrors[1],
            Vec3::new(-2.0, 1.0, 0.5),
            Vec3::NEG_Z,
            Vec3::Y,
            [0.5, 0.25],
        );
    }

    #[test]
    fn a_pitched_mirror_takes_its_up_from_the_marker_rotation() {
        let level = mirror_level(vec![mirror_marker(
            "mirror_01",
            Vec3::new(0.0, 3.0, 0.0),
            Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
            Some("2.0"),
            Some("2.0"),
        )]);

        let arena = build(&level).expect("the mirror is sized");

        assert_plane(
            &arena.mirrors[0],
            Vec3::new(0.0, 3.0, 0.0),
            Vec3::Y,
            Vec3::NEG_Z,
            [1.0, 1.0],
        );
    }

    #[test]
    fn a_mirror_without_a_size_is_an_error_naming_it() {
        let cases = [
            ("no width", None, Some("3.0")),
            ("no height", Some("5.0"), None),
            ("no size", None, None),
            ("text width", Some("wide"), Some("3.0")),
            ("text height", Some("5.0"), Some("tall")),
            ("zero width", Some("0"), Some("3.0")),
            ("negative height", Some("5.0"), Some("-3.0")),
            ("not a number", Some("NaN"), Some("3.0")),
        ];
        for (what, width, height) in cases {
            let level = mirror_level(vec![
                mirror_marker(
                    "mirror_01",
                    Vec3::new(1.0, 2.0, 3.0),
                    Quat::IDENTITY,
                    Some("5.0"),
                    Some("3.0"),
                ),
                mirror_marker(
                    "mirror_02",
                    Vec3::new(1.0, 2.0, 6.0),
                    Quat::IDENTITY,
                    width,
                    height,
                ),
            ]);

            let error = refusal(&level);

            assert!(
                matches!(&error, ArenaError::BadReflectiveMarker { marker } if marker == "mirror_02"),
                "{what}: {error:?}"
            );
            assert!(error.to_string().contains("mirror_02"), "{what}: {error}");
        }
    }

    #[test]
    fn the_shipped_arena_has_a_mirror_on_a_screen_wall() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");
        let arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");

        assert_eq!(arena.mirrors.len(), 1, "one test mirror");
        let mirror = &arena.mirrors[0];
        assert_plane(
            mirror,
            Vec3::new(3.5, 2.0, 11.74),
            Vec3::NEG_Z,
            Vec3::Y,
            [2.5, 1.5],
        );
        let to_player = arena.player_spawn - mirror.origin();
        assert!(
            mirror.normal().dot(to_player) > 0.0,
            "the mirror faces the player spawn"
        );
        let world = arena.physics_world();
        let behind = |at: Vec3| {
            world.cast_ray(&RayQuery {
                origin: at,
                direction: -mirror.normal(),
                max_distance: 1.0,
                ignore: None,
            })
        };
        for (what, at) in std::iter::once(("centre", mirror.origin()))
            .chain(mirror.corners().into_iter().map(|c| ("corner", c)))
        {
            let hit = behind(at).unwrap_or_else(|| panic!("{what} {at:?}: no wall behind"));
            assert!(
                (hit.distance - 0.01).abs() < 2e-3,
                "{what} {at:?}: the wall is {} m behind, not 1 cm",
                hit.distance
            );
            assert_eq!(SurfaceTag::try_from(hit.tag), Ok(SurfaceTag::World));
        }
    }

    #[test]
    fn water_markers_are_sorted_into_their_own_kind() {
        let level = mirror_level(vec![
            mirror_marker("mirror_01", Vec3::X, Quat::IDENTITY, Some("1"), Some("1")),
            mirror_marker("water_01", Vec3::Y, Quat::IDENTITY, Some("1"), Some("1")),
            mirror_marker("water_02", Vec3::Z, Quat::IDENTITY, Some("1"), Some("1")),
        ]);

        let markers = ArenaMarkers::from_level(&level).expect("a valid marker set");

        let water: Vec<&str> = markers.water.iter().map(|m| m.name.as_str()).collect();
        let mirrors: Vec<&str> = markers.mirrors.iter().map(|m| m.name.as_str()).collect();
        assert_eq!(water, ["water_01", "water_02"]);
        assert_eq!(mirrors, ["mirror_01"], "water is not a mirror");
        assert_eq!(markers.dummies.len(), 1, "no water is a dummy");
    }

    #[test]
    fn a_water_marker_becomes_a_default_look_plane_from_its_pose_and_size() {
        let level = mirror_level(vec![
            mirror_marker(
                "mirror_01",
                Vec3::new(1.0, 2.0, 3.0),
                Quat::IDENTITY,
                Some("1.0"),
                Some("1.0"),
            ),
            mirror_marker(
                "water_01",
                Vec3::new(-11.0, 0.9, -15.0),
                Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
                Some("6.0"),
                Some("4.0"),
            ),
        ]);

        let arena = build(&level).expect("the water is sized");

        assert_eq!(arena.mirrors.len(), 1, "the mirror stays a mirror");
        assert_eq!(arena.water.len(), 1);
        let pool = &arena.water[0];
        assert_eq!(pool.kind(), ReflectiveKind::Water(WaterLook::default()));
        assert_close(pool.origin(), Vec3::new(-11.0, 0.9, -15.0), "origin");
        assert_close(pool.normal(), Vec3::Y, "normal");
        assert_close(pool.up(), Vec3::NEG_Z, "up");
        assert!(
            (pool.half_extents()[0] - 3.0).abs() < 1e-5
                && (pool.half_extents()[1] - 2.0).abs() < 1e-5,
            "half extents {:?}",
            pool.half_extents()
        );
    }

    #[test]
    fn a_reflective_marker_without_a_size_is_an_error_naming_it() {
        let cases = [
            ("no width", None, Some("3.0")),
            ("no height", Some("5.0"), None),
            ("no size", None, None),
            ("text width", Some("wide"), Some("3.0")),
            ("text height", Some("5.0"), Some("tall")),
            ("zero width", Some("0"), Some("3.0")),
            ("negative height", Some("5.0"), Some("-3.0")),
            ("not a number", Some("NaN"), Some("3.0")),
        ];
        for prefix in ["mirror", "water"] {
            for (what, width, height) in cases {
                let good = format!("{prefix}_01");
                let bad = format!("{prefix}_02");
                let level = mirror_level(vec![
                    mirror_marker(
                        &good,
                        Vec3::new(1.0, 2.0, 3.0),
                        Quat::IDENTITY,
                        Some("5.0"),
                        Some("3.0"),
                    ),
                    mirror_marker(
                        &bad,
                        Vec3::new(1.0, 2.0, 6.0),
                        Quat::IDENTITY,
                        width,
                        height,
                    ),
                ]);

                let error = refusal(&level);

                assert!(
                    matches!(&error, ArenaError::BadReflectiveMarker { marker } if *marker == bad),
                    "{prefix} {what}: {error:?}"
                );
                assert!(error.to_string().contains(&bad), "{prefix} {what}: {error}");
            }
        }
    }

    #[test]
    fn the_shipped_arena_has_a_water_surface_over_the_pool() {
        let (level, markers) = load(&shipped_arena()).expect("the shipped arena loads");
        let arena = Arena::from_level(&level, &markers).expect("the shipped arena builds");

        assert_eq!(arena.water.len(), 1, "one test pool");
        let pool = &arena.water[0];
        assert_eq!(pool.kind(), ReflectiveKind::Water(WaterLook::default()));
        assert_close(pool.origin(), Vec3::new(-11.0, 0.9, -15.0), "origin");
        assert_close(pool.normal(), Vec3::Y, "normal");
        assert_close(pool.up(), Vec3::NEG_Z, "up");
        assert!(
            (pool.half_extents()[0] - 3.0).abs() < 1e-5
                && (pool.half_extents()[1] - 2.0).abs() < 1e-5,
            "a 6 by 4 m pool, half extents {:?}",
            pool.half_extents()
        );
        let world = arena.physics_world();
        let ground_below = |what: &str, x: f32, z: f32| {
            let hit = world
                .cast_ray(&RayQuery {
                    origin: Vec3::new(x, 2.0, z),
                    direction: Vec3::NEG_Y,
                    max_distance: 5.0,
                    ignore: None,
                })
                .unwrap_or_else(|| panic!("{what}: nothing below ({x}, {z})"));
            2.0 - hit.distance
        };
        for (what, x, z, top) in [
            ("the deep middle is the arena floor", -11.0, -15.0, 0.0),
            ("the shelf along the long side", -8.5, -15.0, 0.75),
            ("the shelf along the short side", -11.0, -13.5, 0.75),
            ("the rim", -7.85, -15.0, 1.0),
            ("outside the rim", -7.0, -15.0, 0.0),
        ] {
            let ground = ground_below(what, x, z);
            assert!(
                (ground - top).abs() < 2e-3,
                "{what}: the ground is {ground} m high, not {top} m"
            );
        }
    }

    #[test]
    fn control_mesh_ids_are_distinct_per_control() {
        let ids: Vec<WorldMeshId> = (0..4).map(control_mesh_id).collect();

        for (i, a) in ids.iter().enumerate() {
            for b in &ids[i + 1..] {
                assert_ne!(a, b);
            }
        }
        assert_ne!(control_mesh_id(0), arena_mesh_id(0));
    }

    #[test]
    fn flight_bounds_enclose_every_mesh_with_the_margin() {
        let arena = crate::test_support::arena_with(
            &[(Vec3::new(10.0, 0.0, 20.0), Vec3::new(12.0, 30.0, 40.0))],
            Vec3::ZERO,
            &[],
            &[],
        );

        let bounds = arena.flight_bounds();

        assert_eq!(FLIGHT_MARGIN, 100.0);
        assert_eq!(bounds.min, Vec3::new(-130.0, -101.0, -130.0));
        assert_eq!(bounds.max, Vec3::new(130.0, 130.0, 140.0));
        for mesh in &arena.meshes {
            for &[x, y, z] in mesh.positions() {
                assert!(bounds.contains(Vec3::new(x, y, z)), "{x} {y} {z}");
            }
        }
    }

    #[test]
    fn level_meshes_become_colliders_tagged_world() {
        let level = Level {
            scatter: None,
            meshes: vec![LevelMesh {
                mesh: box_mesh(Vec3::new(-1.0, 0.0, 4.0), Vec3::new(1.0, 2.0, 5.0)),
                material: None,
                paint: MeshPaint::Unpainted,
            }],
            markers: Vec::new(),
        };

        let mut world = physics_world(&level);
        world.step(1.0 / 60.0);
        let hit = world.cast_ray(&RayQuery {
            origin: Vec3::new(0.0, 1.0, 0.0),
            direction: Vec3::Z,
            max_distance: 20.0,
            ignore: None,
        });

        let hit = hit.expect("the box stops the ray");
        assert_eq!(SurfaceTag::try_from(hit.tag), Ok(SurfaceTag::World));
        assert!((hit.distance - 4.0).abs() < 1e-3, "{hit:?}");
    }
}

#[cfg(test)]
mod shipped_cover_tests {
    use std::path::PathBuf;

    use glam::Vec3;
    use moho_physics::RayQuery;

    use super::*;

    /// A standing body's centre, and the eye of a 1.83 m tall character.
    const BODY_HEIGHT: f32 = 0.915;
    const EYE_HEIGHT: f32 = 1.63;
    /// How far out on the shielded side the test rays start.
    const REACH: f32 = 7.0;

    fn shielded_from(marker: &LevelMarker) -> Vec3 {
        let direction = marker
            .properties
            .get("shielded_from")
            .unwrap_or_else(|| panic!("{} has no `shielded_from`", marker.name));
        match direction.as_str() {
            "+x" => Vec3::X,
            "-x" => Vec3::NEG_X,
            "+z" => Vec3::Z,
            "-z" => Vec3::NEG_Z,
            other => panic!("{}: unknown direction `{other}`", marker.name),
        }
    }

    /// The distance at which a ray from `height` above the point `REACH` out on the shielded
    /// side of `cover` first meets geometry on its way to `cover`.
    fn first_obstacle(world: &PhysicsWorld, cover: &LevelMarker, height: f32) -> Option<f32> {
        let toward = shielded_from(cover);
        let origin = cover.position + toward * REACH + Vec3::Y * height;
        world
            .cast_ray(&RayQuery {
                origin,
                direction: -toward,
                max_distance: REACH,
                ignore: None,
            })
            .map(|hit| hit.distance)
    }

    fn shipped() -> (PhysicsWorld, ArenaMarkers) {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/arena.glb");
        let (level, markers) = load(&path).expect("the shipped arena loads");
        (physics_world(&level), markers)
    }

    #[test]
    fn a_cover_point_stops_a_body_height_ray_and_lets_an_eye_height_ray_over() {
        let (world, markers) = shipped();

        for cover in &markers.covers {
            let at_body = first_obstacle(&world, cover, BODY_HEIGHT);
            let at_eye = first_obstacle(&world, cover, EYE_HEIGHT);

            assert!(
                at_body.is_some(),
                "{}: body height ray is not stopped",
                cover.name
            );
            assert_eq!(at_eye, None, "{}: eye height ray is stopped", cover.name);
        }
    }

    #[test]
    fn every_marker_stands_on_the_floor() {
        let (world, markers) = shipped();
        let all = markers
            .dummies
            .iter()
            .chain(&markers.enemy_spawns)
            .chain(&markers.waypoints)
            .chain(&markers.covers)
            .chain(std::iter::once(&markers.player_spawn));

        for marker in all {
            let down = world.cast_ray(&RayQuery {
                origin: marker.position + Vec3::Y,
                direction: Vec3::NEG_Y,
                max_distance: 2.0,
                ignore: None,
            });

            let hit = down.unwrap_or_else(|| panic!("{}: no floor below", marker.name));
            assert!(
                (hit.distance - 1.0).abs() < 1e-3,
                "{}: {hit:?}",
                marker.name
            );
        }
    }
}
