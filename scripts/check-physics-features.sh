#!/usr/bin/env bash
# Fails unless rapier3d and parry3d are resolved with `enhanced-determinism`, which keeps
# the physics step off the platform math library. `cargo deny` can ban a feature but not
# require one, so `just deny` runs this. Prints each crate missing the feature; a crate
# resolved in several versions needs it in every one. If MOHO_PHYSICS_METADATA names a
# file, it is read as `cargo metadata --format-version 1` output instead of running cargo
# (the self-test points it at fixtures).
set -euo pipefail

feature="enhanced-determinism"
metadata="${MOHO_PHYSICS_METADATA:-}"
if [[ -n "$metadata" ]]; then
    json="$(cat "$metadata")"
else
    json="$(cargo metadata --format-version 1 --locked)"
fi

missing="$(jq -r --arg feature "$feature" '
    (reduce .packages[] as $p ({}; .[$p.id] = $p.name)) as $names
    | [.resolve.nodes[] | {name: $names[.id], ok: (.features | index($feature) != null)}] as $nodes
    | ["rapier3d", "parry3d"][] as $crate
    | select((any($nodes[]; .name == $crate) | not)
        or any($nodes[]; .name == $crate and (.ok | not)))
    | $crate' <<<"$json")"

if [[ -n "$missing" ]]; then
    while IFS= read -r crate; do
        echo "check-physics-features: $crate does not enable $feature" >&2
    done <<<"$missing"
    exit 1
fi
echo "check-physics-features: OK"
