#!/usr/bin/env bash
# Work-progress snapshot for the dashboard (D0068 in claude-skills): what is running, paused,
# waiting on a person, in review and recently done, derived from labels, PRs, reviews and
# runs. No spend, no board Status (the Actions token cannot read the user Project), no secrets.
#
#   progress.sh gather         prints the facts as JSON (needs gh, jq, GH_REPO)
#   progress.sh build <facts>  prints progress.json from the facts; pure, tested by `just progress-test`
#
# Schema 1 is the product; the page is a view of it. Item `state`, in precedence order:
#   needs_human  `needs-human` on the issue or its PR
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
    local since issues prs runs pr_rows='[]' n sha checks reviews
    since=$(date -u -d "-${DONE_DAYS} days" +%Y-%m-%dT%H:%M:%SZ)
    issues=$(gh api "repos/$GH_REPO/issues?state=all&since=$since&per_page=100" --paginate \
        --jq '.[] | select(.pull_request | not) | {number, title, state, html_url, closed_at, updated_at, state_reason, labels: [.labels[].name]}' | jq -s .)
    prs=$(gh api "repos/$GH_REPO/pulls?state=all&sort=updated&direction=desc&per_page=50" \
        --jq '.[] | select(.state == "open" or .merged_at != null) | {number, title, html_url, draft, state, merged_at, updated_at, body, sha: .head.sha, base: .base.ref, labels: [.labels[].name]}' | jq -s .)
    for n in $(jq -r '.[] | select(.state == "open") | .number' <<<"$prs"); do
        sha=$(jq -r --argjson n "$n" '.[] | select(.number == $n) | .sha' <<<"$prs")
        checks=$(gh api "repos/$GH_REPO/commits/$sha/check-runs?per_page=100" \
            --jq '[.check_runs[] | {name, status, conclusion}]')
        reviews=$(gh api "repos/$GH_REPO/pulls/$n/reviews?per_page=100" \
            --jq '[.[] | select(.body | startswith("Verdict:")) | {submitted_at, commit_id, body}]')
        pr_rows=$(jq --argjson n "$n" --argjson c "$checks" --argjson r "$reviews" \
            '. + [{number: $n, checks: $c, reviews: $r}]' <<<"$pr_rows")
    done
    runs=$(gh api "repos/$GH_REPO/actions/workflows/claude.yml/runs?per_page=40" \
        --jq '[.workflow_runs[] | select(.conclusion != "skipped") | {display_title, status, conclusion, html_url, run_started_at}]')
    jq -n --arg now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg repo "$GH_REPO" --argjson issues "$issues" \
        --argjson prs "$prs" --argjson pr_extra "$pr_rows" --argjson runs "$runs" \
        '{now: $now, repo: $repo, issues: $issues, prs: $prs, pr_extra: $pr_extra, runs: $runs}'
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
                needs_human: ($p.labels | index("needs-human") != null), ci: ci($x.checks),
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
           open_prs_without_issue: [$open_prs[] | select(.closes | length == 0)]}
    ' "$1"
}

case "${1:-}" in
    gather) gather ;;
    build) build "${2:?facts file}" ;;
    *) sed -n '2,19p' "$0" >&2; exit 2 ;;
esac
