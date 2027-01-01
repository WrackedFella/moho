# 0051 — A game carries a character one tick at a time

**Status:** Accepted (Justin, 2027-01-01); amends [0022](0022-character-changes-are-tick-input.md): rule 2 gains an exception

**Applies to:** `moho_physics/src/movement.rs`, `searchlight/src/sim/movement.rs`

## Context

Searchlight needs ladders, vaults, climbs and slides
([#1757](https://github.com/WrackedFella/moho/issues/1757)). Each takes a character off walking and
falling for a while and then hands it back. [ADR-0022](0022-character-changes-are-tick-input.md)
rule 2 keeps every movement rule in the engine's step, and a ladder or a vault is a rule another
game would replace, so it doesn't belong in the engine.

The open question was where a running move lives. Three ways were weighed:

- **The step runs a saved move** (start, goal, times), as Half-Life 2 and Unreal do. A ladder has
  no goal or end time, and a vault needs a curve, a point of no return and a stop rule, so the
  engine would gain a part for each move. The game would still keep its own copy of the move, for
  the weapon, the stamina, the sound and the hands. Every new move would change the
  character record that a save holds.
- **Settings and queued velocities, as today.** Four settings at 0 and a queued velocity each tick
  do work. But a character that leaves the ground moving forward faster than up is pulled back
  onto it, and a held jump adds a full jump.
- **The command carries the tick's velocity,** and the game keeps the move.

The first way is usually chosen so that a client can predict the move from the step alone. That
doesn't hold here: a client already has to run its game's rules, because speed, stamina, load and
stance are worked out by the game before every step.

## Decision

1. **A running move is the game's simulation state.** Which move runs, its path, its timing and
   when it ends are plain data in the line's state root
   ([ADR-0040](0040-a-loaded-save-plays-on-as-if-never-saved.md) rule 3), advanced only by the
   tick. A move starts only from the tick's command and simulation state.
2. **The game carries a character by putting a velocity in its command for the tick.** On that
   tick the velocity replaces the character's own, and walking, jumping, friction, acceleration
   and gravity don't run. This is the exception to ADR-0022 rule 2. A command without one walks
   and falls as before, starting from the velocity the character has.
3. **The step still moves the body.** Collision, impacts, look, stance and lean run on a carried
   tick, and a stance change keeps the feet still. Nothing turns collision off, and a game never
   uses a teleport to travel.
4. **The engine knows no kinds of move.** A new move is game code. What the engine may add is what
   any move needs, such as asking whether a character would fit.
5. **No spot is reserved for a move.** Two characters heading for one spot meet and stop. A move
   that is stopped short is ended by its game.

## Consequences

- The saved character record doesn't change, so no save version moves. The game's move is saved
  beside it, and a save, a replay or a co-op correction takes the two together.
- In co-op, a client predicts its own character by running its game's tick, not the step alone.
  How a correction reaches it stays with the netcode ADR.
- A game's rule that works out a path uses `moho_core::sim_math` for its transcendentals
  ([ADR-0043](0043-simulation-transcendentals-come-from-one-libm-source.md)).
- A queued knockback has no effect on a carried character. Whether a hit ends the move is the
  game's rule.
- A slide needs none of this: it is walking with friction and acceleration at 0 from a set speed.
  It follows slopes and steps, and falls off a ledge.
- Cost: two games with the same ladder would each write it. If that happens, the shared part moves
  into the engine by its own ADR.
- Not decided here: swimming and running along walls, and moves on something that itself moves.
