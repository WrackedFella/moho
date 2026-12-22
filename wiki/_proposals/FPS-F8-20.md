## wiki/searchlight/architecture.md
Section: 7 Arena contract (replace the sentence beginning "`SearchlightSim::new` lifts capsule centres")
`SearchlightSim::new` lifts capsule centres by `CharacterBody::centre_above_feet` for the standing stance, so a spawned body stands on its floor point (`stand_height()` is the same figure for the shipped body, skin included). `nav_profile` takes its agent height from the shipped standing hull length. Errors surface as `ArenaError`.

## wiki/searchlight/architecture.md
Section: 14 Stance, item 12 (append)
The part boxes in `sim/hit_volumes.rs` are authored as heights above the feet (torso, head, hip pivot); `body_volumes` subtracts the standing `centre_above_feet` to place them around the hull centre. `sim::stance::feet_of` gives the floor point a character stands on from its state and stance.

## wiki/searchlight/architecture.md
Line 348 (replace "The leg volumes reach the feet of the configured hull")
The leg volumes reach the feet of the configured body: one skin below its hull's bottom.
