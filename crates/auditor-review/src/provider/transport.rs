use std::fmt;
use std::io::Read;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use reqwest::blocking::{Client, Request};
use reqwest::header::{HeaderName, HeaderValue, RETRY_AFTER};
use reqwest::{redirect, Method};

pub struct TransportRequest {
    pub url: String,
    pub headers: Vec<TransportHeader>,
    pub body: Vec<u8>,
    /// How long the request may go without receiving anything: before the
    /// response starts, or between two parts of a streamed body. A response
    /// still arriving may run to [`RUNNING_LIMIT_FACTOR`] times this.
    pub timeout_ms: u64,
    pub max_response_bytes: usize,
}

/// A request receiving data runs to this many times its `timeout_ms`, so a
/// slow stream finishes and a never-ending one still stops.
pub const RUNNING_LIMIT_FACTOR: u32 = 4;

pub enum TransportHeader {
    Literal {
        name: String,
        value: String,
    },
    Environment {
        name: String,
        variable: String,
        prefix: String,
    },
}

#[derive(Debug)]
pub struct TransportResponse {
    pub status: u16,
    pub body: Vec<u8>,
    /// How long the provider asked to be left alone (`Retry-After` in
    /// seconds); none when it did not say, or said it as a date.
    pub retry_after: Option<Duration>,
}

pub trait Transport: Send + Sync {
    fn post(&self, request: TransportRequest) -> Result<TransportResponse, String>;

    fn get(&self, _request: TransportRequest) -> Result<TransportResponse, String> {
        Err("transport does not support model discovery".to_string())
    }

    /// Waits before a request is retried after a failure with no model
    /// output, or before one the provider's request interval holds back.
    fn wait(&self, delay: Duration) {
        std::thread::sleep(delay);
    }
}

#[derive(Default)]
pub struct HttpTransport {
    client: OnceLock<Result<Client, String>>,
}

impl fmt::Debug for HttpTransport {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("HttpTransport")
    }
}

impl Transport for HttpTransport {
    fn post(&self, request: TransportRequest) -> Result<TransportResponse, String> {
        self.request(request, Method::POST)
    }

    fn get(&self, request: TransportRequest) -> Result<TransportResponse, String> {
        self.request(request, Method::GET)
    }
}

impl HttpTransport {
    /// Runs the request on a worker thread that hands back the response
    /// head and each body chunk, so a stall is told from a slow stream: the
    /// request fails after `timeout_ms` with nothing received, or once the
    /// running limit passes.
    fn request(
        &self,
        request: TransportRequest,
        method: Method,
    ) -> Result<TransportResponse, String> {
        let silence = Duration::from_millis(request.timeout_ms);
        let (request, max_response_bytes) = self.build_request(request, method)?;
        let client = self.client()?.clone();
        let (events, received) = mpsc::sync_channel(64);
        std::thread::Builder::new()
            .name("http-transport".to_string())
            .spawn(move || stream_response(&client, request, &events))
            .map_err(|error| format!("failed to start HTTP transport worker: {error}"))?;
        collect_response(&received, silence, max_response_bytes)
    }

    fn build_request(
        &self,
        request: TransportRequest,
        method: Method,
    ) -> Result<(Request, usize), String> {
        if request.max_response_bytes == 0 {
            return Err("HTTP transport response budget must be positive".to_string());
        }
        let max_response_bytes = request.max_response_bytes;
        let client = self.client()?;
        let mut builder = client
            .request(method.clone(), &request.url)
            // A backstop for the worker: the caller gives up at the same limit.
            .timeout(
                Duration::from_millis(request.timeout_ms).saturating_mul(RUNNING_LIMIT_FACTOR),
            );
        for header in request.headers {
            let (name, value) = resolve_header(header)?;
            builder = builder.header(name, value);
        }
        if method == Method::POST {
            builder = builder.body(request.body);
        }
        let request = builder
            .build()
            .map_err(|error| format!("failed to build HTTP request: {}", error.without_url()))?;
        Ok((request, max_response_bytes))
    }

    fn client(&self) -> Result<&Client, String> {
        self.client
            .get_or_init(|| {
                Client::builder()
                    .no_proxy()
                    .redirect(redirect::Policy::none())
                    .build()
                    .map_err(|error| {
                        format!(
                            "failed to initialize HTTP transport: {}",
                            error.without_url()
                        )
                    })
            })
            .as_ref()
            .map_err(Clone::clone)
    }
}

enum ResponseEvent {
    Head {
        status: u16,
        retry_after: Option<Duration>,
    },
    Chunk(Vec<u8>),
    End,
    Failed(String),
}

/// Sends the response head, then each body chunk as it arrives; stops when
/// the caller has gone.
fn stream_response(client: &Client, request: Request, events: &SyncSender<ResponseEvent>) {
    let mut response = match client.execute(request) {
        Ok(response) => response,
        Err(error) => {
            let kind = if error.is_timeout() {
                "timed out"
            } else {
                "failed"
            };
            let _ = events.send(ResponseEvent::Failed(format!(
                "HTTP transport request {kind}: {}",
                error.without_url()
            )));
            return;
        }
    };
    let head = ResponseEvent::Head {
        status: response.status().as_u16(),
        retry_after: response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|value| value.to_str().ok())
            .and_then(retry_after_seconds),
    };
    if events.send(head).is_err() {
        return;
    }
    let mut buffer = vec![0u8; 16 * 1024];
    loop {
        let event = match response.read(&mut buffer) {
            Ok(0) => ResponseEvent::End,
            Ok(read) => ResponseEvent::Chunk(buffer[..read].to_vec()),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => ResponseEvent::Failed(body_error(&error)),
        };
        let last = !matches!(event, ResponseEvent::Chunk(_));
        if events.send(event).is_err() || last {
            return;
        }
    }
}

fn body_error(error: &std::io::Error) -> String {
    // The request's backstop deadline covers its body: a stream still
    // arriving when it passes is a timeout, not a broken connection.
    let timed_out = error.kind() == std::io::ErrorKind::TimedOut
        || error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<reqwest::Error>())
            .is_some_and(reqwest::Error::is_timeout);
    let kind = if timed_out { "timed out" } else { "failed" };
    format!("reading the HTTP response {kind}: {error}")
}

/// Gathers the worker's events into a response, failing on `silence` with
/// nothing received, past the running limit, or past the byte budget.
fn collect_response(
    events: &Receiver<ResponseEvent>,
    silence: Duration,
    max_response_bytes: usize,
) -> Result<TransportResponse, String> {
    let limit = silence.saturating_mul(RUNNING_LIMIT_FACTOR);
    let deadline = Instant::now() + limit;
    let mut partial = PartialResponse {
        head: None,
        body: Vec::new(),
        max_response_bytes,
    };
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        match events.recv_timeout(silence.min(left)) {
            Ok(event) => {
                if let Some(response) = partial.take(event)? {
                    return Ok(response);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                return Err(partial.timed_out(left <= silence, silence, limit));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err("HTTP transport worker stopped without a response".to_string());
            }
        }
    }
}

/// A response as far as its events have arrived.
struct PartialResponse {
    head: Option<(u16, Option<Duration>)>,
    body: Vec<u8>,
    max_response_bytes: usize,
}

impl PartialResponse {
    /// Adds one event; the finished response once the body has ended.
    fn take(&mut self, event: ResponseEvent) -> Result<Option<TransportResponse>, String> {
        match event {
            ResponseEvent::Head {
                status,
                retry_after,
            } => self.head = Some((status, retry_after)),
            ResponseEvent::Chunk(chunk) => {
                self.body.extend_from_slice(&chunk);
                if self.body.len() > self.max_response_bytes {
                    return Err(format!(
                        "HTTP response exceeds {} byte budget",
                        self.max_response_bytes
                    ));
                }
            }
            ResponseEvent::Failed(message) => return Err(message),
            ResponseEvent::End => {
                let (status, retry_after) = self
                    .head
                    .ok_or("HTTP transport worker ended before the response head")?;
                return Ok(Some(TransportResponse {
                    status,
                    body: std::mem::take(&mut self.body),
                    retry_after,
                }));
            }
        }
        Ok(None)
    }

    fn timed_out(&self, past_limit: bool, silence: Duration, limit: Duration) -> String {
        let stage = if self.head.is_some() {
            "reading the HTTP response"
        } else {
            "HTTP transport request"
        };
        if past_limit {
            format!(
                "{stage} timed out: still running after {} s",
                limit.as_secs()
            )
        } else {
            format!(
                "{stage} timed out: nothing received for {} s",
                silence.as_secs()
            )
        }
    }
}

/// A `Retry-After` value in delay seconds.
fn retry_after_seconds(value: &str) -> Option<Duration> {
    value.trim().parse().ok().map(Duration::from_secs)
}

fn resolve_header(header: TransportHeader) -> Result<(HeaderName, HeaderValue), String> {
    let (name, value) = match header {
        TransportHeader::Literal { name, value } => (name, value),
        TransportHeader::Environment {
            name,
            variable,
            prefix,
        } => {
            let secret = std::env::var(&variable).map_err(|_| {
                format!("provider API key environment variable is unset: {variable}")
            })?;
            (name, format!("{prefix}{secret}"))
        }
    };
    let name = HeaderName::from_bytes(name.as_bytes())
        .map_err(|_| "provider request contains an invalid header name".to_string())?;
    let value = HeaderValue::from_str(&value)
        .map_err(|_| "provider request contains an invalid header value".to_string())?;
    Ok((name, value))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(max_response_bytes: usize) -> TransportRequest {
        TransportRequest {
            url: "http://127.0.0.1:8080/v1/responses".to_string(),
            headers: vec![TransportHeader::Literal {
                name: "content-type".to_string(),
                value: "application/json".to_string(),
            }],
            body: br#"{"probe":true}"#.to_vec(),
            timeout_ms: 2_000,
            max_response_bytes,
        }
    }

    #[test]
    fn builds_typed_stateless_request_with_deadline_and_body() {
        let transport = HttpTransport::default();
        let (request, response_budget) =
            transport.build_request(request(64), Method::POST).unwrap();
        assert_eq!(request.method(), Method::POST);
        assert_eq!(request.url().as_str(), "http://127.0.0.1:8080/v1/responses");
        assert_eq!(request.headers()["content-type"], "application/json");
        assert_eq!(request.timeout(), Some(&Duration::from_millis(8_000)));
        assert_eq!(
            request.body().and_then(|body| body.as_bytes()),
            Some(br#"{"probe":true}"#.as_slice())
        );
        assert_eq!(response_budget, 64);
        assert!(std::ptr::eq(
            transport.client().unwrap(),
            transport.client().unwrap()
        ));
    }

    /// Serves one HTTP/1.1 response on a local port: the head, then each
    /// body part after its delay.
    fn serve(parts: Vec<(u64, &'static str)>) -> String {
        use std::io::Write;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = [0u8; 4096];
            let _ = stream.read(&mut head);
            let length: usize = parts.iter().map(|(_, part)| part.len()).sum();
            let _ = write!(
                stream,
                "HTTP/1.1 200 OK\r\ncontent-length: {length}\r\n\r\n"
            );
            for (delay, part) in parts {
                std::thread::sleep(Duration::from_millis(delay));
                if stream.write_all(part.as_bytes()).is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(2_000));
        });
        format!("http://{address}/v1/chat/completions")
    }

    fn post(
        url: String,
        timeout_ms: u64,
        max_response_bytes: usize,
    ) -> Result<TransportResponse, String> {
        HttpTransport::default().post(TransportRequest {
            url,
            headers: Vec::new(),
            body: b"{}".to_vec(),
            timeout_ms,
            max_response_bytes,
        })
    }

    #[test]
    fn a_stream_still_arriving_past_the_timeout_is_kept() {
        let parts = vec![(0, "ab"), (150, "cd"), (150, "ef"), (150, "gh")];
        let response = post(serve(parts), 300, 64).unwrap();
        assert_eq!(response.status, 200);
        assert_eq!(response.body, b"abcdefgh");
    }

    #[test]
    fn a_stream_that_stops_arriving_times_out_after_the_silence() {
        let started = Instant::now();
        let error = post(serve(vec![(0, "ab"), (1_500, "cd")]), 300, 64).unwrap_err();
        assert!(
            error.starts_with("reading the HTTP response timed out: nothing received"),
            "{error}"
        );
        assert!(started.elapsed() < Duration::from_millis(1_000));
    }

    #[test]
    fn a_stream_past_the_running_limit_times_out() {
        // 100 ms gaps under a 250 ms silence; the limit is 1 s, the stream 1.5 s.
        let parts = std::iter::once((0, "a"))
            .chain(std::iter::repeat_n((100, "b"), 15))
            .collect();
        let error = post(serve(parts), 250, 64).unwrap_err();
        assert!(error.contains("timed out: still running after"), "{error}");
    }

    #[test]
    fn the_response_body_keeps_its_exact_byte_budget() {
        assert_eq!(
            post(serve(vec![(0, "1234")]), 1_000, 4).unwrap().body,
            b"1234"
        );
        let error = post(serve(vec![(0, "12345")]), 1_000, 4).unwrap_err();
        assert!(error.contains("exceeds 4 byte budget"), "{error}");
    }

    #[test]
    fn a_body_error_from_the_backstop_deadline_is_a_timeout() {
        let timed_out = std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "request or response body error",
        );
        assert!(body_error(&timed_out).starts_with("reading the HTTP response timed out"));
        let broken = std::io::Error::other("request or response body error");
        assert!(body_error(&broken).starts_with("reading the HTTP response failed"));
    }

    #[test]
    fn rejects_zero_response_budget_before_network_execution() {
        let error = HttpTransport::default()
            .build_request(request(0), Method::GET)
            .err()
            .unwrap();
        assert!(error.contains("response budget must be positive"));
    }

    #[test]
    fn retry_after_is_read_in_seconds_and_a_date_is_ignored() {
        assert_eq!(retry_after_seconds(" 30 "), Some(Duration::from_secs(30)));
        assert_eq!(retry_after_seconds("Wed, 21 Oct 2026 07:28:00 GMT"), None);
    }
}
