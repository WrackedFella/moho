#!/usr/bin/env bash
# Fails unless every resolved rapier3d and parry3d in the workspace has the
# enhanced-determinism feature, which keeps the physics step off the platform math
# library. cargo deny bans features but cannot require them, hence this script. If
# MOHO_PHYSICS_METADATA names a file, `cargo metadata --format-version 1` output is read
# from it instead of running cargo (the self-test points it at a fixture).
set -euo pipefail

feature="enhanced-determinism"
crates=(rapier3d parry3d)

if [[ -n "${MOHO_PHYSICS_METADATA:-}" ]]; then
    metadata="$(cat "$MOHO_PHYSICS_METADATA")"
else
    metadata="$(cargo metadata --format-version 1 --locked)"
fi

failed=""
for crate in "${crates[@]}"; do
    # One line per resolved version of the crate: "<id> <yes|no>".
    rows="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        [.packages[] | select(.name == $crate) | .id] as $ids
        | .resolve.nodes[]
        | select(.id as $id | $ids | index($id))
        | "\(.id) \(if (.features | index($feature)) then "yes" else "no" end)"
    ' <<<"$metadata")"
    if [[ -z "$rows" ]]; then
        echo "check-physics-features: $crate is not in the resolved graph" >&2
        failed=1
        continue
    fi
    while IFS=' ' read -r id has; do
        if [[ "$has" != "yes" ]]; then
            echo "check-physics-features: $crate ($id) lacks $feature" >&2
            failed=1
        fi
    done <<<"$rows"
done

[[ -n "$failed" ]] && exit 1
echo "physics-features: OK"
