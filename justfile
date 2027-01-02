# `just check` is the gate: local, CI and agents all run exactly this.

set shell := ["bash", "-euo", "pipefail", "-c"]

# Branch that diff-based checks compare against: `dev`, or the feature integration
# branch a card PR targets (`MOHO_BASE=origin/feature/<ID>-<slug>`).
base := env("MOHO_BASE", "origin/dev")

default: check

# Format the workspace in place.
fmt:
    cargo fmt --all

# Gate: formatting, lints, tests, doctests, comment refs, lint exemptions and layering. Must pass before any commit.
check: fmt-check lint test test-doc comment-refs lint-exemptions lint-exemptions-test layering sim-math run-record-test refactor-candidates-test eval-score-test eval-queue-test gh-job-log-test chain-test progress-test merge-report-test carry-verdict-test review-gate-test review-decision-test sign-off-label-test post-run-pr-test head-ci-test ask-owner-test replay-hashes-test assets-fetch-test assets-check package-test

fmt-check:
    cargo fmt --all --check

lint:
    cargo clippy --workspace --all-targets --all-features -- -D warnings

[positional-arguments]
test *args:
    cargo nextest run --workspace --all-features "$@"

# nextest doesn't run doctests.
test-doc:
    cargo test --doc --workspace --all-features

# Added Rust comments must not reference work items, phases or PRs.
comment-refs base=base:
    scripts/check-comment-refs.sh {{base}}

# The `too_many_lines` exemptions never outnumber the base branch's.
lint-exemptions base=base:
    scripts/check-lint-exemptions.sh {{base}}

lint-exemptions-test:
    scripts/check-lint-exemptions-test.sh

# Bake a level's gameplay scatter pieces (the solid, soft and loose rules of <content root>/scatter.toml)
# into <level>.scatter.bake beside it. Usage: just bake-scatter <level> [content root] [--seed N]
# The content root defaults to searchlight/content, but --seed needs it given first:
# just bake-scatter <level> <content root> --seed N
[positional-arguments]
bake-scatter level content="searchlight/content" *args:
    cargo run --release --quiet -p moho_level --bin bake_scatter -- "$@"

# Licenses, advisories, banned and duplicate crates, crate sources.
deny:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo deny check
    scripts/check-physics-features.sh
    # Self-tests: the check accepts a fixture with the feature and rejects one without.
    MOHO_PHYSICS_METADATA=scripts/fixtures/physics-metadata-ok.json scripts/check-physics-features.sh
    if out=$(MOHO_PHYSICS_METADATA=scripts/fixtures/physics-metadata-missing.json scripts/check-physics-features.sh 2>&1); then
        echo "check-physics-features accepted a fixture without enhanced-determinism" >&2
        exit 1
    fi
    for crate in rapier3d parry3d; do
        grep -q "$crate" <<<"$out" || { echo "check-physics-features did not name $crate: $out" >&2; exit 1; }
    done

# LCOV coverage report at lcov.info.
cov:
    cargo llvm-cov nextest --workspace --all-features --lcov --output-path lcov.info

# Mutation-test domain code changed since branching from `base`, including uncommitted
# work. Glue (adapters, UI, windowing) is out of scope: its tests can't reach it, and the
# nightly slice (`mutants-glue`) covers it. The scope is CLAUDE.md's domain paths. Exit 2 means a mutant
# survived.
mutants base=base:
    #!/usr/bin/env bash
    set -euo pipefail
    mkdir -p target
    git diff "$(git merge-base {{base}} HEAD)" > target/mutants.diff
    scope=()
    while IFS= read -r glob; do scope+=(--file "$glob"); done < <(scripts/domain-paths.sh)
    cargo mutants --workspace --all-features --in-diff target/mutants.diff "${scope[@]}"

# Full mutation run over every crate, glue included; slow, meant for scheduled CI.
mutants-full:
    cargo mutants --workspace --all-features

# Slice `k` of `n` of the glue mutants: everything outside CLAUDE.md's domain paths, which
# `just mutants` gates on each PR. The nightly CI run takes one slice. Round-robin spreads
# the slow crates across slices; the timeout floor keeps a loaded runner from reading slow
# tests as timeouts.
mutants-glue k n:
    #!/usr/bin/env bash
    set -euo pipefail
    domain=$(scripts/domain-paths.sh)
    scope=()
    while IFS= read -r glob; do scope+=(--exclude "$glob"); done <<< "$domain"
    cargo mutants --workspace --all-features "${scope[@]}" \
        --shard {{k}}/{{n}} --sharding round-robin --minimum-test-timeout 60

# Self-test of the job-log download against a fake `gh`, both sides of the escape-sequence flag.
gh-job-log-test:
    #!/usr/bin/env bash
    set -euo pipefail
    d="$(mktemp -d)"
    trap 'rm -rf "$d"' EXIT
    cat > "$d/gh" <<'GH'
    #!/usr/bin/env bash
    if [[ $* == 'api --help' ]]; then
        [[ $FAKE_GH == new ]] && echo '--allow-escape-sequences'
        exit 0
    fi
    flagged=false
    [[ " $* " == *' --allow-escape-sequences '* ]] && flagged=true
    [[ $FAKE_GH == new && $flagged == false || $FAKE_GH == old && $flagged == true ]] && exit 1
    echo "log of ${!#}"
    GH
    chmod +x "$d/gh"
    for v in new old; do
        got="$(FAKE_GH=$v GH_RETRY_SECONDS=0 PATH="$d:$PATH" scripts/gh-job-log.sh o/r 7)" \
            || { echo "gh-job-log: failed against the $v gh" >&2; exit 1; }
        [[ $got == 'log of repos/o/r/actions/jobs/7/logs' ]] || { echo "gh-job-log: $v gh printed '$got'" >&2; exit 1; }
    done
    # A job that never ran has no log: both collectors must pass over it rather than fail.
    cat > "$d/gh" <<'GH'
    #!/usr/bin/env bash
    [[ $* == 'api --help' ]] && exit 0
    # `gh --jq` prints LF on every OS; Windows `jq` ends its lines in CRLF.
    jq() { command jq "$@" | tr -d '\r'; }
    path=$2 jq=.
    while (($#)); do
        case $1 in
            --jq) jq=$2; shift ;;
            repos/*) path=$1 ;;
        esac
        shift
    done
    case $path in
        */jobs/1/logs) echo 'RUN-RECORD {"job":"ran"}'; echo 'EVAL-RECORD {"label":"x","id":"C","run":1,"head":"abc"}' ;;
        */jobs/5/logs) echo 'gh: Bad Gateway (HTTP 502)' >&2; exit 1 ;;
        */jobs/*/logs) echo '{"message":"Not Found"}'; echo 'gh: Not Found (HTTP 404)' >&2; exit 1 ;;
        */claude.yml/runs*) jq -n '{workflow_runs: [{id: 9, status: "completed", conclusion: "success"}]}' | jq -r "$jq" ;;
        */orchestrate-eval.yml/runs*) jq -n '{workflow_runs: [{id: 9, status: "completed", created_at: "2026-01-01T00:00:00Z"}]}' | jq -r "$jq" ;;
        */pr-review.yml/runs*) jq -n '{workflow_runs: [{id: 8, status: "completed", created_at: "2026-01-01T00:00:00Z"}]}' | jq -r "$jq" ;;
        */runs/9/jobs*) jq -n '{jobs: [
                {id: 1, name: "Orchestrate", conclusion: "success", steps: [1]},
                {id: 2, name: "Orchestrate", conclusion: "failure", steps: [1]},
                {id: 1, name: "C r1", conclusion: "success", steps: [1]},
                {id: 3, name: "C r2", conclusion: "cancelled", steps: []}]}' | jq -r "$jq" ;;
        */runs/8/jobs*) jq -n '{jobs: [{id: 4, name: "Review dry run", conclusion: "skipped", steps: []}]}' | jq -r "$jq" ;;
        */actions/workflows/*) jq -n '{workflow_runs: []}' | jq -r "$jq" ;;
        *) exit 1 ;;
    esac
    GH
    export GITHUB_REPOSITORY=o/r GH_RETRY_SECONDS=0 RUN_RECORD_CACHE="$d/rr" EVAL_SCORE_CACHE="$d/es"
    got="$(PATH="$d:$PATH" scripts/run-record.sh collect)" || { echo "gh-job-log: run-record collect failed" >&2; exit 1; }
    [[ $got == '{"job":"ran"}' ]] || { echo "gh-job-log: run-record collected '$got'" >&2; exit 1; }
    got="$(PATH="$d:$PATH" scripts/eval-score.sh collect x | jq -r .id | tr -d '\r')" || { echo "gh-job-log: eval-score collect failed" >&2; exit 1; }
    [[ $got == C ]] || { echo "gh-job-log: eval-score collected '$got'" >&2; exit 1; }
    ! got="$(PATH="$d:$PATH" scripts/gh-job-log.sh o/r 5 2>/dev/null)" && [[ -z $got ]] \
        || { echo "gh-job-log: a 502 must fail and print nothing, got '$got'" >&2; exit 1; }
    echo "gh-job-log: OK"

# Self-test of the review usage records against fixtures: per-model token counts, the
# unsplit fallback, the PR comment table and the totals.
review-usage-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/review-usage
    diff "$f/records.jsonl" <(
        PR=12 HEAD_SHA=abc TIER=full ROUND=1 STEP=review VERDICT=reject ROUTE=fix RUN_URL= \
            scripts/review-usage.sh record "$f/execution.json" | jq -c 'del(.at)'
        PR=12 HEAD_SHA=def TIER=full ROUND=1 STEP=fix VERDICT= ROUTE= RUN_URL= \
            scripts/review-usage.sh record "$f/execution-unsplit.json" | jq -c 'del(.at)')
    diff "$f/table.md" <(scripts/review-usage.sh table < "$f/records.jsonl")
    diff "$f/total.md" <(scripts/review-usage.sh total - < "$f/records.jsonl")
    echo "review-usage: OK"

# Self-test of the merge-eligibility rules: each case edits an eligible PR's facts and
# expects the decision and its exit status (0 only for `eligible`).
merge-eligibility-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/merge-eligibility
    facts="$(mktemp)"
    trap 'rm -f "$facts"' EXIT
    while IFS=$'\t' read -r edit want; do
        [[ -z $edit || $edit == \#* ]] && continue
        jq "$edit" "$f/eligible.json" > "$facts"
        rc=0
        got="$(scripts/merge-eligibility.sh decide "$facts" | tr -d '\r' | paste -sd'|' - | sed 's/|/ | /g')" || rc=$?
        want_rc=1
        [[ $want == eligible* ]] && want_rc=0
        if [[ $got != "$want" || $rc != "$want_rc" ]]; then
            echo "merge-eligibility [$edit]: expected '$want', got exit $rc and '$got'" >&2
            exit 1
        fi
    done < "$f/cases.txt"
    # The base's last CI verdict skips cancelled runs, and reports none when all are.
    runs() { jq -nc --argjson r "$1" '{workflow_runs: ($r | map({head_sha: ("s" + (. | tostring | .[0:1])), conclusion: .}))}'; }
    ci() { runs "$1" > "$facts"; scripts/merge-eligibility.sh base-ci "$facts" | jq -r '.conclusion // "none"'; }
    [[ $(ci '["cancelled","success","failure"]') == success ]] || { echo "merge-eligibility: base-ci kept a cancelled run" >&2; exit 1; }
    [[ $(ci '["cancelled","failure","success"]') == failure ]] || { echo "merge-eligibility: base-ci skipped a failed run" >&2; exit 1; }
    [[ $(ci '["cancelled","cancelled"]') == none ]] || { echo "merge-eligibility: base-ci trusted cancelled runs" >&2; exit 1; }
    echo "merge-eligibility: OK"

# Re-run the automated review (and the gate's status) on an open PR without a new commit. A head
# that has a verdict is reviewed again only after a `Decision` comment answers it.
review pr:
    gh workflow run pr-review.yml --ref dev -f pr={{pr}}
    gh workflow run review-gate.yml --ref dev -f pr={{pr}}

# Self-test of the post-run pull request: the `gh` wrapper records only a failed `pr create`, and
# the pull request is opened only for a finished run.
post-run-pr-test:
    scripts/fixtures/post-run-pr/test.sh

# Self-test of the hold on a merge while a CI run on the head is unfinished or failed.
head-ci-test:
    scripts/fixtures/head-ci/test.sh

# Self-test of which comments reopen a reviewed head: each case edits the reviews or the
# comment and expects `pending`'s answer.
review-decision-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/review-decision
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' EXIT
    while IFS=$'\t' read -r want file edit; do
        [[ -z $want || $want == \#* ]] && continue
        cp "$f/reviews.json" "$f/comments.json" "$tmp/"
        jq "${edit%$'\r'}" "$f/$file.json" > "$tmp/$file.json"
        got="$(scripts/review-decision.sh pending "$tmp/reviews.json" "$tmp/comments.json" | tr -d '\r')"
        [[ $got == "$want" ]] || { echo "review-decision [$file: $edit]: expected $want, got $got" >&2; exit 1; }
    done <<'CASES'
    true	comments	.
    true	comments	.[0].body = "**Decision:** amend the spec"
    true	comments	.[0].author_association = "COLLABORATOR"
    false	comments	.[0].body = "I have not made a decision yet"
    false	comments	.[0].author_association = "NONE"
    false	comments	.[0].user.type = "Bot"
    false	comments	.[0].created_at = "2026-01-01T09:00:00Z"
    false	comments	[]
    false	reviews	[]
    false	reviews	. + [{submitted_at: "2026-01-01T12:00:00Z", body: "Verdict: approve"}]
    true	reviews	. + [{submitted_at: "2026-01-01T12:00:00Z", body: "Verdict: approve\n\nCarried from review 1 on abc"}]
    CASES
    jq -n '[{submitted_at: "2026-01-01T10:00:00Z", body: "Verdict: reject\nRoute: fix\nSign-off: agent"}]' > "$tmp/r.json"
    jq -n '[{user: {login: "claude[bot]"}, created_at: "2026-01-01T11:00:00Z", body: "Deviation: ..."}]' > "$tmp/i.json"
    jq -n '[{user: {login: "claude[bot]"}, created_at: "2026-01-01T11:00:00Z", body: "X1 fixed with no code change"}]' > "$tmp/p.json"
    while IFS=$'\t' read -r want file edit; do
        [[ -z $want || $want == \#* ]] && continue
        cp "$tmp/r.json" "$tmp/reviews.json"; cp "$tmp/i.json" "$tmp/issue.json"; cp "$tmp/p.json" "$tmp/pr.json"
        jq "${edit%$'\r'}" "$tmp/$file.json" > "$tmp/edited.json"
        case $file in r) mv "$tmp/edited.json" "$tmp/reviews.json" ;; i) mv "$tmp/edited.json" "$tmp/issue.json" ;; p) mv "$tmp/edited.json" "$tmp/pr.json" ;; esac
        got="$(scripts/review-decision.sh noted "$tmp/reviews.json" "$tmp/issue.json" "$tmp/pr.json" | tr -d '\r')"
        [[ $got == "$want" ]] || { echo "review-decision noted [$file: $edit]: expected $want, got $got" >&2; exit 1; }
    done <<'CASES'
    true	r	.
    false	r	.[0].body = "Verdict: reject\nRoute: human"
    false	r	.[0].body = "Verdict: approve\nRoute: none"
    false	r	[]
    false	r	. + [{submitted_at: "2026-01-01T12:00:00Z", body: "Verdict: reject\nRoute: human"}]
    false	i	[]
    false	i	.[0].created_at = "2026-01-01T09:00:00Z"
    false	i	.[0].user.login = "github-actions[bot]"
    false	p	.[0].body = "Declined: the fix breaks a test"
    false	p	.[0].body = "Re X2: **Declined**, out of scope"
    true	p	[]
    CASES
    echo "review-decision: OK"
    scripts/fixtures/comment-hint/test.sh

# Self-test of the review gate's status for a PR head, and that its exempt paths match pr-review.yml.
review-gate-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/review-gate
    facts="$(mktemp)"
    trap 'rm -f "$facts"' EXIT
    while IFS=$'\t' read -r edit want; do
        [[ -z $edit || $edit == \#* ]] && continue
        want=${want%$'\r'}
        jq "$edit" "$f/base.json" > "$facts"
        got="$(scripts/review-gate.sh decide "$facts" | tr '\t' '|')"
        if [[ $got != "$want" ]]; then
            echo "review-gate [$edit]: expected '$want', got '$got'" >&2
            exit 1
        fi
    done < "$f/cases.txt"
    want="$(scripts/review-gate.sh non-code-regex)"
    grep -qF "NON_CODE: '$want'" .github/workflows/pr-review.yml \
        || { echo "review-gate: NON_CODE in pr-review.yml differs from scripts/review-gate.sh" >&2; exit 1; }
    # Field reads from a review body: the `Head:` line directly under the verdict lines or after
    # a blank line, and never a name quoted further down.
    for gap in '' $'\n'; do
        body=$'Verdict: reject\nRoute: fix\nSign-off: human\n'"$gap"$'\nHead: abc   Tier: full   Round: 2\n\nRound: 9 Route: none'
        for c in Verdict:reject Route:fix Sign-off:human Tier:full Round:2; do
            got="$(scripts/review-gate.sh field "${c%%:*}" <<<"$body")"
            [[ $got == "${c#*:}" ]] || { echo "review-gate field ${c%%:*}: expected '${c#*:}', got '$got'" >&2; exit 1; }
        done
    done
    [[ -z "$(scripts/review-gate.sh field Round <<<$'Verdict: approve\n\nRound: 9')" ]] \
        || { echo "review-gate field: a Round outside the Head line must not be read" >&2; exit 1; }
    echo "review-gate: OK"

# Self-test of who is mentioned on a question and when, against a fake `gh`.
ask-owner-test:
    scripts/fixtures/ask-owner/test.sh

# Self-test of when a review adds or removes `awaiting-sign-off`.
sign-off-label-test:
    #!/usr/bin/env bash
    set -euo pipefail
    while read -r want verdict signoff labelled; do
        got="$(scripts/sign-off-label.sh decide "$verdict" "$signoff" "$labelled")"
        [[ $got == "$want" ]] || { echo "sign-off-label [$verdict $signoff $labelled]: expected $want, got $got" >&2; exit 1; }
    done <<'CASES'
    add approve human false
    none approve human true
    none approve agent false
    remove approve agent true
    none reject human false
    remove reject human true
    none reject agent false
    CASES
    echo "sign-off-label: OK"

# Self-test of the carried-verdict comparison: the same change after a merge of `dev`
# (new blob ids, shifted lines) carries; a different change does not.
carry-verdict-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/carry-verdict
    scripts/carry-verdict.sh same "$f/a.diff" "$f/a-moved.diff" || { echo "carry-verdict: a moved change did not carry" >&2; exit 1; }
    ! scripts/carry-verdict.sh same "$f/a.diff" "$f/b.diff" || { echo "carry-verdict: a different change carried" >&2; exit 1; }
    ! scripts/carry-verdict.sh same /dev/null /dev/null || { echo "carry-verdict: an empty diff carried" >&2; exit 1; }
    echo "carry-verdict: OK"

# Self-test of the chain rules: each case edits two queued items' facts and expects
# decide's lines (tabs shown as ":"). The later checks cover the script's parsers and gather.
chain-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/chain
    facts="$(mktemp)"
    trap 'rm -f "$facts"' EXIT
    while IFS=$'\t' read -r edit want; do
        [[ -z $edit || $edit == \#* ]] && continue
        want=${want%$'\r'}
        jq "$edit" "$f/queued.json" > "$facts"
        got="$(scripts/chain.sh decide "$facts" | tr -d '\r' | tr '\t' ':' | awk '{ printf "%s%s", (NR > 1 ? " | " : ""), $0 }')"
        if [[ $got != "$want" ]]; then
            echo "chain [$edit]: expected '$want', got '$got'" >&2
            exit 1
        fi
    done < "$f/cases.txt"
    diff <(scripts/chain.sh footprint < "$f/footprint.md" | tr -d '\r') <(tr -d '\r' < "$f/footprint.txt") >&2
    # Only existing files on the setting's own line are shared; anything else still holds.
    diff <(scripts/chain.sh shared "$f/shared.md" | tr -d '\r') <(printf 'justfile\nscripts/chain.sh\n') >&2
    # A run that wakes the chain from its own last job no longer holds a slot.
    # Git Bash can inherit `$PWD` in Windows form, whose drive colon splits `PATH`.
    bin="$(cd "$f/bin" && pwd -P)"
    for ended in "" 2; do
        got="$(PATH="$bin:$PATH" GH_REPO=o/r CHAIN_ENDED=$ended scripts/chain.sh gather | jq .active | tr -d '\r')"
        [[ $got == $((${ended:+-1} + 2)) ]] || { echo "chain gather [ended=$ended]: got $got active" >&2; exit 1; }
    done
    echo "chain: OK"

# Self-test of the progress snapshot: facts fixture in, expected progress.json out.
progress-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/progress
    diff <(scripts/progress.sh build "$f/facts.json") "$f/expected.json" >&2
    echo "progress: OK"

# Self-test of the merge report: facts fixture in, expected report out.
merge-report-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/merge-report
    diff <(scripts/merge-report.sh build "$f/facts.json") "$f/expected.json" >&2
    echo "merge-report: OK"

# Self-test of the replay hash comparison against fixtures.
replay-hashes-test:
    scripts/compare-replay-hashes.sh --self-test

# Fetches the searchlight art at the version pinned in searchlight/assets.lock into the
# git-ignored assets/searchlight/. An unchanged pin makes no network call.
assets-fetch:
    scripts/assets-fetch.sh fetch

# Starts searchlight on the fetched art, or on placeholders when nothing is fetched.
[positional-arguments]
play *args:
    #!/usr/bin/env bash
    set -euo pipefail
    art=$(scripts/assets-fetch.sh play-args)
    cargo run -p searchlight -- $art "$@"

# Self-test of the pinned art fetch against a local fixture repo (no network, no art).
assets-fetch-test:
    scripts/assets-fetch.sh --self-test

# Self-test of the orchestrate eval scoring against fixtures: review cause classes (a
# needs-decision outside the Blockers section doesn't count), main-loop context per call,
# exposure to the merged answer, and the report.
eval-score-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/eval-score
    # Compare with carriage returns dropped: on Windows the fixtures check out and jq writes
    # with CRLF, while a literal from echo has LF.
    same() { diff <(tr -d '\r' < "$1") <(tr -d '\r' < "$2"); }
    same "$f/reviews.jsonl" <(for r in approve defect conflict follow-up-decision; do
        scripts/eval-score.sh review < "$f/review-$r.md"; done)
    same "$f/context.json" <(scripts/eval-score.sh context "$f/execution.json")
    same <(echo '{"exposed":false,"markers":[]}') <(scripts/eval-score.sh exposure "$f/execution.json" aa080e94ccb9a39bb9c1fbe40e6394bb1853929a 941)
    same "$f/exposure.json" <(scripts/eval-score.sh exposure "$f/execution-exposed.json" aa080e94ccb9a39bb9c1fbe40e6394bb1853929a 941)
    same <(echo '{"exposed":false,"markers":[]}') <(scripts/eval-score.sh exposure "$f/execution-brief.json" aa080e94ccb9a39bb9c1fbe40e6394bb1853929a 941)
    same "$f/report.md" <(scripts/eval-score.sh report < "$f/records.jsonl")
    for p in "$f"/paused/*.md; do
        case $(basename "$p") in real*) want=0 ;; *) want=1 ;; esac
        got=0; scripts/eval-score.sh paused < "$p" || got=1
        [ "$got" = "$want" ] || { echo "eval-score paused: $p gave $got, want $want"; exit 1; }
    done
    # A workspace-sized test list must not hit the argument limit (it did as `jq --arg`).
    d=$(mktemp -d); trap 'rm -rf "$d"' EXIT
    seq 1 400000 | sed 's/^/test_name_/' > "$d/listed"
    printf 'test_name_7\nno_such_test\n' > "$d/names"
    same <(echo '{"total":2,"present":1,"missing":["no_such_test"]}') <(scripts/eval-score.sh reftest-compare "$d/names" "$d/listed")
    echo "eval-score: OK"

# Self-test of the eval queue's plan: tiers, drafts, sets already run, intent modes, one
# standard-weight set a night (oldest PR first), paired controls, the model-change re-baseline
# and posting a report once.
eval-queue-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/eval-queue
    diff "$f/plan.jsonl" <(EVAL_QUEUE_DATE=20261202 scripts/eval-queue.sh plan "$f/prs.json" "$f/labels.txt" "$f/models-same.json")
    diff "$f/plan-model.jsonl" <(EVAL_QUEUE_DATE=20261202 scripts/eval-queue.sh plan "$f/prs-empty.json" "$f/labels.txt" "$f/models-new.json")
    diff /dev/null <(EVAL_QUEUE_DATE=20261202 scripts/eval-queue.sh plan "$f/prs-empty.json" "$f/labels.txt" "$f/models-same.json")
    # A report is posted once per label, and finding it already posted is a success.
    d="$(mktemp -d)"
    trap 'rm -rf "$d"' EXIT
    cat > "$d/gh" <<'GH'
    #!/usr/bin/env bash
    if [[ " $* " == *' -f '* ]]; then printf '%s\n' "${!#}" >> "$FAKE_POSTS"; else echo "$FAKE_COUNT"; fi
    GH
    chmod +x "$d/gh"
    for n in 0 1; do
        echo report | FAKE_COUNT=$n FAKE_POSTS="$d/posts$n" SKILLS=o/r PATH="$d:$PATH" scripts/eval-queue.sh post 7 q7-abc1234 \
            || { echo "eval-queue: post failed with $n earlier comments" >&2; exit 1; }
    done
    diff <(printf 'body=<!-- eval-queue q7-abc1234 -->\nreport\n') "$d/posts0"
    [[ ! -e "$d/posts1" ]] || { echo "eval-queue: posted a report twice" >&2; exit 1; }
    echo "eval-queue: OK"

# Self-test of the eval branch sweep's selection rules against a fixture.
eval-sweep-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f=scripts/fixtures/eval-sweep
    diff "$f/expected.txt" <(scripts/sweep-eval-branches.sh select 7 "$(date -u -d 2026-11-29 +%s)" < "$f/input.json")
    echo "eval-sweep: OK"

# Self-test of the refactoring report against a throwaway repository and a stub analyzer:
# test code is left out, ranking follows churn, and measuring nothing fails.
refactor-candidates-test:
    #!/usr/bin/env bash
    set -euo pipefail
    f="$PWD/scripts/fixtures/refactor-candidates"
    script="$PWD/scripts/refactor-candidates.sh"
    d=$(mktemp -d)
    trap 'rm -rf "$d"' EXIT
    export RCA="$f/analyzer" GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@example.com GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@example.com
    git init -q "$d/repo"
    cd "$d/repo"
    commit() { git add -A && git -c commit.gpgsign=false commit -q --allow-empty -m "$1"; }
    fails() { ! "$script" report > /dev/null 2> "$d/err" && grep -q "$1" "$d/err" || { echo "refactor-candidates: expected a failure naming '$1'"; exit 1; }; }
    commit empty
    fails 'no Rust files'
    mkdir -p src/tests tests
    # On Windows the fixtures check out with CRLF.
    cp "$f/lib.rs.txt" src/lib.rs
    cp "$f/quiet.rs.txt" src/quiet.rs
    echo 'fn module_test() {} // cog=99' > src/helpers.rs
    echo 'fn integration_test() {} // cog=99' > tests/it.rs
    commit first
    for n in 1 2; do echo "// $n" >> src/lib.rs; commit "$n"; done
    diff <(tr -d '\r' < "$f/expected.md") <("$script" report)
    ANALYZER_SILENT=1 fails 'measured nothing'
    # A relative path, which Git on Windows resolves where a `file://` URL of a temp dir fails.
    cd "$d" && git clone -q --no-local --depth 1 repo shallow
    cd shallow
    fails 'shallow clone'
    echo "refactor-candidates: OK"

# Self-test of the production run record against fixtures: per-step tokens and yield,
# mutation counts, the job-summary table and the digest.
# Rerun every asset generator in place (`scripts/assets.sh`); commit what changes.
assets:
    scripts/assets.sh write

# Committed generated assets match their generators. Linux only: the committed bytes come
# from Linux, and another platform's libm may round the generators' floats differently.
# Self-test: a copy of the assets with one byte changed is rejected and named.
[linux]
assets-check:
    #!/usr/bin/env bash
    set -euo pipefail
    scripts/assets.sh check
    copy="$(mktemp -d)"
    trap 'rm -rf "$copy"' EXIT
    mkdir -p "$copy/searchlight" "$copy/flagstone"
    cp -r searchlight/assets "$copy/searchlight/"
    cp -r flagstone/assets "$copy/flagstone/"
    printf '\x00' | dd of="$copy/flagstone/assets/dig.wav" bs=1 seek=100 conv=notrunc status=none
    printf '\xff' | dd of="$copy/searchlight/assets/weapons/rifle/rifle.glb" bs=1 seek=100 conv=notrunc status=none
    if out=$(MOHO_ASSETS_ROOT="$copy" scripts/assets.sh check 2>&1); then
        echo "assets check accepted a changed dig.wav and rifle.glb" >&2
        exit 1
    fi
    grep -q 'flagstone/assets/dig.wav' <<<"$out" || { echo "assets check did not name dig.wav: $out" >&2; exit 1; }
    grep -q 'searchlight/assets/weapons/rifle/rifle.glb' <<<"$out" || { echo "assets check did not name weapons/rifle/rifle.glb: $out" >&2; exit 1; }

[macos, windows]
assets-check:
    @echo "assets-check: skipped, Linux only"

# Release build of `game` laid out for copying: the executable with its committed `assets`
# and `content` beside it, in target/package/<game>/.
package game:
    #!/usr/bin/env bash
    set -euo pipefail
    cargo build --release -p {{game}}
    exe="target/release/{{game}}"
    [[ -f "$exe.exe" ]] && exe="$exe.exe"
    out="target/package/{{game}}"
    scripts/package.sh {{game}} "$exe" "$out"
    echo "packaged {{game}} in $out"

# Self-test of scripts/package.sh with a stub executable: the package holds the executable and
# the committed assets and content, no generator tool or README, and a second run drops
# whatever the first left in the output folder. The flagstone layout is checked the same way
# (assets only). It never builds.
package-test:
    #!/usr/bin/env bash
    set -euo pipefail
    work="$(mktemp -d)"
    local_dir=searchlight/assets/local
    probe="$local_dir/probe.glb"
    made_local=0
    [[ -d "$local_dir" ]] || made_local=1
    wrote_probe=0
    cleanup() {
        rm -rf "$work"
        [[ $wrote_probe == 0 ]] || rm -f "$probe"
        [[ $made_local == 0 ]] || rmdir "$local_dir" 2>/dev/null || true
    }
    trap cleanup EXIT
    exe="$work/searchlight"
    out="$work/out"
    printf '#!/bin/sh\n' > "$exe"
    chmod +x "$exe"
    fail() { echo "package-test: $1" >&2; exit 1; }
    # A git-ignored local map must stay out of the package.
    [[ ! -e "$probe" ]] || fail "$probe already exists; move it away before running the test"
    mkdir -p "$local_dir"
    echo probe > "$probe"
    wrote_probe=1
    mkdir -p "$out"
    echo stale > "$out/stale.txt"
    scripts/package.sh searchlight "$exe" "$out"
    [[ -f "$out/searchlight" && -x "$out/searchlight" ]] || fail "executable missing or not executable"
    expected="$(git ls-files searchlight/assets searchlight/content | grep -v '/tools/' | grep -v '\.md$' | sed 's#^searchlight/##' | LC_ALL=C sort)"
    packaged="$(find "$out/assets" "$out/content" -type f | sed "s#^$out/##" | LC_ALL=C sort)"
    [[ -n "$expected" ]] || fail "no committed assets or content found"
    for must in assets/arena.glb assets/proving_ground.glb assets/rifle_shot.wav content/items.toml content/kits.toml; do
        [[ -f "$out/$must" ]] || fail "$must missing from the package"
    done
    [[ "$packaged" == "$expected" ]] || fail "package files differ from the committed files (expected, then packaged): $expected -- $packaged"
    [[ ! -e "$out/assets/local" ]] || fail "the git-ignored local map shipped"
    [[ ! -e "$out/assets/tools" ]] || fail "assets/tools shipped"
    [[ -z "$(find "$out" -name '*.md')" ]] || fail "a markdown file shipped"
    [[ ! -e "$out/stale.txt" ]] || fail "stale file survived the first run"
    echo stale > "$out/stale.txt"
    scripts/package.sh searchlight "$exe" "$out"
    [[ ! -e "$out/stale.txt" ]] || fail "stale file survived a second run"
    # An output folder that is, or holds, the working directory or the executable's folder is
    # refused before anything is deleted.
    root="$(pwd -P)"
    guard="$work/guard"
    mkdir -p "$guard/sub"
    echo keep > "$guard/sentinel"
    refuses() {
        local dir=$1 target=$2 rc=0
        (cd "$dir" && "$root/scripts/package.sh" searchlight "$exe" "$target") > /dev/null 2>&1 || rc=$?
        [[ $rc -ne 0 ]] || fail "output '$target' from $dir was accepted"
        [[ -f "$guard/sentinel" && -f "$exe" ]] || fail "output '$target' from $dir deleted files"
    }
    refuses "$guard" .
    refuses "$guard/sub" ..
    refuses "$guard/sub" "$guard"
    refuses "$guard/sub" "$guard/sub/../.."
    refuses "$root" "$work"
    refuses "$guard" /
    # Flagstone ships its four cues under assets/ and no content folder.
    flagstone_exe="$work/flagstone"
    flagstone_out="$work/flagstone-out"
    printf '#!/bin/sh\n' > "$flagstone_exe"
    chmod +x "$flagstone_exe"
    scripts/package.sh flagstone "$flagstone_exe" "$flagstone_out"
    [[ -f "$flagstone_out/flagstone" && -x "$flagstone_out/flagstone" ]] || fail "flagstone executable missing or not executable"
    flagstone_expected="$(git ls-files flagstone/assets | grep -v '/tools/' | grep -v '\.md$' | sed 's#^flagstone/##' | LC_ALL=C sort)"
    flagstone_packaged="$(find "$flagstone_out/assets" -type f | sed "s#^$flagstone_out/##" | LC_ALL=C sort)"
    for must in assets/pickup.wav assets/dig.wav assets/mark.wav assets/unmark.wav; do
        [[ -f "$flagstone_out/$must" ]] || fail "$must missing from the flagstone package"
    done
    [[ "$flagstone_packaged" == "$flagstone_expected" ]] || fail "flagstone package files differ from the committed files (expected, then packaged): $flagstone_expected -- $flagstone_packaged"
    [[ ! -e "$flagstone_out/assets/tools" ]] || fail "flagstone assets/tools shipped"
    [[ ! -e "$flagstone_out/content" ]] || fail "flagstone shipped a content folder"
    [[ -z "$(find "$flagstone_out" -name '*.md')" ]] || fail "a markdown file shipped with flagstone"
    echo "package-test: OK"

run-record-test:
    #!/usr/bin/env bash
    set -euo pipefail
    # The caller's job context (a workflow's `PR`, for one) must not tag the fixture records.
    unset PR JOB STEP ISSUE GATE_CLASS HEAD_SHA DEVFLOW_SHA RUN_URL EXECUTION_FILE GITHUB_STEP_SUMMARY
    f=scripts/fixtures/run-record
    diff "$f/records.jsonl" <(
        ISSUE=7 GATE_CLASS=domain HEAD_SHA=abc DEVFLOW_SHA=f20ec3e45100 RUN_URL= \
            scripts/run-record.sh record "$f/execution.json" | jq -c 'del(.at)')
    for c in heading:glue line:domain header:glue none:; do
        [[ "$(scripts/run-record.sh gate-class < "$f/gate/${c%%:*}.md")" == "${c#*:}" ]] || { echo "gate-class ${c%%:*}: expected '${c#*:}'"; exit 1; }
    done
    diff "$f/table.md" <(scripts/run-record.sh table < "$f/records.jsonl")
    diff "$f/digest.md" <(scripts/run-record.sh digest < "$f/records.jsonl")
    # The meter: cache write by TTL, a cache miss (a rewrite after a step's first call), tool-result
    # bytes by tool including MCP tools, and the report a subagent handed back.
    diff "$f/record-meter.jsonl" <(
        ISSUE=8 GATE_CLASS=glue HEAD_SHA=abc DEVFLOW_SHA=f20ec3e45100 RUN_URL= \
            scripts/run-record.sh record "$f/execution-meter.json" | jq -c 'del(.at)')
    diff "$f/table-meter.md" <(scripts/run-record.sh table < "$f/record-meter.jsonl")
    diff "$f/digest-meter.md" <(cat "$f/records.jsonl" "$f/record-meter.jsonl" | scripts/run-record.sh digest)
    # Outcome: the PR that closes the issue (not one closing #70 for #7), its first pr-review
    # verdict, rounds and state; an issue with no PR gets null, and the digest counts by issue.
    diff "$f/records-outcome.jsonl" <(cat "$f/records.jsonl" "$f/record-meter.jsonl" | scripts/run-record.sh outcome "$f/pulls.json")
    diff "$f/digest-outcome.md" <(scripts/run-record.sh digest < "$f/records-outcome.jsonl")
    # A record from before the meter has no meter: the table skips it and the digest shows `-`.
    jq -c 'del(.steps[].meter)' "$f/records.jsonl" | scripts/run-record.sh table | grep -q 'Context and cache' \
        && { echo "run-record: a record without a meter must print no meter table"; exit 1; }
    jq -c 'del(.steps[].meter)' "$f/records.jsonl" | scripts/run-record.sh digest | grep -q '| orchestrator | 1 | - | 3 | - | - |' \
        || { echo "run-record: a record without a meter must show - in the digest"; exit 1; }
    # Entries of a split message carry a partial output count: step outputs must still add up to the
    # result's per-model output exactly, and input and cache counts to within 20% (a real run
    # showed 2-16% unattributed, from calls the log does not hold).
    for x in execution execution-partial; do
        scripts/run-record.sh record "$f/$x.json" | jq -e '
            .models as $m | [.steps[] | .models | to_entries[]] | group_by(.key) | all(
                . as $g | $g[0].key as $k
                | ["input", "output", "cache_read", "cache_write"] | all(. as $c
                    | ($g | map(.value[if $c == "output" then "output_est" else $c end]) | add) as $s | $m[$k][$c] as $t
                    | ($s - $t | fabs) <= $t * (if $c == "output" then 0 else 0.2 end)))' > /dev/null \
            || { echo "run-record $x: step tokens do not reconcile with model totals"; exit 1; }
    done
    diff "$f/record-partial.jsonl" <(
        ISSUE=9 GATE_CLASS=glue HEAD_SHA=abc DEVFLOW_SHA=f20ec3e45100 RUN_URL= \
            scripts/run-record.sh record "$f/execution-partial.json" | jq -c 'del(.at)')
    # A result the action reports as is_error is an error record; a run cut off by the usage limit
    # names its reset, and a record with no model work stays out of the digest.
    [[ "$(scripts/run-record.sh record "$f/execution-limit.json" | jq -r .subtype)" == error ]] \
        || { echo "run-record: an is_error result must record subtype error"; exit 1; }
    [[ "$(scripts/run-record.sh limit-reset "$f/execution-limit.json")" == 3:50am ]] \
        || { echo "run-record: limit-reset must read the reset time"; exit 1; }
    [[ -z "$(scripts/run-record.sh limit-reset "$f/execution.json")" ]] \
        || { echo "run-record: a run that was not cut off has no reset time"; exit 1; }
    diff "$f/digest.md" <(cat "$f/records.jsonl" <(scripts/run-record.sh record "$f/execution-limit.json") | scripts/run-record.sh digest)
    # Jobs other than orchestrate tag their record with `job` and `pr`; a record without a tag
    # keeps the orchestrate shape.
    tagged=$(JOB=ci-fix PR=12 HEAD_SHA=abc DEVFLOW_SHA=x RUN_URL= scripts/run-record.sh record "$f/execution.json")
    jq -e '.job == "ci-fix" and .pr == 12 and .issue == null' <<<"$tagged" >/dev/null \
        || { echo "run-record: JOB and PR must tag the record"; exit 1; }
    scripts/run-record.sh record "$f/execution.json" | jq -e 'has("job") or has("pr") | not' >/dev/null \
        || { echo "run-record: an untagged record must carry neither job nor pr"; exit 1; }
    scripts/run-record.sh table <<<"$tagged" | grep -q '^#### Run record: ci-fix PR #12,' \
        || { echo "run-record: a tagged table must name the job and PR"; exit 1; }
    cat "$f/records.jsonl" <(echo "$tagged") | scripts/run-record.sh digest | grep -q '^### ci-fix, unknown: 1 runs' \
        || { echo "run-record: the digest must group by job"; exit 1; }
    EXECUTION_FILE="$f/execution.json" JOB=respond PR=3 scripts/run-record.sh emit | grep -q '^RUN-RECORD {.*"job":"respond"' \
        || { echo "run-record: emit must print a RUN-RECORD line"; exit 1; }
    echo "run-record: OK"

# Platform-transcendental check on the engine sim files in scripts/sim-math.txt, plus
# self-tests that the script rejects and accepts its fixtures (each fixture's list is scripts/fixtures/<name>.txt).
sim-math:
    #!/usr/bin/env bash
    set -euo pipefail
    run() { status=0; out=$(scripts/check-sim-math.sh "scripts/fixtures/$1.txt" 2>&1) || status=$?; }
    fail() {
        echo "sim-math self-test failed: $1" >&2
        echo "  expected: $2" >&2
        echo "  got: exit $status, output:" >&2
        sed 's/^/    /' <<<"$out" >&2
        exit 1
    }
    # rejects <fixture> <expected>...: non-zero exit; every word containing ':<digits>' is a
    # file:line and the flagged file:line set must equal those exactly; every other word must
    # appear in the output.
    rejects() {
        local fixture=$1 e ok=1 want=()
        shift
        run "$fixture"
        [ "$status" -ne 0 ] || ok=0
        for e in "$@"; do
            if [[ "$e" =~ :[0-9]+$ ]]; then
                want+=("$e")
            else
                grep -qF -- "$e" <<<"$out" || ok=0
            fi
        done
        if [ "${#want[@]}" -gt 0 ]; then
            [ "$(grep -oE '[A-Za-z0-9_./-]+:[0-9]+' <<<"$out" | sort -u)" = "$(printf '%s\n' "${want[@]}" | sort -u)" ] || ok=0
        fi
        [ "$ok" -eq 1 ] || fail "$fixture" "non-zero exit, exactly these file:line flags, and these words: $*"
    }
    # accepts <fixture>: exit 0.
    accepts() {
        run "$1"
        [ "$status" -eq 0 ] || fail "$1" "exit 0"
    }
    scripts/check-sim-math.sh scripts/sim-math.txt
    c=scripts/fixtures/sim-math-call.rs
    rejects sim-math-call moho_core::sim_math "$c":{2..21}
    rejects sim-math-gated-decl scripts/fixtures/sim-math-gated-decl.rs:5
    rejects sim-math-qualified scripts/fixtures/sim-math-qualified.rs:2 scripts/fixtures/sim-math-qualified.rs:3
    rejects sim-math-paths scripts/fixtures/sim-math-paths.rs:2 scripts/fixtures/sim-math-paths.rs:3 scripts/fixtures/sim-math-paths.rs:4
    rejects sim-math-missing scripts/fixtures/sim-math-nonexistent.rs
    accepts sim-math-clean
    accepts sim-math-unlisted
    accepts sim-math-after-tests
    accepts sim-math-gated-item
    # Per package: `--workspace --all-features` lets rapier's glamx enable glam/libm and mask a missing feature.
    cargo nextest run -p moho_core -E 'test(glam_rotation_uses_libm_sin_and_cos)'

# Layering check on the real crate graph, plus self-tests that each rule rejects its fixture.
layering:
    #!/usr/bin/env bash
    set -euo pipefail
    graph="$(mktemp)"
    trap 'rm -f "$graph"' EXIT
    export MOHO_LAYERING_GRAPH="$graph"
    # Forward slashes: bash strips the backslashes of an unquoted Windows path.
    rejects() { "{{replace(just_executable(), '\', '/')}}" _layering-rejects "$@"; }
    rejects-graph() { "{{replace(just_executable(), '\', '/')}}" _layering-rejects-graph "$@"; }
    accepts-graph() { "{{replace(just_executable(), '\', '/')}}" _layering-accepts-graph "$@"; }
    collects() { "{{replace(just_executable(), '\', '/')}}" _layering-collects "$@"; }
    scripts/check-layering.sh scripts/layering.txt
    rejects layering-violation 'engine-reaches-game: flagstone_ui → flagstone_game'
    rejects layering-engine-searchlight 'engine-reaches-game: moho_renderer → moho_render_api'
    rejects layering-unassigned 'unassigned: moho_input'
    rejects layering-platform 'domain-reaches-platform: flagstone_ui → egui'
    rejects layering-platform 'domain-reaches-platform: flagstone → wgpu'
    rejects layering-platform 'domain-reaches-platform: flagstone_ui → winit'
    rejects layering-cross-line 'cross-game-line: flagstone_ui → flagstone_game'
    rejects layering-cross-line 'cross-game-line: flagstone → flagstone_ui'
    rejects layering-duplicate 'duplicate: moho_input'
    rejects layering-unknown 'unknown: moho_gmae'
    rejects layering-repeated-row 'repeated row: engine'
    rejects layering-gpu 'gpu-outside-renderer: moho_renderer → wgpu'
    rejects layering-gpu 'gpu-outside-renderer: moho_renderer → naga'
    rejects-graph layering-gpu-graph layering-gpu-graph-direct 'gpu-outside-renderer: flagstone_ui → wgpu'
    rejects-graph layering-gpu-graph layering-gpu-graph-egui-wgpu 'gpu-outside-renderer: flagstone_ui → egui-wgpu'
    accepts-graph layering-gpu-graph layering-gpu-graph-renderer-only
    accepts-graph layering-gpu-dev-graph layering-gpu-graph-dev-only
    rejects-graph layering-gpu-dev-graph layering-gpu-graph-dev-runtime 'gpu-at-runtime: flagstone_ui → wgpu'
    rejects-graph layering-gpu-graph layering-gpu-graph-dev-only 'gpu-outside-renderer: flagstone_ui → egui-wgpu'
    collects dirty layering-collect 'gpu-outside-renderer: flagstone_ui → wgpu'
    collects clean layering-collect 'layering: OK'
    collects devonly layering-collect 'gpu-outside-renderer: flagstone_ui → egui-wgpu'
    collects devonly layering-collect-dev 'layering: OK'

# Fails unless the layering check exits non-zero on the fixture and prints the expected line.
[private]
_layering-rejects fixture expected:
    #!/usr/bin/env bash
    set -uo pipefail
    out=$(scripts/check-layering.sh scripts/fixtures/{{fixture}}.txt 2>&1)
    status=$?
    if [ "$status" -ne 0 ] && grep -qF -- '{{expected}}' <<<"$out"; then
        exit 0
    fi
    echo "layering self-test failed: {{fixture}}" >&2
    echo "  expected: non-zero exit and line: {{expected}}" >&2
    echo "  got: exit $status, output:" >&2
    sed 's/^/    /' <<<"$out" >&2
    exit 1

# Like _layering-rejects, but reads the crate graph from scripts/fixtures/<graph>.graph.
[private]
_layering-rejects-graph fixture graph expected:
    #!/usr/bin/env bash
    set -uo pipefail
    out=$(MOHO_LAYERING_GRAPH=scripts/fixtures/{{graph}}.graph scripts/check-layering.sh scripts/fixtures/{{fixture}}.txt 2>&1)
    status=$?
    if [ "$status" -ne 0 ] && grep -qF -- '{{expected}}' <<<"$out"; then
        exit 0
    fi
    echo "layering self-test failed: {{graph}}" >&2
    echo "  expected: non-zero exit and line: {{expected}}" >&2
    echo "  got: exit $status, output:" >&2
    sed 's/^/    /' <<<"$out" >&2
    exit 1

# Fails unless the layering check passes on the table and graph fixture pair.
[private]
_layering-accepts-graph fixture graph:
    #!/usr/bin/env bash
    set -uo pipefail
    out=$(MOHO_LAYERING_GRAPH=scripts/fixtures/{{graph}}.graph scripts/check-layering.sh scripts/fixtures/{{fixture}}.txt 2>&1)
    status=$?
    if [ "$status" -eq 0 ] && grep -qF -- 'layering: OK' <<<"$out"; then
        exit 0
    fi
    echo "layering self-test failed: {{graph}}" >&2
    echo "  expected: exit 0 and 'layering: OK'" >&2
    echo "  got: exit $status, output:" >&2
    sed 's/^/    /' <<<"$out" >&2
    exit 1

# Runs the real graph collection against scripts/fixtures/stub-cargo/cargo, so the
# own-reach pruning in check-layering.sh is exercised. ui=dirty makes flagstone_ui's wrapper
# crate pull in wgpu (must be rejected); ui=clean leaves only flagstone's path through
# moho_renderer (must pass); ui=devonly gives flagstone_ui egui-wgpu as a dev-dependency only
# (rejected by layering-collect, passed by layering-collect-dev's gpu-dev row). Expects
# 'layering: OK' with exit 0, else non-zero and the line.
[private]
_layering-collects ui table expected:
    #!/usr/bin/env bash
    set -uo pipefail
    out=$(MOHO_LAYERING_CARGO=scripts/fixtures/stub-cargo/cargo STUB_CARGO_UI={{ui}} MOHO_LAYERING_GRAPH= scripts/check-layering.sh scripts/fixtures/{{table}}.txt 2>&1)
    status=$?
    if [ '{{expected}}' = 'layering: OK' ]; then
        [ "$status" -eq 0 ] && grep -qF -- '{{expected}}' <<<"$out" && exit 0
    else
        [ "$status" -ne 0 ] && grep -qF -- '{{expected}}' <<<"$out" && exit 0
    fi
    echo "layering self-test failed: collect_graph with stub cargo, flagstone_ui {{ui}}, {{table}}" >&2
    echo "  expected: {{expected}}" >&2
    echo "  got: exit $status, output:" >&2
    sed 's/^/    /' <<<"$out" >&2
    exit 1
