#!/usr/bin/env bash
# Fails unless rapier3d and parry3d both resolve with the `enhanced-determinism` feature in
# the workspace's resolved dependency graph. That feature keeps the physics step
# bit-for-bit reproducible across platforms, which replays and saved worlds rely on; cargo
# unifies features, so a single dependent that drops it from either crate is caught here.
# A crate present in several versions must have the feature on every version. If
# MOHO_PHYSICS_METADATA names a file, its `cargo metadata` JSON is read instead of running
# cargo (the justfile self-tests point it at fixtures).
set -euo pipefail

feature="enhanced-determinism"
crates=(rapier3d parry3d)

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(cat "$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1)"
fi

failed=0
for crate in "${crates[@]}"; do
    ok="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        (reduce .packages[] as $p ({}; .[$p.id] = $p.name)) as $names
        | [.resolve.nodes[] | select($names[.id] == $crate)] as $nodes
        | ($nodes | length > 0) and ($nodes | all(.features | index($feature) != null))
    ' <<<"$metadata")"
    if [[ "$ok" != "true" ]]; then
        echo "physics-features: $crate lacks $feature" >&2
        failed=1
    fi
done

[[ $failed -eq 0 ]] || exit 1
echo "physics-features: OK"
