# 0045 — The FPS rules crate takes its transcendentals from `moho_core::sim_math`

**Status:** Accepted on merge of the FPS-F22-01 [#1024](https://github.com/WrackedFella/moho/issues/1024) PR (amends [0015](0015-fps-rules-are-a-platform-free-crate.md))

**Applies to:** `searchlight_rules/**`

## Context

[ADR-0015](0015-fps-rules-are-a-platform-free-crate.md) Decision 1 says `searchlight_rules`
"depends on no engine, physics, renderer, audio or input crate", and Decision 2 makes
`searchlight` the only FPS crate that reaches the engine. [ADR-0043](0043-simulation-transcendentals-come-from-one-libm-source.md)
rule 1 says simulation code takes transcendentals from `moho_core::sim_math`, and rule 4 has
each lane migrate its own sites. The rules crate holds sim code: `accuracy::disc_offset`
(shot spread, `tan`, `sin`, `cos`), migrated by FPS-F22-01 [#1024](https://github.com/WrackedFella/moho/issues/1024).
The two accepted ADRs cannot both hold for that function.

`moho_core` sits in both the engine row and the domain (platform-free) row of
`scripts/layering.txt`: it reaches no window, GPU, physics, audio or input crate. ADR-0015's
purpose was headless, mutation-testable rules reusable by any mode; a dependency on
`moho_core` keeps all of that.

Alternatives: the rules crate calls `libm` directly (two sources of sim maths, which ADR-0043
exists to prevent, and the sim-math gate's wrapper rule no longer means one thing); the adapter
computes `tan`/`sin`/`cos` and passes them in (spreads the spread rule across two crates and
changes every caller, against ADR-0015 Decision 3's single path).

## Decision

1. `searchlight_rules` may depend on `moho_core`, and on no other engine crate. ADR-0015
   Decision 1 otherwise stands: no physics, renderer, audio, input, app, UI shell or level crate.
2. The rules crate takes transcendentals only from `moho_core::sim_math` (ADR-0043 rule 1);
   its sim files go on `scripts/sim-math.txt` like any other.
3. `searchlight` remains the only FPS crate that adapts engine results (ray hits, input,
   level markers) into rule calls; ADR-0015 Decision 2 is narrowed to that.

## Consequences

- `disc_offset` lands bit-identical on every OS, and the spread file is gate-guarded.
- The rules crate compiles `moho_core`'s dependencies (`toml`, `postcard`, `tracing`, …): longer
  clean builds of the crate, no platform reach. The layering check still keeps it off winit,
  wgpu and egui.
- A wider `moho_core` dependency (events, prefs, persistence) is allowed by this ADR but not
  invited: a rule that wants an engine type is still an adapter concern.
- `wiki/architecture/overview.md` (mermaid edge `fps --> core`, "with no engine dependency")
  and `wiki/searchlight/architecture.md` change with #1024. The ADR index lists 0015 as
  "Accepted; amended by 0033 and 0045".
