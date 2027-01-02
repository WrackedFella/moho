//! Loading painted ground: the weight maps a level's materials carry, read back by name.

use std::path::Path;
use std::sync::Arc;

use glam::Vec3;
use image::ExtendedColorType;
use moho_level::{
    GroundPaint, Level, LevelError, LevelErrorKind, MAX_GROUNDS, MeshPaint, level_hash, load,
};
use serde_json::{Value, json};

use crate::support::paint::{
    PAINT_UVS, PaintModel, PaintPrim, ground_names, lost_material, paint_material, write_glb,
    write_gltf,
};
use crate::support::textured::{ImageData, jpeg_solid, png, png_rgba};

const TOLERANCE: f32 = 0.01;

type Pixel = [u8; 4];

const GRASS: Pixel = [255, 0, 0, 0];
const DIRT: Pixel = [0, 255, 0, 0];
const STONE: Pixel = [0, 0, 255, 0];
const SAND: Pixel = [0, 0, 0, 255];
const BLANK: Pixel = [0, 0, 0, 0];

fn embedded(size: [u32; 2], pixels: &[Pixel]) -> ImageData {
    ImageData::Embedded(png_rgba(size, pixels))
}

fn grounds_json(count: usize) -> Value {
    json!(ground_names(count))
}

/// Three grounds, painted by a 2x1 base map: left pixel grass, right pixel dirt.
fn three_grounds() -> PaintModel {
    PaintModel {
        prims: vec![PaintPrim::painted(0)],
        materials: vec![paint_material(
            "ground",
            grounds_json(3),
            Some((0, 1)),
            None,
        )],
        images: vec![embedded([2, 1], &[GRASS, DIRT])],
    }
}

/// One quad of a material `ground` with a single base image of the given bytes and grounds.
fn with_base(grounds: Value, base: ImageData) -> PaintModel {
    PaintModel {
        prims: vec![PaintPrim::painted(0)],
        materials: vec![paint_material("ground", grounds, Some((0, 1)), None)],
        images: vec![base],
    }
}

/// Eight grounds in a 4x2 layout: the top row of patches is grounds 1 to 4 in the base map,
/// the bottom row grounds 5 to 8 in the emissive map.
fn eight_grounds() -> PaintModel {
    let base = [GRASS, DIRT, STONE, SAND, BLANK, BLANK, BLANK, BLANK];
    let emissive = [BLANK, BLANK, BLANK, BLANK, GRASS, DIRT, STONE, SAND];
    PaintModel {
        prims: vec![PaintPrim::painted(0)],
        materials: vec![paint_material(
            "ground",
            grounds_json(8),
            Some((0, 1)),
            Some((1, 1)),
        )],
        images: vec![embedded([4, 2], &base), embedded([4, 2], &emissive)],
    }
}

fn load_ok(path: &Path) -> Level {
    load(path).expect("level loads")
}

fn painted(level: &Level, mesh: usize) -> &Arc<GroundPaint> {
    match &level.meshes[mesh].paint {
        MeshPaint::Painted(paint) => paint,
        other => panic!("mesh {mesh} should be painted, is {other:?}"),
    }
}

fn weights(level: &Level, mesh: usize, triangle: usize, point: [f32; 3]) -> Vec<(String, f32)> {
    let paint = painted(level, mesh);
    paint
        .weights_at(&level.meshes[mesh].mesh, triangle, Vec3::from(point))
        .expect("the triangle exists and the mesh has paint uvs")
        .iter()
        .map(|(name, weight)| (name.to_owned(), weight))
        .collect()
}

#[track_caller]
fn assert_weights(all: &[(String, f32)], expected: &[(&str, f32)]) {
    for (ground, want) in expected {
        let got = all
            .iter()
            .find(|(name, _)| name == ground)
            .unwrap_or_else(|| panic!("no ground `{ground}` in {all:?}"))
            .1;
        assert!(
            (got - want).abs() <= TOLERANCE,
            "{ground} is {got}, expected {want}, within {TOLERANCE}: {all:?}"
        );
    }
}

/// The first triangle of a quad holds points with `x >= z`, the second those with `x < z`.
fn triangle_at(x: f32, z: f32) -> usize {
    usize::from(x < z)
}

#[track_caller]
fn assert_eight_patches(level: &Level) {
    let names = ground_names(8);
    assert_eq!(painted(level, 0).grounds(), names);
    for (row, z) in [0.25_f32, 0.75].into_iter().enumerate() {
        for (column, x) in [0.125_f32, 0.375, 0.625, 0.875].into_iter().enumerate() {
            let expected = names[row * 4 + column];
            let paint = painted(level, 0);

            let weights = paint
                .weights_at(
                    &level.meshes[0].mesh,
                    triangle_at(x, z),
                    Vec3::new(x, 0.0, z),
                )
                .expect("weights");

            assert_eq!(weights.strongest(), expected, "patch {column},{row}");
            assert!(
                (weights.weight(expected).expect("listed") - 1.0).abs() <= TOLERANCE,
                "patch {column},{row}"
            );
        }
    }
}

#[test]
fn paint_is_read_back_by_ground_name() {
    let (_dir, path) = write_glb(&three_grounds());

    let level = load_ok(&path);

    let mesh = &level.meshes[0];
    assert_eq!(mesh.material.as_deref(), Some("ground"));
    assert_eq!(mesh.mesh.paint_uvs(), Some(&PAINT_UVS[..]));
    assert_eq!(painted(&level, 0).grounds(), ["grass", "dirt", "stone"]);
    let at = weights(&level, 0, 0, [0.5, 0.0, 0.1]);
    assert_weights(&at, &[("grass", 0.5), ("dirt", 0.5), ("stone", 0.0)]);
    let left = weights(&level, 0, 0, [0.05, 0.0, 0.0]);
    assert_weights(&left, &[("grass", 1.0), ("dirt", 0.0), ("stone", 0.0)]);
}

#[test]
fn paint_images_in_a_gltf_bin_read_the_same_as_in_a_glb() {
    let (_dir, path) = write_gltf(&three_grounds());

    let level = load_ok(&path);

    let at = weights(&level, 0, 0, [0.5, 0.0, 0.1]);
    assert_weights(&at, &[("grass", 0.5), ("dirt", 0.5), ("stone", 0.0)]);
}

#[test]
fn eight_grounds_read_from_both_images() {
    let mut model = eight_grounds();
    model.materials[0]["emissiveFactor"] = json!([1.0, 1.0, 1.0]);
    let (_dir, path) = write_glb(&model);

    let level = load_ok(&path);

    assert_eq!(painted(&level, 0).grounds().len(), MAX_GROUNDS);
    assert_eight_patches(&level);
}

#[test]
fn a_missing_emissive_factor_does_not_hide_grounds_five_to_eight() {
    let omitted = eight_grounds();
    assert!(omitted.materials[0].get("emissiveFactor").is_none());
    let mut zeroed = eight_grounds();
    zeroed.materials[0]["emissiveFactor"] = json!([0.0, 0.0, 0.0]);

    for model in [omitted, zeroed] {
        let (_dir, path) = write_glb(&model);

        let level = load_ok(&path);

        assert_eight_patches(&level);
    }
}

#[test]
fn three_grounds_need_no_alpha_channel() {
    let rgb = |pixels: &[[u8; 3]]| png([2, 1], ExtendedColorType::Rgb8, pixels.as_flattened());
    let (_dir, path) = write_glb(&with_base(
        grounds_json(3),
        ImageData::Embedded(rgb(&[[255, 0, 0], [0, 0, 255]])),
    ));

    let level = load_ok(&path);

    let right = weights(&level, 0, 0, [0.95, 0.0, 0.1]);
    assert_weights(&right, &[("grass", 0.0), ("dirt", 0.0), ("stone", 1.0)]);
}

#[test]
fn seven_grounds_need_no_alpha_in_the_emissive_image() {
    // The base map holds four grounds and needs alpha; the emissive map holds three and not.
    let mut emissive = [[0u8, 0, 0]; 8];
    emissive[4 + 2] = [0, 0, 255];
    let mut seven = eight_grounds();
    seven.materials[0]["extras"]["moho_grounds"] = grounds_json(7);
    seven.images[1] = ImageData::Embedded(png(
        [4, 2],
        ExtendedColorType::Rgb8,
        emissive.as_flattened(),
    ));
    let (_dir, path) = write_glb(&seven);

    let level = load_ok(&path);

    assert_eq!(painted(&level, 0).grounds().len(), 7);
    let clay = weights(&level, 0, 1, [0.625, 0.0, 0.75]);
    assert_weights(&clay, &[("clay", 1.0), ("snow", 0.0), ("mud", 0.0)]);
}

#[test]
fn a_png_labelled_as_a_jpeg_still_loads_as_a_png() {
    let (_dir, path) = write_glb(&with_base(
        grounds_json(3),
        ImageData::EmbeddedAs {
            bytes: png_rgba([2, 1], &[GRASS, DIRT]),
            mime: "image/jpeg".into(),
        },
    ));

    let level = load_ok(&path);

    let at = weights(&level, 0, 0, [0.5, 0.0, 0.1]);
    assert_weights(&at, &[("grass", 0.5), ("dirt", 0.5), ("stone", 0.0)]);
}

#[test]
fn a_bad_paint_material_used_only_by_lines_is_ignored() {
    let mut model = three_grounds();
    model
        .materials
        .push(paint_material("broken", json!([]), Some((0, 1)), None));
    model.prims.push(PaintPrim {
        mode: 1,
        ..PaintPrim::painted(1)
    });
    let (_dir, path) = write_glb(&model);

    let level = load_ok(&path);

    assert_eq!(level.meshes.len(), 1);
    assert_eq!(painted(&level, 0).grounds(), ["grass", "dirt", "stone"]);
}

#[test]
fn an_emissive_image_is_ignored_with_four_grounds() {
    let emissive_problems = [
        ImageData::Embedded(jpeg_solid([2, 2], [10, 20, 30])),
        ImageData::Embedded(b"not an image".to_vec()),
        ImageData::dangling("missing.png"),
    ];

    for bad in emissive_problems {
        let mut model = three_grounds();
        model.materials[0]["extras"]["moho_grounds"] = grounds_json(4);
        model.materials[0]["emissiveTexture"] = json!({ "index": 1, "texCoord": 0 });
        model.images.push(bad);
        let (_dir, path) = write_glb(&model);

        let level = load_ok(&path);

        let at = weights(&level, 0, 0, [0.5, 0.0, 0.1]);
        assert_weights(
            &at,
            &[("grass", 0.5), ("dirt", 0.5), ("stone", 0.0), ("sand", 0.0)],
        );
    }
}

#[test]
fn meshes_of_one_material_share_one_paint() {
    let mut model = three_grounds();
    model.prims.push(PaintPrim::painted(0));
    let (_dir, path) = write_glb(&model);

    let level = load_ok(&path);

    assert!(Arc::ptr_eq(painted(&level, 0), painted(&level, 1)));
    let second = weights(&level, 1, 0, [2.5, 0.0, 0.1]);
    assert_weights(&second, &[("grass", 0.5), ("dirt", 0.5)]);
}

#[test]
fn an_unused_bad_paint_material_is_ignored() {
    let mut model = three_grounds();
    model
        .materials
        .push(paint_material("broken", json!([]), Some((1, 1)), None));
    model
        .images
        .push(ImageData::Embedded(jpeg_solid([2, 2], [1, 2, 3])));
    let (_dir, path) = write_glb(&model);

    let level = load_ok(&path);

    assert_eq!(level.meshes.len(), 1);
    assert_eq!(painted(&level, 0).grounds(), ["grass", "dirt", "stone"]);
}

/// Quadrant map: grass and dirt on top, stone and sand below.
fn quadrants() -> ImageData {
    embedded([2, 2], &[GRASS, DIRT, STONE, SAND])
}

#[test]
fn a_mirrored_node_reads_the_same_paint() {
    let mut model = with_base(grounds_json(4), quadrants());
    model.prims.push(PaintPrim {
        mirror: true,
        ..PaintPrim::painted(0)
    });
    let (_dir, path) = write_glb(&model);
    let level = load_ok(&path);

    // The second quad sits at x = 2 mirrored, so local x reaches the world as 2 - x.
    let plain_first = weights(&level, 0, 0, [0.7, 0.0, 0.2]);
    let mirrored_first = weights(&level, 1, 0, [2.0 - 0.7, 0.0, 0.2]);
    let plain_second = weights(&level, 0, 1, [0.2, 0.0, 0.7]);
    let mirrored_second = weights(&level, 1, 1, [2.0 - 0.2, 0.0, 0.7]);

    assert_weights(&plain_first, &[("grass", 0.1), ("dirt", 0.9)]);
    assert_weights(&mirrored_first, &[("grass", 0.1), ("dirt", 0.9)]);
    assert_weights(&plain_second, &[("grass", 0.1), ("stone", 0.9)]);
    assert_weights(&mirrored_second, &[("grass", 0.1), ("stone", 0.9)]);
}

/// Every way paint can be unreadable, with the words its error's reason must contain. The
/// material is always named `ground`.
fn unreadable_cases() -> Vec<(&'static str, PaintModel, &'static str)> {
    let mut cases = list_and_image_cases();
    cases.extend(material_and_uv_cases());
    cases
}

/// The cases about the ground list and the base image's bytes.
fn list_and_image_cases() -> Vec<(&'static str, PaintModel, &'static str)> {
    let png_of = |color, pixels: &[u8], size| ImageData::Embedded(png(size, color, pixels));
    let base = || embedded([2, 1], &[GRASS, DIRT]);
    vec![
        ("empty list", with_base(json!([]), base()), "moho_grounds"),
        (
            "nine names",
            with_base(json!(["a", "b", "c", "d", "e", "f", "g", "h", "i"]), base()),
            "moho_grounds",
        ),
        (
            "a bare name",
            with_base(json!("grass"), base()),
            "moho_grounds",
        ),
        ("numbers", with_base(json!([1, 2]), base()), "moho_grounds"),
        (
            "an empty name",
            with_base(json!(["grass", ""]), base()),
            "moho_grounds",
        ),
        (
            "a repeated ground",
            with_base(json!(["grass", "dirt", "grass"]), base()),
            "grass",
        ),
        (
            "jpeg base",
            with_base(
                grounds_json(3),
                ImageData::Embedded(jpeg_solid([2, 1], [255, 0, 0])),
            ),
            "PNG",
        ),
        (
            "sixteen bits per channel",
            with_base(
                grounds_json(3),
                png_of(ExtendedColorType::Rgba16, &[0; 16], [2, 1]),
            ),
            "16",
        ),
        (
            "greyscale",
            with_base(
                grounds_json(3),
                png_of(ExtendedColorType::L8, &[0, 255], [2, 1]),
            ),
            "RGB",
        ),
        (
            "no alpha for a fourth ground",
            with_base(
                grounds_json(4),
                png_of(ExtendedColorType::Rgb8, &[0; 6], [2, 1]),
            ),
            "alpha",
        ),
        (
            "a weight map beside the level",
            with_base(
                grounds_json(3),
                ImageData::file("weights.png", png_rgba([2, 1], &[GRASS, DIRT])),
            ),
            "embedded",
        ),
        (
            "a weight map that is not there",
            with_base(grounds_json(3), ImageData::dangling("weights.png")),
            "embedded",
        ),
        (
            "a weight map in a data uri",
            with_base(
                grounds_json(3),
                ImageData::dangling("data:image/png;base64,iVBORw0KGgo="),
            ),
            "embedded",
        ),
        (
            "bytes that are not an image",
            with_base(
                grounds_json(3),
                ImageData::Embedded(b"not an image".to_vec()),
            ),
            "PNG",
        ),
    ]
}

/// The cases about the material's images and textures, and the mesh's UVs.
fn material_and_uv_cases() -> Vec<(&'static str, PaintModel, &'static str)> {
    let base = || embedded([2, 1], &[GRASS, DIRT]);
    let mut cases = Vec::new();
    let mut no_base = with_base(grounds_json(3), base());
    no_base.materials[0]["pbrMetallicRoughness"] = json!({});
    cases.push(("no base colour image", no_base, "base colour"));

    let mut first_set = with_base(grounds_json(3), base());
    first_set.materials[0]["pbrMetallicRoughness"]["baseColorTexture"]["texCoord"] = json!(0);
    cases.push(("base map on the first uv set", first_set, "TEXCOORD_1"));

    // The bad quad is mesh 1, behind a good one of the same material.
    let mut no_uvs = with_base(grounds_json(3), base());
    no_uvs.prims.push(PaintPrim {
        uv1: None,
        ..PaintPrim::painted(0)
    });
    cases.push(("no second uv set", no_uvs, "mesh 1"));

    let mut no_uvs_named = with_base(grounds_json(3), base());
    no_uvs_named.prims.push(PaintPrim {
        uv1: None,
        ..PaintPrim::painted(0)
    });
    cases.push(("no second uv set, set named", no_uvs_named, "TEXCOORD_1"));

    let mut not_finite = with_base(grounds_json(3), base());
    not_finite.prims.push(PaintPrim {
        uv1: Some(vec![[0.0, 0.0], [f32::NAN, 0.0], [1.0, 1.0], [0.0, 1.0]]),
        ..PaintPrim::painted(0)
    });
    cases.push(("a uv that is not finite", not_finite, "mesh 1"));

    let mut seven_rgb_base = eight_grounds();
    seven_rgb_base.materials[0]["extras"]["moho_grounds"] = grounds_json(7);
    seven_rgb_base.images[0] = ImageData::Embedded(png(
        [4, 2],
        ExtendedColorType::Rgb8,
        [[0u8, 0, 0]; 8].as_flattened(),
    ));
    cases.push(("seven grounds and an RGB base map", seven_rgb_base, "alpha"));

    let mut no_emissive = eight_grounds();
    no_emissive.materials[0]["extras"]["moho_grounds"] = grounds_json(5);
    no_emissive.materials[0]
        .as_object_mut()
        .expect("material is an object")
        .remove("emissiveTexture");
    cases.push((
        "five grounds and no emissive image",
        no_emissive,
        "emissive",
    ));

    let mut emissive_first_set = eight_grounds();
    emissive_first_set.materials[0]["emissiveTexture"]["texCoord"] = json!(0);
    cases.push((
        "emissive map on the first uv set",
        emissive_first_set,
        "TEXCOORD_1",
    ));

    let mut emissive_jpeg = eight_grounds();
    emissive_jpeg.images[1] = ImageData::Embedded(jpeg_solid([4, 2], [0, 0, 0]));
    cases.push(("jpeg emissive", emissive_jpeg, "PNG"));

    let mut emissive_file = eight_grounds();
    emissive_file.images[1] = ImageData::file("more.png", png_rgba([4, 2], &[BLANK; 8]));
    cases.push(("emissive map beside the level", emissive_file, "embedded"));

    let mut emissive_no_alpha = eight_grounds();
    emissive_no_alpha.images[1] = ImageData::Embedded(png(
        [4, 2],
        ExtendedColorType::Rgb8,
        [[0u8, 0, 0]; 8].as_flattened(),
    ));
    cases.push(("no alpha for an eighth ground", emissive_no_alpha, "alpha"));
    cases
}

fn bad_paint(err: &LevelError) -> (&str, &str) {
    match err.kind() {
        LevelErrorKind::BadPaint { material, reason } => (material, reason),
        other => panic!("expected BadPaint, got {other:?}"),
    }
}

#[test]
fn unreadable_paint_refuses_the_level_naming_the_material() {
    for (label, model, words) in unreadable_cases() {
        let (_dir, path) = write_glb(&model);

        let err = load(&path).expect_err(label);

        let (material, reason) = bad_paint(&err);
        assert_eq!(material, "ground", "{label}");
        assert!(reason.contains(words), "{label}: reason was `{reason}`");
        assert!(err.to_string().contains("ground"), "{label}: {err}");
        assert!(err.to_string().contains(reason), "{label}: {err}");
    }
}

#[test]
fn a_material_without_a_name_is_named_by_its_index() {
    let mut model = three_grounds();
    model
        .materials
        .push(json!({ "extras": { "moho_grounds": ["grass", "dirt"] } }));
    model.prims.push(PaintPrim::painted(1));
    let (_dir, path) = write_glb(&model);

    let err = load(&path).expect_err("no base colour image");

    let (material, reason) = bad_paint(&err);
    assert_eq!(material, "#1");
    assert!(reason.contains("base colour"), "reason was `{reason}`");
}

/// Runs `run` and returns its result with what `tracing` wrote meanwhile.
fn logged<T>(run: impl FnOnce() -> T) -> (T, String) {
    use std::io::Write;
    use std::sync::Mutex;

    struct Sink(Arc<Mutex<Vec<u8>>>);
    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock().expect("log sink").extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let buffer = Arc::new(Mutex::new(Vec::new()));
    let writer = Arc::clone(&buffer);
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || Sink(Arc::clone(&writer)))
        .with_ansi(false)
        .finish();
    let result = tracing::subscriber::with_default(subscriber, run);
    let bytes = buffer.lock().expect("log sink").clone();
    (
        result,
        String::from_utf8(bytes).expect("log output is utf-8"),
    )
}

#[test]
fn lost_paint_loads_unpainted_and_is_reported() {
    let model = PaintModel {
        prims: vec![PaintPrim::painted(0), PaintPrim::painted(0)],
        materials: vec![lost_material("meadow_7", (0, 1))],
        images: vec![embedded([2, 1], &[GRASS, DIRT])],
    };
    let (_dir, path) = write_glb(&model);

    let (level, log) = logged(|| load_ok(&path));

    assert_eq!(level.meshes.len(), 2);
    for mesh in &level.meshes {
        assert!(
            matches!(mesh.paint, MeshPaint::PossiblyLost),
            "{:?}",
            mesh.paint
        );
        assert_eq!(mesh.material.as_deref(), Some("meadow_7"));
        assert!(mesh.mesh.paint_uvs().is_none());
    }
    assert_eq!(
        log.matches("Custom Properties").count(),
        1,
        "log was: {log}"
    );
    let line = log
        .lines()
        .find(|line| line.contains("Custom Properties"))
        .expect("one warning");
    assert!(line.contains("WARN"), "line was: {line}");
    assert!(line.contains("meadow_7"), "line was: {line}");
}

#[test]
fn one_changed_weight_pixel_changes_the_level_hash() {
    let model_with = |second_pixel: Pixel| PaintModel {
        images: vec![embedded([2, 1], &[GRASS, second_pixel])],
        ..three_grounds()
    };
    let (_dir_a, path_a) = write_glb(&model_with(DIRT));
    let (_dir_b, path_b) = write_glb(&model_with(STONE));
    let (_dir_c, path_c) = write_glb(&model_with(DIRT));
    let hash_a = level_hash(&path_a).expect("hashes");

    let hash_b = level_hash(&path_b).expect("hashes");

    assert_ne!(hash_a, hash_b);
    assert_eq!(hash_a, level_hash(&path_c).expect("hashes"));
    let before = weights(&load_ok(&path_a), 0, 0, [0.95, 0.0, 0.1]);
    let after = weights(&load_ok(&path_b), 0, 0, [0.95, 0.0, 0.1]);
    assert_weights(&before, &[("dirt", 1.0), ("stone", 0.0)]);
    assert_weights(&after, &[("dirt", 0.0), ("stone", 1.0)]);
}

#[test]
fn a_level_without_paint_reports_none() {
    let model = PaintModel {
        prims: vec![PaintPrim {
            material: Some(0),
            uv0: Some(PAINT_UVS.to_vec()),
            // A second set for a lightmap, while the base texture stays on the first.
            uv1: Some(PAINT_UVS.to_vec()),
            mirror: false,
            mode: 4,
        }],
        materials: vec![json!({
            "name": "skin",
            "pbrMetallicRoughness": { "baseColorTexture": { "index": 0 } },
        })],
        images: vec![embedded([2, 1], &[GRASS, DIRT])],
    };
    let (_dir, path) = write_glb(&model);

    let (level, log) = logged(|| load_ok(&path));

    let mesh = &level.meshes[0];
    assert!(
        matches!(mesh.paint, MeshPaint::Unpainted),
        "{:?}",
        mesh.paint
    );
    assert_eq!(mesh.material.as_deref(), Some("skin"));
    assert!(mesh.mesh.paint_uvs().is_none());
    assert_eq!(mesh.mesh.uvs(), Some(&PAINT_UVS[..]));
    assert!(!log.contains("Custom Properties"), "log was: {log}");
}

#[test]
fn the_shipped_arena_has_no_paint() {
    let arena = Path::new(env!("CARGO_MANIFEST_DIR")).join("../searchlight/assets/arena.glb");

    let (level, log) = logged(|| load_ok(&arena));

    assert!(!level.meshes.is_empty());
    for (i, mesh) in level.meshes.iter().enumerate() {
        assert!(matches!(mesh.paint, MeshPaint::Unpainted), "mesh {i}");
        assert!(mesh.mesh.paint_uvs().is_none(), "mesh {i}");
    }
    assert!(!log.contains("Custom Properties"), "log was: {log}");
}

#[test]
fn an_emissive_image_without_a_texcoord_is_refused_with_five_grounds() {
    let mut model = eight_grounds();
    model.materials[0]["extras"]["moho_grounds"] = grounds_json(5);
    model.materials[0]["emissiveTexture"] = json!({ "index": 1 });
    let (_dir, path) = write_glb(&model);

    let err = load(&path).expect_err("the emissive image is on the first uv set");

    let (material, reason) = bad_paint(&err);
    assert_eq!(material, "ground");
    assert!(reason.contains("TEXCOORD_1"), "reason was `{reason}`");
}

#[test]
fn two_painted_materials_keep_their_own_paint_around_an_unpainted_mesh() {
    let ash = [0, 255, 0, 0];
    let basalt = [255, 0, 0, 0];
    let model = PaintModel {
        prims: vec![
            PaintPrim::painted(0),
            PaintPrim {
                uv1: None,
                ..PaintPrim::painted(2)
            },
            PaintPrim::painted(1),
        ],
        materials: vec![
            paint_material("meadow", grounds_json(3), Some((0, 1)), None),
            paint_material("rock", json!(["basalt", "ash"]), Some((1, 1)), None),
            json!({ "name": "bare" }),
        ],
        images: vec![
            embedded([2, 1], &[GRASS, DIRT]),
            embedded([2, 1], &[ash, basalt]),
        ],
    };
    let (_dir, path) = write_glb(&model);

    let level = load_ok(&path);

    assert_eq!(painted(&level, 0).grounds(), ["grass", "dirt", "stone"]);
    assert_eq!(painted(&level, 2).grounds(), ["basalt", "ash"]);
    assert!(!Arc::ptr_eq(painted(&level, 0), painted(&level, 2)));
    assert!(matches!(level.meshes[1].paint, MeshPaint::Unpainted));
    assert_eq!(level.meshes[1].material.as_deref(), Some("bare"));
    assert!(level.meshes[1].mesh.paint_uvs().is_none());
    let meadow = weights(&level, 0, 0, [0.95, 0.0, 0.1]);
    assert_weights(&meadow, &[("grass", 0.0), ("dirt", 1.0), ("stone", 0.0)]);
    let rock_left = weights(&level, 2, 0, [4.05, 0.0, 0.0]);
    assert_weights(&rock_left, &[("basalt", 0.0), ("ash", 1.0)]);
    let rock_right = weights(&level, 2, 0, [4.95, 0.0, 0.1]);
    assert_weights(&rock_right, &[("basalt", 1.0), ("ash", 0.0)]);
}

#[test]
fn a_mesh_without_paint_uvs_has_no_weights_from_a_loaded_paint() {
    let (_dir, path) = write_glb(&three_grounds());
    let level = load_ok(&path);
    let bare = moho_render_api::WorldMesh::new(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        vec![[0.0, 1.0, 0.0]; 3],
        vec![1.0; 3],
        vec![[1.0; 3]; 3],
        vec![1.0; 3],
        vec![0; 3],
        vec![0, 1, 2],
    )
    .expect("well-formed triangle");

    let paint = painted(&level, 0);

    assert!(
        paint
            .weights_at(&bare, 0, Vec3::new(0.2, 0.0, 0.2))
            .is_none()
    );
    assert!(
        paint
            .weights_at(&level.meshes[0].mesh, 0, Vec3::new(0.2, 0.0, 0.1))
            .is_some()
    );
}

#[test]
fn a_loaded_single_ground_paint_gives_that_ground_all_the_weight() {
    let mut model = three_grounds();
    model.materials[0]["extras"]["moho_grounds"] = json!(["only"]);
    let (_dir, path) = write_glb(&model);
    let level = load_ok(&path);

    let paint = painted(&level, 0);
    let at = paint
        .weights_at(&level.meshes[0].mesh, 0, Vec3::new(0.95, 0.0, 0.1))
        .expect("weights");

    assert_eq!(paint.grounds(), ["only"]);
    assert_eq!(at.strongest(), "only");
    assert_eq!(at.weight("only"), Some(1.0));
    assert_eq!(at.iter().collect::<Vec<_>>(), [("only", 1.0)]);
}
