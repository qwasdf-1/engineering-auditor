# Layer 6 Provider And Routing Contract

Provider routing is an explicit operator-controlled boundary. Production code
does not discover arbitrary endpoints, read credential values into artifacts,
or send review context without the required consent. What the review sends
and checks is in [Layer 6](./layer6-llm-review.md).

## Routes

`contracts/review-routes-v2.schema.json` (schema version 4) has:

- `providers`: each with an `id`, a `kind` (an adapter below),
  `endpoint_base`, the credential's environment variable (`api_key_env`),
  its `models`, cost and privacy classes, an optional
  `chat_completions_path`, `stream` (stream Chat Completions responses), and
  `min_request_interval_ms`;
- `single_reviewer`: the ordered chain of targets (provider and model) the
  review asks;
- `review_budget` and `question_budget`: requests, input bytes, output
  tokens, timeout, and cost. The question budget may tighten the review's
  but not widen it.

Requests, input bytes, and cost are cumulative; `max_output_tokens` is each
request's allowance. `timeout_ms` is how long a call may go without
receiving anything, before its response starts or between two parts of a
streamed body; a response still arriving runs to four times `timeout_ms`. An
unstreamed response arrives whole, so for it `timeout_ms` bounds the call. A
request that returns no model output counts against the cost budget only. A known-cost provider must
declare a positive per-request estimate in micro-USD and a zero-cost one
cannot; an unknown-cost route needs `allow_unknown_cost` and has no
predictive cost ceiling.

`review-prompt-bundle-v2` (schema 3) holds the core and reviewer
instructions under a content-derived ID.

## Built-In Adapters

| Kind | Protocol | Authentication |
|---|---|---|
| `open_ai_responses` | OpenAI Responses | `OPENAI_API_KEY` bearer |
| `anthropic_messages` | Anthropic Messages | `ANTHROPIC_API_KEY`, `x-api-key`, and Anthropic version header |
| `mistral_chat` | Chat Completions | `MISTRAL_API_KEY` bearer |
| `open_code_zen` | Chat Completions | `OPENCODE_ZEN_API_KEY` bearer |
| `open_ai_compatible` | Explicit Chat Completions path | Optional operator-named environment secret |

OpenCode itself is driven through the [agent route](#agent-route), which
serves EA's tools to `opencode serve` over MCP; there is no anonymous
OpenCode kind.

Built-in hosted origins require HTTPS. Operator-compatible routes may use HTTPS
or loopback HTTP. The review needs provider-native tool calls and tool-result
continuations. A provider whose strict tool mode rejects a JSON Schema
keyword receives its declared tool parameters without that keyword
(Mistral: `uniqueItems`); the host still validates every call against the
complete schema, so the lowering never widens what is accepted.

A conversation is an append-only prompt prefix: the system instruction and
the opening (pack, brief, question) stay fixed, and later instructions
arrive as trailing messages. Mistral requests carry a `prompt_cache_key`
from the review's shared pack and brief, so every question reuses one cached
prefix (billed at 10% of input). Provider records report
`cached_input_tokens` from each protocol's usage (`prompt_tokens_details`,
`cache_read_input_tokens`, or `input_tokens_details`).

HTTP status is authoritative for authentication, authorization, rate limiting,
timeouts, payload limits, and server availability even when the response also
contains a generic error envelope. In particular, every 5xx response is
retryable availability rather than invalid model output. For 400-class
configuration responses, the provider envelope still distinguishes an actual
unsupported request from a wrapped upstream availability failure.
Specific nested request, schema, grammar, or unsupported-capability evidence
takes precedence over generic outer `upstream` wording; only a genuine
availability failure is retryable. An unrecognized error body is classed by
its status.

## Consent And Egress

Hosted commercial and operator routes require `--allow-hosted-review`. A
configured route is not implicit consent. A model can call only the review's
own tools (the retrieval tools, `answer_question`, and with patch checks
`check_patch`); arbitrary provider tools and repository reads are
unavailable. The host
validates each call's arguments against the tool's schema before it runs.
Tool results and rejections are Markdown, never JSON strings.

Provider manifests expose origin, protocols, auth mode, structured-output
strength, cost and privacy class, maturity, adapter version, and evidence
source. They expose credential variable names, never values.

## Discovery

```sh
cargo run -p auditor-cli -- review provider discover \
  --routes routes.json --allow-hosted-review
```

Discovery reports differences between configured and listed models. It is
not evidence that a model can do the review: a route qualifies only on the
recorded corpus ([Layer 6 evaluation](./layer6-evaluation.md)). Unit tests
with a scripted transport prove wire and schema behavior, not live quality.

## Budgets And Recovery

Targets are tried in order. A request that fails with no model output (a
transport failure, a retryable status, or a recognized rate-limit or
unavailable envelope) is retried four times on its target, waiting 15, 30,
60, and 120 s; the next target then takes over. The last target, with none
after it, waits out an outage with six resends five minutes apart. A gateway
timeout is retried twice, on any target, rather than waited out. A retry
waits at least what a failed response's `Retry-After` asks, in seconds, up
to ten minutes (a date is ignored). `min_request_interval_ms` is the least
time between the starts of two requests to a provider within one review
process, so for a requests-per-minute cap shared by `n` reviews running at
once it is about `60_000 * n / cap`.

The review budget holds one question budget of requests for each closing
question still to come (the defect search, counted until the answers
before it show whether it is asked, and the plan), so the questions before
them cannot spend those requests: a question that reaches the held requests
ends unanswered and the review goes on. A route's review `max_requests` must
exceed two question budgets' `max_requests`.

A reply with no tool call, or one cut off at the token limit, is model
output: it is not retried, and the review tells the model to read and then
answer. A stream that ends without a finish reason was cut off by the
provider, not the model: it is a transport failure, retried like one, and
not counted against the question's budget. Invalid tool arguments get a rejection result naming the error.
When transcript capture is enabled, request and response bodies are kept
complete after credential-header redaction.

## Agent Route

`review run --agent-route route.json` asks each question in one session on
an agent runtime instead of in provider requests
(`contracts/agent-route-v1.schema.json`). The runtime reaches its model on
its own login, so no key is configured in EA. The runtimes are:

- Claude Code (`claude_code`), where a Claude subscription login works;
- OpenCode (`opencode`), which names its model `provider/model` and uses
  the providers the operator has logged in to;
- Mistral Vibe (`vibe`), which names its model as Vibe's model catalog
  does (`deepseek-v4-1-flash-1017`). Vibe runs on the operator's Mistral
  key, which EA passes to it from its own `MISTRAL_API_KEY`, since a Vibe
  plan's usage is served only to Vibe itself.

`--agent-executable` names the runtime's binary (default `claude`,
`opencode`, or `vibe` on `PATH`).

EA serves the question's tools on a loopback MCP endpoint over HTTP, and
each session's calls must carry its own random bearer token. Each call is
validated and answered as on the direct route. Each runtime starts in an
empty directory, with an environment that holds only `HOME`, `PATH`,
`USER`, and `LANG` (and, for Vibe, its key and EA's token; for an OpenCode
route that names its provider, that provider's key), and with EA's
instructions as its system prompt. Claude Code and OpenCode still add their
own short preamble and an environment note to that prompt.

- **Claude Code.** Each session runs
  `claude -p --restricted --tools "" --strict-mcp-config` and keeps no
  session. The runtime loads no user or project instructions, settings,
  skills, hooks, or memory. The session's opening event must show EA's
  server connected and no tool but EA's.
- **OpenCode.** Each question starts its own `opencode serve` on the
  loopback interface, behind a one-time password EA generates.
  - **Config.** EA writes the server's whole config
    (`OPENCODE_CONFIG_CONTENT`): EA's MCP server, a reviewer agent whose
    tools and permissions allow only EA's, and no instructions or
    snapshots. Its config directory is empty, and project config and Claude
    Code files are switched off.
  - **Session rule.** The session itself carries a rule that denies every
    action but EA's tools.
  - **`read`, bound to EA.** OpenCode's free models (Zen) serve a session
    only when it offers one of OpenCode's own tools: EA's tools alone were
    refused, and the same tools with OpenCode's `read` were served
    (2026-12-02). EA's plugin, written to the session's directory and named
    in the config, keeps the `read` name but gives it `read_source`'s
    description and parameters and sends its calls to EA's endpoint with
    the session's token. OpenCode's file reader never runs. If OpenCode
    cannot load the plugin, it keeps its own `read`, and the preflight
    stops the review.
  - **Preflight.** First, a session on the same server runs on EA's own
    loopback fake model, named with the question's model ID. The fake
    calls OpenCode's other built-in tools one by one. The question runs
    only if EA's server connected, every model request offered exactly
    EA's tools and `read` with `read_source`'s description and parameters,
    and every other call was refused. A route whose model is
    `ea-preflight/<model>` runs the whole route on that fake, at no cost.
  - **The route's own provider.** A route may name an OpenAI-compatible
    provider the operator's OpenCode login does not hold: its ID (the
    `provider/` in the route's model), HTTPS base URL, the environment
    variable with its key, and the model's context and output limits.
    `opencode_meta_ember_agent_route_v1.json` runs Meta's Muse Ember 1.1
    this way, on `META_MODEL_API_KEY`. EA reads the key from its own
    environment and passes it to the server's environment alone; the
    config names the variable (`{env:...}`), not the key. Only an OpenCode
    route may name one.
  - **Watching and cleanup.** The question's session is watched on the
    server's event stream. Both sessions are deleted from the operator's
    OpenCode database when the question ends.
- **Mistral Vibe.** Each question runs `vibe --prompt-file` headless, with
  its own Vibe home whose whole config EA writes. The config holds EA's
  MCP server, with the token read from the environment rather than
  written, and EA's tools enabled and always allowed. It sets the `ask`
  policy for everything else and turns off project context, connectors,
  telemetry, and update checks.
  - **Built-in tools.** Vibe offers its built-in tools whatever the config
    says, and a headless session cannot approve them, so the `ask` policy
    refuses every call to one. EA's instructions end with a note saying so
    (the same words open the baseline arms' Vibe sessions). Vibe's tool
    lookup, which lists tools and reads nothing, is allowed.
  - **Outcome.** The session's export gives its usage and outcome. Vibe
    only warns when an MCP server does not connect, and EA fails the
    session on that warning.

A session's files go in `<output>.sessions/`, or in a temporary directory
when there is no `--output`. For Claude Code these are the MCP config
(mode 0600, deleted when the session ends), the system prompt, and the
stream-json log. For OpenCode they are the server's log and the event log.
For Vibe they are the Vibe home, the prompts, the streaming log, Vibe's
stderr, and its export.
Patch checks leave this directory out.

Two route fields guard what a route may cost or give away:

- **`free_until`** (UTC, `YYYY-MM-DDTHH:MM:SSZ`): when the model stops
  being free. No review starts after it, and a review under way asks no
  further question; the questions left are unanswered with that reason.
  The Muse Ember route ends at 2026-12-16T07:59:00Z, the end of Meta's free
  week (11:59pm Pacific, December 15); after that the model is billed.
- **Training variants.** A model ID ending `-contributor` is refused on any
  route. Meta names its Contributor-mode models so: they are cheaper
  because Meta may train on the requests' content (prompts, code, files,
  and responses). Standard mode, which every model has, is not trained on;
  Muse Ember has only Standard mode.

EA cannot see the runtime's model requests, so a question is bounded by
`question_budget.max_tool_calls` and `max_seconds`. The last two calls take
only an answer, and a question past either limit is unanswered. These stop
the review:

- the runtime is silent for `max_silence_seconds`;
- it fails, exits without a result, or fails its preflight;
- EA's server does not connect;
- the runtime offers a tool that is not EA's, or a call to one returns
  without an error (Vibe's built-in tools, which it always offers, stop
  the review only if one runs).

A call to a tool the runtime does not offer is refused by the runtime and
is not counted. The record has one call per session, with the runtime's
reported usage, target `claude_code`, `opencode`, or `vibe` and the route's model,
and a finish reason (`answered`, `ended`, `spent`, `timed_out`, `silent`,
`foreign_tool`, or `failed`). Hosted-review consent is required as for any
hosted route. `review qualify --agent-route` checks such runs against
their agent route ([evaluation](./layer6-evaluation.md)).

## Retention And Failure Boundary

The review record keeps each call's question, request ID, target, retry
number, input bytes, usage, finish reason, and failure class with a short
detail. Provider call records keep request, provider, model, and stage
identity, timestamps, context and output digests, byte counts, finish
reason, usage, and failure class. Neither keeps raw prompts, hidden
reasoning, secret values, or failed response bodies; the transcript, when
asked for, keeps the redacted bodies.

The current transport is an in-process, redirect-disabled synchronous Rustls
client with a separate hard response-byte ceiling. Timeout limits the call, but
cancellation cannot interrupt a request already executing inside the blocking
client. This operational limitation is tracked in `docs/known-gaps.md`.
