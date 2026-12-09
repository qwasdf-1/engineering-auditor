//! Mistral Vibe as a review runtime, on the operator's Mistral key, which
//! Vibe reads from `MISTRAL_API_KEY` (a Vibe plan's usage is served only
//! to Vibe itself). Each question runs `vibe --prompt-file` headless in an
//! empty directory, with a minimal environment and its own Vibe home whose
//! whole config EA writes: EA's MCP server, its tools always allowed and
//! enabled, the `ask` policy for everything else, and no project context,
//! connectors, telemetry, or update checks.
//!
//! Vibe offers its built-in tools whatever the config says. A headless
//! session cannot approve them, so the `ask` policy refuses every call to
//! one; EA's instructions say so. A built-in tool that runs, rather than
//! being refused, ends the review, as does any tool that is not EA's but
//! Vibe's own tool lookup, which lists tools and reads nothing.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;

use super::process::{minimal_environment, spawn_logged, SessionDirectory};
use super::{AgentEvents, AgentLaunch, AgentRuntime, AgentSession};
use crate::Usage;

/// Where Vibe reads the operator's Mistral key, and EA reads it for Vibe.
pub const LOGIN: &str = "MISTRAL_API_KEY";
/// Where Vibe reads the bearer token for EA's server.
const TOKEN_VARIABLE: &str = "EA_MCP_TOKEN";
/// Vibe's tool lookup, which lists the tools it offers and runs none.
const TOOL_SEARCH: &str = "search_tool_functions";
/// How long Vibe has to write its export after its output ends.
const EXPORT_WAIT: Duration = Duration::from_secs(10);
/// Appended to EA's instructions, since Vibe offers its built-in tools.
/// The same words open the baseline arms' Vibe sessions
/// (tooling/review_eval/vibe_session.py).
pub(crate) const TOOLS_NOTE: &str = "\n\nOnly the tools of this session's MCP server, named \
`mcp_<server>.<tool>`, work. The runtime's built-in `file_system.*` tools are disabled: \
every call to one is refused.";

pub struct VibeRuntime {
    /// The `vibe` executable.
    pub executable: PathBuf,
    /// Where each session's directory, Vibe home, and logs go.
    pub work_dir: PathBuf,
    /// The operator's Mistral key, from EA's own `MISTRAL_API_KEY`.
    pub login: Option<OsString>,
}

impl AgentRuntime for VibeRuntime {
    fn start(
        &self,
        launch: &AgentLaunch<'_>,
        events: AgentEvents,
    ) -> Result<Box<dyn AgentSession>, String> {
        let login = self
            .login
            .as_ref()
            .filter(|key| !key.is_empty())
            .ok_or_else(|| format!("Vibe needs the operator's Mistral key in {LOGIN}"))?;
        let files = SessionFiles::write(&self.work_dir, launch)?;
        let mut command = Command::new(&self.executable);
        minimal_environment(&mut command)
            .arg("--prompt-file")
            .arg(&files.opening)
            .arg("--system-prompt-file")
            .arg(&files.system)
            .args([
                "--output",
                "streaming",
                "--approval-policy",
                "ask",
                "--trust",
            ])
            .args(["--model", launch.model])
            .arg("--output-dir")
            .arg(&files.export_dir);
        for name in launch.tools {
            command.args(["--enabled-tools", &format!("{}_{name}", launch.server)]);
        }
        command
            .current_dir(&files.session.directory)
            .env("VIBE_HOME", &files.home)
            .env(LOGIN, login)
            .env(TOKEN_VARIABLE, launch.token)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = spawn_logged(&mut command, &files.session.stderr, "Vibe")?;
        let stdout = child.stdout.take().ok_or("Vibe gave no output")?;
        let reader = StreamReader {
            events,
            prefix: format!("mcp_{}.", launch.server),
            tools: launch.tools.iter().map(|name| name.to_string()).collect(),
            log: files.stream.clone(),
            export: files.export_dir.join("export.json"),
            stderr: files.session.stderr.clone(),
        };
        thread::spawn(move || reader.read(stdout));
        Ok(Box::new(VibeSession { child }))
    }
}

/// One session's directory and the files it is started with.
struct SessionFiles {
    session: SessionDirectory,
    /// The session's Vibe home, holding the config EA writes.
    home: PathBuf,
    opening: PathBuf,
    system: PathBuf,
    stream: PathBuf,
    export_dir: PathBuf,
}

impl SessionFiles {
    fn write(work_dir: &Path, launch: &AgentLaunch<'_>) -> Result<Self, String> {
        let session = SessionDirectory::make(
            work_dir,
            launch.question_id,
            "Vibe",
            &["vibe-home", "export"],
        )?;
        let files = Self {
            home: session.path("vibe-home"),
            opening: session.path("opening.md"),
            system: session.path("system.md"),
            stream: session.path("stream.jsonl"),
            export_dir: session.path("export"),
            session,
        };
        let made = |error| files.session.error(error);
        fs::write(files.home.join("config.toml"), config(launch)).map_err(made)?;
        fs::write(&files.system, format!("{}{TOOLS_NOTE}", launch.system)).map_err(made)?;
        fs::write(&files.opening, launch.opening).map_err(made)?;
        let _ = fs::remove_file(&files.stream);
        Ok(files)
    }
}

/// The session's whole Vibe config. The token is not in it: Vibe reads it
/// from the session's environment.
fn config(launch: &AgentLaunch<'_>) -> String {
    let quote = |text: &str| Value::String(text.to_string()).to_string();
    let tools = launch
        .tools
        .iter()
        .map(|name| format!("{}_{name}", launch.server))
        .collect::<Vec<_>>();
    let mut text = format!(
        "enable_update_checks = false\nenable_auto_update = false\nenable_telemetry = false\n\
         enable_connectors = false\ninclude_project_context = false\n\
         enable_background_processes = false\nenable_subagents = false\n\
         default_approval_policy = \"ask\"\noutside_workdir = \"deny\"\n\
         enabled_tools = [{}]\n\n[session_logging]\ngenerate_titles = false\n",
        tools
            .iter()
            .map(|name| quote(name))
            .collect::<Vec<_>>()
            .join(", ")
    );
    for name in &tools {
        text.push_str(&format!("\n[tools.{name}]\npermission = \"always\"\n"));
    }
    text.push_str(&format!(
        "\n[[mcp_servers]]\nname = {}\ntransport = \"streamable-http\"\nurl = {}\n\
         startup_timeout_sec = 60\n# A patch check is a full scan.\ntool_timeout_sec = 1800\n\n\
         [mcp_servers.auth]\ntype = \"static\"\napi_key_env = \"{TOKEN_VARIABLE}\"\n",
        quote(launch.server),
        quote(launch.endpoint)
    ));
    text
}

struct VibeSession {
    child: Child,
}

impl AgentSession for VibeSession {
    fn stop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for VibeSession {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Reads the session's streaming output into events, keeping each line in
/// the session's log, then its export for the usage and outcome.
struct StreamReader {
    events: AgentEvents,
    /// How Vibe names EA's tools in its events: `mcp_ea.read_source`.
    prefix: String,
    tools: Vec<String>,
    log: PathBuf,
    export: PathBuf,
    stderr: PathBuf,
}

impl StreamReader {
    fn read(self, stdout: impl std::io::Read) {
        let mut log = fs::File::create(&self.log).ok();
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if let Some(log) = log.as_mut() {
                let _ = writeln!(log, "{line}");
            }
            if let Ok(event) = serde_json::from_str::<Value>(&line) {
                self.event(&event);
            }
        }
        let outcome = self.export();
        self.events.finished(outcome);
    }

    /// Reports one output event: a built-in tool that ran is foreign.
    fn event(&self, event: &Value) {
        if event["type"] == "effect" && event["state"]["status"] == "completed" {
            let name = event["detail"]["toolName"].as_str().unwrap_or("?");
            if name != TOOL_SEARCH && !self.is_ea_tool(name) {
                self.events.foreign_tool(name);
                return;
            }
        }
        self.events.activity();
    }

    /// The session's usage and outcome, from the export Vibe writes as it
    /// exits.
    fn export(&self) -> Result<(), String> {
        let deadline = Instant::now() + EXPORT_WAIT;
        let export = loop {
            let read = fs::read_to_string(&self.export)
                .ok()
                .and_then(|text| serde_json::from_str::<Value>(&text).ok());
            match read {
                Some(export) => break export,
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(200)),
                None => {
                    return Err(format!(
                        "Vibe exited without its export; see {}",
                        self.stderr.display()
                    ))
                }
            }
        };
        let usage = &export["usage"];
        let count = |field: &str| usage[field].as_u64().unwrap_or(0) as usize;
        self.events.usage(Usage {
            input_tokens: count("input_tokens"),
            output_tokens: count("output_tokens"),
            cached_input_tokens: count("cached_input_tokens"),
        });
        // Vibe runs on, only warning, when an MCP server does not connect.
        let unconnected = export["warnings"].as_array().and_then(|warnings| {
            warnings
                .iter()
                .find(|warning| warning["source"] == "integrations_unavailable")
        });
        if let Some(warning) = unconnected {
            return Err(warning["message"]
                .as_str()
                .unwrap_or("an MCP server did not connect")
                .to_string());
        }
        match export["outcome"].as_str() {
            Some("finished") => Ok(()),
            outcome => Err(format!(
                "{}: {}",
                outcome.unwrap_or("no outcome"),
                [&export["error"], &export["stop_reason"]]
                    .into_iter()
                    .find(|value| !value.is_null())
                    .map_or_else(String::new, |value| match value.as_str() {
                        Some(text) => text.to_string(),
                        None => value.to_string(),
                    })
            )),
        }
    }

    fn is_ea_tool(&self, name: &str) -> bool {
        name.strip_prefix(&self.prefix)
            .is_some_and(|tool| self.tools.iter().any(|known| known == tool))
    }
}

#[cfg(test)]
mod tests;
