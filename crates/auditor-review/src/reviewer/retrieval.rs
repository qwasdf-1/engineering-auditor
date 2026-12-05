//! Retrieval tools: what the reviewer reads beyond the orientation pack.
//! Each call is checked against the map, answered in Markdown that cites
//! host-issued evidence IDs, counted against the review's budget, and
//! logged.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::document::BoundedDocument;
use super::view::RepositoryView;
use crate::{NativeConversationMessage, NativeToolCall, ReviewBrief, ToolSpec};

pub const RETRIEVAL_TOOL_NAMES: [&str; 7] = [
    "read_source",
    "search_text",
    "symbol_info",
    "search_symbols",
    "findings_in",
    "module_overview",
    "history",
];

/// Room for every question of a full review to take its calls; bytes,
/// not calls, are what a question's share mostly limits.
const DEFAULT_CALLS: usize = 256;
const DEFAULT_RESULT_BYTES: usize = 8 * 1024;
/// A reply's calls run until their results reach this, so a reply can
/// batch several reads without one reply growing every later request
/// without bound; the calls after are not run and cost nothing.
const REPLY_RESULT_BYTES: usize = 64 * 1024;
/// What a full review reads: about 128 KiB a question.
const DEFAULT_TOTAL_BYTES: usize = 1280 * 1024;
/// The most calls one question may make: a guard against a runaway
/// question, not a share.
const QUESTION_CALLS: usize = 48;
/// Below this, a result has no room for more than its heading.
const MINIMUM_RESULT_BYTES: usize = 512;

/// What one review may retrieve. A brief can tighten it, never widen it.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievalBudget {
    pub max_calls: usize,
    pub max_result_bytes: usize,
    pub max_total_bytes: usize,
}

impl Default for RetrievalBudget {
    fn default() -> Self {
        Self {
            max_calls: DEFAULT_CALLS,
            max_result_bytes: DEFAULT_RESULT_BYTES,
            max_total_bytes: DEFAULT_TOTAL_BYTES,
        }
    }
}

impl RetrievalBudget {
    /// The most calls one question may make.
    pub fn question_calls(&self) -> usize {
        QUESTION_CALLS.min(self.max_calls)
    }

    /// The brief's lookup-request and context-byte limits, where smaller.
    pub fn tightened_by(mut self, brief: Option<&ReviewBrief>) -> Self {
        if let Some(budgets) = brief.map(|brief| brief.budgets) {
            if let Some(calls) = budgets.max_lookup_requests {
                self.max_calls = self.max_calls.min(calls);
            }
            if let Some(bytes) = budgets.max_context_bytes {
                self.max_total_bytes = self.max_total_bytes.min(bytes);
                self.max_result_bytes = self.max_result_bytes.min(bytes);
            }
        }
        self
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "status", content = "reason")]
pub enum RetrievalOutcome {
    Answered,
    Rejected(String),
}

/// One logged call: what was asked, what came back, and what it cost.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RetrievalRecord {
    pub call_id: String,
    pub tool: String,
    pub arguments: Value,
    #[serde(flatten)]
    pub outcome: RetrievalOutcome,
    pub result_bytes: usize,
    pub evidence_ids: Vec<String>,
}

/// The tools' definitions, as provider adapters declare them; `history`
/// only when the review has a history digest.
pub fn retrieval_tool_specs(with_history: bool) -> Vec<ToolSpec> {
    let string = |description: &str| json!({"type": "string", "description": description});
    let object = |properties: Value, required: &[&str]| {
        json!({
            "type": "object",
            "additionalProperties": false,
            "properties": properties,
            "required": required,
        })
    };
    vec![
        ToolSpec {
            name: "read_source",
            description: "Read a mapped repository file, or lines of it. Returns the text with a source-span evidence ID. A read too long for one result returns the lines from the first that fit and the line the rest continues at.",
            parameters: object(
                json!({
                    "path": string("Repository-relative path of a mapped file."),
                    "start_line": {"type": "integer", "minimum": 1, "description": "First line, 1-based."},
                    "end_line": {"type": "integer", "minimum": 1, "description": "Last line, inclusive."},
                }),
                &["path"],
            ),
            strict: false,
        },
        ToolSpec {
            name: "search_text",
            description: "Find lines containing a plain, case-sensitive text in the repository's tracked files, including tests, build files, and configuration the map leaves out. Shows up to 50 lines with their paths; a line in a mapped file cites a source-span evidence ID, and one in a file the map leaves out is context only, which no claim can cite.",
            parameters: object(
                json!({
                    "query": string("The text, one line of at least 3 characters."),
                    "path": string("Optional file or directory to search under."),
                }),
                &["query"],
            ),
            strict: false,
        },
        ToolSpec {
            name: "symbol_info",
            description: "Describe a symbol: kind, location, metrics, parent and members, base and subtypes, callers and callees from the call graph, entry points, and findings inside it.",
            parameters: object(
                json!({"symbol": string("A symbol: evidence ID, or name (`Type.method` narrows).")}),
                &["symbol"],
            ),
            strict: true,
        },
        ToolSpec {
            name: "search_symbols",
            description: "Find functions, methods, and types whose name contains the query (case-insensitive); exact and prefix matches first.",
            parameters: object(
                json!({
                    "query": string("Part of a symbol name."),
                    "kind": string("Optional symbol kind, such as function, method, class, struct, or field."),
                }),
                &["query"],
            ),
            strict: false,
        },
        ToolSpec {
            name: "findings_in",
            description: "List the findings in a file, module, or symbol, most severe first, each with the values its detector measured or matched.",
            parameters: object(
                json!({"scope": string("A file path or ID, module name or ID, or symbol ID.")}),
                &["scope"],
            ),
            strict: true,
        },
        ToolSpec {
            name: "module_overview",
            description: "Expand one module of the orientation pack: its files, the modules it imports and is imported by, cycles, findings by detector, and entry points.",
            parameters: object(
                json!({"module": string("A module name or ID from the orientation pack.")}),
                &["module"],
            ),
            strict: true,
        },
        ToolSpec {
            name: "history",
            description: "Change history of a mapped file over the history digest's window: commits in all and recently, authors, lines added and removed, and the files most often changed in the same commits, with whether an import links them.",
            parameters: object(
                json!({"path": string("Repository-relative path or file ID of a mapped file.")}),
                &["path"],
            ),
            strict: true,
        },
    ]
    .into_iter()
    .filter(|spec| with_history || spec.name != "history")
    .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadSource {
    pub(super) path: String,
    pub(super) start_line: Option<usize>,
    pub(super) end_line: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TextQuery {
    pub(super) query: String,
    pub(super) path: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SymbolQuery {
    pub(super) symbol: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchQuery {
    pub(super) query: String,
    pub(super) kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ScopeQuery {
    pub(super) scope: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ModuleQuery {
    pub(super) module: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HistoryQuery {
    pub(super) path: String,
}

/// What the current question may retrieve.
struct Allowance {
    calls: usize,
    bytes: usize,
    calls_before: usize,
    bytes_before: usize,
}

/// Answers the reviewer's tool calls over one repository view.
pub struct RetrievalHost<'v, 'a> {
    pub(super) view: &'v RepositoryView<'a>,
    pub(super) root: PathBuf,
    budget: RetrievalBudget,
    calls: usize,
    bytes: usize,
    /// The current question's calls and result bytes: what it may take,
    /// and the review's totals when it started.
    allowance: Allowance,
    /// Result bytes of the current reply's calls.
    reply_bytes: usize,
    issued: BTreeSet<String>,
    log: Vec<RetrievalRecord>,
}

impl<'v, 'a> RetrievalHost<'v, 'a> {
    /// `repo_root` is the tree the map was verified against.
    pub fn new(
        view: &'v RepositoryView<'a>,
        repo_root: &Path,
        budget: RetrievalBudget,
    ) -> Result<Self, String> {
        if budget.max_calls == 0
            || budget.max_result_bytes < MINIMUM_RESULT_BYTES
            || budget.max_total_bytes < budget.max_result_bytes
        {
            return Err("the retrieval budget is empty or inconsistent".to_string());
        }
        Ok(Self {
            view,
            root: repo_root
                .canonicalize()
                .map_err(|error| error.to_string())?,
            budget,
            calls: 0,
            bytes: 0,
            allowance: Allowance {
                calls: budget.max_calls,
                bytes: budget.max_total_bytes,
                calls_before: 0,
                bytes_before: 0,
            },
            reply_bytes: 0,
            issued: BTreeSet::new(),
            log: Vec::new(),
        })
    }

    /// Answers one call as a tool-result message. A rejected call is
    /// answered too, with the reason, so the reviewer can correct it.
    pub fn answer(&mut self, call: &NativeToolCall) -> NativeConversationMessage {
        let (markdown, outcome, evidence_ids) = match self.execute(call) {
            Ok((markdown, ids)) => (markdown, RetrievalOutcome::Answered, ids),
            Err(reason) => (
                format!(
                    "# Tool error\n\n- **Tool:** {}\n- **Reason:** {reason}\n",
                    call.name
                ),
                RetrievalOutcome::Rejected(reason),
                BTreeSet::new(),
            ),
        };
        self.bytes += markdown.len();
        self.reply_bytes += markdown.len();
        self.issued.extend(evidence_ids.iter().cloned());
        self.log.push(RetrievalRecord {
            call_id: call.call_id.clone(),
            tool: call.name.clone(),
            arguments: call.arguments.clone(),
            outcome,
            result_bytes: markdown.len(),
            evidence_ids: evidence_ids.into_iter().collect(),
        });
        NativeConversationMessage::ToolResult {
            call_id: call.call_id.clone(),
            tool_name: call.name.clone(),
            content_markdown: markdown,
        }
    }

    /// Starts the next reply's result allowance.
    pub fn start_reply(&mut self) {
        self.reply_bytes = 0;
    }

    /// Whether the current reply's results used up its allowance.
    pub fn reply_spent(&self) -> bool {
        self.reply_bytes >= REPLY_RESULT_BYTES
    }

    /// The result for a call past the reply's allowance: not run, logged,
    /// or counted, so asking again in the next reply reads it.
    pub fn deferred(&self, call: &NativeToolCall) -> NativeConversationMessage {
        NativeConversationMessage::ToolResult {
            call_id: call.call_id.clone(),
            tool_name: call.name.clone(),
            content_markdown: format!(
                "This reply's results reached their {} KiB allowance, so this {} call was not run and cost nothing; ask for it again in your next reply if you still need it.",
                REPLY_RESULT_BYTES / 1024,
                call.name
            ),
        }
    }

    /// Starts the next question's share of what the review has left:
    /// an equal part of the bytes for each of the `questions_left`, this
    /// one included, so the first questions cannot spend what the later
    /// ones need, and calls up to the per-question guard. What a question
    /// leaves passes to the ones after it.
    pub fn start_question(&mut self, questions_left: usize) {
        let questions_left = questions_left.max(1);
        let calls = self.budget.max_calls.saturating_sub(self.calls);
        let bytes = self.budget.max_total_bytes.saturating_sub(self.bytes);
        self.allowance = Allowance {
            calls: calls.min(self.budget.question_calls()),
            bytes: bytes.div_ceil(questions_left),
            calls_before: self.calls,
            bytes_before: self.bytes,
        };
    }

    /// The tools this review offers.
    pub fn tool_specs(&self) -> Vec<ToolSpec> {
        retrieval_tool_specs(self.view.history.is_some())
    }

    /// Every evidence ID an answered call returned.
    pub fn issued_evidence_ids(&self) -> &BTreeSet<String> {
        &self.issued
    }

    pub fn log(&self) -> &[RetrievalRecord] {
        &self.log
    }

    /// Continues a stopped review's retrieval: its calls stay logged, what
    /// they returned stays citable, and they count against the budget as
    /// they did when made (answered calls and every result's bytes), so a
    /// resumed review gets the same calls as one run.
    pub(crate) fn resume(&mut self, log: &[RetrievalRecord]) {
        for record in log {
            self.calls += usize::from(record.outcome == RetrievalOutcome::Answered);
            self.bytes += record.result_bytes;
            self.issued.extend(record.evidence_ids.iter().cloned());
        }
        self.log = log.to_vec();
    }

    /// Counts one call against the budgets; the byte limit of its result.
    fn admit(&mut self) -> Result<usize, String> {
        const ANSWER: &str = "answer from the evidence already returned";
        if self.calls >= self.budget.max_calls {
            return Err(format!(
                "the review's {} retrieval calls are spent; {ANSWER}",
                self.budget.max_calls
            ));
        }
        let allowance = &self.allowance;
        if self.calls - allowance.calls_before >= allowance.calls {
            return Err(format!(
                "this question's {} retrieval calls are spent; {ANSWER}",
                allowance.calls
            ));
        }
        let review_bytes = self.budget.max_total_bytes.saturating_sub(self.bytes);
        if review_bytes < MINIMUM_RESULT_BYTES {
            return Err(format!("the review's retrieval bytes are spent; {ANSWER}"));
        }
        let question_bytes = (allowance.bytes_before + allowance.bytes).saturating_sub(self.bytes);
        if question_bytes < MINIMUM_RESULT_BYTES {
            return Err(format!(
                "this question's retrieval bytes are spent; {ANSWER}"
            ));
        }
        let limit = self.budget.max_result_bytes.min(question_bytes);
        self.calls += 1;
        Ok(limit)
    }

    fn execute(&mut self, call: &NativeToolCall) -> Result<(String, BTreeSet<String>), String> {
        let limit = self.admit()?;
        if let Some(error) = &call.validation_error {
            return Err(format!("invalid arguments: {error}"));
        }
        let document = match call.name.as_str() {
            "read_source" => self.read_source(&arguments(call)?, limit)?,
            "search_text" => self.search_text(&arguments(call)?)?,
            "symbol_info" => self.symbol_info(&arguments::<SymbolQuery>(call)?.symbol)?,
            "search_symbols" => self.search_symbols(&arguments(call)?)?,
            "findings_in" => self.findings_in(&arguments::<ScopeQuery>(call)?.scope)?,
            "module_overview" => self.module_overview(&arguments::<ModuleQuery>(call)?.module)?,
            "history" => self.history(&arguments::<HistoryQuery>(call)?.path)?,
            other => return Err(format!("unknown tool `{other}`")),
        };
        let rendered = render(document, limit, &self.view.source_digest)?;
        Ok((rendered.0, rendered.1))
    }
}

fn arguments<T: DeserializeOwned>(call: &NativeToolCall) -> Result<T, String> {
    serde_json::from_value(call.arguments.clone())
        .map_err(|error| format!("invalid arguments: {error}"))
}

fn render(
    document: BoundedDocument,
    limit: usize,
    source_digest: &str,
) -> Result<(String, BTreeSet<String>), String> {
    document
        .render(limit, source_digest)
        .map(|rendered| (rendered.markdown, rendered.evidence_ids))
        .map_err(|error| {
            format!("the result does not fit the {limit}-byte limit ({error}); narrow the request, such as to a line range")
        })
}
