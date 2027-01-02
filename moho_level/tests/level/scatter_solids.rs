use std::f32::consts::FRAC_PI_2;

use glam::Vec3;
use moho_level::{
    AgentProfile, BakeStamp, BakedPiece, BakedRule, CellCoord, Interaction, LevelHash, Model,
    NavMesh, ScatterBake, load_model, piece_collision, solid_cells,
};
use moho_render_api::WorldMesh;

use crate::support::{Node, Scene, Xform, cube_prim, write_glb};

const EPS: f32 = 1e-4;

const PROFILE: AgentProfile = AgentProfile {
    radius: 0.4,
    height: 2.0,
    max_climb: 0.5,
    max_slope: std::f32::consts::FRAC_PI_4,
};

/// A closed axis-aligned box with outward-facing triangles: 8 vertices, 12 triangles.
fn box_mesh(min: Vec3, max: Vec3) -> WorldMesh {
    let positions = vec![
        [min.x, min.y, min.z],
        [max.x, min.y, min.z],
        [max.x, max.y, min.z],
        [min.x, max.y, min.z],
        [min.x, min.y, max.z],
        [max.x, min.y, max.z],
        [max.x, max.y, max.z],
        [min.x, max.y, max.z],
    ];
    let indices = vec![
        0, 3, 2, 0, 2, 1, // -z
        4, 5, 6, 4, 6, 7, // +z
        0, 4, 7, 0, 7, 3, // -x
        1, 2, 6, 1, 6, 5, // +x
        0, 1, 5, 0, 5, 4, // -y
        3, 7, 6, 3, 6, 2, // +y
    ];
    WorldMesh::new(
        positions,
        vec![[0.0, 1.0, 0.0]; 8],
        vec![1.0; 8],
        vec![[0.0; 3]; 8],
        vec![1.0; 8],
        vec![0; 8],
        indices,
    )
    .expect("a box has matching channels and whole triangles")
}

/// The axis-aligned box of every vertex the mesh's triangles use.
fn extent(mesh: &WorldMesh) -> (Vec3, Vec3) {
    let positions = mesh.positions();
    mesh.indices()
        .iter()
        .map(|&i| Vec3::from(positions[i as usize]))
        .fold((Vec3::MAX, Vec3::MIN), |(min, max), p| {
            (min.min(p), max.max(p))
        })
}

fn assert_extent(mesh: &WorldMesh, min: Vec3, max: Vec3) {
    let (low, high) = extent(mesh);
    assert!(
        low.distance(min) < EPS && high.distance(max) < EPS,
        "extent {low:?}..{high:?}, expected {min:?}..{max:?}"
    );
}

fn triangles(mesh: &WorldMesh) -> usize {
    mesh.indices().len() / 3
}

fn node(name: &str, xform: Xform, mesh: Option<usize>, children: Vec<usize>) -> Node {
    Node {
        xform,
        mesh,
        children,
        name: Some(name.into()),
        extras: None,
    }
}

/// Loads a model of the given nodes (the first is the root) over one unit-cube mesh.
fn model_of(nodes: Vec<Node>) -> Model {
    let mut scene = Scene::new();
    scene.meshes = vec![vec![cube_prim()]];
    scene.roots = vec![0];
    scene.nodes = nodes;
    let (_dir, path) = write_glb(&scene);
    load_model(&path).expect("the fixture model loads")
}

#[test]
fn bounds_box_has_12_triangles() {
    // Two unit cubes 3 m apart: 24 drawn triangles, one box round both.
    let model = model_of(vec![
        node("rock", Xform::default(), Some(0), vec![1]),
        node("chip", Xform::translate([3.0, 0.0, 0.0]), Some(0), vec![]),
    ]);

    let collision = piece_collision(&model);

    assert_eq!(triangles(&collision), 12);
    assert_extent(
        &collision,
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(3.5, 0.5, 0.5),
    );
}

#[test]
fn the_fallback_box_has_its_eight_corners_and_faces_outward() {
    // A unit cube stretched to 2 x 1 x 3 and moved: an asymmetric, off-centre box.
    let model = model_of(vec![node(
        "rock",
        Xform::Trs {
            t: [1.0, 5.0, -2.0],
            r: [0.0, 0.0, 0.0, 1.0],
            s: [2.0, 1.0, 3.0],
        },
        Some(0),
        vec![],
    )]);
    let (min, max) = (Vec3::new(0.0, 4.5, -3.5), Vec3::new(2.0, 5.5, -0.5));
    let centre = (min + max) / 2.0;

    let collision = piece_collision(&model);

    let positions: Vec<Vec3> = collision
        .positions()
        .iter()
        .copied()
        .map(Vec3::from)
        .collect();
    assert_eq!(positions.len(), 8, "{positions:?}");
    let mut uses = [0_usize; 8];
    for (corner, uses_of_corner) in uses.iter_mut().enumerate() {
        let expected = Vec3::new(
            if corner & 1 == 0 { min.x } else { max.x },
            if corner & 2 == 0 { min.y } else { max.y },
            if corner & 4 == 0 { min.z } else { max.z },
        );
        let matches: Vec<usize> = (0..8)
            .filter(|&at| positions[at].distance(expected) < EPS)
            .collect();
        assert_eq!(matches.len(), 1, "corner {expected:?} in {positions:?}");
        for index in collision.indices() {
            *uses_of_corner += usize::from(*index as usize == matches[0]);
        }
    }
    assert_eq!(collision.indices().len(), 36);
    assert!(uses.iter().all(|&count| count >= 3), "{uses:?}");
    assert_eq!(uses.iter().sum::<usize>(), 36);
    for triangle in collision.indices().chunks(3) {
        let [a, b, c] = [0, 1, 2].map(|i| positions[triangle[i] as usize]);
        let normal = (b - a).cross(c - a);
        let outward = (a + b + c) / 3.0 - centre;
        assert!(normal.length() > EPS, "a degenerate triangle {triangle:?}");
        assert!(
            normal.dot(outward) > 0.0,
            "{triangle:?} faces inward: {a:?} {b:?} {c:?}"
        );
    }
}

#[test]
fn a_collider_node_wins_over_bounds() {
    for name in ["collider", "rock_collider"] {
        // The drawn cube is 1 m wide; the collider node shrinks the same cube to half that.
        let model = model_of(vec![
            node("rock", Xform::default(), Some(0), vec![1]),
            node(name, Xform::scale([0.5; 3]), Some(0), vec![]),
        ]);

        let collision = piece_collision(&model);

        assert_eq!(triangles(&collision), 12, "{name}");
        assert_extent(
            &collision,
            Vec3::new(-0.25, -0.25, -0.25),
            Vec3::new(0.25, 0.25, 0.25),
        );
    }
}

#[test]
fn a_collider_node_takes_the_meshes_below_it() {
    let model = model_of(vec![
        node("rock", Xform::default(), Some(0), vec![1]),
        node("collider", Xform::translate([0.0, 5.0, 0.0]), None, vec![2]),
        node("part", Xform::scale([0.5; 3]), Some(0), vec![]),
    ]);

    let collision = piece_collision(&model);

    assert_eq!(triangles(&collision), 12);
    assert_extent(
        &collision,
        Vec3::new(-0.25, 4.75, -0.25),
        Vec3::new(0.25, 5.25, 0.25),
    );
}

#[test]
fn a_collider_under_a_moved_root_keeps_the_roots_offset() {
    let model = model_of(vec![
        node("rock", Xform::translate([10.0, 0.0, 0.0]), Some(0), vec![1]),
        node("collider", Xform::translate([0.0, 5.0, 0.0]), None, vec![2]),
        node("part", Xform::scale([0.5; 3]), Some(0), vec![]),
    ]);

    let collision = piece_collision(&model);

    assert_eq!(triangles(&collision), 12);
    assert_extent(
        &collision,
        Vec3::new(9.75, 4.75, -0.25),
        Vec3::new(10.25, 5.25, 0.25),
    );
}

#[test]
fn the_fallback_box_is_level_zeros_not_a_coarser_levels() {
    // Level 1 is three times the size of level 0.
    let model = model_of(vec![
        node("rock", Xform::default(), None, vec![1, 2]),
        node("rock_lod0", Xform::default(), Some(0), vec![]),
        node("rock_lod1", Xform::scale([3.0; 3]), Some(0), vec![]),
    ]);

    let collision = piece_collision(&model);

    assert_eq!(triangles(&collision), 12);
    assert_extent(
        &collision,
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, 0.5, 0.5),
    );
}

#[test]
fn a_node_only_named_like_a_collider_is_not_one() {
    let model = model_of(vec![
        node("rock", Xform::default(), Some(0), vec![1]),
        node("colliders", Xform::scale([0.5; 3]), Some(0), vec![]),
    ]);

    let collision = piece_collision(&model);

    assert_extent(
        &collision,
        Vec3::new(-0.5, -0.5, -0.5),
        Vec3::new(0.5, 0.5, 0.5),
    );
}

fn rule(id: &str, interaction: Interaction) -> BakedRule {
    BakedRule {
        id: id.into(),
        interaction,
        models: vec!["a.glb".into(), "b.glb".into()],
    }
}

fn piece(rule: u16, cell: (i32, i32), position: Vec3, yaw: f32, scale: f32) -> BakedPiece {
    BakedPiece {
        rule,
        piece: 0,
        cell: CellCoord {
            x: cell.0,
            z: cell.1,
        },
        position,
        yaw,
        scale,
    }
}

fn bake_of(rules: Vec<BakedRule>, pieces: Vec<BakedPiece>) -> ScatterBake {
    ScatterBake {
        version: moho_level::bake::BAKE_VERSION,
        stamp: BakeStamp {
            rules: [0; 32],
            geometry: LevelHash::from_bytes([0; 32]),
        },
        seed: 0,
        rules,
        pieces,
    }
}

fn unit_cube() -> WorldMesh {
    box_mesh(Vec3::splat(-0.5), Vec3::splat(0.5))
}

fn at(x: f32, z: f32) -> Vec3 {
    Vec3::new(x, 0.0, z)
}

#[test]
fn cells_hold_only_their_pieces() {
    let bake = bake_of(
        vec![rule("rock", Interaction::Solid)],
        vec![
            piece(0, (0, 0), at(2.0, 3.0), 0.0, 1.0),
            piece(0, (1, 0), at(20.0, 3.0), 0.0, 1.0),
            piece(0, (0, 0), at(5.0, 1.0), 0.0, 1.0),
        ],
    );
    let cube = unit_cube();

    let cells = solid_cells(&bake, &|_, _| &cube);

    let coords: Vec<CellCoord> = cells.iter().map(|(cell, _)| *cell).collect();
    assert_eq!(coords, [CellCoord { x: 0, z: 0 }, CellCoord { x: 1, z: 0 }]);
    assert_eq!(triangles(&cells[0].1), 24);
    assert_extent(
        &cells[0].1,
        Vec3::new(1.5, -0.5, 0.5),
        Vec3::new(5.5, 0.5, 3.5),
    );
    assert_eq!(triangles(&cells[1].1), 12);
    assert_extent(
        &cells[1].1,
        Vec3::new(19.5, -0.5, 2.5),
        Vec3::new(20.5, 0.5, 3.5),
    );
}

#[test]
fn cells_come_out_in_ascending_cell_order() {
    let bake = bake_of(
        vec![rule("rock", Interaction::Solid)],
        vec![
            piece(0, (1, 0), at(20.0, 3.0), 0.0, 1.0),
            piece(0, (0, 1), at(3.0, 20.0), 0.0, 1.0),
            piece(0, (-1, -1), at(-3.0, -3.0), 0.0, 1.0),
            piece(0, (0, 0), at(2.0, 3.0), 0.0, 1.0),
        ],
    );
    let cube = unit_cube();

    let cells = solid_cells(&bake, &|_, _| &cube);

    let coords: Vec<(i32, i32)> = cells.iter().map(|(cell, _)| (cell.x, cell.z)).collect();
    assert_eq!(coords, [(-1, -1), (0, 0), (0, 1), (1, 0)]);
}

#[test]
fn soft_and_loose_pieces_are_not_solid() {
    let bake = bake_of(
        vec![
            rule("bush", Interaction::Soft),
            rule("crate", Interaction::Loose),
            rule("rock", Interaction::Solid),
        ],
        vec![
            piece(0, (0, 0), at(2.0, 3.0), 0.0, 1.0),
            piece(1, (0, 0), at(6.0, 3.0), 0.0, 1.0),
            piece(2, (0, 0), at(10.0, 3.0), 0.0, 1.0),
            piece(0, (1, 0), at(20.0, 3.0), 0.0, 1.0),
            piece(1, (1, 0), at(24.0, 3.0), 0.0, 1.0),
        ],
    );
    let cube = unit_cube();

    let cells = solid_cells(&bake, &|_, _| &cube);

    assert_eq!(cells.len(), 1, "the soft and loose cell has no solids");
    assert_eq!(cells[0].0, CellCoord { x: 0, z: 0 });
    assert_eq!(triangles(&cells[0].1), 12);
    assert_extent(
        &cells[0].1,
        Vec3::new(9.5, -0.5, 2.5),
        Vec3::new(10.5, 0.5, 3.5),
    );
}

#[test]
#[should_panic(expected = "a loaded bake has the rule of every piece")]
fn a_piece_of_a_missing_rule_is_not_skipped() {
    let bake = bake_of(
        vec![rule("rock", Interaction::Solid)],
        vec![piece(7, (0, 0), at(2.0, 3.0), 0.0, 1.0)],
    );
    let cube = unit_cube();

    let _ = solid_cells(&bake, &|_, _| &cube);
}

#[test]
fn a_pieces_baked_placement_moves_its_collision() {
    // An off-centre 2 x 1 x 1 slab, scaled 2, turned a quarter about +Y, then moved. A turn the
    // wrong way round would leave z at -4..0.
    let slab = box_mesh(Vec3::new(0.0, 0.0, -0.5), Vec3::new(2.0, 1.0, 0.5));
    let bake = bake_of(
        vec![rule("rock", Interaction::Solid)],
        vec![piece(
            0,
            (0, -1),
            Vec3::new(10.0, 2.0, -4.0),
            FRAC_PI_2,
            2.0,
        )],
    );

    let cells = solid_cells(&bake, &|_, _| &slab);

    assert_eq!(cells.len(), 1);
    assert_extent(
        &cells[0].1,
        Vec3::new(9.0, 2.0, -8.0),
        Vec3::new(11.0, 4.0, -4.0),
    );
}

#[test]
fn each_piece_takes_the_shape_of_its_rule_and_index() {
    let thin = box_mesh(Vec3::new(-0.5, 0.0, -0.5), Vec3::new(0.5, 4.0, 0.5));
    let wide = box_mesh(Vec3::new(-1.5, 0.0, -1.5), Vec3::new(1.5, 1.0, 1.5));
    let mut first = piece(0, (0, 0), at(2.0, 2.0), 0.0, 1.0);
    first.piece = 1;
    let second = piece(1, (0, 0), at(8.0, 8.0), 0.0, 1.0);
    let bake = bake_of(
        vec![
            rule("boulder", Interaction::Solid),
            rule("rock", Interaction::Solid),
        ],
        vec![first, second],
    );
    let by_index = |rule: u16, piece: u16| match (rule, piece) {
        (0, 1) => &thin,
        (1, 0) => &wide,
        other => panic!("no piece {other:?} is placed"),
    };

    let cells = solid_cells(&bake, &by_index);

    assert_eq!(cells.len(), 1);
    assert_eq!(triangles(&cells[0].1), 24);
    assert_extent(
        &cells[0].1,
        Vec3::new(1.5, 0.0, 1.5),
        Vec3::new(9.5, 4.0, 9.5),
    );
}

/// Whether the XZ projection of the segment `a`-`b` touches the box `[min, max]`.
fn segment_touches(a: Vec3, b: Vec3, min: [f32; 2], max: [f32; 2]) -> bool {
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    let from = [a.x, a.z];
    let delta = [b.x - a.x, b.z - a.z];
    for axis in 0..2 {
        if delta[axis].abs() < f32::EPSILON {
            if from[axis] < min[axis] || from[axis] > max[axis] {
                return false;
            }
            continue;
        }
        let t0 = (min[axis] - from[axis]) / delta[axis];
        let t1 = (max[axis] - from[axis]) / delta[axis];
        enter = enter.max(t0.min(t1));
        leave = leave.min(t0.max(t1));
    }
    enter <= leave
}

#[test]
fn the_path_goes_around_a_baked_rock() {
    let floor = box_mesh(Vec3::new(-10.0, -1.0, -10.0), Vec3::new(10.0, 0.0, 10.0));
    let rock = box_mesh(Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 2.0, 1.0));
    let bake = bake_of(
        vec![rule("rock", Interaction::Solid)],
        vec![piece(0, (0, 0), at(0.0, 0.0), 0.0, 1.0)],
    );
    let (from, to) = (Vec3::new(-8.0, 0.0, 0.0), Vec3::new(8.0, 0.0, 0.0));
    let open = NavMesh::build([&floor], PROFILE).expect("the floor builds");
    let straight = open.path(from, to).expect("the open floor is walkable");
    assert_eq!(straight.len(), 2, "with no rock the path is straight");

    let cells = solid_cells(&bake, &|_, _| &rock);
    let solids: Vec<&WorldMesh> = cells.iter().map(|(_, mesh)| mesh).collect();
    let navmesh = NavMesh::build(std::iter::once(&floor).chain(solids), PROFILE)
        .expect("the floor and the rock build");
    let path = navmesh.path(from, to).expect("a way round the rock exists");

    assert!(path.len() > 2, "the path bends: {path:?}");
    for pair in path.windows(2) {
        assert!(
            !segment_touches(pair[0], pair[1], [-1.0, -1.0], [1.0, 1.0]),
            "{:?} to {:?} crosses the rock",
            pair[0],
            pair[1]
        );
    }
}
