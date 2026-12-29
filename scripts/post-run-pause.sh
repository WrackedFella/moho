#!/usr/bin/env bash
# Posts the pause a run could not, because the action's token expired after an hour
# (`gh-shim.sh` recorded it). Only on the run's own work item.
#
# Reads ISSUE, GITHUB_REPOSITORY, GH_TOKEN (the job's) and GH_SPOOL.
set -euo pipefail

: "${ISSUE:?}" "${GITHUB_REPOSITORY:?}"
record=${GH_SPOOL:?}/pause-$ISSUE
[[ -s $record ]] || exit 0

gh issue comment "$ISSUE" --repo "$GITHUB_REPOSITORY" --body-file "$record"
gh issue edit "$ISSUE" --repo "$GITHUB_REPOSITORY" --add-label agent-paused
echo "post-run pause: posted on #$ISSUE"
