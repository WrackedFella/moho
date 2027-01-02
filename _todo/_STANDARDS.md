# Planning Standards

How work items are organized and written. Applies to every project line.

## 1 Structure

```
_todo/
  README.md                     <- index: lines and features
  _STANDARDS.md                 <- this file
  ROADMAP.md                    <- stub: the roadmaps live in wiki/roadmap.md and wiki/{engine,flagstone,searchlight}/roadmap.md
  adr/NNNN-<slug>.md            <- architecture decision records (index: adr/README.md)
  engine/ENG-F<n>-<slug>/       <- engine crates (anything that ships in moho-engine)
  flagstone/SG-F<n>-<slug>/     <- strategy/base-builder game
  searchlight/FPS-F<n>-<slug>/  <- FPS prototype
    _feature.md                 <- draft only, until the feature issue is filed
    <LINE>-F<n>-<NN>-<slug>.md  <- draft card, until its issue is filed
    <reference files>           <- kept, e.g. ENG-F13's audit.md
```

The GitHub issue is the record of a feature or work item. A file in `_todo/` holds an
item only while it is an unapproved draft; filing the issue deletes the file.

A work item belongs to the line whose crates it changes. Cross-line work goes
in `engine/`.

## 2 IDs

`<LINE>-F<n>` is a feature, `<LINE>-F<n>-<NN>` a card: `SG-F1-04`,
`ENG-F3-01`, `FPS-F1`. IDs are unique across the repo and never reused; use
them verbatim in issue titles and branch names, never in code comments. `<LINE>-S<n>`
is a sprint (`FPS-S1`), used only for its playtest issue.

## 3 Item state: the board and the issue

The [project board](https://github.com/users/WrackedFella/projects/1) and the issue are
the only record of item state. Nothing in the repository mirrors them.

- **Board:** Status, Priority, Gate class and Agent-eligible. The Board sync workflow
  moves Status forward on PR and issue events (In progress when `agent-ready` is applied
  to a work item or a draft PR opens, In review on a ready PR, Done on merge or close),
  and to Ready once the body has a `Tech spec` heading and the header names the gate.
  Gate class, Agent-eligible and Priority come from the card: an issue body may start
  with `<!-- board: gate=domain; eligible=yes; priority=P2 -->`, which the Board sync
  workflow applies when the issue is opened or its body edited
  (Agent-eligible stays the approver's decision, recorded in the card). A move or split card that adds no behaviour carries `kind=refactor` in the header
  (`<!-- board: gate=glue; eligible=yes; kind=refactor -->`); only a human adds it, at card review,
  never the Tech Lead, refine or the implementing run. Such a card's PR changes no test's meaning
  (devflow orchestrate's *Refactor items*). Parent and
  milestone label are set at filing over REST. A cloud thread does not touch the board
  itself, and an item in the wrong state is a workflow bug to report. Local sessions may
  still use devflow's `scripts/board`.
- **Issue:** the spec (body), labels, and the history of decisions (comments).
- **Draft files** carry a header for the thread that will file them: `**Status:** Draft`,
  the intended `**Gate class:**` (`domain`, `glue` or `unset`) and `**Labels:**`
  (`line:engine` | `line:strategy` | `line:fps`, plus `feature` on features,
  `engine-request`). The header is not part of the issue body.

The README index and the roadmap carry no status. Reasons an item is paused or blocked go
in an issue comment (or a draft's `**Note:**` line), not in `Status`.

## 4 Features first

Planning produces a feature before any cards. A feature is the unit of
planning and the gate for progress; cards are how it gets built.

1. Draft `_feature.md`: the end state, the outcome, its exit criteria, and deferred
   scope.
2. The user approves scope and exit criteria; the feature then gets its parent issue
   (see Issues and branches) and the draft file is deleted. A feature with no `feature`
   issue is a proposal.
3. Only then decompose into cards. A card exists only under an approved
   feature, and only for work inside that feature's scope. Work that falls
   outside it is a new feature proposal, not a stray card.
4. The feature is Done on the board (and its issue closed) when its exit criteria are verified, not merely when
   its cards are done. Missing coverage becomes a new card.

A feature written without exit criteria or scope gets them the next time it is planned,
not in a sweep.

## 5 Milestones

Each line's roadmap ([engine](../wiki/engine/roadmap.md), [flagstone](../wiki/flagstone/roadmap.md), [searchlight](../wiki/searchlight/roadmap.md)) orders work as milestones; [`wiki/roadmap.md`](../wiki/roadmap.md) coordinates them. Each has
an **Intent** line and a **Gate** list; a milestone closes when every gate item
holds.

Numbering follows `devflow:engineering-standards` (Document numbering). Every milestone carries its line prefix
(`ENG-M2`, `STRAT-M1`, `FPS-M1`) so the series never collide.

Only the next open milestone is carded. Later milestones hold intent and gate
only (their features may exist as drafts, without cards) and are detailed
when the previous gate closes.

## 6 Feature template

```markdown
# <LINE>-F<n> — <observable outcome>

**Status:** Draft          <!-- draft header; see Item state -->
**Labels:** feature, line:engine

## End state                  <!-- where this is heading; link the vision doc/GDD -->
Two or three sentences: what the finished system does, and for whom.

## Summary
One paragraph: what the player/caller can do when this ships, and why it matters now.
**Moves toward the end state by:** what this unlocks next.

## Exit criteria
- Observable, verifiable conditions that close the feature (Gherkin welcome
  for the headline behaviors). These are the gate.

## Scope
- In: ...
- Out: ...   <!-- what a reader might assume is included but isn't -->

## Direction-setting decisions  <!-- forks expensive to reverse; open ones the design must not preclude -->
| Question | Decision | Why / cost of the alternative |
|---|---|---|

## Deferred                   <!-- ideas cut from this increment; nothing is lost -->
| Idea | Why it waits | Revisit when |
|---|---|---|

## Items
| Item |
|---|

## Notes                      <!-- cross-item constraints only -->
```

## 7 Card readiness

A card's readiness is its board Status. What each state needs in the issue body:

| Board Status | Required sections |
|---|---|
| Backlog | Summary, Deliverables |
| Needs spec | Summary, Deliverables; acceptance criteria or tech spec pending |
| Ready | + Acceptance criteria, Tech spec; issue filed with Gate class set |

Ready plus Agent-eligible Yes is what makes an item available to the orchestrator.
Paused or blocked items stay at their Status; say why in an issue comment.

The `agent-ready` label is a run trigger, not a status. A human applies it to the issue
of an item that is Ready and Agent-eligible Yes, and that starts a remote run
([Run options](WORKFLOW.md#run-options)). Nothing reads it as readiness, and nothing
removes it. The issue type picks the run: on a work item the orchestrator implements it,
and on a `feature` issue the refine skill splits it into work items.

### 7.1 Card size

Points size a card by what it costs the pipeline and the user, not by hours: agents make
writing the code cheap, so what is left is how much the change touches, how likely the
first build is wrong, and how often it stops for a person or another lane. The Business
Analyst drafts the score, the Tech Lead corrects it once the Footprint is known, and card
review confirms it. The issue body carries it as the first line under Summary:
`**Size:** 3 (S2 U0 T1: play-check)`.

| Factor | 0 | 1 | 2 | 3 |
|---|---|---|---|---|
| Scope (S) | Tuning or data, no new rule | A fix or glue in one system | One bounded rule or one presentation path | A rule plus its presentation, two or more systems, or a new seam, rig or body path |
| Uncertainty (U) | The spec closes every question; refactor cards (behaviour guard) | One feel value to tune in a playtest | Unproven art, rig or feel; a respec is likely | — (a feel spike, not a card) |

Human touches (T): add 1 for each manual play-check, each engine request that must merge
first, each Blender or asset session or new asset pin, each lane notice the card owes (a
new or changed seam, a breaking change), and a diff expected over ~400 changed lines. Card review is not counted; every card has it.

| S + U + T | 0 | 1 | 2–3 | 4–5 | 6–7 | 8 or more |
|---|---|---|---|---|---|---|
| Points | 1 | 2 | 3 | 5 | 8 | split |

- **Lines anchor the scale.** Changed lines, tests included: a 1 is under ~50, a 2 under
  ~150, a 3 under ~300, a 5 up to ~400. A Footprint that points past ~400 lines is split
  before filing. An 8 is the exception: its Notes say why it can't split, and its PR goes
  to the user for sign-off.
- **Targets.** Cards average 3 to 5 points; none is over 8. A sprint holds about 15 to 20
  points ([Sprints and playtests](../wiki/process/agentic-workflow.md#sprints-and-playtests)).
- **An open question is not a touch.** A card with one is not Ready: questions are settled
  while planning, and a run that raises one stops for the user.
- **Split** in this order: asset work into its own card that lands first; the engine
  request first, with the game card blocked by it; the rule apart from its presentation
  (the rule card runs unattended, the presentation card carries the play-check); along
  the acceptance criteria; an uncertainty of 2 into a feel spike. Re-score each half.
- **Points are for sizing, splitting and forecasting the user's load,** not a velocity
  target, and never compared across lanes. A reopened card or a follow-up fix earns no
  new points.
- **The score is not changed after the build.** When a card needed touches its score
  missed, say so in an issue comment; the sprint review reads them.
- **Cards filed before this rule** carry no Size line and are not re-scored; they finish
  under the rules they were filed with.

## 8 Card template

```markdown
# <observable outcome, not the component touched>

**Feature:** SG-F1
**Status:** Draft          <!-- draft header; see Item state -->
**Gate class:** unset      <!-- domain | glue, set by the Tech Lead -->
**Labels:** line:strategy

## Summary
**Size:** 3 (S2 U0 T1: play-check)   <!-- Card size; stays in the issue body -->
1-3 sentences: what this does and why.

## Deliverables
- Checkable outcomes, not tasks.

## Acceptance criteria        <!-- Business Analyst -->
## Tech spec                  <!-- Tech Lead -->
## Verification               <!-- manual steps, only if observable in-game -->
## Notes                      <!-- only for a gotcha that would be re-litigated -->
```

### 8.1 Acceptance criteria (Business Analyst)

Behavior only, from the player's or caller's point of view. Use Gherkin when
the item has observable behavior; a checklist otherwise (refactors, upgrades).

```gherkin
Scenario: Mining without a tool is refused
  Given the player has no tool equipped
  When the player mines a stone block
  Then the block remains
  And the inventory is unchanged
```

One behavior per scenario; outcomes must be observable or assertable. Use
`Scenario Outline` + `Examples` for tables of cases. Rendering and feel can't
be asserted, so those go under Verification instead.

### 8.2 Tech spec (Tech Lead)

- Crates/modules and public interfaces touched; anything out of scope.
- `### Changes`: each existing function, variant, field or type the card reshapes,
  removes, changes or keeps, or `none`. `### ADRs`: one line per Decision rule of each
  ADR that applies, or `none`. devflow's `spec-check` checks both before the card is
  filed; its header gives the format.
- `### Footprint`: the files and modules the implementation edits, one path in backticks
  per line, tests included. Where the test map splits into groups whose footprints do not overlap, mark
  them as parts (`A`, `B`, ...) and tag each test-map entry with its part; the
  orchestrator implements parts in parallel. Overlap in one file means one part. Cards
  of one feature are sliced along files and modules so their footprints are disjoint;
  cards that must share a file are ordered by dependency. New tests go in a new test
  file, not appended to a shared test module, so cards running in parallel don't
  collide there. Declare it in the module it tests (`sim/ladder.rs` declares
  `sim/ladder/speed_tests.rs`), not in the folder's `mod.rs`.
- Test map: each scenario → the test that proves it
  (`crate::module::tests::scenario_expected_result`), and its gate class:
  **domain** (the paths `CLAUDE.md` lists under Domain-logic paths: tests reviewed
  before implementation, by you under `required` or by `devflow:test-critic` under `agent`) or **glue**
  (adapters/wiring: tests and code together).
- ADR link if the item makes or relies on an architectural decision.

## 9 Writing rules

Terse; a card is not a design doc. Cut narration, draft history, and
file:line citations (they rot; name types and modules instead). A card over
~100 lines is two cards. A feature stays a gate, not a design doc: summary,
exit criteria, scope and an item table.

Name features and cards after the behavior delivered ("Hotbar displays mined
resources"), not the component touched. A feature is a vertical slice:
something observable when finished.

## 10 Issues and branches

- Issue title: `[<ID>] <title>`. The issue is the record: once it is filed, the spec
  lives only in its body and nothing in `_todo/` copies it.
- The body is the full spec and stands alone: every section of the card or feature,
  minus the draft header lines (`**Feature:**`, `**Status:**`, `**Gate class:**`,
  `**Labels:**`) and template comments. Refer to
  other items as `#N` (with ID and a few words) and to the parent through the
  sub-issue link, never by `_todo/` path. An item with no issue yet (a proposed
  feature) is named by ID and a few words until it is filed. Link ADRs and wiki
  pages by URL on `dev`.
- **When scope changes, edit the issue body directly.** Before Ready the edit needs no
  comment; from Ready on, also comment saying what changed and why.
- **Deviations and decisions go in an issue comment:** what an implementation did
  differently from the spec, a question settled mid-run, why an item is blocked. The
  PR links the comment when it carries one.
- An approved feature gets a parent issue labeled `feature` (issue types are not
  available on a user-owned repo); each card's issue is a sub-issue of it, so feature
  progress is visible on GitHub.
- Labels: `line:engine` | `line:strategy` | `line:fps`; `feature` on feature issues;
  the line labels name the game line, not the crate, so the Flagstone and Searchlight
  renames (ENG-F27) did not change them and must not;
  `engine-request` on engine requests; `agent-ready` to start a remote run: on a work item it starts the orchestrator, on a
  `feature` issue it starts refinement into work items. Templates: *Feature*, *Work item*, *Engine
  request*.
- Every issue goes on the board; Status, Priority, Gate class and Agent-eligible are set there.
- Branch from `dev`: `<type>/<ID>-<slug>` (e.g. `feat/SG-F1-04-pickup-feedback`);
  PR back into `dev`. `main` receives promotions from `dev` only.

## 11 Drafts

- A card or feature starts as a draft file in `_todo/`. Drafts are not on the board.
- **Where the draft lives while it is reviewed.** In a local terminal the user reads the
  file in the working tree. A cloud thread's files exist only on its branch, so the
  planning thread commits drafts to `plan/<ID>-<slug>` (branched from the item's base
  branch) and pushes after each draft, because unpushed work is lost if the sandbox
  does not resume. The user reviews in the thread, or on a draft PR when the draft is
  long or needs inline comments, and answers there.
- **On approval,** the same thread files the issue (`[ID] title`, full spec, labels from
  the draft header, sub-issue of its feature's issue) and deletes the draft file. A
  draft that never reached the base branch leaves with its `plan/` branch or PR; one
  that did is deleted there by the filing thread. Cloud threads file with `gh` and the
  repo token. Without card review (see `CLAUDE.md`), the Tech Lead files as soon as the
  card is ready.
- **Remote refinement skips the draft file.** A `feature` issue labeled `agent-ready`
  starts `/devflow:refine`, which publishes the cards it writes straight to issues, as
  sub-issues of the feature, and writes nothing to the repository. The unlabeled issue
  is the draft. While `Card review` is required, you read each card and apply
  `agent-ready` to it, and that label is the approval and the start of its run. Once
  `Card review` is `not required` (or `domain`, for a card that counts as glue: gate class `glue`, no Footprint path under a `Domain-logic paths` glob), refine applies the label itself and the workflow
  dispatches the runs. An open question reaches you as a comment on the feature.
- Reference files that are not items (such as `engine/ENG-F13-dependency-audit/audit.md`)
  stay. A feature directory is deleted once it holds neither drafts nor reference files.
  Links to items point at their issues, never at `_todo/` files.

## 12 Definition of Done (shared; don't repeat per card)

- `just check` passes.
- Agent-written tests survive mutation testing on the changed domain code (`just mutants`;
  glue is covered by the nightly mutation slice).
- `/devflow:comment-audit` run on the diff.
- `/devflow:wiki` run on the diff: the PR lists the pages updated or says none were
  needed.
- Verification steps performed for anything observable. A card whose feel or look only
  a person can judge is merged on its gate and review, and done when its sprint's
  playtest accepts it (an engine card's, in each game's playtest that uses it); a failed step becomes a new card, not a reopened one.
- Board Status moved by the workflow. Deviations from the spec are in an issue comment,
  and scope changes are in the issue body; the PR edits no `_todo/` item file.
