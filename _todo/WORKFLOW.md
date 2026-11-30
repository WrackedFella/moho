# Moho — Workflow

How features reach a merged PR: the flow, who does each step, and the switches that
change how it runs. Humans decide what to build; agents write specs, tests and code behind
deterministic gates, and an agent PR merges itself once its checks and the automated
review pass. A person merges the rest. Moho specifics:
[`wiki/process/agentic-workflow.md`](../wiki/process/agentic-workflow.md). How the workflow
works in general: the [devflow wiki](https://github.com/WrackedFella/claude-skills/blob/main/wiki/README.md). Update this file
when a switch or a todo changes.

```
Feature → Cards (spec per card) → Implementation (one card per run) → PR → Merge
```

## Run options

| Switch | Where | Values | Effect |
|---|---|---|---|
| `Card review` | [`CLAUDE.md`](../CLAUDE.md) | `required` (now), `not required` | `required`: refine and the Tech Lead leave cards unlabeled and a human approves each one (applies `agent-ready`). `not required`: the Tech Lead, refine and publish label the cards that pass the promotion checks (Gherkin criteria, test map, gate class, footprint, no open question, not human-driven) `agent-queued`, and the Chain workflow starts each card once every card blocking it is closed. Approving the feature is then enough to start work |
| `Domain-test review` | [`CLAUDE.md`](../CLAUDE.md) | `agent` (now), `required`, `not required` | Applies to `domain` cards. `agent`: no pause; `devflow:test-critic` attacks the pushed failing tests (max 2 rounds) and the PR lists its findings. `required`: the orchestrator stops after the tests for a human to approve. `not required`: no review; the PR lists the tests as unreviewed |
| `agent-ready` label | Issue | the Chain workflow, which swaps it in for `agent-queued`; applied by hand only to start one item at once, bypassing the blocker wait, `eligible=no` stop and `AGENT_MAX_RUNS` | The run trigger. A `feature` issue goes to `/devflow:refine`; any other issue goes to `/devflow:orchestrate`. Not a status |
| `agent-queued` label | Issue | applied by a human (or by the Tech Lead, refine or publish under `Card review: not required`); lanes apply this one, not `agent-ready` | The approval. Approves a work item to run once every issue blocking it (`blocked by`) is closed. The Chain workflow (`chain.yml`, no model call) swaps it for `agent-ready` and dispatches the run, on an issue closing, the label being added, a Claude run finishing, and every 2 hours. It never starts an item whose board header says `eligible=no`: it comments once that the chain stops there, and continues when that item closes. A blocker closed as not planned or duplicate also stops it, with a comment, and so does an item or blocker labelled `agent-paused` (it waits for a `Resume` comment). When several items are free it starts them by board `priority` (`P0` first, no priority last), then issue number (D0057). It holds an item whose tech-spec Footprint paths (outside `wiki/` and `_todo/`) an open PR into `dev` changes, with a comment once, and starts it when that PR merges or closes (claude-skills D0054) |
| `AGENT_MAX_RUNS` | Repository variable | number, default 1 | Unattended runs at once that the Chain workflow allows, counting queued and running `claude.yml` (one per work item) and `orchestrate-eval.yml` runs; a run waiting out the usage limit counts, but a run of an item that is `agent-paused` or has an open PR into `dev` (`Closes #<n>`) holds no slot (claude-skills D0057) |
| `Agent-eligible` | Board | Yes / No | `No` keeps the card for a human to drive. Set by hand, with Ready |
| Gate class | Card | `domain`, `glue` | Decides whether `Domain-test review` applies |
| Where it runs | — | Actions, Project thread, local terminal | See below |

Where it runs:

| Runtime | Start it with | Notes |
|---|---|---|
| GitHub Actions (`claude.yml`) | Label `agent-ready`, or manual dispatch with an issue number; a comment starting with `Resume` on a paused issue resumes it | Unattended. A run that needs an answer comments its questions, labels the issue `agent-paused` and stops; a `Resume` comment from an owner, member or collaborator restarts the same skill, which continues from the pushed branch or published cards. Default Claude App token only, no board access. One run per issue at a time; refine 30 min / 100 turns, orchestrate 180 min / 200 turns. devflow follows the marketplace's default branch, not the repo pin. Edits to workflow files need a human merge. Orchestrate builds a single-part card with `devflow:builder` (tests, code, challenge fixes and refactor in one context) and a card whose tech spec marks parts with `test-writer` and `implementer`; the `step-check` Stop hook blocks the first stop of a run that skipped a main-loop step. Orchestrate runs log one `RUN-RECORD` line (tokens per model, per-step tokens and files edited, mutation counts, devflow commit, and per step a meter: peak context, cache write by TTL, cache misses, tool-result bytes by tool, report size; claude-skills D0040) and print it in the job summary; the execution log is not uploaded. A run the subscription's usage limit cuts off (its last result names the reset time) is started again by the `Resume after usage limit` job after the reset, up to three runs, continuing from the pushed branch; an `is_error` result records as subtype `error`, and records with no model work stay out of the digest. `scripts/run-record.sh collect \| scripts/run-record.sh digest` reads recent runs into a per-gate-class digest. Telemetry pilot (claude-skills D0033, D0034): with the `OTEL_EXPORTER_OTLP_ENDPOINT` and `OTEL_EXPORTER_OTLP_HEADERS` secrets set, orchestrate runs export metrics and API events over OTLP tagged `gh.run_id`, `issue`, `gate_class`, `lane`; prompts, tool input and account identity are never exported; with no secret the run exports nothing |
| Conflicts (`conflicts.yml`) | Every push to `dev`, or by hand | Reads each open agent PR's `mergeable_state` (no model call) and dispatches itself once per PR in conflict, because the model action rejects a `push` event; `-f pr=<n>` resolves one PR. Each dispatched run merges `dev` in, resolves the conflict, runs `just check`, pushes, and dispatches the PR review for the new head. A conflict that needs a decision, or a run that pushes nothing, labels the PR `needs-human` |
| `@claude` comment (`claude-comment.yml`) | A comment by an owner, member or collaborator on an issue or PR | For small jobs such as resolving a PR's merge conflict |
| PR review (`pr-review.yml`) | Off unless repository variable `PR_REVIEW_ENABLED` is `true` (Settings → Secrets and variables → Actions → Variables). When on: dispatched after an orchestrate run opens a PR, a PR opened or marked ready for review, or green CI after a CI fix. Skips, before any model call, a PR that links no work item (no `Closes #N`) or changes only docs (Markdown, `wiki/`, `_todo/`) and agent, CI, editor or gate config (`.github/`, `.claude/`, `.vscode/`, `.mcp.json`, `.gitignore`, `scripts/`, `justfile`), which a person reviews; build and toolchain config is reviewed. A dispatch with `dry_run_range` and `dry_run_issue` reviews two commits, posts nothing, and runs even when off | `/devflow:pr-review`, started only by this workflow's prompt or a typed command, posts `Verdict: approve\|reject`, `Route: fix\|human`, `Sign-off: agent\|human` as the reviewer App (the skill writes the review to a file and the workflow's `Post review` step posts it with an App token created just before, so a review that runs past an hour still lands; claude-skills D0061); `scripts/pr-verdict` computes the three lines from the confirmed findings. Reject requests changes; approve is a comment (`PR approval: off`). An agent PR into `dev` approved with `Sign-off: agent` is merged by the reviewer App, pinned to the reviewed SHA, when variable `PR_AUTOMERGE` is `glue` (no domain path changed) or `all`, and `scripts/merge-eligibility.sh` passes: no gate, agent-config or process path changed, no outside comment, no `needs-human` or `agent-paused`, CI on `dev` green. Otherwise the PR gets a comment naming each failed rule, and a person merges. Promotions into `main` are merged by a person. On an agent PR, reject with `Route: fix` runs `/devflow:respond` (its `test-guard` and `e2e-guard` refuse any edit to an existing test) and a fresh review on the new head, up to `PR_REVIEW_MAX_ROUNDS` (variable, default 3) fix rounds; a stall, a declined blocker or the cap labels the PR `needs-human`. Red CI is left to `ci-fix.yml`. A PR in conflict with `dev` is skipped before any model call (`conflicts.yml` resolves an agent PR's; a person merges `dev` into any other). A head whose own change from its merge base with `dev` equals the last approved head's (a clean merge of `dev`) takes that approve as a posted review without a model run (`scripts/carry-verdict.sh`); a reject is never carried (claude-skills D0053). Usage per step goes to the Step Summary and a PR comment; `scripts/review-usage.sh total` totals it per PR, tier and model, tokens first |
| Project thread | `/devflow:orchestrate <issue>` or a planning skill; `/devflow:publish` files leftover drafts and is typed only | Cloud session on its own branch. Run `bash scripts/cloud-tools.sh` first when it must build. Cannot reach the board. Files an approved card as an issue with `gh` and deletes its draft; the Board sync workflow moves Status |
| Orchestrate eval (`orchestrate-eval.yml`) | Manual dispatch with a label, optional card IDs, replays per card and model | Replays closed cards from `.github/eval/orchestrate-set.json` at their merged PR's start commit, pushing only to `eval/<label>/<ID>-r<n>`; tracker writes are off the allow-list. Logs one `EVAL-RECORD` per replay (gate, held-out tests, reference test names present, commits, mandatory steps skipped, pause, main-loop peak context, turns, time, tokens per model) and dispatches a pr-review dry run on each. `rereview` replays nothing and dispatches one more dry run per existing replay branch, for the review's flip rate. `intake_only` stops each replay after step 1's conformance check, to measure intake pauses alone. `devflow_ref` loads devflow from a claude-skills branch or SHA instead of `main`, so an unmerged change is measured without merging it. `scripts/eval-score.sh collect <label> \| scripts/eval-score.sh report` scores a set by cause: pass, defect, conflict (a `needs-decision` blocker: a planning problem), paused, gate-fail. Replays cut off by the subscription usage limit are flagged `limited`, skip review, and are redispatched after the reset (label `<label>-a<n>`, at most twice). `branch-sweep.yml` deletes `eval/` branches 7 days after their last commit and `eval-base/` branches once no replay of the card remains, never one backing an open PR or while a replay runs; scoring reads run logs, not branches |
| Wiki fold (`wiki-fold.yml`) | Daily, or by hand | Folds `wiki/_proposals/*.md` into the pages listed under `Wiki shared pages` in [`CLAUDE.md`](../CLAUDE.md) with `/devflow:wiki fold`, deletes the files and opens one docs-only PR into `dev` (no model call when there are none, or a fold PR is open). The PR review skips it; a person merges it. Needs claude-skills `wiki` with proposals (D0055) |
| Local terminal | Same slash commands | The repo pin in `.claude/settings.json` applies; the Stop hook runs the gate |

Always on: no skill merges (only the PR review workflow does); agents answer PR comments with commits and replies and never
resolve threads; a feature is planned by a human before agents implement any of its cards.

## Board state

Board Status is the record of item state and moves by event (Board sync workflow, secret
`BOARD_TOKEN`): `agent-ready` on a work item or a draft PR → In progress; PR ready for
review → In review; merged PR or closed issue → Done; an issue body with a `Tech spec`
heading and a board header naming the gate → Ready. Status only moves forward. Running
the workflow by hand (Backfill, dry run by default) moves every item to the Status its
issue implies. Agent-eligible is set by a human, through the card's board header.

## Todo

- **PR agent merges:** `PR_AUTOMERGE=glue` until 10 glue merges land with green CI on `dev`
  and no revert, then `all`. Open: whether the moho-reviewer App has Issues write to file
  follow-ups.
- **devflow roadmap:** claude-skills issues labelled `roadmap` (features #93 GATE-F1, #94 SRC-F1, #95 COST-F1, #96 ACC-F2) hold the devflow work; the items below are the moho-only ones.
- **Cloud devflow refresh (#109):** cloud threads start on current devflow; refresh per session, not per environment build; `scripts/cloud-tools.sh` prints the devflow version.
- **`CI covers` (#106):** after the claude-skills change, set `CI covers: gate, mutation` in `CLAUDE.md`.
- **Parallel parts eval:** add 1-2 closed cards with marked parts to `.github/eval/orchestrate-set.json`, so the `test-writer` and `implementer` path is measured as the builder path is (#101).
- **Eval automation:** the change-gated eval queue (`eval-automation` proposal step c). Reopen lanes when the run-record digest has about 10 runs per gate class.
- **Orchestrate eval:** measure each change to orchestrate's delegation (subagent folds, model or effort per role) on `.github/eval/orchestrate-set.json`; keep a change only if it scores no worse on gate, reference test names, review defects and skipped steps; conflicts score planning, not orchestrate. Grow the set toward 20 cards from real run failures.
- Confirm in threads that the Skill-tool calls inside `orchestrate`
  (`/simplify`, `/devflow:comment-audit`, `/devflow:wiki`) succeed; `step-check` reports them present in Actions runs.
- Verify refine on a real feature: questions land as a comment, a re-run adds no
  duplicate cards, and parallel card runs don't collide on shared manifests.
- Add a short `CLAUDE.md` at each line's crate root so a thread picks up its line's rules.
- Recheck that forked `/devflow:comment-audit` runs in the thread's checkout (it ran in
  the wrong one in a local worktree run).
- Recheck Project settings for a Plugins option; if present, move devflow delivery from
  the environment setup script to it.
- Run benchmarks weekly or on demand instead of on every `dev` push; delete the stale
  `.github/CICACHE.md` and `.github/docker`.
