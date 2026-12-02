## wiki/searchlight/architecture.md
Section: 9 Controls
A control is a post the player uses. The arena marks one with `control_NN`, a floor point whose extras name a `ControlAction`: `ControlAction::from_properties` reads `action` (`next_wave` or `give`) and, for a give, `item` (a non-blank item id) and an optional `count` (a whole number of 1 or more, default 1). A marker with no listed `action`, a give without an item, or a give with a blank item or a `count` that is 0 or not a number fails with `ArenaError::BadControl`. `Arena::from_level` builds a post mesh per control; the physics world carries it tagged `SurfaceTag::Control(index)`, where the index is the control's place in `Arena::controls`, and `SearchlightGame::with_controls` draws the same meshes.

Flow:

1. `SearchlightSim::control_in_reach` casts a ray along the player's view, `USE_REACH` long, and returns the index only when the first surface is a control; a wall or body in front, or a dead player, gives `None`.
2. `SearchlightGame` shows `hud::use_prompt` (key plus action, such as `[F] Next wave` or `[F] Take 2 mag_rifle`) below the crosshair while playing and alive with a control in reach.
3. `ArenaMode::tick`, on `use_pressed`, resolves the control in reach to its action and applies it if `honored_from(HOST_SLOT)` allows; until slots exist the one player is the host (slot 0). `NextWave` needs a level with waves; a give is not a host action and works on any level.

A give calls `SearchlightSim::give`, which builds `count` copies of the item from its carry definition (an empty `Magazine` for a magazine, a full `AmmoBox` of the round's `box_size` for a round, `Item::Other` for anything else), appends them with `Loadout::take_in` (no room check, so the inventory can outgrow the carry capacity and weight applies as for anything carried) and reports `Feedback::Given`. Repeated use adds more.

Every item a level gives must be defined at launch: `Arena::give_ids` lists the distinct given items, and `launch::load_start_kit_with_gives` (through `tuning::shipped_with_gives`) defines them in the carry config, checks each given round against the player's barrel like an enemy's rounds, and joins their round stats, so a given round weighs and fires like a carried one. A given item the content does not define fails the launch, naming it.

## wiki/searchlight/architecture.md
Section: 7 Arena contract
Replace the sentence "Each `control_NN` carries an `action` extra ([controls](#9-controls))." with: "Each `control_NN` carries an `action` extra, and `item` and `count` extras for a give ([controls](#9-controls))." The shipped `arena.glb` places a next-wave post beside the player spawn and an equipment table of three give posts along the south wall (one empty rifle magazine, one box of ball rounds, one box of armor-piercing rounds).

## wiki/searchlight/architecture.md
Section: the `control` row of the module table
| `control` | `ControlAction` (`NextWave`, `Give { item, count }`): what a placed control does when used. `from_properties` maps a marker's `action`, `item` and `count` extras to one (`None` for an unlisted action or an invalid give); `parse` maps a bare `action` value to the actions that need no other extra (`next_wave`); `honored_from(slot)` allows a host action (`NextWave`) only from slot 0, and a give from every slot |

## wiki/searchlight/architecture.md
Section: the `tuning` row of the module table, and the start-up steps that load the content
`tuning::shipped_with_gives(roots, kit, enemy_kit, gives)` is `shipped_with_enemy` plus the items a level hands out: `CarryConfig` defines every item the start and enemy kits carry and every id in `gives`, and the round stats of the given rounds join `SimConfig::rounds`. `main` now loads the level before the content (it needs `Arena::give_ids`), so a level error is reported before a content error.
