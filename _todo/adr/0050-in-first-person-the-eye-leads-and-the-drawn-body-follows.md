# 0050 — In first person the eye leads and the drawn body follows

**Status:** Accepted (Justin, 2026-12-27); amends [0046](0046-a-characters-view-is-read-from-its-posed-body.md): rules 1 and 2 gain an exception

**Applies to:** `searchlight/src/fp_body/**`, `searchlight/src/game/staging.rs`, `searchlight/src/player.rs`, `searchlight/src/lean.rs`

## Context

[ADR-0046](0046-a-characters-view-is-read-from-its-posed-body.md) reads a character's eye from its posed body, for the view and for the sim. Searchlight has since been designed the other way round, for control: the capsule, the eye and the weapon are the anchors and the limbs are solved to them (GDD §3.4), and the rifle hangs from the view ([#1592](https://github.com/WrackedFella/moho/issues/1592)). Its code never applied rules 1 and 2. The sim's eye is the stance's eye height plus the lean, and the first-person body is moved under it.

Applying them now would cost the control that design is for. Measured on the pinned art (v0.1.6), with the body bending up to 45° with the view and the eye offset planned in [#1271](https://github.com/WrackedFella/moho/issues/1271):

- From level to 45° down, the posed eye moves 32 cm forward and 24 cm down. From level to 45° up, it moves 41 cm back. The rifle and the start of every round would move with it.
- At 45° down it is 42 cm ahead of the capsule's centre. The capsule's radius is 40.5 cm, so the eye could pass through a wall. It is also outside the head's hit volume, so a player could see from where they can't be hit.

Alternatives:

- **Exempt only the drawn view.** The camera and the shots then have different eyes, which is what 0046 was written to prevent.
- **Move every body to its eye.** A body seen from outside then leaves the floor, or slides when its owner looks up or down.
- **Separate first-person arms.** Two sets of animations that drift apart. 0046 rejected this, and it still needs its own ADR.

## Decision

ADR-0046 stands, with one exception. A game may set a character's eye from simulation state instead of from the posed body. For such a character:

1. **The eye comes from simulation state alone:** the stance's eye height above the capsule's feet, plus offsets the sim owns, such as lean. No clip or bone moves it.
2. **There is one eye.** The view, the aim, the muzzle and enemy sight all start from it. As in 0046 rule 2, head bob, FOV and the choice of view change only what is drawn.
3. **The body drawn for its own player's first-person view may be moved or posed to fit that eye.** This is drawing only. No rule reads the result.
4. **A body drawn for any other view stands where its capsule puts it** and is never moved to meet an eye or a camera. This covers the observer view, co-op partners and enemies. A stance may raise or lower its body to rest on the ground, by a height taken from its own pose and never from the eye.
5. **A held item hangs from the eye in first person and from the body in every other view.** Both use the same held poses and the same hand work. In every view, rounds start from the sim's muzzle, which is placed from the sim's eye.

## Consequences

- Searchlight uses the exception. Flagstone's possession view may use it or follow 0046 as written. The engine's posed eye and steady eye (ENG-F56) stay available.
- The eye and the hit volumes both come from the capsule, the stance and the lean, so they move together. A player can't see from a place where they can't be hit.
- In co-op, a player's eye needs only the capsule, stance and lean. The host poses no skeleton to find it, and a guest's shots don't depend on its clips being in step with the host's.
- A partner's drawn head and drawn muzzle don't sit exactly on their eye and their shots. Level and settled, the head is within 5 cm of eye height. Aiming 45° up or down, the head is about 33 cm from the eye, and the drawn muzzle is up to about 43 cm from where the round starts. If that shows in play, the fix goes to the drawn body or the tracer, never to the eye.
- Searchlight checks the 5 cm at launch for the standing body today. The low stances need the same check.
- The view does not move forward over the chest when the player looks down, as 0046 expected. Keeping the first-person feet still is left to the game ([#1271](https://github.com/WrackedFella/moho/issues/1271)).
