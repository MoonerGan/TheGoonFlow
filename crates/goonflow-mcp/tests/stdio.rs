//! The sidecar as an MCP client actually runs it (#134): spawn the exe, talk MCP on its stdio, and
//! answer it with a stand-in for the app on a loopback port.
//!
//! What this proves that the unit tests inside the crate cannot: that stdout carries nothing but
//! protocol bytes out of a real process, that `--pointer` reaches the file, and that every named
//! refusal arrives at the client as a tool result with words in it. The stand-in is not the app, so
//! this file proves the sidecar's half only; the app's half — the pointer file written on unlock
//! and deleted on lock — is proved in the desktop crate, and the two halves meet on the bytes
//! `mcp_pointer::write` writes and `goonflow_mcp::pointer::read` reads.
//!
//! Scratch is `%TEMP%\goon-mcp-stdio-*`, and each test deletes the folder it made.
//! `GOON_KEEP_SCRATCH=1` keeps them, the same escape the app's own suite honours.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

// ---------- scratch ----------

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Scratch {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("goon-mcp-stdio-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Scratch(dir)
    }

    fn pointer_path(&self) -> PathBuf {
        self.0.join("mcp.json")
    }

    /// A pointer file with the fields the app writes. `pid` is normally this test process's pid,
    /// which is what `mcp_pointer::write` puts there; a test passes some other pid to make the
    /// pointer belong to a process that is not the one answering.
    fn write_pointer(&self, port: u16, token: &str, deny: &[&str], pid: u32) -> PathBuf {
        let body = serde_json::json!({
            "version": 1,
            "port": port,
            "token": token,
            "allow": "all",
            "deny": deny,
            "pid": pid,
            "written": 1_760_000_000_u64,
        });
        let path = self.pointer_path();
        std::fs::write(&path, serde_json::to_vec_pretty(&body).unwrap()).unwrap();
        path
    }

    fn remove_pointer(&self) {
        let _ = std::fs::remove_file(self.pointer_path());
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var("GOON_KEEP_SCRATCH").is_ok_and(|v| v == "1") {
            if self.0.exists() {
                println!("kept scratch: {}", self.0.display());
            }
            return;
        }
        if let Err(e) = std::fs::remove_dir_all(&self.0) {
            eprintln!("left scratch behind in %TEMP% — {}: {e}", self.0.display());
        }
    }
}

// ---------- the stand-in app ----------

struct Request {
    path: String,
    bearer: Option<String>,
    body: String,
}

/// A stand-in for the running GoonFlow: a loopback listener answering `/api/handshake` and
/// `/api/mcp/<command>` the way `companion.rs` does, including the `423` a locked vault answers and
/// the `404` a command with no door yet gets. Every switch is settable while it runs, because the
/// interesting cases are the ones where the app changes under the sidecar's feet.
struct Stub {
    port: u16,
    locked: Arc<AtomicBool>,
    /// The pid the stub says it is. A pointer naming any other pid does not belong here.
    pid: Arc<AtomicU64>,
    /// Off means this build of the app has no `/api/mcp/*` routes yet — the case cards #131/#132
    /// close. On means it answers the commands named below.
    doors: Arc<AtomicBool>,
    token: Arc<Mutex<String>>,
    stop: Arc<AtomicBool>,
    /// Every `/api/mcp/*` the sidecar actually asked for, in order. A test reads this to show a
    /// refused call never reached the app, and that a 404 was not retried.
    seen: Arc<Mutex<Vec<String>>>,
}

impl Stub {
    fn start(token: &str) -> Stub {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port for the stand-in");
        let port = listener.local_addr().unwrap().port();
        let stub = Stub {
            port,
            locked: Arc::new(AtomicBool::new(false)),
            pid: Arc::new(AtomicU64::new(std::process::id() as u64)),
            doors: Arc::new(AtomicBool::new(true)),
            token: Arc::new(Mutex::new(token.to_string())),
            stop: Arc::new(AtomicBool::new(false)),
            seen: Arc::new(Mutex::new(Vec::new())),
        };
        let (locked, pid, doors, bearer, stop, seen) = (
            stub.locked.clone(),
            stub.pid.clone(),
            stub.doors.clone(),
            stub.token.clone(),
            stub.stop.clone(),
            stub.seen.clone(),
        );
        std::thread::spawn(move || {
            let _ = listener.set_nonblocking(false);
            while !stop.load(Ordering::Relaxed) {
                let Ok((mut socket, _)) = listener.accept() else {
                    break;
                };
                if let Some(request) = read_request(&mut socket) {
                    let answer = route(&request, &locked, &pid, &doors, &bearer, &seen);
                    let _ = socket.write_all(answer.as_bytes());
                    let _ = socket.flush();
                }
                // The request said `Connection: close`, so ending the socket is the whole answer's
                // last byte. Closing while request bytes are still unread shows up at the client as
                // a reset rather than an answer, which is why `read_request` reads first.
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
        });
        stub
    }

    fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn asked(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// One request, read to the end of its body. The sidecar writes its headers and body in one write,
/// so this is usually one read; the byte-at-a-time form is here so a stand-in that ever sees a split
/// read still answers the request it was actually sent.
fn read_request(socket: &mut impl Read) -> Option<Request> {
    let mut buf: Vec<u8> = Vec::new();
    let mut byte = [0u8; 1];
    let head_end = loop {
        if socket.read(&mut byte).ok()? == 0 {
            return None;
        }
        buf.push(byte[0]);
        if buf.len() >= 4 && &buf[buf.len() - 4..] == b"\r\n\r\n" {
            break buf.len() - 4;
        }
        if buf.len() > 64 * 1024 {
            return None;
        }
    };
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let path = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .unwrap_or_default()
        .to_string();
    let bearer = head
        .lines()
        .find(|line| starts_ignore(line, "authorization"))
        .and_then(|line| line.split_once(':'))
        .map(|(_, value)| {
            // `Authorization: Bearer <token>` — the scheme is not part of the secret, and
            // `companion.rs` checks the token the same way.
            let value = value.trim();
            match value.strip_prefix("Bearer ") {
                Some(stripped) => stripped.trim().to_string(),
                None => value.to_string(),
            }
        });
    let length: usize = head
        .lines()
        .find(|line| starts_ignore(line, "content-length"))
        .and_then(|line| line.split_once(':'))
        .and_then(|(_, value)| value.trim().parse().ok())
        .unwrap_or(0);
    let mut body = buf[head_end + 4..].to_vec();
    while body.len() < length {
        let mut more = [0u8; 1];
        if socket.read(&mut more).ok()? == 0 {
            break;
        }
        body.push(more[0]);
    }
    Some(Request {
        path,
        bearer,
        body: String::from_utf8_lossy(&body).to_string(),
    })
}

/// A header line starts with this name, whichever way the case went. `str` has no case-insensitive
/// prefix test, and the sidecar writes these in lower case while a proxy might not.
fn starts_ignore(line: &str, prefix: &str) -> bool {
    line.len() >= prefix.len() && line[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// What the app would answer, status codes and all.
fn route(
    request: &Request,
    locked: &AtomicBool,
    pid: &AtomicU64,
    doors: &AtomicBool,
    token: &Mutex<String>,
    seen: &Mutex<Vec<String>>,
) -> String {
    if request.path == "/api/handshake" {
        return http(
            200,
            &format!(
                "{{\"app\":\"TheGoonFlow\",\"version\":\"stand-in\",\"companion\":1,\"locked\":{},\"pid\":{}}}",
                locked.load(Ordering::Relaxed),
                pid.load(Ordering::Relaxed)
            ),
        );
    }
    let Some(name) = request.path.strip_prefix("/api/mcp/") else {
        return http(404, "{\"error\":\"no such companion route\"}");
    };
    seen.lock().unwrap().push(name.to_string());
    if request.bearer.as_deref() != Some(token.lock().unwrap().as_str()) {
        return http(401, "{\"error\":\"invalid token\"}");
    }
    if locked.load(Ordering::Relaxed) {
        return http(423, "{\"error\":\"vault locked\"}");
    }
    if !doors.load(Ordering::Relaxed) {
        return http(404, "{\"error\":\"no such API endpoint\"}");
    }
    match name {
        // Two commands this stand-in implements, so the happy path covers a read and a read that
        // says nothing about the vault. The query comes back inside the answer, which is how the
        // test knows the arguments crossed the wire as the sidecar sent them.
        "search_items" => {
            let echoed: serde_json::Value =
                serde_json::from_str(&request.body).unwrap_or(serde_json::Value::Null);
            http(
                200,
                &format!(
                    "{{\"items\":[{{\"id\":1,\"title\":\"stand-in row\"}}],\"echo\":{echoed}}}"
                ),
            )
        }
        "app_status" => http(200, "{\"unlocked\":true,\"counts\":{\"items\":123}}"),
        other => http(404, &format!("{{\"error\":\"no door for {other}\"}}")),
    }
}

fn http(status: u16, body: &str) -> String {
    let reason = match status {
        200 => "OK",
        401 => "Unauthorized",
        404 => "Not Found",
        423 => "Locked",
        _ => "Status",
    };
    format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: \
         {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

// ---------- the sidecar process ----------

struct Sidecar {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: mpsc::Receiver<String>,
    stderr: Arc<Mutex<String>>,
    next_id: i64,
}

impl Sidecar {
    fn start(pointer: &Path) -> Sidecar {
        let mut child = Command::new(env!("CARGO_BIN_EXE_goonflow-mcp"))
            .arg("--pointer")
            .arg(pointer)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the sidecar exe starts");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = child.stdout.take().expect("stdout");
        let stderr_pipe = child.stderr.take().expect("stderr");

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut line = String::new();
            loop {
                line.clear();
                match reader.read_line(&mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if tx.send(line.clone()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let stderr = Arc::new(Mutex::new(String::new()));
        let drain = Arc::clone(&stderr);
        std::thread::spawn(move || {
            let mut reader = BufReader::new(stderr_pipe);
            let mut line = String::new();
            while let Ok(n) = reader.read_line(&mut line) {
                if n == 0 {
                    break;
                }
                drain.lock().unwrap().push_str(&line);
                line.clear();
            }
        });

        let mut sidecar = Sidecar {
            child,
            stdin: Some(stdin),
            lines: rx,
            stderr,
            next_id: 0,
        };
        let hello = sidecar.request(
            "initialize",
            serde_json::json!({"protocolVersion": "2025-06-18", "capabilities": {}}),
        );
        assert_eq!(
            hello["result"]["serverInfo"]["name"], "goonflow-mcp",
            "the handshake did not come back: {hello}"
        );
        // The notification that ends the handshake is owed no bytes; the id checks on every later
        // request are what show no stray line came out for it.
        sidecar.send(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
        sidecar
    }

    fn send(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("the sidecar's stdin is open");
        writeln!(stdin, "{line}").expect("writing MCP to the sidecar");
        stdin.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: serde_json::Value) -> serde_json::Value {
        self.next_id += 1;
        let wanted = self.next_id;
        self.send(
            &serde_json::json!({
                "jsonrpc": "2.0", "id": wanted, "method": method, "params": params,
            })
            .to_string(),
        );
        let answer = self.recv();
        let parsed: serde_json::Value = serde_json::from_str(answer.trim()).unwrap_or_else(|e| {
            panic!("stdout carries protocol bytes, and this is not JSON ({e}): {answer}")
        });
        assert_eq!(
            parsed["jsonrpc"], "2.0",
            "every stdout line is JSON-RPC: {answer}"
        );
        assert_eq!(
            parsed["id"], wanted,
            "an answer came back for a different request, which means a line was missed or added: \
             {answer}"
        );
        parsed
    }

    /// The next protocol line. Generous because a refusal may first have spent the sidecar's dial
    /// budget: Windows takes about two seconds to refuse a dead loopback port.
    fn recv(&self) -> String {
        self.lines
            .recv_timeout(Duration::from_secs(30))
            .expect("the sidecar answers a request")
    }

    fn call(&mut self, name: &str, args: serde_json::Value) -> (String, bool) {
        let answer = self.request(
            "tools/call",
            serde_json::json!({"name": name, "arguments": args}),
        );
        let content = answer["result"]["content"]
            .as_array()
            .unwrap_or_else(|| panic!("a tools/call answer carries content: {answer}"));
        (
            content[0]["text"]
                .as_str()
                .unwrap_or_else(|| panic!("the content is text: {answer}"))
                .to_string(),
            answer["result"]["isError"].as_bool().unwrap_or(false),
        )
    }

    fn tools(&mut self) -> Vec<String> {
        let listed = self.request("tools/list", serde_json::json!({}));
        listed["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("tools/list carries a tools array: {listed}"))
            .iter()
            .map(|tool| tool["name"].as_str().unwrap_or_default().to_string())
            .collect()
    }

    fn stderr_text(&self) -> String {
        self.stderr.lock().unwrap().clone()
    }

    /// The client hanging up: stdin ends, and that is the sidecar's own normal exit. Polled rather
    /// than blocked on, so a sidecar that ignored end-of-file fails this test instead of hanging it.
    fn hang_up(mut self) -> std::process::ExitStatus {
        drop(self.stdin.take());
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        loop {
            match self
                .child
                .try_wait()
                .expect("the OS can say whether the child exited")
            {
                Some(status) => return status,
                None if std::time::Instant::now() >= deadline => {
                    self.child.kill().expect("the sidecar can be stopped");
                    panic!("the sidecar is still running ten seconds after its stdin ended");
                }
                None => std::thread::sleep(Duration::from_millis(25)),
            }
        }
    }
}

impl Drop for Sidecar {
    fn drop(&mut self) {
        // A sidecar left with its stdin open would hang the test process, so the handle goes away
        // and the child is reaped either way.
        drop(self.stdin.take());
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ---------- the cases ----------

/// The happy path end to end: a live app, a real pointer file, the tool list, and a call whose
/// arguments and answer both cross the wire.
#[test]
fn a_live_app_answers_tools_list_and_a_call_over_the_real_stdio() {
    let scratch = Scratch::new("live");
    let stub = Stub::start("tok-live");
    let pointer = scratch.write_pointer(stub.port, "tok-live", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);

    let names = client.tools();
    assert!(
        names.len() > 90,
        "the list is the app's handler list: {}",
        names.len()
    );
    assert!(names.contains(&"search_items".to_string()));

    let (text, is_error) = client.call("search_items", serde_json::json!({"q": "tag:x"}));
    assert!(
        !is_error,
        "the app answered and the sidecar called it an error: {text}"
    );
    assert!(
        text.contains("stand-in row"),
        "the app's answer is in the text: {text}"
    );
    assert!(
        text.contains("tag:x"),
        "the arguments did not survive the wire: {text}"
    );

    let (status, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(!is_error && status.contains("unlocked"), "{status}");

    assert_eq!(
        stub.asked(),
        vec!["search_items".to_string(), "app_status".to_string()],
        "each command went to the door the plan rules, with the bearer the pointer names"
    );

    // The sidecar says where it looked, and says it somewhere other than stdout.
    let said = client.stderr_text();
    assert!(
        said.contains("pointer file"),
        "it never said where it looked: {said}"
    );
    let status = client.hang_up();
    stub.stop();
    assert!(
        status.success(),
        "ending stdin is a normal end, not a crash: {status}"
    );
}

/// A command the person switched off is not on offer, and the one call that asks for it by name is
/// answered by the app's refusal without the app being asked.
#[test]
fn a_switched_off_command_is_not_listed_and_is_refused_by_name_without_reaching_the_app() {
    let scratch = Scratch::new("deny");
    let stub = Stub::start("tok-deny");
    let pointer =
        scratch.write_pointer(stub.port, "tok-deny", &["search_items"], std::process::id());
    let mut client = Sidecar::start(&pointer);

    let names = client.tools();
    assert!(
        !names.contains(&"search_items".to_string()),
        "a switched-off command is still on offer"
    );
    assert!(
        names.contains(&"app_status".to_string()),
        "the rest of the list is there"
    );

    let (text, is_error) = client.call("search_items", serde_json::json!({"q": "x"}));
    assert!(
        is_error,
        "a refused command was not marked as an error: {text}"
    );
    assert_eq!(
        text, "the app refused this command: search_items is switched off in GoonFlow's Settings",
        "these are the words an agent's retry logic keys off"
    );
    assert!(
        stub.asked().is_empty(),
        "a switched-off command was still sent to the app: {:?}",
        stub.asked()
    );
    client.hang_up();
    stub.stop();
}

/// A command the handler list has and the companion API has no route for yet. This is the answer
/// every command gives today, and it has to say so rather than look like a failure.
#[test]
fn a_command_with_no_door_yet_says_so_and_is_not_retried() {
    let scratch = Scratch::new("nodoc");
    let stub = Stub::start("tok-nodoc");
    let pointer = scratch.write_pointer(stub.port, "tok-nodoc", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);

    let (text, is_error) = client.call("nuke_vault", serde_json::json!({}));
    assert!(is_error);
    assert_eq!(
        text,
        "the app has no door for nuke_vault yet: the running GoonFlow does not answer that command \
         over its companion API.",
        "the words that say the door is not built yet, not that something broke"
    );
    assert_eq!(
        stub.asked().len(),
        1,
        "a 404 was retried, which is how a sidecar turns into a load generator"
    );

    // And with the doors down entirely — the state the app is in before #131/#132 — the same answer.
    stub.doors.store(false, Ordering::Relaxed);
    let (text, _) = client.call("app_status", serde_json::json!({}));
    assert!(
        text.starts_with("the app has no door for app_status yet"),
        "{text}"
    );
    client.hang_up();
    stub.stop();
}

/// No pointer file at all. The list still answers — an empty list is the failure mode this card is
/// written against — and the call names the three things the sidecar genuinely cannot tell apart.
#[test]
fn with_no_pointer_file_the_list_still_answers_and_the_call_names_what_it_cannot_tell() {
    let scratch = Scratch::new("nopointer");
    let pointer = scratch.pointer_path();
    assert!(
        !pointer.exists(),
        "this case is about the file not being there"
    );
    let mut client = Sidecar::start(&pointer);

    assert!(
        client.tools().len() > 90,
        "the list went empty with no app to ask"
    );
    let (text, is_error) = client.call("search_items", serde_json::json!({"q": "x"}));
    assert!(is_error);
    assert!(text.contains("no GoonFlow pointer file"), "{text}");
    for cause in ["not running", "MCP setting is off", "vault is locked"] {
        assert!(text.contains(cause), "{text} leaves out {cause}");
    }
    client.hang_up();
}

/// A pointer file whose port holds nothing: the app died without clearing it. Named, once, and said
/// again just as plainly on the next call rather than retried into a loop.
#[test]
fn a_pointer_naming_a_dead_port_is_stale_and_says_the_port_and_the_pid() {
    let scratch = Scratch::new("stale");
    // A port the OS handed out and took back — exactly what a pointer left by a crashed run names.
    let dead = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let pointer = scratch.write_pointer(dead, "tok-dead", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);

    let (text, is_error) = client.call("search_items", serde_json::json!({"q": "x"}));
    assert!(is_error);
    assert!(
        text.starts_with("stale GoonFlow pointer at"),
        "not the stale verdict: {text}"
    );
    assert!(
        text.contains(&format!("127.0.0.1:{dead}")),
        "the port is not named: {text}"
    );
    assert!(
        text.contains(&format!("pid {}", std::process::id())),
        "the pid is not named: {text}"
    );
    assert!(
        text.contains("nothing is listening") || text.contains("nothing answered"),
        "the sentence has to say what the dial actually saw: {text}"
    );

    let (again, is_error) = client.call("search_items", serde_json::json!({"q": "x"}));
    assert!(
        is_error && again.starts_with("stale GoonFlow pointer at"),
        "{again}"
    );
    client.hang_up();
}

/// The restart case, both halves: the call in front of the new pointer is refused by name, and the
/// call after it recovers on its own — which is what the sentence promises.
#[test]
fn when_the_app_restarts_this_calls_are_named_and_the_next_call_recovers() {
    let scratch = Scratch::new("restart");
    let old = Stub::start("tok-old");
    let pointer = scratch.write_pointer(old.port, "tok-old", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);

    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(!is_error, "the first run did not answer: {text}");

    // A new run: new port, new token, new pid, pointer rewritten.
    let fresh = Stub::start("tok-new");
    let mine = std::process::id();
    scratch.write_pointer(fresh.port, "tok-new", &[], mine + 1);

    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(is_error, "a token from a dead run was used anyway: {text}");
    assert!(
        text.starts_with("GoonFlow restarted:"),
        "not the restart verdict: {text}"
    );
    assert!(
        text.contains("The next call uses the new pointer"),
        "the sentence does not promise the recovery this test is about: {text}"
    );

    // The pointer the refusal named is now the pointer the next call resolves against.
    scratch.write_pointer(fresh.port, "tok-new", &[], mine);
    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(
        !is_error,
        "the sidecar never came back on its own after a restart: {text}"
    );
    client.hang_up();
    old.stop();
    fresh.stop();
}

/// The pointer file and the process answering its port disagree about who they are: a pointer from
/// a dead run, or a port somebody else has taken. The call is refused and the app is never asked.
#[test]
fn a_pointer_that_does_not_belong_to_the_answering_app_is_refused() {
    let scratch = Scratch::new("mismatch");
    let stub = Stub::start("tok-any");
    let pointer = scratch.write_pointer(stub.port, "tok-any", &[], std::process::id() + 4242);
    let mut client = Sidecar::start(&pointer);

    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(is_error);
    assert!(
        text.contains("answers as pid")
            && text.contains("does not belong to the app that is running"),
        "not the mismatch verdict: {text}"
    );
    assert!(
        stub.asked().is_empty(),
        "a borrowed pointer was used to call a command anyway: {:?}",
        stub.asked()
    );
    client.hang_up();
    stub.stop();
}

/// The lock lands while the sidecar is open: the pointer file goes with the session, and the port
/// the app is still holding says `locked`. This is the plan's sentence, verbatim, because an agent
/// retries on it — and it is not the companion API's `423`, which reads as an empty answer.
#[test]
fn a_lock_while_the_sidecar_is_open_is_answered_in_words() {
    let scratch = Scratch::new("lock");
    let stub = Stub::start("tok-lock");
    let pointer = scratch.write_pointer(stub.port, "tok-lock", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);
    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(!is_error, "the unlocked app did not answer: {text}");

    // What the app does on lock: the vault session ends, so the pointer file is removed. The port
    // stays up and answers `locked: true`.
    stub.locked.store(true, Ordering::Relaxed);
    scratch.remove_pointer();

    let (text, is_error) = client.call("search_items", serde_json::json!({"q": "x"}));
    assert!(is_error, "a locked vault answered with a result: {text}");
    assert_eq!(text, "vault locked — unlock the app");
    client.hang_up();
    stub.stop();
}

/// The other way a lock arrives: the pointer file is still there (the lock has not torn the session
/// down yet), so the sidecar's call lands on a companion API that answers `423`. That status has to
/// become the same sentence, not an HTTP code the client cannot read.
#[test]
fn a_423_from_the_app_becomes_the_same_locked_sentence_not_an_http_code() {
    let scratch = Scratch::new("lock-423");
    let stub = Stub::start("tok-423");
    let pointer = scratch.write_pointer(stub.port, "tok-423", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);
    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(!is_error, "the unlocked app did not answer: {text}");

    // Locked, pointer file still in place: this is the race between the lock starting and a call
    // that was already on its way.
    stub.locked.store(true, Ordering::Relaxed);

    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(is_error, "a 423 was answered as a result: {text}");
    assert_eq!(text, "vault locked — unlock the app");
    assert!(
        !text.contains("423"),
        "an HTTP status is not something an agent can act on: {text}"
    );
    client.hang_up();
    stub.stop();
}

/// Three broken pointer files, three different sentences, none of them "no tools".
#[test]
fn a_wrong_token_a_torn_file_and_a_wrong_version_are_three_separate_answers() {
    let scratch = Scratch::new("broken");
    let stub = Stub::start("tok-real");
    let pointer = scratch.write_pointer(stub.port, "tok-wrong", &[], std::process::id());
    let mut client = Sidecar::start(&pointer);

    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(is_error);
    assert!(
        text.contains("refused the token in its pointer file"),
        "not the unauthorized verdict: {text}"
    );

    // Half-written, or edited by hand.
    std::fs::write(&pointer, "{ \"port\": 4512").unwrap();
    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(is_error);
    assert!(
        text.contains("is not a readable pointer") && text.contains("unlocking again clears it"),
        "not the malformed verdict: {text}"
    );

    // A file from a pointer version this sidecar does not speak names both sides.
    std::fs::write(
        &pointer,
        "{\"version\":7,\"port\":45123,\"token\":\"t\",\"allow\":\"all\",\"deny\":[],\"pid\":9}",
    )
    .unwrap();
    let (text, is_error) = client.call("app_status", serde_json::json!({}));
    assert!(is_error);
    assert!(
        text.contains("version 7") && text.contains("version 1"),
        "not the version verdict: {text}"
    );
    client.hang_up();
    stub.stop();
}

/// The property a stdio client cannot work around: stdout is protocol bytes and nothing else, even
/// when every single call is refused. Whatever the sidecar says about itself is on stderr.
#[test]
fn stdout_stays_protocol_bytes_when_every_call_is_refused_and_stderr_carries_the_rest() {
    let scratch = Scratch::new("pure");
    let pointer = scratch.pointer_path();
    let mut client = Sidecar::start(&pointer);

    for name in ["search_items", "nuke_vault", "make_me_a_sandwich"] {
        let (text, is_error) = client.call(name, serde_json::json!({"q": "x"}));
        assert!(is_error, "{name} answered as a result with nothing running");
        assert!(
            !text.trim().is_empty(),
            "{name} was answered with an empty refusal"
        );
    }
    // A notification is owed no line, which is what makes the ids below line up.
    client
        .send(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":99}}"#);
    let ping = client.request("ping", serde_json::json!({}));
    assert_eq!(ping["result"], serde_json::json!({}));

    let said = client.stderr_text();
    assert!(
        said.contains("make_me_a_sandwich"),
        "stderr never named it: {said}"
    );
    assert!(
        !said.contains("\"jsonrpc\""),
        "a protocol line leaked out of stderr's way: {said}"
    );
    client.hang_up();
}

/// The exe's own two diagnostic switches, which exist so a person can answer "where does it look?"
/// without a running app. Both go to stderr, because stdout is the protocol even for a diagnostic.
#[test]
fn the_exe_names_where_it_looks_and_says_what_it_found_there() {
    let scratch = Scratch::new("where");
    let exe = env!("CARGO_BIN_EXE_goonflow-mcp");

    let missing = Command::new(exe)
        .arg("--where")
        .arg("--pointer")
        .arg(scratch.pointer_path())
        .output()
        .expect("the sidecar exe runs");
    assert!(
        !missing.status.success(),
        "there is no pointer file to find"
    );
    let said = String::from_utf8_lossy(&missing.stderr).to_string();
    assert!(said.contains("no GoonFlow pointer file"), "{said}");
    assert!(
        String::from_utf8_lossy(&missing.stdout).is_empty(),
        "--where wrote to stdout: {said}"
    );

    let stub = Stub::start("tok-where");
    scratch.write_pointer(stub.port, "tok-where", &["nuke_vault"], std::process::id());
    let found = Command::new(exe)
        .arg("--where")
        .arg("--pointer")
        .arg(scratch.pointer_path())
        .output()
        .expect("the sidecar exe runs");
    assert!(found.status.success(), "the pointer file is there to find");
    let said = String::from_utf8_lossy(&found.stderr).to_string();
    assert!(said.contains(&format!("port {}", stub.port)), "{said}");
    assert!(
        said.contains("commands allowed")
            && said.contains(&format!("of {}", goonflow_mcp::commands::all().len())),
        "the allowed count is not against the app's own list: {said}"
    );
    stub.stop();

    let help = Command::new(exe)
        .arg("--help")
        .output()
        .expect("the sidecar exe runs");
    let said = String::from_utf8_lossy(&help.stdout).to_string();
    assert!(said.is_empty(), "the usage text belongs on stderr: {said}");
    assert!(
        String::from_utf8_lossy(&help.stderr)
            .to_string()
            .contains("--pointer"),
        "the usage text does not say how to point it at the app"
    );
}
