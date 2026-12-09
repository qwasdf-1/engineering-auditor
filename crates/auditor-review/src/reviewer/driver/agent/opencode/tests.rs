use std::sync::mpsc::{channel, Receiver};
use std::time::Duration;

use super::*;
use crate::reviewer::driver::agent::{AgentProvider, Event, RuntimeEvent};

fn next(receiver: &Receiver<Event>) -> RuntimeEvent {
    match receiver.recv_timeout(Duration::from_secs(20)) {
        Ok(Event::Runtime(1, event)) => event,
        _ => panic!("no runtime event"),
    }
}

fn event(kind: &str, session: &str, data: Value) -> String {
    let mut data = data;
    data["sessionID"] = json!(session);
    format!("data: {}\n\n", json!({"type": kind, "data": data}))
}

#[test]
fn the_event_stream_reports_the_session_s_tools_usage_and_outcome() {
    let (sender, receiver) = channel();
    let directory = std::env::temp_dir().join(format!("ea-opencode-events-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    let reader = EventReader {
        events: AgentEvents { session: 1, sender },
        session: "ses_a".to_string(),
        tools: vec!["ea_read_source".to_string()],
        log: directory.join("events.jsonl"),
        stderr: PathBuf::new(),
        others: BTreeMap::new(),
    };
    let started = |id: &str, name: &str| {
        event(
            "session.tool.input.started",
            "ses_a",
            json!({"id": id, "name": name}),
        )
    };
    let stream = [
        ": heartbeat\n\n".to_string(),
        format!("data: {}\n\n", json!({"type": "server.connected", "data": {}})),
        // Another session's events are not this question's.
        event("session.tool.input.started", "ses_b", json!({"id": "x", "name": "bash"})),
        event("session.tool.success", "ses_b", json!({"id": "x"})),
        // A refused call, and one of EA's.
        started("a", "bash"),
        event("session.tool.failed", "ses_a", json!({"id": "a"})),
        started("b", "ea_read_source"),
        event("session.tool.success", "ses_a", json!({"id": "b"})),
        event(
            "session.usage.updated",
            "ses_a",
            json!({"tokens": {"input": 5, "output": 7, "reasoning": 1, "cache": {"read": 3, "write": 2}}}),
        ),
        // One OpenCode ran that is not EA's.
        started("c", "read"),
        event("session.tool.success", "ses_a", json!({"id": "c"})),
        event("session.execution.failed", "ses_a", json!({"error": {"message": "quota"}})),
        event("session.step.started", "ses_a", json!({})),
    ]
    .concat();
    let (opened, open) = channel();
    reader.read(stream.as_bytes(), &opened);
    assert!(open.try_recv().is_ok(), "the stream's opening is reported");
    for _ in 0..4 {
        assert!(matches!(next(&receiver), RuntimeEvent::Activity));
    }
    match next(&receiver) {
        RuntimeEvent::Usage(usage) => assert_eq!(
            (
                usage.input_tokens,
                usage.cached_input_tokens,
                usage.output_tokens
            ),
            (10, 3, 8)
        ),
        _ => panic!("no usage"),
    }
    assert!(matches!(next(&receiver), RuntimeEvent::Activity));
    assert!(matches!(next(&receiver), RuntimeEvent::Foreign(name) if name == "read"));
    assert!(matches!(next(&receiver), RuntimeEvent::Finished(Err(reason)) if reason == "quota"));
    assert!(
        receiver.try_recv().is_err(),
        "nothing is read after the outcome"
    );
    let log = fs::read_to_string(directory.join("events.jsonl")).unwrap();
    assert_eq!(log.lines().count(), 11, "{log}");
    fs::remove_dir_all(&directory).unwrap();
}

#[test]
fn the_server_s_config_gives_the_reviewer_ea_s_tools_and_nothing_else() {
    let launch = AgentLaunch {
        question_id: "question:abc",
        model: "ollama-cloud/kimi",
        system: "EA's instructions",
        opening: "The question.",
        endpoint: "http://127.0.0.1:1/mcp",
        token: "t0ken",
        server: "ea",
        tools: &["read_source"],
        read_source: None,
        provider: None,
    };
    let config = config(
        &launch,
        "http://127.0.0.1:2/v1",
        "kimi",
        Path::new("/p/plugin"),
    );
    let agent = &config["agent"][AGENT];
    assert_eq!(agent["prompt"], "EA's instructions");
    assert_eq!(
        agent["tools"],
        json!({"*": false, "ea_*": true, "read": true})
    );
    assert_eq!(
        agent["permission"],
        json!({"*": "deny", "ea_*": "allow", "read": "allow"})
    );
    assert_eq!(config["plugin"], json!(["/p/plugin"]));
    assert_eq!(
        config["mcp"]["ea"]["headers"]["Authorization"],
        "Bearer t0ken"
    );
    assert_eq!(config["mcp"]["ea"]["url"], "http://127.0.0.1:1/mcp");
    assert_eq!(config["instructions"], json!([]));
    assert_eq!(config["snapshot"], false);
    let preflight = &config["provider"][preflight::PROVIDER];
    assert_eq!(preflight["options"]["baseURL"], "http://127.0.0.1:2/v1");
    assert!(preflight["models"]["kimi"].is_object());
    assert_eq!(
        config["provider"].as_object().unwrap().len(),
        1,
        "the route's own provider comes from the operator's login"
    );
    let provider = AgentProvider {
        id: "meta".to_string(),
        base_url: "https://api.meta.ai/v1".to_string(),
        api_key_env: "META_MODEL_API_KEY".to_string(),
        context_tokens: 1_048_576,
        max_output_tokens: 65_536,
    };
    let named = AgentLaunch {
        model: "meta/muse-ember-1.1",
        provider: Some(&provider),
        ..launch
    };
    let given = super::config(
        &named,
        "http://127.0.0.1:2/v1",
        "muse-ember-1.1",
        Path::new("/p"),
    );
    let meta = &given["provider"]["meta"];
    assert_eq!(meta["options"]["baseURL"], "https://api.meta.ai/v1");
    assert_eq!(
        meta["options"]["apiKey"], "{env:META_MODEL_API_KEY}",
        "the key stays in the server's environment, out of its config"
    );
    assert_eq!(
        meta["models"]["muse-ember-1.1"]["limit"]["context"],
        1_048_576
    );
    assert_eq!(rules("ea")[1]["action"], "ea_*");
    assert_eq!(rules("ea")[2]["action"], "read");

    let runtime = OpencodeRuntime {
        executable: PathBuf::from("/nonexistent/opencode"),
        work_dir: std::env::temp_dir(),
    };
    let (sender, _receiver) = channel();
    let unnamed = AgentLaunch {
        model: "kimi",
        ..launch
    };
    let error = runtime
        .start(&unnamed, AgentEvents { session: 1, sender })
        .err()
        .unwrap();
    assert!(error.contains("provider/model"), "{error}");
}
