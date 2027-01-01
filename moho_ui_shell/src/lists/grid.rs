//! The geometry of grid lists: pure functions over plain numbers, no egui. Sizes are in points
//! unless a name says cells.

use super::{BAND, GridCell, GridPos, LIST_GAP, LIST_WIDTH, Rect};

/// Space between a framed screen's frame and the window's edge, in points.
const WINDOW_MARGIN: f32 = 16.0;
/// Space between a frame's edge and its wells, in points.
const FRAME_PADDING: f32 = 24.0;
/// Space between two wells, in points.
const WELL_GAP: f32 = 24.0;
/// Space between a well's edge and its list, in points.
pub(crate) const WELL_PADDING: f32 = 18.0;
/// The height of a well's title line, in points.
pub(crate) const TITLE_LINE: f32 = 28.0;
/// The title line of a well or card header: the foot of its `band`, as high as `TITLE_LINE`.
pub(crate) fn title_line(band: Rect) -> Rect {
    super::rect_of(
        [band.min[0], band.max[1] - TITLE_LINE],
        [band.max[0], band.max[1]],
    )
}
/// The height of the frame's header line, in points.
pub(crate) const FRAME_LINE: f32 = 62.0;
/// Space between a frame's edge and its wells, in points; the header's width inset too.
pub(crate) const FRAME_INSET: f32 = FRAME_PADDING;
/// Space between a well's title line and its body, in points.
pub(crate) const TITLE_SPACE: f32 = 8.0;

/// The smallest cell size, in points; below it a screen runs off both sides.
pub(crate) const MIN_PITCH: f32 = 36.0;
/// The largest cell size, in points.
pub(crate) const MAX_PITCH: f32 = 48.0;

/// An arrow key's way across a grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// The cell size of every grid on a screen: the width left over by `rows_lists` rows lists and
/// `gaps` gaps, shared by `grid_columns` columns in all, floored to whole points and kept within
/// [`MIN_PITCH`] and [`MAX_PITCH`]. A screen with no grid columns gets [`MAX_PITCH`].
pub(crate) fn pitch(window_width: f32, rows_lists: usize, gaps: usize, grid_columns: u32) -> f32 {
    if grid_columns == 0 {
        return MAX_PITCH;
    }
    let left_over = window_width - LIST_WIDTH * rows_lists as f32 - LIST_GAP * gaps as f32;
    (left_over / grid_columns as f32)
        .floor()
        .clamp(MIN_PITCH, MAX_PITCH)
}

/// The cell size of every grid on a framed screen: the largest whole-point size, at most
/// `max_cell`, at which the frame fits a window `window_width` points across with its margins,
/// given `rows_lists` rows lists, `lists` lists in all and `grid_columns` columns of grids and
/// panels; never under [`MIN_PITCH`].
#[cfg(test)]
pub(crate) fn framed_pitch(
    window_width: f32,
    rows_lists: usize,
    lists: usize,
    grid_columns: u32,
    max_cell: u16,
) -> f32 {
    fit_pitch(window_width, lists, max_cell, |cell| {
        LIST_WIDTH * rows_lists as f32 + cell * grid_columns as f32
    })
}

/// The smallest width of a column that holds a Details card, inside its well's padding, in points.
pub(crate) const CARD_WIDTH: f32 = 324.0;

/// The cell size of every grid on a framed screen of `wells` wells: the largest whole-point size,
/// at most `max_cell`, at which the frame fits a window `window_width` points across with its
/// margins when its columns' bodies are `bodies(cell)` points wide in all; never under
/// [`MIN_PITCH`].
pub(crate) fn fit_pitch(
    window_width: f32,
    wells: usize,
    max_cell: u16,
    bodies: impl Fn(f32) -> f32,
) -> f32 {
    let fixed = 2.0 * WINDOW_MARGIN
        + 2.0 * FRAME_PADDING
        + 2.0 * WELL_PADDING * wells as f32
        + WELL_GAP * wells.saturating_sub(1) as f32;
    let mut size = f32::from(max_cell).min(window_width).floor();
    while size > MIN_PITCH && fixed + bodies(size) > window_width {
        size -= 1.0;
    }
    size.max(MIN_PITCH)
}

/// The frame of a screen on a window `window` points across, `height` points tall at most, and the
/// well of each list whose body is `body_widths` wide, left to right. The frame is centred and
/// kept clear of the bands above and below; the wells fill its inside, under `header` points of
/// the frame's header, or the frame padding when that is 0.
pub(crate) fn framed_rects(
    window: [f32; 2],
    height: u16,
    body_widths: &[f32],
    header: f32,
) -> (Rect, Vec<Rect>) {
    let wells_width: f32 = body_widths
        .iter()
        .map(|width| width + 2.0 * WELL_PADDING)
        .sum();
    let gaps = WELL_GAP * body_widths.len().saturating_sub(1) as f32;
    let width = wells_width + gaps + 2.0 * FRAME_PADDING;
    let height = f32::from(height).min((window[1] - 2.0 * BAND).max(0.0));
    let left = (window[0] - width) / 2.0;
    let top = (window[1] - height) / 2.0;
    let middle = top + height / 2.0;
    let top_inset = if header > 0.0 { header } else { FRAME_PADDING };
    let inner_top = (top + top_inset).min(middle);
    let inner_bottom = (top + height - FRAME_PADDING).max(middle);
    let mut well_left = left + FRAME_PADDING;
    let wells = body_widths
        .iter()
        .map(|body| {
            let well_width = body + 2.0 * WELL_PADDING;
            let well = Rect {
                min: [well_left, inner_top],
                max: [well_left + well_width, inner_bottom],
            };
            well_left += well_width + WELL_GAP;
            well
        })
        .collect();
    let frame = Rect {
        min: [left, top],
        max: [left + width, top + height],
    };
    (frame, wells)
}

/// The left edge of each column of `widths` points, side by side with the list gap between them
/// and centred on a window `window_width` points across.
pub(crate) fn column_lefts(window_width: f32, widths: &[f32]) -> Vec<f32> {
    let gaps = LIST_GAP * widths.len().saturating_sub(1) as f32;
    let total = widths.iter().sum::<f32>() + gaps;
    let mut left = window_width / 2.0 - total / 2.0;
    widths
        .iter()
        .map(|width| {
            let this = left;
            left += width + LIST_GAP;
            this
        })
        .collect()
}

/// A cell's size in whole cells, with 0 counted as 1.
pub(crate) fn size_of(cell: &GridCell) -> (u32, u32) {
    (u32::from(cell.width.max(1)), u32::from(cell.height.max(1)))
}

/// Whether `cell` covers the grid cell `at`. A size of 0 counts as 1.
pub(crate) fn covers(cell: &GridCell, at: GridPos) -> bool {
    let (width, height) = size_of(cell);
    let (column, row) = (u32::from(at.column), u32::from(at.row));
    let (left, top) = (u32::from(cell.at.column), u32::from(cell.at.row));
    column >= left && column < left + width && row >= top && row < top + height
}

/// The height in cells of a grid holding `cells`: the lowest bottom plus one spare row; an empty
/// grid has one row. A size of 0 counts as 1.
pub(crate) fn height_in_cells<'a>(cells: impl IntoIterator<Item = &'a GridCell>) -> u32 {
    cells
        .into_iter()
        .map(|cell| u32::from(cell.at.row) + size_of(cell).1)
        .max()
        .unwrap_or(0)
        + 1
}

/// The height in cells of a grid holding `cells` with `empty_rows` empty rows after the lowest
/// bottom; at least one.
pub(crate) fn rows_with<'a>(cells: impl IntoIterator<Item = &'a GridCell>, empty_rows: u16) -> u32 {
    (height_in_cells(cells) - 1 + u32::from(empty_rows)).max(1)
}

/// The cell under `offset`, measured in points from the top left of the grid's whole content
/// (scroll included); `None` left of or above it.
pub(crate) fn cell_at(offset: [f32; 2], pitch: f32) -> Option<GridPos> {
    if offset[0] < 0.0 || offset[1] < 0.0 {
        return None;
    }
    Some(GridPos {
        column: (offset[0] / pitch).floor() as u16,
        row: (offset[1] / pitch).floor() as u16,
    })
}

/// The first visible grid row after revealing the item at row `top`, `height` cells tall, when
/// `visible` rows fit and `scroll` is the first row visible now: its top comes into view, then as
/// much of its bottom as fits.
pub(crate) fn reveal(scroll: u32, top: u32, height: u32, visible: u32) -> u32 {
    if top < scroll {
        top
    } else if top + height > scroll + visible {
        (top + height).saturating_sub(visible).min(top)
    } else {
        scroll
    }
}

/// The shortest scrollbar thumb, in points.
pub(crate) const MIN_THUMB: f32 = 16.0;

/// The thumb of a scrollbar on a track `track` points tall, for a grid showing `in_view` of
/// `in_all` rows and scrolled `scroll` rows down: its distance from the track's top and its
/// length, in points. The length is `in_view` over `in_all` of the track, at least [`MIN_THUMB`];
/// its place is `scroll` over the last scroll, so it ends at the track's foot there.
pub(crate) fn thumb(track: f32, in_view: usize, in_all: usize, scroll: usize) -> (f32, f32) {
    let share = track * in_view as f32 / in_all.max(1) as f32;
    let length = share.max(MIN_THUMB).min(track);
    let last = in_all.saturating_sub(in_view);
    if last == 0 {
        return (0.0, length);
    }
    let along = scroll.min(last) as f32 / last as f32;
    ((track - length) * along, length)
}

/// Space between a grid's right edge and its scrollbar, in points.
pub(crate) const SCROLL_GAP: f32 = 6.0;
/// The width of a scrollbar, in points.
pub(crate) const SCROLL_WIDTH: f32 = 5.0;

/// A cell's edges in cells: left, top, right, bottom.
fn bounds(cell: &GridCell) -> [i64; 4] {
    let (width, height) = size_of(cell);
    let (left, top) = (i64::from(cell.at.column), i64::from(cell.at.row));
    [left, top, left + i64::from(width), top + i64::from(height)]
}

/// The index, in `others` order, of the item nearest `from` in `direction`: among those that lie
/// wholly beyond its edge that way, the smallest gap along the arrow, then the smallest distance
/// between centres across it, then the earliest.
pub(crate) fn nearest<'a>(
    from: &GridCell,
    others: impl IntoIterator<Item = &'a GridCell>,
    direction: Direction,
) -> Option<usize> {
    let [left, top, right, bottom] = bounds(from);
    // Centres in half cells, so that they stay whole numbers: [x, y].
    let centre = [left + right, top + bottom];
    others
        .into_iter()
        .enumerate()
        .filter_map(|(at, other)| {
            let [l, t, r, b] = bounds(other);
            let (gap, across_axis) = match direction {
                Direction::Right => (l - right, 1),
                Direction::Left => (left - r, 1),
                Direction::Down => (t - bottom, 0),
                Direction::Up => (top - b, 0),
            };
            let across = ([l + r, t + b][across_axis] - centre[across_axis]).abs();
            (gap >= 0).then_some((gap, across, at))
        })
        .min()
        .map(|(_, _, at)| at)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::{prop_assert, prop_assert_eq, proptest};

    use super::*;

    fn cell(column: u16, row: u16, width: u16, height: u16) -> GridCell {
        GridCell {
            at: GridPos { column, row },
            width,
            height,
        }
    }

    #[test]
    fn three_grids_of_twenty_columns_beside_a_rows_list_fit_1280_and_1920() {
        // Inventory 8, breakdown 4, crate 8 columns, then a rows list: four lists, three gaps.
        for (window, cell_size, lefts) in [
            (1280.0, 38.0, [4.0, 372.0, 588.0, 956.0]),
            (1920.0, 48.0, [224.0, 672.0, 928.0, 1376.0]),
        ] {
            let size = pitch(window, 1, 3, 20);
            let widths = [8.0 * size, 4.0 * size, 8.0 * size, 320.0];

            let found = column_lefts(window, &widths);

            assert_eq!(size, cell_size, "pitch at {window}");
            assert_eq!(found, lefts, "lefts at {window}");
            for (at, (left, width)) in found.iter().zip(widths).enumerate() {
                assert!(*left >= 0.0, "column {at} starts inside the window");
                assert!(left + width <= window, "column {at} ends inside the window");
                if let Some(next) = found.get(at + 1) {
                    assert!(left + width <= *next, "column {at} stops before the next");
                }
            }
        }
    }

    #[test]
    fn a_screen_past_the_budget_gets_the_smallest_pitch_and_is_centred_running_off_both_sides() {
        let size = pitch(1280.0, 1, 3, 40);
        let widths = [20.0 * size, 20.0 * size, 320.0];

        let lefts = column_lefts(1280.0, &widths);

        assert_eq!(size, 36.0);
        assert_eq!(lefts[0], 640.0 - (1440.0 + 320.0 + 128.0) / 2.0);
        assert!(lefts[0] < 0.0, "the left edge runs off the window");
        assert!(
            lefts[2] + widths[2] > 1280.0,
            "the right edge runs off the window"
        );
    }

    proptest! {
        #[test]
        fn pitch_stays_within_its_floor_and_ceiling_and_fits_when_above_the_floor(
            window in 640.0f32..4000.0,
            rows_lists in 0usize..4,
            gaps in 0usize..8,
            columns in 1u32..60,
        ) {
            let size = pitch(window, rows_lists, gaps, columns);

            prop_assert!((MIN_PITCH..=MAX_PITCH).contains(&size), "{size}");
            prop_assert_eq!(size, size.floor(), "whole points");
            let used = 320.0 * rows_lists as f32 + 64.0 * gaps as f32 + size * columns as f32;
            if size > MIN_PITCH {
                prop_assert!(used <= window + 0.01, "{used} points of {window}");
            }
            if size < MAX_PITCH {
                let one_more = used + columns as f32;
                prop_assert!(
                    one_more + 0.01 > window || size == MIN_PITCH,
                    "a larger pitch would still fit"
                );
            }
        }
    }

    /// The width a frame needs at cell size `size`, margins included: 16 either side of the
    /// frame, 24 padding inside it, a well 36 wider than its body per list and 24 between wells.
    fn frame_needs(size: f32, rows_lists: usize, lists: usize, grid_columns: u32) -> f32 {
        2.0 * 16.0
            + 2.0 * 24.0
            + 36.0 * lists as f32
            + 24.0 * lists.saturating_sub(1) as f32
            + 320.0 * rows_lists as f32
            + size * grid_columns as f32
    }

    proptest! {
        #[test]
        fn framed_cells_are_the_largest_that_fit_between_36_and_the_games_cap(
            window in 300u32..4000,
            rows_lists in 0usize..4,
            more_lists in 1usize..5,
            columns in 1u32..80,
            max_cell in 36u16..=90,
        ) {
            let window = window as f32;
            let lists = rows_lists + more_lists;

            let size = framed_pitch(window, rows_lists, lists, columns, max_cell);

            prop_assert_eq!(size, size.floor(), "whole points");
            prop_assert!((MIN_PITCH..=f32::from(max_cell)).contains(&size), "{size}");
            if size > MIN_PITCH {
                let needs = frame_needs(size, rows_lists, lists, columns);
                prop_assert!(needs <= window, "{needs} points of {window}");
            }
            if size < f32::from(max_cell) {
                let one_more = frame_needs(size + 1.0, rows_lists, lists, columns);
                prop_assert!(
                    one_more > window || size == MIN_PITCH,
                    "a larger cell would still fit"
                );
            }
        }
    }

    #[test]
    fn framed_cells_of_the_three_list_screen_are_41_at_1280_and_the_cap_when_wider() {
        // Slots 6, a grid of 14 and a grid of 5: 25 columns in three wells.
        let at = |window, max_cell| framed_pitch(window, 0, 3, 25, max_cell);

        assert_eq!(at(1280.0, 60), 41.0);
        assert_eq!(at(1920.0, 60), 60.0);
        assert_eq!(at(3440.0, 60), 60.0);
        assert_eq!(at(1920.0, 50), 50.0, "the game's cap holds");
        assert_eq!(
            at(500.0, 60),
            MIN_PITCH,
            "too narrow: the floor, running off"
        );
    }

    #[test]
    fn framed_cells_count_a_rows_list_as_320_points_and_no_columns() {
        // One rows list and a grid of 10 columns in two wells: 32 + 48 + 72 + 24 + 320 + 10 cells.
        let size = framed_pitch(1000.0, 1, 2, 10, 60);

        assert_eq!(size, 50.0);
    }

    #[test]
    fn framed_cells_are_never_under_the_floor_for_a_tiny_cap_or_window() {
        for (window, max_cell) in [
            (1280.0, 0),
            (1280.0, 20),
            (1280.0, 35),
            (0.0, 60),
            (0.0, 0),
            (10.0, 60),
        ] {
            let size = framed_pitch(window, 1, 3, 25, max_cell);

            assert_eq!(size, MIN_PITCH, "window {window}, cap {max_cell}");
        }
        assert!(framed_pitch(1280.0, 0, 0, 0, 60).is_finite());
    }

    #[test]
    fn pitch_without_grid_columns_is_the_ceiling() {
        assert_eq!(pitch(1280.0, 2, 1, 0), MAX_PITCH);
    }

    #[test]
    fn a_rows_only_screen_keeps_its_list_columns_centred() {
        let lefts = column_lefts(1280.0, &[320.0, 320.0]);

        assert_eq!(lefts, [288.0, 672.0]);
    }

    #[test]
    fn grid_height_is_the_lowest_bottom_plus_one_spare_row_and_one_when_empty() {
        let none: [GridCell; 0] = [];
        let tall = [cell(0, 0, 1, 1), cell(3, 2, 2, 3), cell(1, 1, 1, 1)];
        let zero_sized = [cell(0, 4, 0, 0)];

        assert_eq!(height_in_cells(&none), 1);
        assert_eq!(height_in_cells(&tall), 6);
        assert_eq!(height_in_cells(&zero_sized), 6);
    }

    #[test]
    fn cell_at_floors_the_offset_by_the_pitch_and_misses_left_of_and_above_the_grid() {
        assert_eq!(
            cell_at([95.9, 48.0], 48.0),
            Some(GridPos { column: 1, row: 1 })
        );
        assert_eq!(
            cell_at([0.0, 0.0], 36.0),
            Some(GridPos { column: 0, row: 0 })
        );
        assert_eq!(cell_at([-0.1, 10.0], 48.0), None);
        assert_eq!(cell_at([10.0, -0.1], 48.0), None);
    }

    #[test]
    fn reveal_brings_the_top_into_view_then_as_much_of_the_bottom_as_fits() {
        assert_eq!(reveal(3, 4, 1, 5), 3, "already in view");
        assert_eq!(reveal(8, 3, 2, 5), 3, "above the view");
        assert_eq!(
            reveal(0, 10, 2, 5),
            7,
            "below: the bottom comes to the edge"
        );
        assert_eq!(reveal(0, 0, 9, 5), 0, "taller than the view: its top");
        assert_eq!(reveal(0, 10, 9, 5), 10, "taller than the view: its top");
        assert_eq!(reveal(2, 4, 3, 5), 2, "the bottom just fits");
        assert_eq!(reveal(2, 4, 4, 5), 3, "one row of the bottom is out");
    }

    #[test]
    fn nearest_item_is_deterministic() {
        let from = cell(2, 0, 2, 2);
        let upper = cell(4, 0, 1, 1);
        let lower = cell(4, 1, 1, 1);
        let far = cell(5, 0, 1, 1);
        let beyond_across = cell(4, 6, 1, 1);
        let left = cell(0, 0, 2, 1);
        let below = cell(2, 2, 1, 1);

        let tie = nearest(&from, [&upper, &lower], Direction::Right);
        let tie_reversed = nearest(&from, [&lower, &upper], Direction::Right);
        let smaller_gap_wins = nearest(&from, [&far, &beyond_across], Direction::Right);
        let earliest_of_the_nearest = nearest(&from, [&upper, &lower, &far], Direction::Right);
        let nothing_that_way = nearest(&from, [&left, &below], Direction::Up);
        let leftwards = nearest(&from, [&upper, &left], Direction::Left);
        let downwards = nearest(&from, [&upper, &below], Direction::Down);
        let none = nearest(&from, [], Direction::Right);

        assert_eq!(tie, Some(0), "a tie goes to the earlier item");
        assert_eq!(tie_reversed, Some(0), "whichever item comes first");
        assert_eq!(smaller_gap_wins, Some(1), "gap along the arrow first");
        assert_eq!(
            earliest_of_the_nearest,
            Some(0),
            "a farther item never wins"
        );
        assert_eq!(nothing_that_way, None);
        assert_eq!(leftwards, Some(1));
        assert_eq!(downwards, Some(1));
        assert_eq!(none, None);
    }

    #[test]
    fn nearest_breaks_a_gap_tie_by_the_distance_between_centres_across_the_arrow() {
        let from = cell(2, 2, 1, 1);
        let high = cell(3, 0, 1, 1);
        let level = cell(3, 2, 1, 1);
        let low = cell(3, 4, 1, 1);

        let found = nearest(&from, [&high, &low, &level], Direction::Right);

        assert_eq!(found, Some(2), "the one level with the focused box");
    }

    proptest! {
        #[test]
        fn a_thumb_stays_on_its_track_and_is_at_least_16_points(
            track in 16.0f32..2000.0,
            in_view in 1usize..60,
            extra in 1usize..200,
            along in 0.0f64..=1.0,
        ) {
            let in_all = in_view + extra;
            let last = in_all - in_view;
            let scroll = (along * last as f64).round() as usize;

            let (offset, length) = thumb(track, in_view, in_all, scroll);
            let (head, _) = thumb(track, in_view, in_all, 0);
            let (foot, foot_length) = thumb(track, in_view, in_all, last);

            let share = track * in_view as f32 / in_all as f32;
            prop_assert!(length >= MIN_THUMB - 0.01, "{length} points is under the least");
            prop_assert!(
                (length - share.max(MIN_THUMB)).abs() < 0.01,
                "{length} points is not {in_view} of {in_all} of {track}"
            );
            prop_assert!(offset >= -0.01, "starts above the track: {offset}");
            prop_assert!(
                offset + length <= track + 0.01,
                "ends below the track: {offset} + {length} of {track}"
            );
            prop_assert!(head.abs() < 0.01, "unscrolled, the thumb is at the head: {head}");
            prop_assert!(
                (foot + foot_length - track).abs() < 0.01,
                "scrolled to the end, the thumb is at the foot: {foot} + {foot_length} of {track}"
            );
            let expected = (track - length) * scroll as f32 / last as f32;
            prop_assert!(
                (offset - expected).abs() < 0.01,
                "{offset} is not scroll {scroll} of {last} along the free track {expected}"
            );
        }
    }
}
