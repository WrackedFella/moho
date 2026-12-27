#!/usr/bin/env bash
# Scoring for the orchestrate eval (.github/workflows/orchestrate-eval.yml). Every replay
# is put in one cause class, so an orchestrator defect is not counted with a planning
# conflict the orchestrator could not fix:
#   pass      gate green and the review approves
#   defect    the review rejects with no `needs-decision` blocker
#   conflict  the review rejects with a `needs-decision` blocker: the work item asks for
#             something a written rule forbids, which the plan has to settle
#   paused    the run paused with questions (a correct stop, not a failure)
#   gate-fail, no-output, unreviewed, limited (cut off by the usage limit; not scored)
# Tokens stay four counts per model, never summed across models or kinds.
#
#   eval-score.sh review < review.md               pr-review verdict -> JSON
#   eval-score.sh context <execution-file>         main-loop context per turn, and the tool
#                                                  results that fill it -> JSON
#   eval-score.sh reftests <base> <reference>      reference's new test names found in the
#                                                  checked-out tree's `cargo nextest list`
#                                                  -> JSON (run after the gate built it)
#   eval-score.sh exposure <execution-file> <reference> [<pr>]
#                                                  whether the replay reached the merged
#                                                  answer: the markers found in the agent's
#                                                  commands (`dev` refs, fetches, the PR) and
#                                                  in what it read (the reference SHA, the
#                                                  PR's URL) -> JSON {exposed, markers}
#   eval-score.sh paused                           the final report on stdin is a pause:
#                                                  it opens with the pause line and asks at
#                                                  least one numbered question, and does not
#                                                  call itself no pause (exit 0) or not (1)
#   eval-score.sh collect <label>...               replays of one configuration: the labels
#                                                  of its runs, reruns and `-a<n>` resumes;
#                                                  the latest record of each card and run
#                                                  wins. Each is joined with every dry-run
#                                                  review of its head -> JSONL. Reads run
#                                                  logs through `gh api`; EVAL_SCORE_RUNS
#                                                  (default 30) eval runs are scanned, and
#                                                  logs are cached in EVAL_SCORE_CACHE.
#   eval-score.sh report                           JSONL from collect on stdin -> markdown
set -euo pipefail

repo() {
    if [[ -n ${GITHUB_REPOSITORY:-} ]]; then echo "$GITHUB_REPOSITORY"
    else gh repo view --json nameWithOwner --jq .nameWithOwner; fi
}

# The four verdict lines open the review; blockers are `[Xn] B<k>, ...` entries in the
# Blockers section, each running until the next entry or section.
review() {
    awk '
        BEGIN { section = ""; id = "" }
        function flush() { if (id != "") printf "B\t%s\t%s\t%d\n", id, class, nd; id = ""; class = ""; nd = 0 }
        NR <= 8 {
            for (i = 1; i <= NF; i++) {
                if ($i == "Verdict:" || $i == "Route:" || $i == "Sign-off:" || $i == "Head:" || $i == "Tier:" || $i == "Round:")
                    printf "F\t%s\t%s\n", substr($i, 1, length($i) - 1), $(i + 1)
            }
        }
        match($0, /^(#+ *)?\**(Blockers|Questions|Follow-ups|Sign-off triggers|Dropped|Not reviewed|Counts)/) {
            flush()
            section = ($0 ~ /^(#+ *)?\**Blockers/) ? "blockers" : "other"
            next
        }
        section != "blockers" { next }
        match($0, /\[X[0-9]+\]/) {
            flush()
            id = substr($0, RSTART + 1, RLENGTH - 2)
            rest = substr($0, RSTART + RLENGTH)
            class = match(rest, /B[1-6]/) ? substr(rest, RSTART, 2) : "?"
        }
        /needs-decision/ { if (id != "") nd = 1; else loose = 1 }
        END { flush(); if (loose) print "L" }
    ' | jq -Rsc '
        split("\n") | map(select(. != "") | split("\t")) as $rows
        | ($rows | map(select(.[0] == "F") | {(.[1] | ascii_downcase): .[2]}) | add // {}) as $f
        | ($rows | map(select(.[0] == "B") | {id: .[1], class: .[2], needs_decision: (.[3] == "1")})) as $b
        | ($rows | any(.[0] == "L")) as $loose
        | {verdict: $f.verdict, route: $f.route, sign_off: $f["sign-off"], head: $f.head,
           tier: $f.tier, round: ($f.round | if . == null then null else tonumber end),
           blockers: $b,
           cause: (if $f.verdict == "approve" then "pass"
                   elif $f.verdict == "reject" then
                     (if ($b | any(.needs_decision)) or $loose then "conflict" else "defect" end)
                   else "unreviewed" end)}'
}

# Context the main loop carried into each of its model calls (input + cache read + cache
# write). Subagent messages carry a parent_tool_use_id and are left out; a call split into
# several messages is counted once.
context() {
    jq -c '
        [ (if type == "array" then .[] else . end) | select((.parent_tool_use_id // null) == null) ] as $main
        | [ $main[] | select(.type == "assistant" and .message.usage != null)
            | {id: .message.id, u: .message.usage} ]
        | unique_by(.id)
        | map(.u | (.input_tokens // 0) + (.cache_read_input_tokens // 0) + (.cache_creation_input_tokens // 0))
        | {calls: length, peak: (max // null),
           mean: (if length == 0 then null else (add / length | floor) end)} as $ctx
        # Where main-loop context comes from: each tool result is re-read on every later
        # call, so "carried" weighs its characters by the main-loop calls left after it.
        | [ $main | to_entries[] | .key as $i | .value | select(.type == "assistant")
            | .message.content[]? | select(.type == "tool_use")
            | {id, i: $i, key: (if .name == "Bash" then "Bash " + ((.input.command // "") | split(" ") | map(select(. != ""))
                                     | map(split("/") | last)
                                     | if .[0] == "run-log" then [.[0]] + .[2:4] else .[0:2] end
                                     | join(" "))
                                elif .name == "Task" or .name == "Agent" then "Task " + (.input.subagent_type // "general")
                                elif .name == "Skill" then "Skill " + (.input.skill // .input.command // "")
                                else .name end)} ] as $uses
        | ($uses | map({key: .id, value: .}) | from_entries) as $byid
        | [ $main | to_entries[] | .key as $i | .value | select(.type == "user")
            | .message.content[]? | select(type == "object" and .type == "tool_result")
            | {key: ($byid[.tool_use_id].key // "unknown"), i: $i,
               chars: (.content | if type == "string" then length
                                  else (map(.text // "") | add // "" | length) end)} ] as $results
        | $ctx + {sources: ($results
            | map(. as $r | . + {carried: (.chars * ([ $main | to_entries[] | select(.key > $r.i and .value.type == "assistant") ] | length))})
            | group_by(.key)
            | map({key: .[0].key, calls: length, chars: (map(.chars) | add), carried: (map(.carried) | add)})
            | sort_by(-.carried) | .[0:12])}' "$1"
}

# Test functions the reference added (`#[test]`-style attribute, then `fn name`), and
# which of them exist in the tree under test. proptest! cases carry no attribute and are
# not counted.
# Compares two newline-separated name files. Files, not --arg: a workspace's test list
# outruns the OS argument limit.
reftest_compare() {
    jq -nc --rawfile names "$1" --rawfile listed "$2" '
        ($names | split("\n") | map(select(. != ""))) as $want
        | ($listed | split("\n") | map(select(. != ""))) as $have
        | {total: ($want | length), present: ([$want[] | select(. as $n | $have | index($n))] | length),
           missing: [$want[] | select(. as $n | $have | index($n) | not)]}'
}

reftests() {
    local base=$1 reference=$2 names listed
    names=$(git diff -U0 "$base" "$reference" -- '*.rs' | awk '
        /^\+\+\+/ { next }
        /^\+[[:space:]]*#\[([a-z_]+::)*(test|rstest)[]( ]/ { pending = 3; next }
        /^\+/ && pending > 0 {
            if (match($0, /fn [A-Za-z_][A-Za-z0-9_]*/)) { print substr($0, RSTART + 3, RLENGTH - 3); pending = 0 }
            else pending--
            next
        }
        { pending = 0 }' | sort -u)
    listed=$(cargo nextest list --workspace --all-features --message-format oneline 2>/dev/null |
        awk '{ n = $NF; sub(/.*::/, "", n); print n }' | sort -u)
    local dir
    dir=$(mktemp -d)
    printf '%s' "$names" > "$dir/names"
    printf '%s' "$listed" > "$dir/listed"
    reftest_compare "$dir/names" "$dir/listed"
    rm -rf "$dir"
}

# gh api with retries: the Actions API answers 5xx under load.
gha() {
    local n
    for n in 1 2 3 4; do
        gh api "$@" && return 0
        sleep $((n * 5))
    done
    return 1
}

# Job logs, cached: a finished job's log never changes.
job_log() {
    local job=$1 cache=${EVAL_SCORE_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/eval-score}
    mkdir -p "$cache"
    [[ -s $cache/$job.log ]] || "${BASH_SOURCE%/*}/gh-job-log.sh" "$(repo)" "$job" > "$cache/$job.log"
    # Timestamps off; command echoes (ANSI-coloured) dropped.
    sed -E -e $'/\e/d' -e 's/^[0-9]{4}-[0-9-]+T[0-9:.]+Z ?//' "$cache/$job.log"
}

collect() {
    (($# > 0)) || { echo "eval-score: collect needs a label" >&2; exit 2; }
    local r at job log head labels runs records since
    labels=$(printf '%s\n' "$@" | jq -Rsc 'split("\n") | map(select(. != ""))')
    runs=$(gha "repos/$(repo)/actions/workflows/orchestrate-eval.yml/runs?per_page=${EVAL_SCORE_RUNS:-30}" \
        --jq '.workflow_runs[] | select(.status == "completed") | "\(.id) \(.created_at) \(.display_title)"')
    # Only the labels' own runs, so the cost does not grow with the eval history. Runs from
    # before titles carried the label are read when no title matches.
    runs=$(awk -v labels="$*" '
        BEGIN { n = split(labels, want, " ") }
        $5 == "" { untitled = untitled $0 "\n"; next }
        { for (i = 1; i <= n; i++) if ($5 == want[i] || index($5, want[i] "-a") == 1) { print; found = 1; next } }
        END { if (!found) printf "%s", untitled }
    ' <<<"$runs")
    records=$(while read -r r _; do
        [[ -n $r ]] || continue
        gha "repos/$(repo)/actions/runs/$r/jobs?per_page=100" --jq '.jobs[] | select(.conclusion != "skipped" and (.name | test(" r[0-9]+$"))) | .id' |
            while read -r job; do job_log "$job" | sed -n 's/^EVAL-RECORD //p'; done
    done <<<"$runs" | jq -sc --argjson labels "$labels" '
        map(select(.label as $l | $labels | any(. == $l or ($l | startswith(. + "-a")))))
        | group_by([.id, .run]) | map(max_by(.usage.at // ""))[]')
    [[ -n $records ]] || { echo "eval-score: no replay found for $*" >&2; exit 1; }
    since=$(awk '{ print $2 }' <<<"$runs" | sort | head -n1)
    # Every dry run since the oldest scanned eval run; reviews join replays on head SHA.
    gha -X GET --paginate "repos/$(repo)/actions/workflows/pr-review.yml/runs" -f event=workflow_dispatch -f per_page=100 -f created=">=$since" \
        --jq '.workflow_runs[] | select(.status == "completed") | "\(.id) \(.created_at)"' |
    while read -r r at; do
        [[ -n $r ]] || continue
        job=$(gha "repos/$(repo)/actions/runs/$r/jobs" --jq '.jobs[] | select(.conclusion != "skipped" and .name == "Review dry run") | .id')
        [[ -n $job ]] || continue
        log=$(job_log "$job")
        # The header names the reviewed range; the review's own Head line may be short.
        head=$(sed -nE 's/^### Dry run [0-9a-f]+\.\.([0-9a-f]+) against #.*/\1/p' <<<"$log" | head -n1)
        [[ -n $head ]] || continue
        awk '/^### Dry run [0-9a-f]+\.\.[0-9a-f]+ against #/ { on = 1; next } /^### Usage/ { exit } on' <<<"$log" |
            review | jq -c --arg head "$head" --arg run "$r" --arg at "$at" '. + {head: $head, run: $run, at: $at}'
    done | jq -sc --argjson recs "$(jq -sc . <<<"$records")" '
        . as $reviews
        | $recs[]
        | . as $rec
        | . + {reviews: ([$reviews[] | select(.verdict != null and .head == $rec.head)] | sort_by(.at))}'
}

# Commands are the Bash calls, subagents' included; what the agent wrote and read are every
# tool call's input (briefs too) and every tool result. Skill text and briefs name
# `origin/dev` and `git fetch`, so those count only in a Bash command, while the reference
# SHA and the PR's URL count anywhere, since neither is in the work item or the base.
exposure() {
    local file=$1 reference=$2 pr=${3:-}
    jq -c --arg ref "${reference:0:10}" --arg pr "$pr" '
        [ (if type == "array" then .[] else . end) ] as $all
        | [ $all[] | select(.type == "assistant") | .message.content[]?
            | select(.type == "tool_use") | .input | tostring ] as $inputs
        | [ $all[] | select(.type == "assistant") | .message.content[]?
            | select(.type == "tool_use" and .name == "Bash") | .input.command // "" ] as $cmds
        | [ $all[] | select(.type == "user") | .message.content[]?
            | select(type == "object" and .type == "tool_result") | .content | tostring ] as $read
        | def hit($texts; $re): any($texts[]; test($re));
          [ (if hit($cmds; "(origin/|refs/heads/)dev\\b") then "command: dev ref" else empty end),
            (if hit($cmds; "git (fetch|pull|ls-remote)") then "command: fetch" else empty end),
            (if $ref != "" and hit($inputs + $read; $ref) then "reference sha" else empty end),
            (if $pr != "" and hit($inputs + $read; "pulls?/" + $pr + "\\b") then "pr \($pr)" else empty end) ]
        | {exposed: (length > 0), markers: .}' "$file"
}

report() {
    jq -rs '
        def cause:
            if .limited then "limited"
            elif .paused then "paused"
            elif (.head // "") == "" or .commits == 0 then "no-output"
            elif .gate != "pass" then "gate-fail"
            elif (.reviews | length) == 0 then "unreviewed"
            else .reviews[0].cause end;
        def fmt: if . == null then "-" else tostring end;
        def k: if . == null then "-" elif . >= 1000000 then "\(. / 100000 | round / 10)M"
               elif . >= 1000 then "\(. / 1000 | round)k" else tostring end;
        map(. + {cause: cause}) as $all
        | ($all | map(select(.cause != "limited"))) as $s
        | ($s | group_by(.id)) as $cards
        | ($s | map(select(.reviews | length > 1))) as $re
        | "### Replays", "",
          "| Card | Class | Run | Gate | Steps missing | Reviews | Cause | Blockers | Ref tests | Peak context | Turns | Min |",
          "|---|---|--:|---|---|---|---|---|--:|--:|--:|--:|",
          ($all | sort_by(.id, .run)[]
           | "| \(.id) | \(.gate_class) | \(.run) | \(.gate) | \(.steps_missing | if . == null then "-" elif length == 0 then "none" else join(",") end) | \(.reviews | map("\(.verdict)/\(.route)") | join(", ") | if . == "" then "-" else . end) | \(.cause) | \(.reviews[0].blockers // [] | map(.class + (if .needs_decision then "*" else "" end)) | join(" ") | if . == "" then "-" else . end) | \(if .reftests then "\(.reftests.present)/\(.reftests.total)" else "-" end) | \(.context.peak | k) | \(.usage.turns | fmt) | \(if .usage.duration_ms then (.usage.duration_ms / 60000 | round) else "-" end) |"),
          "", "`*` a needs-decision blocker. Cause uses the first review of the head.", "",
          "### Summary", "",
          "- Scored replays: \($s | length) (\($all | map(select(.cause == "limited")) | length) cut off by the usage limit, not scored).",
          "- Pass: \($s | map(select(.cause == "pass")) | length) of \($s | length); glue \($s | map(select(.gate_class == "glue" and .cause == "pass")) | length) of \($s | map(select(.gate_class == "glue")) | length), domain \($s | map(select(.gate_class == "domain" and .cause == "pass")) | length) of \($s | map(select(.gate_class == "domain")) | length).",
          "- By cause: \($s | group_by(.cause) | map("\(.[0].cause) \(length)") | join(", ")).",
          "- Orchestrator pass (conflicts and pauses left out): \($s | map(select(.cause == "pass")) | length) of \($s | map(select(.cause != "conflict" and .cause != "paused")) | length).",
          "- Pass on every run of a card: \($cards | map(select(length > 1 and all(.cause == "pass"))) | length) of \($cards | map(select(length > 1)) | length) cards.",
          "- Same cause on every run of a card: \($cards | map(select(length > 1 and (map(.cause) | unique | length) == 1)) | length) of \($cards | map(select(length > 1)) | length) cards.",
          "- Exposed to the merged answer: \($all | map(select(.exposure.exposed == true)) | length) of \($all | length)\($all | map(select(.exposure.exposed == true) | "\(.id) r\(.run) (\(.exposure.markers | join(", ")))") | if length > 0 then ": " + join("; ") else "" end) (records without the check: \($all | map(select(.exposure == null)) | length)).",
          "- Review flip rate (same head reviewed more than once, verdicts differ): \($re | map(select(.reviews | map(.verdict) | unique | length > 1)) | length) of \($re | length) heads.",
          "", "### Tokens per model (replays only)", "",
          "| Model | Input | Output | Cache read | Cache write |", "|---|--:|--:|--:|--:|",
          ($all | map(.usage.models // {} | to_entries[]) | group_by(.key)[]
           | "| \(.[0].key) | \(map(.value.input // 0) | add) | \(map(.value.output // 0) | add) | \(map(.value.cache_read // 0) | add) | \(map(.value.cache_write // 0) | add) |")'
}

# A replay marks a pause by opening its final report with the pause comment's first line,
# then the numbered questions. A finished run that misuses the line ("— none", questions
# for the reviewer) is not a pause.
paused() {
    awk '
        !started && /^[[:space:]]*$/ { next }
        !started { started = 1; if ($0 !~ /^[[:space:]*]*Paused: needs a human answer/) exit 1
                   rest = $0; sub(/^.*Paused: needs a human answer[*]*/, "", rest)
                   if (tolower(rest) ~ /^[^a-z]*none([^a-z]|$)/) exit 1; next }
        tolower($0) ~ /(this is )?not a pause|no human answer is needed/ { denied = 1 }
        /^[[:space:]*]*1[.)][[:space:]]/ { asked = 1 }
        END { exit (started && asked && !denied) ? 0 : 1 }
    '
}

case "${1:-}" in
    review) review ;;
    paused) paused ;;
    context) context "${2:?execution file}" ;;
    reftest-compare) reftest_compare "${2:?names}" "${3:?listed}" ;;
    reftests) reftests "${2:?base}" "${3:?reference}" ;;
    exposure) exposure "${2:?execution file}" "${3:?reference}" "${4:-}" ;;
    collect) shift; collect "$@" ;;
    report) report ;;
    *) sed -n '2,33p' "$0" >&2; exit 2 ;;
esac
