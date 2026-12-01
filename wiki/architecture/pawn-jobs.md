# Pawn jobs and routing

How an idle strategy-view pawn picks a marked block, walks to it and digs it. The domain
rules live in `flagstone_game` (`routing.rs`, `jobs.rs`); the binary carries the result out
([frame loop §4.2](frame-loop.md#42-pawn-job)).

## 1 Routing

`routing::route` is A* over standable cells of the `VoxelGrid`:

- A cell is **standable** when the cell below is solid and the feet cell plus the two above
  it are air (the capsule is 2.3 m tall).
- Moves go to the four horizontal neighbours, at the same height or one block up or down.
  Stepping up needs a fourth air cell above the current feet.
- The cost is one per step, the heuristic is Manhattan distance to the block, ties break by
  (f, g, insertion order), so one grid always gives one route.
- A search ends with `None` after `ROUTE_NODE_BUDGET` (4096) expansions. A start that is not
  standable tries the cell one above and one below (a pawn on a slope) first.

The heuristic aims at the block, not at the nearest stand cell, so the route can end a step
or two longer than the shortest.

## 2 The job

`Pawn.job` is `Job::Idle` or `Job::Mine { mark, route, next, stall }`. `jobs::step` runs once
per tick for a pawn nobody possesses:

1. **Idle:** the unclaimed marks with an exposed face are tried nearest-first (distance from
   the feet cell, ties by key order). At most `MAX_ROUTE_ATTEMPTS` (4) searches run per tick;
   the first that routes is claimed (`MineMarks::claim`), the tool slot is equipped and the
   same call goes on. With nothing reachable the action is `Wait`.
2. **Stand cell:** the goal is a standable cell within one column of the block in x and z with
   feet from one below to two above it, so a dig is always inside `MINE_REACH`.
3. **Walk:** a waypoint is reached when the feet are within `ARRIVE_RADIUS` (0.35 m,
   horizontal) of its centre; the action is `Walk { to }` for the next one. `steer` turns at
   `TURN_RATE` (one turn per second) and walks once within 60° of facing the target.
4. **Dig:** past the last waypoint the action is `Dig { block, aim }`, `aim` the centre of the
   exposed face nearest the eye. The job goes idle and the claim is released; the mark stays
   until the block is gone.
5. **Giving up:** a mark that is gone (cancelled or dug), a waypoint that is no longer
   standable, or `STALL_TICKS` (120) ticks without getting closer release the claim and idle
   the pawn. The mark stays.

## 3 Known limits

- A dig removes the block owning the surface the eye ray hits, which can be a neighbour of the
  mark; the mark then stays and the pawn digs again.
- Four unreachable marks nearer than a reachable one use every tick's route attempts, so the
  reachable one waits. Waiting and re-routing is a later card.
