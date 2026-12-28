## wiki/searchlight/architecture.md
Section: 10 Looting, items 1 and 2 (replace both; item 3 onward is unchanged)

1. `SearchlightSim::body_in_view` returns the nearest body within `search_reach` of the eye whose point passes within `body_radius` of the view ray, unless a wall or control is nearer. `SearchlightGame` shows `hud::search_prompt` for it, which always reads `[key] Search`; the prompt has no progress readout.
2. A use press on a body opens it on that tick: `step_looting` marks the body searched (`DeadBody::searched` means the player has opened it), sets `LootState::Open` and reports `Feedback::SearchOpened`, whether or not the body was opened before. There is no search time and no cancel rule, so turning away after the press leaves the body open, and the world keeps running while the screen is open. Opening a body ends a running magazine load. The game answers by switching to `Screen::Inventory` showing the loot screen.

## wiki/searchlight/architecture.md
Section: 1 Layers, the `tuning` row (only the sentence naming the search and load numbers changes)

The load and reach numbers (`LOAD_TICKS`, `SEARCH_REACH`, `BODY_RADIUS`) are set here ([looting](#10-looting)); `LOAD_TICKS` is the fallback for the player's load time setting. There is no search time.

## wiki/searchlight/architecture.md
Section: 1 Layers, the `hud` row (only the body prompt entry changes)

the body prompt (`search_prompt`: always `[key] Search`)

## wiki/searchlight/architecture.md
Section: 10 Looting, item 3 (only one sentence changes)

Replace "If the gear screen is open when a search finishes, it becomes the loot screen; it stays one screen and one Escape returns to play." with "If the gear screen is open when a body is used, it becomes the loot screen; it stays one screen and one Escape returns to play."

## wiki/searchlight/architecture.md
Section: 10 Looting, item 5 (only one clause changes)

Replace "which applies `Loadout::wear` unless a search is under way or a body is open" with "which applies `Loadout::wear` unless a body is open".

## wiki/searchlight/architecture.md
Section: 10 Looting, item 6 (only one phrase changes)

Replace "Closing the screen, a hand reload, a search or open body, the player's death" with "Closing the screen, a hand reload, opening a body, the player's death".

## wiki/searchlight/architecture.md
Section: 10 Looting, item 6.1 (only one phrase changes)

Replace "ignored during a search or an open body and while a reload runs" with "ignored while a body is open and while a reload runs".
