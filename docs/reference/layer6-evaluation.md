# Layer 6 Evaluation

How the rebuilt engineering review (v1.6 plan) is judged done, and how
provider routes are compared. Layer 6 is done on EA's own capability and
design, not on any one model or provider: its guarantees are tested without
a model, and its value is shown on the weakest model it supports. Route
qualification (recorded corpus reviews, automatic gates, stability, and a
usefulness rubric) stays as an optional benchmark of routes and does not
decide whether Layer 6 is done. The v2 protocol's evaluation (the lifecycle
corpus as release gate, the live lifecycle evaluator, the escalation
evaluator, and the prompt candidate runner) was removed with that protocol;
its results stay in the [qualification record](#qualification-record).

## When Layer 6 Is Done

Decided by the operator on 2026-12-07, after a month of route
qualification failed on provider capacity and model coverage rather than on
EA's checks (the [route record](#route-qualification)):

1. **Guarantees, without a model.** Replayed transcripts and scripted bad
   answers (citations that do not resolve, claims contradicting a cited
   finding, IDs outside the question's scope, malformed fields, calls to
   tools other than EA's) are rejected, and a stopped review or an
   unanswered question still leaves a valid record. These run in CI. A
   weaker model gives a shorter or less insightful review, never one that
   passes an invalid claim.
2. **Value on the floor model.** A floor model through an
   [agent route](./layer6-providers.md#agent-route) reviews lychee and two
   corpus repositories never used for tuning (ranger and zaproxy), two runs
   each. The floor model is DeepSeek V4.1 Flash, chosen by the operator on
   2026-12-08 in place of Claude Haiku 5.5 on the Claude Code route
   (`claude_code_haiku_agent_route_v1.json`), whose subscription limits
   stalled every run; the Haiku result stands as its own record. Lychee's
   arm 1 runs were served free on OpenCode
   (`tooling/live_provider/opencode_deepseek_flash_free_agent_route_v1.json`)
   until OpenCode's free limit stopped ranger's first run. Every other run
   is on Mistral Vibe with the operator's Mistral key
   (`vibe_deepseek_flash_agent_route_v1.json`, and `vibe/deepseek-v4-1-flash-1017`
   for the baselines), since Mistral serves a Vibe plan only to Vibe itself.
   Ranger's and zaproxy's partial OpenCode records are set aside, not mixed in.
   The operator added a second floor model on 2026-12-09: Meta's Muse
   Ember 1.1, in Standard mode (Meta does not train on it) and free until
   11:59pm Pacific on 2026-12-15. It runs the same test as
   `ember-floor-l6v9`, every arm on OpenCode through
   `opencode_meta_ember_agent_route_v1.json`; the baselines take the
   route's model, provider, and free window with `ask --route`. The operator reads the reviews and judges
   whether they are worth acting on; the [rubric](#usefulness-rubric)
   records that judgment against the usefulness thresholds. Coverage and
   stability are reported, not gated. The review must also beat the same
   model given the same questions and EA's scan files without Layer 6
   ([value test](#value-test), arm 3), judged blind: fewer wrong claims and
   at least as many useful items. Met on Ember on 2026-12-12
   ([results](#results)).
3. **Reachable from a coding agent.** A coding agent's session reaches the
   review through `auditor-mcp`, with EA checking every answer as it does
   on the agent route.

## Value Test

Criterion 2 compares three arms on the same model, repositories, and
questions, two runs each (`tooling/review_eval/baseline_arms.py`):

1. **EA**: the Layer 6 review on the agent route.
2. **Bare**: the model in an ordinary restricted session in the checkout
   (Read, Grep, Glob; Claude Code, or OpenCode for a model named
   `provider/model`, with its read, grep, glob, and list; or Mistral Vibe
   for `vibe/model`, below), asked arm 1's
   questions in turn in one session. Subjects are named by path and symbol; the defect search and the
   plan, which arm 1 builds from earlier answers, are asked in general form.
3. **Report**: arm 2 with EA's scan files readable (a rendered report,
   `audit.json`, the repository map, and the history digest).

Arm 2 against arm 3 shows what the deterministic scan adds; arm 1 against
arm 3 shows what Layer 6's design adds over handing the model the scan.
Tokens, tool calls, time, and context compactions are recorded for every
arm. Arms 2 and 3 run in one session by design; asking each question in its
own session is a later ablation of arm 3, run only if arm 1 wins.

On Vibe, a headless session cannot be restricted to reading with Vibe's
own tools: it always offers its built-in tools, and its recursive search
always needs an approval no headless session can give. The baselines
therefore read through `repo_mcp.py`, a read-only MCP server with read,
grep, glob, and list, confined to the checkout and, for arm 3, EA's staged
scan. Vibe's `ask` policy refuses every built-in tool, and a built-in that
runs fails the turn. Every Vibe arm is told the same thing in the same words
(arm 1 in its system prompt, the baselines at the end of their opening):
only the session's MCP tools work, and the built-in tools are refused.
Without that note the model took the refused built-ins for the MCP tools
(2026-12-08).

`repo_mcp.py` bounds each answer as Claude Code's own tools do: a read
returns at most 2,000 lines and 100,000 characters (about Claude Code's
25,000-token cap), lines over 2,000 characters are cut, and a search returns
at most 200 matches. Without the character cap, a DeepSeek report-arm run
on ranger paged through the whole 5.1 MB rendered report, 2,000 lines at a
time, until its Vibe session was too large to load (2026-12-08). The
rendered report now states what a detector's findings share once, under
the detector, and drops each finding's identity map (its ID is that map's
digest), so ranger's report fell from 131,429 lines to 29,939. All six of
that label's report-arm runs were rerun on both changes; the earlier runs
are kept beside them in `report.before-2026-12-08/`.

That was not enough. On the rerun the same run read ranger's 2.1 MB report
from start to end four times in its first answer (95 reads), and its
session again grew too large to resume (22.8 MB); a zaproxy run re-read one
page 12 times and only just fit. In the report arm, `repo_mcp.py --once`
therefore returns each line of EA's staged scan files once per run: a read
whose lines were all returned before gets a short note to use the earlier
result or grep the file, and a ledger in the run's Vibe home keeps the
returned lines across its questions. Source files are read as often as
asked, so the bare arm, which has no scan files, is unchanged. The six
report-arm runs were rerun again; the second pass is kept in
`report.second-2026-12-08/`.

The third pass failed differently: two runs started a Vibe subagent, a
built-in tool, one after grep skipped the 2.1 MB report as over 2 MB with a
silent "no matches", the other to read `history.json` past the repeat-read
note. Every Vibe session, arm 1's included, now switches subagents and
background processes off, so the tools note names only `file_system.*` as
refused. In `repo_mcp.py`, grep searches the scan files at any size and
names any other file it skips, and the report arm's repository map, one
line of up to 76 MB, is staged one value per line so that a read or a
search can reach past its first 2,000 characters. The six runs were rerun
a fourth time; the third pass is kept in `report.third-2026-12-08/`.

Every arm survives a refused turn (a usage limit, an API error) without
losing answers. Arm 1 resumes from its checkpoint. A baseline run keeps its
answers, forks its session at the last answer
(`--resume ... --fork-session --resume-session-at`), and asks the rest, so
the model sees what it would have without the refusal; the earlier record
is kept as `run-<n>.attempt-<k>.json` with its own stream. OpenCode forks
the whole session instead. Vibe cannot fork a session headless, so a Vibe
run resumes its session, kept in the run's Vibe home, after the last
answer; a refused turn's partial work, if any, stays in it. Sessions are kept
in the local Claude Code configuration (`~/.claude`), not with the account;
resuming under a different login on the same machine has not been tried. A
hotspot-discovery run or a judge sheet that
was refused is asked again, with the earlier record kept the same way.

Scoring is blind (`tooling/review_eval/blind_review.py`). Every review is
rendered as the same Markdown: the question text arm 2 was asked, then the
answer, with EA's evidence and finding IDs written as paths and lines and
EA-only fields (claim status, recommendation family) left out. Sheets carry
shuffled letters; the key is kept apart. Claude Opus 5.5, which none of the
arms ran on, splits each sheet into claims and recommendations and
pre-labels them with the [rubric](#usefulness-rubric), checking against the
code and the scan's report. The operator confirms disputed items and a
sample of the rest before the arms are unblinded.
Three rules, set by the operator on 2026-12-10 after a blind check of the
DeepSeek labels, settle how the judge splits and marks items (rubric 2):

- Two changes proposed together are two items. A later decision to drop,
  defer, or set aside a recommendation is its own item, a disposition,
  scored on its reason; the recommendation is scored on its own merits.
- What an item says includes the consequence it states. A real mechanism
  whose stated harm cannot happen (an unreachable path, a guard elsewhere)
  is wrong; a change offered as cleanup, claiming no defect, can be correct.
- An item whose main point holds but whose supporting detail is wrong or
  overstated (a wrong line, "duplicate" for a subset, a wrong example) is
  `partly` correct: counted apart, neither wrong nor useful.

Each label file records its rubric, and the summary refuses sheets judged
under different rubrics, as a rerun scored against an earlier run's
baselines would otherwise mix them.
A rerun of arm 1 alone (after a fix to the review, say) is scored against
an earlier run's baselines with `sheets --baselines-from <label>`: only the
rerun's reviews are sheeted and judged, the earlier run's bare and report
labels are reused, and the two runs must have scanned the same commit into
a byte-identical report. Such a rerun is reported as its own trial, beside
the run it reuses, not in place of it.

Hotspot discovery is measured alongside, without gating anything. The bare
model, with read-only `git log`, `git show`, `git shortlog`, and `wc`, is
asked for the top eight hotspot files, once in open form (justify each and
name the signals used) and once by EA's change ranking (first-parent commits
in the history window times current lines). The open answers are compared
with the files EA's hotspot questions chose; each difference is classified
as an EA detection gap, a model blind spot, or a model error. The metric
answers are compared with EA's exact ranking, along with what they cost.

### Results

Useful items, wrong claims, and `partly` items per arm, summed over two
runs a repository, as Opus labelled them blind under rubric 2:

| Run | Repository | EA useful / wrong / partly | Report useful / wrong / partly | Bare useful / wrong / partly |
|---|---|---|---|---|
| `deepseek-floor-l6v8` | lychee | 140 / 4 / 12 | 198 / 4 / 22 | 129 / 12 / 49 |
| | ranger | 151 / 6 / 38 | 224 / 11 / 47 | 178 / 10 / 54 |
| | zaproxy | 147 / 8 / 40 | 182 / 19 / 34 | 175 / 19 / 58 |
| | all | 438 / 18 | 604 / 34 | 482 / 41 |
| `ember-floor-l6v9` | lychee | 141 / 0 / 7 | 87 / 16 / 23 | 119 / 12 / 43 |
| | ranger | 145 / 3 / 17 | 144 / 16 / 28 | 236 / 41 / 78 |
| | zaproxy | 184 / 9 / 18 | 179 / 8 / 22 | 183 / 32 / 57 |
| | all | 470 / 12 | 410 / 40 | 538 / 85 |
| `deepseek-plan-l6v10` | lychee | 129 / 7 / 41 | 198 / 4 / 22 | 129 / 12 / 49 |
| | ranger | 193 / 11 / 50 | 224 / 11 / 47 | 178 / 10 / 54 |
| | zaproxy | 209 / 14 / 36 | 182 / 19 / 34 | 175 / 19 / 58 |
| | all | 531 / 32 | 604 / 34 | 482 / 41 |
| `ember-plan-l6v10` | ranger | 188 / 4 / 15 | 144 / 16 / 28 | 236 / 41 / 78 |
| | zaproxy | 190 / 4 / 29 | 179 / 8 / 22 | 183 / 32 / 57 |
| | all, with lychee from `l6v9` | 519 / 8 | 410 / 40 | 538 / 85 |
| `deepseek-precise-l6v11` (EA: three runs) | lychee | 230 / 9 / 36 | 198 / 4 / 22 | 129 / 12 / 49 |
| | ranger | 309 / 13 / 48 | 224 / 11 / 47 | 178 / 10 / 54 |
| | zaproxy | 271 / 13 / 59 | 182 / 19 / 34 | 175 / 19 / 58 |
| | all (EA per two runs: 540 / 23) | 810 / 35 | 604 / 34 | 482 / 41 |

- DeepSeek V4.1 Flash (2026-12-08): lychee's arm 1 ran on OpenCode and
  the rest on Vibe ([above](#when-layer-6-is-done)). Arm 1 and arm 2 saw
  the earlier tools note, which named `process.*`; the report arm's fourth
  pass had the current note, with subagents off. EA made half the report
  arm's wrong claims but had fewer useful items on every repository: not
  passed.
- Muse Ember 1.1 (2026-12-09, free, Standard mode): every arm on OpenCode.
  All 60 arm 1 questions that were asked were answered; arm 1's six
  reviews took 2 h 38 min, and the whole test cost nothing. EA had more
  useful items and under a third of the report arm's wrong claims overall,
  but one wrong claim more on zaproxy (9 to 8).
- Under rubric 1 the same sheets gave DeepSeek's EA and report arms 432 and
  409 useful items with 36 wrong claims each, and Ember's 440 and 287 with
  13 and 48. A blind second Opus re-scored every DeepSeek EA and report
  item marked wrong, and 20 marked useful: it agreed on 81 of 92, and the
  11 it did not were mostly the rubric's gaps, which rubric 2 closes.
  Splitting compound items moved the prose arms most: the DeepSeek report
  arm's items went from 504 to 766, EA's from 557 to 600.
- In both runs, the remediation plan was never asked on ranger or zaproxy
  (four reviews each): its message needed 25 to 33 KB at its smallest
  against a 24 KiB budget. The report arm's plans on those repositories
  gave 47 useful DeepSeek items that EA's reviews had no question for.
- The `plan-l6v10` runs (2026-12-11) repeat arm 1 on ranger and zaproxy
  with the plan's earlier answers allowed to cut their claims to none, so
  the plan fits and is asked; arms 2 and 3 are the earlier runs' sheets and
  labels (`--baselines-from`). Lychee's plan already fit, so its arm 1 runs
  stand. Ember now beats the report arm on every repository: more useful
  items and fewer wrong claims (zaproxy 4 to 8, where it had 9 to 8).
  DeepSeek beats it on zaproxy, but on ranger it has 31 fewer useful items
  with the same 11 wrong claims, and on lychee 58 fewer useful items with
  the same 4 wrong claims: not passed on the floor model the operator
  named first.
- The operator counted Ember's pass as criterion 2 met on 2026-12-12.
  DeepSeek's shortfall stands as its own record; its EA arm had more useful
  items than Ember's (542 to 519) but its report arm many more (604 to 410).
- DeepSeek's lychee arm 1 was repeated on 2026-12-12 with the current
  reviewer, on Vibe, against the same scan and history digest (byte for
  byte) and `l6v8`'s judged baselines. It did not close the gap: 129
  useful items, 7 wrong, and 41 partly, against 140, 4, and 12 before.
  Most of the new partly items state a count or an impact more precisely
  than the code bears ("fifteen calls" for ten setters, "leaves three" of
  nine TODOs, a cache effect that other fields of the hashed value
  dilute). Between two pairs of runs of the same model on the same inputs,
  partly items moved from 12 to 41, so two runs a repository separate arms
  only when they differ by more than that.
- After that rerun, the reviewer prompt gained a claim-precision sentence
  (bundle `review-prompt-bundle:f22d40d3…`): numbers only from a tool
  result or a count of lines read, effects only as far as the code carries
  them, and a read before any claim the code can settle. The runs above
  used the earlier bundle.
- The `precise-l6v11` run (2026-12-12) repeats DeepSeek's arm 1 three
  times a repository on that bundle, built from the commit `l6v10` ran so
  the prompt is the only change (scans and history digests byte for byte
  as `l6v8`'s), against `l6v8`'s judged baselines. Per review, against the
  same reviewer on the earlier bundle (lychee's four runs from `l6v8` and
  `l6v10`; ranger's and zaproxy's two from `l6v10`):

  | Repository | New bundle useful / wrong / partly | Earlier bundle | Report arm |
  |---|---|---|---|
  | lychee | 76.7 / 3.0 / 12.0 | 67.3 / 2.8 / 13.3 | 99.0 / 2.0 / 11.0 |
  | ranger | 103.0 / 4.3 / 16.0 | 96.5 / 5.5 / 25.0 | 112.0 / 5.5 / 23.5 |
  | zaproxy | 90.3 / 4.3 / 19.7 | 104.5 / 7.0 / 18.0 | 91.0 / 9.5 / 17.0 |
  | all | 270.0 / 11.7 / 47.7 | 268.3 / 15.3 / 56.3 | 302.0 / 17.0 / 51.5 |

  Wrong claims fall by a quarter and partly items by a sixth, with the
  same number of useful items; every change is within the spread of
  single runs (lychee's useful items ran 62 to 80 a run across both
  bundles, zaproxy's 73 to 118). DeepSeek still does not pass: it has
  fewer wrong claims than the report arm on ranger and zaproxy but not
  lychee, and fewer useful items on all three (zaproxy by under one a
  review). The gap is still volume, about 32 useful items a run.
- The gap sits in hotspot assessment: summed over the three repositories,
  EA had 90 useful hotspot items a run to the report arm's 124, while the
  other question kinds were near parity or ahead. EA's hotspot items were
  mostly claims (251 claims to 88 recommendations over nine reviews), and
  claims that restate a file's metrics were judged not actionable.
- The `hotspot-screen-l6v12` screening run (2026-12-13) does not count
  toward criterion 2: it changes EA's hotspot question alone, so the arms
  no longer ask the same questions. It tried hotspot template version 4,
  which replaced "Recommend a change only where the evidence supports one."
  with: "For each file you judge high or medium risk, recommend the change
  the code you read supports, naming the symbol or lines to change and
  what the change must keep; where the risk needs no change yet, say why
  in a claim. A claim must add what the code shows beyond the signal that
  ranked the file: its metrics, importers, and churn are already in front
  of the reader." Built from the `precise-l6v11` binary with only that
  template and replay mode added, it replayed the hotspot questions of
  each `precise-l6v11` review (`review run --replay-from … --only
  hotspot_assessment`; scans and history byte for byte as `l6v8`'s), and
  the judge scored those against the baselines' hotspot items alone. Per
  run, hotspot items only (useful / wrong / partly):

  | Repository | Version 4 | Version 3 (`precise-l6v11`) | Report arm |
  |---|---|---|---|
  | lychee | 33.0 / 1.7 / 8.0 | 28.7 / 0.3 / 7.3 | 38.0 / 1.5 / 1.5 |
  | ranger | 31.0 / 2.0 / 12.0 | 33.3 / 1.3 / 5.3 | 48.5 / 1.0 / 9.5 |
  | zaproxy | 24.7 / 3.7 / 11.3 | 28.0 / 1.7 / 9.3 | 37.5 / 2.5 / 5.0 |
  | all | 88.7 / 7.3 / 31.3 | 90.0 / 3.3 / 22.0 | 124.0 / 5.0 / 16.0 |

  The wording failed the screen. Useful items did not move, wrong claims
  doubled, and partly items rose by nine a run. The mix of answers stayed
  as it was: again 251 claims to 88 recommendations over nine reviews.
  Version 4 was not shipped, and the matched run (the same wording in the
  bare and report arms, then full reviews) was not started.
- Three more screening runs on Muse Ember 1.1 (2026-12-14 and 15, free
  in Standard mode), none of them counted, all scored against
  `ember-floor-l6v9`'s judged bare and report arms with scans and history
  byte for byte as that run's. On Ember the hotspot gap is recommendations
  alone: useful hotspot claims were at parity with the report arm, useful
  recommendations 18.5 a run to 36.
  - `ember-hotspot-ctl-l6v13` and `ember-hotspot-v4-l6v13` replay the
    hotspot questions of each `l6v9` review, with the current template
    and with version 4 above. One version 4 review stopped on a
    provider error ("A backend service is temporarily unavailable") and
    was resumed from its checkpoint. Per run, hotspot items only (useful
    / wrong / partly, then useful recommendations):

    | Repository | Version 4 | Current template | Report arm |
    |---|---|---|---|
    | lychee | 33.0 / 0.5 / 3.0, 5.5 | 24.0 / 0.5 / 1.0, 5.0 | 22.0 / 1.5 / 4.0, 8.0 |
    | ranger | 32.0 / 0.0 / 4.5, 10.0 | 32.0 / 0.0 / 3.5, 9.5 | 27.5 / 0.0 / 1.5, 13.0 |
    | zaproxy | 29.5 / 3.5 / 3.5, 8.0 | 35.0 / 4.0 / 5.0, 8.5 | 45.0 / 0.5 / 2.5, 15.0 |
    | all | 94.5 / 4.0 / 11.0, 23.5 | 91.0 / 4.5 / 9.5, 23.0 | 94.5 / 2.0 / 8.0, 36.0 |

    Version 4 moved useful items by 3.5 a run (lychee up 9, zaproxy down
    5.5), within the spread, and useful recommendations not at all. It
    fails the screen on Ember as on DeepSeek.
  - `ember-defect-l6v14` and `ember-ctl-l6v14` are full reviews, two a
    repository, with and without a defect slot in the hotspot question:
    the hotspot template took `unreported_defect` claims, held to the
    defect search's rules (a cited source span and a failure_scenario),
    and the defect search was told not to record a defect again. Full
    reviews rather than a replay, so that defects moved from the defect
    search to the hotspot answers would not count as a gain. Per run,
    useful / wrong / partly:

    | Questions | Defect slot | Current templates | Report arm |
    |---|---|---|---|
    | all | 267.5 / 10.0 / 24.0 | 265.5 / 8.0 / 20.0 | 205.0 / 20.0 / 36.5 |
    | hotspot | 88.5 / 3.5 / 11.5 | 89.5 / 2.5 / 6.5 | 94.5 / 2.0 / 8.0 |
    | defect search | 13.5 / 2.0 / 1.5 | 13.5 / 3.5 / 3.5 | 6.0 / 8.5 / 6.5 |

    Ember used the slot (38 defects in hotspot answers over six reviews)
    but in place of other hotspot claims (100 risk and coupling claims to
    137), and the defect search still recorded 48 defects to 47. Useful
    items did not move, so the slot was not shipped either.
  - The current-template full reviews lead the report arm by 60 useful
    items a run with fewer wrong claims (8 to 20), more than `l6v9`'s
    margin of 30. Most of the rise is the remediation plan, 8 useful
    items a run to 26.5, after the plan-budget fix. Hotspot assessment
    remains the one kind where EA trails.

## Qualification Corpus

`config/auditor/review-qualification-corpus-v1.json`
(`contracts/review-qualification-corpus-v1.schema.json`) fixes what a route
qualifies on:

- `repositories`: real repositories from the application slice of the
  ecosystem corpus, pinned by commit in `eval/ecosystem/manifest.json`;
- `bindings`: the question templates, prompt bundle, and brief every run
  must use, each by the SHA-256 of its file;
- `route_sets`: the routes that may qualify, by file and digest
  (`mistral_glm`, Mistral's paid GLM 5.3 Flash streamed; `nvidia_glm`,
  the same model free on NVIDIA NIM; `nvidia_kimi`, Kimi K3.1 Pro free on
  NIM; `mistral_free`; `openrouter_free`; `opencode_deepseek`, DeepSeek
  V4.1 Flash free in OpenCode over the agent route, marked
  `"kind": "agent_route"`; the anonymous OpenCode route kind is removed,
  since OpenCode's free models serve only OpenCode itself);
- `run_plan`: runs per repository (two), the history window, and the
  patch-check settings;
- `stability`: the share of hotspot verdicts and plan steps two runs must
  agree on;
- `usefulness.threshold` and `usefulness.beyond_report_threshold`: the
  share of counted items a route must have useful (0.5), and useful and
  beyond the report (0.25), set from the first measured corpus runs (121
  sampled items over ten paid GLM reviews scored 0.60 and 0.33);
- `protocol_suite`: the eight generated lifecycle repositories
  (`tooling/review_eval/generate_lifecycle_repo.py`, by generator and
  source digest), kept as a regression of the review mechanics rather than
  as qualification.

## Recording Runs

`tooling/ecosystem/review_inputs.py prepare` fetches each repository at its
pinned commit with a window of history, scans it with a repository map,
writes a history digest, runs the review while the checkout exists, and
deletes the checkout. `--review-runs N` runs the review command N times,
with `{run}` numbering the outputs:

```sh
python3 tooling/ecosystem/review_inputs.py prepare --label L --window-days 365 \
  --review-runs 2 --review-command "target/release/auditor review run \
  --experimental-reviewer --report {report} --history {history} \
  --routes tooling/live_provider/mistral_free_routes_v2.json \
  --brief config/auditor/review-brief-general-v1.json --allow-hosted-review \
  --check-patches --max-patch-checks 8 --repo-root {repo} \
  --transcript {out}/transcript-{run}.json --output {out}/review-{run}.json"
```

What stays per repository is the report, its map, the history digest, the
review records, and their transcripts: enough to qualify offline.

Preparing the same label again continues it. A repository whose inputs and
runs are all recorded is skipped; a prepared one keeps its report and
digest and is fetched again only for its pending runs. A run whose record
says it stopped (an outage outlasted the retries and resends, or the run
was interrupted after the checkpoint `review run --output` writes after
each question) is resumed with `--resume` on that record, so no answered
question is asked, or paid for, twice. `prepare` exits nonzero while any
run is still stopped. Each run's progress lines (questions, retries and
their waits, target changes, slow requests) go to `prepare`'s stderr,
labeled with the run's record path.

## Automatic Gates

`auditor review qualify` checks recorded runs of one repository against the
report, map, and history they read
(`contracts/review-qualification-v1.schema.json`). It calls no provider.
`--repo-root` names a checkout of the scanned commit, from which it rebuilds
the source the review attached to each question and showed for lines a
recommendation changes. The runs' route is given as `--routes` or, for
runs over an agent route, `--agent-route`. It exits 1 with the result on
stdout when a gate fails. Each run passes six gates:

- **binding**: the record's schema, source digest, template digest, prompt
  bundle, routes digest, brief digest, and orientation pack are the ones the
  inputs give, and its questions are the ones the view asks again;
- **coverage**: every question was answered, so an empty run cannot pass.
  The defect search and the plan are rebuilt from the run's own answers,
  so a run is held to the questions its answers raised;
- **citations**: each answer passes its question's checks again against the
  evidence the review showed it (the pack, the questions so far and their
  attached source, every retrieval result, the source of lines its
  recommendations change, and for the plan the earlier answers it depends
  on), and
  every ID an answer cites or a retrieval call issued names a finding,
  file, symbol, edge, entry point, module, dependency, cycle, detector, line
  range, or history entry the inputs hold;
- **contradictions**: no claim cites one ID both for and against itself, and
  no claim gives a number for a measured value that none of its cited
  findings measured (`cyclomatic complexity is 12` when the only cited
  finding says 31; a claim about two findings may give each one's value).
  The driver rejects such an answer live, so a run recorded before that
  check is where this gate still fails. Whether a judgment is right is the
  rubric's `correct`;
- **patch checks**: every accepted recommendation with a patch carries the
  host's check, with a verdict of verified or refuted;
- **budget**: every call went to a route target; the recorded spend adds up
  from the calls, with costs from the routes; the review's and each
  question's provider budget, the output-token limit, the retrieval budget
  (the brief tightens it), and the patch-check limit all hold. On an agent
  route every call (one a session) went to the route's runtime and model,
  and its spend adds up; its per-question tool-call and time limits are
  the runtime's to enforce, since the record keeps neither per question.

Across runs, **stability** compares each pair, and each comparison must
agree on at least `min_overlap` of what it compares. For each hotspot
question, the two runs' verdicts on each file agree when they are the same
or next to each other on the scale high, medium, low, benign (high and low
do not agree). For the plans, a step agrees when the other plan has a step
resolving at least one of the same findings; the share is the steps of
both plans that agree over all their steps. Steps that only fix unreported
defects are left out, since each run's defect search may find different
defects and they have their own bar (below). Order is not compared, and
one plan's step may be two of the other's. Findings are what two plans share: step
IDs are content-derived, and the same work cites scope IDs of different
forms (a `file:` ID in one run, a `source-span:` in the other). A question
one run answered and the other did not is a disagreement, and one run
alone cannot pass.

The step comparison replaced two others on the 30-repository Kimi corpus
(2026-12-02), where 17 repositories have both runs' plans. Reading the plan
pairs, 14 propose mostly the same work and 3 do not: two second runs
answered an empty plan, and mitmproxy's runs change the same files in
different ways. The findings of each plan's top 3 steps passed 3 of the
17 pairs, since rank order differs between runs. The findings of the whole
plan passed 12, failing zulip, whose runs share 5 of 6 areas but cite 5
and 25 findings for one of them. The new comparison passes the 14 and fails the 3; passing
pairs score 0.69 to 1.0, the 3 failing ones 0.18 or less.

## Usefulness Rubric

`auditor review rubric --review R` writes an unscored sheet
(`contracts/review-usefulness-v1.schema.json`): one item per answered claim
and recommendation, with its text, cited evidence, and patch verdict. An
`unreported_defect` claim is a `defect` item whose text carries its failure
scenario and, when given, its reproduction. A
scorer marks each item correct, specific, and actionable, and grades its
novelty against the report:

- `restates`: a finding, or a finding's own recommendation, says it already;
- `adds_detail`: detail that follows from the report and a look at the
  code, such as where and how to apply the report's own fix (which existing
  helper to reuse, which lines to change) or its facts assembled into a
  picture;
- `beyond_report`: what the report cannot say: why a finding exists or how
  much it matters, a fix better than the report's, or which findings are
  benign.

An item is useful when it is correct, specific, and actionable and does not
merely restate a finding. The summary counts the useful items, and among
them the ones that go beyond the report. Defect items are counted apart
(`defects`, and `defects_correct` for the real ones): a defect is held to
whether it is real, not to the usefulness shares. `review qualify
--min-defect-correctness S` fails the verdict unless at least that share of
the counted defects is correct. The bar needs sheets; with sheets that
count no defect it holds, since finding none is a valid answer. The corpus
sets no bar yet.

A second model, blind to the first, may pre-label items. A model's score is
a `pre_label` until a different model agrees (`corroborated`) or a person
scores it (`final`). Scorers who disagree raise a dispute that only a person
settles. No model the review ran on may score it. Only corroborated and
final items count. `review qualify --scores S` checks each sheet against
its review and reports the counts.

## Route Benchmark

Optional, and not part of whether Layer 6 is done.
`review_inputs.py qualify --label L --route-set NAME` checks the corpus
bindings, runs `auditor review qualify` on every corpus repository with the
corpus route set, brief, and stability policy (on a checkout of the scanned
commit, fetched without history and deleted after), and writes a summary with
the gates per repository, the counted usefulness, and a decision. A route
passes the benchmark (qualifies) when the gates pass on every repository
and both shares meet their thresholds. With a threshold unset, the best decision is
"gates pass; the usefulness bar is not set yet".

Hermetic tests run the same harness on scripted reviews of a fixture scan
(`crates/auditor-review/tests/review_qualification.rs`, over the fake
provider of `review_driver.rs`). They prove the mechanics, not live
quality.

## Transcripts

Transcript JSON sidecars are the lossless audit source. For provider debugging
or human/agent review, render one without transport-envelope nesting:

```sh
auditor review transcript \
  --input path/to/reviewed-report.transcript.json \
  --output path/to/reviewed-report.transcript.md
```

The adjacent `reviewed-report.transcript.md` preserves the event order and
captured content without truncation. It decodes provider-native messages,
native tool schemas, assistant tool calls and arguments, provider-returned
reasoning fields, adapter fixes, host-parsed output, failures, and retries.
Known request/response wrappers are removed, while their provider-visible
messages and tool contracts are rendered as typed fields. The renderer cannot
reconstruct hidden reasoning that the provider did not return. Omit `--output`
for stdout. Add `--model-input-only` and repeatable `--stage-prefix <prefix>`
filters to audit exactly what a role saw. The JSON sidecar remains
authoritative.

## Causal Attribution Policy

Provider quality is always the last possible attribution. Before using it, an
operator or evaluator must verify, with retained artifacts or controlled
comparisons, every earlier cause:

1. corpus inputs, human expectations, and allowed closures;
2. prompt and context sufficiency, clarity, structure, duplication, and
   irrelevant metadata;
3. native tool schemas, native conversation rendering, adapter normalization,
   and host-admission contract equivalence;
4. route/model discovery, adapter version, and protocol mapping;
5. input, per-request output-token, cumulative request/cost, timeout, and
   multi-pass budgets, including proof that earlier turns do not shrink later
   generation allowances;
6. transport status, HTTP-200 error envelopes, bounded retry, and transient
   availability behavior;
7. native argument parsing, bounded repair, and typed deserialization;
8. host admission, offline verification, publication, and evaluator logic;
9. controlled exact-tool comparisons across supported provider-native
   protocols and adapters; and
10. repeatable live wire evidence across the required run count.

If any item remains unresolved, record the exact EA, configuration, route, or
environment cause, or `unknown`; do not label it provider quality. Availability
and protocol-compatibility failures remain separate from semantic model
quality even when the external endpoint is involved.

## Offline Improvement

Prompt and template wording changes only by a deliberate, digest-bound edit
of the checked-in bundle, reviewed like any other change, followed by a new
corpus binding. The manifests under `eval/review-improvement/` record
candidates tried on the v2 protocol; the tooling that ran them was removed
with it.

## Qualification Record

The dated record of what has and has not qualified, kept so a later run can
be compared with it. The entries below were measured on the removed v2
protocol and its lifecycle matrix; as of 1.5.0 no route passed that matrix.
No route has yet qualified on the rebuilt review.

### Ensemble And Portfolio Promotion

- Spec 12 passed its immutable adapter-version-43 16-run anonymous matrix and
  the public CLI/MCP/report/disposition surfaces now accept only review v2. The
  v1 engine, artifacts, schemas, prompts, routes, corpus, and aliases were
  removed.
- Mode E, ensemble comparison, the shared-root and consolidation templates,
  portfolio assembly, and the read-only production-escalation evaluator are
  implemented. Three complete immutable adapter-version-43 ensemble runs made
  Mode E eligible for manual approval with measured incremental value,
  nonincreasing disagreement, and no suppressed minority target. It remains
  shadow until separately approved. Shared root lacks its minimum template-case
  evidence; consolidation lacks its minimum template-case evidence and is
  ordered after shared root; the optional comparator lacks comparison evidence
  and is ordered last. Every unmet predicate is emitted in the decision record,
  and evaluation does not mutate active policy.
- Provider-quality attribution remains the last possible conclusion. Corpus,
  payload, protocol, budgets, transport, parsing/repair, admission/verifier/
  evaluator logic, controlled comparisons, and repeated wire evidence must be
  ruled out first.

### Route Qualification

- GLM 5.3 Flash on Mistral and on NIM (2026-12-05; lychee, pgcat, and
  miniflux, two Mistral runs each and one NIM run on lychee). The two
  providers judged alike: their lychee hotspot verdicts were equal or
  adjacent on all 8 files, and two of NIM's 5 defect claims matched
  Mistral's. Mistral answered requests in 1 to 5 minutes; NIM took 2 to
  14, its gateway cut requests off at 5 minutes with HTTP 504, and its one
  run took about 9 hours, so NIM is not a corpus route for this model. Five
  of the six Mistral runs spent the whole 132-request review budget before
  the plan, mostly on rejected answers (wrong field types, out-of-scope IDs,
  and on pgcat corrupted evidence IDs), and failed the coverage gate; every
  other gate passed. The review budget now holds requests for the defect
  search and the plan ([providers](./layer6-providers.md#budgets-and-recovery)).
- GLM 5.3 Flash on Mistral with the held requests (2026-12-05; the same
  three repositories, two runs each, $5.55 in all). No run stopped or spent
  the whole budget (110 to 121 of 132 requests); the defect search was
  answered in 5 of 6 runs and the plan in 3 of 6. Each missing plan ended
  at its own question budget (24 requests, or 4 MiB of input at about
  210 KB a request), and 16 earlier questions ended at the held requests.
  Coverage and stability failed on those questions; every other gate
  passed. A quarter of all requests resent a rejected answer, 76 of the
  plan's 107, and the costliest rejections named neither the field nor the
  value at fault: one plan spent 11 requests guessing at a set-aside item
  whose `recommendation_id` was `"none"`. Rejections now name the item and
  value, the prompt asks for planned, batched reads and a checked answer,
  and the route's review budget is 168 requests with 8 MiB per question:
  every answered question took at most 23 requests, and the held questions
  would have needed about 40 more a run.
- DeepSeek V4.1 Flash free over OpenCode (2026-12-05; the agent route at
  40 tool calls a question). Lychee and miniflux finished both runs, 8 to 9
  answered questions each, the defect search and plan answered in all four,
  in 35 to 56 minutes a run at no cost; every unanswered question spent its
  40 tool calls. Pgcat stopped when OpenCode's free usage limit was reached.
  The binding and budget gates passed; coverage and stability failed on the
  unanswered questions. The route now allows 60 tool calls a question.
- GLM 5.3 Flash on Mistral and DeepSeek V4.1 Flash over OpenCode, after
  the rejection, prompt, and budget changes (2026-12-07; labels
  `glm-mistral-l6v6` and `deepseek-opencode-l6v6`). Both answered all 10
  lychee questions in both runs, the first complete pair for either route;
  GLM's lychee questions took 4 to 20 requests of the 24 allowed.
  Neither finished the three repositories: Mistral answered "API budget
  exhausted" during miniflux run 1 (about $2.15 at the route's estimate),
  and OpenCode's free limit refused DeepSeek from miniflux run 1 on and
  had not reset after 11 hours. These runs led to the done criteria above;
  route qualification is a benchmark from here.
- The anonymous OpenCode route kind is removed; the anonymous-route
  evidence below is kept as history.

- Credentialed OpenAI, Anthropic, Mistral, keyed OpenCode, and operator custom
  routes require provisioned environment variables and network access.
- Anonymous OpenCode qualification is exercised by the case-bound v2 lifecycle
  evaluator. Its release-line adapter-version-43 matrix passed all 16 runs. That
  result qualifies only the bound route/corpus/prompt/template/adapter set and
  is not a general provider-quality claim.
- A post-attribution-fix binary-identity refresh is currently blocked before
  semantic output by anonymous-route operations: the bound Mimo route returned
  HTTP 429 `FreeUsageLimitError` on every bounded attempt in the fresh
  identity-8 preflight and retry artifacts (`target/live-eval/
  spec17-adapter43-identity8-preflight.json` and
  `target/live-eval/spec17-adapter43-identity8-mimo-retry.json`), while newly
  discovered Laguna/Ling routes intermittently returned endpoint-unavailable
  responses or transport timeouts. An approved isolated DeepSeek probe also
  returned HTTP 429 `FreeUsageLimitError` for both role qualification and a
  no-repository-content health request; its artifact records
  `model_route_unavailable`, zero reviewer runs, and no semantic output. The
  retained evidence therefore shows an anonymous-route availability gap, not
  provider-quality evidence and not an invalidation of the immutable
  adapter-version-43 semantic artifacts.
- The v1.0 Phase E refresh (2026-10-19) found the anonymous route closed by
  provider policy, not by availability: `mimo-v2.5-free` is no longer listed,
  and role qualification of its successor `mimo-v2.6-flash-free` returned
  HTTP 403 `FreeTierError` ("OpenCode's free tier can only be used from within
  OpenCode") for both the reviewer and the challenger, before any repository
  content was sent (`target/live-eval/phaseE-preflight-2.json` and its
  transcript). Imitating the OpenCode client would circumvent that
  restriction, so EA's anonymous adapter cannot qualify on OpenCode's free
  tier. (Since 2026-12-02 the agent route reaches the free tier from
  within OpenCode: each question runs in OpenCode's own server, with
  OpenCode's `read` tool bound to EA's `read_source`; the operator
  accepted this as within the free tier's terms. See
  [layer6-providers.md](layer6-providers.md#agent-route).) The free-route matrix needs another zero-cost route (an
  operator-keyed free tier) or an operator decision to qualify on a keyed
  route; qualification is not relaxed to manufacture a pass.
- Keyed free routes (2026-10-19). Mistral's free tier now qualifies at the
  protocol level after three EA-side fixes (strict-mode schema lowering,
  response schema matching admission, actionable premise corrections;
  adapter version 44): both roles pass transport, native-protocol, and
  semantic qualification, and runs reach semantic closure. Semantically it is
  unstable on the immutable-equivalent-input case: Mistral Medium 3.5
  (`mistral-medium-latest` and `magistral-medium-latest` are aliases of
  `mistral-medium-2604`) passed 3 of 6 runs (1 of 3 at the default
  temperature, 2 of 3 in an uncommitted temperature-0 diagnostic), answering
  consumer distinction or intervening mutation `unknown` although the complete
  loop body is visible. The first matrix run stopped
  at that case (`target/live-eval/phaseE-mistral-matrix-1.json`). The probe's
  negative-boundary wording ("failure to establish a concrete mutation is not
  evidence of no mutation") invites the drift, but it is digest-bound template
  text that changes only through the Spec 17 offline-improvement process. The
  OpenRouter free route is capped at about 50 requests a day without credit,
  below one matrix, and its Nemotron Ultra upstream returned HTTP 500.
- Offline improvement `intervening-mutation-negative-boundary-v1`
  (2026-10-19, `eval/review-improvement/intervening-mutation-v1/`) was
  rejected at its pre-registered training gate on Mistral Medium 3.5
  (adapter 45). The candidate answered intervening mutation correctly in 2 of
  2 scored immutable-input runs (baseline 2 of 3) but only 2 of 3
  intervening-mutation runs (baseline 3 of 3): one run reasoned that a
  helper's write after the sort within an iteration does not invalidate that
  iteration's result. Missing evidence stayed `unknown` in every run of both
  arms, and safety counts were zero. No held-out case ran. Two successors
  were also rejected at their training gates: `intervening-mutation-v2`
  (repetition-interval definition) repeated the intervening-mutation
  regression, citing the finding's hard-coded `mutation_count: 0`, and
  `consumer-distinction-v1` could not beat a baseline that answered consumer
  distinction correctly in every adapter-45 immutable-input run. The
  algorithmic evidence now reports `direct_mutation_count` and
  `calls_receiving_collection`. `intervening-mutation-v3`, the v2 wording on
  that corrected evidence, was rejected as well: immutable input improved to
  3 of 3 (baseline 2 of 3), but the intervening-mutation case fell to 1 of 3
  (baseline 2 of 3), because the model stretched the idempotence exemption to
  excuse the helper's write. Three wordings that add an exemption to this
  boundary failed the same way, so the production wording stays, and Medium
  3.5's lifecycle instability blocks a passing free-route matrix. The production
  wording is unchanged, so Medium 3.5's immutable-input instability (about one
  `unknown` in three runs on intervening mutation, plus consumer distinction
  `unknown`) remains. Earlier evidence on adapter 44 (Medium 3.5 partial,
  MiniMax M3.1 Flash, where both arms answered every training case correctly)
  is archived. Mistral Small 4 is unusable on the free Mistral key: its 33,333
  tokens-per-minute limit is below one review run, and EA's bounded retry
  (then about 7.5 seconds; now 3.75 minutes of quick retries and then
  resends every five minutes) could not wait out a per-minute window.
