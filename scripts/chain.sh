#!/usr/bin/env bash
# Decides which queued work items start next, for chain.yml (D0027-D0030 in claude-skills).
# A work item labelled `agent-queued` is approved and waits for every item blocking it
# (`blocked by`) to close; this script picks the ones that may start now.
#
#   chain.sh gather            prints the facts as JSON (needs gh, GH_REPO; AGENT_MAX_RUNS;
#                              CHAIN_ENDED, the id of a Claude run to leave out)
#   chain.sh decide <facts>    prints one tab-separated line per queued item, oldest first:
#                                start   <n>  -      <why>
#                                wait    <n>  <key>  <why>
#                                comment <n>  <key>  <text to post once>
#   chain.sh footprint         prints the Footprint paths of an issue body read from stdin
#   chain.sh shared [file]     prints the `Shared wiring files` of CLAUDE.md (or of `file`)
#
# A queued item whose tech-spec Footprint (the backticked paths in its `### Footprint`
# list, any number per line) names a path that an open PR into `dev` changes is held until that PR merges or
# closes, so it starts on a `dev` that already carries the change (D0054). Paths under
# `wiki/` and `_todo/` do not count: shared wiki pages change by proposal (D0055).
# The same hold applies against the Footprints of items whose run is in flight with no PR
# yet, and of items started earlier in the same pass, so two overlapping items never start
# together. A Footprint path `x.rs` also covers `x/**`, so it survives a file becoming a folder.
# A file in CLAUDE.md's `Shared wiring files` is never an overlap in any of these holds
# (D0124). Entries are exact paths; one that is not an existing file is ignored, so it holds.
#
# Slots: `AGENT_MAX_RUNS` counts unattended runs, one per work item. A run of an item that
# is `agent-paused` or already has an open PR into `dev` (`Closes #<n>`) holds no slot: it
# is waiting for a person or only handing over to PR review. Items start by board
# priority (`priority=P0` first; no priority last), then issue number.
#
# `decide` is pure, so the rules are tested against fixtures (`just chain-test`). A
# `comment` line is printed only while the item has no comment carrying the key's marker
# (`<!-- chain: <key> -->`), so each stop is reported once.
set -euo pipefail

cd "$(dirname "${BASH_SOURCE[0]}")/.."

QUEUE=agent-queued

# jq: every backticked path in the list lines of an issue body's `### Footprint` section,
# outside wiki/ and _todo/. A list line is a bullet or its indented continuation. Code
# spans are paired before the ones holding a space are dropped, so a span like `A { b }`
# can't turn the text between two spans into a path.
FOOTPRINT_JQ='def footprint: (. // "") | split("\n")
    | reduce .[] as $l ({on: false, p: []};
        if ($l | test("^#+ +Footprint")) then .on = true
        elif ($l | test("^#")) then .on = false
        elif .on and ($l | test("^([-*] |[ \t]+[^ \t])")) then
            .p += [$l | scan("`([^`]*)`") | .[0] | select(test("^[^ ]+$"))]
        else . end)
    | .p | map(rtrimstr("/") | select(test("[/.]")) | select(test("^(wiki|_todo)/") | not));'

# The backticked entries on the setting's own line that name an existing file.
shared() {
    { sed -n 's/^- \*\*Shared wiring files:\*\*//p' "$1" | grep -o '`[^`]*`' || true; } \
        | tr -d '`\r' | while IFS= read -r p; do
            if [ -f "$p" ]; then printf '%s\n' "$p"; fi
        done
}

gather() {
    : "${GH_REPO:?}"
    local items='[]' n issue blockers markers active
    for n in $(gh api "repos/$GH_REPO/issues?labels=$QUEUE&state=open&per_page=100" --paginate \
        --jq '.[] | select(.pull_request | not) | .number'); do
        issue=$(gh api "repos/$GH_REPO/issues/$n")
        blockers=$(gh api "repos/$GH_REPO/issues/$n/dependencies/blocked_by" --paginate \
            --jq '.[] | {number, state, state_reason, labels: [.labels[].name]}' | jq -s .)
        markers=$(gh api "repos/$GH_REPO/issues/$n/comments" --paginate \
            --jq '.[].body | scan("<!-- chain: ([a-z-]+) -->") | .[0]' | jq -R . | jq -s 'unique')
        items=$(jq --argjson i "$issue" --argjson b "$blockers" --argjson m "$markers" "$FOOTPRINT_JQ"'. + [{
            number: $i.number,
            footprint: ($i.body | footprint),
            labels: [$i.labels[].name],
            priority: ((($i.body // "") | capture("<!-- board:[^>]*\\bpriority=P(?<p>[0-9]+)") | .p | tonumber) // null),
            eligible: ((($i.body // "") | capture("<!-- board:[^>]*\\beligible=(?<e>[a-z]+)") | .e) // null),
            open_blockers: $i.issue_dependencies_summary.blocked_by,
            blockers: $b,
            markers: $m
        }]' <<<"$items")
    done
    # Unattended runs in flight: card runs (named `Claude #<issue>` by claude.yml's run-name;
    # a run sleeping for the usage-limit reset counts) and eval replays, which share the
    # subscription's usage window. `active` holds the runs tied to no issue.
    local active=0 runs='[]' status wf t r
    for status in queued in_progress; do
        for t in $(gh api "repos/$GH_REPO/actions/workflows/claude.yml/runs?status=$status&per_page=100" \
            --jq '.workflow_runs[] | select((.id | tostring) != env.CHAIN_ENDED) | (.display_title | capture("^Claude #(?<n>[0-9]+)$").n) // "-"'); do
            if [ "$t" = - ]; then
                active=$((active + 1))
            else
                r=$(gh api "repos/$GH_REPO/issues/$t" | jq "$FOOTPRINT_JQ"'{issue: .number, labels: [.labels[].name], footprint: (.body | footprint)}')
                runs=$(jq --argjson r "$r" '. + [$r]' <<<"$runs")
            fi
        done
        active=$((active + $(gh api "repos/$GH_REPO/actions/workflows/orchestrate-eval.yml/runs?status=$status&per_page=1" --jq .total_count)))
    done
    # Open PRs into `dev` and the files each changes.
    local prs='[]' f c
    for n in $(gh api "repos/$GH_REPO/pulls?state=open&base=dev&per_page=100" --paginate --jq '.[].number'); do
        f=$(gh api "repos/$GH_REPO/pulls/$n/files" --paginate --jq '.[].filename' | jq -R . | jq -s .)
        c=$(gh api "repos/$GH_REPO/pulls/$n" --jq '[(.body // "") | scan("(?i)closes #([0-9]+)") | .[0] | tonumber]')
        prs=$(jq --argjson n "$n" --argjson f "$f" --argjson c "$c" '. + [{number: $n, files: $f, closes: $c}]' <<<"$prs")
    done
    local wiring
    wiring=$(shared CLAUDE.md | jq -R . | jq -s .)
    jq -n --argjson shared "$wiring" --argjson items "$items" --argjson prs "$prs" --argjson active "$active" --argjson runs "$runs" --arg cap "${AGENT_MAX_RUNS:-1}" \
        '{cap: ($cap | tonumber? // 1), active: $active, runs: $runs, prs: $prs, items: $items, shared: $shared}'
}

decide() {
    jq -r '
        def line($a; $n; $k; $why): [$a, ($n | tostring), $k, $why] | join("\t");
        # A stop is reported once: a comment while the marker is missing, then a wait.
        def stop($n; $markers; $k; $text):
            if ($markers | index($k)) then line("wait"; $n; $k; "reported") else line("comment"; $n; $k; $text) end;
        # The open PRs that change a path in a Footprint: the path itself, a file
        # under it, or a `*` glob match.
        def globre: gsub("\\."; "\\.") | gsub("\\*\\*"; "\u0001") | gsub("\\*"; "[^/]*") | gsub("\u0001"; ".*") | "^" + . + "$";
        # Path $p covers $f: equal, under it, a glob match, or, for `x.rs`, under `x/`.
        def covers($p; $f):
            $f == $p or ($f | startswith($p + "/"))
            or ($p | endswith(".rs") and ($f | startswith(($p | rtrimstr(".rs")) + "/")))
            or ($p | contains("*") and ($f | test($p | globre)));
        # Whether the file, or the narrower path, where two paths meet is a shared wiring file.
        def wiring($m; $shared): $shared | index([$m]) != null;
        def hits($i; $prs; $shared):
            [$prs[] | . as $pr
             | ([$i.footprint[] | . as $p
                 | $pr.files[] | . as $f
                 | select(covers($p; $f) and (wiring($f; $shared) | not))]
                | unique) as $h
             | select(($h | length) > 0) | {number, files: $h}];
        # The paths of $a and $b that cover one another, as `a`, or `a` and `b` when they differ.
        def overlap($a; $b; $shared):
            [$a[] | . as $x | $b[] | . as $y
             | select(covers($x; $y) or covers($y; $x))
             | select(wiring(if covers($x; $y) then $y else $x end; $shared) | not) | if $x == $y then $x else "\($x) and \($y)" end] | unique;
        # Running items with no PR yet: the items whose runs hold a slot, with their Footprints.
        def live($runs; $prs):
            [$runs[] | . as $r | select(($r.labels | index("agent-paused") | not)
                and ([$prs[].closes[]?] | index($r.issue) | not))];
        .cap as $cap
        | (.prs // []) as $prs
        | (.shared // []) as $shared
        # Runs of items that wait for a person or already have a PR hold no slot.
        | live(.runs // []; $prs) as $live
        | ($live | map(.issue) | unique | length) as $held
        | ([$cap - .active - $held, 0] | max) as $free
        | reduce (.items | sort_by(.priority // 99, .number))[] as $i ({out: [], free: $free, claimed: []};
            ($i.blockers | map(select(.state == "closed" and .state_reason != "completed")) | map("#\(.number)")) as $dropped
            | ($i.blockers | map(select(.state == "open" and ((.labels // []) | index("agent-paused"))) | "#\(.number)")) as $paused
            | ([$live[] | select(.issue != $i.number) | . as $r
                | {number: $r.issue, paths: overlap($i.footprint; $r.footprint // []; $shared)} | select((.paths | length) > 0)] | first) as $run
            | ([.claimed[] | select(overlap($i.footprint; .paths; $shared) | length > 0)] | first) as $c
            | if ($i.labels | index("agent-paused")) then .out += [stop($i.number; $i.markers; "paused";
                  "This item is paused for a human answer. The chain waits for a comment starting with `Resume`.")]
              elif ($i.labels | index("agent-ready")) then .out += [line("wait"; $i.number; "running"; "already agent-ready")]
              elif ($i.labels | index("needs-human")) then .out += [line("wait"; $i.number; "needs-human"; "labelled needs-human")]
              elif $i.eligible == "no" then .out += [stop($i.number; $i.markers; "human-driven";
                  "The chain stops here: this item is human-driven (`eligible=no`). Run it in a session; the chain continues when it closes.")]
              elif ($i.open_blockers // 1) > 0 then .out += [
                  if ($paused | length) > 0 then stop($i.number; $i.markers; "blocker-paused";
                      "The chain waits here: blocker \($paused | join(", ")) is paused for a human answer. A comment starting with `Resume` on it lets the chain continue.")
                  else line("wait"; $i.number; "blocked"; "\($i.open_blockers // "unknown") open blocker(s)") end]
              elif ($dropped | length) > 0 then .out += [stop($i.number; $i.markers; "blocker-dropped";
                  "The chain stops here: blocker \($dropped | join(", ")) closed without completing. A person decides whether this item still runs; remove the dependency to let it start.")]
              elif (hits($i; $prs; $shared) | length) > 0 then
                  (hits($i; $prs; $shared)) as $h
                  | .out += [stop($i.number; $i.markers; "footprint";
                      "The chain holds this item: open PR #\($h[0].number) changes \($h[0].files | join(", ")) from its Footprint. It starts when that PR merges or closes.")]
              elif $run != null then
                  .out += [stop($i.number; $i.markers; "footprint";
                      "The chain holds this item: #\($run.number) is running and its Footprint overlaps \($run.paths | join(", ")). It starts when that run ends.")]
              elif $c != null and .free > 0 then
                  .out += [line("wait"; $i.number; "footprint"; "Footprint overlaps #\($c.number), started in this pass")]
              elif .free > 0 then .out += [line("start"; $i.number; "-"; "no open blocker")] | .free -= 1
                  | .claimed += [{number: $i.number, paths: $i.footprint}]
              else .out += [line("wait"; $i.number; "cap"; "run cap reached (\($cap))")]
              end)
        | .out[]
    ' "$1"
}

case "${1:-}" in
    gather) gather ;;
    decide) decide "$2" ;;
    footprint) jq -Rrs "$FOOTPRINT_JQ"'footprint[]' ;;
    shared) shared "${2:-CLAUDE.md}" ;;
    *) echo "usage: $0 gather | decide <facts.json> | footprint | shared [file]" >&2; exit 2 ;;
esac
