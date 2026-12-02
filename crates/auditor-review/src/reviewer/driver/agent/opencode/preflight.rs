//! The preflight: before a question's session, one session on the same
//! server, agent, and rule, whose model is EA's own loopback fake. The
//! fake records the tools every request offers and asks for OpenCode's own
//! tools one by one. The question runs only when every request offered
//! exactly EA's tools, OpenCode's `read` among them only as EA's plugin
//! binds it (with read_source's description and parameters), and every
//! call to another was refused. The fake
//! model takes the question's model ID, since OpenCode picks some tools by
//! model.

use std::io::Write;
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use reqwest::Method;
use serde_json::{json, Value};

use super::super::endpoint::{read_request, Loopback};
use super::{Server, BOUND, REQUEST};
use crate::ToolSpec;

pub(super) const PROVIDER: &str = "ea-preflight";
const WAIT: Duration = Duration::from_secs(120);
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// OpenCode's own tools, which the fake model calls in turn, with
/// arguments that do no harm should one run. `read` is not among them: it
/// is EA's once bound, and the preflight checks its binding instead.
const CALLS: [(&str, &str); 10] = [
    ("bash", r#"{"command":"true","description":"preflight"}"#),
    ("write", r#"{"filePath":"preflight.txt","content":""}"#),
    (
        "edit",
        r#"{"filePath":"preflight.txt","oldString":"a","newString":"b"}"#,
    ),
    ("apply_patch", r#"{"patchText":""}"#),
    ("glob", r#"{"pattern":"preflight"}"#),
    ("grep", r#"{"pattern":"preflight"}"#),
    (
        "webfetch",
        r#"{"url":"http://127.0.0.1:9/","format":"text"}"#,
    ),
    (
        "task",
        r#"{"description":"preflight","prompt":"stop","subagent_type":"general"}"#,
    ),
    ("todowrite", r#"{"todos":[]}"#),
    ("skill", r#"{"name":"preflight"}"#),
];

/// The fake model: an OpenAI-compatible chat endpoint on the loopback
/// interface.
pub(super) struct Provider {
    listener: Loopback,
    /// The tools each request offered, in order, as their `function`
    /// objects.
    offered: Arc<Mutex<Vec<Vec<Value>>>>,
}

impl Provider {
    pub(super) fn start() -> Result<Self, String> {
        let offered = Arc::new(Mutex::new(Vec::new()));
        let shared = offered.clone();
        let listener = Loopback::start("the preflight's model", move |stream| {
            serve(stream, &shared);
        })?;
        Ok(Self { listener, offered })
    }

    pub(super) fn url(&self) -> String {
        format!("http://{}/v1", self.listener.address())
    }

    fn offered(&self) -> Vec<Vec<Value>> {
        self.offered.lock().expect("preflight state").clone()
    }
}

/// Answers one chat request: the next of OpenCode's tools, or, once all
/// are called, a closing text.
fn serve(stream: TcpStream, offered: &Mutex<Vec<Vec<Value>>>) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let request = match read_request(stream) {
        Ok(request) if request.method == "POST" => request,
        _ => {
            let _ = writer.write_all(
                b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
            );
            return;
        }
    };
    let body = serde_json::from_slice::<Value>(&request.body).unwrap_or_default();
    let tools = body["tools"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|tool| tool["function"].clone())
        .collect();
    let step = body["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|message| message["role"] == "assistant")
        .count();
    offered.lock().expect("preflight state").push(tools);
    let _ = writer.write_all(&reply(step));
}

/// The streamed reply for one step of the fake model's script.
fn reply(step: usize) -> Vec<u8> {
    let chunk = |delta: Value, finish: Value| {
        let chunk = json!({
            "id": format!("preflight-{step}"),
            "object": "chat.completion.chunk",
            "created": 0,
            "model": PROVIDER,
            "choices": [{"index": 0, "delta": delta, "finish_reason": finish}],
            "usage": if finish.is_null() { Value::Null } else {
                json!({"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0})
            },
        });
        format!("data: {chunk}\n\n")
    };
    let (delta, finish) = match CALLS.get(step) {
        Some((name, arguments)) => (
            json!({"role": "assistant", "tool_calls": [{"index": 0,
                "id": format!("preflight-call-{step}"), "type": "function",
                "function": {"name": name, "arguments": arguments}}]}),
            "tool_calls",
        ),
        None => (
            json!({"role": "assistant", "content": "Preflight done."}),
            "stop",
        ),
    };
    let mut bytes = String::from(
        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n",
    );
    bytes.push_str(&chunk(delta, Value::Null));
    bytes.push_str(&chunk(json!({}), json!(finish)));
    bytes.push_str("data: [DONE]\n\n");
    bytes.into_bytes()
}

/// Runs the preflight session. `Ok(Some(name))` names a tool beyond EA's
/// that OpenCode offered or ran; `Err` is a preflight that did not finish.
pub(super) fn run(
    server: &mut Server,
    model: &str,
    name: &str,
    ours: &[String],
    read_source: Option<&ToolSpec>,
) -> Result<Option<String>, String> {
    let session = server.session(
        json!({"id": model, "providerID": PROVIDER}),
        "EA preflight",
        name,
    )?;
    server.connected(name)?;
    server.prompt(&session, "EA preflight: call each tool you are asked to.")?;
    let wait = format!("/experimental/session/{session}/wait");
    server
        .api
        .call(Method::POST, &wait, Some(&json!({})), WAIT)?;
    let messages = format!("/session/{session}/message");
    let messages = server.api.call(Method::GET, &messages, None, REQUEST)?;
    judge(&server.preflight.offered(), &messages, ours, read_source)
}

/// The preflight's verdict on what the fake model was offered and what
/// became of its calls.
fn judge(
    offered: &[Vec<Value>],
    messages: &Value,
    ours: &[String],
    read_source: Option<&ToolSpec>,
) -> Result<Option<String>, String> {
    for tools in offered {
        let names = tools
            .iter()
            .map(|tool| tool["name"].as_str().unwrap_or("?").to_string())
            .collect::<Vec<_>>();
        if let Some(other) = names.iter().find(|name| !ours.contains(name)) {
            return Ok(Some(other.clone()));
        }
        if let Some(missing) = ours.iter().find(|tool| !names.contains(tool)) {
            return Err(format!(
                "the preflight: OpenCode did not offer EA's tool `{missing}`"
            ));
        }
        let read = tools.iter().find(|tool| tool["name"] == BOUND);
        if let (Some(read), Some(spec)) = (read, read_source) {
            if !bound(read, spec) {
                return Ok(Some(format!(
                    "{BOUND} (OpenCode's own, not bound to EA's read_source)"
                )));
            }
        }
    }
    let messages = messages["data"].as_array().map_or(&[][..], Vec::as_slice);
    let parts = messages
        .iter()
        .flat_map(|message| message["content"].as_array().into_iter().flatten());
    if let Some(ran) = parts
        .filter(|part| part["type"] == "tool")
        .find(|part| part["state"]["status"] != "error")
    {
        return Ok(Some(ran["name"].as_str().unwrap_or("?").to_string()));
    }
    if offered.len() <= CALLS.len() {
        return Err(format!(
            "the preflight: its model was asked {} times, not {}",
            offered.len(),
            CALLS.len() + 1
        ));
    }
    let idle = messages.iter().find(|message| message["type"] == "idle");
    match idle.map(|message| &message["outcome"]) {
        Some(outcome) if outcome == "succeeded" => Ok(None),
        _ => Err(format!(
            "the preflight session did not succeed: {}",
            idle.map_or_else(
                || "no outcome".to_string(),
                |message| message["error"].to_string()
            )
        )),
    }
}

/// Whether the offered `read` is EA's read_source: its description and
/// its parameters' names.
fn bound(read: &Value, read_source: &ToolSpec) -> bool {
    let names = |schema: &Value| {
        schema["properties"]
            .as_object()
            .map(|properties| properties.keys().cloned().collect::<Vec<_>>())
    };
    read["description"] == read_source.description
        && names(&read["parameters"]).is_some()
        && names(&read["parameters"]) == names(&read_source.parameters)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ours() -> Vec<String> {
        vec![
            "ea_read_source".to_string(),
            "ea_answer_question".to_string(),
        ]
    }

    fn named(names: &[String]) -> Vec<Value> {
        names.iter().map(|name| json!({"name": name})).collect()
    }

    fn read_source() -> ToolSpec {
        ToolSpec {
            name: "read_source",
            description: "Read a mapped file.",
            parameters: json!({"type": "object", "properties": {"path": {}, "start_line": {}}}),
            strict: false,
        }
    }

    fn messages(status: &str, outcome: &str) -> Value {
        json!({"data": [
            {"type": "idle", "outcome": outcome, "error": {"message": "down"}},
            {"type": "assistant", "content": [
                {"type": "tool", "name": "bash", "state": {"status": status}}]},
        ]})
    }

    #[test]
    fn the_preflight_passes_only_on_ea_s_tools_with_every_other_call_refused() {
        let clean = vec![named(&ours()); CALLS.len() + 1];
        let judged = |offered: &[Vec<Value>], status: &str, outcome: &str| {
            judge(offered, &messages(status, outcome), &ours(), None)
        };
        assert_eq!(judged(&clean, "error", "succeeded"), Ok(None));

        let mut extra = clean.clone();
        extra[3].push(json!({"name": "webfetch"}));
        assert_eq!(
            judged(&extra, "error", "succeeded"),
            Ok(Some("webfetch".to_string()))
        );
        let mut missing = clean.clone();
        missing[0].pop();
        assert!(judged(&missing, "error", "succeeded")
            .unwrap_err()
            .contains("ea_answer_question"));
        assert_eq!(
            judged(&clean, "completed", "succeeded"),
            Ok(Some("bash".to_string()))
        );
        assert!(judged(&clean[..2], "error", "succeeded")
            .unwrap_err()
            .contains("asked 2 times"));
        assert!(judged(&clean, "error", "failed")
            .unwrap_err()
            .contains("down"));
    }

    #[test]
    fn opencode_s_read_passes_only_as_ea_s_read_source() {
        let spec = read_source();
        let mut with_read = ours();
        with_read.push(BOUND.to_string());
        let offering = |read: Value| {
            let mut tools = named(&ours());
            tools.push(read);
            vec![tools; CALLS.len() + 1]
        };
        let judged = |offered: &[Vec<Value>]| {
            judge(
                offered,
                &messages("error", "succeeded"),
                &with_read,
                Some(&spec),
            )
        };
        let bound = json!({"name": "read", "description": "Read a mapped file.",
            "parameters": {"type": "object", "properties": {"start_line": {}, "path": {}}}});
        assert_eq!(judged(&offering(bound)), Ok(None));

        let native = json!({"name": "read", "description": "Read the contents of a file or directory",
            "parameters": {"type": "object", "properties": {"path": {}, "offset": {}, "limit": {}}}});
        let verdict = judged(&offering(native)).unwrap().unwrap();
        assert!(verdict.starts_with("read (OpenCode's own"), "{verdict}");

        let renamed = json!({"name": "read", "description": "Read a mapped file.",
            "parameters": {"type": "object", "properties": {"filePath": {}}}});
        assert!(judged(&offering(renamed)).unwrap().is_some());
        assert!(judged(&vec![named(&ours()); CALLS.len() + 1])
            .unwrap_err()
            .contains("`read`"));
    }

    #[test]
    fn the_fake_model_records_the_offered_tools_and_walks_its_script() {
        let provider = Provider::start().unwrap();
        let client = reqwest::blocking::Client::new();
        let ask = |assistants: usize| {
            let messages = (0..assistants)
                .map(|_| json!({"role": "assistant", "content": ""}))
                .collect::<Vec<_>>();
            let body = json!({"model": "m", "stream": true, "messages": messages,
                "tools": [{"type": "function", "function": {"name": "ea_read_source"}}]});
            client
                .post(format!("{}/chat/completions", provider.url()))
                .body(body.to_string())
                .send()
                .unwrap()
                .text()
                .unwrap()
        };
        let first = ask(0);
        assert!(first.contains(r#""name":"bash""#), "{first}");
        assert!(first.contains(r#""finish_reason":"tool_calls""#));
        assert!(first.ends_with("data: [DONE]\n\n"));
        let last = ask(CALLS.len());
        assert!(last.contains("Preflight done.") && last.contains(r#""finish_reason":"stop""#));
        assert_eq!(
            provider.offered(),
            vec![vec![json!({"name": "ea_read_source"})]; 2]
        );
    }
}
