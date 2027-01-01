//! The weight bar on the gear and loot screens is painted in the colour of the load.

use crate::game::hud_draw::load_icon_color;
use crate::game::test_fixtures::*;
use crate::game::*;
use moho_app::{HeadlessLoop, LoopConfig};
use moho_ui_shell::PaintRole;

const SIZE: [f32; 2] = [1280.0, 720.0];

fn color32(color: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(color[0], color[1], color[2], color[3])
}

fn collect_rects(shape: &egui::Shape, out: &mut Vec<(egui::Rect, egui::Color32)>) {
    match shape {
        egui::Shape::Rect(rect) => out.push((rect.rect, rect.fill)),
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_rects(shape, out)),
        _ => {}
    }
}

/// Every filled rectangle the shell paints for a frame of `game`, in paint order.
fn rects_painted(game: &mut SearchlightGame) -> Vec<(egui::Rect, egui::Color32)> {
    let mut renderer = SettingsRenderer::default();
    draw_frame(game, &mut renderer);
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(SIZE[0], SIZE[1]),
        )),
        ..egui::RawInput::default()
    };
    let mut output = ctx.run_ui(input, |ui| game.stage.shell().paint(ui.ctx()));
    let mut rects = Vec::new();
    for clipped in &output.shapes {
        collect_rects(&clipped.shape, &mut rects);
    }
    output.textures_delta.clear();
    rects
}

fn yellow() -> egui::Color32 {
    color32(load_icon_color(hud::LoadIcon::Yellow))
}

fn red() -> egui::Color32 {
    color32(load_icon_color(hud::LoadIcon::Red))
}

/// The weight bar as painted: its track, its fill, and the colours of the other rectangles
/// that cover exactly the fill.
struct PaintedBar {
    track: egui::Rect,
    fill: egui::Rect,
    over_fill: Vec<egui::Color32>,
}

fn same_rect(a: egui::Rect, b: egui::Rect) -> bool {
    (a.min - b.min).abs().max_elem() < 0.01 && (a.max - b.max).abs().max_elem() < 0.01
}

fn weight_bar(game: &mut SearchlightGame) -> PaintedBar {
    let rects = rects_painted(game);
    let of = |color: [u8; 4]| {
        rects
            .iter()
            .find(|(_, fill)| *fill == color32(color))
            .map(|(rect, _)| *rect)
    };
    let track = of(PaintRole::StatTrack.default_color()).expect("the bar's track is painted");
    let fill = of(PaintRole::StatFill.default_color()).expect("the bar's fill is painted");
    let over_fill = rects
        .iter()
        .filter(|(rect, color)| {
            same_rect(*rect, fill)
                && *color != color32(PaintRole::StatFill.default_color())
                && *color != color32(PaintRole::StatTrack.default_color())
        })
        .map(|(_, color)| *color)
        .collect();
    PaintedBar {
        track,
        fill,
        over_fill,
    }
}

fn gear_carrying(kg: f32) -> SearchlightGame {
    let mut game = game_carrying(kg);
    open_gear_screen(&mut game);
    game
}

#[test]
fn the_weight_bar_is_painted_in_the_colour_of_the_load() {
    let cases = [
        (15.0, None),
        (20.0, Some(yellow())),
        (25.0, Some(yellow())),
        (30.0, Some(red())),
    ];

    for (kg, colour) in cases {
        let mut game = gear_carrying(kg);

        let bar = weight_bar(&mut game);

        let expected: Vec<egui::Color32> = colour.into_iter().collect();
        assert_eq!(bar.over_fill, expected, "{kg} kg of 30");
        assert!(
            bar.fill.width() > 0.0 && bar.fill.width() <= bar.track.width() + 0.01,
            "{kg} kg: the fill sits in the track: {bar:?}",
            bar = (bar.fill, bar.track)
        );
    }
}

#[test]
fn the_loot_screens_weight_bar_takes_the_same_colour() {
    let cases = [
        (15.0, None),
        (20.0, Some(yellow())),
        (25.0, Some(yellow())),
        (30.0, Some(red())),
    ];

    for (kg, colour) in cases {
        let (mut game, _clock) = game_looting(weighed_loot_config(0.0, kg));

        let bar = weight_bar(&mut game);

        let expected: Vec<egui::Color32> = colour.into_iter().collect();
        assert_eq!(bar.over_fill, expected, "{kg} kg of 30 on the loot screen");
    }
}

#[test]
fn a_bar_over_capacity_is_red_to_its_end() {
    let mut game = gear_carrying(33.0);

    let bar = weight_bar(&mut game);

    assert_eq!(bar.over_fill, [red()]);
    assert!(
        same_rect(bar.fill, bar.track),
        "the fill and its red run the whole track: {:?} in {:?}",
        bar.fill,
        bar.track
    );
}

#[test]
fn a_bar_drops_its_red_when_the_load_falls_to_fine_with_the_screen_open() {
    let (mut game, mut clock) = game_looting(weighed_loot_config(0.0, 30.0));
    let red_at_first = weight_bar(&mut game).over_fill;

    game.queue_move(0, crate::inventory::INVENTORY, crate::inventory::BODY, None);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    HeadlessLoop::new(LoopConfig::new(60)).advance(&mut game, std::time::Duration::ZERO);
    let texts = texts_painted_at(&mut game, SIZE);
    let after = weight_bar(&mut game).over_fill;

    assert_eq!(red_at_first, [red()], "30 kg of 30 cannot move");
    assert!(is_painted(&texts, "0.0 of 30.0 kg"), "the load fell to 0");
    assert_eq!(after, [], "no stale colour over the fill");
}

#[test]
fn the_bar_changes_colour_as_the_load_does() {
    let (mut game, mut clock) = game_looting(weighed_loot_config(10.0, 15.0));
    let before = weight_bar(&mut game).over_fill;

    game.queue_take(0, crate::inventory::BODY);
    let command = game.command();
    tick_with(&mut game, &mut clock, &command);
    HeadlessLoop::new(LoopConfig::new(60)).advance(&mut game, std::time::Duration::ZERO);
    let after = weight_bar(&mut game).over_fill;

    assert_eq!(before, [], "15 kg of 30 is fine");
    assert_eq!(after, [yellow()], "25 kg of 30 cannot sprint");
}
