//! OpenCode as a review runtime, on the operator's own OpenCode login.
//! Each question starts `opencode serve` on the loopback interface, in an
//! empty directory with a minimal environment and an empty config
//! directory. Its whole configuration comes from EA: no project config, no
//! Claude Code compatibility files, a primary agent whose tools and
//! permissions are EA's MCP server's alone, and the same rule on the
//! session. OpenCode's own `read` is kept but bound to EA's `read_source`
//! by EA's plugin (`ea_read.ts`), since OpenCode's free tier serves only a
//! session that offers one of OpenCode's tools. A preflight session on a
//! loopback fake model checks that rule and that binding before the
//! question's session starts ([`preflight`]). The question's
//! session is watched on the server's event stream; a tool that is not
//! EA's ends the review. Both sessions are deleted when the question ends,
//! since OpenCode keeps sessions in the operator's own database.

mod preflight;

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Sender};
use std::thread;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Response};
use reqwest::Method;
use serde_json::{json, Value};

use super::process::{minimal_environment, spawn_logged, SessionDirectory};
use super::{token, AgentEvents, AgentLaunch, AgentRuntime, AgentSession, TICK};
use crate::Usage;

/// What OpenCode is told to leave out, besides the config EA gives it.
const DISABLED: [&str; 3] = [
    "OPENCODE_DISABLE_PROJECT_CONFIG",
    "OPENCODE_DISABLE_CLAUDE_CODE",
    "OPENCODE_DISABLE_AUTOUPDATE",
];
const AGENT: &str = "ea-reviewer";
/// OpenCode's tool that EA's plugin binds to `read_source`.
const BOUND: &str = "read";
/// EA's plugin, written as a package in each session's directory, since
/// OpenCode loads no plugin from a lone file.
const PLUGIN: &str = include_str!("ea_read.ts");
const PLUGIN_PACKAGE: &str = r#"{"name":"ea-read","version":"0.0.0","private":true,"type":"module","exports":{".":"./index.ts","./server":"./index.ts"}}"#;
const LISTENING: &str = "server listening on http://127.0.0.1:";
const STARTUP: Duration = Duration::from_secs(60);
const CONNECT: Duration = Duration::from_secs(30);
const REQUEST: Duration = Duration::from_secs(30);

pub struct OpencodeRuntime {
    /// The `opencode` executable.
    pub executable: PathBuf,
    /// Where each session's directory and logs go.
    pub work_dir: PathBuf,
}

impl AgentRuntime for OpencodeRuntime {
    fn start(
        &self,
        launch: &AgentLaunch<'_>,
        events: AgentEvents,
    ) -> Result<Box<dyn AgentSession>, String> {
        let (provider, model) = launch
            .model
            .split_once('/')
            .filter(|(provider, model)| !provider.is_empty() && !model.is_empty())
            .ok_or_else(|| {
                format!(
                    "an OpenCode model is named `provider/model`, not `{}`",
                    launch.model
                )
            })?;
        let key = launch
            .provider
            .map(|provider| {
                std::env::var(&provider.api_key_env)
                    .ok()
                    .filter(|key| !key.trim().is_empty())
                    .map(|key| (provider.api_key_env.as_str(), key))
                    .ok_or_else(|| format!("`{}` is not set", provider.api_key_env))
            })
            .transpose()?;
        let files = SessionFiles::make(&self.work_dir, launch.question_id)?;
        let fake = preflight::Provider::start()?;
        let config = config(launch, &fake.url(), model, &files.plugin);
        let mut environment = vec![
            ("EA_MCP_ENDPOINT", launch.endpoint),
            ("EA_MCP_TOKEN", launch.token),
        ];
        environment.extend(key.as_ref().map(|(name, key)| (*name, key.as_str())));
        let mut server = Server::start(&self.executable, &files, &config, &environment, fake)?;
        let mut ours = launch
            .tools
            .iter()
            .map(|name| format!("{}_{name}", launch.server))
            .collect::<Vec<_>>();
        if launch.read_source.is_some() {
            ours.push(BOUND.to_string());
        }
        if let Some(name) =
            preflight::run(&mut server, model, launch.server, &ours, launch.read_source)?
        {
            events.foreign_tool(&name);
            return Ok(Box::new(server));
        }
        let session = server.session(
            json!({"id": model, "providerID": provider}),
            launch.question_id,
            launch.server,
        )?;
        let stream = server.api.events()?;
        let (opened, open) = channel();
        let reader = EventReader {
            events,
            session: session.clone(),
            tools: ours,
            log: files.events.clone(),
            stderr: files.session.stderr.clone(),
            others: BTreeMap::new(),
        };
        thread::spawn(move || reader.read(stream, &opened));
        open.recv_timeout(CONNECT)
            .map_err(|_| "OpenCode's event stream did not open".to_string())?;
        server.prompt(&session, launch.opening)?;
        Ok(Box::new(server))
    }
}

/// The server's whole configuration: the preflight's model, the route's
/// own provider if it names one (its key read from the server's
/// environment, never written into the config), EA's MCP server and plugin,
/// and the reviewer agent on EA's tools only.
fn config(launch: &AgentLaunch<'_>, preflight_url: &str, model: &str, plugin: &Path) -> Value {
    let ours = format!("{}_*", launch.server);
    let mut config = json!({
        "$schema": "https://opencode.ai/config.json",
        "autoupdate": false,
        "share": "disabled",
        "snapshot": false,
        "instructions": [],
        "plugin": [plugin],
        "provider": {preflight::PROVIDER: {
            "npm": "@ai-sdk/openai-compatible",
            "name": "EA preflight",
            "options": {"baseURL": preflight_url, "apiKey": "preflight"},
            "models": {model: {"name": "EA preflight", "tool_call": true}},
        }},
        "mcp": {launch.server: {
            "type": "remote",
            "url": launch.endpoint,
            "headers": {"Authorization": format!("Bearer {}", launch.token)},
            "enabled": true,
        }},
        "agent": {AGENT: {
            "description": "Engineering Auditor's reviewer, on EA's tools only",
            "mode": "primary",
            "prompt": launch.system,
            "tools": {"*": false, &ours: true, BOUND: true},
            "permission": {"*": "deny", &ours: "allow", BOUND: "allow"},
        }},
    });
    if let Some(provider) = launch.provider {
        config["provider"][&provider.id] = json!({
            "npm": "@ai-sdk/openai-compatible",
            "name": provider.id,
            "options": {
                "baseURL": provider.base_url,
                "apiKey": format!("{{env:{}}}", provider.api_key_env),
            },
            "models": {model: {
                "name": model,
                "tool_call": true,
                "reasoning": true,
                "limit": {"context": provider.context_tokens, "output": provider.max_output_tokens},
            }},
        });
    }
    config
}

/// The session's rule: every action denied but EA's tools.
fn rules(server: &str) -> Value {
    json!([
        {"action": "*", "resource": "*", "effect": "deny"},
        {"action": format!("{server}_*"), "resource": "*", "effect": "allow"},
        {"action": BOUND, "resource": "*", "effect": "allow"},
    ])
}

/// One question's directory and logs.
struct SessionFiles {
    session: SessionDirectory,
    /// An empty config directory, in place of the operator's.
    config: PathBuf,
    /// EA's plugin package.
    plugin: PathBuf,
    stdout: PathBuf,
    events: PathBuf,
}

impl SessionFiles {
    fn make(work_dir: &Path, question_id: &str) -> Result<Self, String> {
        let session =
            SessionDirectory::make(work_dir, question_id, "OpenCode", &["config", "plugin"])?;
        let files = Self {
            config: session.path("config"),
            plugin: session.path("plugin"),
            stdout: session.path("serve.log"),
            events: session.path("events.jsonl"),
            session,
        };
        let made = |error| files.session.error(error);
        fs::write(files.plugin.join("index.ts"), PLUGIN).map_err(made)?;
        fs::write(files.plugin.join("package.json"), PLUGIN_PACKAGE).map_err(made)?;
        Ok(files)
    }
}

/// A running `opencode serve`, its API, and the sessions it holds.
struct Server {
    child: Child,
    api: Api,
    sessions: Vec<String>,
    /// The preflight's model, kept for the server's life so a route on it
    /// runs end to end at no cost.
    preflight: preflight::Provider,
}

impl Server {
    fn start(
        executable: &Path,
        files: &SessionFiles,
        config: &Value,
        environment: &[(&str, &str)],
        preflight: preflight::Provider,
    ) -> Result<Self, String> {
        let password = token()?;
        let mut command = Command::new(executable);
        minimal_environment(&mut command)
            .args(["serve", "--hostname", "127.0.0.1", "--port", "0"])
            .current_dir(&files.session.directory)
            .envs(DISABLED.map(|name| (name, "1")))
            .env("XDG_CONFIG_HOME", &files.config)
            .env("OPENCODE_CONFIG_CONTENT", config.to_string())
            .env("OPENCODE_SERVER_PASSWORD", &password)
            .envs(environment.iter().copied())
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = spawn_logged(&mut command, &files.session.stderr, "OpenCode")?;
        let port = child
            .stdout
            .take()
            .ok_or_else(|| "OpenCode gave no output".to_string())
            .and_then(|stdout| listening(stdout, files));
        let port = match port {
            Ok(port) => port,
            Err(reason) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(reason);
            }
        };
        let api = Api::new(port, password).inspect_err(|_| {
            let _ = child.kill();
            let _ = child.wait();
        })?;
        Ok(Self {
            child,
            api,
            sessions: Vec::new(),
            preflight,
        })
    }

    /// Makes a session on the reviewer agent and EA's rule, kept for
    /// deletion.
    fn session(&mut self, model: Value, title: &str, server: &str) -> Result<String, String> {
        let body = json!({
            "title": title,
            "agent": AGENT,
            "permissions": rules(server),
            "model": model,
        });
        let made = self
            .api
            .call(Method::POST, "/session", Some(&body), REQUEST)?;
        let id = made["data"]["id"]
            .as_str()
            .ok_or_else(|| "OpenCode made no session".to_string())?
            .to_string();
        self.sessions.push(id.clone());
        Ok(id)
    }

    fn prompt(&self, session: &str, text: &str) -> Result<(), String> {
        let path = format!("/session/{session}/prompt");
        self.api
            .call(Method::POST, &path, Some(&json!({"text": text})), REQUEST)
            .map(|_| ())
    }

    /// Waits for EA's server to connect; anything else fails closed.
    fn connected(&self, server: &str) -> Result<(), String> {
        let deadline = Instant::now() + CONNECT;
        loop {
            let listed = self.api.call(Method::GET, "/mcp", None, REQUEST)?;
            let status = listed["data"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|entry| entry["name"] == server)
                .map(|entry| entry["status"].clone());
            if status
                .as_ref()
                .is_some_and(|status| status["status"] == "connected")
            {
                return Ok(());
            }
            if Instant::now() >= deadline {
                let status = status.map_or_else(|| "not listed".to_string(), |s| s.to_string());
                return Err(format!("EA's MCP server did not connect: {status}"));
            }
            thread::sleep(TICK);
        }
    }
}

impl AgentSession for Server {
    fn stop(&mut self) {
        for session in std::mem::take(&mut self.sessions) {
            let interrupt = format!("/session/{session}/interrupt");
            let _ = self.api.call(Method::POST, &interrupt, None, REQUEST);
            let _ = self.api.call(
                Method::DELETE,
                &format!("/session/{session}"),
                None,
                REQUEST,
            );
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reads the server's output until it says where it listens, and keeps
/// the rest in the session's log.
fn listening(stdout: impl Read + Send + 'static, files: &SessionFiles) -> Result<u16, String> {
    let (port, heard) = channel();
    let mut log = fs::File::create(&files.stdout).ok();
    thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(found) = line.trim().strip_prefix(LISTENING) {
                let _ = port.send(found.trim_end_matches('/').parse::<u16>());
            }
            // The password is EA's and never printed; a line naming one
            // stays out of the log all the same.
            if let Some(log) = log.as_mut().filter(|_| !line.contains("password")) {
                let _ = writeln!(log, "{line}");
            }
        }
    });
    match heard.recv_timeout(STARTUP) {
        Ok(Ok(port)) => Ok(port),
        _ => Err(format!(
            "OpenCode did not start; see {}",
            files.session.stderr.display()
        )),
    }
}

/// The server's HTTP API, behind its one-time password.
struct Api {
    base: String,
    password: String,
    client: Client,
}

impl Api {
    fn new(port: u16, password: String) -> Result<Self, String> {
        let client = Client::builder()
            .timeout(None)
            .build()
            .map_err(|error| format!("no HTTP client for OpenCode: {error}"))?;
        Ok(Self {
            base: format!("http://127.0.0.1:{port}/api"),
            password,
            client,
        })
    }

    fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> reqwest::blocking::RequestBuilder {
        let request = self
            .client
            .request(method, format!("{}{path}", self.base))
            .basic_auth("opencode", Some(&self.password));
        match body {
            Some(body) => request
                .header("Content-Type", "application/json")
                .body(body.to_string()),
            None => request,
        }
    }

    fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<Value, String> {
        let failed = |error: reqwest::Error| format!("OpenCode's `{path}`: {error}");
        let response = self
            .send(method, path, body)
            .timeout(timeout)
            .send()
            .map_err(failed)?;
        let status = response.status();
        let text = response.text().map_err(failed)?;
        if !status.is_success() {
            let text = text.chars().take(300).collect::<String>();
            return Err(format!("OpenCode's `{path}` answered {status}: {text}"));
        }
        if text.trim().is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_str(&text).map_err(|error| format!("OpenCode's `{path}`: {error}"))
    }

    /// The server's event stream, open until the server stops.
    fn events(&self) -> Result<Response, String> {
        self.send(Method::GET, "/event", None)
            .header("Accept", "text/event-stream")
            .send()
            .and_then(Response::error_for_status)
            .map_err(|error| format!("OpenCode's event stream: {error}"))
    }
}

/// Reads the question's session from the server's event stream, keeping
/// each event in the session's log.
struct EventReader {
    events: AgentEvents,
    session: String,
    /// EA's tools, as OpenCode names them.
    tools: Vec<String>,
    log: PathBuf,
    stderr: PathBuf,
    /// Calls to tools that are not EA's, by call ID, until their end.
    others: BTreeMap<String, String>,
}

impl EventReader {
    fn read(mut self, stream: impl Read, opened: &Sender<()>) {
        let mut log = fs::File::create(&self.log).ok();
        for line in BufReader::new(stream).lines() {
            let Ok(line) = line else { break };
            let Some(data) = line.strip_prefix("data: ") else {
                continue;
            };
            if let Some(log) = log.as_mut() {
                let _ = writeln!(log, "{data}");
            }
            let Ok(event) = serde_json::from_str::<Value>(data) else {
                continue;
            };
            if event["type"] == "server.connected" {
                let _ = opened.send(());
            } else if event["data"]["sessionID"] == self.session.as_str() {
                if let Some(outcome) = self.event(&event) {
                    self.events.finished(outcome);
                    return;
                }
            }
        }
        self.events.finished(Err(format!(
            "OpenCode's event stream ended; see {}",
            self.stderr.display()
        )));
    }

    /// Reports one of the session's events; its outcome once it has one.
    fn event(&mut self, event: &Value) -> Option<Result<(), String>> {
        let data = &event["data"];
        let id = data["id"].as_str().unwrap_or("").to_string();
        match event["type"].as_str().unwrap_or("") {
            // A call to a tool that is not EA's is refused unless the
            // runtime offers it; its end says which.
            "session.tool.input.started" => {
                let name = data["name"].as_str().unwrap_or("?");
                if !self.tools.iter().any(|tool| tool == name) {
                    self.others.insert(id, name.to_string());
                }
            }
            "session.tool.success" => {
                if let Some(name) = self.others.remove(&id) {
                    self.events.foreign_tool(&name);
                    return None;
                }
            }
            "session.tool.failed" => {
                self.others.remove(&id);
            }
            "session.usage.updated" => {
                self.events.usage(usage(&data["tokens"]));
                return None;
            }
            "session.execution.succeeded" => return Some(Ok(())),
            "session.execution.failed" => return Some(Err(failure(data))),
            "session.execution.interrupted" => {
                return Some(Err("the session was interrupted".to_string()))
            }
            _ => {}
        }
        self.events.activity();
        None
    }
}

/// The session's token use so far; OpenCode counts cached input apart.
fn usage(tokens: &Value) -> Usage {
    let count = |value: &Value| value.as_u64().unwrap_or(0) as usize;
    let cached = count(&tokens["cache"]["read"]);
    Usage {
        input_tokens: count(&tokens["input"]) + cached + count(&tokens["cache"]["write"]),
        output_tokens: count(&tokens["output"]) + count(&tokens["reasoning"]),
        cached_input_tokens: cached,
    }
}

fn failure(data: &Value) -> String {
    let error = &data["error"];
    error["message"]
        .as_str()
        .or_else(|| error.as_str())
        .unwrap_or("the session failed")
        .to_string()
}

#[cfg(test)]
mod tests;
