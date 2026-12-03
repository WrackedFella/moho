## wiki/searchlight/architecture.md
Section: 3 Tick (replace the sentences from "The weapon in hand is in one state at a time" to "the slot it left stays free.")
The weapon in hand is in one state at a time (ready, reloading or drawing); draw is a tick count. A shot's cooldown is a separate count (`cooldown`) that runs beside the state, so it also runs through a reload and a switch's draw ends it. A reload is staged (`searchlight_rules::reload`): `ReloadPlan::for_firearm` reads the firearm's own state and the rig and plans the stages still to do, in order, so a cut reload needs no saved record.

| Firearm state | Stages |
|---|---|
| magazine in, round chambered | remove, seat (needs a spare) |
| magazine in with rounds, chamber empty | charge |
| magazine in, empty, chamber empty | remove, seat, charge (needs a spare) |
| no magazine | seat, then charge when the chamber is empty (needs a spare) |

`Reload` runs the plan one tick at a time (`Reload::step` gives `Step::Running`, `StageDone` or `Done`), each stage taking `StageTicks`: `remove_ticks`, `seat_ticks` and `charge_ticks` of the weapon's `weapon` definition. A stage of 0 ticks is done on the tick it starts. A finished stage has its effect through `Loadout` (`SearchlightSim::apply_stage`): remove (`stow_magazine`) puts the magazine at the end of the inventory and leaves the chamber as it is; seat (`seat_from_rig`, the next fitting magazine from the `Rig`, scanning from a cursor and wrapping, or `seat_staged` for a magazine in hand) leaves its slot free and does not feed the chamber; charge chambers a round. Each stage plays its upper-body clip (`body::reload_clip`: `rifle_mag_out`, `rifle_mag_in`, `rifle_charge`). A reload does not start while sprinting or drawing, and sprinting, a switch or a new rig cuts one: the stage running is lost and starts over at the next reload, stages already done stay done, and a magazine in hand goes back to the inventory. A pull while a round is chambered cuts the reload and fires (a full-auto weapon keeps firing from the trigger held through one), and a pull with none does nothing; a pull still waits out the last shot's cooldown. A reload that ends or is cut leaves no cooldown of its own.

## wiki/searchlight/architecture.md
Section: 6.1 (replace the sentence "The reload (`ReloadKind::Hand`) takes the normal time plus the charge on an empty chamber; `Loadout::finish_hand_reload` seats the staged magazine and puts the ejected one at the end of the inventory.")
The reload (`ReloadKind::Hand`) is a staged reload planned by `ReloadPlan::for_staged`, which starts only when the plan has a seat in it; with none the staged magazine goes back to the inventory. Its remove stage puts the ejected magazine at the end of the inventory and its seat stage seats the staged one (`Loadout::seat_staged`).

## wiki/reference/content-format.md
Section: the `items.toml` weapon example (replace the line `reload_ticks = 120`)
remove_ticks = 45
seat_ticks = 75

## wiki/reference/content-format.md
Section: the `weapon` row of the item kinds table (replace "`cooldown_ticks`, `reload_ticks`, `charge_ticks` (ticks added to a reload when the chamber is empty)")
`cooldown_ticks`, `remove_ticks` (ticks the reload's remove stage takes: the magazine out of the well), `seat_ticks` (ticks its seat stage takes: a magazine into the well), `charge_ticks` (ticks its charge stage takes, run only when the chamber is empty after the seat); a weapon that still names `reload_ticks` is refused
