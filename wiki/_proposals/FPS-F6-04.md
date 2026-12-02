## wiki/searchlight/architecture.md
Section: 9 Controls (replace the opening paragraph; keep the Flow list, changing step 2 and step 3 as below)

A control is a post the player uses. The arena marks one with `control_NN`, a floor point whose `action` extra names a `ControlAction`: `next_wave`, or `give`. `ControlAction::from_properties` reads the marker's extras; a `give` needs an `item` extra (an item id) and takes an optional `count` extra (a positive whole number, default 1), and a missing or invalid one fails the level with `ArenaError::BadControl`. `Arena::from_level` builds a post mesh per control; the physics world carries it tagged `SurfaceTag::Control(index)`, where the index is the control's place in `Arena::controls`, and `SearchlightGame::with_controls` draws the same meshes.

A `give` control is a spawner. Using it calls `SearchlightSim::give`, which appends `count` items to the player's inventory through `Loadout::take_in` (no limit by weight or room): an empty `Magazine` for a magazine item, a full `AmmoBox` (`box_size` rounds) for a round item, an `Item::Other` for anything else. An item the carry config does not define, or a round that cannot make a full box, is logged as a warning and nothing is given. A give is not a host action, so every slot may use it, and it works on a level without waves. A successful give sends `Feedback::Given`, which shows nothing on the status strip.

Every item a level gives must be defined at launch: `Arena::give_ids` lists them, and `launch::load_start_kit_giving` (`tuning::shipped_giving`) defines them with the kit's items, joins each given round's stats to the config's, and checks them against the player's barrel as it does a looted round. The arena is therefore loaded before the content. The shipped arena places three spawners behind the player spawn: `mag_rifle`, `round_rifle_ball` and `round_rifle_ap`.

Flow:

1. `SearchlightSim::control_in_reach` casts a ray along the player's view, `USE_REACH` long, and returns the index only when the first surface is a control; a wall or body in front, or a dead player, gives `None`.
2. `SearchlightGame` shows `hud::use_prompt` (key plus action, such as `[F] Next wave`) below the crosshair while playing and alive with a control in reach. For a give it shows `hud::give_prompt`, which names the item and count (`[F] Take mag_rifle`, `[F] Take 1 round_rifle_ap box`).
3. `ArenaMode::tick`, on `use_pressed`, resolves the control in reach to its action and applies it if `honored_from(HOST_SLOT)` allows; until slots exist the one player is the host (slot 0).

## wiki/searchlight/architecture.md
Section: 2 (the `control` row of the module table)
| `control` | `ControlAction` (`NextWave`, `Give { item, count }`): what a placed control does when used. `from_properties` maps a marker's extras to one (`parse` handles the parameterless names); `honored_from(slot)` allows a host action (`NextWave`) only from slot 0 and a `Give` from any slot |

## wiki/searchlight/architecture.md
Section: 2 (the `tuning` row of the module table, and the sentence naming only `shipped` and `shipped_with_enemy`)
`tuning` assembles the carry config with `shipped`, `shipped_with_enemy` and `shipped_giving`; the last also defines the items a level gives and joins their round stats, so the carry config defines the start and enemy kits' items plus the level's gives.

## wiki/searchlight/architecture.md
Section: 2 (the `arena` row of the module table)
`BadControl` covers a missing or unlisted `action`, and a `give` with no `item` or a `count` that is zero or not a number; `Arena::give_ids` lists the distinct items the level's spawners hand out.

## wiki/searchlight/architecture.md
Section: 7 Arena contract (replace the sentence "Each `control_NN` carries an `action` extra ([controls](#9-controls)).")
Each `control_NN` carries an `action` extra, and a `give` also an `item` and optionally a `count` ([controls](#9-controls)).
