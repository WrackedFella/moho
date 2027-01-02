use super::*;
use proptest::prelude::*;

const TOLERANCE: f32 = 0.01;

type Pixel = [u8; 4];

fn names(count: usize) -> Vec<String> {
    [
        "grass", "dirt", "stone", "sand", "snow", "mud", "clay", "moss",
    ][..count]
        .iter()
        .map(|name| (*name).to_owned())
        .collect()
}

fn map(size: [u32; 2], pixels: &[Pixel]) -> Rgba8Image {
    Rgba8Image::new(size, pixels.to_vec()).expect("pixel count matches the size")
}

/// One flat map of `size` holding `pixel` everywhere.
fn flat(size: [u32; 2], pixel: Pixel) -> Rgba8Image {
    map(size, &vec![pixel; (size[0] * size[1]) as usize])
}

/// A unit quad in the XZ plane: corners (0,0,0), (1,0,0), (1,0,1), (0,0,1), triangles
/// `[0, 1, 2]` and `[0, 2, 3]`, whose paint UV is `origin + scale * (x, z)`.
fn quad(origin: f32, scale: f32) -> WorldMesh {
    let corners = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    mesh_from(
        corners.iter().map(|&[x, z]| [x, 0.0, z]).collect(),
        corners
            .iter()
            .map(|&[x, z]| [origin + scale * x, origin + scale * z])
            .collect(),
        vec![0, 1, 2, 0, 2, 3],
    )
}

fn mesh_from(positions: Vec<[f32; 3]>, paint_uvs: Vec<[f32; 2]>, indices: Vec<u32>) -> WorldMesh {
    let n = positions.len();
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; n],
        vec![1.0; n],
        vec![[1.0; 3]; n],
        vec![1.0; n],
        vec![0; n],
        indices,
    )
    .expect("fixture mesh is well formed")
    .with_paint_uvs(paint_uvs)
    .expect("one paint uv per vertex")
}

/// The weights of `paint` on the first triangle of the quad, at the point over (`x`, `z`).
fn at(paint: &GroundPaint, x: f32, z: f32) -> Vec<(String, f32)> {
    let mesh = quad(0.0, 1.0);
    let weights = paint
        .weights_at(&mesh, 0, Vec3::new(x, 0.0, z))
        .expect("the triangle exists and has paint uvs");
    weights
        .iter()
        .map(|(name, weight)| (name.to_owned(), weight))
        .collect()
}

fn weight_of(all: &[(String, f32)], ground: &str) -> f32 {
    all.iter()
        .find(|(name, _)| name == ground)
        .unwrap_or_else(|| panic!("no ground `{ground}` in {all:?}"))
        .1
}

#[track_caller]
fn assert_weights(all: &[(String, f32)], expected: &[(&str, f32)]) {
    assert_eq!(all.len(), expected.len(), "one entry per ground: {all:?}");
    for (ground, want) in expected {
        let got = weight_of(all, ground);
        assert!(
            (got - want).abs() <= TOLERANCE,
            "{ground} is {got}, expected {want}, within {TOLERANCE}: {all:?}"
        );
    }
}

#[test]
fn overlapping_strokes_share_the_point() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [255, 255, 0, 255]), None);

    let weights = at(&paint, 0.6, 0.3);

    assert_weights(&weights, &[("grass", 0.5), ("dirt", 0.5), ("stone", 0.0)]);
}

#[test]
fn equal_grounds_give_the_first_listed() {
    let pixels = flat([1, 1], [128, 128, 0, 255]);
    let grass_first = GroundPaint::from_maps(names(3), pixels.clone(), None);
    let mut swapped = names(3);
    swapped.swap(0, 1);
    let dirt_first = GroundPaint::from_maps(swapped, pixels, None);
    let mesh = quad(0.0, 1.0);
    let point = Vec3::new(0.6, 0.0, 0.3);

    let first = grass_first.weights_at(&mesh, 0, point).expect("weights");
    let second = dirt_first.weights_at(&mesh, 0, point).expect("weights");

    assert_eq!(first.strongest(), "grass");
    assert_eq!(second.strongest(), "dirt");
}

#[test]
fn the_strongest_ground_is_the_heaviest_one() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [10, 20, 200, 255]), None);
    let mesh = quad(0.0, 1.0);

    let weights = paint
        .weights_at(&mesh, 0, Vec3::new(0.6, 0.0, 0.3))
        .expect("weights");

    assert_eq!(weights.strongest(), "stone");
}

#[test]
fn an_unpainted_point_is_the_first_ground() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [0, 0, 0, 0]), None);

    let weights = at(&paint, 0.6, 0.3);

    assert_weights(&weights, &[("grass", 1.0), ("dirt", 0.0), ("stone", 0.0)]);
}

#[test]
fn a_soft_stroke_fades_into_the_first_ground() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [0, 64, 0, 255]), None);

    let weights = at(&paint, 0.6, 0.3);

    assert_weights(&weights, &[("grass", 0.75), ("dirt", 0.25), ("stone", 0.0)]);
}

#[test]
fn an_unnamed_channel_has_no_weight() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [0, 0, 255, 255]), None);
    let mesh = quad(0.0, 1.0);

    let weights = paint
        .weights_at(&mesh, 0, Vec3::new(0.6, 0.0, 0.3))
        .expect("weights");

    assert_weights(
        &weights
            .iter()
            .map(|(name, weight)| (name.to_owned(), weight))
            .collect::<Vec<_>>(),
        &[("grass", 0.0), ("dirt", 0.0), ("stone", 1.0)],
    );
    assert_eq!(weights.strongest(), "stone");
}

#[test]
fn a_second_map_holds_grounds_five_to_eight() {
    let first = flat([1, 1], [0, 0, 0, 0]);
    let second = flat([1, 1], [0, 0, 0, 255]);
    let paint = GroundPaint::from_maps(names(8), first, Some(second));

    let weights = at(&paint, 0.6, 0.3);

    assert_eq!(weights.len(), 8);
    assert_weights(
        &weights,
        &[
            ("grass", 0.0),
            ("dirt", 0.0),
            ("stone", 0.0),
            ("sand", 0.0),
            ("snow", 0.0),
            ("mud", 0.0),
            ("clay", 0.0),
            ("moss", 1.0),
        ],
    );
}

#[test]
fn weights_blend_between_pixel_centres() {
    // The left pixel holds dirt and stone at full strength, the right one nothing. Blending
    // the raw values gives 0.5 each halfway; sharing out before blending would give 0.25.
    let paint = GroundPaint::from_maps(
        names(3),
        map([2, 1], &[[0, 255, 255, 255], [0, 0, 0, 255]]),
        None,
    );

    let halfway = at(&paint, 0.5, 0.1);
    let three_quarters = at(&paint, 0.625, 0.1);
    let centre = at(&paint, 0.25, 0.1);

    assert_weights(&halfway, &[("grass", 0.0), ("dirt", 0.5), ("stone", 0.5)]);
    assert_weights(
        &three_quarters,
        &[("grass", 0.5), ("dirt", 0.25), ("stone", 0.25)],
    );
    assert_weights(&centre, &[("grass", 0.0), ("dirt", 0.5), ("stone", 0.5)]);
}

#[test]
fn the_border_pixel_holds_to_the_edge() {
    // Top row is v = 0, left column is u = 0. One ground per corner pixel.
    let paint = GroundPaint::from_maps(
        names(4),
        map(
            [2, 2],
            &[
                [255, 0, 0, 0],
                [0, 255, 0, 0],
                [0, 0, 255, 0],
                [0, 0, 0, 255],
            ],
        ),
        None,
    );
    let mesh = quad(0.0, 1.0);
    let at_corner = |triangle: usize, x: f32, z: f32| {
        paint
            .weights_at(&mesh, triangle, Vec3::new(x, 0.0, z))
            .expect("weights")
            .strongest()
            .to_owned()
    };

    assert_eq!(at_corner(0, 0.0, 0.0), "grass");
    assert_eq!(at_corner(0, 1.0, 0.0), "dirt");
    assert_eq!(at_corner(1, 0.0, 1.0), "stone");
    assert_eq!(at_corner(0, 1.0, 1.0), "sand");
    let edge = at(&paint, 0.9, 0.0);
    assert_weights(
        &edge,
        &[("grass", 0.0), ("dirt", 1.0), ("stone", 0.0), ("sand", 0.0)],
    );

    // A partial-strength border pixel: extrapolating past the edge would give more dirt.
    let half_dirt = [[0, 128, 0, 0], [0, 0, 0, 0]];
    let wide = GroundPaint::from_maps(names(3), map([2, 1], &half_dirt), None);
    let tall = GroundPaint::from_maps(names(3), map([1, 2], &half_dirt), None);
    let left_edge = at(&wide, 0.0, 0.0);
    let top_edge = at(&tall, 0.0, 0.0);
    assert_weights(
        &left_edge,
        &[("grass", 0.498), ("dirt", 0.502), ("stone", 0.0)],
    );
    assert_weights(
        &top_edge,
        &[("grass", 0.498), ("dirt", 0.502), ("stone", 0.0)],
    );
}

#[test]
fn maps_of_different_sizes_agree_on_position() {
    // First map 2x1: left pixel grass, right pixel dirt. Second map 4x1: left two pixels
    // snow, right two mud. At u = 0.6 the first map is 0.3 grass and 0.7 dirt, the second
    // 0.1 snow and 0.9 mud; the sum is 2, so each is halved. Reading the second map with the
    // first map's pixel coordinates would give other weights.
    let first = map([2, 1], &[[255, 0, 0, 0], [0, 255, 0, 0]]);
    let second = map(
        [4, 1],
        &[
            [255, 0, 0, 0],
            [255, 0, 0, 0],
            [0, 255, 0, 0],
            [0, 255, 0, 0],
        ],
    );
    let paint = GroundPaint::from_maps(names(8), first, Some(second));

    let weights = at(&paint, 0.6, 0.1);

    assert_weights(
        &weights,
        &[
            ("grass", 0.15),
            ("dirt", 0.35),
            ("stone", 0.0),
            ("sand", 0.0),
            ("snow", 0.05),
            ("mud", 0.45),
            ("clay", 0.0),
            ("moss", 0.0),
        ],
    );
}

/// Four columns of pure grounds one to four, on a quad whose paint UVs span only
/// 0.25 to 0.75 of the image.
fn four_columns() -> GroundPaint {
    GroundPaint::from_maps(
        names(4),
        map(
            [4, 1],
            &[
                [255, 0, 0, 0],
                [0, 255, 0, 0],
                [0, 0, 255, 0],
                [0, 0, 0, 255],
            ],
        ),
        None,
    )
}

#[test]
fn a_point_off_the_triangle_is_brought_onto_it() {
    let paint = four_columns();
    let mesh = quad(0.25, 0.5);

    let beyond_the_edge = paint
        .weights_at(&mesh, 0, Vec3::new(3.0, 0.0, 0.5))
        .expect("weights");
    let above_the_face = paint
        .weights_at(&mesh, 0, Vec3::new(0.5, 5.0, 0.25))
        .expect("weights");

    let collect = |w: GroundWeights<'_>| -> Vec<(String, f32)> {
        w.iter().map(|(n, v)| (n.to_owned(), v)).collect()
    };
    assert_weights(
        &collect(beyond_the_edge),
        &[("grass", 0.0), ("dirt", 0.0), ("stone", 0.5), ("sand", 0.5)],
    );
    assert_weights(
        &collect(above_the_face),
        &[("grass", 0.0), ("dirt", 0.5), ("stone", 0.5), ("sand", 0.0)],
    );
}

#[test]
fn a_triangle_without_area_uses_its_first_corner() {
    // Three collinear corners; the triangle starts at vertex 2, whose paint u is 1.
    let mesh = mesh_from(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        vec![[0.0, 0.5], [0.5, 0.5], [1.0, 0.5]],
        vec![2, 1, 0],
    );
    let paint = GroundPaint::from_maps(
        names(3),
        map([2, 1], &[[0, 255, 0, 255], [0, 0, 255, 255]]),
        None,
    );

    let weights = paint
        .weights_at(&mesh, 0, Vec3::new(0.0, 0.0, 0.0))
        .expect("a flat triangle still answers");

    assert_eq!(weights.strongest(), "stone");
    assert!((weights.weight("stone").expect("listed") - 1.0).abs() <= TOLERANCE);
}

#[test]
fn a_steep_triangle_reads_its_own_paint() {
    // A wall in the XY plane: seen from above it has no area, but its paint UV is (x, y).
    let wall = mesh_from(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]],
        vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0]],
        vec![0, 1, 2],
    );
    let paint = GroundPaint::from_maps(
        names(4),
        map(
            [2, 2],
            &[
                [255, 0, 0, 0],
                [0, 255, 0, 0],
                [0, 0, 255, 0],
                [0, 0, 0, 255],
            ],
        ),
        None,
    );

    let weights = paint
        .weights_at(&wall, 0, Vec3::new(0.9, 0.3, 0.0))
        .expect("weights");

    assert_weights(
        &weights
            .iter()
            .map(|(name, weight)| (name.to_owned(), weight))
            .collect::<Vec<_>>(),
        &[("grass", 0.0), ("dirt", 0.9), ("stone", 0.0), ("sand", 0.1)],
    );
}

#[test]
fn an_unknown_triangle_has_no_weights() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [0, 0, 255, 255]), None);
    let mesh = quad(0.0, 1.0);
    let unpainted = WorldMesh::new(
        vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        vec![[0.0, 1.0, 0.0]; 3],
        vec![1.0; 3],
        vec![[1.0; 3]; 3],
        vec![1.0; 3],
        vec![0; 3],
        vec![0, 1, 2],
    )
    .expect("well-formed triangle");
    let point = Vec3::new(0.3, 0.0, 0.1);

    assert!(paint.weights_at(&mesh, 1, point).is_some());
    assert!(paint.weights_at(&mesh, 2, point).is_none());
    assert!(paint.weights_at(&mesh, usize::MAX, point).is_none());
    assert!(paint.weights_at(&unpainted, 0, point).is_none());
}

#[test]
fn an_unlisted_ground_has_no_weight() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [255, 0, 0, 255]), None);
    let mesh = quad(0.0, 1.0);

    let weights = paint
        .weights_at(&mesh, 0, Vec3::new(0.6, 0.0, 0.3))
        .expect("weights");

    assert_eq!(weights.weight("sand"), None);
    assert_eq!(weights.weight(""), None);
    assert_eq!(weights.weight("lava"), None);
    assert_eq!(weights.weight("stone"), Some(0.0));
    assert!((weights.weight("grass").expect("listed") - 1.0).abs() <= TOLERANCE);
    assert_eq!(paint.grounds(), names(3));
}

fn pixels_strategy() -> impl Strategy<Value = (u32, u32, Vec<Pixel>)> {
    (1u32..=5, 1u32..=5).prop_flat_map(|(w, h)| {
        (
            Just(w),
            Just(h),
            prop::collection::vec(any::<Pixel>(), (w * h) as usize),
        )
    })
}

proptest! {
    #[test]
    fn any_paint_gives_weights_that_add_up_to_one(
        first in pixels_strategy(),
        second in pixels_strategy(),
        count in 1usize..=8,
        triangle in 0usize..2,
        x in -2.0f32..3.0,
        y in -2.0f32..2.0,
        z in -2.0f32..3.0,
    ) {
        let first = map([first.0, first.1], &first.2);
        let second = (count > 4).then(|| map([second.0, second.1], &second.2));
        let paint = GroundPaint::from_maps(names(count), first, second);
        let mesh = quad(0.0, 1.0);

        let weights = paint
            .weights_at(&mesh, triangle, Vec3::new(x, y, z))
            .expect("the triangle exists");
        let listed: Vec<(&str, f32)> = weights.iter().collect();

        prop_assert_eq!(listed.len(), count);
        let mut sum = 0.0;
        for (i, (name, weight)) in listed.iter().enumerate() {
            prop_assert_eq!(*name, paint.grounds()[i].as_str());
            prop_assert!((0.0..=1.0).contains(weight), "{} is {}", name, weight);
            prop_assert_eq!(weights.weight(name), Some(*weight));
            sum += weight;
        }
        prop_assert!((sum - 1.0).abs() <= 1e-4, "weights add up to {}", sum);
        let top = listed
            .iter()
            .fold(listed[0], |best, &entry| if entry.1 > best.1 { entry } else { best });
        prop_assert_eq!(weights.strongest(), top.0);
    }
}

#[track_caller]
fn assert_a_whole_share(weights: &GroundWeights<'_>, count: usize) {
    let listed: Vec<f32> = weights.iter().map(|(_, weight)| weight).collect();
    assert_eq!(listed.len(), count);
    for weight in &listed {
        assert!(
            weight.is_finite() && (0.0..=1.0).contains(weight),
            "{listed:?}"
        );
    }
    let sum: f32 = listed.iter().sum();
    assert!(
        (sum - 1.0).abs() <= 1e-4,
        "weights add up to {sum}: {listed:?}"
    );
}

#[test]
fn a_point_that_is_not_finite_still_gives_whole_weights() {
    let paint = GroundPaint::from_maps(
        names(4),
        map(
            [2, 2],
            &[
                [255, 0, 0, 0],
                [0, 255, 0, 0],
                [0, 0, 255, 0],
                [0, 0, 0, 255],
            ],
        ),
        None,
    );
    let normal = quad(0.0, 1.0);
    let corner_nan = mesh_from(
        vec![[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        vec![0, 1, 2],
    );
    let all_nan = mesh_from(
        vec![[f32::NAN; 3]; 3],
        vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
        vec![0, 1, 2],
    );
    let points = [
        Vec3::NAN,
        Vec3::INFINITY,
        Vec3::NEG_INFINITY,
        Vec3::new(f32::INFINITY, 0.0, f32::NAN),
        Vec3::new(0.3, f32::INFINITY, 0.2),
        Vec3::new(f32::MAX, f32::MAX, f32::MAX),
    ];

    for mesh in [&normal, &corner_nan, &all_nan] {
        for point in points {
            let weights = paint
                .weights_at(mesh, 0, point)
                .expect("the triangle exists");

            assert_a_whole_share(&weights, 4);
        }
    }
}

/// A triangle whose corners carry the paint coordinates `uvs`, at (0,0,0), (1,0,0), (0,0,1).
fn corner_triangle(uvs: [[f32; 2]; 3]) -> WorldMesh {
    mesh_from(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        uvs.to_vec(),
        vec![0, 1, 2],
    )
}

const CORNERS: [Vec3; 3] = [
    Vec3::new(0.0, 0.0, 0.0),
    Vec3::new(1.0, 0.0, 0.0),
    Vec3::new(0.0, 0.0, 1.0),
];

#[test]
fn a_one_pixel_map_reads_the_same_everywhere() {
    let paint = GroundPaint::from_maps(names(3), flat([1, 1], [0, 255, 0, 0]), None);
    let mesh = corner_triangle([[-3.0, -3.0], [7.5, 1.0], [0.0, 7.5]]);

    for corner in CORNERS {
        let weights = paint.weights_at(&mesh, 0, corner).expect("weights");

        assert_eq!(weights.strongest(), "dirt");
        assert!((weights.weight("dirt").expect("listed") - 1.0).abs() <= TOLERANCE);
    }
}

#[test]
fn a_map_one_pixel_wide_or_high_holds_its_border_outside_the_unit_square() {
    let pixels = [
        [255, 0, 0, 0],
        [0, 255, 0, 0],
        [0, 0, 255, 0],
        [0, 0, 0, 255],
    ];
    let wide = GroundPaint::from_maps(names(4), map([4, 1], &pixels), None);
    let tall = GroundPaint::from_maps(names(4), map([1, 4], &pixels), None);
    let outside = corner_triangle([[-3.0, -3.0], [7.5, 1.0], [0.0, 7.5]]);
    let on_the_edges = corner_triangle([[1.0, 1.0], [0.0, 0.0], [1.0, 0.0]]);
    let strongest = |paint: &GroundPaint, mesh: &WorldMesh, corner: Vec3| {
        paint
            .weights_at(mesh, 0, corner)
            .expect("weights")
            .strongest()
            .to_owned()
    };

    let wide_outside = CORNERS.map(|corner| strongest(&wide, &outside, corner));
    let tall_outside = CORNERS.map(|corner| strongest(&tall, &outside, corner));
    let wide_edges = CORNERS.map(|corner| strongest(&wide, &on_the_edges, corner));
    let tall_edges = CORNERS.map(|corner| strongest(&tall, &on_the_edges, corner));

    assert_eq!(wide_outside, ["grass", "sand", "grass"]);
    assert_eq!(tall_outside, ["grass", "sand", "sand"]);
    assert_eq!(wide_edges, ["sand", "grass", "sand"]);
    assert_eq!(tall_edges, ["sand", "grass", "grass"]);
}

#[test]
fn a_single_ground_paint_gives_that_ground_all_the_weight() {
    let paint = GroundPaint::from_maps(names(1), flat([1, 1], [0, 255, 255, 255]), None);
    let mesh = quad(0.0, 1.0);

    let weights = paint
        .weights_at(&mesh, 0, Vec3::new(0.6, 0.0, 0.3))
        .expect("weights");

    assert_eq!(weights.strongest(), "grass");
    assert_eq!(weights.weight("grass"), Some(1.0));
    assert_eq!(weights.iter().collect::<Vec<_>>(), [("grass", 1.0)]);
}

/// A scalene triangle in the XZ plane: A at the origin, B four along X, C at (1, 3).
const SCALENE: [Vec3; 3] = [
    Vec3::new(0.0, 0.0, 0.0),
    Vec3::new(4.0, 0.0, 0.0),
    Vec3::new(1.0, 0.0, 3.0),
];

#[track_caller]
fn assert_shares(target: Vec3, expected: [f32; 3]) {
    let got = barycentric(SCALENE, target);
    for (share, want) in got.iter().zip(expected) {
        assert!(
            (share - want).abs() <= 1e-4,
            "at {target}: got {got:?}, expected {expected:?}"
        );
    }
}

#[test]
fn the_vertex_and_edge_regions_give_hand_computed_shares() {
    // Beyond each corner, and beyond each edge at a point whose nearest spot is not its middle.
    assert_shares(Vec3::new(-1.0, 0.0, -1.0), [1.0, 0.0, 0.0]);
    assert_shares(Vec3::new(6.0, 0.0, -1.0), [0.0, 1.0, 0.0]);
    assert_shares(Vec3::new(0.0, 0.0, 5.0), [0.0, 0.0, 1.0]);
    assert_shares(Vec3::new(1.0, 0.0, -1.0), [0.75, 0.25, 0.0]);
    assert_shares(Vec3::new(-1.0, 0.0, 1.0), [0.8, 0.0, 0.2]);
    assert_shares(Vec3::new(3.0, 0.0, 3.0), [0.0, 1.0 / 3.0, 2.0 / 3.0]);
    assert_shares(Vec3::new(2.0, 0.0, 2.5), [0.0, 0.25, 0.75]);
}

#[test]
fn a_point_on_the_face_gives_its_own_barycentric_shares() {
    assert_shares(Vec3::new(2.0, 0.0, 1.0), [0.25, 60.0 / 144.0, 48.0 / 144.0]);
    assert_shares(Vec3::new(2.0, 5.0, 1.0), [0.25, 60.0 / 144.0, 48.0 / 144.0]);
}

#[test]
fn a_target_that_is_not_a_number_reads_the_first_corner() {
    assert_eq!(barycentric(SCALENE, Vec3::NAN), [1.0, 0.0, 0.0]);
}

#[test]
fn bilinear_sampling_blends_both_rows_by_their_own_fractions() {
    // A 2x3 map. At u = 0.6, v = 0.7 the pixel coordinates are 0.7 and 1.6: columns 0 and 1
    // at 0.3 and 0.7, rows 1 and 2 at 0.4 and 0.6.
    let pixels = [
        [255, 255, 0, 0],
        [255, 255, 0, 0],
        [100, 0, 0, 0],
        [200, 255, 0, 0],
        [50, 255, 0, 0],
        [150, 0, 0, 0],
    ];
    let mut out = [0.0; 4];

    sample(&map([2, 3], &pixels), Vec2::new(0.6, 0.7), &mut out);

    assert!((out[0] - 140.0 / 255.0).abs() <= 1e-4, "{out:?}");
    assert!((out[1] - 117.3 / 255.0).abs() <= 1e-4, "{out:?}");
    assert_eq!(out[2..], [0.0, 0.0]);
}
