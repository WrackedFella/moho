### domain: 1 runs

Median tokens per run and model (never summed across models or kinds):

| Model | Input | Output | Cache read | Cache write |
|---|--:|--:|--:|--:|
| claude-haiku-5-5 | 3 | 30 | 300 | 0 |
| claude-sonnet-5-5 | 40 | 410 | 9k | 600 |

Steps: runs that called the step, and of those the runs where it edited no file.

A cache miss is a call after the first of its step that wrote over 20k tokens to the cache; records from before the meter show `-`.

| Step | Runs | Left nothing | Median calls | Median context peak | Runs with a cache miss |
|---|--:|--:|--:|--:|--:|
| devflow:builder (tests) | 1 | 0 | 1 | 2k | 0 |
| orchestrator | 1 | - | 3 | 4k | 0 |
| skill devflow:wiki | 1 | 1 | 1 | 303 | 0 |

Mutation: 1 of 1 runs read a result; survivors in 1.

Outcome by issue (its last run): 1 issues, 1 with a PR, 0 without.
First review approved 0 of 1; median review rounds 2; merged 1, closed unmerged 0, open 0.

### glue: 1 runs

Median tokens per run and model (never summed across models or kinds):

| Model | Input | Output | Cache read | Cache write |
|---|--:|--:|--:|--:|
| claude-sonnet-5-5 | 75 | 180 | 53k | 86k |

Steps: runs that called the step, and of those the runs where it edited no file.

A cache miss is a call after the first of its step that wrote over 20k tokens to the cache; records from before the meter show `-`.

| Step | Runs | Left nothing | Median calls | Median context peak | Runs with a cache miss |
|---|--:|--:|--:|--:|--:|
| devflow:builder (tests) | 1 | 1 | 3 | 55k | 1 |
| orchestrator | 1 | - | 2 | 3k | 0 |

Mutation: 0 of 1 runs read a result; survivors in 0.

Outcome by issue (its last run): 1 issues, 0 with a PR, 1 without.
First review approved 0 of 0; median review rounds -; merged 0, closed unmerged 0, open 0.

