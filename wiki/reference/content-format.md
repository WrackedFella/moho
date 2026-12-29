# Content format

**Source:** `moho_core/src/content.rs`, `searchlight_rules/src/item.rs`, `searchlight_rules/src/kit.rs`,
`searchlight_rules/src/stats.rs`, `searchlight_rules/src/load.rs`, `searchlight/src/kit.rs`,
`searchlight/src/player.rs`, `searchlight/src/tuning/`, `searchlight/content/`.

Tunable game numbers live in definition files, not in code. `moho_core::content` loads
them; each game line owns the types they deserialize into.

## Layout

One TOML file per kind, named `<kind>.toml`, in a content root. Each top-level table is
one definition and its name is the id.

```toml
# searchlight/content/items.toml
[rifle]
name = "Rifle"
class = "weapon"
size = [2, 5]
weight = 3.4
condition = 100

[rifle.weapon]
well = "rifle"
fire = "semi_auto"
cooldown_ticks = 6
remove_ticks = 39
seat_ticks = 75
charge_ticks = 60
muzzle = { side = 0.10, down = 0.29, forward = 0.87 }

[mag_rifle]
name = "Rifle magazine"
class = "gear"
size = [1, 2]
magazine = { well = "rifle", caliber = "5.56x45", capacity = 30, slot = "rifle" }

[round_rifle_ball]
name = "5.56 ball round"
class = "consumable"
size = [1, 1]
round = { caliber = "5.56x45", muzzle_velocity = 940.0, drag = 1.0, damage = 30, box_size = 20 }
```

`searchlight` keeps its base root at `searchlight/content/` (`searchlight::content_root`).
Mod roots live under `mods/<name>/` in the working directory (`searchlight::mods_dir`), each
holding the same `<kind>.toml` files.

## Mods

`[content] mods = a, b` in the game's prefs file ([prefs format](prefs-format.md)) lists
mod names in load order. `ContentRoots::with_mods(mods_dir, names)` appends
`mods_dir/<name>` per name after the base, so later mods override earlier ones. A name must
be non-empty ASCII letters, digits, `_` or `-` (`ContentError::InvalidRootName`); a missing
folder is `ContentError::MissingRoot`. A mod defines only the ids it changes, and each
entry it defines must be complete.

## Loading

- `ContentRoots::base(path)` builds the root list; a missing folder is
  `ContentError::MissingRoot`. Roots are ordered base first, then mods; a later root's entry replaces
  an earlier one with the same id whole, not field by field.
- `load_kind::<T>(&roots, "items")` reads `<root>/items.toml` from every root (a
  missing file is skipped) and deserializes each table as `T`, giving `Definitions<T>`.
- `Definitions::get(id)` is optional; `require(id)` fails with `ContentError::MissingId`.
- `Definitions::iter()` lists every `(id, definition)` of the kind once, in ascending id
  order. The order is the byte order of the id (`Mag_3` before `mag_10` before `mag_2`), so
  a caller that picks the lowest id stays deterministic. A kind no root defines lists nothing.
- `refuse_unknown_ids(&roots, kind, known)` fails with `ContentError::Invalid` naming the file and id when any root's `<kind>.toml` holds a table whose id is not in `known`; a game calls it before `load_kind` for a kind whose ids are fixed by code (`player`, `carry`), so a misspelt table in a mod is an error, not a table nobody reads.

## Errors

Every failure is a `ContentError` naming the file, and the id where one applies: `Unreadable`,
`Syntax` (TOML, with line and column), `Invalid` (an entry does not fit its type, including
a mod entry missing a field), `MissingId`, and the root errors above. The reason is collapsed to one line. A game treats any of them as fatal at
start: the `searchlight` binary logs the error and exits with failure.

## Definition types

Types derive `Deserialize` in the rules crate. `#[serde(deny_unknown_fields)]` makes a
misspelt field an error rather than a silent default. Enum values are snake_case ids, which
are the file's contract.

| Kind | Id | Type | Fields |
|---|---|---|---|
| `player` | `player` | `searchlight_rules::PlayerDef` | `strength`, `carry_capacity_per_strength`, `movement_speed`, `stamina_pool` (all finite, 0 or more), `recovery_per_second` (finite, above 0; seconds of sprint regained per second not sprinting), `restart_fraction` (above 0, at most 1; the fraction of the pool an emptied stamina must recover to before sprint starts again), `slowed_scale` (0 to 1) and `thresholds` (`slowed`, `no_sprint`, `cannot_move`: finite and strictly increasing from above 0, as fractions of carry capacity); see [load and stats](../searchlight/architecture.md#11-load-and-stats) |
| `carry` | `carry` | `searchlight::player::CarryTable` | `lower_ticks` and `raise_ticks`, whole ticks the rifle takes to lower and to raise (the shipped values are 9 and 15; 0 skips the phase); both required, an unknown key is refused naming it, and a missing table fails the launch naming it |
| `scatter` | any rule id | `moho_level::ScatterRule` | `material` (surface material name the rule places on; required), `density` (pieces per m² at the High scatter detail, the default; Ultra draws twice that and Low half; finite, above 0, at most `MAX_DENSITY` = 100; a bad value fails the load naming the rule and the field), `pieces` (list of `{ model, weight }`: `model` is the path the game resolves, `weight` the piece's relative share, finite and above 0, default 1; at least one and at most 65 536 entries, refused as `ScatterRuleError::NoPieces` or `TooManyPieces`; a bad weight is `BadWeight`), optional `size` (`[min, max]` uniform scale each piece draws from; finite, `0 < min <= max <= 100`; `[1, 1]` when absent; `BadSize` otherwise), optional `max_slope` (steepest surface in degrees from horizontal the rule places on, inclusive, judged per triangle; `0..=90`; 90 when absent; `BadSlope` otherwise) and optional `interaction` (`none`, `solid`, `soft` or `loose`; `none` when absent). Only `none` rules are placed at run time; the others are listed by `ScatterField::skipped_rules` for the game to warn. Unknown fields are refused. Additive fields only from here ([ADR-0048](../../_todo/adr/0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md)) |
| `items` | any item id | `searchlight_rules::ItemDef` | `name` (the display name screens show; required, not blank, trimmed), `class` (`weapon`, `consumable`, `tool`, `gear`), `size` (`[width, height]`, each at least 1), `weight` (kg, finite and 0 or more, required), `condition` (0 to 100) or `uses`, never both, and at most one section: `weapon`, `magazine`, `round`, `rig` or `backpack`, and optional `stats` (list of `{ stat, add }`, `{ stat, scale }` or `{ stat, cap }`, exactly one verb each; `stat` is `carry_capacity`, `movement_speed` or `stamina`), which a worn rig or backpack contributes to that stat; `searchlight_rules::ItemStat` |
| `kits` | `start` (`START_KIT_ID`), `enemy` (`ENEMY_KIT_ID`), optional `enemy_<grade>` (`rookie`, `novice`, `experienced`, `veteran`, `professional`) | `searchlight_rules::KitDef` | `rig` (item id), `weapons` (`{ primary, secondary, sidearm }`, below), `magazines` (magazine entries, below), optional `backpack` (item id) and `carried` (`KitItem` entries, below) |
| `fist` | `fist` | `searchlight::fp_body::Fist` | `curl` and `thumb_curl` (three finger-joint bend angles in degrees: proximal, middle, distal), `axis` (three numbers: the bend axis in each finger bone's own frame) and `trusted` (clip names whose own finger motion is kept on both hands; may be empty); all required, and a `curl` or `thumb_curl` without exactly three values fails the load naming the key; see [held body](../searchlight/architecture.md#12-held-body) |

Item sections (`ItemKind`), each valid only on its class:

| Section | Class | Fields |
|---|---|---|
| `weapon` | `weapon` | `well`, `fire` (`semi_auto` or `full_auto`; `searchlight_rules::FireBehaviour`: a semi-auto weapon fires once per press of the fire input, a full-auto weapon fires again each time its cooldown allows while the fire input stays down, until the magazine is empty or the weapon stops being ready; a held empty trigger gives one dry click, not one per tick), `slot` (`long_gun` or `sidearm`, the `WeaponSlotKind` the weapon is worn in; required), `draw_ticks` (ticks a switch to the weapon takes before it can fire or reload; required), `one_handed` (false when absent; data only, GDD §9 Q24 decides its effect), `cooldown_ticks`, `remove_ticks` (ticks the reload's remove stage takes: the magazine out of the well), `seat_ticks` (ticks its seat stage takes: a magazine into the well), `charge_ticks` (ticks its charge stage takes, run only when the chamber is empty after the seat), `check_ticks` (ticks a magazine check takes, 0 or more, required) and `check_look_at` (`searchlight_rules::CheckLookAt`: the fraction of the check, finite and from 0 to 1, at which the player looks at the magazine and the level is reported, required); a weapon missing either is refused naming the field. Shipped weapons use `check_ticks = 54` and `check_look_at = 0.6`; a weapon that still names `reload_ticks` is refused, `muzzle = { side, down, forward }` (metres from the eye in the view frame: `side` toward the shooting hand, `down` below the eye, `forward` ahead of it; each finite and within 0 to 1.5, `forward` above 0; a bad value is refused as `MuzzleError`; the player's rounds and tracers start there), optional `muzzle_velocity_factor` (the barrel's scale on the speed its rounds leave at; finite and above 0, 1.0 when absent; a bad value is refused as `VelocityFactorError`); `searchlight_rules::FirearmDef`. Shipped weapons: `rifle` and `smg` (long guns), `pistol` (sidearm). A weapon that still names a `range` or a `damage` is refused: a round's reach comes from its flight and its damage from the round |
| `magazine` | `gear` | `well` (the weapon's `well` it fits), `caliber`, `capacity`, `slot` (the `SlotKind` of rig slot it takes, such as `rifle` or `pistol`; a kind no rig defines is allowed and fits no slot; the shipped rigs define `rifle` and `pistol` slots, and the SMG's magazine takes a `pistol` slot) |
| `round` | `consumable` | `caliber`, `muzzle_velocity` (m/s, above `MIN_SPEED` = 100), `drag` (1/s, 0 or more), `damage` (at least 1: the hit's damage at muzzle velocity, scaled down in proportion to the speed the round arrives at, never below 1), `box_size` (at least 1: rounds in a full ammo box of the round); all required, a bad value fails the load naming the round and the field; `searchlight_rules::RoundSpec` |
| `rig` | `gear` | `magazine_slots`: slot count by `SlotKind`, such as `{ rifle = 3 }`; a kind left out has no slots, and slots run in sorted kind order |
| `backpack` | `gear` | none; the section is `{}` and marks an item for the backpack slot |

A `carried` entry is `{ item }`, plus `round` and `rounds` when the item is a magazine, or `count` when it is a round; `count` is the rounds of one ammo box, at least 1 and at most the round's `box_size` (`KitError::OverBox` otherwise). The `start` kit resolves into the player's `Loadout`; the `enemy` kit resolves into the `Remains` a dead enemy leaves (`searchlight::kit::load_enemy`), and a grade with an `enemy_<grade>` kit leaves that kit's remains instead (`load_enemy_for_grade`); a grade without one leaves the `enemy` kit's. `weapons` is `{ primary, secondary, sidearm }`, each optional, each a `KitWeapon` `{ weapon, magazine, round, rounds }` (the weapon item, the magazine item in it, the round stacked in it, `rounds` defaulting to a full magazine). A kit with no `primary` is refused (`KitError::NoPrimaryWeapon`) and a weapon in a slot of another kind than its `slot` is refused (`KitError::WrongWeaponSlot`: `primary` and `secondary` take `long_gun`, `sidearm` takes `sidearm`). The primary weapon is in hand. A kit entry in `magazines` is `{ magazine, round, rounds }`; `rounds` defaults to a
full magazine. `Kit` resolution fails (`KitError`) on an unknown item, an item of the wrong kind,
a round of another caliber than its magazine, more rounds than the magazine holds, a weapon's
magazine whose `well` differs from the weapon's, a round of the weapon's `well` that the barrel launches
at a speed that is not finite or not above `MIN_SPEED` (`TooSlowFromWeapon`, `NotFiniteFromWeapon`),
or more magazines of a kind than the rig has slots of that kind. The launch check covers a `carried` ammo box
too: a boxed round is checked against each worn weapon whose magazine accepts its caliber, and a box of a
caliber no worn weapon takes is not checked. Both the `start` kit and the `enemy` kits are checked the same way. Rig
magazines of another `well` are allowed; reload skips them. The `enemy` kits resolve each weapon into the `Remains` a dead enemy leaves, in slot order, each with its magazine, ahead of the other carried items.

A `KitItem` entry for any item that is not a magazine or a round may also list its wear: `uses` (an item with a `uses` lifecycle: the uses it has left, at least 1 and at most the item's `uses`) or `condition` (an item with a `condition` lifecycle: 0 up to the item's `condition`). An entry that lists neither starts with the item's full value, as every unit made without a listed value does. Both on one entry, or one the item does not have (a bandage given a `condition`, a crowbar given `uses`, an item with no lifecycle given either, a magazine or round entry given either) is refused as `KitError::WearOnWrongItem` naming the item; a value above the item's full value is refused as `KitError::OverFull`; `uses = 0` is refused as `KitError::EntryFields`, as an empty box is. The kit's own worn rig, backpack and weapons start at the item's full value; the kit has no key to set theirs. A carried rig is built as a rig, so wearing it keeps its value.

`weapons.toml` is no longer read: a mod that still ships one is ignored without an error.

`searchlight::kit::load` resolves a kit and `searchlight::tuning::shipped` builds the
`SimConfig` from the content roots (kit, item definitions and `player.toml`); the remaining sim numbers (movement, body profile, enemy tuning) are still
set in code.
