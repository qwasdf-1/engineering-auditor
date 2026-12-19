# Report, Map, Review, Graph, And Baseline Contract

This reference defines the deterministic output boundary consumed by gates,
MCP, and optional Layer 6 review. Machine-readable authority lives in the
schemas under `contracts/`; Rust parsers additionally enforce cross-field and
live-artifact invariants that JSON Schema cannot express.

## Versions And Compatibility

Which of these contracts are stable, experimental, or internal is defined in
`stability.md`.

| Contract | Version | Compatibility rule |
|---|---:|---|
| Audit report | 5 | Earlier reports and incomplete v5 identities are rejected. |
| Semantic analysis | 1 | Changes only for incompatible detector semantics not represented elsewhere in identity. |
| Evidence graph | 2 | Unknown kinds, dangling edges, or incomplete finding support are rejected. |
| Finding identity | 3 | IDs hash detector, static title, primary path (omitted for structural anchors), and the identity map; never a line number. Baselines compare stable IDs only under an identical report identity. |
| Source role | 1 | Emission and context roles are both published. |
| Repository map | 1 | The sidecar must match the report, live source snapshot, and artifact digest. |
| Engineering review | 2 | The case artifact must bind all deterministic and policy inputs by digest and carry current offline verification. |
| Standalone baseline | 2 | Report-shaped files, duplicate IDs, empty reasons, missing entry identity fields, and incompatible identities are rejected. |

Finding identity v3 is frozen. Titles are `&'static str` at the
`Finding::builder` boundary, so the compiler rejects a formatted title. The
golden file `crates/auditor-detectors/testdata/finding-ids-v3.tsv` pins the ID
of every positive capability finding in every supported language, and
`finding_ids_match_the_frozen_v3_golden` fails on any change. An intended ID
change requires a migration path (`baseline migrate`) and follows the stable
rule in `stability.md`. Identity values taken from source text (for example a
repeated call expression) change when that finding's own code is reformatted.
That is within the rule that edits to a finding's own code may re-key it.

There is no compatibility serializer for earlier reports. A baseline moves to
a new finding-ID version with `baseline migrate` (see Baseline And Gates);
otherwise create a new standalone baseline after human review.

## Report V5

The report publishes profile, scope, requested method, repository root,
contract versions, and `analysis_contract_digest`, plus:

- deterministic language and source-role counts and one typed record per file;
- every active detector's metadata and complete detector-language matrix;
- one capability-execution record per active detector, distinguishing
  `executed`, `missing_input`, `unsupported`, and other non-execution states;
- findings, grouped findings, baseline diff, external inputs, analysis
  coverage, and complete evidence graph v2;
- a repository-map reference and an engineering-review envelope.

A file whose syntax tree has errors carries `syntax`: `recovered` when it
parsed after the declarations holding the errors were quarantined (blanked
and parsed again, keeping every offset), so structural owners analyzed the
rest of it; `unparsed` when recovery failed and structural owners skipped
it. Lexical and complexity owners read every parsed file either way.
`analysis_coverage` counts them as `syntax_recovered_files` and
`syntax_unparsed_files`. All three fields are omitted when zero or absent.

A finding an inline `auditor-ignore[detector]: reason` comment suppresses is
removed from `findings` (so the baseline and gate never see it) and listed in
the top-level `suppressed_findings`, one object per finding with its `id`,
`detector`, `path`, `line`, and the comment's `reason`;
`analysis_coverage.suppressed_findings` counts them. Both are omitted when
nothing was suppressed. Invalid suppressions are `invalid_suppression`
findings.

Severities follow severity policy v2. High is a likely defect or security
exposure at the cited line, medium is a maintainability or correctness cost
you can point to, and low is style, a budget just exceeded, or a finding
whose weight depends on context. Budget metrics (`too_many_parameters`,
`too_many_locals`, `too_many_returns`, `too_many_statements`,
`excessive_nesting_depth`, `class_structure_metrics`) are low just over their
budget and medium at twice it or more, as the tiered metrics
(`cognitive_complexity`, `halstead_information_density`, `large_file`)
already were. For the release that introduced v2 (experimental), a scan sets
the top-level `severity_policy` to `v2`, and each finding whose severity v2
changed carries `previous_severity`, the severity v1 gave it; the human
report shows it as `low (was high)`. A severity set in `auditor.toml` is the
user's choice, so its findings carry no `previous_severity`. A grouped
finding's `previous_severity` is the highest of its members' previous (or
unchanged) severities, when that differs from its own.

Complexity grouping (experimental; `scan --group-complexity` or
`[grouping] complexity = true` in `auditor.toml`) runs after suppressions and
configuration. Every finding of `cognitive_complexity`, `function_complexity`,
`npath_complexity`, `excessive_nesting_depth`,
`halstead_information_density`, `too_many_locals`, `too_many_statements`, or
`too_many_returns` anchored on the same `symbol:` in the same file becomes one
`complex_function` finding, even when only one metric fires, so its ID does
not change as metrics start or stop firing. Its identity is that anchor (plus
the ordinal when a detector fired more than once on the anchor: overloads are
split by ordinal, never merged). Severity and confidence are the members'
highest; `evidence` holds `function`, `detectors`, and `member_ids`; and
`members` holds every member finding unchanged. The report adds the
`complex_function` detector contract (the members' roles and, per language,
their strongest mode) with one capability execution, sets the top-level
`finding_grouping` to `complexity_v1`, and still counts members in their own
detectors' `finding_count`. Findings without a symbol anchor are not grouped.
`members` and `finding_grouping` are absent from an ungrouped report, which is
byte-identical to one written before grouping existed.

`auditor report group --report <r>` and `auditor report ungroup --report <r>`
rewrite a saved report between the two forms without rescanning; grouping is
lossless, so ungrouping a grouped report restores it byte for byte. Grouping
an ungrouped report gives the report a grouped scan of the same tree writes.

Analysis-affecting inputs, including an authoritative repository graph or
co-edit journal, are content-digested into analysis identity. Baseline policy,
repository-map publication, review policy, prompts, provider calls, and review
output do not change `analysis_contract_digest`, finding IDs, findings, or
evidence-graph support. Tests compare those values before and after both
envelopes are attached.

Finding identity v3 keys each finding on a code anchor instead of its line.
The scan records the anchor in the reserved `identity.anchor` key as
`symbol:<qualified path>` (the innermost enclosing declaration, excluding
locals, parameters, fields, and the unnamed file module; Rust methods are
qualified by their `impl` self type, as `<Type as Trait>` for trait impls;
Go methods by their receiver's base type, without pointer or type parameters), `content:<digest>` (the whitespace-normalized
flagged line, when no declaration encloses it or the method is `token`), or
`structural:<key>` (owner-declared and path-independent: clone classes by
normalized token hash, dependency cycles by canonical rotation, layer edges,
packages, and repeated literals). Finding titles are static per rule;
values such as names, zones, and limits live in the message and evidence. Statement-level
findings without a detector subject add `identity.line_content`, and
otherwise-identical findings add a source-ordered `identity.ordinal`.
Detectors may not set the reserved keys, except that an owner may declare a
structural anchor. Detector subjects never contain secret-bearing source:
credential findings key on the assigned name.

SARIF results carry `partialFingerprints` whose `engineeringAuditor/v3` and
`primaryLocationLineHash` values are the finding ID, so SARIF consumers such as
GitHub code scanning track alerts by the line-free identity rather than by
recomputed line-content hashes.

Arrays and object keys use stable ordering. Repeating an unchanged scan with
the same explicit output path produces byte-identical report and map content.
Managed report, map, review, and temporary output artifacts are excluded from
source discovery so a scan cannot ingest its own products.

## Repository Map V2

A full-profile, full-scope, AST-capable JSON scan with explicit `--output`
streams a digest-addressed sibling map. The report reference records its
relative path, digest, source-snapshot digest, completeness, and file, symbol,
and edge counts. The map contains:

- normalized repo-relative paths, language, role, byte and line counts, and
  source hash;
- compact symbol identity, kind, visibility, parent, span, and metrics, and a
  type's `external_base` when its first base is declared outside the
  repository (`multiprocessing.Process`);
- `contains`, resolved-import (`imports`), `calls`, and `inherits` edges:
  calls are the call graph's resolved targets, at most 32 per caller,
  `inherits` links a type to the repository type its first base resolves to,
  and a Go or Java wildcard import, which names a package, has an edge to
  each of the package's files that declares a name the importer uses through
  it (`model.APIKey` reaches `model/api_key.go`), or to the package's first
  file when it names none (a blank import), with the import's line on each;
  a Java import that several files match resolves to one in the importer's
  own module, then outside tests, then the nearest, and never into another
  module's tests or, from production code, into any tests;
- `entry_points`: each `main`, `cli_command`, `http_handler`, `process_run`,
  or `signal_handler` with its file, line, symbol (null for a block, a
  lambda, or an unresolved handler), and a detail such as `GET /users`;
- explicit unresolved import and call, dynamic import, and truncated call
  edge counts, and complete map accounting.

Version 2 (2026-11-03) replaced v1's calls, which matched a callee name
unique in the repository, with the call graph's, renamed
`ambiguous_calls` to `unresolved_calls`, and added `inherits` edges,
`external_base`, `entry_points`, and each file's `lines`.

It contains no source bodies. Loading rejects path traversal, a sidecar outside
the report directory, digest/count mismatch, duplicate IDs or paths, invalid
parents/endpoints/kinds, spans beyond file bytes, source symlink escape, stale
source hashes, and aggregate snapshot mismatch.

Authorized source lookup accepts mapped symbol IDs only. It is limited to two
graph hops and fixed request, excerpt, symbol, per-excerpt, and total-byte
ceilings that a review brief may tighten but never expand. Every read rechecks
path containment and the mapped content hash; stale or invalid UTF-8 source
fails closed.

## Engineering Review

Report v5 keeps its supplemental `engineering_review` envelope (schema 1 or
2). Layer 6 is being rebuilt (see [Layer 6](./layer6-llm-review.md)): no
command produces a reviewed report until the new path ships, so a report's
envelope is `absent`, which remains valid because Layer 6 is supplemental
policy output, not deterministic analysis. The v2 review artifact
(`engineering-review-v2`), its plan sidecar and offline verification, and the
probe, challenge, response, ensemble-comparison, reviewer-case-review,
qualification, and dispositions contracts were removed on 2026-11-03.

## Engineering Review Records

Content digests use `sha256:<64 lowercase hex>`. Host-owned IDs hash their
typed prefix, schema version, and canonical identity fields. Object order
cannot change identity; semantic array order remains significant. Paths,
timestamps, call duration, provider usage, and presentation-only text are
excluded from semantic identity. Review publication changes only the
supplemental engineering-review envelope; deterministic report identity and
findings remain immutable.

The review input binding, agenda, case templates and cases, and evidence
packets (`review-candidate-v1`, `review-agenda-v1`, `case-template-v1`,
`case-template-bundle-v1`, `engineering-case-v1`, `evidence-packet-v1`) were
removed on 2026-11-04: the rebuilt reviewer reads the report, repository
map, and history digest through the orientation pack and retrieval tools,
and question templates replace case templates.

All maintained human-readable report surfaces use the shared typed Markdown
document engine. `scan --format human` renders a freshly scanned report, and
`auditor digest --report <report.json>` parses and renders the same complete
document from persisted machine output. The JSON report remains authoritative.
Persisted Markdown is deterministic and intended for both operator inspection
and the same evidence-reading workflow used by the model-facing projections.

Claims (`engineering-claim-v1`, schema 2) and recommendations
(`contextual-recommendation-v1`, schema 2) cite evidence IDs: a claim's
supporting and counter evidence, and a recommendation's benefit and
verification evidence, must be IDs the host issued. A recommendation may
carry a unified-diff `patch`, which `review check-patch` judges.

`history-digest` (schema 1) summarizes a window of `HEAD`'s first-parent
history per file: commits, recent commits, authors, lines added and removed,
and co-change partners. It names its `HEAD` commit, and a review refuses a
digest of another commit.

`engineering-review-v1` (schema 2) records one rebuilt review: the source,
template, prompt, routes, and brief digests it ran with, its orientation
pack and questions, every call, retrieval, and patch check, the answers,
and what was spent. `review-qualification-v1` records the automatic gates
over recorded reviews of one repository, `review-usefulness-v1` a rubric
sheet for one review, and `review-qualification-corpus-v1` what a route
qualifies on ([Layer 6 evaluation](./layer6-evaluation.md)).

`review-routes-v2` (schema 4) and `review-prompt-bundle-v2` (schema 3) define
the provider registry with its single reviewer chain, the review-wide and
per-question budgets, and the content-bound prompts, without changing report
v5.

## Provenance And Evidence Graph V2

Every finding declares language, source role, requested analysis method,
extractor version, native origin, and span precision. A support node is exact
only when detector evidence contains a valid positive ordered
`line:column-line:column` span; columns are never inferred.

Graph node kinds are `file`, `symbol`, `fact`, `measurement`, `finding`,
`detector`, and `external_input`. Edge kinds are `contains`, `references`,
`derived_from`, `supports`, and `produced_by`. Validation requires unique IDs,
known kinds, valid endpoints, and support plus producer coverage for every
finding. Support nodes retain evidence keys and a digest, never source text.

## Baseline And Gates

A standalone baseline (v2) stores the full comparable identity plus sorted
entries containing finding ID, detector, static title, path, message, the
finding's identity map, and a nonempty human review reason. It does not copy
evidence or source.

```sh
cargo run -p auditor-cli -- scan --repo-root . --profile gating \
  --format json --output report.json
cargo run -p auditor-cli -- baseline create --report report.json \
  --reason "Source-reviewed legitimate maintained debt." > baseline.json
```

Baseline comparison first matches exact finding IDs, then pairs the
remainder in three passes. A pass pairs a key only when exactly one accepted
entry and one current finding share it:

| Pass | Same | May differ |
|---|---|---|
| `ordinal` | detector, title, path, identity except ordinal | occurrence ordinal |
| `renamed` | detector, title, path, identity except anchor/ordinal, normalized message | anchoring symbol name, edited flagged line |
| `moved` | detector, title, identity except ordinal, normalized message | path |

Normalized messages replace the anchoring symbol's name and `line N`
positions; metrics and other values must still agree. Structural anchors are
path-independent, so they only match exactly. Ambiguous candidates never
match, so a fixed finding plus an unrelated new finding in the same file
stays resolved plus new. The report baseline envelope (schema 2) and the gate
result (schema 2) list carried pairs as `{baseline_id, current_id, pass}`.

`gate --baseline` rejects any new finding (carried findings are not new) or
incompatible identity, with the reason on stderr; `gate --max-findings`
enforces an absolute budget.
Exit code 0 passes, 1 is a structured policy failure, and 2 is invalid input
or execution failure. Review gating separately requires valid dispositions
for every material recommendation; it never requires accepting a
recommendation.

`baseline rekey --baseline <b> --report <r> [--prune-resolved]` rebinds exact
and carried entries to their current findings, keeping review reasons; it
tolerates a changed analysis contract digest but never accepts new findings.

Baselines see through grouped findings. Matching runs over every reported
finding and every member; a `complex_function` finding is accepted when its
own ID matches or when every member does, and a group with any unaccepted
member is new. A grouped report accepts a baseline whose identity equals the
report's own or the identity the report has ungrouped, so a baseline made
without grouping keeps working when grouping is turned on. `baseline rekey`
against a grouped report replaces the member entries of each accepted group
with one entry for the group that keeps each distinct reason. An ungrouped
scan refuses a grouped baseline and says to scan with `--group-complexity`.
Patch checks (`review check-patch --group-complexity`, and `review run` on a
grouped report) accept a grouped finding or a member as a cited finding and
list added members, not groups, as added findings.
`baseline migrate --baseline <old> --from-report <previous> --report <current>`
moves a baseline across finding-ID versions: both reports must scan the same
source tree, findings correspond by detector, location, and message, and
entries without a unique counterpart are listed for review instead of being
carried.

The maintained deterministic policy is
`config/auditor/gating-baseline-v1.json`. A baseline may record legitimate
debt, but cannot justify a detector defect, false-positive mechanism, missing
capability test, donor divergence, or pass-owned bloat/slop finding.
