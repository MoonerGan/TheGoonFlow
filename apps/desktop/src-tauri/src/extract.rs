//! #17 (increment 1): extract a game archive into a real launchable folder.
//!
//! The launcher (#18) deliberately refuses to run a loose archive — games need
//! a folder (cwd for saves/config). This closes that loop: a game item whose
//! only local source is an archive gets it unpacked *next to the archive*
//! (`D:\games\Foo.zip` → `D:\games\Foo`, and the same shape for
//! `D:\games\Foo.rar`), and the resulting folder is attached as a second local
//! source so the Launch block lights up. The archive itself is never touched:
//! it stays where it is, byte for byte, and only the new folder is linked.
//!
//! Guards: zip-slip entries (absolute paths, drive letters, `..`) abort the
//! run and discard the partial folder; single top-level directories are
//! unwrapped so the game folder sits directly at the destination (repack
//! archives almost always contain one); the job stays cancellable and shows
//! progress.
//!
//! #137 opened the same door to a `.rar`, and the rar half has one shape the
//! zip half does not. The UnRAR library in this build reads an entry **whole**
//! — #94 measured that there is no partial read — so each entry is unpacked
//! into memory here and written by this module, never by the library's own
//! extract call, which would create folders this module has not screened. That
//! is also why an entry's *declared* size is answered before any read starts:
//! [`MAX_RAR_EXTRACT_ENTRY_BYTES`] is the wall where holding one entry stops
//! being a copy and starts being the machine's memory, and an entry over it is
//! refused by name and size instead of attempted. A rar destination that
//! already exists is refused rather than written into; the zip path's habit of
//! adopting a folder that is already there is left exactly as #17 tested it.
//!
//! What this build cannot do answers with the archive's name in the sentence —
//! not a crash and not a quiet zero: a `.7z` has no reader here at all, and a
//! `.rar` split across volumes has to be joined first. One limit is said rather
//! than guarded, because it cannot be read: the library's `FileHeader` carries
//! no redirect type, so nothing in this build can tell a symlink or junction
//! entry from a file. The protection is structural instead — this module writes
//! plain files through [`safe_join`] and its own write calls and never asks the
//! library to extract, so no link, junction or reparse point can be created on
//! this path.

use goon_core::db;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::archive::Container;
use crate::jobs::JobHandle;
use crate::Core;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExtractPlan {
    /// the archive we would extract
    pub archive: String,
    /// the folder it would land in
    pub dest: String,
    /// true when the folder already exists: the zip path re-links it, the rar
    /// path refuses to write into it
    pub already_extracted: bool,
}

#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ExtractReport {
    pub dest: String,
    pub entries: usize,
    pub bytes: u64,
    pub source_added: bool,
    pub note: Option<String>,
}

/// The archive to unpack: the first container this build has a reader for, or —
/// when there is none — the first container at all, so a `.7z` is refused by name
/// instead of being answered as "this game has no archive".
pub fn archive_source(sources: &[db::SourceRow]) -> Option<(PathBuf, Container)> {
    let found = crate::archive::archives_in(sources);
    found
        .iter()
        .find(|(_, k)| matches!(k, Container::Zip | Container::Rar))
        .or_else(|| found.first())
        .cloned()
}

/// What extraction would do for this item. `None` when there is nothing this build
/// could unpack: no container source at all, or a 7z, which has no reader here (the
/// archive's own contents panel already says that, #94). `extract_for_item` still
/// answers a 7z by name when it is asked.
pub fn plan(sources: &[db::SourceRow]) -> Option<ExtractPlan> {
    let (archive, kind) = archive_source(sources)?;
    if !matches!(kind, Container::Zip | Container::Rar) {
        return None;
    }
    let dest = dest_for(&archive);
    Some(ExtractPlan {
        archive: archive.display().to_string(),
        dest: dest.display().to_string(),
        already_extracted: dest.is_dir(),
    })
}

/// `D:\games\Foo.zip` → `D:\games\Foo`, `D:\games\Foo.rar` → `D:\games\Foo`
/// (keeps dots in names intact).
fn dest_for(archive: &Path) -> PathBuf {
    let stem = archive.file_stem().map(|s| s.to_string_lossy().to_string());
    match (archive.parent(), stem) {
        (Some(parent), Some(stem)) => parent.join(stem),
        _ => PathBuf::from("extracted"),
    }
}

/// Reject traversal/absolute entry names. zip's own enclosed_name() already
/// strips most of this — we double-check and abort instead of silently
/// rewriting a game file's path.
///
/// Two spellings are refused on top of the components, because Windows resolves
/// them differently from the bytes in the archive: a part holding a `:` (a drive
/// prefix, or an NTFS alternate data stream — `Game.exe:saved` writes no file a
/// person can see), and a part ending in a dot or a space, which the system
/// strips off before it resolves the path — so `".. /evil.txt"` would land
/// *outside* `dest` as `dest\..\evil.txt`. Neither spelling is a legal Windows
/// file name, so refusing one costs nothing legitimate. The rar reader rewrites
/// `:` to `_` before this module sees a name, so the `:` rule is a zip rule in
/// practice and a spare wall on the rar path; item 99 of `docs/TESTING.md` holds
/// that measurement.
fn safe_join(dest: &Path, name: &str) -> Option<PathBuf> {
    let rel = Path::new(name);
    let mut out = dest.to_path_buf();
    for c in rel.components() {
        match c {
            Component::Normal(part) => {
                let s = part.to_string_lossy();
                if s.contains(':') || s.ends_with('.') || s.ends_with(' ') {
                    return None;
                }
                out.push(part);
            }
            Component::CurDir => {}
            // ParentDir, RootDir, Prefix (drive letters) all escape the folder
            _ => return None,
        }
    }
    Some(out)
}

#[derive(Debug)]
pub(crate) struct Extracted {
    entries: usize,
    bytes: u64,
}

/// Pull `zip` into `dest`. `tick(i, total, name)` feeds progress; returning
/// true from `cancel` stops and removes the partial folder.
pub(crate) fn extract_zip(
    zip: &Path,
    dest: &Path,
    cancel: &dyn Fn() -> bool,
    tick: &mut dyn FnMut(usize, usize, &str),
) -> Result<Extracted, String> {
    let file = fs::File::open(zip).map_err(|e| format!("cannot open {}: {e}", zip.display()))?;
    let mut za = zip::ZipArchive::new(file).map_err(|e| format!("unreadable zip: {e}"))?;
    let total = za.len();

    // Pre-flight: every entry name must stay inside dest. Checking up front
    // means a malicious archive never gets halfway unpacked.
    for i in 0..total {
        let entry = za
            .by_index(i)
            .map_err(|e| format!("zip read failed: {e}"))?;
        let name = entry.name().to_string();
        if safe_join(dest, &name).is_none() {
            return Err(format!(
                "archive entry \"{name}\" tries to escape the game folder — nothing extracted"
            ));
        }
    }

    let created = !dest.exists();
    fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;

    let mut got = Extracted {
        entries: 0,
        bytes: 0,
    };
    let run = (|| -> Result<(), String> {
        for i in 0..total {
            if cancel() {
                return Err("__cancelled__".into());
            }
            let mut entry = za
                .by_index(i)
                .map_err(|e| format!("zip read failed: {e}"))?;
            let name = entry.name().to_string();
            let out = safe_join(dest, &name)
                .ok_or_else(|| format!("archive entry \"{name}\" escapes the folder"))?;
            if entry.is_dir() {
                fs::create_dir_all(&out).map_err(|e| format!("{name}: {e}"))?;
            } else {
                if let Some(parent) = out.parent() {
                    fs::create_dir_all(parent).map_err(|e| format!("{name}: {e}"))?;
                }
                let mut of = fs::File::create(&out).map_err(|e| format!("{name}: {e}"))?;
                let n = io::copy(&mut entry, &mut of).map_err(|e| format!("{name}: {e}"))?;
                got.bytes += n;
            }
            got.entries += 1;
            if i % 16 == 0 || i + 1 == total {
                tick(i + 1, total, &name);
            }
        }
        Ok(())
    })();
    if let Err(e) = run {
        if created {
            let _ = fs::remove_dir_all(dest); // never leave half a game behind
        }
        return Err(if e == "__cancelled__" {
            "stopped — partial extraction discarded".into()
        } else {
            e
        });
    }

    Ok(got)
}

// ---------- rar (#137) ----------
//
// The shape comes from what the library can actually do, which #94 measured rather
// than assumed: an entry is read **whole** — one call, one `Vec<u8>`, no partial
// read — so this branch unpacks each entry into memory and writes it out itself.
// That choice is what keeps the guards true: the library's own `extract_with_base`
// would hand the vendored C reader a destination and let it create folders this
// module has never screened.

/// The largest single rar entry this build will unpack.
///
/// A zip entry streams (`io::copy` off the deflate reader), so the zip path needs no
/// per-entry ceiling; a rar entry does not stream at all, so its unpacked size becomes
/// one block of memory before a single byte is written. This is the wall where that
/// stops being a copy and starts being the machine's memory. It is the same number
/// `archive::MAX_VIDEO_ENTRY_BYTES` set for the largest entry this app will take out of
/// a container at all — a related fact, not the same fact (holding an entry versus
/// addressing a window inside one), so it gets its own constant here rather than
/// borrowing that one: moving the streaming ceiling must not silently move extraction.
pub const MAX_RAR_EXTRACT_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// Why this entry is too big to hold, or `None`. The header's declared size answers it
/// before a byte is read, and the answer carries the entry's name and that size,
/// because a number nobody can point at is not a refusal. At exactly the ceiling it is
/// `None` — a wall, not a worry that fires early.
fn cap_problem(name: &str, size: u64) -> Option<String> {
    if size <= MAX_RAR_EXTRACT_ENTRY_BYTES {
        return None;
    }
    Some(format!(
        "\"{name}\" is {size} B, over the {MAX_RAR_EXTRACT_ENTRY_BYTES} B this build can hold \
         for one rar entry — a rar entry is read whole into memory, so an entry that big has to \
         be unpacked by a tool that streams it"
    ))
}

/// One volume of a split set, named by the number its own file name carries.
fn one_volume(archive: &Path, part: u32) -> String {
    format!(
        "{} is volume {part} of a split rar — this build extracts a single-volume archive, so \
         join the volumes first or unpack the set with your own archiver",
        archive.display()
    )
}

/// An entry that runs on into another volume, named by that entry.
fn continues_in_another_volume(name: &str) -> String {
    format!(
        "\"{name}\" continues in another volume of this rar — this build extracts a \
         single-volume archive, so join the volumes first or unpack the set with your own archiver"
    )
}

/// The `.7z` answer: this build has no reader for that container at all. It names the
/// archive it was asked about instead of writing an empty folder or answering a zero.
fn no_seven_z_reader(archive: &Path) -> String {
    format!(
        "{} is a 7z, and this build has no 7z reader — nothing was extracted; unpack it with \
         your own archiver and add that folder",
        archive.display()
    )
}

/// A destination that already holds something. Nothing is merged into it and nothing is
/// deleted from it: it may be a whole game already, or half of one, and either way it is
/// not this run's to overwrite.
fn dest_already_there(dest: &Path) -> String {
    format!(
        "{} already exists — nothing was extracted or overwritten; delete that folder to \
         extract again, or add it as a source",
        dest.display()
    )
}

/// The volume number a split set spells in its own file name (`Foo.part1.rar`), which
/// is how every real multi-volume rar is written.
///
/// The name is checked as well as the headers, because a set whose entries each sit
/// wholly inside one volume carries no split flag at all: a headers-only guard would
/// then unpack part 1, attach it as the game folder and call it a day — the
/// half-a-game-with-no-complaint this card exists to refuse.
fn volume_part(archive: &Path) -> Option<u32> {
    let stem = archive.file_stem()?.to_string_lossy().to_ascii_lowercase();
    let at = stem.rfind(".part")?;
    let digits = &stem[at + ".part".len()..];
    if stem[..at].is_empty() || digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Every guard that can be answered from the headers, answered **before** a folder
/// exists. rar has no central directory to screen the way zip has, so this is a listing
/// pass (`open_for_listing` reads headers only — #94) and it means a bad archive never
/// gets halfway unpacked. The answer is how many entries there are, which is what the
/// progress line counts against.
fn rar_preflight(rar: &Path, dest: &Path) -> Result<usize, String> {
    if let Err(e) = fs::File::open(rar) {
        return Err(format!("cannot open {}: {e}", rar.display()));
    }
    let opened = unrar::Archive::new(rar)
        .open_for_listing()
        .map_err(|e| format!("unreadable rar: {}", crate::archive::rar_says(&e)))?;
    let mut n = 0usize;
    for header in opened {
        let h = header.map_err(|e| {
            format!(
                "the listing stops here: {}",
                crate::archive::rar_listing_says(&e)
            )
        })?;
        let name = crate::archive::rar_name(&h.filename);
        if safe_join(dest, &name).is_none() {
            return Err(format!(
                "archive entry \"{name}\" tries to escape the game folder — nothing extracted"
            ));
        }
        if h.is_split() {
            return Err(continues_in_another_volume(&name));
        }
        if h.is_encrypted() {
            return Err(format!(
                "archive entry \"{name}\" is password-protected and this build holds no rar \
                 password — nothing extracted"
            ));
        }
        if !h.is_directory() {
            if let Some(e) = cap_problem(&name, h.unpacked_size) {
                return Err(e);
            }
        }
        n += 1;
    }
    Ok(n)
}

/// Pull `rar` into `dest` one whole entry at a time. `tick(i, total, name, size)` runs
/// **before** each entry is read and carries the size the archive declared for it, so a
/// big entry is named before its bytes are asked for; returning true from `cancel`
/// stops the run and removes the folder this call created.
pub(crate) fn extract_rar(
    rar: &Path,
    dest: &Path,
    cancel: &dyn Fn() -> bool,
    tick: &mut dyn FnMut(usize, usize, &str, u64),
) -> Result<Extracted, String> {
    if dest.exists() {
        return Err(dest_already_there(dest));
    }
    if let Some(part) = volume_part(rar) {
        return Err(one_volume(rar, part));
    }
    let total = rar_preflight(rar, dest)?;
    if total == 0 {
        // A fake, truncated or genuinely empty rar answers a listing of nothing and no
        // error — #94 measured that shape. An empty list and an unreadable archive are
        // different facts, and neither one earns a folder full of nothing.
        return Err(format!(
            "{} lists no entries — nothing was extracted; the rar is empty or truncated",
            rar.display()
        ));
    }

    let created = !dest.exists();
    fs::create_dir_all(dest).map_err(|e| format!("cannot create {}: {e}", dest.display()))?;

    let mut got = Extracted {
        entries: 0,
        bytes: 0,
    };
    let run = (|| -> Result<(), String> {
        let mut cur = Some(
            unrar::Archive::new(rar)
                .open_for_processing()
                .map_err(|e| format!("unreadable rar: {}", crate::archive::rar_says(&e)))?,
        );
        let mut i = 0usize;
        while let Some(a) = cur.take() {
            if cancel() {
                return Err("__cancelled__".into());
            }
            let Some(entry) = a
                .read_header()
                .map_err(|e| format!("rar read failed: {}", crate::archive::rar_says(&e)))?
            else {
                break;
            };
            i += 1;
            let h = entry.entry();
            let name = crate::archive::rar_name(&h.filename);
            let out = safe_join(dest, &name)
                .ok_or_else(|| format!("archive entry \"{name}\" escapes the folder"))?;
            let size = h.unpacked_size;
            let is_dir = h.is_directory();
            if is_dir {
                fs::create_dir_all(&out).map_err(|e| format!("{name}: {e}"))?;
                tick(i, total, &name, 0);
                got.entries += 1;
                cur = Some(
                    entry
                        .skip()
                        .map_err(|e| format!("{name}: {}", crate::archive::rar_says(&e)))?,
                );
                continue;
            }
            // The line a person sees while this runs: which entry, how far through the
            // archive, and the size that is about to be held in memory.
            tick(i, total, &name, size);
            let (bytes, next) = entry
                .read()
                .map_err(|e| format!("{name}: {}", crate::archive::rar_says(&e)))?;
            // The header's word is the only evidence available before the read, so the
            // byte count answers again afterwards in case the header lied.
            if let Some(e) = cap_problem(&name, bytes.len() as u64) {
                return Err(e);
            }
            if let Some(parent) = out.parent() {
                fs::create_dir_all(parent).map_err(|e| format!("{name}: {e}"))?;
            }
            fs::write(&out, &bytes).map_err(|e| format!("{name}: {e}"))?;
            got.entries += 1;
            got.bytes += bytes.len() as u64;
            cur = Some(next);
        }
        Ok(())
    })();
    if let Err(e) = run {
        if created {
            let _ = fs::remove_dir_all(dest); // never leave half a game behind
        }
        return Err(if e == "__cancelled__" {
            "stopped — partial extraction discarded".into()
        } else {
            e
        });
    }

    Ok(got)
}

/// Job-facing wrapper: extract (or adopt an existing folder) and attach the
/// folder as a local source so the launcher can run it.
pub fn extract_for_item(
    state: &Core,
    item_id: &str,
    job: &JobHandle,
) -> Result<ExtractReport, String> {
    let sources = {
        let inner = state.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let Some(d) = db::get_item(&opened.conn, item_id).map_err(crate::err)? else {
            return Err("item not found".into());
        };
        d.sources
    };
    let (archive, kind) =
        archive_source(&sources).ok_or("this game has no archive source to extract")?;
    let dest = dest_for(&archive);

    let mut report = ExtractReport::default();

    match kind {
        // The one container this build has no reader for at all. Named, not zeroed.
        Container::SevenZ => return Err(no_seven_z_reader(&archive)),
        Container::Zip => {
            if dest.is_dir() {
                // already unpacked (previous run or manual) — just make sure it's linked
                report.dest = dest.display().to_string();
                report.note =
                    Some("the folder already existed — linked it without re-extracting".into());
            } else {
                job.set_progress(0, 1, &archive.display().to_string());
                let got = extract_zip(&archive, &dest, &|| job.cancelled(), &mut |i, n, name| {
                    job.set_note(&format!("extracting {i}/{n}: {name}"));
                })?;
                report.dest = dest.display().to_string();
                report.entries = got.entries;
                report.bytes = got.bytes;
            }
        }
        // A rar never writes into a folder that is already there. The zip path's #17
        // habit of adopting an existing folder is left alone — that branch needs the
        // folder's contents to agree with the archive, and a rar cannot be checked
        // against a folder without unpacking every entry again to find out.
        Container::Rar => {
            job.set_progress(0, 1, &archive.display().to_string());
            let got = extract_rar(
                &archive,
                &dest,
                &|| job.cancelled(),
                &mut |i, n, name, size| {
                    let held = if size >= 1024 * 1024 {
                        format!("{} MiB", size / (1024 * 1024))
                    } else {
                        format!("{size} B")
                    };
                    job.set_note(&format!("extracting {i}/{n}: {name} ({held})"));
                },
            )?;
            report.dest = dest.display().to_string();
            report.entries = got.entries;
            report.bytes = got.bytes;
        }
    }

    // Repacks usually wrap everything in one folder; link the inner one if the
    // outer dest holds exactly that (top-level exes must be one click deeper).
    let link = game_folder(&dest);

    let url = format!("file:///{}", link.to_string_lossy().replace('\\', "/"));
    let mut inner = state.inner.lock().unwrap();
    let opened = inner.opened.as_mut().ok_or("vault vanished mid-extract")?;
    report.source_added = db::insert_source(
        &opened.conn,
        item_id,
        "local",
        &url,
        None,
        Some(&crate::now_epoch()),
    )
    .unwrap_or(false);
    let _ = db::touch_item(&opened.conn, item_id, &crate::now_epoch());
    Ok(report)
}

/// The folder a launcher should point at: `dest` itself, or its single child
/// directory when the archive wrapped everything in one top folder.
fn game_folder(dest: &Path) -> PathBuf {
    let rd = match fs::read_dir(dest) {
        Ok(rd) => rd,
        Err(_) => return dest.to_path_buf(),
    };
    let entries: Vec<_> = rd.flatten().collect();
    let dirs: Vec<_> = entries.iter().filter(|e| e.path().is_dir()).collect();
    let files = entries.len() - dirs.len();
    if files == 0 && dirs.len() == 1 {
        dirs[0].path()
    } else {
        dest.to_path_buf()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scratch this test writes, owned by a guard that removes it on the way out
    /// (#83). The name carries the pid and a sequence number, so two tests in one
    /// process cannot be handed the same folder.
    fn temp_base(tag: &str) -> crate::Scratch {
        crate::Scratch::new("goon-extract", tag)
    }

    /// Build a small zip: (entry name, bytes). Names with '/' create paths.
    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let file = fs::File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            let opts = zip::write::FileOptions::<()>::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file(name, opts).unwrap();
            io::Write::write_all(&mut zw, bytes).unwrap();
        }
        zw.finish().unwrap();
    }

    #[test]
    fn dest_is_sibling_and_single_wrap_is_unwrapped() {
        let b = temp_base("dest");
        let z = b.join("Summer Witch [v1.2].zip");
        make_zip(
            &z,
            &[
                ("Summer Witch/game/data.rpy", b"//"),
                ("Summer Witch/Summer Witch.exe", b"MZ"),
            ],
        );
        let dest = dest_for(&z);
        assert_eq!(dest, b.join("Summer Witch [v1.2]"));

        let got = extract_zip(
            &dest.parent().unwrap().join("nope.zip"),
            &dest,
            &|| false,
            &mut |_, _, _| {},
        );
        assert!(got.is_err(), "missing zip must fail cleanly");

        extract_zip(&z, &dest, &|| false, &mut |_, _, _| {}).unwrap();
        assert!(dest.join("Summer Witch/Summer Witch.exe").is_file());
        // single wrapper → link the inner folder (that's where the exe is)
        assert_eq!(game_folder(&dest), dest.join("Summer Witch"));
    }

    #[test]
    fn flat_archive_links_dest_itself() {
        let b = temp_base("flat");
        let z = b.join("flat.zip");
        make_zip(&z, &[("game.exe", b"MZ"), ("game/data.dat", b"x")]);
        let dest = b.join("flat");
        extract_zip(&z, &dest, &|| false, &mut |_, _, _| {}).unwrap();
        assert_eq!(game_folder(&dest), dest);
    }

    #[test]
    fn zip_slip_is_rejected_and_nothing_is_written() {
        let b = temp_base("slip");
        let z = b.join("evil.zip");
        make_zip(
            &z,
            &[("game/ok.txt", b"fine"), ("../escaped.txt", b"pwned")],
        );
        let dest = b.join("evil");
        let e = extract_zip(&z, &dest, &|| false, &mut |_, _, _| {}).unwrap_err();
        assert!(e.contains("escape"), "message was: {e}");
        assert!(
            !b.join("escaped.txt").exists(),
            "escaped file must never appear"
        );
        assert!(!dest.exists(), "partial folder must be discarded");
    }

    #[test]
    fn cancel_mid_extract_leaves_nothing() {
        let b = temp_base("cancel");
        let z = b.join("big.zip");
        let many: Vec<(String, Vec<u8>)> = (0..64)
            .map(|i| (format!("f{i}.bin"), vec![i as u8; 16]))
            .collect();
        make_zip(
            &z,
            &many
                .iter()
                .map(|(n, b)| (n.as_str(), b.as_slice()))
                .collect::<Vec<_>>(),
        );
        let dest = b.join("big");
        let e = extract_zip(&z, &dest, &|| true, &mut |_, _, _| {}).unwrap_err();
        assert!(e.contains("stopped"), "message was: {e}");
        assert!(!dest.exists());
    }

    #[test]
    fn archive_source_prefers_a_container_it_can_read_and_names_the_rest() {
        let src = |url: &str| db::SourceRow {
            id: 1,
            site: "local".into(),
            url: url.into(),
            source_id: None,
            fetched_at: None,
            dead: false,
        };
        let list = [
            src("file:///D:/games/Foo/game.exe"),
            src("file:///D:/games/Foo.zip"),
        ];
        assert_eq!(
            archive_source(&list),
            Some((PathBuf::from("D:/games/Foo.zip"), Container::Zip))
        );
        assert!(archive_source(&[src("file:///D:/games/Foo/game.exe")]).is_none());
        // A rar is an archive source now (#137), and the plan it gets is the same shape
        // the zip path uses: the folder beside the archive.
        assert_eq!(
            archive_source(&[src("file:///D:/games/box.rar")]),
            Some((PathBuf::from("D:/games/box.rar"), Container::Rar))
        );
        assert_eq!(
            plan(&[src("file:///D:/games/box.rar")]).map(|p| p.dest.replace('\\', "/")),
            Some("D:/games/box".to_string()),
            "D:\\games\\box.rar would plan D:\\games\\box"
        );
        // A 7z is still a container even though nothing here can read it, so the
        // refusal has something to name; but it gets no plan, because a button that can
        // only ever fail is worse than no button.
        assert_eq!(
            archive_source(&[
                src("file:///D:/games/box.7z"),
                src("file:///D:/games/box.zip")
            ])
            .map(|(_, k)| k),
            Some(Container::Zip),
            "a container this build can read wins over one it cannot"
        );
        // The same holds with the rar as the readable one, and with the 7z listed first.
        // Order is not evidence: a `.7z` at the head of the list must not hide the rar this
        // build can unpack, or the button would disappear from a game that can be extracted.
        assert_eq!(
            archive_source(&[
                src("file:///D:/games/box.7z"),
                src("file:///D:/games/box.rar")
            ]),
            Some((PathBuf::from("D:/games/box.rar"), Container::Rar)),
            "a 7z listed first hid the rar this build can read"
        );
        assert_eq!(
            plan(&[
                src("file:///D:/games/box.7z"),
                src("file:///D:/games/box.rar")
            ])
            .map(|p| p.dest.replace('\\', "/")),
            Some("D:/games/box".to_string()),
            "the Extract button went away even though the readable volume was there"
        );
        assert_eq!(
            archive_source(&[src("file:///D:/games/box.7z")]).map(|(_, k)| k),
            Some(Container::SevenZ),
            "a lone 7z is named, not treated as absent"
        );
        assert!(
            plan(&[src("file:///D:/games/box.7z")]).is_none(),
            "a 7z gets no Extract button — its contents panel already says why"
        );
    }

    #[test]
    fn the_zip_path_refuses_the_same_windows_spellings() {
        // The two guards `safe_join` grew for #137 are not rar-only, and the zip path is
        // where the `:` guard actually bites: the zip crate hands entry names over
        // untouched, where the rar reader rewrites `:` to `_` on its own (measured in
        // `a_colon_in_a_rar_entry_name_never_reaches_the_disk_as_a_colon`). A zip carrying
        // an alternate-data-stream name therefore gets the same whole-run refusal.
        for (tag, name) in [
            ("ads", "evil:stream.txt"),
            ("space", ".. /evil.txt"),
            ("dot", "x.txt."),
        ] {
            let b = temp_base(&format!("zip-spell-{tag}"));
            let z = b.join("evil.zip");
            make_zip(&z, &[("game/ok.txt", b"fine"), (name, b"pwned")]);
            let dest = b.join("evil");
            let e = extract_zip(&z, &dest, &|| false, &mut |_, _, _| {}).unwrap_err();
            assert!(e.contains("escape"), "{name} was accepted: {e}");
            assert!(!dest.exists(), "{name} left a folder behind");
        }
    }

    // ---------- rar (#137) ----------
    //
    // Two fixture sources, and the split between them is the one #94 documents.
    // `crate::archive::tests::rar4` / `rar4_declared` make **old-generation** archives,
    // the only kind this repository can synthesise at all (RAR5 headers are BLAKE2sp
    // checked and the vendored library is reader-only). `crate::archive::tests::rar_fixture`
    // points at the real RAR5 files under `tests/data/rar`, so the RAR5 half of
    // extraction is proven on real files — one small entry each. A multi-gigabyte RAR5
    // repack does not exist here, and `docs/TESTING.md` item 99 says so.
    //
    // Every fixture lives in a folder this test made under `%TEMP%\goon-*`; a real
    // fixture is **copied** into that folder before it is read, so no test can ever
    // write next to the checked-in archive it is looking at.

    /// sha-256 of a file's whole bytes, as hex: the proof that extraction left the
    /// archive it read exactly as it found it.
    fn sha256(path: &Path) -> String {
        use sha2::Digest;
        let mut h = sha2::Sha256::new();
        h.update(fs::read(path).unwrap());
        format!("{:x}", h.finalize())
    }

    /// A scratch copy of a real fixture, returned as the copy's path.
    fn fixture_copy(name: &str, into: &Path) -> PathBuf {
        let to = into.join(name);
        fs::copy(crate::archive::tests::rar_fixture(name), &to)
            .unwrap_or_else(|e| panic!("cannot copy fixture {name} into scratch: {e}"));
        to
    }

    /// A repack's usual shape: one wrapper folder, the exe at its top, a data tree
    /// under it, and a file loose beside the wrapper. Written by the one builder
    /// `archive.rs` owns; `0x8000` is that builder's spelling of a directory entry.
    fn game_rar(path: &Path) {
        fs::write(
            path,
            crate::archive::tests::rar4_declared(&[
                ("Summer Witch", 0x8000, 0, &[]),
                ("Summer Witch\\Summer Witch.exe", 0, 2, b"MZ"),
                ("Summer Witch\\data\\script.bin", 0, 4, b"body"),
                ("README.txt", 0, 6, b"notes!"),
            ]),
        )
        .unwrap();
    }

    /// The same archive with nothing loose beside the wrapper: everything the archive
    /// names sits inside one top folder, which is the shape a repack usually ships and
    /// the only shape `game_folder` unwraps. The launcher test needs it, because
    /// `launcher::pick_exe` looks at a folder's **top level** only.
    fn wrapped_rar(path: &Path) {
        fs::write(
            path,
            crate::archive::tests::rar4_declared(&[
                ("Summer Witch", 0x8000, 0, &[]),
                ("Summer Witch\\Summer Witch.exe", 0, 2, b"MZ"),
                ("Summer Witch\\data\\script.bin", 0, 4, b"body"),
            ]),
        )
        .unwrap();
    }

    /// The same builder's bytes with one entry re-spelled as an old-generation Unix
    /// link — what the vendored reader's own comment calls a "RAR 4.x Unix symlink". Its
    /// rule is `HostOS == HOST_UNIX` and `FileAttr & 0xF000 == 0xA000`
    /// (`arcread.cpp:307`), so this is two fields and a re-stamped block CRC on the bytes
    /// the builder already wrote — a patch on the one builder, not a second builder
    /// growing next to it.
    fn rar4_as_unix_link(rar: &[u8], name: &str) -> Vec<u8> {
        let mut raw = rar.to_vec();
        let nb = name.as_bytes();
        let at = raw
            .windows(nb.len())
            .position(|w| w == nb)
            .unwrap_or_else(|| panic!("{name} is not in the builder's output"));
        let h = at - 32; // the name is the tail of a 32-byte fixed header
        assert_eq!(raw[h + 2], 0x74, "that block is a file header");
        raw[h + 15] = 3; // HOST_UNIX, from `headers.hpp`
        raw[h + 28..h + 32].copy_from_slice(&0x0000_A020u32.to_le_bytes());
        let c = crate::archive::tests::crc32(&raw[h + 2..h + 32 + nb.len()]) & 0xffff;
        raw[h..h + 2].copy_from_slice(&(c as u16).to_le_bytes());
        raw
    }

    /// Every extracted path must be a file or a folder — never a link. On Windows that
    /// is the reparse-point attribute; off it, the symlink file type.
    fn assert_no_links(dir: &Path) {
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                let md = fs::symlink_metadata(&p).unwrap();
                assert!(!md.file_type().is_symlink(), "{} is a symlink", p.display());
                #[cfg(windows)]
                {
                    use std::os::windows::fs::MetadataExt;
                    assert_eq!(
                        md.file_attributes() & 0x400, // FILE_ATTRIBUTE_REPARSE_POINT
                        0,
                        "{} is a reparse point (junction or link)",
                        p.display()
                    );
                }
                if md.is_dir() {
                    stack.push(p);
                }
            }
        }
    }

    #[test]
    fn a_rar_extracts_beside_itself_and_leaves_the_archive_alone() {
        let b = temp_base("rar-ok");
        let r = b.join("Summer Witch [v1.2].rar");
        game_rar(&r);
        let before_hash = sha256(&r);
        let before_census = crate::archive::tests::census(&b);
        let dest = dest_for(&r);
        assert_eq!(dest, b.join("Summer Witch [v1.2]"));

        let mut ticks: Vec<String> = Vec::new();
        let got = extract_rar(&r, &dest, &|| false, &mut |i, n, name, size| {
            ticks.push(format!("{i}/{n} {name} {size}"));
        })
        .unwrap();

        // The files the archive names, at the paths the archive names.
        assert!(dest.join("Summer Witch/Summer Witch.exe").is_file());
        assert_eq!(
            fs::read(dest.join("Summer Witch/data/script.bin")).unwrap(),
            b"body"
        );
        assert_eq!(fs::read(dest.join("README.txt")).unwrap(), b"notes!");
        assert_eq!(
            got.entries, 4,
            "one entry per header, folder entry included"
        );
        assert_eq!(got.bytes, 2 + 4 + 6);
        // The progress line runs *before* the read and carries the declared size, so a
        // person watching the strip knows what is about to be held in memory.
        assert_eq!(ticks.len(), 4, "one tick per entry: {ticks:?}");
        assert_eq!(ticks[1], "2/4 Summer Witch/Summer Witch.exe 2");
        assert_eq!(ticks[3], "4/4 README.txt 6");
        // Two things at the top level — the wrapper folder and a loose README — so there
        // is nothing to unwrap and `dest` is the game folder. Measured, and the same
        // answer the zip path gives for the same shape: the unwrap only fires when the
        // archive wrapped everything in one folder and left nothing beside it.
        assert_eq!(game_folder(&dest), dest);
        assert_no_links(&dest);

        // The archive stays: same bytes in the same place.
        assert_eq!(sha256(&r), before_hash, "the .rar was touched");
        assert!(r.is_file());
        // And everything new is inside dest — nothing was written beside it.
        let after = crate::archive::tests::census(&b);
        let added: Vec<&String> = after
            .iter()
            .filter(|s| !before_census.contains(s))
            .collect();
        assert!(!added.is_empty(), "nothing was extracted at all: {after:?}");
        for row in &added {
            assert!(
                row.starts_with("Summer Witch [v1.2]\\")
                    && !row.starts_with("Summer Witch [v1.2]."),
                "wrote outside the destination: {row}"
            );
        }
    }

    #[test]
    fn the_extracted_folder_holds_exactly_the_archives_own_entry_list() {
        let b = temp_base("rar-list");
        let r = b.join("box.rar");
        game_rar(&r);
        let dest = dest_for(&r);
        extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap();
        // The container's own index, and the folder on disk: the same names, no more and
        // no less. A file the archive never named would be an invention; a missing one
        // would be a half-game that reads as complete.
        let listed: std::collections::BTreeSet<String> = crate::archive::contents(&r)
            .entries
            .iter()
            .filter(|e| e.media != "dir")
            .map(|e| e.name.replace('/', "\\"))
            .collect();
        let on_disk: std::collections::BTreeSet<String> = crate::archive::tests::census(&dest)
            .into_iter()
            .map(|row| row.split('\t').next().unwrap().to_string())
            .collect();
        assert_eq!(listed, on_disk);
        assert_eq!(listed.len(), 3, "the fixture's three file entries");
    }

    #[test]
    fn a_rar_zip_slip_aborts_the_extract_and_leaves_no_folder() {
        let b = temp_base("rar-slip");
        let inner = b.join("games");
        fs::create_dir_all(&inner).unwrap();
        let r = inner.join("evil.rar");
        fs::write(
            &r,
            crate::archive::tests::rar4(&[
                ("game\\ok.txt", b"fine"),
                ("..\\escaped.txt", b"pwned"),
            ]),
        )
        .unwrap();
        let before = crate::archive::tests::census(&inner);
        let dest = dest_for(&r);

        let mut announced: Vec<String> = Vec::new();
        let e = extract_rar(&r, &dest, &|| false, &mut |_, _, name, _| {
            announced.push(name.to_string());
        })
        .unwrap_err();
        assert!(e.contains("escape"), "message was: {e}");
        assert!(
            announced.is_empty(),
            "a refused rar is answered from its headers, so nothing should have been \
             announced to the progress line: {announced:?}"
        );
        assert!(
            e.contains("escaped.txt"),
            "the refusal has to name the entry it refused: {e}"
        );
        assert!(
            !inner.join("escaped.txt").exists(),
            "the escaped file must never appear"
        );
        assert!(!dest.exists(), "a partial folder must not survive");
        assert_eq!(
            crate::archive::tests::census(&inner),
            before,
            "a refused extract wrote something"
        );
    }

    #[test]
    fn a_name_windows_would_resolve_differently_is_refused_too() {
        // Two spellings that are not `..` in the archive's bytes and are not legal
        // Windows names either, so they are the second door this card has to shut:
        // `".. \evil.txt"` with a trailing space, which Windows strips off before it
        // resolves the path (so it *is* traversal by the time a file is created), and
        // `"x.txt."`, whose final dot Windows strips as well — the file would land under
        // a name the archive never spelled, which is how a second entry could silently
        // overwrite the first.
        for (tag, name) in [("space", ".. \\evil.txt"), ("dot", "x.txt.")] {
            let b = temp_base(&format!("rar-spell-{tag}"));
            let inner = b.join("games");
            fs::create_dir_all(&inner).unwrap();
            let r = inner.join("evil.rar");
            fs::write(
                &r,
                crate::archive::tests::rar4(&[("game\\ok.txt", b"fine"), (name, b"pwned")]),
            )
            .unwrap();
            let dest = dest_for(&r);
            let mut announced: Vec<String> = Vec::new();
            let e = extract_rar(&r, &dest, &|| false, &mut |_, _, name, _| {
                announced.push(name.to_string());
            })
            .unwrap_err();
            assert!(e.contains("escape"), "{name} was accepted: {e}");
            assert!(
                announced.is_empty(),
                "{name}: a refused rar is answered from its headers, so nothing should have \
                 been announced to the progress line: {announced:?}"
            );
            assert!(!dest.exists(), "{name} left a folder behind");
            assert!(
                !inner.join("evil.txt").exists(),
                "{name} wrote outside the folder"
            );
        }
    }

    #[test]
    fn a_colon_in_a_rar_entry_name_never_reaches_the_disk_as_a_colon() {
        // Measured, not assumed: the rar reader rewrites `:` to `_` in an entry name
        // before this module is ever shown the name, so `evil:x.txt` arrives as
        // `evil_x.txt` and `C:\abs.txt` arrives as `C_/abs.txt`. Neither can open an NTFS
        // alternate data stream, and neither can name a drive: both land **inside** the
        // game folder, as ordinary files and folders. The zip crate hands the raw name
        // over untouched, so that path refuses these spellings instead — see
        // `the_zip_path_refuses_the_same_windows_spellings`.
        for (name, landed) in [("evil:x.txt", "evil_x.txt"), ("C:\\abs.txt", "C_/abs.txt")] {
            let b = temp_base(&format!(
                "rar-colon-{}",
                if name.starts_with('C') {
                    "drive"
                } else {
                    "ads"
                }
            ));
            let inner = b.join("games");
            fs::create_dir_all(&inner).unwrap();
            let r = inner.join("odd.rar");
            fs::write(
                &r,
                crate::archive::tests::rar4(&[("game\\ok.txt", b"fine"), (name, b"pwned")]),
            )
            .unwrap();
            let dest = dest_for(&r);
            let got = extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {})
                .unwrap_or_else(|e| panic!("{name} was refused: {e}"));
            assert_eq!(got.entries, 2, "{name} did not extract both entries");
            assert!(
                dest.join(landed).is_file(),
                "{name} did not land as {landed} inside the game folder"
            );
            // Nothing outside dest, and the archive's own colon spelling is nowhere.
            for row in crate::archive::tests::census(&inner) {
                let p = row.split('\t').next().unwrap();
                assert!(
                    p.starts_with("odd\\") || p.starts_with("odd.rar"),
                    "{name} wrote outside the destination: {p}"
                );
            }
            assert!(!inner.join("evil.txt").exists(), "{name} became evil.txt");
            assert!(!inner.join("abs.txt").exists(), "{name} became abs.txt");
        }
    }

    #[test]
    fn an_over_cap_rar_entry_refuses_by_name_and_size_before_anything_is_read() {
        let b = temp_base("rar-cap");
        let r = b.join("big.rar");
        // A size well over the ceiling, declared in the header with no data behind it:
        // the refusal has to come from the header's own number, so no unpacking is needed
        // to find out (#49's rule that a declared size is the evidence). Measured: the
        // library reports exactly this number for the entry.
        fs::write(
            &r,
            crate::archive::tests::rar4_declared(&[
                ("small.txt", 0, 3, b"abc"),
                ("video.big.wmv", 0, 2_000_000_000, &[]),
            ]),
        )
        .unwrap();
        let before = crate::archive::tests::census(&b);
        let dest = dest_for(&r);

        let e = extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(e.contains("\"video.big.wmv\""), "the entry is named: {e}");
        assert!(
            e.contains("2000000000"),
            "the size it refused is the header's own number: {e}"
        );
        assert!(
            e.contains(&MAX_RAR_EXTRACT_ENTRY_BYTES.to_string()),
            "the ceiling it refused against is named too: {e}"
        );
        assert!(!dest.exists(), "refused before a folder was made");
        assert_eq!(
            crate::archive::tests::census(&b),
            before,
            "it wrote something"
        );

        // And the ceiling is a wall, not a worry that fires early: exactly at it, the cap
        // says nothing at all.
        assert!(
            cap_problem("x.bin", MAX_RAR_EXTRACT_ENTRY_BYTES).is_none(),
            "an entry at the ceiling is served, not refused"
        );
        let over = cap_problem("x.bin", MAX_RAR_EXTRACT_ENTRY_BYTES + 1).unwrap();
        assert!(
            over.contains((MAX_RAR_EXTRACT_ENTRY_BYTES + 1).to_string().as_str()),
            "the refusal names the size: {over}"
        );
    }

    #[test]
    fn an_entry_whose_size_the_header_never_recorded_is_refused_too() {
        // `0xffffffff` in the old header's unpacked-size field does **not** mean 4 GiB: it
        // means "unknown", and the reader expands it to its own not-defined marker —
        // `INT64NDF`, `INT32TO64(0x7fffffff,0x7fffffff)` = 9223372034707292159
        // (`rartypes.hpp:30`, `arcread.cpp:330`). Measured: that is the number the listing
        // prints. It matters here because an unknown size is the worst case for a whole
        // entry read — the reader unpacks until it runs out of compressed data, so nothing
        // bounds what lands in memory. The refusal names the number the reader reports,
        // which is the only size this build is ever given.
        let b = temp_base("rar-unknown-size");
        let r = b.join("no-size.rar");
        fs::write(
            &r,
            crate::archive::tests::rar4_declared(&[("mystery.bin", 0, 4_294_967_295, &[])]),
        )
        .unwrap();
        let listed = crate::archive::contents(&r);
        assert_eq!(
            listed.entries[0].bytes, 9_223_372_034_707_292_159,
            "the listing's own number for an unrecorded size"
        );
        let before = crate::archive::tests::census(&b);
        let dest = dest_for(&r);

        let e = extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(
            e.contains("\"mystery.bin\"") && e.contains("9223372034707292159"),
            "the refusal names the entry and the size the reader reports: {e}"
        );
        assert!(!dest.exists(), "refused before a folder was made");
        assert_eq!(
            crate::archive::tests::census(&b),
            before,
            "it wrote something"
        );
    }

    #[test]
    fn extracting_a_rar_twice_is_refused_and_stacks_no_second_copy() {
        let b = temp_base("rar-twice");
        let r = b.join("box.rar");
        game_rar(&r);
        let dest = dest_for(&r);
        extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap();
        let census = crate::archive::tests::census(&dest);
        let hash = sha256(&r);

        let e = extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(e.contains("already exists"), "message was: {e}");
        assert!(
            e.contains(&dest.display().to_string()),
            "the folder it refused to write into is named: {e}"
        );
        assert_eq!(
            crate::archive::tests::census(&dest),
            census,
            "a second run stacked a second copy"
        );
        assert_eq!(sha256(&r), hash, "the archive was not touched either way");
    }

    #[test]
    fn cancel_mid_rar_extract_discards_the_folder() {
        let b = temp_base("rar-cancel");
        let names: Vec<String> = (0..32).map(|i| format!("f{i}.bin")).collect();
        let bodies: Vec<Vec<u8>> = (0..32).map(|_| vec![7u8; 24]).collect();
        let made: Vec<(&str, &[u8])> = names
            .iter()
            .zip(bodies.iter())
            .map(|(n, body)| (n.as_str(), body.as_slice()))
            .collect();
        let r = b.join("many.rar");
        fs::write(&r, crate::archive::tests::rar4(&made)).unwrap();
        let dest = dest_for(&r);

        let e = extract_rar(&r, &dest, &|| true, &mut |_, _, _, _| {}).unwrap_err();
        assert!(e.contains("stopped"), "message was: {e}");
        assert!(!dest.exists(), "a cancelled run left a folder behind");
    }

    #[test]
    fn a_split_rar_is_refused_by_name_and_writes_nothing_next_to_itself() {
        let b = temp_base("rar-split");

        // (a) the name shape, on a perfectly readable single volume. A set whose every
        // entry sits wholly inside volume 1 carries no split flag anywhere, so the name
        // is the only evidence that a second volume exists — and unpacking part 1 alone
        // and calling it a game is the silent half-archive this card refuses.
        let p1 = b.join("Game.part1.rar");
        fs::write(&p1, crate::archive::tests::rar4(&[("game\\a.bin", b"one")])).unwrap();
        let e = extract_rar(&p1, &dest_for(&p1), &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(e.contains("volume 1"), "message was: {e}");
        assert!(
            e.contains("Game.part1.rar"),
            "the archive it refused is named: {e}"
        );
        assert!(!b.join("Game.part1").exists(), "a folder was made anyway");

        // (b) an entry whose own header says it runs on into another volume
        // (`SPLIT_AFTER` in the old header's flags word), under a name that says nothing.
        let sp = b.join("spans.rar");
        fs::write(
            &sp,
            crate::archive::tests::rar4_declared(&[("big.bin", 0x0002, 4_096, b"part-one-tail")]),
        )
        .unwrap();
        let e = extract_rar(&sp, &dest_for(&sp), &|| false, &mut |_, _, _, _| {}).unwrap_err();
        // The sentence has to be the one that names the **entry**. "This rar needs another
        // volume" is also true of a read that stops halfway, so the loose wording let a run
        // that actually started reading a spanning entry pass for the refusal that never
        // started. `docs/TESTING.md` item 99 measures the difference.
        assert!(
            e.contains("continues in another volume") && e.contains("\"big.bin\""),
            "message was: {e}"
        );
        assert!(!b.join("spans").exists(), "a folder was made anyway");

        // (c) a real split set whose second volume is missing, renamed so the name guard
        // cannot be the thing that answers: here the library stops mid-listing, and that
        // stop is the reply rather than a partial extraction. The fixture is copied into
        // scratch first, so nothing can ever be written beside the checked-in archive.
        let real = fixture_copy("archive.part1.rar", &b);
        let renamed = b.join("renamed-volume-one.rar");
        fs::rename(&real, &renamed).unwrap();
        let before = crate::archive::tests::census(&b);
        let e = extract_rar(
            &renamed,
            &dest_for(&renamed),
            &|| false,
            &mut |_, _, _, _| {},
        )
        .unwrap_err();
        // Nothing here is a volume number in a file name and no header carries a split flag
        // that this build reached: the **listing** is what stopped, so the reply has to be
        // the listing sentence (`archive::rar_listing_says`) rather than a generic open
        // failure that happens to contain the word "volume".
        assert!(
            e.contains("another volume of this set is not beside it"),
            "message was: {e}"
        );
        assert!(!b.join("renamed-volume-one").exists());
        assert_eq!(
            crate::archive::tests::census(&b),
            before,
            "a refused split archive wrote something"
        );
    }

    #[test]
    fn a_password_rar_is_refused_by_name_before_a_folder_exists() {
        let b = temp_base("rar-locked");
        let r = fixture_copy("crypted.rar", &b);
        let before = crate::archive::tests::census(&b);
        let e = extract_rar(&r, &dest_for(&r), &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(e.contains("password"), "message was: {e}");
        assert!(
            e.contains("\".gitignore\""),
            "the entry it could not read is named: {e}"
        );
        assert!(!b.join("crypted").exists(), "a folder was made anyway");
        assert_eq!(crate::archive::tests::census(&b), before);
    }

    #[test]
    fn an_empty_rar_and_a_fake_rar_say_so_and_invent_no_folder() {
        let b = temp_base("rar-empty");
        let e = b.join("empty.rar");
        fs::write(&e, crate::archive::tests::rar4(&[])).unwrap();
        let err = extract_rar(&e, &dest_for(&e), &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(err.contains("lists no entries"), "message was: {err}");
        assert!(!b.join("empty").exists(), "a folder's worth of nothing");

        // The garbage-header shape #94 measured: it lists nothing and reports no error,
        // which is exactly the quiet zero that must not become an empty game folder.
        let f = b.join("fake.rar");
        fs::write(&f, b"Rar!\x1a\x07\x01\x00fake header bytes").unwrap();
        let err = extract_rar(&f, &dest_for(&f), &|| false, &mut |_, _, _, _| {}).unwrap_err();
        assert!(err.contains("lists no entries"), "message was: {err}");
        assert!(!b.join("fake").exists(), "a folder's worth of nothing");
        assert!(
            e.is_file() && f.is_file(),
            "the archives it refused are still there"
        );
    }

    #[test]
    fn a_7z_answered_by_name_rather_than_by_an_empty_folder() {
        use goon_core::model::{Item, ItemKind, Status};
        let (core, _vault) = crate::scratch_core("rar-7z", true);
        let b = temp_base("rar-7z-files");
        let z = b.join("pack.7z");
        fs::write(&z, b"7z\xbc\xaf\x27\x1c fake header").unwrap();

        let now = db::now_epoch_text();
        let item = Item {
            id: crate::new_id("sevenz"),
            kind: ItemKind::Game,
            title: "a game in a 7z".into(),
            original_title: None,
            circle: None,
            status: Status::Seen,
            dnf: false,
            rating: None,
            notes: String::new(),
            version: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        {
            let inner = core.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            db::insert_item(&opened.conn, &item).unwrap();
            db::insert_source(
                &opened.conn,
                &item.id,
                "local",
                &format!("file:///{}", z.to_string_lossy().replace('\\', "/")),
                None,
                Some(&now),
            )
            .unwrap();
        }
        let detail = {
            let inner = core.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            db::get_item(&opened.conn, &item.id).unwrap().unwrap()
        };
        // No plan, so the editor never draws a button that could only fail.
        assert!(
            plan(&detail.sources).is_none(),
            "a 7z must not offer Extract"
        );

        // Asked directly, it says which reader is missing, names the archive it was
        // asked about, and leaves the folder alone.
        let before = crate::archive::tests::census(&b);
        let job = core
            .jobs
            .start("extract")
            .expect("no extract job is running");
        let e = extract_for_item(&core, &item.id, &job).unwrap_err();
        assert!(e.contains("no 7z reader"), "message was: {e}");
        assert!(
            e.contains("pack.7z"),
            "the archive it refused is named: {e}"
        );
        assert!(!b.join("pack").exists(), "an empty folder was invented");
        assert_eq!(
            crate::archive::tests::census(&b),
            before,
            "it wrote something"
        );
    }

    /// A game item whose only local source is `archive`, in a scratch vault: the shape
    /// an imported repack has after #120 — the archive attached, nothing unpacked.
    fn game_with_archive(core: &crate::Core, archive: &Path) -> String {
        use goon_core::model::{Item, ItemKind, Status};
        let now = db::now_epoch_text();
        let item = Item {
            id: crate::new_id("rar-extract"),
            kind: ItemKind::Game,
            title: "Summer Witch".into(),
            original_title: None,
            circle: None,
            status: Status::Seen,
            dnf: false,
            rating: None,
            notes: String::new(),
            version: None,
            created_at: now.clone(),
            updated_at: now.clone(),
        };
        {
            let inner = core.inner.lock().unwrap();
            let opened = inner.opened.as_ref().unwrap();
            db::insert_item(&opened.conn, &item).unwrap();
            db::insert_source(
                &opened.conn,
                &item.id,
                "local",
                &format!("file:///{}", archive.to_string_lossy().replace('\\', "/")),
                None,
                Some(&now),
            )
            .unwrap();
        }
        item.id
    }

    fn sources_of(core: &crate::Core, id: &str) -> Vec<db::SourceRow> {
        let inner = core.inner.lock().unwrap();
        let opened = inner.opened.as_ref().unwrap();
        db::get_item(&opened.conn, id).unwrap().unwrap().sources
    }

    /// Path equality, not string equality: the folder reaches the launcher by way of a
    /// `file:///` url, and a url spells separators `/` while `PathBuf::join` spells them
    /// `\`. Both name the same folder, and `Path`'s own equality compares components, so
    /// this asks the question that matters (same folder?) without caring how it was
    /// written down.
    fn same(a: &Path, b: &Path) -> bool {
        a == b
    }

    #[test]
    fn the_command_path_links_the_extracted_folder_so_the_launcher_answers() {
        let (core, _vault) = crate::scratch_core("rar-link", true);
        let b = temp_base("rar-link-files");
        let r = b.join("Summer Witch [v1.2].rar");
        wrapped_rar(&r);
        let id = game_with_archive(&core, &r);
        let before = sha256(&r);
        let archive_url = format!("file:///{}", r.to_string_lossy().replace('\\', "/"));

        let job = core
            .jobs
            .start("extract")
            .expect("no extract job is running");
        let report = extract_for_item(&core, &id, &job).unwrap();
        let dest = dest_for(&r);
        assert!(
            same(Path::new(&report.dest), &dest),
            "report named {}: {}",
            dest.display(),
            report.dest
        );
        assert_eq!(report.entries, 3);
        assert_eq!(report.bytes, 6);
        assert!(
            report.source_added,
            "the unpacked folder did not go onto the item"
        );
        assert!(
            report.note.is_none(),
            "a fresh extract has nothing to warn about"
        );

        let rows = sources_of(&core, &id);
        // The archive wrapped everything in one folder, so what gets linked is the folder
        // *inside* dest — that is the folder with the exe at its top level.
        let inner = game_folder(&dest);
        assert_eq!(inner, dest.join("Summer Witch"));
        let folder_url = format!("file:///{}", inner.to_string_lossy().replace('\\', "/"));
        let folder_rows: Vec<&db::SourceRow> =
            rows.iter().filter(|s| s.url == folder_url).collect();
        let urls: Vec<&str> = rows.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(
            folder_rows.len(),
            1,
            "exactly one row for the folder: {urls:?}"
        );
        assert_eq!(
            folder_rows[0].site, "local",
            "the shape an imported folder gets"
        );
        assert!(folder_rows[0].url.starts_with("file:///"));
        assert!(
            rows.iter().any(|s| s.url == archive_url),
            "the .rar has to stay attached: {folder_url}"
        );
        assert_eq!(rows.len(), 2, "the archive and the folder, nothing else");
        assert_eq!(sha256(&r), before, "the .rar was touched");

        // ▶ Launch reads `local_source_path`, so that is what has to answer the folder
        // now — not the archive — and `launcher::resolve` on that folder has to name the
        // exe at its top level and set the cwd to the folder the game runs from.
        let local = crate::local_source_path(&rows).expect("a launchable local source");
        assert!(
            same(&local, &inner),
            "the launcher was handed {} instead of {}",
            local.display(),
            inner.display()
        );
        let plan = crate::launcher::resolve(Some(&local), None);
        assert!(
            plan.ok,
            "the launcher does not answer for the extracted folder: {:?}",
            plan.note
        );
        let exe = plan
            .exe
            .expect("an exe for a folder the launcher says is ok");
        assert!(
            same(Path::new(&exe), &inner.join("Summer Witch.exe")),
            "the launcher picked {exe}"
        );
        assert_eq!(
            plan.cwd.as_deref().map(Path::new),
            Some(local.as_path()),
            "the game's cwd has to be the folder it ran from"
        );
    }

    #[test]
    fn a_second_extract_of_the_same_rar_is_refused_and_stacks_nothing() {
        let (core, _vault) = crate::scratch_core("rar-twice-cmd", true);
        let b = temp_base("rar-twice-cmd-files");
        let r = b.join("box.rar");
        game_rar(&r);
        let id = game_with_archive(&core, &r);

        let job = core
            .jobs
            .start("extract")
            .expect("no extract job is running");
        extract_for_item(&core, &id, &job).unwrap();
        let rows = sources_of(&core, &id);
        let census = crate::archive::tests::census(&dest_for(&r));
        let hash = sha256(&r);

        // The same job handle: through the command, a second run could not even start,
        // because `Jobs::start` answers None while an `extract` job is running.
        let e = extract_for_item(&core, &id, &job).unwrap_err();
        assert!(e.contains("already exists"), "message was: {e}");
        assert_eq!(
            sources_of(&core, &id).len(),
            rows.len(),
            "a second row was added to the item"
        );
        assert_eq!(
            crate::archive::tests::census(&dest_for(&r)),
            census,
            "a second extract stacked a second copy"
        );
        assert_eq!(sha256(&r), hash, "the .rar was touched");

        // And the job ledger's own rule, from the other side: the kind is free again once
        // the run finishes, so the refusal above is about the folder, not about a stuck job.
        job.finish("done");
        assert!(
            core.jobs.start("extract").is_some(),
            "the extract kind never freed up"
        );
    }

    #[test]
    fn a_real_rar5_archive_extracts_and_its_bytes_land() {
        // The one thing a hand-rolled fixture cannot do: prove the reader's real unpacker
        // (this entry is compressed, not stored) and a RAR5 header chain, on a file the
        // repo actually carries. The fixture is copied into scratch, so the checked-in
        // archive can never be written to.
        let b = temp_base("rar5");
        let r = fixture_copy("comment.rar", &b);
        let before = sha256(&r);
        let dest = dest_for(&r);
        let got = extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap();
        assert_eq!(got.entries, 1, "the one entry that real archive holds");
        assert_eq!(
            fs::read(dest.join(".gitignore")).unwrap(),
            b"target\nCargo.lock\n"
        );
        assert_eq!(sha256(&r), before, "the real archive was touched");
        assert_no_links(&dest);
    }

    #[test]
    fn a_real_rar5_unicode_entry_lands_under_its_own_name() {
        let b = temp_base("rar5-uni");
        let r = fixture_copy("unicode-entry.rar", &b);
        let listed = crate::archive::contents(&r);
        let name = listed.entries[0].name.clone();
        assert!(
            name.contains('\u{2764}'),
            "the listing lost the heart: {name}"
        );
        let dest = dest_for(&r);
        extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {}).unwrap();
        let on_disk = dest.join(name.replace('/', "\\"));
        assert!(on_disk.is_file(), "{name} did not land on disk");
        assert_eq!(fs::read(&on_disk).unwrap(), b"foobar\n");
    }

    #[test]
    fn a_link_entry_in_a_rar_cannot_become_a_link() {
        // What this build cannot see, said out loud rather than guarded: the library's
        // `FileHeader` exposes flags for split, encrypted, solid and directory only — no
        // redirect type — so nothing here can ask "is this entry a link" while screening
        // names. What is true instead is structural: this module never calls the library's
        // extractor, it writes plain files through its own write calls, so no link,
        // junction or reparse point can appear on this path.
        //
        // Measured on the shape the vendored reader itself calls a Unix link
        // (`HostOS == HOST_UNIX` and `FileAttr & 0xF000 == 0xA000`, `arcread.cpp:307`): the
        // entry lists as an ordinary entry, the reader recognises the link and hands back
        // **no bytes** for it, and this module therefore writes a regular file of length 0
        // named `shortcut`. The link's target text never reaches the disk at all, and no
        // reparse point is created — so the worst outcome here is a useless empty file
        // inside the game folder, not a pointer to somewhere else.
        let b = temp_base("rar-link-entry");
        let target = b.join("..\\somewhere-else\\notepad.exe");
        let r = b.join("lnk.rar");
        fs::write(
            &r,
            rar4_as_unix_link(
                &crate::archive::tests::rar4(&[("shortcut", target.to_string_lossy().as_bytes())]),
                "shortcut",
            ),
        )
        .unwrap();
        let dest = dest_for(&r);
        let got = extract_rar(&r, &dest, &|| false, &mut |_, _, _, _| {})
            .unwrap_or_else(|e| panic!("the link entry was refused: {e}"));
        assert_eq!(got.entries, 1);
        assert_eq!(
            got.bytes, 0,
            "the reader hands back no bytes for a link entry"
        );

        let p = dest.join("shortcut");
        let md = fs::symlink_metadata(&p).expect("the entry wrote nothing at all");
        assert!(md.is_file(), "{} is not a regular file", p.display());
        assert_eq!(md.len(), 0, "the link's target text landed on disk");
        assert_no_links(&dest);
        // The folder is a dead end, not a route: the link's target was a path outside
        // `b`, and no such path was created by this run.
        assert!(fs::read_dir(b.join("..\\somewhere-else")).is_err());
    }
}
