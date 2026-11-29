//! Times the CPU cost of a busy HUD frame: 64 dots, one panel with three lines and 64 texts.
//! Prints the median of `paint` + `tessellate` + `to_ui_frame` over 1,000 frames, so the figure
//! can be compared to the 0.2 ms budget on the floor machine.
//!
//! ```text
//! cargo run --release -p moho_ui_shell --example hud_budget
//! ```

use std::collections::BTreeMap;
use std::error::Error;
use std::io::Write as _;
use std::time::{Duration, Instant};

use moho_ui_shell::paint_map::to_ui_frame;
use moho_ui_shell::{
    Anchor, Console, Dot, InsetBorder, Polygon, ScreenRect, ScreenShape, ScreenText, ShapeKind,
    UiShell,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const FRAMES: usize = 1_000;
const SCREEN: [f32; 2] = [1920.0, 1080.0];
const DOTS: usize = 64;
const TEXTS: usize = 64;
const LINES: [&str; 3] = ["Carbine", "5.45 mm, 30 rounds", "Pick up [F]"];

fn main() -> Result<()> {
    let (console, _) = Console::<()>::new(&BTreeMap::new());
    let mut shell: UiShell<(), ()> = UiShell::new(console);
    let ctx = egui::Context::default();

    let mut times = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        queue(&mut shell)?;
        let started = Instant::now();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(SCREEN[0], SCREEN[1]),
            )),
            ..egui::RawInput::default()
        };
        let output = ctx.run_ui(input, |ui| shell.paint(ui.ctx()));
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let frame = to_ui_frame(&primitives, output.textures_delta, output.pixels_per_point);
        let elapsed = started.elapsed();
        // The frame is what a renderer would consume; keep it from being optimised away.
        std::hint::black_box(&frame);
        times.push(elapsed);
    }

    times.sort_unstable();
    let median: Duration = times[times.len() / 2];
    writeln!(
        std::io::stdout(),
        "median of {FRAMES} frames: {:.3} ms",
        median.as_secs_f64() * 1000.0
    )?;
    Ok(())
}

/// Queues the HUD under test for one frame.
fn queue(shell: &mut UiShell<(), ()>) -> Result<()> {
    let mut shapes: Vec<ScreenShape> = (0..DOTS)
        .map(|i| ScreenShape {
            shape: ShapeKind::Dot(Dot {
                radius: 5.0,
                rim: 2.0,
                fill: [255, 255, 255, 200],
                border: None,
            }),
            anchor: Anchor::TopLeft,
            offset: [40.0 + 20.0 * (i % 32) as f32, 40.0 + 20.0 * (i / 32) as f32],
            alpha: 1.0,
            clip: None,
        })
        .collect();
    let panel_clip = ScreenRect {
        min: [800.0, 400.0],
        max: [1100.0, 520.0],
    };
    shapes.push(ScreenShape {
        shape: ShapeKind::Polygon(Polygon {
            points: vec![
                [12.0, 0.0],
                [288.0, 0.0],
                [300.0, 12.0],
                [300.0, 108.0],
                [288.0, 120.0],
                [12.0, 120.0],
                [0.0, 108.0],
                [0.0, 12.0],
            ],
            fill: [12, 14, 18, 140],
            border: Some(InsetBorder {
                width: 1.0,
                inset: 2.0,
                color: [220, 220, 220, 255],
            }),
        }),
        anchor: Anchor::TopLeft,
        offset: [800.0, 400.0],
        alpha: 1.0,
        clip: Some(panel_clip),
    });
    shell.set_shapes(shapes)?;

    let mut texts: Vec<ScreenText> = LINES
        .iter()
        .enumerate()
        .map(|(i, line)| ScreenText {
            text: (*line).to_owned(),
            anchor: Anchor::TopLeft,
            offset: [816.0, 416.0 + 28.0 * i as f32],
            size: 16.0,
            color: [240, 240, 240, 255],
            clip: Some(panel_clip),
        })
        .collect();
    texts.extend((0..TEXTS).map(|i| ScreenText {
        text: format!("{i:02} / 30"),
        anchor: Anchor::TopLeft,
        offset: [
            40.0 + 80.0 * (i % 16) as f32,
            120.0 + 24.0 * (i / 16) as f32,
        ],
        size: 16.0,
        color: [255, 255, 255, 255],
        clip: None,
    }));
    shell.set_texts(texts)?;
    Ok(())
}
