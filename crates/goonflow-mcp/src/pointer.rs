//! The pointer file (#134) — how a client process finds the running app.
//!
//! The app writes `<its data folder>\mcp.json` while the vault is unlocked and the MCP setting is
//! on, and deletes it on lock, on the panic key, on the setting going off, and on exit. It holds
//! `port`, `token`, the command allow-list, `pid` and `written`.
//!
//! The folder is the app's own data folder, not a folder named after the app in the user profile:
//! #61 ruled that the app's data lives beside the exe in `app-data`, and said out loud that a
//! folder named for the app is a marker that survives a decoy title and a renamed exe. The name of
//! *this* file names what it is — an MCP pointer — which is the same rule the vault's `flow.cfg`
//! and the decoy `chrome.cfg` follow. The folder's name is not repeated here: `build.rs` reads it
//! out of `app_dirs.rs`, so the two cannot drift apart.
//!
//! There is deliberately no fixed port: a fixed port is permanently findable, and two instances of
//! the app would fight over it.

use crate::refuse::{Fault, POINTER_VERSION};
use serde::Deserialize;
use std::io;
use std::path::{Path, PathBuf};

/// The file's name inside the app's data folder.
pub const POINTER_FILE_NAME: &str = "mcp.json";

/// What the person running the app has allowed this session to call.
///
/// `All` is the default the plan rules — every command is enabled unless the app says otherwise.
/// `deny` subtracts from either shape, because the app cannot enumerate the command list without
/// copying it from this crate, and a copied list is the drift this file exists to avoid.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Allow {
    All,
    Only(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointer {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub written: u64,
    pub allow: Allow,
    pub deny: Vec<String>,
}

impl Pointer {
    /// Whether the running app will answer this command. A name in `deny` is refused by name, and
    /// that is the whole point: `tools/list` must not show a door the app will not open.
    pub fn permits(&self, name: &str) -> bool {
        let allowed = match &self.allow {
            Allow::All => true,
            Allow::Only(list) => list.iter().any(|n| n == name),
        };
        allowed && !self.deny.iter().any(|n| n == name)
    }
}

/// How reading the pointer file went. `Missing` is its own case because the answer a client gets
/// depends on whether *this* sidecar ever had a session: the same absent file means "the app is
/// not reachable" to a fresh client and "the app closed under me" to one that had a token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadOutcome {
    Found(Pointer),
    Missing,
    Broken(Fault),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum AllowWire {
    Named(String),
    List(Vec<String>),
}

#[derive(Deserialize)]
struct Wire {
    #[serde(default)]
    version: Option<u64>,
    #[serde(default)]
    port: Option<u64>,
    #[serde(default)]
    token: Option<String>,
    #[serde(default)]
    allow: Option<AllowWire>,
    #[serde(default)]
    deny: Vec<String>,
    #[serde(default)]
    pid: Option<u64>,
    #[serde(default)]
    written: Option<u64>,
}

/// Where this process should look, in priority order: an explicit `--pointer`, then
/// `GOONFLOW_MCP_POINTER`, then beside this exe in the app's own data folder — which is where the
/// sidecar belongs in a release, next to the app it drives.
///
/// A path that is a folder gets the file's name appended, so a person can point at the folder
/// instead of guessing the file's name.
pub fn location(explicit: Option<&str>, from_env: Option<&str>, exe_dir: &Path) -> PathBuf {
    let named = explicit
        .map(PathBuf::from)
        .or_else(|| from_env.map(PathBuf::from))
        .unwrap_or_else(|| {
            exe_dir
                .join(crate::commands::DATA_DIR)
                .join(POINTER_FILE_NAME)
        });
    if named.is_dir() {
        return named.join(POINTER_FILE_NAME);
    }
    named
}

/// The command line's `--pointer <path>`, if it is there.
pub fn pointer_arg<I: Into<String>>(args: impl IntoIterator<Item = I>) -> Option<String> {
    let mut iter = args.into_iter().map(Into::into);
    while let Some(arg) = iter.next() {
        if let Some(rest) = arg.strip_prefix("--pointer=") {
            return Some(rest.to_string());
        }
        if arg == "--pointer" {
            return iter.next();
        }
    }
    None
}

pub fn read(path: &Path) -> ReadOutcome {
    let shown = path.display().to_string();
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return ReadOutcome::Missing,
        Err(e) => return ReadOutcome::Broken(Fault::unreadable(&shown, &e.to_string())),
    };
    let text = match String::from_utf8(raw) {
        Ok(text) => text,
        Err(_) => {
            return ReadOutcome::Broken(Fault::malformed(&shown, "the file is not UTF-8 text"));
        }
    };
    match parse(&text, &shown) {
        Ok(pointer) => ReadOutcome::Found(pointer),
        Err(fault) => ReadOutcome::Broken(fault),
    }
}

/// A pointer body as the app writes it. `shown` is only the path to name in a refusal.
pub fn parse(text: &str, shown: &str) -> Result<Pointer, Fault> {
    let wire: Wire = match serde_json::from_str(text) {
        Ok(wire) => wire,
        Err(e) => return Err(Fault::malformed(shown, &e.to_string())),
    };
    validate(wire, shown)
}

fn validate(wire: Wire, shown: &str) -> Result<Pointer, Fault> {
    let version = wire
        .version
        .ok_or_else(|| Fault::malformed(shown, "the `version` field is missing or not a number"))?;
    if version != POINTER_VERSION {
        return Err(Fault::wrong_version(shown, &version.to_string()));
    }
    let port = wire
        .port
        .filter(|p| (1..=u16::MAX as u64).contains(p))
        .ok_or_else(|| Fault::malformed(shown, "the `port` field is missing, 0, or out of range"))?
        as u16;
    let token = wire
        .token
        .filter(|t| !t.trim().is_empty())
        .ok_or_else(|| Fault::malformed(shown, "the `token` field is missing or empty"))?;
    // The pid is what makes a restart visible (see `session`), so a pointer that does not name one
    // cannot be checked rather than merely guessed at.
    let pid = wire
        .pid
        .filter(|p| *p > 0)
        .ok_or_else(|| Fault::malformed(shown, "the `pid` field is missing or 0"))?
        as u32;
    let allow = match wire.allow {
        None => Allow::All,
        Some(AllowWire::Named(word)) => match word.as_str() {
            "all" => Allow::All,
            "none" => Allow::Only(Vec::new()),
            other => {
                return Err(Fault::malformed(
                    shown,
                    &format!(
                    "`allow` says \"{other}\"; it is \"all\", \"none\", or a list of command names"
                ),
                ))
            }
        },
        Some(AllowWire::List(list)) => Allow::Only(list),
    };
    Ok(Pointer {
        port,
        token,
        pid,
        written: wire.written.unwrap_or(0),
        allow,
        deny: wire.deny,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refuse::Kind;

    fn scratch(tag: &str) -> PathBuf {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("goon-mcp-pointer-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct Folder(PathBuf);

    impl std::ops::Deref for Folder {
        type Target = Path;
        fn deref(&self) -> &Path {
            &self.0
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

    fn write(dir: &Path, body: &str) -> PathBuf {
        let path = dir.join(POINTER_FILE_NAME);
        std::fs::write(&path, body).unwrap();
        path
    }

    const GOOD: &str = r#"{"version":1,"port":45123,"token":"a1b2c3","allow":"all","deny":[],"pid":4242,"written":1767225600}"#;

    #[test]
    fn a_good_pointer_reads_with_every_field() {
        let dir = Folder(scratch("good"));
        let found = read(&write(&dir, GOOD));
        let ReadOutcome::Found(pointer) = found else {
            panic!("expected a pointer, got {found:?}");
        };
        assert_eq!(pointer.port, 45123);
        assert_eq!(pointer.token, "a1b2c3");
        assert_eq!(pointer.pid, 4242);
        assert_eq!(pointer.written, 1767225600);
        assert_eq!(pointer.allow, Allow::All);
        assert!(pointer.permits("search_items"));
    }

    #[test]
    fn a_missing_file_is_its_own_answer_not_an_error() {
        let dir = scratch("missing");
        assert_eq!(
            read(&dir.join(POINTER_FILE_NAME)),
            ReadOutcome::Missing,
            "nothing was ever written here"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_torn_or_hand_edited_file_is_named_and_says_how_it_clears() {
        let dir = Folder(scratch("malformed"));
        for body in [
            "",
            "{",
            "not json at all",
            r#"{"port":1}"#,
            r#"{"version":2,"port":1,"token":"t","pid":1}"#,
        ] {
            let broken = read(&write(&dir, body));
            let ReadOutcome::Broken(fault) = broken else {
                panic!("`{body}` should not read as a pointer: {broken:?}");
            };
            assert!(
                fault.kind == Kind::Malformed || fault.kind == Kind::WrongVersion,
                "`{body}` came back as {:?}: {}",
                fault.kind,
                fault.detail
            );
            assert!(
                fault.detail.contains("mcp.json"),
                "the sentence names the file it could not read: {}",
                fault.detail
            );
        }
    }

    #[test]
    fn a_wrong_version_names_both_sides_of_the_mismatch() {
        let dir = Folder(scratch("version"));
        let found = read(&write(
            &dir,
            r#"{"version":7,"port":1,"token":"t","pid":1}"#,
        ));
        let ReadOutcome::Broken(fault) = found else {
            panic!("version 7 is not this sidecar's version: {found:?}");
        };
        assert_eq!(fault.kind, Kind::WrongVersion);
        assert!(fault.detail.contains("version 7"), "{}", fault.detail);
    }

    #[test]
    fn port_zero_and_empty_token_are_malformed_not_reachable() {
        let dir = Folder(scratch("fields"));
        for body in [
            r#"{"version":1,"port":0,"token":"t","pid":9}"#,
            r#"{"version":1,"token":"t","pid":9}"#,
            r#"{"version":1,"port":45123,"token":"  ","pid":9}"#,
            r#"{"version":1,"port":45123,"token":"t","pid":0}"#,
        ] {
            let outcome = read(&write(&dir, body));
            let ReadOutcome::Broken(fault) = outcome else {
                panic!("`{body}` should be refused: {outcome:?}");
            };
            assert_eq!(fault.kind, Kind::Malformed, "{}", fault.detail);
        }
    }

    #[test]
    fn the_allow_list_and_the_deny_list_both_decide_what_a_call_may_do() {
        /// `allow` as it appears in the file, the `deny` list beside it, what that permits, and what
        /// it refuses.
        type Case = (
            &'static str,
            &'static [&'static str],
            &'static [&'static str],
            &'static [&'static str],
        );
        let dir = Folder(scratch("allow"));
        let cases: [Case; 3] = [
            (
                r#""allow":"all""#,
                &[],
                &["search_items", "nuke_vault"],
                &[],
            ),
            (
                r#""allow":["search_items","get_item"]"#,
                &[],
                &["search_items", "get_item"],
                &["nuke_vault", "clip_url"],
            ),
            (r#""allow":"none""#, &[], &[], &["search_items"]),
        ];
        for (allow, deny, yes, no) in cases {
            let body = format!(
                r#"{{"version":1,"port":45123,"token":"t",{allow},"deny":[{}] ,"pid":9}}"#,
                deny.join(",")
            );
            let outcome = read(&write(&dir, &body));
            let ReadOutcome::Found(pointer) = outcome else {
                panic!("`{body}` should read: {outcome:?}");
            };
            for name in yes {
                assert!(pointer.permits(name), "`{body}` refuses {name}");
            }
            for name in no {
                assert!(!pointer.permits(name), "`{body}` allows {name}");
            }
        }

        // A command switched off is denied even when the allow-list says everything is on: that is
        // the shape the app writes today (`allow: "all"`, `deny: ["nuke_vault"]`).
        let outcome = read(&write(
            &dir,
            r#"{"version":1,"port":45123,"token":"t","allow":"all","deny":["nuke_vault"],"pid":9}"#,
        ));
        let ReadOutcome::Found(pointer) = outcome else {
            panic!("expected a pointer");
        };
        assert!(pointer.permits("search_items"));
        assert!(!pointer.permits("nuke_vault"));
    }

    #[test]
    fn an_allow_word_that_is_not_all_or_none_is_refused_with_the_word_it_saw() {
        let dir = Folder(scratch("allowword"));
        let outcome = read(&write(
            &dir,
            r#"{"version":1,"port":45123,"token":"t","allow":"everything","pid":9}"#,
        ));
        let ReadOutcome::Broken(fault) = outcome else {
            panic!("`everything` is not a word this sidecar understands: {outcome:?}");
        };
        assert_eq!(fault.kind, Kind::Malformed);
        assert!(fault.detail.contains("everything"), "{}", fault.detail);
    }

    #[test]
    fn the_pointer_path_follows_the_app_not_a_guess() {
        let exe = Path::new("C:\\Users\\example\\goonflow");
        // Nothing given: beside this exe, in the folder the app itself roots its data in.
        let by_default = location(None, None, exe);
        assert_eq!(
            by_default,
            exe.join(crate::commands::DATA_DIR).join(POINTER_FILE_NAME)
        );
        // An env var is the same path a person would set once on their machine.
        let by_env = location(None, Some("D:\\elsewhere"), exe);
        assert_eq!(by_env, PathBuf::from("D:\\elsewhere"));
        // The argument wins over the environment, because it is the thing in front of the person.
        let by_arg = location(Some("D:\\arg"), Some("D:\\env"), exe);
        assert_eq!(by_arg, PathBuf::from("D:\\arg"));
    }

    #[test]
    fn a_folder_gets_the_file_name_appended_and_a_file_does_not() {
        let dir = Folder(scratch("folder"));
        assert_eq!(
            location(Some(dir.to_str().unwrap()), None, Path::new(".")),
            dir.join(POINTER_FILE_NAME),
            "pointing at the folder is enough"
        );
        let file = write(&dir, GOOD);
        assert_eq!(
            location(Some(file.to_str().unwrap()), None, Path::new(".")),
            file,
            "pointing at the file is exact"
        );
    }

    #[test]
    fn the_argument_comes_in_both_spellings_and_loses_without_a_value() {
        let args = ["goonflow-mcp", "--pointer", "D:\\a"];
        assert_eq!(
            pointer_arg(args).as_deref(),
            Some("D:\\a"),
            "the flag and its value in two words"
        );
        assert_eq!(
            pointer_arg(["x", "--pointer=D:\\b"]).as_deref(),
            Some("D:\\b"),
            "and joined with an ="
        );
        assert_eq!(pointer_arg(["goonflow-mcp", "--pointer"]).as_deref(), None);
        assert_eq!(pointer_arg(["goonflow-mcp"]).as_deref(), None);
    }
}
