//! #18: launch a tracked game.
//!
//! A game is tracked by a `site='local'` source — a folder, a `.zip`, or the
//! folder of a picked `.exe`. To launch it we resolve that path to a concrete
//! executable using the same engine fingerprinting the importer uses, honour a
//! per-game `launch_path` override (set in the editor when auto-detect picks
//! wrong), and start it with its own folder as the working directory (games
//! load assets relative to the exe, so cwd is not optional).
//!
//! Zips are deliberately *not* launched in place — a loose `.zip` has no cwd
//! and games cannot run from inside one, so we report that the user must
//! extract it first (the M3 downloader will own extraction into real folders).

use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct LaunchPlan {
    pub ok: bool,
    /// absolute path to the executable to start
    pub exe: Option<String>,
    /// working directory to start it in (the exe's own folder)
    pub cwd: Option<String>,
    /// engine we fingerprinted, when known
    pub engine: Option<&'static str>,
    /// human-readable why-not / hint when `ok` is false
    pub note: Option<String>,
    /// set only after a real launch succeeds
    pub pid: Option<u32>,
}

/// Names that look like a game exe but never launch the game.
fn is_helper_exe(stem_lower: &str) -> bool {
    const HINTS: &[&str] = &[
        "setup",
        "install",
        "uninstall",
        "update",
        "patch",
        "vcredist",
        "directx",
        "dotnet",
        "crashreport",
        "crash_report",
        "readme",
        "support",
    ];
    HINTS.iter().any(|h| stem_lower.contains(h))
}

fn top_level_exes(dir: &Path) -> Vec<PathBuf> {
    let Ok(rd) = fs(dir) else {
        return Vec::new();
    };
    let mut exes: Vec<PathBuf> = rd
        .into_iter()
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"))
        })
        .collect();
    exes.sort();
    exes
}

fn fs(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    Ok(std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .collect())
}

/// Pick the real launcher among a folder's executables, engine-aware.
fn pick_exe(dir: &Path, engine: Option<&str>) -> Option<PathBuf> {
    let exes = top_level_exes(dir);
    if exes.is_empty() {
        return None;
    }
    // Unity: the exe shares its name with `<Name>_Data`.
    if engine == Some("unity") {
        if let Some(data) = crate::importer::sub_dirs_ending(dir, "_Data") {
            let name = data
                .file_name()
                .map(|s| s.to_string_lossy().trim_end_matches("_Data").to_lowercase())
                .unwrap_or_default();
            if let Some(hit) = exes.iter().find(|p| {
                p.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == Some(name.clone())
            }) {
                return Some(hit.clone());
            }
        }
    }
    // RPG Maker XP/VX/Ace standard launcher.
    if engine == Some("rpg-maker") {
        if let Some(hit) = exes.iter().find(|p| {
            p.file_stem()
                .is_some_and(|s| s.to_string_lossy().eq_ignore_ascii_case("Game"))
        }) {
            return Some(hit.clone());
        }
    }
    // Prefer an exe named after the folder (the common repack convention).
    let folder = dir
        .file_name()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if let Some(hit) = exes
        .iter()
        .find(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()) == Some(folder.clone()))
    {
        return Some(hit.clone());
    }
    // Otherwise the first non-helper exe; if all look like helpers, take the first.
    exes.iter()
        .find(|p| {
            !is_helper_exe(
                &p.file_stem()
                    .map(|s| s.to_string_lossy().to_lowercase())
                    .unwrap_or_default(),
            )
        })
        .cloned()
        .or_else(|| exes.first().cloned())
}

/// Resolve what launching this item would run — never spawns. `local_path` is
/// the decoded `file:///` path of a local source; `override_path` is the
/// per-game launch_path column.
pub fn resolve(local_path: Option<&Path>, override_path: Option<&str>) -> LaunchPlan {
    // 1. explicit override wins if it still exists
    if let Some(o) = override_path.map(PathBuf::from) {
        if o.is_file() {
            return LaunchPlan {
                ok: true,
                exe: Some(o.display().to_string()),
                cwd: o.parent().map(|p| p.display().to_string()),
                engine: None,
                note: Some("custom launcher (your override)".into()),
                pid: None,
            };
        }
        return LaunchPlan {
            ok: false,
            exe: None,
            cwd: None,
            engine: None,
            note: Some(format!(
                "your saved launcher is gone: {} — re-pick it or clear the override",
                o.display()
            )),
            pid: None,
        };
    }

    let Some(path) = local_path else {
        return LaunchPlan {
            ok: false,
            exe: None,
            cwd: None,
            engine: None,
            note: Some(
                "this game has no local file source to launch (add one under Sources)".into(),
            ),
            pid: None,
        };
    };

    if path.is_file() {
        let is_exe = path
            .extension()
            .is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"));
        if is_exe {
            return LaunchPlan {
                ok: true,
                exe: Some(path.display().to_string()),
                cwd: path.parent().map(|p| p.display().to_string()),
                engine: None,
                note: None,
                pid: None,
            };
        }
        // A loose archive is not launchable, and the sentence says which door to use:
        // `Extract…` for the containers this build can unpack, and the reader that does
        // not exist for a 7z (#137 — the button and this note have to agree).
        let kind = match path.extension().map(|x| x.to_string_lossy()).as_deref() {
            Some(e) if e.eq_ignore_ascii_case("zip") => Some("zip"),
            Some(e) if e.eq_ignore_ascii_case("rar") => Some("rar"),
            Some(e) if e.eq_ignore_ascii_case("7z") => Some("7z"),
            _ => None,
        };
        return LaunchPlan {
            ok: false,
            exe: None,
            cwd: None,
            engine: None,
            note: Some(match kind {
                Some(k @ ("zip" | "rar")) => format!(
                    "{} is a {k} — press Extract… below to extract it into a launchable folder \
                     (the archive is never touched)",
                    path.display()
                ),
                Some(_) => format!(
                    "{} is a 7z, and this build has no 7z reader — unpack it with your own \
                     archiver and add that folder",
                    path.display()
                ),
                None => format!("{} is not an executable", path.display()),
            }),
            pid: None,
        };
    }

    if path.is_dir() {
        let info = crate::importer::detect_engine(path);
        if let Some(exe) = pick_exe(path, info.engine) {
            return LaunchPlan {
                ok: true,
                exe: Some(exe.display().to_string()),
                cwd: Some(path.display().to_string()),
                engine: info.engine,
                note: None,
                pid: None,
            };
        }
        return LaunchPlan {
            ok: false,
            exe: None,
            cwd: None,
            engine: info.engine,
            note: Some(format!(
                "no launcher .exe found at the top of {} — set a launcher override in the editor",
                path.display()
            )),
            pid: None,
        };
    }

    LaunchPlan {
        ok: false,
        exe: None,
        cwd: None,
        engine: None,
        note: Some(format!(
            "{} is not reachable (moved, renamed, or the drive is unplugged)",
            path.display()
        )),
        pid: None,
    }
}

/// The second a launch is recorded with (#125): whole seconds since the epoch, the shape
/// `items.last_launched` holds. The plain wall clock, not the monotonic stamp batch the
/// library's writes use: two launches in one second are one answer, and the games grid has
/// an order behind the launch to fall back on, so nothing needs a sequence here.
fn launch_secs() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or_default()
}

/// Actually start the resolved executable. Returns the plan with `pid` filled.
///
/// `on_spawn` is the whole of #125's ruling, so it is a parameter and not a detail buried in
/// here. It is called with the second the child started, on the one path where a child
/// started, on the line after `spawn()` returns — before anything could look at the child, so
/// a game that died in two seconds and a game that ran all night are recorded the same way,
/// which is what the ruling asked for. A plan that never reached `spawn` (a dead path, a
/// loose zip, a resolve that said no) calls nothing at all, so the vault never records a
/// launch that did not happen.
///
/// A callback rather than a `Connection` in this module, because this file resolves and
/// spawns and has never owned the vault: giving it one would mean every spawn it ever grows —
/// a mod, a tool, anything — inherits a write to the game's row that nobody asked for. There
/// is one caller, and it is the games launch command, which is the thing that knows the row.
pub fn launch(plan: &LaunchPlan, on_spawn: impl FnOnce(i64)) -> Result<LaunchPlan, String> {
    if !plan.ok {
        return Err(plan
            .note
            .clone()
            .unwrap_or_else(|| "nothing to launch".into()));
    }
    let exe = plan.exe.as_ref().ok_or("nothing to launch")?;
    let mut cmd = std::process::Command::new(exe);
    if let Some(cwd) = &plan.cwd {
        cmd.current_dir(cwd);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("could not start {exe}: {e}"))?;
    let mut out = plan.clone();
    out.pid = Some(child.id());
    on_spawn(launch_secs());
    // We intentionally do not wait on the child; the game runs independently.
    Ok(out)
}

/// The folder a person can reach for this game (#122), with the one-line reason it is
/// that folder.
///
/// A game sits in one of three shapes on disk: a folder of files, an archive imported
/// without unpacking it (#120), or a hand-picked `.exe` saved as a launcher override.
/// All three have a folder worth opening, and for an archive that is the folder
/// **holding** the archive — this never reaches inside a container, and it writes
/// nothing next to one.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct FolderTarget {
    pub path: String,
    pub why: String,
}

fn folder_target(dir: &Path, why: &str) -> FolderTarget {
    let mut path = dir.display().to_string();
    // A `local` source row stores `file:///D:/games/Foo`, and `local_source_path` decodes it
    // without touching the separators, so the path reaching here is spelled with forward
    // slashes. The launcher never notices — `std::fs` and `CreateProcess` take either — but
    // the thing that receives *this* value is the Windows shell, so it gets the separator
    // Windows wants. Measured: without this the button hands out `D:/games/Foo` where every
    // other path the app shows is spelled `D:\games\Foo`.
    if cfg!(windows) {
        path = path.replace('/', "\\");
    }
    FolderTarget {
        path,
        why: why.to_string(),
    }
}

/// Which folder **Open Folder** should open, or `None` when this item has nothing on
/// disk to open. `local_path` and `override_path` are the same two values `resolve`
/// takes, so the button and the launch plan cannot disagree about where the game is.
pub fn folder_to_open(
    local_path: Option<&Path>,
    override_path: Option<&str>,
) -> Option<FolderTarget> {
    // A saved override names a file somebody chose on purpose, so its own folder is the
    // honest answer. A *missing* override falls through to the source instead of
    // reporting no folder: the source may still be there, and `resolve` already names
    // the dead override in its own note.
    if let Some(o) = override_path.map(PathBuf::from) {
        if o.is_file() {
            if let Some(dir) = o.parent() {
                return Some(folder_target(dir, "the folder your saved launcher sits in"));
            }
        }
    }
    let p = local_path?;
    if p.is_dir() {
        return Some(folder_target(p, "the folder this game is in"));
    }
    if p.is_file() {
        let name = p.file_name()?.to_string_lossy().to_string();
        return Some(folder_target(
            p.parent()?,
            &format!("the folder that holds {name}"),
        ));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch folder the test cannot leave behind (#83). The name used to be
    /// `goon-launch-{tag}` with no pid: two tests asking for the same tag in one process
    /// would be handed the same folder, and each one's "start clean" delete pulled the floor
    /// out from under the other.
    fn temp_base(tag: &str) -> crate::Scratch {
        crate::Scratch::named(&format!("goon-launch-{tag}"))
    }

    #[test]
    fn unity_resolves_to_matching_exe() {
        let b = temp_base("unity");
        std::fs::create_dir_all(b.join("Karryn_Data")).unwrap();
        std::fs::write(b.join("Karryn.exe"), b"MZ").unwrap();
        std::fs::write(b.join("setup_directx.exe"), b"MZ").unwrap();
        let p = resolve(Some(&b), None);
        assert!(p.ok);
        assert_eq!(p.engine, Some("unity"));
        assert!(p.exe.unwrap().ends_with("Karryn.exe"));
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn rpgm_prefers_game_exe() {
        let b = temp_base("rpgm");
        std::fs::create_dir_all(b.join("www").join("data")).unwrap();
        std::fs::write(b.join("game.rmmzproject"), b"").unwrap();
        std::fs::write(b.join("Game.exe"), b"MZ").unwrap();
        let p = resolve(Some(&b), None);
        assert!(p.ok);
        assert!(p.exe.unwrap().ends_with("Game.exe"));
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn picks_exe_matching_folder_name_over_helpers() {
        let b = temp_base("renpy");
        let g = b.join("Summer Witch [renpy] [English]");
        std::fs::create_dir_all(g.join("game")).unwrap();
        std::fs::write(g.join("game").join("script.rpy"), b"//").unwrap();
        std::fs::write(g.join("Update.exe"), b"MZ").unwrap();
        std::fs::write(g.join("Summer Witch [renpy] [English].exe"), b"MZ").unwrap();
        let p = resolve(Some(&g), None);
        assert!(p.ok);
        assert_eq!(p.engine, Some("renpy"));
        assert!(p
            .exe
            .unwrap()
            .contains("Summer Witch [renpy] [English].exe"));
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn zip_and_missing_paths_explain_themselves() {
        let b = temp_base("zip");
        let z = b.join("game.zip");
        std::fs::write(&z, b"PK").unwrap();
        let p = resolve(Some(&z), None);
        assert!(!p.ok);
        assert!(p.note.unwrap().contains("extract"));
        let p = resolve(Some(&b.join("nope")), None);
        assert!(!p.ok);
        assert!(p.note.unwrap().contains("not reachable"));
        // #137: a loose `.rar` gets the same door pointed at, and a `.7z` gets the
        // sentence that says no reader exists here — it must not point at a button that
        // can only ever fail, because `plan` shows no button for a 7z.
        let r = b.join("game.rar");
        std::fs::write(&r, b"Rar!\x1a\x07\x00").unwrap();
        let p = resolve(Some(&r), None);
        assert!(!p.ok);
        let note = p.note.unwrap();
        assert!(
            note.contains("extract") && note.contains("Extract…") && note.contains("game.rar"),
            "rar note was: {note}"
        );
        let z7 = b.join("game.7z");
        std::fs::write(&z7, b"7z\xbc\xaf\x27\x1c").unwrap();
        let p = resolve(Some(&z7), None);
        assert!(!p.ok);
        let note = p.note.unwrap();
        assert!(
            note.contains("no 7z reader") && note.contains("game.7z"),
            "7z note was: {note}"
        );
        assert!(
            !note.contains("Extract…"),
            "a 7z points at a button this build never shows: {note}"
        );
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn override_wins_and_missing_override_is_reported() {
        let b = temp_base("override");
        let real = b.join("Real.exe");
        std::fs::write(&real, b"MZ").unwrap();
        let p = resolve(None, Some(real.to_str().unwrap()));
        assert!(p.ok);
        assert_eq!(p.exe.as_deref(), Some(real.to_str().unwrap()));
        let p = resolve(None, Some(b.join("Gone.exe").to_str().unwrap()));
        assert!(!p.ok);
        assert!(p.note.unwrap().contains("saved launcher is gone"));
        std::fs::remove_dir_all(&b).unwrap();
    }

    // ---- what a launch records (#125) ----

    /// A plan whose path exists and says "launchable", built here rather than through
    /// `resolve` so the test can name an executable `resolve` has never heard of.
    fn spawn_plan(exe: &Path) -> LaunchPlan {
        LaunchPlan {
            ok: true,
            exe: Some(exe.display().to_string()),
            cwd: None,
            engine: None,
            note: None,
            pid: None,
        }
    }

    /// The ruling of 2026-12-31, measured rather than argued: **a launch whose process died
    /// immediately counts**. `whoami.exe` is a real Windows binary that prints one line and
    /// exits, so the child is gone before `launch` returns — and the stamp still lands, with
    /// the second it was supposed to. Nothing here waits on the child or stops it: exiting on
    /// its own is the reason it was chosen.
    #[test]
    fn a_spawn_that_dies_at_once_is_still_recorded() {
        let sys = std::env::var("SystemRoot").expect("Windows keeps its root in SystemRoot");
        let exe = std::path::Path::new(&sys)
            .join("System32")
            .join("whoami.exe");
        assert!(exe.is_file(), "{exe:?} is not on this machine");
        let before = launch_secs();
        let mut stamped: Option<i64> = None;
        let out = launch(&spawn_plan(&exe), |s| stamped = Some(s)).expect("whoami starts");
        let after = launch_secs();
        assert!(out.pid.is_some(), "a process that started has a pid");
        let at = stamped.expect("the spawn calls back with the second it started");
        assert!(
            at >= before - 1 && at <= after + 1,
            "the stamp is not the second the spawn happened in: {at} against {before}..{after}"
        );
    }

    /// The other half of the same ruling: **nothing that did not spawn is recorded**. A plan
    /// that resolved yes but names a file which is not a program reaches `spawn()` and fails
    /// there — the path that could leave a launch stamped that never happened — and so does a
    /// plan `resolve` refused before any spawn was considered.
    #[test]
    fn a_launch_that_never_spawned_records_nothing() {
        let b = temp_base("stamp-none");
        std::fs::create_dir_all(&b).unwrap();
        let text = b.join("notes.txt");
        std::fs::write(&text, b"this is not a program").unwrap();
        let mut stamped = 0;
        let e = launch(&spawn_plan(&text), |_| stamped += 1)
            .err()
            .expect("a text file does not start");
        assert!(e.contains("could not start"), "{e}");
        assert_eq!(stamped, 0, "a failed spawn still recorded a launch");

        let refused = resolve(Some(&b.join("no-such-folder")), None);
        let e = launch(&refused, |_| stamped += 1)
            .err()
            .expect("a missing folder is nothing to launch");
        assert!(e.contains("not reachable"), "{e}");
        assert_eq!(
            stamped, 0,
            "a plan that said no before spawning still recorded one"
        );
        std::fs::remove_dir_all(&b).unwrap();
    }

    // ---- the folder **Open Folder** opens (#122) ----

    #[test]
    fn a_folder_source_opens_its_own_folder() {
        let b = temp_base("folder-open");
        let g = b.join("Karryn");
        std::fs::create_dir_all(&g).unwrap();
        let t = folder_to_open(Some(&g), None).expect("a folder is a folder");
        assert_eq!(t.path, g.display().to_string());
        assert_eq!(t.why, "the folder this game is in");
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn an_archive_source_opens_the_folder_holding_it() {
        // The ruling: a game still inside an archive opens the folder that *contains*
        // the archive. Nothing here reaches into the container, so the answer has to be
        // the parent — and it has to name the archive, so the tooltip can say why.
        let b = temp_base("archive-open");
        std::fs::create_dir_all(&b).unwrap();
        let z = b.join("game.zip");
        std::fs::write(&z, b"PK").unwrap();
        let t = folder_to_open(Some(&z), None).expect("an archive has a folder around it");
        assert_eq!(t.path, b.display().to_string());
        assert_eq!(t.why, "the folder that holds game.zip");
        assert!(
            !t.path.ends_with(".zip"),
            "must not answer the container itself"
        );
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn an_override_opens_the_folder_its_exe_sits_in() {
        let b = temp_base("override-open");
        std::fs::create_dir_all(b.join("pick")).unwrap();
        let exe = b.join("pick").join("Game.exe");
        std::fs::write(&exe, b"MZ").unwrap();
        let t = folder_to_open(None, Some(exe.to_str().unwrap()))
            .expect("a saved launcher names a file");
        assert_eq!(t.path, b.join("pick").display().to_string());
        assert_eq!(t.why, "the folder your saved launcher sits in");
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn a_dead_override_falls_back_to_the_source_folder() {
        // The override is gone but the game is not. Saying "no folder" here would hide a
        // folder that exists, which is the #119 failure shape in a new costume.
        let b = temp_base("dead-override-open");
        let g = b.join("Game");
        std::fs::create_dir_all(&g).unwrap();
        let t = folder_to_open(Some(&g), Some(b.join("Gone.exe").to_str().unwrap()))
            .expect("the source is still on disk");
        assert_eq!(t.path, g.display().to_string());
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn nothing_on_disk_answers_no_folder() {
        // Both halves: no source at all, and a source whose path is gone. The button is
        // hidden for these rather than pressing into a refusal.
        assert!(folder_to_open(None, None).is_none());
        let b = temp_base("no-folder-open");
        let gone = b.join("was-here");
        assert!(folder_to_open(Some(&gone), None).is_none());
        assert!(folder_to_open(None, Some(b.join("Gone.exe").to_str().unwrap())).is_none());
    }
}
