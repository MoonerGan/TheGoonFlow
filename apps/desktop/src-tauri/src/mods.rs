//! #25 (increment 1): mod/tool launch recipes (D10).
//!
//! Thin recipes, not reimplementations: the app records a tool's `.exe`
//! (MTool, Cheat Engine, anything else) per game and can start it with the
//! stored arguments — exactly the user's current workflow, one click shorter.
//! The app never injects, wraps or patches anything.
//!
//! Recipe kinds:
//! - `mtool`: hand the game to the tool. A game that ships its own MTool launcher
//!   is started through it; an NW.js MTool gets MTool's own hand-off
//!   (`loaders\pendingCliLaunch.txt` + `--launch=`), which is what its generated
//!   `StartWithTool.bat` does; any other build gets the game exe as an argument.
//! - `cheat`: start Cheat Engine; attaching stays inside CE (its CLI is
//!   unreliable, so we don't pretend otherwise).
//! - `other`: start the tool with the stored args; `{game}` inside an arg is
//!   replaced by the game's exe path.
//!
//! DLL mod apply/revert (flowbak backups + manifests) is the next increment
//! and will grow this table, not fork it.

use crate::launcher::LaunchPlan;
use goon_core::db::ModRow;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// MTool's own command-line hand-off, read off the `StartWithTool.bat` that MTool
/// generates for a game it knows (field report #33's claim that this build takes no
/// command line at all was measured from `package.json` / `process.argv`, and is
/// wrong — the bat is the tool's own proof of the flow):
///
/// ```bat
/// @> "…\Tool\loaders\pendingCliLaunch.tmp" echo "%~dp0Game.exe"
/// @move /y "…\loaders\pendingCliLaunch.tmp" "…\loaders\pendingCliLaunch.txt"
/// @start "" "…\Tool\MTool.exe" "…\Tool" --launch="%~dp0Game.exe"
/// ```
///
/// So the game path reaches the tool twice: once in a file it reads on start, and
/// once as `--launch=`. The file is written as `.tmp` and moved, so the tool never
/// reads a half-written path.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct MtoolHandoff {
    /// `<tool dir>\loaders` — created if the install has no `loaders` folder yet
    pub loaders_dir: String,
    /// the game exe, exactly as it goes in the file and in `--launch=`
    pub game_exe: String,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModLaunch {
    pub ok: bool,
    pub exe: Option<String>,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub note: Option<String>,
    /// text to place on the clipboard when the tool is started. Only the fallback
    /// uses it: an NW.js MTool with no resolvable game exe, where the path has to
    /// reach the tool by drag-and-drop
    pub clipboard: Option<String>,
    /// written just before the tool is spawned (MTool's `pendingCliLaunch.txt`);
    /// nothing is written by the plan itself, which never touches the disk
    pub handoff: Option<MtoolHandoff>,
    /// filled only after a successful spawn
    pub pid: Option<u32>,
}

/// Split a stored args string like a shell would: whitespace separates,
/// double quotes group (quotes are stripped). Not full POSIX escaping —
/// recipes are short, and the UI preview shows exactly what will run.
pub fn split_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut has = false;
    for c in s.chars() {
        match c {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if has {
                    out.push(std::mem::take(&mut cur));
                    has = false;
                }
            }
            c => {
                cur.push(c);
                has = true;
            }
        }
    }
    if has {
        out.push(cur);
    }
    out
}

/// Replace `{game}` with the game exe path in every arg.
fn expand_game(args: Vec<String>, game_exe: Option<&str>) -> Vec<String> {
    args.into_iter()
        .map(|a| match game_exe {
            Some(g) => a.replace("{game}", g),
            None => a,
        })
        .collect()
}

/// True when a folder is an NW.js MToolClient install (MTool 0.6x).
///
/// `package.json` is a NW.js app manifest and there is no `process.argv` /
/// `App.argv` handling in it, which is what field report #33 read — and #33 then
/// concluded the build takes no game on the command line and removed the
/// hand-off. That conclusion is wrong: the `StartWithTool.bat` MTool generates for
/// a game it knows starts itself with `--launch="<game exe>"` after writing the
/// same path into `loaders\pendingCliLaunch.txt`. The tool reads its own file, not
/// argv, so argv inspection could not see the flow.
///
/// So this tells the two flows apart: an NW.js build gets MTool's own hand-off,
/// anything older gets the game exe as a plain argument.
pub fn is_nwjs_build(tool_dir: &Path) -> bool {
    tool_dir.join("nw.dll").exists()
}

/// Game-side launcher that already knows how to start itself under MTool.
/// Repacks ship these next to the game (`StartWithTool.bat`,
/// `MTool_Game.exe`, `launchGameWithMTool.*`) — they are the honest way in,
/// so the recipe uses them before it touches the tool itself.
/// `game_dir` is the game folder; scan is one level deep.
fn game_side_launcher(game_dir: &Path) -> Option<PathBuf> {
    let rd = fs::read_dir(game_dir).ok()?;
    for entry in rd.flatten() {
        let p = entry.path();
        if !p.is_file() {
            continue;
        }
        let name = p.file_name()?.to_string_lossy().to_lowercase();
        let stem = name.split('.').next().unwrap_or("");
        let ext = name.rsplit('.').next().unwrap_or("");
        if !matches!(ext, "bat" | "cmd" | "exe" | "lnk") {
            continue;
        }
        // `_LAA_BAK` backups and config helpers are not launchers
        if name.contains('_') && name.contains("bak") {
            continue;
        }
        if stem.contains("withtool") || stem.contains("withmtool") || stem.starts_with("mtool_game")
        {
            return Some(p);
        }
    }
    None
}

/// What launching this recipe would run — never spawns.
/// `game` is the game's own resolved launch plan (may be !ok).
pub fn recipe(m: &ModRow, game: &LaunchPlan) -> ModLaunch {
    let path = PathBuf::from(&m.path);
    let base = |exe: Option<String>, args: Vec<String>, note: Option<String>| ModLaunch {
        ok: exe.is_some(),
        exe,
        args,
        cwd: path.parent().map(|p| p.display().to_string()),
        note,
        clipboard: None,
        handoff: None,
        pid: None,
    };

    if !path.exists() {
        return base(
            None,
            Vec::new(),
            Some(format!(
                "{} is not reachable (moved, renamed, or the drive is unplugged)",
                path.display()
            )),
        );
    }
    let is_exe = path
        .extension()
        .is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case("exe"));
    if path.is_dir() || !is_exe {
        return base(
            None,
            Vec::new(),
            Some(format!(
                "{} is not an .exe — point the recipe at the tool's executable",
                path.display()
            )),
        );
    }

    let game_exe = game.exe.clone();
    let stored = split_args(&m.args);
    match m.kind.as_str() {
        "mtool" => {
            // layered — never invent behaviour for the tool:
            //   1. the game's own MTool launcher (MTool writes one next to a
            //      game it has started) — exactly the flow the user uses by
            //      hand, so it cannot drift from what the tool expects;
            //   2. NW.js MToolClient with no such launcher: MTool's own
            //      hand-off, `loaders\pendingCliLaunch.txt` + `--launch=`,
            //      which is what its generated bat does;
            //   3. anything else: pass the game exe as an argument (the old
            //      native MTool flow).
            let game_dir = game.cwd.clone().map(PathBuf::from).or_else(|| {
                game_exe.as_ref().map(|e| {
                    PathBuf::from(e)
                        .parent()
                        .unwrap_or(Path::new("."))
                        .to_path_buf()
                })
            });
            if let Some(dir) = &game_dir {
                if let Some(launcher) = game_side_launcher(dir) {
                    return ModLaunch {
                        ok: true,
                        exe: Some(launcher.display().to_string()),
                        args: Vec::new(),
                        cwd: Some(dir.display().to_string()),
                        note: Some(
                            "using the game's own MTool launcher — that is what actually starts it \
                             under the tool (the recipe never edits the tool's own game list)"
                                .into(),
                        ),
                        clipboard: None,
                        handoff: None,
                        pid: None,
                    };
                }
            }
            let tool_dir = path.parent().unwrap_or(Path::new("."));
            if is_nwjs_build(tool_dir) {
                // The tool's own bat proves this build does take a target: the
                // game path in `loaders\pendingCliLaunch.txt` plus `--launch=`.
                // Field report #33 said otherwise and removed the hand-off, which
                // is why the recipe stopped starting the game.
                if let Some(g) = &game_exe {
                    return ModLaunch {
                        ok: true,
                        exe: Some(m.path.clone()),
                        // the same two arguments, in the same order, as the bat:
                        // the tool folder, then --launch="<game exe>"
                        args: vec![tool_dir.display().to_string(), format!("--launch={g}")],
                        cwd: Some(tool_dir.display().to_string()),
                        note: Some(
                            "starting MTool with this game handed over the way MTool's own \
                             StartWithTool.bat does (pendingCliLaunch.txt + --launch). If MTool \
                             opens without the game, drag the exe into it once: MTool then writes \
                             that launcher, and the recipe uses it directly from then on"
                                .into(),
                        ),
                        clipboard: None,
                        handoff: Some(MtoolHandoff {
                            loaders_dir: tool_dir.join("loaders").display().to_string(),
                            game_exe: g.clone(),
                        }),
                        pid: None,
                    };
                }
                return ModLaunch {
                    ok: true,
                    exe: Some(m.path.clone()),
                    args: Vec::new(),
                    cwd: Some(tool_dir.display().to_string()),
                    note: Some(
                        "this game has no resolvable launcher exe, so there is nothing to hand to \
                         MTool — open the game folder and drag its exe into MTool"
                            .into(),
                    ),
                    clipboard: None,
                    handoff: None,
                    pid: None,
                };
            }
            let note = match &game_exe {
                Some(_) => None,
                None => Some(
                    "the game has no resolvable launcher exe — the tool starts without a target (set a launcher override or link the game folder)"
                        .into(),
                ),
            };
            base(Some(m.path.clone()), game_exe.into_iter().collect(), note)
        }
        "cheat" => base(
            Some(m.path.clone()),
            expand_game(stored, game_exe.as_deref()),
            Some("attach to the game inside Cheat Engine".into()),
        ),
        _ => base(
            Some(m.path.clone()),
            expand_game(stored, game_exe.as_deref()),
            None,
        ),
    }
}

/// Writes the file MTool reads for a command-line launch, the way its own bat
/// does: the quoted path into `pendingCliLaunch.tmp`, then a move onto
/// `pendingCliLaunch.txt` so the tool never reads a half-written path.
///
/// The line ends CRLF and the path keeps its quotes — `echo "%~dp0Game.exe"` is
/// what MTool writes for itself, and that is the shape it parses.
fn write_pending_cli_launch(loaders_dir: &Path, game_exe: &str) -> io::Result<()> {
    fs::create_dir_all(loaders_dir)?;
    let tmp = loaders_dir.join("pendingCliLaunch.tmp");
    fs::write(&tmp, format!("\"{game_exe}\"\r\n"))?;
    fs::rename(&tmp, loaders_dir.join("pendingCliLaunch.txt"))
}

/// Puts `text` on the Windows clipboard. clip.exe reads the console codepage,
/// so the bytes go in as UTF-16LE with a BOM — game paths here routinely carry
/// Japanese characters that would otherwise arrive as mojibake.
fn copy_to_clipboard(text: &str) -> bool {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = match std::process::Command::new("clip.exe")
        .stdin(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return false,
    };
    if let Some(mut sink) = child.stdin.take() {
        let mut buf: Vec<u8> = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            buf.extend_from_slice(&u.to_le_bytes());
        }
        if sink.write_all(&buf).is_err() {
            return false;
        }
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

/// Actually start it. Returns the plan with `pid` filled.
pub fn launch(l: &ModLaunch) -> Result<ModLaunch, String> {
    if !l.ok {
        return Err(l.note.clone().unwrap_or_else(|| "nothing to launch".into()));
    }
    let exe = l.exe.as_ref().ok_or("nothing to launch")?;
    if let Some(h) = &l.handoff {
        // Before the spawn: the tool reads this file when it starts, so a launch
        // that could not write it would start MTool with no target and read as a
        // success. Better to say so than to open an empty tool.
        write_pending_cli_launch(Path::new(&h.loaders_dir), &h.game_exe)
            .map_err(|e| format!("could not hand the game to MTool: {e}"))?;
    }
    let mut cmd = std::process::Command::new(exe);
    cmd.args(&l.args);
    if let Some(cwd) = &l.cwd {
        cmd.current_dir(cwd);
    }
    let child = cmd
        .spawn()
        .map_err(|e| format!("could not start {exe}: {e}"))?;
    let mut out = l.clone();
    out.pid = Some(child.id());
    if let Some(text) = &l.clipboard {
        // Only after the tool is up: the clipboard is the hand-off, and losing
        // it silently is why users think the app "did nothing".
        out.note = Some(match copy_to_clipboard(text) {
            true => format!(
                "{} — copied to the clipboard: {text}",
                l.note.clone().unwrap_or_default()
            ),
            false => format!(
                "{} — the clipboard refused, copy it yourself: {text}",
                l.note.clone().unwrap_or_default()
            ),
        });
    }
    // Like games: the tool runs independently of the app.
    Ok(out)
}

// ---------- dll / patch mod deploy (#25 increment 2) ----------
//
// Apply = deploy the mod's files into the game folder, but *never* destroy
// anything: every file we replace is first moved to `<name>.flowbak` (only if
// no flowbak exists yet — the original game file always wins), and the exact
// file list is recorded in the manifest so Revert can undo it. Everything is
// pre-screened (zip-slip names, directory collisions) so a bad payload never
// lands half-applied; a mid-run failure rolls the whole attempt back.

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct ManifestEntry {
    /// path inside the game folder, relative, with '/' separators
    pub file: String,
    /// true when an original was backed up to `<file>.flowbak`
    pub had_backup: bool,
    /// sha256 of the deployed mod bytes (integrity + clobber detection)
    pub sha256: String,
}

pub const BAK_SUFFIX: &str = ".flowbak";

/// Reject traversal/absolute entry names (same discipline as extract.rs).
fn safe_rel(name: &str) -> Option<()> {
    let rel = Path::new(name);
    for c in rel.components() {
        match c {
            std::path::Component::Normal(_) | std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    Some(())
}

/// List the mod payload's files (relative names, '/' separators) from a
/// folder or zip, pre-screened for safety.
fn payload_files(payload: &Path) -> Result<Vec<String>, String> {
    if payload.is_dir() {
        let mut out = Vec::new();
        let mut stack = vec![payload.to_path_buf()];
        while let Some(dir) = stack.pop() {
            for e in fs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
                let e = e.map_err(|e| e.to_string())?;
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    let rel = p
                        .strip_prefix(payload)
                        .map_err(|_| "payload walk slipped".to_string())?
                        .to_string_lossy()
                        .replace('\\', "/");
                    safe_rel(&rel).ok_or_else(|| {
                        format!("payload entry \"{rel}\" escapes the game folder")
                    })?;
                    out.push(rel);
                }
            }
        }
        Ok(out)
    } else if payload
        .extension()
        .is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case("zip"))
    {
        let file = fs::File::open(payload)
            .map_err(|e| format!("cannot open {}: {e}", payload.display()))?;
        let mut za = zip::ZipArchive::new(file).map_err(|e| format!("unreadable zip: {e}"))?;
        let mut out = Vec::new();
        for i in 0..za.len() {
            let entry = za.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let rel = entry.name().replace('\\', "/");
            safe_rel(&rel)
                .ok_or_else(|| format!("archive entry \"{rel}\" escapes the game folder"))?;
            out.push(rel);
        }
        Ok(out)
    } else {
        // single loose file (a bare .dll) — deploys under its own name
        let name = payload
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .ok_or("payload has no file name")?;
        Ok(vec![name])
    }
}

/// Read one payload entry's bytes (folder file, zip entry, or loose file).
fn payload_bytes(payload: &Path, rel: &str) -> Result<Vec<u8>, String> {
    if payload.is_dir() {
        fs::read(payload.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR)))
            .map_err(|e| format!("{rel}: {e}"))
    } else if payload
        .extension()
        .is_some_and(|x| x.to_string_lossy().eq_ignore_ascii_case("zip"))
    {
        let file = fs::File::open(payload).map_err(|e| e.to_string())?;
        let mut za = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let mut entry = za.by_name(rel).map_err(|e| format!("{rel}: {e}"))?;
        let mut buf = Vec::new();
        io::Read::read_to_end(&mut entry, &mut buf).map_err(|e| format!("{rel}: {e}"))?;
        Ok(buf)
    } else {
        fs::read(payload).map_err(|e| e.to_string())
    }
}

/// Deploy the payload into `game_dir`. Returns the manifest on success; on
/// any failure everything already done is rolled back.
pub fn apply(payload: &Path, game_dir: &Path) -> Result<Vec<ManifestEntry>, String> {
    if !game_dir.is_dir() {
        return Err(format!(
            "game folder {} is not reachable",
            game_dir.display()
        ));
    }
    let files = payload_files(payload)?;
    if files.is_empty() {
        return Err("the mod payload contains no files".into());
    }

    // Pre-flight: no mod file may land on top of a directory.
    for rel in &files {
        let target = game_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        if target.is_dir() {
            return Err(format!(
                "{} is a folder in the game — a mod file cannot replace it",
                rel
            ));
        }
    }

    let mut done: Vec<ManifestEntry> = Vec::new();
    let run = (|| -> Result<(), String> {
        for rel in &files {
            let bytes = payload_bytes(payload, rel)?;
            let target = game_dir.join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            let bak = {
                let mut s = target.clone().into_os_string();
                s.push(BAK_SUFFIX);
                PathBuf::from(s)
            };
            let had_backup = target.is_file();
            if had_backup && !bak.exists() {
                fs::rename(&target, &bak).map_err(|e| format!("could not back up {rel}: {e}"))?;
            }
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{rel}: {e}"))?;
            }
            fs::write(&target, &bytes).map_err(|e| format!("{rel}: {e}"))?;
            done.push(ManifestEntry {
                file: rel.clone(),
                had_backup,
                sha256: goon_core::media::sha256_hex(&bytes),
            });
        }
        Ok(())
    })();
    if let Err(e) = run {
        // Roll everything back so the game is exactly as it was before.
        for entry in done.iter().rev() {
            let target = game_dir.join(entry.file.replace('/', std::path::MAIN_SEPARATOR_STR));
            let _ = fs::remove_file(&target);
            if entry.had_backup {
                let mut s = target.into_os_string();
                s.push(BAK_SUFFIX);
                let _ = fs::rename(
                    PathBuf::from(s),
                    game_dir.join(entry.file.replace('/', std::path::MAIN_SEPARATOR_STR)),
                );
            }
        }
        return Err(e);
    }
    Ok(done)
}

/// Undo a recorded deploy. Missing flowbaks (a game update already wiped
/// them) are reported per file instead of aborting the whole revert.
pub fn revert(game_dir: &Path, manifest: &[ManifestEntry]) -> Vec<String> {
    let mut notes = Vec::new();
    for entry in manifest.iter().rev() {
        let sep = entry.file.replace('/', std::path::MAIN_SEPARATOR_STR);
        let target = game_dir.join(&sep);
        if entry.had_backup {
            let mut s = target.clone().into_os_string();
            s.push(BAK_SUFFIX);
            let bak = PathBuf::from(s);
            if bak.exists() {
                let _ = fs::remove_file(&target);
                if let Err(e) = fs::rename(&bak, &target) {
                    notes.push(format!("could not restore {}: {e}", entry.file));
                }
            } else {
                notes.push(format!(
                    "{}: no .flowbak backup to restore (an update probably removed it)",
                    entry.file
                ));
            }
        } else if target.exists() {
            let _ = fs::remove_file(&target);
        }
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(ok: bool, exe: Option<&str>) -> LaunchPlan {
        LaunchPlan {
            ok,
            exe: exe.map(String::from),
            cwd: None,
            engine: None,
            note: None,
            pid: None,
        }
    }

    fn row(kind: &str, path: &Path, args: &str) -> ModRow {
        ModRow {
            id: 1,
            name: "t".into(),
            kind: kind.into(),
            path: path.display().to_string(),
            args: args.into(),
            created_at: "0".into(),
            status: "linked".into(),
            manifest: None,
        }
    }

    #[test]
    fn args_split_handles_quotes() {
        assert_eq!(split_args(""), Vec::<String>::new());
        assert_eq!(split_args("a b\tc"), vec!["a", "b", "c"]);
        assert_eq!(
            split_args(r#"--open "C:\My Game\save slot 1.sav" -x"#),
            vec!["--open", r"C:\My Game\save slot 1.sav", "-x"]
        );
    }

    #[test]
    fn mtool_recipe_passes_game_exe_as_argument() {
        let b = crate::Scratch::named("goon-mods-mtool");
        let _ = std::fs::remove_dir_all(&b);
        std::fs::create_dir_all(&b).unwrap();
        let tool = b.join("MTool.exe");
        std::fs::write(&tool, b"MZ").unwrap();

        let r = recipe(
            &row("mtool", &tool, ""),
            &plan(true, Some(r"D:\g\Karryn.exe")),
        );
        assert!(r.ok);
        assert_eq!(r.args, vec![r"D:\g\Karryn.exe"]);
        assert_eq!(r.cwd.as_deref(), Some(b.display().to_string().as_str()));

        // no game exe resolved: still launches the tool, with an explanation
        let r = recipe(&row("mtool", &tool, ""), &plan(false, None));
        assert!(r.ok);
        assert!(r.args.is_empty());
        assert!(r.note.unwrap().contains("no resolvable launcher"));
        std::fs::remove_dir_all(&b).unwrap();
    }

    /// MTool 0.6x is an NW.js app — but "it takes no game on the command line"
    /// (the conclusion of field report #33) is wrong. The `StartWithTool.bat` that
    /// MTool generates for its own games hands the game over twice: the quoted
    /// path in `loaders\pendingCliLaunch.txt`, and `--launch=` on the command
    /// line. The recipe does the same, and only falls back to drag-and-drop when
    /// there is no game exe to name.
    #[test]
    fn nwjs_mtool_recipe_hands_the_game_over_the_way_mtool_does() {
        let b = crate::Scratch::named("goon-mods-nwjs");
        let _ = std::fs::remove_dir_all(&b);
        let tool_dir = b.join("Tool");
        let game_dir = b.join("Princess of Light");
        std::fs::create_dir_all(&tool_dir).unwrap();
        std::fs::create_dir_all(&game_dir).unwrap();
        let tool = tool_dir.join("MTool.exe");
        std::fs::write(&tool, b"MZ").unwrap();
        std::fs::write(tool_dir.join("nw.dll"), b"").unwrap(); // the NW.js tell
        assert!(is_nwjs_build(&tool_dir));

        // 1. game ships its own launcher → use it, no args, game folder as cwd
        std::fs::write(game_dir.join("StartWithTool.bat"), b"@echo off").unwrap();
        let game_exe = game_dir.join("GamePro.exe");
        std::fs::write(&game_exe, b"MZ").unwrap();
        let r = recipe(
            &row("mtool", &tool, ""),
            &plan(true, Some(game_exe.to_str().unwrap())),
        );
        assert!(r.ok);
        assert!(r.exe.as_deref().unwrap().ends_with("StartWithTool.bat"));
        assert!(r.args.is_empty());
        assert!(r.note.unwrap().contains("game's own MTool launcher"));

        // 2. no game-side launcher → MTool's own CLI hand-off, same two arguments
        //    in the same order as its bat: the tool folder, then --launch=<exe>
        std::fs::remove_file(game_dir.join("StartWithTool.bat")).unwrap();
        let r = recipe(
            &row("mtool", &tool, ""),
            &plan(true, Some(game_exe.to_str().unwrap())),
        );
        assert!(r.ok);
        assert_eq!(r.exe.as_deref(), Some(tool.to_str().unwrap()));
        assert_eq!(
            r.args,
            vec![
                tool_dir.display().to_string(),
                format!("--launch={}", game_exe.display())
            ]
        );
        let h = r
            .handoff
            .expect("the game is handed over, not just mentioned");
        assert_eq!(
            h.loaders_dir,
            tool_dir.join("loaders").display().to_string()
        );
        assert_eq!(h.game_exe, game_exe.to_str().unwrap());
        assert_eq!(
            r.clipboard, None,
            "no clipboard detour when the tool can be told directly"
        );

        // 3. the file MTool reads: quoted path, CRLF, and no half-written .tmp
        write_pending_cli_launch(&tool_dir.join("loaders"), &game_exe.display().to_string())
            .expect("the hand-off file is written");
        assert_eq!(
            std::fs::read_to_string(tool_dir.join("loaders").join("pendingCliLaunch.txt")).unwrap(),
            format!("\"{}\"\r\n", game_exe.display())
        );
        assert!(
            !tool_dir
                .join("loaders")
                .join("pendingCliLaunch.tmp")
                .exists(),
            "the .tmp is moved, not left behind"
        );

        // 4. nothing to name → the tool opens and says why the game cannot follow
        let r = recipe(&row("mtool", &tool, ""), &plan(false, None));
        assert!(r.ok);
        assert!(r.args.is_empty());
        assert!(r.handoff.is_none());
        assert!(r.note.unwrap().contains("no resolvable launcher"));

        // `_LAA_BAK` backups are not launchers
        std::fs::write(game_dir.join("MTool_Game.exe_LAA_BAK"), b"MZ").unwrap();
        assert!(game_side_launcher(&game_dir).is_none());

        // 3. a non-NW.js tool keeps the old argument-passing flow
        let plain = b.join("plain").join("MTool.exe");
        std::fs::create_dir_all(plain.parent().unwrap()).unwrap();
        std::fs::write(&plain, b"MZ").unwrap();
        let r = recipe(
            &row("mtool", &plain, ""),
            &plan(true, Some(r"D:\g\Karryn.exe")),
        );
        assert_eq!(r.args, vec![r"D:\g\Karryn.exe"]);
        assert_eq!(r.clipboard, None);
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn other_recipe_expands_game_placeholder() {
        let b = crate::Scratch::named("goon-mods-other");
        let _ = std::fs::remove_dir_all(&b);
        std::fs::create_dir_all(&b).unwrap();
        let tool = b.join("patcher.exe");
        std::fs::write(&tool, b"MZ").unwrap();

        let r = recipe(
            &row("other", &tool, r#"--target "{game}" --silent"#),
            &plan(true, Some(r"D:\g\Karryn.exe")),
        );
        assert!(r.ok);
        assert_eq!(r.args, vec!["--target", r"D:\g\Karryn.exe", "--silent"]);
        std::fs::remove_dir_all(&b).unwrap();
    }

    #[test]
    fn dead_or_wrong_paths_explain_themselves() {
        let b = crate::Scratch::named("goon-mods-dead");
        let _ = std::fs::remove_dir_all(&b);
        std::fs::create_dir_all(&b).unwrap();
        let dir = b.join("toolfolder");
        std::fs::create_dir_all(&dir).unwrap();

        let r = recipe(&row("cheat", &b.join("gone.exe"), ""), &plan(false, None));
        assert!(!r.ok);
        assert!(r.note.unwrap().contains("not reachable"));

        let r = recipe(&row("cheat", &dir, ""), &plan(false, None));
        assert!(!r.ok);
        assert!(r.note.unwrap().contains("not an .exe"));
        std::fs::remove_dir_all(&b).unwrap();
    }

    /// #25 increment 2: apply backs originals up as *.flowbak, revert
    /// restores them and removes files the mod added.
    #[test]
    fn apply_revert_roundtrip_folder_payload() {
        let b = crate::Scratch::named("goon-mods-apply");
        let _ = std::fs::remove_dir_all(&b);
        let game = b.join("game");
        let payload = b.join("modfiles");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(payload.join("data")).unwrap();
        std::fs::write(game.join("Game.exe"), b"ORIGINAL").unwrap();
        std::fs::write(payload.join("Game.exe"), b"PATCHED").unwrap();
        std::fs::write(payload.join("data").join("extra.dat"), b"NEW").unwrap();

        let m = apply(&payload, &game).expect("apply");
        assert_eq!(m.len(), 2);
        assert_eq!(fs::read(game.join("Game.exe")).unwrap(), b"PATCHED");
        assert_eq!(
            fs::read(game.join("Game.exe.flowbak")).unwrap(),
            b"ORIGINAL"
        );
        assert!(game.join("data").join("extra.dat").is_file());

        let notes = revert(&game, &m);
        assert!(notes.is_empty(), "notes: {notes:?}");
        assert_eq!(fs::read(game.join("Game.exe")).unwrap(), b"ORIGINAL");
        assert!(!game.join("Game.exe.flowbak").exists());
        assert!(!game.join("data").join("extra.dat").exists());
        std::fs::remove_dir_all(&b).unwrap();
    }

    /// A zip payload deploys the same way; the sha256 in the manifest matches
    /// the deployed bytes (clobber detection will use it).
    #[test]
    fn apply_zip_payload_records_hashes() {
        let b = crate::Scratch::named("goon-mods-zip");
        let _ = std::fs::remove_dir_all(&b);
        let game = b.join("game");
        std::fs::create_dir_all(&game).unwrap();
        let z = b.join("mod.zip");
        let f = fs::File::create(&z).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::FileOptions::<()>::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("sub/mod.dll", opts).unwrap();
        io::Write::write_all(&mut zw, b"DLLBYTES").unwrap();
        zw.finish().unwrap();

        let m = apply(&z, &game).expect("apply zip");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].file, "sub/mod.dll");
        assert!(!m[0].had_backup, "new file has no flowbak");
        assert_eq!(m[0].sha256, goon_core::media::sha256_hex(b"DLLBYTES"));
        assert!(game.join("sub").join("mod.dll").is_file());
        revert(&game, &m);
        assert!(!game.join("sub").join("mod.dll").exists());
        std::fs::remove_dir_all(&b).unwrap();
    }

    /// A zip-slip entry aborts the whole apply before anything is written.
    #[test]
    fn apply_refuses_escaping_entries() {
        let b = crate::Scratch::named("goon-mods-slip");
        let _ = std::fs::remove_dir_all(&b);
        let game = b.join("game");
        std::fs::create_dir_all(&game).unwrap();
        let z = b.join("evil.zip");
        let f = fs::File::create(&z).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::FileOptions::<()>::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("ok.dll", opts).unwrap();
        io::Write::write_all(&mut zw, b"x").unwrap();
        zw.start_file("../escaped.dll", opts).unwrap();
        io::Write::write_all(&mut zw, b"x").unwrap();
        zw.finish().unwrap();

        let e = apply(&z, &game).unwrap_err();
        assert!(e.contains("escapes"), "message was: {e}");
        assert!(!game.join("ok.dll").exists(), "nothing may be written");
        assert!(!b.join("escaped.dll").exists());
        std::fs::remove_dir_all(&b).unwrap();
    }

    /// A mod file that would overwrite an existing *directory* aborts clean.
    #[test]
    fn apply_refuses_directory_collisions() {
        let b = crate::Scratch::named("goon-mods-dircol");
        let _ = std::fs::remove_dir_all(&b);
        let game = b.join("game");
        std::fs::create_dir_all(game.join("Data")).unwrap();
        let payload = b.join("payload");
        std::fs::create_dir_all(&payload).unwrap();
        std::fs::write(
            payload.join("Data"),
            b"i am a file pretending to be a folder",
        )
        .unwrap();

        let e = apply(&payload, &game).unwrap_err();
        assert!(e.contains("is a folder"), "message was: {e}");
        assert!(game.join("Data").is_dir());
        std::fs::remove_dir_all(&b).unwrap();
    }
}
