#!/usr/bin/env bash
# Fails unless every resolved rapier3d and parry3d in the workspace has the
# enhanced-determinism feature, which keeps the physics step off the platform's math
# library so replays match across machines. A crate that is missing from the metadata
# fails too. If MOHO_PHYSICS_METADATA names a file, `cargo metadata` output is read from
# it when non-empty and written to it otherwise (the self-test points it at a fixture).
set -euo pipefail

feature="enhanced-determinism"
crates=(rapier3d parry3d)

cache="${MOHO_PHYSICS_METADATA:-}"
if [[ -n "$cache" && -s "$cache" ]]; then
    metadata="$(cat "$cache")"
else
    metadata="$(cargo metadata --format-version 1 --all-features)"
    [[ -n "$cache" ]] && printf '%s\n' "$metadata" >"$cache"
fi

failed=0
for crate in "${crates[@]}"; do
    # Resolved features live on resolve.nodes, keyed by package id; names come from packages.
    missing="$(jq -r --arg name "$crate" --arg feature "$feature" '
        ([.packages[] | select(.name == $name) | .id]) as $ids
        | if ($ids | length) == 0 then "not in the dependency graph"
          else
            [.resolve.nodes[] | select(.id as $id | $ids | index($id))
                | select((.features // []) | index($feature) | not) | .id]
            | if length > 0 then "lacks \($feature): " + join(", ") else empty end
          end' <<<"$metadata")"
    if [[ -n "$missing" ]]; then
        echo "physics-features: $crate $missing" >&2
        failed=1
    fi
done

if [[ $failed -ne 0 ]]; then
    echo "physics-features: rapier3d and parry3d must enable $feature" >&2
    exit 1
fi
echo "physics-features: OK"
