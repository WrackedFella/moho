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
use crate::menu::MenuStack;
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
