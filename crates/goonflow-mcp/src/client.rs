//! The loopback HTTP half of the sidecar (#134).
//!
//! One GET and one POST to a listener on this machine, and nothing else. It is written here rather
//! than pulled from an HTTP client crate because the whole point of this binary is to be a small
//! thing a client can spawn: the request is four lines of text, and the answer is read to end-of-
//! file because the request says `Connection: close` — no keep-alive, no pooling, no TLS code in a
//! binary that can only ever talk to 127.0.0.1.
//!
//! What this half must get right is the *failure* half: "nothing is listening there" has to be
//! told apart from "something is there and did not answer", because those two mean stale pointer
//! and unreachable app, and the person reading the answer does something different for each.

use serde_json::Value;
use std::fmt;
use std::io::ErrorKind;
use std::net::Ipv4Addr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// The only address this crate ever dials.
pub const HOST: Ipv4Addr = Ipv4Addr::LOCALHOST;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

impl Reply {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).to_string()
    }

    pub fn json(&self) -> Option<Value> {
        serde_json::from_slice(&self.body).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetFault {
    /// Connection refused: nothing is bound to that port. This is what a stale pointer looks like.
    Refused,
    /// The dial itself got no answer inside the connect budget. On this machine a refused loopback
    /// port took 2.02 s to say so (measured), which is longer than the sidecar is willing to make a
    /// client wait for a refusal, so both of these mean "nothing is answering that port" and are
    /// told apart by their wording rather than by which verdict they get.
    DialTimeout(Duration),
    /// The dial was answered but the HTTP answer did not arrive in time.
    TimedOut,
    /// Any other transport error.
    Io(String),
    /// Bytes arrived that are not an HTTP answer.
    Protocol(String),
}

impl fmt::Display for NetFault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetFault::Refused => write!(f, "connection refused"),
            NetFault::DialTimeout(budget) => {
                write!(f, "no answer to the dial within {} ms", budget.as_millis())
            }
            NetFault::TimedOut => write!(f, "no answer in time"),
            NetFault::Io(why) => write!(f, "{why}"),
            NetFault::Protocol(why) => write!(f, "not an HTTP answer: {why}"),
        }
    }
}

impl NetFault {
    /// Nothing is answering that port: it either refused the dial or never took it. To this crate
    /// they are the same fact — the pointer names a port the app is not holding — and the plan's
    /// stale verdict is written for it. Measured on this machine, a refused loopback port takes
    /// 2.02 s to say so, so a short dial budget reaches this verdict first and the wording of the
    /// two sentences is what differs, not the verdict.
    pub fn no_listener(&self) -> bool {
        matches!(self, NetFault::Refused | NetFault::DialTimeout(_))
    }
}

/// `GET` or `POST` one path on the app's companion port.
///
/// `connect` bounds only the dial, so a stale pointer is named in well under a second; `overall`
/// covers the answer, which for a real command is the app's own work, not the network.
#[allow(clippy::too_many_arguments)]
pub async fn request(
    method: &str,
    port: u16,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
    connect: Duration,
    overall: Duration,
) -> Result<Reply, NetFault> {
    let whole = async move {
        let dial = tokio::time::timeout(connect, TcpStream::connect((HOST, port)))
            .await
            .map_err(|_| NetFault::DialTimeout(connect))?
            .map_err(transport)?;
        let mut stream = dial;
        let request = build_request(method, port, path, token, body);
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(transport)?;
        // The request says `Connection: close`, so the answer ends at end-of-file and there is no
        // framing to keep track of beyond a chunked body.
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).await.map_err(transport)?;
        parse_response(&raw)
    };
    tokio::time::timeout(overall, whole)
        .await
        .map_err(|_| NetFault::TimedOut)?
}

fn transport(e: std::io::Error) -> NetFault {
    match e.kind() {
        ErrorKind::ConnectionRefused => NetFault::Refused,
        ErrorKind::TimedOut => NetFault::TimedOut,
        other => NetFault::Io(format!("{other}")),
    }
}

fn build_request(
    method: &str,
    port: u16,
    path: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> String {
    let body = body.unwrap_or_default();
    let mut lines = vec![
        format!("{method} {path} HTTP/1.1"),
        format!("Host: 127.0.0.1:{port}"),
        "Accept: application/json".to_string(),
        "Connection: close".to_string(),
    ];
    if let Some(token) = token {
        lines.push(format!("Authorization: Bearer {token}"));
    }
    if !body.is_empty() {
        lines.push("Content-Type: application/json".to_string());
        lines.push(format!("Content-Length: {}", body.len()));
    }
    format!("{}\r\n\r\n{body}", lines.join("\r\n"))
}

/// The whole answer is read at once, so this splits it and, if the server framed the body as
/// chunks, takes the body back out of that framing.
fn parse_response(raw: &[u8]) -> Result<Reply, NetFault> {
    let Some(split) = find_bytes(raw, b"\r\n\r\n") else {
        return Err(NetFault::Protocol(
            "no end-of-headers marker in what arrived".to_string(),
        ));
    };
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or_default();
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| {
            NetFault::Protocol(format!("status line `{status_line}` carries no code"))
        })?;
    let headers = lines.collect::<Vec<&str>>().join("\n").to_ascii_lowercase();
    let body = &raw[split + 4..];
    let framed = headers.contains("transfer-encoding") && headers.contains("chunked");
    let body = if framed {
        dechunk(body)?
    } else {
        body.to_vec()
    };
    Ok(Reply { status, body })
}

/// Chunked framing: `<hex size>\r\n<bytes>\r\n`, ending with a zero-size chunk and optional
/// trailers. A body that stops short of that is a torn answer and is said as one.
fn dechunk(mut body: &[u8]) -> Result<Vec<u8>, NetFault> {
    let mut out = Vec::new();
    loop {
        let Some(end) = find_bytes(body, b"\r\n") else {
            return Err(NetFault::Protocol(
                "a chunked body ended before its size line".to_string(),
            ));
        };
        let line = String::from_utf8_lossy(&body[..end]).to_string();
        let size_text = line.split(';').next().unwrap_or_default().trim();
        let size = usize::from_str_radix(size_text, 16)
            .map_err(|_| NetFault::Protocol(format!("chunk size `{size_text}` is not hex")))?;
        body = &body[end + 2..];
        if size == 0 {
            return Ok(out);
        }
        if body.len() < size {
            return Err(NetFault::Protocol(format!(
                "a chunk promised {size} bytes and carried {}",
                body.len()
            )));
        }
        out.extend_from_slice(&body[..size]);
        body = &body[size..];
        if body.len() >= 2 && &body[..2] == b"\r\n" {
            body = &body[2..];
        }
    }
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if haystack.len() < needle.len() {
        return None;
    }
    (0..=haystack.len() - needle.len()).find(|&i| &haystack[i..i + needle.len()] == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_answer_splits_at_the_blank_line() {
        let raw = b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 9\r\n\r\n{\"ok\":true}";
        let reply = parse_response(raw).expect("a plain answer");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.text(), "{\"ok\":true}");
    }

    #[test]
    fn a_chunked_answer_is_taken_back_out_of_its_framing() {
        // The framing axum/hyper uses for a body whose size it does not know up front: 5 + 6 bytes
        // of body, then the zero chunk that ends it.
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\n{\"ok\"\r\n6\r\n:true}\r\n0\r\n\r\n";
        let reply = parse_response(raw).expect("a chunked answer");
        assert_eq!(reply.status, 200);
        assert_eq!(reply.text(), "{\"ok\":true}");
    }

    #[test]
    fn an_answer_that_is_not_one_is_named_not_guessed_at() {
        for raw in [
            b"garbage".as_slice(),
            b"HTTP/1.1\n\r\nbody".as_slice(),
            b"HTTP/1.1 OK OK\r\n\r\n".as_slice(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nnope".as_slice(),
            b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nff\r\nshort".as_slice(),
        ] {
            let parsed = parse_response(raw);
            assert!(
                matches!(parsed, Err(NetFault::Protocol(_))),
                "{:?} is not an answer this code should accept",
                String::from_utf8_lossy(raw)
            );
        }
    }

    #[test]
    fn a_refused_connection_is_a_stale_pointer_not_a_slow_app() {
        assert_eq!(
            NetFault::Refused.to_string(),
            "connection refused",
            "the words the stale verdict is built from"
        );
        let refused = transport(std::io::Error::new(
            ErrorKind::ConnectionRefused,
            "target machine actively refused it",
        ));
        assert_eq!(refused, NetFault::Refused);
        assert_eq!(
            transport(std::io::Error::new(ErrorKind::TimedOut, "slow")),
            NetFault::TimedOut
        );
        assert!(matches!(
            transport(std::io::Error::other("something else")),
            NetFault::Io(_)
        ));
    }

    #[test]
    fn the_request_carries_the_bearer_the_length_and_close() {
        let built = build_request(
            "POST",
            45123,
            "/api/mcp/search_items",
            Some("tk"),
            Some("{\"q\":\"x\"}"),
        );
        assert!(built.starts_with("POST /api/mcp/search_items HTTP/1.1\r\n"));
        assert!(built.contains("Host: 127.0.0.1:45123\r\n"));
        assert!(built.contains("Authorization: Bearer tk\r\n"));
        assert!(built.contains("Content-Length: 9\r\n"));
        assert!(built.contains("Connection: close\r\n"));
        assert!(built.ends_with("\r\n\r\n{\"q\":\"x\"}"));

        let get = build_request("GET", 45123, "/api/handshake", None, None);
        assert!(
            !get.contains("Authorization"),
            "the handshake is the unauthenticated probe: {get}"
        );
        assert!(
            !get.contains("Content-Length"),
            "a GET carries no body: {get}"
        );
    }

    /// The one place the client is proved against a live socket: a listener this test starts, on a
    /// port the OS picked, answering two shapes. It also proves the failure half on a port that
    /// nothing is bound to, which is what a stale pointer names.
    #[tokio::test]
    async fn a_live_round_trip_and_a_refusal_on_a_dead_port() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                // The request has to be taken out of the socket before the answer is written and
                // the socket closed: on Windows a close with unread request bytes still in flight
                // comes back to the client as a reset, not as the answer.
                let mut seen = vec![0u8; 4096];
                {
                    use std::io::Read;
                    let _ = socket.read(&mut seen);
                }
                use std::io::Write;
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 11\r\n\r\n{\"ok\":true}");
                let _ = socket.flush();
            }
        });

        let got = request(
            "GET",
            port,
            "/api/handshake",
            None,
            None,
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await
        .expect("the test's own listener answers");
        assert_eq!(got.status, 200);
        assert_eq!(got.json().unwrap()["ok"], true);

        let posted = request(
            "POST",
            port,
            "/api/mcp/ping",
            Some("tk"),
            Some("{}"),
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .await
        .expect("the same listener answers a POST");
        assert_eq!(posted.status, 200);

        server.join().unwrap();

        // The listener is gone now, so this port is what a stale pointer names. Two budgets, two
        // shapes, one verdict: given time the port refuses outright (measured here at 2.02 s —
        // Windows does not answer a dead loopback port at once), and on the sidecar's own short
        // dial budget it gives up first. Both mean "nothing is holding that port", which is what
        // the stale verdict is for; only the wording differs.
        let patient = request(
            "GET",
            port,
            "/api/handshake",
            None,
            None,
            Duration::from_secs(4),
            Duration::from_secs(8),
        )
        .await;
        assert_eq!(
            patient,
            Err(NetFault::Refused),
            "given time, a dead port refuses rather than staying silent"
        );

        let quick = request(
            "GET",
            port,
            "/api/handshake",
            None,
            None,
            Duration::from_millis(250),
            Duration::from_secs(8),
        )
        .await;
        let why = quick.expect_err("a dead port cannot answer a request");
        assert!(
            why.no_listener(),
            "a short dial of a dead port must read as nothing listening, not as a slow app: {why}"
        );
    }

    #[test]
    fn both_ways_a_port_can_fail_to_answer_are_the_stale_verdict() {
        assert!(NetFault::Refused.no_listener());
        assert!(NetFault::DialTimeout(Duration::from_millis(250)).no_listener());
        // An app that took the connection and then stalled is the opposite case: something is
        // listening there, so this sidecar must not say the pointer is stale.
        assert!(!NetFault::TimedOut.no_listener());
        assert!(!NetFault::Io("reset by peer".into()).no_listener());
        assert_eq!(
            NetFault::DialTimeout(Duration::from_millis(750)).to_string(),
            "no answer to the dial within 750 ms",
            "the words the stale verdict is built from"
        );
    }
}
