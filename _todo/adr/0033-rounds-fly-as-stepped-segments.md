# 0033 — Rounds fly as stepped segments

**Status:** Proposed; amends [0015](0015-fps-rules-are-a-platform-free-crate.md) §3

## Context

ADR 0015 resolves every shot as one ray the tick it is fired. The FPS line needs a round that
takes time to arrive and falls over distance, so a far target is hit later than a near one, a
faster or less draggy round arrives sooner, and a near miss counts where the round passes.

## Decision

1. A round is a `Flight` (position, velocity) plus its `Ballistics` (muzzle velocity m/s, drag
   1/s), in `searchlight_rules::ballistics`: platform-free and serialisable like the crate's
   other rules data. The sim owns the rounds in flight; the rules crate owns the maths.
2. One step is `v' = v * max(0, 1 - drag * dt) - Y * gravity * dt`, then `p' = p + v' * dt`. It
   uses correctly rounded IEEE operations only (add, subtract, multiply, square root), so a
   replay on one platform is exact. A flight at or below `MIN_SPEED` (100 m/s) is spent.
3. Each tick a round steps once, after the world and lean and before weapon actions, so a round
   fired this tick first moves on the next. The step casts the segment from the old position to
   the new one through the one shot path (`resolve_shot`), so a fast round cannot skip a body
   and every hit still comes from the shared resolver.
4. Near misses are counted on each stepped segment, once per round per enemy. A hit applies on
   the tick the segment strikes, reported with the strike point. A round is dropped when it
   strikes anything, is spent, or leaves the flight bounds (the level box grown by a margin).
5. The gravity scale multiplies standard gravity for rounds only; it never reaches the physics
   world. *Simple* is a host level that brings back the same-tick ray, reaching across the
   bounds.
6. Rounds in flight are not saved; a restart clears them. Until enemies fire rounds, enemy
   shots stay one ray, so 0015 §3's "every shooter" holds for the player only.

## Consequences

- The integrator is mutation-tested in the rules crate; enemy rounds and ricochet reuse it.
- A round costs one ray a tick plus a point-to-segment test per enemy while it flies.
- Content must give every round a muzzle velocity and drag; a rifle no longer names a range.
