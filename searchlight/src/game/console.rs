//! console

use super::{ConsoleCommand, GodModeArg, HeadBobArg, PlanLatch, SearchlightGame, SimpleArg};

impl SearchlightGame {
    /// Applies the console's queued commands in order, saves god mode once if they changed it,
    /// and reports the value after each bare `tgm`.
    pub(super) fn apply_console_commands(&mut self) {
        let queued = self.stage.shell().console_mut().take_commands();
        if queued.is_empty() {
            return;
        }
        let before = self.god_mode;
        let simple_before = self.simple;
        for command in queued {
            match command {
                ConsoleCommand::Level(choice) => _ = self.request_level(&choice),
                ConsoleCommand::GodMode(GodModeArg::Toggle) => {
                    self.god_mode = !self.god_mode;
                    let text = if self.god_mode {
                        "God mode: on"
                    } else {
                        "God mode: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::GodMode(GodModeArg::Set(on)) => self.god_mode = on,
                ConsoleCommand::Fullscreen => self.flip_window_pending = true,
                ConsoleCommand::ForceGrade(Some(_)) if !self.mode.has_waves() => {
                    self.stage
                        .shell()
                        .console_mut()
                        .print("No waves on this level");
                }
                ConsoleCommand::ForceGrade(grade) => {
                    self.forced_grade = grade;
                    if let Some(grade) = grade {
                        let text = format!("Grade forced: {}", grade.name());
                        self.stage.shell().console_mut().print(&text);
                    }
                }
                ConsoleCommand::Simple(SimpleArg::Toggle) => {
                    self.simple = !self.simple;
                    let text = if self.simple {
                        "Simple: on"
                    } else {
                        "Simple: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::Simple(SimpleArg::Set(on)) => self.simple = on,
                ConsoleCommand::RoundGravity(scale) => self.round_gravity = scale,
                ConsoleCommand::HeadBob(HeadBobArg::Show) => {
                    let text = format!("Head bob: {}", self.head_bob);
                    self.stage.shell().console_mut().print(&text);
                }
                ConsoleCommand::HeadBob(HeadBobArg::Set(level)) => {
                    self.head_bob = level;
                    self.save_head_bob();
                }
                ConsoleCommand::Zoom(zoom) => {
                    self.zoom = zoom;
                    self.save_zoom();
                }
                ConsoleCommand::Scatter(on) => self.stage.scene.scatter_mut().set_enabled(on),
                ConsoleCommand::Observer => {
                    self.observer = !self.observer;
                    let text = if self.observer {
                        "Observer: on"
                    } else {
                        "Observer: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::HitVolumes => {
                    self.hit_volumes = !self.hit_volumes;
                    let text = if self.hit_volumes {
                        "Hit volumes: on"
                    } else {
                        "Hit volumes: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
                ConsoleCommand::WeaponPanel => {
                    self.weapon_panel = !self.weapon_panel;
                    // The latch advances only while shown, so a plan kept from before is stale.
                    self.panel_latch = PlanLatch::default();
                    let text = if self.weapon_panel {
                        "Weapon panel: on"
                    } else {
                        "Weapon panel: off"
                    };
                    self.stage.shell().console_mut().print(text);
                }
            }
        }
        if self.simple != simple_before
            && let Some(settings) = &mut self.debug_settings
            && let Err(error) = settings.set_simple(self.simple)
        {
            tracing::warn!(%error, simple = self.simple, "simple not saved");
        }
        if self.god_mode != before
            && let Some(settings) = &mut self.debug_settings
            && let Err(error) = settings.set_god_mode(self.god_mode)
        {
            tracing::warn!(%error, god_mode = self.god_mode, "god mode not saved");
        }
    }
}
