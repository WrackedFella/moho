## wiki/searchlight/architecture.md

Section: 6 Shot path (replace the paragraph beginning "The player's shot leaves in a cone")

The player's shot leaves in a cone, not exactly along the view. `searchlight_rules::accuracy` owns the rules:
`AccuracyTuning` (`walk_spread` radians at walking speed, `settle_seconds`, `per_shot`, `fire_cap`, `total_cap`,
and a cone scale per stance: `standing_cone_scale`, `crouched_cone_scale`, `prone_cone_scale`; set in
`tuning::tuning`) and `Accuracy`, stepped once per tick by `SearchlightSim::step_accuracy` from the ground
speed over `max_speed` (capped at 1.5; an airborne player reads at least 1.0). The movement spread is
`walk_spread * ratio`, rising at once and falling linearly, so it closes from `walk_spread` to nothing in
`settle_seconds`. Each round that leaves adds `per_shot` of fire spread (`Accuracy::fired`, called from
`release_round` after the direction is drawn, so a burst's first shot is unaffected), up to `fire_cap`; it falls
at `fire_cap / settle_seconds`, separately from the movement term. Shipped, a shot adds more than the rifle's
6-tick cooldown sheds, so a rapid burst widens. `Accuracy::spread(stance, tuning)` gives the half-angle,
`min(movement + fire, total_cap)` times `AccuracyTuning::cone_scale(stance)`: the stance scales the capped cone,
not its parts, so a prone cone never exceeds `total_cap * prone_cone_scale`, and a settled player (no movement or
fire spread) has no cone in any stance. `SearchlightSim::player_spread` passes it the stance the body last came to
rest in (`settled_stance`, updated in `step_accuracy` on a tick where the engine's `from` and `stance` agree). The
cone therefore tightens once a stance leg has settled, never ahead of it, and a leg turned back (or a press held
back in the air) leaves it at the last settled stance's scale; the crosshair gap and the shot's scatter read the
same value. On a pull, `SearchlightSim::scattered` draws two values from the `searchlight.player_spread`
`SimRng` stream and `disc_offset` turns them into a point uniform in a disc of radius `tan(spread)`, applied along
the right and up of `aim_basis` (shared with enemy aim error); a spread of zero leaves along the view and draws
nothing. Both the round and the `simple` ray use the scattered direction.
