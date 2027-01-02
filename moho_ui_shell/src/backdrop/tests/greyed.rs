use super::cells::clipped_shapes_of;
use super::*;

const GREY: [u8; 4] = [9, 8, 7, 100];
const TIP_PANEL: [u8; 4] = [1, 2, 3, 255];

/// The shapes in paint order, each with its clip rectangle.
type Painted = Vec<(egui::Rect, egui::Shape)>;

fn band() -> Rect {
    row([60.0, 56.0], [460.0, 664.0])
}

/// A box in the band with the default stroke, named `label`, at `left`.
fn boxed(label: &str, left: f32) -> CellPaint {
    cell(
        row([left, 100.0], [left + 48.0, 148.0]),
        band(),
        PaintRole::Text.default_color(),
        1.0,
        Some(label),
    )
}

/// A "Bandage" box with a corner text, an "Ammo box" and a "Gauze" box with an overlay.
fn three_boxes() -> [CellPaint; 3] {
    let bandage = CellPaint {
        corners: Corners {
            bottom_right: Some(CornerText {
                text: "x3".to_owned(),
                color: [255, 255, 255, 255],
            }),
            ..Corners::default()
        },
        ..boxed("Bandage", 100.0)
    };
    let gauze = CellPaint {
        overlay: Some(Overlay {
            icon: None,
            text: "Stops a bleed".to_owned(),
        }),
        ..boxed("Gauze", 300.0)
    };
    [bandage, boxed("Ammo box", 200.0), gauze]
}

/// A tooltip panel over the bandage and the gauze, with the text "Tip".
fn tip() -> TooltipPaint {
    TooltipPaint {
        role: PaintRole::TooltipPanel,
        panel: row([120.0, 90.0], [330.0, 170.0]),
        texts: vec![label("Tip", [0.0, 0.0])],
        bars: Vec::new(),
    }
}

fn painted(cells: &[CellPaint], greyed: &[FillPaint], tip: &TooltipPaint) -> Painted {
    let mut palette = Palette::default();
    palette.set(PaintRole::ItemGreyed, GREY);
    palette.set(PaintRole::TooltipPanel, TIP_PANEL);
    clipped_shapes_of(screen(1280.0, 720.0), |ctx| {
        paint_layers(
            ctx,
            &palette,
            &Layers {
                texts: &[],
                rows: &[],
                selection: None,
                backing: None,
                headers: &[],
                cells,
                greyed,
                marks: &[],
                tooltips: std::slice::from_ref(tip),
                bar: &[],
            },
        );
    })
}

/// Where in paint order `wanted` first holds.
fn first(shapes: &Painted, wanted: impl Fn(&egui::Shape) -> bool) -> Option<usize> {
    shapes.iter().position(|(_, shape)| wanted(shape))
}

#[test]
fn a_greyed_item_is_covered_over_its_box_and_under_the_tooltips() {
    let [bandage, ammo_box, gauze] = three_boxes();
    let greyed = [bandage.rect, gauze.rect].map(|rect| FillPaint { rect, clip: band() });
    let tip = tip();

    let shapes = painted(
        &[bandage.clone(), ammo_box.clone(), gauze.clone()],
        &greyed,
        &tip,
    );

    let fills: Vec<_> = shapes
        .iter()
        .enumerate()
        .filter_map(|(at, (clip, shape))| {
            filled(shape)
                .filter(|(_, fill)| *fill == color32(GREY))
                .map(|(rect, _)| (at, rect, *clip))
        })
        .collect();
    let placed: Vec<_> = fills.iter().map(|(_, rect, clip)| (*rect, *clip)).collect();
    assert_eq!(
        placed,
        [
            (egui_rect(bandage.rect), egui_rect(band())),
            (egui_rect(gauze.rect), egui_rect(band())),
        ],
        "one see-through fill over each greyed box, cut to its band, none over the ammo box: \
         {shapes:?}"
    );
    let (first_fill, last_fill) = (fills[0].0, fills[1].0);
    let stroke = |rect: Rect| {
        first(&shapes, |shape| {
            stroked(shape).is_some_and(|(found, ..)| found == egui_rect(rect))
        })
    };
    let text = |wanted: &str| first(&shapes, |shape| text_string(shape) == Some(wanted));
    let under_the_fill = [
        ("the bandage's stroke", stroke(bandage.rect)),
        ("the ammo box's stroke", stroke(ammo_box.rect)),
        ("the gauze's stroke", stroke(gauze.rect)),
        ("the bandage's name", text("Bandage")),
        ("the bandage's corner text", text("x3")),
        ("the ammo box's name", text("Ammo box")),
        ("the gauze's overlay name", text("Gauze")),
    ];
    for (which, at) in under_the_fill {
        let at = at.unwrap_or_else(|| panic!("{which} is painted: {shapes:?}"));
        assert!(at < first_fill, "{which} is painted under the fill");
    }
    let tip_panel = first(&shapes, |shape| {
        filled(shape) == Some((egui_rect(tip.panel), color32(TIP_PANEL)))
    })
    .expect("the tooltip's panel is painted");
    let tip_text = text("Tip").expect("the tooltip's text is painted");
    assert!(
        last_fill < tip_panel,
        "the tooltip's panel is over the fills"
    );
    assert!(tip_panel < tip_text);
}
