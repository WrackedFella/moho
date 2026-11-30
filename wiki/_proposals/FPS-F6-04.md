## wiki/searchlight/architecture.md
Section: 9 Controls
A control is a post the player uses. The arena marks one with `control_NN`, a floor point whose `action` extra names a `ControlAction` (`next_wave`, or `give`). `ControlAction::from_properties` reads the marker's extras: a `give` also needs an `item` (an item id) and takes an optional `count` (a positive whole number, default 1). A missing or empty `item`, or a `count` of zero, a negative, a fraction or text, fails the load with `ArenaError::BadControl`. `Arena::give_items` lists the distinct items the level's `give` controls hand out, in id order. `Arena::from_level` builds a post mesh per control; the physics world carries it tagged `SurfaceTag::Control(index)`, where the index is the control's place in `Arena::controls`, and `SearchlightGame::with_controls` draws the same meshes.

The arena's equipment table is three `give` controls in a row beside the player spawn: one empty rifle magazine, one box of ball rounds and one box of armor-piercing rounds.

Flow:

1. `SearchlightSim::control_in_reach` casts a ray along the player's view, `USE_REACH` long, and returns the index only when the first surface is a control; a wall or body in front, or a dead player, gives `None`.
2. `SearchlightGame` shows a prompt below the crosshair while playing and alive with a control in reach: `hud::use_prompt` (key plus action, such as `[F] Next wave`), or for a `give` `hud::give_prompt` with a `hud::GiveKind` the game derives from the carry definitions (`[F] Take mag_rifle`, `[F] Take 1 round_rifle_ap box`).
3. `ArenaMode::tick`, on `use_pressed`, resolves the control in reach to its action and applies it if `honored_from(HOST_SLOT)` allows; until slots exist the one player is the host (slot 0). `give` is not a host action, so any slot may use it. `SearchlightSim::give` appends `count` items to the inventory through `Loadout::take_in` (no limit by weight or room): an empty `Magazine` for a magazine item, a full `AmmoBox` for a round item, `Item::Other` otherwise, as the carry definitions classify the id. It reports `Feedback::Given { item, count }`.

## wiki/searchlight/architecture.md
Rows `arena` (section 2) and `tuning` (section 2 and step 6 of the launch flow)
`ArenaError::BadControl` also covers a `give` with no `item` or a bad `count`, and `Arena::give_items` lists what the level's controls hand out. `main` loads the level before the content, so `launch::load_start_kit_with_gives` (over `tuning::shipped_with_gives`) defines the given items with the start and enemy kits' items, checks each given round against the player's barrel as enemy rounds are, and joins its stats; an id the catalogue lacks fails the launch as `KitLoadError::Content` naming it.
