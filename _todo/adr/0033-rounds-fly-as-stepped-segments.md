# 0033 — Rounds fly as stepped segments

**Status:** Proposed; amends [0015](0015-fps-rules-are-a-platform-free-crate.md) §3

## Context

[0015](0015-fps-rules-are-a-platform-free-crate.md) §3 resolves every shot through one
hitscan path. FPS-F15 makes a shot a round that takes time to arrive and falls over
distance ([#754](https://github.com/WrackedFella/moho/issues/754)). The simulation stays
network-ready ([0011](0011-simulation-stays-network-ready.md)): rounds are a function of
prior state and commands.

## Decision

1. A round is a `Flight` (position, velocity) plus its `Ballistics` (muzzle velocity, drag),
   in `searchlight_rules::ballistics`, platform-free and serialisable.
2. A step is `v' = v * max(0, 1 - drag * dt) - Y * gravity * dt`, `p' = p + v' * dt`, using
   correctly rounded IEEE operations only (no `sin`, `cos`, `powf`), so replays are exact on
   one platform. Gravity is `STANDARD_GRAVITY` times a `GravityScale`; the scale moves
   rounds only, never the world.
3. The sim steps each round once a tick, after the world and lean and before weapon actions,
   and casts the segment from the old to the new position through the one shot path
   (`resolve_shot`). A hit lands on the tick the segment reaches it; a near miss counts on
   the segment it passes, once per round per enemy.
4. A round ends when it strikes anything, falls to `MIN_SPEED` or below, or leaves the
   `FlightBounds` (the level's mesh box grown by a margin). A restart clears rounds in
   flight; rounds are not saved.
5. *Simple*, a tester control, brings back hitscan for the player's shots, with the bounds'
   diagonal as the range.
6. Until enemy rounds land ([#756](https://github.com/WrackedFella/moho/issues/756)),
   enemy shots stay one ray, so 0015 §3's "every shooter" holds only for the player.

## Consequences

- The integrator lives in the rules crate, so mutation testing covers it and enemies and
  ricochet reuse it unchanged.
- A hit test reads a hit on a later tick; `Feedback::Hit` carries the strike point.
- Cross-platform replays still depend on `first_person_view`'s `sin`/`cos` and rapier's
  casts, as today's shots do.
