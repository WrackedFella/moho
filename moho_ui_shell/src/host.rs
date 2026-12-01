//! The engine's own egui host: one egui pass per frame, drawing the console and
//! the screen text and images a game queues.

use std::sync::Arc;
use std::time::{Duration, Instant};

use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};
use moho_render_api::{Rgba8Image, UiFrame, UiFrameSource};
use winit::event::{KeyEvent, MouseScrollDelta, WindowEvent};
use winit::window::Window;

use crate::backdrop;
use crate::console::{Console, Routing};
use crate::image::{ScreenImage, ScreenImageError, ScreenImageId, ScreenImages};
use crate::lists::ListId;
use crate::menu::{MenuStack, RowNode, RowRole};
use crate::paint_map::to_ui_frame;
use crate::shape::{self, Checked, ScreenShape, ScreenShapeError};
use crate::text::{self, ScreenText, ScreenTextError, TextWidthError};

/// Rows one notch of a line-delta wheel scrolls.
const WHEEL_LINE_ROWS: f32 = 3.0;
/// Two left presses on one item closer together than this are a double click (egui's window).
const DOUBLE_CLICK: Duration = Duration::from_millis(300);
/// Pixel-delta wheel distance that scrolls one row, in logical points.
const WHEEL_ROW_POINTS: f32 = 32.0;

/// Owns the egui context, the console it draws and the menu screens a game with actions `A`
/// pushes.
pub struct UiShell<G, A> {
    context: egui::Context,
    window: Option<Arc<Window>>,
    state: Option<egui_winit::State>,
    console: Console<G>,
    menu: MenuStack<A>,
    /// The cursor's last position, in logical points from the window's top left.
    cursor: [f32; 2],
    /// When and on which list row the last left press landed, for double-click detection.
    last_press: Option<(Instant, (ListId, usize))>,
    texts: Vec<ScreenText>,
    images: ScreenImages,
    shapes: Vec<Checked>,
    /// Texture uploads and frees from a pass `text_width` ran ahead of any frame, for the next
    /// `ui_frame` to deliver first. Held as plain lists because dropping an unapplied egui
    /// `TexturesDelta` panics.
    kept_set: Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
    kept_free: Vec<egui::TextureId>,
}

impl<G, A> std::fmt::Debug for UiShell<G, A> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UiShell")
            .field("console_open", &self.console.is_open())
            .finish_non_exhaustive()
    }
}

impl<G, A> UiShell<G, A> {
    pub fn new(console: Console<G>) -> Self {
        Self {
            context: egui::Context::default(),
            window: None,
            state: None,
            console,
            menu: MenuStack::new(),
            cursor: [0.0, 0.0],
            last_press: None,
            texts: Vec::new(),
            images: ScreenImages::default(),
            shapes: Vec::new(),
            kept_set: Vec::new(),
            kept_free: Vec::new(),
        }
    }

    pub fn menu_mut(&mut self) -> &mut MenuStack<A> {
        &mut self.menu
    }

    /// The cursor moved to `physical` pixels from the window's top left, on a window scaled by
    /// `scale`; hovers the menu, or drags its slider, in logical points unless the console is
    /// open over it.
    /// `on_window_event` delegates here with the attached window's scale factor, or 1 when none
    /// is attached.
    pub fn cursor_moved(&mut self, physical: [f64; 2], scale: f64) {
        self.cursor = [(physical[0] / scale) as f32, (physical[1] / scale) as f32];
        if !self.console.is_open() {
            let size = self.screen_points();
            if self.menu.is_dragging() {
                self.menu.drag(self.cursor, size);
            } else {
                self.menu.hover(self.cursor, size);
            }
        }
    }

    /// The window's size in logical points, so a game projects into and places on the screen
    /// the shell paints. With no window attached it is 1280 by 720, which a frame drawn at
    /// another size does not match.
    pub fn screen_points(&self) -> [f32; 2] {
        match &self.window {
            Some(window) => {
                let size = window.inner_size().to_logical::<f32>(window.scale_factor());
                [size.width, size.height]
            }
            None => [1280.0, 720.0],
        }
    }

    /// Creates the egui window state; call once from `Game::init`.
    pub fn attach(&mut self, window: Arc<Window>) {
        self.state = Some(egui_winit::State::new(
            self.context.clone(),
            egui::ViewportId::ROOT,
            window.as_ref(),
            None,
            None,
            None,
        ));
        self.window = Some(window);
    }

    /// Feeds an input event to egui when `routing`, from a prior `route` of that event, is
    /// `Console`. A toggle or a game input is not fed.
    pub fn feed(&mut self, event: &WindowEvent, routing: Routing) {
        if routing == Routing::Console {
            self.feed_egui(event);
        }
    }

    /// Whether the console or a menu screen takes input, so the game drops device events.
    pub fn captures_input(&self) -> bool {
        self.console.is_open() || self.menu.is_open()
    }

    pub fn console_mut(&mut self) -> &mut Console<G> {
        &mut self.console
    }

    /// Replaces the text the next `ui_frame` paints; that frame clears it. Call once per
    /// `Game::frame` with everything to show, so a frame the renderer skips leaves no stale text.
    ///
    /// # Errors
    ///
    /// [`ScreenTextError::BadSize`] when a text's size is not finite and positive; the shell then
    /// holds no text.
    pub fn set_texts(&mut self, texts: Vec<ScreenText>) -> Result<(), ScreenTextError> {
        self.texts.clear();
        text::validate(&texts)?;
        self.texts = texts;
        Ok(())
    }

    /// Uploads `image` to the UI once under `id`, replacing and freeing any image already
    /// there.
    pub fn add_image(&mut self, id: ScreenImageId, image: &Rgba8Image) {
        self.images.add(&self.context, id, image);
    }

    /// Frees the texture of the image under `id`, which the next frame no longer paints; an
    /// unknown id is ignored.
    pub fn remove_image(&mut self, id: ScreenImageId) {
        self.images.remove(id);
    }

    /// Replaces the images the next `ui_frame` paints; that frame clears them. Call once per
    /// `Game::frame` with everything to show, like [`set_texts`](Self::set_texts).
    ///
    /// # Errors
    ///
    /// [`ScreenImageError::UnknownImage`] when an image was never added or was removed, and
    /// [`ScreenImageError::BadSize`] when a side of its size is not finite and positive; the shell
    /// then holds no images.
    pub fn set_images(&mut self, images: Vec<ScreenImage>) -> Result<(), ScreenImageError> {
        self.images.set(images)
    }

    /// Replaces the shapes the next `ui_frame` paints, like [`set_texts`](Self::set_texts); a
    /// refused list leaves none.
    ///
    /// # Errors
    ///
    /// [`ScreenShapeError::BadAlpha`] or [`ScreenShapeError::BadDot`] naming the first offending
    /// shape.
    pub fn set_shapes(&mut self, shapes: Vec<ScreenShape>) -> Result<(), ScreenShapeError> {
        self.shapes.clear();
        self.shapes = shape::validate(shapes)?;
        Ok(())
    }

    /// The width in logical points the shell draws `text` at `size` on one line.
    ///
    /// # Errors
    ///
    /// [`TextWidthError::BadSize`] when `size` is not finite and positive.
    ///
    /// egui caches each laid-out line, so measuring the same line every frame is cheap; many
    /// distinct strings measured per frame grow that cache.
    pub fn text_width(&mut self, text: &str, size: f32) -> Result<f32, TextWidthError> {
        if !text::valid_size(size) {
            return Err(TextWidthError::BadSize { size });
        }
        self.warm_up_fonts();
        let galley = self.context.fonts_mut(|fonts| {
            fonts.layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(size),
                egui::Color32::WHITE,
            )
        });
        Ok(galley.size().x)
    }

    /// egui has no fonts until a pass has run, and `ui_frame` runs none while nothing is queued,
    /// so the first measurement runs one empty pass at the screen's size and scale and keeps its
    /// texture uploads for the next frame.
    fn warm_up_fonts(&mut self) {
        if self.context.cumulative_pass_nr() > 0 {
            return;
        }
        let [width, height] = self.screen_points();
        let scale = self
            .window
            .as_ref()
            .map_or(1.0, |w| w.scale_factor() as f32);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, height),
            )),
            viewports: std::iter::once((
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(scale),
                    ..egui::ViewportInfo::default()
                },
            ))
            .collect(),
            ..egui::RawInput::default()
        };
        let mut output = self.context.run_ui(input, |_| {});
        for (id, deltas) in output.textures_delta.set.drain() {
            self.kept_set
                .extend(deltas.into_iter().map(|delta| (id, delta)));
        }
        self.kept_free.extend(output.textures_delta.free.drain());
    }

    /// Paints the queued shapes, images, screen text, menu and console into `ctx`, which the
    /// caller owns because a test or probe harness has its own egui context.
    ///
    /// Queued images are uploaded to the shell's own context, so only a call with that context
    /// draws them. A call with any other context must leave the image queue empty. The queued
    /// text, shapes and images stay queued: only `ui_frame` clears them.
    pub fn paint(&mut self, ctx: &egui::Context) {
        // Game shapes, then images, then text, then the menu, so the console paints over all.
        shape::paint_checked(ctx, &self.shapes);
        self.images.paint(ctx);
        text::paint(ctx, &self.texts);
        if self.menu.is_open() {
            let screen = ctx.content_rect().size();
            let size = [screen.x, screen.y];
            let measure = |text: &str, text_size: f32| {
                ctx.fonts_mut(|fonts| {
                    fonts
                        .layout_no_wrap(
                            text.to_owned(),
                            egui::FontId::proportional(text_size),
                            egui::Color32::WHITE,
                        )
                        .size()
                        .x
                })
            };
            backdrop::paint_screen(
                ctx,
                self.menu.palette(),
                &self.menu.texts(size),
                &self.menu.visible_rows(size),
                &self.menu.cells(size),
                &self.menu.tooltips(size, &measure),
                &self.menu.bar_cells(size),
            );
            expose_rows(ctx, &self.menu.row_nodes(size));
        }
        if self.console.is_open() {
            self.console.show(ctx);
        }
    }

    fn feed_egui(&mut self, event: &WindowEvent) {
        if let (Some(state), Some(window)) = (&mut self.state, &self.window) {
            // Whether egui consumed the event is moot: the console already decided its routing.
            let response = state.on_window_event(window, event);
            if response.repaint {
                self.context.request_repaint();
            }
        }
    }

    fn take_input(&mut self, size_in_pixels: [u32; 2]) -> egui::RawInput {
        match (&mut self.state, &self.window) {
            (Some(state), Some(window)) => state.take_egui_input(window),
            _ => egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(size_in_pixels[0] as f32, size_in_pixels[1] as f32),
                )),
                ..egui::RawInput::default()
            },
        }
    }
}

/// Routing chooses actions, so it clones them out of the screen.
impl<G, A: Clone> UiShell<G, A> {
    /// Routes one key or button through the console, then through the open menu screen, which
    /// takes every input, releases included. `on_window_event` delegates here, so this is the
    /// platform-free part of that routing.
    pub fn route(&mut self, input: Input, pressed: bool, repeat: bool) -> Routing {
        self.route_at(input, pressed, repeat, Instant::now())
    }

    /// `route` for an input that happened at `at`, so a test can place two presses in time.
    fn route_at(&mut self, input: Input, pressed: bool, repeat: bool, at: Instant) -> Routing {
        let routing = self.console.on_key(input, pressed, repeat);
        if routing == Routing::Opened {
            self.menu.cancel_capture();
        }
        if routing != Routing::Game || !self.menu.is_open() {
            return routing;
        }
        if input == Input::Mouse(MouseButton::Left) && pressed && !repeat {
            let size = self.screen_points();
            let under = self.menu.lists_row_at(self.cursor, size);
            // The first press's hold must still exist: a double click is its second press.
            let double = match (self.last_press, under) {
                (Some((before, was)), Some(now)) => {
                    was == now
                        && at.saturating_duration_since(before) < DOUBLE_CLICK
                        && self.menu.lists_holding()
                }
                _ => false,
            };
            self.menu.click(self.cursor, size, double);
            // Only a press that picked a row up can start a double click: the second press
            // drops the hold the first one made.
            self.last_press = under
                .filter(|_| !double && self.menu.lists_holding())
                .map(|row| (at, row));
        } else if input == Input::Mouse(MouseButton::Left) && !pressed {
            let size = self.screen_points();
            let before = self.menu.pending_events();
            self.menu.left_release(self.cursor, size);
            if self.menu.pending_events() > before {
                // The move changes what the game shows at the pressed spot.
                self.last_press = None;
            }
        } else if input == Input::Mouse(MouseButton::Right) && pressed && !repeat {
            let size = self.screen_points();
            self.menu.right_click(self.cursor, size);
        } else {
            self.menu.on_key(input, pressed, repeat);
        }
        Routing::Menu
    }

    /// Routes a window event. Keys and mouse buttons go through the console and reach egui only
    /// when routed `Console` (so the toggle key is never typed); every other event is fed to
    /// egui and returns `Game`, so the game still sees resizes and focus changes. A cursor move
    /// also hovers the menu (see `cursor_moved`).
    pub fn on_window_event(&mut self, event: &WindowEvent) -> Routing {
        if let Some((input, pressed, repeat)) = input_of(event) {
            let routing = self.route(input, pressed, repeat);
            self.feed(event, routing);
            return routing;
        }
        if is_input_event(event) {
            // An input the engine does not name (a dead key, say) can still be typed into the
            // console.
            let routing = if self.console.is_open() {
                Routing::Console
            } else {
                Routing::Game
            };
            self.feed(event, routing);
            return routing;
        }
        if let WindowEvent::MouseWheel { delta, .. } = event
            && self.menu.is_open()
            && !self.console.is_open()
            && !self.menu.is_capturing()
        {
            self.menu.scroll(match delta {
                MouseScrollDelta::LineDelta(_, y) => -y * WHEEL_LINE_ROWS,
                MouseScrollDelta::PixelDelta(position) => -(position.y as f32) / WHEEL_ROW_POINTS,
            });
            let size = self.screen_points();
            self.menu.hover(self.cursor, size);
            return Routing::Menu;
        }
        if let WindowEvent::CursorMoved { position, .. } = event {
            let scale = self.window.as_ref().map_or(1.0, |w| w.scale_factor());
            self.cursor_moved([position.x, position.y], scale);
        }
        self.feed_egui(event);
        Routing::Game
    }
}

/// Gives each menu row an accessible node in a background layer that paints nothing. The nodes
/// only hover: clicks stay on `UiShell::route`, so no click is acted on twice.
fn expose_rows(ctx: &egui::Context, nodes: &[RowNode]) {
    egui::Area::new(egui::Id::new("moho_menu_rows"))
        .order(egui::Order::Background)
        .fixed_pos(egui::Pos2::ZERO)
        .show(ctx, |ui| {
            for (index, node) in nodes.iter().enumerate() {
                let rect = egui::Rect::from_min_max(node.rect.min.into(), node.rect.max.into());
                let response =
                    ui.interact(rect, egui::Id::new(("row", index)), egui::Sense::hover());
                response.widget_info(|| info_of(node));
            }
        });
}

fn info_of(node: &RowNode) -> egui::WidgetInfo {
    let label = node.label.as_str();
    match &node.role {
        RowRole::Button => egui::WidgetInfo::labeled(egui::WidgetType::Button, node.enabled, label),
        RowRole::Checkbox { checked } => {
            egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *checked, label)
        }
        RowRole::Slider { value } => egui::WidgetInfo::slider(true, *value, label),
        RowRole::Choice { shown } => egui::WidgetInfo {
            label: Some(label.to_owned()),
            current_text_value: Some(shown.clone()),
            ..egui::WidgetInfo::new(egui::WidgetType::ComboBox)
        },
    }
}

fn is_input_event(event: &WindowEvent) -> bool {
    matches!(
        event,
        WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. }
    )
}

/// The key or mouse button a window event presses or releases, as `(input, pressed, repeat)`;
/// `None` for any other event and for inputs the engine does not name.
pub fn input_of(event: &WindowEvent) -> Option<(Input, bool, bool)> {
    match event {
        WindowEvent::KeyboardInput {
            event:
                KeyEvent {
                    physical_key,
                    state,
                    repeat,
                    ..
                },
            ..
        } => Some((
            Input::Key(Key::from_winit(*physical_key)?),
            state.is_pressed(),
            *repeat,
        )),
        WindowEvent::MouseInput { state, button, .. } => Some((
            Input::Mouse(MouseButton::from_winit(*button)?),
            state.is_pressed(),
            false,
        )),
        _ => None,
    }
}

impl<G, A> UiFrameSource for UiShell<G, A> {
    fn ui_frame(&mut self, size_in_pixels: [u32; 2]) -> Option<UiFrame> {
        // Taken even while closed, so events fed to egui do not pile up unread.
        let input = self.take_input(size_in_pixels);
        if !self.console.is_open()
            && self.texts.is_empty()
            && self.shapes.is_empty()
            && !self.images.has_work()
            && !self.menu.is_open()
        {
            return None;
        }
        let context = self.context.clone();
        let output = context.run_ui(input, |ui| self.paint(ui.ctx()));
        self.texts.clear();
        self.shapes.clear();
        self.images.end_frame();
        // Platform output is dropped: handing it to egui-winit would show the cursor the game
        // grabbed. Copy, IME and cursor icons in the console go with it.
        let primitives = context.tessellate(output.shapes, output.pixels_per_point);
        let mut textures = output.textures_delta;
        self.prepend_kept_textures(&mut textures);
        Some(to_ui_frame(&primitives, textures, output.pixels_per_point))
    }
}

impl<G, A> UiShell<G, A> {
    /// Puts the uploads and frees `warm_up_fonts` kept ahead of `textures`' own, per texture.
    fn prepend_kept_textures(&mut self, textures: &mut egui::TexturesDelta) {
        if self.kept_set.is_empty() && self.kept_free.is_empty() {
            return;
        }
        let mut placed: std::collections::HashMap<egui::TextureId, usize> =
            std::collections::HashMap::new();
        for (id, delta) in std::mem::take(&mut self.kept_set) {
            let position = placed.entry(id).or_default();
            textures.set.entry(id).or_default().insert(*position, delta);
            *position += 1;
        }
        textures.free.extend(std::mem::take(&mut self.kept_free));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use moho_input::bindings::Binding;
    use moho_input::bindings::{ActionMode, Modifiers, Trigger};
    use moho_input::key::Key;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, MouseScrollDelta, TouchPhase};

    use super::*;
    use crate::console::tests::Cmd;
    use crate::lists::{ActionTarget, ItemList, ItemLists, ListId, ListLayout, ListRow, RowAction};
    use crate::menu::Chevron;
    use crate::menu::{MenuEvent, MenuItem, MenuScreen, Slot};
    use crate::settings::{EngineSetting, EngineSettings};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Choice {
        Play,
        Settings,
        Quit,
    }

    fn shell() -> UiShell<Cmd, Choice> {
        let (console, _) = Console::new(&BTreeMap::new());
        UiShell::new(console)
    }

    fn main_screen() -> MenuScreen<Choice> {
        let button = |label: &str, action| MenuItem::Button {
            label: label.to_owned(),
            action,
        };
        MenuScreen {
            title: None,
            items: vec![
                button("Play", Choice::Play),
                button("Settings", Choice::Settings),
                button("Quit", Choice::Quit),
            ],
            back: None,
            settings: None,
            bar: Vec::new(),
        }
    }

    fn menu_shell() -> UiShell<Cmd, Choice> {
        let mut shell = shell();
        shell.menu_mut().push(main_screen());
        shell
    }

    /// The windowless shell's window is 1280 by 720 points; the main screen's rows centre on x
    /// 640 and on these y values.
    const ROW_Y: [f64; 3] = [304.0, 360.0, 416.0];

    fn cursor_at(shell: &mut UiShell<Cmd, Choice>, at: [f64; 2]) {
        let routing = shell.on_window_event(&WindowEvent::CursorMoved {
            device_id: DeviceId::dummy(),
            position: PhysicalPosition::new(at[0], at[1]),
        });
        assert_eq!(routing, Routing::Game, "a cursor move is not an input");
    }

    fn chosen(shell: &mut UiShell<Cmd, Choice>) -> Vec<Choice> {
        shell
            .menu_mut()
            .take_events()
            .into_iter()
            .filter_map(|event| match event {
                MenuEvent::Chosen(choice) => Some(choice),
                MenuEvent::SettingsApplied(_)
                | MenuEvent::GameSettingsApplied(_)
                | MenuEvent::Captured { .. }
                | MenuEvent::DetailsToggled { .. }
                | MenuEvent::Picked { .. }
                | MenuEvent::ModeChosen { .. }
                | MenuEvent::BarChosen { .. }
                | MenuEvent::Cleared { .. } => None,
                MenuEvent::MoveRequested { .. } => None,
                MenuEvent::ActionPicked { .. } => None,
            })
            .collect()
    }

    const MEDKIT: [f64; 2] = [448.0, 72.0];
    const BANDAGE: [f64; 2] = [448.0, 104.0];
    const STONE: [f64; 2] = [832.0, 72.0];

    fn item(label: &str, item: Choice, actions: Vec<RowAction<Choice>>) -> ListRow<Choice> {
        ListRow {
            label: label.to_owned(),
            count: None,
            tooltip: None,
            compared: None,
            item,
            actions,
            cell: None,
            slot: None,
            corners: crate::lists::Corners::default(),
        }
    }

    fn use_it() -> RowAction<Choice> {
        RowAction {
            label: "Use".to_owned(),
            action: Choice::Settings,
            target: ActionTarget::Itself,
        }
    }

    /// Two lists in the 1280 by 720 window: the player's, whose rows are the medkit at
    /// [`MEDKIT`] and the bandage at [`BANDAGE`], both with a "Use" action, and a crate with the
    /// stone at [`STONE`].
    fn lists_shell() -> UiShell<Cmd, Choice> {
        let list = |id, rows| ItemList {
            id: ListId(id),
            title: String::new(),
            layout: ListLayout::Rows,
            rows,
        };
        let mut shell = shell();
        shell.menu_mut().push_lists(ItemLists {
            lists: vec![
                list(
                    1,
                    vec![
                        item("Medkit", Choice::Play, vec![use_it()]),
                        item("Bandage", Choice::Settings, vec![use_it()]),
                    ],
                ),
                list(2, vec![item("Stone", Choice::Quit, vec![])]),
            ],
            back: None,
            bar: Vec::new(),
        });
        shell
    }

    fn events(shell: &mut UiShell<Cmd, Choice>) -> Vec<MenuEvent<Choice>> {
        shell.menu_mut().take_events()
    }

    /// The texts of the held row: those that start with the hold marker.
    fn held_marks(shell: &mut UiShell<Cmd, Choice>) -> Vec<String> {
        shell
            .menu_mut()
            .texts([1280.0, 720.0])
            .into_iter()
            .filter(|text| text.text.starts_with("» "))
            .map(|text| text.text)
            .collect()
    }

    #[test]
    fn two_presses_within_300_ms_on_one_item_are_a_double_click() {
        let left = Input::Mouse(MouseButton::Left);
        let start = Instant::now();
        let later = |millis| start + Duration::from_millis(millis);
        let mut quick = lists_shell();
        let mut slow = lists_shell();
        let mut other_item = lists_shell();

        cursor_at(&mut quick, MEDKIT);
        quick.route_at(left, true, false, start);
        quick.route_at(left, false, false, later(60));
        quick.route_at(left, true, false, later(250));
        cursor_at(&mut slow, MEDKIT);
        slow.route_at(left, true, false, start);
        slow.route_at(left, false, false, later(60));
        slow.route_at(left, true, false, later(400));
        cursor_at(&mut other_item, MEDKIT);
        other_item.route_at(left, true, false, start);
        other_item.route_at(left, false, false, later(60));
        cursor_at(&mut other_item, BANDAGE);
        other_item.route_at(left, true, false, later(250));

        assert_eq!(
            (events(&mut quick), held_marks(&mut quick)),
            (
                vec![MenuEvent::ActionPicked {
                    action: Choice::Settings,
                    item: Choice::Play,
                    list: ListId(1),
                    target: None,
                }],
                vec![]
            ),
            "the second press within 300 ms picks the first action and drops the hold"
        );
        assert_eq!(
            (events(&mut slow), held_marks(&mut slow)),
            (vec![], vec![]),
            "400 ms apart is two clicks: the second lets go"
        );
        assert_eq!(
            (events(&mut other_item), held_marks(&mut other_item)),
            (vec![], vec![]),
            "a press on another item is a click, not a double click"
        );
    }

    #[test]
    fn a_left_release_reaches_the_lists_screen_with_the_cursor() {
        let left = Input::Mouse(MouseButton::Left);
        let mut shell = lists_shell();

        cursor_at(&mut shell, MEDKIT);
        let press = shell.route(left, true, false);
        cursor_at(&mut shell, STONE);
        let release = shell.route(left, false, false);

        assert_eq!((press, release), (Routing::Menu, Routing::Menu));
        assert_eq!(
            events(&mut shell),
            [MenuEvent::MoveRequested {
                item: Choice::Play,
                from: ListId(1),
                to: ListId(2),
                at: None,
            }]
        );
    }

    fn two_lists(first: Vec<ListRow<Choice>>, second: Vec<ListRow<Choice>>) -> ItemLists<Choice> {
        let list = |id, rows| ItemList {
            id: ListId(id),
            title: String::new(),
            layout: ListLayout::Rows,
            rows,
        };
        ItemLists {
            lists: vec![list(1, first), list(2, second)],
            back: None,
            bar: Vec::new(),
        }
    }

    #[test]
    fn a_double_click_does_not_span_a_move_that_changed_the_row_under_the_cursor() {
        let left = Input::Mouse(MouseButton::Left);
        let start = Instant::now();
        let later = |millis| start + Duration::from_millis(millis);
        let mut shell = lists_shell();

        cursor_at(&mut shell, MEDKIT);
        shell.route_at(left, true, false, start);
        cursor_at(&mut shell, STONE);
        shell.route_at(left, false, false, later(50));
        let moved = events(&mut shell);
        shell.menu_mut().set_lists(two_lists(
            vec![item("Bandage", Choice::Settings, vec![use_it()])],
            vec![item("Stone", Choice::Quit, vec![])],
        ));
        cursor_at(&mut shell, MEDKIT);
        shell.route_at(left, true, false, later(150));

        assert_eq!(
            moved,
            [MenuEvent::MoveRequested {
                item: Choice::Play,
                from: ListId(1),
                to: ListId(2),
                at: None,
            }]
        );
        assert_eq!(
            (events(&mut shell), held_marks(&mut shell)),
            (vec![], vec!["» Bandage".to_owned()]),
            "the press picks up the new item; it is not a double click"
        );
    }

    #[test]
    fn a_press_after_the_first_ones_hold_ended_is_not_a_double_click() {
        let left = Input::Mouse(MouseButton::Left);
        let right = Input::Mouse(MouseButton::Right);
        let start = Instant::now();
        let later = |millis| start + Duration::from_millis(millis);
        let mut by_right_click = lists_shell();
        let mut by_release_outside = lists_shell();

        cursor_at(&mut by_right_click, MEDKIT);
        by_right_click.route_at(left, true, false, start);
        by_right_click.route_at(left, false, false, later(30));
        by_right_click.route_at(right, true, false, later(60));
        by_right_click.route_at(left, true, false, later(150));
        cursor_at(&mut by_release_outside, MEDKIT);
        by_release_outside.route_at(left, true, false, start);
        cursor_at(&mut by_release_outside, [5.0, 5.0]);
        by_release_outside.route_at(left, false, false, later(60));
        cursor_at(&mut by_release_outside, MEDKIT);
        by_release_outside.route_at(left, true, false, later(150));

        for (how, shell) in [
            ("a right click", &mut by_right_click),
            ("a release outside", &mut by_release_outside),
        ] {
            assert_eq!(
                (events(shell), held_marks(shell)),
                (vec![], vec!["» Medkit".to_owned()]),
                "after {how} the press picks the medkit up again"
            );
        }
    }

    #[test]
    fn a_press_that_placed_a_held_item_does_not_start_a_double_click() {
        let left = Input::Mouse(MouseButton::Left);
        let start = Instant::now();
        let later = |millis| start + Duration::from_millis(millis);
        let mut shell = lists_shell();
        shell.menu_mut().set_lists(two_lists(
            vec![item("Medkit", Choice::Play, vec![use_it()])],
            vec![item("Stone", Choice::Quit, vec![use_it()])],
        ));

        cursor_at(&mut shell, MEDKIT);
        shell.route_at(left, true, false, start);
        shell.route_at(left, false, false, later(50));
        cursor_at(&mut shell, STONE);
        shell.route_at(left, true, false, later(1000));
        shell.route_at(left, false, false, later(1050));
        shell.route_at(left, true, false, later(1200));

        assert_eq!(
            events(&mut shell),
            [MenuEvent::MoveRequested {
                item: Choice::Play,
                from: ListId(1),
                to: ListId(2),
                at: None,
            }],
            "the first press placed the medkit; no action was picked on the stone"
        );
        assert_eq!(held_marks(&mut shell), ["» Stone"]);
    }

    #[test]
    fn hovering_a_row_focuses_it_and_a_click_chooses_it() {
        let mut shell = menu_shell();
        let left = Input::Mouse(MouseButton::Left);

        cursor_at(&mut shell, [640.0, ROW_Y[2]]);
        let enter = shell.route(Input::Key(Key::Enter), true, false);
        let focused = chosen(&mut shell);
        let press = shell.route(left, true, false);
        let release = shell.route(left, false, false);
        let clicked = chosen(&mut shell);
        cursor_at(&mut shell, [640.0, ROW_Y[1]]);
        shell.route(left, true, false);
        let clicked_settings = chosen(&mut shell);
        cursor_at(&mut shell, [5.0, 5.0]);
        shell.route(left, true, false);
        let missed = chosen(&mut shell);

        assert_eq!(
            (enter, press, release),
            (Routing::Menu, Routing::Menu, Routing::Menu)
        );
        assert_eq!(focused, [Choice::Quit], "hover moved the focus");
        assert_eq!(clicked, [Choice::Quit], "only the press chooses");
        assert_eq!(clicked_settings, [Choice::Settings]);
        assert_eq!(missed, []);
    }

    #[test]
    fn an_open_menu_takes_every_key_and_button_including_releases() {
        let mut shell = menu_shell();
        let inputs = [
            Input::Key(Key::W),
            Input::Key(Key::Space),
            Input::Key(Key::Tab),
            Input::Key(Key::ArrowDown),
            Input::Mouse(MouseButton::Left),
            Input::Mouse(MouseButton::Right),
        ];

        for input in inputs {
            for (pressed, repeat) in [(true, false), (true, true), (false, false)] {
                let routing = shell.route(input, pressed, repeat);

                assert_eq!(
                    routing,
                    Routing::Menu,
                    "{input:?} pressed {pressed} repeat {repeat}"
                );
            }
        }
    }

    #[test]
    fn captures_input_is_true_while_a_menu_is_open() {
        let mut shell = shell();
        assert!(!shell.captures_input());

        shell.menu_mut().push(main_screen());
        let open = shell.captures_input();
        shell.menu_mut().clear();

        assert!(open);
        assert!(!shell.captures_input());
    }

    #[test]
    fn the_console_key_opens_the_console_over_a_menu() {
        let mut shell = menu_shell();
        let backtick = Input::Key(Key::Backtick);

        let opening = shell.route(backtick, true, false);
        let typed = shell.route(Input::Key(Key::Enter), true, false);
        let closing = shell.route(backtick, true, false);
        let after = shell.route(Input::Key(Key::Enter), true, false);

        assert_eq!(opening, Routing::Opened);
        assert_eq!(typed, Routing::Console);
        assert_eq!(closing, Routing::Closed);
        assert_eq!(after, Routing::Menu);
        assert_eq!(
            chosen(&mut shell),
            [Choice::Play],
            "the console kept its Enter"
        );
        assert!(shell.menu_mut().is_open());
    }

    #[test]
    fn a_cursor_moving_under_an_open_console_keeps_the_menus_focus() {
        let mut shell = menu_shell();
        shell.route(Input::Key(Key::Backtick), true, false);

        cursor_at(&mut shell, [640.0, ROW_Y[2]]);
        shell.route(Input::Key(Key::Backtick), true, false);
        shell.route(Input::Key(Key::Enter), true, false);

        assert_eq!(chosen(&mut shell), [Choice::Play]);
    }

    #[test]
    fn a_cursor_in_physical_pixels_hits_rows_laid_out_in_points() {
        let mut shell = menu_shell();

        shell.cursor_moved([1280.0, 832.0], 2.0);
        shell.route(Input::Key(Key::Enter), true, false);
        let scaled = chosen(&mut shell);
        shell.cursor_moved([1280.0, 720.0], 2.0);
        shell.route(Input::Key(Key::Enter), true, false);
        let other_row = chosen(&mut shell);
        cursor_at(&mut shell, [640.0, ROW_Y[0]]);
        shell.route(Input::Key(Key::Enter), true, false);
        let unscaled = chosen(&mut shell);

        assert_eq!(scaled, [Choice::Quit]);
        assert_eq!(other_row, [Choice::Settings]);
        assert_eq!(unscaled, [Choice::Play], "a windowless shell has scale 1");
    }

    #[test]
    fn an_open_menu_draws_a_frame_and_an_empty_stack_draws_none() {
        let mut shell = shell();
        let empty = shell.ui_frame([1280, 720]);

        shell.menu_mut().push(main_screen());
        let open = shell.ui_frame([1280, 720]);
        shell.menu_mut().clear();
        let closed = shell.ui_frame([1280, 720]);

        assert_eq!(empty, None);
        let open = open.expect("an open menu draws a frame");
        assert!(!open.meshes.is_empty());
        assert!(open.meshes.iter().all(|m| !m.vertices.is_empty()));
        assert_eq!(closed, None);
    }

    #[test]
    fn moving_the_focus_changes_the_frame_that_is_drawn() {
        let mut shell = menu_shell();
        let first = shell.ui_frame([1280, 720]).expect("an open menu draws");

        shell.route(Input::Key(Key::ArrowDown), true, false);
        let second = shell.ui_frame([1280, 720]).expect("an open menu draws");

        assert_ne!(first.meshes, second.meshes, "the highlight did not move");
    }

    #[test]
    fn the_toggle_key_is_not_fed_to_egui() {
        let mut shell = shell();
        let backtick = Input::Key(Key::Backtick);

        let opening = shell.route(backtick, true, false);
        let typed = shell.route(Input::Key(Key::W), true, false);
        let closing = shell.route(backtick, true, false);

        assert_eq!(opening, Routing::Opened);
        assert_eq!(typed, Routing::Console);
        assert_eq!(closing, Routing::Closed);
    }

    #[test]
    fn a_focus_loss_with_the_console_open_goes_to_the_game() {
        let mut shell = shell();
        shell.route(Input::Key(Key::Backtick), true, false);

        let routing = shell.on_window_event(&WindowEvent::Focused(false));

        assert_eq!(routing, Routing::Game);
        assert!(shell.captures_input());
    }

    #[test]
    fn an_open_console_captures_input_and_a_closed_one_does_not() {
        let mut shell = shell();
        assert!(!shell.captures_input());

        shell.route(Input::Key(Key::Backtick), true, false);

        assert!(shell.captures_input());
    }

    #[test]
    fn a_closed_console_draws_no_frame() {
        let mut shell = shell();

        assert_eq!(shell.ui_frame([800, 600]), None);
    }

    #[test]
    fn an_open_console_frame_has_meshes_and_the_font_texture() {
        let mut shell = shell();
        shell.console_mut().open();

        let frame = shell.ui_frame([800, 600]);

        let frame = frame.expect("an open console draws a frame");
        assert!(!frame.meshes.is_empty());
        assert!(!frame.textures_set.is_empty());
        assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
    }

    #[test]
    fn the_open_console_fills_the_bottom_300_points_of_the_screen_width() {
        let mut shell = shell();
        shell.console_mut().open();

        let frame = shell.ui_frame([800, 600]).expect("an open console draws");

        let positions: Vec<[f32; 2]> = frame
            .meshes
            .iter()
            .flat_map(|m| m.vertices.iter().map(|v| v.pos))
            .collect();
        let min_x = positions.iter().map(|p| p[0]).fold(f32::MAX, f32::min);
        let max_x = positions.iter().map(|p| p[0]).fold(f32::MIN, f32::max);
        let min_y = positions.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        let max_y = positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        assert_eq!(frame.pixels_per_point, 1.0);
        assert!(min_x.abs() <= 1.0, "left edge at {min_x}");
        assert!((max_x - 800.0).abs() <= 1.0, "right edge at {max_x}");
        assert!((min_y - 300.0).abs() <= 1.0, "top edge at {min_y}");
        assert!((max_y - 600.0).abs() <= 1.0, "bottom edge at {max_y}");
    }

    #[test]
    fn a_long_log_scrolls_inside_a_234_point_window_above_the_input_line() {
        let mut shell = shell();
        shell.console_mut().open();
        for i in 0..60 {
            shell.console_mut().submit(&format!("line {i}"));
        }

        let frame = shell.ui_frame([800, 600]).expect("an open console draws");

        let log = frame
            .meshes
            .iter()
            .max_by_key(|m| m.vertices.len())
            .expect("the log is drawn");
        let height = log.clip_rect.max[1] - log.clip_rect.min[1];
        assert!((height - 234.0).abs() <= 1.0, "log window is {height} tall");
        assert!(log.clip_rect.min[1] >= 300.0, "log starts above the panel");
        assert!(log.clip_rect.max[1] <= 600.0, "log ends below the panel");
    }

    fn ammo() -> ScreenText {
        ScreenText {
            text: "30 / 30".to_owned(),
            anchor: crate::text::Anchor::BottomRight,
            offset: [-10.0, -10.0],
            size: 24.0,
            color: [255, 255, 255, 255],
            clip: None,
        }
    }

    #[test]
    fn set_text_yields_meshes_on_the_font_texture() {
        let mut shell = shell();
        shell.set_texts(vec![ammo()]).expect("valid texts");

        let frame = shell.ui_frame([800, 600]);

        let frame = frame.expect("set text draws a frame with the console closed");
        assert!(!frame.meshes.is_empty());
        assert!(!frame.textures_set.is_empty());
        assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
        assert!(
            frame
                .meshes
                .iter()
                .all(|m| frame.textures_set.iter().any(|s| s.id == m.texture))
        );
    }

    #[test]
    fn set_text_is_cleared_by_the_frame_that_paints_it() {
        let mut shell = shell();
        shell.set_texts(vec![ammo()]).expect("valid texts");
        assert!(shell.ui_frame([800, 600]).is_some());

        let next = shell.ui_frame([800, 600]);

        assert_eq!(next, None);
    }

    #[test]
    fn a_skipped_frame_leaves_only_the_latest_text() {
        let mut fresh = shell();
        let mut shell = shell();
        let latest = ScreenText {
            text: "29 / 30".to_owned(),
            ..ammo()
        };
        shell
            .set_texts(vec![ScreenText {
                text: "30 / 30".to_owned(),
                ..ammo()
            }])
            .expect("valid texts");
        shell.set_texts(vec![latest.clone()]).expect("valid texts");
        fresh.set_texts(vec![latest]).expect("valid texts");

        let frame = shell.ui_frame([800, 600]).expect("the latest text draws");

        let expected = fresh.ui_frame([800, 600]).expect("the fresh shell draws");
        assert!(!frame.meshes.is_empty());
        assert_eq!(frame.meshes, expected.meshes);
    }

    fn text_of(text: &str, anchor: crate::text::Anchor) -> ScreenText {
        ScreenText {
            text: text.to_owned(),
            anchor,
            offset: [0.0, 0.0],
            size: 24.0,
            color: [255, 255, 255, 255],
            clip: None,
        }
    }

    #[test]
    fn every_text_set_this_frame_is_drawn() {
        use crate::text::Anchor;
        let mut shell = shell();
        shell
            .set_texts(vec![
                text_of("alpha", Anchor::TopLeft),
                text_of("bravo", Anchor::Top),
                text_of("charlie", Anchor::BottomRight),
            ])
            .expect("valid texts");

        let frame = shell.ui_frame([800, 600]);

        let frame = frame.expect("set texts draw a frame");
        assert!(!frame.meshes.is_empty());
        assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
    }

    #[test]
    fn set_text_clears_when_the_console_is_open_too() {
        let mut shell = shell();
        shell.set_texts(vec![ammo()]).expect("valid texts");
        shell.console_mut().open();
        assert!(shell.ui_frame([800, 600]).is_some());
        shell.console_mut().close();

        let next = shell.ui_frame([800, 600]);

        assert_eq!(next, None);
    }

    #[test]
    fn a_refused_list_replaces_the_text_with_none() {
        for size in [0.0, -5.0, f32::NAN] {
            let mut shell = shell();
            shell.set_texts(vec![ammo()]).expect("a valid list is set");

            let refused = shell.set_texts(vec![ammo(), ScreenText { size, ..ammo() }]);

            assert!(refused.is_err(), "size {size} was accepted");
            assert_eq!(shell.ui_frame([800, 600]), None, "size {size}");
        }
    }

    #[test]
    fn empty_text_draws_no_meshes_and_does_not_panic_the_frame() {
        let mut shell = shell();
        shell
            .set_texts(vec![ScreenText {
                text: String::new(),
                ..ammo()
            }])
            .expect("valid texts");

        let frame = shell.ui_frame([800, 600]);

        let frame = frame.expect("a set text still runs the frame");
        assert!(frame.meshes.is_empty());
    }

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

    const PICKUP: &str = "Pick up Carbine, 5.45 [F]";

    /// The rect `text::paint` gives `text` at `size` on a fresh context.
    fn painted_rect(text: &str, size: f32) -> egui::Rect {
        let ctx = egui::Context::default();
        let texts = [ScreenText {
            text: text.to_owned(),
            size,
            ..text_of(text, crate::text::Anchor::TopLeft)
        }];
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(800.0, 600.0),
            )),
            ..egui::RawInput::default()
        };

        let mut rects = Vec::new();
        let mut output = ctx.run_ui(input, |ui| rects = text::paint(ui.ctx(), &texts));
        output.textures_delta.clear();

        assert!(!output.shapes.is_empty(), "the pass painted nothing");
        rects.pop().expect("one text, one rect")
    }

    #[test]
    fn text_width_is_the_width_the_shell_draws() {
        let mut shell = shell();
        for size in [16.0, 24.0] {
            let drawn = painted_rect(PICKUP, size);

            let width = shell.text_width(PICKUP, size).expect("a valid size");

            assert!(width > 0.0, "size {size}: measured {width}");
            assert!(
                (width - drawn.width()).abs() <= 1e-3,
                "size {size}: measured {width}, drawn {}",
                drawn.width()
            );
            let padding = 8.0;
            let panel_width = width + 2.0 * padding;
            assert!(
                drawn.width() + 2.0 * padding <= panel_width + 1e-3,
                "size {size}: the line overflows a {panel_width} point panel"
            );
        }
        let short = shell.text_width("Pick up", 16.0).expect("a valid size");
        let long = shell.text_width(PICKUP, 16.0).expect("a valid size");
        assert!(0.0 < short && short < long, "{short} vs {long}");
        assert_eq!(shell.text_width("", 16.0), Ok(0.0));
    }

    #[test]
    fn text_width_before_any_frame_measures_and_the_atlas_still_arrives() {
        let mut shell = shell();

        let width = shell.text_width(PICKUP, 16.0).expect("a valid size");
        shell
            .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
            .expect("valid texts");
        let frame = shell.ui_frame([800, 600]).expect("the text draws a frame");

        assert!(width > 0.0, "a fresh shell measured {width}");
        assert!(!frame.meshes.is_empty(), "the text painted nothing");
        for mesh in &frame.meshes {
            let first = frame
                .textures_set
                .iter()
                .find(|set| set.id == mesh.texture)
                .unwrap_or_else(|| panic!("no texture {:?} is set", mesh.texture));
            assert_eq!(
                first.pos, None,
                "the first upload of {:?} is a partial update: the atlas was lost",
                mesh.texture
            );
        }
    }

    #[test]
    fn text_width_refuses_a_bad_size() {
        for size in [0.0, -1.0, f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut shell = shell();

            let refused = shell.text_width(PICKUP, size);

            assert!(
                matches!(refused, Err(TextWidthError::BadSize { size: s }) if s.to_bits() == size.to_bits()),
                "size {size}: {refused:?}"
            );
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

    /// How many uploads each texture got in `frame`, and how many of those were full ones.
    fn uploads(frame: &UiFrame) -> BTreeMap<u64, (usize, usize)> {
        let mut counts = BTreeMap::new();
        for set in &frame.textures_set {
            let entry = counts.entry(set.id.0).or_insert((0, 0));
            entry.0 += 1;
            entry.1 += usize::from(set.pos.is_none());
        }
        counts
    }

    fn measured_then_text(measurements: usize) -> UiFrame {
        let mut shell = shell();
        for _ in 0..measurements {
            shell.text_width(PICKUP, 16.0).expect("a valid size");
        }
        shell
            .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
            .expect("valid texts");
        shell.ui_frame([800, 600]).expect("the text draws a frame")
    }

    #[test]
    fn measuring_twice_uploads_the_atlas_once_like_measuring_once() {
        let once = measured_then_text(1);
        let twice = measured_then_text(2);

        assert_eq!(uploads(&twice), uploads(&once));
        assert_eq!(twice.textures_set.len(), once.textures_set.len());
        for set in &twice.textures_set {
            let first = twice
                .textures_set
                .iter()
                .find(|other| other.id == set.id)
                .expect("the id is set");
            assert_eq!(first.pos, None, "{:?} starts with a partial update", set.id);
        }
        for (id, (_, full)) in uploads(&twice) {
            assert_eq!(full, 1, "texture {id} has {full} full uploads");
        }
    }

    #[test]
    fn a_frame_with_nothing_queued_keeps_the_measured_atlas_for_the_next_frame() {
        let mut shell = shell();
        shell.text_width(PICKUP, 16.0).expect("a valid size");

        let idle = shell.ui_frame([800, 600]);
        shell
            .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
            .expect("valid texts");
        let drawn = shell.ui_frame([800, 600]).expect("the text draws a frame");
        shell
            .set_texts(vec![text_of(PICKUP, crate::text::Anchor::TopLeft)])
            .expect("valid texts");
        let again = shell.ui_frame([800, 600]).expect("the text draws a frame");

        assert_eq!(idle, None, "nothing was queued");
        assert!(!drawn.meshes.is_empty());
        for mesh in &drawn.meshes {
            let first = drawn
                .textures_set
                .iter()
                .find(|set| set.id == mesh.texture)
                .unwrap_or_else(|| panic!("no texture {:?} is set", mesh.texture));
            assert_eq!(first.pos, None, "the atlas was lost by the idle frame");
        }
        assert!(
            again.textures_set.iter().all(|set| set.pos.is_some()),
            "a full upload was delivered twice: {:?}",
            uploads(&again)
        );
    }

    #[test]
    fn text_width_of_an_empty_line_is_zero_and_bad_sizes_are_refused_before_and_after_measuring() {
        let bad_sizes = [f32::NAN, 0.0, -1.0, f32::INFINITY, f32::NEG_INFINITY];
        for measured_first in [false, true] {
            let mut shell = shell();
            if measured_first {
                shell.text_width(PICKUP, 16.0).expect("a valid size");
            }

            let empty = shell.text_width("", 16.0);
            let tiny = shell.text_width("a", f32::MIN_POSITIVE);

            assert_eq!(empty, Ok(0.0), "measured first: {measured_first}");
            assert!(tiny.is_ok(), "measured first: {measured_first}: {tiny:?}");
            for size in bad_sizes {
                let refused = shell.text_width("", size);
                assert!(
                    matches!(refused, Err(TextWidthError::BadSize { size: s }) if s.to_bits() == size.to_bits()),
                    "size {size}: {refused:?}"
                );
            }
        }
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

    fn drag_settings() -> EngineSettings {
        EngineSettings {
            mouse_sensitivity: 2.5,
            mouse_smoothing: false,
            invert_mouse_y: false,
            master_volume: 10.0,
            sound_effect_volume: 8.0,
            music_volume: 6.0,
            ui_volume: 7.0,
            shadow_quality: 3,
            ssao_quality: 3,
            effects_quality: 3,
            window_mode: moho_core::prefs::WindowMode::Windowed,
            resolution: (1920, 1080),
        }
    }

    fn drag_screen() -> MenuScreen<Choice> {
        let mut items: Vec<MenuItem<Choice>> = EngineSetting::ALL
            .into_iter()
            .map(MenuItem::Setting)
            .collect();
        items.push(MenuItem::Apply);
        MenuScreen {
            title: None,
            items,
            back: None,
            settings: Some(drag_settings()),
            bar: Vec::new(),
        }
    }

    /// Presses the left button with the cursor at `press_x` on the sound-effect slider, moves
    /// the cursor along `held_xs` with the button down, releases it, moves along `free_xs`, then
    /// applies and returns the sound-effect volume. The slider's track is taken as its row's
    /// whole band, 520 to 760 points across.
    fn volume_after(press_x: f64, held_xs: &[f64], free_xs: &[f64]) -> f32 {
        let screen = drag_screen();
        let rows = crate::menu::layout(&screen, [1280.0, 720.0]);
        let centre_y = |setting_row: usize| {
            f64::from((rows[setting_row].min[1] + rows[setting_row].max[1]) / 2.0)
        };
        let sound_effect_row = EngineSetting::ALL
            .iter()
            .position(|row| *row == EngineSetting::SoundEffectVolume)
            .expect("the sound-effect row is listed");
        let slider_y = centre_y(sound_effect_row);
        let left = Input::Mouse(MouseButton::Left);
        let mut shell = shell();
        shell.menu_mut().push(screen);

        cursor_at(&mut shell, [press_x, slider_y]);
        shell.route(left, true, false);
        for &x in held_xs {
            cursor_at(&mut shell, [x, slider_y]);
        }
        shell.route(left, false, false);
        for &x in free_xs {
            cursor_at(&mut shell, [x, slider_y]);
        }
        for _ in sound_effect_row..EngineSetting::ALL.len() {
            shell.route(Input::Key(Key::ArrowDown), true, false);
        }
        shell.route(Input::Key(Key::Enter), true, false);

        let events = shell.menu_mut().take_events();
        match events.as_slice() {
            [MenuEvent::SettingsApplied(applied)] => applied.sound_effect_volume,
            other => panic!("expected one SettingsApplied, got {other:?}"),
        }
    }

    #[test]
    fn dragging_a_slider_follows_the_cursor_snapped_to_its_step() {
        let pressed = volume_after(592.0, &[], &[]);
        let dragged_right = volume_after(592.0, &[712.0], &[]);
        let dragged_back = volume_after(592.0, &[712.0, 652.0], &[]);
        let snapped = volume_after(592.0, &[669.52], &[]);
        let past_left = volume_after(592.0, &[10.0, 0.0], &[]);
        let past_right = volume_after(592.0, &[1279.0], &[]);
        let after_release = volume_after(592.0, &[], &[712.0, 760.0]);

        assert_eq!(pressed, 3.0, "the press itself sets the value");
        assert_eq!(dragged_right, 8.0);
        assert_eq!(dragged_back, 5.5);
        assert_eq!(snapped, 6.0, "6.23 snaps to the nearest 0.5");
        assert_eq!(past_left, 0.0);
        assert_eq!(past_right, 10.0);
        assert_eq!(after_release, 3.0, "a released button no longer drags");
    }

    /// Thirty control rows, `Action 00` to `Action 29`, with the actions cycling Play, Settings,
    /// Quit so a captured event names the row it came from.
    fn controls_shell() -> UiShell<Cmd, Choice> {
        let actions = [Choice::Play, Choice::Settings, Choice::Quit];
        let items = (0..30)
            .map(|index| MenuItem::Control {
                label: format!("Action {index:02}"),
                action: actions[index % 3],
                slots: [Some(Binding::key(Key::R)), None],
                note: None,
                chevron: None,
                mode: None,
            })
            .collect();
        let mut shell = shell();
        shell.menu_mut().push(MenuScreen {
            title: None,
            items,
            back: None,
            settings: None,
            bar: Vec::new(),
        });
        shell
    }

    fn drawn(shell: &mut UiShell<Cmd, Choice>, needle: &str) -> bool {
        shell
            .menu_mut()
            .texts([1280.0, 720.0])
            .iter()
            .any(|t| t.text.contains(needle))
    }

    fn wheel(shell: &mut UiShell<Cmd, Choice>, delta: MouseScrollDelta) -> Routing {
        shell.on_window_event(&WindowEvent::MouseWheel {
            device_id: DeviceId::dummy(),
            delta,
            phase: TouchPhase::Moved,
        })
    }

    fn captured_after_enter_and(
        shell: &mut UiShell<Cmd, Choice>,
        key: Key,
    ) -> Vec<MenuEvent<Choice>> {
        shell.route(Input::Key(Key::Enter), true, false);
        shell.route(Input::Key(key), true, false);
        shell.menu_mut().take_events()
    }

    #[test]
    fn the_console_key_is_never_captured_and_opening_the_console_cancels_capture() {
        let mut shell = controls_shell();
        let backtick = Input::Key(Key::Backtick);

        let start = shell.route(Input::Key(Key::Enter), true, false);
        let opening = shell.route(backtick, true, false);
        let closing = shell.route(backtick, true, false);
        let after = shell.route(Input::Key(Key::Q), true, false);
        let quiet = shell.menu_mut().take_events();
        let again = captured_after_enter_and(&mut shell, Key::W);

        assert_eq!(start, Routing::Menu);
        assert_eq!(opening, Routing::Opened, "the console key is not a capture");
        assert_eq!(closing, Routing::Closed);
        assert_eq!(after, Routing::Menu);
        assert_eq!(quiet, [], "opening the console ended the capture");
        assert_eq!(
            again,
            [MenuEvent::Captured {
                action: Choice::Play,
                slot: Slot::Primary,
                input: Input::Key(Key::W)
            }],
            "a new capture still works"
        );
    }

    #[test]
    fn the_wheel_scrolls_a_menu_by_rows_without_moving_focus() {
        let mut by_lines = controls_shell();
        let mut by_pixels = controls_shell();
        let mut at_cursor = controls_shell();
        let mut closed = shell();
        let down = |lines: f32| MouseScrollDelta::LineDelta(0.0, -lines);
        let pixels = |y: f64| MouseScrollDelta::PixelDelta(PhysicalPosition::new(0.0, -y));

        by_lines.route(Input::Key(Key::ArrowDown), true, false);
        let line_routing = wheel(&mut by_lines, down(1.0));
        let after_line = (
            drawn(&mut by_lines, "Action 00"),
            drawn(&mut by_lines, "Action 02"),
            drawn(&mut by_lines, "Action 03"),
            drawn(&mut by_lines, "Action 21"),
        );
        let kept_focus = captured_after_enter_and(&mut by_lines, Key::Q);
        wheel(&mut by_lines, down(100.0));
        let at_end = (
            drawn(&mut by_lines, "Action 29"),
            drawn(&mut by_lines, "Action 10"),
        );
        wheel(&mut by_lines, down(-100.0));
        let back_at_top = drawn(&mut by_lines, "Action 00");
        wheel(&mut by_pixels, pixels(16.0));
        let half_row = drawn(&mut by_pixels, "Action 00");
        wheel(&mut by_pixels, pixels(16.0));
        let whole_row = (
            drawn(&mut by_pixels, "Action 00"),
            drawn(&mut by_pixels, "Action 01"),
        );
        cursor_at(&mut at_cursor, [640.0, 72.0]);
        wheel(&mut at_cursor, pixels(32.0));
        let rehovered = captured_after_enter_and(&mut at_cursor, Key::Q);
        let closed_routing = wheel(&mut closed, down(1.0));

        assert_eq!(line_routing, Routing::Menu);
        assert_eq!(
            after_line,
            (false, false, true, true),
            "one notch is three rows"
        );
        assert_eq!(
            kept_focus,
            [MenuEvent::Captured {
                action: Choice::Settings,
                slot: Slot::Primary,
                input: Input::Key(Key::Q)
            }],
            "the wheel left the focus on row 1, out of view"
        );
        assert_eq!(at_end, (true, false), "the list stops at its last row");
        assert!(back_at_top);
        assert!(half_row, "half a row is remembered, not drawn");
        assert_eq!(whole_row, (false, true), "two halves make a row");
        assert_eq!(
            rehovered,
            [MenuEvent::Captured {
                action: Choice::Settings,
                slot: Slot::Primary,
                input: Input::Key(Key::Q)
            }],
            "the row now under the cursor took the focus"
        );
        assert_eq!(closed_routing, Routing::Game, "no menu, no wheel capture");
    }

    #[test]
    fn a_scrolled_controls_page_draws_a_frame() {
        let mut shell = controls_shell();
        let top = shell.ui_frame([1280, 720]).expect("an open menu draws");

        wheel(&mut shell, MouseScrollDelta::LineDelta(0.0, -1.0));
        let scrolled = shell.ui_frame([1280, 720]).expect("an open menu draws");

        assert!(!top.meshes.is_empty());
        assert!(!scrolled.meshes.is_empty());
        assert!(scrolled.meshes.iter().all(|m| !m.vertices.is_empty()));
        assert_ne!(top.meshes, scrolled.meshes, "the rows moved");
    }

    #[test]
    fn an_expanded_controls_page_with_a_checkbox_draws_a_frame() {
        let control = |label: &str, action, chevron, mode| MenuItem::Control {
            label: label.to_owned(),
            action,
            slots: [Some(Binding::key(Key::R)), None],
            note: None,
            chevron: Some(chevron),
            mode: Some(mode),
        };
        let details = |slot, trigger, modifiers| MenuItem::Details {
            action: Choice::Play,
            slot,
            trigger,
            modifiers,
        };
        let mut shell = shell();
        shell.menu_mut().push(MenuScreen {
            title: Some("Controls".to_owned()),
            items: vec![
                control("Crouch", Choice::Play, Chevron::Open, ActionMode::Toggle),
                details(Slot::Primary, Trigger::Hold, Modifiers::CTRL),
                details(Slot::Secondary, Trigger::Press, Modifiers::NONE),
                MenuItem::Button {
                    label: "Reset".to_owned(),
                    action: Choice::Quit,
                },
                control(
                    "Sprint",
                    Choice::Settings,
                    Chevron::Closed,
                    ActionMode::Hold,
                ),
            ],
            back: None,
            settings: None,
            bar: Vec::new(),
        });

        let frame = shell.ui_frame([1280, 720]).expect("an open menu draws");

        let texts: Vec<String> = shell
            .menu_mut()
            .texts([1280.0, 720.0])
            .into_iter()
            .map(|t| t.text)
            .collect();
        for expected in [
            "v",
            ">",
            "[x] Toggle",
            "[ ] Toggle",
            "Kind: Hold",
            "Mod: Ctrl",
            "Kind: Press",
            "Mod: None",
            "Primary",
            "Secondary",
        ] {
            assert!(
                texts.iter().any(|t| t.contains(expected)),
                "{expected:?} is not drawn: {texts:?}"
            );
        }
        assert!(!frame.meshes.is_empty());
        assert!(frame.meshes.iter().all(|m| !m.vertices.is_empty()));
    }

    #[test]
    fn a_right_click_clears_only_when_the_cursor_is_on_the_focused_slot() {
        let right = Input::Mouse(MouseButton::Right);
        let cleared = |at: [f64; 2]| {
            let mut shell = controls_shell();
            cursor_at(&mut shell, at);
            shell.route(right, true, false);
            shell.menu_mut().take_events()
        };
        // Row 0 is focused on its primary slot; rows are 32 tall from y 56, 640 wide from x 320,
        // and a row's label column is its first 240 points.
        let on_focused_slot = [320.0 + 360.0, 72.0];
        let over_other_label = [320.0 + 100.0, 104.0];
        let at_window_edge = [1279.0, 719.0];

        let on_slot = cleared(on_focused_slot);
        let on_label = cleared(over_other_label);
        let in_space = cleared(at_window_edge);

        assert_eq!(
            on_slot,
            [MenuEvent::Cleared {
                action: Choice::Play,
                slot: Slot::Primary
            }]
        );
        assert_eq!(on_label, [], "a label is not the focused slot");
        assert_eq!(in_space, [], "empty space is not the focused slot");
    }

    #[test]
    fn a_right_click_on_a_list_row_opens_its_actions() {
        use crate::lists::{ActionTarget, ItemList, ItemLists, ListId, ListRow, RowAction};
        let right = Input::Mouse(MouseButton::Right);
        let size = [1280.0, 720.0];
        let lists_shell = || {
            let mut shell = shell();
            shell.menu_mut().push_lists(ItemLists {
                lists: vec![ItemList {
                    id: ListId(1),
                    title: "Rig".to_owned(),
                    layout: crate::lists::ListLayout::Rows,
                    rows: vec![ListRow {
                        label: "Magazine".to_owned(),
                        count: None,
                        tooltip: None,
                        compared: None,
                        item: Choice::Play,
                        actions: vec![RowAction {
                            label: "Unload".to_owned(),
                            action: Choice::Quit,
                            target: ActionTarget::Itself,
                        }],
                        cell: None,
                        slot: None,
                        corners: crate::lists::Corners::default(),
                    }],
                }],
                back: None,
                bar: Vec::new(),
            });
            shell
        };
        let shows_unload = |shell: &mut UiShell<Cmd, Choice>| {
            shell
                .menu_mut()
                .texts(size)
                .iter()
                .any(|text| text.text == "Unload")
        };
        // One list is 320 wide, centred on x 640; its first row is 32 tall from y 56.
        let mut on_the_row = lists_shell();
        let mut off_the_row = lists_shell();
        cursor_at(&mut on_the_row, [640.0, 72.0]);
        cursor_at(&mut off_the_row, [5.0, 5.0]);

        let routed = on_the_row.route(right, true, false);
        on_the_row.route(right, false, false);
        off_the_row.route(right, true, false);

        assert_eq!(routed, Routing::Menu);
        assert!(shows_unload(&mut on_the_row));
        assert!(!shows_unload(&mut off_the_row));
        assert_eq!(on_the_row.menu_mut().take_events(), []);
    }

    fn dim_colour() -> [u8; 4] {
        egui::Color32::from_rgba_unmultiplied(0, 0, 0, 153).to_array()
    }

    fn panel_colour() -> [u8; 4] {
        egui::Color32::from_rgba_unmultiplied(16, 16, 24, 240).to_array()
    }

    /// Every vertex colour of the frame in draw order.
    fn vertex_colours(frame: &UiFrame) -> Vec<[u8; 4]> {
        frame
            .meshes
            .iter()
            .flat_map(|m| m.vertices.iter().map(|v| v.color))
            .collect()
    }

    #[test]
    fn the_backdrop_is_drawn_on_every_frame_a_menu_is_open() {
        let mut shell = menu_shell();
        shell.set_texts(vec![ammo()]).expect("valid texts");
        let first = shell.ui_frame([1280, 720]).expect("an open menu draws");
        shell
            .set_texts(vec![ScreenText {
                text: "29 / 30".to_owned(),
                ..ammo()
            }])
            .expect("valid texts");

        let second = shell.ui_frame([1280, 720]).expect("an open menu draws");

        for (name, frame) in [("first", &first), ("second", &second)] {
            let colours = vertex_colours(frame);
            assert!(colours.contains(&dim_colour()), "{name} frame has no dim");
            assert!(
                colours.contains(&panel_colour()),
                "{name} frame has no panel"
            );
        }
    }

    #[test]
    fn popping_the_last_screen_draws_no_dim_and_keeps_game_text() {
        let mut shell = menu_shell();
        shell.set_texts(vec![ammo()]).expect("valid texts");
        let open = shell.ui_frame([1280, 720]).expect("an open menu draws");
        shell.set_texts(vec![ammo()]).expect("valid texts");
        shell.menu_mut().pop();
        let mut fresh = self::shell();
        fresh.set_texts(vec![ammo()]).expect("valid texts");

        let closed = shell.ui_frame([1280, 720]).expect("game text draws");

        assert!(
            vertex_colours(&open).contains(&dim_colour()),
            "the open menu drew no dim"
        );
        let colours = vertex_colours(&closed);
        assert!(!colours.contains(&dim_colour()), "a dim is left behind");
        assert!(!colours.contains(&panel_colour()), "a panel is left behind");
        let expected = fresh.ui_frame([1280, 720]).expect("game text draws");
        // The uv coordinates depend on the font atlas, which the open menu's glyphs grew.
        let placed = |frame: &UiFrame| -> Vec<([f32; 2], [u8; 4])> {
            frame
                .meshes
                .iter()
                .flat_map(|m| m.vertices.iter().map(|v| (v.pos, v.color)))
                .collect()
        };
        let drawn = placed(&closed);
        assert!(!drawn.is_empty(), "the game text is not drawn");
        assert!(
            drawn
                .iter()
                .any(|(_, color)| *color == [255, 255, 255, 255]),
            "no white text vertices"
        );
        assert_eq!(drawn, placed(&expected), "the game text draws as before");
    }

    #[test]
    fn the_console_draws_after_the_menu_backdrop() {
        let mut shell = menu_shell();
        shell.console_mut().open();
        // The console area fades in over wall-clock time, so its fill (20, 20, 30, 180) shows
        // scaled by an opacity that differs from frame to frame: any colour in that ratio.
        let is_console_fill = |c: &[u8; 4]| {
            let scale = f32::from(c[3]) / 180.0;
            c[3] > 0
                && c[3] <= 180
                && [20.0, 20.0, 30.0]
                    .iter()
                    .zip(c)
                    .all(|(full, got)| (full * scale - f32::from(*got)).abs() <= 1.0)
        };

        let frame = shell.ui_frame([1280, 720]).expect("an open menu draws");

        let colours = vertex_colours(&frame);
        let last_backdrop = colours
            .iter()
            .rposition(|c| *c == dim_colour() || *c == panel_colour())
            .expect("the menu backdrop is drawn");
        let first_console = colours
            .iter()
            .position(is_console_fill)
            .expect("the console fill is drawn");
        assert!(
            last_backdrop < first_console,
            "backdrop ends at vertex {last_backdrop}, console starts at {first_console}"
        );
    }

    #[test]
    fn the_console_shell_debug_names_the_shell_and_whether_the_console_is_open() {
        let mut shell = shell();
        let closed = format!("{shell:?}");

        shell.console_mut().open();
        let open = format!("{shell:?}");

        assert!(closed.contains("UiShell"), "{closed}");
        assert!(closed.contains("console_open: false"), "{closed}");
        assert!(open.contains("console_open: true"), "{open}");
    }

    fn flat_shapes(shape: &egui::Shape, out: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| flat_shapes(s, out)),
            egui::Shape::Noop => {}
            other => out.push(other.clone()),
        }
    }

    #[test]
    fn tooltip_panels_hold_their_painted_text() {
        const PANEL: [u8; 4] = [7, 8, 9, 255];
        let tipped = |label: &str, item: Choice| ListRow {
            tooltip: Some("Stops bleeding while it is worn, wide as it is.".into()),
            compared: Some(crate::tooltip::Compared {
                caption: "Equipped (primary)".to_owned(),
                tooltip: "WWWW iiii Gauze".into(),
            }),
            ..self::item(label, item, vec![])
        };
        let list = |id, rows| ItemList {
            id: ListId(id),
            title: String::new(),
            layout: ListLayout::Rows,
            rows,
        };
        let mut shell = shell();
        shell.menu_mut().push_lists(ItemLists {
            lists: vec![
                list(1, vec![tipped("Medkit", Choice::Play)]),
                list(2, vec![self::item("Stone", Choice::Quit, vec![])]),
            ],
            back: None,
            bar: Vec::new(),
        });
        shell
            .menu_mut()
            .palette_mut()
            .set(crate::paint_role::PaintRole::TooltipPanel, PANEL);
        shell
            .menu_mut()
            .hover(MEDKIT.map(|c| c as f32), [1280.0, 720.0]);
        let ctx = egui::Context::default();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 720.0),
            )),
            ..egui::RawInput::default()
        };

        let mut output = ctx.run_ui(input, |ui| shell.paint(ui.ctx()));
        output.textures_delta.clear();

        let mut shapes = Vec::new();
        for clipped in &output.shapes {
            flat_shapes(&clipped.shape, &mut shapes);
        }
        let fill = egui::Color32::from_rgba_unmultiplied(PANEL[0], PANEL[1], PANEL[2], PANEL[3]);
        let panels: Vec<egui::Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.fill == fill => Some(rect.rect),
                _ => None,
            })
            .collect();
        let painted: Vec<(String, egui::Rect)> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Text(text) => {
                    Some((text.galley.job.text.clone(), shape.visual_bounding_rect()))
                }
                _ => None,
            })
            .filter(|(text, _)| {
                [
                    "Stops bleeding while it is worn, wide as it is.",
                    "Equipped (primary)",
                    "WWWW iiii Gauze",
                ]
                .contains(&text.as_str())
            })
            .collect();
        assert_eq!(panels.len(), 2, "a panel for each tooltip: {panels:?}");
        assert_eq!(painted.len(), 3, "the row's line, the caption and its line");
        for (text, rect) in &painted {
            let holders = panels
                .iter()
                .filter(|panel| panel.contains_rect(*rect))
                .count();
            assert_eq!(holders, 1, "{text:?} at {rect:?} is in one of {panels:?}");
        }
        for panel in &panels {
            assert!(
                painted.iter().any(|(_, rect)| panel.contains_rect(*rect)),
                "{panel:?} holds no text"
            );
        }
    }
}
