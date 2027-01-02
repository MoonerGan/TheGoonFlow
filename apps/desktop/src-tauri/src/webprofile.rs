// #101: where this machine keeps the browser profile.
//
// The ruling (2026-12-31T01:20:39Z): the choice is part of first-run setup, in an
// advanced section of it, and the same section is where it is changed later. Changing
// it later MOVES the profile — copy to the new folder, and delete the old files only
// once the switch is complete.
//
// The profile is the WebView2 user-data folder: what the app's own web view
// remembers (pairing, cache, localStorage). It lives as `EBWebView` inside the data
// directory — measured at `%LOCALAPPDATA%\dev.goonflow.desktop\EBWebView`, and #61's
// `app-data` folder holds the same shape. The default data directory is what #61
// decided (the app's own folder, or that machine's fallback folder); the choice
// replaces it with a folder the user names.
//
// Why the choice cannot live in the vault: the webview exists before the vault does —
// the setup screen *is* a webview — so the answer is machine-local. It sits in
// `browser.cfg` beside the app's other plaintext pointers (`flow.cfg`, `chrome.cfg`,
// `mcp.json`) and holds a folder name and nothing else.
//
// Why a move waits for the next start: while the app runs, every window is a webview,
// and WebView2 holds the profile's files open. A copy of a profile being written to
// can change size mid-file, and "verified complete" over such a copy is a claim worth
// nothing. The one moment with no webview is startup: `run` calls [`settle`] before
// it builds anything, so the old folder is free, the copy is verifiable, and the
// switch lands before a window can open the new folder. What a change in the running
// app writes is the intention; the next start finishes it, and a move that fails
// there leaves the old profile in place, still in use, and says so until it works.
//
// What the copy verifies: every file the old folder held, by relative path, present
// in the new folder at its exact byte size — counts and sizes, no checksums. The old
// copy goes only after that check and after the switch is written; a folder the app
// does not own is never deleted, which is why the move unit is the `EBWebView`
// subtree and not the folders around it (the old app-data folder keeps its own
// `browser.cfg`, `mcp.json`, and everything else that lives there).

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The choice's file, inside the app's own data folder — a sibling of `flow.cfg`,
/// `chrome.cfg`, and `mcp.json`, named for what it is.
pub const SETTING_FILE_NAME: &str = "browser.cfg";

/// The folder WebView2 creates inside its user-data directory and writes the whole
/// session under (measured: `<data dir>\EBWebView\Default\...`). The move copies this
/// subtree; the directory around it is just an address.
pub const PROFILE_SUBFOLDER: &str = "EBWebView";

/// Where the profile is going and where it still is, while that is true.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Pending {
    pub from: String,
    pub to: String,
}

/// A move attempt that did not finish, and the words for it. Kept until a move
/// succeeds or the user changes the choice, because "the old one is still there" is
/// only true *with* a reason attached.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Failed {
    pub to: String,
    pub reason: String,
}

#[derive(Default, Serialize, Deserialize)]
struct Stored {
    /// The chosen data directory, once the switch has happened. `None` is the default.
    dir: Option<String>,
    pending: Option<Pending>,
    failed: Option<Failed>,
}

/// What one place — the advanced section — gets to say about the profile. `path` is
/// where THIS run keeps it (the running app's answer, not a re-derived guess), so a
/// chosen folder that could not be reached this start never shows a folder the
/// webview is not actually using.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileInfo {
    pub path: String,
    pub default_path: String,
    pub is_default: bool,
    pub pending: Option<Pending>,
    pub failed: Option<Failed>,
    /// why this run did not use the chosen folder, when that happened. `None` is the
    /// ordinary case.
    pub note: Option<String>,
}

pub fn setting_path(app_data_dir: &Path) -> PathBuf {
    app_data_dir.join(SETTING_FILE_NAME)
}

/// Read the choice, sanitizing: a hand-edited or half-written file answers as "no
/// choice", the same way `chrome.cfg` refuses a line it cannot trust.
fn read(app_data_dir: &Path) -> Stored {
    std::fs::read_to_string(setting_path(app_data_dir))
        .ok()
        .and_then(|s| serde_json::from_str::<Stored>(&s).ok())
        .unwrap_or_default()
}

fn write(app_data_dir: &Path, stored: &Stored) -> Result<(), String> {
    let body = serde_json::to_vec_pretty(stored).map_err(|e| e.to_string())?;
    // The fallback folder #61 may have picked is not created until something writes
    // into it, and this can be that something.
    std::fs::create_dir_all(app_data_dir)
        .map_err(|e| format!("cannot create {}: {e}", app_data_dir.display()))?;
    let path = setting_path(app_data_dir);
    let tmp = path.with_extension("cfg.tmp");
    std::fs::write(&tmp, &body).map_err(|e| format!("cannot write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, &path).map_err(|e| format!("cannot put {}: {e}", path.display()))?;
    Ok(())
}

/// An absolute folder path, or nothing. A relative name in the file is refused on
/// read so no run can root the session somewhere that depends on the current
/// directory.
fn valid_dir(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() || !Path::new(t).is_absolute() {
        return None;
    }
    Some(t.to_string())
}

/// The chosen data directory, if the file names one worth using.
pub fn chosen_dir(app_data_dir: &Path) -> Option<PathBuf> {
    read(app_data_dir)
        .dir
        .as_deref()
        .and_then(valid_dir)
        .map(PathBuf::from)
}

/// The file's own answer, ignoring whether that folder can be written: the chosen folder,
/// else the app's own data folder. A running start never asks this — only the start knows
/// whether the chosen folder was usable, so it takes `window_override` and then
/// `usable_for_start`. The tests read the file alone through here, so "the setting is the
/// answer, not a constant" is measured against what the file says rather than against what
/// one run happened to do.
#[cfg(test)]
fn data_dir(app_data_dir: &Path) -> PathBuf {
    chosen_dir(app_data_dir).unwrap_or_else(|| app_data_dir.to_path_buf())
}

/// Whether window construction must carry an explicit data directory: `Some` only
/// when a chosen folder replaces the default, so the default run keeps taking
/// tauri's own answer exactly as #61 left it. Every window takes the same one —
/// they share the profile, and the scrub clears it through all of them.
pub fn window_override(app_data_dir: &Path) -> Option<PathBuf> {
    let chosen = chosen_dir(app_data_dir)?;
    (chosen != app_data_dir).then_some(chosen)
}

/// The folder to root the webview's data at for THIS start, and the one line saying
/// why the chosen folder is not it. A chosen folder that cannot be written is not
/// used: that is #61's rule applied to a moved profile. Tauri's own answer to a
/// folder WebView2 cannot use is to log and fall back in silence, and a silent move
/// out of a folder the user named is worse than the silent move out of the app folder
/// that card was raised about.
pub fn usable_for_start(app_data_dir: &Path) -> (Option<PathBuf>, Option<String>) {
    let Some(chosen) = window_override(app_data_dir) else {
        return (None, None);
    };
    match crate::app_dirs::write_probe(&chosen) {
        Ok(()) => (Some(chosen), None),
        Err(e) => (
            None,
            Some(format!(
                "{} was the chosen folder and cannot hold a browser profile: {e}",
                chosen.display()
            )),
        ),
    }
}

/// Point every window this run builds at the profile folder, and answer how many were
/// pointed. `None` leaves them as they are: with no chosen folder no window is told
/// anything, so tauri takes its own answer, which is #61's folder. All of them take the
/// same folder because they share one profile — the scrub clears that profile by going
/// through every window, so a window browsing somewhere else is a session the scrub
/// would miss.
pub fn point_windows(
    dir: Option<&Path>,
    windows: &mut [tauri::utils::config::WindowConfig],
) -> usize {
    let Some(dir) = dir else {
        return 0;
    };
    for w in windows.iter_mut() {
        w.data_directory = Some(dir.to_path_buf());
    }
    windows.len()
}

/// Where this run's webview data actually sits: the folder the start handed to the
/// windows, or the app's own data folder when nothing overrode it. The commands answer
/// from here, so the screen never names a folder a webview is not using.
pub fn running_dir(app_data_dir: &Path, start_dir: Option<&Path>) -> PathBuf {
    start_dir
        .map(PathBuf::from)
        .unwrap_or_else(|| app_data_dir.to_path_buf())
}

/// Everything the advanced section prints. `running_dir` is where this run actually
/// put the profile and `note` why that was not the chosen folder, if so.
pub fn info(app_data_dir: &Path, running_dir: &Path, note: Option<String>) -> ProfileInfo {
    let stored = read(app_data_dir);
    let default_path = app_data_dir.display().to_string();
    let path = running_dir.display().to_string();
    ProfileInfo {
        is_default: running_dir == app_data_dir,
        failed: stored.failed,
        pending: stored.pending,
        note,
        default_path,
        path,
    }
}

/// Ask for the move. The webview is open (this command answers *from* a window), so
/// nothing copies here: the intention is recorded and [`settle`] finishes it at the
/// next start, before any webview exists.
pub fn set(
    app_data_dir: &Path,
    running_dir: &Path,
    folder: Option<&str>,
) -> Result<ProfileInfo, String> {
    let to = match folder {
        None => app_data_dir.to_path_buf(),
        Some(f) => {
            let p = PathBuf::from(f.trim());
            if !p.is_absolute() {
                return Err("name the whole folder, from the drive letter".into());
            }
            p
        }
    };
    let mut stored = read(app_data_dir);
    if to == running_dir {
        // The folder already in use: nothing to move, and a waiting intention is
        // dropped rather than left to surprise the next start.
        stored.pending = None;
        stored.failed = None;
        write(app_data_dir, &stored)?;
        return Ok(info(app_data_dir, running_dir, None));
    }
    if to.starts_with(running_dir) || running_dir.starts_with(&to) {
        return Err("that folder holds, or is held by, the folder the profile is in".into());
    }
    crate::app_dirs::write_probe(&to)
        .map_err(|e| format!("that folder cannot hold a browser profile: {e}"))?;
    stored.pending = Some(Pending {
        from: running_dir.display().to_string(),
        to: to.display().to_string(),
    });
    stored.failed = None;
    write(app_data_dir, &stored)?;
    Ok(info(app_data_dir, running_dir, None))
}

/// One file of the profile: its path under the profile folder, and its exact size.
fn walk_tree(root: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            let path = e.path();
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file() {
                let rel = path.strip_prefix(root).unwrap_or(&path).to_path_buf();
                let len = e.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((rel, len));
            }
        }
    }
    out
}

/// Every file the old folder held must sit in the new folder at its exact size.
/// Returns the count and bytes moved, or a reason naming what did not land.
fn verify(plan: &[(PathBuf, u64)], dest: &Path) -> Result<(usize, u64), String> {
    let (mut gone, mut bytes) = (0usize, 0u64);
    let mut short: Vec<String> = Vec::new();
    for (rel, size) in plan {
        let at = dest.join(rel);
        let ok = std::fs::metadata(&at)
            .map(|m| m.is_file() && m.len() == *size)
            .unwrap_or(false);
        if ok {
            gone += 1;
            bytes += size;
        } else if short.len() < 3 {
            short.push(rel.display().to_string());
        }
    }
    if short.is_empty() {
        return Ok((gone, bytes));
    }
    Err(format!(
        "{} of {} files did not land whole in {} (first: {})",
        plan.len() - gone,
        plan.len(),
        dest.display(),
        short.join(", ")
    ))
}

fn remove_tree(dir: &Path) -> Result<(), String> {
    std::fs::remove_dir_all(dir).map_err(|e| format!("cannot remove {}: {e}", dir.display()))
}

/// Finish a waiting move. Called before any webview exists, at startup: the old
/// profile is free here, which is the whole reason the move lives here.
///
/// The order is the ruling's: copy, verify the copy, write the switch, and only
/// then delete the old files. A failure before the switch leaves the old profile in
/// place, untouched; a failure after it (the old copy would not delete) keeps the
/// intention so the next start sweeps what is left. Returns the reason when a move
/// was attempted and did not finish, `None` when there was nothing to do or it did.
pub fn settle(app_data_dir: &Path) -> Option<String> {
    let mut stored = read(app_data_dir);
    let pending = stored.pending.clone()?;
    // A hand-edited file can name anything. A name that is not a whole path can never
    // be moved to, so the intention goes and the reason stays where the screen can
    // say it; nothing else is touched, and the profile in use is left alone.
    let (from, to) = match (valid_dir(&pending.from), valid_dir(&pending.to)) {
        (Some(f), Some(t)) => (f, t),
        _ => {
            let reason = "the move on record names a folder that is not a whole path".to_string();
            stored.pending = None;
            stored.failed = Some(Failed {
                to: pending.to.clone(),
                reason: reason.clone(),
            });
            let _ = write(app_data_dir, &stored);
            return Some(reason);
        }
    };
    let from = PathBuf::from(&from);
    let to = PathBuf::from(&to);
    let old_profile = from.join(PROFILE_SUBFOLDER);
    let new_profile = to.join(PROFILE_SUBFOLDER);

    if from == to {
        stored.dir = Some(pending.to);
        stored.pending = None;
        stored.failed = None;
        let _ = write(app_data_dir, &stored);
        return None;
    }
    // One folder inside the other: the copy would write into what it is reading, so
    // this start refuses it the same way the ask refuses it.
    if from.starts_with(&to) || to.starts_with(&from) {
        let reason = format!(
            "{} holds, or is held by, {} — a profile is never copied into itself",
            from.display(),
            to.display()
        );
        stored.pending = None;
        stored.failed = Some(Failed {
            to: pending.to.clone(),
            reason: reason.clone(),
        });
        let _ = write(app_data_dir, &stored);
        return Some(reason);
    }

    // A switch already written (a start died after it, before the delete): the only
    // thing left is the old copy. Sweep it, and do not copy anything — the choice
    // already points at the folder that holds the session. Only when that folder is
    // really there: a start that fell back to the app's own folder because the chosen
    // one was away has since written a session into the old place, and that is the
    // copy this start still owes, not a delete.
    if stored.dir.as_deref() == Some(pending.to.as_str()) && new_profile.exists() {
        if old_profile.exists() {
            if let Err(reason) = remove_tree(&old_profile) {
                stored.failed = Some(Failed {
                    to: pending.to,
                    reason: reason.clone(),
                });
                let _ = write(app_data_dir, &stored);
                return Some(reason);
            }
        }
        stored.pending = None;
        stored.failed = None;
        let _ = write(app_data_dir, &stored);
        return None;
    }

    // Nothing to carry: the old profile was never opened, so the switch is the move.
    if !old_profile.exists() {
        stored.dir = Some(pending.to);
        stored.pending = None;
        stored.failed = None;
        let _ = write(app_data_dir, &stored);
        return None;
    }

    let plan = walk_tree(&old_profile);
    if let Err(e) = std::fs::create_dir_all(&new_profile) {
        let reason = format!("cannot create {}: {e}", new_profile.display());
        stored.failed = Some(Failed {
            to: pending.to,
            reason: reason.clone(),
        });
        let _ = write(app_data_dir, &stored);
        return Some(reason);
    }
    let mut copy_errors: Vec<String> = Vec::new();
    for (rel, _) in &plan {
        let at = new_profile.join(rel);
        if let Some(parent) = rel.parent() {
            if !parent.as_os_str().is_empty() {
                if let Err(e) = std::fs::create_dir_all(new_profile.join(parent)) {
                    copy_errors.push(format!("{}: {e}", parent.display()));
                    continue;
                }
            }
        }
        if let Err(e) = std::fs::copy(old_profile.join(rel), &at) {
            copy_errors.push(format!("{}: {e}", rel.display()));
        }
    }
    match verify(&plan, &new_profile) {
        Err(mut reason) => {
            if let Some(first) = copy_errors.first() {
                reason = format!("{reason}; the copy said: {first}");
            }
            // Half-finished: the old profile is untouched, the intention waits for
            // the next start, and the reason is kept where the screen can show it.
            stored.failed = Some(Failed {
                to: pending.to,
                reason: reason.clone(),
            });
            let _ = write(app_data_dir, &stored);
            Some(reason)
        }
        Ok(_moved) => {
            // The copy answered for itself: write the switch first, and the old
            // files go only after it.
            stored.dir = Some(pending.to.clone());
            if let Err(reason) = remove_tree(&old_profile) {
                stored.failed = Some(Failed {
                    to: pending.to.clone(),
                    reason: reason.clone(),
                });
                stored.pending = Some(pending);
                let _ = write(app_data_dir, &stored);
                return Some(reason);
            }
            stored.pending = None;
            stored.failed = None;
            let _ = write(app_data_dir, &stored);
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scratch;

    fn put(dir: &Path, rel: &str, bytes: &[u8]) {
        let at = dir.join(rel);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(&at, bytes).unwrap();
    }

    fn profile_of(app: &Scratch) -> PathBuf {
        app.path().join(PROFILE_SUBFOLDER)
    }

    /// The promise the scrub, the nuke path, and the lock all lean on: the answer
    /// is the setting, not a constant. Nothing here may re-derive the folder from
    /// `APP_DATA_DIR_NAME` or from `LOCALAPPDATA`.
    #[test]
    fn the_chosen_folder_answers_not_the_folder_beside_the_exe() {
        let app = Scratch::new("goon-webprofile", "choose");
        let other = Scratch::new("goon-webprofile", "chosen");
        let target = other.path().join("pb");

        assert_eq!(data_dir(app.path()), app.path(), "no file is the default");
        assert!(
            window_override(app.path()).is_none(),
            "the default run asks tauri for nothing"
        );

        set(
            app.path(),
            app.path(),
            Some(target.display().to_string().as_str()),
        )
        .unwrap();
        assert_eq!(
            settle(app.path()),
            None,
            "an unused old folder needs no copy"
        );
        assert_eq!(data_dir(app.path()), target, "the setting is the answer");
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(!i.is_default, "the chosen folder is not the default");
        assert_eq!(i.path, target.display().to_string());
        assert!(i.pending.is_none(), "the move finished, so nothing waits");
        assert!(
            window_override(app.path()).as_deref() == Some(target.as_path()),
            "windows are told to use the chosen folder"
        );
    }

    /// The ruling's own order, pinned: every file lands at its exact size, the
    /// switch lands, and only then does the old copy go. The old folder's own
    /// non-profile files (its `browser.cfg`, a marker of the app's) never move.
    #[test]
    fn a_finished_move_carries_every_file_and_only_then_loses_the_old_copy() {
        let app = Scratch::new("goon-webprofile", "whole");
        let dest = Scratch::new("goon-webprofile", "into");
        put(&profile_of(&app), "Default/Network/Cookies", b"cookie-jar");
        put(
            &profile_of(&app),
            "Default/Local Storage/leveldb/000003.log",
            b"local",
        );
        put(&profile_of(&app), "Last Version", b"13");
        put(app.path(), "keep-me.txt", b"the app's own file stays put");

        set(
            app.path(),
            app.path(),
            Some(dest.path().display().to_string().as_str()),
        )
        .unwrap();
        // Asking is not moving: until the next start the old profile is still whole.
        assert!(
            profile_of(&app).join("Last Version").is_file(),
            "asking keeps the old whole"
        );

        assert_eq!(settle(app.path()), None, "the move answers clean");
        assert_eq!(
            std::fs::read(
                dest.path()
                    .join(PROFILE_SUBFOLDER)
                    .join("Default/Network/Cookies")
            )
            .unwrap(),
            b"cookie-jar",
            "the bytes themselves crossed"
        );
        assert!(dest
            .path()
            .join(PROFILE_SUBFOLDER)
            .join("Default/Local Storage/leveldb/000003.log")
            .is_file());
        assert!(
            !profile_of(&app).exists(),
            "the old copy is gone once the switch landed"
        );
        assert!(
            app.path().join("keep-me.txt").is_file(),
            "the app's own folder is not the move's to delete"
        );
        assert_eq!(data_dir(app.path()), dest.path());
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(
            i.failed.is_none() && i.pending.is_none(),
            "a clean move leaves no story"
        );
    }

    /// The verification is real: a file that cannot land (the new folder already
    /// holds something *in the way of* a profile subfolder) refuses the switch, and
    /// the old profile stays whole, still the answer, with the reason kept to show.
    #[test]
    fn a_short_copy_is_refused_and_the_old_profile_stays_whole_and_says_so() {
        let app = Scratch::new("goon-webprofile", "short");
        let dest = Scratch::new("goon-webprofile", "blocked");
        put(&profile_of(&app), "Default/Cookies", b"jar");
        put(&profile_of(&app), "Default/f.txt", b"x");
        // in the way: where the profile keeps a folder, the new place holds a file
        std::fs::create_dir_all(dest.path().join(PROFILE_SUBFOLDER)).unwrap();
        std::fs::write(
            dest.path().join(PROFILE_SUBFOLDER).join("Default"),
            "in the way",
        )
        .unwrap();

        set(
            app.path(),
            app.path(),
            Some(dest.path().display().to_string().as_str()),
        )
        .unwrap();
        let reason = settle(app.path()).expect("the move must answer that it failed");
        assert!(
            reason.contains("did not land whole"),
            "the reason is the copy: {reason}"
        );
        assert_eq!(
            data_dir(app.path()),
            app.path(),
            "the switch did not happen"
        );
        assert!(
            profile_of(&app).join("Default/Cookies").is_file(),
            "the old profile is still whole"
        );
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(
            i.pending.is_some(),
            "the intention waits for the next start"
        );
        assert_eq!(i.failed.as_ref().expect("a kept reason").reason, reason);
    }

    /// Same bytes, next start, blocker gone: the kept intention finishes the job
    /// and the failure stops being said.
    #[test]
    fn a_kept_intention_finishes_at_the_next_start_and_stops_saying_so() {
        let app = Scratch::new("goon-webprofile", "retry");
        let dest = Scratch::new("goon-webprofile", "retry-into");
        put(&profile_of(&app), "Default/Cookies", b"jar");
        std::fs::create_dir_all(dest.path().join(PROFILE_SUBFOLDER)).unwrap();
        std::fs::write(
            dest.path().join(PROFILE_SUBFOLDER).join("Default"),
            "in the way",
        )
        .unwrap();
        set(
            app.path(),
            app.path(),
            Some(dest.path().display().to_string().as_str()),
        )
        .unwrap();
        assert!(
            settle(app.path()).is_some(),
            "the first start fails and says so"
        );

        std::fs::remove_file(dest.path().join(PROFILE_SUBFOLDER).join("Default")).unwrap();
        assert_eq!(settle(app.path()), None, "the next start finishes it");
        assert!(dest
            .path()
            .join(PROFILE_SUBFOLDER)
            .join("Default/Cookies")
            .is_file());
        assert!(!profile_of(&app).exists());
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(
            i.failed.is_none() && i.pending.is_none(),
            "a finished move says nothing more"
        );
    }

    /// A folder the app cannot write is refused where it is asked, before any
    /// intention is written — the same probe #61 uses to decide the app's own folder.
    #[test]
    fn a_folder_that_cannot_be_written_is_refused_where_it_is_asked() {
        let app = Scratch::new("goon-webprofile", "unwritable");
        let blocker = Scratch::new("goon-webprofile", "blocker");
        std::fs::write(blocker.path().join("afile"), b"not a folder").unwrap();
        let bad = blocker.path().join("afile").join("sub");
        let e = set(
            app.path(),
            app.path(),
            Some(bad.display().to_string().as_str()),
        )
        .expect_err("a file in the way of the folder is refused");
        assert!(
            e.contains("afile"),
            "the refusal names what was refused: {e}"
        );
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(i.pending.is_none(), "a refused ask writes nothing");
        assert_eq!(data_dir(app.path()), app.path());
    }

    /// Moving the profile into the folder it already sits in — or the current
    /// folder into its new one — would copy a folder into itself.
    #[test]
    fn a_folder_that_holds_or_holds_by_the_current_profile_folder_is_refused() {
        let app = Scratch::new("goon-webprofile", "inside");
        let inner = app.path().join("pb").join("deeper");
        let e = set(
            app.path(),
            app.path(),
            Some(inner.display().to_string().as_str()),
        )
        .expect_err("inside the current folder is refused");
        assert!(e.contains("holds"), "the refusal says why: {e}");
        let outer = app.path().parent().unwrap();
        let e2 = set(
            app.path(),
            app.path(),
            Some(outer.display().to_string().as_str()),
        )
        .expect_err("a folder holding the current one is refused too");
        assert!(e2.contains("holds"));
        assert!(info(app.path(), &data_dir(app.path()), None)
            .pending
            .is_none());
    }

    /// A drive that went away between the ask and the start: the old profile is still the
    /// answer, the intention waits, and the reason names the folder. The target is a sibling
    /// of the app's folder, so this is the case where the folder cannot be made — not the
    /// nested case, which the ask and the start both refuse.
    #[test]
    fn a_move_to_a_gone_folder_keeps_the_old_profile_and_says_so() {
        let app = Scratch::new("goon-webprofile", "gone");
        let gone = Scratch::new("goon-webprofile", "gone-where");
        put(&profile_of(&app), "Default/Cookies", b"jar");
        // The folder the intention names is a file now: a drive that came back as
        // something else is what a stale choice reads like to the next start.
        std::fs::write(gone.path().join("usb"), b"was a folder, now a file").unwrap();
        let to = gone
            .path()
            .join("usb")
            .join("profile")
            .display()
            .to_string();
        let body = serde_json::to_vec_pretty(&Stored {
            dir: None,
            pending: Some(Pending {
                from: app.path().display().to_string(),
                to,
            }),
            failed: None,
        })
        .unwrap();
        std::fs::write(setting_path(app.path()), body).unwrap();

        let reason = settle(app.path()).expect("the start must say the move failed");
        assert!(
            reason.contains("usb"),
            "the reason names the folder it could not make: {reason}"
        );
        assert_eq!(
            data_dir(app.path()),
            app.path(),
            "the old profile is still the answer"
        );
        assert!(
            profile_of(&app).join("Default/Cookies").is_file(),
            "nothing of the old profile was touched"
        );
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(
            i.pending.is_some() && i.failed.is_some(),
            "waits, and says so"
        );
    }

    /// The switch is the point of no return for the delete, not for the choice: when the old
    /// copy will not delete, the switch stands, the verified copy is what the app uses, the
    /// leftover waits, and the next start sweeps it.
    ///
    /// Windows only, because the hold is a Windows sharing rule — and the hold had to be
    /// measured before it could be used, because the obvious one is wrong: a plain
    /// `std::fs::File::open` does **not** block `std::fs::remove_dir_all` (std asks for
    /// delete sharing; measured — the delete answered Ok and nothing was left behind), and
    /// a hold that shares nothing blocks the *copy* instead, which lands in the verify
    /// branch, not this one. `share_mode(0x3)` (read and write, no delete sharing — the
    /// way a running webview holds its own profile files) is the state this branch needs:
    /// measured, the copy lands its full 3 bytes, `remove_dir_all` answers os error 32, the
    /// whole tree is left behind, and once the hold is dropped the same delete answers Ok.
    #[test]
    #[cfg(windows)]
    fn an_undeletable_old_copy_waits_for_the_next_start_and_is_swept_then() {
        use std::os::windows::fs::OpenOptionsExt;
        let app = Scratch::new("goon-webprofile", "locked");
        let dest = Scratch::new("goon-webprofile", "locked-into");
        put(&profile_of(&app), "Default/Cookies", b"jar");
        set(
            app.path(),
            app.path(),
            Some(dest.path().display().to_string().as_str()),
        )
        .unwrap();
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x3)
            .open(profile_of(&app).join("Default/Cookies"))
            .expect("the hold: the old copy is in use, as a running webview uses it");

        let reason = settle(app.path()).expect("the delete must answer that it failed");
        assert!(
            reason.contains("cannot remove"),
            "the reason is the delete: {reason}"
        );
        assert_eq!(
            data_dir(app.path()),
            dest.path(),
            "the switch stands: the copy was verified before anything was deleted"
        );
        assert_eq!(
            std::fs::read(dest.path().join(PROFILE_SUBFOLDER).join("Default/Cookies")).unwrap(),
            b"jar",
            "the verified copy is the one this run uses"
        );
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(
            i.pending.is_some(),
            "the leftover is kept for the next start"
        );
        assert!(i.failed.is_some(), "and the reason is kept to show");
        assert!(
            profile_of(&app).is_dir(),
            "what could not be deleted stays, waiting"
        );

        drop(held);
        assert_eq!(
            settle(app.path()),
            None,
            "the next start sweeps the leftover clean"
        );
        assert!(!profile_of(&app).exists());
        assert_eq!(
            std::fs::read(dest.path().join(PROFILE_SUBFOLDER).join("Default/Cookies")).unwrap(),
            b"jar",
            "the sweep took the leftover, not the session"
        );
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(i.pending.is_none() && i.failed.is_none());
    }

    /// Changing the choice back is the same move, running the other way.
    #[test]
    fn a_move_back_to_the_default_folder_carries_the_profile_home() {
        let app = Scratch::new("goon-webprofile", "home");
        let away = Scratch::new("goon-webprofile", "away");
        put(&profile_of(&app), "Default/Cookies", b"jar");
        set(
            app.path(),
            app.path(),
            Some(away.path().display().to_string().as_str()),
        )
        .unwrap();
        assert_eq!(settle(app.path()), None);

        let running = data_dir(app.path());
        assert_eq!(running, away.path());
        set(app.path(), &running, None).unwrap();
        assert_eq!(
            settle(app.path()),
            None,
            "the way back copies too, not just renames"
        );
        assert_eq!(data_dir(app.path()), app.path());
        assert!(
            profile_of(&app).join("Default/Cookies").is_file(),
            "the session came home"
        );
        assert!(
            !away.path().join(PROFILE_SUBFOLDER).exists(),
            "and the folder it left is left empty of it"
        );
        assert!(info(app.path(), &data_dir(app.path()), None).is_default);
    }

    /// Changing your mind before the next start leaves no half-plan behind.
    #[test]
    fn asking_for_the_folder_already_in_use_clears_a_waiting_move() {
        let app = Scratch::new("goon-webprofile", "undo");
        let away = Scratch::new("goon-webprofile", "undo-into");
        set(
            app.path(),
            app.path(),
            Some(away.path().display().to_string().as_str()),
        )
        .unwrap();
        assert!(info(app.path(), &data_dir(app.path()), None)
            .pending
            .is_some());
        set(
            app.path(),
            app.path(),
            Some(app.path().display().to_string().as_str()),
        )
        .unwrap();
        let i = info(app.path(), &data_dir(app.path()), None);
        assert!(i.pending.is_none(), "the move is taken back");
        assert_eq!(
            settle(app.path()),
            None,
            "and the next start has nothing to do"
        );
        assert_eq!(data_dir(app.path()), app.path());
    }

    /// A hand-edited or half-written file answers as no choice at all — the same
    /// refusal `chrome.cfg` gives a line it cannot trust. A relative name is no
    /// folder to root a session at.
    #[test]
    fn a_file_that_cannot_be_read_is_no_choice() {
        let app = Scratch::new("goon-webprofile", "junk");
        std::fs::write(setting_path(app.path()), b"{ not json").unwrap();
        assert_eq!(
            data_dir(app.path()),
            app.path(),
            "junk answers as the default"
        );
        assert!(window_override(app.path()).is_none());

        std::fs::write(setting_path(app.path()), "{\"dir\":\"relative\\\\pb\"}").unwrap();
        assert_eq!(
            data_dir(app.path()),
            app.path(),
            "a relative name is refused on read"
        );
    }

    /// The same shape refused at the *ask*, not only on read, and refused as a name: the
    /// refusal has to land before anything is probed or written, so a typed relative folder
    /// never asks the OS for a folder at all. No part of this name could be a folder, so a
    /// refusal that came from the probe later would say something else — and a break that
    /// removed this check could not leave a folder behind in the tree to prove it.
    #[test]
    fn a_relative_name_is_refused_at_the_ask_before_anything_is_written() {
        let app = Scratch::new("goon-webprofile", "relative");
        let e = set(app.path(), app.path(), Some("<not-a-folder>"))
            .expect_err("a relative name is refused at the ask");
        assert!(
            e.contains("whole folder"),
            "the refusal says what to do instead: {e}"
        );
        assert!(
            info(app.path(), &data_dir(app.path()), None)
                .pending
                .is_none(),
            "a refused ask writes nothing"
        );
        assert_eq!(data_dir(app.path()), app.path());
    }

    /// #61's rule, applied to a moved profile: a chosen folder this start cannot write is
    /// not used, and the run says why. The choice itself stands — a drive that went away
    /// comes back — but this start roots its windows in the app's own folder rather than
    /// letting the web engine move the session somewhere in silence.
    #[test]
    fn a_chosen_folder_that_cannot_be_written_this_start_is_not_used_and_says_so() {
        let app = Scratch::new("goon-webprofile", "fallback");
        let gone = Scratch::new("goon-webprofile", "fallback-where");
        let chosen = gone.path().join("usb");
        put(&profile_of(&app), "Default/Cookies", b"jar");
        set(
            app.path(),
            app.path(),
            Some(chosen.display().to_string().as_str()),
        )
        .unwrap();
        assert_eq!(settle(app.path()), None, "the move lands at the start");
        assert_eq!(
            std::fs::read(chosen.join(PROFILE_SUBFOLDER).join("Default/Cookies")).unwrap(),
            b"jar",
            "the session is where the person named it"
        );

        // The drive came back as something else: the folder the file names is a file now,
        // so nothing can be created or written in it.
        std::fs::remove_dir_all(&chosen).unwrap();
        std::fs::write(&chosen, b"came back as a file").unwrap();

        let (dir, note) = usable_for_start(app.path());
        assert_eq!(dir, None, "this start roots no window in that path");
        let note = note.expect("a fallback is said out loud, never taken in silence");
        assert!(
            note.contains("fallback-where"),
            "the line names the folder it would not use: {note}"
        );
        assert_eq!(
            data_dir(app.path()),
            chosen,
            "the choice stands: that folder is used again when it is back"
        );
        let i = info(
            app.path(),
            &running_dir(app.path(), dir.as_deref()),
            Some(note.clone()),
        );
        assert!(i.is_default, "the screen says which folder this run is on");
        assert_eq!(i.note.as_deref(), Some(note.as_str()));
    }

    /// The wiring, measured instead of trusted at the call site. `run` hands every
    /// window in the app's own config file to [`point_windows`] with the folder this
    /// start resolved, so the promise the scrub leans on — one profile, at the folder
    /// the setting names, shared by every window — is checked against the windows this
    /// app actually ships, not against a fixture of my own making.
    #[test]
    fn every_window_this_app_ships_is_rooted_at_the_folder_the_setting_names() {
        let cfg: tauri::utils::config::Config = {
            let f = Path::new(env!("CARGO_MANIFEST_DIR")).join("tauri.conf.json");
            let text = std::fs::read_to_string(&f).expect("the app's own config file");
            serde_json::from_str(&text).unwrap_or_else(|e| panic!("{}: {e}", f.display()))
        };
        assert!(
            !cfg.app.windows.is_empty(),
            "this app ships no window at all, so the profile has nowhere to live"
        );

        // No chosen folder: nothing is written into any window, so tauri's own answer —
        // #61's folder — stands exactly as that card left it.
        let app = Scratch::new("goon-webprofile", "wired");
        let (dir, note) = usable_for_start(app.path());
        assert!(
            dir.is_none() && note.is_none(),
            "no choice on record is the default run: {note:?}"
        );
        let mut ws = cfg.app.windows.clone();
        assert_eq!(
            point_windows(dir.as_deref(), &mut ws),
            0,
            "the default points nothing"
        );
        assert!(
            ws.iter().all(|w| w.data_directory.is_none()),
            "a default window keeps tauri's own answer"
        );

        // A chosen folder, by the same chain `run` walks: ask, settle at the next start,
        // resolve what this start can use, then point every window at it.
        let chosen = Scratch::new("goon-webprofile", "wired-into");
        set(
            app.path(),
            app.path(),
            Some(chosen.path().display().to_string().as_str()),
        )
        .unwrap();
        assert_eq!(
            settle(app.path()),
            None,
            "the move lands before the windows exist"
        );
        let (dir, note) = usable_for_start(app.path());
        assert!(note.is_none(), "the chosen folder is usable here: {note:?}");
        assert_eq!(
            dir.as_deref(),
            Some(chosen.path()),
            "the setting is the answer, not the folder beside the exe"
        );
        let mut ws = cfg.app.windows.clone();
        assert_eq!(
            point_windows(dir.as_deref(), &mut ws),
            ws.len(),
            "every window this app ships is pointed at the chosen folder"
        );
        assert!(
            ws.iter()
                .all(|w| w.data_directory.as_deref() == Some(chosen.path())),
            "one folder for every window, so one session for the scrub to clear"
        );
    }

    /// The choice lives in plaintext beside the app's other plaintext pointers, so the
    /// shape of the file is the promise: a folder, where it is going, and why a move
    /// failed. There is no field here for a token, a passphrase, or anything else the
    /// vault holds — the same way `mcp_pointer.rs` pins what its pointer file may carry.
    #[test]
    fn the_choice_file_holds_a_folder_name_and_nothing_else() {
        let app = Scratch::new("goon-webprofile", "shape");
        let dest = Scratch::new("goon-webprofile", "shape-into");
        set(
            app.path(),
            app.path(),
            Some(dest.path().display().to_string().as_str()),
        )
        .unwrap();

        let body = std::fs::read_to_string(setting_path(app.path())).unwrap();
        let v: serde_json::Value = serde_json::from_str(&body).expect("the file is json");
        let mut keys: Vec<String> = v.as_object().expect("an object").keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            vec![
                "dir".to_string(),
                "failed".to_string(),
                "pending".to_string()
            ],
            "the file can hold the folder, what waits, and the reason — nothing else: {keys:?}"
        );
        let pending = v
            .get("pending")
            .expect("the move waits")
            .as_object()
            .expect("an object");
        assert_eq!(
            pending.len(),
            2,
            "from and to, and no third field: {pending:?}"
        );
        assert!(pending.get("from").and_then(|x| x.as_str()).is_some());
        assert_eq!(
            pending.get("to").and_then(|x| x.as_str()),
            Some(dest.path().display().to_string().as_str())
        );
        assert!(
            v.get("failed").map(|x| x.is_null()).unwrap_or(false),
            "nothing failed yet"
        );
        assert!(
            !body.to_lowercase().contains("token") && !body.to_lowercase().contains("passphrase"),
            "the file says {body}"
        );
    }
}
