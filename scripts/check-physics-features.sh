#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d both include
# enhanced-determinism, which keeps the simulation bit-for-bit reproducible across
# platforms. Names each crate that is missing the feature or absent from the resolve. If
# MOHO_PHYSICS_METADATA names a file, it is read as the `cargo metadata` output instead of
# running cargo (the self-tests point it at fixtures).
set -euo pipefail

feature="enhanced-determinism"

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(<"$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1 --locked)"
fi

failed=0
for crate in rapier3d parry3d; do
    status="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        ([.packages[] | select(.name == $crate) | .id]) as $ids
        | [.resolve.nodes[] | select(.id as $id | $ids | index($id))] as $nodes
        | if ($nodes | length) == 0 then "absent"
          elif ($nodes | all(.features | index($feature))) then "ok"
          else "missing" end
    ' <<<"$metadata")"
    case "$status" in
        ok) ;;
        absent) echo "physics features: $crate is not in the resolved dependencies" >&2; failed=1 ;;
        *) echo "physics features: $crate does not enable $feature" >&2; failed=1 ;;
    esac
done

if [[ "$failed" -ne 0 ]]; then
    exit 1
fi
echo "physics features: OK"
