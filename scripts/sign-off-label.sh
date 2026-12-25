#!/usr/bin/env bash
# Keeps `awaiting-sign-off` on a PR whose latest review approved it and waits only for a
# person (`Sign-off: human`). `pr-post` labels only `Route: human`, and an approve carries
# `Route: none`. The label is not `needs-human`: conflicts.yml and the fix loop read that one
# as "agent work stopped" and skip the PR, and a PR that waits only for a sign-off keeps its
# automatic conflict resolution.
#
#   sign-off-label.sh decide <verdict> <sign-off> <labelled>   print add, remove or none
#   sign-off-label.sh apply <pr> <verdict> <sign-off>          change the PR's label to match
#
# Added on an approve with `Sign-off: human`; removed once the latest review is anything else
# (a reject, or an approve with `Sign-off: agent`). Posts as GH_TOKEN; reads GH_REPO.
set -euo pipefail

LABEL=awaiting-sign-off

decide() {
    local verdict=$1 signoff=$2 labelled=$3
    if [[ $verdict == approve && $signoff == human ]]; then
        [[ $labelled == true ]] && echo none || echo add
    else
        [[ $labelled == true ]] && echo remove || echo none
    fi
}

apply() {
    local pr=$1 verdict=$2 signoff=$3 labelled
    labelled=$(gh api "repos/$GH_REPO/issues/$pr/labels" --jq "any(.[]; .name == \"$LABEL\")")
    case $(decide "$verdict" "$signoff" "$labelled") in
        add)
            gh label create "$LABEL" --color FBCA04 --description "Approved by review; waits only for a person's sign-off" 2>/dev/null || true
            gh pr edit "$pr" --add-label "$LABEL"
            echo "PR #$pr is approved and waits for a person's sign-off; labelled $LABEL." ;;
        remove)
            gh pr edit "$pr" --remove-label "$LABEL"
            echo "PR #$pr no longer waits for a sign-off; removed $LABEL." ;;
    esac
}

case ${1:-} in
    decide) shift; decide "$@" ;;
    apply) shift; apply "$@" ;;
    *) echo "usage: $0 decide <verdict> <sign-off> <labelled> | apply <pr> <verdict> <sign-off>" >&2; exit 2 ;;
esac
