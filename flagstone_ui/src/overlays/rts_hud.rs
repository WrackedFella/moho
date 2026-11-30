//! RTS HUD overlay — visible during isometric/RTS camera mode.
//!
//! Draws the time of day, the view-height slider and the selection panel, and reports the
//! player's pick through `take_intents`.

use super::overlay_manager::{HudData, HudIntents, Overlay, SelectionHud, ViewHeightHud};

const SLIDER_LENGTH: f32 = 200.0;

/// Isometric / RTS gameplay HUD.
#[derive(Debug)]
pub struct RtsHud {
    visible: bool,
    /// The step the player picked, until `take_intents` hands it over.
    chosen: Option<i32>,
    /// Whether the mine control was clicked, until `take_intents` hands it over.
    mine_toggled: bool,
}

impl RtsHud {
    pub fn new() -> Self {
        Self {
            visible: true,
            chosen: None,
            mine_toggled: false,
        }
    }
}

impl Default for RtsHud {
    fn default() -> Self {
        Self::new()
    }
}

impl Overlay for RtsHud {
    fn name(&self) -> &'static str {
        "rts_hud"
    }

    fn is_visible(&self) -> bool {
        self.visible
    }

    fn set_visible(&mut self, visible: bool) {
        self.visible = visible;
    }

    fn render(&mut self, ui: &mut egui::Ui, data: &HudData) {
        if !self.visible || data.is_fps_mode {
            return;
        }

        render_mode_label(ui);
        self.mine_toggled |= render_mine_control(ui, data.mine_designation_active);
        render_time_of_day(ui, data.time_of_day);
        if let Some(view_height) = data.view_height {
            self.chosen = render_view_height(ui, view_height).or(self.chosen);
        }
        if let Some(selection) = &data.selection {
            render_selection(ui, selection);
        }
        if !data.colony_stock.is_empty() {
            render_colony_stock(ui, &data.colony_stock);
        }
    }

    fn take_intents(&mut self, out: &mut HudIntents) {
        out.view_level = self.chosen.take().or(out.view_level);
        out.toggle_mine_designation |= std::mem::take(&mut self.mine_toggled);
    }
}

/// The selected pawn's panel under the mine control and its hint. An egui area, so a press on it is
/// consumed before it can clear the selection.
fn render_selection(ui: &mut egui::Ui, selection: &SelectionHud) {
    let colour = egui::Color32::from_rgb(220, 220, 200);
    egui::Area::new("rts_selection".into())
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(12.0, 84.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_premultiplied(0, 0, 0, 120))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(&selection.title)
                            .font(egui::FontId::proportional(16.0))
                            .color(colour),
                    );
                    if let Some(tool) = &selection.tool {
                        ui.label(egui::RichText::new(format!("Tool: {tool}")).color(colour));
                    }
                    for (name, count) in &selection.carried {
                        ui.label(egui::RichText::new(format!("{name}: {count}")).color(colour));
                    }
                });
        });
}

/// The colony's totals, one `R<id> ×n` line per resource, under the clock.
fn render_colony_stock(ui: &mut egui::Ui, stock: &[(u32, u32)]) {
    egui::Area::new("rts_colony_stock".into())
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 44.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_premultiplied(0, 0, 0, 120))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    for (resource_id, count) in stock {
                        ui.label(
                            egui::RichText::new(format!("R{resource_id} ×{count}"))
                                .color(egui::Color32::from_rgb(220, 220, 200)),
                        );
                    }
                });
        });
}

/// The mining-designation toggle under the mode label; true on the frame it is clicked.
fn render_mine_control(ui: &mut egui::Ui, active: bool) -> bool {
    egui::Area::new("rts_mine_control".into())
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(12.0, 36.0))
        .show(ui.ctx(), |ui| {
            let button = ui.add(egui::Button::new("Mine").selected(active));
            if active {
                ui.label(
                    egui::RichText::new("Click a block to mark or unmark it")
                        .color(egui::Color32::from_rgb(220, 220, 200)),
                );
            }
            button
        })
        .inner
        .clicked()
}

/// Vertical view-height slider on the right edge, below the minimap and the clock.
/// Returns the step the player moved it to this frame, if any.
fn render_view_height(ui: &mut egui::Ui, view: ViewHeightHud) -> Option<i32> {
    egui::Area::new("rts_view_height".into())
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 200.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_premultiplied(0, 0, 0, 120))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    let text = if view.level >= view.top {
                        "All".to_owned()
                    } else {
                        view.level.to_string()
                    };
                    ui.label(
                        egui::RichText::new(text).color(egui::Color32::from_rgb(220, 220, 200)),
                    );
                    ui.spacing_mut().slider_width = SLIDER_LENGTH;
                    let mut level = view.level;
                    ui.add(
                        egui::Slider::new(&mut level, view.floor + 1..=view.top)
                            .vertical()
                            .integer()
                            .show_value(false),
                    )
                    .changed()
                    .then_some(level)
                })
                .inner
        })
        .inner
}

fn render_mode_label(ui: &mut egui::Ui) {
    egui::Area::new("rts_mode_label".into())
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(12.0, 8.0))
        .show(ui.ctx(), |ui| {
            ui.label(
                egui::RichText::new("Strategy")
                    .font(egui::FontId::proportional(16.0))
                    .color(egui::Color32::from_rgb(220, 220, 200)),
            );
        });
}

/// Time-of-day badge in the top-right corner.
fn render_time_of_day(ui: &mut egui::Ui, time: f32) {
    let hours = time.floor() as u32 % 24;
    let minutes = ((time - time.floor()) * 60.0).floor() as u32;
    let label = format!("{hours:02}:{minutes:02}");

    egui::Area::new("rts_time_display".into())
        .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-12.0, 8.0))
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(egui::Color32::from_rgba_premultiplied(0, 0, 0, 120))
                .inner_margin(egui::Margin::same(6))
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(label)
                            .font(egui::FontId::proportional(16.0))
                            .color(egui::Color32::from_rgb(220, 220, 200)),
                    );
                });
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::overlays::overlay_manager::{HudIntents, SelectionHud, ViewHeightHud};
    use crate::overlays::test_support::{
        input, rect_of, run_ui, second_frame, small_rect_centers, texts,
    };

    const FLOOR: i32 = 0;
    const TOP: i32 = 20;
    /// The handle is the only drawn rectangle with both sides under this.
    const HANDLE_MAX_SIDE: f32 = 20.0;
    /// The 12 px screen gap plus the 6 px frame margin the handle sits inside.
    const RIGHT_GAP: f32 = 18.0;

    fn strategy_data(level: i32) -> HudData {
        HudData {
            is_fps_mode: false,
            view_height: Some(ViewHeightHud {
                floor: FLOOR,
                top: TOP,
                level,
            }),
            ..Default::default()
        }
    }

    fn frame(
        ctx: &egui::Context,
        hud: &mut RtsHud,
        data: &HudData,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        run_ui(ctx, input(events), |ui| hud.render(ui, data))
    }

    /// The slider handle's centre once the HUD has settled; `None` when no slider is drawn.
    fn handle_of(data: &HudData) -> Option<egui::Pos2> {
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        frame(&ctx, &mut hud, data, Vec::new());
        small_rect_centers(&frame(&ctx, &mut hud, data, Vec::new()), HANDLE_MAX_SIDE)
            .first()
            .copied()
    }

    fn handle_at(level: i32) -> egui::Pos2 {
        handle_of(&strategy_data(level)).expect("the slider draws its handle")
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Presses the handle of a slider at `level`, drags to `to` and releases; returns the
    /// HUD, its context and the intents the drag left.
    fn drag_from_level(level: i32, to: egui::Pos2) -> (egui::Context, RtsHud, HudIntents) {
        let from = handle_at(level);
        let data = strategy_data(level);
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        frame(&ctx, &mut hud, &data, Vec::new());
        frame(&ctx, &mut hud, &data, vec![egui::Event::PointerMoved(from)]);
        frame(&ctx, &mut hud, &data, vec![button(from, true)]);
        frame(&ctx, &mut hud, &data, vec![egui::Event::PointerMoved(to)]);
        frame(&ctx, &mut hud, &data, vec![button(to, false)]);
        let mut intents = HudIntents::default();
        hud.take_intents(&mut intents);
        (ctx, hud, intents)
    }

    #[test]
    fn dragging_the_slider_records_a_level() {
        let target = TOP - 8;
        let from = handle_at(TOP);
        let to = egui::pos2(from.x, handle_at(target).y);

        let (_ctx, mut hud, intents) = drag_from_level(TOP, to);

        assert_eq!(intents.view_level, Some(target));
        let mut again = HudIntents::default();
        hud.take_intents(&mut again);
        assert_eq!(
            again,
            HudIntents::default(),
            "the choice is handed over once"
        );
    }

    #[test]
    fn dragging_past_the_bottom_stops_one_layer_above_the_floor() {
        let lowest = handle_at(FLOOR + 1);
        let past_bottom = egui::pos2(lowest.x, lowest.y + 150.0);

        let (_ctx, _hud, intents) = drag_from_level(TOP - 3, past_bottom);

        assert_eq!(intents.view_level, Some(FLOOR + 1));
    }

    #[test]
    fn the_slider_sits_inside_the_screen() {
        let screen = input(Vec::new()).screen_rect.expect("tests set a screen");

        let handle = handle_at(TOP - 3);

        assert!(screen.contains(handle), "{handle:?} outside {screen:?}");
        assert!(
            handle.x <= screen.right() - RIGHT_GAP,
            "{handle:?} is pressed against the right edge of {screen:?}"
        );
    }

    #[test]
    fn a_drag_between_steps_settles_on_a_whole_layer() {
        let step = TOP - 10;
        let upper = handle_at(step);
        let lower = handle_at(step - 1);
        let between = egui::pos2(upper.x, upper.y + 0.4 * (lower.y - upper.y));

        let (ctx, mut hud, intents) = drag_from_level(TOP - 3, between);

        assert_eq!(
            intents.view_level,
            Some(step),
            "settles on the nearer step, not the one below"
        );
        let settled = strategy_data(step);
        frame(&ctx, &mut hud, &settled, Vec::new());
        let output = frame(&ctx, &mut hud, &settled, Vec::new());
        assert!(texts(&output).contains(&step.to_string()));
    }

    #[test]
    fn the_top_step_reads_all() {
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        let top = strategy_data(TOP);
        frame(&ctx, &mut hud, &top, Vec::new());
        let at_top = texts(&frame(&ctx, &mut hud, &top, Vec::new()));

        let below = strategy_data(TOP - 3);
        let ctx = egui::Context::default();
        frame(&ctx, &mut hud, &below, Vec::new());
        let lower = texts(&frame(&ctx, &mut hud, &below, Vec::new()));

        assert!(at_top.contains(&"All".to_string()), "{at_top:?}");
        assert!(!at_top.contains(&TOP.to_string()), "{at_top:?}");
        assert!(lower.contains(&(TOP - 3).to_string()), "{lower:?}");
        assert!(!lower.contains(&"All".to_string()), "{lower:?}");
    }

    #[test]
    fn no_slider_in_first_person() {
        let strategy = strategy_data(TOP - 3);
        let first_person = HudData {
            is_fps_mode: true,
            ..strategy_data(TOP - 3)
        };

        assert!(
            handle_of(&strategy).is_some(),
            "the slider shows in strategy"
        );
        assert!(handle_of(&first_person).is_none());
    }

    #[test]
    fn no_slider_without_a_world() {
        let world = strategy_data(TOP);
        let none = HudData {
            view_height: None,
            ..strategy_data(TOP)
        };

        assert!(handle_of(&world).is_some(), "the slider shows with a world");
        assert!(handle_of(&none).is_none());
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        frame(&ctx, &mut hud, &none, Vec::new());
        let output = frame(&ctx, &mut hud, &none, Vec::new());
        assert!(!texts(&output).contains(&"All".to_string()));
    }

    const MINE_LABEL: &str = "Mine";

    fn mine_data(active: bool) -> HudData {
        HudData {
            mine_designation_active: active,
            ..strategy_data(TOP)
        }
    }

    /// A settled HUD frame for `data`, and the context and HUD that drew it.
    fn settled(data: &HudData) -> (egui::Context, RtsHud, egui::FullOutput) {
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        frame(&ctx, &mut hud, data, Vec::new());
        let output = frame(&ctx, &mut hud, data, Vec::new());
        (ctx, hud, output)
    }

    #[test]
    fn the_mine_control_reports_a_toggle_once() {
        let data = mine_data(false);
        let (ctx, mut hud, output) = settled(&data);
        let mut before = HudIntents::default();
        hud.take_intents(&mut before);
        let at = rect_of(&output, MINE_LABEL).center();

        frame(&ctx, &mut hud, &data, vec![egui::Event::PointerMoved(at)]);
        frame(&ctx, &mut hud, &data, vec![button(at, true)]);
        frame(&ctx, &mut hud, &data, vec![button(at, false)]);
        let mut clicked = HudIntents::default();
        hud.take_intents(&mut clicked);
        frame(&ctx, &mut hud, &data, Vec::new());
        let mut again = HudIntents::default();
        hud.take_intents(&mut again);

        assert_eq!(before, HudIntents::default(), "no click, no toggle");
        assert!(clicked.toggle_mine_designation, "the click is reported");
        assert_eq!(clicked.view_level, None, "and nothing else");
        assert_eq!(
            again,
            HudIntents::default(),
            "the toggle is handed over once"
        );
    }

    #[test]
    fn the_mine_control_shows_whether_it_is_active() {
        let (_ctx, _hud, inactive) = settled(&mine_data(false));
        let (_ctx, _hud, active) = settled(&mine_data(true));

        assert!(texts(&inactive).contains(&MINE_LABEL.to_string()));
        assert!(texts(&active).contains(&MINE_LABEL.to_string()));
        assert!(
            inactive.shapes != active.shapes,
            "the control draws the same whether or not the designation is active"
        );
    }

    #[test]
    fn no_mine_control_in_first_person() {
        let strategy = mine_data(false);
        let first_person = HudData {
            is_fps_mode: true,
            ..mine_data(false)
        };

        let (_ctx, _hud, in_strategy) = settled(&strategy);
        let (_ctx, _hud, in_first_person) = settled(&first_person);

        assert!(texts(&in_strategy).contains(&MINE_LABEL.to_string()));
        assert!(!texts(&in_first_person).contains(&MINE_LABEL.to_string()));
    }

    #[test]
    fn strategy_hud_names_the_mode() {
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        let strategy = strategy_data(TOP);
        frame(&ctx, &mut hud, &strategy, Vec::new());

        let drawn = texts(&frame(&ctx, &mut hud, &strategy, Vec::new()));

        assert!(drawn.contains(&"Strategy".to_string()), "{drawn:?}");
        assert!(!drawn.contains(&"First person".to_string()), "{drawn:?}");
    }

    #[test]
    fn strategy_hud_does_not_name_its_mode_in_first_person() {
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        let first_person = HudData {
            is_fps_mode: true,
            ..strategy_data(TOP)
        };
        frame(&ctx, &mut hud, &first_person, Vec::new());

        let drawn = texts(&frame(&ctx, &mut hud, &first_person, Vec::new()));

        assert!(!drawn.contains(&"Strategy".to_string()), "{drawn:?}");
    }

    fn pawn_panel(tool: Option<&str>, carried: &[(&str, u32)]) -> Option<SelectionHud> {
        Some(SelectionHud {
            title: "Pawn".to_owned(),
            tool: tool.map(str::to_owned),
            carried: carried
                .iter()
                .map(|&(name, count)| (name.to_owned(), count))
                .collect(),
        })
    }

    fn selected_data(is_fps_mode: bool) -> HudData {
        HudData {
            is_fps_mode,
            selection: pawn_panel(Some("Pickaxe"), &[("Iron ore", 12)]),
            ..strategy_data(TOP)
        }
    }

    fn settled_frame(ctx: &egui::Context, hud: &mut RtsHud, data: &HudData) -> egui::FullOutput {
        frame(ctx, hud, data, Vec::new());
        frame(ctx, hud, data, Vec::new())
    }

    fn drawn_texts(data: &HudData) -> Vec<String> {
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        texts(&settled_frame(&ctx, &mut hud, data))
    }

    #[test]
    fn selection_panel_lists_the_tool_and_carried_resources() {
        let drawn = drawn_texts(&selected_data(false));

        assert!(drawn.iter().any(|t| t.contains("Pawn")), "{drawn:?}");
        assert!(drawn.iter().any(|t| t.contains("Pickaxe")), "{drawn:?}");
        assert!(
            drawn
                .iter()
                .any(|t| t.contains("Iron ore") && t.contains("12")),
            "the count and the name are not on one line: {drawn:?}"
        );
    }

    #[test]
    fn selection_panel_omits_the_tool_line_when_nothing_is_equipped() {
        let data = HudData {
            selection: pawn_panel(None, &[("Iron ore", 12)]),
            ..selected_data(false)
        };

        let drawn = drawn_texts(&data);

        assert!(drawn.iter().any(|t| t.contains("Pawn")), "{drawn:?}");
        assert!(!drawn.iter().any(|t| t.contains("Pickaxe")), "{drawn:?}");
    }

    #[test]
    fn selection_panel_is_absent_without_a_selection() {
        let selected = drawn_texts(&selected_data(false));
        let none = HudData {
            selection: None,
            ..selected_data(false)
        };

        let drawn = drawn_texts(&none);

        assert!(
            selected.iter().any(|t| t.contains("Pawn")),
            "the panel shows when a pawn is selected"
        );
        assert!(!drawn.iter().any(|t| t.contains("Pawn")), "{drawn:?}");
        assert!(!drawn.iter().any(|t| t.contains("Iron ore")), "{drawn:?}");
    }

    #[test]
    fn selection_panel_is_hidden_in_first_person() {
        let strategy = drawn_texts(&selected_data(false));

        let first_person = drawn_texts(&selected_data(true));

        assert!(
            strategy.iter().any(|t| t.contains("Pawn")),
            "the panel shows in strategy"
        );
        assert!(
            !first_person.iter().any(|t| t.contains("Pawn")),
            "{first_person:?}"
        );
    }

    #[test]
    fn the_pointer_over_the_selection_panel_is_over_egui() {
        let data = selected_data(false);
        let ctx = egui::Context::default();
        let mut hud = RtsHud::new();
        let title = rect_of(&settled_frame(&ctx, &mut hud, &data), "Pawn");
        let panel = title.center();
        let screen = input(Vec::new()).screen_rect.expect("tests set a screen");
        let open_ground = egui::pos2(
            if title.max.x + 250.0 < screen.right() {
                title.max.x + 250.0
            } else {
                title.min.x - 250.0
            },
            if title.max.y + 250.0 < screen.bottom() {
                title.max.y + 250.0
            } else {
                title.min.y - 250.0
            },
        );

        frame(
            &ctx,
            &mut hud,
            &data,
            vec![egui::Event::PointerMoved(panel)],
        );
        let over_panel = ctx.is_pointer_over_egui();
        frame(
            &ctx,
            &mut hud,
            &data,
            vec![egui::Event::PointerMoved(open_ground)],
        );
        let over_ground = ctx.is_pointer_over_egui();

        assert!(over_panel, "a press on the panel would reach the world");
        assert!(
            !over_ground,
            "the pointer over open ground is not over the panel"
        );
    }

    fn stocked_data(is_fps_mode: bool) -> HudData {
        HudData {
            is_fps_mode,
            colony_stock: vec![(1, 3), (7, 12)],
            ..strategy_data(TOP)
        }
    }

    #[test]
    fn strategy_hud_lists_the_colony_totals() {
        let empty = drawn_texts(&strategy_data(TOP));

        let drawn = drawn_texts(&stocked_data(false));

        assert!(drawn.contains(&"R1 ×3".to_string()), "{drawn:?}");
        assert!(drawn.contains(&"R7 ×12".to_string()), "{drawn:?}");
        let first = drawn.iter().position(|t| t == "R1 ×3");
        let second = drawn.iter().position(|t| t == "R7 ×12");
        assert!(first < second, "listed in the order given: {drawn:?}");
        assert!(
            !empty.iter().any(|t| t.contains('×')),
            "no stock, no totals: {empty:?}"
        );
    }

    #[test]
    fn no_totals_in_first_person() {
        let whole_hud = |data: &HudData| {
            use crate::overlays::{
                ChunkDebugOverlay, DebugHud, FpsHud, GameplayHud, OverlayManager,
            };
            let mut manager = OverlayManager::new();
            manager.register(Box::new(FpsHud::new()));
            manager.register(Box::new(RtsHud::new()));
            manager.register(Box::new(DebugHud::new()));
            manager.register(Box::new(GameplayHud::new()));
            manager.register(Box::new(ChunkDebugOverlay::new()));
            manager.update_data(data.clone());
            let ctx = egui::Context::default();
            let mut drawn = Vec::new();
            for _ in 0..2 {
                drawn = texts(&run_ui(&ctx, input(Vec::new()), |ui| {
                    manager.render_all(ui);
                }));
            }
            drawn
        };

        let strategy = whole_hud(&stocked_data(false));
        let first_person = whole_hud(&stocked_data(true));

        assert!(
            strategy.iter().any(|t| t.starts_with("R7 ×")),
            "the totals show in strategy: {strategy:?}"
        );
        assert!(
            !first_person.iter().any(|t| t.contains('×')),
            "no totals line in any first-person overlay: {first_person:?}"
        );
    }

    #[test]
    fn render_time_of_day_shows_clock_in_top_right() {
        let ctx = egui::Context::default();

        let output = second_frame(&ctx, |ui| render_time_of_day(ui, 7.25));
        let bounds = rect_of(&output, "07:15");

        assert_eq!(texts(&output), ["07:15"]);
        assert!(bounds.center().x > 400.0, "not on the right: {bounds:?}");
        assert!(
            bounds.max.x <= 800.0 - 12.0 + 0.5,
            "past margin: {bounds:?}"
        );
        assert!(bounds.min.y < 100.0, "not at top: {bounds:?}");
    }
}
