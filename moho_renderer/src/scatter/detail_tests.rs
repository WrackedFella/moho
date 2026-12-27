use proptest::prelude::*;

use super::cull::level_counts;
use super::*;

const LEVELS: [ScatterDetail; 4] = [
    ScatterDetail::Low,
    ScatterDetail::Medium,
    ScatterDetail::High,
    ScatterDetail::Ultra,
];

/// Each level's share of the placed field, as the spec lists them.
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
}

#[test]
fn the_placed_density_is_the_densest_levels() {
    assert_eq!(ScatterDetail::PLACED_DENSITY_SCALE, 2.0);
    assert_eq!(
        ScatterDetail::PLACED_DENSITY_SCALE,
        ScatterDetail::Ultra.density_scale()
    );
    for level in LEVELS {
        assert!(level.density_scale() <= ScatterDetail::PLACED_DENSITY_SCALE);
    }
}

#[test]
fn each_levels_share_of_the_placed_field_is_its_density_over_the_placed_density() {
    for (level, share) in LEVELS.into_iter().zip(SHARES) {
        assert_eq!(
            level.density_scale() / ScatterDetail::PLACED_DENSITY_SCALE,
            share,
            "{level:?}"
        );
    }
}

#[test]
fn high_is_the_default_level_and_its_density_is_the_rules() {
    assert_eq!(ScatterDetail::default(), ScatterDetail::High);
    assert_eq!(ScatterDetail::High.density_scale(), 1.0);
    assert_eq!(ScatterDetail::High.fade(), FadeBand::default());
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
fn level_counts_of_no_instances_are_all_zero() {
    assert_eq!(level_counts(&[]), [0, 0, 0, 0]);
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
