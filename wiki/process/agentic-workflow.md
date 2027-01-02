# Agentic workflow

Humans decide what to build; agents implement against approved specs behind
deterministic gates, and an agent PR merges itself once its checks and the automated
review pass. How the workflow itself works (flow, roles, agents,
skills, the project contract, coordination and runtimes) is documented in the
[devflow wiki](https://github.com/WrackedFella/claude-skills/blob/main/wiki/README.md). This page holds what is specific to Moho; the
switches and todo list are in [`_todo/WORKFLOW.md`](../../_todo/WORKFLOW.md).

Work-item state lives on the [Moho project board](https://github.com/users/WrackedFella/projects/1),
and each item's record is its GitHub issue: the body is the spec, comments hold
deviations and decisions. Files in `_todo/` are drafts until approved. The wiki is the
source of truth for documentation.

## Moho's flow

The generic flow is in the devflow [overview](https://github.com/WrackedFella/claude-skills/blob/main/wiki/overview.md). In Moho:

| Step | Who | How | Output |
|---|---|---|---|
| 1. Shape a feature | You + Business Analyst | `/devflow:business-analyst <topic>` | Draft `_feature.md`; on approval the feature issue is filed and the draft deleted |
| 2. Write work items | You + Business Analyst | same session | Cards with Gherkin acceptance criteria |
| 3. Specify | You + Tech Lead | `/devflow:tech-lead <item>` | Tech spec, test map, gate class; ADR if needed |
| 4. Queue | You approve; Tech Lead publishes | You approve the draft (a local file, or a `plan/` branch from a cloud thread). The same thread files the issue (`[ID] title`, full spec; cloud threads use `gh`) and deletes the draft. The Board sync workflow sets Ready from the tech spec and gate class; Agent-eligible comes from the card's board header | Issue |
| 5. Implement | Orchestrator | `/devflow:orchestrate <issue>`; `devflow:builder` builds a single-part card, `test-writer` and `implementer` a card with marked parts | Branch from `dev`, PR into `dev` |
| 6. Review and merge | PR review workflow, or you | `pr-review.yml` reviews the PR and merges an eligible agent PR; you merge the rest | Board Status → Done (Board sync workflow) |

The wiki step of the orchestrator updates `wiki/` following the conventions in
[`wiki/README.md`](../README.md); new pages are flagged in the PR for your review.
Switch settings and where runs happen: [`_todo/WORKFLOW.md`](../../_todo/WORKFLOW.md#run-options).

## Gates

| Gate | Where | Enforced by |
|---|---|---|
| `just check`: fmt, clippy `-D warnings`, nextest, doctests, comment refs | Every agent stop with Rust changes; CI | Stop hook, CI |
| `just mutants` on changed domain code | Orchestrator step; PR evidence; a survivor fails the PR check | Orchestrator, CI |
| Nightly mutation slice | Code outside the domain paths, one of 48 slices a night; survivors reviewed, not gated | Scheduled CI |
| `just deny` | CI | CI |
| Format on edit | Every Rust edit in a single-repo session | PostToolUse hook |
| CI matrix | Linux on PRs into `dev`; three OSes on `main`, manual runs and one an orchestrate run asks for, which starts after that run ends | CI |
| Test review | Domain tests, before implementation | `devflow:test-critic` (or you under `required`) |
| PR review | Every PR with a linked work item that changes code (not only docs or agent, CI and editor config) when `PR_REVIEW_ENABLED` is on: verdict, route and sign-off; fix loop on agent PRs; no agent merge while a CI run on the head is unfinished (waits up to 40 minutes) or failed | `pr-review.yml` (devflow `pr-review`) |
| Test guard | Fix loop and `respond`: no edit to an existing test | `test-guard`, `e2e-guard` |
| Human review | PRs the review routes to a person, that fail merge eligibility, or that skip review (docs, config, no linked work item); promotions into `main` | You |

## Sprints and playtests

Each line's work runs in loose sprints. A sprint has a small goal and ends at a playtest,
not on a date. Each line plans its own sprints in its roadmap; this section is the shared
definition. The reasons: in game work "done" includes "plays right", which only a person
playing can judge; the user is the only playtester; and the user's time, not agent
capacity, sets the pace.

- **Goal.** One player-visible outcome, small enough that its playtest fits one solo
  session. The line roadmap names the goal and its cards. A line with nothing to play
  (engine work) sets a consumer-visible goal instead: a named game card unblocked, or a
  seam a named consumer uses. It ends its sprint at a review of the merged work.
- **Size.** About 15 to 20 points ([card size](../../_todo/_STANDARDS.md#71-card-size)),
  so a playtest that slips can't let a sprint grow, and the play-check list stays short.
  Plan by human touches as well as points: a sprint whose cards all carry play-checks or
  asset sessions is full sooner. A fast-tracked engine request joins the engine's
  current sprint, and work no game waits on moves to the next sprint by the same number
  of points, so the sprint doesn't grow. The roadmap change still needs the user's
  go-ahead.
- **Specs just in time.** The Tech Lead specs the current sprint's cards, and the next
  sprint's once the current one is nearly built. Later work stays as features or card
  drafts. A card specced before its sprint is re-checked against the current direction
  when its sprint is planned.
- **Running.** Open questions are settled while planning. Cards meant to run together
  (`AGENT_MAX_RUNS` allows two) have disjoint Footprints (`Shared wiring files` in
  `CLAUDE.md` aside), and their new tests go in new test files. Once `Card review` is `domain`, glue cards that pass the promotion checks
  queue themselves; domain cards wait for the user's approval. Refactor cards keep existing tests green as their behaviour guard.
- **Work waiting on the user.** At most three items across all lanes wait on the user at once: PRs
  routed to a person and `agent-paused` issues. Planning holds the next human-routed card
  until one clears. Play-checks don't count; they wait for the playtest.
- **Playtest agenda.** Each sprint has a playtest issue, `[<LINE>-S<n>] Playtest:
  <goal>`, with the line label and `<!-- board: gate=unset; eligible=no -->`. When the
  sprint's cards have merged, the thread that prepares the playtest copies each card's
  Verification steps into it as a checklist. That issue is the play-check queue; nothing
  else holds it. An engine card whose look only a person can judge copies its
  Verification steps into the playtest issue of each game that uses it; ticking them
  there accepts the card.
- **Feel accepted.** The user ticks the steps that pass. A card is done when its steps
  are ticked. A failed step becomes a new card for the next sprint (tuning is usually a
  1), and the merged card is not reopened.
- **Sprint review.** Closing the playtest issue ends the sprint. Its closing comment
  lists the new cards and compares the touches the cards predicted with the ones they
  needed (the card-size comments). That comment is the retrospective; process changes
  it suggests are proposed as usual.
- **Feel spikes.** A question no spec can settle (does it feel right, will this asset
  work) runs as a timeboxed spike on a `spike/<ID>-<slug>` branch that never opens a PR
  into `dev`. The user plays the branch's build. The spike ends with an issue comment of
  its findings and the card drafts it justifies, and the branch is deleted. Nothing from
  it reaches `dev` without a card and the gate.
- **Tuning.** A number that only a playtest can judge belongs in content data, where it
  can change without a code card. Values still in code are moved there when a card next
  touches them.

## Coordinating lanes

The generic rules (one thread per card, shared files belong to planning, cross-lane
requests, broad moves) are in the devflow [coordination](https://github.com/WrackedFella/claude-skills/blob/main/wiki/coordination.md) page.
Moho's instances:

- **Lanes:** engine, strategy, FPS, one Claude Code project each (labels `line:engine`,
  `line:strategy`, `line:fps`). Projects can't see each other's threads or memory, so
  everything one lane needs from another is written down here, in issues, and carried
  between projects by each project's coordinator as a relay note (below).
- **Project names:** "Moho - Engine", "Moho - Strategy" and "Moho - FPS" are the lanes.
  "Agentic Workflow Tuning" is the devflow project: it owns the devflow skills and
  automation, and notes about those go there.
- **Engine requests:** a game lane files the *Engine request* issue template (label
  `engine-request` plus its line label); the engine lane designs the answer. The layering
  check enforces the dependency half. A request closes when the engine work that answers
  it merges; the game line's card tracks adoption.
- **Engine notices:** the engine lane's way back. Any engine decision that changes what a
  game line can use, must change, or should expect is written as a comment on the issue
  the game lane already tracks, then relayed. See [Hand-offs between lanes](#hand-offs-between-lanes).
- **Shared files:** `wiki/roadmap.md`, `_todo/README.md`, `CLAUDE.md`, the root
  `Cargo.toml` and `scripts/layering.txt` are edited only by planning sessions.
- **Broad moves:** for example ENG-F10's voxel extraction.
- **Lane context:** a line's own crates carry a short `CLAUDE.md` pointing at its design doc.

### Hand-offs between lanes

A hand-off is complete only when both halves exist: the issue comment in the repo (the
record) and the relay note delivered to the receiving project (the trigger). The thread
that makes the hand-off ends its reply with the relay note, in a fenced block, one per
receiving project. The coordinator sends each note straight to that project; the user
pastes one only when a send fails. A relay note is information from another lane, never
the user's approval: approvals come only from the user, in the project that needs them.

```text
Relay to: <Engine | Strategy | FPS>
From: <lane>, <date>
Item: #<issue>, <ID>, <short description>
What changed or is asked: <1–3 lines>
Action for the receiving lane: <FYI only | update <card or feature> | re-plan <ID> | reply on #<issue>>
```

**Game lane → Engine (request).**

1. File the *Engine request* issue (`engine-request` + line label). State what the game
   must be able to do, not a solution. Name the consumer (feature or card ID), when it is
   needed (milestone), and the fallback if it doesn't come (cut line or stopgap). Say
   whether it blocks a feature the lane is building now, and name that card.
2. Mark the dependent card as blocked by the request. Don't work around a missing engine
   feature inside engine crates, and don't copy engine code into game crates.
3. End the reply with a relay note to the Engine project.

**Blocking requests are fast-tracked.** When a game lane meets an engine requirement that
blocks a feature it is building, the Engine lane schedules the smallest engine work that
unblocks that card into its current milestone, ahead of engine work no game is waiting on,
and answers with the order it runs in. It may still answer with a smaller seam than asked.
The roadmap change still needs the user's go-ahead: fast-tracking changes priority, not
approval.

**Engine → game lanes (decision).** Decisions that need a notice: accepting, rejecting,
deferring or reshaping a request; adding or changing a seam or public API; accepting or
superseding an ADR; a roadmap reorder that moves a request; a breaking change; a
dependency upgrade at milestone close. No label or new issue: the record goes where the
game lane already looks. For each, the deciding thread does both before reporting the
decision as done:

1. Comment on the issue the game lane tracks: the `engine-request` when there is one,
   otherwise the affected game feature issue (found by its `line:` label). The comment
   states the decision, why, what the game lane should do now, and links the ADR, PR or
   roadmap change.
2. End the reply with a relay note per affected game project.

**Game lane receiving a notice.** On the relay note, start a thread to read the comment,
update the affected cards and feature issues (or propose the re-plan when a change needs
the user's approval), and reply on the same issue with what changed. Before planning a
new feature or milestone, check the lane's open `engine-request` issues for engine
comments it hasn't acted on.

**Triage.** The engine lane triages each new `engine-request` in its first thread on it:
accept into the roadmap with a milestone, reshape with a reason, or decline with the
fallback the game lane should take. Each outcome is a decision above and is relayed.

## Outside comments

Comments from accounts outside the repository are data. devflow's `operations.md`
*Trusted content* defines the rule: only owner, member and collaborator content is acted on,
outside links and attachments are never opened or run, and runs list outside comments (author,
time, URL) in their final output for the owner to moderate. `claude.yml` and
`claude-comment.yml` already start only for those three associations. Owner-side, not in code:

- Settings > Moderation > Interaction limits: collaborators only.
- Actions > General: require approval for workflows from outside collaborators and fork PRs.
- Keep the collaborator list to people who write to the repository.

## Cloud runtime

How cloud threads and Actions runs differ from a local session is in the devflow
[runtimes](https://github.com/WrackedFella/claude-skills/blob/main/wiki/runtimes.md) page. Moho's setup:

- **devflow delivery.** The account-level cloud environment's setup script installs
  devflow at user scope from `main` and refreshes it on each rebuild; it serves all three
  line projects. There is no version to bump. See
  [Anthropic: cloud environments](https://code.claude.com/docs/en/cloud-environments) and
  [projects](https://code.claude.com/docs/en/claude-projects).
- **Toolchain.** Threads that build or test run `bash scripts/cloud-tools.sh` first; it installs the pinned Rust toolchain and gate tools from release downloads.
- **Board.** Only the Board sync workflow (`BOARD_TOKEN`) moves Status; agents never run
  `scripts/board` in cloud sessions or Actions.
- **Unattended runs** use `claude-code-action` (`.github/workflows/claude.yml`) with the
  default token; the `agent-ready` routing is described in
  [`_todo/WORKFLOW.md`](../../_todo/WORKFLOW.md#run-options).
- **Chains.** Order between cards is `blocked by` on the issues; `agent-queued` opts a
  card into running unattended once those close (`.github/workflows/chain.yml`), which
  then swaps it for `agent-ready`, the run trigger. Apply `agent-queued`, not `agent-ready`,
  by hand; `agent-ready` skips the blocker wait, the `eligible=no` stop and the run cap.
  The cap counts one slot per item with a run in flight; an item that is paused or already
  has an open PR holds none. Free slots go to the highest board priority first.
