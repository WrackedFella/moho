## wiki/architecture/overview.md
Section: the seam list sentence that names navigation (seam 11) and reflective planes (seam 12)
Add: scatter rules ([ADR-0048](../../_todo/adr/0048-scatter-is-placed-by-the-engine-from-rules-the-game-supplies.md), seam 13). A game lists rules in its `scatter.toml` (`moho_level::ScatterRule`: surface material, pieces, density, `interaction`). The engine places `none` rules at run time as cosmetic scatter near the camera. `solid`, `soft` and `loose` rules are baked into the level and read back as level data; loose pieces spawn as loose objects.
