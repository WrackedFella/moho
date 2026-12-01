# 0033 — Rounds fly as stepped segments: one cast per tick along a rules-side integrator

**Status:** Proposed; amends [0015](0015-fps-rules-are-a-platform-free-crate.md) §3

## Context

[ADR-0015](0015-fps-rules-are-a-platform-free-crate.md) §3 has a shot resolve as a ray, a
surface tag, a part and a rule call, all in the tick it is fired. The FPS now wants a round
that takes time to arrive and falls over distance (FPS-F15). Later cards add enemy rounds that
lead the player (#756) and ricochet (#757). All of them need the same flight maths, and the
maths must replay exactly ([ADR-0011](0011-simulation-stays-network-ready.md)).

## Decision

1. **The integrator lives in `searchlight_rules::ballistics`.** `Ballistics` (muzzle velocity,
   drag), `Flight` (position, velocity), `GravityScale` and `FlightBounds` are plain,
   serialisable, platform-free data. The cast stays in `searchlight`, behind
   `round::step_round`, so the maths is mutation-tested headless and every later shooter reuses
   it unchanged.
2. **Correctly rounded IEEE operations only.** A step is `v' = v * max(0, 1 - drag * dt) - Y *
   gravity * dt` and `p' = p + v' * dt`: additions, subtractions and multiplications, no
   `sin`, `cos`, `powf` or fused multiply-add. One platform replays exactly; across platforms a
   replay still depends on `first_person_view` and the physics casts, as hitscan shots do.
3. **A round is cast as a segment each tick.** `step_round` steps the flight once and casts the
   ray from the old position to the new one through `resolve_shot`, so a round cannot tunnel
   through a wall however fast it flies. The step ends at the strike point or the new position.
   A near miss is counted on that segment, once per round per enemy, on the tick the round
   passes, and a part strike lands its hit with the position the shooter fired from.
4. **Tick order.** Enemies perceive and move, the player moves, the world steps, lean blends,
   **rounds in flight step**, weapon actions run (a pull adds a round, which first steps on the
   next tick), enemies fire, dead enemies leave. A dead player freezes the arena, rounds
   included.
5. **A round ends** when it strikes anything, falls to or below `MIN_SPEED` (100 m/s), or
   leaves the flight bounds: the level's meshes grown by 100 m. A restart rebuilds the sim with
   no rounds. Rounds in flight are not saved.
6. **Simple keeps hitscan for the player.** With Simple on, a pull casts one ray as far as the
   bounds' diagonal and lands at once. Simple is a host level kept across launches; the gravity
   scale on rounds is a session level, 1 at every launch, and never changes the world's gravity.

## Consequences

- A hit lands on the tick the round arrives, not the tick it is fired; tests that read a hit
  on the firing tick tick on until it lands.
- Cost: one ray a tick per round in flight plus one point-to-segment test per enemy.
  Estimated, not measured; measure once every enemy fires rounds (#756).
- Interim: until #756, enemy shots stay one ray with `sight_range`, so the "every shooter"
  of ADR-0015 §3 holds only for the player.
- `RifleDef.range` is gone; a round's reach comes from its muzzle velocity and drag, and its
  definition is checked at load.
- Damage by arrival speed (#755), ricochet (#757) and tracers (#758) build on `Flight` and
  `step_round` without changing them.
