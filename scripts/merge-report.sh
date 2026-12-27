#!/usr/bin/env bash
# The private merge report: what merged, what was decided or departed from the card, and
# what waits for a person, across all lanes. A claude.ai artifact shows it; a scheduled
# session builds it here and writes it to the artifact's `report/latest` document.
#
#   merge-report.sh gather         prints the facts as JSON (needs gh, jq, GH_REPO)
#   merge-report.sh build <facts>  prints the report; pure, tested by `just merge-report-test`
#
# No comment is read. Review text is taken only from the identities pr-review.yml posts
# with, and a title or PR body only from a bot or a repository member: the repo is public.
set -euo pipefail

DAYS=${REPORT_DAYS:-7}
cd "$(dirname "${BASH_SOURCE[0]}")/.."

gather() {
    : "${GH_REPO:?}"
    local since n t page
    t=$(mktemp -d)
    trap 'rm -rf "$t"' RETURN
    since=$(date -u -d "-$DAYS days" +%Y-%m-%dT%H:%M:%SZ)
    local pick='{number, title, html_url, state, draft, merged_at, created_at, updated_at, body, author: .user.login, assoc: .author_association, labels: [.labels[].name], base: .base.ref}'
    gh api "repos/$GH_REPO/pulls?state=open&per_page=100" --paginate --jq ".[] | $pick" > "$t/prs.jsonl"
    # Newest update first, so the pages stop once one ends before the window.
    for page in 1 2 3 4 5 6; do
        gh api "repos/$GH_REPO/pulls?state=closed&sort=updated&direction=desc&per_page=50&page=$page" > "$t/page.json"
        jq -c --arg since "$since" ".[] | select(.merged_at != null and .merged_at >= \$since) | $pick" "$t/page.json" >> "$t/prs.jsonl"
        [[ $(jq -r --arg since "$since" 'length < 50 or (last.updated_at < $since)' "$t/page.json") == true ]] && break
    done
    : > "$t/extra.jsonl"
    for n in $(jq -r .number "$t/prs.jsonl"); do
        gh api "repos/$GH_REPO/pulls/$n" --jq '{number, merged_by: (.merged_by.login // null)}' > "$t/pr.json"
        gh api "repos/$GH_REPO/pulls/$n/reviews?per_page=100" \
            --jq '[.[] | {login: .user.login, submitted_at, body: (.body // "")}]' > "$t/reviews.json"
        gh api "repos/$GH_REPO/pulls/$n/files?per_page=100" --jq '[.[].filename]' > "$t/files.json"
        jq -c --slurpfile r "$t/reviews.json" --slurpfile f "$t/files.json" \
            '. + {reviews: $r[0], files: $f[0]}' "$t/pr.json" >> "$t/extra.jsonl"
    done
    gh api "repos/$GH_REPO/issues?state=open&per_page=100" --paginate \
        --jq '.[] | select(.pull_request | not) | select(any(.labels[]; .name == "agent-paused" or .name == "needs-human")) | {number, title, html_url, updated_at, assoc: .author_association, author: .user.login, labels: [.labels[].name]}' > "$t/issues.jsonl"
    gh api "repos/$GH_REPO/actions/workflows/ci.yml/runs?branch=dev&event=push&status=completed&per_page=20" > "$t/ci.json"
    scripts/merge-eligibility.sh base-ci "$t/ci.json" > "$t/devci.json"
    jq -n --arg now "$(date -u +%Y-%m-%dT%H:%M:%SZ)" --arg since "$since" --arg repo "$GH_REPO" \
        --arg non_code "$(scripts/review-gate.sh non-code-regex)" \
        --slurpfile prs "$t/prs.jsonl" --slurpfile extra "$t/extra.jsonl" \
        --slurpfile issues "$t/issues.jsonl" --slurpfile devci "$t/devci.json" \
        '{now: $now, since: $since, repo: $repo, non_code: $non_code, prs: $prs, extra: $extra, issues: $issues, dev_ci: $devci[0]}'
}

build() {
    jq -S '
        def bots: ["moho-reviewer[bot]", "github-actions[bot]", "claude[bot]"];
        def trusted: (.author as $a | bots | index($a)) != null or (.assoc | IN("OWNER", "MEMBER", "COLLABORATOR"));
        def clip: if length > 300 then .[0:297] + "..." else . end;
        def title: if trusted then (.title | clip) else "(title hidden: outside contributor)" end;
        # The item ID names the lane; a docs PR without one is placed by its commit scope.
        def lane: (.title | (capture("\\b(?<p>ENG|FPS|SG)-[FMB]?[0-9]") | .p)
                // (capture("^[a-z]+\\((?<p>engine|searchlight|flagstone)\\)") | .p) // "") as $p
            | {ENG: "Engine", engine: "Engine", FPS: "FPS", searchlight: "FPS", SG: "Strategy", flagstone: "Strategy"}[$p] // "Other";
        def field($k): (.[0:600] | capture("(?m)^" + $k + ": *(?<v>[a-z]+)") | .v) // "";
        def heading: "^\\s*(\\*\\*|#{1,4} +)?(Verdict|Blockers|Questions|Decisions|Deviations|Follow-ups|Sign-off triggers|Outside comments|Dropped|Not reviewed|Counts|Advisory|Summary|Verification|Manual verification|Risk)\\b";
        # The lines under one heading of a review or PR body, without empty or "None" lines.
        def section($name):
            [ foreach ((. // "") | gsub("\r"; "") | split("\n"))[] as $l (
                {on: false, out: null};
                if ($l | test("^---\\s*$")) then {on: false, out: null}
                elif ($l | test(heading)) then
                    {on: ($l | test("^\\s*(\\*\\*|#{1,4} +)?" + $name + "\\b")), out: null}
                else .out = (if .on then $l else null end) end;
                .out | select(. != null) | sub("^\\s*([-*]|[0-9]+\\.)\\s+"; "") | sub("^\\s+|\\s+$"; "")
                | select(. != "" and (test("^(none\\b|no \\*\\*|no declared|no outside|🤖|<!--|https://claude\\.ai)"; "i") | not))
              ) | clip ] | .[0:6];
        def review: [.reviews[] | select((.login as $l | bots | index($l)) and (.body | startswith("Verdict:")))]
            | sort_by(.submitted_at) | last;
        . as $f
        | ($f.extra | map({key: (.number | tostring), value: .}) | from_entries) as $x
        | [ $f.prs[] | . as $p | $x[$p.number | tostring] as $e | $p + $e + {review: ($e | review)} ] as $prs
        | [ $prs[] | select(.merged_at != null and .base == "dev")
            | (.review.body // "") as $b
            | {n: .number, title: title, url: .html_url, lane: lane, at: .merged_at,
               auto: (.merged_by == "moho-reviewer[bot]"),
               reviewed: (.review != null),
               decisions: ($b | section("Decisions")),
               departures: ($b | section("Deviations")),
               risk: (if trusted then (.body | section("Risk")) else [] end)} ]
          | sort_by(.at) | reverse as $merged
        | [ $prs[] | select(.state == "open" and (.draft | not))
            | (.review.body // "") as $b
            | ($b | field("Verdict")) as $v | ($b | field("Sign-off")) as $s | ($b | field("Route")) as $r
            | (if (.labels | index("needs-human")) or $r == "human" then "The review or a run stopped and needs a decision"
               elif $v == "approve" and $s == "human" or (.labels | index("awaiting-sign-off")) then "Approved; waits for your sign-off"
               elif $v == "approve" then "Approved; did not merge by itself"
               elif (.files | length) > 0 and (.files | all(test($f.non_code))) then "Text or config only; waits for your merge"
               else null end) as $kind
            | select($kind != null)
            | {n: .number, title: title, url: .html_url, lane: lane, since: (.review.submitted_at // .created_at), kind: $kind,
               why: ($b | section("Sign-off triggers")), questions: ($b | section("Questions"))} ] as $open_prs
        | [ $f.issues[]
            | {n: .number, title: title, url: .html_url, lane: lane, since: .updated_at,
               kind: (if .labels | index("agent-paused") then "Paused run; answer on the issue with a comment starting Resume" else "Issue needs a person" end),
               why: [], questions: []} ] as $issues
        | {schema: 1, generatedAt: $f.now, since: $f.since, repo: $f.repo,
           devCi: ($f.dev_ci.conclusion // "unknown"),
           waiting: (($open_prs + $issues) | sort_by(.since)),
           merged: $merged[0:200]}
    ' "$1"
}

case "${1:-}" in
    gather) gather ;;
    build) build "${2:?facts file}" ;;
    *) sed -n '2,11p' "$0" >&2; exit 2 ;;
esac
