//! The agent route's file: the runtime, its model and budget, the
//! provider an OpenCode route may name, and the guards on what a route may
//! cost (its model's free window) or give away (a model its provider may
//! train on).

use serde::{Deserialize, Serialize};

use super::super::conversation::FINAL_TURNS;
use crate::RouteTarget;

pub const AGENT_ROUTE_SCHEMA_VERSION: u32 = 1;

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
    /// The model's provider, for a model the runtime does not reach
    /// through its own login (OpenCode only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<AgentProvider>,
    /// When the model stops being free, as UTC `YYYY-MM-DDTHH:MM:SSZ`:
    /// from then on no question starts on the route.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_until: Option<String>,
}

/// An OpenAI-compatible provider the runtime is given for the route's
/// model; its key is read from EA's environment and passed to the runtime
/// alone.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProvider {
    /// The provider's name in the route's `provider/model`.
    pub id: String,
    pub base_url: String,
    /// The environment variable holding the provider's API key.
    pub api_key_env: String,
    pub context_tokens: u64,
    pub max_output_tokens: u64,
}

/// A model ID's suffix for a provider's train-on-your-content variant
/// (Meta's Contributor mode); no route may name one.
const TRAINING_VARIANT: &str = "-contributor";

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
        } else if self.model.ends_with(TRAINING_VARIANT) {
            format!(
                "`{}` is a variant whose provider may train on the review's content",
                self.model
            )
        } else if let Some(problem) = self.provider_problem() {
            problem
        } else if let Some(Err(problem)) = self.free_until.as_deref().map(unix_seconds) {
            problem
        } else {
            return Ok(());
        };
        Err(format!("invalid agent route: {problem}"))
    }

    fn provider_problem(&self) -> Option<String> {
        let provider = self.provider.as_ref()?;
        let named = self
            .model
            .split_once('/')
            .is_some_and(|(id, _)| id == provider.id);
        Some(if self.runtime != AgentRuntimeKind::Opencode {
            "only an OpenCode route names its provider".to_string()
        } else if !named {
            format!("its model is not named `{}/model`", provider.id)
        } else if !provider.base_url.starts_with("https://") {
            "its provider's base URL is not HTTPS".to_string()
        } else if provider.api_key_env.trim().is_empty() {
            "its provider names no key variable".to_string()
        } else if provider.context_tokens == 0 || provider.max_output_tokens == 0 {
            "its provider's token limits are zero".to_string()
        } else {
            return None;
        })
    }

    /// Why no question may start on the route now, if one may not: the
    /// model is past its free window.
    pub fn closed(&self) -> Option<String> {
        let until = self.free_until.as_deref()?;
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_secs());
        match unix_seconds(until) {
            Ok(end) if now < end => None,
            _ => Some(format!(
                "`{}` was free until {until}; the route starts no question after that",
                self.model
            )),
        }
    }

    pub(crate) fn target(&self) -> RouteTarget {
        RouteTarget {
            provider_id: self.runtime.id().to_string(),
            model: self.model.clone(),
        }
    }
}

/// Seconds since the Unix epoch at a UTC `YYYY-MM-DDTHH:MM:SSZ`.
fn unix_seconds(text: &str) -> Result<u64, String> {
    let bad = || format!("`{text}` is not a UTC time written YYYY-MM-DDTHH:MM:SSZ");
    let bytes = text.as_bytes();
    let shaped = bytes.len() == 20
        && bytes.iter().enumerate().all(|(at, byte)| match at {
            4 | 7 => *byte == b'-',
            10 => *byte == b'T',
            13 | 16 => *byte == b':',
            19 => *byte == b'Z',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return Err(bad());
    }
    let number = |from: usize, to: usize| text[from..to].parse::<i64>().unwrap_or(-1);
    let (year, month, day) = (number(0, 4), number(5, 7), number(8, 10));
    let (hour, minute, second) = (number(11, 13), number(14, 16), number(17, 19));
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 59
    {
        return Err(bad());
    }
    // Days from 1970-01-01 to the civil date (Howard Hinnant's algorithm).
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year - era * 400;
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let of_cycle = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    let days = era * 146_097 + of_cycle - 719_468;
    u64::try_from(days * 86_400 + hour * 3_600 + minute * 60 + second).map_err(|_| bad())
}
