//! The named failure modes (#134).
//!
//! Every way this sidecar can fail to answer is said in words the person reading the client can
//! act on. The plan's rule for MCP is the opposite of the companion API's `423`: nothing is ever
//! answered with an empty result, because an agent cannot tell "the vault has nothing" from "I
//! could not ask". `tools/list` is the one exception, and it is listed where it happens.
//!
//! Each sentence is built once, here, and the tests in `tests/stdio.rs` assert them verbatim:
//! an agent's retry logic keys off these words.

use std::time::Duration;

/// What kind of failure this is. The words in `detail` are what the client reads; the kind is
/// what a test asserts, so a sentence can be reworded without a test silently matching prose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// No pointer file, and this sidecar never had a session to lose.
    NoPointer,
    /// The pointer file exists but cannot be opened.
    Unreadable,
    /// The pointer file exists but is not a pointer (torn write, hand-edited, empty).
    Malformed,
    /// A pointer file from another protocol version.
    WrongVersion,
    /// A pointer file whose port answers nothing: the app died without clearing it.
    Stale,
    /// The pointer file changed under us — a second run of the app took a new port.
    Restarted,
    /// The pointer file and the process listening on its port disagree about who they are.
    Mismatch,
    /// This sidecar had a live session and the app is gone.
    Closed,
    /// The app is answering on the port it had, and holds no pointer file: the setting is off.
    SwitchedOff,
    /// The app is running, the vault is not open.
    Locked,
    /// The running app has this command switched off.
    Refused,
    /// The app does not answer this command over its companion API.
    NoDoor,
    /// Not a GoonFlow command at all.
    NoCommand,
    /// The pointer's token is not the token the running app answers with.
    Unauthorized,
    /// Something answered, but not with what the protocol expects.
    Unexpected,
    /// The port is there but did not answer in time, or refused in a way that is not "gone".
    Unreachable,
    /// The connection ended before the answer arrived.
    Disconnected,
    /// The app answered with an error status.
    AppError,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    pub kind: Kind,
    pub detail: String,
}

impl Fault {
    fn new(kind: Kind, detail: String) -> Fault {
        Fault { kind, detail }
    }

    pub fn sentence(&self) -> &str {
        &self.detail
    }

    pub fn no_pointer(path: &str) -> Fault {
        // The three causes are genuinely indistinguishable from here: the pointer file is what
        // the app writes only when it is running, switched on, and unlocked, so its absence
        // says one of those three and nothing more. Saying which one is card #133's Settings
        // panel, not a guess by this sidecar.
        Fault::new(
            Kind::NoPointer,
            format!(
            "no GoonFlow pointer file at {path}. The sidecar cannot tell which of these it is: \
             the app is not running, the MCP setting is off, or the vault is locked."
        ),
        )
    }

    pub fn unreadable(path: &str, why: &str) -> Fault {
        Fault::new(
            Kind::Unreadable,
            format!("the GoonFlow pointer file at {path} cannot be opened: {why}"),
        )
    }

    pub fn malformed(path: &str, why: &str) -> Fault {
        Fault::new(
            Kind::Malformed,
            format!(
                "the GoonFlow pointer file at {path} is not a readable pointer: {why}. The app \
             rewrites it on every unlock, so unlocking again clears it."
            ),
        )
    }

    pub fn wrong_version(path: &str, found: &str) -> Fault {
        Fault::new(
            Kind::WrongVersion,
            format!(
                "the GoonFlow pointer file at {path} says version {found}; this sidecar speaks \
             version {POINTER_VERSION}. One of the two is out of date."
            ),
        )
    }

    pub fn stale(path: &str, port: u16, pid: u32) -> Fault {
        // One attempt and one sentence: a stale pointer never becomes live on its own, so
        // retrying it in a loop would spend the client's patience and change nothing.
        Fault::new(
            Kind::Stale,
            format!(
            "stale GoonFlow pointer at {path}: nothing is listening on 127.0.0.1:{port}, which \
             it names as pid {pid}. The app closed or crashed without clearing it. Start the app \
             again — the sidecar does not retry a stale pointer."
        ),
        )
    }

    /// The same verdict as `stale`, in the words this sidecar is actually entitled to: on Windows a
    /// dead loopback port takes about two seconds to refuse (measured), which is longer than this
    /// sidecar is willing to make a client wait for a refusal, so what it saw was a dial that got
    /// no answer rather than a refusal it was told about.
    pub fn stale_unanswered(path: &str, port: u16, pid: u32, budget: Duration) -> Fault {
        Fault::new(
            Kind::Stale,
            format!(
            "stale GoonFlow pointer at {path}: nothing answered 127.0.0.1:{port} within {} ms, \
             which it names as pid {pid}. The app closed or crashed without clearing it. Start the \
             app again — the sidecar does not retry a stale pointer.",
            budget.as_millis()
        ),
        )
    }

    pub fn restarted(old_port: u16, old_pid: u32, new_port: u16, new_pid: u32) -> Fault {
        Fault::new(
            Kind::Restarted,
            format!(
            "GoonFlow restarted: its pointer now names 127.0.0.1:{new_port} pid {new_pid}, not \
             127.0.0.1:{old_port} pid {old_pid}. This call is refused — its token died with the \
             older run. The next call uses the new pointer."
        ),
        )
    }

    pub fn mismatch(path: &str, port: u16, pointer_pid: u32, live_pid: u32) -> Fault {
        Fault::new(
            Kind::Mismatch,
            format!(
                "the GoonFlow pointer file at {path} names pid {pointer_pid}, but the listener on \
             127.0.0.1:{port} answers as pid {live_pid}: the pointer does not belong to the app \
             that is running."
            ),
        )
    }

    pub fn closed() -> Fault {
        Fault::new(
            Kind::Closed,
            "GoonFlow closed while this sidecar held its token: the pointer \
             file is gone. Start the app again."
                .to_string(),
        )
    }

    pub fn locked() -> Fault {
        // The plan's sentence, deliberately unlike the companion API's `423`, which an agent
        // reads as an empty answer.
        Fault::new(Kind::Locked, "vault locked — unlock the app".to_string())
    }

    pub fn refused(name: &str) -> Fault {
        // Not "no such tool": the command exists, and the app is the one that said no.
        Fault::new(
            Kind::Refused,
            format!("the app refused this command: {name} is switched off in GoonFlow's Settings"),
        )
    }

    pub fn no_door(name: &str) -> Fault {
        Fault::new(
            Kind::NoDoor,
            format!(
                "the app has no door for {name} yet: the running GoonFlow does not answer that \
             command over its companion API."
            ),
        )
    }

    pub fn no_command(name: &str) -> Fault {
        Fault::new(
            Kind::NoCommand,
            format!(
            "no such GoonFlow command: {name} — it is not one of the commands the app's handler \
             list exposes."
        ),
        )
    }

    pub fn unauthorized(name: &str) -> Fault {
        Fault::new(
            Kind::Unauthorized,
            format!(
            "the app refused the token in its pointer file for {name}: it is not the token this \
             run answers with, so it was revoked or the pointer is from an older run."
        ),
        )
    }

    pub fn unexpected(name: &str, why: &str) -> Fault {
        Fault::new(
            Kind::Unexpected,
            format!("GoonFlow answered {name} with something the protocol cannot read: {why}"),
        )
    }

    pub fn unreachable(port: u16, why: &str) -> Fault {
        Fault::new(
            Kind::Unreachable,
            format!("the app is not answering on 127.0.0.1:{port}: {why}"),
        )
    }

    pub fn disconnected(name: &str, why: &str) -> Fault {
        Fault::new(
            Kind::Disconnected,
            format!(
                "GoonFlow closed the connection in the middle of {name}: {why}. The app may have \
             locked or restarted while the call was in flight."
            ),
        )
    }

    pub fn switched_off(port: u16) -> Fault {
        // The pointer file is what the MCP setting writes, and the app answers on the same port
        // whether or not it writes it — so an app that answers and holds no pointer file has said
        // which of the three causes it is.
        Fault::new(
            Kind::SwitchedOff,
            format!(
            "GoonFlow is running on 127.0.0.1:{port} with its vault open, but it is not writing a \
             pointer file: the MCP setting is off, or the pointer file was deleted."
        ),
        )
    }

    pub fn app_error(name: &str, status: u16, body: &str) -> Fault {
        let body: String = body.chars().take(400).collect();
        Fault::new(
            Kind::AppError,
            format!("the app answered {name} with HTTP {status}: {body}"),
        )
    }
}

/// The pointer file's own version field, checked before anything in it is trusted.
pub const POINTER_VERSION: u64 = 1;
