//! The session half (#134): pointer file → live listener → one named answer.
//!
//! This is where "the app is not there" is decided, and it is decided in more than one way, so it
//! cannot be one string:
//!
//! | what the sidecar can see | what it says |
//! | --- | --- |
//! | no pointer file, and never had one | not running / setting off / vault locked, and which of the three it is stays unsaid |
//! | no pointer file, but this sidecar holds a token and the old port answers `locked` | vault locked — unlock the app |
//! | no pointer file, but the old port answers and is not locked | the MCP setting is off |
//! | no pointer file, and nothing answers the old port | the app closed |
//! | pointer file, nothing listening on its port | stale pointer |
//! | pointer file changed since this session resolved it | the app restarted; the next call recovers |
//! | pointer file and listener disagree about pid | the pointer does not belong to the app that is running |
//!
//! The `pid` cross-check is what makes a restart visible without trusting the file alone: the app
//! reports its own pid on `/api/handshake`, so a pointer naming a process that is not the one
//! listening is named rather than used.

use crate::client::{self, NetFault};
use crate::commands::{self, Command};
use crate::pointer::{self, Pointer, ReadOutcome};
use crate::refuse::Fault;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Nothing is bound to the port the pointer names, so the dial is refused. It is refused in a
/// millisecond; waiting longer only slows the answer down.
const CONNECT: Duration = Duration::from_millis(750);
/// The handshake is one small GET to this machine. Three seconds covers a machine under load and
/// is short enough that a wedged app does not hang the client.
const PROBE: Duration = Duration::from_secs(3);
/// A command is the app's own work: an import or a clip outlives any network timeout, so the call
/// gets minutes and the app's own cancellation is what stops it.
const CALL: Duration = Duration::from_secs(120);

/// The run this sidecar is talking to: the pointer's port, pid and token, once checked against the
/// listener that answered.
#[derive(Debug, Clone)]
struct Live {
    port: u16,
    pid: u32,
    token: String,
    pointer: Pointer,
}

pub struct Session {
    path: PathBuf,
    live: Option<Live>,
    /// True once a handshake has answered. It is what makes an absent pointer file mean "the app
    /// closed under me" instead of "the app was never here".
    had_session: bool,
}

impl Session {
    pub fn new(path: PathBuf) -> Session {
        Session {
            path,
            live: None,
            had_session: false,
        }
    }

    pub fn pointer_path(&self) -> &Path {
        &self.path
    }

    /// The commands to list. Reading the pointer file is the only app state `tools/list` needs;
    /// no pointer file is no opinion about the allow-list, so the default — everything enabled —
    /// is what gets listed, and every call then says why it could not run.
    pub fn tools(&self) -> Vec<&'static Command> {
        let pointer = match pointer::read(&self.path) {
            ReadOutcome::Found(pointer) => Some(pointer),
            _ => None,
        };
        commands::listed(pointer.as_ref())
    }

    /// One command, answered or refused by name. Never an empty result.
    pub async fn call(&mut self, name: &str, args: &Value) -> Result<Value, Fault> {
        if commands::find(name).is_none() {
            return Err(Fault::no_command(name));
        }
        let live = self.resolve().await?;
        if !live.pointer.permits(name) {
            return Err(Fault::refused(name));
        }
        let body = serde_json::to_string(args).unwrap_or_else(|_| "{}".to_string());
        let path = format!("/api/mcp/{name}");
        let answer = client::request(
            "POST",
            live.port,
            &path,
            Some(&live.token),
            Some(&body),
            CONNECT,
            CALL,
        )
        .await;
        match answer {
            Ok(reply) => match reply.status {
                200..=299 => reply.json().ok_or_else(|| {
                    Fault::unexpected(
                        name,
                        &format!("the body is not JSON: {}", short(&reply.text())),
                    )
                }),
                401 | 403 => {
                    self.live = None;
                    Err(Fault::unauthorized(name))
                }
                423 => {
                    // Locked between the pointer being written and the call landing on it.
                    self.live = None;
                    Err(Fault::locked())
                }
                404 => Err(Fault::no_door(name)),
                other => Err(Fault::app_error(name, other, &short(&reply.text()))),
            },
            Err(why) if why.no_listener() => {
                // Nothing is holding the port this session resolved against: the app went away
                // under us. Same named verdict as a stale pointer file, one attempt, no retry.
                let shown = self.path.display().to_string();
                self.live = None;
                Err(stale_pointer(&shown, &why, live.port, live.pid))
            }
            Err(NetFault::TimedOut) => Err(Fault::unreachable(
                live.port,
                "the call had no answer within two minutes",
            )),
            Err(why) => {
                self.live = None;
                Err(Fault::disconnected(name, &why.to_string()))
            }
        }
    }

    /// The run to talk to right now: the pointer file, checked against the listener on its port.
    ///
    /// A session that already resolved and whose pointer file has not moved is used as it is —
    /// one handshake per run, not one per call.
    async fn resolve(&mut self) -> Result<Live, Fault> {
        let shown = self.path.display().to_string();
        let found = match pointer::read(&self.path) {
            ReadOutcome::Found(found) => found,
            ReadOutcome::Missing => {
                if let Some(live) = self.live.take() {
                    return Err(self.answered_elsewhere(live.port).await);
                }
                if self.had_session {
                    return Err(Fault::closed());
                }
                return Err(Fault::no_pointer(&shown));
            }
            ReadOutcome::Broken(fault) => {
                self.live = None;
                return Err(fault);
            }
        };

        if let Some(live) = &self.live {
            if live.port == found.port && live.pid == found.pid {
                return Ok(live.clone());
            }
            // The app wrote a new pointer while this session was open: a different run, on a new
            // port, with a new token. The call in front of us belongs to the old run and is
            // refused by name; the pointer already read is what the next call resolves against.
            let fault = Fault::restarted(live.port, live.pid, found.port, found.pid);
            self.live = None;
            return Err(fault);
        }

        let handshake = match self.handshake(found.port).await {
            Ok(body) => body,
            Err(why) if why.no_listener() => {
                self.live = None;
                return Err(stale_pointer(&shown, &why, found.port, found.pid));
            }
            Err(why) => {
                self.live = None;
                return Err(Fault::unreachable(found.port, &why.to_string()));
            }
        };
        // The pid the app reports for itself is what makes a stale or borrowed pointer visible.
        // An app that reports no pid cannot be checked, and this sidecar does not guess.
        let Some(live_pid) = handshake.get("pid").and_then(Value::as_u64) else {
            self.live = None;
            return Err(Fault::unexpected(
                "the app's handshake",
                "it names no pid, so the pointer file cannot be checked against the process that \
                 answered",
            ));
        };
        let live_pid = live_pid as u32;
        if live_pid != found.pid {
            self.live = None;
            return Err(Fault::mismatch(&shown, found.port, found.pid, live_pid));
        }
        if handshake
            .get("locked")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            self.live = None;
            return Err(Fault::locked());
        }

        let live = Live {
            port: found.port,
            pid: found.pid,
            token: found.token.clone(),
            pointer: found,
        };
        self.live = Some(live.clone());
        self.had_session = true;
        Ok(live)
    }

    /// The pointer file is gone and this sidecar was talking to that port a moment ago. The port
    /// answers the difference between the app locking, the setting going off, and the app closing:
    /// the companion door stays up across a lock, so a lock is still answerable, and nothing
    /// answering is the one thing that means the process went away.
    async fn answered_elsewhere(&mut self, port: u16) -> Fault {
        let verdict = match self.handshake(port).await {
            Ok(body) if body.get("locked").and_then(Value::as_bool) == Some(true) => {
                Fault::locked()
            }
            Ok(_) => Fault::switched_off(port),
            Err(_) => Fault::closed(),
        };
        self.live = None;
        verdict
    }

    async fn handshake(&self, port: u16) -> Result<Value, NetFault> {
        let reply =
            client::request("GET", port, "/api/handshake", None, None, CONNECT, PROBE).await?;
        if reply.status != 200 {
            return Err(NetFault::Protocol(format!("HTTP {}", reply.status)));
        }
        reply
            .json()
            .ok_or_else(|| NetFault::Protocol("the handshake body is not JSON".to_string()))
    }

    /// What `--where` answers: is there a pointer file here, and is it a pointer. No network.
    pub fn probe(path: &Path) -> Result<Pointer, Fault> {
        match pointer::read(path) {
            ReadOutcome::Found(pointer) => Ok(pointer),
            ReadOutcome::Missing => Err(Fault::no_pointer(&path.display().to_string())),
            ReadOutcome::Broken(fault) => Err(fault),
        }
    }
}

/// The pointer file names a port and a pid and nothing is holding that port. Whether the port
/// refused the dial or never answered it, the verdict is the same; the sentence says which of the
/// two this sidecar actually saw, because on Windows a dead loopback port is slow to refuse and the
/// dial budget usually runs out first (measured: 2.02 s to refuse).
fn stale_pointer(shown: &str, why: &NetFault, port: u16, pid: u32) -> Fault {
    match why {
        NetFault::DialTimeout(budget) => Fault::stale_unanswered(shown, port, pid, *budget),
        _ => Fault::stale(shown, port, pid),
    }
}

/// A body the app answered with something other than JSON still has to be quoted back, and a
/// whole HTML page is not what a person reading a refusal wants.
fn short(body: &str) -> String {
    let taken: String = body.trim().chars().take(300).collect();
    if taken.is_empty() {
        "(empty body)".to_string()
    } else {
        taken
    }
}
