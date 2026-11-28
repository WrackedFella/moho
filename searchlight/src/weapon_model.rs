//! The weapon models the game uses, and a check that says whether a weapon is one it can use.

use std::fmt;
use std::path::{Path, PathBuf};

use glam::Vec3;
use moho_core::assets::{AssetError, AssetRoots};
use moho_level::{LevelError, Model, ModelNode, load_model};
use thiserror::Error;

/// One weapon's model files, as asset names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponModel {
    /// The weapon's name.
    pub name: &'static str,
    /// The gun, as an asset name.
    pub gun: &'static str,
    /// The gun's magazine, as an asset name.
    pub magazine: &'static str,
}

/// The weapons the game ships, in the order the check walks them.
pub const WEAPONS: [WeaponModel; 3] = [
    WeaponModel {
        name: "rifle",
        gun: "weapons/rifle/rifle.glb",
        magazine: "weapons/rifle/magazine.glb",
    },
    WeaponModel {
        name: "smg",
        gun: "weapons/smg/smg.glb",
        magazine: "weapons/smg/magazine.glb",
    },
    WeaponModel {
        name: "pistol",
        gun: "weapons/pistol/pistol.glb",
        magazine: "weapons/pistol/magazine.glb",
    },
];

/// The band a gun's longest side must lie in, as (min, max) metres.
const GUN_SIZE: (f32, f32) = (0.1, 2.0);

/// The band a magazine's longest side must lie in, as (min, max) metres.
const MAGAZINE_SIZE: (f32, f32) = (0.02, 0.6);

/// The names that mark a collision node.
const COLLISION_NODES: [&str; 4] = ["col_box", "col_sphere", "col_capsule", "col_cylinder"];

/// How far the muzzle's +Z axis may lean from the model's +Z, in degrees.
const MUZZLE_CONE_DEGREES: f32 = 10.0;

/// What the check found in one weapon the game can use.
#[derive(Debug)]
struct WeaponFound {
    name: &'static str,
    gun: PathBuf,
    magazine: PathBuf,
    points: [(&'static str, Vec3); 5],
    length: f32,
    seat: Vec3,
    reach: f32,
}

/// What the check found in weapons the game can use.
#[derive(Debug)]
pub struct WeaponReport {
    weapons: Vec<WeaponFound>,
}

impl fmt::Display for WeaponReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (at, weapon) in self.weapons.iter().enumerate() {
            if at > 0 {
                writeln!(f)?;
            }
            writeln!(f, "{}: {}", weapon.name, weapon.gun.display())?;
            writeln!(f, "  magazine: {}", weapon.magazine.display())?;
            for (point, position) in &weapon.points {
                writeln!(
                    f,
                    "  {point} at ({:.2}, {:.2}, {:.2}) m",
                    position.x, position.y, position.z
                )?;
            }
            writeln!(f, "  length {:.2} m", weapon.length)?;
            write!(
                f,
                "  magazine attach lands at ({:.2}, {:.2}, {:.2}) m, reaching {:.2} m below grip_r",
                weapon.seat.x, weapon.seat.y, weapon.seat.z, weapon.reach
            )?;
        }
        Ok(())
    }
}

/// Why a weapon is one the game can't use; each variant names the asset file.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum WeaponModelError {
    /// No folder holds the file.
    #[error("{file}: {source}")]
    Resolve {
        /// The asset name.
        file: &'static str,
        /// Why it did not resolve.
        source: AssetError,
    },
    /// The loader refused the file.
    #[error("{file}: {source}")]
    Load {
        /// The asset name.
        file: &'static str,
        /// What the loader said.
        source: LevelError,
    },
    /// A required point is missing.
    #[error("{file}: no point named {point}")]
    MissingPoint {
        /// The asset name.
        file: &'static str,
        /// The point's name.
        point: &'static str,
    },
    /// The muzzle is not ahead of `grip_r` or leans more than the cone from +Z.
    #[error(
        "{file}: the muzzle must lie ahead of grip_r and point within {MUZZLE_CONE_DEGREES} degrees of +Z"
    )]
    MuzzleBackward {
        /// The asset name.
        file: &'static str,
    },
    /// The model has no mesh.
    #[error("{file}: no mesh")]
    NoMesh {
        /// The asset name.
        file: &'static str,
    },
    /// The longest side is outside the band.
    #[error("{file}: the size {length:.2} m is outside {min} to {max} m")]
    Size {
        /// The asset name.
        file: &'static str,
        /// The longest side, in metres.
        length: f32,
        /// The band's lower end, in metres.
        min: f32,
        /// The band's upper end, in metres.
        max: f32,
    },
    /// The model does not have exactly one usable collision node.
    #[error(
        "{file}: the collision must be exactly one node with a finite positive scale, found {found}"
    )]
    Collision {
        /// The asset name.
        file: &'static str,
        /// How many collision nodes the model has.
        found: usize,
    },
    /// A node's rest transform is mirrored.
    #[error("{file}: the mirror on node {node}")]
    Mirrored {
        /// The asset name.
        file: &'static str,
        /// The mirrored node's name, or its index when it has none.
        node: String,
    },
}

/// Checks the gun and magazine of every weapon `assets` resolves.
///
/// # Errors
/// [`WeaponModelError`] naming the file and the fault.
pub fn check(assets: &AssetRoots) -> Result<WeaponReport, WeaponModelError> {
    let weapons = WEAPONS
        .iter()
        .map(|weapon| check_weapon(assets, weapon))
        .collect::<Result<_, _>>()?;
    Ok(WeaponReport { weapons })
}

fn resolve(assets: &AssetRoots, file: &'static str) -> Result<PathBuf, WeaponModelError> {
    assets
        .resolve(Path::new(file))
        .map_err(|source| WeaponModelError::Resolve { file, source })
}

fn load(file: &'static str, path: &Path) -> Result<Model, WeaponModelError> {
    load_model(path).map_err(|source| WeaponModelError::Load { file, source })
}

fn check_weapon(
    assets: &AssetRoots,
    weapon: &WeaponModel,
) -> Result<WeaponFound, WeaponModelError> {
    let gun_path = resolve(assets, weapon.gun)?;
    let magazine_path = resolve(assets, weapon.magazine)?;
    let gun = load(weapon.gun, &gun_path)?;
    let magazine = load(weapon.magazine, &magazine_path)?;

    let points = GunPoints::find(weapon.gun, &gun)?;
    check_muzzle(weapon.gun, &points)?;
    let length = check_part(weapon.gun, &gun, GUN_SIZE)?;
    check_part(weapon.magazine, &magazine, MAGAZINE_SIZE)?;
    let attach = required(weapon.magazine, &magazine, "attach")?;
    check_not_mirrored(weapon.gun, &gun)?;
    check_not_mirrored(weapon.magazine, &magazine)?;

    let (seat, reach) = seated_magazine(&points, attach, &magazine);
    Ok(WeaponFound {
        name: weapon.name,
        gun: gun_path,
        magazine: magazine_path,
        points: points
            .named()
            .map(|(name, node)| (name, node.rest.translation.into())),
        length,
        seat,
        reach,
    })
}

/// The node called `point`, or the error naming the file that lacks it.
fn required<'a>(
    file: &'static str,
    model: &'a Model,
    point: &'static str,
) -> Result<&'a ModelNode, WeaponModelError> {
    model
        .node(point)
        .ok_or(WeaponModelError::MissingPoint { file, point })
}

/// The five points every gun carries.
struct GunPoints<'a> {
    grip_r: &'a ModelNode,
    grip_l: &'a ModelNode,
    muzzle: &'a ModelNode,
    sight: &'a ModelNode,
    magazine: &'a ModelNode,
}

impl<'a> GunPoints<'a> {
    fn find(file: &'static str, gun: &'a Model) -> Result<Self, WeaponModelError> {
        Ok(Self {
            grip_r: required(file, gun, "grip_r")?,
            grip_l: required(file, gun, "grip_l")?,
            muzzle: required(file, gun, "muzzle")?,
            sight: required(file, gun, "sight")?,
            magazine: required(file, gun, "magazine")?,
        })
    }

    /// The points by name, in the order the report lists them.
    fn named(&self) -> [(&'static str, &'a ModelNode); 5] {
        [
            ("grip_r", self.grip_r),
            ("grip_l", self.grip_l),
            ("muzzle", self.muzzle),
            ("sight", self.sight),
            ("magazine", self.magazine),
        ]
    }
}

/// The muzzle lies ahead of the grip and points within the cone around +Z.
fn check_muzzle(file: &'static str, points: &GunPoints) -> Result<(), WeaponModelError> {
    let muzzle = points.muzzle.rest;
    let ahead = muzzle.translation.z > points.grip_r.rest.translation.z;
    let along = muzzle.transform_vector3(Vec3::Z).normalize_or_zero().z;
    if ahead && along >= MUZZLE_CONE_DEGREES.to_radians().cos() {
        Ok(())
    } else {
        Err(WeaponModelError::MuzzleBackward { file })
    }
}

/// The model-space points of every mesh at rest.
fn mesh_points(model: &Model) -> Vec<Vec3> {
    model
        .meshes()
        .iter()
        .flat_map(|mesh| {
            let rest = model.nodes()[mesh.node].rest;
            mesh.mesh
                .positions()
                .iter()
                .map(move |&p| rest.transform_point3(Vec3::from(p)))
        })
        .collect()
}

/// A gun or magazine has a mesh of a size inside `band` and one collision node; returns the
/// longest side.
fn check_part(
    file: &'static str,
    model: &Model,
    band: (f32, f32),
) -> Result<f32, WeaponModelError> {
    let length = check_size(file, model, band)?;
    check_collision(file, model)?;
    Ok(length)
}

/// The longest side of the rest-pose bounds, which must lie inside `min` to `max`.
fn check_size(
    file: &'static str,
    model: &Model,
    (min, max): (f32, f32),
) -> Result<f32, WeaponModelError> {
    let points = mesh_points(model);
    if points.is_empty() {
        return Err(WeaponModelError::NoMesh { file });
    }
    let (low, high) = points.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(low, high), &p| (low.min(p), high.max(p)),
    );
    let length = (high - low).max_element();
    if (min..=max).contains(&length) {
        Ok(length)
    } else {
        Err(WeaponModelError::Size {
            file,
            length,
            min,
            max,
        })
    }
}

/// Exactly one collision node, with a finite positive scale.
fn check_collision(file: &'static str, model: &Model) -> Result<(), WeaponModelError> {
    let collisions: Vec<&ModelNode> = model
        .nodes()
        .iter()
        .filter(|node| {
            node.name
                .as_deref()
                .is_some_and(|name| COLLISION_NODES.contains(&name))
        })
        .collect();
    let scaled = collisions.iter().all(|node| {
        let (scale, _, _) = node.local.to_scale_rotation_translation();
        scale.is_finite() && scale.min_element() > 0.0
    });
    if collisions.len() == 1 && scaled {
        Ok(())
    } else {
        Err(WeaponModelError::Collision {
            file,
            found: collisions.len(),
        })
    }
}

/// No node's rest transform has a negative determinant.
fn check_not_mirrored(file: &'static str, model: &Model) -> Result<(), WeaponModelError> {
    for (at, node) in model.nodes().iter().enumerate() {
        if node.rest.matrix3.determinant() < 0.0 {
            let node = node.name.clone().unwrap_or_else(|| format!("#{at}"));
            return Err(WeaponModelError::Mirrored { file, node });
        }
    }
    Ok(())
}

/// Where the magazine's `attach` lands in the gun's frame, and how far below `grip_r` the
/// seated magazine's lowest point reaches.
fn seated_magazine(points: &GunPoints, attach: &ModelNode, magazine: &Model) -> (Vec3, f32) {
    let seat = points.magazine.rest * attach.rest.inverse();
    let lowest = mesh_points(magazine)
        .into_iter()
        .map(|p| seat.transform_point3(p).y)
        .fold(f32::MAX, f32::min);
    let reach = points.grip_r.rest.translation.y - lowest;
    (points.magazine.rest.translation.into(), reach)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use glam::{Affine3A, Vec3};
    use moho_core::assets::AssetRoots;
    use moho_level::{Model, load_model};
    use serde_json::json;
    use tempfile::TempDir;

    use super::*;
    use crate::assets_root;
    use crate::test_support::Gltf;

    const RIFLE: &str = WEAPONS[0].gun;
    const RIFLE_MAGAZINE: &str = WEAPONS[0].magazine;
    const SMG: &str = WEAPONS[1].gun;
    const POINTS: [&str; 5] = ["grip_r", "grip_l", "muzzle", "sight", "magazine"];

    impl Gltf {
        /// The node carrying the first mesh that is not a collision node.
        fn mesh_node(&self) -> usize {
            self.json["nodes"]
                .as_array()
                .expect("nodes")
                .iter()
                .position(|node| {
                    node.get("mesh").is_some()
                        && !node["name"].as_str().unwrap_or("").starts_with("col_")
                })
                .expect("fixture has a mesh node")
        }

        fn set_translation(&mut self, name: &str, translation: [f64; 3]) {
            let node = self.node(name);
            self.json["nodes"][node]["translation"] = json!(translation);
        }

        /// Multiplies the scale of every scene root by `factor`.
        fn scale_roots(&mut self, factor: f64) {
            let roots: Vec<usize> = self.json["scenes"][0]["nodes"]
                .as_array()
                .expect("scene nodes")
                .iter()
                .map(|root| root.as_u64().expect("node index") as usize)
                .collect();
            for root in roots {
                let scale = self.json["nodes"][root]
                    .get("scale")
                    .and_then(|scale| scale.as_array())
                    .map_or([1.0; 3], |scale| {
                        [0, 1, 2].map(|axis| scale[axis].as_f64().expect("scale number"))
                    });
                self.json["nodes"][root]["scale"] = json!(scale.map(|axis| axis * factor));
            }
        }

        /// Adds a mesh-less root node named `name`.
        fn add_root(&mut self, name: &str) {
            let nodes = self.json["nodes"].as_array_mut().expect("nodes");
            let at = nodes.len();
            nodes.push(json!({ "name": name }));
            self.json["scenes"][0]["nodes"]
                .as_array_mut()
                .expect("scene nodes")
                .push(json!(at));
        }

        fn remove_meshes(&mut self) {
            for node in self.json["nodes"].as_array_mut().expect("nodes") {
                node.as_object_mut().expect("node object").remove("mesh");
            }
        }
    }

    /// An art folder holding copies of the placeholder `files`, `edit` applied to each.
    fn art_editing(files: &[&str], edit: impl Fn(&mut Gltf)) -> TempDir {
        let dir = tempfile::tempdir().expect("temp folder");
        for name in files {
            let bytes = fs::read(assets_root().join(name)).expect("placeholder file");
            let mut gltf = Gltf::parse(&bytes);
            edit(&mut gltf);
            let path = dir.path().join(name);
            fs::create_dir_all(path.parent().expect("parent")).expect("art folders");
            fs::write(path, gltf.pack()).expect("art file");
        }
        dir
    }

    fn check_over(folder: Option<&Path>) -> Result<WeaponReport, WeaponModelError> {
        let mut roots = AssetRoots::placeholders(&assets_root()).expect("placeholders");
        if let Some(folder) = folder {
            roots = roots.with_folder(folder).expect("art folder");
        }
        check(&roots)
    }

    /// Asserts the check refuses `folder`, with a message naming `file` and `named`.
    fn assert_refused(folder: &TempDir, file: &str, named: &str) {
        let error = check_over(Some(folder.path())).expect_err("the weapon is refused");

        let message = error.to_string();
        assert!(message.contains(file), "{message}");
        assert!(message.contains(named), "{message}");
    }

    /// The model-space points of every mesh of `model`, at rest.
    fn mesh_points(model: &Model) -> Vec<Vec3> {
        model
            .meshes()
            .iter()
            .flat_map(|mesh| {
                let rest: Affine3A = model.nodes()[mesh.node].rest;
                mesh.mesh
                    .positions()
                    .iter()
                    .map(move |&p| rest.transform_point3(Vec3::from(p)))
            })
            .collect()
    }

    fn rest_of(model: &Model, name: &str) -> Affine3A {
        model.node(name).expect("the node exists").rest
    }

    #[test]
    fn placeholders_pass_on_the_box_weapons() {
        let report = check_over(None).expect("the box weapons pass");

        let shown = report.to_string();
        for weapon in WEAPONS {
            for name in [weapon.gun, weapon.magazine] {
                let source = assets_root().join(name);
                assert!(shown.contains(&source.display().to_string()), "{shown}");
            }
        }
    }

    #[test]
    fn report_names_sources_points_length_and_seat() {
        let art = art_editing(&[RIFLE, RIFLE_MAGAZINE], |_| {});
        let gun_path = art.path().join(RIFLE);
        let gun_at_rest = load_model(&gun_path).expect("the copied rifle loads");
        let magazine = load_model(&art.path().join(RIFLE_MAGAZINE)).expect("the copied magazine");
        let gun_points = mesh_points(&gun_at_rest);
        let length = {
            let (min, max) = gun_points.iter().fold(
                (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
                |(min, max), &p| (min.min(p), max.max(p)),
            );
            (max - min).max_element()
        };
        let seat = rest_of(&gun_at_rest, "magazine") * rest_of(&magazine, "attach").inverse();
        let lowest = mesh_points(&magazine)
            .into_iter()
            .map(|p| seat.transform_point3(p).y)
            .fold(f32::MAX, f32::min);
        let reach = rest_of(&gun_at_rest, "grip_r").translation.y - lowest;
        let seated_at = rest_of(&gun_at_rest, "magazine").translation;

        let report = check_over(Some(art.path())).expect("a usable weapon passes");

        let shown = report.to_string();
        for name in [RIFLE, RIFLE_MAGAZINE] {
            let source = art.path().join(name);
            assert!(shown.contains(&source.display().to_string()), "{shown}");
        }
        let smg_source = assets_root().join(SMG);
        assert!(shown.contains(&smg_source.display().to_string()), "{shown}");
        assert!(
            !shown.contains(&assets_root().join(RIFLE).display().to_string()),
            "{shown}"
        );
        for point in POINTS {
            assert!(shown.contains(point), "{point} in {shown}");
        }
        assert!(shown.contains(&format!("{length:.2}")), "{shown}");
        assert!(shown.contains("below grip_r"), "{shown}");
        assert!(shown.contains(&format!("{reach:.2}")), "{shown}");
        for axis in seated_at.to_array() {
            assert!(shown.contains(&format!("{axis:.2}")), "{axis} in {shown}");
        }
    }

    #[test]
    fn missing_muzzle_is_named() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("muzzle", "barrel_end"));

        assert_refused(&art, RIFLE, "muzzle");
    }

    #[test]
    fn missing_grip_r_is_named() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("grip_r", "grip_right"));

        assert_refused(&art, RIFLE, "grip_r");
    }

    #[test]
    fn missing_magazine_point_is_named() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("magazine", "mag_well"));

        assert_refused(&art, RIFLE, "magazine");
    }

    #[test]
    fn muzzle_turned_back_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| {
            let muzzle = gltf.node("muzzle");
            gltf.json["nodes"][muzzle]["rotation"] = json!([0.0, 1.0, 0.0, 0.0]);
        });

        assert_refused(&art, RIFLE, "muzzle");
    }

    #[test]
    fn rifle_in_centimetres_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| gltf.scale_roots(100.0));

        assert_refused(&art, RIFLE, "the size");
    }

    #[test]
    fn magazine_without_attach_is_named() {
        let art = art_editing(&[RIFLE_MAGAZINE], |gltf| {
            gltf.rename_node("attach", "mount");
        });

        assert_refused(&art, RIFLE_MAGAZINE, "attach");
    }

    #[test]
    fn magazine_without_collision_is_named() {
        let art = art_editing(&[RIFLE_MAGAZINE], |gltf| {
            gltf.rename_node("col_box", "hitbox");
        });

        assert_refused(&art, RIFLE_MAGAZINE, "the collision");
    }

    #[test]
    fn gun_without_collision_is_named() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("col_box", "hitbox"));

        assert_refused(&art, RIFLE, "the collision");
    }

    #[test]
    fn mirrored_node_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| {
            let body = gltf.mesh_node();
            gltf.json["nodes"][body]["scale"] = json!([-1.0, 1.0, 1.0]);
        });

        assert_refused(&art, RIFLE, "the mirror");
    }

    #[test]
    fn muzzle_behind_grip_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| {
            gltf.set_translation("muzzle", [0.0, 0.0, -0.3]);
        });

        assert_refused(&art, RIFLE, "muzzle");
    }

    #[test]
    fn two_collision_nodes_are_refused() {
        let art = art_editing(&[RIFLE], |gltf| gltf.add_root("col_sphere"));

        assert_refused(&art, RIFLE, "the collision");
    }

    #[test]
    fn gun_without_mesh_is_refused() {
        let art = art_editing(&[RIFLE], Gltf::remove_meshes);

        assert_refused(&art, RIFLE, "mesh");
    }

    #[test]
    fn missing_sight_is_named() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("sight", "scope"));

        assert_refused(&art, RIFLE, "sight");
    }

    #[test]
    fn missing_grip_l_is_named() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("grip_l", "grip_left"));

        assert_refused(&art, RIFLE, "grip_l");
    }

    #[test]
    fn mirrored_magazine_is_refused() {
        let art = art_editing(&[RIFLE_MAGAZINE], |gltf| {
            let body = gltf.mesh_node();
            gltf.json["nodes"][body]["scale"] = json!([-1.0, 1.0, 1.0]);
        });

        assert_refused(&art, RIFLE_MAGAZINE, "the mirror");
    }

    #[test]
    fn smg_fault_names_smg_file() {
        let art = art_editing(&[SMG], |gltf| gltf.rename_node("muzzle", "barrel_end"));

        let error = check_over(Some(art.path())).expect_err("the SMG is refused");

        let message = error.to_string();
        assert!(message.contains(SMG), "{message}");
        assert!(message.contains("muzzle"), "{message}");
        assert!(!message.contains(RIFLE), "{message}");
    }

    #[test]
    fn missing_point_is_named_not_echoed() {
        let art = art_editing(&[RIFLE], |gltf| gltf.rename_node("grip_l", "wrist_l"));

        assert_refused(&art, RIFLE, "grip_l");
    }

    /// Rotates the rifle's `muzzle` by `degrees` about Y.
    fn muzzle_turned(degrees: f64) -> TempDir {
        art_editing(&[RIFLE], |gltf| {
            let half = degrees.to_radians() / 2.0;
            let muzzle = gltf.node("muzzle");
            gltf.json["nodes"][muzzle]["rotation"] = json!([0.0, half.sin(), 0.0, half.cos()]);
        })
    }

    #[test]
    fn muzzle_nine_degrees_off_passes() {
        let art = muzzle_turned(9.0);

        let result = check_over(Some(art.path()));

        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn muzzle_eleven_degrees_off_is_refused() {
        let art = muzzle_turned(11.0);

        assert_refused(&art, RIFLE, "muzzle");
    }

    #[test]
    fn gun_over_two_metres_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| gltf.scale_roots(1.9));

        assert_refused(&art, RIFLE, "the size");
    }

    #[test]
    fn gun_just_under_two_metres_passes() {
        let art = art_editing(&[RIFLE], |gltf| gltf.scale_roots(1.8));

        let result = check_over(Some(art.path()));

        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn gun_under_a_tenth_of_a_metre_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| gltf.scale_roots(0.0455));

        assert_refused(&art, RIFLE, "the size");
    }

    #[test]
    fn magazine_over_sixty_centimetres_is_refused_naming_the_magazine() {
        let art = art_editing(&[RIFLE_MAGAZINE], |gltf| gltf.scale_roots(3.5));

        assert_refused(&art, RIFLE_MAGAZINE, "the size");
    }

    #[test]
    fn collision_node_with_zero_scale_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| {
            let collision = gltf.node("col_box");
            gltf.json["nodes"][collision]["scale"] = json!([0.0, 0.0, 0.0]);
        });

        assert_refused(&art, RIFLE, "the collision");
    }

    #[test]
    fn collision_node_with_negative_scale_is_the_collision_not_the_mirror() {
        let art = art_editing(&[RIFLE], |gltf| {
            let collision = gltf.node("col_box");
            gltf.json["nodes"][collision]["scale"] = json!([-0.1, 0.1, 0.1]);
        });

        let error = check_over(Some(art.path())).expect_err("the weapon is refused");

        let message = error.to_string();
        assert!(message.contains("the collision"), "{message}");
        assert!(!message.contains("the mirror"), "{message}");
    }

    #[test]
    fn muzzle_level_with_grip_is_refused() {
        let art = art_editing(&[RIFLE], |gltf| {
            gltf.set_translation("muzzle", [0.0, 0.06, 0.0]);
        });

        assert_refused(&art, RIFLE, "muzzle");
    }

    fn assert_line(shown: &str, line: &str) {
        assert!(
            shown.lines().any(|shown| shown == line),
            "{line} in {shown}"
        );
    }

    #[test]
    fn report_lines_for_the_placeholders_carry_their_values() {
        let report = check_over(None).expect("the box weapons pass");

        let shown = report.to_string();
        for line in [
            "  muzzle at (0.00, 0.06, 0.75) m",
            "  grip_l at (0.00, -0.02, 0.40) m",
            "  sight at (0.00, 0.12, 0.25) m",
            "  magazine at (0.00, 0.00, 0.20) m",
            "  length 1.10 m",
            "  magazine attach lands at (0.00, 0.00, 0.20) m, reaching 0.20 m below grip_r",
            "  muzzle at (0.00, 0.05, 0.50) m",
            "  length 0.60 m",
            "  magazine attach lands at (0.00, 0.00, 0.15) m, reaching 0.18 m below grip_r",
            "  muzzle at (0.00, 0.03, 0.15) m",
            "  length 0.20 m",
            "  magazine attach lands at (0.00, -0.04, -0.02) m, reaching 0.12 m below grip_r",
        ] {
            assert_line(&shown, line);
        }
    }

    #[test]
    fn seat_line_follows_a_moved_magazine_point() {
        let art = art_editing(&[RIFLE], |gltf| {
            gltf.set_translation("magazine", [0.0, -0.05, 0.3]);
        });

        let report = check_over(Some(art.path())).expect("a usable weapon passes");

        let shown = report.to_string();
        assert_line(&shown, "  magazine at (0.00, -0.05, 0.30) m");
        assert_line(
            &shown,
            "  magazine attach lands at (0.00, -0.05, 0.30) m, reaching 0.25 m below grip_r",
        );
    }

    #[test]
    fn placeholder_guns_shrink_from_rifle_to_smg_to_pistol() {
        let report = check_over(None).expect("the box weapons pass");

        let shown = report.to_string();
        let lengths: Vec<f32> = shown
            .lines()
            .filter_map(|line| line.trim().strip_prefix("length "))
            .map(|rest| {
                rest.split_whitespace()
                    .next()
                    .expect("a number")
                    .parse()
                    .expect("a length")
            })
            .collect();
        assert_eq!(lengths.len(), 3, "{shown}");
        assert!(lengths[0] > lengths[1], "{shown}");
        assert!(lengths[1] > lengths[2], "{shown}");
    }
}
