//! What a framed grid looks like and how it scrolls: gridlines in every cell, a fill behind each
//! item, the empty rows the game asks for, a scrollbar, and the wheel turning the list under the
//! pointer.
//!
//! Each look has a colour of its own here, so the backing's rectangles are told apart by colour.

use moho_input::key::Key;

use super::fixtures::{
    CELL, SIZE, TOP, cell_labels, cell_of, drag, gcell, grid_list, lists_of, on_grid, placements,
    pos, press, presses, rect, stack_of,
};
use super::{Frame, ItemList, ItemLists, ListId, ListLayout, ListRow, Place, Rect};
use crate::menu::{MenuItem, MenuScreen, MenuStack};
use crate::paint_role::PaintRole;

const EPSILON: f32 = 0.01;
const WELL_PADDING: f32 = 18.0;
const LINE: [u8; 4] = [1, 0, 0, 255];
const FILL: [u8; 4] = [2, 0, 0, 255];
const TRACK: [u8; 4] = [3, 0, 0, 255];
const THUMB: [u8; 4] = [4, 0, 0, 255];

/// A grid `width` cells wide with `empty_rows` empty rows after its last item.
fn grid_of(id: u32, width: u16, empty_rows: u16, rows: Vec<ListRow<u32>>) -> ItemList<u32> {
    ItemList {
        layout: ListLayout::Grid { width, empty_rows },
        ..grid_list(id, "", width, rows)
    }
}

/// A framed screen whose looks each have their own colour.
fn framed(lists: Vec<ItemList<u32>>) -> MenuStack<u32> {
    let mut stack = MenuStack::new();
    stack.push_lists(ItemLists {
        frame: Some(Frame::default()),
        ..lists_of(lists)
    });
    for (role, color) in [
        (PaintRole::GridLine, LINE),
        (PaintRole::CellFill, FILL),
        (PaintRole::ScrollTrack, TRACK),
        (PaintRole::ScrollThumb, THUMB),
    ] {
        stack.palette_mut().set(role, color);
    }
    stack
}

/// The backing's rectangles of `color`, with their place in the paint order.
fn painted(stack: &MenuStack<u32>, color: [u8; 4]) -> Vec<(usize, Rect)> {
    stack
        .grid_look(SIZE)
        .expect("a framed screen paints its grids' look")
        .into_iter()
        .enumerate()
        .filter(|(_, fill)| fill.color == color)
        .map(|(at, fill)| (at, fill.rect))
        .collect()
}

fn rects_of(stack: &MenuStack<u32>, color: [u8; 4]) -> Vec<Rect> {
    painted(stack, color).into_iter().map(|(_, r)| r).collect()
}

/// The body of one framed list: where its cells are, as the frame lays them out.
struct Body {
    rect: Rect,
    pitch: f32,
    /// The whole rows that fit.
    fit: usize,
}

impl Body {
    fn left(&self) -> f32 {
        self.rect.min[0]
    }

    fn top(&self) -> f32 {
        self.rect.min[1]
    }

    fn centre(&self) -> [f32; 2] {
        [
            (self.rect.min[0] + self.rect.max[0]) / 2.0,
            (self.rect.min[1] + self.rect.max[1]) / 2.0,
        ]
    }

    /// The middle of the cell at `column` and `row` counted from the top of the view.
    fn over(&self, column: usize, row: usize) -> [f32; 2] {
        [
            self.left() + (column as f32 + 0.5) * self.pitch,
            self.top() + (row as f32 + 0.5) * self.pitch,
        ]
    }
}

/// The body of list `list`, unscrolled; `probe` labels a one-cell item of the screen in view, which
/// gives the cell size.
fn body_of(stack: &MenuStack<u32>, list: usize, probe: &str) -> Body {
    let well = stack.backing(SIZE).expect("a framed screen paints wells")[1 + list].rect;
    let body = rect(
        [well.min[0] + WELL_PADDING, well.min[1] + WELL_PADDING],
        [well.max[0] - WELL_PADDING, well.max[1] - WELL_PADDING],
    );
    let probe = cell_of(stack, probe).rect;
    let pitch = probe.max[0] - probe.min[0];
    let fit = ((body.max[1] - body.min[1]) / pitch).floor().max(1.0) as usize;
    Body {
        rect: body,
        pitch,
        fit,
    }
}

/// How many rows fit a framed well of one 8-wide grid.
fn rows_that_fit() -> usize {
    let stack = framed(vec![grid_of(
        1,
        8,
        1,
        vec![on_grid("Probe", 1, gcell(0, 0, 1, 1))],
    )]);
    body_of(&stack, 0, "Probe").fit
}

fn overlaps(a: Rect, b: Rect) -> bool {
    (0..2).all(|axis| a.min[axis] < b.max[axis] && b.min[axis] < a.max[axis])
}

fn same(a: Rect, b: Rect) -> bool {
    (0..2).all(|axis| {
        (a.min[axis] - b.min[axis]).abs() < EPSILON && (a.max[axis] - b.max[axis]).abs() < EPSILON
    })
}

/// Asserts `lines` hold a 1-point line on every edge of a `columns` by `rows` block of cells at the
/// top left of `body`, each running the block's whole way, and none strays out of the body.
fn assert_a_line_on_every_edge(lines: &[Rect], body: &Body, columns: usize, rows: usize) {
    let (width, height) = (columns as f32 * body.pitch, rows as f32 * body.pitch);
    let thin = |line: &Rect, axis: usize| (line.max[axis] - line.min[axis] - 1.0).abs() < EPSILON;
    for column in 0..=columns {
        let x = body.left() + column as f32 * body.pitch;
        assert!(
            lines.iter().any(|line| thin(line, 0)
                && line.min[0] - EPSILON <= x
                && x <= line.max[0] + EPSILON
                && line.min[1] <= body.top() + EPSILON
                && line.max[1] >= body.top() + height - EPSILON),
            "no vertical line on column edge {column} (x {x}) among {lines:?}"
        );
    }
    for row in 0..=rows {
        let y = body.top() + row as f32 * body.pitch;
        assert!(
            lines.iter().any(|line| thin(line, 1)
                && line.min[1] - EPSILON <= y
                && y <= line.max[1] + EPSILON
                && line.min[0] <= body.left() + EPSILON
                && line.max[0] >= body.left() + width - EPSILON),
            "no horizontal line on row edge {row} (y {y}) among {lines:?}"
        );
    }
    for line in lines {
        assert!(
            line.min[0] >= body.rect.min[0] - 1.0
                && line.max[0] <= body.rect.max[0] + 1.0
                && line.min[1] >= body.rect.min[1] - 1.0
                && line.max[1] <= body.rect.max[1] + 1.0,
            "{line:?} is outside the body {:?}",
            body.rect
        );
    }
}

/// A grid of `a` and a grid of `b` each of 4 columns, 21 one-cell items down column 0, named
/// `<prefix><row>`.
fn two_tall_grids() -> MenuStack<u32> {
    let column = |prefix: &str, first: u32| -> Vec<ListRow<u32>> {
        (0..21u16)
            .map(|at| {
                on_grid(
                    &format!("{prefix}{at}"),
                    first + u32::from(at),
                    gcell(0, at, 1, 1),
                )
            })
            .collect()
    };
    framed(vec![
        grid_of(1, 4, 1, column("a", 100)),
        grid_of(2, 4, 1, column("b", 200)),
    ])
}

/// The second grid of [`two_tall_grids`] turned by 3 rows and the first not: whether `a0` and `b0`
/// show, and where `b3` is.
fn assert_only_the_second_grid_turned(stack: &MenuStack<u32>) {
    let labels = cell_labels(stack);
    let first = body_of(stack, 0, "a0");

    assert!(
        labels.contains(&"a0".to_owned()),
        "the first grid stays: {labels:?}"
    );
    assert!(
        !labels.contains(&"b0".to_owned()),
        "the second grid moved on from its first row: {labels:?}"
    );
    assert_eq!(
        cell_of(stack, "a0").rect.min[1],
        first.top(),
        "the first grid is where it was"
    );
    assert_eq!(
        cell_of(stack, "b3").rect.min[1],
        first.top(),
        "the second grid's fourth row is at its top"
    );
}

#[test]
fn a_framed_grid_draws_a_line_at_every_cell_edge_in_view() {
    let stack = framed(vec![grid_of(
        1,
        8,
        1,
        vec![on_grid("Rifle", 1, gcell(0, 0, 1, 1))],
    )]);
    let body = body_of(&stack, 0, "Rifle");

    let lines = rects_of(&stack, LINE);

    assert_a_line_on_every_edge(&lines, &body, 8, body.fit);
}

#[test]
fn an_items_fill_covers_the_lines_inside_its_box() {
    let stack = framed(vec![grid_of(
        1,
        8,
        1,
        vec![
            on_grid("Probe", 1, gcell(6, 0, 1, 1)),
            on_grid("Stone", 2, gcell(1, 1, 2, 2)),
        ],
    )]);
    let stone = cell_of(&stack, "Stone").rect;
    let inside = rect(
        [stone.min[0] + 2.0, stone.min[1] + 2.0],
        [stone.max[0] - 2.0, stone.max[1] - 2.0],
    );

    let lines = painted(&stack, LINE);
    let fills = painted(&stack, FILL);

    let crossing: Vec<usize> = lines
        .iter()
        .filter(|(_, line)| overlaps(*line, inside))
        .map(|(at, _)| *at)
        .collect();
    let covering: Vec<usize> = fills
        .iter()
        .filter(|(_, fill)| same(*fill, stone))
        .map(|(at, _)| *at)
        .collect();
    assert!(
        crossing.len() >= 2,
        "lines run across the item's cells: {lines:?}"
    );
    assert_eq!(covering.len(), 1, "one fill is the item's box: {fills:?}");
    assert!(
        crossing.iter().all(|line| *line < covering[0]),
        "the fill is painted after every line inside its box"
    );
}

#[test]
fn ten_empty_rows_after_row_14_end_the_scroll_at_row_24() {
    let mut stack = framed(vec![
        grid_of(
            1,
            8,
            10,
            vec![
                on_grid("Probe", 1, gcell(0, 0, 1, 1)),
                on_grid("Last", 2, gcell(0, 13, 1, 1)),
            ],
        ),
        grid_of(2, 2, 1, vec![on_grid("Bandage", 7, gcell(0, 0, 1, 1))]),
    ]);
    let body = body_of(&stack, 0, "Probe");
    let source = cell_of(&stack, "Bandage").rect;
    let from = [
        (source.min[0] + source.max[0]) / 2.0,
        (source.min[1] + source.max[1]) / 2.0,
    ];

    stack.scroll(1000.0, body.centre(), SIZE);
    drag(&mut stack, from, body.over(3, body.fit - 1));

    assert_eq!(
        placements(&mut stack),
        [(7, ListId(2), ListId(1), Some(Place::Cell(pos(3, 23))))],
        "the last row in view after the longest scroll is row 24"
    );
}

#[test]
fn a_drop_on_an_empty_row_names_that_cell() {
    let mut stack = framed(vec![
        grid_of(
            1,
            8,
            1,
            vec![
                on_grid("Probe", 1, gcell(0, 0, 1, 1)),
                on_grid("Stone", 2, gcell(1, 1, 1, 1)),
            ],
        ),
        grid_of(2, 2, 1, vec![on_grid("Bandage", 7, gcell(0, 0, 1, 1))]),
    ]);
    let body = body_of(&stack, 0, "Probe");
    let source = cell_of(&stack, "Bandage").rect;
    let from = [
        (source.min[0] + source.max[0]) / 2.0,
        (source.min[1] + source.max[1]) / 2.0,
    ];

    drag(&mut stack, from, body.over(3, 5));

    assert_eq!(
        placements(&mut stack),
        [(7, ListId(2), ListId(1), Some(Place::Cell(pos(3, 5))))],
        "row 5 is two rows past the last item and the spare row"
    );
}

#[test]
fn a_grid_twice_its_well_scrolled_to_the_end_has_a_half_thumb_at_the_foot() {
    let fit = rows_that_fit();
    let last_row = u16::try_from(2 * fit - 1).expect("a few rows");
    let mut stack = framed(vec![grid_of(
        1,
        8,
        0,
        vec![
            on_grid("Probe", 1, gcell(0, 0, 1, 1)),
            on_grid("Last", 2, gcell(0, last_row, 1, 1)),
        ],
    )]);
    let body = body_of(&stack, 0, "Probe");

    let tracks = rects_of(&stack, TRACK);
    let at_the_start = rects_of(&stack, THUMB);
    stack.scroll(1000.0, body.centre(), SIZE);
    let at_the_end = rects_of(&stack, THUMB);

    assert_eq!(tracks.len(), 1, "one track: {tracks:?}");
    let track = tracks[0];
    let right = body.rect.max[0];
    assert!(
        (track.min[0] - (right + 6.0)).abs() < EPSILON
            && (track.max[0] - (right + 11.0)).abs() < EPSILON,
        "a 5-point track 6 points right of the grid: {track:?}"
    );
    assert!(
        (track.min[1] - body.rect.min[1]).abs() < EPSILON
            && (track.max[1] - body.rect.max[1]).abs() < EPSILON,
        "as tall as the grid's band: {track:?}"
    );
    assert_eq!((at_the_start.len(), at_the_end.len()), (1, 1));
    let (start, end) = (at_the_start[0], at_the_end[0]);
    let half = (track.max[1] - track.min[1]) / 2.0;
    assert!(
        (start.min[1] - track.min[1]).abs() < EPSILON,
        "unscrolled, the thumb is at the head: {start:?}"
    );
    assert!(
        (end.max[1] - end.min[1] - half).abs() < EPSILON,
        "the thumb is half the track: {end:?} on {track:?}"
    );
    assert!(
        (end.max[1] - track.max[1]).abs() < EPSILON,
        "and at its foot: {end:?} on {track:?}"
    );
    assert!(
        (end.min[0] - track.min[0]).abs() < EPSILON && (end.max[0] - track.max[0]).abs() < EPSILON,
        "the thumb is as wide as the track"
    );
}

#[test]
fn a_grid_that_fits_its_well_has_no_scrollbar() {
    let stack = framed(vec![grid_of(
        1,
        8,
        1,
        vec![
            on_grid("Probe", 1, gcell(0, 0, 1, 1)),
            on_grid("Stone", 2, gcell(1, 2, 1, 1)),
        ],
    )]);

    let lines = rects_of(&stack, LINE);
    let tracks = rects_of(&stack, TRACK);
    let thumbs = rects_of(&stack, THUMB);

    assert!(!lines.is_empty(), "the grid has its look: {lines:?}");
    assert_eq!(tracks, [], "no track");
    assert_eq!(thumbs, [], "no thumb");
}

#[test]
fn the_wheel_over_the_second_grid_scrolls_it_and_not_the_first() {
    let mut stack = two_tall_grids();
    let second = body_of(&stack, 1, "b0");

    stack.scroll(3.0, second.centre(), SIZE);

    assert_only_the_second_grid_turned(&stack);
}

#[test]
fn the_wheel_off_every_list_scrolls_the_focused_one() {
    let mut stack = two_tall_grids();
    let second = body_of(&stack, 1, "b0");
    stack.hover(second.over(0, 0), SIZE);

    stack.scroll(3.0, [5.0, 5.0], SIZE);

    assert_only_the_second_grid_turned(&stack);
}

#[test]
fn the_place_marker_steps_to_the_last_empty_row_and_stops() {
    let mut stack = framed(vec![grid_of(
        1,
        8,
        3,
        vec![
            on_grid("A", 1, gcell(0, 0, 1, 1)),
            on_grid("B", 2, gcell(0, 10, 1, 1)),
        ],
    )]);
    let _ = stack.cells(SIZE);

    press(&mut stack, Key::Enter);
    presses(&mut stack, Key::ArrowDown, 30);
    press(&mut stack, Key::Enter);

    assert_eq!(
        placements(&mut stack),
        [(1, ListId(1), ListId(1), Some(Place::Cell(pos(0, 13))))],
        "B ends on row 11 and three empty rows follow: the marker stops on row 13"
    );
}

#[test]
fn an_empty_framed_grid_fills_its_well_with_cells() {
    let mut stack = framed(vec![
        grid_of(1, 8, 1, vec![]),
        grid_of(2, 2, 1, vec![on_grid("Bandage", 7, gcell(0, 0, 1, 1))]),
    ]);
    let body = body_of(&stack, 0, "Bandage");
    let source = cell_of(&stack, "Bandage").rect;
    let from = [
        (source.min[0] + source.max[0]) / 2.0,
        (source.min[1] + source.max[1]) / 2.0,
    ];

    let in_the_first_well: Vec<Rect> = rects_of(&stack, LINE)
        .into_iter()
        .filter(|line| line.max[0] <= body.rect.max[0] + 1.0)
        .collect();
    drag(&mut stack, from, body.over(3, body.fit - 1));

    assert_a_line_on_every_edge(&in_the_first_well, &body, 8, body.fit);
    let row = u16::try_from(body.fit - 1).expect("a few rows");
    assert_eq!(
        placements(&mut stack),
        [(7, ListId(2), ListId(1), Some(Place::Cell(pos(3, row))))],
        "the last row that fits takes a drop"
    );
}

#[test]
fn a_strip_grid_draws_no_lines_fills_or_scrollbar() {
    let stack = stack_of(vec![grid_of(
        1,
        8,
        3,
        vec![on_grid("A", 1, gcell(0, 0, 1, 1))],
    )]);

    let backing = stack.backing(SIZE);
    let bands = stack.visible_rows(SIZE);

    assert!(backing.is_none(), "a strip paints no backing: {backing:?}");
    assert_eq!(
        bands[1],
        rect([448.0, TOP], [832.0, TOP + 4.0 * CELL]),
        "the item's row and three empty ones, as on a frame"
    );
}

#[test]
fn a_strip_grid_has_no_look_and_no_combined_backing() {
    let stack = stack_of(vec![grid_of(
        1,
        8,
        3,
        vec![on_grid("A", 1, gcell(0, 0, 1, 1))],
    )]);

    assert!(stack.grid_look(SIZE).is_none(), "no look on a strip");
    assert!(
        stack.backing_and_look(SIZE).is_none(),
        "nothing to paint under a strip"
    );
}

#[test]
fn the_backing_and_look_is_the_frame_then_the_wells_then_lines_fills_track_and_thumb() {
    let fit = rows_that_fit();
    let last_row = u16::try_from(2 * fit - 1).expect("a few rows");
    let stack = framed(vec![grid_of(
        1,
        8,
        0,
        vec![
            on_grid("Probe", 1, gcell(0, 0, 1, 1)),
            on_grid("Last", 2, gcell(0, last_row, 1, 1)),
        ],
    )]);

    let backing = stack.backing(SIZE).expect("a framed screen");
    let look = stack.grid_look(SIZE).expect("a framed screen");
    let all = stack.backing_and_look(SIZE).expect("a framed screen");

    assert_eq!(backing.len(), 2, "the frame and one well");
    assert_eq!(all.len(), backing.len() + look.len());
    assert_eq!(all[..backing.len()], backing[..], "the backing comes first");
    assert_eq!(all[backing.len()..], look[..], "the look follows");
    let first = |color: [u8; 4]| all.iter().position(|fill| fill.color == color);
    let last = |color: [u8; 4]| all.iter().rposition(|fill| fill.color == color);
    let (line, fill, track, thumb) = (first(LINE), first(FILL), first(TRACK), first(THUMB));
    assert!(
        [line, fill, track, thumb].iter().all(Option::is_some),
        "every role is painted: {all:?}"
    );
    assert!(backing.len() <= line.unwrap(), "lines come after the wells");
    assert!(last(LINE) < fill, "every line is under the fills");
    assert!(last(FILL) < track, "the fills are under the track");
    assert!(track < thumb, "the thumb is on the track");
}

#[test]
fn a_framed_grid_with_no_empty_rows_ending_on_the_last_row_in_view_has_no_scroll_or_bar() {
    let fit = rows_that_fit();
    let last_row = u16::try_from(fit - 1).expect("a few rows");
    let mut stack = framed(vec![grid_of(
        1,
        8,
        0,
        vec![
            on_grid("Probe", 1, gcell(0, 0, 1, 1)),
            on_grid("Last", 2, gcell(0, last_row, 1, 1)),
        ],
    )]);
    let body = body_of(&stack, 0, "Probe");
    let before = cell_of(&stack, "Last").rect;

    stack.scroll(1000.0, body.centre(), SIZE);
    let after = cell_of(&stack, "Last").rect;

    assert_eq!(before, after, "nothing to scroll to");
    assert!(
        (before.min[1] - (body.top() + f32::from(last_row) * body.pitch)).abs() < EPSILON,
        "the item is on the last row in view"
    );
    assert_eq!(rects_of(&stack, TRACK), [], "no track");
    assert_eq!(rects_of(&stack, THUMB), [], "no thumb");
}

#[test]
fn a_strip_grid_with_no_empty_rows_and_no_items_is_one_cell_tall_and_survives_input() {
    let mut stack = stack_of(vec![grid_of(1, 8, 0, vec![])]);
    let band = rect([448.0, TOP], [832.0, TOP + CELL]);

    for key in [
        Key::ArrowDown,
        Key::ArrowUp,
        Key::ArrowLeft,
        Key::ArrowRight,
        Key::Enter,
        Key::ArrowDown,
        Key::Escape,
    ] {
        press(&mut stack, key);
    }
    stack.scroll(3.0, [640.0, 100.0], SIZE);
    stack.scroll(-3.0, [0.0, 0.0], SIZE);
    let bands = stack.visible_rows(SIZE);

    assert_eq!(bands[1], band, "one cell tall, never none");
}

#[test]
fn items_straddling_the_top_and_bottom_of_the_band_are_filled_only_inside_it() {
    let mut stack = framed(vec![grid_of(
        1,
        8,
        1,
        vec![
            on_grid("Probe", 1, gcell(0, 4, 1, 1)),
            on_grid("Top", 2, gcell(1, 0, 1, 3)),
            on_grid("Bottom", 3, gcell(2, 6, 1, 6)),
            on_grid("Far", 4, gcell(0, 19, 1, 1)),
        ],
    )]);
    let body = body_of(&stack, 0, "Probe");

    stack.scroll(1.0, body.centre(), SIZE);
    let fills = rects_of(&stack, FILL);
    let lines = rects_of(&stack, LINE);

    let top_item = cell_of(&stack, "Top").rect;
    assert!(
        top_item.min[1] < body.top(),
        "the item starts above the band"
    );
    for shown in fills.iter().chain(&lines) {
        assert!(
            shown.min[1] >= body.top() - EPSILON
                && shown.max[1] <= body.rect.max[1] + EPSILON
                && shown.min[0] >= body.left() - EPSILON
                && shown.max[0] <= body.rect.max[0] + EPSILON,
            "{shown:?} leaves the body {:?}",
            body.rect
        );
    }
    assert!(
        fills
            .iter()
            .any(|fill| (fill.min[1] - body.top()).abs() < EPSILON
                && (fill.max[1] - top_item.max[1]).abs() < EPSILON),
        "the top item's fill is cut at the band's top: {fills:?}"
    );
    assert!(
        fills
            .iter()
            .any(|fill| (fill.max[1] - body.rect.max[1]).abs() < EPSILON),
        "the bottom item's fill is cut at the body's foot: {fills:?}"
    );
}

#[test]
fn a_window_with_no_room_for_a_row_paints_no_look_and_survives_every_input() {
    for size in [[1280.0, 50.0], [1280.0, 0.0], [100.0, 0.0], [0.0, 0.0]] {
        let mut stack = framed(vec![grid_of(
            1,
            8,
            1,
            (0..30u16)
                .map(|at| on_grid("Item", u32::from(at), gcell(0, at, 1, 1)))
                .collect(),
        )]);
        let middle = [size[0] / 2.0, size[1] / 2.0];

        stack.scroll(3.0, middle, size);
        stack.hover(middle, size);
        for key in [Key::ArrowDown, Key::Enter, Key::ArrowDown, Key::Enter] {
            press(&mut stack, key);
        }
        stack.scroll(-1000.0, [0.0, 0.0], size);
        stack.scroll(1000.0, [0.0, 0.0], size);
        let look = stack.grid_look(size).expect("a framed screen");

        assert_eq!(
            look.len(),
            0,
            "no lines, fills, track or thumb at {size:?}: {look:?}"
        );
    }
}

/// Two side by side tall grids with the second focused, then the wheel at the point `at` picks
/// from the two wells.
fn second_focused_then_wheel_at(at: impl Fn(&[Rect]) -> [f32; 2]) -> MenuStack<u32> {
    let mut stack = two_tall_grids();
    let second = body_of(&stack, 1, "b0");
    stack.hover(second.over(0, 0), SIZE);
    let wells: Vec<Rect> = stack
        .backing(SIZE)
        .expect("a framed screen")
        .iter()
        .skip(1)
        .map(|fill| fill.rect)
        .collect();

    stack.scroll(3.0, at(&wells), SIZE);

    stack
}

#[test]
fn the_wheel_on_a_wells_border_or_in_the_gap_between_wells_scrolls_the_focused_list() {
    let middle = |well: Rect| (well.min[1] + well.max[1]) / 2.0;
    let stacks = [
        second_focused_then_wheel_at(|wells| [wells[0].max[0], middle(wells[0])]),
        second_focused_then_wheel_at(|wells| {
            [(wells[0].max[0] + wells[1].min[0]) / 2.0, middle(wells[0])]
        }),
        second_focused_then_wheel_at(|wells| [wells[1].min[0], middle(wells[1])]),
    ];

    for stack in &stacks {
        assert_only_the_second_grid_turned(stack);
    }
}

#[test]
fn the_wheel_over_a_menu_screen_ignores_the_pointer() {
    let scrolled = |point: [f32; 2]| {
        let mut stack = MenuStack::new();
        stack.push(MenuScreen {
            items: (0..40u32)
                .map(|at| MenuItem::Button {
                    label: format!("Item {at}"),
                    action: at,
                    greyed: false,
                })
                .collect(),
            ..MenuScreen::default()
        });
        stack.scroll(5.0, point, SIZE);
        (stack.visible_rows(SIZE), stack.texts(SIZE))
    };

    let (here, here_texts) = scrolled([5.0, 5.0]);
    let (there, there_texts) = scrolled([640.0, 360.0]);

    assert_eq!(here, there, "the same rows either way");
    assert_eq!(here_texts, there_texts, "and the same texts");
    assert!(
        here_texts.iter().all(|text| text.text != "Item 0"),
        "the menu did scroll: {here_texts:?}"
    );
}

#[test]
fn the_wheel_stays_clamped_and_the_thumb_on_its_track_at_both_ends() {
    let fit = rows_that_fit();
    let last_row = u16::try_from(2 * fit - 1).expect("a few rows");
    let mut stack = framed(vec![grid_of(
        1,
        8,
        0,
        vec![
            on_grid("Probe", 1, gcell(0, 0, 1, 1)),
            on_grid("Last", 2, gcell(0, last_row, 1, 1)),
        ],
    )]);
    let body = body_of(&stack, 0, "Probe");
    let track = rects_of(&stack, TRACK)[0];

    stack.scroll(-5.0, body.centre(), SIZE);
    let top = rects_of(&stack, THUMB)[0];
    for _ in 0..fit + 5 {
        stack.scroll(1.0, body.centre(), SIZE);
    }
    let foot = rects_of(&stack, THUMB)[0];
    let last = cell_of(&stack, "Last").rect;

    assert!(
        (top.min[1] - track.min[1]).abs() < EPSILON,
        "scrolling up at the top leaves the thumb at the head: {top:?}"
    );
    assert!(
        (foot.max[1] - track.max[1]).abs() < EPSILON && foot.min[1] >= track.min[1],
        "the thumb ends at the track's foot: {foot:?} on {track:?}"
    );
    assert!(
        (last.min[1] - (body.top() + (fit - 1) as f32 * body.pitch)).abs() < EPSILON,
        "the last row is the grid's last, not past it: {last:?}"
    );
}

#[test]
fn three_empty_rows_after_a_short_grid_still_fill_the_well_and_a_drop_on_its_last_row_names_it() {
    let fit = rows_that_fit();
    let mut stack = framed(vec![
        grid_of(
            1,
            8,
            3,
            vec![
                on_grid("Probe", 1, gcell(0, 0, 1, 1)),
                on_grid("Second", 2, gcell(0, 1, 1, 1)),
            ],
        ),
        grid_of(2, 2, 1, vec![on_grid("Bandage", 7, gcell(0, 0, 1, 1))]),
    ]);
    let body = body_of(&stack, 0, "Probe");
    let source = cell_of(&stack, "Bandage").rect;
    let from = [
        (source.min[0] + source.max[0]) / 2.0,
        (source.min[1] + source.max[1]) / 2.0,
    ];

    drag(&mut stack, from, body.over(3, fit - 1));

    let row = u16::try_from(fit - 1).expect("a few rows");
    assert!(fit > 5, "the well holds more than the five rows asked for");
    assert_eq!(
        placements(&mut stack),
        [(7, ListId(2), ListId(1), Some(Place::Cell(pos(3, row))))]
    );
    assert_eq!(rects_of(&stack, TRACK), [], "the well is just filled");
}
