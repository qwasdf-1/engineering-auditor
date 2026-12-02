//! Claude Code as a review runtime, on the operator's own login (a Claude
//! subscription or an API key Claude Code holds). Each question runs
//! `claude -p` in an empty directory with a minimal environment:
//! `--restricted` loads no user or project settings, instructions, skills,
//! hooks, or memory, `--tools ""` removes the built-in tools, and the
//! strict MCP config leaves EA's server as the only one. The session's
//! stream-json output is read for its tools, usage, and result; a tool
//! that is not EA's ends the review.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;

use serde_json::{json, Value};

use super::{AgentEvents, AgentLaunch, AgentRuntime, AgentSession};
use crate::Usage;

/// A tool Claude Code lists in every session, which the model never sees
/// called.
const PLACEHOLDER_TOOL: &str = "DeferredToolPlaceholder";
/// The environment Claude Code keeps; its login lives under `HOME`.
const KEPT_ENVIRONMENT: [&str; 4] = ["HOME", "PATH", "USER", "LANG"];

pub struct ClaudeCodeRuntime {
    /// The `claude` executable.
    pub executable: PathBuf,
    /// Where each session's directory, configuration, and logs go.
    pub work_dir: PathBuf,
}

impl AgentRuntime for ClaudeCodeRuntime {
    fn start(
        &self,
        launch: &AgentLaunch<'_>,
        events: AgentEvents,
    ) -> Result<Box<dyn AgentSession>, String> {
        let files = SessionFiles::write(&self.work_dir, launch)?;
        let prefix = format!("mcp__{}__", launch.server);
        let allowed = launch
            .tools
            .iter()
            .map(|name| format!("{prefix}{name}"))
            .collect::<Vec<_>>();
        let mut command = Command::new(&self.executable);
        command
            .args(["-p", "--restricted", "--tools", "", "--strict-mcp-config"])
            .arg("--mcp-config")
            .arg(&files.mcp_config)
            .arg("--system-prompt-file")
            .arg(&files.system)
            .args(["--allowedTools", &allowed.join(",")])
            .args(["--permission-prompts", "none", "--no-session-persistence"])
            .args(["--output-format", "stream-json", "--verbose"])
            .args(["--model", launch.model])
            .current_dir(&files.directory)
            .env_clear()
            .envs(
                KEPT_ENVIRONMENT.iter().filter_map(|name| {
                    std::env::var_os(name).map(|value| (name.to_string(), value))
                }),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(
                fs::File::create(&files.stderr)
                    .map_err(|error| format!("Claude Code's log could not be made: {error}"))?,
            );
        let mut child = command
            .spawn()
            .map_err(|error| format!("Claude Code did not start: {error}"))?;
        let mut stdin = child.stdin.take().ok_or("Claude Code took no input")?;
        let opening = launch.opening.to_string();
        thread::spawn(move || {
            let _ = stdin.write_all(opening.as_bytes());
        });
        let stdout = child.stdout.take().ok_or("Claude Code gave no output")?;
        let reader = StreamReader {
            events,
            prefix,
            tools: launch.tools.iter().map(|name| name.to_string()).collect(),
            server: launch.server.to_string(),
            log: files.stream.clone(),
            stderr: files.stderr.clone(),
            others: RefCell::default(),
        };
        thread::spawn(move || reader.read(stdout));
        Ok(Box::new(ClaudeCodeSession { child, files }))
    }
}

/// One session's directory and the files it is started with.
struct SessionFiles {
    /// The session's empty working directory.
    directory: PathBuf,
    mcp_config: PathBuf,
    system: PathBuf,
    stream: PathBuf,
    stderr: PathBuf,
}

impl SessionFiles {
    fn write(work_dir: &Path, launch: &AgentLaunch<'_>) -> Result<Self, String> {
        let name = launch
            .question_id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect::<String>();
        let base = work_dir.join(name);
        let files = Self {
            directory: base.join("cwd"),
            mcp_config: base.join("mcp.json"),
            system: base.join("system.md"),
            stream: base.join("stream.jsonl"),
            stderr: base.join("stderr.log"),
        };
        let made = |error: std::io::Error| format!("the Claude Code session's files: {error}");
        if files.directory.exists() {
            fs::remove_dir_all(&files.directory).map_err(made)?;
        }
        fs::create_dir_all(&files.directory).map_err(made)?;
        let config = json!({"mcpServers": {launch.server: {
            "type": "http",
            "url": launch.endpoint,
            "headers": {"Authorization": format!("Bearer {}", launch.token)},
        }}});
        write_private(&files.mcp_config, config.to_string().as_bytes()).map_err(made)?;
        fs::write(&files.system, launch.system).map_err(made)?;
        let _ = fs::remove_file(&files.stream);
        Ok(files)
    }
}

/// Writes a file only its owner can read: the MCP config holds the token.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let _ = fs::remove_file(path);
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(bytes)
}

struct ClaudeCodeSession {
    child: Child,
    files: SessionFiles,
}

impl AgentSession for ClaudeCodeSession {
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_file(&self.files.mcp_config);
    }
}

impl Drop for ClaudeCodeSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reads the session's stream-json output into events, keeping each line
/// in the session's log.
struct StreamReader {
    events: AgentEvents,
    prefix: String,
    tools: Vec<String>,
    server: String,
    log: PathBuf,
    stderr: PathBuf,
    /// Calls to tools that are not EA's, by call ID, until their result.
    others: RefCell<BTreeMap<String, String>>,
}

impl StreamReader {
    fn read(self, stdout: impl std::io::Read) {
        let mut log = fs::File::create(&self.log).ok();
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(log) = log.as_mut() {
                let _ = writeln!(log, "{line}");
            }
            let Ok(event) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if let Some(outcome) = self.event(&event) {
                self.events.finished(outcome);
                return;
            }
        }
        self.events.finished(Err(format!(
            "Claude Code exited without a result; see {}",
            self.stderr.display()
        )));
    }

    /// Reports one output event; the session's outcome once it has one.
    fn event(&self, event: &Value) -> Option<Result<(), String>> {
        match (event["type"].as_str(), event["subtype"].as_str()) {
            (Some("system"), Some("init")) => self.init(event),
            (Some("assistant"), _) => {
                // A call to a tool that is not EA's is refused unless the
                // runtime offers it; its result says which.
                for part in parts(event, "tool_use") {
                    let name = part["name"].as_str().unwrap_or("?");
                    if !self.is_ea_tool(name) {
                        let id = part["id"].as_str().unwrap_or("").to_string();
                        self.others.borrow_mut().insert(id, name.to_string());
                    }
                }
                self.events.activity();
                None
            }
            (Some("user"), _) => {
                for part in parts(event, "tool_result") {
                    let id = part["tool_use_id"].as_str().unwrap_or("");
                    let other = self.others.borrow_mut().remove(id);
                    if let Some(name) = other.filter(|_| part["is_error"] != true) {
                        self.events.foreign_tool(&name);
                    }
                }
                self.events.activity();
                None
            }
            (Some("result"), _) => Some(self.result(event)),
            _ => {
                self.events.activity();
                None
            }
        }
    }

    /// The session's start: EA's server connected, and no tool but EA's.
    fn init(&self, event: &Value) -> Option<Result<(), String>> {
        let connected = event["mcp_servers"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|server| {
                server["name"] == self.server.as_str() && server["status"] == "connected"
            });
        if !connected {
            return Some(Err("EA's MCP server did not connect".to_string()));
        }
        for name in event["tools"].as_array().into_iter().flatten() {
            let name = name.as_str().unwrap_or("?");
            if name != PLACEHOLDER_TOOL && !self.is_ea_tool(name) {
                self.events.foreign_tool(name);
            }
        }
        self.events.activity();
        None
    }

    fn result(&self, event: &Value) -> Result<(), String> {
        let usage = &event["usage"];
        let count = |field: &str| usage[field].as_u64().unwrap_or(0) as usize;
        let cached = count("cache_read_input_tokens");
        self.events.usage(Usage {
            input_tokens: count("input_tokens") + count("cache_creation_input_tokens") + cached,
            output_tokens: count("output_tokens"),
            cached_input_tokens: cached,
        });
        if event["is_error"] == true {
            return Err(format!(
                "{}: {}",
                event["subtype"].as_str().unwrap_or("error"),
                event["result"].as_str().unwrap_or("")
            ));
        }
        Ok(())
    }

    fn is_ea_tool(&self, name: &str) -> bool {
        name.strip_prefix(&self.prefix)
            .is_some_and(|tool| self.tools.iter().any(|known| known == tool))
    }
}

/// The message's content parts of one type.
fn parts<'v>(event: &'v Value, kind: &'v str) -> impl Iterator<Item = &'v Value> {
    event["message"]["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(move |part| part["type"] == kind)
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc::{channel, Receiver};
    use std::time::Duration;

    use super::*;
    use crate::reviewer::driver::agent::{Event, RuntimeEvent};

    fn events() -> (AgentEvents, Receiver<Event>) {
        let (sender, receiver) = channel();
        (AgentEvents { session: 1, sender }, receiver)
    }

    fn next(receiver: &Receiver<Event>) -> RuntimeEvent {
        match receiver.recv_timeout(Duration::from_secs(20)) {
            Ok(Event::Runtime(1, event)) => event,
            _ => panic!("no runtime event"),
        }
    }

    fn reader(events: AgentEvents) -> StreamReader {
        StreamReader {
            events,
            prefix: "mcp__ea__".to_string(),
            tools: vec!["read_source".to_string(), "answer_question".to_string()],
            server: "ea".to_string(),
            log: PathBuf::new(),
            stderr: PathBuf::new(),
            others: RefCell::default(),
        }
    }

    #[test]
    fn a_tool_offered_or_run_beyond_ea_s_is_reported_and_a_refused_one_is_not() {
        let (events, receiver) = events();
        let reader = reader(events);
        let init = json!({"type": "system", "subtype": "init",
            "mcp_servers": [{"name": "ea", "status": "connected"}],
            "tools": ["mcp__ea__read_source", "DeferredToolPlaceholder", "WebFetch"]});
        assert!(reader.event(&init).is_none());
        assert!(matches!(next(&receiver), RuntimeEvent::Foreign(name) if name == "WebFetch"));
        assert!(matches!(next(&receiver), RuntimeEvent::Activity));

        // Claude Code refuses a call to a tool it does not offer.
        let call = |id: &str, name: &str| {
            json!({"type": "assistant", "message": {"content": [
            {"type": "tool_use", "id": id, "name": name}]}})
        };
        let result = |id: &str, error: bool| {
            json!({"type": "user", "message": {"content": [
            {"type": "tool_result", "tool_use_id": id, "is_error": error}]}})
        };
        for event in [
            call("a", "Bash"),
            result("a", true),
            call("b", "mcp__ea__read_source"),
            result("b", false),
        ] {
            assert!(reader.event(&event).is_none());
            assert!(matches!(next(&receiver), RuntimeEvent::Activity));
        }
        // One it ran is not EA's.
        reader.event(&call("c", "Read"));
        next(&receiver);
        reader.event(&result("c", false));
        assert!(matches!(next(&receiver), RuntimeEvent::Foreign(name) if name == "Read"));

        let unconnected = json!({"type": "system", "subtype": "init",
            "mcp_servers": [{"name": "ea", "status": "failed"}], "tools": []});
        assert!(reader.event(&unconnected).unwrap().is_err());
        let failed = json!({"type": "result", "subtype": "error_during_execution",
            "is_error": true, "result": "login expired", "usage": {}});
        assert_eq!(
            reader.event(&failed).unwrap().unwrap_err(),
            "error_during_execution: login expired"
        );
    }

    #[test]
    fn a_session_runs_restricted_on_ea_s_server_with_the_login_environment_only() {
        use std::os::unix::fs::PermissionsExt;
        let work_dir = std::env::temp_dir().join(format!("ea-claude-code-{}", std::process::id()));
        fs::create_dir_all(&work_dir).unwrap();
        let executable = work_dir.join("claude");
        fs::write(
            &executable,
            r#"#!/bin/sh
printf '%s\n' "$@" > ../args
env > ../env
cat > ../stdin
cp "$7" ../mcp-seen.json
echo '{"type":"system","subtype":"init","mcp_servers":[{"name":"ea","status":"connected"}],"tools":["mcp__ea__read_source","DeferredToolPlaceholder"]}'
echo 'not json'
echo '{"type":"result","subtype":"success","is_error":false,"usage":{"input_tokens":5,"cache_read_input_tokens":3,"cache_creation_input_tokens":2,"output_tokens":7}}'
"#,
        )
        .unwrap();
        fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
        let runtime = ClaudeCodeRuntime {
            executable,
            work_dir: work_dir.clone(),
        };
        let launch = AgentLaunch {
            question_id: "question:abc",
            model: "haiku",
            system: "EA's instructions",
            opening: "The question.",
            endpoint: "http://127.0.0.1:1/mcp",
            token: "t0ken",
            server: "ea",
            tools: &["read_source", "answer_question"],
            read_source: None,
        };
        let (events, receiver) = events();
        let mut session = runtime.start(&launch, events).unwrap();
        assert!(matches!(next(&receiver), RuntimeEvent::Activity));
        match next(&receiver) {
            RuntimeEvent::Usage(usage) => assert_eq!(
                (
                    usage.input_tokens,
                    usage.cached_input_tokens,
                    usage.output_tokens
                ),
                (10, 3, 7)
            ),
            _ => panic!("no usage"),
        }
        assert!(matches!(next(&receiver), RuntimeEvent::Finished(Ok(()))));
        session.stop();

        let base = work_dir.join("question-abc");
        let args = fs::read_to_string(base.join("args")).unwrap();
        let args = args.lines().collect::<Vec<_>>();
        for flag in [
            "-p",
            "--restricted",
            "--strict-mcp-config",
            "--no-session-persistence",
        ] {
            assert!(args.contains(&flag), "{flag}: {args:?}");
        }
        let after = |flag: &str| args[args.iter().position(|arg| *arg == flag).unwrap() + 1];
        assert_eq!(after("--tools"), "");
        assert_eq!(
            after("--allowedTools"),
            "mcp__ea__read_source,mcp__ea__answer_question"
        );
        assert_eq!(after("--model"), "haiku");
        assert_eq!(after("--permission-prompts"), "none");
        assert_eq!(
            fs::read_to_string(after("--system-prompt-file")).unwrap(),
            "EA's instructions"
        );
        assert_eq!(
            fs::read_to_string(base.join("stdin")).unwrap(),
            "The question."
        );
        let config: Value =
            serde_json::from_str(&fs::read_to_string(base.join("mcp-seen.json")).unwrap()).unwrap();
        assert_eq!(
            config["mcpServers"]["ea"]["headers"]["Authorization"],
            "Bearer t0ken"
        );
        assert!(
            !base.join("mcp.json").exists(),
            "the token's file goes with the session"
        );
        let env = fs::read_to_string(base.join("env")).unwrap();
        for line in env.lines() {
            let name = line.split('=').next().unwrap();
            assert!(
                ["HOME", "PATH", "USER", "LANG", "PWD", "OLDPWD", "SHLVL", "_"].contains(&name),
                "{name} reached the runtime"
            );
        }
        fs::remove_dir_all(&work_dir).unwrap();
    }
}
