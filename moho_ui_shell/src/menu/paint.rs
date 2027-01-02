//! What a [`MenuStack`] draws: the text and rectangles of its top screen.

use crate::key_bar::entry_text;
use crate::lists::{CellPaint, FillPaint, HeaderPaint};
use crate::paint_role::PaintRole;
use crate::settings::Control;
use crate::text::{Anchor, ScreenText};
use crate::tooltip::{Fill, TooltipPaint};

use super::{
    Layer, MenuItem, MenuStack, ROW_PITCH, ROW_SIZE, Rect, RowNode, RowRole, SETTING_SIZE,
};

/// Side of a mark's dot, in points.
const MARK_SIZE: f32 = 8.0;
/// Space between a mark's dot and its row, in points; with the dot it stays inside the panel's
/// 16-point margin.
const MARK_GAP: f32 = 4.0;

impl<A> MenuStack<A> {
    /// The text of the top screen on a window `size` points across: its title above the rows,
    /// then one centre-anchored text per row with the focused one in its own colour.
    pub(crate) fn texts(&self, size: [f32; 2]) -> Vec<ScreenText> {
        let open = match self.screens.last() {
            Some(Layer::Menu(open)) => open,
            Some(Layer::Lists(open)) => return open.texts(&self.palette, size),
            None => return Vec::new(),
        };
        let normal = self.palette.color(PaintRole::Text);
        let focused = self.palette.color(PaintRole::TextFocused);
        let greyed = self.palette.color(PaintRole::TextGreyed);
        let greyed_focused = self.palette.color(PaintRole::TextGreyedFocused);
        let rows = open.rects(size);
        let visible = open.visible(size);
        let text =
            |text: &str, anchor, x: f32, centre_y: f32, text_size, color: [u8; 4]| ScreenText {
                text: text.to_owned(),
                anchor,
                offset: [x, centre_y - size[1] / 2.0],
                size: text_size,
                color,
                clip: None,
            };
        let centred = |label: &str, centre_y: f32, color| {
            text(label, Anchor::Center, 0.0, centre_y, ROW_SIZE, color)
        };
        let setting_row = |label: &str, value: Option<&str>, rect: Rect, color| {
            let y = centre_y(rect);
            let label = text(label, Anchor::Left, rect.min[0], y, SETTING_SIZE, color);
            let value = value.map(|value| {
                text(
                    value,
                    Anchor::Right,
                    rect.max[0] - size[0],
                    y,
                    SETTING_SIZE,
                    color,
                )
            });
            std::iter::once(label).chain(value)
        };
        let mut texts = Vec::new();
        if let Some(title) = &open.screen.title {
            let first_centre = rows
                .get(visible.start)
                .map_or(size[1] / 2.0, |r| centre_y(*r));
            let mut title_centre = first_centre - ROW_PITCH;
            if matches!(
                open.screen.items.get(visible.start),
                Some(MenuItem::Control { .. } | MenuItem::Details { .. })
            ) {
                // Control rows are short, so the title band above them is too thin to hold it.
                title_centre = title_centre.max(ROW_SIZE / 2.0);
            }
            texts.push(centred(title, title_centre, normal));
        }
        for row in visible {
            let (item, rect) = (&open.screen.items[row], rows[row]);
            let color = match (open.is_greyed(row), row == open.focus) {
                (true, true) => greyed_focused,
                (true, false) => greyed,
                (false, true) => focused,
                (false, false) => normal,
            };
            match item {
                MenuItem::Button { label, .. } => texts.push(centred(label, centre_y(rect), color)),
                MenuItem::Apply => texts.push(centred("Apply", centre_y(rect), color)),
                MenuItem::Control { .. } => {
                    texts.extend(open.control_texts(&self.palette, row, rect, color, size));
                }
                MenuItem::Details { .. } => {
                    texts.extend(open.details_texts(&self.palette, row, rect, color, size));
                }
                MenuItem::GameSlider(slider) => {
                    let value = slider.value_text(open.game_value(slider));
                    texts.extend(setting_row(&slider.label, Some(&value), rect, color));
                }
                MenuItem::GameChoice(choice) => {
                    let value = choice.value_text(open.choice_value(choice));
                    texts.extend(setting_row(&choice.label, value, rect, color));
                }
                MenuItem::Setting(setting) => {
                    let value = open
                        .staged
                        .as_ref()
                        .map(|staged| staged.value_text(*setting));
                    texts.extend(setting_row(setting.label(), value.as_deref(), rect, color));
                }
            }
        }
        texts
    }

    /// [`texts`](Self::texts) without the headers' texts of a lists screen, which paint through
    /// [`headers`](Self::headers).
    pub(crate) fn body_texts(&self, size: [f32; 2]) -> Vec<ScreenText> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.body_texts(&self.palette, size),
            _ => self.texts(size),
        }
    }

    /// The headers of the top lists screen on a window `size` points across, the frame's first;
    /// `measure` is the width the shell draws a line of text at. Empty on any other screen.
    pub(crate) fn headers(
        &self,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<HeaderPaint> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.headers(&self.palette, size, measure),
            _ => Vec::new(),
        }
    }

    /// The rectangles of the top screen's rows fully in view on a window `size` points across;
    /// empty with no screen open.
    pub(crate) fn visible_rows(&self, size: [f32; 2]) -> Vec<Rect> {
        let open = match self.screens.last() {
            Some(Layer::Menu(open)) => open,
            Some(Layer::Lists(open)) => return open.visible_rows(size),
            None => return Vec::new(),
        };
        let rows = open.rects(size);
        rows[open.visible(size)].to_vec()
    }

    /// The dots of the changed rows in view of the top menu screen on a window `size` points
    /// across, each in the margin left of its row at the row's height; empty on any other screen.
    pub(crate) fn marks(&self, size: [f32; 2]) -> Vec<Rect> {
        let Some(Layer::Menu(open)) = self.screens.last() else {
            return Vec::new();
        };
        let rects = open.rects(size);
        open.visible(size)
            .filter(|row| open.is_changed(*row))
            .map(|row| {
                let rect = rects[row];
                let y = centre_y(rect);
                Rect {
                    min: [rect.min[0] - MARK_GAP - MARK_SIZE, y - MARK_SIZE / 2.0],
                    max: [rect.min[0] - MARK_GAP, y + MARK_SIZE / 2.0],
                }
            })
            .collect()
    }

    /// The boxes of the grid items in view on the top lists screen on a window `size` points
    /// across; empty on any other screen.
    pub(crate) fn cells(&self, size: [f32; 2]) -> Vec<CellPaint> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.cells(&self.palette, size),
            _ => Vec::new(),
        }
    }

    /// The fill behind the selected item of the top lists screen on a window `size` points
    /// across; `None` on any other screen or with nothing selected in view.
    pub(crate) fn selection_paint(&self, size: [f32; 2]) -> Option<FillPaint> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.selection_paint(size),
            _ => None,
        }
    }

    /// What a framed lists screen paints in place of the panel, in paint order: the frame, then
    /// each list's well, in the palette's colours, on a window `size` points across. `None` on any
    /// other screen and on a lists screen with no frame.
    #[cfg(test)]
    pub(crate) fn backing(&self, size: [f32; 2]) -> Option<Vec<Fill>> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.backing(&self.palette, size),
            _ => None,
        }
    }

    /// What a framed lists screen's grids paint over the wells: gridlines, item fills and
    /// scrollbars, in paint order, on a window `size` points across. `None` where `backing` is.
    #[cfg(test)]
    pub(crate) fn grid_look(&self, size: [f32; 2]) -> Option<Vec<Fill>> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.grid_looks(&self.palette, size),
            _ => None,
        }
    }

    /// The backing then the grids' look, which is everything a framed screen paints under its
    /// selection fill, texts and boxes.
    pub(crate) fn backing_and_look(&self, size: [f32; 2]) -> Option<Vec<Fill>> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.backing_and_looks(&self.palette, size),
            _ => None,
        }
    }

    /// The tooltips of the focused row of the top lists screen on a window `size` points across,
    /// the row's own first; `measure` is the width the shell draws a line of text at. Empty on
    /// any other screen and when the focused row has none; while an action list is open, empty on
    /// a strip and the action panel on a framed screen.
    pub(crate) fn tooltips(
        &self,
        size: [f32; 2],
        measure: &dyn Fn(&str, f32) -> f32,
    ) -> Vec<TooltipPaint> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.tooltips(&self.palette, size, measure),
            _ => Vec::new(),
        }
    }

    /// What each row fully in view of the top menu screen is to a reader, in row order, then
    /// each key bar entry of the top screen as a button.
    pub(crate) fn row_nodes(&self, size: [f32; 2]) -> Vec<RowNode> {
        let bar_nodes = self.bar_boxes(size).map(|(rect, entry)| RowNode {
            rect,
            label: entry_text(entry),
            role: RowRole::Button,
            enabled: !entry.greyed,
        });
        let mut nodes = self.menu_row_nodes(size);
        nodes.extend(bar_nodes);
        nodes
    }

    /// What each row fully in view of the top menu screen is to a reader, in row order.
    fn menu_row_nodes(&self, size: [f32; 2]) -> Vec<RowNode> {
        let Some(Layer::Menu(open)) = self.screens.last() else {
            return Vec::new();
        };
        let rects = open.rects(size);
        open.visible(size)
            .filter_map(|row| {
                let (label, role) = match &open.screen.items[row] {
                    MenuItem::Button { label, .. } => (label.clone(), RowRole::Button),
                    MenuItem::Apply => ("Apply".to_owned(), RowRole::Button),
                    MenuItem::GameSlider(slider) => (
                        slider.label.clone(),
                        RowRole::Slider {
                            value: f64::from(open.game_value(slider)),
                        },
                    ),
                    MenuItem::Setting(setting) => {
                        let staged = open.staged.as_ref()?;
                        let role = match setting.control() {
                            Control::Toggle => RowRole::Checkbox {
                                checked: staged.toggle_value(*setting),
                            },
                            Control::Slider { .. } => RowRole::Slider {
                                value: f64::from(staged.slider_value(*setting)),
                            },
                            Control::Choice => RowRole::Choice {
                                shown: staged.value_text(*setting),
                            },
                        };
                        (setting.label().to_owned(), role)
                    }
                    MenuItem::Control { .. }
                    | MenuItem::Details { .. }
                    | MenuItem::GameChoice(_) => return None,
                };
                Some(RowNode {
                    rect: rects[row],
                    label,
                    role,
                    enabled: !open.is_greyed(row),
                })
            })
            .collect()
    }
}

impl<A: PartialEq> MenuStack<A> {
    /// The fills over the items of the top lists screen that do not fit the action waiting for a
    /// second item, on a window `size` points across; empty on any other screen and while no such
    /// action waits.
    pub(crate) fn greyed_paint(&self, size: [f32; 2]) -> Vec<FillPaint> {
        match self.screens.last() {
            Some(Layer::Lists(open)) => open.greyed_paint(size),
            _ => Vec::new(),
        }
    }
}

pub(super) fn centre_y(rect: Rect) -> f32 {
    (rect.min[1] + rect.max[1]) / 2.0
}

/// A left-anchored row text at `x` and `centre_y` on a window `size` points across.
pub(super) fn left_text(
    text: &str,
    x: f32,
    centre_y: f32,
    color: [u8; 4],
    size: [f32; 2],
) -> ScreenText {
    ScreenText {
        text: text.to_owned(),
        anchor: Anchor::Left,
        offset: [x, centre_y - size[1] / 2.0],
        size: SETTING_SIZE,
        color,
        clip: None,
    }
}

#[cfg(test)]
mod tests {
    use moho_input::bindings::{Modifiers, Trigger};
    use moho_input::key::Key;

    use super::*;
    use crate::menu::fixtures::{
        Act, Bind, COLOR, COLOR_OF_ENTRY, FOCUS, NOTE, R, RECOLOURED, SIZE, bind_button, button,
        control, controls_screen, controls_stack, details, lists_of_acts, main_screen, noted,
        press, rect_centre, scrolled_base, settings_screen, stack_of,
    };
    use crate::menu::{MenuScreen, Slot, layout};
    use crate::settings::{EngineSetting, EngineSettings, GameSlider};

    #[test]
    fn layout_gives_240_wide_rows_one_56_point_pitch_apart_centred_on_the_window() {
        let rows = layout(&main_screen(), SIZE);

        let centres: Vec<[f32; 2]> = rows
            .iter()
            .map(|r| [(r.min[0] + r.max[0]) / 2.0, (r.min[1] + r.max[1]) / 2.0])
            .collect();
        assert_eq!(centres, [[640.0, 304.0], [640.0, 360.0], [640.0, 416.0]]);
        for row in &rows {
            assert_eq!(row.max[0] - row.min[0], 240.0);
            let height = row.max[1] - row.min[1];
            assert!((36.0..=56.0).contains(&height), "row is {height} tall");
        }
    }

    #[test]
    fn layout_centres_an_even_column_and_a_single_row() {
        let two = MenuScreen {
            title: None,
            items: vec![button("A", Act::Play), button("B", Act::Quit)],
            back: None,
            settings: None,
            bar: Vec::new(),
        };

        let pair: Vec<f32> = layout(&two, SIZE)
            .iter()
            .map(|r| (r.min[1] + r.max[1]) / 2.0)
            .collect();
        let single: Vec<f32> = layout(&settings_screen(), [1000.0, 400.0])
            .iter()
            .map(|r| (r.min[1] + r.max[1]) / 2.0)
            .collect();

        assert_eq!(pair, [332.0, 388.0]);
        assert_eq!(single, [200.0]);
    }

    const MAIN_LABELS: [&str; 3] = ["Play", "Settings", "Quit"];

    /// Where a centre-anchored text is centred on a window `size` points across.
    fn text_centre(text: &ScreenText, size: [f32; 2]) -> [f32; 2] {
        assert_eq!(text.anchor, Anchor::Center);
        [
            size[0] / 2.0 + text.offset[0],
            size[1] / 2.0 + text.offset[1],
        ]
    }

    fn focused_labels(texts: &[ScreenText]) -> Vec<&str> {
        texts
            .iter()
            .filter(|t| t.color == FOCUS)
            .map(|t| t.text.as_str())
            .collect()
    }

    #[test]
    fn each_row_text_is_centred_on_its_layout_rect_at_any_window_size() {
        for size in [SIZE, [1000.0, 400.0]] {
            let stack = stack_of(main_screen());

            let texts = stack.texts(size);

            let rects = layout(&main_screen(), size);
            assert_eq!(texts.len(), 3);
            for ((text, rect), label) in texts.iter().zip(&rects).zip(MAIN_LABELS) {
                assert_eq!(text.text, label);
                assert_eq!(text_centre(text, size), rect_centre(rect));
            }
        }
    }

    #[test]
    fn the_focus_colour_is_on_exactly_the_focused_row_and_moves_with_down() {
        let mut stack = stack_of(main_screen());

        let first = stack.texts(SIZE);
        press(&mut stack, Key::ArrowDown);
        let second = stack.texts(SIZE);
        press(&mut stack, Key::ArrowDown);
        let third = stack.texts(SIZE);

        assert_eq!(focused_labels(&first), ["Play"]);
        assert_eq!(focused_labels(&second), ["Settings"]);
        assert_eq!(focused_labels(&third), ["Quit"]);
        assert!(
            second
                .iter()
                .filter(|t| t.color != FOCUS)
                .all(|t| t.color == COLOR)
        );
        assert_eq!(second.iter().filter(|t| t.color != FOCUS).count(), 2);
    }

    #[test]
    fn a_title_is_painted_first_one_pitch_above_the_first_row() {
        let screen = MenuScreen {
            title: Some("Pick".to_owned()),
            items: vec![button("A", Act::Play), button("B", Act::Quit)],
            back: None,
            settings: None,
            bar: Vec::new(),
        };
        let stack = stack_of(screen.clone());

        let texts = stack.texts(SIZE);

        let first_row = rect_centre(&layout(&screen, SIZE)[0]);
        assert_eq!(texts.len(), 3);
        assert_eq!(texts[0].text, "Pick");
        assert_eq!(texts[0].color, COLOR);
        assert_eq!(texts[1].text, "A");
        assert_eq!(
            text_centre(&texts[0], SIZE),
            [first_row[0], first_row[1] - 56.0]
        );
    }

    #[test]
    fn a_screen_without_a_title_paints_only_its_rows() {
        let stack = stack_of(main_screen());

        let texts = stack.texts(SIZE);

        assert_eq!(texts.len(), 3);
        assert_eq!(texts[0].text, "Play");
    }

    #[test]
    fn an_empty_stack_paints_no_text() {
        let stack: MenuStack<Act> = MenuStack::new();

        assert_eq!(stack.texts(SIZE), []);
    }

    #[test]
    fn layout_of_a_screen_with_no_items_has_no_rows() {
        let empty: MenuScreen<Act> = MenuScreen {
            title: None,
            items: Vec::new(),
            back: None,
            settings: None,
            bar: Vec::new(),
        };

        assert_eq!(layout(&empty, SIZE), []);
    }

    fn staged_for_nodes() -> EngineSettings {
        EngineSettings {
            invert_mouse_y: true,
            master_volume: 7.5,
            shadow_quality: 3,
            ..scrolled_base()
        }
    }

    fn mixed_screen() -> MenuScreen<Bind> {
        let field_of_view = GameSlider {
            key: "fov".to_owned(),
            label: "Field of view".to_owned(),
            min: 60,
            max: 120,
            step: 5,
            unit: "deg".to_owned(),
            value: 90,
        };
        MenuScreen {
            settings: Some(staged_for_nodes()),
            ..controls_screen(vec![
                bind_button("Play", Bind::Row(0)),
                MenuItem::Setting(EngineSetting::InvertMouseY),
                MenuItem::Setting(EngineSetting::MasterVolume),
                MenuItem::Setting(EngineSetting::ShadowQuality),
                MenuItem::GameSlider(field_of_view),
                MenuItem::Apply,
                control(1, [R, None]),
                details(1, Slot::Primary, Trigger::Press, Modifiers::NONE),
            ])
        }
    }

    fn node(rect: Rect, label: &str, role: RowRole) -> RowNode {
        RowNode {
            rect,
            label: label.to_owned(),
            role,
            enabled: true,
        }
    }

    #[test]
    fn row_nodes_give_each_visible_row_its_role_label_and_state() {
        let screen = mixed_screen();
        let rects = layout(&screen, SIZE);
        let mut stack = MenuStack::new();
        stack.push(screen);
        let mut flipped = MenuStack::new();
        flipped.push(mixed_screen());
        flipped.click(rect_centre(&rects[1]), SIZE, false);

        let nodes = stack.row_nodes(SIZE);
        let after_click = flipped.row_nodes(SIZE);

        let expected = vec![
            node(rects[0], "Play", RowRole::Button),
            node(
                rects[1],
                "Invert mouse Y",
                RowRole::Checkbox { checked: true },
            ),
            node(rects[2], "Master volume", RowRole::Slider { value: 7.5 }),
            node(
                rects[3],
                "Shadow quality",
                RowRole::Choice {
                    shown: "High".to_owned(),
                },
            ),
            node(rects[4], "Field of view", RowRole::Slider { value: 90.0 }),
            RowNode {
                enabled: false,
                ..node(rects[5], "Apply", RowRole::Button)
            },
        ];
        assert_eq!(nodes, expected, "Control and Details rows give none");
        assert_eq!(
            after_click[1].role,
            RowRole::Checkbox { checked: false },
            "the checkbox follows the staged value"
        );
    }

    #[test]
    fn row_nodes_cover_only_the_rows_in_view_and_none_without_a_menu_screen() {
        let mut items: Vec<MenuItem<Act>> = EngineSetting::ALL
            .into_iter()
            .map(MenuItem::Setting)
            .collect();
        items.push(MenuItem::Apply);
        items.push(button("Back", Act::Back));
        let mut stack = stack_of(MenuScreen {
            title: None,
            items,
            back: Some(Act::Back),
            settings: Some(scrolled_base()),
            bar: Vec::new(),
        });
        let labels = |stack: &MenuStack<Act>| -> Vec<String> {
            stack
                .row_nodes(SIZE)
                .into_iter()
                .map(|node| node.label)
                .collect()
        };

        let top = labels(&stack);
        press(&mut stack, Key::ArrowUp);
        let end = labels(&stack);
        let closed = MenuStack::<Act>::new().row_nodes(SIZE);

        let all: Vec<String> = EngineSetting::ALL
            .iter()
            .map(|setting| setting.label().to_owned())
            .collect();
        let expected_top: Vec<String> = all[..10].to_vec();
        let mut expected_end: Vec<String> = all[5..].to_vec();
        expected_end.extend(["Apply".to_owned(), "Back".to_owned()]);
        assert_eq!(top, expected_top, "ten of the fifteen rows fit");
        assert_eq!(end, expected_end, "scrolled to the end");
        assert_eq!(closed, []);
    }

    #[test]
    fn setting_the_text_role_recolours_menu_rows_and_list_rows() {
        let mut menu = stack_of(MenuScreen {
            title: Some("Main".to_owned()),
            ..main_screen()
        });
        let mut lists = MenuStack::new();
        lists.push_lists(lists_of_acts([2, 1]));
        menu.palette_mut().set(PaintRole::Text, RECOLOURED);
        lists.palette_mut().set(PaintRole::Text, RECOLOURED);

        let menu_texts = menu.texts(SIZE);
        let list_texts = lists.texts(SIZE);

        let recoloured = |texts: &[ScreenText], color: [u8; 4]| -> Vec<String> {
            texts
                .iter()
                .filter(|text| text.color == color)
                .map(|text| text.text.clone())
                .collect()
        };
        assert_eq!(
            recoloured(&menu_texts, RECOLOURED),
            ["Main", "Settings", "Quit"]
        );
        assert_eq!(
            recoloured(&menu_texts, FOCUS),
            ["Play"],
            "the focus colour stays"
        );
        assert_eq!(
            recoloured(&list_texts, RECOLOURED),
            ["Carried", "Carried 1", "1", "Container", "Container 0", "1"]
        );
        assert_eq!(
            recoloured(&list_texts, FOCUS),
            ["Carried 0", "1"],
            "the focus colour stays"
        );
    }

    #[test]
    fn setting_the_focused_and_warning_roles_recolours_the_focused_row_and_the_note() {
        let mut stack = controls_stack(vec![control(0, [R, None]), noted(1, NOTE)]);
        stack.palette_mut().set(PaintRole::TextFocused, RECOLOURED);
        stack
            .palette_mut()
            .set(PaintRole::TextWarning, [200, 10, 10, 255]);

        let texts = stack.texts(SIZE);

        let focused: Vec<&str> = texts
            .iter()
            .filter(|text| text.color == RECOLOURED)
            .map(|text| text.text.as_str())
            .collect();
        assert!(
            focused.iter().any(|text| text.starts_with("Action 00")),
            "the focused row follows the TextFocused role: {focused:?}"
        );
        assert!(
            texts
                .iter()
                .any(|text| text.text == NOTE && text.color == [200, 10, 10, 255]),
            "the note follows the TextWarning role: {texts:?}"
        );
        assert!(
            texts.iter().all(|text| text.color != FOCUS),
            "no text keeps the old focus colour"
        );
    }

    #[test]
    fn resetting_a_role_returns_menu_rows_to_the_flat_colour() {
        let mut stack = stack_of(main_screen());
        stack.palette_mut().set(PaintRole::Text, RECOLOURED);
        let recoloured = stack.texts(SIZE);

        stack.palette_mut().reset(PaintRole::Text);
        let reset = stack.texts(SIZE);

        assert_eq!(recoloured[1].color, RECOLOURED);
        assert_eq!(reset[1].color, COLOR_OF_ENTRY);
        assert_eq!(reset[0].color, FOCUS);
    }

    #[test]
    fn the_palette_survives_push_pop_and_clear() {
        let mut stack = stack_of(main_screen());
        stack.palette_mut().set(PaintRole::Text, RECOLOURED);

        stack.push(settings_screen());
        stack.pop();
        let after_pop = stack.palette().color(PaintRole::Text);
        stack.clear();
        stack.push(main_screen());
        let after_clear = stack.palette().color(PaintRole::Text);

        assert_eq!(after_pop, RECOLOURED);
        assert_eq!(after_clear, RECOLOURED);
        assert_eq!(
            stack.palette().color(PaintRole::TextFocused),
            FOCUS,
            "a role nobody set keeps its default"
        );
    }
}
