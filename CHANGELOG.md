# Changelog

## 1.6.0 - Severity Policy v2, Duplicate Detectors, And The Rebuilt Review

Two detectors join the catalog, now 126: `near_duplicate_detection` finds
copies that differ by short edits, and `equivalent_duplicate_detection`
finds functions with the same effects whatever the order of their
statements or the names of their locals. Both run in the `full` profile.
Severity policy v2 keeps high for likely defects and security exposures;
on lychee, ranger, and zaproxy high findings go from 349 to 40, and for
this release the report marks each changed finding with
`previous_severity`. The gating profile narrows to 52 detectors:
`hardcoded_credential`, `package_coupling_metrics`, and
`stale_link_reference` move to `full`, and fourteen gating detectors run
only in `full` in the languages where they held false positives. A shared
type hierarchy, repository-local type facts, and dotted-call resolution
remove false positives across many detectors. Stable surfaces are
otherwise unchanged. The detector contract changed, so a 1.5.0 baseline
needs `auditor baseline rekey` before `gate` accepts it, and `gate` now
says so. Experimental: complexity grouping (`--group-complexity`), and the
rebuilt AI review (`review run --experimental-reviewer`, `review
check-patch`, `review history`, `review qualify`), which replaces the v2
review commands.

### Added

- `review run --replay-from <review.json> --only <kind>` (experimental,
  repeatable `--only`) asks the hotspot, shared root cause, or architecture
  questions of a finished review again, and no others, on the same subjects
  with a full run's budget shares, so a prompt or template change is
  measured on the questions it is meant to move in a fraction of a review.
  Only templates and prompts may differ from the replayed review; the
  record names it (`replay`), a stopped replay resumes, and `review
  qualify` refuses a replay. `review_inputs.py` commands take `{id}`, and a
  blind summary of a replay counts the baselines' items on its questions
  alone.
- Complexity grouping (experimental, opt-in): `scan --group-complexity` (also
  `gate` and `review check-patch`), or `[grouping] complexity = true` in
  `auditor.toml`, reports one `complex_function` finding per function for its
  complexity metrics (cognitive complexity, branches, NPath, nesting depth,
  Halstead volume, locals, statements, returns). The grouped finding keeps its
  member findings whole (`members`), and the report records
  `finding_grouping: "complexity_v1"`. Ungrouped reports are unchanged. On the
  value-test corpus, ranger goes from 4,948 findings to 3,372 and zaproxy from
  1,550 to 1,221. Baselines made without grouping keep working when it is
  turned on, `baseline rekey` turns them into grouped baselines, and
  `report group` / `report ungroup` rewrite a saved report either way without
  rescanning (losslessly: ungrouping restores the original bytes).

- An OpenCode agent route may name its own OpenAI-compatible provider
  (`provider`: ID, HTTPS base URL, key variable, token limits), its key
  passed from EA's environment to the server's alone.
  `opencode_meta_ember_agent_route_v1.json` runs Meta's Muse Ember 1.1 on
  `META_MODEL_API_KEY`. A route's `free_until` stops any question from
  starting once its model is no longer free, and a model ID ending
  `-contributor` (Meta's train-on-your-content variants) is refused on any
  route.
- `baseline_arms.py ask --route` takes the baselines' model from arm 1's
  OpenCode agent route, with the provider it names (its key passed only to
  OpenCode's environment) and its free window, past which no turn starts.
- Mistral Vibe as an agent-route runtime (`"runtime": "vibe"`), on the
  operator's Mistral key in `MISTRAL_API_KEY`: each question runs
  `vibe --prompt-file` headless with a Vibe home whose whole config EA
  writes, EA's tools always allowed, and the `ask` policy refusing Vibe's
  built-in tools, which it always offers. A built-in that runs, or an MCP
  server that does not connect, stops the review. The value test's
  baselines run on Vibe for a model named `vibe/model`
  (`tooling/review_eval/vibe_session.py`), reading through a read-only MCP
  server (`repo_mcp.py`). Criterion 2's remaining DeepSeek runs move to
  Vibe after OpenCode's free limit stopped them; lychee's arm 1 stays on
  OpenCode.
- The value test's bare and report arms run on OpenCode for a model named
  `provider/model` (`tooling/review_eval/opencode_session.py`): one
  session per run in the checkout, OpenCode's read, grep, glob, and list
  only, every other permission denied, no project or user config, and the
  report arm may read EA's staged scan. Criterion 2's floor model is now
  DeepSeek V4.1 Flash on OpenCode, by the operator's choice; the Haiku 5.5
  result stands as its own record.
- Shared repository facts, owned by the structure index. A type hierarchy
  resolves each type's first written base once, across files: a type of the
  same file, then through the import that binds the name or its qualifier
  (`mp.Process`, `models.Base`), to a repository type or to an external
  one by canonical name (`multiprocessing.Process`), then, in Java, Kotlin,
  and C#, the only type of that name in the package directory or the
  repository. Entry points record each program `main`, CLI command (click,
  typer, Django management commands, urfave/cli), HTTP route handler
  (Flask/FastAPI, Django `urls.py`, Express-style routers, NestJS, Next.js
  route modules, Spring, JAX-RS, ASP.NET attributes and minimal APIs, Go
  muxes and routers, Ktor, actix, Rocket, axum), signal handler, and the
  `run` of a `multiprocessing.Process` subclass.
- Repository map v2: call edges come from the call graph instead of a
  repository-unique callee name; `inherits` edges, a type's
  `external_base`, and an `entry_points` list are new; `ambiguous_calls` is
  replaced by `unresolved_calls`, and each file records its line count.
  Version 1 maps are no longer read.
- The rebuilt AI review's first parts: a repository orientation pack (languages, roles, modules by
  size, programs and HTTP routes, module dependencies and cycles, hotspots,
  findings by layer, detector, and symbol, and coverage gaps) rendered
  within 24 KiB, and five retrieval tools (`read_source`, `symbol_info`,
  `search_symbols`, `findings_in`, `module_overview`) with call and byte
  budgets (64 calls and 512 KiB a review, 8 KiB a result; one question may
  take a quarter of the calls, and the questions before the plan leave it
  one share; a reply's calls run until their results reach 16 KiB, and the
  rest are not run, so a reply asking for many reads does not grow every
  later request by all of them). Every row cites an evidence ID the host
  issues only for rows it shows.
- A patch checker for review recommendations (`review check-patch`,
  experimental). It applies a unified diff to a scratch copy of the files
  the scan reads, re-scans the copy (churn still reads the original's
  history), and records a verdict: verified when every cited finding is
  gone, none is added anywhere, and the brief's optional `test_command`
  still passes; refuted, with the step (apply, rescan, tests) that failed;
  or unchecked when the unpatched copy does not reproduce the cited
  findings or its tests already fail. A finding silenced by an inline
  `auditor-ignore` comment still counts as reported, and a patch that edits
  ignore rules or auditor configuration is refused. The test command runs
  with a cleared environment, a timeout that kills its process group, and
  no network where unprivileged `unshare` allows it; the record says which.
  A recommendation may carry its `patch`.
- A history digest (`review history`, experimental; schema
  `history-digest.schema.json`): per-file commits, recent commits, authors,
  growth, and co-change partners over a window (365 days by default) of
  `HEAD`'s first-parent line. A shallow clone's boundary commits are left
  out, and the digest says when the boundary cuts the window. Given a
  digest of the repository's `HEAD`, the orientation pack ranks the files
  changed most and the production files changed together without an import
  between them, and a sixth retrieval tool, `history`, answers for one
  file.
- `tooling/ecosystem/review_inputs.py prepare` fetches each corpus
  repository with only the window's history, scans it with a map, writes
  its history digest, optionally runs a review command, and deletes the
  checkout.
- Question templates for the rebuilt review
  (`config/auditor/review-question-templates-v1.json`, experimental). Each
  kind has checked-in wording, limits, claim slots, and recommendation
  families, and a trigger over the report, map, and history:
  `hotspot_assessment` takes the top production files of every hotspot
  ranking in turn; `shared_root_cause` asks once per symbol whose findings
  come from two or more detectors, most layers first;
  `architecture_review` asks about module cycles and structure findings,
  a detector at a time; `remediation_plan` is always asked, last, and may
  build on the other answers. An answer is typed claims and
  recommendations checked against the question: hotspot and architecture
  answers cite every subject, hotspots and plan steps are ranked, a root
  cause explains at least two findings with at most one shared fix, and
  every plan step resolves a finding. The hotspot and plan questions
  (template version 2, bundle version 2) also offer
  `lifecycle_reownership`, moving repeated work to a wider owner, with the
  v2 lifecycle case's limits in their wording (inputs unchanged between
  repetitions, no consumer needing a fresh result, nothing retained that
  should be released) and a rejected alternative required; the v2
  `lifecycle_mismatch` case is not ported as a question of its own. New
  claim slots `hotspot_risk`,
  `intended_structure`, and `structural_violation`, and recommendation
  family `structural_refactor`. Recommendation family
  `explicit_retention_avoidance`, which no question offers, is removed
  from `contextual-recommendation-v1`.
- The rebuilt review runs (`review run --experimental-reviewer`; record
  schema `engineering-review-v1.schema.json`). Each question is one
  conversation over the route's provider chain that opens with the
  orientation pack, the brief, and the question; the plan also sees the
  earlier answers' claims. The reviewer answers with one `answer_question`
  call whose claims and recommendations carry refs of its own; the host
  turns them into IDs and checks the answer, and a rejected answer goes
  back with its reasons, naming what to change by the reviewer's refs, and
  is held, so a revision (`revise`) sends only the claims and
  recommendations that change and the refs to `remove`; a question's last
  two requests offer only the answer tool. The conversation names hash IDs
  by short per-review aliases (`file:7`, `finding:12`), which the host
  expands before checking; the record (schema 3) keeps the alias table in
  `id_aliases`. Every question's requests share one Mistral prompt cache
  key, over the system instruction and the shared pack and brief, so later
  questions reuse the cached opening; a retrieval call repeated within a
  question is pointed at its earlier result instead of run again. A
  citation may narrow a read's `source-span` to lines inside it. An HTTP error whose body the
  provider rules do not recognize is classed by its status, so a refused
  route fails over instead of being corrected as a model reply; a spent
  account budget (HTTP 402, or a billing error body in either the wrapped
  or Mistral's top-level shape) is a non-retryable `billing` failure.
  With `--check-patches`, a `check_patch` tool runs
  the patch checker on a proposed diff, and every accepted recommendation
  with a patch is checked (at most 8 checks by default). A request that
  returned no model output is retried, a failing target gives way to the
  next, and a spent budget or failed route leaves questions unanswered
  with the reason; the command fails when it answered nothing. The record
  keeps every answer, call, retrieval, check, and what was spent.
- `findings_in` shows each finding's evidence values (counts, thresholds,
  matched patterns, clone locations) after its message, strings as code
  spans.
- The rebuilt review's qualification harness (experimental). `review
  qualify` checks recorded runs of one repository offline, against the
  report, map, and history they read: each run's binding to those inputs and
  to the routes and brief, that every question was answered, that every
  answer passes its checks again and cites only evidence the inputs hold,
  that no claim cites one ID both ways or gives a measured value that none
  of its cited findings measured, that every accepted patch carries the host's verdict, and that
  the spend adds up and stays within every budget; across runs, that the
  top hotspots and plan steps overlap (`--top`, `--min-overlap`). A failed
  gate exits 1 with the result (`review-qualification-v1.schema.json`).
  `review rubric` writes a usefulness sheet (`review-usefulness-v1`) that a
  person, or a second model a person checks on disputes, scores correct,
  specific, actionable, and by novelty against the report (restates a
  finding, adds detail that follows from it, or goes beyond what the
  report can say); `review qualify --scores` counts it.
  `config/auditor/review-qualification-corpus-v1.json` names the 30
  application repositories, the bound templates, prompts, brief, and route
  sets, two runs each, and usefulness thresholds (useful, and useful
  beyond the report) left unset until the first measured runs. `review_inputs.py prepare --review-runs N` records
  several runs, and `review_inputs.py qualify` qualifies a route set on the
  whole corpus.

- A provider's `stream` route option: a chat-completions provider (Mistral
  or OpenAI-compatible) answers as a server-sent event stream, which the
  adapter puts back together as the unstreamed completion, so a gateway
  that cuts off a request still waiting for its whole reply (NVIDIA NIM's
  504 at five minutes) sees it progress. The transcript records the
  assembled completion; the request body shows `"stream": true`.

- `near_duplicate_detection` (full profile, structural): two regions of
  one package that match token for token, allowing renamed identifiers and
  literals, except for a few short edits (an inserted, deleted, or changed
  statement of up to 24 tokens between matched runs), matching at least 75%
  of their tokens. Where it reports a region, the
  `source_duplicate_detection` finding for a copy inside it is dropped, so
  one finding states the whole near-copy.

- `equivalent_duplicate_detection` (full profile, structural): functions of
  one package whose effects (returned and thrown values, calls made for their
  effect, writes outside the function) are the same, with local reads replaced
  by the values that reach them, so reordered independent statements, renamed
  locals and parameters, and inlined temporaries do not hide the copy. It
  reports only functions neither token clone detector already covers.

- A defect search (`unreported_defects`), asked after the other questions
  and before the plan when an answer gives it something to read: the files
  the hotspot answers judged high or medium risk (high first, up to 6) and
  the symbols a root-cause answer found a shared cause in. Each defect is an
  `unreported_defect` claim citing a source span, with a
  `failure_scenario`, and a `reproduction` test when the brief names a test
  command; finding none is a valid answer. A plan step fixes defects by
  claim ID (`resolved_defect_ids`) and carries no patch, since a re-scan
  cannot verify a defect the scan never reported. The usefulness sheet
  scores defects as their own `defect` items, counted apart (`defects`,
  `defects_correct`), and `review qualify --min-defect-correctness` holds
  them to a share that must be real.
- `review qualify --agent-route` qualifies runs recorded over an agent
  route: the binding gate checks the agent route's digest, and the budget
  gate holds every call to the route's runtime and model. A corpus route
  set marked `"kind": "agent_route"` is qualified that way; the corpus adds
  `opencode_deepseek`, DeepSeek V4.1 Flash free in OpenCode.

### Changed

- Severity policy v2: high means a likely defect or security exposure,
  medium a cost you can point to, and low style, a budget just exceeded, or a
  finding whose weight depends on context. Changed:
  `todo_unimplemented_in_production` high to low;
  `exit_in_production`, `go_log_fatal`, and `network_call_without_timeout`
  high to medium; `function_local_import` medium to low; `large_file` medium
  to low below its strict threshold and high to medium above it; and
  `too_many_parameters`, `too_many_locals`, `too_many_returns`,
  `too_many_statements`, `excessive_nesting_depth`, and
  `class_structure_metrics` medium to low, staying medium at twice their
  budget or more. The contracts of `world_writable_file`,
  `request_no_cert_verify`, and `xml_xxe_vulnerable` now say high, which their
  findings already were. On lychee, ranger, and zaproxy the policy moves high
  findings from 349 to 40. For this release only (experimental), the report
  sets `severity_policy: "v2"` and each changed finding carries
  `previous_severity`; the human report shows `low (was high)`. The detector
  contract changes, so baselines need `baseline rekey`, and a refused baseline
  now says so. `guide.md` shows how to pin the old severities.

- The remediation plan's earlier answers may cut their claims to none to
  fit, where they kept one a question, and a list cut to none says so. On
  ranger and zaproxy the plan was never asked: every recommendation plus a
  claim a question came to 25 to 33 KB, over the 24 KiB budget. Every
  recorded DeepSeek and Ember review's plan message now fits.
- The value test's blind judge scores under rubric 2: two changes proposed
  together are two items; a later drop, deferral, or set-aside is its own
  item, scored on its reason, not charged to the recommendation it drops;
  an item's stated consequence is part of what it says, so a real
  mechanism with an unreachable harm is wrong; and a sound main point with
  a wrong detail is `partly` correct, counted apart. Label files record
  their rubric, and the summary refuses a mix.
- The human report groups findings under their detector and states once
  what a detector's findings share (title, category, severity, confidence,
  recommendation, provenance); each finding keeps its ID, location,
  message, evidence, and what differs. The identity map, whose digest is
  the finding ID, is left to the JSON report. Ranger's report fell from
  131,429 lines to 29,939.
- `repo_mcp.py` caps a read at 100,000 characters, about Claude Code's
  25,000-token cap; a bigger answer stops at a line and names the offset to
  read from.
- `repo_mcp.py --once DIR --ledger FILE` returns each line of a file under
  DIR once per run and answers a repeat read with a note; the Vibe report
  arm uses it for EA's staged scan, whose 2.1 MB report a floor model
  re-paged until its session was too large to resume.
- Vibe sessions (arm 1 and the baselines) switch subagents and background
  processes off, and the tools note names only `file_system.*` as refused.
- `repo_mcp.py`'s grep searches the `--once` files at any size and names any
  other file it skips as over 2 MB instead of answering "no matches"; the
  report arm stages the repository map one value per line.
- The defect search and the plan (question templates bundle 4: defect
  search v2, plan v4) now re-read the code behind an earlier claim or
  recommendation before building on it, and the plan drops one the code
  does not bear out instead of adopting it. In blind judging, one
  misread claim was carried into the defects and the plan, counting as
  two or three wrong items.
- A rejected answer names what to fix: a set-aside item with an ID that is
  not one gives its index and value, and a recommendation's benefit or
  verification step gives its index and the empty field or the unknown
  evidence it cites (each was "invalid", with no field or value). On GLM
  5.3 Flash a quarter of all requests resent a rejected answer, and one
  plan spent 11 requests on a set-aside `recommendation_id` of `"none"`.
- The reviewer prompt asks for planned reads (every search in one reply,
  every hit worth reading in the next, no line read twice) and for an
  answer checked for IDs and placeholders before it is sent.
- The reviewer prompt asks for claims no stronger than the code read: a
  number only when a tool result gives it or the reviewer counted it, an
  effect only as far as the code carries it (with what else must hold), and
  a read before any claim the code can settle (whether a branch runs, what
  a callee does, whether a test pins the case). DeepSeek's partly-correct
  items on lychee were mostly overstated counts and impacts.
- A question that ends at the held requests says they are held for the
  closing questions after it, which is also true of the defect search.
- The Mistral GLM route gives the review 168 requests (was 132) and each
  question 8 MiB of input (was 4 MiB), from the recorded runs: every
  answered question took at most 23 requests, a plan request carries about
  210 KB, and the questions held back would have needed about 40 more
  requests a run. The OpenCode DeepSeek agent route allows 60 tool calls a
  question (was 40); every question it left unanswered had spent its 40.
- Layer 6 is judged done on EA's own guarantees, tested without a model,
  on review value shown on Claude Haiku 5.5 as the floor model, and on
  reach from a coding agent over MCP. Route qualification stays as an
  optional benchmark of routes. A Claude Code agent route for Haiku 5.5 is
  checked in (`tooling/live_provider/claude_code_haiku_agent_route_v1.json`).
  Its value is compared blind with the same model asked the same questions
  in a plain Claude Code session, with and without EA's scan files
  (`tooling/review_eval/baseline_arms.py`, `blind_review.py`); the review
  must beat the session given the scan files.
- The value test's baseline sessions resume after a refused turn: a run
  keeps its answers and forks its session at the last one, and every
  earlier record is kept beside it. A refused hotspot-discovery run is now
  asked again instead of passing as finished.
- A rerun of the review alone can be scored against an earlier run's
  baselines (`blind_review.py sheets --baselines-from`): only the rerun's
  reviews are sheeted and judged, and both runs must have scanned the same
  commit into the same report.
- A review's provider budget holds one question budget of requests for
  each of the defect search and the plan until they are asked (24 each on
  the live routes, within the same 132), so earlier questions cannot spend
  them; a question that reaches the held requests ends unanswered and the
  review goes on. Routes must give the review more requests than two
  question budgets. On GLM 5.3 Flash, five of six Mistral runs had spent
  all 132 requests, mostly on rejected answers, before the plan.
- A review's retrieval budget is 1.25 MiB and 256 calls (was 512 KiB and
  64), and each question may read an equal part of the bytes left. Before,
  only the remediation plan kept a share: on Kimi K3.1 Pro the first three
  questions of pgcat, zaproxy and lychee spent the rest, and the next four
  read no source. Calls are no longer shared out, since one reply may batch
  several reads and bytes are what a question spends: a question may make
  at most 48, a guard against a runaway question, and a reply's calls run
  until their results reach 64 KiB (was 16 KiB). A resumed review counts
  only its answered calls, as the run that made them did.
- Hotspot questions ask about 3 files each (up to 3 questions, was one
  question of 8) and give every file a verdict (high, medium, or low risk,
  or benign) in place of a ranking. Two runs' verdicts on a file agree when
  they are the same or adjacent, and stability compares the verdicts
  instead of the top 3 subjects; the stability policy's `top` and
  `review qualify --top` are gone, and the overlap result is renamed
  `agreement`. Stability compares only plan steps that resolve findings.
- The remediation plan places every earlier recommendation exactly once:
  a step adopts it by ID (`adopted_recommendation_ids`; the step takes its
  content, joined where it adopts several, and may add to or override it)
  or the answer sets it aside as deferred or dropped with a reason. Steps
  may also be new and are all ranked. The plan now comes with the source
  of the findings the earlier recommendations resolve, up to 16 KiB, and a
  patch an adopted step keeps is checked from the cache.
- The engineering review record is schema version 4 (`verdicts`,
  `set_aside`, and the `unreported_defects` kind).
- The repository map's edge for a Go import, or a Java wildcard import,
  reaches each file of the package that declares a name the importer uses
  through it, not the package's first file, which took the whole package's
  fan-in (miniflux's `internal/model/api_key.go` showed 129 importers; 4
  files use it). The review counts a module's imports by import statement.
  Detectors still resolve the import to the package, so findings are
  unchanged.
- A Python relative import climbs one package for each dot after the first
  (`from ..logger import logger` in `pkg/utils/disk.py` is `pkg/logger.py`),
  and a package import resolves to its `__init__.py`; both were unresolved,
  so apprise's map showed one import from `apprise/utils` back into
  `apprise` where there are 22, and 1139 of its imports resolve that did
  not.
- The reviewer is told that each claim and recommendation must add what the
  findings do not say, from code it read; to leave out recommendations that
  repeat a finding and claims about its own answer; and to read the code
  before building on a finding, which may not hold or may not be worth
  acting on, or proposing a shape the code may already have. A spot check of
  50 corpus items found 6 that repeated a finding, 7 that described the
  review itself, and 6 wrong on facts.
- A usefulness sheet's recommendation lists the IDs it is scoped to as well
  as the findings it resolves, so one acting on a module cycle or a co-change
  pair no longer shows no evidence.
- A review request that fails on a rate limit or an outage waits 15, 30, 60
  and 120 seconds before its four retries instead of 7.5 seconds in all, and
  on the route's last target it is then resent every five minutes, six
  times, so the review waits out an outage of about half an hour, or an
  hour when every request hangs to its timeout, instead of stopping. A
  gateway timeout (HTTP 408 or 504) is retried twice, after 15 and 30
  seconds, since a request too slow once is likely too slow again; so is a
  response still arriving at the request's timeout, which was counted as a
  broken connection. A
  request that produced no model output counts against the cost budget
  only, so an outage no longer uses up a question's requests, and a rate
  limit with no usage, which the provider turned away unbilled, counts
  against neither, so a provider out of capacity no longer uses up a
  question's or the review's estimated cost.
- `review run --resume RECORD` continues a review that stopped: the
  questions answered before the stop are kept with the calls, spend,
  retrieval, aliases, and patch checks, the rest are asked again, the
  transcript continues the stopped run's, and the record counts the resume
  (`resumed`). With `--output`, the record and transcript are written after
  each question, so an interrupted run resumes too. The inputs and
  configuration must match the stopped run's.
- `review run --experimental-reviewer` logs its progress to stderr: each
  question's start and end, each retry with the failure and the wait, each
  target change, each request that took a minute or more, and the questions
  a stopped review did not ask. A run waiting out an outage was silent until
  its next checkpoint.
- `review_inputs.py prepare` continues a label instead of starting over: it
  skips recorded repositories and finished runs, keeps prepared reports, and
  resumes stopped runs.
- The live routes for Phase B run the reviewer on GLM 5.3 Flash, on
  Mistral's API (`mistral_glm53_flash_routes_v2.json`, the corpus's
  `mistral_glm` route set) for tuning and the corpus, or on NVIDIA NIM
  (`nvidia_nim_glm53_flash_routes_v2.json`). Kimi K3.1 Pro on NIM
  (`nvidia_nim_kimi_k31_pro_routes_v2.json`, the corpus's `nvidia_kimi`
  route set) is the tuning route while those GLM routes do not answer. The
  corpus binds `nvidia_glm` by its current digest.
- A rejected answer's reasons say how to fix it: which rule a claim's
  status breaks and the status that fits, the question's subject IDs when
  `scope_ids` names a file the reviewer read, what a numeric benefit lacks,
  what counts as evidence when a cited ID is unknown, and the root cause by
  its ref instead of its whole proposition. A patch that does not apply
  names its first line that differs from the file where most of the hunk
  matches; the reviewer is told to correct the hunk from a read, and a
  patch checked before is answered from that check and says so.
- A rejected answer no longer holds claims or recommendations that have no
  ref, which no revision could replace or remove, so one malformed item
  cannot make every later revision fail. A held item that is missing a field
  is named by its ref, and a recommendation resting on a not-substantiated or
  blocked premise is told which claim it is and its status.
- Churn reads non-ASCII paths as written: git quoted them, so their files
  never matched and had no churn.
- The review prompt bundle is rewritten for the rebuilt reviewer, and claim
  validation errors name the claim's ID.
- An API key environment variable that is set but empty counts as unset, so
  no request is sent without a credential.

- The call graph resolves dotted calls in every language. Python,
  JavaScript, TypeScript, Go, Rust, and C++ calls carried their receiver in
  the callee text, so `self.load()`, `this.load()`, `pkg.Func()`, and
  `Type::new()` never resolved; only Java receivers did. A `self`/`this`/
  `cls`, implicit-`this`, or `super`/`base` call now resolves through the
  type hierarchy to the nearest declaring class, `Type.method` through the
  type's ancestors, and a Go `pkg.Func` to any file of the imported package.
  A function nested in a method no longer resolves `self.x` to a sibling
  nested function. Effects, sorts, queries, and regex compilations that the
  algorithmic, systems, and optimization owners inherit through calls follow
  these edges. On the application corpus this adds 17
  `n_plus_one_query_in_loop` findings (gitea's `convert.ToRepo` loading
  each repository's mirror, a pattern labelled true positive), 18
  `per_item_external_io`, and 7 `random_for_security` found through
  helper calls; the library corpus is unchanged.
- `class_structure_metrics` (DIT, NOC), type facts, and the topology's
  inheritance edges read the shared type hierarchy. A Python or JavaScript
  base no longer resolves to a same-named class the file does not import,
  and an imported base resolves even when another file declares a class of
  the same name. Flask's `JSONTag` and `MethodView` leave
  `class_structure_metrics`: their NOC of 12 counted test classes that
  import them through the `src` layout, which does not resolve.
- `exit_in_production` exempts the `run` of a `multiprocessing.Process`
  subclass whose bases reach `Process` through other files (frigate's
  `EmbeddingProcess` and `ClassificationTrainingProcess` derive from a
  `FrigateProcess` declared in `util/process.py`).
- Systems effect classification gives a called expression
  (`(async () => { .. })()`) no effect. Its callee text is the function
  body, where `fs.readFile` and the `sync` in `async` made it blocking
  file I/O; a blocking read or write now needs a `..sync` method
  (`readFileSync`). Ghost's `GiftEmailRenderer.getTemplate` made five such
  false positives once `this.getTemplate()` resolved.

- `too_many_returns` counts a C or C++ `#if`/`#elif`/`#else` chain as its
  largest alternative instead of summing the returns of every platform
  variant (libuv's `uv__sock_reuseaddr`, jq). On the corpus libuv drops from
  79 to 74 findings and jq from 13 to 12, removing the two labelled false
  positives.
- `god_module` counts an overload set (definitions sharing a namespace and
  name) as one definition. This removes 17 labelled false positives
  (nlohmann's `to_json`/`from_json`, koin's DSL extensions) and three
  marginal true positives that fall under the threshold (okio's `Util.kt`
  and `RealBufferedSink.kt`, fmt's `compile.h`).
- `no_await_in_loop` skips a C# loop whose await is a `DisposeAsync` call
  (ordered disposal, Serilog and Polly).
- Halstead metrics leave JSX markup (tags, attribute names, text) out of the
  operators and operands; code inside `{..}` still counts. This removes the
  `halstead_information_density` false positive on zod's documentation
  page.
- `network_call_without_timeout` judges an axios config passed by name as
  the object literal it is bound to in the same function, unless the code
  assigns its `timeout`, sets a computed key, or passes the config to
  another call. No corpus finding changes.
- `unbounded_channel_or_queue` skips unit-signal channels
  (`channel::<()>`), queues whose producer checks their size before adding,
  and channels scoped to a single executor call. This removes 16 labelled
  false positives (warpgate, ranger, electrum, DBeaver) and atuin's
  unbounded debounce channel, a labelled true positive.
- `exit_in_production` skips exits inside code that owns the process: CLI
  command handlers, Django management commands, signal handlers, forked and
  `multiprocessing` children, and functions named for exiting (`exit`,
  `*AndExit`, `*_and_exit`). This removes 17 labelled false positives and
  about 22 unlabelled command-body exits; ZAP's `Control.exit`, labelled a
  true positive, is no longer reported.
- The NPath reference states that a call argument such as
  `f(a || DEFAULT)` counts its operators, as in PMD.
- `too_many_returns` counts a switch whose arms each consist only of a
  `return` (`case X: return y;`, a lookup table) as one exit, in every
  language with switch, `match`, or `when` arms. Such a function has one
  decision and no exits to track; an arm that does work before returning
  still counts. In the labelled repositories this drops 58 of 509 findings,
  among them the 10 dispatch functions of the new labels and 14 labelled
  true positives under the old count (gin `MethodColor`, jsoup
  `parsePseudoSelector`); every other labelled finding stays.
- `too_many_parameters` skips a C or C++ function the file uses as a value
  (a callback argument, a dispatch-table entry, `return name;`, `&name`):
  its parameter list is the function-pointer type's. On the corpus this
  removes the five labelled false positives (jq's Oniguruma callback,
  libuv's WinEvent hook, lz4's `compressFunc_t` table) and two unlabelled
  table entries; the C APIs the projects declare themselves stay reported.
- `go_errcheck` skips a discarded error from a `Write` on `os.Stderr` or
  `os.Stdout`: nothing useful can follow a failed write to the process's own
  standard streams (chi's recoverer fallback). A variable holding a stream
  stays reported.
- A file whose stem is exactly `bench` is benchmark code (lz4's
  `programs/bench.c`).
- `hardcoded_credential` is demoted to the `full` profile. The 24 new
  corpus applications measured it at 21 true
  positives to 142 false positives: placeholder and documentation
  passwords, key and message-key names, and template literals, in six
  languages, so scoping single languages cannot save it.
- Four gating detectors run only in the `full` profile in the languages
  where the application slice measured them below the bar or holding false
  positives: `sql_injection` in C#, Go, and Java; `shell_execution` in
  JavaScript and Python; `unsafe_deserialization` in Java and Python; and
  `hot_path_linear_membership` in Go, Java, Python, and TypeScript. A gate
  in those languages no longer reports them.
- `sql_injection` treats values that cannot carry SQL text as safe:
  numbers (`int.Parse`, `parseInt`, `Atoi`, names declared with a numeric
  type, `%d`-style placeholders), generated bind-placeholder lists
  (`ids.map(() => '?').join(',')`), constants in template strings, and a
  catalog object's quoted name (`getFullyQualifiedName`, Liquibase
  `escapeObjectName`). A list joined through a callback's template
  (`rows.map(([id]) => `WHEN '${id}' ..`).join(' ')`) is read as that
  template, so a value spliced into it stays an injection site.
- `unsafe_deserialization` skips a Java `ObjectInputStream` whose method
  installs a class filter (`setObjectInputFilter`, a filter builder's
  `setFilter`, a `resolveClass` override).
- `insecure_cryptography` no longer reports HMACs (C# `HMACSHA1`/`HMACMD5`,
  JCA `HmacSHA1`, JS `createHmac`), which do not rely on collision
  resistance.
- `blocking_io_in_async_context` skips a blocking call inside the callback
  of a call that runs it on another thread (`Task.Run`,
  `Task.Factory.StartNew`, `ThreadPool.QueueUserWorkItem`, `new Thread`,
  `spawn_blocking`, `block_in_place`, `asyncio.to_thread`,
  `run_in_executor`), and its message names a blocking call, not file I/O.
- `hot_path_linear_membership` reads a local literal that is never grown as
  bounded at any size, including C#/Java `new[] { .. }` and collection
  initializers and Java/Kotlin `List.of`, `Arrays.asList`, `listOf`, and
  `arrayOf`.
- `n_plus_one_query_in_loop` no longer treats a utility class (`DBUtils`,
  `DbHelper`) as a store by its name alone.
- Source roles: minified JavaScript (a `.js`/`.mjs`/`.cjs` file of at least
  2 KiB whose lines average over 110 bytes) and webpack bundles are
  generated; `e2e/` and `test-framework/` directories are test code; and a
  `*-scripts/` directory is tooling.
- `unused_assignment` builds each scope's data flow once per file, and the
  class-structure and coupling metrics are counted in one pass; a large
  bundle no longer takes minutes. Findings are unchanged.
- `package_coupling_metrics` and `stale_link_reference` are demoted to the
  `full` profile (52 gating, 72 full-only). The coupling metrics count a
  top-level directory as one package, merging Go's `internal/*` packages,
  and carry no language to scope by; the link check measured 17 true
  positives to 5 false positives (documentation-site routes, assembled
  version trees) in Markdown, its only language.
- The backlog labelling round scopes ten more gating detectors to `full` in
  the languages where they hold false positives: `exit_in_production` now
  gates only in C# and C++; `unused_assignment` adds Python and
  `stringly_typed_parameter` Java; `bind_all_interfaces` runs full-only in
  C, Java, and Kotlin, `eval_in_production` and `section_divider_comment`
  in Java and JavaScript, `loop_invariant_regex_compilation` in Go, Java,
  and Rust, `repeated_collection_traversal` in C#, Java, Python, and
  TypeScript, `unreachable_code` in C++, Python, and TypeScript, and
  `loop_artifact_rewrite` in Rust. `go_log_fatal` and
  `cache_miss_opportunity` read production code only.
- Repository-local type facts: a value's declared type, initializer, and
  immutability (Java, C#, Go, Kotlin, TypeScript) resolve through locals,
  fields, bases, and return types. `sql_injection` treats a value declared
  as a number, boolean, GUID, or enum, or a constant bound to a literal, as
  safe; `hot_path_linear_membership` reads a constant collection no code
  grows as bounded; and `n_plus_one_query_in_loop` skips a query-named
  method the repository implements without a read query.
- False-positive fixes from the backlog labels:
  `architectural_layering` closes cycles only through runtime imports (not
  `import type` or lazy `import(..)`); `package_coupling_metrics` skips
  packages within 0.3 of the main sequence; `exit_in_production` and
  `go_log_fatal` skip a logger's `Fatal*` method, a `TestMain` helper, and
  `log.Fatal` in `func main`; `unused_assignment` reads `$name` and
  shorthand properties and skips literal and `null` initializers;
  `eval_in_production` skips wholly literal source; `stale_link_reference`
  skips placeholders, documentation-site routes, and ignored build output;
  and the sort, traversal, format, regex, unreachable-code, duplicate-import,
  and bind-address rules skip loop headers, per-item receivers, used sort
  orders, X-macro re-includes, and multicast interface selection.
- `unsafe_deserialization` reads a PyYAML loader the repository derives
  from `SafeLoader`, `CSafeLoader`, or `BaseLoader` as safe, unless the
  repository registers a `python/` tag constructor on it, and skips
  `yaml.load` on a ruamel.yaml `YAML()` instance whose loader is the
  default round-trip, `safe`, or `base` one. A downstream report showed
  the first; eight corroborated corpus false positives (Frigate and
  mitmproxy ruamel.yaml loads) the second.
- `too_many_parameters` skips an override (Java `@Override`; Kotlin, C#,
  and TypeScript `override`), whose supertype's declaration carries the
  finding where the repository declares it, and a Mixin injector callback
  (`@Inject`, `@Redirect`, `@ModifyVariable`, ..) in a file importing the
  Mixin library, which must mirror its target method. C# methods now
  record their modifiers, so a C# `extern` binding is skipped too, and a
  Java method's annotation arguments no longer hide the `@Override` or
  modifiers after them.
- Source roles: Bower and `third/` trees are vendored, `devops/` is
  tooling, `testsuite/`, `unittest/`, and `*-suites/` trees and Go
  `testutil`/`testenv` helpers are test code, Browserify bundles are
  generated, vendored and generated checks apply inside tooling trees, and
  a root `.gitattributes` `linguist-vendored` or `linguist-generated` mark
  sets the role.
- `sql_injection` reads a C# value as fixed when the repository's type
  facts resolve it to a `const` field (across partial and nested classes,
  qualified or not, whatever its case), a `nameof(..)`, an enum member or
  its numeric cast, or a quoting call (`GetQuotedColumnName`,
  `GetQuotedTableName`, `GetQuotedName`) over such values. A local,
  parameter, property, or non-`const` field stays reported even when named
  like a constant. Umbraco's three labelled migration false positives
  leave; on the held-out wexflow, 3 of its 5 labelled false positives and
  3 unlabelled copies of the same queries leave, and all 20 labelled true
  positives stay.
- Source roles: a directory named for a kind of test (`system_test/`,
  `integration_tests/`, `e2e-tests/`, `perf_test/`, and the like for
  functional, acceptance, end-to-end, smoke, regression, load, performance,
  and stress) holds test code; `ab_test/` and `split_test/` stay
  production. rqlite's `system_test/` leaves production with 74 findings,
  among them the labelled `request_no_cert_verify` false positive. Its
  `store` package loses an importer and leaves `package_coupling_metrics`,
  so that labelled true positive reads as stale.
- `too_many_returns` counts a C/C++ dispatch switch once when some of its
  arms sit inside `#if`/`#ifdef` blocks. Each conditional was read as a
  switch of its own, so libuv's `uv__getaddrinfo_translate_error`, one
  switch with 16 guarded arms, counted 17 returns; it now leaves. jq and
  zlib are unchanged.
- `review qualify` requires `--repo-root`, a checkout of the scanned
  commit. The citations gate rebuilds the source attached to each question
  and the source shown for lines a recommendation changes, which it
  previously left out. Every citation of that source was reported as
  unknown evidence. `review_inputs.py qualify` fetches the commit for the
  check and deletes it afterwards.
- The review driver rejects an answer whose claim cites one ID both for
  and against itself, or gives a number for a measured value that none of
  its cited findings measured. These are the contradictions gate's checks,
  now applied while the reviewer can still revise the answer. Previously
  only qualification caught them.
- Dependencies: rustls 0.23.46, rustls-webpki 0.103.17, webpki-roots 1.0.12,
  tokio 1.54.1, and crossbeam-epoch 0.9.21, for their published security
  advisories. quinn-proto and quinn-udp, which only the lockfile lists, move
  to 0.11.19 and 0.5.16.

### Removed

- The anonymous OpenCode provider kind (`open_code_anonymous`), its route
  file, the `hosted_anonymous` privacy class, and `--allow-anonymous-provider`.
  OpenCode's free models serve only OpenCode itself, which the agent route
  drives over MCP.
- The lifecycle evaluation corpus (`config/auditor/review-eval-corpus-v2.json`
  and its schema), replaced by the qualification corpus; its eight
  generated repositories stay as the corpus's protocol suite. Review
  records move to schema 2, which binds the routes, the brief, and the
  patch-check limit by digest.
- What the rebuilt AI review does not use: the agenda selectors and
  candidates, case templates and engineering cases, evidence packets with
  their graph-neighborhood candidates and case lookups, the review input
  binding and verifier, the provider context compiler, the semantic record
  ledger, and the case budget ledger. Their schemas
  (`review-candidate-v1`, `review-agenda-v1`, `case-template-v1`,
  `case-template-bundle-v1`, `engineering-case-v1`, `evidence-packet-v1`)
  and `config/auditor/review-case-templates-v1.json` are deleted. Routes
  move to schema 4: `case_budgets` (defaults plus per-template overrides)
  becomes one `question_budget`, which may tighten `review_budget` but not
  widen it. Claim slots and recommendation families now belong to the
  claim and recommendation records.
- The v2 Layer 6 review protocol, as the first pass of the Layer 6 rebuild
  (a reviewer that reads the repository through typed tools and cites every
  claim). Gone: probe definitions, resolvers, and admission rules; the
  single-reviewer probe ledger; the Mode E ensemble, challenge, response, and
  comparator stages; case conclusions, finalization, the portfolio, and
  offline verification of v2 review artifacts; the dispositions ledger; v2
  route qualification; and the `scan --review`, `review plan`,
  `review inspect-case`, `review run`, `review verify`, `review disposition`,
  and `review gate` commands with the seven `audit_review_*` MCP tools. Each
  removed command now says that it was removed. Kept: provider adapters,
  routes, consent, transport, retry, and transcripts (`review provider
  discover`, `review transcript`), the repository map and source lookup, the
  Markdown renderer, the agenda selectors, case templates, evidence packets,
  and claim and recommendation records. Contracts follow: claims and
  recommendations (schema 2) cite evidence IDs instead of probe IDs, case
  templates and cases (schema 2) carry no probe, guard, routing, challenge,
  or closure policy, routes (schema 3) name only the single reviewer, and the
  prompt bundle (schema 3) has a core and a reviewer instruction. The
  schemas of the removed artifacts are deleted, and release archives ship
  only `review/routes-example.json`.
- The v2 offline prompt-improvement sets under `eval/review-improvement/`,
  whose case templates, corpus, and routes were already deleted. Mode E is
  not rebuilt: the run-to-run agreement gate and the usefulness rubric cover
  what it was for.

### Fixed

- `gate --baseline` refusing an incomparable baseline said only
  `incomparable`: why, and that `auditor baseline rekey` can rebind a
  baseline whose detector contract alone changed, now goes to stderr. The
  result on stdout is unchanged.
- `contracts/audit-report.schema.json` required `repository_map.schema_version`
  to be 1, but reports have written 2 since map v2, so every report failed
  validation against the published schema. The schema now says 2, and a test
  ties it to the code's constant.

- A Java import of a class that two modules both define resolved to
  whichever path sorted first, so a shim importing its own
  `RangerAuthorizationCoprocessor` got an edge into the module it wraps,
  and the map showed a module cycle that is not there. An import now
  resolves to the nearest file (its own module first), and never into
  another module's tests or, from production code, into any tests, so a
  wildcard import of an outside library's package no longer lands on a
  test that shares the package name. A package split between a module's
  main and test trees resolves to the main one. Class `NOC` and package
  `Ca` counts change where they followed the wrong copy.
- The remediation plan saw only the top recommendations of each earlier
  answer once the earlier answers passed 24 KiB, yet had to place every
  one, so it set the unseen ones aside as not shown. Earlier
  recommendations are now always shown whole; claims and verdicts are cut
  to fit.
- `source_duplicate_detection` dropped real copies as sync and async twins
  when the functions had no name of their own: an arrow function or
  function expression, and every C and C++ function (whose name is in its
  declarator). Both read as unnamed, and an `async` anywhere in either
  one's text marked it async. An anonymous function now goes by the
  variable it is bound to (`const getSignedCookie = async (..) =>`), only
  words before its parameters mark it async, and an unnamed function is
  never a twin. On the 40 scanned library repositories this reports 8 more
  copies (hono's `getCookie` and `getSignedCookie`, and libuv's loop
  teardown in `unix/loop.c` and `win/core.c`, among them).

- A streamed reply that ends without a finish reason is a transport
  failure, retried and not counted against the question's budget. NVIDIA
  NIM dropped Kimi K3.1 Pro streams mid-reasoning: 490 of the
  30-repository corpus's 504 replies with no tool call ended so, each
  counted as a model turn; with read timeouts they left 20 questions
  unanswered, their budget spent.
- A remediation plan with no steps is rejected; two Kimi runs had one
  accepted.
- An answer whose patch the review cannot check (no checker, a step
  resolving no finding, or the patch checks spent) is rejected with the
  answer, so the reviewer drops or fixes the patch, instead of being
  accepted with the patch left unchecked and failing the patch-check gate.
- Plan stability compares the two plans' steps: a step agrees when the
  other plan has a step resolving one of the same findings, whatever the
  order or split. Comparing the findings of each plan's top 3 steps failed
  14 of the Kimi corpus's 17 plan pairs, though reading them shows 14
  propose mostly the same work; the new comparison fails the other 3 (two
  empty plans and one real disagreement). `--top` now applies to hotspots
  only.
- A repository map no longer gives two symbols one id. A Go signature
  repeating the blank name (`func f(_, _ string)`) declared two `_`
  parameters with the declaration's span, so the review refused the map as
  holding a duplicate symbol; 4 of the 30 corpus repositories (gitea,
  authelia, harbor, nats-server) could not be reviewed. A repeat of an
  identical symbol now takes an ordinal, and every first id is unchanged.
- A provider call's `timeout_ms` bounds silence, not the whole call. A
  streamed answer still arriving was cut at the limit and retried from the
  start, which failed the same way: on NVIDIA NIM, Kimi K3.1 Pro streams
  about 20 tokens a second after a minute's wait, and its answer turns
  reason at length, so 49% of remediation-plan and 38% of architecture
  requests in the 30-repository corpus timed out. A call now fails after
  `timeout_ms` with nothing received, and a response still arriving runs to
  four times it. Routes are unchanged, so stopped reviews still resume.

## 1.5.0 - Inline Suppressions And Structural Detectors

Three detectors join the catalog, now 124. Inline suppressions arrive:
`auditor-ignore[detector]: reason` in a comment removes a finding, and the
report lists it with its reason. The new gating `invalid_suppression`
reports a suppression without a reason, for an unknown detector, or that
matches nothing. `pass_through_wrapper` and
`single_implementation_abstraction` run in the `full` profile, and
`sql_injection` is promoted to `gating`. `skipped_test_without_reason`
reads C and C++ tests, `go_errcheck` reads Go syntax trees,
`n_plus_one_query_in_loop` reads Python comprehensions and C# ADO.NET
commands, and `hot_path_linear_membership` reports deduplicating appends.
Stable surfaces gain the optional `suppressed_findings` report fields and
are otherwise unchanged. The gating profile gains two detectors, and
`go_errcheck` reads more calls, so a gate against a 1.4.0 baseline can
report new `invalid_suppression`, `sql_injection`, and `go_errcheck`
findings.

### Added

- `pass_through_wrapper` (full-only, Tier 1, L2) reports a private
  function whose whole body calls one other function with its own
  parameters, unchanged and in order: non-`pub` Rust functions, `_x`
  Python module functions, unexported JS/TS functions and arrows, lowercase
  Go functions, and non-public Java static methods. Public API, methods,
  trait implementations, overloads, data objects' methods, constructors,
  decorated or annotated functions, platform shims, type arguments and
  type guards, and wrappers documented as aliases, test seams, lazy
  lookups, or hooks are not reported. Of 11 corpus findings, 7 are
  corroborated true positives, 3 false positives, and 1 disputed (70%,
  below the bar). The application slice measures it too.
- `single_implementation_abstraction` (full-only, L2; Rust, Python,
  TypeScript, Go, Java) reports a non-public trait, interface, ABC, or
  abstract class (with an abstract member) that has exactly one
  implementation in the repository, test code included, so a test fake
  makes it a seam. Public abstractions, blanket and extension-trait
  implementations, Java single-method and extended interfaces, Python
  `Protocol`s, TypeScript interfaces, Go embedded interfaces, and
  abstractions whose implementer is itself implemented are not reported.
  JavaScript has no abstraction declaration. Of 2 corpus findings, 1 is a
  corroborated true positive and 1 a false positive (insufficient sample).
- Inline suppressions. `auditor-ignore[detector, ..]: reason` in a comment on
  a finding's line, or alone on the line above it, removes that finding;
  the report lists each one with its reason under the optional
  `suppressed_findings` and counts them in
  `analysis_coverage.suppressed_findings` (both omitted when nothing was
  suppressed). The new gating `invalid_suppression` reports a suppression
  with no reason (which suppresses nothing), one naming an unknown
  detector, and one that matches no finding where its detector reports.
  Markers in string literals and in Markdown or data files are ignored.
  Catalog: 124 detectors (54 gating, 70 full-only).

### Changed

- `sql_injection` is promoted to the `gating` profile (55 gating, 69
  full-only), so the default gate now reports SQL built from runtime values
  in Rust, Python, JavaScript, TypeScript, Go, Java, Kotlin, and C#. It was
  demoted for Dapper.Rainbow table names; the identifier and literal-bound
  rules since removed all 17 corpus findings, all false positives, and none
  is live. A gate against an earlier baseline can report new
  `sql_injection` findings.
- `n_plus_one_query_in_loop` reads Python comprehensions as loops
  (`[conn.execute("SELECT ..", (u.id,)) for u in users]`, dict and set
  comprehensions, generator expressions), directly and through helpers;
  a query in the first iterable runs once and is not reported. C# ADO.NET
  reads (`ExecuteReader`, `ExecuteScalar`) are queries when the function
  gives their command a `SELECT` literal, with the values bound to its
  parameters as their inputs. A store into a member
  (`cmd.Parameters["@id"].Value = id`) no longer makes the object an alias
  of the stored value.
- `scan --quiet` without `--output` reports `output=none`, not
  `output=stdout`: it writes the report nowhere.

- `skipped_test_without_reason` reads C and C++ test files: GoogleTest
  `DISABLED_` suites and tests and `GTEST_SKIP()`, CppUTest and Unity
  fixture `IGNORE_TEST`, Unity `TEST_IGNORE()`, Catch2 tests hidden by a
  bare `[.]`/`[!hide]` tag and `SKIP()`, and doctest `doctest::skip()`
  test cases and suites. A message, a condition, another Catch2 tag, or a
  doctest description states the reason. Of 12 corpus findings, 7 are
  corroborated true positives and 5 false positives (yaml-cpp tests whose
  bodies explain the skip in forms the rule does not read); the rule is
  now 45/7 (87%) overall, below the bar, and stays `full`.
- A directory named for a release of another project
  (`test/googletest-1.13.0/`) is a vendored copy, with the reference role
  of a `third_party/` tree.
- `go_errcheck` reads Go syntax trees instead of line text. A call statement,
  `defer`, or `go` discards its result; a result passed on, assigned,
  returned, or tested is used, so a name containing `err` (`stderr.Close()`)
  no longer hides a call. Resolved standard-library functions that return an
  error (`os.Remove`, `os.Rename`, `os.WriteFile`, `io.Copy`,
  `filepath.Walk`, `json.Unmarshal`, `http.ListenAndServe`, ..) and
  `Run`/`Start`/`Wait` on an `exec.Command` value are reported alongside the
  `Close`, `Write`, and `Remove` methods, and writes into a local hash join
  errcheck's buffer and builder exclusions. Bare Go `os.WriteFile` and
  `os.Rename` calls move from `discarded_fallible_result` to `go_errcheck`;
  the former keeps blank assignments.
- `hot_path_linear_membership` reports the deduplicating append: a loop that
  appends its element to a list only when a negated membership test of that
  list misses it (`if item not in out: out.append(item)`,
  `if (!out.includes(item)) out.push(item)`, Go's
  `if !slices.Contains(out, item) { out = append(out, item) }`), which scans
  everything kept so far on every step. The test must be the `if`'s whole
  condition and the guarded append the loop's only change to the list; a set
  or an ordered set beside the list makes each check constant-time.

## 1.4.0 - Systems, Logging, And Test-Quality Detectors

Seven detectors join the catalog, now 121. `eager_log_formatting` gates:
all 40 sampled corpus findings are corroborated true positives. The other
six run in the `full` profile: `retry_without_backoff`,
`unbounded_concurrency`, `unbounded_channel_or_queue`,
`float_equality_comparison`, `mutable_default_argument`, and
`skipped_test_without_reason`. The float rule reaches Kotlin, C#, C, and
C++, and the skip rule Kotlin and C#. The corpus's application slice now
measures the systems and logging detectors. `n_plus_one_query_in_loop`
reads DB-API and JDBC query runners, and a tool that builds its own
container image keeps the production role. Stable surfaces are unchanged;
the gating profile gains one detector, so a gate against a 1.3.0 baseline
can report new `eager_log_formatting` findings.

### Added

- `unbounded_concurrency` (full-only, Tier 1) reports one concurrent task
  per item of a collection with no limit: Go `go` in a `range` loop, Rust
  spawns in a `for` loop and `join_all` over a mapped iterator, Python
  `gather` over a comprehension and `create_task`/`Thread` in a loop,
  JS/TS `Promise.all` over a `.map`, Java `new Thread` in a loop and
  `newCachedThreadPool`. Literal collections, counted loops, worker and
  handler sets, collections cut by `.slice(0, n)`/`.take(n)`, and
  functions holding a semaphore, limiter, or `concurrency` setting are not
  reported. Of 21 corpus findings, 13 are corroborated true positives, 6
  false positives, and 2 disputed (68%, below the bar).

- `unbounded_channel_or_queue` (full-only; Rust, Python, Java) reports a
  channel or work queue created without a capacity (`mpsc::channel`,
  `unbounded_channel`, `queue.Queue()`, `new LinkedBlockingQueue<>()`,
  `Executors.newFixedThreadPool`). Go channels always have a capacity and
  JavaScript has no queue type, so those cells are not applicable. Of 5
  corpus findings, 2 are true positives; the 3 false positives are queues
  the program bounds (one item per known task, demand signals).

- The ecosystem corpus's application slice now also measures
  `eager_log_formatting`, `retry_without_backoff`, `unbounded_concurrency`,
  and `unbounded_channel_or_queue`, whose findings sit in applications.

- `retry_without_backoff` (full-only, Tier 1) reports a loop that retries
  a failed operation at once: a counted loop, or an open loop naming its
  attempts, whose `try` (Go `err` check, Rust `match` on a `Result`) leaves
  on success and falls through on failure, with no sleep, delay, backoff,
  or `select` in the loop or in a same-file helper it calls. A loop trying
  a different target each pass is not a retry. The corpus retries through
  policies or with waits, so the cells rest on their capability boundaries.

- `eager_log_formatting` (gating; Python, JavaScript, TypeScript, Go,
  Java) reports a debug or trace log call whose message is formatted
  before the call (f-string, `%`, `.format`, template literal,
  `String.format`, `fmt.Sprintf`, concatenation), so the string is built
  even when the level is off. Enabled-level guards and `console` are not
  reported; Rust's logging macros are lazy, so its cell is not applicable.
  The corpus has 400 such calls (390 in apprise, 10 in dependency-track);
  all 40 sampled are corroborated true positives, which meets the bar, so
  it gates. The self-gating baseline is rekeyed to the new analysis
  contract digest; no entry is added.

- `float_equality_comparison` (full-only, Tier 1 and Tier 2) reports `==`/`!=`
  between float arithmetic (an arithmetic expression, or a local whose
  reaching value is one or a `+=` accumulation) and a literal binary
  floating point cannot represent exactly (`0.1`, not `0.5`). Values
  parsed or assigned from the same literal compare equal and are not
  reported. Kotlin and C# reals and C/C++ number literals are read with
  their `f`/`L` suffixes; a C# `m` literal is an exact `decimal`. The
  corpus libraries have no such comparison in production code, so the
  cells rest on their capability boundaries.

- `mutable_default_argument` (full-only, Python) reports a parameter whose
  mutable default (`[]`, `{}`, `set()`, `defaultdict(..)`) the function
  mutates, stores, or returns, so one call's changes reach the next. A
  default rebound before the use (`items = items or []`) and memo tables
  (`_cache={}`) are not reported; two shared defaults on one line are
  reported separately. The corpus libraries have no such default
  (they lint for it), so the cell rests on its capability boundary.

- `skipped_test_without_reason` (full-only; Tier 1, Kotlin, C#) reports a test or a
  test group disabled with no reason in the mark (`#[ignore = ".."]`,
  `@Disabled("..")`, `skip(reason=..)`, `t.Skip("..")`), no condition
  around a Go skip, and no comment giving one. On the corpus it reports 10
  skips (9 JUnit, 1 Vitest), all pre-labelled true positives; 20 more
  carry their reason in a comment, a doc comment, or the class doc and are
  not reported. Kotlin reads JUnit `@Disabled`/`@Ignore`, and C# xUnit
  `Skip = ""` and NUnit or MSTest `[Ignore]`, on tests and test classes;
  the Kotlin corpus repositories add 53 findings (okhttp, koin, moshi), 27
  of 29 sampled corroborated true positives. A comment anywhere in the
  test body that names the skip ("ignored for now, run manually") now
  gives its reason.
  GoogleTest and Catch2 skips (C, C++) remain deferred.

### Changed

- `eager_log_formatting` is promoted to the `gating` profile (53 gating
  detectors, 68 full-only).

- `n_plus_one_query_in_loop` reads a DB-API `execute` or JDBC
  `executeQuery` whose first argument is a `SELECT` literal as a read
  query, whatever its receiver is called (`cur.execute("SELECT ..",
  (user.id,))`, `conn.execute(..).fetchall()`), directly and through
  helpers; `executemany` and other statements are not. Receivers named with
  the word `db` or `conn` (`db`, `self.db`, `userDb`) are stores, matched as
  whole words so `feedback` and `dbg` are not. No corpus finding changes:
  the corpus applications query through ORMs, query managers, and typed
  `*sql.DB` stores the detector already read.

- A program inside a tooling directory that builds its own container image
  (a `Dockerfile` or `Containerfile` in its directory or an ancestor below
  the top level) keeps the production role: it ships. This restores one
  labelled `network_call_without_timeout` true positive, Uptime Kuma's Go
  push client (`extra/uptime-kuma-push/`); no other corpus finding changes.

## 1.3.0 - C#, C++, And C Cost Detectors

The algorithmic, systems, and optimization detectors now run on C# (31 of
38 cells), C++ (24), and C (10); every cell still unsupported names its
reason in `language-support.md`. Each new cell is held by a positive and an
adversarial negative capability case; the Tier-2 corpus libraries gave
these detectors no positive sample yet. Loop headers now record their
counters, removing two JavaScript/TypeScript false positives, and C#
`foreach` loops count toward nesting depth. Stable surfaces are unchanged.

### Added

- C# joins the algorithmic detectors: `repeated_sort_in_loop`,
  `sort_for_extremum`, `full_sort_for_top_k`,
  `repeated_collection_traversal`, `hot_path_linear_membership`,
  `n_plus_one_query_in_loop`, `loop_carried_copy_accumulation`,
  `nested_quadratic_iteration`, `nested_cross_collection_traversal`,
  `repeated_recursive_subproblem`, `quadratic_front_removal`, and
  `catastrophic_backtracking_regex`. The facts read `List<T>` and LINQ
  methods by the names the other languages' tables use (`Sort`, `Any`,
  `GetRange`, `RemoveAt`), indexers and ranges (`xs[0]`, `xs[^1]`,
  `xs[..5]`), declared and `var`-constructed collection types, calls'
  resolved .NET identities, and `new Regex(..)`, the static `Regex`
  methods, and `[GeneratedRegex]` unless `RegexOptions.NonBacktracking`.
  `First(predicate)`, `Any()` and `Count()` without a predicate, and
  `Remove(value)` are not read as selections, traversals, or front
  removals. `invariant_collection_copy_in_loop` is not applicable to C#,
  as to Java. The four C# corpus libraries have no findings from these
  detectors.
- C# joins the systems effect detectors: `loop_artifact_rewrite`,
  `latest_only_unbounded_cache`, `repeated_parse_scan_serialize`,
  `per_item_external_io`, `repeated_expensive_initialization`,
  `request_path_repository_scan`, and `blocking_io_in_async_context`. A C#
  effect table names the `System.IO.File` reads and writes (the synchronous
  forms block, the `Async` forms do not), `Directory` scans, `HttpClient`
  requests, `System.Text.Json` and Newtonsoft.Json parsing and
  serialization, `Thread.Sleep`, and `new Regex(..)` and `new HttpClient()`
  as expensive state; `async` methods are async contexts; a cache's latest
  entry read by index (`cache[cache.Count - 1]`, `cache[^1]`) and bounded by
  `RemoveAt` or `Dequeue` follow the Go forms. Layering and package coupling
  stay unsupported for C#: a `using` directive names a namespace, not a
  file. No corpus finding changes.
- C# joins every optimization detector: `cache_miss_opportunity` and
  `loop_invariant_computation` (`Math.Abs`, `Floor`, `Ceiling`, `Round` on
  numbers; `string` case conversions and `Trim`), `repeated_format_allocation`
  (`string.Format`), `loop_invariant_regex_compilation` (`new Regex(..)`),
  `manual_collection_copy_loop` (`i < source.Length` over arrays),
  `immutable_string_concatenation_in_loop`, `known_size_preallocation`
  (`new List<T>()` grown to a known `Count`), `bulk_collection_extension`
  (`Add` per item into a concrete `List<T>`, which has `AddRange`),
  `map_entry_opportunity` (`!ContainsKey` then an indexer store or `Add` of
  a literal, which `TryAdd` does), `eager_fallback_computation`
  (`GetValueOrDefault(key, new List<T>())`),
  `intermediate_collection_materialization` (`.ToList().Count`, and
  `.ToList().Any()` when the lambdas call nothing), and
  `range_for_each_iteration` (`Enumerable.Range(..).ToList().ForEach`). No
  corpus finding changes.
- C++ joins the algorithmic detectors: `repeated_sort_in_loop`,
  `sort_for_extremum`, `repeated_collection_traversal`,
  `hot_path_linear_membership`, `n_plus_one_query_in_loop`,
  `nested_quadratic_iteration`, `nested_cross_collection_traversal`,
  `repeated_recursive_subproblem`, `quadratic_front_removal`, and
  `catastrophic_backtracking_regex`. `<algorithm>` calls over a whole
  container (`std::sort(v.begin(), v.end())`, `std::ranges::sort(v)`,
  `std::find`, `std::any_of`, `std::count_if`) read as that container's
  methods, `front()` and `back()` as selections, `v[i]` as a subscript,
  `erase(v.begin())` on a `std::vector` as a front removal, and
  `std::regex` constructions and declarations (including raw strings) as
  patterns; container mutators (`push_back`, `erase`, `resize`) and a
  container passed by reference or iterator count as mutations.
  `full_sort_for_top_k` stays unsupported for C++, and
  `loop_carried_copy_accumulation` and `invariant_collection_copy_in_loop`
  are not applicable. No corpus finding changes.
- C++ joins the systems and optimization detectors:
  `latest_only_unbounded_cache` (`push_back` and `back()`, bounded by
  `erase`), `repeated_parse_scan_serialize` (`nlohmann::json::parse` and
  `dump()`), `per_item_external_io`, `repeated_expensive_initialization` and
  `loop_invariant_regex_compilation` (`std::regex`),
  `request_path_repository_scan` (`std::filesystem` directory iterators),
  `cache_miss_opportunity` and `loop_invariant_computation` (`std::abs`,
  `floor`, `ceil`, `round` on numbers), `repeated_format_allocation`
  (`fmt::format`), `manual_collection_copy_loop` (`i < source.size()` over a
  `std::vector`), `immutable_string_concatenation_in_loop` (`s = s + x`
  only: `s += x` appends in place), `bulk_collection_extension`,
  `map_entry_opportunity` (`find(k) == end()`, `!count(k)`, or
  `!contains(k)` before an indexer store or `emplace`), and
  `eager_fallback_computation` (`value_or(std::vector<int>{})`). A C++
  declaration that constructs with arguments (`std::regex re("..")`) is a
  call in the structure index. Artifact rewrites, layering, coupling,
  coroutine blocking, and `known_size_preallocation` stay unsupported for
  C++. No corpus finding changes.
- C joins the detectors whose facts it has: `repeated_sort_in_loop` and
  `sort_for_extremum` (`qsort`, C's only sort, then `items[0]`),
  `repeated_recursive_subproblem`, `repeated_parse_scan_serialize`
  (`cJSON_Parse`, `cJSON_Print`), `per_item_external_io`
  (`curl_easy_perform`), `repeated_expensive_initialization` and
  `loop_invariant_regex_compilation` (`regcomp`),
  `request_path_repository_scan` (`opendir`, `scandir`, `nftw`), and
  `cache_miss_opportunity` and `loop_invariant_computation` (`fabs`,
  `floor`, `ceil`, `round`, `abs` on numbers). `repeated_format_allocation`
  is not applicable to C (`snprintf` writes a caller's buffer); detectors
  that need a collection library, `FILE *` stream lineage, or include-path
  topology stay unsupported. No corpus finding changes.

### Changed

- C# `foreach` and C++ range `for` loops are loops in the structure index,
  with their variable and iterable read through the data-flow layer's loop
  shapes. `excessive_nesting_depth` counts them as it counts every other
  loop: 5 new findings in Newtonsoft.Json, each nesting a `foreach`.
- A Python `set.discard(x)`, like C# `Remove(x)`, counts as a mutation of
  the collection.
- Java and C# object creations (`new T(..)`) are calls in the structure
  index, as JavaScript and C++ `new` already were, so effect tables can name
  constructors. No Java corpus finding changes.
- `repeated_expensive_initialization` no longer reports state built in the
  function's `return` inside a loop (`while (..) { .. return new
  Regex(pattern); }`): it is built once per call.

### Fixed

- A generated-file notice ("autogenerated", "Code generated ... DO NOT
  EDIT") counts only in a comment. One in code marked hand-written files
  generated, which hid their findings: a string literal listing the word,
  or a generator script holding the notice it writes (fastify's
  `build/build-validation.js`, mitmproxy's `web/gen/`). 13 of the
  corpus's 89,779 source files return to their path role; files with a
  notice in a comment, docstring, or after a byte-order mark stay
  generated. The auditor's own `source_discovery.rs` was one of them.
- C# verbatim strings (`@"C:\dir"`) were read as empty by the C# rules;
  they now read their content, with `""` as a quote. No corpus finding
  changes.
- The data-flow layer read a JavaScript `for (var i = 0; ..)` initializer
  as a loop variable through a shape meant for Kotlin's field-less `for`.
- A subscript index written with spaces (`xs[xs.Count - 1]`) is read as the
  last element, as `xs[len(xs)-1]` already was.
- A call through a type or namespace path (`std::numeric_limits<T>::max()`)
  is not read as a method on a collection: an ungated probe had reported
  such calls in nlohmann-json as traversals of a collection named `std`.
- Names assigned in a loop's header (`i` in `for (let i = 0; ..; i++)`,
  `m` in `while ((m = re.exec(s)) !== null)`) are recorded as the loop's
  counters. `repeated_expensive_initialization` reads them as varying, so
  a constructor whose argument comes from `xs[i]` is no longer reported
  as hoistable: two corpus false positives removed (hono, hoppscotch).

## 1.2.0 - Data Flow And Syntax Recovery

Files with syntax errors are analyzed after recovery instead of being
skipped. A def-use data-flow layer covers all 13 parsed grammars, so
`sql_injection` follows queries built in locals, `random_for_security`
follows weak random values to where they go, and resource and assignment
checks share one model of bindings. The cost detectors follow calls into
repository functions, with a seeded recall benchmark to measure it, and
several security and tooling-path false positives are gone. Reports gain
optional syntax-coverage fields; stable surfaces are otherwise unchanged.

### Added

- A def-use data-flow layer within functions (`auditor_ast::FunctionFlow`):
  reaching bindings, value origins, and value destinations, the same for
  every language, with calls passed through by policy. `sql_injection` and
  `random_for_security` are its first users.
- `sql_injection` reports a table or column name spliced into a query again
  when it comes from request input in the same function: an Express, Koa,
  hono, Flask, Django, Starlette, ASP.NET, or net/http request member, a
  gin, echo, chi, mux, or servlet request accessor, or a parameter bound by
  `@RequestParam`, `@PathVariable`, JAX-RS, `[FromQuery]`, or a FastAPI
  marker. Names from configuration stay unreported.
- `sql_injection` follows a query passed by name to the values bound to it
  in the same function (`q = "SELECT .. " + id; cursor.execute(q)`, and
  parts appended with `q += ..`), in every language it covers, with
  `query_built_at` evidence. Values spliced where SQL expects structure
  rather than a value (a clause after `WHERE`/`AND`, a subquery, a column
  or placeholder list) are fragments a query builder composed and are not
  reported unless they come from request input; numbers converted to text
  and quoted identifiers (`strconv.Itoa`, `pq.QuoteIdentifier`) are safe.
  The 46-repository corpus is unchanged: its eight queries built in locals
  are all builder fragments.
- `random_for_security` follows a weak random value to where it goes in its
  function (names and keys, cookie, HMAC, signing, cipher, and key-derivation
  calls, credential headers), and a helper that returns one to its callers
  through up to four resolved calls: `const sessionToken = randomString(32)`
  is reported at the call, with the helper in `via` evidence. The
  46-repository corpus is unchanged: its random helpers make IDs, test
  names, and retry delays.
- The ecosystem runner records per-language syntax coverage (files
  recovered from syntax errors, and files still unparsed) in each scan
  summary. `run.py syntax-check` fails when a scan leaves more files of any
  language unparsed than `eval/ecosystem/syntax.json` allows, and the
  Ecosystem workflow runs it.
- `per_item_external_io` and `blocking_io_in_async_context` follow calls into
  repository functions: a call inherits the external-I/O and blocking-I/O
  effects of the function it invokes, through up to four calls. Findings
  through a helper name it in `via` evidence and have Medium confidence.
  Calls resolve only to certain targets (`call_graph.rs`). On the recall
  benchmark, helper and cross-file detection rises from 0 to 9 of 29 each;
  on the 46-repository corpus the two detectors gain 15 findings.
- `loop_artifact_rewrite` follows calls into repository functions too. A
  helper's artifact and written value bind to the call's arguments by
  position, so a loop that reads an artifact and passes it to a helper
  writing a fixed artifact is reported, as is a loop calling a helper that
  rewrites one artifact itself. Helper and cross-file recall rises to 14 of
  29 each. No corpus finding changes: the detector reports nothing there,
  directly or through calls.
- `repeated_sort_in_loop` and `n_plus_one_query_in_loop` follow calls into
  repository functions: a function that sorts a parameter, or issues a read
  query whose arguments name its parameters, passes the operation to its
  callers by parameter position, through up to four calls. Helper and
  cross-file recall rises to 24 of 29 each. Neither detector reports
  anything on the 46-repository corpus, directly or through calls. The call
  graph is now built once per scan and shared by the indexes that follow
  calls.
- `loop_invariant_regex_compilation` follows calls into repository
  functions: a loop calling a helper that compiles a fixed expression, with
  loop-invariant arguments, is reported at the call site. A helper's pattern
  must read only plain values (parameters, literals, names it never assigns;
  no nested call or member of `self`, `this`, or a parameter), and a helper
  decorated with `@functools.cache` or `@lru_cache` is excluded. Helper and
  cross-file recall rises to 29 of 29 each; the corpus is unchanged.
- `n_plus_one_query_in_loop` recognizes more stores and lookups. Reads of
  one record by key (`getObjectByUuid`, `findUserById`) count as queries, and
  receivers are proven by Java field types, try-with-resources locals, `var`
  locals bound to `new` of a store type, query-manager, persistence-manager
  and entity-manager types, and JavaScript bindings imported from
  `redbean-node` or `knex`. On the 46-repository corpus the detector reports
  its first 6 findings, all real per-item queries (dependency-track and
  uptime-kuma), one of them through a helper.
- A seeded recall benchmark (`tooling/recall/`, `eval/recall/`) for the
  algorithmic, systems, and optimization detectors: 116 cases in Rust,
  Python, TypeScript, Go, and Java, each putting a known problem directly in
  a loop, in a same-file helper, or in an imported helper, with a fixed
  negative. CI fails if a detected case is missed or a negative fires.

### Changed

- The data-flow layer covers all 13 parsed grammars: TypeScript, Rust, C#,
  Kotlin, C, C++, Ruby (methods, blocks, `for`), Julia (signatures, `->`
  functions, `for` bindings), and Bash (variable assignments, `$x` and
  `${x}` expansions) join JavaScript, Python, Java, and Go, checked by one
  conformance program per grammar. C# implicitly typed lambda parameters
  and C++ lambda parameters now shadow outer names, and loop variables and
  signature names are no longer counted as reads of themselves.
- The structure index's assignment facts, read by the algorithmic, systems,
  optimization, and structural families, come from the data-flow layer's
  binding shapes instead of a separate table. They now include C and C++
  initialized declarations, Go `var`/`const` specs, Java try-with-resources
  variables, Python `with .. as`/`except .. as` names and `:=`, and Bash
  assignments; C# declarations carry their initializer; Java and Go `i++`
  carry their target; Kotlin targets are the declared name, not a leading
  annotation; and `=` inside a type (`(v: T) => void`) or a Kotlin getter
  is no longer read as an initializer. `too_many_locals` counts `except ..
  as e` names, as pylint does: 5 new apprise findings on the 46-repository
  corpus, nothing else changed.
- `resource_not_closed` follows a handle through the data-flow layer in
  every language: only reads its binding reaches count as a close or a
  hand-off, so a handle replaced by a reassignment before it is closed is
  reported, and a name shadowed by a lambda parameter is not mistaken for
  it. `unused_assignment` takes each function's declared locals from the
  layer. The data-flow layer binds C and C++ variables declared without a
  value (`size_t len;`). The 46-repository corpus is unchanged.

### Fixed

- `sql_injection` no longer reports queries whose only runtime values are
  table, schema, or column names: a value quoted as an identifier
  (`"\"%s\".tgt_%s".formatted(..)`), joined to a name (`schema.` + table),
  or after `FROM`, `JOIN`, `INTO`, `UPDATE`, `TABLE`, `TRUNCATE`, or
  `EXISTS`. Such a value cannot be a bound parameter. A local bound only to
  string literals (a FreeMarker macro prefix, a literal `ESCAPE` clause) is
  a constant. A value after `=`, inside `'..'`, in a list, or after
  `ORDER BY` is still reported. All 17 corpus findings, labelled false
  positives in the Semgrep comparison, are gone.
- `unsafe_deserialization` exempts `yaml.load` with `SafeLoader`,
  `CSafeLoader`, or `BaseLoader` (Bandit B506).
- `random_for_security` reports a predictable random value only when the
  name it is bound to, or its enclosing function's name, marks a security
  purpose: a token, nonce, secret, password, salt, one-time code, PKCE
  verifier, or cipher input. Test-data generators, retry jitter, cache
  busting, and multipart boundaries are no longer reported; corpus findings
  fall from 81 to 9 (digest-auth cnonces, an OTP, a PKCE verifier, zlib's
  PKWARE header, a generated password, an API signature nonce, and one
  cache-busting `nonce`).
- A repository-root `extra/` (uptime-kuma's release and maintenance
  scripts) or `hack/` takes the tooling role, and
  `console_output_in_production` skips every tooling-role file, not only
  its own list of tooling paths. On the corpus this removes 16
  `shell_execution`, 64 `exit_in_production`, and 223 console findings in
  release scripts and command-line tools.
- `hardcoded_credential` no longer reports literals that restate the
  target's name (`ACCESS_TOKEN_NOT_FOUND = "access_token/not_found"`,
  `CLIENT_CREDENTIALS = "clientCredentials"`, `SECRET_REF =
  "x-secret-ref"`), Fetch `credentials: "include"`, or targets naming text
  about a credential (`_ID`, `_HELP`, `_MESSAGE`, `_ERROR`, `_TEMPLATE`,
  `_QUERY`, `_CONDITION`, `_PATTERN`, `_REGEX`), regular expressions with
  alternation, or multi-line text other than a PEM block. On the
  46-repository corpus this removes 12 of the detector's 13 findings, all
  false positives; the remaining one is a real key literal.
- Recovery of C, C++, and C# files with syntax errors goes further. It
  keeps one configuration of the preprocessor conditionals (the first live
  branch of each `#if` group, without the directive lines), and in C and
  C++ it blanks a macro in a declaration header (`WINAPI`, `GTEST_API_`,
  zlib's `local`) when that lets the declaration parse, before
  quarantining what remains. Reparses during recovery are incremental. On
  the 46-repository corpus, 442 files are recovered and 148 are still
  skipped (from 361 and 234), adding 208 more findings; 27 console-output
  findings in zlib's `miniunz.c` are gone because its `main` is no longer
  quarantined, so the file reads as the program it is.
- A file with syntax errors is no longer dropped from structural analysis.
  Each top-level item or type member holding an error is quarantined:
  blanked with spaces, keeping every offset and line, and the source is
  parsed again until it parses cleanly, with every remaining function whole.
  Structural, algorithmic, systems, and optimization detectors analyze the
  recovered tree; complexity owners keep reading the tree as written. A file
  is skipped only when recovery would quarantine half of it. Report files
  carry an optional `syntax` (`recovered` or `unparsed`), and
  `analysis_coverage` adds optional `syntax_recovered_files` and
  `syntax_unparsed_files`. On the 46-repository corpus, 361 more files get
  structural analysis, adding 599 findings (two of them real N+1 queries in
  dependency-track); six clone findings change ID because a recovered file
  joins their clone class. 234 files are still skipped.
- TypeScript sources the TypeScript grammar rejects are re-parsed with the
  TSX grammar, so `.tsx` files with JSX get structural analysis instead of
  being skipped. On the 46-repository corpus, 247 of the 268 TypeScript
  files that failed to parse now parse.
- Java try-with-resources locals (`try (Store store = open())`) are local
  variables: `too_many_locals` counts them, and detectors that read a local's
  declared type see them. An unnamed resource (`var _ = ..`) declares nothing.
- `hardcoded_credential` no longer reports credential-named constants that
  name something about a credential: a target whose last word is a
  location, kind, owner, version, route, prefix or label
  (`SECRET_STORE_DIR = "secrets"`, `CREDENTIAL_KIND = "credential_material"`),
  a lookup key (`SECRET_BACKEND_CONFIG_KEY`, but not `SECRET_KEY`), or a
  literal equal to the target's name (`api_key: "api_key"`). Target words
  are split on case too, so the existing suffixes (`_env`, `_header`, ..)
  now match camelCase targets.
- `per_item_external_io` and `n_plus_one_query_in_loop` no longer report a
  loop that already walks groups of items: a binding whose last word is
  `batch`, `chunk`, `page`, `window`, `partition`, or `shard`, or an
  iterable that calls a batching function (`chunks`, `chunked`, `batched`,
  `partition`, `windows`, `paginate`, ..). This removes 5 findings from the
  46-repository corpus, all one request per batch or per page.
- `churn_complexity_hotspot` requires at least 50 lines of growth as well as
  the upper growth quartile. In a window where most candidates barely grew,
  the quartile cutoff fell to a few lines or zero, so files with +0 to +20
  lines ranked as hotspots. On this repository's own history the floor
  removes two such findings (+16 and +18 lines) and keeps the one at +63;
  on the private fork's history all nine hotspots (+59 to +188) remain.
- `hot_path_linear_membership` reads a Python set or dict display or
  comprehension by its outer braces, so
  `{(e["path"], e["kind"]) for e in rows.get("allow", [])}` is a set even
  though it contains `[]`.

## 1.1.0 - First Public Release

The first release from the public repository. Scans are faster and use all
cores, release archives carry third-party license notices, churn follows the
first-parent history, and two detectors specific to one downstream project
are removed from the experimental `graph-analysis` feature. Stable surfaces
are unchanged.

### Performance

- Complexity metrics look up each function's syntax node in a per-file index
  built in one tree walk, instead of re-walking the file for every function.
  Findings are unchanged; a commons-lang scan drops from 40 s to 13 s and a
  ripgrep scan from 8.6 s to 2.7 s.
- Source files are parsed, and the structure and complexity indexes are
  built, on all available cores, with results merged in file order so
  reports stay byte-identical. Gating scans of commons-lang and eslint drop
  to about 8 s.

### Changed

- Churn follows `HEAD`'s first-parent line and counts a merge once, as its
  change against the first parent, so commits of a merged branch or a linked
  unrelated history are not counted again.
- `tooling/r3_a2_hot_path_measure.py` is now `tooling/scoped_scan_latency.py`,
  and docs and code comments no longer point into the implementation plans,
  which the published repository excludes.

### Removed

- `historical_phase_validator` and `repeated_repo_graph_build`, two
  `graph-analysis` detectors that encoded one downstream project's
  conventions (phase markers and its graph-build function names). The
  feature now adds seven detectors, and `repeated_expensive_initialization`
  no longer treats those function names as expensive initialization.

### Licensing

- `LICENSE` now holds the Apache License 2.0 text (it replaces the
  `LICENSE.md` placeholder). Release archives ship `LICENSE`.
- Release archives include `THIRD-PARTY-LICENSES.txt`, the license notices
  of every crate compiled into `auditor`
  (`tooling/release/third_party_licenses.py`).

## 1.0.0 - Stable Release

The first stable release. The CLI commands and exit codes, report v5,
finding-ID v3, baseline v2, gate result 2, SARIF output, and the stable
`auditor.toml` keys now change incompatibly only in a major version (see
`docs/reference/stability.md`). Layer 6 review, review CLI flags, and MCP
tools stay experimental. Layer 6 has not passed its free-route qualification
matrix; `docs/known-gaps.md` records why.

### Release engineering

- A `v*` tag builds `auditor` for Linux x86_64 and macOS (arm64 and x86_64),
  publishes a GitHub release with `SHA256SUMS`, and takes its notes from the
  matching CHANGELOG section. The tag must equal the workspace version.
- Publishing hygiene: tracked files no longer name the private downstream
  project, and `AGENTS.md`/`CLAUDE.md` are tracked without being ignored. The
  `docs/distribution.md` checklist passes.
- Ruby, Julia, and Shell stay in the catalog as structural-only (Tier 3).
- Release archives include a `review/` directory (case templates, prompt
  bundle, review brief, and an example Mistral routes file) so the optional
  AI review works from a downloaded binary.
- New user guide (`docs/guide.md`): install, first scan, baselines and the
  gate, CI, SARIF, configuration, and opting into AI review. Detector counts
  in the README and references now match the catalog (114: 52 gating, 62
  full-only).

### Algorithmic evidence

- Algorithmic findings reported a hard-coded `mutation_count: 0`, which Layer
  6 reviewers read as proof that a collection never changes. The field is now
  `direct_mutation_count`, and `repeated_sort_in_loop` adds
  `calls_receiving_collection`: loop calls passed the collection itself (for
  example a Rust helper given a `&mut` parameter by reborrow) whose effect is
  unresolved. Finding identities are unchanged.

### Layer 6 prompt caching

- Case conversations keep their system instruction fixed; continuation and
  repair instructions are sent as the turn's trailing user message, so each
  conversation is an append-only prompt prefix. The Mistral adapter sends a
  per-conversation `prompt_cache_key` (a digest of the fixed opening), and
  provider records report `cached_input_tokens`. Adapter version 45.

### Layer 6 offline improvement

- Offline prompt improvement is a manual candidate process: a tracked
  manifest per candidate (`eval/review-improvement/<id>/`) binds the owned
  asset, candidate bundle, routes, training cases, held-out cases, and
  pre-registered decision rules. `compare_prompt_candidate.py` compares
  baseline and candidate arms, scores only qualified runs that reach closure,
  and refuses held-out runs until the candidate is frozen.
  `generate_lifecycle_heldout_repo.py` generates four held-out lifecycle
  fixtures. The stale description of the removed v1 Pareto optimizer is gone
  from the maintained docs.
- First candidate: an idempotence and visible-body clarification for the
  lifecycle `intervening_mutation` negative boundary. Rejected at the
  training gate on Mistral Medium 3.5: it regressed the intervening-mutation
  case (2 of 3 correct against 3 of 3); the production wording is unchanged.
- `intervening-mutation-v2` (repetition-interval definition) and
  `consumer-distinction-v1` (downstream-caller observability) were also
  rejected at their training gates. The intervening-mutation regressions cited
  the finding's `mutation_count: 0`, which led to the algorithmic evidence fix
  above. `intervening-mutation-v3`, the same wording on the corrected
  evidence, was rejected too (intervening-mutation case 1 of 3 against 2 of 3).
- Implementation plans under `docs/v1/plans/` are now tracked.

### Application corpus slice

- The ecosystem manifest gains an `applications` slice: six pinned,
  permissively licensed applications (lychee, apprise, miniflux,
  Dependency-Track, Uptime Kuma, Hoppscotch), one per Tier-1 language, for
  detectors the library corpus cannot measure. `run.py --slice applications`
  scans it and keeps only each repository's named detectors' findings;
  `labels.py precision --scan` accepts both scan labels.
- `network_call_without_timeout`: a bare `axios(x)` reads `x` as the config
  unless it is a URL string, so `axios(config)` is no longer reported.
- Source roles: a directory named `*-examples` (`extra/push-examples/`) holds
  examples.

### Dependency and error hygiene

- Added full-only `unused_declared_dependency` (Layer 4): a production
  dependency in `Cargo.toml`, a published `package.json`, `go.mod`,
  `pyproject.toml`, or `pom.xml` that no source file under the manifest's
  directory imports. Dependencies that load by convention (type packages,
  compiler helpers, tool plugins, drivers, servers, `-sys` crates, Maven
  starters and bindings) and `cargo-machete`/`cargo-udeps` ignore lists are
  respected. Findings sit on the manifest line with a second location in
  the package's sources.
- Added full-only `discarded_fallible_result` (Layer 1): an explicitly
  discarded result that is the only failure signal (Rust `let _ =` on
  durability I/O, Go blank `Sync`/`Commit`/`os.WriteFile`/`os.Rename`, Java
  boolean `File` operations), a floating promise from a same-file `async`
  function or a `.then` without a rejection handler (JS/TS), and a Python
  coroutine never awaited or a dropped `asyncio.create_task` reference.

### Layer 3 additions

- Added full-only `quadratic_front_removal`: front removal (`pop(0)`,
  `shift()`, `ArrayList.remove(0)`, `Vec::remove(0)`) from a provably
  array-backed local sequence inside a loop, for Rust, Python, JavaScript,
  TypeScript, and Java (Go reslices and is not applicable).
- Added full-only `catastrophic_backtracking_regex`: regex literals whose
  pattern admits exponential backtracking (an unbounded repetition whose
  body splits text more than one way), with shared regex-literal extraction
  for Python, JavaScript, TypeScript, and Java and a nested-quantifier
  analyzer. Go and Rust engines are linear-time and not applicable.

### Network timeouts

- Added full-only `network_call_without_timeout` (Layer 4, High) for the
  Tier-1 languages: HTTP calls and clients whose library default never
  times out, from a per-language client table (Python per Bandit B113,
  Go's default client, `java.net.http.HttpClient`, axios and Node
  `http`/`https`, reqwest). Bounded-default clients are not listed; Tier-2
  cells are deferred.
- The v1.0 detector families' catalog entries live in
  `registry_families.rs`.
- A repository-root `support/` directory now has the tooling role, like a
  root `build/` (fmt's release and generator scripts); nested `support`
  directories stay code. The corpus rescan resolved 19 findings there.

### Test-quality detectors

- Added full-only `test_without_assertion` and `tautological_assertion`
  (Layer 2, category `test_quality`) for Rust, Python, JavaScript,
  TypeScript, Go, and Java, on a shared test-scope fact: each framework's
  test functions, a uniform call view, and the repository functions that
  assert on a test's behalf (directly or transitively). The Tier-2
  frameworks are deferred.
- `test_without_assertion` reports a test with no assertion, failure call,
  compile-time check, test-context use, or asserting helper; skipped,
  expected-failure, smoke, constructor-exists, placeholder, and (TypeScript)
  type tests are exempt.
- `tautological_assertion` reports literal self-comparisons, operands
  compared with themselves under an equality they cannot redefine (identity,
  structural, reflective), always-true literal assertions, and assertions
  that a mock returns its own stubbed value. A self-comparison under a
  user-defined `equals` is a reflexivity test and is not reported.
- A new `TestScope` role view lets these detectors emit in test files.

### Precision gate: detectors the corpus cannot measure

- For most gating detectors short of a decisive sample, every corpus
  finding is already labelled. Such a detector now gates only with no live
  false positive in the languages it gates in, plus its positive and
  adversarial negative capability cases; `detector_gate_lint.py` enforces
  it (operator decision).
- Fixed first: eight gating detectors with tooling-script false positives
  emit in production files only; a repository-root `build/` is tooling and
  a root `integration/` is test code; `go_errcheck` skips `bytes.Buffer` and
  `strings.Builder` writes (errcheck's defaults) and result-less methods;
  `out_parameter` skips Java `@Override` methods; `hardcoded_credential`
  skips property-key names and symbol-only character sets;
  `repeated_format_allocation` reports only calls that run every
  iteration; `loop_invariant_regex_compilation` skips lazily cached
  compiles; `debugger_in_production` skips a trap followed by `abort()`.
  The corpus rescan resolved 31 findings, all targeted, and added none.
- `excessive_nesting_depth` (41/1) and `go_errcheck` (27/0) now meet the bar.
- Moved to `full`: `insecure_cryptography`, `sql_injection`,
  `nested_quadratic_iteration`, `sibling_call_redundancy`,
  `resource_not_closed`, `identifier_tersity`. Scoped to `full` by
  language: `duplicate_import` (TypeScript), `exit_in_production` (Python),
  `unused_assignment` (C++), `stringly_typed_parameter` (Python,
  TypeScript). Catalog: 52 gating, 55 full-only.
- `out_parameter`: its remaining 54 Java findings are labelled and the
  operator confirmed its labels as final over 15 second-model disputes; it
  meets the bar at 81/1.

### Precision gate: confidence bound and audited oracle agreement

- The precision bar is now a 95% lower confidence bound of at least 85%
  (Wilson), still counting every unverified pre-label as a false positive;
  a detector is below the bar when its best-case precision is under 90%. A
  thin sample no longer passes: 10 clean labels bound precision at only 72%.
- `oracles.py overlap` runs the reference tools over every corpus finding.
  When a detector's oracle-confirmed labels audit clean (at least 30, no
  false positive), its unlabelled confirmed findings count as true positives
  (`labels.py precision --claims eval/ecosystem/oracle-claims.json`).
  Agreement holds for the metric detectors and fails for judgment detectors
  such as `random_for_security` and `console_output_in_production`.
- ruff no longer refutes `too_many_locals` or `function_local_import`: it
  skips loop and `with` targets and `__import__` calls, which EA counts.
- `too_many_parameters`: Python `*args: T` and `**kwargs: T` no longer count,
  matching their untyped forms, pylint, and ruff.

### Corpus expansion: four repositories per language

- Twenty more pinned repositories, two per Tier-1 and Tier-2 language (fd,
  hyper, flask, black, hono, immer, eslint, fastify, gin, bubbletea,
  commons-lang, jackson-core, moshi, okhttp, Polly, Dapper, zlib, lz4,
  nlohmann/json, yaml-cpp).
- Fixes the new repositories exposed: a Java package named `tools` is no
  longer a tooling directory; `single_include/` and `amalgamation/` builds
  are generated; `unreachable_code` treats `case`/`default`/`goto` labels as
  entry points and preprocessor directives as trivia; `too_many_parameters`
  skips C# extension receivers; constant names may contain digits.
- Second round from labelling the new repositories:
  - Parameters of lambdas, closures, and function-pointer types no longer
    count as the enclosing function's (Polly lambdas, libuv locals).
  - C++ export macros (`class YAML_CPP_API Emitter {`) no longer make
    tree-sitter read a class as a function definition.
  - Generated files are recognised by their notice in any language
    ("autogenerated", "Generated automatically by", `@generated`, Go's
    "Code generated ... DO NOT EDIT").
  - Source roles: `thirdparty/` is vendored; `snippets/` is example code;
    `fuzz/` and hyphenated test modules (`maven-tests`) are tests;
    `profiling/`, `perf-testing/`, and `*-benchmarks` files are benchmarks.
  - `magic_literal_cluster` masks multi-line `/* .. */` comments;
    `console_output_in_production` treats `build/` and `Makefile.js` as
    tooling.
  - Oracles: lizard covers Tier-2 function complexity and parameters, and
    rust-code-analysis covers C/C++ returns and Halstead.
- Third round:
  - Returns inside lambdas and closures belong to the closure
    (`too_many_returns`); class bases resolve to the simple name of a
    qualified type.
  - `naming_convention` honours Rust `#![allow(non_camel_case_types)]` in the
    module or an ancestor, and okhttp's `-Name.kt` file prefix.
  - Kotlin: KDoc and strings are masked for `!!` and casts;
    `unsafe_type_cast` flags hard `as` casts, not `as?`;
    `kt_require_check_misuse` flags only a constant first argument.
  - `cpp_raw_ptr_ownership` skips placement new;
    `java_inefficient_string_buffer` reports `new StringBuffer` in code only.
  - `collection_parameter_mutation`: TypeScript `#private`, `private`,
    nested, and unexported functions are private.
  - Markdown links: escaped brackets, spaced destinations, URI schemes,
    percent-encoding, and directory index pages; anchors follow rendered
    heading text, setext headings, and duplicate suffixes.
  - `unused_assignment` keeps a try body's stores live for its handlers;
    `unreachable_code` skips C# local functions; `constant_condition` allows
    `do { } while (true)`; `dead_code` skips underscore-prefixed Rust items.
- Second-model labeller: `opencode/deepseek-v4.1-flash-free` replaces the
  withdrawn `step-5-preview-free`, whose earlier checks still count.
- Fourth round, from adjudicating the second model's disputes:
  - C# functions are named by their name, not their return type (`Task`);
    a TypeScript arrow callback is not named after its parameter; C++
    namespace macros (`NLOHMANN_JSON_NAMESPACE_BEGIN`) no longer parse as a
    function named `namespace`.
  - `too_many_parameters` skips Kotlin default values, type-level parameters
    in a Rust `where` clause, and Kotlin `external` / C# `extern` bindings.
  - `cognitive_complexity`'s breakdown sums to its total;
    `excessive_nesting_depth` measures a nested function on its own;
    `class_structure_metrics` reads multi-line and attributed class headers
    and resolves a base name to a same-file or uniquely named class.
  - `magic_literal_cluster` keys literals by value (`0x10` is `16`);
    `section_divider_comment` ignores ASCII diagrams;
    `intermediate_collection_materialization` no longer flags
    `filter(..).length` counts; anonymous functions are reported as
    `<anonymous>`.
  - Build and tool configuration (`eslint.config.js`, `build.gradle.kts`,
    `Makefile.js`, Gradle `build-logic/`) is tooling; `test-*.ts` is a test.
  - Review bundles carry the current scan's message; 174 checks given a
    stale message were dropped.
  - `todo_unimplemented_in_production` skips tooling files;
    `stale_link_reference` resolves MyST `(label)=` targets and site routes
    (MkDocs directory URLs, Eleventy `pages/`).
- Fifth round, from labelling the samples no oracle covers (C/C++ and
  Kotlin complexity): C++ access-specifier macros
  (`JSON_PRIVATE_UNLESS_TESTED:`), macros alone before a `namespace` or
  `class` (`FMT_END_EXPORT`), and block comments inside C/C++ `#define`
  bodies are blanked before parsing, so they no longer produce functions
  named `switch`, `namespace`, `elm`, or an include guard.
- Review bundles show a function-level finding's whole function (up to 120
  lines) instead of a 20-line window, which left long functions `unclear`.
- The last 268 pre-labels without a second-model check were labelled blind by
  Claude Sonnet subagents (`model:claude-sonnet-5-5`), since OpenCode's free
  tier kept refusing CLI batches; `model_review.py run --skip-checked-by`
  skips findings the same model already checked through another provider.
  `unsafe_type_cast` (already `full`) is now below the bar.
- Sixth round, after confirming the 217 disputed labels: detectors may
  emit in production files only (`RoleApplicability::Production`), and
  every detector's declared emission roles are enforced on its findings, so
  index-backed detectors no longer report outside them. `duplicate_import`
  and `magic_literal_cluster` skip tooling scripts and configs.
  `large_file` gates C only in the `full` profile: its C false positives are
  vendored code (zlib `contrib/minizip`, jq's dtoa).
- Seventh round, from rechecking the unverified pre-labels on whole
  functions and a strict metric recount:
  - `god_module` counts free functions only; Rust `impl`/`trait` functions,
    C++ qualified definitions, and JavaScript class-expression members are
    methods.
  - `excessive_nesting_depth` puts a `catch` at its `try`'s depth, and
    Rust's `?` nests nothing.
  - Kotlin trailing lambdas and Go `func` literals are scored as their own
    functions for cognitive complexity, cyclomatic count, and nesting depth.
  - `too_many_statements` no longer counts Kotlin comments as statements.
  - `churn_complexity_hotspot` nets moved code out of line growth and does
    not count a file's initial size: a file split, or a refactor that
    shrinks a recently created file, no longer makes it a growing hotspot.
  - Promoted to gating (operator decision): `cognitive_complexity`,
    `npath_complexity`, `halstead_information_density`,
    `class_structure_metrics`, `source_duplicate_detection`,
    `too_many_returns`, and `too_many_statements`; the metric detectors emit
    in production files only. This repository's own findings were refactored
    first, and its remaining duplicate-detector false positives recorded as
    reviewed debt.
  - `escape_hatch_type_density` skips TypeScript `any` inside generic
    brackets or after `extends`; `architectural_layering` drops Java imports
    named only in their declaration (javadoc `{@link}` imports).
  - `magic_literal_cluster` is demoted to `full` in every language.
  - Operator labelling decisions: methods are not top-level definitions;
    `any` as a generic default or constraint is not an escape hatch; a cycle
    through javadoc-only imports is not a cycle; HTTP status and character
    codes are magic.
- Per-language precision gating: a gating detector below the bar in some
  languages runs there only in the `full` profile
  (`DetectorSpec::full_profile_in`), its gating report claims say so, and the
  gate lint re-judges the remaining languages. `magic_literal_cluster`
  (Java, Python, TypeScript) and `exit_in_production` (JavaScript,
  TypeScript) are scoped this way instead of being demoted.

### Tier-2 L1–L2 (v1.0 Task 15, part 2)

- Kotlin, C#, C, and C++ now meet the Tier-1 standard for L1 and L2. Every
  supported cell has a positive capability case, an adversarial negative, and
  a corpus sample. Every other cell, L3–L5 included, has a reviewed
  not-applicable or deferred reason.
- Corpus: eight new pinned repositories, two per Tier-2 language (okio,
  koin, Newtonsoft.Json, Serilog, libuv, jq, fmt, leveldb).
- L1 API identity for the Tier-2 grammars (`kotlin_api_identity.rs`,
  `csharp_api_identity.rs`, `c_api_rules.rs`). It covers exits, console
  output, TODOs, evaluation, shell, bind-all, world-writable modes, insecure
  random, certificate and TLS settings, SSH host keys, unsafe deserialization
  (BinaryFormatter, `TypeNameHandling`), XXE, weak crypto, unclosed streams,
  argument asserts, and debugger traps. Also added: Kotlin and C# SQL sinks
  (JDBC, ADO.NET, Entity Framework raw SQL, Dapper), empty catches and
  branches, and dead stores (C `volatile`, address-taken, and reference-bound
  locals and C# `out`/`ref` arguments are skipped).
- L2: clones for C; class metrics for Kotlin, C#, and C++; duplicate
  imports for all four, with `#include` judged per preprocessor branch;
  collection mutation for Kotlin and C# (.NET mutator names; extension
  receivers exempt); naming for Kotlin and C# (.NET design guidelines);
  section dividers for all four; Kotlin Halstead, NPATH, locals, returns, and
  statements; C/C++ locals.
- Deferred on the corpus sample: Tier-2 magic literals (byte layouts and
  specification constants), and Kotlin, C#, and C++ clones (per-type
  overloads, mirror pairs, DSL families). Kotlin and C# `out_parameter` are
  also deferred: their parameter-object writes are designed output buffers.
- Fixes found by the Tier-2 work:
  - C/C++ function symbols were named after their last parameter
    (`uv__io_poll(…, int timeout)` was `timeout`); this re-keys C/C++
    findings.
  - C++ `class` bodies are class symbols, so their methods are no longer
    counted as top-level functions by `god_module`.
  - Kotlin soft-keyword names (`value`, `data`) count as Halstead operands.
  - Bison, yacc, and flex output is generated source.
  - Comment borders framed by `+` or `|` are diagrams, not section dividers.
  - Source roles: .NET `*.Tests` projects, Kotlin `src/<name>Test` source
    sets, and `*Test` class files are tests; a `.h` header with C++ syntax
    is C++.

### Precision Fixes and Tier-1 Extension (v1.0 Task 15, part 1)

- `source_duplicate_detection`: tokenizes function bodies only (signatures,
  generics, `where` clauses, and Python docstrings no longer form clones);
  pairs occurrences only within one build package; skips row tables, handlers
  of different states of one Java enum state machine, and clones among
  locale files. Extended to Go, JavaScript, and TypeScript; Java deferred
  (15/24 on the corpus sample).
- `magic_literal_cluster`: masks block strings in every Tier-1 language
  (ripgrep's raw-string help text), JS/TS regex literals, object and JSX
  attribute values (ESLint `detectObjects: false`), and literal-only lookup
  tables; skips `hashCode` and locale files. Extended to Go, Java,
  JavaScript, and TypeScript.
- `class_structure_metrics`: NOC alone no longer flags abstract bases or
  mixins. Extended to Java, JavaScript, and TypeScript (56/56 on the sample).
- `duplicate_import`: Python `TYPE_CHECKING` imports are type-only, so a
  runtime `__main__` import beside one is not a duplicate. Extended to Python
  and Java.
- `collection_parameter_mutation`: Java and TypeScript require a
  collection-typed parameter on a non-private, non-recursive function
  (`StringBuilder` sinks and `visited` sets dominated the probe). Extended to
  Java and TypeScript; JavaScript and Go deferred with reasons.

### Tier-1 Parity Complete (v1.0 Task 14, part 4)

- `stringly_typed_parameter` for JavaScript (JSDoc types), TypeScript, and
  Java (Rust deferred after 2 self-scan false positives on external string
  kinds); Java `range_for_each_iteration`
  (`IntStream.range(..).forEach`).
- Every Tier-1 cell is now supported, not applicable with a reviewed reason,
  or deferred with the specific fact or precision fix it waits on: 380
  semantic, 14 exact lexical, 31 partial, 160 not applicable, 57 deferred.

### Tier-1 L2 Qualification (v1.0 Task 14, part 3)

- Qualified on every Tier-1 language: `section_divider_comment`;
  `naming_convention` for Go, JavaScript, and
  TypeScript (JS/TS classes in PascalCase, no snake_case functions);
  `escape_hatch_type_density` for TypeScript; `too_many_returns` and
  `too_many_statements` for Python, JavaScript, and TypeScript;
  `too_many_locals` for Python, counting assigned names and loop targets.
- Not extended, with the reason recorded: detectors already below the
  precision bar (`class_structure_metrics`, `collection_parameter_mutation`,
  `duplicate_import`, `magic_literal_cluster`, `source_duplicate_detection`),
  cells whose corpus sample fell below it (`identifier_tersity`,
  `sibling_call_redundancy`), `identifier_verbosity` (type and variant names
  read as verbose locals in our own Rust), and `out_parameter` for Python/JS/TS (rejected
  after a 347-finding probe of designed parameter writes). Rust duplicate
  and function-local imports, Rust collection mutation, Go tersity, JS/TS
  function-local imports, and Java `god_module` are not applicable.
- `source_duplicate_detection` no longer misses clones that start at an
  exported, decorated, or attributed function (33 new Rust and Python
  findings).
- `sibling_call_redundancy` skips test functions.

### Tier-1 L1 Fill (v1.0 Task 14, part 2)

- Java `assert_in_production` (an `assert` on a public method's parameter),
  `empty_catch_block` (PMD `EmptyCatchBlock`), and `empty_conditional_branch`
  for Go and Java.
- `assignment_in_operand` for JavaScript, TypeScript, and Java (a condition
  that is a bare assignment; ESLint `no-cond-assign` default).
- `hardcoded_credential` and `hardcoded_tmp_directory` for JavaScript,
  TypeScript, Go, and Java (`security_literal_rules.rs`).
- `sql_injection` and `unused_assignment` for JavaScript, TypeScript, and
  Java. `unused_assignment` now judges only function locals in every
  language: a field, package variable, or captured variable may be read by a
  call that never names it.
- `no_await_in_loop` is grammar-backed for JavaScript and TypeScript too,
  replacing the lexical rule: `while` loops and early-exit, sleeping, and
  element-dispatch loops are no longer reported, nor are awaits of promises
  the loop already holds. TypeScript `require_atomic_updates` qualified.
- 11 new corpus findings pre-labelled (8 TP, 3 FP); 1 lexical await finding
  in an axios stream reader resolved.

### Reviewed Tier-1 Cell Dispositions (v1.0 Task 14, part 1)

- 89 Tier-1 cells move from `unsupported` to `not_applicable`, each with a
  reviewed reason (`registry_cell_dispositions.rs`): documentation detectors
  on source, Python-only constructs elsewhere, constructs a language lacks
  (`catch`, `eval`, `await`, debugger statements, function-local imports),
  and the conventions recorded in Tasks 9–13.
- 15 cells keep `unsupported` with a specific reason: `dead_code` and
  `orphan_symbol` need cross-file resolution, `churn_complexity_hotspot`
  needs history, and Go `unhandled_termination_in_production` was rejected.
- `language-support.md` lists the not-applicable reasons.

### Python and Rust Dataflow, Literal, and Naming Rules (v1.0 Task 13, part 4)

- `unused_assignment` for Python and Rust (`dead_stores.rs`), with Rust
  format-string captures counted as reads and `#[cfg]`-alternative bindings
  skipped. Its first self-scan found an ignored `--auditor` flag in
  `tooling/r3_a2_hot_path_measure.py`, now removed.
- `sql_injection` for Python (DB-API `execute*`, Django `raw`, SQLAlchemy
  `text` with f-string, `+`, `%`, or `.format` query building) and Rust
  (sqlx, Diesel, rusqlite, and postgres query methods given `format!`).
- `hardcoded_credential` and `hardcoded_tmp_directory` for Rust.
  Environment-variable names and targets that name a credential's location
  (`API_KEY_ENV`) are no longer credentials, and a temp path must be the
  directory or a path under it (`/tmp:rw,..` mount specs are not).
- `naming_convention` for Rust (RFC 430) and Python (PEP 8), skipping
  trait-impl items, Python methods of subclasses, and `ctypes`/`cffi` binding
  modules.
- 2 new corpus findings pre-labelled (1 TP, 1 FP).

### Python and Rust Collection and Optimization Facts (v1.0 Task 13, part 3)

- Python support for 6 L3 detectors on annotated lists:
  `repeated_sort_in_loop`, `sort_for_extremum`, `full_sort_for_top_k`,
  `repeated_collection_traversal`, `hot_path_linear_membership`, and
  `invariant_collection_copy_in_loop`. Python subscripts (`xs[0]`, `xs[-1]`,
  `xs[:k]`, `sorted(xs)[0]`) are selections and `needle in xs` is a membership
  test (`structure_operands.rs`).
- Python `manual_collection_copy_loop` (`range(len(source))` copies) and
  `map_entry_opportunity` (`setdefault`); Rust
  `immutable_string_concatenation_in_loop` (`format!` rebuilding),
  `known_size_preallocation` (`Vec::with_capacity`), and
  `range_for_each_iteration` (`(a..b).for_each`).
- A collection rebound inside a loop is no longer a repeated sort.
- No corpus change; baseline digest only.

### Rust L1 API Identity and Statement Shapes (v1.0 Task 13, part 2)

- Resolved API identity for Rust (`rust_api_identity.rs`): plain, aliased,
  and grouped `use` trees.
- Rust support for 12 L1 detectors: `shell_execution`,
  `console_output_in_production`, `debugger_in_production` (`dbg!`),
  `bind_all_interfaces`, `world_writable_file`, `random_for_security`,
  `request_no_cert_verify`, `ssl_with_bad_defaults`,
  `ssh_no_host_key_verification`, `insecure_cryptography`,
  `empty_conditional_branch`, and `no_await_in_loop`.
- Rust programs (`main.rs`, `build.rs`, `src/bin`, and packages without a
  library target) may print and exit; `exit_in_production` resolves
  `process::exit` through `use`.
- 6 new corpus findings pre-labelled, all false positives (multipart-boundary
  `fastrand`, the RFC 6455 WebSocket SHA-1, an opt-in proc-macro debug dump).

### Python L1 API Identity and Statement Shapes (v1.0 Task 13, part 1)

- Resolved API identity for Python (`python_api_identity.rs`): `import`,
  `import as`, and `from .. import` bindings, with shadow-aware builtins.
- Python support for 8 L1 detectors: `exit_in_production`,
  `console_output_in_production`, `debugger_in_production`,
  `todo_unimplemented_in_production`, `insecure_cryptography`,
  `empty_catch_block`, `empty_conditional_branch`, and `no_await_in_loop`.
- Python program code (`__main__.py`, `#!` scripts, `if __name__ ==
  "__main__":` blocks, and the functions `pyproject.toml` script entry points
  name, one import hop deep) may print and exit.
- `empty_catch_block` reports only broad `except Exception: pass` handlers in
  Python; narrow handlers are the ask-forgiveness idiom and bare `except:`
  stays with `try_except_pass`.
- 8 new corpus findings pre-labelled (7 true positives, 1 false positive).

### JavaScript/TypeScript Collection and Optimization Facts (v1.0 Task 12, part 2)

- JavaScript support for `repeated_sort_in_loop`, `sort_for_extremum`,
  `full_sort_for_top_k`, `repeated_collection_traversal`,
  `hot_path_linear_membership`, `nested_cross_collection_traversal`,
  `cache_miss_opportunity`, `loop_invariant_computation`, and
  `immutable_string_concatenation_in_loop`; JavaScript and TypeScript support
  for `intermediate_collection_materialization`,
  `manual_collection_copy_loop`, and `repeated_format_allocation`.
- JavaScript parameters typed by a JSDoc `@param {T} name` block carry that
  type as their declaration, as TypeScript annotations do.
- JS/TS calls carry their resolved API identity and the expression that
  consumes them (`xs.filter(p).length > 0`).

### JavaScript/TypeScript API Identity (v1.0 Task 12, part 1)

- Resolved API identity for JavaScript and TypeScript (`js_api_identity.rs`):
  ES imports and CommonJS `require` (including destructuring and `node:`
  specifiers), with shadow-aware runtime globals.
- JavaScript and TypeScript support for 14 L1 detectors: `shell_execution`,
  `exit_in_production`, `todo_unimplemented_in_production`,
  `eval_in_production`, `unsafe_deserialization`, `bind_all_interfaces`,
  `world_writable_file`, `random_for_security`, `request_no_cert_verify`,
  `ssl_with_bad_defaults`, `ssh_no_host_key_verification`,
  `xml_xxe_vulnerable`, `insecure_cryptography`, and `resource_not_closed`;
  TypeScript support for `console_output_in_production`,
  `debugger_in_production`, `empty_catch_block`, and
  `empty_conditional_branch`.
- JS/TS programs (`#!` scripts, private or bin-only packages, `bin` sources)
  and build configuration files no longer report console output or process
  exits; this resolves the 4 labelled docs-site and root-script false
  positives. Process-boundary paths match `scripts/`, `bin/`, and `tooling/`
  as path segments, including at the repository root.
- `blocking_io_in_async_context` (Java) also covers lambdas passed to
  operators of unscheduled Reactor and RxJava chains.

### Java Collection, Effect, and Optimization Facts (v1.0 Task 11, part 2)

- Java support for 26 L3–L5 detectors: `repeated_sort_in_loop`,
  `sort_for_extremum`, `full_sort_for_top_k`, `repeated_collection_traversal`,
  `hot_path_linear_membership`, `n_plus_one_query_in_loop`,
  `loop_carried_copy_accumulation`, `nested_cross_collection_traversal`,
  `architectural_layering`, `package_coupling_metrics`,
  `loop_artifact_rewrite`, `latest_only_unbounded_cache`,
  `repeated_parse_scan_serialize`, `blocking_io_in_async_context`,
  `per_item_external_io`, `repeated_expensive_initialization`,
  `request_path_repository_scan`, `cache_miss_opportunity`,
  `repeated_format_allocation`, `manual_collection_copy_loop`,
  `eager_fallback_computation`, `intermediate_collection_materialization`,
  `loop_invariant_computation`, `known_size_preallocation`,
  `bulk_collection_extension`, and `map_entry_opportunity`; Go support for
  `latest_only_unbounded_cache` (`append`, `cache[len(cache)-1]`, reslicing).
- The structure index records each Java call's resolved identity, each Java
  local's declared type, and the lambdas that run on the shared fork-join
  pool; Java imports resolve to source files by package path.
- Java local variable symbols are named by their declarator
  (`List<String> names = new ArrayList<>()` declared `ArrayList`).
- `nested_cross_collection_traversal` no longer reports an inner collection
  assigned inside the outer loop (it is per element).

### Java API Identity (v1.0 Task 11, part 1)

- Resolved API identity for Java (`java_api_identity.rs`): type names resolve
  through single-type, static, and wildcard imports and `java.lang`, and
  receivers through declared variable types (`var` included) and JDK return
  types, so `rt.exec(..)` after `Runtime rt = Runtime.getRuntime()` is
  `java.lang.Runtime.exec`. A class the file declares shadows implicit
  bindings.
- Java support for 15 L1 detectors: `shell_execution`, `exit_in_production`,
  `todo_unimplemented_in_production`, `console_output_in_production`,
  `eval_in_production`, `unsafe_deserialization`, `bind_all_interfaces`,
  `world_writable_file`, `random_for_security`, `request_no_cert_verify`,
  `ssl_with_bad_defaults`, `ssh_no_host_key_verification`,
  `xml_xxe_vulnerable`, `insecure_cryptography`, and `resource_not_closed`,
  each with Java positive and adversarial negative capability cases. PMD
  semantics where a rule exists (`DoNotTerminateVM`, `SystemPrintln`,
  `CloseResource`).
- Corpus (jsoup, gson): 35 TODO comments, 2 library stderr warnings, and 1
  `java.util.Random` MIME boundary (labelled false positive); no XXE report
  for a transformer serializing an in-memory DOM.

### Go Collection, Effect, and Optimization Facts (v1.0 Task 10, part 2)

- Go support for 18 L3–L5 detectors: `repeated_sort_in_loop`,
  `sort_for_extremum`, `full_sort_for_top_k`, `repeated_collection_traversal`,
  `hot_path_linear_membership`, `n_plus_one_query_in_loop`,
  `nested_cross_collection_traversal`, `loop_artifact_rewrite`,
  `repeated_parse_scan_serialize`, `per_item_external_io`,
  `repeated_expensive_initialization`, `request_path_repository_scan`,
  `cache_miss_opportunity`, `repeated_format_allocation`,
  `loop_invariant_regex_compilation`, `loop_invariant_computation`,
  `bulk_collection_extension`, and `manual_collection_copy_loop`.
- The structure index records each Go call's resolved API identity, every Go
  import spec (grouped imports no longer collapse to the first), Go index and
  slice expressions, and the switch subject of each Go case arm.
- Go standard-library collection functions are read as methods on their
  first argument (`sort.Ints`, `slices.Contains`, `slices.ContainsFunc`); a Go
  call that passes a slice otherwise may mutate it. Go effects are classified
  by resolved identity.
- `repeated_format_allocation` and `loop_invariant_computation` no longer
  report a call guarded by a switch on, or an equality test of, the key of a
  loop over a map: it runs at most once per loop.
- Go topology: an import under the module path of the file's nearest
  `go.mod` resolves to its package directory, so `architectural_layering`
  and `package_coupling_metrics` support Go.
- `package_coupling_metrics` no longer reports a package with fewer than two
  coupling edges (all four labelled corpus false positives).

### Go API Identity (v1.0 Task 10, part 1)

- New shared fact: resolved API identity (`api_identity.rs`). A call's
  callee, or a composite literal's type, is resolved through the file's
  import bindings to a module-qualified name such as `os/exec.Command`, so an
  aliased import cannot hide a call and a value named like a package cannot
  fake one. Go is resolved first.
- Go support for 11 L1 detectors: `shell_execution`, `exit_in_production`,
  `todo_unimplemented_in_production`, `console_output_in_production`,
  `bind_all_interfaces`, `world_writable_file`, `random_for_security`,
  `request_no_cert_verify`, `ssl_with_bad_defaults`,
  `ssh_no_host_key_verification`, and `resource_not_closed`, each with Go
  positive and adversarial negative capability cases. The rules follow gosec
  where one exists (G102, G106, G204, G301/G302/G306, G402, G404).
- Go `panic` is not claimed by `unhandled_termination_in_production`: every
  corpus site guarded an API contract.
- `console_output_in_production` demoted to `full`: with the Go finding the
  sample reached 10, and the JavaScript docs-site and root build scripts
  (`www/`, `mm.mjs`) put it below the bar. Catalog: 52 gating, 55 full.

### Precision Gating

- The detector architecture contract now enforces the 90% precision bar: a
  gating detector that is `below_bar` overall or in any language fails the
  lint. It reads the committed snapshot `eval/ecosystem/precision.json`.
- `unhandled_termination_in_production` demoted to `full`: 0 of 8
  corroborated Rust samples were true positives (idiomatic contract panics and
  `unreachable!()`).
- Second-model pass completed over all live samples; 10 detectors meet the
  bar. `detector-promotion.md` lists each gating detector's standing.
- `model_review.py run` skips findings the model already checked and copies
  their verdicts to the output, so a resumed run re-sends nothing and
  `labels.py checks` keeps the earlier checks.
- Fixed: per-language standings counted corroborated labels as unverified.
- Fixed: the detector architecture lint did not see detectors declared in a
  `FindingText` constant (`class_structure_metrics`, `out_parameter`,
  `collection_parameter_mutation`) and failed.
- The Rust `#[cfg(test)]` module-graph parser moved from `source_discovery.rs`
  to its own `rust_test_modules.rs`.
- `source_duplicate_detection` no longer reports a clone whose occurrences
  differ in more distinct bindings than the `too_many_parameters` budget (the
  extraction would need that many parameters); names declared inside the
  clone do not count. New `differing_bindings` evidence.
- `source_duplicate_detection` demoted to `full`: 38/43 (88%) after that fix.
  The default catalog is now 53 gating and 54 full-only.

### Task 7 Follow-ups
- Path exemptions are no longer built in. EA's own exemptions for detector
  sources and tooling scripts moved to the repository's `auditor.toml`, under
  the new experimental `[exclusions.<name>]` section (`paths`, `detectors`).
- A Rust module declared `#[cfg(test)] mod name;` is test code in its own
  file, along with the modules it declares.

### Dispute Review Fixes
- `npath_complexity` now matches PMD on every Java function the oracle
  disputed. Conditions split into true and false outcomes, a labeled `break`
  rejoins after its labeled statement, each case label is a path (with
  fall-through into the next group), and boolean values outside conditions
  count.
- `cognitive_complexity` no longer scores `return name;` as a labeled jump.
  It detects Java and Python recursion and counts recursion once per
  function, as the whitepaper specifies.
- `source_duplicate_detection` reports clones that can reasonably be
  extracted. Parameter lists, same-name forwarding keyword arguments, and
  literal-only argument lists are not tokenized, and clones pairing async
  functions with their sync twins are not reported.
- `scripts/` and `tools/` directories are tooling at any depth. Files named
  `*Benchmark` take the Benchmark role.
- `naming_convention` exempts `static final` mutable collections, arrays,
  builders, atomics, and loggers (Google Java Style §5.2.4).
  `magic_literal_cluster` skips Python docstrings, and
  `repeated_expensive_initialization` skips constructors built from the loop
  variable.
- `duplicate_import` no longer reports repeated CommonJS member requires
  (`require('./utils').methods`).
- All 47 disputed pre-labels are resolved: the fixes removed 19 and the rest
  were reviewed and confirmed human-final. 7 detectors meet the precision
  bar, and the oracles agree with 582 of 585 checks. The live PMD donor test
  passes against the locked 7.27.0-SNAPSHOT build.

### Baseline Precision Measurement
- Pre-labelled 1,303 corpus findings across 50 detectors and published
  `docs/reference/detector-precision.md`. All verdicts are model pre-labels
  pending human confirmation. Sampled precision rose from 68% to 81%, and
  corpus findings fell from 2,187 to 1,774.
- Added `labels.py confirm` to accept reviewed pre-labels as final human
  verdicts. The precision report now also shows pre-label precision. Stale
  labels no longer fill a sampling bucket.

### Label Corroboration
- Labels gain an optional `checks` list and a `corroborated` status. The
  status is set when an independent check agrees with the pre-label and none
  contradicts it. A disputed pre-label stays `pre_label`.
  `labels.py checks FILE --source oracle:TOOL|model:ID` records checks, and a
  re-run from the same source replaces its earlier checks.
- Added `tooling/ecosystem/oracles.py`. It provisions pinned reference tools
  under `target/oracles/`: lizard, ruff, complexipy, rust-code-analysis,
  gocognit, errcheck, goconst, ESLint with sonarjs, jscpd, and PMD. It
  compares their facts with labelled findings by file, line, function, and
  value. One oracle covers each detector and language.
- Added `tooling/ecosystem/model_review.py`. It asks a second, free model
  for blind labels through a sandboxed `opencode run`: no tools, no
  instruction files, and no view of the first verdict. It records them as
  `model:` checks. A model cannot corroborate its own pre-labels.
- A detector meets the precision bar only when it holds even if every
  uncorroborated pre-label turned out false. The new `unverified` standing
  means the bar depends on labels nobody has checked yet. This stops
  corroboration that happens to cover mostly true positives from inflating
  precision.
- First pass: 610 oracle checks and 848 second-model verdicts on live labels
  corroborate 583 pre-labels. `halstead_information_density`, `large_file`,
  and `naming_convention` meet the bar. `assert_in_production`,
  `function_local_import`, and `identifier_stutter` fall below it. 215
  disputed pre-labels wait for human review. The oracles show that
  `cognitive_complexity` departs from the Sonar specification and that Java
  `npath_complexity` diverges from PMD; neither is fixed yet.
- Split the labelling tool by responsibility: `label_store.py` (label files
  and validation), `label_workflow.py` (sampling and verdict recording),
  `label_precision.py` (standings), and the `labels.py` CLI, whose commands
  are unchanged.

### Convention-Based Detector Fixes
- `cognitive_complexity` now follows the Sonar specification: one increment
  per `switch`/`match`, no nesting credit for `else if`, one per run of like
  boolean operators, and it fires above 15 rather than at 15. Python
  `except`, Java enhanced `for`, and Java/Go bare `else` are counted.
  JavaScript `function` expressions are scored as their own functions, like
  arrow functions.
- `npath_complexity` matches PMD: paths that return, throw, or raise add
  instead of multiplying, `break`/`continue` rejoin after their loop, `&&`/`||`
  conditions and ternaries add paths, brace-less branches and Java `else if`
  count, and `catch` handlers do not.
- `assert_in_production` is Python only and skips type-narrowing asserts.
- `function_local_import` exempts `try/except ImportError` guards,
  `TYPE_CHECKING` blocks, and a reason comment beside the import.
- `identifier_stutter` reports public Go and Rust items that repeat their
  module name instead of locals that repeat their function's words.
- `out_parameter` reports writes through a parameter's field or element, not
  rebinding the parameter, and exempts owner types and enum State handlers.
- `go_errcheck` ignores returned, assigned, and tested results.
  `too_many_parameters` skips `@overload` stubs. `blocking_io_in_async_context`
  skips tooling files.
- Role directories with a leading `_` (`_examples/`) take their role, and
  `.eaignore` files (gitignore syntax) exclude paths from the audit.
- Each decision and its source is documented in the detector reference. On
  the corpus, 6 detectors now meet the precision bar and disputed pre-labels
  fell from 215 to 47.
- The JavaScript/TypeScript `function_complexity` oracle is
  rust-code-analysis; lizard mis-spanned TypeScript functions.
  `labels.py sample` resets a label whose finding moved to another site.
- The self-gating baseline is rekeyed to the new analysis contract digest,
  with resolved entries pruned. One churn hotspot,
  `tooling/ecosystem/label_workflow.py`, is accepted pending the Task 8
  review of the quartile rule: each file split moves the cutoff onto the
  next file.

### Detector Precision Fixes
- `unreachable_code`: a Python `if/elif` chain without `else` is no longer
  treated as exhaustive. A generator-marker `yield` after `raise`, and
  `#[cfg(..)]`-gated returns, no longer count as dead code.
- `constant_condition`: `for (; true; ..)` is accepted as an infinite loop.
- `duplicate_import`: TypeScript `import type` and namespace imports are kept
  apart from value and named imports.
- `go_repeated_string_literal`: quotes inside raw strings, struct tags,
  comments, and rune literals are ignored.
- `stale_link_reference` and `stale_section_anchor`: rustdoc intra-doc links,
  template placeholders, link titles, code spans, fenced code (including
  fences inside list items), extensionless `.md`/`.mdx` doc-site links,
  slug-routed pages, GitHub heading slugs, `{#id}` ids, and HTML anchors now
  resolve correctly.
- `section_divider_comment`: needs a run of three identical rule characters;
  Rust attributes and `quote!` interpolations are not comments.
- `collection_parameter_mutation`: a consumed result of a Python
  `None`-returning mutator (`opts = options.update(..)`) is a copy, not a
  mutation.
- `architectural_layering`: self-imports are no longer graph edges.
- `nested_quadratic_iteration`: `range(..)` has no collection identity.
- `orphan_symbol` and `dead_code`: trait-impl associated items,
  `#[global_allocator]` statics, and `#[allow(dead_code)]` are honoured.
- `console_output_in_production`: `bin/`, `scripts/`, `sandbox/`,
  `examples/`, fixture directories, and gulpfiles count as tooling.
- `too_many_parameters`: JS `function` expression callbacks and TypeScript
  function-type parameters are not credited to the enclosing function.
- `halstead_information_density`: volume alone needs difficulty of at least
  15. Julia operators are now counted.
- `class_structure_metrics`: depth alone no longer flags a method-less leaf.
- `magic_literal_cluster` and the complexity metrics skip Rust test functions
  in `src/`. `magic_literal_cluster` also ignores keyword-parameter defaults.
- `naming_convention`: Java `serialVersionUID` is exempt.

### Precision Labelling
- Added `tooling/ecosystem/labels.py` with these commands:
  - `sample`: seeded samples of at most 30 findings per detector and
    language, round-robin across repositories; top-ups never redraw a
    labelled finding;
  - `context`: samples with finding fields and source excerpts, as JSON
    Lines for a human or model labeller;
  - `import`: apply verdicts; model verdicts stay `pre_label`, and only a
    `human:` labeller can make one `final`;
  - `precision`: per-detector precision from final labels against the
    90% / 10-label gating bar, with stale labels excluded.
- Label files (`eval/ecosystem/labels/<detector>.json`) follow the internal
  `ecosystem-labels.schema.json` and key on finding-ID v3.

### Ecosystem Runner
- Added `tooling/ecosystem/run.py` with these commands:
  - `fetch`: fetch each corpus repository by exact commit;
  - `scan`: per-detector, per-language, and per-repository summaries;
  - `diff`: new, resolved, re-keyed, and unchanged findings;
  - `compare`: build two revisions and diff their corpus scans.
- Added the opt-in `Ecosystem` workflow. The full corpus scans in about 40 s
  in a release build.

### Go Signature Parameters
- Go parameter symbols now come only from a function or method's own
  parameter list. Results, function types in signatures, and closure
  parameters reuse the same node kinds and were counted as parameters, so
  `func SetHeader(key, value string) func(http.Handler) http.Handler` was
  reported with 6 parameters. The corpus scan found this; the fix removes
  22 false `too_many_parameters` findings from chi and cobra.

### Loop Collection Identity
- Algorithmic loop facts took a free-function wrapper's name as the
  collection, so two loops over `sorted(a)` and `sorted(b)` looked like the
  same collection to `nested_quadratic_iteration`. Transparent wrappers
  (`sorted`, `reversed`, `list`, `tuple`, `set`, `frozenset`, `enumerate`,
  `iter`) now resolve to their first argument. A wrapper around a composite
  (`set(a) | set(b)`) has no single identity.

### Deterministic Churn
- Git churn (`churn_complexity_hotspot`) previously used
  `git log --all --since "14 days ago"`. It now covers commits reachable from
  `HEAD` within 14 days of `HEAD`'s commit time. The old wall-clock window and
  all-refs walk made one commit's scan change from day to day and between
  clones, so the gate failed overnight with no code change.

### Ecosystem Corpus
- Added `eval/ecosystem/manifest.json` and
  `contracts/ecosystem-corpus.schema.json` (internal). The manifest pins 12
  permissively licensed repositories at release-tag commits, two per Tier-1
  language, for detector precision measurement. A stdlib validation test runs
  in CI.

### Finding-ID v3 Freeze
- Finding titles must be `&'static str`. `Finding::builder` and the shared
  constructors reject formatted titles at compile time.
- `dead_code` used a formatted title (`Unreferenced <kind> \`<name>\``). Its
  title is now the static "Unreferenced symbol", and the kind and name moved
  to the message and evidence. `dead_code` finding IDs change once.
- Added a golden-ID test that pins 321 finding IDs across every detector's
  supported language arms (`crates/auditor-detectors/testdata/finding-ids-v3.tsv`).
  Any identity change now fails CI.

### Go Identity And Parameters
- Go method findings anchor on `Receiver::Method`, using the receiver's base
  type (pointer and type parameters dropped), so same-named methods on
  different receivers no longer share an anchor. Go finding IDs inside
  methods change once.
- Go semantic facts record one parameter symbol per name (`a, b int` is two
  parameters), record variadic parameters, and no longer count the method
  receiver. `too_many_parameters` previously undercounted grouped Go
  parameters and counted the receiver.

### Stability Policy
- Added `docs/reference/stability.md`, which classifies every CLI command,
  artifact, config surface, MCP tool, and contract schema as stable,
  experimental, or internal and states the versioning policy. A contract test
  fails when a schema is unclassified.
- CLI help marks Layer 6 commands `[experimental]` and donor commands
  `[internal]`; every MCP tool description starts with `Experimental:`.

### Fixed
- Review agenda planning no longer plans finding-free capability-limitation
  candidates as `shared_root_cause` cases. No template can instantiate them, so
  with `graph-analysis` any `missing_input` capability failed the review stage
  with `TriggerMismatch`; they are now suppressed as
  `unsupported_evidence_neighborhood`.
- The detector architecture lint recognises the `finding!` macro and the
  lexical constructor, and the workspace is clippy-clean, so the CI test,
  architecture, and clippy steps pass again.

## 0.9.19 - EA-041 Stable Finding Identity

### Finding-ID v3
- Finding IDs no longer hash line numbers. A scan-owned anchor resolver binds
  each finding to its innermost enclosing declaration (qualified path; Rust
  methods qualified by `impl` type) or a normalized line digest, adds a
  line-content subject for statement-level findings, and assigns occurrence
  ordinals. Unrelated edits that shift lines no longer re-key findings.
- Clone classes, dependency cycles, layer edges, packages, and repeated Go
  literals use path-independent structural anchors. The orphan-symbol,
  naming-convention, and package-coupling titles are static; names, zones,
  and limits moved to messages and evidence.
- Credential findings key on the assigned name, so secret-bearing lines are
  never hashed into identity.
- `FINDING_ID_VERSION` is 3. Reports and baselines from earlier versions are
  rejected; use `baseline migrate`.

### Baselines, Gates, And SARIF
- Baseline v2 entries record title, message, and identity. Comparison carries
  accepted findings across renamed anchors, moved files, and shifted ordinals
  on unique matches only; carried pairs appear in the report baseline
  envelope (schema 2) and gate result (schema 2) and are not new.
- Added `baseline rekey` and `baseline migrate`.
- SARIF results carry `partialFingerprints` (`engineeringAuditor/v3`,
  `primaryLocationLineHash`) set to the finding ID.

### Verification
- Every detector's capability repository keeps identical IDs under
  line-shifting perturbations; a self-scan reproduction that churned 57 of 181
  findings now churns none.

## 0.9.18 - Layer 6 v2 Native Review Pipeline

### Evidence-Constrained Review
- Added the v2 case lifecycle for reviewer, challenger, response, ensemble,
  comparison, portfolio, disposition, and read-only escalation flows, with
  bounded evidence packets, deterministic probes, host-owned finalization, and
  offline verification.
- Replaced model-facing raw JSON and strict-output/text fallbacks with
  provider-native task tools, deterministic Markdown context and corrections,
  append-only native ledgers, explicit revision tools, and lossless transcript
  rendering.
- Added the shared typed Markdown renderer, provider-free case planning and
  inspection, lifecycle evaluation corpus/configuration, deterministic mock
  review (including case-kind-aware shadow-template gaps), live-evaluation
  tooling, and v2-only CLI/MCP/report surfaces.

### Release Evidence And Operations
- The release line is gated by the immutable adapter-version-43 16-run
  anonymous lifecycle evidence and the Spec 17 ensemble evaluation artifacts.
- A post-attribution binary-identity refresh remains an explicitly tracked
  anonymous-route availability follow-up. Its pre-semantic route failures are
  not provider-quality evidence and do not invalidate the immutable gate; see
  `docs/known-gaps.md`.

## 0.9.17 - EA-039 Finding-ID Source-Request Resolution

### Source-Excerpt Type System (EA-039 Part 2 Closeout)
- Added `SourceExcerptKind` enum (`Symbol` / `Finding`) with
  `#[serde(rename_all = "snake_case")]` to `SourceExcerpt`. The kind makes the
  excerpt id's namespace explicit at the type level.
- Renamed `SourceExcerpt.symbol_id` to `SourceExcerpt.id` (honesty rename;
  the field is no longer always a symbol id). `SourceRequest.symbol_id` wire
  field is unchanged.
- `read_symbol` sets `kind: SourceExcerptKind::Symbol`.

### Finding-ID Resolution
- `read_source_excerpt_for_finding` fully rewritten: takes
  `(finding_id, relative_path, line)`, looks up the `MapFile` by relative
  path, enforces digest parity (`StaleSourceSnapshot` on mismatch), reads a
  bounded ±2/+8 line window, enforces per-excerpt `max_excerpt_bytes` clamp,
  and constructs the id as `finding-excerpt:<path>:<start>-<end>`. Dead
  `_byte_start` computation deleted.
- `resolve_source_requests` now accepts non-`symbol:` prefixed requests:
  finding IDs (`EA-<hex16>`) are looked up in `brief.findings` and resolved
  via the bounded source-window path. The existing `symbol:` branch is
  unchanged.
- Egress provenance format updated to `repository-source:<path>:<id>`.
- Digest computation uses `excerpt.id` instead of `excerpt.symbol_id`.

### Documentation
- `docs/reference/report-contract.md`: new "Engine-Resolved Evidence Refs"
  subsection documenting the three evidence-ref kinds (`symbol:`,
  `EA-<hex16>`, `audit-artifact:`) and their resolution semantics.
- `docs/known-gaps.md`: new "Finding-ID Source-Request Resolution" section
  documenting the engine's finding-id -> `SourceExcerpt` resolution and the
  `SourceExcerptKind` enum.
- `docs/v1/plans/v0.9.16-human-digest-format.md`: fixed two stale "SHA-256"
  references to `stable_digest_bytes (FNV-1a 64-bit)`.

### Tests
- 5 new tests: `source_excerpt_kind_serializes_round_trip`,
  `source_request_finding_id_resolves_to_excerpt`,
  `source_request_finding_id_excerpt_kind_is_finding`,
  `source_request_finding_id_with_stale_source_returns_error`,
  `source_request_finding_id_excerpt_over_max_excerpt_bytes`.
- All 404 workspace tests pass; `cargo fmt` and `cargo clippy` clean.

## 0.9.15 - R3-A2 Hot-Path Unblock And Capability-Execution Integrity

### Pre-Analysis Scoping
- Added `ScopeFilter` to `auditor_detectors::source_discovery` and threaded
  `request.scope` into `analyze_repository_run`. A `ScanScope::Changed`
  invocation now prunes source discovery to the requested paths before any
  detector runs, so `scanned_files` is bounded by the scope and not the whole
  repository. Previously a two-file changed scope walked the entire repo and
  reported `scanned_files` equal to the full file count (the downstream R3-A2
  dossier measured ~18 s on a 2,481-file repo where Python finished in ~150 ms).
- `ScanScope::All` is unchanged; `discover_sources` and the existing public API
  are backward-compatible.

### Capability-Execution Integrity
- `RepositoryMetadata` detectors (`historical_phase_validator`,
  `tooling_overlap`, graph-only detectors when supplied with their required
  graph/co-edit inputs, etc.) now report `capability_execution.status =
  "executed"` when any eligible file was visible, instead of `not_applicable`.
  The report validator's `validate_execution_status` accepts the new shape
  (`analyzed == 0` with `not_applicable > 0`).
- Fixes the v0.9.14 graph-enabled full-scan abort
  `finding references a detector that was not executed: historical_phase_validator`
  that prevented the v0.9.14 candidate from replacing the v0.8.11 pass-close pin.

### R3-A2 Contract And Measurement
- Added an executable CLI contract test
  (`r3_a2_changed_scope_bounds_scanned_files_and_validates_with_graph_inputs`,
  `crates/auditor-cli/src/main.rs`, gated on `graph-analysis`) that asserts
  `scope == "changed"`, `scanned_files == 2` (bounded subset), every detector
  has a `capability_execution`, `historical_phase_validator` is `executed`, the
  report validates, and consecutive runs are byte-identical.
- Added `tooling/r3_a2_hot_path_measure.py` for repeatable scoped-vs-full
  latency measurement and `scanned_files` bounding verification.

## 0.9.14 - Live Provider Gate And Tool-Mode Repair

### Provider Qualification And Dispatch
- Added a provider-native `noop` capability probe after strict structured-output
  qualification. Qualification remains valid when the optional tool probe fails,
  while `tools_supported` controls assessment-mode promotion per target. The
  nonce and tool probes each have a bounded 512-token response allowance; this
  does not reduce the separate route or review-stage output budgets.
- Promoted tool-qualified OpenAI Responses, Anthropic, and OpenCode targets to
  the bounded assessment tool vocabulary while preserving strict JSON for later
  stages and unqualified targets.

### Bounded Repair And Evidence
- Preserved failed provider-native tool blocks for one `:repair-1` re-emission.
  Tool repair closes the vocabulary to assessment emission plus `noop`, forbids
  new source requests, and rejects semantically incomplete exact-once question
  coverage. Tool and strict repairs share route budgets, record mode plus repair
  count, and never exceed one repair per shard.
- Normalized `emit_atomic_assessment` and `lookup_symbol` calls into the existing
  assessment contract without adding schema-forbidden diagnostic fields.
- Added transcript mode/repair evidence and reconciled engineering-review v1
  with partial reviews and the additive v0.9.12-v0.9.14 metadata.

### Operator Gate
- Added `tooling/live_provider/run_live_anon_gate.py`, an explicit fail-closed
  anonymous OpenCode gate covering strict plus tool qualification, bounded
  source requests, repair cardinality, tool-mode completion, and byte-identical
  Markdown sidecars across consecutive runs.
- Exercised the gate against the live anonymous endpoint. Nemotron 3 Ultra Free
  and North Mini Code Free passed strict plus `noop` qualification, including
  the question-ID-bearing tool contract, but the gate correctly rejected their
  incomplete shard coverage. The retired `hy3-free` route now rejects anonymous
  authentication; credentialed Mistral remains unqualified in an environment
  without a provisioned key.

## 0.8.11 - Distribution And Test-Lane Closeout

### Public Test Contract
- Made the public workspace all-feature suite hermetic by classifying the 21
  executable donor parity groups as explicit provisioned integration tests.
  Donor status/disposition, adapter, capability, graph, and unit tests continue
  to execute on ordinary hosted runners.
- Kept live parity strict: the explicit lane executes every provisioned group
  serially with both donor and graph features, and missing tools, checkouts,
  snapshot agreement, output, or positives remain hard failures.

### Distribution Boundary
- Made hosted CI test the complete all-feature workspace from a clean checkout
  and made the self-hosted lane preserve its provisioned ignored donor
  checkouts.
- Added a tracked-only export qualification contract and reconciled the v0.8
  release boundary without changing detector semantics or report contracts.

### Qualification
- Passed 195 hermetic all-feature detector tests plus all 21 explicitly invoked
  live parity groups across the 12 mapped executable donors.
- Repeated 185-file full scans are byte-identical at 133 findings and roughly
  125 MiB peak RSS. The reviewed gating set is 78: the prior 76 plus two
  legitimate crate-root churn/complexity hotspots created by the v0.8.10
  implementation history. No v0.8.11-owned file has a finding.
- A staged tracked-only export passes the all-feature workspace suite, Clippy,
  architecture/documentation gates, donor policy without donor checkouts, a
  complete full scan, and the zero-new baseline gate. Hosted CI now fetches
  full history so VCS-dependent detectors are not silently deactivated by a
  shallow checkout.

## 0.8.10 - Deterministic Core And Evidence Freeze

### Report And Evidence Contracts
- Replaced report v3 with report v4 and evidence graph v1 with graph v2. Reports
  now carry typed file/detector capability metadata, finding provenance,
  analysis coverage, digest-bound analysis inputs, graph completeness, and a
  supporting fact or measurement for every finding.
- Added standalone baseline v1 with explicit report/semantic/graph/finding/role
  identity and a nonempty review reason per accepted finding. Report-shaped
  baseline fixtures and incompatible identities fail closed.
- Replaced ad hoc report parsing and serialization with structured JSON owners,
  checked-in schemas, deterministic ordering, and bounded CLI/report modules
  shared by the CLI and MCP adapter.

### Lifecycle And Precision
- Enforced release of all five phase-scoped repository indexes after their last
  registered owner and retained A/B/A sequential-scan isolation coverage.
- Preserved exact fact spans only when detector evidence supplies one; other
  findings explicitly declare line or repository precision without fabricated
  columns. Evidence graphs store digests and keys rather than raw source.
- Bound authoritative repo-graph and co-edit content into analysis identity
  while keeping reviewed baseline artifacts outside semantic analysis identity.

### Repository Gate
- Added a tracked reviewed-debt baseline and CI zero-new gate. Baselines cannot
  accept a detector bug or false-positive mechanism.
- Split pass-owned report and CLI hotspots until the full self-audit reported
  zero findings in new v0.8.10 implementation owners. Declarative Rust `json!`
  and struct field mappings are no longer mislabeled as behavioral source
  clones.

### Real-Repository Precision
- Resolved Markdown links relative to their referring document and reused the
  same parsed target for file and anchor validation.
- Required read-to-write value lineage plus a loop-invariant destination for
  whole-artifact rewrite findings, and rejected parent/child collection walks
  from pairwise quadratic classification.
- Passed all 22 serial live donor/status groups across 12 mapped executables.
  A locked 156-file public donor scan emits 348 reviewed candidates; a
  2,422-file untracked full scan emits 631 in 1m52s at 729,700 KiB peak RSS.
- Refreshed the standalone reviewed baseline to 76 gating findings. The full
  185-file self-audit emits 131 reviewed candidates with no pass-created
  finding in report/CLI/MCP or changed detector/support owners.

## 0.8.9 - Language Coverage, Cost Models, And Promotion

### Typed Algorithmic Cost
- Added source-spanned constant, linear, logarithmic, sort, repeated-call,
  copy/allocation, and unknown terms with deterministic sum, maximum, and
  product composition for every Layer 3 fact.
- Added full-only `loop_carried_copy_accumulation`,
  `invariant_collection_copy_in_loop`, `repeated_recursive_subproblem`, and
  `nested_cross_collection_traversal` with strict ownership, mutation,
  feasible-path, cardinality, and Cartesian-output negatives.

### Language And Profile Qualification
- Expanded proven generic file/metric and managed-loop arms with real
  grammar-specific capability repositories; unsupported cells now carry
  family-specific missing-capability reasons in the generated reference.
- Promoted `duplicate_import`, `out_parameter`, `excessive_nesting_depth`, and
  `unreachable_code` to gating after exact live donor and repository review.
  Every retained full-only owner has an explicit typed risk disposition.

### Precision And Repository Review
- Passed all 22 serial donor parity/status groups across all 12 mapped live
  donors. A locked public donor scan and a 2,421-file untracked scan found no
  changed-owner false-positive mechanism.
- Refactored touched cost, evidence, dispatch, and support-classification code
  until the self-audit reported zero findings in v0.8.9 implementation owners.

## 0.8.8 - Layer 5 Optimization Proofs

### Typed Optimization Facts
- Replaced the line-oriented performance cache with one scan-scoped
  `OptimizationIndex` derived from structure and algorithmic facts. Every fact
  carries explicit invariance, purity, mutation, ordering, failure, receiver,
  size, and result-use evidence.
- Added full-only `loop_invariant_computation`, `known_size_preallocation`,
  `bulk_collection_extension`, and `map_entry_opportunity` owners.
- Split flow, API semantics, collection semantics, syntax helpers, and fact
  collection into bounded findings-free modules; detector-owned constructors
  remain uniform.

### Language And Donor Qualification
- Added proof-backed semantic optimization arms across Rust, Python,
  JavaScript, TypeScript, Go, Java, and Kotlin. Unsafe alias, side-effect,
  nested-control, coercion, and failure variants fail closed.
- Added strict live Ruff PERF402, Pylint `consider-using-generator`,
  GolangCI-Lint `prealloc`, Detekt `SpreadOperator`, and Clippy
  `regex_creation_in_loops` overlap cases. All 17 serial live donor groups pass.

### Precision And Repository Validation
- Added executable positive, adversarial negative, profile, and per-language
  boundaries for all 103 default detectors and all 1,545 language cells.
- Reviewed every Layer 5 candidate from a 2,421-file external scan. The sole
  candidate was an enclosing-call format false positive; the real source shape
  is now a negative regression and the affected crate reports zero Layer 5
  findings.
- Split AST field normalization and registry metadata into adjacent owner
  modules. The 165-file self-audit reports no findings in v0.8.8-owned files.

## 0.8.7 - Layer 4 Systems And Architecture

### Typed Effects And Topology
- Added one compact scan-scoped `SystemsIndex` for typed I/O, network, parse,
  serialization, cache, initialization, state-build, async, request-path, and
  value-lineage facts.
- Replaced path-inferred layering with explicit collectors and resolved import,
  imported-symbol, inheritance, and re-export edges. Incomplete local topology
  fails closed and carries completeness/provenance evidence.
- Added full-only `blocking_io_in_async_context`, `per_item_external_io`,
  `repeated_expensive_initialization`, and `request_path_repository_scan`.

### Language And Donor Qualification
- Added semantic Rust, Python, JavaScript, and TypeScript capability boundaries
  for the shared systems/effect owners and architecture topology.
- Added exact live Import Linter 2.13 forbidden-layer and Dependency Cruiser
  18.1.0 cycle parity.
- Provisioned Ruff 0.15.20 and Pylint 4.1.0-dev0 and promoted their C901
  complexity and nested-block mappings to strict live parity.
- Built the locked PMD 7.27.0-SNAPSHOT checkout against a repo-local Java 21
  runtime and added exact native `AvoidReassigningParameters` parity.
- Reduced the typed donor status to 12 live mapped donors, no unavailable
  mapped donors, and two explicit non-parity references (Semgrep and Deptrac).

### Qualification And Resource Lifecycle
- Added exact positive, semantic-negative, language-boundary, repository
  integration, and live-donor tests for every new owner. The all-feature serial
  detector gate passes 203 tests, including all 12 mapped live donors.
- Split effect classification, extraction, and topology construction into
  findings-free support modules while retaining one typed systems index and one
  finding constructor per detector owner.
- Released the algorithmic index after its final owner and retained the existing
  early-release lifecycle for complexity, performance, systems, and structure
  indexes. Changed-range filtering no longer allocates a range vector per
  finding.
- Calibrated the four new effect owners on a 2,421-file external repository.
  Eight invalid call/loop/request-path classifications became semantic-negative
  regressions; the remaining five Layer 4 cycle findings were verified against
  bidirectional source imports.
- The 157-file all-feature self-scan completes in 12.2 seconds at 110,756 KiB
  peak RSS and emits 169 maintained review candidates, with no findings in
  v0.8.7-owned implementation files.

## 0.8.6 - Layer 3 Algorithmic Semantics

### Typed Cost Facts
- Added one compact `AlgorithmicIndex` derived from the resolution-aware
  structure index. It proves loop dependence, collection shape and cardinality,
  alias-aware mutation, selection ownership, callback effects, and repository
  query dependence without retaining another source or AST copy.
- Migrated all six existing Layer 3 owners off line-oriented performance
  heuristics and added full-only `full_sort_for_top_k`. Extremum and top-k
  selection now have disjoint `k = 1` and `k > 1` ownership.
- Split fact orchestration, structure navigation, mutation/effect proof, and
  semantic classification into bounded findings-free modules. Detector owners
  retain their uniform finding constructors and typed evidence contracts.

### Precision And Verification
- Added positive and semantic-negative Rust capability cases plus executable
  TypeScript boundaries for all seven owners. Mutation, aliases, comparator
  ordering, unknown callback effects, bounded membership, invariant queries,
  and write/batch APIs fail closed.
- Preserved member-path collection identities, excluded loop-local values and
  intervening mutable calls, and added branch-aware control paths so mutually
  exclusive match/switch and conditional arms cannot be aggregated.
- Added exact live ESLint 10.6.0 `no-duplicate-imports` parity and JSCPD 4.2.5
  minimum-token clone parity. Both adapters verify executable versions and
  locked source snapshots and require positive and clean native agreement.
- Corrected the remaining donor status table: Ruff, PMD, Pylint, and Deptrac
  are environment-blocked; Semgrep remains explicitly non-parity.
- The 149-file full self-audit emits 202 maintained review candidates and zero
  findings in v0.8.6-owned implementation files.
- A 4,191-file external full scan emits 844 review candidates. Direct source
  review validated all 19 surviving Layer 3 findings and drove six false
  positives from collapsed member paths, loop-local sorts, intervening mutable
  calls, and mutually exclusive branches into executable regressions.

## 0.8.5 - Layer 2 Structural Semantics

### Resolution-Aware Structure Index
- Added one lazy scan-owned index for symbols, references, imports, calls,
  assignments, literals, control regions, and compact function metrics.
  Explicit aliases, re-exports, same-name symbols, tests-as-context, and
  unresolved dynamic imports have executable regressions.
- Migrated parameter width, sentinel string parameters, local imports,
  sibling-call redundancy, parameter mutation, class metrics, god modules,
  structural counts, naming declarations, and orphan symbols off private
  line parsers and onto shared semantic facts.
- Added full-only `duplicate_import`, `out_parameter`, and
  `excessive_nesting_depth` owners with positive, semantic-negative, profile,
  and language-boundary coverage.

### Bounded Clone Classes
- Replaced three overlapping duplicate-source implementations with one
  function-bounded rolling-hash engine. It preserves exact spans, validates
  consistent identifier/literal renaming, extends maximal matches, suppresses
  overlap, requires repeated semantic anchors, and emits one canonical finding
  per clone class.
- Excluded Rust test ancestry and top-level data tables, raised the minimum
  useful span to eight lines, and suppressed homogeneous unique-call/data lists.
  The self-scan fell from 204 initial clone candidates to 47 without losing
  normalized, intra-file, or multi-file capability cases.

### Donor And Audit Evidence
- Added source-backed mappings for ESLint `no-duplicate-imports`, PMD
  `AvoidReassigningParameters`, Pylint `too-many-nested-blocks`, and JSCPD's
  rolling clone engine. These verify locked donor rule sources and execute EA
  positive/clean cases without mislabeling unavailable tools as live parity.
- Corrected package abstractness for visible declarations and suppressed
  main-sequence claims for packages with no classifiable types.
- Compensated direct `else if` branches, excluded implicit `self`/`cls`/`this`
  receivers from parameter-mutation findings, and required sentinel literals
  to share conditional or match regions with the named parameter.
- The 144-file self-scan completes in 11.42 seconds at 104,236 KiB peak RSS,
  emits 202 full-profile candidates, and reports zero findings in pass-owned
  v0.8.5 implementation files.
- A 4,190-file external full scan completes in 108.78 seconds at 710,912 KiB
  peak RSS and emits 838 review candidates. Precision regressions removed all
  passive string-conversion and flat `else if` findings; the remaining dominant
  families are 453 bounded clone classes and 218 formal-parameter width
  findings, which remain review inputs rather than automatic defect claims.

## 0.8.4 - Layer 1 Correctness And Security

### Bounded Control Flow
- Added full-only `unreachable_code` and `constant_condition` owners over ten
  grammar-backed languages. Both fail closed on parser errors and token-only
  scans.
- Reported one finding per contiguous unreachable segment after `return`,
  `throw`, `break`, or `continue`, while preserving non-executing hoisted
  declarations and comment trivia.
- Detect literal constant branch and loop predicates while allowing intentional
  `while true`/`while (1)` sentinels.

### Semantic L1 Owners
- Rebuilt the previously partial or syntax-sensitive correctness and security
  arms over the canonical scan-owned AST cache. The migrated owners cover Rust/Python assertions,
  Python security calls, Rust termination and dead-code analysis, JavaScript
  control/error statements, and Go SQL, crypto, and local dead-store analysis.
- Removed detector-private file reads, parser construction, token fallbacks,
  and immutable pre-populated AST dependencies from the migrated paths.
- Added typed Rust attribute references and trait-implementation boundaries to
  dead-code analysis, including serialization callback and inline-test scope
  regressions.

### Verification
- Added real positive/negative repository cases for both IDs and executable
  language boundaries for every catalog cell.
- Added exact live `unreachable_code` parity with Rust Clippy and Detekt full
  analysis on atomic Rust and Kotlin projects.
- Converted an external-repository false positive on a trailing comment after
  `continue` into a focused regression test.
- Dispositioned every changed finding in a 4,190-file external full scan. Test
  attribute ancestry and serialization callback false positives are fixed;
  the 51 residual findings are direct rule matches.
- The final 134-file self-scan reports 144 gating and 313 full findings, with
  zero findings from the migrated v0.8.4 owners.

## 0.8.3 - Semantic Frontends And Capability Truth

### Semantic Frontends
- Added compact scan-owned semantic facts for symbols, references, calls,
  assignments, control regions, loops, imports, and literals. Facts retain
  source spans into the canonical AST buffer rather than copied source text.
- Added a Kotlin tree-sitter frontend and conformance coverage across all 13
  grammar-backed source languages.
- Kept parse errors typed and non-panicking while preserving lazy per-tree
  fact construction.
- Source discovery now honors repository `.gitignore` and `.ignore` files
  without applying machine-global excludes, preventing ignored runtime output
  from entering repository-wide analysis.

### Executable Catalog
- Added explicit `semantic`, `exact_lexical`, `partial`, `unsupported`, and
  `not_applicable` modes for every detector-language pair.
- Added an executable positive/negative boundary for every claimed language
  arm and a runtime emission gate that rejects matches from unsupported arms.
- Replaced broad language defaults with conservative, capability-proven
  policies; known NPath and Halstead frontend gaps are now reported as
  unsupported instead of implied coverage.
- Added `auditor catalog` JSON output and rebuilt language documentation from
  that runtime catalog, removing layer-wide Python defaults.
- Separated finding emission roles from read-only context roles. Dead-code and
  orphan-symbol analysis now resolves references from tests and examples
  without authorizing findings in those files.
- Extended the documentation gate to compare all 1,335 default-catalog
  detector-language claims against executable Rust metadata.

## 0.8.2 - Scan-Scoped Repository State

### Repository State
- Replaced persistent per-line strings with one shared contiguous source buffer
  and compact line offsets per file; detector line views now borrow source text.
- Made repository ASTs share the file cache's source allocation and cache one
  function-span array beside each parsed tree.
- Removed process-global and thread-local span/body caches. All retained state
  is owned by one scan and released through normal scope teardown.
- Replaced cloned source-role file vectors with borrowed slices over
  role-partitioned scan storage while preserving public discovery order.

### Shared Analysis
- Added one phase-scoped complexity index that computes branch, cognitive,
  NPath, and Halstead facts together and supplies churn-complexity scoring.
- Kept the existing phase-scoped performance index and releases both fact
  indexes after their final registered owner.
- Added allocation-sharing, line-semantics, role-view, public-order, and
  sequential scan-isolation regression tests.

## 0.8.1 — Role-Aware Performance Qualification

### Detector Contract
- Added source-role contract v1 and role-aware owner scheduling; report schema
  v3 now records repository role counts and detector role applicability.
- Added full-only `n_plus_one_query_in_loop`,
  `manual_collection_copy_loop`, `eager_fallback_computation`,
  `intermediate_collection_materialization`, and `range_for_each_iteration`.
- Reclassified and hardened `hot_path_linear_membership` as an L3 algorithmic
  detector using typed parameter and loop-dependence evidence.
- Added exact live Clippy parity for `manual_memcpy`, `or_fun_call`, and
  `needless_collect`, plus Detekt `ForEachOnRange` parity.

### Resource Safety
- Bounded repeated clone families to one deterministic representative finding.
- Ordered clone hash buckets so consecutive scans select the same canonical
  representative and stable finding identity.
- Reduced `FileCache` to one persistent source representation and scoped the
  lazy performance index to its detector phase.
- Replaced definition-by-definition repository rescans in dead-code and orphan
  analysis with linear identifier-frequency passes.
- Rejected loop-variant indexed collections from `repeated_sort_in_loop`,
  removing a self-audit false positive in generated documentation tooling.
- Added opt-in owner timing and explicit scan-boundary cache cleanup.

## 0.8.0 — Donor-Parity Calibration Overhaul

### Detector Calibration
- Recalibrated detector thresholds and gating logic against donor tool output
  (ruff, semgrep, bandit, detekt, pmd, eslint, pylint, rust-clippy, deptrac,
  jscpd, golangci-lint, agent-slop-lint) to close false-positive gaps
  identified by direct donor-parity comparison
- Fixed previously noisy families that over-fired relative to donor baselines:
  `sql_injection`, `hardcoded_credential`, `cache_miss_opportunity`,
  `hot_path_linear_membership`, and `source_duplicate_detection`
- Added `donor_parity` module and capability-contract test scaffolding
  (`capability_cases_correctness`, `capability_cases_structural`,
  `capability_contract`) to lock in gating vs. full-profile detector behavior
  against oracle-derived expectations
- Added `oracle_runner` for running donor oracles against fixtures and
  comparing findings deterministically
- Split `security.rs` into focused submodules (`security_sql`,
  `security_crypto`, `security_process`, `security_rules`) with dedicated
  test modules
- Added `dispatcher` module and `design_metrics` module; added AST Halstead
  complexity support (`complexity::halstead`)
- Reorganized fixtures under `fixtures/donor-parity/<tool>/` per donor tool,
  replacing the prior ad hoc detector fixture layout

### Validation
- Live dogfood scan of a large production repository (full profile) produced 2,569
  findings, ~1,560 of which are code findings, across 4,130 scanned files,
  confirming the calibration overhaul reduces false positives without
  regressing true-positive coverage

## 0.6.8 — Clone Detection & AST Complexity

### Item 2: Cognitive Complexity — AST-Precise
- Rewrote `cognitive_complexity` in `auditor-ast` with detekt-inspired AST-precise algorithm
- Removed token-based heuristic fallback (`calculate_cognitive_complexity`, `token_cognitive_complexity_findings`)
- Added lambda/closure nesting increment
- Added boolean short-circuit operator scoring (`&&`/`||`) per condition
- Added labeled break/continue/return detection
- Added recursion detection via self-call matching
- Fixed `else`/`else if` double-counting by skipping anonymous keyword tokens

## 0.6.6 — Remaining Detector Merges + Structural Improvements

### Detector Merges
- `java_assert_in_production` → merged into `assert_in_production` (Item 1)
- `kt_empty_when` → merged into `empty_conditional_branch` (Item 2)
- `kt_unsafe_cast` → renamed to shared `unsafe_type_cast` (Item 3)
- `go_ineffassign` → renamed to shared `unused_assignment` (Item 4)
- `java_array_stored_directly` confirmed fully removed (Item 5)

### Structural Improvements
- `FileCache` adopted by all token-level detectors — single-pass file reading (Item 6)
- Language partitioning: Go/Java/Kotlin detectors receive pre-filtered slices (Item 7)
- Structured dispatch: `analyze_repository` organized into 5 documented phases (Item 8)
- `tooling_overlap`, `historical_phase_validator`, `repeated_repo_graph_build` gated behind `graph-analysis` feature (Item 9)

## 0.6.5 — Detector Consolidation (18 → 5 Shared IDs)

### Merged Detectors
- `go_os_exit`/`java_exit_in_production`/`kt_exit_in_production` → `exit_in_production`
- `go_unhandled_signal`/`java_unhandled_exception`/`kt_unhandled_exception` → `unhandled_termination_in_production`
- `java_sqli`/`go_sqli`/`kt_sqli` → `sql_injection`
- `go_exec`/`java_exec`/`kt_exec` → `shell_execution`
- `go_weak_crypto`/`java_weak_crypto`/`kt_weak_crypto` → `insecure_cryptography`
- `console_output_in_production` extended to catch Java `System.out.print`
- `empty_catch_block` extended to catch Java empty catch blocks

### Cleanup
- Removed 7 unused functions, 14 tests, 18 registry entries
- 90 → 75 detectors

## 0.5.0 — Initial Workspace Release

### Infrastructure
- Rust workspace with 6 crates: auditor-cli, auditor-core, auditor-detectors, auditor-donors, auditor-report, auditor-mcp
- Go/Java/Kotlin language frontends
- AST-powered analysis via tree-sitter
- JSON audit reports with typed evidence and baseline diff
- Donor policy framework with 13 registered donors

### Detectors (75 total)
- 28 gating + 47 full profile detectors across L1-L5 layers
- Correctness, security, structural, lexical, algorithmic, systems-economics, and optimization categories
- 5 shared cross-language correctness detectors
- Go-specific: log.Fatal, errcheck, cyclomatic complexity, repeated string literals
- Java-specific: StringBuffer detection
- Kotlin-specific: non-null assertion, require/check misuse
- Naming convention analysis
- Bloat/slop analysis
- Systems economics detectors

## 0.2.0 — Wired & Widened

[Content unchanged from original]

## 0.1.0 — Initial Release

[Content unchanged from original]
