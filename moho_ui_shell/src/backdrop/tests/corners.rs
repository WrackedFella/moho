use super::*;

const YELLOW: [u8; 4] = [255, 220, 0, 255];
const PALE: [u8; 4] = [255, 255, 255, 255];
const ORANGE: [u8; 4] = [255, 140, 0, 255];

fn corner(text: &str, color: [u8; 4]) -> Option<CornerText> {
    Some(CornerText {
        text: text.to_owned(),
        color,
    })
}

fn cell_with_corners(rect: Rect, clip: Rect, corners: Corners) -> CellPaint {
    CellPaint {
        corners,
        ..cell(rect, clip, PaintRole::Text.default_color(), 1.0, None)
    }
}

/// The painted text `wanted`: its bounds, its colour and its font size.
fn painted(shapes: &[egui::Shape], wanted: &str) -> (egui::Rect, egui::Color32, f32) {
    let shape = shapes
        .iter()
        .find(|shape| text_string(shape) == Some(wanted))
        .unwrap_or_else(|| panic!("{wanted:?} is not painted: {shapes:?}"));
    let format = &galley_of(shape).expect("a text").job.sections[0].format;
    (
        shape.visual_bounding_rect(),
        format.color,
        format.font_id.size,
    )
}

#[test]
fn each_corner_text_draws_in_its_corner_in_the_games_colour() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let rect = row([100.0, 100.0], [196.0, 196.0]);
    let centre = egui_rect(rect).center();
    // (text, colour, in the right half, in the bottom half, the corners to draw it with)
    let examples: [(&str, [u8; 4], bool, bool, Corners); 4] = [
        (
            "85%",
            YELLOW,
            true,
            false,
            Corners {
                top_right: corner("85%", YELLOW),
                ..Corners::default()
            },
        ),
        (
            "3",
            PALE,
            true,
            true,
            Corners {
                bottom_right: corner("3", PALE),
                ..Corners::default()
            },
        ),
        (
            "17/30",
            ORANGE,
            false,
            true,
            Corners {
                bottom_left: corner("17/30", ORANGE),
                ..Corners::default()
            },
        ),
        (
            "A",
            PALE,
            false,
            false,
            Corners {
                top_left: corner("A", PALE),
                ..Corners::default()
            },
        ),
    ];

    for (text, color, right, bottom, corners) in examples {
        let (shapes, _) = shapes_of(window, |ctx| {
            paint_menu(
                ctx,
                &Palette::default(),
                &[],
                &[],
                &[cell_with_corners(rect, band, corners.clone())],
                &[],
            );
        });

        let (bounds, painted_color, size) = painted(&shapes, text);

        assert_eq!(painted_color, color32(color), "{text}: the game's colour");
        assert_eq!(size, 12.0, "{text}: corner texts are 12 points");
        assert!(egui_rect(rect).contains_rect(bounds), "{text}: {bounds:?}");
        assert_eq!(bounds.center().x > centre.x, right, "{text}: {bounds:?}");
        assert_eq!(bounds.center().y > centre.y, bottom, "{text}: {bounds:?}");
    }
}

#[test]
fn a_stack_cell_draws_two_corner_texts_without_overlap() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let rect = row([100.0, 100.0], [136.0, 136.0]);
    let stack = cell_with_corners(
        rect,
        band,
        Corners {
            top_right: corner("94%", YELLOW),
            bottom_right: corner("x14", PALE),
            ..Corners::default()
        },
    );

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&stack),
            &[],
        );
    });

    let (count, count_color, _) = painted(&shapes, "x14");
    let (condition, condition_color, _) = painted(&shapes, "94%");
    assert_eq!(count_color, color32(PALE));
    assert_eq!(condition_color, color32(YELLOW));
    assert!(
        count.center().y > condition.center().y,
        "{count:?} {condition:?}"
    );
    assert!(
        !count.intersects(condition),
        "{count:?} overlaps {condition:?}"
    );
    for bounds in [count, condition] {
        assert!(egui_rect(rect).contains_rect(bounds), "{bounds:?}");
        assert!(bounds.center().x > egui_rect(rect).center().x, "{bounds:?}");
    }
}

#[test]
fn a_label_is_drawn_in_the_text_colour_and_the_stroke_in_the_box_colour() {
    let window = screen(1280.0, 720.0);
    let stroke = [200, 40, 40, 255];
    let label = [40, 200, 40, 255];
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let slot = CellPaint {
        text_color: label,
        ..cell(
            row([100.0, 100.0], [196.0, 196.0]),
            band,
            stroke,
            1.0,
            Some("Empty"),
        )
    };

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&slot),
            &[],
        );
    });

    let strokes: Vec<_> = shapes.iter().filter_map(stroked).map(|s| s.1).collect();
    assert_eq!(strokes, [color32(stroke)], "the box");
    assert_eq!(painted(&shapes, "Empty").1, color32(label), "the label");
}

#[test]
fn a_cell_without_corners_draws_no_corner_text() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let with = CellPaint {
        corners: Corners {
            bottom_right: corner("x2", PALE),
            ..Corners::default()
        },
        ..cell(
            row([100.0, 100.0], [196.0, 196.0]),
            band,
            PaintRole::Text.default_color(),
            1.0,
            Some("Ok"),
        )
    };
    let without = cell(
        row([200.0, 100.0], [296.0, 196.0]),
        band,
        PaintRole::Text.default_color(),
        1.0,
        Some("Ok"),
    );

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            &[with.clone(), without.clone()],
            &[],
        );
    });

    painted(&shapes, "x2");
    let in_without: Vec<_> = shapes
        .iter()
        .filter(|shape| galley_of(shape).is_some())
        .filter(|shape| egui_rect(without.rect).intersects(shape.visual_bounding_rect()))
        .collect();
    assert_eq!(in_without.len(), 1, "only the label: {in_without:?}");
}

#[test]
fn a_long_corner_text_is_truncated_to_its_share_of_the_edge() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let rect = row([100.0, 100.0], [196.0, 196.0]);
    let long = "12345678901234567890";
    let alone = cell_with_corners(
        rect,
        band,
        Corners {
            bottom_left: corner(long, PALE),
            ..Corners::default()
        },
    );
    let shared = cell_with_corners(
        rect,
        band,
        Corners {
            bottom_left: corner(long, PALE),
            bottom_right: corner(long, PALE),
            ..Corners::default()
        },
    );

    let (alone_shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&alone),
            &[],
        );
    });
    let (shared_shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&shared),
            &[],
        );
    });

    let alone_galleys: Vec<_> = alone_shapes.iter().filter_map(galley_of).collect();
    assert_eq!(alone_galleys.len(), 1, "{alone_shapes:?}");
    assert!(alone_galleys[0].elided, "cut short with an ellipsis");
    assert!(
        alone_galleys[0].size().x <= 94.0,
        "{}",
        alone_galleys[0].size().x
    );
    assert!(
        alone_galleys[0].size().x > 47.0,
        "alone it gets the whole edge"
    );
    let shared_shapes: Vec<_> = shared_shapes
        .iter()
        .filter(|shape| galley_of(shape).is_some())
        .collect();
    assert_eq!(shared_shapes.len(), 2, "{shared_shapes:?}");
    for shape in &shared_shapes {
        let galley = galley_of(shape).expect("a text");
        assert!(galley.elided);
        assert!(galley.size().x <= 47.0, "{}", galley.size().x);
    }
    assert!(
        !shared_shapes[0]
            .visual_bounding_rect()
            .intersects(shared_shapes[1].visual_bounding_rect()),
        "the two halves of the edge do not overlap"
    );
}

#[test]
fn an_empty_corner_text_does_not_halve_the_other_corner_on_its_edge() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let tiny = cell_with_corners(
        row([100.0, 100.0], [136.0, 136.0]),
        band,
        Corners {
            bottom_left: corner("", PALE),
            bottom_right: corner("12345678901234567890", PALE),
            ..Corners::default()
        },
    );

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&tiny),
            &[],
        );
    });

    let long = shapes
        .iter()
        .filter_map(galley_of)
        .find(|galley| galley.job.text.starts_with('1'))
        .expect("the long text is painted");
    assert!(long.elided);
    assert!(long.size().x <= 34.0, "{}", long.size().x);
    assert!(
        long.size().x > 17.0,
        "an empty text takes no share of the edge"
    );
}

#[test]
fn two_top_corner_texts_on_a_small_cell_share_the_top_edge_without_overlap() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let rect = row([100.0, 100.0], [136.0, 136.0]);
    let both = cell_with_corners(
        rect,
        band,
        Corners {
            top_left: corner("A", PALE),
            top_right: corner("85%", YELLOW),
            ..Corners::default()
        },
    );
    let left_only = cell_with_corners(
        rect,
        band,
        Corners {
            top_left: corner("12345678901234567890", PALE),
            ..Corners::default()
        },
    );

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&both),
            &[],
        );
    });
    let (alone_shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&left_only),
            &[],
        );
    });

    let letter = shapes
        .iter()
        .find(|shape| text_string(shape) == Some("A"))
        .expect("A is painted")
        .visual_bounding_rect();
    let percent = shapes
        .iter()
        .filter(|shape| galley_of(shape).is_some_and(|galley| galley.job.text.starts_with('8')))
        .map(egui::Shape::visual_bounding_rect)
        .next()
        .expect("the percentage is painted");
    assert!(
        !letter.intersects(percent),
        "{letter:?} overlaps {percent:?}"
    );
    for bounds in [letter, percent] {
        assert!(egui_rect(rect).contains_rect(bounds), "{bounds:?}");
        assert!(bounds.center().y < egui_rect(rect).center().y, "{bounds:?}");
    }
    assert!(letter.center().x < percent.center().x);
    let alone = alone_shapes
        .iter()
        .find_map(galley_of)
        .expect("the long text is painted");
    assert!(alone.elided);
    assert!(alone.size().x <= 34.0, "{}", alone.size().x);
    assert!(alone.size().x > 17.0, "alone it gets the whole edge");
}

fn long_strings() -> Vec<String> {
    let mut strings: Vec<String> = (1..=12).map(|n| "W".repeat(n)).collect();
    strings.extend((1..=20).map(|n| "1234567890".repeat(2)[..n].to_owned()));
    strings.extend((1..=20).map(|n| "iW".repeat(10)[..n].to_owned()));
    strings
}

fn painted_bounds(window: egui::Rect, cell: &CellPaint) -> Vec<egui::Rect> {
    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(cell),
            &[],
        );
    });
    shapes
        .iter()
        .filter(|shape| galley_of(shape).is_some())
        .map(egui::Shape::visual_bounding_rect)
        .collect()
}

#[test]
fn a_lone_long_corner_text_stays_inside_the_box() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    for size in [96.0, 36.0] {
        let rect = row([100.0, 100.0], [100.0 + size, 100.0 + size]);
        for text in long_strings() {
            for right in [false, true] {
                let only = corner(&text, PALE);
                let corners = if right {
                    Corners {
                        bottom_right: only,
                        ..Corners::default()
                    }
                } else {
                    Corners {
                        bottom_left: only,
                        ..Corners::default()
                    }
                };
                let boxed = cell_with_corners(rect, band, corners);

                let bounds = painted_bounds(window, &boxed);

                assert_eq!(bounds.len(), 1, "{text:?}");
                assert!(
                    egui_rect(rect).contains_rect(bounds[0]),
                    "{size}pt {text:?} right={right}: {:?} outside {rect:?}",
                    bounds[0]
                );
            }
        }
    }
}

#[test]
fn two_long_corner_texts_on_one_edge_of_a_small_cell_do_not_overlap() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let rect = row([100.0, 100.0], [136.0, 136.0]);
    for text in long_strings() {
        let boxed = cell_with_corners(
            rect,
            band,
            Corners {
                bottom_left: corner(&text, PALE),
                bottom_right: corner(&text, YELLOW),
                ..Corners::default()
            },
        );

        let bounds = painted_bounds(window, &boxed);

        assert_eq!(bounds.len(), 2, "{text:?}");
        assert!(
            !bounds[0].intersects(bounds[1]),
            "{text:?}: {:?} overlaps {:?}",
            bounds[0],
            bounds[1]
        );
        for bound in bounds {
            assert!(
                egui_rect(rect).contains_rect(bound),
                "{text:?}: {bound:?} outside the box"
            );
        }
    }
}

#[test]
fn a_corner_colour_with_alpha_is_painted_straight_alpha() {
    let window = screen(1280.0, 720.0);
    let band = row([60.0, 56.0], [460.0, 664.0]);
    let faint = cell_with_corners(
        row([100.0, 100.0], [196.0, 196.0]),
        band,
        Corners {
            top_left: corner("A", [200, 100, 50, 128]),
            ..Corners::default()
        },
    );

    let (shapes, _) = shapes_of(window, |ctx| {
        paint_menu(
            ctx,
            &Palette::default(),
            &[],
            &[],
            std::slice::from_ref(&faint),
            &[],
        );
    });

    let (_, color, _) = painted(&shapes, "A");
    assert_eq!(
        color,
        egui::Color32::from_rgba_unmultiplied(200, 100, 50, 128)
    );
}
