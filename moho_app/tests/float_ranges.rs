//! Property tests may draw from any float range without the sampler itself panicking.

use proptest::prelude::*;

const START: f32 = 1.0 - 1.5 * f32::EPSILON;
const END: f32 = 1.0 + f32::EPSILON;

proptest! {
    // `START` is not a multiple of the float spacing at `END`, and the range is only a few
    // values wide, so nearly every run draws the value where proptest's own assertion fails.
    #[test]
    fn a_range_starting_between_the_end_spacing_samples_without_panicking(value in START..END) {
        prop_assert!((START..END).contains(&value));
    }
}
