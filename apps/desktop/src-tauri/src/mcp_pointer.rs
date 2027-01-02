//! #134: the pointer file an MCP client uses to find the running app.
//!
//! While the vault is unlocked and the MCP setting is on, the app writes
//! `<the app's data folder>\mcp.json` — `port`, `token`, the command allow-list, `pid`, `written` —
//! and deletes it on lock, on the panic key, on the setting going off, and on exit. It is the only
//! way another process finds the app: the companion port is drawn fresh every run, and a fixed
//! port would be permanently findable and would put two instances in a fight.
//!
//! Why the app's own data folder and not `%APPDATA%\goonflow\`: #61 ruled that the app's data lives
//! beside the exe in `app-data`, and its own note says a folder named after the app is a marker
//! that survives a decoy title and a renamed exe. This file's name says what it is, which is the
//! same rule `flow.cfg` and `chrome.cfg` follow. The folder's name is not repeated here either —
//! `the_sidecar_and_the_app_agree_on_where_the_pointer_lives` compares it with what the sidecar
//! derived at build time.
//!
//! What is deliberately not here: per-client tokens and revocation, and the Settings control
//! (card #133). The pointer carries *this run's* companion token, which is what the extension
//! already gets by pairing; the toggle is stored in the vault with every other setting and has no
//! control on screen yet, so `set_mcp_enabled` is the only thing that turns it.
//!
//! The file is plaintext and holds a token. That is the same trade the vault's own pointer and the
//! companion token in Settings already make — a token that is only live while the vault is unlocked
//! and is gone the moment anything locks it.

use crate::AppState;
use rusqlite::Connection;
use serde::Serialize;
use std::path::{Path, PathBuf};

/// The file's name. The sidecar reads this same constant from this crate's own test dependency,
/// so the two cannot name different files.
pub const POINTER_FILE_NAME: &str = "mcp.json";
/// The shape of what is written. The sidecar refuses a file whose version it does not speak.
pub const POINTER_VERSION: u64 = 1;
/// The setting's two vault meta keys. A switch is stored as `1`/`0` rather than present/absent,
/// because a switch whose default is off has to be able to say *on* and have that survive.
const META_ENABLED: &str = "mcp.enabled";
const META_DENY: &str = "mcp.deny";
/// What the app writes while it has no opinion about which commands a client may call: everything.
/// A narrower allow-list is card #133's to write, and the sidecar already understands the list form.
const ALLOW_ALL: &str = "all";

#[derive(Serialize)]
struct McpPointer<'a> {
    version: u64,
    port: u16,
    token: &'a str,
    allow: &'a str,
    deny: Vec<String>,
    pid: u32,
    written: u64,
}

/// What Settings will show: whether the door is open, where the file would be, and whether it is
/// there right now. A port of `None` means the companion API is not running, so the setting is on
/// and nothing can be reached — said here rather than left for a person to discover by failing.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct McpSettings {
    enabled: bool,
    path: String,
    written: bool,
    port: Option<u16>,
    deny: Vec<String>,
}

fn data_dir(state: &AppState) -> PathBuf {
    PathBuf::from(&state.app_data.path)
}

pub fn pointer_path(state: &AppState) -> PathBuf {
    data_dir(state).join(POINTER_FILE_NAME)
}

fn enabled(conn: &Connection) -> bool {
    goon_core::db::get_meta(conn, META_ENABLED).as_deref() == Some("1")
}

fn denied(conn: &Connection) -> Vec<String> {
    goon_core::db::get_meta(conn, META_DENY)
        .unwrap_or_default()
        .split(',')
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .collect()
}

/// Write the pointer file. Public so the contract test can hand the sidecar exactly the bytes the
/// app writes, rather than a copy of them.
pub fn write(dir: &Path, port: u16, token: &str, deny: &[String]) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let body = serde_json::to_vec_pretty(&McpPointer {
        version: POINTER_VERSION,
        port,
        token,
        allow: ALLOW_ALL,
        deny: deny.to_vec(),
        pid: std::process::id(),
        written: std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0),
    })
    .map_err(|e| e.to_string())?;
    let path = dir.join(POINTER_FILE_NAME);
    std::fs::write(&path, &body).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(path)
}

/// Delete it. Absent is the success case: the point of this call is that the file is not there.
pub fn clear(dir: &Path) {
    let path = dir.join(POINTER_FILE_NAME);
    if let Err(e) = std::fs::remove_file(&path) {
        if e.kind() != std::io::ErrorKind::NotFound {
            // A pointer file that could not be deleted is a door left open, so it is said out loud
            // rather than swallowed the way `goon_locator::clear` can.
            eprintln!("mcp: {} is still there: {e}", path.display());
        }
    }
}

/// Delete the pointer file for this run. The one lock path (`end_vault_session`, which the Lock
/// button, the panic tap and the hold-erase all run) and the exit path call this, so a lock cannot
/// leave the file behind.
pub fn clear_for(state: &AppState) {
    clear(&data_dir(state));
}

/// Make the file match what the vault and this run say: on and unlocked means a pointer file,
/// anything else means none. This is the only thing that decides whether the file exists, so the
/// unlock, the toggle and the exit cannot each invent their own rule.
pub fn refresh(state: &AppState) {
    let dir = data_dir(state);
    let deny = {
        let inner = state.inner.lock().unwrap();
        let Some(opened) = inner.opened.as_ref() else {
            drop(inner);
            clear(&dir);
            return;
        };
        if !enabled(&opened.conn) {
            drop(inner);
            clear(&dir);
            return;
        }
        denied(&opened.conn)
    };
    let Some(companion) = state.companion.as_ref() else {
        // On with nothing to point at is a toggle that silently does nothing, which is the shape
        // #41 refuses: the person has to be told the app has no door to open.
        eprintln!(
            "mcp: the setting is on and the vault is open, but the companion API is not \
                   running, so no pointer file was written"
        );
        clear(&dir);
        return;
    };
    if let Err(e) = write(&dir, companion.port, &companion.token, &deny) {
        eprintln!("mcp: the pointer file was not written: {e}");
    }
}

fn snapshot(state: &AppState, on: bool, deny: Vec<String>) -> McpSettings {
    let path = pointer_path(state);
    McpSettings {
        enabled: on,
        path: path.display().to_string(),
        written: path.is_file(),
        port: state.companion.as_ref().map(|c| c.port),
        deny,
    }
}

#[tauri::command]
pub fn get_mcp_settings(state: tauri::State<'_, AppState>) -> Result<McpSettings, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(snapshot(
        &state,
        enabled(&opened.conn),
        denied(&opened.conn),
    ))
}

/// The MCP toggle. It is a vault setting like the scrub switch and the playback switches, so a
/// vault that is locked cannot be asked to open a door into itself.
///
/// Turning it on writes the pointer file straight away; turning it off deletes it. Both answers
/// come back from `snapshot`, which reads the file rather than trusting the call — so the Settings
/// panel cannot show a door that is not there, or hide one that is.
#[tauri::command]
pub fn set_mcp_enabled(state: tauri::State<'_, AppState>, on: bool) -> Result<McpSettings, String> {
    {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        goon_core::db::set_meta(&opened.conn, META_ENABLED, Some(if on { "1" } else { "0" }))
            .map_err(|e| e.to_string())?;
    }
    refresh(&state);
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(snapshot(
        &state,
        enabled(&opened.conn),
        denied(&opened.conn),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_dirs;

    fn state_with(dir: &Path, companion: Option<u16>) -> (AppState, crate::Scratch) {
        let (core, scratch) = crate::scratch_core("mcp-pointer", true);
        let data = dir.join(app_dirs::APP_DATA_DIR_NAME);
        let state = AppState {
            core,
            exe_dir: dir.to_path_buf(),
            app_data: app_dirs::AppData {
                inside: true,
                path: data.display().to_string(),
                reason: None,
            },
            web_data_dir: None,
            web_data_note: None,
            companion: companion.map(|port| crate::companion::CompanionInfo {
                port,
                token: "pointer-test-token".into(),
            }),
            pairing: None,
            locked: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            hidden: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            panic_hold: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            panic_gen: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            nuked: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            panic_fault: std::sync::Arc::new(std::sync::Mutex::new(None)),
            media: std::sync::Mutex::new(None),
        };
        (state, scratch)
    }

    /// The default the plan rules: a vault nobody has asked about MCP has no pointer file, and the
    /// setting says off.
    #[test]
    fn a_vault_that_was_never_asked_is_off_and_holds_no_pointer() {
        let dir = crate::Scratch::new("goon-mcp-off", "default");
        let (state, _scratch) = state_with(&dir, Some(45123));
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().unwrap();
        assert!(
            !enabled(&opened.conn),
            "MCP is off until a person turns it on"
        );
        assert!(denied(&opened.conn).is_empty(), "all-on is the default");
        drop(inner);

        refresh(&state);
        assert!(
            !dir.join(app_dirs::APP_DATA_DIR_NAME)
                .join(POINTER_FILE_NAME)
                .is_file(),
            "off means no pointer file at all"
        );
    }

    /// The two crates meet on this file, so one of them reading what the other wrote is the check
    /// that matters: same name, same folder, same field names, same version.
    #[test]
    fn the_pointer_the_app_writes_is_the_one_the_sidecar_reads() {
        let dir = crate::Scratch::new("goon-mcp-contract", "roundtrip");
        let folder = dir.join(app_dirs::APP_DATA_DIR_NAME);
        let path = write(&folder, 45123, "tok-9000", &["nuke_vault".into()]).unwrap();
        assert_eq!(path, folder.join(POINTER_FILE_NAME));

        let found = match goonflow_mcp::pointer::read(&path) {
            goonflow_mcp::pointer::ReadOutcome::Found(found) => found,
            other => panic!("the sidecar could not read what the app wrote: {other:?}"),
        };
        assert_eq!(found.port, 45123);
        assert_eq!(found.token, "tok-9000");
        assert_eq!(
            found.pid,
            std::process::id(),
            "the pid is the process that wrote it — the same process a restart replaces"
        );
        assert!(found.written > 1_700_000_000, "epoch seconds: {found:?}");
        assert!(found.permits("search_items"), "all-on by default");
        assert!(
            !found.permits("nuke_vault"),
            "the deny list survives the write"
        );

        // And the two halves agree on where the file lives without either one copying the other.
        assert_eq!(POINTER_FILE_NAME, goonflow_mcp::pointer::POINTER_FILE_NAME);
        assert_eq!(
            app_dirs::APP_DATA_DIR_NAME,
            goonflow_mcp::commands::DATA_DIR,
            "the folder the app roots its data in is the folder the sidecar looks in"
        );
    }

    /// A pointer file left behind is a door left open, so the delete is tested as behaviour: on,
    /// off, on again, gone.
    #[test]
    fn the_toggle_writes_the_file_and_turning_it_off_takes_it_away() {
        let dir = crate::Scratch::new("goon-mcp-toggle", "cycle");
        let (state, _scratch) = state_with(&dir, Some(45999));
        let path = dir
            .join(app_dirs::APP_DATA_DIR_NAME)
            .join(POINTER_FILE_NAME);

        {
            let inner = state.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            goon_core::db::set_meta(&opened.conn, META_ENABLED, Some("1")).unwrap();
        }
        refresh(&state);
        assert!(path.is_file(), "on and unlocked wrote nothing: {path:?}");

        {
            let inner = state.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            goon_core::db::set_meta(&opened.conn, META_ENABLED, Some("0")).unwrap();
        }
        refresh(&state);
        assert!(!path.is_file(), "the toggle went off and the file stayed");

        // A lock takes it away through the same function the lock path calls.
        {
            let inner = state.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            goon_core::db::set_meta(&opened.conn, META_ENABLED, Some("1")).unwrap();
        }
        refresh(&state);
        assert!(path.is_file(), "back on wrote nothing");
        clear_for(&state);
        assert!(!path.is_file(), "clear_for left the door open");
        clear_for(&state); // absent is the success case, twice
    }

    /// The case a person can end up in without doing anything wrong: the setting is on, the vault
    /// is open, and there is no companion port to point at. The answer is no file and one line
    /// about why, not a silent no-op.
    #[test]
    fn on_with_no_companion_port_writes_nothing_and_says_so() {
        let dir = crate::Scratch::new("goon-mcp-noport", "silent");
        let (state, _scratch) = state_with(&dir, None);
        {
            let inner = state.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            goon_core::db::set_meta(&opened.conn, META_ENABLED, Some("1")).unwrap();
        }
        refresh(&state);
        let path = dir
            .join(app_dirs::APP_DATA_DIR_NAME)
            .join(POINTER_FILE_NAME);
        assert!(!path.is_file(), "there is no port to write");
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().unwrap();
        assert!(
            enabled(&opened.conn),
            "the setting stays on: the app is the thing that is missing"
        );
    }

    /// A locked vault never has a pointer file, whatever the setting says — which is the plan's
    /// rule for the locked case, and the reason the sidecar's locked answer is a race, not a state.
    #[test]
    fn a_locked_vault_writes_no_pointer_however_the_setting_is_set() {
        let dir = crate::Scratch::new("goon-mcp-locked", "vault");
        let (state, _scratch) = state_with(&dir, Some(45123));
        {
            let inner = state.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            goon_core::db::set_meta(&opened.conn, META_ENABLED, Some("1")).unwrap();
        }
        refresh(&state);
        let path = dir
            .join(app_dirs::APP_DATA_DIR_NAME)
            .join(POINTER_FILE_NAME);
        assert!(path.is_file(), "unlocked and on, so the file is there");

        // The lock itself: the same thing `lock_core` does to the core, and then the same call
        // `end_vault_session` makes.
        state.inner.lock().unwrap().opened = None;
        clear_for(&state);
        assert!(!path.is_file(), "the lock left the pointer file behind");
    }

    /// A data folder that cannot be written is refused with the reason the OS gave, in the same
    /// shape #61 refuses a folder with: asked by writing, not by looking at attributes.
    #[test]
    fn a_data_folder_that_cannot_be_written_says_why() {
        let dir = crate::Scratch::new("goon-mcp-blocked", "folder");
        let folder = dir.join(app_dirs::APP_DATA_DIR_NAME);
        std::fs::write(&folder, "a file where the folder belongs").unwrap();
        let why = write(&folder, 45123, "tok", &[]).unwrap_err();
        assert!(
            why.contains("app-data"),
            "the reason names the folder: {why}"
        );
    }

    // ---------- the wiring, which no test here can run ----------
    //
    // `lock_core`, `end_vault_session` and the exit handler need an AppHandle and a webview, so
    // the only thing a unit test can check about them is that they call the function whose
    // behaviour *is* tested above. That is weaker than running the lock, and it is stated as what
    // it is: the behaviour is measured, the call site is pinned. `tools/panic-tap-test.ps1` and
    // `tools/close-exit-test.ps1` are the runs that measure the real thing.

    fn lib_source() -> String {
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("src")
                .join("lib.rs"),
        )
        .expect("the crate's own lib.rs is readable in a test")
    }

    fn body_after(src: &str, signature: &str) -> String {
        let from = src
            .find(signature)
            .unwrap_or_else(|| panic!("nothing in lib.rs matches `{signature}`"));
        let tail = &src[from..];
        let end = tail
            .find("\n}\n")
            .unwrap_or_else(|| panic!("the body after `{signature}` never closes"));
        tail[..end].to_string()
    }

    #[test]
    fn the_one_lock_path_and_the_exit_path_clear_the_pointer_file() {
        let src = lib_source();
        for (what, signature) in [
            ("the one lock path", "fn end_vault_session("),
            ("the unlock path", "fn unlock("),
            ("the create path", "fn create_vault("),
        ] {
            let body = body_after(&src, signature);
            let calls =
                body.contains("mcp_pointer::clear_for") || body.contains("mcp_pointer::refresh");
            assert!(
                calls,
                "{what} (`{signature}`) neither writes nor clears the pointer file, so it can \
                 leave a door into the vault behind"
            );
        }
        let exit = body_after(&src, "app.run(move |app, event|");
        assert!(
            exit.contains("ExitRequested") && exit.contains("mcp_pointer::clear_for"),
            "the exit path does not clear the pointer file: {exit}"
        );
    }
}
