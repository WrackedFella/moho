use crate::sim::test_fixtures::*;
use crate::sim::*;

#[test]
fn body_volumes_fit_inside_the_hull() {
    const HALF_LENGTH: f32 = 0.915;
    const RADIUS: f32 = 0.405;
    const TOLERANCE: f32 = 1e-4;
    let sets = [
        ("player", player_hit_volumes()),
        ("dummy", dummy_hit_volumes(0)),
    ];

    for (who, volumes) in sets {
        let mut legs = 0;
        let mut head_bottom = f32::MAX;
        let mut torso_top = f32::MIN;
        for volume in &volumes {
            assert_eq!(
                volume.rotation,
                Quat::IDENTITY,
                "{who}: boxes are axis aligned"
            );
            let (centre, half) = (volume.offset, volume.half_extents);
            assert!(
                centre.x.abs() + half.x <= RADIUS + TOLERANCE
                    && centre.z.abs() + half.z <= RADIUS + TOLERANCE,
                "{who}: {volume:?} sticks out of the {RADIUS} m radius"
            );
            assert!(
                centre.y + half.y <= HALF_LENGTH + TOLERANCE,
                "{who}: {volume:?} rises above the {HALF_LENGTH} m half length"
            );
            assert!(
                centre.y - half.y >= -HALF_LENGTH - TOLERANCE,
                "{who}: {volume:?} sinks below the feet"
            );
            match part_of(volume) {
                BodyPart::Head => head_bottom = centre.y - half.y,
                BodyPart::Torso => torso_top = centre.y + half.y,
                BodyPart::LeftLeg | BodyPart::RightLeg => {
                    legs += 1;
                    let bottom = centre.y - half.y;
                    assert!(
                        (bottom + HALF_LENGTH).abs() <= TOLERANCE,
                        "{who}: a leg ends at {bottom}, not at the feet (-{HALF_LENGTH})"
                    );
                }
                BodyPart::LeftArm | BodyPart::RightArm => {}
            }
        }
        assert_eq!(legs, 2, "{who}: both legs have a volume");
        assert!(
            (head_bottom - torso_top).abs() <= TOLERANCE,
            "{who}: the head ({head_bottom}) sits directly on the torso ({torso_top})"
        );
    }
}
