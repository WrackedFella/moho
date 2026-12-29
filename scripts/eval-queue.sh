#!/usr/bin/env bash
# The eval queue (claude-skills D0010, D0069, D0070): which devflow changes get an eval set
# tonight, and in which mode. Deterministic; it calls no model.
#
#   eval-queue.sh plan <prs.json> <labels.txt> [<models.json>]
#       prs.json     open claude-skills PRs: [{number, head, base, draft, labels: [..], body}]
#       labels.txt   labels of every orchestrate-eval run already dispatched, one per line
#       models.json  {"production": [model ids], "eval": [model ids]} (optional)
#     -> one JSON dispatch per line: {label, cards, runs, devflow_ref, intake_only, why}
#   eval-queue.sh post <pr> <label> < report
#       comments the report on the claude-skills PR (repository `SKILLS`, token `GH_TOKEN`),
#       unless that label's report is already there.
#
# Rules:
# - Open PRs into claude-skills `main` are releases (`release/*` from `dev`) and hotfixes
#   (claude-skills D0079); PRs into `dev` are never read, so the batch is evaluated once.
# - A PR is queued when it is not a draft, its `eval:` label is smoke or standard, and its
#   head has no set yet (label `q<pr>-<head7>`). `eval:full` is never run unattended.
# - A PR labelled `hotfix` runs the smoke set whatever its tier above none (D0079).
# - Each set is a pair in the same night (D0069): the treatment at the PR head and a control
#   at its base (`-ctl`), both pinned by SHA.
# - Mode (D0070): `Eval intent: intake` runs the standard set with intake_only;
#   `Eval intent: cost` runs the smoke set plus the two heaviest cards x2; otherwise the tier's set.
# - At most one standard-weight set per night, oldest PR first; smoke and intake-only sets
#   (a fraction of the cost) are not capped.
# - Model change: when production runs on a model the last eval set did not, and no
#   standard set is queued tonight (its control would re-baseline anyway), one standard set
#   on `main` re-baselines, labelled `qmodel-<date>`.
set -euo pipefail

SMOKE='ENG-F1-10,FPS-F9-01'
STANDARD='ENG-F1-10,ENG-F40-02,ENG-F45-02,ENG-F48-07,SG-F4-03'
HEAVY='SG-F4-03,ENG-F48-07'

plan() {
    local prs=$1 labels=$2 models=${3:-}
    local today; today=${EVAL_QUEUE_DATE:-$(date -u +%Y%m%d)}
    jq -c --rawfile seen "$labels" --arg smoke "$SMOKE" --arg standard "$STANDARD" --arg heavy "$HEAVY" \
          --arg today "$today" --argjson models "$( [[ -n $models ]] && cat "$models" || echo null)" '
        ($seen | split("\n") | map(select(. != ""))) as $done
        | def tier: [.labels[] | select(startswith("eval:")) | ltrimstr("eval:")] as $t
            | if ($t | index("full")) then "full" elif ($t | index("standard")) then "standard"
              elif ($t | index("smoke")) then "smoke" else "none" end;
          def intent: (.body // "") | capture("(?im)^\\s*eval intent:\\s*\\**\\s*(?<i>[a-z]+)").i // "neutral";
          def set(t; i):
            if i == "intake" then {cards: $standard, runs: 2, intake_only: true, weight: "smoke"}
            elif i == "cost" then {cards: ($smoke + "," + $heavy), runs: 2, intake_only: false, weight: "standard"}
            elif t == "standard" then {cards: $standard, runs: 2, intake_only: false, weight: "standard"}
            else {cards: $smoke, runs: 1, intake_only: false, weight: "smoke"} end;
        [ .[] | select(.draft | not) | . + {tier: tier, intent: intent, hotfix: (.labels | index("hotfix") != null)}
          | select(.tier == "smoke" or .tier == "standard" or (.hotfix and .tier == "full"))
          | . + {label: "q\(.number)-\(.head[0:7])"}
          | select(.label as $l | $done | index($l) | not)
          | . + (if .hotfix then set("smoke"; "neutral") else set(.tier; .intent) end) ] | sort_by(.number) as $queue
        # One standard-weight set a night, oldest PR first; smoke sets all go.
        | ([$queue[] | select(.weight == "standard")] | first) as $std
        | [$queue[] | select(.weight == "smoke")] + (if $std then [$std] else [] end)
        | map(
            {label, cards, runs, devflow_ref: .head, intake_only,
             why: (if .hotfix then "PR #\(.number) hotfix (eval:\(.tier)): smoke set" else "PR #\(.number) eval:\(.tier), intent \(.intent)" end)},
            {label: (.label + "-ctl"), cards, runs, devflow_ref: .base, intake_only,
             why: "control for PR #\(.number): its base"})
          + (if $models != null and $std == null
                and ($models.production - $models.eval | length) > 0
                and ($done | index("qmodel-\($today)") | not) then
               [{label: "qmodel-\($today)", cards: $standard, runs: 2, devflow_ref: "main", intake_only: false,
                 why: "model change: production runs \($models.production - $models.eval | join(", ")), the last eval set did not"}]
             else [] end)
        | .[]' "$prs"
}

post() {
    local pr=$1 marker="<!-- eval-queue $2 -->" posted
    # An unreadable comment list counts as posted: a missed report beats a duplicate every night.
    posted=$(gh api "repos/${SKILLS:?}/issues/$pr/comments?per_page=100" \
        --jq "[.[] | select(.body | contains(\"$marker\"))] | length") \
        || { echo "::warning::eval-queue: cannot read the comments of #$pr; report not posted"; return 0; }
    if [[ $posted == 0 ]]; then
        gh api "repos/$SKILLS/issues/$pr/comments" -f body="$marker"$'\n'"$(cat)" > /dev/null
    fi
}

case "${1:-}" in
    plan) plan "${2:?prs.json}" "${3:?labels.txt}" "${4:-}" ;;
    post) post "${2:?pr}" "${3:?label}" ;;
    *) sed -n '2,28p' "$0" >&2; exit 2 ;;
esac
