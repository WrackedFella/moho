use proptest::prelude::*;

use super::cull::level_counts;
use super::*;

const LEVELS: [ScatterDetail; 4] = [
    ScatterDetail::Low,
    ScatterDetail::Medium,
    ScatterDetail::High,
    ScatterDetail::Ultra,
];

/// Each level's share of the placed field: density scale over the placed scale.
const SHARES: [f32; 4] = [0.25, 0.375, 0.5, 1.0];

#[test]
fn every_level_has_a_positive_density() {
    for level in LEVELS {
        assert!(level.density_scale() > 0.0, "{level:?} draws no scatter");
        assert!(level.density_scale().is_finite(), "{level:?}");
    }
}

#[test]
fn each_level_has_its_density_scale_and_fade_band() {
    let table = [
        (ScatterDetail::Low, 0.5, (20.0, 30.0)),
        (ScatterDetail::Medium, 0.75, (30.0, 45.0)),
        (ScatterDetail::High, 1.0, (40.0, 60.0)),
        (ScatterDetail::Ultra, 2.0, (60.0, 90.0)),
    ];

    for (level, density, (start, end)) in table {
        let band = level.fade();

        assert_eq!(level.density_scale(), density, "{level:?} density");
        assert_eq!((band.start(), band.end()), (start, end), "{level:?} fade");
    }
    assert_eq!(ScatterDetail::PLACED_DENSITY_SCALE, 2.0);
    assert_eq!(
        ScatterDetail::PLACED_DENSITY_SCALE,
        ScatterDetail::Ultra.density_scale()
    );
}

#[test]
fn high_is_the_default_level() {
    assert_eq!(ScatterDetail::default(), ScatterDetail::High);
}

#[test]
fn from_quality_maps_one_to_four_and_clamps_the_rest() {
    let table = [
        (0, ScatterDetail::Low),
        (1, ScatterDetail::Low),
        (2, ScatterDetail::Medium),
        (3, ScatterDetail::High),
        (4, ScatterDetail::Ultra),
        (5, ScatterDetail::Ultra),
        (u32::MAX, ScatterDetail::Ultra),
    ];

    for (quality, expected) in table {
        assert_eq!(
            ScatterDetail::from_quality(quality),
            expected,
            "quality {quality}"
        );
    }
}

#[test]
fn fade_bands_and_densities_grow_with_each_level() {
    for pair in LEVELS.windows(2) {
        let (lower, higher) = (pair[0], pair[1]);

        assert!(lower.density_scale() < higher.density_scale(), "{higher:?}");
        assert!(lower.fade().start() < higher.fade().start(), "{higher:?}");
        assert!(lower.fade().end() < higher.fade().end(), "{higher:?}");
    }
}

#[test]
fn level_counts_split_a_known_rank_list_at_each_share() {
    let ranks = [0.0, 0.1, 0.24, 0.25, 0.3, 0.374, 0.375, 0.49, 0.5, 0.9];

    let counts = level_counts(&ranks);

    assert_eq!(counts, [3, 6, 8, 10], "ranks below 0.25, 0.375, 0.5 and 1");
}

#[test]
fn level_counts_use_a_strict_rank_below_the_share() {
    let on_the_edges = [0.0, 0.25, 0.3749, 0.375, 0.4999, 0.5, 0.9999];
    let none_below_half = [0.5, 0.7, 0.9999];

    assert_eq!(
        level_counts(&on_the_edges),
        [1, 3, 5, 7],
        "0.25, 0.375 and 0.5 are not below their own share"
    );
    assert_eq!(level_counts(&none_below_half), [0, 0, 0, 3]);
}

proptest! {
    #[test]
    fn proptest_each_level_draws_a_prefix_of_the_next(
        mut ranks in prop::collection::vec(0.0f32..1.0, 0..300),
    ) {
        ranks.sort_by(f32::total_cmp);

        let counts = level_counts(&ranks);

        prop_assert!(counts.windows(2).all(|pair| pair[0] <= pair[1]), "{counts:?}");
        prop_assert_eq!(counts[3] as usize, ranks.len(), "Ultra draws every piece");
        for (count, share) in counts.into_iter().zip(SHARES) {
            let (drawn, dropped) = ranks.split_at(count as usize);
            prop_assert!(drawn.iter().all(|rank| *rank < share), "{drawn:?} under {share}");
            prop_assert!(dropped.iter().all(|rank| *rank >= share), "{dropped:?} from {share}");
        }
    }
}
