// #61: where the app's own data lives.
//
// Tauri puts the WebView2 profile at `path().app_local_data_dir()`
// (tauri-2.12.5 `src/manager/webview.rs:563`), which on Windows is
// `%LOCALAPPDATA%\dev.goonflow.desktop` — outside the folder the app lives in, in a folder whose
// name is the app's identifier, and holding a normal browser profile (`Default\History`,
// `Default\Network\Cookies`, `Login Data`). Three doc sentences say the opposite, and a vault
// copied to another machine starts with a fresh profile and leaves ~75 MB behind where it landed.
//
// The operator's ruling is **(a): the app points its own data at its own folder.** So the app
// directories are rooted beside the exe (`app-data`), which is also where the vault pointer and
// `chrome.cfg` already live. The folder is named for what it is, not for what the app is, because
// a folder named after the app is a marker that survives the decoy title and the renamed exe.
//
// The one way this fails is a folder that cannot be written — an install under Program Files, a
// read-only share, a USB stick mounted read-only. Tauri's own fallback for a rejected path is to
// log and use its default silently, so the decision is made here instead, before the app is built:
// the folder is tried with a real write, and when that fails the override is left unset and the
// run says so out loud (`AppData::reason`, which the UI shows as one line).

use serde::Serialize;
use std::path::{Path, PathBuf};

/// The folder beside the exe that holds the app's own directories. Tauri's `Root` override puts
/// config, data and local data in it, `caches` under `caches` and logs under `logs`.
pub const APP_DATA_DIR_NAME: &str = "app-data";

/// What this run decided about where its data lives. Shown in Settings, and warned about when the
/// answer is "not in the app folder".
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppData {
    /// The data stays beside the exe, which is what DESIGN.md's "one folder" promises.
    pub inside: bool,
    /// Where it actually lives this run — the app folder, or the folder the app fell back to.
    pub path: String,
    /// Why it could not stay, in the words the OS used. `None` when it stayed.
    pub reason: Option<String>,
}

/// Can a folder hold a browser profile here? Asked by writing, not by reading attributes: a
/// directory's read-only attribute on Windows does not stop files being created inside it, so an
/// attribute test would answer "yes" to a folder that refuses the write.
pub(crate) fn write_probe(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let file = dir.join(format!("goon-probe-{}.tmp", std::process::id()));
    let written = std::fs::write(&file, b"probe");
    let left = written
        .is_ok()
        .then(|| std::fs::remove_file(&file).err())
        .flatten();
    written.map_err(|e| format!("cannot write inside {}: {e}", dir.display()))?;
    if let Some(e) = left {
        return Err(format!(
            "cannot remove the probe from {}: {e}",
            dir.display()
        ));
    }
    Ok(())
}

/// The folder this run will root its app directories in.
///
/// The second half of the pair is what to put in `app > appDirectoriesOverride`: `Some(dir)` roots
/// every app directory there, `None` leaves tauri's own default, and the `AppData` that comes back
/// from that branch names the default it fell back to — so the app never claims a folder it is not
/// using.
pub fn decide(exe_dir: &Path, identifier: &str) -> (AppData, Option<PathBuf>) {
    let dir = exe_dir.join(APP_DATA_DIR_NAME);
    if let Ok(()) = write_probe(&dir) {
        return (
            AppData {
                inside: true,
                path: dir.display().to_string(),
                reason: None,
            },
            Some(dir),
        );
    }
    // The folder tauri would have used: `%LOCALAPPDATA%\<identifier>` on Windows
    // (`tauri-2.12.5 src/manager/webview.rs:563`), which is the folder this card is about.
    let fell_back = std::env::var_os("LOCALAPPDATA")
        .map(|base| PathBuf::from(base).join(identifier))
        .unwrap_or_else(|| exe_dir.join(identifier));
    (
        AppData {
            inside: false,
            path: fell_back.display().to_string(),
            reason: Some(format!(
                "{} cannot be written, so the app's own data is not staying with it",
                dir.display()
            )),
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;

    /// The ruling's own case: a folder that can be written is taken, and taking it leaves nothing
    /// behind but the folder.
    #[test]
    fn a_folder_the_app_can_write_is_taken_and_asks_for_nothing_back() {
        let exe_dir = Scratch::new("goon-appdata", "writable");
        let (data, root) = decide(exe_dir.path(), "dev.goonflow.desktop");
        assert!(data.inside, "the app folder is writable here: {data:?}");
        assert!(data.reason.is_none(), "a taken folder has no reason");
        let root = root.expect("a writable folder is offered as the override");
        assert_eq!(
            root,
            exe_dir.path().join(APP_DATA_DIR_NAME),
            "the override is the folder beside the exe"
        );
        assert!(root.is_dir(), "the folder is there before the app is built");
        let left: Vec<String> = std::fs::read_dir(&root)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        assert!(left.is_empty(), "the probe left these behind: {left:?}");
        assert!(
            data.path.contains(APP_DATA_DIR_NAME),
            "it names the folder: {data:?}"
        );
    }

    /// The check has to be able to say no, or the visible warning it drives never fires. A path
    /// that is already a file cannot hold a directory — the same refusal a read-only folder gives,
    /// and the one this box can make on purpose.
    #[test]
    fn a_folder_the_app_cannot_write_is_refused_and_says_why() {
        let exe_dir = Scratch::new("goon-appdata", "blocked");
        std::fs::write(
            exe_dir.path().join(APP_DATA_DIR_NAME),
            "in the way of the folder the app wants",
        )
        .unwrap();
        let (data, root) = decide(exe_dir.path(), "dev.goonflow.desktop");
        assert!(!data.inside, "a blocked path is refused");
        assert!(
            root.is_none(),
            "a refused path is not offered as an override"
        );
        let reason = data.reason.as_deref().unwrap_or_default();
        assert!(
            reason.contains(APP_DATA_DIR_NAME),
            "the reason names the folder that failed: {reason}"
        );
        if std::env::var_os("LOCALAPPDATA").is_some() {
            assert!(
                data.path.contains("dev.goonflow.desktop"),
                "the fallback is the folder tauri would have used: {}",
                data.path
            );
        } else {
            println!("SKIP the fallback name: LOCALAPPDATA is not set here");
        }
    }

    // The probe asks by writing rather than by reading an attribute, because the attribute it
    // would read does not mean what it looks like: a directory's read-only attribute on Windows
    // does not stop files being created inside it. That is why the refusal test above blocks the
    // *path* instead of marking a folder read-only, and why the read-only-install case is named as
    // unmeasured in `docs\TESTING.md` rather than claimed from an attribute.
}
