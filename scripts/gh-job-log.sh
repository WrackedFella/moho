#!/usr/bin/env bash
# Prints the log of an Actions job: gh-job-log.sh <owner/repo> <job-id>
#
# A job that was skipped, never got a runner or lost it has no log: the API answers 404,
# which is a warning and no output. Any other failure exits non-zero, printing nothing.
#
# Job logs carry terminal escape sequences. A newer `gh` refuses to print them without
# `--allow-escape-sequences`, and an older one rejects that flag, so its help decides.
set -euo pipefail

repo=${1:?owner/repo} job=${2:?job id}
flag=()
[[ $(gh api --help) == *--allow-escape-sequences* ]] && flag=(--allow-escape-sequences)
out=$(mktemp)
trap 'rm -f "$out" "$out.err"' EXIT
# The Actions API answers 5xx under load.
for n in 1 2 3 4; do
    if gh api ${flag[@]+"${flag[@]}"} "repos/$repo/actions/jobs/$job/logs" > "$out" 2> "$out.err"; then
        cat "$out"
        exit 0
    fi
    if grep -q 'HTTP 404' "$out.err"; then
        echo "gh-job-log: job $job has no log" >&2
        exit 0
    fi
    cat "$out.err" >&2
    sleep $((n * ${GH_RETRY_SECONDS:-5}))
done
exit 1
