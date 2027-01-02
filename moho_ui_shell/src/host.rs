//! The engine's own egui host: one egui pass per frame, drawing the console and
//! the screen text and images a game queues.

use std::collections::HashSet;
use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moho_input::bindings::Input;
use moho_input::key::{Key, MouseButton};
use moho_render_api::{Rgba8Image, UiFrame, UiFrameSource};
use winit::event::{KeyEvent, MouseScrollDelta, WindowEvent};
use winit::window::{CursorIcon, Window};

use crate::backdrop;
use crate::console::{Console, Routing};
use crate::image::{ScreenImage, ScreenImageError, ScreenImageId, ScreenImages};
use crate::lists::{ListId, moved_far};
use crate::menu::{MenuStack, RowNode, RowRole};
use crate::paint_map::to_ui_frame;
use crate::shape::{self, Checked, ScreenShape, ScreenShapeError};
use crate::text::{self, ScreenText, ScreenTextError, TextWidthError};
use crate::toast::{self, Toasts};

/// Rows one notch of a line-delta wheel scrolls.
const WHEEL_LINE_ROWS: f32 = 3.0;
/// Two left presses on one item closer together than this are a double click (egui's window).
const DOUBLE_CLICK: Duration = Duration::from_millis(300);
/// Pixel-delta wheel distance that scrolls one row, in logical points.
const WHEEL_ROW_POINTS: f32 = 32.0;

/// The width of `text` laid out on one line at `size`, as the shell draws it.
fn line_width(ctx: &egui::Context, text: &str, size: f32) -> f32 {
    ctx.fonts_mut(|fonts| {
        fonts
            .layout_no_wrap(
                text.to_owned(),
                egui::FontId::proportional(size),
                egui::Color32::WHITE,
            )
            .size()
            .x
    })
}

/// Physical pixels per point for a window `window_px` pixels across on a system scaling its
/// display by `system_scale`, given the screen size `design` the UI is laid out for.
///
/// With a design size it is the smaller of the window's width and height over the design's, so
/// the whole design fits at one scale and the system's scaling is left out. Without one, or
/// while a side of the window is 0 (minimised), it is `system_scale`.
fn pixels_per_point(
    design: Option<[NonZeroU16; 2]>,
    window_px: [u32; 2],
    system_scale: f64,
) -> f64 {
    match design {
        Some([width, height]) if window_px[0] > 0 && window_px[1] > 0 => {
            let across = f64::from(window_px[0]) / f64::from(width.get());
            let down = f64::from(window_px[1]) / f64::from(height.get());
            across.min(down)
        }
        _ => system_scale,
    }
}

/// The screen size a window without a handle is taken to have, in physical pixels.
const STAND_IN_PIXELS: [u32; 2] = [1280, 720];

/// Owns the egui context, the console it draws and the menu screens a game with actions `A`
/// pushes.
pub struct UiShell<G, A> {
    context: egui::Context,
    window: Option<Arc<Window>>,
    state: Option<egui_winit::State>,
    console: Console<G>,
    menu: MenuStack<A>,
    toasts: Toasts,
    /// The inputs whose current press was routed `Game`, so their release goes there too.
    to_game: HashSet<Input>,
    /// The cursor's last position, in logical points from the window's top left.
    cursor: [f32; 2],
    /// When, on which list row and where the last left press landed, for double-click detection.
    last_press: Option<(Instant, (ListId, usize), [f32; 2])>,
    texts: Vec<ScreenText>,
    images: ScreenImages,
    shapes: Vec<Checked>,
    /// Texture uploads and frees from a pass `text_width` ran ahead of any frame, for the next
    /// `ui_frame` to deliver first. Held as plain lists because dropping an unapplied egui
    /// `TexturesDelta` panics.
    kept_set: Vec<(egui::TextureId, egui::epaint::ImageDelta)>,
    kept_free: Vec<egui::TextureId>,
    /// The screen size in points the UI is laid out for; `None` follows the system's scaling.
    design: Option<[NonZeroU16; 2]>,
    /// The pointer last handed to the window by `pointer_change`.
    pointer: CursorIcon,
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
        let context = egui::Context::default();
        // Ctrl with plus or minus would change egui's scale behind the one `scale` computes.
        context.options_mut(|options| options.zoom_with_keyboard = false);
        Self {
            context,
            window: None,
            state: None,
            console,
            menu: MenuStack::new(),
            toasts: Toasts::default(),
            to_game: HashSet::new(),
            cursor: [0.0, 0.0],
            last_press: None,
            texts: Vec::new(),
            images: ScreenImages::default(),
            shapes: Vec::new(),
            kept_set: Vec::new(),
            kept_free: Vec::new(),
            design: None,
            pointer: CursorIcon::Default,
        }
    }

    /// The pointer the window should show now.
    ///
    /// A cross while an action waits for its second item on the top screen, and the usual one
    /// otherwise, also while the console is open above that screen. The shell never shows or hides
    /// the pointer; that stays the game's.
    fn wanted_pointer(&self) -> CursorIcon {
        if !self.console.is_open() && self.menu.lists_picking() {
            CursorIcon::Crosshair
        } else {
            CursorIcon::Default
        }
    }

    /// The pointer to give the window this frame: `Some` only when it differs from the one last
    /// given, so the window is told on a change and not on every frame.
    pub(crate) fn pointer_change(&mut self) -> Option<CursorIcon> {
        let wanted = self.wanted_pointer();
        (wanted != self.pointer).then(|| {
            self.pointer = wanted;
            wanted
        })
    }

    pub fn menu_mut(&mut self) -> &mut MenuStack<A> {
        &mut self.menu
    }

    pub fn toasts_mut(&mut self) -> &mut Toasts {
        &mut self.toasts
    }

    /// Lays the UI out for a screen `width` by `height` points and scales it to the window.
    /// Without it the UI follows the system's display scaling.
    pub fn set_design_size(&mut self, width: NonZeroU16, height: NonZeroU16) {
        self.design = Some([width, height]);
    }

    /// The window's size in points, so a game projects into and places on the screen the shell
    /// paints: logical points at the system's scale, or points at the design size's scale after
    /// [`set_design_size`](Self::set_design_size). With no window attached it is 1280 by 720
    /// pixels over that scale, which a frame drawn at another size does not match.
    pub fn screen_points(&self) -> [f32; 2] {
        let pixels = self.window_pixels(STAND_IN_PIXELS);
        let scale = self.points_scale(pixels);
        [
            (f64::from(pixels[0]) / scale) as f32,
            (f64::from(pixels[1]) / scale) as f32,
        ]
    }

    /// The attached window's size in physical pixels, or `fallback` with none.
    fn window_pixels(&self, fallback: [u32; 2]) -> [u32; 2] {
        self.window.as_ref().map_or(fallback, |window| {
            let size = window.inner_size();
            [size.width, size.height]
        })
    }

    /// The system's scale for the attached window, or 1 with none.
    fn system_scale(&self) -> f64 {
        self.window.as_ref().map_or(1.0, |w| w.scale_factor())
    }

    /// Physical pixels per point on a window of `pixels`.
    fn points_scale(&self, pixels: [u32; 2]) -> f64 {
        pixels_per_point(self.design, pixels, self.system_scale())
    }

    /// Writes egui's zoom so its pixels per point are [`points_scale`](Self::points_scale) of a
    /// window of `pixels`, and returns that scale. Call before the pass's input is taken.
    fn apply_scale(&mut self, pixels: [u32; 2]) -> f64 {
        let scale = self.points_scale(pixels);
        let zoom = (scale / self.system_scale()) as f32;
        self.context
            .options_mut(|options| options.zoom_factor = zoom);
        scale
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
        Ok(line_width(&self.context, text, size))
    }

    /// egui has no fonts until a pass has run, and `ui_frame` runs none while nothing is queued,
    /// so the first measurement runs one empty pass at the screen's size and scale and keeps its
    /// texture uploads for the next frame.
    fn warm_up_fonts(&mut self) {
        if self.context.cumulative_pass_nr() > 0 {
            return;
        }
        let pixels = self.window_pixels(STAND_IN_PIXELS);
        let per_point = self.apply_scale(pixels);
        let [width, height] = pixels.map(|side| (f64::from(side) / per_point) as f32);
        let scale = self.system_scale() as f32;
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
}

/// Painting greys the items that do not fit a waiting action, which compares the game's values.
impl<G, A: PartialEq> UiShell<G, A> {
    /// Paints the queued shapes, images, screen text, menu, toasts and console into `ctx`, which the
    /// caller owns because a test or probe harness has its own egui context.
    ///
    /// Queued images are uploaded to the shell's own context, so only a call with that context
    /// draws them, and the icons of a cell's overlay. A call with any other context draws the
    /// overlays' fill, name and words but no icon, and must leave the image queue empty. The queued
    /// text, shapes and images stay queued: only `ui_frame` clears them.
    pub fn paint(&mut self, ctx: &egui::Context) {
        // Game shapes, then images, then text, then the menu and toasts, so the console paints over all.
        shape::paint_checked(ctx, &self.shapes);
        self.images.paint(ctx);
        text::paint(ctx, &self.texts);
        if self.menu.is_open() {
            let screen = ctx.content_rect().size();
            let size = [screen.x, screen.y];
            let measure = |text: &str, text_size: f32| line_width(ctx, text, text_size);
            let foreign = ScreenImages::foreign();
            let images = if *ctx == self.context {
                &self.images
            } else {
                &foreign
            };
            backdrop::paint_layers_with_images(
                ctx,
                self.menu.palette(),
                &backdrop::Layers {
                    texts: &self.menu.body_texts(size),
                    rows: &self.menu.visible_rows(size),
                    selection: self.menu.selection_paint(size).as_ref(),
                    backing: self.menu.backing_and_look(size).as_deref(),
                    headers: &self.menu.headers(size, &measure),
                    cells: &self.menu.cells(size),
                    greyed: &self.menu.greyed_paint(size),
                    marks: &self.menu.marks(size),
                    tooltips: &self.menu.tooltips(size, &measure),
                    bar: &self.menu.bar_cells(size),
                },
                images,
            );
            expose_rows(ctx, &self.menu.row_nodes(size));
        }
        toast::paint::paint(ctx, self.menu.palette(), &self.toasts);
        if self.console.is_open() {
            self.console.show(ctx);
        }
    }
}

impl<G, A> UiShell<G, A> {
    fn feed_egui(&mut self, event: &WindowEvent) {
        if let (Some(state), Some(window)) = (&mut self.state, &self.window) {
            // Whether egui consumed the event is moot: the console already decided its routing.
            let response = state.on_window_event(window, event);
            if response.repaint {
                self.context.request_repaint();
            }
        }
    }

    /// The pass's input, for a screen of `size_in_pixels` at `scale` pixels per point when no
    /// window supplies its own.
    fn take_input(&mut self, size_in_pixels: [u32; 2], scale: f64) -> egui::RawInput {
        match (&mut self.state, &self.window) {
            (Some(state), Some(window)) => state.take_egui_input(window),
            _ => egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(
                        (f64::from(size_in_pixels[0]) / scale) as f32,
                        (f64::from(size_in_pixels[1]) / scale) as f32,
                    ),
                )),
                ..egui::RawInput::default()
            },
        }
    }
}

/// Routing chooses actions, so it clones them out of the screen.
impl<G, A: Clone> UiShell<G, A> {
    /// The cursor moved to `physical` pixels from the window's top left, on a window the system
    /// scales by `scale`; hovers the menu, or drags its slider, in points unless the console is
    /// open over it. With a design size the points follow the design's scale and `scale` is
    /// used only while a side of the window is 0.
    /// `on_window_event` delegates here with the attached window's scale factor, or 1 when none
    /// is attached.
    pub fn cursor_moved(&mut self, physical: [f64; 2], scale: f64) {
        let per_point = pixels_per_point(self.design, self.window_pixels(STAND_IN_PIXELS), scale);
        self.cursor = [
            (physical[0] / per_point) as f32,
            (physical[1] / per_point) as f32,
        ];
        if !self.console.is_open() {
            let size = self.screen_points();
            if self.menu.is_dragging() {
                self.menu.drag(self.cursor, size);
            } else {
                self.menu.hover(self.cursor, size);
            }
        }
    }

    /// Routes one key or button through the console, then through the open menu screen, which
    /// takes every input, releases included, except the inputs a lists screen marked
    /// `InputPassing::PassUnused` does not use: those are `Game`, and a release goes where its
    /// press went. `on_window_event` delegates here, so this is the platform-free part of that
    /// routing.
    pub fn route(&mut self, input: Input, pressed: bool, repeat: bool) -> Routing {
        self.route_at(input, pressed, repeat, Instant::now())
    }

    /// Keeps `to_game` in step with an input the game may get: a press goes in when `game_now`,
    /// a release always comes out. Returns whether the game gets this one: a press when
    /// `game_now`, a release when `game_now` and its press went to the game.
    fn follow_to_game(&mut self, input: Input, pressed: bool, game_now: bool) -> bool {
        if pressed {
            if game_now {
                self.to_game.insert(input);
            }
            game_now
        } else {
            self.to_game.remove(&input) && game_now
        }
    }

    /// `route` for an input that happened at `at`, so a test can place two presses in time.
    fn route_at(&mut self, input: Input, pressed: bool, repeat: bool, at: Instant) -> Routing {
        let routing = self.console.on_key(input, pressed, repeat);
        if routing == Routing::Opened {
            self.menu.cancel_capture();
            // The console takes the release of a key held as it opens.
            self.menu.forget_held_keys();
        }
        if routing != Routing::Game {
            return routing;
        }
        if !self.menu.is_open() {
            self.follow_to_game(input, pressed, true);
            return Routing::Game;
        }
        if input == Input::Mouse(MouseButton::Left) && pressed && !repeat {
            let size = self.screen_points();
            let under = self.menu.lists_row_at(self.cursor, size);
            // A double click is a second press on the same row within the window of a recorded one.
            let double = match (self.last_press, under) {
                (Some((before, was, _)), Some(now)) => {
                    was == now && at.saturating_duration_since(before) < DOUBLE_CLICK
                }
                _ => false,
            };
            self.menu.click(self.cursor, size, double);
            // Only a press that left a pending grab can start a double click: one that placed a
            // held row or picked a target never does, and a double is not a first click.
            self.last_press = under
                .filter(|_| !double && self.menu.lists_pressing())
                .map(|row| (at, row, self.cursor));
        } else if input == Input::Mouse(MouseButton::Left) && !pressed {
            let size = self.screen_points();
            let before = self.menu.pending_events();
            // A release this far from the press starts a drag the lists screen lets go at once,
            // which a hold seen after the release no longer shows.
            let dragging = self.menu.lists_holding()
                || (self.menu.lists_pressing()
                    && self
                        .last_press
                        .is_some_and(|(_, _, from)| moved_far(from, self.cursor)));
            self.menu.left_release(self.cursor, size);
            if dragging || self.menu.pending_events() > before {
                // The drag changes what sits under the pressed spot.
                self.last_press = None;
            }
        } else if input == Input::Mouse(MouseButton::Right) && pressed && !repeat {
            let size = self.screen_points();
            self.menu.right_click(self.cursor, size);
        } else {
            self.menu.on_key(input, pressed, repeat);
        }
        let game_now = if pressed {
            !self.menu.takes(input)
        } else {
            self.menu.passes_unused()
        };
        if self.follow_to_game(input, pressed, game_now) {
            Routing::Game
        } else {
            Routing::Menu
        }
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
        if matches!(event, WindowEvent::Focused(false)) {
            // A release in another window never arrives (Wayland sends none).
            self.menu.forget_held_keys();
        }
        if let WindowEvent::MouseWheel { delta, .. } = event
            && self.menu.is_open()
            && !self.console.is_open()
            && !self.menu.is_capturing()
        {
            let size = self.screen_points();
            self.menu.scroll(
                match delta {
                    MouseScrollDelta::LineDelta(_, y) => -y * WHEEL_LINE_ROWS,
                    MouseScrollDelta::PixelDelta(position) => {
                        -(position.y as f32) / WHEEL_ROW_POINTS
                    }
                },
                self.cursor,
                size,
            );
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

impl<G, A: PartialEq> UiFrameSource for UiShell<G, A> {
    fn ui_frame(&mut self, size_in_pixels: [u32; 2]) -> Option<UiFrame> {
        // Taken even while closed, so events fed to egui do not pile up unread.
        let pixels = self.window_pixels(size_in_pixels);
        let scale = self.apply_scale(pixels);
        let input = self.take_input(size_in_pixels, scale);
        // Without a window the change stays unrecorded, so a window attached later is told.
        if let Some(window) = self.window.clone()
            && let Some(icon) = self.pointer_change()
        {
            window.set_cursor(icon);
        }
        if !self.console.is_open()
            && self.texts.is_empty()
            && self.shapes.is_empty()
            && !self.images.has_work()
            && !self.menu.is_open()
            && self.toasts.showing().next().is_none()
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
mod tests;
