//! The load line above the inventory.

use moho_ui_shell::{BarMark, BarSpan, Fraction, HeaderValue, ItemLists, PaintRole, StatBar};
use searchlight_rules::prelude::*;

use super::game_roles::{LOAD_RED, LOAD_YELLOW};
use super::{BODY, INVENTORY};
use crate::hud;
use crate::menu::MenuAction;

/// The load line above the inventory: carried kilograms against capacity, and where each
/// threshold falls on that scale.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadHeader {
    /// "20.0 of 30.0 kg".
    pub text: String,
    /// The load as a share of capacity; over capacity reads full.
    pub fill: Fraction,
    /// Where the player is slowed and where they cannot sprint, as shares of capacity.
    pub marks: [Fraction; 2],
}

/// The header for `load_kg` carried against `capacity_kg`, with the marks of `thresholds`.
///
/// Nothing carried against a capacity of 0 reads empty: 0 / 0 is not a number, which
/// `Fraction::saturating` reads as 0.
pub fn load_header(load_kg: f32, capacity_kg: f32, thresholds: &LoadThresholds) -> LoadHeader {
    LoadHeader {
        text: format!("{load_kg:.1} of {capacity_kg:.1} kg"),
        fill: Fraction::saturating(load_kg / capacity_kg),
        marks: [
            Fraction::saturating(thresholds.slowed),
            Fraction::saturating(thresholds.no_sprint),
        ],
    }
}

/// `lists` with the load on the inventory's header and `body_kg` on the body's.
///
/// The bar's fill takes the colour the HUD's load icon has for `state`: a span in `LOAD_YELLOW`
/// or `LOAD_RED` over the whole fill, none while the load is fine. The span draws in those
/// colours only once the palette has them set.
pub fn with_weights(
    mut lists: ItemLists<MenuAction>,
    load: &LoadHeader,
    state: LoadState,
    body_kg: Option<f32>,
) -> ItemLists<MenuAction> {
    let fill_role = match hud::load_icon(state) {
        hud::LoadIcon::White => None,
        hud::LoadIcon::Yellow => Some(LOAD_YELLOW),
        hud::LoadIcon::Red => Some(LOAD_RED),
    };
    for list in &mut lists.lists {
        if list.id == INVENTORY {
            list.header.value = Some(HeaderValue::Bar(StatBar {
                value: load.fill,
                text: Some(load.text.clone()),
                spans: fill_role
                    .map(|role| BarSpan {
                        from: Fraction::ZERO,
                        to: load.fill,
                        role,
                    })
                    .into_iter()
                    .collect(),
                marks: vec![
                    BarMark {
                        at: load.marks[0],
                        role: PaintRole::TextWarning,
                    },
                    BarMark {
                        at: load.marks[1],
                        role: PaintRole::StatWorse,
                    },
                ],
                ..StatBar::default()
            }));
        } else if list.id == BODY {
            list.header.value = body_kg.map(|kg| HeaderValue::Text(format!("{kg:.1} kg")));
        }
    }
    lists
}

#[cfg(test)]
mod tests {
    use moho_ui_shell::{
        BarMark, BarSpan, Header, HeaderValue, ItemList, ListId, ListLayout, PaintRole, StatBar,
    };

    use super::*;
    use crate::inventory::{BODY, EQUIPMENT, INVENTORY};

    const THRESHOLDS: LoadThresholds = LoadThresholds {
        slowed: 0.6,
        no_sprint: 0.8,
        cannot_move: 1.0,
    };

    fn fraction(value: f32) -> Fraction {
        Fraction::new(value).expect("a test fraction is in 0 to 1")
    }

    fn list(id: ListId, title: &str) -> ItemList<MenuAction> {
        ItemList {
            id,
            header: Header::from(title),
            layout: ListLayout::Rows,
            rows: Vec::new(),
        }
    }

    fn screen() -> ItemLists<MenuAction> {
        ItemLists {
            lists: vec![
                list(EQUIPMENT, "Equipment"),
                list(BODY, "Body"),
                list(INVENTORY, "Inventory"),
            ],
            ..ItemLists::default()
        }
    }

    fn value_of(lists: &ItemLists<MenuAction>, id: ListId) -> Option<HeaderValue> {
        lists
            .lists
            .iter()
            .find(|list| list.id == id)
            .expect("the list is on the screen")
            .header
            .value
            .clone()
    }

    fn bar_of(lists: &ItemLists<MenuAction>) -> StatBar {
        match value_of(lists, INVENTORY) {
            Some(HeaderValue::Bar(bar)) => bar,
            other => panic!("the inventory header should hold a bar, not {other:?}"),
        }
    }

    #[test]
    fn the_header_reads_20_of_30_kg_with_two_marks() {
        let header = load_header(20.0, 30.0, &THRESHOLDS);

        assert_eq!(header.text, "20.0 of 30.0 kg");
        assert_eq!(header.marks, [fraction(0.6), fraction(0.8)]);
    }

    #[test]
    fn the_marks_move_with_the_capacity_and_the_text_rounds_to_a_tenth() {
        let header = load_header(19.96, 40.0, &THRESHOLDS);

        assert_eq!(header.text, "20.0 of 40.0 kg");
        assert_eq!(header.marks, [fraction(0.6), fraction(0.8)]);
    }

    #[test]
    fn the_inventory_header_shows_the_load_with_two_marks() {
        let load = load_header(20.0, 30.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::Fine, None);

        let bar = bar_of(&lists);
        assert_eq!(bar.text.as_deref(), Some("20.0 of 30.0 kg"));
        assert!(
            (bar.value.get() - 2.0 / 3.0).abs() < 1e-6,
            "filled to two thirds, not {}",
            bar.value.get()
        );
        assert_eq!(
            bar.marks,
            [
                BarMark {
                    at: fraction(0.6),
                    role: PaintRole::TextWarning
                },
                BarMark {
                    at: fraction(0.8),
                    role: PaintRole::StatWorse
                },
            ]
        );
    }

    #[test]
    fn a_load_over_capacity_fills_the_bar_and_keeps_its_number() {
        let load = load_header(33.0, 30.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::Fine, None);

        let bar = bar_of(&lists);
        assert_eq!(bar.text.as_deref(), Some("33.0 of 30.0 kg"));
        assert_eq!(bar.value, Fraction::ONE);
    }

    #[test]
    fn the_body_header_shows_its_weight() {
        let load = load_header(20.0, 30.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::Fine, Some(4.2));

        assert_eq!(
            value_of(&lists, BODY),
            Some(HeaderValue::Text("4.2 kg".to_owned()))
        );
    }

    #[test]
    fn no_body_weight_leaves_the_other_headers_alone() {
        let load = load_header(20.0, 30.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::Fine, None);

        assert_eq!(value_of(&lists, BODY), None);
        assert_eq!(value_of(&lists, EQUIPMENT), None);
        assert!(matches!(
            value_of(&lists, INVENTORY),
            Some(HeaderValue::Bar(_))
        ));
        assert_eq!(lists.lists.len(), 3);
    }

    #[test]
    fn a_capacity_of_zero_draws_an_empty_bar() {
        let load = load_header(0.0, 0.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::Fine, None);

        let bar = bar_of(&lists);
        assert_eq!(bar.text.as_deref(), Some("0.0 of 0.0 kg"));
        assert_eq!(bar.value, Fraction::ZERO);
    }

    #[test]
    fn a_load_against_a_capacity_of_zero_reads_full() {
        let header = load_header(5.0, 0.0, &THRESHOLDS);

        assert_eq!(header.text, "5.0 of 0.0 kg");
        assert_eq!(header.fill, Fraction::ONE);
    }

    #[test]
    fn the_fill_is_the_load_over_the_capacity_and_full_only_at_capacity() {
        let two_thirds = load_header(20.0, 30.0, &THRESHOLDS);
        let at_capacity = load_header(30.0, 30.0, &THRESHOLDS);
        let just_under = load_header(29.99, 30.0, &THRESHOLDS);

        assert_eq!(two_thirds.fill, Fraction::saturating(20.0 / 30.0));
        assert_eq!(at_capacity.fill, Fraction::ONE);
        assert!(just_under.fill < Fraction::ONE, "{:?}", just_under.fill);
        assert!(just_under.fill.get() > 0.99);
    }

    #[test]
    fn a_screen_with_no_body_list_gets_only_the_inventory_bar() {
        let load = load_header(20.0, 30.0, &THRESHOLDS);
        let before = ItemLists {
            lists: vec![list(EQUIPMENT, "Equipment"), list(INVENTORY, "Inventory")],
            ..ItemLists::default()
        };

        let after = with_weights(before.clone(), &load, LoadState::Fine, Some(4.2));

        assert_eq!(after.lists[0], before.lists[0]);
        assert!(matches!(
            after.lists[1].header.value,
            Some(HeaderValue::Bar(_))
        ));
        assert_eq!(after.lists[1].header.title, "Inventory");
        assert_eq!(after.lists.len(), 2);
    }

    #[test]
    fn lists_other_than_the_inventory_and_body_keep_their_header_value() {
        let load = load_header(20.0, 30.0, &THRESHOLDS);
        let mut other = list(EQUIPMENT, "Equipment");
        other.header.value = Some(HeaderValue::Text("x".to_owned()));
        let before = ItemLists {
            lists: vec![other, list(BODY, "Body"), list(INVENTORY, "Inventory")],
            ..ItemLists::default()
        };

        let after = with_weights(before.clone(), &load, LoadState::Fine, Some(4.2));

        assert_eq!(after.lists[0], before.lists[0]);
    }

    #[test]
    fn the_colour_span_runs_from_empty_to_the_fill() {
        use crate::inventory::game_roles::{LOAD_RED, LOAD_YELLOW};

        let cases = [
            (LoadState::Fine, None),
            (LoadState::Slowed, Some(LOAD_YELLOW)),
            (LoadState::NoSprint, Some(LOAD_YELLOW)),
            (LoadState::CannotMove, Some(LOAD_RED)),
        ];

        for (state, role) in cases {
            for (kg, capacity) in [(20.0, 30.0), (33.0, 30.0)] {
                let load = load_header(kg, capacity, &THRESHOLDS);

                let bar = bar_of(&with_weights(screen(), &load, state, None));

                let expected: Vec<BarSpan> = role
                    .map(|role| BarSpan {
                        from: Fraction::ZERO,
                        to: load.fill,
                        role,
                    })
                    .into_iter()
                    .collect();
                assert_eq!(bar.spans, expected, "{state:?} at {kg} of {capacity}");
            }
        }
    }

    #[test]
    fn a_colour_span_leaves_the_two_marks_as_they_were() {
        let load = load_header(25.0, 30.0, &THRESHOLDS);

        let bar = bar_of(&with_weights(screen(), &load, LoadState::NoSprint, None));

        assert_eq!(
            bar.spans,
            [BarSpan {
                from: Fraction::ZERO,
                to: load.fill,
                role: crate::inventory::game_roles::LOAD_YELLOW,
            }]
        );
        assert_eq!(
            bar.marks,
            [
                BarMark {
                    at: fraction(0.6),
                    role: PaintRole::TextWarning
                },
                BarMark {
                    at: fraction(0.8),
                    role: PaintRole::StatWorse
                },
            ]
        );
    }

    #[test]
    fn a_red_load_puts_no_span_on_the_other_lists() {
        let load = load_header(30.0, 30.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::CannotMove, Some(4.2));

        assert_eq!(
            value_of(&lists, BODY),
            Some(HeaderValue::Text("4.2 kg".to_owned()))
        );
        assert_eq!(value_of(&lists, EQUIPMENT), None);
    }

    #[test]
    fn a_load_that_is_not_a_number_reads_an_empty_bar() {
        let load = load_header(f32::NAN, 30.0, &THRESHOLDS);

        let lists = with_weights(screen(), &load, LoadState::Fine, None);

        assert_eq!(bar_of(&lists).value, Fraction::ZERO);
    }
}
