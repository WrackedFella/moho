#!/usr/bin/env bash
# Fails unless rapier3d and parry3d are both resolved with the enhanced-determinism feature,
# which keeps physics results bit-identical across platforms (replays and recorded runs
# depend on it). A crate absent from the metadata fails too. Feature unification means
# enabling it on rapier3d turns it on for parry3d; this check catches that chain breaking.
# If MOHO_PHYSICS_METADATA names a file, it is read instead of running
# `cargo metadata --format-version 1` (the self-tests point it at fixtures).
set -euo pipefail

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    if [[ ! -f "$MOHO_PHYSICS_METADATA" ]]; then
        echo "physics-features: metadata file '$MOHO_PHYSICS_METADATA' not found" >&2
        exit 1
    fi
    metadata="$(cat "$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1 --all-features)"
fi

failed=0
for crate in rapier3d parry3d; do
    # One line per resolved node of the crate: "true" when it has the feature, else "false".
    results="$(jq -r --arg name "$crate" '
        [.packages[] | select(.name == $name) | .id] as $ids
        | .resolve.nodes[]
        | select(.id as $id | $ids | index($id))
        | (.features | index("enhanced-determinism")) != null
    ' <<<"$metadata")"
    if [[ -z "$results" ]]; then
        echo "physics-features: $crate missing from the resolved metadata" >&2
        failed=1
    elif [[ "$results" == *false* ]]; then
        echo "physics-features: $crate lacks enhanced-determinism" >&2
        failed=1
    fi
done

if [[ $failed -ne 0 ]]; then
    exit 1
fi
echo "physics-features: OK"
