//! The wire (#134): one JSON-RPC message per line in on stdin, one per line out on stdout.
//!
//! stdout carries protocol bytes and nothing else. A log line in stdout is a parse error in
//! someone else's client, so every word this sidecar says about itself goes to stderr, and the
//! serve loop below is the only thing allowed to write to stdout.
//!
//! There is no MCP SDK here on purpose. The server half of MCP is five methods: `initialize`,
//! `notifications/initialized`, `ping`, `tools/list`, `tools/call`. Hand-rolling them keeps this
//! binary the small thing a client can spawn, and keeps the bytes it answers visible in one file.

use crate::commands::{self, Command};
use crate::session::Session;
use serde_json::{json, Value};
use std::io;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

/// The newest protocol this sidecar speaks, and the list a client's request is checked against.
pub const PROTOCOL_LATEST: &str = "2025-06-18";
pub const PROTOCOLS: &[&str] = &["2025-06-18", "2025-03-26", "2024-11-05"];

const PARSE_ERROR: i64 = -32700;
const INVALID_REQUEST: i64 = -32600;
const METHOD_NOT_FOUND: i64 = -32601;
const INVALID_PARAMS: i64 = -32602;

pub struct Server {
    session: Session,
}

impl Server {
    pub fn new(session: Session) -> Server {
        Server { session }
    }

    pub fn session(&self) -> &Session {
        &self.session
    }

    /// One line in, and the answer if one is owed. A notification is owed nothing: that is what
    /// makes it a notification, and an answer to it would be bytes the client is not reading for.
    pub async fn answer(&mut self, line: &str) -> Option<Value> {
        let Ok(request) = serde_json::from_str::<Value>(line) else {
            return Some(rpc_error(Value::Null, PARSE_ERROR, "the line is not JSON"));
        };
        let id = request.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = request.get("method").and_then(Value::as_str) else {
            return Some(rpc_error(
                id,
                INVALID_REQUEST,
                "no `method` on this request",
            ));
        };
        if request.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
            return Some(rpc_error(
                id,
                INVALID_REQUEST,
                "jsonrpc must be exactly \"2.0\"",
            ));
        }
        // Anything the client does not expect an answer for: `notifications/initialized` is the
        // one that matters, because it is the message that ends the handshake.
        if method.starts_with("notifications/") {
            return None;
        }
        let answer = match method {
            "initialize" => Ok(initialize(&request)),
            "ping" => Ok(json!({})),
            "tools/list" => Ok(self.tools_list()),
            "tools/call" => match tool_params(&request) {
                Ok((name, arguments)) => {
                    let outcome = self.session.call(name, &arguments).await;
                    Ok(tool_answer(name, outcome))
                }
                Err(message) => Err(rpc_error(id.clone(), INVALID_PARAMS, message)),
            },
            other => Err(rpc_error(
                id.clone(),
                METHOD_NOT_FOUND,
                format!("the GoonFlow sidecar has no method `{other}`"),
            )),
        };
        match answer {
            Ok(result) => Some(rpc_result(id, result)),
            Err(error) => Some(error),
        }
    }

    /// The loop: read a line, answer it, flush. Nothing else is written to `output`.
    pub async fn serve<R, W>(&mut self, input: R, output: &mut W) -> io::Result<()>
    where
        R: AsyncRead + Unpin,
        W: AsyncWrite + Unpin,
    {
        let mut reader = BufReader::new(input);
        let mut line = String::new();
        loop {
            line.clear();
            if reader.read_line(&mut line).await? == 0 {
                return Ok(());
            }
            if line.trim().is_empty() {
                continue;
            }
            if let Some(answer) = self.answer(&line).await {
                let mut bytes = serde_json::to_vec(&answer)
                    .unwrap_or_else(|_| br#"{"jsonrpc":"2.0"}"#.to_vec());
                bytes.push(b'\n');
                output.write_all(&bytes).await?;
                output.flush().await?;
            }
        }
    }

    /// `tools/list` — every command the app's own handler list has, minus what the running app
    /// has switched off, each one said as a read or a write.
    fn tools_list(&self) -> Value {
        let tools: Vec<Value> = self
            .session
            .tools()
            .iter()
            .map(|command| entry(command))
            .collect();
        json!({ "tools": tools })
    }
}

fn initialize(request: &Value) -> Value {
    let asked = request
        .pointer("/params/protocolVersion")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // A client asking for a version it names gets that version back when this sidecar speaks it,
    // and the newest version it does speak otherwise — which is what the spec asks for, and what
    // lets an old client still get a working list.
    let version = if PROTOCOLS.contains(&asked) {
        asked
    } else {
        PROTOCOL_LATEST
    };
    json!({
        "protocolVersion": version,
        "capabilities": { "tools": { "listChanged": false } },
        "serverInfo": {
            "name": "goonflow-mcp",
            "version": env!("CARGO_PKG_VERSION"),
        },
        "instructions": "GoonFlow drives an encrypted vault in the running GoonFlow app, over that \
             app's loopback companion API. A read command answers a question about the vault; a \
             write command changes it. Every tool is a GoonFlow command, and a call that cannot run \
             is refused in words that say why — never with an empty answer.",
    })
}

fn tool_params(request: &Value) -> Result<(&str, Value), String> {
    let params = request.get("params");
    let name = params
        .and_then(|p| p.get("name"))
        .and_then(Value::as_str)
        .filter(|n| !n.trim().is_empty())
        .ok_or("tools/call needs a `name` to call")?;
    let arguments = match params.and_then(|p| p.get("arguments")) {
        None | Some(Value::Null) => json!({}),
        Some(Value::Object(_)) => params
            .and_then(|p| p.get("arguments"))
            .cloned()
            .unwrap_or_else(|| json!({})),
        Some(other) => {
            return Err(format!(
                "tools/call arguments must be an object of command arguments, not {}",
                kind_of(other)
            ))
        }
    };
    Ok((name, arguments))
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a bool",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn tool_answer(name: &str, outcome: Result<Value, crate::refuse::Fault>) -> Value {
    match outcome {
        Ok(answer) => json!({
            "content": [{ "type": "text", "text": answer.to_string() }],
            "isError": false,
        }),
        Err(fault) => {
            // A refusal is a tool result with `isError`, not a JSON-RPC error: the client asked a
            // question, the app answered it, and the answer happens to be "no".
            eprintln!("goonflow-mcp: {name}: {}", fault.sentence());
            json!({
                "content": [{ "type": "text", "text": fault.sentence() }],
                "isError": true,
            })
        }
    }
}

/// One entry of `tools/list`.
///
/// The arguments are deliberately open: what each command takes belongs to the command, and
/// card #131/#132 give the companion API the doors that make those arguments answerable. A schema
/// invented here would be a second, wrong copy of the app's own signatures.
fn entry(command: &Command) -> Value {
    let read = command.kind == commands::Kind::Read;
    json!({
        "name": command.name,
        "title": command.name,
        "description": format!(
            "GoonFlow command {} ({}). Runs in the running GoonFlow app over its loopback \
             companion API; a call that cannot run says why.",
            command.name,
            command.kind.label()
        ),
        "inputSchema": {
            "type": "object",
            "properties": {},
            "additionalProperties": true,
        },
        "annotations": {
            "readOnlyHint": read,
            "openWorldHint": false,
        },
    })
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pointer::POINTER_FILE_NAME;
    use std::path::PathBuf;

    struct Folder(PathBuf);

    impl Folder {
        fn new(tag: &str) -> Folder {
            static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("goon-mcp-server-{tag}-{}-{n}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Folder(dir)
        }

        fn write(&self, body: &str) -> PathBuf {
            let path = self.0.join(POINTER_FILE_NAME);
            std::fs::write(&path, body).unwrap();
            path
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            if std::env::var("GOON_KEEP_SCRATCH").is_ok_and(|v| v == "1") {
                return;
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn nowhere() -> Session {
        Session::new(
            std::env::temp_dir()
                .join(format!(
                    "goon-mcp-none-{}-{}",
                    std::process::id(),
                    std::process::id()
                ))
                .join(POINTER_FILE_NAME),
        )
    }

    async fn ask(server: &mut Server, line: &str) -> Value {
        server
            .answer(line)
            .await
            .expect("a request is always answered")
    }

    #[tokio::test]
    async fn initialize_answers_with_the_newest_version_the_client_can_use() {
        let mut server = Server::new(nowhere());
        let asked = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{}}}"#
        )
        .await;
        assert_eq!(asked["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(asked["result"]["serverInfo"]["name"], "goonflow-mcp");
        assert!(asked["result"]["capabilities"]["tools"].is_object());
        assert!(asked["result"]["instructions"]
            .as_str()
            .unwrap()
            .contains("never with an empty answer"));

        // A version from the future is answered with the newest one this sidecar speaks, not with
        // the client's own claim.
        let future = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":2,"method":"initialize","params":{"protocolVersion":"2099-01-01"}}"#,
        )
        .await;
        assert_eq!(future["result"]["protocolVersion"], PROTOCOL_LATEST);
    }

    #[tokio::test]
    async fn the_initialized_notification_and_ping_do_the_opposite_things() {
        let mut server = Server::new(nowhere());
        assert_eq!(
            server
                .answer(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
                .await,
            None,
            "a notification is owed no bytes at all"
        );
        let ping = ask(&mut server, r#"{"jsonrpc":"2.0","id":7,"method":"ping"}"#).await;
        assert_eq!(ping["result"], json!({}));
        assert_eq!(ping["id"], 7);
    }

    #[tokio::test]
    async fn a_line_that_is_not_a_request_is_said_as_one_of_the_three_json_rpc_refusals() {
        let mut server = Server::new(nowhere());
        let torn = ask(&mut server, "{\"jsonrpc\":").await;
        assert_eq!(torn["error"]["code"], PARSE_ERROR);

        let headless = ask(&mut server, r#"{"jsonrpc":"2.0","id":3}"#).await;
        assert_eq!(headless["error"]["code"], INVALID_REQUEST);
        assert_eq!(
            headless["id"], 3,
            "the id comes back so the client can match it"
        );

        let old_wire = ask(&mut server, r#"{"jsonrpc":"1.0","id":4,"method":"ping"}"#).await;
        assert_eq!(old_wire["error"]["code"], INVALID_REQUEST);

        let unknown = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":5,"method":"resources/read"}"#,
        )
        .await;
        assert_eq!(unknown["error"]["code"], METHOD_NOT_FOUND);
        assert!(unknown["error"]["message"]
            .as_str()
            .unwrap()
            .contains("resources/read"));
    }

    #[tokio::test]
    async fn tools_list_carries_every_command_the_app_has_marked_read_or_write() {
        let mut server = Server::new(nowhere());
        let listed = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":8,"method":"tools/list","params":{}}"#,
        )
        .await;
        let tools = listed["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), commands::all().len());
        let by_name: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(by_name.contains(&"search_items"));
        assert!(by_name.contains(&"nuke_vault"));
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            let command = commands::find(name).unwrap();
            let read = command.kind == commands::Kind::Read;
            assert_eq!(tool["annotations"]["readOnlyHint"], read, "{name}");
            assert!(
                tool["description"]
                    .as_str()
                    .unwrap()
                    .contains(command.kind.label()),
                "{name} does not say whether it reads or writes: {tool}"
            );
            assert_eq!(tool["inputSchema"]["type"], "object");
        }
        // Both halves are represented, or the split would be decoration.
        assert!(tools
            .iter()
            .any(|t| t["annotations"]["readOnlyHint"] == json!(true)));
        assert!(tools
            .iter()
            .any(|t| t["annotations"]["readOnlyHint"] == json!(false)));
    }

    #[tokio::test]
    async fn a_command_the_app_switched_off_is_not_listed_at_all() {
        let folder = Folder::new("deny");
        let path = folder.write(
            r#"{"version":1,"port":45123,"token":"t","allow":"all","deny":["nuke_vault","delete_items"],"pid":9}"#,
        );
        let mut server = Server::new(Session::new(path));
        let listed = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":9,"method":"tools/list","params":{}}"#,
        )
        .await;
        let tools = listed["result"]["tools"].as_array().unwrap();
        let names: Vec<&str> = tools.iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert!(
            !names.contains(&"nuke_vault") && !names.contains(&"delete_items"),
            "a switched-off command must not be offered: {names:?}"
        );
        assert_eq!(names.len(), commands::all().len() - 2);
        assert!(names.contains(&"search_items"));
    }

    #[tokio::test]
    async fn calling_a_command_that_is_not_the_apps_is_named_as_that_and_not_as_a_missing_tool() {
        let mut server = Server::new(nowhere());
        let answer = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":10,"method":"tools/call","params":{"name":"make_me_a_sandwich"}}"#,
        )
        .await;
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert_eq!(answer["result"]["isError"], true);
        assert!(
            text.contains("no such GoonFlow command") && text.contains("make_me_a_sandwich"),
            "{text}"
        );
        assert!(
            !text.contains("no such tool"),
            "an agent retrying on \"no such tool\" would retry forever: {text}"
        );
    }

    #[tokio::test]
    async fn a_call_with_no_arguments_object_is_refused_as_bad_params_not_run_as_empty() {
        let mut server = Server::new(nowhere());
        let answer = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":11,"method":"tools/call","params":{"name":"search_items","arguments":"rule34"}}"#,
        )
        .await;
        assert_eq!(answer["error"]["code"], INVALID_PARAMS);
        assert!(answer["error"]["message"]
            .as_str()
            .unwrap()
            .contains("must be an object"));

        let nameless = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":12,"method":"tools/call","params":{}}"#,
        )
        .await;
        assert_eq!(nameless["error"]["code"], INVALID_PARAMS);
    }

    #[tokio::test]
    async fn a_call_when_the_app_is_not_there_is_a_refusal_with_its_three_possible_causes() {
        let mut server = Server::new(nowhere());
        let answer = ask(
            &mut server,
            r#"{"jsonrpc":"2.0","id":13,"method":"tools/call","params":{"name":"search_items","arguments":{"q":"tag:x"}}}"#,
        )
        .await;
        assert_eq!(answer["result"]["isError"], true);
        let text = answer["result"]["content"][0]["text"].as_str().unwrap();
        assert!(text.contains("no GoonFlow pointer file"), "{text}");
        // The sidecar is honest about what it cannot know: three causes, none picked.
        for cause in ["not running", "MCP setting is off", "vault is locked"] {
            assert!(text.contains(cause), "{text} leaves out {cause}");
        }
    }

    /// The loop, with the app's requests in front of it and a pipe behind it. Every line that
    /// comes back is one answer to one request, the notification is owed no line at all, and no
    /// other byte ever reaches stdout — which is the one property a stdio client cannot work
    /// around if it is broken.
    #[tokio::test]
    async fn three_requests_come_back_as_three_lines_and_the_notification_as_none() {
        let requests = std::io::Cursor::new(
            concat!(
                "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n",
                "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n",
                "\n",
                "{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"ping\"}\n",
                "{\"jsonrpc\":\"2.0\",\"id\":3,\"method\":\"tools/list\",\"params\":{}}\n",
            )
            .as_bytes()
            .to_vec(),
        );
        let (mut read_back, mut write_into) = tokio::io::duplex(1 << 20);
        let mut server = Server::new(nowhere());
        server
            .serve(requests, &mut write_into)
            .await
            .expect("the loop ends at end-of-requests");
        drop(write_into);

        let mut out = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut read_back, &mut out)
            .await
            .unwrap();
        let answered = String::from_utf8(out).expect("protocol bytes are UTF-8");
        let lines: Vec<&str> = answered.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "one line per request; a blank line and a notification are owed nothing: {lines:?}"
        );
        let ids: Vec<i64> = lines
            .iter()
            .map(|line| {
                let parsed: Value =
                    serde_json::from_str(line).expect("every stdout line is protocol bytes");
                assert_eq!(parsed["jsonrpc"], "2.0");
                parsed["id"].as_i64().expect("an id")
            })
            .collect();
        assert_eq!(ids, vec![1, 2, 3]);
    }
}
