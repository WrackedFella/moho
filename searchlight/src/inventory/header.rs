//! The load line above the inventory.

use searchlight_rules::prelude::*;

/// The load line above the inventory: carried kilograms against capacity, and where each
/// threshold falls on that scale.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadHeader {
    /// "20.0 of 30.0 kg".
    pub text: String,
    /// The load in kilograms at which the player is slowed, cannot sprint and cannot move.
    pub marks: [f32; 3],
    /// The marks as a line, "slowed 18.0 · no sprint 24.0 · cannot move 30.0".
    pub marks_text: String,
}

/// The header for `load_kg` carried against `capacity_kg`, with the marks of `thresholds`.
pub fn load_header(load_kg: f32, capacity_kg: f32, thresholds: &LoadThresholds) -> LoadHeader {
    let marks = [
        thresholds.slowed * capacity_kg,
        thresholds.no_sprint * capacity_kg,
        thresholds.cannot_move * capacity_kg,
    ];
    let [slowed, no_sprint, cannot_move] = marks;
    LoadHeader {
        text: format!("{load_kg:.1} of {capacity_kg:.1} kg"),
        marks,
        marks_text: format!(
            "slowed {slowed:.1} · no sprint {no_sprint:.1} · cannot move {cannot_move:.1}"
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const THRESHOLDS: LoadThresholds = LoadThresholds {
        slowed: 0.6,
        no_sprint: 0.8,
        cannot_move: 1.0,
    };

    #[test]
    fn the_header_reads_20_of_30_kg_with_three_marks() {
        let header = load_header(20.0, 30.0, &THRESHOLDS);

        assert_eq!(header.text, "20.0 of 30.0 kg");
        assert_eq!(header.marks, [18.0, 24.0, 30.0]);
    }

    #[test]
    fn the_marks_move_with_the_capacity_and_the_text_rounds_to_a_tenth() {
        let header = load_header(19.96, 40.0, &THRESHOLDS);

        assert_eq!(header.text, "20.0 of 40.0 kg");
        assert_eq!(header.marks, [24.0, 32.0, 40.0]);
    }
}
