# 0033 — Rounds fly as stepped segments cast through the one shot path

**Status:** Proposed; amends [0015](0015-fps-rules-are-a-platform-free-crate.md) §3

## Context

Every shot was one ray that hit on the tick it was fired. FPS-F15 makes the player's shot a round
that takes time to arrive and falls over distance. The cast, the surface tag and the rule call
must stay the one path of 0015 §3, and a recorded fight must replay exactly
([0011](0011-simulation-stays-network-ready.md)).

## Decision

1. **A round is stepped, and each step is a cast.** `searchlight_rules::Flight::step` moves a
   round by one tick under gravity and drag. `searchlight::round::step_round` casts the segment
   from the old to the new position through `resolve_shot`; the strike, the part and the rule
   call are the 0015 route unchanged. Only the ray's length and origin differ.
2. **Determinism.** The step uses only correctly rounded IEEE operations (add, subtract,
   multiply, `max`), so one platform replays exactly. Across platforms a replay still depends on
   `first_person_view` and the physics casts, as shots did before.
3. **Tick order.** Enemies perceive and move, the player moves, the world steps, the lean
   blends, rounds in flight step, weapon actions run (a pull adds a round), enemies fire, dead
   enemies leave. A round fired on a tick first steps on the next one, so no round hits on the
   tick it is fired. While the player is dead nothing steps.
4. **A round ends** when it strikes anything, falls to `MIN_SPEED` or leaves the `FlightBounds`
   box. Near misses count on each step's segment, once per round per enemy.
5. **Enemies stay hitscan** until FPS-F15-03 (#756) gives them rounds. Until then 0015 §3's
   "every shooter" holds for the player only.
6. **Rounds are not saved.** A restart clears them. Simple (hitscan for the player) is a host
   level carried on every command, and so is the gravity scale, which moves rounds only.

## Consequences

- The flight maths is rules-side and mutation-tested; enemies and ricochet reuse it unchanged.
- Cost: one cast per round in flight per tick, plus a point-to-segment test per enemy.
- `Shot::Fired` carries the round, `Kit` a table of ballistics, and `Feedback::Hit` the strike
  point.
- A recorded session replays rounds in flight exactly on one platform.
