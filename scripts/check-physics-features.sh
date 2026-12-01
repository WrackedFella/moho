#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# which the bit-for-bit replay depends on: without it, float results may differ across
# platforms. Names each crate that lacks it. MOHO_PHYSICS_METADATA names a file holding
# `cargo metadata --format-version 1` output to read instead of running cargo (the
# self-tests point it at fixtures).
set -euo pipefail

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata=$(<"$MOHO_PHYSICS_METADATA")
else
    metadata=$(cargo metadata --format-version 1 --locked)
fi

missing=$(jq -r '
    (reduce .packages[] as $p ({}; .[$p.id] = $p.name)) as $names
    | . as $root
    | ["rapier3d", "parry3d"][] as $crate
    | [$root.resolve.nodes[] | select($names[.id] == $crate)] as $resolved
    | select(
        ($resolved | length == 0)
        or any($resolved[]; (.features | any(. == "enhanced-determinism")) | not))
    | $crate' <<<"$metadata")

if [[ -n "$missing" ]]; then
    while IFS= read -r crate; do
        echo "physics-features: $crate does not enable enhanced-determinism" >&2
    done <<<"$missing"
    exit 1
fi
echo "physics-features: OK"
