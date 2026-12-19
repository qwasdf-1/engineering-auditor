# Current State

What Engineering Auditor does today, by area, as of 1.6.0. Limitations are
in [`known-gaps.md`](known-gaps.md).

## Release

1.0.0 (2026-10-19) is the first stable release. It freezes the surfaces in
[`stability.md`](reference/stability.md): CLI commands and exit codes, report
v5, finding-ID v3, baseline v2, gate result 2, SARIF 2.1.0, and the stable
`auditor.toml` keys. Pushing a version tag builds Linux x86_64 and macOS
archives with checksums, the license, and third-party license notices
([`distribution.md`](distribution.md)). 1.1.0 is the first release from the
public repository; it adds parallel parsing and the license notices and keeps
every stable surface unchanged. 1.2.0 analyzes files with syntax errors after
recovery, adds the data-flow layer below, and adds optional syntax-coverage
fields to the report. 1.3.0 extends the algorithmic, systems, and
optimization detectors to C#, C++, and C. 1.4.0 adds seven detectors
(retries without backoff, unbounded fan-out and queues, eager debug-log
formatting, float equality, mutable defaults, unexplained skipped tests)
and promotes `eager_log_formatting` to the gating profile. 1.5.0 adds
inline suppressions with the gating `invalid_suppression`, two structural
detectors (pass-through wrappers, single-implementation abstractions), and
C and C++ skipped tests, and promotes `sql_injection` to the gating profile.
1.6.0 adds near and equivalent duplicate detection, recalibrates severities
(severity policy v2), narrows the gating profile to 52 detectors, and adds
the rebuilt AI review and complexity grouping as experimental surfaces.

## Scanning

- **Catalog.** 126 detectors by default (52 gating, 74 full-only); the
  `graph-analysis` build feature adds seven. Each detector's languages and
  roles are declared in the catalog and enforced on every finding.
- **Discovery.** Repository ignore files and `.eaignore` bound the scan;
  every file gets a source role. `--path` and changed-range inputs limit
  discovery itself, so a scan of two changed files reads two files.
- **Analysis method.** `--method auto` (the default) uses syntax trees where
  a grammar exists and falls back to token rules; `ast` and `token` force
  one.
- **Syntax errors.** A file that does not parse cleanly is analyzed after
  recovery: declarations still in error are blanked and the file parsed
  again, and for C, C++, and C# one preprocessor configuration is chosen.
  The report marks each such file `recovered` or `unparsed`.
- **Data flow.** Within a function, every parsed grammar answers the same
  def-use questions (which bindings reach a read, where a value comes from
  and goes). `sql_injection`, `random_for_security`, `resource_not_closed`,
  `unused_assignment`, and the structure index's assignment facts use it.
- **Determinism.** The same inputs give byte-identical reports, including
  with parallel parsing.
- **Speed.** Parsing and the structure and complexity indexes use all cores;
  detectors run one at a time. On a 16-core machine, gating scans take about
  0.4 s for zlib (45,000 lines), 2 s for ripgrep (53,000), and 8 s for
  commons-lang (208,000) and eslint (542,000), using up to about 540 MB.

## Finding Identity And Baselines

- Finding IDs are anchored to the enclosing declaration's qualified name, so
  edits that only shift lines keep every ID. A self-scan with prepended
  lines, an inserted function, and a reordered pair of functions reports 0
  new and 0 resolved findings.
- The baseline follows a finding across a renamed symbol, a moved file, or a
  shifted occurrence when the match is unique and the message is unchanged;
  such pairs are reported as carried, not new.
- `baseline rekey` rebinds carried entries and can drop resolved ones;
  `baseline migrate` moves a baseline across finding-ID versions.
- SARIF results carry the ID in `partialFingerprints`.

## Reports And The Repository Map

- Report v5 records every detector's execution status (executed, missing
  input, unsupported, not applicable), coverage, input digests, the baseline
  comparison, and a complete evidence graph.
- A full JSON scan with `--output` streams a repository map beside the report
  (hashes, symbols, spans, metrics, imports, bounded calls; no source text).
  An unchanged repeat scan reuses identical report and map content, and the
  scanner never reads its own outputs.
- `--format human` and `auditor digest` render the same human report from a
  scan or a saved JSON report.

## Precision

Gating detectors are measured on a 40-repository corpus at pinned release
commits, with a precision bar of a 95% lower bound of at least 85%. 18
detectors have cleared the bar; most others have too few corpus findings to
decide it and gate only while no live false positive is known. Detectors with
residual false positives run only in `full`.
[`detector-precision.md`](reference/detector-precision.md) has the
per-detector record.

Recall is measured separately on seeded cases
([`eval/recall/`](../eval/recall/README.md)). For six algorithmic and systems
detectors in five languages, every case with the problem directly in a loop
is caught (29 of 29). All six follow calls into repository functions,
through up to four calls that resolve to one certain target, and also catch
every case with the problem in a same-file helper or an imported helper (29
of 29 each).

## AI Review (Experimental)

- **Implemented.** The rebuilt review
  ([`layer6-llm-review.md`](reference/layer6-llm-review.md)), run by
  `review run --experimental-reviewer`. It has an orientation pack,
  retrieval tools over the map and the tracked files, and up to eight
  questions from checked-in templates: hotspots, shared root causes,
  architecture, and a remediation plan. Answers are checked for citations,
  shape, read code, and import facts. It adds optional patch checks, a
  history digest, resume, and offline qualification (`review qualify`,
  `review rubric`). The v2 case protocol, Mode E, and the dispositions
  ledger were removed.
- **Providers.** OpenAI Responses, Anthropic Messages, Mistral, keyed
  OpenCode Zen, and OpenAI-compatible Chat Completions, all through
  provider-native tool calls; the agent route drives `opencode serve` over
  MCP. Mistral requests carry a prompt-cache key.
- **Done criteria.** Layer 6 is judged done on EA's guarantees, tested
  without a model, and on review value shown on the weakest supported
  model (Claude Haiku 5.5 through Claude Code), not on route
  qualification, which stays an optional benchmark. The review must beat
  the same model given the same questions and EA's scan files, judged blind
  ([`layer6-evaluation.md`](reference/layer6-evaluation.md#when-layer-6-is-done)).
- **Quality.** No route has passed the route benchmark yet. The usefulness bar is 0.5
  useful and 0.25 beyond the report. The corpus was recorded on Kimi
  K3.1 Pro on NVIDIA NIM (`nvidia_kimi`) while the GLM 5.3 Flash routes
  did not answer; GLM 5.3 Flash answers again on Mistral, and NIM serves it
  too slowly for corpus runs ([`layer6-evaluation.md`](reference/layer6-evaluation.md)).
  The latest GLM-on-Mistral and DeepSeek-over-OpenCode runs failed only
  coverage and stability, on questions that ran out of requests or tool
  calls; rejections now name what to fix and the budgets were raised from
  those runs.
  Prompt and template wording changes only through the offline-improvement
  process described there.
- **Safety.** Nothing is sent without `--allow-hosted-review`. Requests are bounded in
  count, tokens, time, and cost, and records keep hashes and counts, never
  credentials or hidden reasoning.

## CLI And MCP

The CLI and `auditor-mcp` call the same scan service. MCP exposes scan start
and job status and the detector catalog; the review is not exposed over MCP
yet ([`mcp-interface.md`](reference/mcp-interface.md)).

## Reference Tools

Twelve external tools have strict parity adapters: Bandit, agent-slop-lint,
Clippy, Ruff, ESLint, PMD, golangci-lint, Pylint, JSCPD, Detekt, Import Linter,
and Dependency Cruiser. Their 21 test groups pass at the versions pinned in
`auditor-donors.lock.json` when the tools are provisioned; they are ignored in
ordinary test runs.

## Repository Health

The repository scans itself in CI and fails on any finding not in its
baseline. The full test suite (697 tests, plus the 21 ignored parity groups)
passes on stable Rust and on the minimum supported Rust, 1.86.
