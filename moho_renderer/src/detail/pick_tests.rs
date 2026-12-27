use proptest::prelude::*;

use super::*;

const REFERENCE_FOV: f32 = 1.0;
const SWITCHES: [f32; 2] = [0.10, 0.04];

/// The vertical field of view whose tangent is `1 / factor` of the reference's.
fn fov_zoomed_by(factor: f32) -> f32 {
    2.0 * ((REFERENCE_FOV / 2.0).tan() / factor).atan()
}

fn frame_levels(sizes: &[f32], switches: &[f32]) -> Vec<usize> {
    let mut previous = None;
    sizes
        .iter()
        .map(|&size| {
            let level = pick_level(size, switches, previous);
            previous = Some(level);
            level
        })
        .collect()
}

#[test]
fn a_small_copy_picks_a_coarser_level() {
    let fov = 70.0_f32.to_radians();
    let near = projected_size(1.0, 10.0, fov);
    let middle = projected_size(1.0, 25.0, fov);
    let far = projected_size(1.0, 100.0, fov);

    let levels = [near, middle, far].map(|size| pick_level(size, &SWITCHES, None));

    assert_eq!(levels, [0, 1, 2]);
}

#[test]
fn a_size_exactly_at_a_switch_with_no_history_stays_finer() {
    assert_eq!(pick_level(0.10, &SWITCHES, None), 0);
    assert_eq!(pick_level(0.04, &SWITCHES, None), 1);
}

#[test]
fn a_model_with_no_switches_is_always_level_zero() {
    assert_eq!(pick_level(0.001, &[], None), 0);
    assert_eq!(pick_level(0.001, &[], Some(0)), 0);
}

#[test]
fn sizes_inside_the_margin_keep_the_previous_level() {
    // Each row: previous level, size, expected level. The coarser edge of level 0 is
    // 0.10 * 0.85 = 0.085, the finer edge of level 1 is 0.10 * 1.15 = 0.115, the coarser
    // edge of level 1 is 0.04 * 0.85 = 0.034 and the finer edge of level 2 is 0.046.
    let cases = [
        (0, 0.0990, 0),
        (0, 0.0860, 0),
        (0, 0.0840, 1),
        (1, 0.1140, 1),
        (1, 0.1160, 0),
        (1, 0.0345, 1),
        (1, 0.0330, 2),
        (2, 0.0455, 2),
        (2, 0.0470, 1),
    ];

    for (previous, size, expected) in cases {
        let level = pick_level(size, &SWITCHES, Some(previous));

        assert_eq!(level, expected, "previous {previous}, size {size}");
    }
}

#[test]
fn a_size_past_several_switches_jumps_straight_there() {
    assert_eq!(pick_level(0.01, &SWITCHES, Some(0)), 2);
    assert_eq!(pick_level(1.0, &SWITCHES, Some(2)), 0);
}

#[test]
fn a_still_camera_at_the_switch_never_flips() {
    let at_switch = 0.10;

    for start in [None, Some(0), Some(1)] {
        let mut previous = start;
        let mut levels = Vec::new();
        for _ in 0..120 {
            let level = pick_level(at_switch, &SWITCHES, previous);
            previous = Some(level);
            levels.push(level);
        }

        let changes = levels.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(changes == 0, "start {start:?} flipped: {levels:?}");
        assert_eq!(levels[0], start.unwrap_or(0), "inside the margin it stays");
    }
}

#[test]
fn a_4x_zoom_picks_finer() {
    let at_1x = projected_size(1.0, 100.0, REFERENCE_FOV);
    let at_4x = projected_size(1.0, 100.0, fov_zoomed_by(4.0));

    let plain = pick_level(at_1x, &SWITCHES, None);
    let scoped = pick_level(at_4x, &SWITCHES, None);

    assert_eq!(plain, 2);
    assert!(scoped < plain, "scoped {scoped}, plain {plain}");
}

#[test]
fn projected_size_matches_the_formula() {
    let unit = projected_size(1.0, 1.0, std::f32::consts::FRAC_PI_2);
    let general = projected_size(2.0, 50.0, 1.2);

    // 2 * 2 / (2 * 50 * tan 0.6) = 4 / (100 * 0.684137) = 0.058468
    assert!((unit - 1.0).abs() < 1e-5, "unit {unit}");
    assert!((general - 0.058_468).abs() < 1e-5, "{general}");
}

#[test]
fn projected_size_is_monotone_in_distance() {
    let sizes: Vec<f32> = [5.0, 10.0, 20.0, 40.0, 80.0, 300.0]
        .map(|distance| projected_size(1.0, distance, 1.2))
        .to_vec();

    assert!(sizes.windows(2).all(|w| w[0] > w[1]), "{sizes:?}");
}

#[test]
fn a_narrower_field_of_view_gives_a_bigger_size() {
    let wide = projected_size(1.0, 50.0, 1.2);
    let narrow = projected_size(1.0, 50.0, 0.3);

    assert!(narrow > wide, "narrow {narrow}, wide {wide}");
}

#[test]
fn a_nan_size_is_level_zero_whatever_the_history() {
    for previous in [None, Some(0), Some(1), Some(2)] {
        let level = pick_level(f32::NAN, &SWITCHES, previous);

        assert_eq!(level, 0, "previous {previous:?}");
    }
}

#[test]
fn an_infinite_size_is_level_zero_whatever_the_history() {
    for previous in [None, Some(0), Some(1), Some(2)] {
        let level = pick_level(f32::INFINITY, &SWITCHES, previous);

        assert_eq!(level, 0, "previous {previous:?}");
    }
}

#[test]
fn a_zero_or_negative_size_is_the_coarsest_level_whatever_the_history() {
    for size in [0.0, -0.0, -1.0, f32::NEG_INFINITY] {
        for previous in [None, Some(0), Some(1), Some(2)] {
            let level = pick_level(size, &SWITCHES, previous);

            assert_eq!(level, 2, "size {size}, previous {previous:?}");
        }
    }
}

#[test]
fn a_previous_level_past_the_coarsest_is_clamped_to_it() {
    assert_eq!(pick_level(0.0, &SWITCHES, Some(99)), 2);
    assert_eq!(pick_level(0.05, &SWITCHES, Some(99)), 1);
    assert_eq!(pick_level(1.0, &SWITCHES, Some(99)), 0);
    assert_eq!(pick_level(0.05, &[], Some(5)), 0);
    assert_eq!(pick_level(0.0, &[], Some(5)), 0);
}

#[test]
fn a_distance_that_is_not_positive_is_an_infinite_size() {
    for distance in [0.0, -0.0, -1.0, -100.0, f32::NAN] {
        let size = projected_size(1.0, distance, 1.2);

        assert_eq!(size, f32::INFINITY, "distance {distance}");
        assert_eq!(pick_level(size, &SWITCHES, None), 0);
    }
}

#[test]
fn a_field_of_view_outside_zero_to_pi_is_an_infinite_size() {
    let bad = [
        0.0,
        -0.5,
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        std::f32::consts::PI,
        4.0,
    ];
    for fov in bad {
        let size = projected_size(1.0, 50.0, fov);

        assert_eq!(size, f32::INFINITY, "fov {fov}");
        assert_eq!(pick_level(size, &SWITCHES, Some(2)), 0, "fov {fov}");
    }
}

#[test]
fn a_size_exactly_on_the_coarser_edge_keeps_the_level() {
    for (level, switch) in SWITCHES.into_iter().enumerate() {
        let edge = switch * (1.0 - MARGIN);

        assert_eq!(pick_level(edge, &SWITCHES, Some(level)), level);
        assert_eq!(
            pick_level(edge.next_down(), &SWITCHES, Some(level)),
            level + 1
        );
    }
}

#[test]
fn a_size_exactly_on_the_finer_edge_keeps_the_level() {
    for (finer, switch) in SWITCHES.into_iter().enumerate() {
        let edge = switch * (1.0 + MARGIN);

        assert_eq!(pick_level(edge, &SWITCHES, Some(finer + 1)), finer + 1);
        assert_eq!(
            pick_level(edge.next_up(), &SWITCHES, Some(finer + 1)),
            finer
        );
    }
}

#[test]
fn a_zero_sized_copy_at_distance_zero_is_an_infinite_size() {
    let size = projected_size(0.0, 0.0, 1.2);

    assert_eq!(size, f32::INFINITY);
}

#[test]
fn a_zero_sized_copy_at_a_zero_field_of_view_is_an_infinite_size() {
    let size = projected_size(0.0, 10.0, 0.0);

    assert_eq!(size, f32::INFINITY);
}

proptest! {
    #[test]
    fn sizes_within_seven_percent_of_a_switch_never_change_the_level(
        factors in prop::collection::vec(0.93_f32..1.07, 1..200),
        switch_index in 0..2_usize,
    ) {
        let switch = SWITCHES[switch_index];
        let sizes: Vec<f32> = factors.iter().map(|f| switch * f).collect();

        let levels = frame_levels(&sizes, &SWITCHES);

        let first_level = SWITCHES.iter().filter(|s| sizes[0] < **s).count();
        prop_assert_eq!(levels[0], first_level, "the first pick follows its size");
        let changes = levels.windows(2).filter(|w| w[0] != w[1]).count();
        prop_assert!(changes == 0, "no flip at all inside the margin: {levels:?}");
    }
}
