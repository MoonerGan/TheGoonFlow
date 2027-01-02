mod app_dirs;
mod archive;
mod bookmarks;
mod bulkstore;
mod companion;
mod cookies;
mod extract;
mod facts;
// #99: the one place the commit and the dirty-file count are measured. `build.rs`
// compiles the same file with `include!`, and the lib only sees it under `cfg(test)` so
// the counting logic that gets baked into the exe is the logic a test measures, without
// shipping a second copy in the binary.
#[cfg(test)]
mod gitstamp;
mod http;
mod importer;
mod ingest;
mod jobs;
mod launcher;
mod mcp_pointer;
mod media_serve;
mod mods;
mod queue;
mod video;
mod videothumb;
mod webprofile;

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use goon_core::model::Status;
use jobs::Jobs;
use rand::rngs::OsRng;
use rand::RngCore;
use rusqlite::Connection;
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub(crate) fn now_epoch() -> String {
    goon_core::db::now_epoch_text()
}

/// The stamps for one bulk action, so a batch of imports gets one place each in a date order
/// (#106). `now_epoch` alone cannot promise that: a bookmark import inserts faster than the clock
/// ticks, and whole-second stamps gave 102 bookmarks the same time.
pub(crate) fn stamp_batch() -> goon_core::db::StampBatch {
    goon_core::db::StampBatch::new()
}

pub(crate) fn new_id(prefix: &str) -> String {
    let mut raw = [0u8; 10];
    OsRng.fill_bytes(&mut raw);
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    format!("{prefix}-{hex}")
}

/// An unlocked vault: live DB connection + its data key. Locking drops this,
/// which zeroizes the key and closes (and checkpoints) the database.
struct OpenedVault {
    conn: Connection,
    _key: goon_vault::DataKey,
}

#[derive(Default)]
struct Inner {
    vault_root: Option<PathBuf>,
    opened: Option<OpenedVault>,
    /// #81 test seam for the booru metadata api origin. Every real run leaves
    /// this `None`, which keeps the api on `https://` (`ingest::booru_api_origin`
    /// is the only source of a production origin). Only tests set it: a plain
    /// HTTP fixture origin is the one shape the loopback `proxy_url` server can
    /// answer, and nothing in production ever writes a value here — the
    /// `set_proxy` door and every vault setting stay out of this field.
    booru_api_base: Option<String>,
    /// Bumped whenever decrypted vault material stops being valid (lock, nuke) or
    /// a *different* vault gets attached, and reported by `app_status`. The
    /// frontend caches decrypted media in RAM while unlocked (#44); this counter
    /// is how it notices that the ground moved under it — including when the lock
    /// came from the panic hotkey or the erase watcher instead of a UI click,
    /// where nothing else would tell the webview anything.
    vault_gen: AtomicU64,
}

/// The shareable half of the app state — everything that touches the vault or
/// the network. Commands reach it through `AppState` (Deref), and the
/// companion HTTP API (#19) holds its own clone so browser clips run through
/// the exact same lock, job ledger and rate lanes as the UI.
#[derive(Clone)]
pub struct Core {
    pub(crate) inner: Arc<Mutex<Inner>>,
    /// Long-running work (imports, update checks) runs as jobs: observable,
    /// stoppable, and cancelled by Lock/Nuke.
    pub(crate) jobs: Arc<Jobs>,
    /// #15: shared per-site rate lanes for every network fetch — one
    /// politeness ledger for all jobs, not one per work-loop.
    pub(crate) queue: Arc<queue::SiteQueue>,
}

/// The live probes (`http.rs`, `ingest.rs`) ask real hosts about real items, and
/// **no url that names a real item may be committed in this repository**: a
/// fixture in a public repo is a fact about somebody's library, and it is
/// unrecoverable once pushed. Committed fixtures therefore use self-evidently
/// placeholder ids (`9000001`, `0123456789`, `x.to`, `example.org`), which
/// `goon-core`'s `fixture_urls_in_the_repo_are_never_real` enforces.
///
/// A fake url is useless to a live probe — it would "answer" with a 404 and the
/// probe would report a policy that no host holds. So a live probe reads its
/// target from the environment instead and says out loud when it was given none:
///
/// ```text
/// $env:GOON_PROBE_BOORU_API  = "https://…/index.php?page=dapi&…&id=…"  post page, api
/// $env:GOON_PROBE_BOORU_FILE = "https://…/images/…/…jpeg?…"            cdn file link
/// $env:GOON_PROBE_BOORU_MP4  = "https://…/images/…/…mp4?…"             the #64 clip
/// $env:GOON_PROBE_EH_GALLERY = "https://e-hentai.org/g/<gid>/<key>/"   gallery link
/// $env:GOON_PROBE_F95_THREAD = "https://f95zone.to/threads/<slug>.<id>/"
/// ```
#[cfg(test)]
pub(crate) fn probe_url(var: &str, what: &str) -> Option<String> {
    match std::env::var(var).map(|v| v.trim().to_string()) {
        Ok(v) if v.starts_with("http") => Some(v),
        _ => {
            println!("SKIP {what}: set ${var} to a url from your own library to run it");
            None
        }
    }
}

/// Scratch a test made, and its own teardown (#83).
///
/// The suite used to leave its scratch behind: a census of `%TEMP%` on 2026-12-20 found
/// 3 188 `goon*` entries (1 392 MiB), 1 608 of them vaults from `scratch_core` below, and
/// none of it reclaimed itself. A test that deletes its own folder in its body stops
/// deleting the moment it panics — which is precisely when someone walks away to go fix
/// something. So the folder belongs to a value, and the value removes it on every way out
/// of the scope that made it: normal end, early `?`, or unwind.
///
/// It removes **only the one folder this call created, by its own name**. Sweeping
/// `%TEMP%` for anything that looks like scratch would delete a concurrent run's work, and
/// that is a worse bug than the one this closes.
///
/// `GOON_KEEP_SCRATCH=1` keeps the folder and prints where it is — the same escape the
/// live probes use — so a scratch vault can be opened by hand after a failing run.
#[cfg(test)]
pub(crate) struct Scratch {
    dir: PathBuf,
    /// The vault this folder holds, when it holds one. On Windows a folder that still
    /// contains an open file cannot be removed — "the process cannot access the file
    /// because it is being used by another process" — and that is exactly the error this
    /// suite used to throw away with `let _ =`, which is how eight ~24 MB vaults sat in
    /// `%TEMP%` weeks after the runs that made them (`facts.rs` wrote that lesson down in
    /// the #76 review, in the file-local guard this one replaces). So the guard closes the
    /// vault before it deletes rather than deleting and hoping.
    vault: Option<Arc<Mutex<Inner>>>,
}

#[cfg(test)]
impl Scratch {
    /// A fresh folder named `<prefix>-<tag>-<pid>-<n>`. The pid alone does not keep two
    /// vaults apart — tests run in parallel inside one process, and #38 hit exactly that,
    /// one test deleting a directory another was still using ("file is not a database") —
    /// so the sequence number makes each folder belong to exactly one call.
    pub(crate) fn new(prefix: &str, tag: &str) -> Scratch {
        Self::named(&format!("{prefix}-{tag}"))
    }

    /// A folder named after whoever is asking, with the pid and sequence number on the end:
    /// `goon-mods-mtool-4112-7`. Several helpers used a bare fixed name
    /// (`goon-mods-mtool`, `goon-import-test`), which two tests running in parallel in one
    /// process could both hand to themselves — each one's "start clean" delete was the other
    /// one's floor dropping out. A name that is unique per call costs nothing and cannot
    /// collide.
    pub(crate) fn named(name: &str) -> Scratch {
        static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Self::at(&std::env::temp_dir().join(format!("{name}-{}-{n}", std::process::id())))
    }

    fn at(dir: &std::path::Path) -> Scratch {
        let _ = std::fs::remove_dir_all(dir);
        std::fs::create_dir_all(dir).unwrap();
        Scratch {
            dir: dir.to_path_buf(),
            vault: None,
        }
    }

    /// This folder holds the vault inside `core`: take it down before deleting, or Windows
    /// refuses the delete and the vault becomes residue again.
    pub(crate) fn holding_vault(mut self, core: &Core) -> Scratch {
        self.vault = Some(core.inner.clone());
        self
    }

    pub(crate) fn path(&self) -> &std::path::Path {
        &self.dir
    }

    /// Close the vault, then remove the folder — callable, so a test can *assert* its own
    /// scratch is gone instead of trusting the guard. Idempotent: a folder that is already
    /// away is the success case. `Drop` calls this and prints when it fails, because a
    /// delete that quietly failed is the defect #83 is about.
    pub(crate) fn cleanup(&mut self) -> Result<(), String> {
        if let Some(inner) = self.vault.take() {
            // Releasing the connection is what makes the delete possible: while the
            // SQLCipher file is open Windows refuses to remove the folder that holds it.
            // The lock goes first so nothing is held across the file calls.
            let opened = {
                let Ok(mut guard) = inner.lock() else {
                    return Err(format!(
                        "{}: the vault lock was poisoned",
                        self.dir.display()
                    ));
                };
                guard.opened.take()
            };
            drop(opened);
        }
        if !self.dir.exists() {
            return Ok(());
        }
        match std::fs::remove_dir_all(&self.dir) {
            Ok(()) => Ok(()),
            Err(e) => Err(format!("{}: {e}", self.dir.display())),
        }
    }
}

#[cfg(test)]
impl std::ops::Deref for Scratch {
    type Target = std::path::Path;
    fn deref(&self) -> &Self::Target {
        &self.dir
    }
}

#[cfg(test)]
impl AsRef<std::path::Path> for Scratch {
    /// Helpers take `impl AsRef<Path>`, which deref coercion does not reach, so the guard
    /// says out loud what it is: a path that cleans itself up.
    fn as_ref(&self) -> &std::path::Path {
        &self.dir
    }
}

#[cfg(test)]
impl Drop for Scratch {
    fn drop(&mut self) {
        if std::env::var("GOON_KEEP_SCRATCH").is_ok_and(|v| v == "1") {
            // Only says where it is if it is still there: a test that already called
            // `cleanup()` has nothing to keep, and printing a path that does not exist would
            // be the same kind of sentence invariant 42 is about.
            if self.dir.exists() {
                println!("kept scratch: {}", self.dir.display());
            }
            return;
        }
        if let Err(why) = self.cleanup() {
            // Printed, not swallowed: a delete that fails is the bug #83 is about, and a
            // guard that says nothing is how the count stayed at 1 608 folders.
            eprintln!("left scratch behind in %TEMP% — {why}");
        }
    }
}

/// A scratch vault for tests: a real encrypted vault in a temp folder, unlocked,
/// with the schema applied, inside a `Core` built the way the app builds one.
/// Both `companion` (#19 clips) and `ingest` (#38/#52 live rehearsals) need it,
/// and there is deliberately one copy: a hand-rolled second version of the app
/// state is how a test starts passing against something the app is not.
///
/// The folder comes back as a [`Scratch`], so a test that forgets about it still cleans
/// up after itself (#83).
#[cfg(test)]
pub(crate) fn scratch_core(tag: &str, unlocked: bool) -> (Core, Scratch) {
    let tmp = Scratch::new("goonflow-scratch", tag);
    let vault = tmp.join("vault");
    let (conn, key) = if unlocked {
        let key = goon_vault::create_keyfile(&vault, "hunter2").unwrap();
        let conn = goon_vault::open_db(&vault, &key).unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        (Some(conn), Some(key))
    } else {
        (None, None)
    };
    let core = Core {
        inner: Arc::new(Mutex::new(Inner {
            vault_root: Some(vault),
            opened: conn.map(|c| OpenedVault {
                conn: c,
                _key: key.unwrap(),
            }),
            ..Default::default()
        })),
        jobs: Arc::new(Jobs::default()),
        queue: Arc::new(queue::SiteQueue::default()),
    };
    // The guard borrows the core to learn which vault to close, and the borrow has to end
    // before the core moves into the tuple — so it is bound here rather than inlined.
    let owned = tmp.holding_vault(&core);
    (core, owned)
}

pub struct AppState {
    core: Core,
    exe_dir: PathBuf,
    /// #61: where this run's own data lives, and why. The webview's profile is what this is about.
    app_data: app_dirs::AppData,
    /// #101: the folder this start handed the windows as their webview data directory.
    /// `Some` only when a chosen folder replaced the default; `None` is tauri's own
    /// answer, which is #61's folder. Every window takes this same one — one profile,
    /// shared — which is what makes "the scrub clears the session" one answer instead
    /// of one per window.
    web_data_dir: Option<PathBuf>,
    /// #101: why this start did NOT use the chosen folder — a drive that went away
    /// between the ask and the start — in the words the OS used. `None` is the ordinary
    /// case. The screen says this line; nothing here falls back in silence.
    web_data_note: Option<String>,
    companion: Option<companion::CompanionInfo>,
    /// #66: the one-click pairing offers alive right now, and what the last
    /// paired browser said about itself. Shares its life with `companion`: no
    /// companion port, nothing to pair against.
    pairing: Option<Arc<companion::Pairing>>,
    locked: Arc<AtomicBool>,
    /// #23: the panic hotkey hid the window (only the hotkey brings it back).
    hidden: Arc<AtomicBool>,
    /// #23: true while the panic key is physically held down; a watcher
    /// thread escalates to crypto-erase after PANIC_HOLD_MS.
    panic_hold: Arc<AtomicBool>,
    /// #23: bumped on every hold episode start; a watcher only escalates if
    /// its own episode is still the current one at the deadline (a stale
    /// watcher from an already-released tap must never fire).
    panic_gen: Arc<AtomicU64>,
    /// #23: set when a hold-erase fired, so the matching release does nothing
    nuked: Arc<AtomicBool>,
    /// #41: why the panic key could NOT be registered (another program or an
    /// earlier instance owns the combination). None = armed. The UI shows this:
    /// a panic path that silently does not exist is the one failure mode this
    /// feature must never have.
    panic_fault: Arc<Mutex<Option<String>>>,
    /// #79: the app's own loopback media stream — born with a vault session,
    /// dead with it. `None` means it is not running: either the vault is locked
    /// or the bind failed, and both cases say so in the viewer rather than
    /// pretending. Its key and port are re-drawn every unlock, and it answers
    /// only rows of the open vault and paths/links this session granted.
    media: Mutex<Option<Arc<media_serve::Session>>>,
}

impl std::ops::Deref for AppState {
    type Target = Core;
    fn deref(&self) -> &Self::Target {
        &self.core
    }
}

impl AppState {
    /// #101: the folder this run's browser profile actually sits in — the chosen folder
    /// when it was usable this start, the app's own data folder otherwise. It is read
    /// from what the windows were handed, never re-derived from a constant or from
    /// `%LOCALAPPDATA%`: the folder is a property of this machine and of this person's
    /// choice, so every answer about the profile (the advanced section, and anything
    /// that clears it) comes through here.
    fn web_profile_dir(&self) -> PathBuf {
        webprofile::running_dir(Path::new(&self.app_data.path), self.web_data_dir.as_deref())
    }
}

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

// ---------- status ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CompanionStatus {
    port: u16,
    token: String,
    /// #66: what the last successful one-click pairing reported. None means no
    /// browser has paired this session. It is a label, not a credential — the
    /// string is whatever the extension said about itself (`companion.rs`).
    paired: Option<PairedInfo>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PairedInfo {
    version: String,
    at: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    /// A vault is known (pointer file present or attached this session).
    has_vault: bool,
    /// The vault folder is physically reachable right now.
    vault_resolved: bool,
    unlocked: bool,
    vault_root: Option<String>,
    companion: Option<CompanionStatus>,
    /// #61: the app's own data folder, and whether it stayed beside the exe. The webview profile
    /// lives there; the answer is a property of the machine, not of the vault.
    app_data: app_dirs::AppData,
    /// See `Inner::vault_gen`: changes on lock/nuke/attach, so anything caching
    /// decrypted vault material in the webview knows to drop it (#44).
    generation: u64,
}

#[tauri::command]
fn app_status(state: tauri::State<'_, AppState>) -> AppStatus {
    let inner = state.inner.lock().unwrap();
    let pointer_present = goon_locator::load(&state.exe_dir).is_some();
    AppStatus {
        has_vault: pointer_present || inner.vault_root.is_some(),
        vault_resolved: inner.vault_root.is_some(),
        unlocked: inner.opened.is_some(),
        vault_root: inner.vault_root.as_ref().map(|p| p.display().to_string()),
        companion: state.companion.as_ref().map(|c| CompanionStatus {
            port: c.port,
            token: c.token.clone(),
            paired: state.pairing.as_ref().and_then(|p| {
                p.last_seen
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|(v, at)| PairedInfo {
                        version: v.clone(),
                        at: *at,
                    })
            }),
        }),
        generation: inner.vault_gen.load(Ordering::SeqCst),
        app_data: state.app_data.clone(),
    }
}

#[tauri::command]
fn default_vault_dir(state: tauri::State<'_, AppState>) -> String {
    state.exe_dir.join("goonflow-vault").display().to_string()
}

/// #101: what the advanced section says about the browser profile — where this run
/// keeps it, what this machine's default is, and whether a move waits for the next
/// start or failed on the way. The answer comes from the setting plus what this start
/// actually handed the windows, never from a re-derived constant: the folder is a
/// property of the machine and of this person's choice, and the scrub's promise
/// ("the web session is cleared wherever the profile lives") leans on that.
#[tauri::command]
fn get_profile_location(state: tauri::State<'_, AppState>) -> webprofile::ProfileInfo {
    webprofile::info(
        Path::new(&state.app_data.path),
        &state.web_profile_dir(),
        state.web_data_note.clone(),
    )
}

/// #101: ask for the profile to live in another folder, or back in the default one.
/// Nothing copies here — a webview is open (this answers *from* one), and a profile
/// being written to cannot be verified as a complete copy. The ask writes the
/// intention; the next start finishes it, before any window exists. The reply says as
/// much: `pending` is the folder it will move to.
///
/// `async` for the same reason the window commands are: the ask probes the folder the
/// person picked, by writing in it, and a folder on a drive that went away can take a
/// while to answer. A plain command runs on the thread that owns the event loop, and
/// that is not where waiting belongs (see the note on `open_window`).
#[tauri::command]
async fn set_profile_location(
    state: tauri::State<'_, AppState>,
    folder: Option<String>,
) -> Result<webprofile::ProfileInfo, String> {
    webprofile::set(
        Path::new(&state.app_data.path),
        &state.web_profile_dir(),
        folder.as_deref(),
    )
}

/// #99: which bytes this window is running.
///
/// A report about a running window had nothing to point at: the title bar carries the
/// decoy name, and the only version on screen was the browser extension's — a different
/// program. So the app answers for itself with the two things that identify a binary:
/// what it was compiled from (`build.rs` writes the commit and the count of tracked
/// files that disagreed with it at that moment), and the sha256 of the file this process
/// is running from, which stays true when the tree was dirty and the sha could only ever
/// name a folder (#80).
///
/// Its own command rather than another field on `app_status`: that one is polled by the
/// lock screen and the activity strip, and this reads the whole exe.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BuildInfo {
    /// the version this binary was compiled from
    version: &'static str,
    /// short HEAD at compile time; empty when git could not be asked
    commit: &'static str,
    /// tracked files whose content differed from that commit at build time — the same
    /// count `tools\run-release.ps1` records. `None` means it was never known, which is
    /// not the same as zero: a clean tree is a claim, an unknown is not.
    dirty: Option<u32>,
    /// when this binary was compiled, in unix seconds
    built_at: u64,
    /// sha256 of the running file, lowercase hex
    exe_sha256: String,
    /// that file's size, so a hash is never quoted without its subject
    exe_bytes: u64,
}

/// The identity is read once: the file this process runs from is not going to change
/// underneath it, and hashing a 38 MB exe is not something a settings panel should pay
/// for twice. A failure is remembered too — retrying cannot fix a missing exe.
static EXE_IDENTITY: std::sync::OnceLock<Result<(String, u64), String>> =
    std::sync::OnceLock::new();

fn exe_identity() -> &'static Result<(String, u64), String> {
    EXE_IDENTITY.get_or_init(|| {
        use sha2::Digest;
        let path = std::env::current_exe()
            .map_err(|e| format!("this process cannot say which file it is: {e}"))?;
        let mut file = std::fs::File::open(&path)
            .map_err(|e| format!("could not read {}: {e}", path.display()))?;
        let mut hasher = sha2::Sha256::new();
        let mut buf = vec![0u8; 1 << 20];
        let mut total: u64 = 0;
        loop {
            let n = std::io::Read::read(&mut file, &mut buf)
                .map_err(|e| format!("could not read {}: {e}", path.display()))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            total += n as u64;
        }
        Ok((format!("{:x}", hasher.finalize()), total))
    })
}

/// `build.rs` leaves `GOON_GIT_DIRTY` empty when git could not be asked, and empty is
/// not zero: claiming a clean tree is a claim that has to be earned (#80).
fn parse_dirty(raw: &str) -> Option<u32> {
    if raw.is_empty() {
        None
    } else {
        raw.parse().ok()
    }
}

#[tauri::command]
fn build_info() -> Result<BuildInfo, String> {
    let (sha, bytes) = match exe_identity() {
        Ok(v) => v.clone(),
        Err(e) => return Err(e.clone()),
    };
    Ok(BuildInfo {
        version: env!("CARGO_PKG_VERSION"),
        commit: env!("GOON_GIT_COMMIT"),
        dirty: parse_dirty(env!("GOON_GIT_DIRTY")),
        built_at: env!("GOON_BUILT_AT").parse().unwrap_or(0),
        exe_sha256: sha,
        exe_bytes: bytes,
    })
}

#[cfg(test)]
mod build_identity_tests {
    use super::*;
    use crate::gitstamp::{diff_from_head, head_short};
    use std::process::Command;

    /// The shape has to hold whatever the tree looked like at build time, because a
    /// report pastes this string into a card and a wrong one is worse than none. What
    /// git answered is not checkable here (the test exe is not the app exe), so this
    /// checks the shape and that the exe really was read.
    #[test]
    fn a_build_can_name_its_own_bytes() {
        let info = build_info().expect("this test runs from a file that can be hashed");
        assert_eq!(info.exe_sha256.len(), 64, "sha256 as hex is 64 chars");
        assert!(info.exe_sha256.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(
            info.exe_bytes > 0,
            "a file with no size cannot be identified"
        );
        let c = info.commit;
        assert!(
            c.is_empty() || (c.len() >= 7 && c.bytes().all(|b| b.is_ascii_hexdigit())),
            "commit {c:?} is neither empty nor a hex sha prefix"
        );
        // 2023-11-14: anything older than that means build.rs did not write a time.
        assert!(
            info.built_at > 1_700_000_000,
            "built_at {} is not a plausible time",
            info.built_at
        );
    }

    #[test]
    fn an_unknown_dirty_count_stays_unknown() {
        assert_eq!(
            parse_dirty(""),
            None,
            "git could not be asked: not a clean tree"
        );
        assert_eq!(parse_dirty("0"), Some(0), "a real zero is a clean tree");
        assert_eq!(parse_dirty("3"), Some(3));
        assert_eq!(
            parse_dirty("not a number"),
            None,
            "junk is unknown, not zero"
        );
    }

    /// The count is a claim about a repository, so it is measured against one rather
    /// than against a fixture. This is the #80 rule applied to the tool itself: the
    /// number a report pastes has to have been shown to move when the tree moves.
    ///
    /// It runs in a throwaway folder the scratch guard removes (`%TEMP%\goon-gitstamp-*`),
    /// never in this checkout, and it is the reason `build.rs` includes this file instead
    /// of keeping its own copy: two implementations of a count is two numbers.
    #[test]
    fn the_dirty_count_follows_a_real_repository() {
        let dir = Scratch::new("goon", "gitstamp");
        git(dir.path(), &["init", "-q"]);
        std::fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        git(dir.path(), &["add", "a.txt"]);
        git(
            dir.path(),
            &[
                "-c",
                "user.name=goon-probe",
                "-c",
                "user.email=probe@invalid",
                "commit",
                "-q",
                "-m",
                "one",
            ],
        );

        let head = head_short(dir.path()).expect("a repository with a commit has a HEAD");
        assert!(
            head.len() >= 7 && head.bytes().all(|b| b.is_ascii_hexdigit()),
            "HEAD {head:?} is neither empty nor a short sha"
        );
        assert_eq!(
            diff_from_head(dir.path()),
            Some(0),
            "a tree that matches its commit is clean, and the count says so"
        );

        std::fs::write(dir.path().join("a.txt"), "two\n").unwrap();
        assert_eq!(
            diff_from_head(dir.path()),
            Some(1),
            "one edited tracked file is one difference from the commit"
        );

        // The distinction the card leans on: a file sitting in the folder untracked is
        // not a tree that disagrees with its commit, so the sha still names that commit.
        // This checkout's own probe tool is untracked for exactly this reason.
        std::fs::write(dir.path().join("new.txt"), "untracked\n").unwrap();
        assert_eq!(
            diff_from_head(dir.path()),
            Some(1),
            "an untracked file is untidy, not a tree that disagrees with its commit"
        );

        git(dir.path(), &["add", "new.txt"]);
        assert_eq!(
            diff_from_head(dir.path()),
            Some(2),
            "once a new file is in the index it is part of what differs from the commit"
        );
    }

    /// Runs git in `dir` and says so loudly when git is not there to be asked — a
    /// machine without git cannot measure this, and a silent skip would report green
    /// for a check that never ran (invariant 42).
    fn git(dir: &std::path::Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .unwrap_or_else(|e| {
                panic!("git is not runnable ({e}), so the dirty count cannot be measured")
            });
        if !out.status.success() {
            panic!(
                "git {args:?} in {} failed: {}",
                dir.display(),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        String::from_utf8_lossy(&out.stdout).to_string()
    }
}

#[tauri::command]
fn list_volumes() -> Vec<goon_locator::Volume> {
    goon_locator::volumes()
}

// ---------- #66 one-click browser pairing ----------

/// What one click did, in the app's own words: the offer's address, and the
/// system's answer about opening it in a browser.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PairOfferStatus {
    /// `http://127.0.0.1:<port>/pair/<code>`. The UI does not print it — the
    /// card's rule is that the offer is spent, not displayed. It comes back
    /// because a probe has to be able to ask for it, and because a person whose
    /// browser did not open can paste the address themselves.
    url: String,
    /// Whether the system took the address at all.
    opened: bool,
    /// Its answer when it did not. `ShellExecuteW`'s own rule is that an answer
    /// greater than 32 means it worked, so a number here is that API's failure
    /// code reported as a number — not a cause this app invented (invariant 42).
    /// Empty when it opened.
    system: String,
}

/// Hand an address to the OS to open in the person's browser.
///
/// Declared by hand, the way `panic_mods_down` declares `GetAsyncKeyState`,
/// rather than widening the `windows` crate's feature list for one call.
#[cfg(windows)]
fn open_in_browser(url: &str) -> (bool, String) {
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: *mut core::ffi::c_void,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show_cmd: i32,
        ) -> isize;
    }
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let verb = wide("open");
    let target = wide(url);
    let answer = unsafe {
        ShellExecuteW(
            core::ptr::null_mut(),
            verb.as_ptr(),
            target.as_ptr(),
            core::ptr::null(),
            core::ptr::null(),
            1, // SW_SHOWNORMAL
        )
    };
    if answer > 32 {
        (true, String::new())
    } else {
        (false, format!("the system answered {answer}"))
    }
}

#[cfg(not(windows))]
fn open_in_browser(_url: &str) -> (bool, String) {
    // There is no OS hand-off compiled into this build, and the card's fallback
    // (paste the port + token) still works, so the answer is "I did not open
    // anything" plus the route that does.
    (
        false,
        "this build cannot open a browser — paste the port and token instead".into(),
    )
}

/// One click: mint a single-use offer and hand its address to the OS.
///
/// The command takes **no URL**. The only address it can open is the one
/// `Pairing::mint` just built on the app's own loopback port, and that is the
/// whole reason for the missing argument: a command that accepted one would turn
/// "open a browser" into "open whatever the page says".
///
/// `async` for the reason #22 measured — a plain command runs on the thread that
/// owns the event loop, and waiting on the OS to launch another program is no
/// work for that thread to take.
#[tauri::command]
async fn pair_browser(state: tauri::State<'_, AppState>) -> Result<PairOfferStatus, String> {
    let info = state
        .companion
        .as_ref()
        .ok_or("the companion API is off this run — clipping is off too")?;
    let pairing = state
        .pairing
        .as_ref()
        .ok_or("the companion API is off this run — clipping is off too")?;
    let offer = pairing.mint(info.port)?;
    let (opened, system) = open_in_browser(&offer.url);
    Ok(PairOfferStatus {
        url: offer.url,
        opened,
        system,
    })
}

// ---------- vault lifecycle ----------

#[tauri::command]
fn create_vault(
    state: tauri::State<'_, AppState>,
    dir: String,
    passphrase: String,
) -> Result<(), String> {
    if passphrase.trim().is_empty() {
        return Err("passphrase must not be empty".into());
    }
    let path = PathBuf::from(&dir);
    if path.as_os_str().is_empty() {
        return Err("choose a vault folder first".into());
    }
    let key = goon_vault::create_keyfile(&path, &passphrase).map_err(err)?;
    let conn = goon_vault::open_db(&path, &key).map_err(err)?;
    goon_core::db::init_schema(&conn).map_err(err)?;

    if let Some(pointer) = goon_locator::make_pointer(&path) {
        let _ = goon_locator::save(&state.exe_dir, &pointer);
    }

    let mut inner = state.inner.lock().unwrap();
    inner.vault_root = Some(path);
    inner.opened = Some(OpenedVault { conn, _key: key });
    inner.vault_gen.fetch_add(1, Ordering::SeqCst);
    state.locked.store(false, Ordering::SeqCst);
    drop(inner);
    start_media_stream(&state);
    // #134: same rule as `unlock` — a vault this app has just opened is the only state in which an
    // MCP pointer file may exist.
    mcp_pointer::refresh(&state);
    Ok(())
}

#[tauri::command]
fn attach_vault(state: tauri::State<'_, AppState>, dir: String) -> Result<(), String> {
    let path = PathBuf::from(dir);
    if !goon_vault::is_vault_dir(&path) {
        return Err("that folder is not a goonflow vault".into());
    }
    if let Some(pointer) = goon_locator::make_pointer(&path) {
        let _ = goon_locator::save(&state.exe_dir, &pointer);
    }
    state.inner.lock().unwrap().vault_root = Some(path);
    Ok(())
}

#[tauri::command]
fn unlock(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    passphrase: String,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let root = inner.vault_root.clone().ok_or("no vault folder attached")?;
    let key = goon_vault::open_keyfile(&root, &passphrase).map_err(err)?;
    let conn = goon_vault::open_db(&root, &key).map_err(err)?;
    goon_core::db::init_schema(&conn).map_err(err)?;
    // #23: this vault may carry its own panic key next to the default.
    let stored = goon_core::db::get_meta(&conn, "panic_hotkey");
    inner.opened = Some(OpenedVault { conn, _key: key });
    inner.vault_gen.fetch_add(1, Ordering::SeqCst);
    state.locked.store(false, Ordering::SeqCst);
    drop(inner);
    register_panic_keys(&app, stored.as_deref());
    start_media_stream(&state);
    // #134: the vault is open, so this is the moment an MCP pointer file may exist.
    mcp_pointer::refresh(&state);
    Ok(())
}

#[tauri::command]
fn lock(state: tauri::State<'_, AppState>, app: tauri::AppHandle) {
    let scrub = scrub_on_lock_flag(&state.core);
    // #75: the folder has to be read before the vault closes; its location lives in the
    // encrypted database, and a scrub that cannot name the folder cannot clear it.
    let media = media_dir_of(&state.core);
    lock_core(&state.core, &state.locked, &app);
    if scrub {
        do_scrub(&app, media.as_deref());
    }
}

/// #44: tell the webview that nothing decrypted may be kept any more. The viewer
/// caches full-res media in RAM while the vault is unlocked, and the panic hotkey
/// locks it without any frontend call, so waiting for the next poll would leave
/// seconds of decrypted bytes in the page. `app_status.generation` is the belt to
/// this brace: an event can be missed by a hidden or reloading webview, a changed
/// counter cannot.
fn end_vault_session(app: &tauri::AppHandle) {
    use tauri::{Emitter, Manager};
    // #79: the media stream is part of the session, not a service: torn down on
    // the same one path that wipes the media cache, so a locked vault has
    // nothing reachable — no cache, no port, no key. (Binding happens in
    // `create_vault`/`unlock`; this is the only place that tears down.)
    if let Some(state) = app.try_state::<AppState>() {
        if let Some(session) = state.media.lock().unwrap().take() {
            session.stop();
        }
        // #134: the MCP pointer file is part of the session in the same way the media stream is —
        // a live door into decrypted bytes, torn down on this one path so no lock route can leave
        // it behind. The panic tap, the hold-erase, the Lock button and "Forget pointer" all end
        // the session here, and none of them has a second way out.
        mcp_pointer::clear_for(&state);
    }
    // #22: a second window is another page, and a page holds its own decrypted bytes. The
    // event is the polite way to tell it; a window that is hidden may not run its handler
    // before the bytes matter, so the page itself goes away as well. The configured window
    // stays — the measured lock and panic flows (panic-tap-test, close-exit-test) are
    // written against it, and it wipes its own cache the way they checked.
    let gone = close_extra_windows(app);
    if gone > 0 {
        eprintln!("vault session ended: closed {gone} extra window(s)");
    }
    let _ = app.emit("vault-session-ended", ());
}

// ---------- windows (#22): more than one window on one vault ----------
//
// One process, so one vault core, one job queue, one companion port: an extra window is
// another *view*. It shares everything the first window has and holds only what a view holds
// — its own scroll, filter, selection and media cache, which live in its own page (this app
// keeps no view state in a file or in localStorage, so two pages cannot clobber each other).
//
// What follows from that: anything that hides, clears or re-titles "the window" has to reach
// **every** window. A second window left visible after a panic tap is the deniability design
// undone, and a second window left open on a locked vault is decrypted bytes in a page nobody
// is looking at. So the panic, lock, nuke and chrome paths below work on this list and never
// on the label "main".

/// Every webview window the app has, ordered so the one the config created sorts first.
fn app_windows(app: &tauri::AppHandle) -> Vec<tauri::WebviewWindow> {
    use tauri::Manager;
    let mut ws: Vec<tauri::WebviewWindow> = app.webview_windows().values().cloned().collect();
    ws.sort_by(|a, b| a.label().cmp(b.label()));
    ws
}

/// Closes every window but the configured one and says how many went. This is the only place
/// that decides a window may be closed on the vault's behalf, and `end_vault_session` is the
/// only caller — the one lock/nuke path, so no lock route can leave a page behind.
///
/// The configured window stays: the measured lock and panic flows (`panic-tap-test.ps1`,
/// `close-exit-test.ps1`) are written against it, and it wipes its own media cache when the
/// session ends. An extra window goes away with the session because the `vault-session-ended`
/// event is only trustworthy to a page that is awake, and a hidden page may not run its
/// handler before the bytes matter.
///
/// One edge: if the user has already closed the configured window, closing every remaining one
/// would quit the app on a lock. So then a window the person can **see** is reloaded instead —
/// a new page, so the old page's decrypted objects go with it, and it lands on the lock screen
/// like any other window on a locked vault — and only a hidden one is closed. Which of the two
/// happened is printed, and `tools/multiwindow-probe.js` measures both.
fn close_extra_windows(app: &tauri::AppHandle) -> usize {
    let ws = app_windows(app);
    let has_main = ws.iter().any(|w| w.label() == "main");
    let mut gone = 0;
    for w in ws {
        if w.label() == "main" {
            continue;
        }
        if !has_main && w.is_visible().unwrap_or(false) {
            match w.eval("location.reload()") {
                Ok(_) => {
                    eprintln!(
                        "window {}: reloaded on lock — no configured window left to keep",
                        w.label()
                    );
                    continue;
                }
                Err(e) => eprintln!(
                    "window {}: reload refused ({}), closing it instead",
                    w.label(),
                    e
                ),
            }
        }
        if w.close().is_ok() {
            gone += 1;
        } else {
            eprintln!("window {}: close refused", w.label());
        }
    }
    gone
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MonitorRef {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct WindowInfo {
    label: String,
    title: String,
    visible: bool,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    /// the screen this window answers as being on, as the OS reported it
    monitor: Option<MonitorRef>,
    /// false when the OS refused to say where the window is: a window in an unknown
    /// place is a fact the caller can act on, not a failure to report
    placed: bool,
}

fn window_info(w: &tauri::WebviewWindow) -> WindowInfo {
    let monitor = w.current_monitor().ok().flatten().map(|m| MonitorRef {
        x: m.position().x,
        y: m.position().y,
        width: m.size().width,
        height: m.size().height,
    });
    WindowInfo {
        label: w.label().to_string(),
        title: w.title().unwrap_or_default(),
        visible: w.is_visible().unwrap_or(false),
        x: w.outer_position().map(|p| p.x).unwrap_or(0),
        y: w.outer_position().map(|p| p.y).unwrap_or(0),
        width: w.outer_size().map(|s| s.width).unwrap_or(0),
        height: w.outer_size().map(|s| s.height).unwrap_or(0),
        monitor,
        placed: w.outer_position().is_ok(),
    }
}

/// The next free label. `main` is the config window; extras are `flow-2`, `flow-3`, …
fn next_window_label(app: &tauri::AppHandle) -> String {
    use std::collections::HashSet;
    use tauri::Manager;
    let taken: HashSet<String> = app.webview_windows().keys().cloned().collect();
    let mut n = 2usize;
    loop {
        let label = format!("flow-{n}");
        if !taken.contains(&label) {
            return label;
        }
        n += 1;
    }
}

/// The window to place the next one relative to: the focused one if the OS will say which
/// that is, otherwise the first window the app has.
fn placement_anchor(app: &tauri::AppHandle) -> Option<tauri::WebviewWindow> {
    let ws = app_windows(app);
    ws.iter()
        .find(|w| w.is_focused().unwrap_or(false))
        .or_else(|| ws.first())
        .cloned()
}

/// Open another window on the same vault core.
///
/// Where it lands, in the order tried: the screen **after** the one holding the anchor
/// window, wrapping round — that is the card's case, browsing on the second monitor; then a
/// cascade step from the anchor's own position, for a single-screen box; then nowhere, which
/// lets the OS place it and reports `placed: false` rather than pretending it worked.
///
/// Not on the event-loop thread — the caller decides where it runs, and that is load-bearing:
/// see the note on the `open_window` command below and on the single-instance callback in `run`.
fn open_extra_window(app: &tauri::AppHandle, title: String) -> Result<WindowInfo, String> {
    use tauri::Manager;
    let anchor = placement_anchor(app);
    let label = next_window_label(app);

    // Same size as the window that asked, so a second screen gets the same working area.
    // No clamping here: the OS decides what fits, and `list_windows` reports what it gave.
    let (w0, h0) = anchor
        .as_ref()
        .and_then(|w| w.inner_size().ok())
        .map(|s| (s.width as f64, s.height as f64))
        .unwrap_or((1180.0, 760.0));

    let mut spot: Option<(f64, f64)> = None;
    let mut screen = false;
    if let Some(a) = anchor.as_ref() {
        let monitors = a.available_monitors().unwrap_or_default();
        let here = a.current_monitor().ok().flatten();
        if let Some(cur) = &here {
            if monitors.len() > 1 {
                let idx = monitors
                    .iter()
                    .position(|m| m.position() == cur.position() && m.size() == cur.size())
                    .unwrap_or(0);
                let next = &monitors[(idx + 1) % monitors.len()];
                spot = Some((
                    next.position().x as f64 + 40.0,
                    next.position().y as f64 + 40.0,
                ));
                screen = true;
            } else if let Ok(p) = a.outer_position() {
                // One screen: a cascade step, so the new window is not exactly on top of the
                // one that asked and the user can see both.
                spot = Some((p.x as f64 + 60.0, p.y as f64 + 60.0));
            }
        }
    }

    let built = {
        let mut b = tauri::WebviewWindowBuilder::new(
            app,
            &label,
            tauri::WebviewUrl::App("index.html".into()),
        )
        .title(title)
        .inner_size(w0, h0)
        .min_inner_size(900.0, 520.0)
        .resizable(true)
        .visible(true);
        if let Some((x, y)) = spot {
            b = b.position(x, y);
        }
        // #101: a window opened later shares the profile the first one was given. Left
        // to itself tauri would root it at the app's local-data folder, so a second
        // window would browse a *different* profile than the one the app says it uses —
        // and the scrub, which clears every window's session, would clear a folder no
        // window is browsing.
        if let Some(st) = app.try_state::<AppState>() {
            if let Some(dir) = st.web_data_dir.as_ref() {
                b = b.data_directory(dir.clone());
            }
        }
        b.build()
    };
    let w = built.map_err(err)?;
    let mut info = window_info(&w);
    // `placed` is the honest answer: the OS told us where the window is, and (if it did)
    // whether we knew which screen that was.
    info.placed = info.placed && (screen || spot.is_some());
    eprintln!(
        "window {}: opened on {},{} {}x{} (screen={}, asked-by={:?})",
        label,
        info.x,
        info.y,
        info.width,
        info.height,
        screen,
        anchor.as_ref().map(|a| a.label().to_string())
    );
    Ok(info)
}

/// The *Window button's command. `async` is load-bearing, not style: a plain (non-async)
/// command runs on the thread that owns the event loop, and building a window from there
/// waits on that same loop — measured on the first #22 run, `open_window` left the app
/// answering nothing afterwards (the next command from the page, `list_windows`, got no
/// answer in 8 s) and the new window's page never left `about:blank` (`readyState: complete`,
/// body 0 bytes). Off the main thread it works, which is why the other two window commands
/// are async too, and why the single-instance callback hands the build to a worker thread.
#[tauri::command]
async fn open_window(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
) -> Result<WindowInfo, String> {
    open_extra_window(
        &app,
        read_chrome(&state.exe_dir).unwrap_or_else(|| "Flow".to_string()),
    )
}

/// Every window the app has, in the same order `app_windows` gives. The UI shows what is
/// open; a probe measures it. Async for the same reason as `open_window`: the position and
/// monitor of a window is something the event loop has to answer.
#[tauri::command]
async fn list_windows(app: tauri::AppHandle) -> Vec<WindowInfo> {
    app_windows(&app).iter().map(window_info).collect()
}

/// Close one window by label. The vault does not care which window is looking; this is the
/// only window-closing command, and `close_extra_windows` is the only automatic one.
///
/// It answers **how many windows it asked to close**, which is the only number this call can
/// know: the close is a request, so a `list_windows` taken immediately after can still count the
/// window on its way out (measured: `close_window` on `flow-2` answered 2, the count still
/// holding it, while a second later the app had one window). Whoever asked re-reads
/// `list_windows` for what is open now.
#[tauri::command]
async fn close_window(app: tauri::AppHandle, label: String) -> Result<usize, String> {
    use tauri::Manager;
    let w = app
        .get_webview_window(&label)
        .ok_or_else(|| format!("no window named {label}"))?;
    w.close().map_err(err)?;
    Ok(1)
}

/// The lock half of #23 lives here so the panic hotkey and the Lock button
/// do exactly the same thing: every job stops, the vault closes, the data
/// key is zeroized.
fn lock_core(core: &Core, locked: &AtomicBool, app: &tauri::AppHandle) {
    core.jobs.cancel_all(); // imports/fetches must stop, not just hide
    core.queue.clear(); // drop lane timing history too
    {
        let mut inner = core.inner.lock().unwrap();
        inner.opened = None; // drops conn (checkpoint) + zeroizes data key
        inner.vault_gen.fetch_add(1, Ordering::SeqCst);
    }
    locked.store(true, Ordering::SeqCst);
    end_vault_session(app);
}

// ---------- scrubber (#23): OS-side traces, never vault contents ----------

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
struct ScrubReport {
    /// our WebView2 profile's cookies/cache/localStorage
    webview_cleared: bool,
    /// Windows Explorer thumbnail caches (they can hold game/media previews)
    thumbcache_removed: usize,
    thumbcache_locked: usize,
    /// #75: Explorer's own thumbnail database inside the folder this vault's plain media
    /// files live in — a copy of what the user looked at, written next to the originals
    media_folder_thumbs: usize,
}

fn scrub_on_lock_flag(core: &Core) -> bool {
    let inner = core.inner.lock().unwrap();
    inner
        .opened
        .as_ref()
        .and_then(|o| goon_core::db::get_meta(&o.conn, "scrub_on_lock"))
        .is_some_and(|v| v == "1")
}

/// Delete `thumbcache_*.db` in `dir`, count removed vs locked-by-Explorer.
/// Nothing else in that folder is touched.
fn scrub_cache_dir(dir: &Path) -> (usize, usize) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return (0, 0);
    };
    let (mut gone, mut busy) = (0usize, 0usize);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name.starts_with("thumbcache_") && name.ends_with(".db") {
            if std::fs::remove_file(e.path()).is_ok() {
                gone += 1;
            } else {
                busy += 1;
            }
        }
    }
    (gone, busy)
}

/// #75: Explorer writes a `Thumbs.db` into a folder it has shown, and a folder of decrypted
/// clips is exactly the folder it has shown. It is Explorer's file, holding a copy of what
/// the user looked at, and it sits in the subfolder this application owns — so the scrub
/// removes that one name and nothing else, the same way [`scrub_cache_dir`] removes only
/// `thumbcache_*.db`. The originals are not the scrub's to delete: the vault's rows name
/// them, and only Nuke destroys them.
fn scrub_media_dir(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut gone = 0usize;
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        if name == "thumbs.db" && std::fs::remove_file(e.path()).is_ok() {
            gone += 1;
        }
    }
    gone
}

fn do_scrub(app: &tauri::AppHandle, media_dir: Option<&Path>) -> ScrubReport {
    let mut r = ScrubReport::default();
    // Every window answers for the same WebView2 profile, so this is one clearing repeated
    // per view — and it has to be repeated, because "main" is not the only window any more
    // (#22) and a window the app never cleared is a window still holding cookies.
    let ws = app_windows(app);
    r.webview_cleared = !ws.is_empty() && ws.iter().all(|w| w.clear_all_browsing_data().is_ok());
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let explorer = Path::new(&local)
            .join("Microsoft")
            .join("Windows")
            .join("Explorer");
        let (gone, busy) = scrub_cache_dir(&explorer);
        r.thumbcache_removed = gone;
        r.thumbcache_locked = busy;
    }
    // #75: the folder the user picked is outside every cache the two rows above reach, and
    // what was open from it left a trace inside it. The session itself — the loopback port
    // and its disk grants — is torn down by `end_vault_session`, which is the one path all
    // of lock, panic and nuke already go through, so there is nothing reachable here; what
    // is left to clear is the thumbnail database Explorer wrote next to the files.
    if let Some(dir) = media_dir {
        r.media_folder_thumbs = scrub_media_dir(dir);
    }
    r
}

#[tauri::command]
fn scrub_now(app: tauri::AppHandle) -> ScrubReport {
    use tauri::Manager;
    // The state is there for as long as the process is; `try_state` rather than `state`
    // because a scrub is the one thing that must still answer during teardown.
    let media = app
        .try_state::<AppState>()
        .and_then(|st| media_dir_of(&st.core));
    do_scrub(&app, media.as_deref())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ScrubSettings {
    scrub_on_lock: bool,
}

#[tauri::command]
fn get_scrub_settings(state: tauri::State<'_, AppState>) -> Result<ScrubSettings, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(ScrubSettings {
        scrub_on_lock: goon_core::db::get_meta(&opened.conn, "scrub_on_lock").as_deref()
            == Some("1"),
    })
}

#[tauri::command]
fn set_scrub_on_lock(state: tauri::State<'_, AppState>, on: bool) -> Result<ScrubSettings, String> {
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::set_meta(
        &opened.conn,
        "scrub_on_lock",
        if on { Some("1") } else { None },
    )
    .map_err(err)?;
    Ok(ScrubSettings { scrub_on_lock: on })
}

// ---------- playback (#108) ----------
//
// How a clip plays was written into the markup and nowhere else. Three switches, kept with the
// vault like every other setting, are the whole of it: the viewer reads them when it builds the
// `<video>`, so what a person chooses survives a restart instead of being re-decided by code.

#[derive(Serialize, Clone, Copy, Debug)]
#[serde(rename_all = "camelCase")]
struct PlaybackSettings {
    loop_video: bool,
    show_controls: bool,
    muted: bool,
}

/// What a vault that was never asked plays like: `loop` and `show controls` are what the viewer's
/// markup already did, and a clip nobody can hear is nobody's request.
const PLAYBACK_DEFAULTS: PlaybackSettings = PlaybackSettings {
    loop_video: true,
    show_controls: true,
    muted: false,
};

/// A switch is stored as `1`/`0`, not as present/absent: a switch whose default is **on** has to
/// be able to say *off* and have that survive, which a "no row means off" scheme cannot do.
fn meta_switch(conn: &Connection, key: &str, default: bool) -> bool {
    match goon_core::db::get_meta(conn, key) {
        Some(v) => v == "1",
        None => default,
    }
}

fn read_playback(conn: &Connection) -> PlaybackSettings {
    PlaybackSettings {
        loop_video: meta_switch(conn, "playback.loop", PLAYBACK_DEFAULTS.loop_video),
        show_controls: meta_switch(conn, "playback.controls", PLAYBACK_DEFAULTS.show_controls),
        muted: meta_switch(conn, "playback.muted", PLAYBACK_DEFAULTS.muted),
    }
}

fn write_playback(conn: &Connection, want: PlaybackSettings) -> rusqlite::Result<()> {
    for (key, on) in [
        ("playback.loop", want.loop_video),
        ("playback.controls", want.show_controls),
        ("playback.muted", want.muted),
    ] {
        goon_core::db::set_meta(conn, key, Some(if on { "1" } else { "0" }))?;
    }
    Ok(())
}

#[tauri::command]
fn get_playback_settings(state: tauri::State<'_, AppState>) -> Result<PlaybackSettings, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(read_playback(&opened.conn))
}

/// Writes all three and answers with what the vault holds, read back through the same function a
/// later open uses — so the panel cannot end up showing a value the vault never agreed to.
#[tauri::command]
fn set_playback_settings(
    state: tauri::State<'_, AppState>,
    loop_video: bool,
    show_controls: bool,
    muted: bool,
) -> Result<PlaybackSettings, String> {
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    write_playback(
        &opened.conn,
        PlaybackSettings {
            loop_video,
            show_controls,
            muted,
        },
    )
    .map_err(err)?;
    Ok(read_playback(&opened.conn))
}

// ---------- media on disk (#75 + #102) ----------
//
// The ruling of 2026-12-31: bytes go in the vault, **and on disk** for games and animated
// content over a size the user sets, in a folder the user picks, with the default stated.
// That is two settings — the folder (#102, the door) and the size (#75, the rule) — and
// both live here and in SettingsPanel, on the same two-command pattern every other setting
// in this file uses. Where a row actually lands is decided inside `goon_core::media` at
// store time, not by a parameter every caller has to remember; this half reads the two
// numbers, writes the two numbers, and says what the rule has done to this vault.

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaStoreSettings {
    /// the folder the user picked; empty means the feature is off and every row stays in
    /// the vault, which is the ruling's "folder empty means everything stays" sentence
    folder: String,
    /// the one folder name inside it this application writes in — the user's own files next
    /// door are never ours to touch, and the screen has to be able to say which part is ours
    subfolder: &'static str,
    /// MB: a game clip or an animated original bigger than this goes to that folder
    threshold_mb: i64,
    /// the number used when the vault says nothing, printed rather than inferred from an
    /// empty box, because the ruling asks for the default to be **stated**
    default_threshold_mb: i64,
    /// and what the rule has done: rows and bytes living outside the vault right now
    on_disk_rows: i64,
    on_disk_bytes: i64,
}

/// Read the settings and the usage back through one function, so the screen can never show
/// a number the vault did not agree to — the same reason `read_playback` exists.
fn read_media_store(conn: &Connection) -> MediaStoreSettings {
    let (rows, bytes) = goon_core::media::disk_usage(conn);
    let (folder, threshold_mb) = match goon_core::media::DiskStore::from_conn(conn) {
        Some(s) => (
            s.folder().display().to_string(),
            (s.threshold() / (1024 * 1024)) as i64,
        ),
        None => (String::new(), goon_core::media::DEFAULT_SPILL_MB),
    };
    MediaStoreSettings {
        folder,
        subfolder: goon_core::media::MEDIA_SUBFOLDER,
        threshold_mb,
        default_threshold_mb: goon_core::media::DEFAULT_SPILL_MB,
        on_disk_rows: rows,
        on_disk_bytes: bytes,
    }
}

#[tauri::command]
fn get_media_store_settings(
    state: tauri::State<'_, AppState>,
) -> Result<MediaStoreSettings, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(read_media_store(&opened.conn))
}

/// The folder, set or cleared. A picked folder is made now, so the screen can name where
/// the files go before the first one is written, and a folder that cannot be created is
/// refused in its own words instead of quietly left unset.
///
/// The sweep belongs here too: files sitting in our folder that no row names are decrypted
/// content nothing can show — the residue of a store that died between the file and the
/// row — and this is a moment where the vault is open and the question can be asked.
#[tauri::command]
fn set_media_store_folder(
    state: tauri::State<'_, AppState>,
    folder: Option<String>,
) -> Result<MediaStoreSettings, String> {
    let want = folder
        .map(|f| f.trim().to_string())
        .filter(|f| !f.is_empty());
    if let Some(f) = &want {
        let dir = Path::new(f).join(goon_core::media::MEDIA_SUBFOLDER);
        std::fs::create_dir_all(&dir).map_err(|e| format!("that folder cannot be used: {e}"))?;
    }
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::set_meta(&opened.conn, "media.folder", want.as_deref()).map_err(err)?;
    if let Some(store) = goon_core::media::DiskStore::from_conn(&opened.conn) {
        let gone = store.sweep_orphans(&opened.conn);
        if gone > 0 {
            eprintln!("media folder: removed {gone} file(s) no row names");
        }
    }
    Ok(read_media_store(&opened.conn))
}

/// The size, in MB. Zero is refused rather than honoured: at 0 every non-empty row would be
/// a file, which is not a size anyone set. An unset box answers
/// [`goon_core::media::DEFAULT_SPILL_MB`] from the read side, which is the number the panel
/// prints.
#[tauri::command]
fn set_media_store_threshold(
    state: tauri::State<'_, AppState>,
    mb: i64,
) -> Result<MediaStoreSettings, String> {
    if mb < 1 {
        return Err("the size has to be at least 1 MB".into());
    }
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::set_meta(&opened.conn, "media.threshold_mb", Some(&mb.to_string()))
        .map_err(err)?;
    Ok(read_media_store(&opened.conn))
}

/// The folder this vault keeps its plain files in, read while the connection is open.
/// Every caller that needs it after the vault closes is too late: the location lives in
/// the encrypted database, and once the key is gone nothing can ask for it.
fn media_dir_of(core: &Core) -> Option<PathBuf> {
    let inner = core.inner.lock().unwrap();
    inner
        .opened
        .as_ref()
        .and_then(|o| goon_core::media::DiskStore::from_conn(&o.conn))
        .map(|s| s.dir().to_path_buf())
}

/// #75: destroy the folder the vault's plain files live in, through the vault's own shred.
///
/// A file-class row holds **decrypted** bytes no key can reach — that is what makes the
/// file playable by anything on the machine — so emptying the vault folder does not empty
/// the vault's content. This is `goon_vault::shred_tree`, the same overwrite-then-delete
/// `nuke` runs, because the rule in `docs/DEVELOPMENT.md` is that nuke has one path and two
/// implementations of an erase are two things that can drift apart.
///
/// The store is read from the vault **before** its connection closes, and the caller runs
/// this after the keyfile is shredded: an interrupted erase can then leave files whose
/// vault can never be read again, which is a smaller loss than leaving the key alive.
fn erase_media_folder(store: &goon_core::media::DiskStore) -> Result<usize, String> {
    let dir = store.dir();
    let before = std::fs::read_dir(dir)
        .map(|rd| rd.flatten().count())
        .unwrap_or(0);
    goon_vault::shred_tree(dir)
        .map_err(|e| format!("the media folder could not be erased: {e}"))?;
    Ok(before)
}

/// The whole erase in one call: the vault folder, then this vault's plain files. Key first,
/// files second, so an interrupted erase can leave files whose vault can never be opened
/// again — the smaller loss next to a live key.
///
/// #75 made this a function instead of two lines inside `nuke_core` for one reason: the drill
/// has to prove **this** path. A file-class row holds decrypted bytes the key never touched,
/// and a drill that ran its own version of the erase would prove nothing about what Nuke
/// does. `nuke_core` and `run_nuke_drill` both come through here, and so does the test that
/// a file row is destroyed by the erase and a user's neighbouring file is not.
fn erase_everything(
    root: &Path,
    media: Option<&goon_core::media::DiskStore>,
) -> Result<(), String> {
    if root.is_dir() {
        goon_vault::nuke(root).map_err(err)?;
        let _ = std::fs::remove_dir_all(root);
    }
    if let Some(store) = media {
        erase_media_folder(store)?;
    }
    Ok(())
}

// ---------- deniability / decoy chrome (#27) ----------
//
// A plaintext `chrome.cfg` beside the exe may hold one line: a boring window
// title ("Flow Notes", "Sync Client", ...). It contains nothing sensitive —
// reading it when locked is fine — and covers the case where a renamed exe
// still shows a telltale title in the taskbar or an accidentally-unlocked
// window still shows the brand. Renaming the exe/folder itself already works
// (everything resolves relative to the exe), which we verified live.

fn chrome_path(exe_dir: &Path) -> PathBuf {
    exe_dir.join("chrome.cfg")
}

/// The stored decoy title, if any. Sanitized on read too, so a hand-edited
/// file can't smuggle control characters into a window title.
fn read_chrome(exe_dir: &Path) -> Option<String> {
    let raw = std::fs::read_to_string(chrome_path(exe_dir)).ok()?;
    sanitize_chrome(raw.lines().next()?)
}

fn sanitize_chrome(s: &str) -> Option<String> {
    let t: String = s.trim().chars().filter(|c| !c.is_control()).collect();
    if t.is_empty() || t.chars().count() > 64 {
        return None;
    }
    Some(t)
}

fn apply_chrome(app: &tauri::AppHandle, exe_dir: &Path) {
    // The tauri.conf default is already neutral ("Flow"); the decoy only
    // needs to be pushed when one is actually stored. Every window gets it —
    // a second window wearing the brand is the same tell (#27, #22).
    if let Some(title) = read_chrome(exe_dir) {
        let ws = app_windows(app);
        if ws.is_empty() {
            eprintln!("decoy chrome: no window yet, will retry at Ready");
            return;
        }
        for w in &ws {
            let r = w.set_title(&title);
            eprintln!(
                "decoy chrome: {:?} -> set_title {:?} on {}",
                title,
                r.is_ok(),
                w.label()
            );
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ChromeInfo {
    /// active decoy title (None = stock neutral "Flow")
    decoy: Option<String>,
}

#[tauri::command]
fn get_chrome(state: tauri::State<'_, AppState>) -> ChromeInfo {
    ChromeInfo {
        decoy: read_chrome(&state.exe_dir),
    }
}

/// Store (or clear) the decoy title and apply it to the live window
/// immediately. Works whether or not a vault is open — it is the lock
/// screen's chrome we are also dressing.
#[tauri::command]
fn set_chrome(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    title: Option<String>,
) -> Result<ChromeInfo, String> {
    let decoy = match title {
        Some(t) => Some(
            sanitize_chrome(&t)
                .ok_or("title is empty, all control characters, or over 64 chars")?,
        ),
        None => None,
    };
    let path = chrome_path(&state.exe_dir);
    match &decoy {
        Some(t) => std::fs::write(&path, format!("{t}\n")).map_err(err)?,
        None => {
            let _ = std::fs::remove_file(&path);
        }
    }
    // Push it to every window: a title the user just changed must not survive on the
    // window they are not looking at (#27, #22).
    let want = decoy.clone().unwrap_or_else(|| "Flow".to_string()); // the stock neutral title
    for w in app_windows(&app) {
        if let Err(e) = w.set_title(&want) {
            eprintln!("decoy chrome: {:?} refused on {}: {}", want, w.label(), e);
        }
    }
    Ok(ChromeInfo { decoy })
}

// ---------- panic hotkey (#23) ----------

/// Registered at every launch; a vault may add its own key on unlock.
pub const DEFAULT_PANIC_HOTKEY: &str = "CommandOrControl+Alt+L";

/// Hold this long and the vault is crypto-erased (DESIGN §4 escalation, D19).
pub const PANIC_HOLD_MS: u64 = 3000;

/// Physical key state via the OS (same mechanism global-hotkey itself uses
/// to synthesize release events). Escalation must NEVER fire on a lost
/// release event alone: the watcher verifies the shortcut's own modifiers
/// are still physically down at the deadline — whatever the stored panic
/// key happens to be (Ctrl+Alt+L default, or e.g. Alt+F12).
#[cfg(windows)]
fn panic_mods_down(mods: tauri_plugin_global_shortcut::Modifiers) -> bool {
    use tauri_plugin_global_shortcut::Modifiers;
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(virt_key: i32) -> i16;
    }
    let down = |vk: i32| unsafe { (GetAsyncKeyState(vk) as u16 & 0x8000) != 0 };
    if mods.contains(Modifiers::CONTROL) && !down(0x11) {
        return false;
    }
    if mods.contains(Modifiers::ALT) && !down(0x12) {
        return false;
    }
    if mods.contains(Modifiers::SHIFT) && !down(0x10) {
        return false;
    }
    if mods.contains(Modifiers::SUPER) && !(down(0x5B) || down(0x5C)) {
        return false;
    }
    true
}

#[cfg(not(windows))]
fn panic_mods_down(_mods: tauri_plugin_global_shortcut::Modifiers) -> bool {
    false // no reliable physical probe: never escalate, tap-only panic
}

/// Global hotkey state machine. Windows WM_HOTKEY auto-repeats while held
/// (many Pressed events) and global-hotkey synthesizes one Release per
/// Pressed (a storm on key-up), so the machine collapses both:
/// - first Pressed starts an episode + arms the 3 s escalation watcher
/// - Pressed repeats (episode live AND keys physically down) are ignored
/// - the first Release closes the episode = tap: Lock + hide (tap again
///   reveals the locked window); duplicate Releases fall through inert
/// - if the watcher escalated, the erase already ran; releases do nothing
///
/// A watcher only escalates if it is still the *current* episode when its
/// deadline lands (`panic_gen` matches): a stale watcher from an earlier
/// quick tap must never fire while a fresh hold is still under 3 s old.
fn panic_event(
    app: &tauri::AppHandle,
    pressed: bool,
    mods: tauri_plugin_global_shortcut::Modifiers,
) {
    use tauri::Manager;
    let state = app.state::<AppState>();
    if pressed {
        // auto-repeat while the episode is live AND keys physically down.
        // (episode live but keys up = lost release: start a fresh tap.)
        if state.panic_hold.load(Ordering::SeqCst) && panic_mods_down(mods) {
            return;
        }
        state.panic_hold.store(true, Ordering::SeqCst);
        let my_gen = state.panic_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let app2 = app.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(PANIC_HOLD_MS));
            let st = app2.state::<AppState>();
            // Escalate only if this watcher is still the live episode AND
            // the shortcut's modifiers are verifiably still held. A newer
            // tap bumps panic_gen, so a stale watcher (or a released-then-
            // repressed hold that is not yet 3 s old) can never nuke alone.
            if st.panic_gen.load(Ordering::SeqCst) == my_gen
                && st.panic_hold.load(Ordering::SeqCst)
                && panic_mods_down(mods)
            {
                eprintln!("panic hold: crypto-erasing vault");
                st.nuked.store(true, Ordering::SeqCst);
                st.panic_hold.store(false, Ordering::SeqCst);
                let _ = nuke_core(&st, None, &app2);
                // #75: `nuke_core` has already shredded the vault's media folder, and the
                // vault is closed by then, so there is no folder left to name here.
                do_scrub(&app2, None);
                for w in app_windows(&app2) {
                    let _ = w.hide();
                }
                st.hidden.store(true, Ordering::SeqCst);
            }
        });
        return;
    }

    // release: the first one of an episode (or of an erase) counts, the
    // duplicate storm from the OS poll threads is inert.
    if state.nuked.swap(false, Ordering::SeqCst) {
        state.panic_hold.store(false, Ordering::SeqCst);
        return; // already erased mid-hold; nothing left to do
    }
    if !state.panic_hold.swap(false, Ordering::SeqCst) {
        return; // no live episode = duplicate release
    }

    // tap behavior — every window, not just the one the config made (#22)
    let ws = app_windows(app);
    if state.hidden.load(Ordering::SeqCst) {
        eprintln!("panic tap: revealing {} window(s)", ws.len());
        for w in &ws {
            let _ = w.show();
        }
        if let Some(w) = ws.last() {
            let _ = w.set_focus();
        }
        state.hidden.store(false, Ordering::SeqCst);
    } else {
        eprintln!("panic tap: locking + hiding");
        let scrub = scrub_on_lock_flag(&state.core);
        let media = media_dir_of(&state.core);
        // lock_core ends the vault session, and that is what closes the extra windows: their
        // pages hold decrypted bytes, so they go away rather than wait for a poll.
        lock_core(&state.core, &state.locked, app);
        for w in app_windows(app) {
            let _ = w.hide();
        }
        state.hidden.store(true, Ordering::SeqCst);
        if scrub {
            do_scrub(app, media.as_deref());
        }
    }
}

fn register_panic_keys(app: &tauri::AppHandle, extra: Option<&str>) {
    use tauri::Manager;
    use tauri_plugin_global_shortcut::GlobalShortcutExt;
    let _ = app.global_shortcut().unregister_all();
    let mut fault: Option<String> = None;
    if let Err(e) = app.global_shortcut().register(DEFAULT_PANIC_HOTKEY) {
        eprintln!("panic hotkey {DEFAULT_PANIC_HOTKEY} unavailable: {e}");
        fault = Some(format!("{DEFAULT_PANIC_HOTKEY}: {e}"));
    }
    if let Some(hk) = extra.filter(|h| *h != DEFAULT_PANIC_HOTKEY) {
        if let Err(e) = app.global_shortcut().register(hk) {
            eprintln!("stored panic hotkey {hk} unavailable: {e}");
            fault = Some(format!("{hk}: {e}"));
        }
    }
    // #41: an unarmed panic key must be visible in the UI, not just in stderr.
    // Measured in the field: with a hidden instance already holding the
    // combination, the copy the user was actually looking at registered nothing
    // and said nothing about it.
    if let Some(st) = app.try_state::<AppState>() {
        *st.panic_fault.lock().unwrap() = fault;
    }
}

/// #41: is the panic key live right now, and if not, why. Works whether or not
/// a vault is open — this is about the process, not the vault.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PanicStatus {
    hotkey: String,
    armed: bool,
    fault: Option<String>,
}

#[tauri::command]
fn panic_status(state: tauri::State<'_, AppState>) -> PanicStatus {
    let stored = {
        let inner = state.inner.lock().unwrap();
        inner
            .opened
            .as_ref()
            .and_then(|o| goon_core::db::get_meta(&o.conn, "panic_hotkey"))
    };
    let fault = state.panic_fault.lock().unwrap().clone();
    PanicStatus {
        hotkey: stored.unwrap_or_else(|| DEFAULT_PANIC_HOTKEY.into()),
        armed: fault.is_none(),
        fault,
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PanicInfo {
    /// the key that works right now (stored one, else the default)
    hotkey: String,
    /// what the vault has stored (None = using the default)
    stored: Option<String>,
    /// when the last successful crypto-erase drill ran
    last_drill: Option<String>,
    /// #41: is the key actually registered in this process?
    armed: bool,
    /// #41: why it is not, when it isn't
    fault: Option<String>,
}

#[tauri::command]
fn panic_info(state: tauri::State<'_, AppState>) -> Result<PanicInfo, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let stored = goon_core::db::get_meta(&opened.conn, "panic_hotkey");
    let fault = state.panic_fault.lock().unwrap().clone();
    Ok(PanicInfo {
        hotkey: stored
            .clone()
            .unwrap_or_else(|| DEFAULT_PANIC_HOTKEY.into()),
        stored,
        last_drill: goon_core::db::get_meta(&opened.conn, "nuke_last_drill"),
        armed: fault.is_none(),
        fault,
    })
}

/// Store a custom panic key in the vault (None = back to the default) and
/// re-register. Validated by parsing first — a typo must not silently
/// unarm the panic path.
#[tauri::command]
fn set_panic_hotkey(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    hotkey: Option<String>,
) -> Result<PanicInfo, String> {
    let hk = hotkey
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty() && h != DEFAULT_PANIC_HOTKEY);
    if let Some(cand) = &hk {
        cand.parse::<tauri_plugin_global_shortcut::Shortcut>()
            .map_err(|_| format!("\"{cand}\" is not a hotkey — try e.g. CommandOrControl+Alt+K"))?;
    }
    {
        let mut inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_mut().ok_or("vault is locked")?;
        goon_core::db::set_meta(&opened.conn, "panic_hotkey", hk.as_deref()).map_err(err)?;
    }
    register_panic_keys(&app, hk.as_deref());
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    // #41: report honestly whether the re-register worked (one guard: locking
    // the same mutex twice in one expression would self-deadlock).
    let fault = state.panic_fault.lock().unwrap().clone();
    Ok(PanicInfo {
        hotkey: hk.clone().unwrap_or_else(|| DEFAULT_PANIC_HOTKEY.into()),
        stored: hk,
        last_drill: goon_core::db::get_meta(&opened.conn, "nuke_last_drill"),
        armed: fault.is_none(),
        fault,
    })
}

/// A clip body for the drill: big enough to clear the drill vault's own 1 MB rule, and
/// nothing real. The magic at the front is what makes the store class it as a video, which
/// is the half of #75 that decides the file is allowed to exist outside the vault at all.
fn drill_clip() -> Vec<u8> {
    let mut body = b"\x00\x00\x00\x18ftypisom".to_vec();
    body.resize(1024 * 1024 + 64, 0x5a);
    body
}

/// Crypto-erase drill: build a throwaway vault, nuke it with the real nuke
/// path, and verify nothing survives. This is how you *know* the nuke still
/// works without gambling the real vault.
///
/// #75 extended it to the vault's **plain** files, because that is the half of the erase
/// that cannot be reasoned about — a file-class media row holds decrypted bytes the key
/// never touched. The drill writes one with the app's own store path, erases it with the
/// app's own erase, and requires it to be gone. It also puts a file of its own next to the
/// app's subfolder and requires *that* to survive: an erase that reached the user's other
/// files would be a worse bug than one that missed the vault's.
fn run_nuke_drill() -> Result<String, String> {
    let dir = std::env::temp_dir().join(format!("goonflow-drill-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // A folder of the drill's own, so the drill proves the media erase against files it made
    // and never against the operator's.
    let media_root =
        std::env::temp_dir().join(format!("goonflow-drill-media-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&media_root);
    let key = goon_vault::create_keyfile(&dir, "drill").map_err(err)?;
    let media_store = {
        let conn = goon_vault::open_db(&dir, &key).map_err(err)?;
        goon_core::db::init_schema(&conn).map_err(err)?;
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('drill','game','throwaway','0','0')",
            [],
        )
        .map_err(err)?;
        // 1 MB rather than the printed 32 MB, so the fixture stays 1 MB; the rule itself is
        // the same rule, read from the vault like every store reads it.
        goon_core::db::set_meta(
            &conn,
            "media.folder",
            Some(&media_root.display().to_string()),
        )
        .map_err(err)?;
        goon_core::db::set_meta(&conn, "media.threshold_mb", Some("1")).map_err(err)?;
        if !goon_core::media::put_video(&conn, "drill", "video/mp4", &drill_clip()) {
            return Err("drill FAILED: the clip would not store".into());
        }
        let store = goon_core::media::DiskStore::from_conn(&conn)
            .ok_or("drill FAILED: the vault would not say where its media folder is")?;
        if std::fs::read_dir(store.dir())
            .map(|rd| rd.flatten().count())
            .unwrap_or(0)
            != 1
        {
            return Err("drill FAILED: the clip is not in the media folder it claimed".into());
        }
        // drop conn + key BEFORE shredding (Windows file locks), like nuke_vault
        store
    };
    // The user's own file, in the folder they picked and outside the one the app writes in.
    std::fs::write(media_root.join("holiday.mp4"), b"the user's own file").map_err(err)?;
    // The one erase Nuke runs — vault folder first, then the folder of plain files, in one
    // call, so the drill proves the shipping path instead of a copy of it.
    if let Err(e) = erase_everything(&dir, Some(&media_store)) {
        let _ = std::fs::remove_dir_all(&media_root);
        return Err(format!("drill FAILED: {e}"));
    }
    if dir.exists() {
        let left: Vec<String> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into())
                    .collect()
            })
            .unwrap_or_default();
        if !left.is_empty() {
            return Err(format!("drill FAILED: something survived: {left:?}"));
        }
        // empty husk is fine — no bytes to recover; tidy up anyway
        let _ = std::fs::remove_dir_all(&dir);
    }
    // #75, second half: the clip must be gone and the user's neighbouring file must not be.
    if media_store.dir().exists() {
        let left: Vec<String> = std::fs::read_dir(media_store.dir())
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into())
                    .collect()
            })
            .unwrap_or_default();
        let _ = std::fs::remove_dir_all(&media_root);
        return Err(format!("drill FAILED: the media folder kept: {left:?}"));
    }
    if !media_root.join("holiday.mp4").is_file() {
        let _ = std::fs::remove_dir_all(&media_root);
        return Err("drill FAILED: a file of the user's own did not survive the erase".into());
    }
    let _ = std::fs::remove_dir_all(&media_root);
    Ok("throwaway vault created, then crypto-erased through the real nuke path: key shredded first, DB+WAL overwritten and deleted, and the vault's media folder shredded by the same erase".into())
}

#[tauri::command]
fn nuke_drill(state: tauri::State<'_, AppState>) -> Result<String, String> {
    let report = run_nuke_drill()?;
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::set_meta(&opened.conn, "nuke_last_drill", Some(&crate::now_epoch()))
        .map_err(err)?;
    Ok(report)
}

/// Crypto-erase: keyfile shredded first, then every vault file overwritten
/// and deleted, then the pointer cleared. Irreversible by design.
/// `dir` lets the Reconnect screen nuke a vault that isn't currently attached
/// (e.g. the pointer points at a folder that was moved or partially deleted).
#[tauri::command]
fn nuke_vault(
    state: tauri::State<'_, AppState>,
    app: tauri::AppHandle,
    confirm: String,
    dir: Option<String>,
) -> Result<(), String> {
    if confirm != "NUKE" {
        return Err("type NUKE exactly to confirm".into());
    }
    nuke_core(&state, dir, &app)
}

/// The irreversibility lives exactly once here — the typed-NUKE flow and the
/// hold-3-seconds panic flow share it, so both really destroy everything.
fn nuke_core(state: &AppState, dir: Option<String>, app: &tauri::AppHandle) -> Result<(), String> {
    // Stop every job first: nothing should be fetching or writing while the
    // files are being shredded, and no loop may re-open anything afterwards.
    state.jobs.cancel_all();
    state.queue.clear();
    let (root, media) = {
        let mut inner = state.inner.lock().unwrap();
        // #75: asked for here, while the connection is still open. After the keyfile is
        // shredded there is nothing left that can say where this vault's plain files are,
        // and a file nobody can name is a file nobody destroys.
        let media = inner
            .opened
            .as_ref()
            .and_then(|o| goon_core::media::DiskStore::from_conn(&o.conn));
        let root = inner
            .vault_root
            .clone()
            .or_else(|| dir.map(PathBuf::from))
            .ok_or("no vault folder attached — pick its folder or use \"Forget pointer\"")?;
        inner.opened = None; // close DB before shredding (Windows file locks)
        inner.vault_root = None;
        inner.vault_gen.fetch_add(1, Ordering::SeqCst);
        goon_locator::clear(&state.exe_dir);
        state.locked.store(true, Ordering::SeqCst);
        (root, media)
    };
    // #75: the vault folder and the vault's plain files go through **one** erase function, so
    // the drill is a proof of this path rather than a rehearsal of something like it. The
    // session still has to end and the job history still has to go if the folder erase fails,
    // so the failure is carried to the end rather than returned from here.
    let erase_failure = erase_everything(&root, media.as_ref()).err();
    // Job history holds URLs and paths — wipe it along with the vault.
    state.jobs.clear();
    end_vault_session(app);
    match erase_failure {
        None => Ok(()),
        Some(reason) => Err(format!("the vault is destroyed; {reason}")),
    }
}

/// Clear the pointer file (flow.cfg) without touching any vault folder.
/// Escape hatch when the pointer is stale/wrong and you want a clean start.
#[tauri::command]
fn reset_pointer(state: tauri::State<'_, AppState>, app: tauri::AppHandle) {
    state.jobs.cancel_all();
    state.queue.clear();
    goon_locator::clear(&state.exe_dir);
    let mut inner = state.inner.lock().unwrap();
    inner.vault_root = None;
    inner.opened = None;
    inner.vault_gen.fetch_add(1, Ordering::SeqCst);
    state.locked.store(true, Ordering::SeqCst);
    end_vault_session(&app);
}

// ---------- data (post-unlock) ----------
// There is deliberately no stage-count command here. plan §5 puts a per-facet count
// inside an autocomplete row and nowhere else, and that is where the old sidebar's five
// pipeline numbers went: `db::suggest` answers `status:` with the five stages counted
// over the query minus the token being typed (`db::status_counts_matching`), so the
// number a row wears is the number of rows that term selects. A second wire carrying
// the same five numbers would be a facet badge under another name.

#[tauri::command]
fn kind_stats(state: tauri::State<'_, AppState>) -> Result<Vec<(&'static str, i64)>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::counts_by_kind(&opened.conn).map_err(err)
}

/// One grammar box, one predicate, two views (#76): the wire parses the box, plans it
/// against this vault, and runs the plan.
///
/// #76 stage S6: the games view came off `list_items` too, and the command, the core
/// function, `source_stats`, `counts_by_status` and the facet arguments are gone with it.
/// The three #40 queues and the five pipeline stages are grammar now — `stored:local-only`,
/// `-stored:disk`, `-has:tags`, `status:…` — pinned against the rails’ own SQL kept
/// frozen in `db::legacy_grid_rows`, so a preset chip cannot quietly widen what it selects
/// and the number beside it is the number of rows it selects.
///
/// Parse the box once, for the three query commands. A `ParseError` becomes its
/// one-sentence message as a command error: Tauri delivers that as the rejected
/// promise the form has already caught, and stage S5 shows it **inline under the
/// box** as state, not as a toast — the query is still sitting there wrong a
/// minute later (invariant 24, plan §5). The offending token stays inside
/// `ParseError` for a frontend that wants to underline it; this wire shape is the
/// sentence, because that is what the user reads.
///
/// The parse and the plan are kept apart on purpose: the plan is where a tag term's
/// shape is chosen, and that asks the vault two questions, so it cannot happen before
/// the vault is locked and opened. Use [`planned`] to get the plan for a query.
fn parsed_query(
    view: &str,
    text: Option<String>,
) -> Result<(goon_core::query::Scope, goon_core::query::Query), String> {
    let scope = goon_core::query::Scope::parse_wire(view).map_err(|e| e.message)?;
    let query =
        goon_core::query::parse(text.as_deref().unwrap_or(""), scope).map_err(|e| e.message)?;
    Ok((scope, query))
}

/// The plan for a query, with each tag term's shape chosen from what this vault holds
/// (decision 13). Cheap: 2 ms for the library's row count, 0 ms for a token six items
/// carry and 9-30 ms for one 42-60 k items carry, against the 148 ms a dense tag pays when
/// it is asked in the wrong shape. The scope is deliberately not an argument: the numbers
/// the rule reads are whole-library numbers, and the scope is already baked into the plan's
/// SQL by `db::planned_where`.
fn planned(conn: &rusqlite::Connection, query: &goon_core::query::Query) -> goon_core::query::Plan {
    query.plan_with(&goon_core::db::VaultStats::new(conn))
}

/// The grid, filtered by the query box: one page **and** the size of the whole
/// result it came from (rulings C). The view is an argument because the two
/// views are two vocabularies and two kind sets, and the scope is AND-ed into
/// the SQL — a query can never open the other view (D14, and `planned_where` in
/// `db.rs` enforces it).
///
/// `after` is the cursor the previous page handed back (`SearchPage.nextCursor`), or
/// `None` for page one. There is no page number and no offset, because an offset is a
/// position in a list that *Delete selected* may have just shortened: at 100k items,
/// deleting 20 000 matched rows and then continuing by offset starts **1 200 surviving
/// rows past** where the user was, so those rows are never shown (`filter_scale_probe`,
/// TESTING item 45). The cursor compares on the order this query asked for, so the next
/// page is the next page no matter what was deleted behind it.
///
/// A cursor belongs to the order it was read from: #90 made the order something the box
/// can say (`sort:size sort:title`), and keys from another order do not locate a row in
/// this one, so a mismatched cursor answers page 1 — which is the grid starting over
/// when the user changes the sort, rather than a page that silently skips rows.
///
/// `with_count` is the cost switch the measurements forced on this wire. The count is
/// a second statement over the **whole** result: measured at 100k items it costs
/// 46-151 ms, while the page beside it is 3 ms for a fact query and 196 ms for a
/// dense tag. A box that re-runs on every keystroke therefore spends most of its
/// time on the number the user has not asked for yet. `false` answers with
/// `total: null`, and a view must render that as no total at all, never as zero.
/// The default is `true`, so the committed query keeps the count.
///
/// `grouped` is the grid toolbar's gallery switch (#112). `true` shows one entry per
/// e-hentai gallery — the pages clipped from it stand behind that entry, and the entry
/// carries their number; `false`, the default, runs the page this command ran before the
/// switch existed. It is a **default, not a ruling** (the card asks where the switch lives
/// and what it does, and nobody has answered), it is per view rather than global, and the
/// games grid never shows it because a game row carries no gallery key.
///
/// The switch moves what is **on screen** and nothing else: `total` is still the row count
/// and `search_item_ids` still answers every matched row, so the count line and *Select
/// all* keep the same numbers with the switch in either position.
#[tauri::command]
fn search_items(
    state: tauri::State<'_, AppState>,
    view: String,
    query: Option<String>,
    limit: Option<i64>,
    after: Option<goon_core::db::PageCursor>,
    with_count: Option<bool>,
    grouped: Option<bool>,
) -> Result<goon_core::db::SearchPage, String> {
    let (scope, parsed) = parsed_query(&view, query)?;
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let plan = planned(&opened.conn, &parsed);
    if grouped.unwrap_or(false) {
        return goon_core::db::search_items_grouped(
            &opened.conn,
            scope,
            &plan,
            limit.unwrap_or(300),
            after.as_ref(),
            with_count.unwrap_or(true),
        )
        .map_err(err);
    }
    goon_core::db::search_items(
        &opened.conn,
        scope,
        &plan,
        limit.unwrap_or(300),
        after.as_ref(),
        with_count.unwrap_or(true),
    )
    .map_err(err)
}

/// Every id the query matches, in grid order, no `LIMIT`: what "select all" means
/// once the grid is a query instead of a 300-row page, so the bulk actions
/// (*Store selected*, *Re-fetch metadata*, *Delete selected*) can act on the whole
/// match set (rulings C). Bounded by the predicate, not by a page.
#[tauri::command]
fn search_item_ids(
    state: tauri::State<'_, AppState>,
    view: String,
    query: Option<String>,
) -> Result<Vec<String>, String> {
    let (scope, parsed) = parsed_query(&view, query)?;
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let plan = planned(&opened.conn, &parsed);
    goon_core::db::search_item_ids(&opened.conn, scope, &plan).map_err(err)
}

/// What `filter_suggest` answers: the candidates, and whether the box is **typing** a
/// token the grammar can read at all. The second half is what the form needs in order to
/// say "nothing starts with that" truthfully — an empty list on its own cannot tell "no
/// such word in this vault" from "the box does not parse yet, or has nothing under the
/// caret", and only the first of those deserves a sentence (#95).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SuggestAnswer {
    rows: Vec<goon_core::db::Suggestion>,
    typing: bool,
}

/// The typed autocomplete: candidates for the half-typed last token, each with
/// the count it would produce **on top of the query already typed** (plan §5).
/// No candidates at all is a normal answer, not an error: see
/// `query::parse_suggestion` for when and why.
#[tauri::command]
fn filter_suggest(
    state: tauri::State<'_, AppState>,
    view: String,
    text: String,
    limit: Option<i64>,
) -> Result<SuggestAnswer, String> {
    let scope = goon_core::query::Scope::parse_wire(&view).map_err(|e| e.message)?;
    let Some(ctx) = goon_core::query::parse_suggestion(&text, scope) else {
        return Ok(SuggestAnswer {
            rows: Vec::new(),
            typing: false,
        });
    };
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(SuggestAnswer {
        rows: goon_core::db::suggest(&opened.conn, scope, &ctx, limit.unwrap_or(12))
            .map_err(err)?,
        typing: true,
    })
}

#[tauri::command]
fn site_stats(
    state: tauri::State<'_, AppState>,
    kind: Option<String>,
) -> Result<Vec<goon_core::db::SiteCount>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::counts_by_site(&opened.conn, kind.as_deref()).map_err(err)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ThumbPayload {
    id: String,
    mime: String,
    data: String,
}

#[tauri::command]
fn get_thumbs(
    state: tauri::State<'_, AppState>,
    ids: Vec<String>,
) -> Result<Vec<ThumbPayload>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(goon_core::media::thumbs_for(&opened.conn, &ids)
        .into_iter()
        .map(|(id, mime, bytes)| ThumbPayload {
            id,
            mime,
            data: B64.encode(bytes),
        })
        .collect())
}

// ---------- full viewer (#21, many frames per item #62) ----------

/// #79: no longer a refusal — a **warning threshold**. A video of any size now
/// reaches its player over the app's own loopback media stream (module
/// `media_serve`); past this size the viewer prints one honest line that the
/// copy is big, which is all the storage ruling ever asked for ("big vault BLOBs
/// are fine, warn at most"). The number stays shared with the frontend mirror in
/// `Viewer.svelte` so the sentence can state it, and `media.rs` deliberately
/// pins the image-ingest ceiling to the same number.
const INLINE_MAX: u64 = 96 * 1024 * 1024;

/// One row of the viewer's filmstrip (#62). An item can hold several originals -
/// a `+Images` folder import stores one per file, and #53's stored attachments do
/// the same - and the old single-picture read (`media_view`, `best_for` with a
/// `LIMIT 1`) could only ever reach one of them, so a 40-picture import showed one
/// picture. Listing frames separately from their bytes is the point: the strip
/// must not pull every BLOB to paint a row of tiles.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaFrame {
    id: i64,
    /// "full" | "video" | "thumb". A `thumb` appears only when it is the item's
    /// only media, which is every single-picture item written before #62.
    kind: String,
    mime: String,
    /// bytes the vault holds for this frame, so the viewer can label and plan
    /// without pulling anything
    size: i64,
}

#[tauri::command]
fn media_for_item(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Vec<MediaFrame>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(goon_core::media::frames_for(&opened.conn, &item_id)
        .into_iter()
        .map(|f| MediaFrame {
            id: f.id,
            kind: f.kind,
            mime: f.mime,
            size: f.size,
        })
        .collect())
}

/// One frame's bytes, asked for by id.
///
/// `media_view` used to quietly relabel an oversized stored video as its item's
/// thumbnail so the viewer still showed something. That substitution is gone:
/// the tile is now a frame the strip can show honestly, and presenting a video
/// frame as a thumbnail is the kind of white lie #60 was about. The viewer keeps
/// the tile it already has and says the picture is too big to inline.
///
/// #79 changed what a video frame costs. The old answer read the whole BLOB and
/// base64-ed it into one IPC payload for rows up to 96 MB — and for rows past
/// that, it still read the whole BLOB (a 512 MB allocation) just to refuse it.
/// A video row now answers with its header and a stream url, and its bytes go to
/// the player through `media_serve` in windows the player asks for. Stills and
/// gifs keep the inline path that was always right for them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct MediaFrameBytes {
    kind: String,
    mime: String,
    /// base64 inline bytes — stills and gifs only; a video is streamed, never inlined
    data: Option<String>,
    /// the stored size when the row passes `INLINE_MAX`: one warning line for the
    /// viewer, never a refusal (#79 demoted this field's meaning)
    too_big: Option<u64>,
    /// where the player reaches this row — the app's loopback media stream (#79).
    /// `None` only when the stream is not running; the viewer says so.
    play: Option<String>,
}

#[tauri::command]
fn media_frame_bytes(
    state: tauri::State<'_, AppState>,
    id: i64,
) -> Result<Option<MediaFrameBytes>, String> {
    let meta = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        goon_core::media::meta_by_id(&opened.conn, id)
    };
    let Some(meta) = meta else { return Ok(None) };
    if meta.kind == "video" {
        // The row header answered size and mime; the BLOB stays where it is.
        let play = play_url_for(&state, id);
        return Ok(Some(MediaFrameBytes {
            kind: meta.kind,
            mime: meta.mime,
            data: None,
            too_big: (meta.size as u64 > INLINE_MAX).then_some(meta.size as u64),
            play,
        }));
    }
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    // #75: `None` stays "this row is not in the vault" — the strip can move on while a
    // request is in flight, and the viewer's own line covers that. A row that exists and
    // cannot hand over its bytes is a different answer, and answering `None` for it would
    // be the vault saying "no such picture" about a picture it still has. The reason comes
    // back as one line, which is what the viewer prints.
    match goon_core::media::read_by_id(&opened.conn, id) {
        Ok(b) => Ok(Some(MediaFrameBytes {
            kind: b.kind,
            mime: b.mime,
            data: Some(B64.encode(b.data)),
            too_big: None,
            play: None,
        })),
        Err(goon_core::media::ReadRefusal::NoSuchRow) => Ok(None),
        Err(why) => Err(why.to_string()),
    }
}

/// The session url a vault row plays from (#79). `None` means the stream is not
/// running — the viewer's own sentence, not a silent failure.
fn play_url_for(state: &AppState, id: i64) -> Option<String> {
    state
        .media
        .lock()
        .unwrap()
        .as_ref()
        .map(|s| s.vault_url(id))
}

/// Start this vault session's media stream, replacing any earlier one: a new
/// unlock is a new session with a new key, and an old listener still answering
/// on an old key is exactly what the #79 invariant forbids. Unlock does **not**
/// fail when the bind fails — the vault is open and everything else works; only
/// video says so, through `play_url_for` returning `None`.
fn start_media_stream(state: &AppState) {
    if let Some(old) = state.media.lock().unwrap().take() {
        old.stop();
    }
    let inner = state.inner.clone();
    let locked = state.locked.clone();
    let resolver: media_serve::VaultResolver = Arc::new(move |id, offset, len| {
        let inner = inner.lock().unwrap();
        let opened = inner.opened.as_ref()?;
        let range = goon_core::media::bytes_range(&opened.conn, id, offset, len)?;
        Some(media_serve::VaultWindow {
            mime: range.mime,
            total: range.total,
            bytes: range.bytes,
        })
    });
    match media_serve::Session::start(resolver, locked) {
        Ok(session) => *state.media.lock().unwrap() = Some(Arc::new(session)),
        Err(e) => eprintln!("media stream disabled: {e}"),
    }
}

/// The head read that decides whether a local file may be granted to the stream:
/// the container magic, not the file name. A `file:///` source is also how #73
/// imports games, so the viewer must never be handed a zip or a text file that
/// happens to be named `.mp4` — sniffing is what the store path trusts (#46), and
/// the stream trusts the same thing.
fn sniff_file_video(path: &Path) -> Option<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = vec![0u8; 32 * 1024];
    let n = file.read(&mut head).ok()?;
    head.truncate(n);
    match goon_core::media::sniff_media(&head) {
        goon_core::media::Sniffed::Video(mime) => Some(mime.to_string()),
        _ => None,
    }
}

/// #79 point 3: a video that only exists as a path on this machine plays
/// **without a copy** — the file is opened by the stream and read in the windows
/// the player asks for. Nothing of the vault is involved in this path (there are
/// no decrypted bytes to keep off disk because there are no vault bytes at all),
/// and the file path never crosses to the webview: the player gets a session
/// token, and the grant list is what makes that token answer for this file.
fn disk_play_for(state: &AppState, item_id: &str) -> Result<Option<String>, String> {
    let path = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let Some(d) = goon_core::db::get_item(&opened.conn, item_id).map_err(err)? else {
            return Err("item not found".into());
        };
        d.sources
            .iter()
            .filter_map(|s| video::local_path(&s.url))
            .find(|p| p.is_file())
    };
    let Some(path) = path else { return Ok(None) };
    let Some(mime) = sniff_file_video(&path) else {
        return Ok(None);
    };
    let session = state.media.lock().unwrap();
    let Some(session) = session.as_ref() else {
        return Err("the local media stream is not running".into());
    };
    Ok(Some(session.grant_disk(path, mime)))
}

#[tauri::command]
fn disk_play_url(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Option<String>, String> {
    disk_play_for(&state, &item_id)
}

/// #79 point 4: a link plays only after the host has **answered** a range
/// request — `GET Range: bytes=0-65535` has to return `206` with a length, and
/// the `Accept-Ranges` header takes no part in that (`http::live_probe` and
/// item 55 both measured hosts that honour ranges while advertising nothing).
/// A host that answers the probe with `200` is refused in the words item 55
/// measured: this player cannot seek a file it must download whole. The grant
/// then streams through the same proxy policy the probe used — the verdict and
/// the delivery cannot drift to different transports — and the origin's URL
/// still reaches the player not at all: the webview only ever sees the session.
async fn link_play_for(state: &AppState, item_id: &str) -> Result<Option<String>, String> {
    let url = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let Some(d) = goon_core::db::get_item(&opened.conn, item_id).map_err(err)? else {
            return Err("item not found".into());
        };
        video::video_source(&d.sources).map(|(_, url)| url)
    };
    let Some(url) = url else { return Ok(None) };
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        // A `file:///` source is the disk path's story, and `disk_play_url`
        // answers it without a probe — there is no host to ask.
        return Ok(None);
    }
    let session = state.media.lock().unwrap().clone();
    let Some(session) = session else {
        return Err("the local media stream is not running".into());
    };
    let client = http::file_client_for(state, 20)?;
    // Awaited on the command's own async runtime: the probe is one request on
    // the proxy-aware client, and the media stream's private runtime must stay
    // free for delivering windows (it only ticks while one is in flight).
    let verdict = media_serve::probe_link(client.clone(), url.clone()).await;
    Ok(match verdict {
        media_serve::LinkVerdict::Video { mime, total } => {
            Some(session.grant_link(url, mime.to_string(), total, client))
        }
        media_serve::LinkVerdict::IgnoresRange { declared } => {
            return Err(match declared {
                // the number is the proof, so the line carries it: a 64 KiB ask
                // that comes back with the whole file is the item 55 case.
                Some(n) => format!(
                    "that host ignores range requests (it sent all {n} bytes for a 64 KiB ask), \
                     so this player cannot seek a file it would have to take whole — store a \
                     copy instead"
                ),
                None => "that host ignores range requests, so this player cannot seek a file \
                        it would have to take whole — store a copy instead"
                    .into(),
            });
        }
        media_serve::LinkVerdict::NotVideo => {
            return Err("the bytes at that address are not a video container".into())
        }
        media_serve::LinkVerdict::PartialWithoutLength => {
            return Err("that host answers parts but never says how big the file is".into())
        }
        media_serve::LinkVerdict::Status(code) => return Err(format!("that host answered {code}")),
        media_serve::LinkVerdict::Unreachable(note) => return Err(note),
    })
}

#[tauri::command]
async fn link_play_url(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Option<String>, String> {
    link_play_for(&state, &item_id).await
}

// ---------- pictures the page offered (#53) ----------

/// A candidate picture on an item: the url the fetch found, and whether the user
/// has stored it yet. Nothing here was downloaded - the list is the feature.
///
/// No `mime` on the wire: the type of a candidate is not knowable until its bytes
/// arrive (#46 - f95zone serves `image/avif` from a `.jpg` url, and a blocked
/// hotlink answers with HTML at status 200), so advertising one would be a column
/// that is always empty. The core row keeps the column for the day a site tells us.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CandidateImage {
    url: String,
    /// epoch seconds, as text, the way every other timestamp crosses to the UI
    found_at: String,
    stored_at: Option<String>,
}

#[tauri::command]
fn source_images(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Vec<CandidateImage>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(goon_core::db::source_images_for(&opened.conn, &item_id)
        .into_iter()
        .map(|s| CandidateImage {
            url: s.url,
            found_at: s.found_at.to_string(),
            stored_at: s.stored_at.map(|v| v.to_string()),
        })
        .collect())
}

/// Store one picture the user picked out of that list. It is a job, exactly like
/// a clip (#58's lesson): a line in the activity strip, a Stop button, and
/// something Lock or Nuke can actually give up on.
#[tauri::command]
async fn store_source_image(
    state: tauri::State<'_, AppState>,
    item_id: String,
    url: String,
) -> Result<ingest::StorePictureReport, String> {
    let url = url.trim().to_string();
    if url.is_empty() {
        return Err("url is empty".into());
    }
    let job = state.jobs.start("image").ok_or(
        "a picture fetch is still running \u{2014} the activity strip shows where it got to",
    )?;
    let report = ingest::store_picture(&state, item_id, url).await;
    match &report {
        Ok(r) => job.finish(&format!(
            "{} ({} frames on the item){}",
            r.mime,
            r.frames,
            if r.already { ", already stored" } else { "" }
        )),
        Err(e) => job.finish(&format!("picture failed: {e}")),
    }
    report
}

/// #37: the vault refuses a nameless row. The library search matches on title,
/// so an empty one is invisible forever - refusing the write here beats letting
/// some future caller (companion route, importer bug) create an item nobody can
/// find again. The UI guards this too; the guard belongs at the door.
fn clean_title(title: &str) -> Result<&str, String> {
    let t = title.trim();
    if t.is_empty() {
        Err("a title is required".into())
    } else {
        Ok(t)
    }
}

#[tauri::command]
fn update_item(
    state: tauri::State<'_, AppState>,
    id: String,
    title: String,
    circle: Option<String>,
    status: String,
    version: Option<String>,
    notes: Option<String>,
) -> Result<(), String> {
    let title = clean_title(&title)?;
    let status = Status::parse(&status).ok_or("invalid status")?;
    let mut inner = state.inner.lock().unwrap();
    let conn = &inner.opened.as_mut().ok_or("vault is locked")?.conn;
    goon_core::db::update_item(
        conn,
        &id,
        title,
        circle.as_deref().filter(|c| !c.trim().is_empty()),
        status,
        version.as_deref().filter(|v| !v.trim().is_empty()),
        // None keeps the old note (the DB uses IFNULL); Some("") clears it, which
        // is what an emptied Notes box means.
        notes.as_deref(),
        &now_epoch(),
    )
    .map_err(err)
}

#[tauri::command]
fn delete_item(state: tauri::State<'_, AppState>, id: String) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let conn = &inner.opened.as_mut().ok_or("vault is locked")?.conn;
    goon_core::db::delete_item(conn, &id).map_err(err)
}

#[tauri::command]
fn set_complete(
    state: tauri::State<'_, AppState>,
    id: String,
    complete: bool,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let conn = &inner.opened.as_mut().ok_or("vault is locked")?.conn;
    goon_core::db::set_user_status_tag(conn, &id, complete.then_some("complete")).map_err(err)
}

// ---------- clip / ingest (M1) ----------

#[tauri::command]
async fn clip_url(
    state: tauri::State<'_, AppState>,
    url: String,
) -> Result<ingest::ClipReport, String> {
    // #58: this used to call `ingest::clip` with no job at all, so the one action
    // most users take had no line in the activity strip, no spinner, no Stop button,
    // and nothing for Lock or Nuke to cancel. The companion API's clip path
    // (companion.rs) already started one; the in-app path now does the same, so both
    // doors give the same observability and the same cancellation.
    let url = url.trim().to_string();
    if url.is_empty() {
        return Err("url is empty".into());
    }
    let job = state
        .jobs
        .start("clip")
        .ok_or("a clip is still running \u{2014} the activity strip shows where it got to")?;
    let report = ingest::clip(&state, url).await;
    match &report {
        Ok(r) => job.finish(&format!("clipped ({})", r.site)),
        Err(e) => job.finish(&format!("clip failed: {e}")),
    }
    report
}

#[tauri::command]
fn get_item(
    state: tauri::State<'_, AppState>,
    id: String,
) -> Result<Option<goon_core::db::ItemDetail>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::get_item(&opened.conn, &id).map_err(err)
}

// ---------- tags (M1) ----------

// #76 ruling 1: the old `top_tags` command is gone, with `db::top_tags` behind it.
// Nothing called it after stage S6 deleted the games tag cloud, and the tag rows
// the filter box does offer come from `filter_suggest`, which counts the current
// result set (`db::top_tags_matching`) instead of the whole library.

/// Which site spells this tag, as a `tags.site` row. Any site GoonFlow can talk
/// to is allowed (the same list the Settings panel and `known_sites` show, `local`
/// included); anything else is refused rather than stored, because a made-up site
/// string becomes a `tags.site` row that `source:` can never match (invariant 10,
/// invariant 21). An empty or absent value keeps today's meaning: a tag whose
/// provenance nobody recorded.
fn tag_site_slug(site: Option<&str>) -> Result<Option<String>, String> {
    let Some(raw) = site else {
        return Ok(None);
    };
    let slug = raw.trim().to_ascii_lowercase();
    if slug.is_empty() {
        return Ok(None);
    }
    if ingest::KNOWN_SITES.iter().any(|(s, _)| *s == slug) {
        return Ok(Some(slug));
    }
    Err(format!(
        "`{slug}` is not a site GoonFlow knows, so it cannot be recorded as the site that spells this tag"
    ))
}

#[tauri::command]
fn add_item_tag(
    state: tauri::State<'_, AppState>,
    id: String,
    name: String,
    kind: Option<String>,
    site: Option<String>,
) -> Result<(), String> {
    let type_id = match kind.as_deref() {
        Some("site") => goon_core::db::TYPE_SITE_FLAG,
        Some("status") => goon_core::db::TYPE_USER_STATUS,
        _ => goon_core::db::TYPE_CONTENT,
    };
    let name = name.trim().to_lowercase().replace(' ', "-");
    if name.is_empty() {
        return Err("tag cannot be empty".into());
    }
    let site = tag_site_slug(site.as_deref())?;
    let mut inner = state.inner.lock().unwrap();
    let conn = &inner.opened.as_mut().ok_or("vault is locked")?.conn;
    // Two arms, one rule: with a site the tag row is keyed by it, so `tags.site`
    // records who spells the name (schema v10); without one, `db::add_item_tag`
    // stays the site-blind path every importer already uses. The tag row id either
    // arm returns has nowhere to go — the grid already holds the item row, and this
    // command's wire shape has always been `()`.
    match site {
        Some(site) => {
            let tag_id =
                goon_core::db::tag_get_or_create_site(conn, &site, &name, type_id).map_err(err)?;
            goon_core::db::link_item_tag(conn, &id, tag_id).map_err(err)?;
        }
        None => {
            goon_core::db::add_item_tag(conn, &id, &name, type_id).map_err(err)?;
        }
    };
    Ok(())
}

#[tauri::command]
fn remove_item_tag(
    state: tauri::State<'_, AppState>,
    id: String,
    tag_id: i64,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let conn = &inner.opened.as_mut().ok_or("vault is locked")?.conn;
    goon_core::db::remove_item_tag(conn, &id, tag_id).map_err(err)
}

// ---------- sources (M2: enable, cookie, rate) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SiteInfo {
    site: String,
    kind: &'static str,
    mirror: bool,
    default_rate_ms: i64,
    /// #38: does this site ask for a login at all. The UI hides the cookie box
    /// where this is false, so a site that never asked for one never collects a
    /// credential nobody needed.
    needs_cookie: bool,
}

#[tauri::command]
fn known_sites() -> Vec<SiteInfo> {
    ingest::KNOWN_SITES
        .iter()
        .map(|(site, kind)| SiteInfo {
            site: (*site).to_string(),
            kind,
            mirror: ingest::is_mirror_site(site),
            default_rate_ms: ingest::default_rate_ms(site),
            needs_cookie: cookies::needs_cookie(site),
        })
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
/// The stored settings row (`get_site_settings`). #60 left one fact out of it: whether
/// a site asks for a login at all. `SiteInfo` — the `known_sites` row — carries that,
/// and it is the shape the cookie box gates on; this row's copy of the same boolean had
/// no reader.
struct SiteRow {
    site: String,
    enabled: bool,
    cookie_set: bool,
    rate_ms: i64,
    /// #38: what the last cookie check said, or None when the saved cookie has
    /// never been checked. Unknown must not be drawn as a failure.
    cookie_ok: Option<bool>,
    cookie_checked_at: Option<String>,
}

#[tauri::command]
fn get_site_settings(state: tauri::State<'_, AppState>) -> Result<Vec<SiteRow>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let rows = goon_core::db::get_site_settings(&opened.conn).map_err(err)?;
    Ok(rows
        .into_iter()
        .map(|r| {
            let verdict = cookies::recorded(&opened.conn, &r.site);
            SiteRow {
                site: r.site.clone(),
                enabled: r.enabled,
                cookie_set: r.cookie_set,
                rate_ms: r.rate_ms,
                cookie_ok: verdict.as_ref().map(|(ok, _)| *ok),
                cookie_checked_at: verdict
                    .and_then(|(_, at)| if at.is_empty() { None } else { Some(at) }),
            }
        })
        .collect())
}

#[tauri::command]
async fn set_site_setting(
    state: tauri::State<'_, AppState>,
    site: String,
    enabled: Option<bool>,
    cookie: Option<String>,
    rate_ms: Option<i64>,
) -> Result<Option<cookies::Verdict>, String> {
    let site = cookies::canonical_site(&site);
    if site.is_empty() {
        return Err("no site".into());
    }
    // #38: validate the paste BEFORE it is stored. A paste that cannot be a
    // session used to sit in the vault until some later fetch failed, described
    // in a note about an unrelated item.
    let incoming = cookie.as_deref().map(str::trim);
    if let Some(c) = incoming.filter(|c| !c.is_empty()) {
        if !cookies::needs_cookie(&site) {
            return Err(format!("{site} does not ask for a login cookie"));
        }
        let v = cookies::structural(&site, c);
        if !v.ok {
            return Err(v.note);
        }
    }
    let probe_with = {
        let mut inner = state.inner.lock().unwrap();
        let conn = &mut inner.opened.as_mut().ok_or("vault is locked")?.conn;
        goon_core::db::set_site_setting(
            conn,
            &site,
            enabled,
            incoming,
            rate_ms.map(|r| r.clamp(0, 600_000)),
            ingest::default_rate_ms(&site),
        )
        .map_err(err)?;
        // A saved verdict describes the cookie that was just replaced.
        if incoming.is_some() {
            let _ = cookies::forget(conn, &site);
        }
        incoming
            .filter(|c| !c.is_empty())
            .and_then(|_| goon_core::db::site_cookie(conn, &site))
    };
    let Some(saved) = probe_with else {
        return Ok(None);
    };
    Ok(Some(cookies::check(&state.core, &site, &saved).await))
}

/// #38: re-check the cookie that is already in the vault.
#[tauri::command]
async fn check_site_cookie(
    state: tauri::State<'_, AppState>,
    site: String,
) -> Result<cookies::Verdict, String> {
    let site = cookies::canonical_site(&site);
    if !cookies::needs_cookie(&site) {
        return Err(format!("{site} does not ask for a login cookie"));
    }
    let saved = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        goon_core::db::site_cookie(&opened.conn, &site)
    };
    let saved = saved
        .filter(|c| !c.is_empty())
        .ok_or(format!("no cookie saved for {site}"))?;
    Ok(cookies::check(&state.core, &site, &saved).await)
}

/// #38: take the saved cookie back out of the vault for one site, leaving its
/// on/off switch and rate box alone.
///
/// This is the missing half of #38. The settings command took `Option<&str>` for
/// the cookie and its SQL is `IFNULL(?3, cookie)`, where `None` means *"keep the
/// stored value"* — so a Clear control wired through it reported success and
/// changed nothing, and a paste that turned out to be stale (or someone else's
/// session) kept being sent on every fetch. An explicit empty write is the only
/// honest way out.
#[tauri::command]
async fn clear_site_cookie(
    state: tauri::State<'_, AppState>,
    site: String,
) -> Result<bool, String> {
    let site = cookies::canonical_site(&site);
    if site.is_empty() {
        return Err("no site".into());
    }
    let mut inner = state.inner.lock().unwrap();
    let conn = &mut inner.opened.as_mut().ok_or("vault is locked")?.conn;
    let had = goon_core::db::site_cookie(conn, &site).is_some();
    goon_core::db::clear_site_cookie(conn, &site).map_err(err)?;
    // The recorded verdict belonged to the cookie that is gone. Left in place,
    // the Sources list would keep showing last month's "works".
    let _ = cookies::forget(conn, &site);
    Ok(had)
}

// ---------- update feed (M2) ----------

#[tauri::command]
async fn check_updates(state: tauri::State<'_, AppState>) -> Result<ingest::UpdateReport, String> {
    let job = state
        .jobs
        .start("updates")
        .ok_or("an update check is already running")?;
    let report = ingest::check_updates(&state, &job).await;
    match &report {
        Ok(r) => job.finish(&format!(
            "{} checked, {} updated{}",
            r.checked,
            r.updated,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
fn list_updates(
    state: tauri::State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<goon_core::db::UpdateRow>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::list_updates(&opened.conn, limit.unwrap_or(100)).map_err(err)
}

// ---------- pairing / merge (M2) ----------

#[tauri::command]
fn pairing_suggestions(
    state: tauri::State<'_, AppState>,
    kind: Option<String>,
) -> Result<Vec<goon_core::db::PairSuggestion>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::pairing_suggestions(&opened.conn, kind.as_deref()).map_err(err)
}

/// #31: "keep both" — this pair is not a duplicate, stop suggesting it.
#[tauri::command]
fn dismiss_pair(
    state: tauri::State<'_, AppState>,
    a_id: String,
    b_id: String,
) -> Result<(), String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::dismiss_pair(&opened.conn, &a_id, &b_id).map_err(err)
}

#[tauri::command]
fn merge_items(
    state: tauri::State<'_, AppState>,
    keep_id: String,
    drop_id: String,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let conn = &inner.opened.as_mut().ok_or("vault is locked")?.conn;
    goon_core::db::merge_items(conn, &keep_id, &drop_id).map_err(err)
}

// ---------- launch (#18) ----------

/// The importer stores local files as `file:///<path>` — decode back.
fn local_source_path(sources: &[goon_core::db::SourceRow]) -> Option<PathBuf> {
    let locals: Vec<PathBuf> = sources
        .iter()
        .filter(|s| s.site == "local")
        .filter_map(|s| s.url.strip_prefix("file:///").map(PathBuf::from))
        .collect();
    // Prefer something launchable (folder or exe) over a loose archive, so an
    // extracted folder (#17 for a zip, #137 for a rar) wins over the archive it came
    // from.
    locals
        .iter()
        .find(|p| {
            p.is_dir()
                || p.extension()
                    .is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"))
        })
        .cloned()
        .or_else(|| locals.first().cloned())
}

fn plan_for(state: &AppState, item_id: &str) -> Result<launcher::LaunchPlan, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let Some(d) = goon_core::db::get_item(&opened.conn, item_id).map_err(err)? else {
        return Err("item not found".into());
    };
    Ok(launcher::resolve(
        local_source_path(&d.sources).as_deref(),
        d.launch_path.as_deref(),
    ))
}

/// What launching would run (and why not) — never spawns.
#[tauri::command]
fn preview_launch(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<launcher::LaunchPlan, String> {
    plan_for(&state, &item_id)
}

/// Resolve and start it. Games keep running after the app closes.
///
/// Starting a game is also the only thing that ever records one (#125): the second the child
/// spawned goes into `items.last_launched`, which is the value the game shows and the value
/// the games grid now orders itself by. Nothing else writes it — not *Set launcher*, not a
/// mod or tool launch, not a game started by hand in Explorer — so the column can say *never
/// launched from here* about a game this app never spawned, instead of guessing at launches
/// it cannot see.
#[tauri::command]
fn launch_item(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<launcher::LaunchPlan, String> {
    let plan = plan_for(&state, &item_id)?;
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    launcher::launch(&plan, |secs| {
        if let Err(e) = goon_core::db::mark_launched(&opened.conn, &item_id, secs) {
            // The game is already running: losing its stamp is worth naming, not worth
            // failing the launch over. This is the one place the loss can be said, because
            // this is the only place a launch is ever recorded.
            eprintln!("launch: could not record this launch of {item_id}: {e}");
        }
    })
}

#[tauri::command]
fn set_launch_path(
    state: tauri::State<'_, AppState>,
    item_id: String,
    path: Option<String>,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::set_launch_path(&opened.conn, &item_id, path.as_deref(), &now_epoch())
        .map(|_| ())
        .map_err(err)
}

/// The same two values the launch plan is built from, so **Open Folder** and **▶ Launch**
/// cannot disagree about where the game is.
fn folder_for(state: &AppState, item_id: &str) -> Result<Option<launcher::FolderTarget>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let Some(d) = goon_core::db::get_item(&opened.conn, item_id).map_err(err)? else {
        return Err("item not found".into());
    };
    Ok(launcher::folder_to_open(
        local_source_path(&d.sources).as_deref(),
        d.launch_path.as_deref(),
    ))
}

/// Where **Open Folder** would take you, or nothing when there is no folder to open —
/// asked before the button is drawn, so a control that cannot work is never shown
/// (#119 is the button that always was).
#[tauri::command]
fn game_folder(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Option<launcher::FolderTarget>, String> {
    folder_for(&state, &item_id)
}

/// Resolve it and open it. The opening is the plugin's own `open_path`, which names no
/// shell binary of ours; the folder comes from the vault, not from the caller.
#[tauri::command]
fn open_game_folder(
    app: tauri::AppHandle,
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<launcher::FolderTarget, String> {
    use tauri_plugin_opener::OpenerExt;
    let target = folder_for(&state, &item_id)?.ok_or("this game has nothing on disk to open")?;
    app.opener()
        .open_path(&target.path, None::<&str>)
        .map_err(|e| format!("could not open {}: {e}", target.path))?;
    Ok(target)
}

// ---------- online match suggestions (#14) ----------

/// Search DLsite/f95 for every local-only game and store proposals.
#[tauri::command]
async fn find_matches(state: tauri::State<'_, AppState>) -> Result<ingest::MatchReport, String> {
    let job = state
        .jobs
        .start("matches")
        .ok_or("a match search is already running — see the activity strip")?;
    let report = ingest::find_matches(&state, &job).await;
    match &report {
        Ok(r) => job.finish(&format!(
            "{} scanned, {} with suggestions{}",
            r.scanned,
            r.with_suggestions,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
fn list_match_suggestions(
    state: tauri::State<'_, AppState>,
    limit: Option<i64>,
) -> Result<Vec<goon_core::db::SuggestionRow>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::list_suggestions(&opened.conn, limit.unwrap_or(200)).map_err(err)
}

#[tauri::command]
fn dismiss_suggestion(
    state: tauri::State<'_, AppState>,
    item_id: String,
    site: String,
    url: String,
) -> Result<(), String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::delete_suggestion(&opened.conn, &item_id, &site, &url).map_err(err)
}

#[tauri::command]
fn clear_item_suggestions(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<(), String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::clear_suggestions(&opened.conn, &item_id).map_err(err)
}

// ---------- vault video storage (#16, opt-in) ----------

#[tauri::command]
fn video_info(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<video::VideoInfo, String> {
    video::video_info(&state, &item_id)
}

#[tauri::command]
async fn store_video(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<video::VideoStoreReport, String> {
    let job = state
        .jobs
        .start("video")
        .ok_or("another video store is running — see the activity strip")?;
    let report = video::store_video(&state, &item_id, &job).await;
    match &report {
        Ok(r) => job.finish(&format!(
            "stored {} MB{}",
            r.stored_bytes / (1024 * 1024),
            if r.thumb_added {
                " + first-frame thumb"
            } else {
                ""
            }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
fn remove_stored_video(state: tauri::State<'_, AppState>, item_id: String) -> Result<(), String> {
    video::remove_stored_video(&state, &item_id)
}

// ---------- archive extraction (#17, rar added by #137) ----------

#[tauri::command]
fn extract_plan(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Option<extract::ExtractPlan>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    let Some(d) = goon_core::db::get_item(&opened.conn, &item_id).map_err(err)? else {
        return Err("item not found".into());
    };
    Ok(extract::plan(&d.sources))
}

/// Unpack the item's archive source — a zip, or since #137 a single-volume rar — next to
/// the archive, and link the folder so the game can actually be launched. Runs as an
/// observable job. A 7z and a split rar answer a refusal that names the archive.
#[tauri::command]
async fn extract_game(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<extract::ExtractReport, String> {
    let job = state
        .jobs
        .start("extract")
        .ok_or("another extraction is running — see the activity strip")?;
    let report = extract::extract_for_item(&state, &item_id, &job);
    match &report {
        Ok(r) => job.finish(&format!(
            "{} → {} entries{}",
            r.dest,
            r.entries,
            if r.source_added { " + linked" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

// ---------- archive contents (#94) ----------

/// The nth archive source of an item, by the same order `archive_contents` prints.
/// The webview names a position, never a path: a path of a file on this machine does
/// not cross to the webview (#79's rule, and #94 inherits it), and an index that no
/// longer exists answers a sentence rather than reading some other file.
fn archive_of(core: &Core, item_id: &str, index: usize) -> Result<PathBuf, String> {
    let sources = {
        let inner = core.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let Some(d) = goon_core::db::get_item(&opened.conn, item_id).map_err(err)? else {
            return Err("item not found".into());
        };
        d.sources
    };
    let found = archive::archives_in(&sources);
    found
        .get(index)
        .map(|(p, _)| p.clone())
        .ok_or_else(|| format!("this item has no archive number {index}"))
}

/// What one archive of this item holds: its entries, counted whole, plus the
/// archive-level sentences. Listing never decompresses and never writes, so this is
/// cheap enough to call when the item’s detail panel opens. The wire shape names a
/// container by its file name and never by the folder it sits in.
#[tauri::command]
fn archive_contents(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Vec<archive::Contents>, String> {
    archive::contents_for(&state.core, &item_id)
}

/// One entry of one archive, in the shape the viewer already speaks (#62/#79): a
/// still arrives as inline bytes, a video arrives as a stream url, and anything that
/// could not be read arrives with the sentence that says why.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArchiveFrame {
    name: String,
    /// "picture" | "video" | "other", from the entry's own name
    kind: &'static str,
    /// what the **bytes** turned out to be, from magic, or None when the reader
    /// recognised nothing (#46: the name is a claim, the bytes decide)
    mime: Option<String>,
    data: Option<String>,
    play: Option<String>,
    note: Option<String>,
}

#[tauri::command]
fn archive_entry(
    state: tauri::State<'_, AppState>,
    item_id: String,
    archive_index: usize,
    entry: String,
) -> Result<ArchiveFrame, String> {
    let path = archive_of(&state.core, &item_id, archive_index)?;
    let c = archive::contents(&path);
    let Some(e) = c.entries.iter().find(|x| x.name == entry) else {
        return Err(format!("{} has no entry named {entry}", c.label));
    };
    // The listing already knows this entry cannot be read — password-protected, a
    // method this build has no decoder for, no size in the index. Saying that
    // without trying is honest and cheap, and the reader repeats it if the index lied.
    if let Some(p) = &e.problem {
        return Ok(ArchiveFrame {
            name: entry,
            kind: e.media,
            mime: e.mime.clone(),
            data: None,
            play: None,
            note: Some(p.clone()),
        });
    }
    if e.media == "video" {
        // The ceilings live in the listing, which is what computed `e.problem` above:
        // one place per fact, and the grant step cannot hand out a token for an
        // entry the listing already refused.
        //
        // The bytes, not the name, decide whether there is a video here at all —
        // the same rule `sniff_file_video` applies to a loose file.
        let Some(mime) = archive::head_mime(&path, &entry) else {
            return Ok(ArchiveFrame {
                name: entry,
                kind: e.media,
                mime: None,
                data: None,
                play: None,
                note: Some("these bytes are not a video container this app knows".into()),
            });
        };
        let play = state
            .media
            .lock()
            .unwrap()
            .as_ref()
            .map(|s| s.grant_archive(path, entry.clone(), mime.to_string()));
        // The grant list is the only thing that makes this url answer, so no stream
        // means no url — and the viewer has to be told that rather than handed a
        // `src` that fails on its own.
        let note = play
            .is_none()
            .then(|| "no media stream is running for this vault".to_string());
        return Ok(ArchiveFrame {
            name: entry,
            kind: e.media,
            mime: Some(mime.to_string()),
            data: None,
            play,
            note,
        });
    }
    let got = archive::read_entry(&path, &entry, archive::MAX_ENTRY_BYTES)?;
    Ok(ArchiveFrame {
        name: entry,
        kind: e.media,
        mime: got.mime.map(str::to_string),
        data: Some(B64.encode(got.bytes)),
        play: None,
        note: None,
    })
}

// ---------- mods / tools (#25, D10) ----------

#[tauri::command]
fn list_mods(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<Vec<goon_core::db::ModRow>, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    goon_core::db::list_mods(&opened.conn, &item_id).map_err(err)
}

#[tauri::command]
fn add_mod(
    state: tauri::State<'_, AppState>,
    item_id: String,
    name: String,
    kind: String,
    path: String,
    args: Option<String>,
) -> Result<goon_core::db::ModRow, String> {
    if !matches!(kind.as_str(), "mtool" | "cheat" | "other" | "dll") {
        return Err("recipe kind must be mtool, cheat, other or dll".into());
    }
    let path = path.trim().to_string();
    if path.is_empty() {
        return Err("pick the tool's .exe first".into());
    }
    let name = {
        let n = name.trim().to_string();
        if n.is_empty() {
            std::path::Path::new(&path)
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "tool".into())
        } else {
            n
        }
    };
    let args = args.unwrap_or_default().trim().to_string();
    let now = crate::now_epoch();
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    let id = goon_core::db::add_mod(&opened.conn, &item_id, &name, &kind, &path, &args, &now)
        .map_err(err)?;
    let _ = goon_core::db::touch_item(&opened.conn, &item_id, &now);
    goon_core::db::get_mod(&opened.conn, &item_id, id)
        .map_err(err)?
        .ok_or_else(|| "mod vanished immediately after adding".to_string())
}

#[tauri::command]
fn delete_mod(
    state: tauri::State<'_, AppState>,
    item_id: String,
    mod_id: i64,
) -> Result<(), String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    if let Some(m) = goon_core::db::get_mod(&opened.conn, &item_id, mod_id).map_err(err)? {
        if m.status == "applied" {
            return Err("this mod is deployed — press Revert first (removing it now would strand the .flowbak backups)".into());
        }
    }
    if !goon_core::db::delete_mod(&opened.conn, &item_id, mod_id).map_err(err)? {
        return Err("that recipe is not on this item".into());
    }
    Ok(())
}

/// The folder a mod deploys into: the game's local source folder (or an exe
/// source's parent). None when the game isn't on disk.
fn game_folder_for(sources: &[goon_core::db::SourceRow]) -> Option<PathBuf> {
    let p = local_source_path(sources)?;
    if p.is_dir() {
        Some(p)
    } else if p.is_file() {
        p.parent().map(|x| x.to_path_buf())
    } else {
        None
    }
}

/// Deploy a dll/patch mod into the game folder with *.flowbak backups.
#[tauri::command]
fn apply_mod(
    state: tauri::State<'_, AppState>,
    item_id: String,
    mod_id: i64,
) -> Result<goon_core::db::ModRow, String> {
    let (m, game_dir) = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let m = goon_core::db::get_mod(&opened.conn, &item_id, mod_id)
            .map_err(err)?
            .ok_or("recipe not found")?;
        if m.kind != "dll" {
            return Err("only dll/patch mods can be deployed".into());
        }
        if m.status == "applied" {
            return Err("already deployed — revert first".into());
        }
        let d = goon_core::db::get_item(&opened.conn, &item_id)
            .map_err(err)?
            .ok_or("item not found")?;
        let dir = game_folder_for(&d.sources)
            .ok_or("the game is not on disk (link a folder or exe source first)")?;
        (m, dir)
    };
    let manifest = mods::apply(Path::new(&m.path), &game_dir)?;
    let json = serde_json::to_string(&manifest).map_err(err)?;
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault vanished mid-apply")?;
    goon_core::db::set_mod_status(&opened.conn, &item_id, mod_id, "applied", Some(&json))
        .map_err(err)?;
    let _ = goon_core::db::touch_item(&opened.conn, &item_id, &crate::now_epoch());
    goon_core::db::get_mod(&opened.conn, &item_id, mod_id)
        .map_err(err)?
        .ok_or_else(|| "mod vanished".to_string())
}

/// Restore originals from the manifest; returns per-file notes (missing
/// backups after a game update, etc.).
#[tauri::command]
fn revert_mod(
    state: tauri::State<'_, AppState>,
    item_id: String,
    mod_id: i64,
) -> Result<Vec<String>, String> {
    let (m, game_dir) = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let m = goon_core::db::get_mod(&opened.conn, &item_id, mod_id)
            .map_err(err)?
            .ok_or("recipe not found")?;
        if m.status != "applied" {
            return Err("nothing is deployed for this mod".into());
        }
        let d = goon_core::db::get_item(&opened.conn, &item_id)
            .map_err(err)?
            .ok_or("item not found")?;
        let dir =
            game_folder_for(&d.sources).ok_or("the game folder is not reachable right now")?;
        (m, dir)
    };
    let manifest: Vec<mods::ManifestEntry> =
        serde_json::from_str(m.manifest.as_deref().unwrap_or("[]")).map_err(err)?;
    let notes = mods::revert(&game_dir, &manifest);
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault vanished mid-revert")?;
    goon_core::db::set_mod_status(&opened.conn, &item_id, mod_id, "linked", None).map_err(err)?;
    Ok(notes)
}

/// What a recipe would run (and why not) — never spawns.
#[tauri::command]
fn preview_mod(
    state: tauri::State<'_, AppState>,
    item_id: String,
    mod_id: i64,
) -> Result<mods::ModLaunch, String> {
    let (m, game) = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let m = goon_core::db::get_mod(&opened.conn, &item_id, mod_id)
            .map_err(err)?
            .ok_or("recipe not found")?;
        if m.kind == "dll" {
            return Err("dll mods are deployed with Apply/Revert, not launched".into());
        }
        let Some(d) = goon_core::db::get_item(&opened.conn, &item_id).map_err(err)? else {
            return Err("item not found".into());
        };
        let game = launcher::resolve(
            local_source_path(&d.sources).as_deref(),
            d.launch_path.as_deref(),
        );
        (m, game)
    };
    Ok(mods::recipe(&m, &game))
}

/// Start the tool with its stored recipe. Tools keep running after we exit.
#[tauri::command]
fn launch_mod(
    state: tauri::State<'_, AppState>,
    item_id: String,
    mod_id: i64,
) -> Result<mods::ModLaunch, String> {
    let plan = preview_mod(state, item_id, mod_id)?;
    mods::launch(&plan)
}

// ---------- proxy / Tor (#24) ----------

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ProxySettings {
    proxy_url: Option<String>,
}

#[tauri::command]
fn get_proxy(state: tauri::State<'_, AppState>) -> Result<ProxySettings, String> {
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(ProxySettings {
        proxy_url: goon_core::db::get_meta(&opened.conn, "proxy_url"),
    })
}

/// Store (or clear with None) the proxy for every networked path.
/// Validated before saving so a typo can't silently disable enrichment.
#[tauri::command]
fn set_proxy(
    state: tauri::State<'_, AppState>,
    url: Option<String>,
) -> Result<ProxySettings, String> {
    let trimmed = url.map(|u| u.trim().to_string()).filter(|u| !u.is_empty());
    if let Some(u) = &trimmed {
        http::validate_proxy(u)?;
    }
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::set_meta(&opened.conn, "proxy_url", trimmed.as_deref()).map_err(err)?;
    Ok(ProxySettings {
        proxy_url: goon_core::db::get_meta(&opened.conn, "proxy_url"),
    })
}

// ---------- import (D13) — every import runs as a job ----------
// Async so Tauri runs them off the main thread: a 3000-link bookmark import
// must never freeze the window or block other commands.

#[tauri::command]
async fn import_game_folder(
    state: tauri::State<'_, AppState>,
    dir: String,
) -> Result<importer::GameImportReport, String> {
    let job = state
        .jobs
        .start("games")
        .ok_or("a game import is already running — see the activity strip")?;
    let report = importer::import_game_folder(&state, dir, &job);
    match &report {
        Ok(r) => job.finish(&format!(
            "{} imported, {} skipped{}",
            r.imported,
            r.skipped,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
async fn import_game_exe(
    state: tauri::State<'_, AppState>,
    exe: String,
) -> Result<importer::GameImportReport, String> {
    let job = state
        .jobs
        .start("games")
        .ok_or("a game import is already running — see the activity strip")?;
    let report = importer::import_game_exe(&state, exe, &job);
    match &report {
        Ok(r) => job.finish(&format!("{} imported", r.imported)),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
async fn import_game_archive(
    state: tauri::State<'_, AppState>,
    archive_path: String,
) -> Result<importer::GameImportReport, String> {
    let job = state
        .jobs
        .start("games")
        .ok_or("a game import is already running — see the activity strip")?;
    let report = importer::import_game_archive(&state, archive_path, &job);
    match &report {
        Ok(r) => job.finish(&format!("{} imported", r.imported)),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
async fn import_image_files(
    state: tauri::State<'_, AppState>,
    paths: Vec<String>,
) -> Result<importer::ImageImportReport, String> {
    let job = state
        .jobs
        .start("images")
        .ok_or("an image import is already running — see the activity strip")?;
    let report = importer::import_image_files(&state, paths, &job);
    match &report {
        Ok(r) => job.finish(&format!(
            "{} stored{}",
            r.images_stored,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
async fn import_bookmarks(
    state: tauri::State<'_, AppState>,
    path: String,
    fetch_online: bool,
) -> Result<bookmarks::BookmarkReport, String> {
    let job = state
        .jobs
        .start("bookmarks")
        .ok_or("a bookmark import is already running — see the activity strip")?;
    job.set_note(if fetch_online {
        "storing links, then fetching art politely"
    } else {
        "storing links (no network)"
    });
    let report = bookmarks::import_bookmarks(&state, path, fetch_online, &job).await;
    match &report {
        Ok(r) => job.finish(&format!(
            "{} imported, {} unrecognized{}",
            r.imported,
            r.unrecognized,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

#[tauri::command]
async fn import_video_files(
    state: tauri::State<'_, AppState>,
    paths: Vec<String>,
) -> Result<importer::VideoImportReport, String> {
    let job = state
        .jobs
        .start("videos")
        .ok_or("a video import is already running — see the activity strip")?;
    let report = importer::import_video_files(&state, paths, &job);
    match &report {
        Ok(r) => job.finish(&format!(
            "{} tracked, {} skipped{}",
            r.imported,
            r.skipped,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

// ---------- the facts job (#76 stage S7 / #78) ----------

/// *Measure my files*: one cancellable job that reads what each file says about
/// itself (size, length, pixels) and writes the `extension` tag for vaults written
/// before the writers recorded it. One job per kind, so a second click gets its own
/// sentence rather than a second sweep of the same library; the numbers it returns
/// are the same numbers `job.finish` prints, because a job that just says "done"
/// leaves the user guessing whether it looked at four files or forty thousand.
#[tauri::command]
async fn measure_files(state: tauri::State<'_, AppState>) -> Result<facts::FactsReport, String> {
    let job = state
        .jobs
        .start("facts")
        .ok_or("a measurement is already running — see the activity strip")?;
    job.set_note("reading what each file says about itself");
    let report = facts::measure(&state, &job).await;
    job.finish(&report.summary());
    Ok(report)
}

/// The two questions *Measure my files* asks before it is worth clicking, each
/// answered by an index probe (`LIMIT 1` existence checks) rather than a count:
/// does this vault still hold rows nobody has measured, and is the job running
/// right now? They stay two fields on purpose. "Not measured yet" and "already
/// measuring" are different sentences, and printing one label for both is the lie
/// invariant 27 is about.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FactsStatus {
    pending: bool,
    running: bool,
}

#[tauri::command]
fn facts_status(state: tauri::State<'_, AppState>) -> Result<FactsStatus, String> {
    let running = state
        .jobs
        .snapshot()
        .iter()
        .any(|j| j.kind == "facts" && !j.finished);
    let inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_ref().ok_or("vault is locked")?;
    Ok(FactsStatus {
        pending: goon_core::db::facts_pending(&opened.conn).map_err(err)?,
        running,
    })
}

// ---------- per-item re-enrichment (M2.6) ----------

#[tauri::command]
async fn re_enrich_item(
    state: tauri::State<'_, AppState>,
    item_id: String,
) -> Result<ingest::EnrichReport, String> {
    let job = state
        .jobs
        .start("enrich")
        .ok_or("an enrichment is already running — see the activity strip")?;
    job.set_note("re-fetching every source");
    let report = ingest::reenrich_item(&state, &item_id, &job).await;
    match &report {
        Ok(r) => job.finish(&format!(
            "{} of {} sources gave something{}",
            r.enriched,
            r.sources,
            if r.stopped { " (stopped)" } else { "" }
        )),
        Err(e) => job.finish(&format!("failed: {e}")),
    }
    report
}

/// #36: batch re-fetch ("Re-fetch metadata" in select mode). One observable
/// job (progress, current item, Stop — D15) over the same code path the
/// per-item button uses; nothing else is blocked while it runs.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RefetchSummary {
    items: usize,
    enriched: usize,
    sources: usize,
    failed: usize,
    stopped: bool,
}

#[tauri::command]
async fn re_enrich_items(
    state: tauri::State<'_, AppState>,
    item_ids: Vec<String>,
) -> Result<RefetchSummary, String> {
    let n = item_ids.len();
    if n == 0 {
        return Err("nothing selected".into());
    }
    let job = state
        .jobs
        .start("enrich")
        .ok_or("an enrichment is already running — see the activity strip")?;
    let mut sum = RefetchSummary {
        items: n,
        enriched: 0,
        sources: 0,
        failed: 0,
        stopped: false,
    };
    for (i, id) in item_ids.iter().enumerate() {
        if job.cancelled() {
            sum.stopped = true;
            sum.items = i;
            break;
        }
        job.set_progress(i, n, id);
        // #49: the worker gets a *child* handle. Its per-source counts land in
        // the nested `sub_*` fields instead of replacing this batch's `i/n`,
        // which is what made the strip read `0/1` for the whole run.
        let scope = job.child();
        match ingest::reenrich_item(&state, id, &scope).await {
            Ok(r) => {
                sum.enriched += r.enriched;
                sum.sources += r.sources;
            }
            Err(_) => sum.failed += 1,
        }
    }
    let failed_note = if sum.failed > 0 {
        format!(" · {} item(s) failed", sum.failed)
    } else {
        String::new()
    };
    job.finish(&format!(
        "{} of {} items done · {} of {} sources gave something{}",
        sum.items,
        n,
        sum.enriched,
        sum.sources,
        if sum.stopped {
            " (stopped)"
        } else {
            failed_note.as_str()
        }
    ));
    Ok(sum)
}

/// #73: **Store selected** — pull the bytes in for whatever of the selection is
/// applicable, and report what it skipped and why. The ids come from `search_item_ids`
/// (the same predicate the grid reads), so the whole match set is in scope, not the
/// loaded page; the classification, the polite per-site lanes and the byte ceilings
/// all live in [`bulkstore`], which reuses the per-item store paths rather than a
/// parallel downloader. Zero-applicable is reported as zero-applicable, never as a
/// success. One cancellable job (kind `store`) carries the real numbers in the strip.
#[tauri::command]
async fn store_selected(
    state: tauri::State<'_, AppState>,
    item_ids: Vec<String>,
) -> Result<bulkstore::BulkStoreReport, String> {
    bulkstore::store_selected(&state, item_ids).await
}

#[tauri::command]
fn add_source(
    state: tauri::State<'_, AppState>,
    item_id: String,
    url: String,
) -> Result<String, String> {
    let cls = ingest::classify(&url).ok_or("not a recognised source link")?;
    {
        // honour the Sources toggles before linking (mirrors default off)
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let default_on = !ingest::is_mirror_site(&cls.site);
        if !goon_core::db::site_enabled(&opened.conn, &cls.site, default_on) {
            return Err(format!("{} is switched off under Settings", cls.site));
        }
    }
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    if goon_core::db::source_exists(&opened.conn, &cls.site, &url) {
        return Err("that exact link is already tracked somewhere".into());
    }
    let created = goon_core::db::insert_source(
        &opened.conn,
        &item_id,
        &cls.site,
        &url,
        cls.remote_id.as_deref(),
        None,
    )
    .map_err(err)?;
    if !created {
        return Err("already tracked".into());
    }
    Ok(cls.site)
}

#[tauri::command]
fn remove_source(
    state: tauri::State<'_, AppState>,
    item_id: String,
    source_id: i64,
) -> Result<(), String> {
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    goon_core::db::delete_source(&opened.conn, &item_id, source_id)
        .map(|_| ())
        .map_err(err)
}

#[tauri::command]
fn delete_items(state: tauri::State<'_, AppState>, ids: Vec<String>) -> Result<usize, String> {
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault is locked")?;
    let mut n = 0;
    for id in &ids {
        if goon_core::db::delete_item(&opened.conn, id).is_ok() {
            n += 1;
        }
    }
    Ok(n)
}

// ---------- activity (jobs) ----------

#[tauri::command]
fn list_jobs(state: tauri::State<'_, AppState>) -> Vec<jobs::JobInfo> {
    state.jobs.snapshot()
}

#[tauri::command]
fn cancel_job(state: tauri::State<'_, AppState>, id: u64) {
    state.jobs.cancel(id);
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    use tauri::Manager;

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."));

    let locked = Arc::new(AtomicBool::new(true));

    // #61: where the app's own data lives, settled before any window exists. Tauri roots the
    // webview's profile at `path().app_local_data_dir()`, which on Windows is
    // `%LOCALAPPDATA%\<identifier>` — outside the folder the app lives in, and named after it. The
    // override roots every app directory beside the exe instead. When that folder cannot be written
    // the override is left unset and `app_data` says so in one line: tauri's own way of handling a
    // path WebView2 cannot use is to log it and fall back silently, and a silent move out of the
    // app's folder is exactly what this card was raised about.
    let mut ctx = tauri::generate_context!();
    let (app_data, data_root) = app_dirs::decide(&exe_dir, &ctx.config().identifier);
    ctx.config_mut().app.app_directories_override =
        data_root.map(tauri::utils::config::AppDirectoriesOverride::Root);

    // #101: where the browser profile lives, settled before a window exists. A change
    // made in the running app is only an intention until this moment: every window is a
    // webview, and WebView2 holds the profile's files open, so a copy taken now cannot
    // be verified as complete. Startup is the one moment the old folder is free, so the
    // copy, the check, the switch and the delete all happen here, and a move that
    // cannot finish leaves the old profile in place and says so.
    let app_dir = PathBuf::from(&app_data.path);
    if let Some(reason) = webprofile::settle(&app_dir) {
        eprintln!("web profile: the move did not finish: {reason}");
    }
    // A chosen folder this start cannot write is not used, and the reason is kept to
    // show — the same rule #61 wrote for the app's own folder, because tauri's answer
    // to a path WebView2 cannot use is to log and fall back silently.
    let (web_data_dir, web_data_note) = webprofile::usable_for_start(&app_dir);
    // Only the replaced-default case writes a data directory into the config: the
    // default run keeps taking tauri's own answer exactly as #61 left it. An absolute
    // `dataDirectory` is passed through unchanged (tauri-2.12.5 `src/webview/mod.rs:398`,
    // and `src/manager/webview.rs:562` respects a data directory the caller set), which
    // is what lets every window share one profile folder. A window opened later takes
    // the same folder from `AppState`, and both paths are said out loud: a profile
    // living somewhere other than where this app says it lives is what #61 was raised
    // about, and silence is how it happens.
    if let Some(dir) = web_data_dir.as_ref() {
        let pointed = webprofile::point_windows(Some(dir), &mut ctx.config_mut().app.windows);
        eprintln!(
            "web profile: {pointed} config window(s) rooted at {} (chosen folder)",
            dir.display()
        );
    }

    // Resolve vault at startup: pointer → volume label/path; fallback to a
    // default folder beside the exe (handy for dev and single-folder use).
    let mut vault_root = goon_locator::load(&exe_dir).and_then(|p| goon_locator::resolve(&p));
    if vault_root.is_none() {
        let default = exe_dir.join("goonflow-vault");
        if goon_vault::is_vault_dir(&default) {
            vault_root = Some(default);
        }
    }

    let core = Core {
        inner: Arc::new(Mutex::new(Inner {
            vault_root,
            opened: None,
            booru_api_base: None,
            vault_gen: AtomicU64::new(0),
        })),
        jobs: Arc::new(Jobs::default()),
        queue: Arc::new(queue::SiteQueue::default()),
    };
    let (companion, pairing) = match companion::start(locked.clone(), core.clone()) {
        Ok(pair) => (Some(pair.0), Some(pair.1)),
        Err(e) => {
            eprintln!("companion API disabled: {e}");
            (None, None)
        }
    };

    let state = AppState {
        core,
        exe_dir,
        app_data,
        web_data_dir,
        web_data_note,
        companion,
        pairing,
        locked,
        hidden: Arc::new(AtomicBool::new(false)),
        panic_hold: Arc::new(AtomicBool::new(false)),
        panic_gen: Arc::new(AtomicU64::new(0)),
        nuked: Arc::new(AtomicBool::new(false)),
        panic_fault: Arc::new(Mutex::new(None)),
        media: Mutex::new(None),
    };

    let app = tauri::Builder::default()
        // #41: first plugin, per the plugin's own requirement. A second launch
        // reveals the instance that is already running (it may be sitting
        // hidden after a panic tap — that is exactly when you launch again) and
        // clears the hidden flag, instead of starting a second app that could
        // never register the panic key because the first one owns it.
        //
        // #22 added the other half of the same ask: a second launch — and a
        // middle-click on the taskbar icon, which is the shell asking for another
        // instance — opens **one more window** on the core that is already running,
        // because that is the way a person reaches for a second window. With no vault
        // open it stops at the reveal: a second setup box, or a second lock screen,
        // answers nothing. The panic key hides and locks together, so a launch that
        // finds the app hidden always finds no vault open too, and the reveal alone is
        // what #41 wrote for that case.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            // Reveal every window this instance has, not only the config one: after
            // #22 a second window may be the only thing the user left open.
            let ws = app_windows(app);
            for w in &ws {
                let _ = w.unminimize();
                let _ = w.show();
            }
            if let Some(w) = ws.last() {
                let _ = w.set_focus();
            }
            let Some(st) = app.try_state::<AppState>() else {
                eprintln!("second launch: no state to answer from, so no window was added");
                return;
            };
            st.hidden.store(false, Ordering::SeqCst);
            let unlocked = st
                .inner
                .lock()
                .map(|inner| inner.opened.is_some())
                .unwrap_or(false);
            if !unlocked {
                eprintln!(
                    "second launch: revealed {} window(s); no vault open here, so none added",
                    ws.len()
                );
                return;
            }
            // Building the window *inside* this callback is the wedge m103 measured for
            // `open_window`: the callback runs in the event loop, and `build()` waits on that
            // same loop. A worker thread is what an async command's body gets, and it is what
            // works — so the new window lands a moment after the reveal, which is also how it
            // reads from the taskbar.
            let handle = app.clone();
            std::thread::spawn(move || {
                let title = handle
                    .try_state::<AppState>()
                    .and_then(|st| read_chrome(&st.exe_dir))
                    .unwrap_or_else(|| "Flow".to_string());
                match open_extra_window(&handle, title) {
                    Ok(i) => eprintln!(
                        "second launch: window {} at {},{} {}x{} (placed={})",
                        i.label, i.x, i.y, i.width, i.height, i.placed
                    ),
                    Err(e) => eprintln!("second launch: no window opened: {e}"),
                }
            });
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(move |app, shortcut, event| {
                    let pressed =
                        event.state() == tauri_plugin_global_shortcut::ShortcutState::Pressed;
                    eprintln!("panic hotkey event: {:?}", event.state());
                    panic_event(app, pressed, shortcut.mods);
                })
                .build(),
        )
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            app_status,
            build_info,
            open_window,
            list_windows,
            close_window,
            pair_browser,
            default_vault_dir,
            list_volumes,
            create_vault,
            attach_vault,
            unlock,
            lock,
            nuke_vault,
            reset_pointer,
            kind_stats,
            site_stats,
            search_items,
            search_item_ids,
            filter_suggest,
            get_thumbs,
            media_for_item,
            media_frame_bytes,
            disk_play_url,
            link_play_url,
            source_images,
            store_source_image,
            update_item,
            delete_item,
            set_complete,
            clip_url,
            get_item,
            add_item_tag,
            remove_item_tag,
            known_sites,
            get_site_settings,
            set_site_setting,
            check_site_cookie,
            clear_site_cookie,
            check_updates,
            list_updates,
            pairing_suggestions,
            dismiss_pair,
            merge_items,
            import_game_folder,
            import_game_exe,
            import_game_archive,
            import_image_files,
            import_bookmarks,
            import_video_files,
            facts_status,
            measure_files,
            re_enrich_item,
            re_enrich_items,
            store_selected,
            add_source,
            remove_source,
            delete_items,
            preview_launch,
            game_folder,
            open_game_folder,
            launch_item,
            set_launch_path,
            find_matches,
            list_match_suggestions,
            dismiss_suggestion,
            clear_item_suggestions,
            video_info,
            store_video,
            remove_stored_video,
            extract_plan,
            extract_game,
            archive_contents,
            archive_entry,
            list_mods,
            add_mod,
            delete_mod,
            preview_mod,
            launch_mod,
            apply_mod,
            revert_mod,
            get_proxy,
            set_proxy,
            panic_info,
            panic_status,
            set_panic_hotkey,
            nuke_drill,
            get_chrome,
            set_chrome,
            scrub_now,
            get_scrub_settings,
            set_scrub_on_lock,
            get_playback_settings,
            set_playback_settings,
            get_media_store_settings,
            set_media_store_folder,
            set_media_store_threshold,
            get_profile_location,
            set_profile_location,
            mcp_pointer::get_mcp_settings,
            mcp_pointer::set_mcp_enabled,
            list_jobs,
            cancel_job
        ])
        .build(ctx)
        .expect("error while building The Goon Flow");

    // Arm the panic key before anything else can go wrong — it must always
    // be pressable, even if the vault is locked or a source is down.
    register_panic_keys(app.handle(), None);

    // Decoy window title (#27). Config windows are only guaranteed to exist
    // once the loop is running, so push it on Ready.
    let chrome_exe_dir = app.state::<AppState>().exe_dir.clone();

    app.run(move |app, event| match event {
        tauri::RunEvent::Ready => apply_chrome(app, &chrome_exe_dir),
        // #134: the pointer file is the app saying "there is a live door into my vault here". A run
        // that is on its way out is not saying that, so the file goes on the way out — and again
        // once the loop has ended, because a lock on the way out ends the vault session too and
        // the second call is the one that catches an exit with the vault still open.
        tauri::RunEvent::ExitRequested { .. } | tauri::RunEvent::Exit => {
            if let Some(state) = app.try_state::<AppState>() {
                mcp_pointer::clear_for(&state);
            }
        }
        _ => {}
    });
}

#[cfg(test)]
mod integration_tests {
    use super::*;

    /// #83: the guard's own teardown, measured instead of promised. The whole fix rests on
    /// one claim — a folder a test made goes away on every way out of the test — so that
    /// claim is tested here rather than left to prose, and `tools\scratch-census.js` is the
    /// outside check on it.
    #[test]
    fn the_scratch_guard_removes_the_folder_it_made() {
        // `GOON_KEEP_SCRATCH=1` is the guard's own escape hatch: it keeps folders on purpose,
        // so in that run the assertions about a folder being *gone* cannot hold. They are
        // skipped there and printed as skipped — a kept folder is not a passing check, and
        // printing nothing would let the hatch report green for a rule it switched off.
        let kept = std::env::var("GOON_KEEP_SCRATCH").is_ok_and(|v| v == "1");
        if kept {
            println!("SKIP the gone-assertions: GOON_KEEP_SCRATCH=1 keeps scratch on purpose");
        }
        let record = std::sync::Arc::new(std::sync::Mutex::new(None::<PathBuf>));

        // Normal end of scope.
        let left;
        {
            let s = Scratch::new("goonflow-guard", "scope");
            left = s.path().to_path_buf();
            assert!(left.is_dir(), "the guard makes the folder it promises");
        }
        if !kept {
            assert!(!left.exists(), "the folder goes when the guard goes");
        }

        // Early return, the shape the suite actually uses: a helper hands the folder to its
        // caller, and the caller stops at `?` instead of reaching its last line.
        {
            fn stops_early(
                rec: &std::sync::Arc<std::sync::Mutex<Option<PathBuf>>>,
            ) -> Result<(), String> {
                let s = Scratch::new("goonflow-guard", "early");
                *rec.lock().unwrap() = Some(s.path().to_path_buf());
                let stop: Result<(), String> = Err(String::from("stop here on purpose"));
                stop?;
                Ok(())
            }
            let err = stops_early(&record).unwrap_err();
            assert_eq!(err, "stop here on purpose");
        }
        if !kept {
            let early = record
                .lock()
                .unwrap()
                .clone()
                .expect("the early-return folder was made");
            assert!(
                !early.exists(),
                "an early `?` still removes its scratch: {early:?}"
            );
        }

        // The panic path, which is the one the census counted: a *failing* test is the run
        // whose folder used to stay. Panics on purpose inside the scope and catches it, so the
        // unwind is measured rather than assumed. The `guard-probe` line this prints in the log
        // is the test working, not a test failing.
        {
            let probe = record.clone();
            *probe.lock().unwrap() = None;
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                let s = Scratch::new("goonflow-guard", "unwind");
                *probe.lock().unwrap() = Some(s.path().to_path_buf());
                panic!("guard-probe: this panic is on purpose, it measures the unwind path");
            }))
            .is_err();
            assert!(
                panicked,
                "the probe really panicked, so the drop really ran"
            );
        }
        if !kept {
            let was = record
                .lock()
                .unwrap()
                .clone()
                .expect("the panicking folder was made");
            assert!(
                !was.exists(),
                "a panicking test still removes its scratch: {was:?}"
            );
        }

        // `cleanup()` is callable, so a test can *assert* its own scratch is gone rather than
        // trusting `Drop` — and calling it twice is not an error, because an already-absent
        // folder is the success case. It removes whatever it is given, hatch or no hatch: the
        // hatch is about `Drop`, and a test that asks for its folder back gets it.
        let mut s = Scratch::new("goonflow-guard", "cleanup");
        let p = s.path().to_path_buf();
        assert!(
            p.is_dir(),
            "cleanup is asked to remove a folder that exists"
        );
        s.cleanup().expect("cleanup reports success");
        assert!(
            !p.exists(),
            "cleanup removes the folder it was asked to remove"
        );
        s.cleanup().expect("and is idempotent");
    }

    /// #27: the decoy chrome file round-trips and sanitizes on read, so a
    /// hand-edited chrome.cfg can never smuggle junk into a window title.
    #[test]
    fn chrome_cfg_roundtrip_and_sanitizing() {
        let d = Scratch::new("goonflow-chrome", "cfg");

        assert_eq!(read_chrome(&d), None, "no file = no decoy");
        std::fs::write(chrome_path(&d), "Flow Notes\nonly first line counts\n").unwrap();
        assert_eq!(read_chrome(&d).as_deref(), Some("Flow Notes"));

        assert_eq!(
            sanitize_chrome("  a\u{7}b  ").as_deref(),
            Some("ab"),
            "control chars stripped"
        );
        assert_eq!(sanitize_chrome("   "), None, "blank = absent");
        assert_eq!(sanitize_chrome(&"x".repeat(65)), None, "over-long refused");

        std::fs::write(chrome_path(&d), "\n").unwrap();
        assert_eq!(read_chrome(&d), None, "empty first line = no decoy");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #23: the crypto-erase drill proves the real nuke path on a throwaway
    /// vault — build it, nuke it, nothing may survive.
    #[test]
    fn nuke_drill_leaves_nothing_behind() {
        let r = run_nuke_drill();
        assert!(r.is_ok(), "drill failed: {}", r.unwrap_err());
    }

    /// #75: Nuke has to destroy a **file-class** row's bytes, not only the vault folder that
    /// no longer holds them — those bytes are decrypted, which is the whole point of filing
    /// them. This runs the erase `nuke_core` runs, on a throwaway vault holding one spilled
    /// clip, and asks two questions of the filesystem: is the clip gone, and is a file the
    /// app never wrote, sitting in the same picked folder, still there?
    #[test]
    fn the_erase_nuke_runs_destroys_a_file_row_and_spares_what_the_app_never_wrote() {
        let tmp = Scratch::new("goonflow-erase", "root");
        let vault = tmp.join("vault");
        let picked = tmp.join("picked");
        std::fs::create_dir_all(&picked).unwrap();

        let key = goon_vault::create_keyfile(&vault, "hunter2").unwrap();
        let store = {
            let conn = goon_vault::open_db(&vault, &key).unwrap();
            goon_core::db::init_schema(&conn).unwrap();
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('e','game','t','0','0')",
                [],
            )
            .unwrap();
            goon_core::db::set_meta(&conn, "media.folder", Some(&picked.display().to_string()))
                .unwrap();
            goon_core::db::set_meta(&conn, "media.threshold_mb", Some("1")).unwrap();
            assert!(
                goon_core::media::put_video(&conn, "e", "video/mp4", &drill_clip()),
                "the clip stores as a file, which is the thing being destroyed"
            );
            let store = goon_core::media::DiskStore::from_conn(&conn).expect("a folder is set");
            // the connection goes before the shred: while the SQLCipher file is open Windows
            // refuses to remove the folder that holds it, exactly as in nuke_core
            store
        };
        drop(key);

        let in_folder: Vec<PathBuf> = std::fs::read_dir(store.dir())
            .expect("the folder the row names")
            .flatten()
            .map(|e| e.path())
            .collect();
        assert_eq!(
            in_folder.len(),
            1,
            "the clip is the one thing in our folder"
        );
        let clip = &in_folder[0];
        assert!(
            clip.is_file(),
            "the clip is bytes on disk, not a row's BLOB"
        );
        std::fs::write(picked.join("holiday.txt"), b"the user's own file").unwrap();

        erase_everything(&vault, Some(&store)).expect("the erase runs");

        assert!(!clip.exists(), "the spilled clip survived the erase");
        assert!(
            !store.dir().exists(),
            "the app's own folder survived it: {:?}",
            std::fs::read_dir(store.dir())
                .map(|rd| rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into())
                    .collect::<Vec<String>>())
                .unwrap_or_default()
        );
        let left: Vec<String> = std::fs::read_dir(&vault)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into())
                    .collect()
            })
            .unwrap_or_default();
        assert!(left.is_empty(), "the vault folder kept: {left:?}");
        assert!(
            picked.join("holiday.txt").is_file(),
            "a file this app never wrote was destroyed by its erase"
        );
    }

    /// #23: the scrubber removes exactly thumbcache_*.db and nothing else.
    #[test]
    fn scrubber_only_touches_thumbcache_files() {
        let d = Scratch::new("goonflow-scrub", "thumbcache");
        for f in [
            "thumbcache_1.db",
            "thumbcache_99.db",
            "keepme.db",
            "thumbcache_notes.txt",
        ] {
            std::fs::write(d.join(f), b"x").unwrap();
        }
        let (gone, busy) = scrub_cache_dir(&d);
        assert_eq!((gone, busy), (2, 0));
        assert!(!d.join("thumbcache_1.db").exists());
        assert!(!d.join("thumbcache_99.db").exists());
        assert!(d.join("keepme.db").exists());
        assert!(d.join("thumbcache_notes.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// #75: the scrub reaches the folder the user picked, because that is the folder
    /// Explorer has been shown and what it wrote there is a copy of what the person looked
    /// at. It removes **one name**: the vault's own files in the same folder belong to their
    /// rows, and a folder outside the app's own belongs to the user.
    #[test]
    fn the_scrub_removes_explorers_thumbnails_in_the_media_folder_and_nothing_else() {
        let d = Scratch::new("goonflow-mediascrub", "media");
        let ours = d.join(goon_core::media::MEDIA_SUBFOLDER);
        std::fs::create_dir_all(&ours).unwrap();
        for f in ["Thumbs.db", "desktop.ini"] {
            std::fs::write(ours.join(f), b"explorer's own").unwrap();
        }
        let clip = ours.join("a".repeat(64));
        std::fs::write(&clip, b"the bytes a row points at").unwrap();
        // Explorer also writes a database in the folder the user picked, outside the one
        // this app owns. Reaching it would be reaching a folder the app was never given.
        std::fs::write(d.join("Thumbs.db"), b"not ours to clean").unwrap();

        assert_eq!(
            scrub_media_dir(&ours),
            1,
            "one name, whatever else is in there"
        );
        assert!(!ours.join("Thumbs.db").exists(), "Explorer's copy is gone");
        assert!(
            clip.is_file(),
            "the file a row names stays — only that row may delete it"
        );
        assert!(
            ours.join("desktop.ini").is_file(),
            "one name, not a pattern"
        );
        assert!(
            d.join("Thumbs.db").is_file(),
            "outside the app's folder nothing is touched"
        );
        assert_eq!(scrub_media_dir(&ours), 0, "a second pass has nothing to do");
        assert_eq!(
            scrub_media_dir(&d.join("no-such-folder")),
            0,
            "a folder that is not there answers 0"
        );
    }

    /// #102 + #75: every number the screen prints is read back out of the vault, in both
    /// directions — an unset folder is off, a size nobody set is the stated default, junk is
    /// that same default rather than "everything is a file", and clearing the folder does not
    /// pretend the files it named have disappeared.
    #[test]
    fn the_media_store_screen_reads_what_the_vault_actually_says() {
        let conn = Connection::open_in_memory().unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('m','game','t','0','0')",
            [],
        )
        .unwrap();

        let s = read_media_store(&conn);
        assert_eq!(s.folder, "", "no folder picked is the rule off");
        assert_eq!(
            (s.threshold_mb, s.default_threshold_mb),
            (
                goon_core::media::DEFAULT_SPILL_MB,
                goon_core::media::DEFAULT_SPILL_MB
            ),
            "the default is printed, not inferred from an empty box"
        );
        assert_eq!(
            s.subfolder,
            goon_core::media::MEDIA_SUBFOLDER,
            "the panel says which part is ours"
        );
        assert_eq!(
            (s.on_disk_rows, s.on_disk_bytes),
            (0, 0),
            "nothing out there yet"
        );

        let d = Scratch::new("goonflow-mediastore", "media");
        goon_core::db::set_meta(&conn, "media.folder", Some(&d.display().to_string())).unwrap();
        goon_core::db::set_meta(&conn, "media.threshold_mb", Some("1")).unwrap();
        let clip = drill_clip();
        assert!(goon_core::media::put_video(&conn, "m", "video/mp4", &clip));
        let s = read_media_store(&conn);
        assert_eq!(
            s.folder,
            d.display().to_string(),
            "the folder the vault was given"
        );
        assert_eq!(s.threshold_mb, 1, "the size the vault was given");
        assert_eq!(
            (s.on_disk_rows, s.on_disk_bytes),
            (1, clip.len() as i64),
            "and what the rule has actually done to this vault"
        );
        assert!(
            d.join(goon_core::media::MEDIA_SUBFOLDER).is_dir(),
            "the folder is made on the way in"
        );

        goon_core::db::set_meta(&conn, "media.threshold_mb", Some("many")).unwrap();
        assert_eq!(
            read_media_store(&conn).threshold_mb,
            goon_core::media::DEFAULT_SPILL_MB,
            "`many` cannot mean every row is a file, so the screen prints the default"
        );

        // Clearing the folder turns the rule off for what comes next and says plainly that
        // what is already out there is still out there — bytes on a disk do not vanish
        // because the vault stopped knowing where they are.
        goon_core::db::set_meta(&conn, "media.folder", None).unwrap();
        let s = read_media_store(&conn);
        assert_eq!(s.folder, "", "the box is empty again");
        assert_eq!(s.threshold_mb, goon_core::media::DEFAULT_SPILL_MB);
        assert_eq!(
            s.on_disk_rows, 1,
            "the file is still there, and the screen says so"
        );
    }

    /// Regression for the M0 field report: nested game folders and the placeholder
    /// binding bug in the old `list_items` made imports look like they stored nothing.
    /// The grid reads through the query engine now, so the round trip is measured there.
    #[test]
    fn import_then_list_roundtrip_on_real_vault() {
        let tmp = Scratch::new("goonflow-it", "roundtrip");
        let vault = tmp.join("vault");
        let games = tmp.join("games");

        let g = games.join("by-engine").join("Game X [v2.0]");
        std::fs::create_dir_all(g.join("game")).unwrap();
        std::fs::create_dir_all(g.join("renpy")).unwrap();
        std::fs::write(g.join("game").join("s.rpy"), "//").unwrap();

        let key = goon_vault::create_keyfile(&vault, "hunter2").unwrap();
        let conn = goon_vault::open_db(&vault, &key).unwrap();
        goon_core::db::init_schema(&conn).unwrap();

        let state = AppState {
            core: Core {
                inner: Arc::new(Mutex::new(Inner {
                    vault_root: Some(vault.clone()),
                    opened: Some(OpenedVault { conn, _key: key }),
                    ..Default::default()
                })),
                jobs: Arc::new(Jobs::default()),
                queue: Arc::new(queue::SiteQueue::default()),
            },
            exe_dir: tmp.to_path_buf(),
            // #61: the status carries where the app's own data lives. This fixture states the
            // fallback shape so the status's own test sees the field without the test writing a
            // profile anywhere: no webview ever started here.
            app_data: app_dirs::AppData {
                inside: false,
                path: tmp.join(app_dirs::APP_DATA_DIR_NAME).display().to_string(),
                reason: Some("fixture: this vault never started a webview".to_string()),
            },
            // #101: no webview started here either, so nothing overrode the default
            // folder and no move is waiting.
            web_data_dir: None,
            web_data_note: None,
            companion: None,
            pairing: None,
            locked: Arc::new(AtomicBool::new(false)),
            hidden: Arc::new(AtomicBool::new(false)),
            panic_hold: Arc::new(AtomicBool::new(false)),
            panic_gen: Arc::new(AtomicU64::new(0)),
            nuked: Arc::new(AtomicBool::new(false)),
            panic_fault: Arc::new(Mutex::new(None)),
            media: Mutex::new(None),
        };
        // The vault inside this folder is open by the time the test finishes, and Windows
        // will not remove a folder that still holds an open file — so the guard is told
        // whose vault it is holding (#83). Bound with an underscore because the test reads
        // nothing from the folder after this: its whole job is the teardown.
        let _scratch = tmp.holding_vault(&state);

        let job = state.jobs.start("games").unwrap();
        let report =
            importer::import_game_folder(&state, games.display().to_string(), &job).unwrap();
        job.finish("done");
        assert_eq!(report.imported, 1, "titles = {:?}", report.titles);

        let snap = state.jobs.snapshot();
        assert!(snap.iter().any(|j| j.kind == "games" && j.finished));

        let inner = state.inner.lock().unwrap();
        let conn = &inner.opened.as_ref().unwrap().conn;
        // An empty query in the games scope is the whole games view: the page and the
        // number beside it come from one predicate.
        let empty = goon_core::query::Plan::default();
        let page = goon_core::db::search_items(
            conn,
            goon_core::query::Scope::Games,
            &empty,
            300,
            None,
            true,
        )
        .unwrap();
        assert_eq!(page.items.len(), 1, "imported but the grid showed nothing");
        assert_eq!(page.items[0].title, "Game X");
        assert_eq!(page.items[0].version.as_deref(), Some("2.0"));
        assert_eq!(
            page.total,
            Some(1),
            "the paired total counts the same predicate"
        );
        assert_eq!(
            goon_core::db::search_item_ids(conn, goon_core::query::Scope::Games, &empty).unwrap(),
            [page.items[0].id.clone()],
            "select-all sees the row the page shows"
        );
        assert!(
            goon_core::db::search_item_ids(conn, goon_core::query::Scope::Media, &empty)
                .unwrap()
                .is_empty(),
            "and the other view still cannot see it: D14 is enforced in the SQL"
        );
        drop(inner);
    }

    /// v10 (#76) backfills `media.bytes = length(data)` and every `size>` query
    /// reads that column, so the fact is only honest if the encrypted engine
    /// reports the same length as the plaintext. Measured here against a body
    /// big enough to span many SQLCipher pages, on a real encrypted vault.
    #[test]
    fn encrypted_media_length_equals_the_plaintext_length() {
        let tmp = Scratch::new("goonflow-bytes", "length");
        let vault = tmp.join("vault");

        let key = goon_vault::create_keyfile(&vault, "hunter2").unwrap();
        let conn = goon_vault::open_db(&vault, &key).unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        assert!(goon_core::db::schema_version(&conn).unwrap() >= goon_core::SCHEMA_VERSION);

        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('m1','post','t','0','0')",
            [],
        )
        .unwrap();
        let mut blob = b"\x89PNG\r\n\x1a\n".to_vec();
        blob.resize(1024 * 1024 + 37, 0x5a);

        assert!(goon_core::media::put_full_image(&conn, "m1", &blob));
        let written: i64 = conn
            .query_row("SELECT bytes FROM media WHERE item_id = 'm1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(written as usize, blob.len(), "writer's byte count");

        // and the exact statement the v10 backfill runs
        conn.execute("UPDATE media SET bytes = NULL WHERE item_id = 'm1'", [])
            .unwrap();
        conn.execute(
            "UPDATE media SET bytes = length(data) WHERE bytes IS NULL",
            [],
        )
        .unwrap();
        let backfilled: i64 = conn
            .query_row("SELECT bytes FROM media WHERE item_id = 'm1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            backfilled as usize,
            blob.len(),
            "length(data) under SQLCipher must match the plaintext"
        );
        let stored: Vec<u8> = conn
            .query_row("SELECT data FROM media WHERE item_id = 'm1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(stored, blob, "the bytes themselves round-trip");
        // No manual delete: `conn` drops first (reverse declaration order closes the vault
        // file), and the guard removes the folder (#83).
    }

    /// #76 S4: the wire helper that turns `view:` + box text into a plan. This is
    /// the one place a command can get the view wrong, so it is tested as itself:
    /// an unknown view word is refused by name, a bad query keeps the grammar's
    /// own sentence, and an empty box is the whole library rather than an error.
    ///
    /// These plan without a vault (`plan()`), because there is no vault here: the shape
    /// rule (decision 13) needs to ask the database two questions, and a test that is
    /// about the **view word** must not depend on what a fixture happens to contain. The
    /// shape itself is pinned in `goon-core`, where a connection exists.
    #[test]
    fn the_query_wire_refuses_a_wrong_view_before_it_reads_the_vault() {
        let (scope, parsed) = parsed_query("games", Some("status:wishlist".into())).unwrap();
        assert_eq!(scope, goon_core::query::Scope::Games);
        assert!(parsed.plan().sql.contains("items.status"), "{parsed:#?}");
        let (scope, parsed) = parsed_query("media", None).unwrap();
        assert_eq!(scope, goon_core::query::Scope::Media);
        assert!(parsed.plan().sql.is_empty(), "no box, no predicate");

        let e = parsed_query("gallery", None).unwrap_err();
        assert!(e.contains("media") && e.contains("games"), "{e}");
        // A Games-only word in the media box stays the grammar's own sentence, and
        // that string is what stage S5 puts under the box as form state rather than
        // as a toast (invariant 24).
        let e = parsed_query("media", Some("status:wishlist".into())).unwrap_err();
        assert!(e.contains("status"), "{e}");
    }

    /// #76: the count is optional on the wire, so "no count" has to cross as `null`.
    /// If it crossed as `0` instead, an uncounted keystroke would paint "0 matches" in a
    /// library that has thousands —Ethe same lie as a capped count, and the grid would
    /// look empty for one frame every time the user typed (invariant 27).
    #[test]
    fn a_page_without_a_count_crosses_as_null_and_never_as_zero() {
        let uncounted = goon_core::db::SearchPage {
            items: vec![],
            total: None,
            needs_facts: false,
            shapes: vec![],
            next_cursor: None,
        };
        let json = serde_json::to_string(&uncounted).unwrap();
        assert!(json.contains("\"total\":null"), "{json}");
        assert!(!json.contains("\"total\":0"), "{json}");
        let counted = goon_core::db::SearchPage {
            items: vec![],
            total: Some(0),
            needs_facts: false,
            shapes: vec![],
            next_cursor: None,
        };
        assert!(
            serde_json::to_string(&counted)
                .unwrap()
                .contains("\"total\":0"),
            "a real zero still crosses as a number, because that is an answer"
        );
    }

    /// Decision 13's fourth condition, on the wire rather than in a probe log: the shape
    /// each tag term got travels with the page, printed, so a user reporting "the grid is
    /// slow" reports which shape ran on which counts. A page that only carried a timing
    /// would leave the shape a guess, and the rule only helps if a reader can see it.
    #[test]
    fn the_page_carries_each_tag_terms_chosen_shape_printed() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        let parsed = goon_core::query::parse("big_breasts -anal", goon_core::query::Scope::Media)
            .unwrap()
            .plan_with(&goon_core::db::VaultStats::new(&conn));
        let page = goon_core::db::SearchPage {
            items: vec![],
            total: Some(0),
            needs_facts: false,
            shapes: parsed.shapes.iter().map(|note| note.to_string()).collect(),
            next_cursor: None,
        };
        let json = serde_json::to_string(&page).unwrap();
        assert_eq!(page.shapes.len(), 2, "{json}");
        // typed order, one note per tag term, and each says what it counted and what it
        // chose — the empty fixture library has nothing, which is still an answer
        assert!(
            page.shapes[0].starts_with("big_breasts: ") && page.shapes[0].contains(" -> "),
            "{json}"
        );
        assert!(
            page.shapes[1].starts_with("-anal: ") && page.shapes[1].contains(" -> "),
            "{json}"
        );
        assert!(json.contains("\"shapes\":[\"big_breasts:"), "{json}");
    }

    /// #76 decision 10, and #90's shape: the page cursor on the wire. Tauri builds
    /// [`goon_core::db::PageCursor`] from the JS object by serde, so the field spelling
    /// is protocol, and a cursor whose spelling drifted deserialises as if the caller
    /// sent nothing at all - page one forever, which looks like a 300-item library
    /// rather than like a bug.
    ///
    /// #90 made it a **list** of keys plus the order they belong to, because a `sort:`
    /// term can order the grid by a column the grid never renders: a grid paging by
    /// `sort:size` has to hand back a size, and the stamp is no longer the only key.
    #[test]
    fn the_page_cursor_travels_the_wire_on_the_sort_keys() {
        let cursor: goon_core::db::PageCursor =
            serde_json::from_str(r#"{"sort":"updated:desc","keys":["1760000000"],"id":"w1"}"#)
                .unwrap();
        assert_eq!(
            cursor.sort, "updated:desc",
            "the order the keys were read from, spelled the way Sort::spec spells it"
        );
        assert_eq!(
            cursor.keys,
            vec![Some(goon_core::db::CursorValue::Text("1760000000".into()))],
            "the grid's own ORDER BY keys, under the names the grid sends"
        );
        assert_eq!(cursor.id, "w1");

        // A number crosses as a number, not as a digit string. This is the whole point
        // of typing the keys: `sort:size` pages on `media.bytes`, an INTEGER, and a
        // cursor that bound "4096" as text would compare a number column against a
        // string - SQLite orders by storage class then, not by value.
        let bytes: goon_core::db::PageCursor =
            serde_json::from_str(r#"{"sort":"size:desc","keys":[4096],"id":"w2"}"#).unwrap();
        assert_eq!(
            bytes.keys,
            vec![Some(goon_core::db::CursorValue::Int(4096))],
            "{bytes:?}"
        );
        // An unmeasured fact is null, which is the group that sorts last.
        let unprobed: goon_core::db::PageCursor =
            serde_json::from_str(r#"{"sort":"size:desc","keys":[null],"id":"w3"}"#).unwrap();
        assert_eq!(unprobed.keys, vec![None], "{unprobed:?}");

        let conn = rusqlite::Connection::open_in_memory().unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        // One stamp for every row: an importer writes a batch in the same second, and
        // with nothing but the stamp to compare, a paged walk needs the id arm of the
        // cursor to make progress at all.
        for n in 0..5 {
            conn.execute(
                "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                 VALUES (?1, 'gallery', ?2, 'seen', '1760000000', '1760000000')",
                rusqlite::params![format!("w{n}"), format!("Fixture wire {n}")],
            )
            .unwrap();
        }
        // Quoted, deliberately: a bare word is a **tag** term in this grammar and
        // would match nothing here, while a quoted phrase is the title LIKE. Getting
        // that backwards is the usual way this test would fail for the wrong reason.
        // Planned through `planned`, so this walk also proves the shape helper runs
        // against a real connection and a title query pays nothing for it.
        let (scope, parsed) = parsed_query("media", Some("\"fixture wire\"".into())).unwrap();
        let plan = planned(&conn, &parsed);

        let mut walked: Vec<String> = Vec::new();
        let mut cursor: Option<goon_core::db::PageCursor> = None;
        for page in 0..4 {
            let got =
                goon_core::db::search_items(&conn, scope, &plan, 2, cursor.as_ref(), true).unwrap();
            assert_eq!(
                got.total.unwrap(),
                5,
                "page {} still reports the whole result",
                page + 1
            );
            // The backend mints the cursor from the row the page ended on, so the
            // caller never has to know what the current order is (#90).
            cursor = got.next_cursor.clone();
            walked.extend(got.items.into_iter().map(|row| row.id));
        }
        assert_eq!(
            walked,
            ["w0", "w1", "w2", "w3", "w4"],
            "pages of two, taken by cursor, visit every row exactly once on a shared stamp"
        );
    }

    /// #76 S4: `add_item_tag`'s new `site:` argument. `tag_site_slug` is the
    /// validation the command runs, and the two core calls below are exactly its
    /// two arms — which is why the test sits here rather than in `goon-core`.
    #[test]
    fn a_tag_can_record_the_site_that_spells_its_name() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, status, created_at, updated_at)
             VALUES ('w1','gallery','Fixture wire','seen','1760000000','1760000000')",
            [],
        )
        .unwrap();

        assert_eq!(
            tag_site_slug(None).unwrap(),
            None,
            "an omitted site stays unprovenanced, as invariant 21 requires"
        );
        assert_eq!(
            tag_site_slug(Some("  Ehentai ")).unwrap().as_deref(),
            Some("ehentai"),
            "the wire value is normalised to the site slug of invariant 10"
        );
        let e = tag_site_slug(Some("E-Hentai")).unwrap_err();
        assert!(e.contains("not a site GoonFlow knows"), "{e}");
        assert!(
            e.contains("e-hentai"),
            "the refusal quotes the normalised slug: {e}"
        );
        assert!(
            tag_site_slug(Some("")).unwrap().is_none(),
            "an empty site is today\u{2019}s meaning: a tag nobody sourced"
        );

        // The site arm: one tag row, keyed by the site that spells the name.
        let site_tag = goon_core::db::tag_get_or_create_site(
            &conn,
            "ehentai",
            "female:big_breasts",
            goon_core::db::TYPE_CONTENT,
        )
        .unwrap();
        goon_core::db::link_item_tag(&conn, "w1", site_tag).unwrap();
        // The no-site arm: the importer path, unchanged.
        goon_core::db::add_item_tag(&conn, "w1", "typed by hand", goon_core::db::TYPE_CONTENT)
            .unwrap();

        let mut stmt = conn
            .prepare(
                "SELECT name, site FROM tags
                 WHERE name IN ('female:big_breasts', 'typed by hand')",
            )
            .unwrap();
        let mut rows: Vec<(String, String)> = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        drop(stmt);
        rows.sort();
        assert_eq!(
            rows,
            [
                ("female:big_breasts".to_string(), "ehentai".to_string()),
                ("typed by hand".to_string(), String::new()),
            ],
            "provenance is recorded where it is known, and nowhere else"
        );

        // The spelling alone: the tag is on the item, and `tag:"…"` is the exact
        // arm of the grammar, so it finds it whatever site spells it.
        let plan = goon_core::query::parse(
            r#"tag:"female:big_breasts""#,
            goon_core::query::Scope::Media,
        )
        .unwrap()
        .plan();
        assert_eq!(
            goon_core::db::search_item_ids(&conn, goon_core::query::Scope::Media, &plan).unwrap(),
            ["w1"]
        );

        // And the half that keeps the two provenances honest: `tags.site` records
        // who **spells the name**, not where the item came from. `source:` reads
        // the `sources` ledger, and this item has no row there yet, so the pair
        // matches nothing — a recorded tag site must not fabricate an item source
        // (invariant 21, and the reason the column has a site vocabulary at all).
        let plan = goon_core::query::parse(
            r#"source:ehentai tag:"female:big_breasts""#,
            goon_core::query::Scope::Media,
        )
        .unwrap()
        .plan();
        assert_eq!(
            goon_core::db::search_item_ids(&conn, goon_core::query::Scope::Media, &plan).unwrap(),
            Vec::<String>::new(),
            "the tag's site is not the item's provenance"
        );

        // Clip the gallery from e-hentai and the same query finds it: the tag's
        // recorded site and the item's ledger are now two records of one fact,
        // which is what makes `source:ehentai tag:"…"` a useful pair to type.
        conn.execute(
            "INSERT INTO sources (item_id, site, url, source_id) \
             VALUES ('w1','ehentai','https://e-hentai.org/g/9999999/0123456789abcdef/','9999999')",
            [],
        )
        .unwrap();
        assert_eq!(
            goon_core::db::search_item_ids(&conn, goon_core::query::Scope::Media, &plan).unwrap(),
            ["w1"]
        );
    }

    /// The fixture-hygiene rule (2026-11-27) says a fixture may not name a link that could
    /// be real, and the obvious way to obey it badly is to swap in a string that no longer
    /// parses — a fixture that stopped testing the thing it stands in for. So the two
    /// placeholder shapes this branch's fixtures use are pinned here against the app's own
    /// classifier: the gallery still classifies as an e-hentai **gallery** with its gid, and
    /// the image still classifies as a **file** on the booru CDN, because those are the two
    /// facts the fixtures around them depend on.
    #[test]
    fn the_placeholder_fixture_urls_are_still_the_shapes_they_stand_in_for() {
        let gallery = crate::ingest::classify("https://e-hentai.org/g/9999999/0123456789abcdef/")
            .expect("the gallery fixture still classifies");
        assert_eq!(gallery.site, "ehentai");
        assert_eq!(gallery.kind, goon_core::model::ItemKind::Gallery);
        assert_eq!(
            gallery.remote_id.as_deref(),
            Some("9999999"),
            "the gid is the ledger's key, so a placeholder that lost it would not be a gallery row"
        );
        assert!(
            matches!(gallery.mode, crate::ingest::Mode::Ehentai),
            "{gallery:?}"
        );

        let file = crate::ingest::classify(
            "https://img3.gelbooru.com/images/00/00000000000000000000000000000000.jpg?9999999",
        )
        .expect("the CDN file fixture still classifies");
        assert_eq!(file.site, "gelbooru");
        assert_eq!(file.kind, goon_core::model::ItemKind::Post);
        assert_eq!(
            file.remote_id.as_deref(),
            Some("9999999"),
            "the booru file cache writes the post id into the query, and that id is what the row records"
        );
        assert!(
            matches!(file.mode, crate::ingest::Mode::DirectMedia),
            "a link that names a file is fetched as a file, not sent to the api (#50): {file:?}"
        );
    }

    /// #108: the three switches nobody touched have to answer what the viewer's markup used to
    /// hardcode, or the setting changes how a clip plays before anyone asked it to.
    #[test]
    fn a_vault_never_asked_answers_what_the_markup_used_to_do() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        let got = read_playback(&conn);
        assert!(got.loop_video, "the markup said `loop`");
        assert!(got.show_controls, "the markup said `controls`");
        assert!(!got.muted, "nothing ever asked for a silent clip");
    }

    /// The storage shape, measured rather than assumed: `1`/`0` instead of row-or-nothing. Under a
    /// row-or-nothing scheme a switch whose default is **on** cannot say *off* — the next read
    /// finds no row and answers on again. Both directions are checked, so the shape cannot rot
    /// into that.
    #[test]
    fn each_switch_keeps_the_answer_whatever_its_default_is() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        goon_core::db::init_schema(&conn).unwrap();
        write_playback(
            &conn,
            PlaybackSettings {
                loop_video: false,
                show_controls: true,
                muted: true,
            },
        )
        .unwrap();
        let got = read_playback(&conn);
        assert!(
            !got.loop_video,
            "loop off came back on, which is the default re-answering: {got:?}"
        );
        assert!(got.show_controls, "{got:?}");
        assert!(got.muted, "{got:?}");

        write_playback(
            &conn,
            PlaybackSettings {
                loop_video: true,
                show_controls: false,
                muted: false,
            },
        )
        .unwrap();
        let back = read_playback(&conn);
        assert!(
            !back.show_controls,
            "controls off is not the default: {back:?}"
        );
        assert!(!back.muted, "{back:?}");
        assert!(back.loop_video, "{back:?}");
    }

    /// The card's promise is *kept between runs*, so the check opens the file again instead of
    /// trusting that a value still in memory is a value on disk.
    #[test]
    fn the_player_record_survives_reopening_the_file() {
        let s = Scratch::new("goonflow-playback", "reopen");
        let path = s.path().join("vault.db");
        {
            let conn = rusqlite::Connection::open(&path).unwrap();
            goon_core::db::init_schema(&conn).unwrap();
            write_playback(
                &conn,
                PlaybackSettings {
                    loop_video: true,
                    show_controls: false,
                    muted: true,
                },
            )
            .unwrap();
        }
        let conn = rusqlite::Connection::open(&path).unwrap();
        let got = read_playback(&conn);
        assert!(got.loop_video, "{got:?}");
        assert!(
            !got.show_controls,
            "controls off did not survive reopening the vault: {got:?}"
        );
        assert!(
            got.muted,
            "mute did not survive reopening the vault: {got:?}"
        );
    }

    /// #60: the cookie box gates on **one** row. `SiteInfo.needsCookie` is what
    /// `SettingsPanel.svelte` reads before it draws the box, and `get_site_settings`
    /// no longer sends the same boolean on its own row, where nothing read it. Both key
    /// lists are pinned here, so a second carrier comes back as a failing test.
    #[test]
    fn the_cookie_box_gates_on_one_row_and_not_two() {
        let site = serde_json::to_value(SiteInfo {
            site: "f95".into(),
            kind: "game",
            mirror: false,
            default_rate_ms: 10_000,
            needs_cookie: cookies::needs_cookie("f95"),
        })
        .expect("a known-site row serialises");
        let mut site_keys: Vec<&str> = site
            .as_object()
            .expect("a known-site row is an object")
            .keys()
            .map(|k| k.as_str())
            .collect();
        site_keys.sort_unstable();
        assert_eq!(
            site_keys,
            vec!["defaultRateMs", "kind", "mirror", "needsCookie", "site"],
            "every key the known-site row sends"
        );
        assert_eq!(
            site["needsCookie"],
            serde_json::json!(true),
            "f95 asks for a login — the one fact the box gates on"
        );

        let row = serde_json::to_value(SiteRow {
            site: "f95".into(),
            enabled: true,
            cookie_set: true,
            rate_ms: 10_000,
            cookie_ok: Some(true),
            cookie_checked_at: None,
        })
        .expect("a site-settings row serialises");
        let obj = row.as_object().expect("a site-settings row is an object");
        let mut row_keys: Vec<&str> = obj.keys().map(|k| k.as_str()).collect();
        row_keys.sort_unstable();
        assert_eq!(
            row_keys,
            vec![
                "cookieCheckedAt",
                "cookieOk",
                "cookieSet",
                "enabled",
                "rateMs",
                "site",
            ],
            "every key the settings row sends"
        );
        assert!(
            !obj.contains_key("needsCookie"),
            "the settings row must not carry the login fact a second time: {row}"
        );
    }
}

// ---------- which folder **Open Folder** opens, decided through the source rows (#122) ----------
//
// `launcher::folder_to_open` is measured on its own in `launcher.rs`. What is decided here is
// the seam above it: `local_source_path` picks **one** of an item's `local` sources, and the
// button has to follow the same pick **▶ Launch** makes. A test of `folder_to_open` alone
// cannot catch a wrong pick, because whatever it is handed is still a valid path.
#[cfg(test)]
mod open_folder_tests {
    use super::*;

    fn local_row(p: &std::path::Path) -> goon_core::db::SourceRow {
        goon_core::db::SourceRow {
            id: 1,
            site: "local".into(),
            url: format!("file:///{}", p.display().to_string().replace('\\', "/")),
            source_id: None,
            fetched_at: None,
            dead: false,
        }
    }

    fn open_for(rows: &[goon_core::db::SourceRow]) -> Option<launcher::FolderTarget> {
        launcher::folder_to_open(local_source_path(rows).as_deref(), None)
    }

    #[test]
    fn an_archive_only_game_opens_the_folder_holding_the_archive() {
        let b = crate::Scratch::named("goon-open-src");
        std::fs::create_dir_all(&b).unwrap();
        let zip = b.join("game.zip");
        std::fs::write(&zip, b"PK").unwrap();
        let t = open_for(&[local_row(&zip)]).expect("an archive has a folder around it");
        assert_eq!(t.path, b.display().to_string());
        assert!(
            t.why.contains("game.zip"),
            "the reason the button shows has to name the archive: {t:?}"
        );
        if cfg!(windows) {
            // The path came out of a `file:///…` url, where every separator is a slash. The
            // shell is being handed this string, so it has to be spelled the way Windows
            // spells it. This is the assertion that caught the defect.
            assert!(
                !t.path.contains('/'),
                "the shell gets Windows separators: {t:?}"
            );
        }
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn an_extracted_folder_wins_over_the_archive_it_came_from() {
        // #17 attaches the unpacked folder and leaves the archive attached too. Row order is
        // not the answer — the folder is chosen either way, because a loose archive is never
        // what the launcher would run.
        let b = crate::Scratch::named("goon-open-src");
        let dir = b.join("game");
        std::fs::create_dir_all(&dir).unwrap();
        let zip = b.join("game.zip");
        std::fs::write(&zip, b"PK").unwrap();
        for rows in [
            [local_row(&zip), local_row(&dir)],
            [local_row(&dir), local_row(&zip)],
        ] {
            let t = open_for(&rows).expect("the unpacked folder is on disk");
            assert_eq!(t.path, dir.display().to_string());
            assert!(!t.path.ends_with(".zip"), "must not answer the zip: {t:?}");
        }
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn a_game_with_only_a_site_page_opens_nothing() {
        // A page is not a folder, and no source at all is not an error: both mean the button
        // is never drawn.
        assert!(open_for(&[goon_core::db::SourceRow {
            id: 2,
            site: "dlsite".into(),
            url: "https://www.dlsite.com/work/=/product_id/RJ000000.html".into(),
            source_id: None,
            fetched_at: None,
            dead: false,
        }])
        .is_none());
        assert!(open_for(&[]).is_none());
    }
}
