use super::{FormControls, MenuAction, MenuItem, Screen, ScreenSpec, UiComponent};
use flagstone_game::scene_builders::WorldSpec;

pub struct NewWorldMenu {
    spec: ScreenSpec,
    name_input: String,
    seed_input: String,
    size_xz: u32,
}

impl NewWorldMenu {
    pub fn new() -> Self {
        Self {
            spec: ScreenSpec::default(),
            name_input: String::from("New World"),
            seed_input: String::new(),
            size_xz: 128,
        }
    }
}

impl Default for NewWorldMenu {
    fn default() -> Self {
        Self::new()
    }
}

// Implement UiComponent (base trait)
impl UiComponent for NewWorldMenu {
    fn name(&self) -> &'static str {
        "new_world"
    }

    #[expect(clippy::too_many_lines, reason = "existing debt")]
    fn render(&mut self, ui: &mut egui::Ui) -> Vec<MenuItem> {
        let mut items: Vec<MenuItem> = Vec::new();

        // Top panel: title area
        egui::Panel::top("new_world_top").show(ui, |ui| {
            // Use same gutter percentage as content area (30%)
            let avail = ui.available_width();
            let gutter = FormControls::calculate_gutter(avail, 0.30);

            ui.horizontal(|ui| {
                ui.add_space(gutter);
                ui.allocate_ui_with_layout(
                    egui::vec2((avail - 2.0 * gutter).max(0.0), 0.0),
                    egui::Layout::top_down(egui::Align::Center),
                    |ui| {
                        ui.add_space(16.0);
                        ui.heading("Create New World");
                        ui.add_space(12.0);
                    },
                );
                ui.add_space(gutter);
            });
        });

        // Bottom panel: buttons reserved at the bottom
        egui::Panel::bottom("new_world_bottom").show(ui, |ui| {
            // Use same gutter percentage as content area (30%)
            let avail = ui.available_width();
            let gutter = FormControls::calculate_gutter(avail, 0.30);

            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.add_space(gutter);
                ui.allocate_ui_with_layout(
                    egui::vec2((avail - 2.0 * gutter).max(0.0), 0.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let cont =
                            ui.add(egui::Button::new("Continue").min_size(egui::vec2(120.0, 36.0)));
                        ui.add_space(12.0);
                        let cancel =
                            ui.add(egui::Button::new("Back").min_size(egui::vec2(120.0, 36.0)));

                        if cont.clicked() {
                            let name = self.name_input.trim().to_string();
                            let name = if name.is_empty() {
                                String::from("New World")
                            } else {
                                name.chars().take(64).collect()
                            };
                            let seed = match self.seed_input.trim() {
                                "" => None,
                                s => s.parse::<u64>().ok(),
                            };
                            let spec = WorldSpec {
                                name,
                                seed,
                                size_xz: self.size_xz,
                                day_length_seconds: 600.0, // Default 10 minute days
                                night_length_seconds: 420.0, // Default 7 minute nights
                                initial_time_of_day: 6.0,  // Start at dawn
                            };
                            items.push(MenuItem {
                                action: MenuAction::GenerateWorld(spec),
                                rect: Some(cont.rect),
                                enabled: true,
                                clicked: true,
                                hovered: false,
                            });
                        }

                        if cancel.clicked() {
                            items.push(MenuItem {
                                action: MenuAction::ShowMenu("start".to_string()),
                                rect: Some(cancel.rect),
                                enabled: true,
                                clicked: true,
                                hovered: false,
                            });
                        }
                    },
                );
                ui.add_space(gutter);
            });
            ui.add_space(16.0);
        });

        // Central panel: form fields inside a scroll area
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Use percentage-based gutters (30% on each side)
                    let avail = ui.available_width();
                    let gutter = FormControls::calculate_gutter(avail, 0.30);

                    ui.horizontal(|ui| {
                        ui.add_space(gutter);
                        ui.allocate_ui_with_layout(
                            egui::vec2((avail - 2.0 * gutter).max(0.0), 0.0),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.vertical_centered(|ui| {
                                    // field sizing same as settings
                                    let label_width: f32 = 150.0;
                                    let field_width: f32 = 360.0;

                                    // World Name
                                    ui.horizontal(|ui| {
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(label_width, 0.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.label("World Name");
                                            },
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add_sized(
                                                    egui::vec2(field_width, 28.0),
                                                    egui::TextEdit::singleline(
                                                        &mut self.name_input,
                                                    ),
                                                );
                                            },
                                        );
                                    });

                                    ui.add_space(8.0);

                                    // Seed
                                    ui.horizontal(|ui| {
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(label_width, 0.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.label("Seed (optional)");
                                            },
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.add_sized(
                                                    egui::vec2(field_width, 28.0),
                                                    egui::TextEdit::singleline(
                                                        &mut self.seed_input,
                                                    ),
                                                );
                                            },
                                        );
                                    });

                                    ui.add_space(8.0);

                                    ui.horizontal(|ui| {
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(label_width, 0.0),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.label("World Size");
                                            },
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let slider_width = field_width;
                                                ui.spacing_mut().slider_width = slider_width - 60.0; // Account for value display and padding
                                                ui.add(
                                                    egui::Slider::new(&mut self.size_xz, 64..=256)
                                                        .min_decimals(0),
                                                );
                                            },
                                        );
                                    });

                                    ui.add_space(12.0);
                                });
                            },
                        );
                        ui.add_space(gutter);
                    });
                });
        });

        items
    }

    fn on_show(&mut self) {
        // Generate a random u64 seed when the menu is shown and populate the
        // seed input field so the user sees a pre-filled value they can keep
        // or edit. Use rand::random which works across editions and avoids
        // method name conflicts with newer Rust keywords.
        let seed: u64 = rand::random();
        self.seed_input = seed.to_string();
    }

    fn as_any(&self) -> &dyn std::any::Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn std::any::Any {
        self
    }
}

// Implement Screen (specialized trait)
impl Screen for NewWorldMenu {
    fn spec(&self) -> &ScreenSpec {
        &self.spec
    }
}
