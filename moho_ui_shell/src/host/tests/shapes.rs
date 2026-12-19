use super::*;

fn dot_of(fill: [u8; 4]) -> ScreenShape {
    ScreenShape {
        shape: crate::shape::ShapeKind::Dot(crate::shape::Dot {
            radius: 6.0,
            rim: 0.0,
            fill,
            border: None,
        }),
        anchor: crate::text::Anchor::Center,
        offset: [0.0, 0.0],
        alpha: 1.0,
        clip: None,
    }
}

const MAGENTA: [u8; 4] = [255, 0, 255, 255];
const CYAN: [u8; 4] = [0, 255, 255, 255];

fn has_colour(mesh: &moho_render_api::UiMesh, colour: [u8; 4]) -> bool {
    mesh.vertices.iter().any(|v| v.color == colour)
}

#[test]
fn shapes_paint_under_images_under_text() {
    let mut shell = shell();
    let icon = ScreenImageId(3);
    shell.add_image(
        icon,
        &Rgba8Image::new([2, 2], vec![[0, 0, 255, 255]; 4]).expect("four pixels"),
    );
    shell
        .set_shapes(vec![dot_of(MAGENTA)])
        .expect("valid shape");
    shell
        .set_images(vec![ScreenImage {
            image: icon,
            anchor: crate::text::Anchor::Center,
            offset: [0.0, 0.0],
            size: [32.0, 32.0],
            alpha: 1.0,
            clip: None,
        }])
        .expect("valid image");
    shell.set_texts(vec![ammo()]).expect("valid texts");

    let frame = shell.ui_frame([800, 600]).expect("a frame");

    let image_texture = frame
        .textures_set
        .iter()
        .find(|set| set.image.size == [2, 2])
        .map(|set| set.id)
        .expect("the image is uploaded");
    let image_at = frame
        .meshes
        .iter()
        .position(|m| m.texture == image_texture)
        .expect("the image paints a mesh");
    let (below, above) = frame.meshes.split_at(image_at);
    assert!(
        below.iter().any(|m| has_colour(m, MAGENTA)),
        "the shape does not paint before the image"
    );
    assert!(
        above.iter().all(|m| !has_colour(m, MAGENTA)),
        "the shape paints over the image or text"
    );
    assert!(
        above[1..]
            .iter()
            .any(|m| has_colour(m, [255, 255, 255, 255])),
        "the text does not paint after the image"
    );
    assert!(
        below.iter().all(|m| !has_colour(m, [255, 255, 255, 255])),
        "text paints under the image"
    );
}

#[test]
fn only_this_frames_shapes_are_drawn() {
    let mut shell = shell();
    shell
        .set_shapes(vec![dot_of(MAGENTA)])
        .expect("valid shape");
    shell.set_shapes(vec![dot_of(CYAN)]).expect("valid shape");

    let frame = shell
        .ui_frame([800, 600])
        .expect("queued shapes alone draw a frame with the console closed");

    assert!(frame.meshes.iter().any(|m| has_colour(m, CYAN)));
    assert!(
        frame.meshes.iter().all(|m| !has_colour(m, MAGENTA)),
        "a replaced shape was drawn"
    );
    assert_eq!(
        shell.ui_frame([800, 600]),
        None,
        "shapes are cleared by the frame"
    );
}

#[test]
fn a_list_of_only_invisible_shapes_draws_nothing_and_is_cleared() {
    let mut shell = shell();
    let invisible = ScreenShape {
        alpha: 0.0,
        ..dot_of(MAGENTA)
    };
    shell
        .set_shapes(vec![invisible.clone(), invisible])
        .expect("valid shapes");

    let frame = shell.ui_frame([800, 600]);

    if let Some(frame) = frame {
        assert!(
            frame
                .meshes
                .iter()
                .all(|m| m.vertices.iter().all(|v| v.color[3] == 0)),
            "an alpha 0 shape painted a visible vertex"
        );
    }
    assert_eq!(shell.ui_frame([800, 600]), None, "shapes are cleared");
}

const PANEL_FILL: [u8; 4] = [0, 200, 200, 255];
const LABEL_COLOUR: [u8; 4] = [255, 255, 0, 255];

/// A panel `height` tall whose top left is at (100, 100), with an inset border.
fn panel_of(height: f32, clip: Option<crate::text::ScreenRect>) -> ScreenShape {
    ScreenShape {
        shape: crate::shape::ShapeKind::Polygon(crate::shape::Polygon {
            points: vec![[0.0, 0.0], [100.0, 0.0], [100.0, height], [0.0, height]],
            fill: PANEL_FILL,
            border: Some(crate::shape::InsetBorder {
                width: 1.0,
                inset: 2.0,
                color: [230, 230, 230, 255],
            }),
        }),
        anchor: crate::text::Anchor::TopLeft,
        offset: [100.0, 100.0],
        alpha: 1.0,
        clip,
    }
}

fn corner_dot(offset: [f32; 2], clip: Option<crate::text::ScreenRect>) -> ScreenShape {
    ScreenShape {
        anchor: crate::text::Anchor::TopLeft,
        offset,
        clip,
        ..dot_of(MAGENTA)
    }
}

fn label_at(offset: [f32; 2], clip: Option<crate::text::ScreenRect>) -> ScreenText {
    ScreenText {
        anchor: crate::text::Anchor::TopLeft,
        offset,
        size: 16.0,
        color: LABEL_COLOUR,
        clip,
        ..ammo()
    }
}

/// Containment within a hundredth of a point.
fn lies_inside(inner: moho_render_api::UiRect, outer: crate::text::ScreenRect) -> bool {
    const SLACK: f32 = 0.01;
    inner.min[0] >= outer.min[0] - SLACK
        && inner.min[1] >= outer.min[1] - SLACK
        && inner.max[0] <= outer.max[0] + SLACK
        && inner.max[1] <= outer.max[1] + SLACK
}

#[test]
fn nothing_draws_outside_its_clip() {
    let clip = crate::text::ScreenRect {
        min: [100.0, 100.0],
        max: [200.0, 150.0],
    };
    let mut shell = shell();
    // Each one crosses the clip's bottom edge, which is half the panel's height down.
    shell
        .set_shapes(vec![
            panel_of(100.0, Some(clip)),
            corner_dot([144.0, 144.0], Some(clip)),
        ])
        .expect("valid shapes");
    shell
        .set_texts(vec![label_at([110.0, 140.0], Some(clip))])
        .expect("valid texts");

    let frame = shell.ui_frame([800, 600]).expect("a frame");

    for (name, colour) in [
        ("the panel", PANEL_FILL),
        ("the dot", MAGENTA),
        ("the text", LABEL_COLOUR),
    ] {
        assert!(
            frame.meshes.iter().any(|m| has_colour(m, colour)),
            "{name} did not draw at all"
        );
    }
    for mesh in &frame.meshes {
        assert!(
            lies_inside(mesh.clip_rect, clip),
            "a mesh's scissor {:?} is not inside {clip:?}",
            mesh.clip_rect
        );
    }
}

#[test]
fn a_clipped_image_draws_inside_its_clip() {
    let clip = crate::text::ScreenRect {
        min: [100.0, 100.0],
        max: [132.0, 120.0],
    };
    let mut shell = shell();
    let icon = ScreenImageId(3);
    shell.add_image(
        icon,
        &Rgba8Image::new([2, 2], vec![[0, 0, 255, 255]; 4]).expect("four pixels"),
    );
    shell
        .set_images(vec![ScreenImage {
            image: icon,
            anchor: crate::text::Anchor::TopLeft,
            offset: [100.0, 100.0],
            size: [64.0, 64.0],
            alpha: 1.0,
            clip: Some(clip),
        }])
        .expect("valid image");

    let frame = shell.ui_frame([800, 600]).expect("a frame");

    let texture = frame
        .textures_set
        .iter()
        .find(|set| set.image.size == [2, 2])
        .map(|set| set.id)
        .expect("the image is uploaded");
    let meshes: Vec<_> = frame
        .meshes
        .iter()
        .filter(|m| m.texture == texture)
        .collect();
    assert!(!meshes.is_empty(), "the image did not draw at all");
    for mesh in meshes {
        assert!(
            lies_inside(mesh.clip_rect, clip),
            "the image's scissor {:?} is not inside {clip:?}",
            mesh.clip_rect
        );
    }
}

#[test]
fn a_growing_clip_shows_more_each_frame_never_past_it() {
    let mut shell = shell();
    let mut last_bottom = f32::MIN;
    for step in 1..=12 {
        let height = 100.0 * step as f32 / 12.0;
        let clip = crate::text::ScreenRect {
            min: [100.0, 100.0],
            max: [200.0, 100.0 + height],
        };
        shell
            .set_shapes(vec![panel_of(height, Some(clip))])
            .expect("valid shapes");
        shell
            .set_texts(vec![label_at([110.0, 104.0], Some(clip))])
            .expect("valid texts");

        let frame = shell.ui_frame([800, 600]).expect("a frame");

        assert!(
            frame.meshes.iter().any(|m| has_colour(m, PANEL_FILL)),
            "step {step}: the panel did not draw"
        );
        for mesh in &frame.meshes {
            assert!(
                lies_inside(mesh.clip_rect, clip),
                "step {step}: a scissor {:?} is not inside {clip:?}",
                mesh.clip_rect
            );
        }
        let bottom = frame
            .meshes
            .iter()
            .map(|m| m.clip_rect.max[1])
            .fold(f32::MIN, f32::max);
        assert!(
            bottom > last_bottom,
            "step {step}: the visible area did not grow, {bottom} after {last_bottom}"
        );
        last_bottom = bottom;
    }
}

#[test]
fn a_panel_dot_and_text_paint_in_that_order() {
    let mut shell = shell();
    shell
        .set_shapes(vec![
            panel_of(100.0, None),
            corner_dot([140.0, 140.0], None),
        ])
        .expect("valid shapes");
    shell
        .set_texts(vec![label_at([110.0, 110.0], None)])
        .expect("valid texts");

    let frame = shell.ui_frame([800, 600]).expect("a frame");

    let colours = vertex_colours(&frame);
    let last_panel = colours.iter().rposition(|c| *c == PANEL_FILL);
    let first_dot = colours.iter().position(|c| *c == MAGENTA);
    let first_text = colours.iter().position(|c| *c == LABEL_COLOUR);
    assert!(
        matches!((last_panel, first_dot), (Some(panel), Some(dot)) if panel < dot),
        "the dot does not paint over the panel: {last_panel:?}, {first_dot:?}"
    );
    assert!(
        matches!((first_dot, first_text), (Some(dot), Some(text)) if dot < text),
        "the text does not paint over the dot: {first_dot:?}, {first_text:?}"
    );
}

#[test]
fn a_refused_text_list_leaves_the_shapes_set_before_it() {
    let mut shell = shell();
    shell
        .set_shapes(vec![panel_of(100.0, None)])
        .expect("valid shapes");
    let bad_clip = crate::text::ScreenRect {
        min: [f32::NAN, 0.0],
        max: [10.0, 10.0],
    };

    let refused = shell.set_texts(vec![label_at([110.0, 110.0], Some(bad_clip))]);

    assert!(
        matches!(refused, Err(ScreenTextError::BadClip { index: 0 })),
        "{refused:?}"
    );
    let frame = shell.ui_frame([800, 600]).expect("the shapes still draw");
    assert!(frame.meshes.iter().any(|m| has_colour(m, PANEL_FILL)));
    assert!(frame.meshes.iter().all(|m| !has_colour(m, LABEL_COLOUR)));
}

/// A panel, a dot, a text and an image, each with `clip`, drawn on an 800 by 600 screen.
fn clipped_frame(clip: crate::text::ScreenRect) -> UiFrame {
    let mut shell = shell();
    let icon = ScreenImageId(3);
    shell.add_image(
        icon,
        &Rgba8Image::new([2, 2], vec![[0, 0, 255, 255]; 4]).expect("four pixels"),
    );
    shell
        .set_shapes(vec![
            panel_of(100.0, Some(clip)),
            corner_dot([120.0, 120.0], Some(clip)),
        ])
        .expect("valid shapes");
    shell
        .set_texts(vec![label_at([110.0, 110.0], Some(clip))])
        .expect("valid texts");
    shell
        .set_images(vec![ScreenImage {
            image: icon,
            anchor: crate::text::Anchor::TopLeft,
            offset: [100.0, 100.0],
            size: [64.0, 64.0],
            alpha: 1.0,
            clip: Some(clip),
        }])
        .expect("valid image");
    shell.ui_frame([800, 600]).expect("a frame")
}

#[test]
fn a_clip_partly_offscreen_draws_as_its_intersection_with_the_screen() {
    let clip = crate::text::ScreenRect {
        min: [-50.0, -50.0],
        max: [150.0, 150.0],
    };
    let visible = crate::text::ScreenRect {
        min: [0.0, 0.0],
        max: [150.0, 150.0],
    };

    let frame = clipped_frame(clip);

    assert!(!frame.meshes.is_empty(), "nothing drew");
    for mesh in &frame.meshes {
        assert!(
            lies_inside(mesh.clip_rect, visible),
            "a scissor {:?} is past the screen's part of {clip:?}",
            mesh.clip_rect
        );
    }
    let right = frame
        .meshes
        .iter()
        .map(|m| m.clip_rect.max[0])
        .fold(f32::MIN, f32::max);
    assert!(
        (right - 150.0).abs() <= 0.01,
        "the clip's visible part is cut short at {right}"
    );
    let clip_off_the_far_side = crate::text::ScreenRect {
        min: [700.0, 500.0],
        max: [900.0, 700.0],
    };
    let far = clipped_frame(clip_off_the_far_side);
    for mesh in &far.meshes {
        assert!(
            mesh.clip_rect.max[0] <= 800.01 && mesh.clip_rect.max[1] <= 600.01,
            "a scissor {:?} runs past the screen",
            mesh.clip_rect
        );
    }
}

#[test]
fn a_clip_wholly_offscreen_draws_nothing() {
    let clips = [
        ([-300.0, -300.0], [-100.0, -100.0]),
        ([900.0, 700.0], [1000.0, 800.0]),
        ([-300.0, 100.0], [-1.0, 200.0]),
    ];
    for (min, max) in clips {
        let frame = clipped_frame(crate::text::ScreenRect { min, max });

        assert!(
            frame.meshes.iter().all(|m| m.vertices.is_empty()),
            "clip {min:?}..{max:?} drew {:?}",
            frame.meshes
        );
    }
}
