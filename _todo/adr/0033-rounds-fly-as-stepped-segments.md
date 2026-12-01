# 0033 — Rounds fly as stepped segments

**Status:** Accepted; amends [0015](0015-fps-rules-are-a-platform-free-crate.md) rule 3

## Context

ADR-0015 rule 3 says every shot resolves as one ray that lands on the tick it is fired. The FPS
line now wants the player's round to take time to arrive, fall under gravity and slow under
drag (FPS-F15). The rules crate must stay platform-free ([0015](0015-fps-rules-are-a-platform-free-crate.md)
rule 1) and the simulation must stay replayable from a seed and a command log
([0011](0011-simulation-stays-network-ready.md)), so the flight cannot lean on a physics engine's
own bodies or on wall-clock time.

## Decision

1. **A fired round is sim data, stepped once a tick as a cast segment.** The sim holds each
   round in flight with its position, velocity, ballistics, shooter and the targets it has
   already passed. Each tick the integrator in `searchlight_rules::ballistics` moves it, and
   the adapter casts the segment from the old position to the new one through the same shot
   path as a ray ([0015](0015-fps-rules-are-a-platform-free-crate.md) rule 3: surface tag, part,
   rule call). The cast is injected, so the rules crate holds only the maths. A round that
   strikes anything, is spent (at or below `MIN_SPEED`) or leaves the flight bounds is
   dropped.
2. **The integrator uses only correctly rounded IEEE operations.** One step is
   `v' = v * max(0, 1 - drag * dt) - Y * gravity * dt` and `p' = p + v' * dt`: multiplication,
   addition and subtraction, no fused multiply-add, no `exp`, `sin` or `pow`. The same inputs
   give the same bits on every platform that rounds correctly. Replays remain exact on one
   platform; across platforms they still depend on the view's `sin` and `cos` and on the
   physics engine's casts, as hitscan shots did.
3. **Tick order.** Enemies perceive and move, the player moves, the world steps, the lean
   blends, **rounds in flight step**, weapon actions apply (a pull adds a round), enemies fire,
   dead enemies leave. A round fired on a tick first moves on the next, so no round hits on the
   tick it is fired. A near miss counts when the segment passes an enemy, once per round per
   enemy. A hit is applied from where the shooter stood when firing.
4. **Scope of the change.**
   - A restart clears every round in flight. While the player is dead nothing steps.
   - Enemies keep their hitscan shot until enemies fire rounds too (#756); until then ADR-0015's
     "every shooter" shares one path only in the sense of rule 3's ray, not the stepped round.
   - Rounds in flight are not saved.
   - Two tester levels ride on the command like god mode: Simple restores the ray for the
     player's shot, reaching the length of the flight bounds' diagonal; a gravity scale
     multiplies standard gravity for rounds only and leaves the world's gravity alone.

## Consequences

- The maths gets mutation testing in the rules crate. Enemy rounds (#756) and ricochet (#757)
  reuse the integrator and the segment cast unchanged.
- Cost: one ray a tick per round in flight plus one point-to-segment test per enemy, to be
  measured when every enemy fires rounds.
- A content file that names a rifle `range`, or a round without `muzzle_velocity` and `drag`,
  no longer loads.
- ADR-0015 rule 3 stands for rays; the player's shot is a stepped segment unless Simple is on.
