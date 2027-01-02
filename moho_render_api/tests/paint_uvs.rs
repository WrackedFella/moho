//! The paint coordinate channel of a world mesh.

use moho_render_api::{WorldMesh, WorldMeshError};

fn triangle() -> WorldMesh {
    WorldMesh::new(
        vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        vec![[0.0, 1.0, 0.0]; 3],
        vec![1.0; 3],
        vec![[1.0; 3]; 3],
        vec![1.0; 3],
        vec![0; 3],
        vec![0, 1, 2],
    )
    .expect("well-formed triangle")
}

#[test]
fn with_paint_uvs_refuses_a_mismatched_channel() {
    let err = triangle()
        .with_paint_uvs(vec![[0.0, 0.0], [1.0, 0.0]])
        .expect_err("two paint uvs for three vertices");

    assert_eq!(
        err,
        WorldMeshError::ChannelLengthMismatch {
            channel: "paint_uvs",
            expected: 3,
            actual: 2,
        }
    );
}

#[test]
fn paint_uvs_are_none_until_set() {
    let mesh = triangle();
    assert!(mesh.paint_uvs().is_none());

    let painted = mesh
        .with_paint_uvs(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]])
        .expect("one per vertex");

    assert_eq!(
        painted.paint_uvs(),
        Some(&[[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]][..])
    );
    assert!(painted.uvs().is_none(), "the colour uv channel is separate");
    assert_eq!(painted.indices(), [0, 1, 2]);
}
