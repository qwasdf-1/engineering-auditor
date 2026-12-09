use std::sync::mpsc::{channel, Receiver};

use serde_json::json;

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

fn effect(name: &str, status: &str) -> Value {
    json!({"type": "effect", "detail": {"toolName": name}, "state": {"status": status}})
}

#[test]
fn a_built_in_tool_that_runs_is_foreign_and_a_refused_one_is_not() {
    let (events, receiver) = events();
    let reader = StreamReader {
        events,
        prefix: "mcp_ea.".to_string(),
        tools: vec!["read_source".to_string()],
        log: PathBuf::new(),
        export: PathBuf::new(),
        stderr: PathBuf::new(),
    };
    for event in [
        json!({"type": "message", "role": "assistant"}),
        effect("file_system.bash", "failed"),
        effect("search_tool_functions", "completed"),
        effect("mcp_ea.read_source", "completed"),
    ] {
        reader.event(&event);
        assert!(matches!(next(&receiver), RuntimeEvent::Activity));
    }
    for name in [
        "file_system.read_file",
        "mcp_ea.write_file",
        "mcp_other.read_source",
    ] {
        reader.event(&effect(name, "completed"));
        assert!(matches!(next(&receiver), RuntimeEvent::Foreign(seen) if seen == name));
    }
}

fn runtime(work_dir: &Path, script: &str, login: Option<&str>) -> VibeRuntime {
    fs::create_dir_all(work_dir).unwrap();
    let executable = work_dir.join("vibe");
    crate::reviewer::driver::agent::process::fake_executable(&executable, script);
    VibeRuntime {
        executable,
        work_dir: work_dir.to_path_buf(),
        login: login.map(OsString::from),
    }
}

fn launch() -> AgentLaunch<'static> {
    AgentLaunch {
        question_id: "question:abc",
        model: "deepseek-v4-1-flash-1017",
        system: "EA's instructions",
        opening: "The question.",
        endpoint: "http://127.0.0.1:1/mcp",
        token: "t0ken",
        server: "ea",
        tools: &["read_source", "answer_question"],
        read_source: None,
        provider: None,
    }
}

#[test]
fn a_session_runs_on_ea_s_server_under_the_ask_policy_with_the_login_environment_only() {
    let work_dir = std::env::temp_dir().join(format!("ea-vibe-{}", std::process::id()));
    // The fake logs what it was given and writes an export where it is told.
    let runtime = runtime(
        &work_dir,
        r#"#!/bin/sh
printf '%s\n' "$@" > ../args
env > ../env
cp "$VIBE_HOME/config.toml" ../config-seen.toml
out=""; prev=""
for arg in "$@"; do [ "$prev" = "--output-dir" ] && out="$arg"; prev="$arg"; done
echo '{"type":"effect","detail":{"toolName":"mcp_ea.read_source"},"state":{"status":"completed"}}'
echo 'not json'
echo '{"outcome":"finished","usage":{"input_tokens":10,"cached_input_tokens":3,"output_tokens":7}}' > "$out/export.json"
"#,
        Some("k3y"),
    );
    let (events, receiver) = events();
    let mut session = runtime.start(&launch(), events).unwrap();
    // EA's tool ran; the line that is not JSON is only logged.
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
    let after = |flag: &str| args[args.iter().position(|arg| *arg == flag).unwrap() + 1];
    assert_eq!(after("--model"), "deepseek-v4-1-flash-1017");
    assert_eq!(after("--approval-policy"), "ask");
    assert_eq!(after("--output"), "streaming");
    assert_eq!(
        fs::read_to_string(after("--prompt-file")).unwrap(),
        "The question."
    );
    let system = fs::read_to_string(after("--system-prompt-file")).unwrap();
    assert_eq!(system, format!("EA's instructions{TOOLS_NOTE}"));
    let enabled = args
        .windows(2)
        .filter(|pair| pair[0] == "--enabled-tools")
        .map(|pair| pair[1])
        .collect::<Vec<_>>();
    assert_eq!(enabled, ["ea_read_source", "ea_answer_question"]);

    let config = fs::read_to_string(base.join("config-seen.toml")).unwrap();
    for line in [
        "default_approval_policy = \"ask\"",
        "enabled_tools = [\"ea_read_source\", \"ea_answer_question\"]",
        "[tools.ea_answer_question]\npermission = \"always\"",
        "url = \"http://127.0.0.1:1/mcp\"",
        "api_key_env = \"EA_MCP_TOKEN\"",
        "include_project_context = false",
        "enable_telemetry = false",
        "enable_background_processes = false",
        "enable_subagents = false",
    ] {
        assert!(config.contains(line), "{line} not in {config}");
    }
    assert!(
        !config.contains("t0ken"),
        "the token stays out of the config"
    );

    let env = fs::read_to_string(base.join("env")).unwrap();
    let names = env
        .lines()
        .map(|line| line.split('=').next().unwrap())
        .collect::<Vec<_>>();
    for name in &names {
        assert!(
            [
                "HOME",
                "PATH",
                "USER",
                "LANG",
                "VIBE_HOME",
                "MISTRAL_API_KEY",
                "EA_MCP_TOKEN",
                "PWD",
                "OLDPWD",
                "SHLVL",
                "_"
            ]
            .contains(name),
            "{name} reached the runtime"
        );
    }
    assert!(env.contains("MISTRAL_API_KEY=k3y") && env.contains("EA_MCP_TOKEN=t0ken"));
    fs::remove_dir_all(&work_dir).unwrap();
}

#[test]
fn a_session_without_the_key_or_a_finished_export_fails() {
    let work_dir = std::env::temp_dir().join(format!("ea-vibe-fail-{}", std::process::id()));
    let (sender, _receiver) = events();
    let refused = runtime(&work_dir, "#!/bin/sh\n", None).start(&launch(), sender);
    assert!(refused.err().unwrap().contains("MISTRAL_API_KEY"));

    let interrupted = runtime(
        &work_dir,
        r#"#!/bin/sh
out=""; prev=""
for arg in "$@"; do [ "$prev" = "--output-dir" ] && out="$arg"; prev="$arg"; done
echo '{"outcome":"interrupted","stop_reason":"max_price","usage":{}}' > "$out/export.json"
"#,
        Some("k3y"),
    );
    let (sender, receiver) = events();
    let _session = interrupted.start(&launch(), sender).unwrap();
    assert!(matches!(next(&receiver), RuntimeEvent::Usage(_)));
    assert!(matches!(
        next(&receiver),
        RuntimeEvent::Finished(Err(reason)) if reason == "interrupted: max_price"
    ));

    // A server that did not connect is only a warning to Vibe, which runs on.
    let unconnected = runtime(
        &work_dir,
        r#"#!/bin/sh
out=""; prev=""
for arg in "$@"; do [ "$prev" = "--output-dir" ] && out="$arg"; prev="$arg"; done
echo '{"outcome":"finished","usage":{},"warnings":[{"source":"integrations_unavailable","message":"MCP server '"'ea'"' failed to connect"}]}' > "$out/export.json"
"#,
        Some("k3y"),
    );
    let (sender, receiver) = events();
    let _session = unconnected.start(&launch(), sender).unwrap();
    assert!(matches!(next(&receiver), RuntimeEvent::Usage(_)));
    assert!(matches!(
        next(&receiver),
        RuntimeEvent::Finished(Err(reason)) if reason == "MCP server 'ea' failed to connect"
    ));
    fs::remove_dir_all(&work_dir).unwrap();
}
