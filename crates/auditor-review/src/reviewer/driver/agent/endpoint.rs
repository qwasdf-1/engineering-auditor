//! The review's MCP endpoint: EA's tools over streamable HTTP on the
//! loopback interface, for an agent runtime's question session.
//!
//! One endpoint serves the whole review. While a question is open it lists
//! that question's tools and accepts calls bearing its token; a call goes
//! to the driver, which answers it through the question's session. Any
//! other token, or a call while no question is open, is refused.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use serde_json::{json, Value};

use super::Event;
use crate::ToolSpec;

/// The name runtimes give EA's server, which prefixes its tools.
pub(super) const SERVER_NAME: &str = "ea";
const HEAD_BYTES: usize = 64 * 1024;
const BODY_BYTES: usize = 8 * 1024 * 1024;
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a call may wait for its result; a patch check is a full scan.
const CALL_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// A tool call from the runtime, answered on `reply`.
pub(super) struct McpCall {
    pub(super) session: u64,
    pub(super) id: String,
    pub(super) name: String,
    pub(super) arguments: Value,
    pub(super) reply: Sender<String>,
}

#[derive(Default)]
struct Open {
    question: Option<(u64, String)>,
    tools: Vec<Value>,
}

pub(super) struct Endpoint {
    listener: Loopback,
    open: Arc<Mutex<Open>>,
}

/// A listener on the loopback interface that serves each connection on
/// its own thread until it is dropped.
pub(super) struct Loopback {
    address: SocketAddr,
    stopping: Arc<AtomicBool>,
}

impl Loopback {
    pub(super) fn start(
        what: &str,
        serve: impl Fn(TcpStream) + Clone + Send + 'static,
    ) -> Result<Self, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|error| format!("{what} could not bind: {error}"))?;
        let address = listener.local_addr().map_err(|error| error.to_string())?;
        let stopping = Arc::new(AtomicBool::new(false));
        let stop = stopping.clone();
        thread::spawn(move || {
            for stream in listener.incoming() {
                if stop.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(stream) = stream else { continue };
                let serve = serve.clone();
                thread::spawn(move || serve(stream));
            }
        });
        Ok(Self { address, stopping })
    }

    pub(super) fn address(&self) -> SocketAddr {
        self.address
    }
}

impl Drop for Loopback {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        // Wakes the accept loop so it sees the flag.
        let _ = TcpStream::connect(self.address);
    }
}

impl Endpoint {
    pub(super) fn start(events: Sender<Event>) -> Result<Self, String> {
        let open = Arc::new(Mutex::new(Open::default()));
        let shared = open.clone();
        let listener = Loopback::start("the review's MCP endpoint", move |stream| {
            serve(stream, &shared, &events);
        })?;
        Ok(Self { listener, open })
    }

    pub(super) fn url(&self) -> String {
        format!("http://{}/mcp", self.listener.address())
    }

    /// Opens a question: its session number, token, and tools.
    pub(super) fn open(&self, session: u64, token: &str, tools: &[ToolSpec]) {
        let mut open = self.open.lock().expect("endpoint state");
        open.question = Some((session, token.to_string()));
        open.tools = tools.iter().map(mcp_tool).collect();
    }

    pub(super) fn close(&self) {
        *self.open.lock().expect("endpoint state") = Open::default();
    }
}

fn mcp_tool(spec: &ToolSpec) -> Value {
    json!({"name": spec.name, "description": spec.description, "inputSchema": spec.parameters})
}

pub(super) struct Request {
    pub(super) method: String,
    authorization: Option<String>,
    pub(super) body: Vec<u8>,
}

fn serve(stream: TcpStream, open: &Mutex<Open>, events: &Sender<Event>) {
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let (status, body) = match read_request(stream) {
        Ok(request) => respond(&request, open, events),
        Err(status) => (status, Vec::new()),
    };
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        401 => "Unauthorized",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        _ => "Bad Request",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = writer.write_all(head.as_bytes());
    let _ = writer.write_all(&body);
}

pub(super) fn read_request(stream: TcpStream) -> Result<Request, u16> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    let mut head_bytes = 0;
    let mut read_line = |line: &mut String| {
        line.clear();
        let read = reader.read_line(line).map_err(|_| 400u16)?;
        head_bytes += read;
        if read == 0 || head_bytes > HEAD_BYTES {
            return Err(400u16);
        }
        Ok(line.trim_end().to_string())
    };
    let request_line = read_line(&mut line)?;
    let method = request_line
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_string();
    let (mut length, mut authorization) = (0, None);
    loop {
        let header = read_line(&mut line)?;
        if header.is_empty() {
            break;
        }
        let Some((name, value)) = header.split_once(':') else {
            continue;
        };
        match name.trim().to_ascii_lowercase().as_str() {
            "content-length" => length = value.trim().parse().map_err(|_| 400u16)?,
            "authorization" => authorization = Some(value.trim().to_string()),
            _ => {}
        }
    }
    if length > BODY_BYTES {
        return Err(413);
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).map_err(|_| 400u16)?;
    Ok(Request {
        method,
        authorization,
        body,
    })
}

fn respond(request: &Request, open: &Mutex<Open>, events: &Sender<Event>) -> (u16, Vec<u8>) {
    if request.method != "POST" {
        return (405, Vec::new());
    }
    let (session, tools) = {
        let open = open.lock().expect("endpoint state");
        match &open.question {
            Some((session, token))
                if request.authorization.as_deref() == Some(&format!("Bearer {token}")) =>
            {
                (*session, open.tools.clone())
            }
            _ => return (401, Vec::new()),
        }
    };
    let Ok(message) = serde_json::from_slice::<Value>(&request.body) else {
        return (400, Vec::new());
    };
    let Some(id) = message.get("id").cloned() else {
        // A notification.
        return (202, Vec::new());
    };
    let params = &message["params"];
    let result = match message["method"].as_str().unwrap_or("") {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION")},
        }),
        "tools/list" => json!({"tools": tools}),
        "tools/call" => call(session, &id, params, events),
        "ping" => json!({}),
        other => {
            let error =
                json!({"code": -32601, "message": format!("method `{other}` is not served")});
            return reply(json!({"jsonrpc": "2.0", "id": id, "error": error}));
        }
    };
    reply(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

fn reply(message: Value) -> (u16, Vec<u8>) {
    (
        200,
        serde_json::to_vec(&message).expect("a JSON-RPC reply serializes"),
    )
}

/// Hands the call to the driver and waits for its result.
fn call(session: u64, id: &Value, params: &Value, events: &Sender<Event>) -> Value {
    let (reply, result) = channel();
    let call_id = params["_meta"]["claudecode/toolUseId"]
        .as_str()
        .map_or_else(|| id.to_string(), ToString::to_string);
    let call = McpCall {
        session,
        id: call_id,
        name: params["name"].as_str().unwrap_or("").to_string(),
        arguments: params.get("arguments").cloned().unwrap_or(json!({})),
        reply,
    };
    let text = if events.send(Event::Call(call)).is_ok() {
        result
            .recv_timeout(CALL_TIMEOUT)
            .unwrap_or_else(|_| "This question is closed; stop.".to_string())
    } else {
        "This question is closed; stop.".to_string()
    };
    json!({"content": [{"type": "text", "text": text}]})
}
