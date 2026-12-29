use std::f32::consts::TAU;
use std::fs;
use std::path::{Path, PathBuf};

use crate::support::{Scene, cube_prim, floor_prim, write_glb};
use moho_level::{
    BakedRule, CellCoord, Interaction, LevelErrorKind, LevelHash, ScatterBake, ScatterField,
    ScatterRule, ScatterSurface, level_hash, load, load_pinned,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tempfile::TempDir;

/// The hash of `stone_scene()` written as a glb, with no bake beside it.
const UNBAKED_HASH: &str = "dff62e3299f715d60ac4c3c5a9e6f8d532d18f9ab55aa31ed79ec4c933b8966e";

const SEED: u64 = 17;

/// A 20 m x 20 m floor of "stone" over the four cells around the origin.
fn stone_scene() -> Scene {
    let mut prim = floor_prim(0.0);
    prim.material = Some(0);
    let mut scene = Scene::with_meshes(vec![vec![prim]]);
    scene.materials = vec![Some("stone".into())];
    scene
}

fn rule_json(interaction: &str, density: f32, models: &[&str]) -> Value {
    let pieces: Vec<Value> = models
        .iter()
        .map(|model| json!({ "model": model }))
        .collect();
    json!({
        "material": "stone",
        "density": density,
        "pieces": pieces,
        "size": [0.8, 1.2],
        "interaction": interaction,
    })
}

fn rule_of(value: Value) -> ScatterRule {
    serde_json::from_value(value).expect("fixture rule is valid")
}

fn rocks(interaction: &str) -> ScatterRule {
    rule_of(rule_json(interaction, 0.25, &["rock_a.glb", "rock_b.glb"]))
}

fn sidecar(level: &Path) -> PathBuf {
    level.with_file_name("level.scatter.bake")
}

fn written_level() -> (TempDir, PathBuf) {
    write_glb(&stone_scene())
}

/// Bakes the level at `path` as it is on disk, with the hash of its geometry as the stamp.
fn bake_of(path: &Path, rules: &[(&str, &ScatterRule)], seed: u64) -> ScatterBake {
    let geometry = level_hash(path).expect("hashes");
    let level = load(path).expect("loads");
    ScatterBake::bake(&level, geometry, rules, seed)
}

fn bytes_of(bake: &ScatterBake) -> Vec<u8> {
    postcard::to_allocvec(bake).expect("serialises")
}

fn store(path: &Path, bake: &ScatterBake) {
    fs::write(sidecar(path), bytes_of(bake)).expect("write bake");
}

fn digest_of(sources: &[&[u8]]) -> [u8; 32] {
    let mut framed = Vec::new();
    for source in sources {
        framed.extend_from_slice(&(source.len() as u64).to_le_bytes());
        framed.extend_from_slice(source);
    }
    Sha256::digest(&framed).into()
}

#[test]
fn baking_stores_the_solid_rules_pieces() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    store(&path, &bake);

    let level = load(&path).expect("loads");

    let stored = level.scatter.expect("the level holds its bake");
    assert_eq!(stored, bake);
    assert_eq!(stored.seed, SEED);
    assert_eq!(
        stored.rules,
        vec![BakedRule {
            id: "rocks".into(),
            interaction: Interaction::Solid,
            models: vec!["rock_a.glb".into(), "rock_b.glb".into()],
        }]
    );
    assert!(
        stored.pieces.len() > 40,
        "0.25 pieces/m2 over 400 m2 places about 100, got {}",
        stored.pieces.len()
    );
    for piece in &stored.pieces {
        assert_eq!(piece.rule, 0);
        assert!(piece.piece < 2, "{piece:?}");
        assert!((-10.0..=10.0).contains(&piece.position.x), "{piece:?}");
        assert!((-10.0..=10.0).contains(&piece.position.z), "{piece:?}");
        assert!(piece.position.y.abs() < 1e-5, "{piece:?}");
        assert!((0.0..TAU).contains(&piece.yaw), "{piece:?}");
        assert!((0.8..=1.2).contains(&piece.scale), "{piece:?}");
    }
}

#[test]
fn baked_pieces_are_the_samplers_pieces_for_the_rule() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let cosmetic = rocks("none");

    let bake = bake_of(&path, &[("rocks", &solid)], SEED);

    let level = load(&path).expect("loads");
    let field = ScatterField::new(
        [ScatterSurface {
            key: 0,
            mesh: &level.meshes[0].mesh,
            material: "stone",
        }],
        [("rocks", &cosmetic)],
        SEED,
        1.0,
    );
    let mut expected: Vec<(usize, [u32; 3])> = field
        .place_all()
        .iter()
        .flat_map(|set| {
            set.instances
                .iter()
                .map(|i| (set.piece, i.position.to_array().map(f32::to_bits)))
        })
        .collect();
    let mut baked: Vec<(usize, [u32; 3])> = bake
        .pieces
        .iter()
        .map(|p| {
            (
                usize::from(p.piece),
                p.position.to_array().map(f32::to_bits),
            )
        })
        .collect();
    expected.sort_unstable();
    baked.sort_unstable();
    assert!(!expected.is_empty());
    assert_eq!(baked, expected);
}

#[test]
fn two_bakes_are_byte_identical() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");

    let first = bytes_of(&bake_of(&path, &[("rocks", &solid)], SEED));
    let second = bytes_of(&bake_of(&path, &[("rocks", &solid)], SEED));

    assert_eq!(first, second);
    let decoded: ScatterBake = postcard::from_bytes(&first).expect("decodes");
    assert!(
        !decoded.pieces.is_empty(),
        "a bake of nothing proves nothing"
    );
}

#[test]
fn a_different_seed_bakes_different_pieces() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");

    let first = bake_of(&path, &[("rocks", &solid)], 1);
    let second = bake_of(&path, &[("rocks", &solid)], 2);

    assert_eq!((first.seed, second.seed), (1, 2));
    assert!(!first.pieces.is_empty());
    assert_ne!(first.pieces, second.pieces);
}

#[test]
fn a_moved_piece_fails_the_old_pin() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    store(&path, &bake);
    let old = level_hash(&path).expect("hashes");
    assert!(!bake.pieces.is_empty(), "there is a piece to move");
    assert!(load_pinned(&path, &old).is_ok(), "the untouched bake loads");

    let mut moved: ScatterBake = postcard::from_bytes(&bytes_of(&bake)).expect("decodes");
    moved.pieces[0].position.x += 0.5;
    store(&path, &moved);

    let err = load_pinned(&path, &old).expect_err("refused");
    match err.kind() {
        LevelErrorKind::HashMismatch { expected, found } => {
            assert_eq!(*expected, old);
            assert_eq!(*found, level_hash(&path).expect("hashes"));
            assert_ne!(expected, found);
        }
        kind => panic!("expected a hash mismatch, got {kind:?}"),
    }
}

#[test]
fn a_pinned_load_reads_the_bake() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    store(&path, &bake);
    let pin = level_hash(&path).expect("hashes");

    let level = load_pinned(&path, &pin).expect("loads");

    assert!(!bake.pieces.is_empty());
    assert_eq!(level.scatter, Some(bake));
}

#[test]
fn none_rules_are_not_baked() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let cosmetic = rocks("none");

    let both = bake_of(&path, &[("grass", &cosmetic), ("rocks", &solid)], SEED);
    let only_cosmetic = bake_of(&path, &[("grass", &cosmetic)], SEED);

    let ids: Vec<&str> = both.rules.iter().map(|rule| rule.id.as_str()).collect();
    assert_eq!(ids, ["rocks"]);
    assert!(!both.pieces.is_empty());
    assert!(both.pieces.iter().all(|piece| piece.rule == 0));
    assert!(only_cosmetic.rules.is_empty());
    assert!(only_cosmetic.pieces.is_empty());
}

#[test]
fn soft_and_loose_rules_are_baked_in_id_order() {
    let (_dir, path) = written_level();
    let soft = rocks("soft");
    let loose = rocks("loose");
    let cosmetic = rocks("none");

    let bake = bake_of(
        &path,
        &[
            ("c_cosmetic", &cosmetic),
            ("b_soft", &soft),
            ("a_loose", &loose),
        ],
        SEED,
    );

    let rules: Vec<(&str, Interaction)> = bake
        .rules
        .iter()
        .map(|rule| (rule.id.as_str(), rule.interaction))
        .collect();
    assert_eq!(
        rules,
        [
            ("a_loose", Interaction::Loose),
            ("b_soft", Interaction::Soft)
        ]
    );
    for rule in 0..2u16 {
        assert!(
            bake.pieces.iter().any(|piece| piece.rule == rule),
            "rule {rule} placed nothing"
        );
    }
}

#[test]
fn piece_order_is_cell_then_rule_then_piece() {
    let (_dir, path) = written_level();
    let first = rocks("solid");
    let second = rocks("soft");

    let bake = bake_of(&path, &[("a", &first), ("b", &second)], SEED);

    let key = |piece: &moho_level::BakedPiece| (piece.cell, piece.rule, piece.piece);
    assert!(bake.pieces.len() > 100);
    for pair in bake.pieces.windows(2) {
        assert!(key(&pair[0]) <= key(&pair[1]), "{pair:?}");
    }
    let cells: std::collections::BTreeSet<CellCoord> =
        bake.pieces.iter().map(|piece| piece.cell).collect();
    assert_eq!(cells.len(), 4, "the floor spans four cells");
    for piece in &bake.pieces {
        let cell = CellCoord {
            x: (piece.position.x / 16.0).floor() as i32,
            z: (piece.position.z / 16.0).floor() as i32,
        };
        assert_eq!(piece.cell, cell, "{piece:?}");
    }
}

#[test]
fn a_changed_rule_or_level_makes_the_bake_stale() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let denser = rule_of(rule_json("solid", 0.5, &["rock_a.glb", "rock_b.glb"]));
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    let geometry = level_hash(&path).expect("hashes");
    let (_other_dir, other_path) = write_glb(&Scene::with_meshes(vec![
        vec![floor_prim(0.0)],
        vec![cube_prim()],
    ]));
    let other_geometry = level_hash(&other_path).expect("hashes");

    assert!(!bake.is_stale(&[("rocks", &solid)], &geometry));
    assert!(bake.is_stale(&[("rocks", &denser)], &geometry));
    assert!(bake.is_stale(&[("rocks", &solid)], &other_geometry));
    assert!(bake.is_stale(&[("renamed", &solid)], &geometry));
    assert!(bake.is_stale(&[], &geometry));
}

#[test]
fn a_changed_piece_weight_makes_the_bake_stale() {
    let (_dir, path) = written_level();
    let even = rocks("solid");
    let mut heavy = rule_json("solid", 0.25, &["rock_a.glb", "rock_b.glb"]);
    heavy["pieces"][1]["weight"] = json!(3.0);
    let heavy = rule_of(heavy);
    let bake = bake_of(&path, &[("rocks", &even)], SEED);
    let geometry = level_hash(&path).expect("hashes");

    assert!(!bake.is_stale(&[("rocks", &even)], &geometry));
    assert!(bake.is_stale(&[("rocks", &heavy)], &geometry));
}

#[test]
fn a_cosmetic_rule_does_not_make_the_bake_stale() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let cosmetic = rocks("none");
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    let geometry = level_hash(&path).expect("hashes");

    let stale = bake.is_stale(&[("grass", &cosmetic), ("rocks", &solid)], &geometry);

    assert!(!stale);
    assert!(!bake.pieces.is_empty());
}

#[test]
fn an_unbaked_level_hashes_as_before() {
    let (_dir, path) = written_level();

    let hash = level_hash(&path).expect("hashes");
    let level = load(&path).expect("loads");

    assert_eq!(hash.to_string(), UNBAKED_HASH);
    assert!(level.scatter.is_none());
}

#[test]
fn a_bake_beside_the_level_is_hashed_as_one_more_source() {
    let (_dir, path) = written_level();
    let glb = fs::read(&path).expect("read glb");
    fs::write(sidecar(&path), b"bake bytes").expect("write bake");

    let hash = level_hash(&path).expect("hashes");

    assert_ne!(hash.to_string(), UNBAKED_HASH);
    assert_eq!(hash.as_bytes(), &digest_of(&[&glb, b"bake bytes"]));
}

#[test]
fn an_unknown_version_is_refused() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let mut bake = bake_of(&path, &[("rocks", &solid)], SEED);
    bake.version = 2;
    store(&path, &bake);

    let err = load(&path).expect_err("refused");

    assert!(
        matches!(err.kind(), LevelErrorKind::ScatterBake { .. }),
        "{err}"
    );
    assert_eq!(err.path(), path.as_path());
    let pinned = load_pinned(&path, &level_hash(&path).expect("hashes")).expect_err("refused");
    assert!(
        matches!(pinned.kind(), LevelErrorKind::ScatterBake { .. }),
        "{pinned}"
    );
}

#[test]
fn a_truncated_bake_is_refused() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    assert!(!bake.pieces.is_empty());
    let bytes = bytes_of(&bake);

    for kept in [0, 1, bytes.len() / 2, bytes.len() - 1] {
        fs::write(sidecar(&path), &bytes[..kept]).expect("write bake");

        let err = load(&path).expect_err("refused");

        assert!(
            matches!(err.kind(), LevelErrorKind::ScatterBake { .. }),
            "{kept} bytes kept: {err}"
        );
    }
}

#[test]
fn a_loaded_bake_carries_the_stamp_it_was_made_with() {
    let (_dir, path) = written_level();
    let solid = rocks("solid");
    let geometry: LevelHash = level_hash(&path).expect("hashes");
    let bake = bake_of(&path, &[("rocks", &solid)], SEED);
    store(&path, &bake);

    let level = load(&path).expect("loads");

    let stored = level.scatter.expect("bake");
    assert_eq!(stored.stamp.geometry, geometry);
    assert_ne!(stored.stamp.rules, [0; 32]);
    assert_eq!(stored.version, 1);
}
