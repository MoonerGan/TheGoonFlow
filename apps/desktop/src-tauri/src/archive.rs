//! #94: an archive in the library shows the pictures and videos inside it, and
//! nothing is written to disk to do it.
//!
//! Until now the only thing the app could do with an archive was
//! [`crate::extract`]: unpack the whole thing into a folder beside it. That
//! answers the launcher's problem (a game needs a cwd) and none of the library's:
//! a `.zip` art pack holds a hundred pictures, and the only way to see one was to
//! write all hundred out next to the archive. This is the other half — read the
//! container's index, show what is inside, and hand one entry's bytes to the
//! viewer **in memory**, on request.
//!
//! Two rules from the card, and where each is enforced:
//!
//! * **Never overwrite a game's own files.** This module has no write path. It
//!   opens the archive read-only and never joins an entry name to a folder, so a
//!   zip-slip entry (`../../evil.png`) has nothing to escape *into*: the name is
//!   listed and flagged, its bytes are readable, and no file appears anywhere.
//!   `listing_and_reading_write_no_file_anywhere` pins that.
//! * **A corrupt entry is reported by name, not skipped silently.** Listing reads
//!   only the central directory, so one bad entry cannot hide the other ninety.
//!   Every entry that cannot be read carries a sentence naming it, and a
//!   whole-archive problem is a note, never an empty list that reads like an empty
//!   archive.
//!
//! The distinction the module hangs on is **listed** versus **readable**: listing
//! never decompresses, so an unreadable `.zip` still answers with what it is.

use goon_core::db;
use serde::Serialize;
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

/// A container the app can be pointed at. The variants say what **this build**
/// can read, not what the format world contains: `Rar` and `SevenZ` exist so an
/// item can say which box it is holding rather than showing an empty list.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Container {
    Zip,
    Rar,
    SevenZ,
}

impl Container {
    fn reader_here(self) -> bool {
        matches!(self, Container::Zip)
    }

    fn word(self) -> &'static str {
        match self {
            Container::Zip => "zip",
            Container::Rar => "rar",
            Container::SevenZ => "7z",
        }
    }
}

/// Extension → container. The comic-book spellings are the same containers under
/// a different name, and an art pack in this library arrives as `.cbz` often
/// enough that answering "not an archive" for one would be a lie.
pub fn container_of(path: &Path) -> Option<Container> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    Some(match ext.as_str() {
        "zip" | "cbz" => Container::Zip,
        "rar" | "cbr" => Container::Rar,
        "7z" | "cb7" => Container::SevenZ,
        _ => return None,
    })
}

/// Every local source of this item that is a container, in source order,
/// de-duplicated by path (an item can carry the same file twice: a clip and an
/// import of the same path).
pub fn archives_in(sources: &[db::SourceRow]) -> Vec<(PathBuf, Container)> {
    let mut out: Vec<(PathBuf, Container)> = Vec::new();
    for s in sources {
        let Some(rest) = s.url.strip_prefix("file:///") else {
            continue;
        };
        let p = PathBuf::from(rest);
        let Some(c) = container_of(&p) else { continue };
        if !out.iter().any(|(q, _)| q == &p) {
            out.push((p, c));
        }
    }
    out
}

/// What the app will read out of one entry into memory. The same ceiling the
/// vault holds an image body to (`media::MAX_MEDIA_BYTES`), because a picture
/// bigger than that is a picture this app's delivery path cannot show anyway
/// (#72 moved both numbers together, and this one is the third copy of it).
pub const MAX_ENTRY_BYTES: u64 = goon_core::media::MAX_MEDIA_BYTES as u64;

/// The same ceiling for a video entry. A video is not read whole — it is
/// streamed in windows (see [`read_window`]) — but an entry past this size is
/// refused by name instead of attempted, because walking a deflate stream that
/// far per seek is not streaming, it is a stall with extra steps.
pub const MAX_VIDEO_ENTRY_BYTES: u64 = 512 * 1024 * 1024;

/// The largest **deflated** video entry this app streams. A stored entry's window
/// is a positioned read, so its ceiling is the addressing wall above; a deflated
/// window has to be walked from the start of its stream, and the walk is measured
/// at roughly 3 ms per MiB (debug build, incompressible fixture — the numbers are
/// in `docs/TESTING.md`, from `a_deflated_window_costs_a_walk_and_the_walk_is_measured`).
/// At this ceiling the worst seek costs a fifth of a second; past it every seek
/// costs more than the window it fetches, so the entry is refused with a sentence
/// pointing at the Extract action, which is the thing that actually works.
pub const MAX_DEFLATED_VIDEO_ENTRY_BYTES: u64 = 64 * 1024 * 1024;

/// One entry of a container, as the index describes it. Nothing here came from a
/// decompressor: `bytes` is what the archive's own index records.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    /// path inside the archive, `/` separated, exactly as the archive spells it
    pub name: String,
    /// uncompressed size the archive's index records; 0 is printed as 0, which is
    /// what a streamed zip says before it has written the data
    pub bytes: u64,
    /// size as stored in the archive
    pub packed: u64,
    /// "picture" | "video" | "other" | "dir" — from the entry's **name**, which is
    /// all a listing has to go on; the bytes are sniffed when one is read
    pub media: &'static str,
    /// mime the name implies, or None when the name names no media type
    pub mime: Option<String>,
    /// why this entry cannot be read as it stands, naming nothing but itself.
    /// `None` means the reader expects to succeed, not that it was measured to.
    pub problem: Option<String>,
}

/// One container's contents: its entries plus the archive-level sentences.
#[derive(Debug, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Contents {
    /// the container’s file name: enough to label one row when an item carries two
    /// archives, without saying where either of them lives. There is deliberately no
    /// path field here at all: the listing is fetched every time a dialog opens, and a
    /// folder is nothing the page can use — #79’s rule about what a webview gets,
    /// inherited here. A refusal that cannot open a file still names the file it tried,
    /// because that is the answer a person needs.
    pub label: String,
    pub container: String,
    /// true when this build has a reader for the container at all
    pub readable: bool,
    pub entries: Vec<Entry>,
    pub pictures: usize,
    pub videos: usize,
    pub other: usize,
    pub problems: usize,
    /// whole-archive sentences: no reader, unreadable index, missing file
    pub notes: Vec<String>,
}

impl Contents {
    fn push(&mut self, e: Entry) {
        match e.media {
            "picture" => self.pictures += 1,
            "video" => self.videos += 1,
            "dir" => {}
            _ => self.other += 1,
        }
        if e.problem.is_some() {
            self.problems += 1;
        }
        self.entries.push(e);
    }
}

/// A name that would leave the folder the archive lives in, if anything wrote it
/// out. Nothing here writes, so this is a flag for the reader, not a refusal.
fn escapes(name: &str) -> bool {
    Path::new(name)
        .components()
        .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The mime an entry's **name** implies. Names are the only evidence a listing
/// has, and they are weaker than magic bytes: `read_entry` re-sniffs, and the
/// listing's mime is labelled as the name's claim, never the file's.
fn name_mime(name: &str) -> Option<(&'static str, &'static str)> {
    let ext = Path::new(name)
        .extension()?
        .to_string_lossy()
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "avif" => "image/avif",
        "heif" | "heic" => "image/heif",
        _ => {
            let v = goon_core::media::video_mime(&ext)?;
            return Some(("video", v));
        }
    };
    Some(("picture", mime))
}

/// One container's index. Never fails: whatever could not be learned is a note
/// that says so, because an empty list and an unreadable archive are different
/// answers and a person has to be able to tell them apart.
pub fn contents(path: &Path) -> Contents {
    let mut c = Contents {
        label: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string()),
        container: container_of(path)
            .map(|k| k.word())
            .unwrap_or("unknown")
            .to_string(),
        readable: container_of(path).map(|k| k.reader_here()).unwrap_or(false),
        ..Default::default()
    };
    let Some(kind) = container_of(path) else {
        c.notes
            .push("this file is not an archive format this app knows".into());
        return c;
    };
    if !kind.reader_here() {
        c.notes.push(format!(
            "no {} reader in this build — the contents are not listed",
            kind.word()
        ));
        return c;
    }
    let file = match fs::File::open(path) {
        Ok(f) => f,
        Err(e) => {
            c.notes.push(format!("cannot open: {e}"));
            return c;
        }
    };
    let mut za = match zip::ZipArchive::new(file) {
        Ok(z) => z,
        Err(e) => {
            c.notes.push(format!("unreadable zip: {e}"));
            return c;
        }
    };
    for i in 0..za.len() {
        let Some(name) = za.name_for_index(i).map(|s| s.to_string()) else {
            continue;
        };
        let meta = za.by_index_raw(i);
        let Ok(f) = meta else {
            // The index names it and the local header will not open: that is the
            // corrupt-entry case the card asks to be named, not skipped.
            c.push(Entry {
                name,
                bytes: 0,
                packed: 0,
                media: "other",
                mime: None,
                problem: Some("its own header will not open".to_string()),
            });
            continue;
        };
        #[allow(deprecated)]
        let idx = Index {
            size: f.size(),
            packed: f.compressed_size(),
            dir: f.is_dir(),
            encrypted: f.encrypted(),
            // The archive's own method number, when this build has no decoder for
            // it: naming the number is the honest sentence, and it is what tells a
            // person which reader would have to be added.
            unsupported: match f.compression() {
                zip::CompressionMethod::Unsupported(raw) => Some(raw),
                _ => None,
            },
            stored: matches!(f.compression(), zip::CompressionMethod::Stored),
            symlink: f.is_symlink(),
        };
        let (media, mime) = if idx.dir {
            ("dir", None)
        } else {
            match name_mime(&name) {
                Some((m, mi)) => (m, Some(mi.to_string())),
                None => ("other", None),
            }
        };
        let problem = entry_problem(&name, &idx, media, escapes(&name));
        c.push(Entry {
            name,
            bytes: idx.size,
            packed: idx.packed,
            media,
            mime,
            problem,
        });
    }
    c
}

/// The index's own facts about one entry, taken out of the file handle so the
/// sentence-builder never has to name the crate's type.
struct Index {
    size: u64,
    packed: u64,
    dir: bool,
    encrypted: bool,
    stored: bool,
    unsupported: Option<u16>,
    symlink: bool,
}

/// Why this entry cannot be read, or `None`. Every sentence names the entry, so a
/// list of ninety pictures and one broken one reads as eighty-nine pictures and a
/// named problem rather than eighty-nine pictures.
fn entry_problem(name: &str, idx: &Index, media: &str, outside: bool) -> Option<String> {
    if idx.dir {
        return None;
    }
    if idx.encrypted {
        return Some(format!("\"{name}\" is password-protected"));
    }
    if let Some(raw) = idx.unsupported {
        return Some(format!(
            "\"{name}\" is packed with method {raw}, which this build cannot decode"
        ));
    }
    if idx.symlink {
        return Some(format!("\"{name}\" is a symlink entry — never followed"));
    }
    if outside {
        return Some(format!("\"{name}\" names a path outside the archive"));
    }
    if idx.size == 0 {
        return Some(format!("\"{name}\" has no size in the archive's own index"));
    }
    match media {
        "picture" => {
            if idx.size > MAX_ENTRY_BYTES {
                return Some(format!(
                    "\"{name}\" is bigger than the {} MiB this app reads from an archive",
                    MAX_ENTRY_BYTES / (1024 * 1024)
                ));
            }
            None
        }
        "video" => stream_problem(name, idx.size, idx.stored),
        _ => None,
    }
}

/// Why a video entry will not stream, as one line the viewer can show. Both
/// ceilings are the archive index's own declared sizes, which is the same evidence
/// the listing prints: nothing is unpacked to decide it, and the reader repeats the
/// sentence when the index lied.
fn stream_problem(name: &str, size: u64, stored: bool) -> Option<String> {
    if size > MAX_VIDEO_ENTRY_BYTES {
        return Some(format!(
            "\"{name}\" is bigger than the {} MiB this app streams from an archive",
            MAX_VIDEO_ENTRY_BYTES / (1024 * 1024)
        ));
    }
    if !stored && size > MAX_DEFLATED_VIDEO_ENTRY_BYTES {
        return Some(format!(
            "\"{name}\" is deflated and bigger than {} MiB — extract the archive to play it",
            MAX_DEFLATED_VIDEO_ENTRY_BYTES / (1024 * 1024)
        ));
    }
    None
}

/// One container's contents for an item, in source order.
pub fn contents_for(core: &crate::Core, item_id: &str) -> Result<Vec<Contents>, String> {
    let sources = {
        let inner = core.inner.lock().unwrap();
        let opened = inner.opened.as_ref().ok_or("vault is locked")?;
        let Some(d) = db::get_item(&opened.conn, item_id).map_err(crate::err)? else {
            return Err("item not found".into());
        };
        d.sources
    };
    let found = archives_in(&sources);
    if found.is_empty() {
        return Err("this item has no archive source".into());
    }
    Ok(found.iter().map(|(p, _)| contents(p)).collect())
}

#[derive(Debug)]
/// One entry read whole, into memory. Nothing touched the disk: the bytes go to
/// the caller and are gone when the caller drops them. No name here: the caller
/// asked for one entry by name and the `Ok` is that entry or an answer saying
/// otherwise, so a copy of the name would be a field nobody reads.
pub struct EntryBytes {
    /// what the **bytes** are, from magic — not what the entry is called (#46: an
    /// entry named `page.jpg` holding PNG bytes is a PNG)
    pub mime: Option<&'static str>,
    pub bytes: Vec<u8>,
}

#[derive(Debug)]
/// One window of an entry, for a player that seeks. The window's place is what the
/// caller asked for (`media_serve` already knows the offset it is answering for), so
/// only its extent travels: how many bytes the entry holds once unpacked, and the
/// bytes themselves, which may be fewer than were asked for at the end of the entry.
pub struct EntryWindow {
    /// every byte the entry holds once unpacked
    pub total: u64,
    pub bytes: Vec<u8>,
}

fn named(name: &str, e: impl std::fmt::Display) -> String {
    format!("\"{name}\": {e}")
}

/// Read one entry whole, up to `cap` bytes.
pub fn read_entry(path: &Path, name: &str, cap: u64) -> Result<EntryBytes, String> {
    let mut za = open_archive(path, name)?;
    let mut f = za
        .by_name(name)
        .map_err(|e| named(name, archive_says(&e)))?;
    if f.is_dir() {
        return Err(named(name, "is a folder entry, which has no bytes"));
    }
    let size = f.size();
    if size > cap {
        return Err(named(
            name,
            format!("is {size} B, over the {cap} B this app reads from an archive"),
        ));
    }
    // `cap + 1`, so an entry whose index says 0 and whose data says otherwise is
    // caught rather than truncated into a half-picture.
    let mut bytes = Vec::with_capacity(size.min(cap) as usize);
    match f.by_ref().take(cap + 1).read_to_end(&mut bytes) {
        Ok(n) if n as u64 > cap => {
            return Err(named(
                name,
                format!("holds more than the {cap} B this app reads"),
            ))
        }
        Ok(_) => {}
        Err(e) => {
            return Err(named(
                name,
                format!("the archive could not unpack it ({e})"),
            ))
        }
    }
    // The name claimed a type; the bytes decide it.
    let mime = match goon_core::media::sniff_media(&bytes) {
        goon_core::media::Sniffed::Image(m) | goon_core::media::Sniffed::Video(m) => Some(m),
        goon_core::media::Sniffed::Unknown => None,
    };
    Ok(EntryBytes { mime, bytes })
}

/// Read one window of an entry: `len` bytes from `offset`, at most
/// [`goon_core::media::RANGE_CHUNK`]. A player seeks, so this should cost the
/// window and not the entry — which is true of a **stored** entry, whose bytes are
/// already the unpacked bytes, and not true of a deflated one, which can only be
/// walked from its start. Both paths are here, and both are measured; the numbers
/// go in `docs/TESTING.md` rather than being assumed from the format spec.
pub fn read_window(path: &Path, name: &str, offset: u64, len: u64) -> Result<EntryWindow, String> {
    let want = len.min(goon_core::media::RANGE_CHUNK);
    let mut za = open_archive(path, name)?;
    let meta = za
        .by_name(name)
        .map_err(|e| named(name, archive_says(&e)))?;
    if meta.is_dir() {
        return Err(named(name, "is a folder entry, which has no bytes"));
    }
    let total = meta.size();
    #[allow(deprecated)]
    let stored = matches!(meta.compression(), zip::CompressionMethod::Stored);
    let data_start = meta.data_start();
    drop(meta);
    if want == 0 || offset >= total {
        return Ok(EntryWindow {
            total,
            bytes: Vec::new(),
        });
    }
    let take = want.min(total - offset) as usize;
    let bytes = if stored {
        // Positioned read: no inflate, no walk.
        let mut file = za.into_inner();
        if let Err(e) = file.seek(SeekFrom::Start(data_start + offset)) {
            return Err(named(name, format!("could not position the archive ({e})")));
        }
        let mut buf = vec![0u8; take];
        read_fill(&mut buf, &mut file).map_err(|e| named(name, format!("read failed ({e})")))?;
        buf
    } else {
        // Walk the stream to the offset, then take the window. Correct for any
        // entry; the cost is the walk, which is why a deflated video past
        // `MAX_VIDEO_ENTRY_BYTES` is refused by name instead of attempted.
        let mut f = za
            .by_name(name)
            .map_err(|e| named(name, archive_says(&e)))?;
        let mut skip = vec![0u8; 64 * 1024];
        let mut left = offset;
        while left > 0 {
            let n = std::cmp::min(skip.len() as u64, left) as usize;
            match f.read(&mut skip[..n]) {
                Ok(0) => break,
                Ok(got) => left -= got as u64,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(named(name, format!("the walk to that offset failed ({e})"))),
            }
        }
        let mut buf = vec![0u8; take];
        read_fill(&mut buf, &mut f).map_err(|e| named(name, format!("read failed ({e})")))?;
        buf
    };
    Ok(EntryWindow { total, bytes })
}

/// Fill a buffer or say why it stayed short: `buf` arrives at the length the
/// window asked for and leaves holding the bytes that were really read. Answering
/// a short window as if it were full is the failure `media_serve` refuses elsewhere.
fn read_fill<R: Read>(buf: &mut Vec<u8>, r: &mut R) -> std::io::Result<()> {
    let want = buf.len();
    let mut got = 0usize;
    while got < want {
        match r.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    buf.truncate(got);
    Ok(())
}

fn open_archive(path: &Path, name: &str) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let file = fs::File::open(path)
        .map_err(|e| named(name, format!("cannot open {}: {e}", path.display())))?;
    zip::ZipArchive::new(file).map_err(|e| named(name, archive_says(&e)))
}

/// What a zip error means in the words this module says out loud. The crate's own
/// strings are kept: they are the archive's answer, not this module's guess.
fn archive_says(e: &zip::result::ZipError) -> String {
    match e {
        zip::result::ZipError::UnsupportedArchive(s) => format!("this build cannot read it ({s})"),
        zip::result::ZipError::InvalidArchive(s) => {
            format!("the archive disagrees with itself ({s})")
        }
        zip::result::ZipError::FileNotFound => "the archive has no entry by that name".into(),
        zip::result::ZipError::InvalidPassword => "the password this build has is wrong".into(),
        zip::result::ZipError::Io(e) => format!("the file could not be read ({e})"),
        // `ZipError` is `#[non_exhaustive]`: a future release can add a variant, and
        // the archive's own words are still the answer.
        _ => format!("the archive said: {e}"),
    }
}

/// The mime of an entry, decided by its **bytes**: read the head window and sniff
/// it. A grant to the media stream needs this before it can answer a player, and
/// it is the same rule `sniff_file_video` applies to a loose file (#46/#79: a name
/// is not evidence).
pub fn head_mime(path: &Path, name: &str) -> Option<&'static str> {
    let w = read_window(path, name, 0, 32 * 1024).ok()?;
    match goon_core::media::sniff_media(&w.bytes) {
        goon_core::media::Sniffed::Video(m) => Some(m),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(tag: &str) -> crate::Scratch {
        crate::Scratch::new("goon-archive", tag)
    }

    /// Magic bytes, not a decodable file: every test here is about what the
    /// container says and what the reader decides, and `detect_mime` reads magic
    /// (#46), so a fake body with real magic is the honest fixture.
    const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\nFAKEBODY";
    const MKV_MAGIC: &[u8] = b"\x1a\x45\xdf\xa3matroska\x00\x00\x00\x00junk";

    /// A real zip, written by the crate's own writer.
    fn make_zip(path: &Path, entries: &[(&str, &[u8])], method: zip::CompressionMethod) {
        let file = fs::File::create(path).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        for (name, bytes) in entries {
            let opts = zip::write::FileOptions::<()>::default().compression_method(method);
            if name.ends_with('/') {
                zw.add_directory(*name, opts).unwrap();
            } else {
                zw.start_file(*name, opts).unwrap();
                std::io::Write::write_all(&mut zw, bytes).unwrap();
            }
        }
        zw.finish().unwrap();
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut table = [0u32; 256];
        for (i, v) in table.iter_mut().enumerate() {
            let mut c = i as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 {
                    0xEDB8_8320 ^ (c >> 1)
                } else {
                    c >> 1
                };
            }
            *v = c;
        }
        let mut crc = 0xFFFF_FFFFu32;
        for b in data {
            crc = table[((crc ^ (u32::from(*b))) & 0xFF) as usize] ^ (crc >> 8);
        }
        crc ^ 0xFFFF_FFFF
    }

    /// A zip built by hand, so the bits the crate's writer will not write can be
    /// tested: a password bit set, a compression method this build has no decoder
    /// for. `entries` are (name, method, general-purpose-bit field, data).
    fn raw_zip(entries: &[(&str, u16, u16, &[u8])]) -> Vec<u8> {
        let sized: Vec<(&str, u16, u16, u64, &[u8])> = entries
            .iter()
            .map(|(n, m, g, d)| (*n, *m, *g, d.len() as u64, *d))
            .collect();
        raw_zip_declared(&sized)
    }

    /// The same writer with the central directory's uncompressed-size field set by
    /// hand, so an entry can **declare** a size it does not hold. The listing and the
    /// ceilings read that field, so this is how a 70 MiB video entry gets tested
    /// without a 70 MiB fixture — and the number in the refusal is the number the
    /// archive really declared (#49).
    fn raw_zip_declared(entries: &[(&str, u16, u16, u64, &[u8])]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut central: Vec<u8> = Vec::new();
        for (name, method, gpflag, declared, data) in entries {
            let lho = out.len() as u32;
            let push = |v: &mut Vec<u8>, b: &[u8]| v.extend_from_slice(b);
            push(&mut out, b"PK\x03\x04");
            push(&mut out, &20u16.to_le_bytes());
            push(&mut out, &gpflag.to_le_bytes());
            push(&mut out, &method.to_le_bytes());
            push(&mut out, &0u16.to_le_bytes());
            push(&mut out, &0u16.to_le_bytes());
            push(&mut out, &crc32(data).to_le_bytes());
            push(&mut out, &(data.len() as u32).to_le_bytes());
            push(&mut out, &(*declared as u32).to_le_bytes());
            push(&mut out, &(name.len() as u16).to_le_bytes());
            push(&mut out, &0u16.to_le_bytes());
            push(&mut out, name.as_bytes());
            push(&mut out, data);

            push(&mut central, b"PK\x01\x02");
            push(&mut central, &20u16.to_le_bytes());
            push(&mut central, &20u16.to_le_bytes());
            push(&mut central, &gpflag.to_le_bytes());
            push(&mut central, &method.to_le_bytes());
            push(&mut central, &0u16.to_le_bytes());
            push(&mut central, &0u16.to_le_bytes());
            push(&mut central, &crc32(data).to_le_bytes());
            push(&mut central, &(data.len() as u32).to_le_bytes());
            push(&mut central, &(*declared as u32).to_le_bytes());
            push(&mut central, &(name.len() as u16).to_le_bytes());
            push(&mut central, &0u16.to_le_bytes());
            push(&mut central, &0u16.to_le_bytes());
            push(&mut central, &0u16.to_le_bytes());
            push(&mut central, &0u16.to_le_bytes());
            // external attributes: the one 4-byte field in the record
            push(&mut central, &0u32.to_le_bytes());
            push(&mut central, &lho.to_le_bytes());
            push(&mut central, name.as_bytes());
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&central);
        let cd_size = central.len() as u32;
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    /// Every file under `dir`, as `name\tsize`, sorted — what a folder looks like,
    /// so a write anywhere shows up as a difference.
    fn census(dir: &Path) -> Vec<String> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else {
                    out.push(format!(
                        "{}\t{}",
                        p.strip_prefix(dir).unwrap().display(),
                        fs::metadata(&p).unwrap().len()
                    ));
                }
            }
        }
        out.sort();
        out
    }

    #[test]
    fn listing_sees_pictures_videos_and_names_the_rest() {
        let b = scratch("list");
        let z = b.join("pack.zip");
        make_zip(
            &z,
            &[
                ("page1.png", PNG_MAGIC),
                ("dir/page2.jpg", PNG_MAGIC),
                ("movie.mkv", MKV_MAGIC),
                ("README.txt", b"not media"),
                ("cover/", b""),
            ],
            zip::CompressionMethod::Stored,
        );
        let c = contents(&z);
        assert_eq!(c.container, "zip");
        assert!(c.readable);
        assert!(c.notes.is_empty(), "notes: {:?}", c.notes);
        assert_eq!(c.entries.len(), 5);
        assert_eq!((c.pictures, c.videos, c.other, c.problems), (2, 1, 1, 0));
        let page = c
            .entries
            .iter()
            .find(|e| e.name == "dir/page2.jpg")
            .unwrap();
        assert_eq!(page.mime.as_deref(), Some("image/jpeg"));
        assert_eq!(page.bytes, PNG_MAGIC.len() as u64);
        let dir = c.entries.iter().find(|e| e.name == "cover/").unwrap();
        assert_eq!(dir.media, "dir");
        // The count is the whole index, not a page of it (#76's standing rule).
        let big = b.join("hundred.zip");
        let many: Vec<(String, Vec<u8>)> = (0..120)
            .map(|i| (format!("p{i}.png"), PNG_MAGIC.to_vec()))
            .collect();
        make_zip(
            &big,
            &many
                .iter()
                .map(|(n, d)| (n.as_str(), d.as_slice()))
                .collect::<Vec<_>>(),
            zip::CompressionMethod::Deflated,
        );
        assert_eq!(contents(&big).pictures, 120);
    }

    #[test]
    fn listing_and_reading_write_no_file_anywhere() {
        // The card's first rule, pinned: this module has no write path, so the
        // game's own folder and its archive come back byte-for-byte unchanged.
        let b = scratch("nowrite");
        let z = b.join("game.zip");
        make_zip(
            &z,
            &[
                ("a.png", PNG_MAGIC),
                ("../outside.png", PNG_MAGIC),
                ("b.mkv", MKV_MAGIC),
            ],
            zip::CompressionMethod::Deflated,
        );
        fs::write(b.join("own.png"), b"the game's own file").unwrap();
        let before = census(b.path());
        let c = contents(&z);
        assert_eq!(
            c.problems, 1,
            "the traversal entry is flagged: {:?}",
            c.entries
        );
        for e in &c.entries {
            let _ = read_entry(&z, &e.name, MAX_ENTRY_BYTES);
            let _ = read_window(&z, &e.name, 0, 4);
        }
        assert_eq!(census(b.path()), before, "nothing was written");
        assert!(!b.join("outside.png").exists());
    }

    #[test]
    fn a_corrupt_entry_is_reported_by_name_when_it_is_read() {
        let b = scratch("corrupt");
        let z = b.join("pack.zip");
        make_zip(
            &z,
            &[("good.png", PNG_MAGIC), ("bad.png", PNG_MAGIC)],
            zip::CompressionMethod::Stored,
        );
        // Break one entry's data, leaving its index intact: the listing still sees
        // both entries, and the read is where the damage shows.
        let mut za = zip::ZipArchive::new(fs::File::open(&z).unwrap()).unwrap();
        let start = za.by_index_raw(1).unwrap().data_start();
        drop(za);
        let mut raw = fs::read(&z).unwrap();
        raw[start as usize] ^= 0xFF;
        raw[start as usize + 3] ^= 0x5A;
        fs::write(&z, &raw).unwrap();

        let c = contents(&z);
        assert_eq!(c.entries.len(), 2, "a bad entry does not hide the others");
        assert_eq!(
            c.problems, 0,
            "listing cannot know about a CRC it has not read"
        );
        let ok = read_entry(&z, "good.png", MAX_ENTRY_BYTES);
        assert!(ok.is_ok(), "the healthy entry still reads: {:?}", ok.err());
        let e = read_entry(&z, "bad.png", MAX_ENTRY_BYTES).unwrap_err();
        assert!(e.starts_with("\"bad.png\""), "message was: {e}");
        assert!(
            e.contains("unpack") || e.contains("CRC") || e.contains("crc"),
            "message was: {e}"
        );
    }

    #[test]
    fn a_stored_window_answers_bytes_even_from_a_corrupt_entry() {
        // The gap, written down rather than left for someone to find: a whole-entry
        // read checks the index's CRC; a positioned window does not, because
        // checking it would mean reading the whole entry for every seek.
        let b = scratch("window-crc");
        let z = b.join("pack.zip");
        make_zip(
            &z,
            &[("bad.png", PNG_MAGIC)],
            zip::CompressionMethod::Stored,
        );
        let mut za = zip::ZipArchive::new(fs::File::open(&z).unwrap()).unwrap();
        let start = za.by_index_raw(0).unwrap().data_start();
        drop(za);
        let mut raw = fs::read(&z).unwrap();
        raw[start as usize] ^= 0xFF;
        fs::write(&z, &raw).unwrap();
        assert!(read_entry(&z, "bad.png", MAX_ENTRY_BYTES).is_err());
        let w = read_window(&z, "bad.png", 0, 4).unwrap();
        assert_eq!(
            w.bytes,
            vec![
                PNG_MAGIC[0] ^ 0xFF,
                PNG_MAGIC[1],
                PNG_MAGIC[2],
                PNG_MAGIC[3]
            ]
        );
        assert_eq!(w.total, PNG_MAGIC.len() as u64);
    }

    #[test]
    fn a_zip_slip_entry_is_listed_flagged_and_never_written() {
        let b = scratch("slip");
        let inner = b.join("lib");
        fs::create_dir_all(&inner).unwrap();
        let z = inner.join("pack.zip");
        make_zip(
            &z,
            &[("../escape.png", PNG_MAGIC), ("ok.png", PNG_MAGIC)],
            zip::CompressionMethod::Stored,
        );
        let c = contents(&z);
        let bad = c
            .entries
            .iter()
            .find(|e| e.name == "../escape.png")
            .unwrap();
        assert!(
            bad.problem.as_deref() == Some("\"../escape.png\" names a path outside the archive")
        );
        assert_eq!(bad.media, "picture");
        // The bytes are still readable — refusing them would hide what the archive
        // holds — and nothing lands on disk.
        let got = read_entry(&z, "../escape.png", MAX_ENTRY_BYTES).unwrap();
        assert_eq!(got.bytes, PNG_MAGIC);
        assert!(!b.join("escape.png").exists());
        assert_eq!(
            census(inner.as_path())
                .iter()
                .filter(|s| s.contains("escape"))
                .count(),
            0
        );
    }

    #[test]
    fn an_encrypted_entry_is_refused_by_name_not_by_empty_list() {
        let b = scratch("locked");
        let z = b.join("secret.zip");
        // general-purpose bit 0 = encrypted
        fs::write(&z, raw_zip(&[("page.png", 0, 1, PNG_MAGIC)])).unwrap();
        let c = contents(&z);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(
            c.entries[0].problem.as_deref(),
            Some("\"page.png\" is password-protected")
        );
        assert_eq!(c.pictures, 1, "it is still listed as a picture");
        let e = read_entry(&z, "page.png", MAX_ENTRY_BYTES).unwrap_err();
        assert!(e.starts_with("\"page.png\""), "message was: {e}");
        assert!(e.to_lowercase().contains("password"), "message was: {e}");
    }

    #[test]
    fn an_unsupported_method_is_named_not_guessed() {
        let b = scratch("method");
        let z = b.join("bz.zip");
        // method 12 (bzip2): this build links the deflate reader only
        fs::write(&z, raw_zip(&[("art.png", 12, 0, PNG_MAGIC)])).unwrap();
        let c = contents(&z);
        assert_eq!(c.entries.len(), 1);
        assert_eq!(
            c.entries[0].problem.as_deref(),
            Some("\"art.png\" is packed with method 12, which this build cannot decode")
        );
        let e = read_entry(&z, "art.png", MAX_ENTRY_BYTES).unwrap_err();
        assert!(e.contains("\"art.png\""), "message was: {e}");
        assert!(e.contains("cannot read"), "message was: {e}");
    }

    #[test]
    fn a_picture_is_named_by_its_bytes_not_its_name() {
        let b = scratch("sniff");
        let z = b.join("pack.zip");
        make_zip(
            &z,
            &[("lies.jpg", PNG_MAGIC), ("real.mkv", MKV_MAGIC)],
            zip::CompressionMethod::Deflated,
        );
        let got = read_entry(&z, "lies.jpg", MAX_ENTRY_BYTES).unwrap();
        assert_eq!(
            got.mime,
            Some("image/png"),
            "#46: magic decides, not the name"
        );
        let v = read_entry(&z, "real.mkv", MAX_ENTRY_BYTES).unwrap();
        assert_eq!(v.mime, Some("video/x-matroska"));
        assert_eq!(head_mime(&z, "real.mkv"), Some("video/x-matroska"));
        assert_eq!(head_mime(&z, "lies.jpg"), None, "a still is not a video");
        let txt = b.join("t.zip");
        make_zip(
            &txt,
            &[("note.txt", b"plain")],
            zip::CompressionMethod::Stored,
        );
        assert_eq!(read_entry(&txt, "note.txt", 128).unwrap().mime, None);
    }

    #[test]
    fn windows_of_a_stored_entry_are_the_bytes_at_that_offset() {
        let b = scratch("win-stored");
        let z = b.join("v.zip");
        let body: Vec<u8> = (0..200_000u32).map(|i| (i % 251) as u8).collect();
        make_zip(&z, &[("v.mkv", &body)], zip::CompressionMethod::Stored);
        let mut joined = Vec::new();
        let mut off = 0u64;
        loop {
            let w = read_window(&z, "v.mkv", off, 8 * 1024).unwrap();
            assert_eq!(w.total, body.len() as u64);
            if w.bytes.is_empty() {
                break;
            }
            joined.extend_from_slice(&w.bytes);
            off += w.bytes.len() as u64;
        }
        assert_eq!(joined, body, "the windows reassemble the entry");
        // A window that starts past the end answers empty, not an error: the same
        // shape `media::bytes_range` gives a row (404 and 416 are the caller's job).
        let past = read_window(&z, "v.mkv", body.len() as u64 + 9, 4).unwrap();
        assert!(past.bytes.is_empty());
        assert_eq!(past.total, body.len() as u64);
        // A window longer than the transport chunk is clipped to it, so one request
        // can never be asked to allocate a whole video.
        let big = read_window(&z, "v.mkv", 0, u64::MAX).unwrap();
        assert_eq!(
            big.bytes.len(),
            (goon_core::media::RANGE_CHUNK as usize).min(body.len())
        );
    }
    use goon_core::model::{Item, ItemKind, Status};

    #[test]
    fn windows_of_a_deflated_entry_are_the_same_bytes_as_the_whole() {
        let b = scratch("win-deflate");
        let z = b.join("v.zip");
        // An LCG. A video inside a zip is the case this path exists for, and a
        // video is already compressed, so deflate buys it nothing: pricing anything
        // on bytes that squash 100:1 would be a number nobody could use.
        let body = lcg(3_000_000);
        make_zip(&z, &[("v.mkv", &body)], zip::CompressionMethod::Deflated);
        let packed = z.metadata().unwrap().len();
        assert!(
            packed * 20 > body.len() as u64,
            "the fixture has to be incompressible or the walk is not priced honestly \
             ({packed} B packed from {} B)",
            body.len()
        );
        let whole = read_entry(&z, "v.mkv", MAX_VIDEO_ENTRY_BYTES).unwrap();
        assert_eq!(whole.bytes, body);
        for off in [0u64, 1, 999_999, 2_000_000, body.len() as u64 - 4] {
            let w = read_window(&z, "v.mkv", off, 4096).unwrap();
            let want = &body[off as usize..(off as usize + 4096).min(body.len())];
            assert_eq!(w.bytes, want, "window at {off}");
            assert_eq!(w.total, body.len() as u64);
        }
    }

    #[test]
    fn a_deflated_window_costs_a_walk_and_the_walk_is_measured() {
        // Printed for `docs/TESTING.md`, not asserted: a stored window is a
        // positioned read inside the archive and a deflated window is a walk from
        // the start of the stream, and the difference is what decides how big a
        // deflated video entry this app is willing to stream. Asserting a duration
        // would make the machine part of the test suite fail on a slower disk, which
        // is a different fact from the one being measured (#49).
        let b = scratch("win-cost");
        let body = lcg(32 * 1024 * 1024);
        let z = b.join("v.zip");
        make_zip(&z, &[("v.mkv", &body)], zip::CompressionMethod::Deflated);
        let s = b.join("s.zip");
        make_zip(&s, &[("v.mkv", &body)], zip::CompressionMethod::Stored);
        let packed = z.metadata().unwrap().len();
        assert!(
            packed * 20 > body.len() as u64,
            "packed {packed} B from {}",
            body.len()
        );

        // The worst seek a player makes: the last window, which walks everything.
        let last = body.len() as u64 - 4_096;
        let t = std::time::Instant::now();
        assert_eq!(
            read_window(&s, "v.mkv", last, 4_096).unwrap().bytes.len(),
            4_096
        );
        let stored_worst_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        assert_eq!(
            read_window(&z, "v.mkv", last, 4_096).unwrap().bytes.len(),
            4_096
        );
        let deflate_worst_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        assert_eq!(
            read_window(&z, "v.mkv", 0, 4_096).unwrap().bytes.len(),
            4_096
        );
        let deflate_first_ms = t.elapsed().as_millis();
        // What a real play session costs: eight seeks spread over the file, which is
        // eight walks for a deflated entry and eight positioned reads for a stored
        // one.
        let t = std::time::Instant::now();
        for i in 0..8u64 {
            let off = last * i / 8;
            assert_eq!(
                read_window(&s, "v.mkv", off, 4_096).unwrap().bytes.len(),
                4_096
            );
        }
        let stored_play_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        for i in 0..8u64 {
            let off = last * i / 8;
            assert_eq!(
                read_window(&z, "v.mkv", off, 4_096).unwrap().bytes.len(),
                4_096
            );
        }
        let deflate_play_ms = t.elapsed().as_millis();
        // And what playing it straight through costs: the whole entry, read in the
        // windows the transport actually uses. A stored entry is eight positioned
        // reads; a deflated entry walks again from its start for every one of them,
        // which is why `MAX_DEFLATED_VIDEO_ENTRY_BYTES` is a ceiling and not a
        // warning.
        let chunk = goon_core::media::RANGE_CHUNK;
        let t = std::time::Instant::now();
        let mut n = 0u64;
        while n * chunk < body.len() as u64 {
            let w = read_window(&s, "v.mkv", n * chunk, chunk).unwrap();
            assert!(!w.bytes.is_empty());
            n += 1;
        }
        let stored_seq_ms = t.elapsed().as_millis();
        let t = std::time::Instant::now();
        let mut n = 0u64;
        while n * chunk < body.len() as u64 {
            let w = read_window(&z, "v.mkv", n * chunk, chunk).unwrap();
            assert!(!w.bytes.is_empty());
            n += 1;
        }
        let deflate_seq_ms = t.elapsed().as_millis();
        println!(
            "MEASURED one {} MiB entry read straight through in {} MiB windows (the \
             transport chunk): stored {stored_seq_ms} ms, deflated {deflate_seq_ms} ms, \
             over {n} windows",
            body.len() / (1024 * 1024),
            chunk / (1024 * 1024),
        );
        println!(
            "MEASURED archive windows over a {} MiB entry ({} MiB packed — deflate buys a \
             video nothing): worst stored seek {stored_worst_ms} ms, worst deflated seek \
             {deflate_worst_ms} ms, first deflated window {deflate_first_ms} ms; eight seeks \
             spread over it: stored {stored_play_ms} ms, deflated {deflate_play_ms} ms",
            body.len() / (1024 * 1024),
            packed / (1024 * 1024),
        );
    }

    /// A byte stream deflate cannot shrink, which is what the bytes inside a video
    /// container already look like. Deterministic, so a window can be compared
    /// bytewise and a mistake cannot hide.
    fn lcg(len: usize) -> Vec<u8> {
        let mut s = 0x2545_F491_4F6C_DD1Du64;
        (0..len)
            .map(|_| {
                s = s
                    .wrapping_mul(6_364_136_223_679_631_411)
                    .wrapping_add(1_442_695_040_888_963_407);
                (s >> 33) as u8
            })
            .collect()
    }

    #[test]
    fn a_video_entry_past_a_ceiling_is_refused_by_name_before_anything_is_walked() {
        // Declared sizes, tiny data. The listing and the ceilings read the archive's
        // own index, so a declared size is exactly the evidence the real path uses,
        // and a 70 MiB fixture would only cost the suite a minute (#49).
        let b = scratch("ceilings");
        // Short names, because every assertion below is about a ceiling and the
        // sentence that names it.
        const WALK: u64 = MAX_DEFLATED_VIDEO_ENTRY_BYTES;
        const ALL: u64 = MAX_VIDEO_ENTRY_BYTES;
        let problem = |tag: &str, name: &str, method: u16, declared: u64| {
            let z = b.join(format!("{tag}.zip"));
            fs::write(
                &z,
                raw_zip_declared(&[(name, method, 0, declared, MKV_MAGIC)]),
            )
            .unwrap();
            let c = contents(&z);
            assert_eq!(c.entries.len(), 1, "{tag} listed nothing");
            assert_eq!(c.videos, 1, "{tag} is listed as a video whatever it can do");
            c.entries[0].problem.clone()
        };

        // Deflated past the walk ceiling: refused, and the sentence points at the
        // thing that works instead.
        let p = problem("deflated-over", "clip.mkv", 8, WALK + 1).unwrap_or_default();
        assert!(
            p.contains(&format!("{} MiB", WALK / (1024 * 1024))),
            "the sentence names the ceiling: {p}"
        );
        assert!(p.contains("extract"), "the sentence names the fix: {p}");
        // Exactly at the ceiling it is served: the ceiling is a wall, not a worry
        // that fires early.
        assert_eq!(
            problem("deflated-at", "clip.mkv", 8, WALK),
            None,
            "an entry at the ceiling is not refused"
        );
        // Stored at the same size: a positioned read, so the walk ceiling does not
        // apply and nothing is said about extraction.
        let p = problem("stored-over-walk", "clip.mkv", 0, WALK + 1).unwrap_or_default();
        assert!(
            p.is_empty(),
            "a stored entry is not priced by the walk: {p}"
        );
        // Stored past the addressing ceiling: a different sentence again, naming the
        // number that stopped it and no advice about extraction, because extracting
        // would not make a 600 MiB window addressable.
        let p = problem("stored-over-all", "clip.mkv", 0, ALL + 1).unwrap_or_default();
        assert!(
            p.contains(&format!("{}", ALL / (1024 * 1024))),
            "the sentence names 512: {p}"
        );
        assert!(
            !p.contains("extract"),
            "a big stored entry is not a walk problem: {p}"
        );
        // And the ceilings only mean something in order: a deflated entry can never
        // be allowed more than a stored one, or the walk ceiling is decoration. All
        // three are constants, so let the compiler answer it — the same form
        // `media::the_addressing_wall_is_behind_every_ceiling_we_set` uses.
        const _: () = assert!(WALK < ALL, "the walk ceiling has to bite first");
    }

    #[test]
    fn a_picture_entry_uses_the_ceilings_the_vault_already_has() {
        let b = scratch("picture-ceiling");
        let z = b.join("huge.png.zip");
        fs::write(
            &z,
            raw_zip_declared(&[("huge.png", 0, 0, MAX_ENTRY_BYTES + 1, PNG_MAGIC)]),
        )
        .unwrap();
        let c = contents(&z);
        assert_eq!((c.pictures, c.problems), (1, 1), "{c:?}");
        let p = c.entries[0].problem.clone().unwrap_or_default();
        assert!(
            p.contains(&format!("{}", MAX_ENTRY_BYTES / (1024 * 1024))),
            "the picture sentence names the vault's own image ceiling: {p}"
        );
        // A picture inside the ceiling says nothing, which is the difference between
        // a big entry and an entry this app cannot show.
        let ok = b.join("small.png.zip");
        fs::write(
            &ok,
            raw_zip_declared(&[("small.png", 0, 0, 4_096, PNG_MAGIC)]),
        )
        .unwrap();
        let c = contents(&ok);
        assert_eq!((c.pictures, c.problems), (1, 0), "{c:?}");
    }

    #[test]
    fn a_rar_or_7z_says_what_it_is_instead_of_an_empty_list() {
        let b = scratch("rar");
        let r = b.join("game.rar");
        fs::write(&r, b"Rar!\x1a\x07\x01\x00fake header bytes").unwrap();
        let c = contents(&r);
        assert_eq!(c.container, "rar");
        assert!(!c.readable);
        assert!(c.entries.is_empty());
        assert_eq!(
            c.notes,
            vec!["no rar reader in this build — the contents are not listed".to_string()]
        );
        let z7 = b.join("pack.7z");
        fs::write(&z7, b"7z\xbc\xaf\x27\x1c fake").unwrap();
        assert_eq!(contents(&z7).container, "7z");
        // A file that is not a container at all is a different sentence again.
        let txt = b.join("notes.txt");
        fs::write(&txt, b"prose").unwrap();
        let c = contents(&txt);
        assert_eq!(c.container, "unknown");
        assert_eq!(
            c.notes,
            vec!["this file is not an archive format this app knows".to_string()]
        );
    }

    #[test]
    fn a_cbz_is_a_zip_and_a_cb7_is_not() {
        let b = scratch("comic");
        let cbz = b.join("art.cbz");
        make_zip(
            &cbz,
            &[("01.png", PNG_MAGIC)],
            zip::CompressionMethod::Stored,
        );
        let c = contents(&cbz);
        assert_eq!(
            (c.container.as_str(), c.pictures, c.readable),
            ("zip", 1, true)
        );
        assert_eq!(contents(&b.join("art.cbr")).container, "rar");
        assert_eq!(contents(&b.join("art.cb7")).container, "7z");
    }

    #[test]
    fn a_zero_sized_entry_is_named_and_the_read_cap_is_named() {
        let b = scratch("sizes");
        let z = b.join("sizes.zip");
        make_zip(
            &z,
            &[("empty.png", &[][..]), ("big.png", &vec![7u8; 4_000][..])],
            zip::CompressionMethod::Stored,
        );
        let c = contents(&z);
        let empty = c.entries.iter().find(|e| e.name == "empty.png").unwrap();
        assert_eq!(
            empty.problem.as_deref(),
            Some("\"empty.png\" has no size in the archive's own index")
        );
        assert_eq!(empty.packed, 0);
        assert_eq!(
            c.problems, 1,
            "the 4 kB entry is well inside the ceiling: {:?}",
            c.entries
        );
        let e = read_entry(&z, "big.png", 128).unwrap_err();
        assert!(e.starts_with("\"big.png\""), "message was: {e}");
        assert!(e.contains("128"), "the sentence names the ceiling: {e}");
        assert_eq!(read_entry(&z, "big.png", 8_192).unwrap().bytes.len(), 4_000);
    }

    #[test]
    fn an_unreadable_index_and_a_missing_file_both_say_so() {
        let b = scratch("broken");
        let z = b.join("junk.zip");
        fs::write(&z, b"PK\x05\x06 and nothing that is a central directory").unwrap();
        let c = contents(&z);
        assert_eq!(c.container, "zip");
        assert!(c.entries.is_empty());
        assert_eq!(c.notes.len(), 1, "notes: {:?}", c.notes);
        assert!(
            c.notes[0].starts_with("unreadable zip: "),
            "note was: {}",
            c.notes[0]
        );
        // An archive deleted after the item was added is named as missing, not
        // answered as an empty archive: those are different facts.
        let gone = contents(&b.join("never-made.zip"));
        assert!(
            gone.notes[0].starts_with("cannot open: "),
            "note was: {}",
            gone.notes[0]
        );
        assert!(gone.entries.is_empty());
    }

    #[test]
    fn the_entry_ceilings_stay_behind_the_addressing_wall() {
        // The pin video.rs sets for its own ceiling, here: a window is addressed by
        // offset, so the largest offset this module will name has to stay inside
        // what the transport can address at all.
        const _: () = assert!(
            MAX_ENTRY_BYTES <= goon_core::media::RANGE_ADDRESS_LIMIT,
            "a picture read out of an archive has to stay inside what a window offset can address"
        );
        const _: () = assert!(
            MAX_VIDEO_ENTRY_BYTES <= goon_core::media::RANGE_ADDRESS_LIMIT,
            "an entry streamed by range has to stay inside what a window offset can address"
        );
        assert_eq!(
            MAX_ENTRY_BYTES,
            goon_core::media::MAX_MEDIA_BYTES as u64,
            "a picture in an archive is held to the ceiling a picture in the vault is"
        );
    }

    #[test]
    fn archives_in_reads_the_items_own_sources_and_skips_the_rest() {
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
            src("https://example.invalid/pack.zip"),
            src("file:///D:/games/Foo.zip"),
            src("file:///D:/comics/art.cbz"),
            src("file:///D:/games/box.rar"),
        ];
        let names: Vec<String> = archives_in(&list)
            .iter()
            .map(|(p, k)| format!("{}:{}", p.display(), k.word()))
            .collect();
        assert_eq!(
            names,
            vec![
                "D:/games/Foo.zip:zip".to_string(),
                "D:/comics/art.cbz:zip".to_string(),
                "D:/games/box.rar:rar".to_string()
            ],
            "a remote url is not a container this app can open, and a duplicate source is one entry"
        );
    }

    #[test]
    fn contents_for_an_item_answers_per_archive_and_refuses_no_archive() {
        let (core, _keep) = crate::scratch_core("arch-item", true);
        let b = scratch("arch-files");
        let z = b.join("pack.zip");
        make_zip(
            &z,
            &[
                ("p1.png", PNG_MAGIC),
                ("p2.png", PNG_MAGIC),
                ("m.mkv", MKV_MAGIC),
            ],
            zip::CompressionMethod::Stored,
        );
        let r = b.join("box.rar");
        fs::write(&r, b"Rar!\x1a\x07\x01\x00fake").unwrap();
        let now = db::now_epoch_text();
        let url = |p: &Path| format!("file:///{}", p.to_string_lossy().replace('\\', "/"));
        let item = Item {
            id: crate::new_id("arch"),
            kind: ItemKind::Gallery,
            title: "an art pack in a zip".into(),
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
        let plain = Item {
            id: crate::new_id("plain"),
            kind: ItemKind::Game,
            title: "a folder game".into(),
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
            db::insert_source(&opened.conn, &item.id, "local", &url(&z), None, Some(&now)).unwrap();
            db::insert_source(&opened.conn, &item.id, "local", &url(&r), None, Some(&now)).unwrap();
            db::insert_item(&opened.conn, &plain).unwrap();
            db::insert_source(
                &opened.conn,
                &plain.id,
                "local",
                "file:///D:/games/Foo/game.exe",
                None,
                Some(&now),
            )
            .unwrap();
        }
        let got = contents_for(&core, &item.id).unwrap();
        assert_eq!(got.len(), 2, "one answer per archive, in source order");
        assert_eq!((got[0].pictures, got[0].videos), (2, 1));
        assert_eq!(got[1].container, "rar");
        assert_eq!(got[1].notes.len(), 1);
        // An item with no archive source is a refusal, not an empty list: on screen
        // those read the same and mean opposite things.
        assert_eq!(
            contents_for(&core, &plain.id).unwrap_err(),
            "this item has no archive source"
        );
        assert_eq!(
            contents_for(&core, "no-such-item").unwrap_err(),
            "item not found"
        );
    }

    /// #94: what actually crosses to the webview. The listing is fetched every time
    /// a dialog opens, so it carries the container’s file name and not the folder it
    /// lives in: the name labels a row, the folder is nothing the page can do anything
    /// with. Entry names do cross: naming what is inside the container is the whole
    /// point of the listing.
    #[test]
    fn the_listing_names_a_file_and_not_the_folder_it_lives_in() {
        let b = scratch("wire-shape");
        let inner = b.join("games");
        fs::create_dir_all(&inner).unwrap();
        let z = inner.join("art pack.zip");
        make_zip(&z, &[("p.png", PNG_MAGIC)], zip::CompressionMethod::Stored);
        let c = contents(&z);
        assert_eq!(c.label, "art pack.zip", "the name labels the row");
        let wire = serde_json::to_string(&c).unwrap();
        assert!(wire.contains("art pack.zip"), "name missing: {wire}");
        assert!(wire.contains("p.png"), "entries are the point: {wire}");
        let folder = inner.to_string_lossy().to_string();
        // A Windows separator is escaped in JSON, so the check has to look for the
        // escaped form: searching for the raw path would be a check that could never
        // fail, which is worse than no check.
        let quoted = serde_json::to_string(&folder).unwrap();
        let escaped = &quoted[1..quoted.len() - 1];
        assert!(!wire.contains(escaped), "the folder crossed: {wire}");
        assert!(
            !wire.contains("goon-archive"),
            "the scratch root crossed: {wire}"
        );
    }

    /// #94: the webview names an archive by its position in the listing, so that
    /// position has to answer the very path that position was printed for — and a
    /// position that is not there has to answer a sentence instead of reaching some
    /// other file. A path never crosses to the webview (#79), and #94 inherits the
    /// rule, so the number is the whole address and this is what pins it.
    #[test]
    fn an_archive_number_answers_the_archive_that_number_was_listed_for() {
        let (core, _keep) = crate::scratch_core("arch-number", true);
        let b = scratch("arch-number-files");
        let one = b.join("one.zip");
        let two = b.join("two.zip");
        make_zip(
            &one,
            &[("a.png", PNG_MAGIC)],
            zip::CompressionMethod::Stored,
        );
        make_zip(
            &two,
            &[("b.png", PNG_MAGIC)],
            zip::CompressionMethod::Stored,
        );
        let now = db::now_epoch_text();
        let url = |p: &Path| format!("file:///{}", p.to_string_lossy().replace('\\', "/"));
        let item = Item {
            id: crate::new_id("arch-number"),
            kind: ItemKind::Gallery,
            title: "two archives".into(),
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
            // A non-archive first, so the numbers prove that the listing and the
            // entry read skip the same sources rather than counting differently.
            db::insert_source(
                &opened.conn,
                &item.id,
                "local",
                "file:///D:/games/Foo/game.exe",
                None,
                Some(&now),
            )
            .unwrap();
            db::insert_source(
                &opened.conn,
                &item.id,
                "local",
                &url(&one),
                None,
                Some(&now),
            )
            .unwrap();
            db::insert_source(
                &opened.conn,
                &item.id,
                "local",
                &url(&two),
                None,
                Some(&now),
            )
            .unwrap();
        }
        assert_eq!(crate::archive_of(&core, &item.id, 0).unwrap(), one);
        assert_eq!(crate::archive_of(&core, &item.id, 1).unwrap(), two);
        let e = crate::archive_of(&core, &item.id, 2).unwrap_err();
        assert!(e.contains("no archive number 2"), "said: {e}");
        assert!(crate::archive_of(&core, "no-such-item", 0)
            .unwrap_err()
            .contains("item not found"));
        // A locked vault is the same refusal the listing gives: no path, and no
        // suggestion that the file is unreadable when the vault is shut.
        let (locked, _lk) = crate::scratch_core("arch-number-locked", false);
        assert_eq!(
            crate::archive_of(&locked, &item.id, 0).unwrap_err(),
            "vault is locked"
        );
    }
}
