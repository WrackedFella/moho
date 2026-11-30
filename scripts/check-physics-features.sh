#!/usr/bin/env bash
# Fails unless the resolved features of rapier3d and parry3d include enhanced-determinism,
# which keeps rapier's step off the platform math library. `cargo deny` bans features but
# cannot require them, so the check reads `cargo metadata`. If MOHO_PHYSICS_METADATA names
# a file, the metadata is read from it instead (the self-test points it at a fixture).
set -euo pipefail

feature="enhanced-determinism"
crates=(rapier3d parry3d)

metadata="${MOHO_PHYSICS_METADATA:-}"
if [[ -n "$metadata" ]]; then
    json="$(cat "$metadata")"
else
    json="$(cargo metadata --format-version 1 --locked)"
fi

failed=0
for crate in "${crates[@]}"; do
    # One resolve node per package version; every version of the crate must carry the feature.
    missing="$(jq -r --arg crate "$crate" --arg feature "$feature" '
        [.packages[] | select(.name == $crate) | .id] as $ids
        | if ($ids | length) == 0 then "absent"
          else [.resolve.nodes[] | select(.id as $id | $ids | index($id))
                | select(.features | index($feature) | not)] | length | tostring end
    ' <<<"$json")"
    case "$missing" in
        0) ;;
        absent) echo "check-physics-features: $crate is not in the dependency graph" >&2; failed=1 ;;
        *) echo "check-physics-features: $crate lacks the $feature feature" >&2; failed=1 ;;
    esac
done

[[ $failed -eq 0 ]] || exit 1
echo "physics-features: OK"
