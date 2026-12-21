//! What `player.toml` and the config builders say about the rifle's carry.

use moho_core::content::ContentRoots;
use searchlight_rules::prelude::*;

use super::{SHIPPED_CARRY, shipped};

#[test]
fn player_toml_carries_nine_and_fifteen_ticks() {
    let expected = CarryTuning {
        lower_ticks: 9,
        raise_ticks: 15,
    };
    let roots = ContentRoots::base(&crate::content_root()).expect("the shipped content");

    let loaded = crate::player::load_carry(&roots).expect("the shipped carry table loads");
    let config = shipped(&roots, crate::kit::START_KIT_ID).expect("the shipped tuning loads");

    assert_eq!(loaded, expected);
    assert_eq!(SHIPPED_CARRY, expected);
    assert_eq!(config.rifle_carry, expected);
}
