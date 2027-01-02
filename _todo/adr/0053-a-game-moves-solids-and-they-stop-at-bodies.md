# 0053 — A game moves solids, and they stop at bodies

**Status:** Accepted (Justin, 2027-01-02); extends [0012](0012-engine-crate-map-for-m2.md): seam 4 (physics queries) also takes solids the game moves

**Applies to:** `moho_physics/src/world/mover.rs`

## Context

Searchlight needs doors that swing, stop at whoever stands in the way and let the person pulling
them through ([#1946](https://github.com/WrackedFella/moho/issues/1946)). The physics world holds
level geometry that never moves, characters, and loose objects that only the solver moves. None of
them is a door.

Two ways were weighed:

- **A hinged body that the physics solver swings.** A push or a shot would swing it by itself. But a
  character is not a solver body, so the door and the character would each have to be told about the
  other anyway. A loaded save would not play on exactly, because the solver's own state is not saved
  ([ADR-0040](0040-a-loaded-save-plays-on-as-if-never-saved.md) rule 6). And how a kicked door slows
  down would be tuned through the solver's numbers.
- **A solid the game moves.** The game works out the angle and the engine carries the door there. A
  door, a gate and a hatch are then one thing to the engine.

## Decision

1. **The game owns the motion.** Each tick it gives a mover, a solid it named, the pose to go to.
   Speed, slowing down, locks and limits are the game's simulation state. The engine knows no hinges
   and no kinds of door.
2. **A mover has one pose.** From the call on, rays, characters and the room query meet it there, in
   the same tick. Nothing reads an older or a smoothed one.
3. **A mover never pushes a character.** It stops short, and the game is told how far it got and who
   stopped it. A loose object heavier than the game allows stops it in the same way, and a lighter
   one is pushed. Level geometry and other movers don't stop it.
4. **The game may name one character a move passes through.** That character is not moved and can
   walk while inside the mover. The mover is solid to them again once they are clear of it.
5. **A mover is saved as its pose and the characters it still lets through,** under the game's own
   ids. Its shape and tag are given again on load, like level geometry.

## Consequences

- Sliding doors, gates and hatches need no engine work. A door that a body or a shot should swing is
  a game rule that changes the game's own speed, or a new request.
- A mover that rises under a character stops, so it is not a lift yet. Carrying a character is ENG-F34's
  next slice. It adds something the game asks for on a move, and rule 3 stands for every other move.
- A game moves its solids before its characters in a tick. In the other order nothing overlaps
  either, but a character reacts to a door one tick later.
- The saved character record doesn't change, and a mover adds no id sequence to save.
- A game can move a door through a wall or another door. Keeping it on its path is the game's job.
- Cost: every game writes its own swing. It is one number, lowered a little each tick.
