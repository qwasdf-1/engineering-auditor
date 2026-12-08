//! The agent route: each question is one session on an agent runtime
//! (Claude Code, OpenCode, or Mistral Vibe), which reaches a model through
//! the runtime's own login.
//! EA serves the question's tools over a local MCP endpoint ([`endpoint`])
//! and answers every call through the question's session, as the direct
//! route answers a provider turn's calls; the runtime gets no tool of its
//! own.
//!
//! EA cannot see the runtime's model requests, so a question is bounded by
//! its tool calls and its time. The runtime's silence, its failure, or a
//! tool it offers or runs beyond EA's stops the review.

mod claude_code;
mod endpoint;
mod opencode;
mod process;
mod vibe;

use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::calls::QuestionSpend;
use super::conversation::FINAL_TURNS;
use super::progress::Progress;
use super::record::{EngineeringReview, ReviewCall, Spend};
use super::session::QuestionSession;
use super::Ending;
use crate::provider::schema_validation::validate_schema;
use crate::{
    NativeConversationMessage, NativeToolCall, ProviderFailureClass, QuestionAnswer, RouteTarget,
    StableId, ToolSpec, Usage,
};

pub use claude_code::ClaudeCodeRuntime;
use endpoint::{Endpoint, McpCall};
pub use opencode::OpencodeRuntime;
pub use vibe::{VibeRuntime, LOGIN as VIBE_LOGIN};

pub const AGENT_ROUTE_SCHEMA_VERSION: u32 = 1;
/// How long a runtime has to end its session after the answer is accepted.
const CLOSING_GRACE: Duration = Duration::from_secs(30);
const TICK: Duration = Duration::from_millis(200);
const CLOSED: &str = "This question is closed: end your reply now, with no further tool call.";
const ANSWER_NOW: &str = "This question's tool calls are nearly spent and reading is over: send your answer now with one answer_question call (revising a held answer if there is one), from the evidence already returned.";

/// A review route through an agent runtime.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRoute {
    pub schema_version: u32,
    pub runtime: AgentRuntimeKind,
    /// The model, as the runtime names it.
    pub model: String,
    pub question_budget: AgentBudget,
    /// The longest the runtime may go without an event or a tool call
    /// before the review stops.
    pub max_silence_seconds: u64,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRuntimeKind {
    ClaudeCode,
    /// OpenCode; its model is named `provider/model`.
    Opencode,
    /// Mistral Vibe, on the operator's Mistral key; its model is named as
    /// Vibe's model catalog names it.
    Vibe,
}

impl AgentRuntimeKind {
    pub fn id(self) -> &'static str {
        match self {
            Self::ClaudeCode => "claude_code",
            Self::Opencode => "opencode",
            Self::Vibe => "vibe",
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentBudget {
    pub max_tool_calls: usize,
    pub max_seconds: u64,
}

impl AgentRoute {
    pub fn parse(text: &str) -> Result<Self, String> {
        let route: Self =
            serde_json::from_str(text).map_err(|error| format!("invalid agent route: {error}"))?;
        route.validate()?;
        Ok(route)
    }

    pub fn validate(&self) -> Result<(), String> {
        let budget = self.question_budget;
        let problem = if self.schema_version != AGENT_ROUTE_SCHEMA_VERSION {
            format!("its schema version is not {AGENT_ROUTE_SCHEMA_VERSION}")
        } else if self.model.trim().is_empty() {
            "it names no model".to_string()
        } else if budget.max_tool_calls <= FINAL_TURNS || budget.max_seconds == 0 {
            format!("a question needs more than {FINAL_TURNS} tool calls and some time")
        } else if self.max_silence_seconds == 0 {
            "its silence limit is zero".to_string()
        } else {
            return Ok(());
        };
        Err(format!("invalid agent route: {problem}"))
    }

    pub(crate) fn target(&self) -> RouteTarget {
        RouteTarget {
            provider_id: self.runtime.id().to_string(),
            model: self.model.clone(),
        }
    }
}

/// An agent runtime that runs one question's session against EA's MCP
/// endpoint.
pub trait AgentRuntime {
    /// Starts the session; it reports through `events` until it ends or is
    /// stopped.
    fn start(
        &self,
        launch: &AgentLaunch<'_>,
        events: AgentEvents,
    ) -> Result<Box<dyn AgentSession>, String>;
}

/// What a runtime session is started with.
pub struct AgentLaunch<'l> {
    pub question_id: &'l str,
    pub model: &'l str,
    /// EA's instructions, in place of the runtime's own.
    pub system: &'l str,
    /// The question's first message.
    pub opening: &'l str,
    /// EA's MCP endpoint and the bearer token this question's calls carry.
    pub endpoint: &'l str,
    pub token: &'l str,
    /// The name the runtime gives EA's server.
    pub server: &'l str,
    /// EA's tool names; the runtime must offer these and no others.
    pub tools: &'l [&'static str],
    /// EA's `read_source`, when the question has it; OpenCode offers it
    /// under OpenCode's own `read` name as well.
    pub read_source: Option<&'l ToolSpec>,
}

/// A running session; stopping it ends the runtime's process.
pub trait AgentSession {
    fn stop(&mut self);
}

/// Where a runtime session reports what it does.
#[derive(Clone)]
pub struct AgentEvents {
    session: u64,
    sender: Sender<Event>,
}

impl AgentEvents {
    /// The runtime offered or ran a tool that is not EA's.
    pub fn foreign_tool(&self, name: &str) {
        self.send(RuntimeEvent::Foreign(name.to_string()));
    }

    /// The model's token use so far.
    pub fn usage(&self, usage: Usage) {
        self.send(RuntimeEvent::Usage(usage));
    }

    /// Any sign of life: a message, a step.
    pub fn activity(&self) {
        self.send(RuntimeEvent::Activity);
    }

    /// The session ended: `Ok` when the runtime finished its turn, `Err`
    /// with the reason when it failed.
    pub fn finished(&self, outcome: Result<(), String>) {
        self.send(RuntimeEvent::Finished(outcome));
    }

    fn send(&self, event: RuntimeEvent) {
        let _ = self.sender.send(Event::Runtime(self.session, event));
    }
}

enum Event {
    Call(McpCall),
    Runtime(u64, RuntimeEvent),
}

enum RuntimeEvent {
    Foreign(String),
    Usage(Usage),
    Activity,
    Finished(Result<(), String>),
}

/// How a session ended.
enum End {
    Answered,
    Finished(Result<(), String>),
    Spent,
    TimedOut,
    Silent,
    Foreign(String),
}

/// What one session has done.
struct Seen {
    started: Instant,
    heard: Instant,
    calls: usize,
    usage: Usage,
    answer: Option<QuestionAnswer>,
    accepted: Option<Instant>,
}

/// The agent route's caller: the runtime, EA's endpoint, and what the
/// review's sessions spent.
pub(super) struct AgentCaller<'a> {
    route: &'a AgentRoute,
    runtime: &'a dyn AgentRuntime,
    endpoint: Endpoint,
    sender: Sender<Event>,
    events: Receiver<Event>,
    session: u64,
    pub(super) spend: Spend,
    pub(super) calls: Vec<ReviewCall>,
    pub(super) progress: Progress<'a>,
}

impl<'a> AgentCaller<'a> {
    pub(super) fn new(
        route: &'a AgentRoute,
        runtime: &'a dyn AgentRuntime,
        progress: Option<&'a dyn Fn(&str)>,
    ) -> Result<Self, String> {
        route.validate()?;
        let (sender, events) = channel();
        Ok(Self {
            route,
            runtime,
            endpoint: Endpoint::start(sender.clone())?,
            sender,
            events,
            session: 0,
            spend: Spend::default(),
            calls: Vec::new(),
            progress: Progress::new(progress),
        })
    }

    pub(super) fn resume(&mut self, prior: &EngineeringReview) {
        self.calls = prior.calls.clone();
        self.spend = prior.spend;
    }

    /// Sessions earlier runs opened for a question.
    pub(super) fn question_spend(&self, question_id: &StableId) -> QuestionSpend {
        let mut spent = QuestionSpend::default();
        spent.requests = self
            .calls
            .iter()
            .filter(|call| &call.question_id == question_id)
            .count();
        spent
    }

    /// Asks the question in one runtime session.
    pub(super) fn converse(&mut self, session: &mut QuestionSession<'_, '_, '_, '_, '_>) -> Ending {
        let token = match token() {
            Ok(token) => token,
            Err(reason) => {
                session.stop(&reason, true);
                return Ending::Unanswered(reason);
            }
        };
        self.session += 1;
        let (end, seen) = self.run(session, &token);
        self.endpoint.close();
        let question = session.conversation.question;
        session.conversation.spent.requests += 1;
        let input_bytes = session.review.system.len() + session.conversation.user.len();
        let (finish, failure, reason, stops) = ending(&end);
        let unanswered = seen.answer.is_none();
        self.calls.push(ReviewCall {
            question_id: question.question_id.clone(),
            request_id: format!(
                "{}#{}",
                question.question_id.as_str(),
                session.conversation.spent.requests
            ),
            target: self.route.target(),
            retry: 0,
            input_bytes,
            usage: seen.usage,
            finish_reason: Some(finish.to_string()),
            failure: failure.filter(|_| unanswered),
            failure_detail: unanswered.then(|| reason.clone()),
        });
        self.spend.add_request(input_bytes, 0);
        self.spend.add_usage(seen.usage);
        match seen.answer {
            Some(answer) => Ending::Answered(Box::new(answer), self.route.target()),
            None => {
                session.stop(&reason, stops);
                Ending::Unanswered(reason)
            }
        }
    }

    /// Starts the runtime on the question and answers its calls until the
    /// session ends.
    fn run(
        &mut self,
        session: &mut QuestionSession<'_, '_, '_, '_, '_>,
        token: &str,
    ) -> (End, Seen) {
        let tools = session.conversation.tools.clone();
        let names = tools.iter().map(|tool| tool.name).collect::<Vec<_>>();
        self.endpoint.open(self.session, token, &tools);
        let url = self.endpoint.url();
        let launch = AgentLaunch {
            question_id: session.conversation.question.question_id.as_str(),
            model: &self.route.model,
            system: &session.review.system,
            opening: &session.conversation.user,
            endpoint: &url,
            token,
            server: endpoint::SERVER_NAME,
            tools: &names,
            read_source: tools.iter().find(|tool| tool.name == "read_source"),
        };
        let events = AgentEvents {
            session: self.session,
            sender: self.sender.clone(),
        };
        let started = self.runtime.start(&launch, events);
        let now = Instant::now();
        let mut seen = Seen {
            started: now,
            heard: now,
            calls: 0,
            usage: Usage::default(),
            answer: None,
            accepted: None,
        };
        let end = match started {
            Ok(mut running) => {
                let end = self.watch(session, &tools, &mut seen);
                running.stop();
                end
            }
            Err(reason) => End::Finished(Err(reason)),
        };
        (end, seen)
    }

    /// Answers the session's calls until it ends, a limit is reached, or
    /// the answer is accepted and the runtime had its grace to finish.
    fn watch(
        &mut self,
        session: &mut QuestionSession<'_, '_, '_, '_, '_>,
        tools: &[ToolSpec],
        seen: &mut Seen,
    ) -> End {
        loop {
            let end = match self.events.recv_timeout(TICK) {
                Ok(Event::Call(call)) => self.reply(session, tools, call, seen),
                Ok(Event::Runtime(number, event)) if number == self.session => {
                    seen.heard = Instant::now();
                    runtime_end(event, seen)
                }
                Ok(Event::Runtime(..)) | Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => Some(End::Finished(Err(
                    "the review's event channel closed".to_string(),
                ))),
            };
            if let Some(end) = end.or_else(|| self.limit(seen)) {
                return end;
            }
        }
    }

    /// Answers one call; the end it brings, if any.
    fn reply(
        &self,
        session: &mut QuestionSession<'_, '_, '_, '_, '_>,
        tools: &[ToolSpec],
        call: McpCall,
        seen: &mut Seen,
    ) -> Option<End> {
        if call.session != self.session {
            let _ = call.reply.send(CLOSED.to_string());
            return None;
        }
        seen.heard = Instant::now();
        let max_calls = self.route.question_budget.max_tool_calls;
        let spent = seen.calls >= max_calls;
        let text = if seen.answer.is_some() || spent {
            CLOSED.to_string()
        } else {
            seen.calls += 1;
            answer(session, tools, &call, seen, max_calls)
        };
        let _ = call.reply.send(text);
        // The runtime waited on EA (a patch check can take minutes), so its
        // silence counts from the result.
        seen.heard = Instant::now();
        (spent && seen.answer.is_none()).then_some(End::Spent)
    }

    /// The limit the session reached, if any: the answer's grace, the
    /// question's time, the runtime's silence.
    fn limit(&self, seen: &Seen) -> Option<End> {
        let now = Instant::now();
        let budget = self.route.question_budget;
        let silence = Duration::from_secs(self.route.max_silence_seconds);
        match seen.accepted {
            Some(at) => (now.duration_since(at) >= CLOSING_GRACE).then_some(End::Answered),
            None if now.duration_since(seen.started) >= Duration::from_secs(budget.max_seconds) => {
                Some(End::TimedOut)
            }
            None => (now.duration_since(seen.heard) >= silence).then_some(End::Silent),
        }
    }
}

/// The end a runtime event brings, if any.
fn runtime_end(event: RuntimeEvent, seen: &mut Seen) -> Option<End> {
    match event {
        RuntimeEvent::Foreign(name) => Some(End::Foreign(name)),
        RuntimeEvent::Usage(usage) => {
            seen.usage = usage;
            None
        }
        RuntimeEvent::Activity => None,
        RuntimeEvent::Finished(_) if seen.answer.is_some() => Some(End::Answered),
        RuntimeEvent::Finished(outcome) => Some(End::Finished(outcome)),
    }
}

/// The result of one call, run through the question's session.
fn answer(
    session: &mut QuestionSession<'_, '_, '_, '_, '_>,
    tools: &[ToolSpec],
    call: &McpCall,
    seen: &mut Seen,
    max_calls: usize,
) -> String {
    let validation_error = tools
        .iter()
        .find(|spec| spec.name == call.name)
        .map_or_else(
            || Some("tool is not available in this question".to_string()),
            |spec| validate_schema(&call.arguments, &spec.parameters).err(),
        );
    let native = NativeToolCall::new(
        &call.id,
        &call.name,
        call.arguments.clone(),
        call.arguments.to_string(),
    )
    .with_validation_error(validation_error);
    // The runtime sends calls one at a time, so each is its own reply.
    session.start_reply();
    let text = match session.call(&native) {
        NativeConversationMessage::ToolResult {
            content_markdown, ..
        }
        | NativeConversationMessage::UserCorrection { content_markdown }
        | NativeConversationMessage::UserContinuation { content_markdown } => content_markdown,
        NativeConversationMessage::Assistant { .. } => String::new(),
    };
    if let Some(accepted) = session.take_answer() {
        seen.answer = Some(accepted);
        seen.accepted = Some(Instant::now());
        return format!("{text}\n\n{CLOSED}");
    }
    // The last calls take only an answer, so a question that read until
    // its calls ran out still gets answered.
    if !session.conversation.answering && max_calls - seen.calls <= FINAL_TURNS {
        session.conversation.answering = true;
        return format!("{text}\n\n{ANSWER_NOW}");
    }
    text
}

/// The record's finish reason, failure class, and reason for a session's
/// end, and whether it stops the review.
fn ending(end: &End) -> (&'static str, Option<ProviderFailureClass>, String, bool) {
    match end {
        End::Answered => ("answered", None, String::new(), false),
        End::Finished(Ok(())) => (
            "ended",
            None,
            "the agent ended its session without an accepted answer".to_string(),
            false,
        ),
        End::Finished(Err(reason)) => (
            "failed",
            Some(ProviderFailureClass::Unavailable),
            format!("the agent runtime failed: {reason}"),
            true,
        ),
        End::Spent => (
            "spent",
            None,
            "the question's tool calls are spent".to_string(),
            false,
        ),
        End::TimedOut => (
            "timed_out",
            Some(ProviderFailureClass::Timeout),
            "the question's time is spent".to_string(),
            false,
        ),
        End::Silent => (
            "silent",
            Some(ProviderFailureClass::Timeout),
            "the agent runtime went silent".to_string(),
            true,
        ),
        End::Foreign(name) => (
            "foreign_tool",
            Some(ProviderFailureClass::Policy),
            format!("the agent runtime offered or ran `{name}`, a tool that is not EA's"),
            true,
        ),
    }
}

/// A bearer token for one question's calls, from the system's randomness.
fn token() -> Result<String, String> {
    use std::io::Read;
    let mut bytes = [0u8; 32];
    std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut bytes))
        .map_err(|error| format!("no randomness for the endpoint token: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
