//! The engine's UI shell: the developer console every game opens and adds commands to, and the
//! egui host that draws it, along with the screen text a game sets each frame. The only engine
//! crate that names egui.
//!
//! Console commands are hidden debug commands: they appear only in the console and its `help`,
//! never in a Settings screen.

pub mod apply;
mod backdrop;
pub mod console;
pub mod host;
pub mod image;
mod key_bar;
pub mod layers;
pub mod lists;
pub mod menu;
pub mod paint_map;
mod paint_role;
pub mod settings;
pub mod shape;
pub mod text;
mod toast;
mod tooltip;

pub use apply::{
    apply_engine_command, apply_engine_settings, audio_settings_for, runtime_window_mode,
};
pub use console::registry::{CommandSpec, EngineCommand, Owner, RegisterError};
pub use console::{CONSOLE_BINDING, Console, Routing};
pub use host::UiShell;
pub use image::{ScreenImage, ScreenImageError, ScreenImageId};
pub use key_bar::KeyBarEntry;
pub use layers::UiLayers;
pub use lists::{
    ActionTarget, Caption, CellIcon, Column, ColumnPart, CornerText, Corners, Element, Frame,
    GridCell, GridPos, Header, HeaderValue, InputPassing, ItemList, ItemLists, ListId, ListLayout,
    ListRow, Overlay, PanelPart, Pin, Place, Popup, Prompt, RowAction, RowRef, SlotId, SlotPlace,
    Tab, Tabs,
};
pub use menu::{Chevron, MenuEvent, MenuItem, MenuScreen, MenuStack, Slot};
pub use paint_role::{GameRole, PaintRole, Palette};
pub use settings::{Control, EngineSetting, EngineSettings, GameChoice, GameSlider};
pub use shape::{Border, Dot, InsetBorder, Polygon, ScreenShape, ScreenShapeError, ShapeKind};
pub use text::{Anchor, ScreenRect, ScreenText, ScreenTextError, TextWidthError};
pub use toast::{ToastSettings, Toasts};
pub use tooltip::{
    BarMark, BarSpan, Compared, Fraction, FractionError, NamedValue, StatBar, Tooltip, TooltipPart,
};
