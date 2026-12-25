#!/usr/bin/env bash
# Work-progress snapshot for the dashboard (D0068 in claude-skills): what is running, paused,
# waiting on a person, in review and recently done, derived from labels, PRs, reviews and
# runs. No spend, no board Status (the Actions token cannot read the user Project), no secrets.
#
#   progress.sh gather         prints the facts as JSON (needs gh, jq, GH_REPO)
#   progress.sh build <facts>  prints progress.json from the facts; pure, tested by `just progress-test`
#
# `automation` lists live pr-review, conflicts and ci-fix runs (they need no person); a PR
# they work on carries their names in `automation`. A PR that needs a person stays needs_human.
# Schema 1 is the product; the page is a view of it. Item `state`, in precedence order:
#   needs_human  `needs-human` on the issue or its PR, or `awaiting-sign-off` on its PR
#   paused       `agent-paused` on the issue
#   running      a `Claude #<n>` run is queued or in progress
#   in_review    an open PR closes the issue
#   queued       `agent-queued`
#   ready        `agent-ready`
#   done         closed within DONE_DAYS
set -euo pipefail

DONE_DAYS=${DONE_DAYS:-7}

gather() {
    : "${GH_REPO:?}"
    # Parts go through files: the issue and PR lists exceed the argument-list limit.
    local since n sha t
    t=$(mktemp -d)
    trap 'rm -rf "$t"' RETURN
    since=$(date -u -d "-${DONE_DAYS} days" +%Y-%m-%dT%H:%M:%SZ)
    gh api "repos/$GH_REPO/issues?state=all&since=$since&per_page=100" --paginate \
        --jq '.[] | select(.pull_request | not) | {number, title, state, html_url, closed_at, updated_at, state_reason, labels: [.labels[].name]}' | jq -s . > "$t/issues.json"
    gh api "repos/$GH_REPO/pulls?state=all&sort=updated&direction=desc&per_page=50" \
        --jq '.[] | select(.state == "open" or .merged_at != null) | {number, title, html_url, draft, state, merged_at, updated_at, body, sha: .head.sha, base: .base.ref, labels: [.labels[].name]}' | jq -s . > "$t/prs.json"
    : > "$t/extra.jsonl"
    for n in $(jq -r '.[] | select(.state == "open") | .number' "$t/prs.json"); do
        sha=$(jq -r --argjson n "$n" '.[] | select(.number == $n) | .sha' "$t/prs.json")
        jq -n --argjson n "$n" \
            --argjson c "$(gh api "repos/$GH_REPO/commits/$sha/check-runs?per_page=100" --jq '[.check_runs[] | {name, status, conclusion}]')" \
            --argjson r "$(gh api "repos/$GH_REPO/pulls/$n/reviews?per_page=100" --jq '[.[] | select(.body | startswith("Verdict:")) | {submitted_at, commit_id, body}]')" \
            '{number: $n, checks: $c, reviews: $r}' >> "$t/extra.jsonl"
    done
    gh api "repos/$GH_REPO/actions/workflows/claude.yml/runs?per_page=40" \
        --jq '[.workflow_runs[] | select(.conclusion != "skipped") | {display_title, status, conclusion, html_url, run_started_at}]' > "$t/runs.json"
    : > "$t/auto.jsonl"
    for w in pr-review conflicts ci-fix; do
        gh api "repos/$GH_REPO/actions/workflows/$w.yml/runs?per_page=20" \
            --jq "[.workflow_runs[] | select(.status != \"completed\") | {workflow: \"$w\", status, html_url, run_started_at, pr: (.pull_requests[0].number // null)}]" >> "$t/auto.jsonl"
    done
    jq -n --arg now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg repo "$GH_REPO" \
        --slurpfile issues "$t/issues.json" --slurpfile prs "$t/prs.json" \
        --slurpfile pr_extra "$t/extra.jsonl" --slurpfile runs "$t/runs.json" \
        --slurpfile auto "$t/auto.jsonl" \
        '{now: $now, repo: $repo, issues: $issues[0], prs: $prs[0], pr_extra: $pr_extra, runs: $runs[0], automation: ($auto | add // [])}'
}

build() {
    jq -S --argjson days "$DONE_DAYS" '
        def field($body; $k): ($body | split("\n")[0:6] | map(select(startswith($k + ":"))) | first // "" | sub("^[^:]+:\\s*"; "")) ;
        def ci($c):
            if ($c | length) == 0 then "none"
            elif any($c[]; .conclusion == "failure" or .conclusion == "timed_out") then "failing"
            elif any($c[]; .status != "completed") then "pending"
            else "passing" end;
        def closes($b): [($b // "") | scan("(?i)(?:closes|fixes|resolves)\\s+#(\\d+)") | .[0] | tonumber];
        . as $f
        | ($f.pr_extra | map({key: (.number | tostring), value: .}) | from_entries) as $extra
        | ([ $f.runs[] | select(.status != "completed")
             | {issue: ((.display_title | capture("#(?<n>\\d+)")? // null) | if . then (.n | tonumber) else null end), url: .html_url, status, started_at: .run_started_at}
             | select(.issue != null) ]) as $live
        | ([ $f.prs[] | select(.state == "open")
             | . as $p | ($extra[($p.number | tostring)] // {checks: [], reviews: []}) as $x
             | ($x.reviews | map(select(.commit_id == $p.sha)) | sort_by(.submitted_at) | last) as $rv
             | {number: $p.number, title: $p.title, url: $p.html_url, draft: $p.draft, closes: closes($p.body),
                automation: [($f.automation // [])[] | select(.pr == $p.number) | .workflow],
                needs_human: ($p.labels | any(. == "needs-human" or . == "awaiting-sign-off")), ci: ci($x.checks),
                review: (if $rv then {verdict: field($rv.body; "Verdict"), route: field($rv.body; "Route"), signoff: field($rv.body; "Sign-off")} else null end),
                updated_at: $p.updated_at} ]) as $open_prs
        | ([ $f.prs[] | select(.merged_at != null) | {number, title, url: .html_url, merged_at, closes: closes(.body)} ]) as $merged
        | ($f.now | fromdateiso8601) as $now
        | [ $f.issues[]
            | . as $i
            | ($open_prs | map(select(.closes | index($i.number))) ) as $mine
            | ($live | map(select(.issue == $i.number)) | first) as $run
            | ( if $i.state == "closed" then "done"
                elif ($i.labels | index("needs-human")) or any($mine[]; .needs_human) then "needs_human"
                elif ($i.labels | index("agent-paused")) then "paused"
                elif $run then "running"
                elif ($mine | length) > 0 then "in_review"
                elif ($i.labels | index("agent-queued")) then "queued"
                elif ($i.labels | index("agent-ready")) then "ready"
                else null end ) as $state
            | select($state != null)
            | select($state != "done" or ($i.closed_at != null and (($i.closed_at | fromdateiso8601) > $now - $days * 86400)))
            | {number: $i.number, title: $i.title, url: $i.html_url, state: $state,
               labels: $i.labels, updated_at: $i.updated_at, closed_at: $i.closed_at,
               run: $run, prs: $mine,
               merged_prs: ($merged | map(select(.closes | index($i.number))))}
          ] as $items
        | {schema: 1, generated_at: $f.now, repo: $f.repo,
           counts: ($items | group_by(.state) | map({key: .[0].state, value: length}) | from_entries),
           items: ($items | sort_by(.state, -.number)),
           automation: ($f.automation // []),
           open_prs_without_issue: [$open_prs[] | select(.closes | length == 0)]}
    ' "$1"
}

case "${1:-}" in
    gather) gather ;;
    build) build "${2:?facts file}" ;;
    *) sed -n '2,19p' "$0" >&2; exit 2 ;;
esac
