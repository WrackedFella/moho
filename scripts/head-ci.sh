#!/usr/bin/env bash
# Holds an agent merge until no CI run on the head is unfinished or failed, including one no
# ruleset requires, such as the run on all three OSes. pr-review.yml's Merge step runs it
# from the default branch.
#
#   head-ci.sh wait <sha>      waits for the runs, then judges them (needs gh, GH_REPO)
#   head-ci.sh judge <runs>    judges the workflow-runs API JSON
#
# Both exit 0 when nothing holds the merge, else print one line per reason and exit 1. Of
# each event's runs only the newest counts, and a cancelled or skipped run never does, so a
# superseded run cannot hold a pull request for good.
#
# HEAD_CI_TIMEOUT is the longest wait in seconds (the merge token lives an hour), and
# HEAD_CI_POLL the pause between reads.
set -euo pipefail

judge() {
    local why
    why=$(jq -r '
        [.workflow_runs[] | select(.conclusion != "cancelled" and .conclusion != "skipped")]
        | group_by(.event) | map(max_by(.id)) | .[]
        | if .status != "completed" then "CI run \(.html_url) is unfinished"
          elif (.conclusion | IN("failure", "timed_out", "startup_failure")) then "CI run \(.html_url) ended \(.conclusion)"
          else empty end' "$1")
    [[ -z $why ]] || { printf '%s\n' "$why"; return 1; }
}

wait_for() {
    local sha=$1 why deadline=$((SECONDS + ${HEAD_CI_TIMEOUT:-2400}))
    : "${GH_REPO:?}"
    runs=$(mktemp)
    trap 'rm -f "$runs"' EXIT
    while true; do
        if gh api "repos/$GH_REPO/actions/workflows/ci.yml/runs?head_sha=$sha&per_page=100" >"$runs"; then
            why=$(judge "$runs") && return 0
            # A failed run settles it; only unfinished ones are worth the wait.
            [[ $why != *" ended "* ]] || break
        else
            why="could not read the CI runs on $sha"
        fi
        ((SECONDS < deadline)) || break
        sleep "${HEAD_CI_POLL:-30}"
    done
    printf '%s\n' "$why"
    return 1
}

case "${1:-}" in
    wait) wait_for "$2" ;;
    judge) judge "$2" ;;
    *) echo "usage: $0 wait <sha> | judge <runs.json>" >&2; exit 2 ;;
esac
