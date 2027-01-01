//! Media pipeline: hash/detect image bytes, generate normalized thumbnails,
//! store both as encrypted BLOBs. Thumbnails are always ≤ THUMB_MAX px; full
//! originals are stored verbatim (D13 imports, M3 downloads share this path).

use rusqlite::{params, Connection};
use sha2::{Digest, Sha256};
use std::io::{Cursor, Read, Seek, Write};
use std::path::{Path, PathBuf};

pub const THUMB_MAX: u32 = 360;

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// Magic bytes → image mime. Never the URL extension: f95zone answers
/// `content-type: image/avif` for a URL ending in `…_first.jpg` (#46), so a
/// filename says nothing about the bytes we are about to store or thumbnail.
pub fn detect_mime(bytes: &[u8]) -> Option<&'static str> {
    let starts = |sig: &[u8]| bytes.starts_with(sig);
    if starts(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if starts(b"\xff\xd8\xff") {
        Some("image/jpeg")
    } else if starts(b"GIF87a") || starts(b"GIF89a") {
        Some("image/gif")
    } else if starts(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else if starts(b"BM") {
        Some("image/bmp")
    } else if let Some(brand) = isobmff_brand(bytes) {
        // ISO-BMFF container: the major brand says whether it is a still image.
        match &brand {
            b"avif" | b"avis" => Some("image/avif"),
            b"heic" | b"heix" | b"heim" | b"mif1" | b"msf1" => Some("image/heif"),
            _ => None,
        }
    } else {
        None
    }
}

/// `ftyp` box → its 4-byte major brand (ISO-BMFF: mp4, AVIF, HEIF, …).
fn isobmff_brand(bytes: &[u8]) -> Option<[u8; 4]> {
    if bytes.len() >= 12 && &bytes[4..8] == b"ftyp" {
        let mut b = [0u8; 4];
        b.copy_from_slice(&bytes[8..12]);
        Some(b)
    } else {
        None
    }
}

/// Magic bytes → video mime, for the same reason as [`detect_mime`]. This is what
/// a caller should use instead of trusting a URL's extension (the old
/// [`video_mime`] helper stays for file names the user typed themselves).
pub fn detect_video_mime(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x1a\x45\xdf\xa3") {
        // EBML: Matroska states its doctype, WebM does too
        let head = &bytes[..bytes.len().min(64)];
        if head.windows(8).any(|w| w == b"matroska") {
            Some("video/x-matroska")
        } else {
            Some("video/webm")
        }
    } else if bytes.starts_with(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"AVI " {
        Some("video/x-msvideo")
    } else if bytes.starts_with(b"FLV") {
        Some("video/x-flv")
    } else if bytes.starts_with(b"\x00\x00\x01\xba") || bytes.starts_with(b"\x00\x00\x01\xb3") {
        Some("video/mpeg")
    } else if bytes.len() > 188 && bytes[0] == 0x47 && bytes[188] == 0x47 {
        Some("video/mp2t")
    } else if let Some(brand) = isobmff_brand(bytes) {
        match &brand {
            b"isom" | b"iso2" | b"iso4" | b"iso5" | b"iso6" | b"avc1" | b"avcs" | b"mp41"
            | b"mp42" | b"M4V " | b"MSNV" | b"dash" | b"mmp4" | b"3gp4" | b"3gp5" | b"3g2a"
            | b"f4v " | b"XAVC" | b"hev1" | b"hvc1" => Some("video/mp4"),
            _ => None,
        }
    } else {
        None
    }
}

/// What a body actually is, from magic bytes only (#46/#50). Callers use this to
/// decide what to store and what to hand the thumbnailer, never the URL suffix.
#[derive(Debug, PartialEq, Eq)]
pub enum Sniffed {
    Image(&'static str),
    Video(&'static str),
    Unknown,
}

pub fn sniff_media(bytes: &[u8]) -> Sniffed {
    if let Some(m) = detect_mime(bytes) {
        Sniffed::Image(m)
    } else if let Some(m) = detect_video_mime(bytes) {
        Sniffed::Video(m)
    } else {
        Sniffed::Unknown
    }
}

/// Can this build's decoder make a thumbnail out of `mime`?
///
/// AVIF is decodable since #52: `image`'s `avif-native` feature links dav1d
/// statically, which is what f95zone actually serves for its attachment art
/// (`image/avif` behind a `.jpg` URL, measured in #46).
///
/// HEIF/HEIC is **not** and will not be with this `image` version: the dav1d
/// path reads AVIF containers only (`mp4parse::read_avif`). A HEIF original is
/// still stored verbatim, and the job report says the grid thumbnail is missing
/// because this build cannot decode that format - it does not go quiet.
pub fn thumbnailable(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/bmp" | "image/avif"
    )
}

/// Is this file animated, read out of its **own container** — no frame is decoded
/// (76-rulings A). Three answers, and the third one is not a shrug:
///
/// * `Some(true)` — a gif with more than one frame descriptor, an APNG (`acTL`) or an
///   animated WebP (`ANIM`/`ANMF`): the container says it moves.
/// * `Some(false)` — the container says it does not. That covers both a gif/png/webp
///   whose chunk table holds no animation chunk **and** a recognised format with no
///   animation mechanism at all: jpeg, bmp, a one-page TIFF, a one-entry icon. For
///   those the magic bytes are the whole evidence — there is no second frame anywhere
///   in the file to count — so they stand on the same footing as a png with no `acTL`,
///   which this function has always called `Some(false)`.
/// * `None` — nobody was able to ask: magic this reader does not know, a walk that
///   runs out part-way (a truncated gif, a TIFF whose IFD is not in the file), a
///   multi-page TIFF or a multi-entry icon (several pages is not one still picture,
///   and this reader does not decide what a page means for `type:gif`), or a video
///   container. `None` matches neither `type:image` nor `-type:gif`, and the UI keeps
///   its *Not measured yet* card for it (invariant 27).
///
/// The second answer is what #76's S7 should-fix was about: jpeg sat in the third
/// group, so a stored jpeg carried `animated = NULL` forever, answered neither
/// polarity, and a file that had been measured was shown as never measured.
pub fn is_animated(bytes: &[u8]) -> Option<bool> {
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return gif_frames(bytes).map(|frames| frames > 1);
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_chunks(bytes).map(|chunks| chunks.iter().any(|c| c == "acTL"));
    }
    if bytes.starts_with(b"RIFF") && bytes.len() > 12 && &bytes[8..12] == b"WEBP" {
        let chunks = webp_chunks(bytes)?;
        return Some(chunks.iter().any(|c| c == "ANMF" || c == "ANIM"));
    }
    // No animation mechanism exists in these two formats, so there is nothing to
    // walk and nothing to be careful about in a truncated file either: a half-written
    // jpeg is still a jpeg, and a jpeg still cannot animate. That is a different
    // claim from "this gif's frame table ran out", which stays `None` above.
    if bytes.starts_with(b"\xff\xd8\xff") || bytes.starts_with(b"BM") {
        return Some(false);
    }
    // TIFF and icon *are* counted, because their container says how many images it
    // holds: one page is a still, several is a question this reader does not answer.
    if let Some(pages) = tiff_page_count(bytes) {
        return (pages == 1).then_some(false);
    }
    if let Some(entries) = ico_entry_count(bytes) {
        return (entries == 1).then_some(false);
    }
    None
}

/// How many IFDs a TIFF chains through its `next` fields. `None` when the magic is
/// not TIFF, when the chain leaves the file, and when it will not terminate inside
/// the bound below — a chain that runs off the end or cycles is a truncated or
/// forged file, and its motion state is unknown, not "one still page" (invariant 27).
fn tiff_page_count(bytes: &[u8]) -> Option<usize> {
    let little = if bytes.starts_with(b"II\x2a\x00") {
        true
    } else if bytes.starts_with(b"MM\x00\x2a") {
        false
    } else {
        return None;
    };
    let at = |off: usize, n: usize| -> Option<&[u8]> {
        if off + n <= bytes.len() {
            Some(&bytes[off..off + n])
        } else {
            None
        }
    };
    let u16_at = |off: usize| -> Option<u32> {
        let b = at(off, 2)?;
        Some(if little {
            u16::from_le_bytes([b[0], b[1]]) as u32
        } else {
            u16::from_be_bytes([b[0], b[1]]) as u32
        })
    };
    let u32_at = |off: usize| -> Option<usize> {
        let b = at(off, 4)?;
        Some(if little {
            u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize
        } else {
            u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize
        })
    };
    let mut offset = u32_at(4)?;
    let mut pages = 0usize;
    // A bound, not a courtesy: a forged `next` can point back into the file and make
    // this a loop, and a reader that hangs on a stored row is worse than one that
    // says it cannot tell. Sixty-four pages is far past any file this app stores and
    // far short of a hang.
    while offset != 0 {
        if pages >= 64 {
            return None;
        }
        let entries = u16_at(offset)? as usize;
        // entry count (2) + entries (12 each) + the `next IFD` offset (4)
        let next_at = offset.checked_add(2 + 12 * entries)?;
        if next_at + 4 > bytes.len() {
            return None;
        }
        pages += 1;
        offset = u32_at(next_at)?;
    }
    Some(pages)
}

/// How many images an `.ico` directory declares, or `None` when the magic is not an
/// icon, the count field is not in the file, the count is zero (reserved: no reader
/// calls that an image), or the declared table is not all there — a file that claims
/// two entries and holds one was cut short, and its answer is unknown.
fn ico_entry_count(bytes: &[u8]) -> Option<usize> {
    if !bytes.starts_with(b"\x00\x00\x01\x00") {
        return None;
    }
    if bytes.len() < 6 {
        return None;
    }
    let entries = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    if entries == 0 {
        return None;
    }
    // Each directory entry is 16 bytes, right after the 6-byte header.
    if bytes.len() < 6 + 16 * entries {
        return None;
    }
    Some(entries)
}

/// GIF block walk -> the number of image descriptors. A single-frame gif is a
/// still, and saying so is what makes `type:gif` mean something.
fn gif_frames(bytes: &[u8]) -> Option<u32> {
    let mut i = 6usize; // header
    if bytes.len() < 13 {
        return None;
    }
    // logical screen descriptor: width(2) height(2) packed(1) bg(1) aspect(1)
    let packed = bytes[10];
    i += 7;
    if packed & 0x80 != 0 {
        // a colour table holds 2^((size field)+1) entries of 3 bytes
        i += 3 * (1 << ((packed & 0x07) + 1));
    }
    let mut frames = 0u32;
    while i < bytes.len() {
        match bytes[i] {
            0x3B => return Some(frames), // trailer
            0x21 => {
                i += 2; // extension introducer + label
                i = skip_sub_blocks(bytes, i)?;
            }
            0x2C => {
                frames += 1;
                if bytes.len() < i + 10 {
                    return None;
                }
                let flags = bytes[i + 9];
                i += 10; // image descriptor (9) + next block byte
                if flags & 0x80 != 0 {
                    i += 3 * (1 << ((flags & 0x07) + 1)); // local colour table
                }
                i += 1; // LZW minimum code size
                i = skip_sub_blocks(bytes, i)?;
            }
            _ => return None, // not a block: this file is not the shape we parse
        }
    }
    Some(frames) // ran out cleanly at a block boundary (no trailer written)
}

/// LZW / extension data: a run of length-prefixed sub-blocks ended by a zero byte.
fn skip_sub_blocks(bytes: &[u8], mut i: usize) -> Option<usize> {
    while i < bytes.len() {
        let n = bytes[i] as usize;
        if n == 0 {
            return Some(i + 1);
        }
        i += 1 + n;
    }
    None
}

/// PNG chunk FourCCs, walking the real chunk table (length, type, data, CRC).
fn png_chunks(bytes: &[u8]) -> Option<Vec<String>> {
    let mut i = 8usize;
    let mut out = Vec::new();
    while i + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
        let kind = String::from_utf8_lossy(&bytes[i + 4..i + 8]).to_string();
        out.push(kind);
        i += 8 + len + 4;
    }
    // A walk that stops in the middle of a chunk is a truncated or forged file;
    // its animation state is then unknown, not false.
    if i == bytes.len() {
        Some(out)
    } else {
        None
    }
}

/// WebP RIFF chunk FourCCs (payloads are padded to an even length).
fn webp_chunks(bytes: &[u8]) -> Option<Vec<String>> {
    let mut i = 12usize;
    let mut out = Vec::new();
    while i + 8 <= bytes.len() {
        let kind = String::from_utf8_lossy(&bytes[i..i + 4]).to_string();
        let len =
            u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        out.push(kind);
        i += 8 + len + (len % 2);
    }
    if i == bytes.len() {
        Some(out)
    } else {
        None
    }
}

/// The picture's own pixel size, read from its header without decoding a frame
/// (`ImageReader::into_dimensions`). v10 writes this on `full` rows so a
/// `width>`/`height>` query measures the art and not the 360 px tile — the lie
/// the review round named (76-map §10 note 1).
pub fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    let mut cursor = Cursor::new(bytes);
    let reader = image::ImageReader::new(&mut cursor)
        .with_guessed_format()
        .ok()?;
    reader.into_dimensions().ok()
}

pub struct Thumbnail {
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
    pub bytes: Vec<u8>,
}

/// Decode → aspect-preserving scale → re-encode (JPEG if the source has no
/// transparency, PNG if it does). Opacity is judged on the *decoded source*,
/// not the scaled result — upscale filters round edge alphas to 254.
/// Returns None for undecodable input.
pub fn make_thumbnail(bytes: &[u8]) -> Option<Thumbnail> {
    let img = image::load_from_memory(bytes).ok()?;
    let opaque = img.to_rgba8().pixels().all(|p| p[3] == 255);
    let thumb = img.thumbnail(THUMB_MAX, THUMB_MAX);
    let (width, height) = (thumb.width(), thumb.height());
    let mut buf = Vec::new();
    if opaque {
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
        enc.encode_image(&thumb).ok()?;
        Some(Thumbnail {
            mime: "image/jpeg",
            width,
            height,
            bytes: buf,
        })
    } else {
        thumb
            .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .ok()?;
        Some(Thumbnail {
            mime: "image/png",
            width,
            height,
            bytes: buf,
        })
    }
}

/// Cut one rectangle out of a bigger image and re-encode it.
///
/// Why this exists (#46, 2026 shape): e-hentai's gallery page no longer marks a
/// thumbnail per `<img>`. The cover and the whole page grid are one sprite
/// sheet on a per-gallery host, and the page says where each tile sits —
/// `style="width:200px;height:141px;background:transparent url(<sheet>) -400px 0
/// no-repeat"`. Cropping the advertised box out of the sheet is the only way to
/// get a picture off that page, and the sheet itself answers to any client
/// (measured: `image/webp`, 200, no referer, no cookie).
///
/// A box that is not fully inside the decoded sheet is an error, never a silent
/// clamp: sheet and geometry disagreeing means the page is not the shape we
/// measured, and a shifted crop would be shown to the user as if it were art.
pub fn crop_tile(bytes: &[u8], x: u32, y: u32, w: u32, h: u32) -> Result<Thumbnail, String> {
    if w == 0 || h == 0 {
        return Err("that tile has no size".into());
    }
    // A page could advertise anything; keep one crop inside the memory budget
    // the rest of the media path already works with.
    if u64::from(w) * u64::from(h) > 12_000_000 {
        return Err(format!("that tile is {w}x{h} — too large to cut out"));
    }
    let img = image::load_from_memory(bytes).map_err(|_| "the sheet could not be decoded")?;
    let (sw, sh) = (img.width(), img.height());
    if x >= sw || y >= sh || x + w > sw || y + h > sh {
        return Err(format!(
            "the page asked for a {w}x{h} tile at ({x},{y}) of a {sw}x{sh} sheet"
        ));
    }
    let tile = img.crop_imm(x, y, w, h);
    let opaque = tile.to_rgba8().pixels().all(|p| p[3] == 255);
    let (width, height) = (tile.width(), tile.height());
    let mut buf = Vec::new();
    if opaque {
        let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
        enc.encode_image(&tile)
            .map_err(|_| "the tile could not be re-encoded")?;
        Ok(Thumbnail {
            mime: "image/jpeg",
            width,
            height,
            bytes: buf,
        })
    } else {
        tile.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .map_err(|_| "the tile could not be re-encoded")?;
        Ok(Thumbnail {
            mime: "image/png",
            width,
            height,
            bytes: buf,
        })
    }
}

/// Replace the item's single `thumb` row with a generated thumbnail.
/// Returns false when `source_bytes` cannot be decoded.
pub fn put_thumbnail(conn: &Connection, item_id: &str, source_bytes: &[u8]) -> bool {
    let Some(t) = make_thumbnail(source_bytes) else {
        return false;
    };
    set_thumbnail(conn, item_id, &t)
}

/// Replace the item's single `thumb` row with an already-generated thumbnail.
pub fn set_thumbnail(conn: &Connection, item_id: &str, t: &Thumbnail) -> bool {
    let _ = conn.execute(
        "DELETE FROM media WHERE item_id = ?1 AND kind = 'thumb'",
        params![item_id],
    );
    conn.execute(
        "INSERT INTO media (item_id, kind, hash, mime, width, height, data, bytes, animated)
         VALUES (?1, 'thumb', ?2, ?3, ?4, ?5, ?6, ?7, NULL)",
        params![
            item_id,
            sha256_hex(&t.bytes),
            t.mime,
            t.width as i64,
            t.height as i64,
            t.bytes,
            t.bytes.len() as i64
        ],
    )
    .is_ok()
}

/// Thumbnail from raw RGBA pixels — the video first-frame path (#16). Alpha is
/// forced opaque (video frames have none) and the result is always JPEG.
pub fn make_thumbnail_from_rgba(rgba: &[u8], width: u32, height: u32) -> Option<Thumbnail> {
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    if w == 0 || h == 0 || rgba.len() != w * h * 4 {
        return None;
    }
    let mut px = rgba.to_vec();
    for p in px.chunks_mut(4) {
        p[3] = 255;
    }
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(width, height, px)?);
    let thumb = img.thumbnail(THUMB_MAX, THUMB_MAX);
    let (tw, th) = (thumb.width(), thumb.height());
    let mut buf = Vec::new();
    let mut enc = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
    enc.encode_image(&thumb.to_rgb8()).ok()?;
    Some(Thumbnail {
        mime: "image/jpeg",
        width: tw,
        height: th,
        bytes: buf,
    })
}

// ---------- vault-stored video (#16, strictly opt-in) ----------

/// Ceiling for an **image body** pulled into the vault: booru originals, direct
/// file links, e-hentai page art, a local file the user pointed at (#72,
/// 2026-11-25). Measured in that round: a 19 185 473 B rule34 gif and an
/// 18 910 422 B hypnohub gif were refused outright because the only ceiling in
/// reach was the 16 MiB **cover-art** budget, so an ordinary animated file left
/// the library with no bytes *and* no tile.
///
/// This is deliberately the same number as `INLINE_MAX` in
/// `apps/desktop/src-tauri/src/lib.rs`: storing more than the delivery path can
/// hand to the webview would create a row the viewer cannot show. This comment
/// promised, from the day it was written, that the pair would move "when #64 adds
/// range delivery" - #64 landed and never had range delivery in it, so the promise
/// belongs to **#79**, which is the card that moves them together. Until #79 lands,
/// a stored video past this size is in the vault and not watchable, and the viewer
/// says so rather than substituting a thumbnail for it.
pub const MAX_MEDIA_BYTES: usize = 96 * 1024 * 1024;

/// Extension → video mime; None for non-video extensions. Only for file names we
/// have no bytes for — anything fetched goes through [`detect_video_mime`].
pub fn video_mime(ext: &str) -> Option<&'static str> {
    Some(match ext.to_ascii_lowercase().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "wmv" => "video/x-ms-wmv",
        "flv" => "video/x-flv",
        "ts" => "video/mp2t",
        _ => return None,
    })
}

/// Mime → the extension that mime's files are spelled with. This is the direction
/// the **extension backfill** needs (#76 stage S7): the vault holds bytes whose own
/// magic said `image/jpeg`, and the item's source url names no file at all, so the
/// mime is the only honest answer available — and it is a weaker answer than a real
/// file name, which is why the backfill asks the url first.
///
/// `image/jpeg` answers `jpg`, not `jpeg`: the tag mirrors what files are called, and
/// `ext:jpg`/`ext:jpeg` both work as queries because the parser folds them (S2). A
/// mime with no single obvious spelling (`application/octet-stream`, `video/mpeg`)
/// answers `None` rather than guessing one.
pub fn mime_extension(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/bmp" => "bmp",
        "image/avif" => "avif",
        "image/heif" => "heif",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/quicktime" => "mov",
        "video/x-msvideo" => "avi",
        "video/x-ms-wmv" => "wmv",
        "video/x-flv" => "flv",
        _ => return None,
    })
}

// ---------- #75: two storage classes, decided once, at store time ----------
//
// The ruling of 2026-12-31: *"bytes go in the vault, and on disk for games and animated
// content over a size the user sets, in a folder the user picks, with a default stated in
// Settings."* That is two families, one size rule, one user-chosen folder, and the vault
// still the answer for everything else. How each family lands:
//
// | what the row is | class |
// | --- | --- |
// | a `video` row — the only bytes of a game the vault ever holds are its clips | file, over the threshold |
// | a `full` row whose own container says it moves (`animated = true`) | file, over the threshold |
// | a `full` row that is a still picture, at any size, on any item | vault, always |
// | a generated `thumb` row | vault, always |
//
// `games` arrives as the `video` family because that is where a game's bytes actually
// are: a game is never copied into `media` (it stays a folder on disk, launched in place,
// #73), so the only media rows a game item gets are its clips and its cover art — and
// cover art is a still picture, which the "a still never lands on disk" rule outranks.
// A `None` from [`is_animated`] is an unknown, and an unknown stays where it has always
// been (invariant 27): the vault, at any size.
//
// Why the decision lives **inside the store functions** rather than in a parameter every
// caller passes: the vault has exactly one store path per family, and a rule a caller can
// forget to pass is a rule that gets forgotten. Reading it here means the six call sites
// that store an original and the one that stores a clip all get the same answer, and a
// new call site cannot miss it. The settings live in `meta`, read by [`DiskStore::from_conn`].

/// The one folder name this application owns inside the folder the user picked. The
/// folder the user picks is *theirs* — it can hold anything — so every byte this app
/// writes under it goes under this one name. That is what lets Nuke destroy this app's
/// files without reaching the user's, and what lets a row record a name instead of an
/// absolute path.
pub const MEDIA_SUBFOLDER: &str = "goon-media";

/// What "big" means until the user says otherwise. The ruling asks for the default to be
/// **stated**, so it is a name here, printed in Settings, and not a number inferred from
/// an empty box. 32 MiB is the size at which a BLOB starts to cost the vault real work:
/// `bytes_range` is measured at 3 ms per 1 MiB window on a 64 MiB row, and an image body
/// is capped at [`MAX_MEDIA_BYTES`], so every eligible row is inside the read path.
pub const DEFAULT_SPILL_MB: i64 = 32;

/// Which class a row's bytes live in (#75). The row records its own answer in `path`:
/// `path IS NULL` is [`StorageClass::Vault`], a name is [`StorageClass::File`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageClass {
    Vault,
    File,
}

/// Is this content one of the two families the ruling put on disk? See the table above:
/// a video container is animated content, an original counts only when its own container
/// says it moves, and a `thumb` — which is always a re-encoded still — never does.
pub fn animated_family(kind: &str, mime: &str, animated: Option<bool>) -> bool {
    match kind {
        "video" => true,
        // A `full` row's mime is always an image mime (`detect_mime`), and a video mime
        // here would mean a caller stored a container this module knows moves; either
        // way it is not a still picture.
        "full" => animated == Some(true) || mime.starts_with("video/"),
        _ => false,
    }
}

/// The class these bytes belong to, given the folder rule in force (`None` = the
/// feature is off, which is the whole of "folder empty means everything stays in the
/// vault"). Both halves of the ruling are here and nowhere else: family **and** size.
pub fn storage_class(
    store: Option<&DiskStore>,
    kind: &str,
    mime: &str,
    animated: Option<bool>,
    len: u64,
) -> StorageClass {
    match store {
        // Over, not at: "over a size the user sets". A 0 threshold would make every
        // non-empty row a file, which is why [`DiskStore::from_conn`] refuses 0.
        Some(s) if len > s.threshold && animated_family(kind, mime, animated) => StorageClass::File,
        _ => StorageClass::Vault,
    }
}

/// The folder the user picked, plus the size rule that decides when a row goes to it.
/// Cheap to build and read from `meta` on every store, so a Settings change takes effect
/// on the next row written rather than needing a restart.
#[derive(Debug, Clone)]
pub struct DiskStore {
    folder: PathBuf,
    dir: PathBuf,
    threshold: u64,
}

impl DiskStore {
    /// The rule this vault holds right now, or `None` when the feature is off.
    ///
    /// An empty or absent `media.folder` is **off**, not "use somewhere else": the
    /// ruling says the user picks the folder, so a folder nobody picked is a folder
    /// nothing may be written to. The threshold falls back to [`DEFAULT_SPILL_MB`],
    /// and a stored 0 or garbage is treated as the default rather than as "everything".
    pub fn from_conn(conn: &Connection) -> Option<DiskStore> {
        let folder = crate::db::get_meta(conn, "media.folder")?;
        let folder = folder.trim().to_string();
        if folder.is_empty() {
            return None;
        }
        let mb = crate::db::get_meta(conn, "media.threshold_mb")
            .and_then(|v| v.parse::<i64>().ok())
            .filter(|v| *v > 0)
            .unwrap_or(DEFAULT_SPILL_MB);
        let folder = PathBuf::from(folder);
        let dir = folder.join(MEDIA_SUBFOLDER);
        Some(DiskStore {
            threshold: (mb as u64).saturating_mul(1024 * 1024),
            folder,
            dir,
        })
    }

    /// The folder the user picked, verbatim.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The only folder this application writes in.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn threshold(&self) -> u64 {
        self.threshold
    }

    /// The name these bytes are filed under: their own content hash, plus the extension
    /// that mime spells its files with. Content-addressed for the same reason
    /// `media_hash_idx` dedups a row by hash — two items holding the same bytes get one
    /// file — and because a name that comes from the bytes cannot be chosen by a page,
    /// cannot collide with anything else in the user's folder, and cannot be a path.
    pub fn name_for(hash: &str, mime: &str) -> String {
        match mime_extension(mime) {
            Some(ext) => format!("{hash}.{ext}"),
            None => hash.to_string(),
        }
    }

    /// The path a row records: relative to the folder the user picked. A vault row's
    /// bytes live inside the encrypted database and its row holds no path at all; a file
    /// row's row holds a name, so **the database still carries no location** — moving the
    /// folder does not invalidate the vault, and a stolen database cannot name a drive.
    pub fn rel_for(hash: &str, mime: &str) -> String {
        format!("{MEDIA_SUBFOLDER}/{}", Self::name_for(hash, mime))
    }

    /// A stored name joined back onto the folder this store was made from, or `None` when
    /// the stored text is not a name this application could have written.
    ///
    /// `path` is a TEXT column, and text in a database is not a trustworthy description
    /// of a file: a hand-edited vault, a restored folder from an older copy, or a row
    /// written by a future version all get to name things. What this accepts is exactly
    /// the shape [`DiskStore::rel_for`] writes — one slash, our folder name, then a hash
    /// with an extension — so a row cannot name a parent folder, a drive, a UNC share,
    /// or a `.part` file that never finished being written.
    pub fn path_of(&self, rel: &str) -> Option<PathBuf> {
        let rest = rel.strip_prefix(&format!("{MEDIA_SUBFOLDER}/"))?;
        if !is_our_name(rest) {
            return None;
        }
        Some(self.dir.join(rest))
    }

    /// Put these bytes in the folder and answer with the name to record, or the reason
    /// they could not be filed.
    ///
    /// **The order inside this function is the whole of the "nothing decrypted is ever
    /// written to that folder" rule**, so it is spelled out: the bytes go to a `.part`
    /// name that no row can point at, they are written, flushed and synced, the length on
    /// disk is checked against the length handed over, and only then does the name become
    /// the final one. Every failure path deletes the `.part` it made and answers with the
    /// reason. Nothing is written *first* and cleaned up *later* by somebody else, and
    /// nothing that is not going to become a row is ever written at all — which is why
    /// the check for "this item already holds these bytes" happens in the store function,
    /// before this is reached.
    pub fn write(&self, hash: &str, mime: &str, bytes: &[u8]) -> Result<String, String> {
        let rel = Self::rel_for(hash, mime);
        let path = self
            .path_of(&rel)
            .ok_or("the name these bytes would be filed under is not one this folder accepts")?;
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("{} cannot be created: {e}", self.dir.display()))?;
        let part = part_path(&path);
        // A `.part` under this name belongs to this same content hash. If it is there, a
        // run died in the middle of writing it; it is not a kept file, so it is cleared
        // before anything is written into it, and it is never read by anything.
        if part.exists() {
            let _ = std::fs::remove_file(&part);
        }
        let written = (|| -> std::io::Result<()> {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&part)?;
            f.write_all(bytes)?;
            f.flush()?;
            f.sync_all()?;
            Ok(())
        })();
        if let Err(e) = written {
            let _ = std::fs::remove_file(&part);
            return Err(format!("{} could not be written: {e}", part.display()));
        }
        let on_disk = std::fs::metadata(&part)
            .map(|m| m.len())
            .unwrap_or(u64::MAX);
        if on_disk != bytes.len() as u64 {
            // A short write is the half-finished store the rule is about: the file is
            // deleted here rather than left for a later run to serve a truncated body.
            let _ = std::fs::remove_file(&part);
            return Err(format!(
                "the file holds {on_disk} of {} bytes and was deleted",
                bytes.len()
            ));
        }
        if path.exists() {
            // Same content hash, already filed: the file that is there is the one to
            // keep (it is these same bytes), and the copy just written goes.
            let _ = std::fs::remove_file(&part);
        } else if let Err(e) = std::fs::rename(&part, &path) {
            let _ = std::fs::remove_file(&part);
            return Err(format!("{} could not be named: {e}", path.display()));
        }
        Ok(rel)
    }

    /// Every name in this application's subfolder that no row holds any more, removed,
    /// and the count of what went.
    ///
    /// This is the half of the store rule that a per-write cleanup cannot reach. The
    /// write and the row are two different kinds of thing — a file on a filesystem and a
    /// row in SQLite — so no ordering of them is atomic: a process killed between
    /// [`DiskStore::write`] and the INSERT leaves a decrypted file in the user's folder
    /// that nothing names, and the same is true of a row deleted by a version that
    /// crashed on the way out. Anything sitting in this subfolder is this application's
    /// copy of decrypted content, and if no row names it then no part of the vault can
    /// show it, so it is not the user's file and it goes.
    ///
    /// Two things bound what it can touch:
    ///
    /// * only `goon-media` — the folder the user picked is theirs, and a file anywhere
    ///   else in it is not this application's to delete, whatever its name says;
    /// * only names [`is_our_name`] accepts, so a directory the user dropped in there, or
    ///   a file from some other program, is left alone rather than swallowed.
    ///
    /// It runs at unlock and when the folder is set or changed — not on every store,
    /// because a directory scan on the ingest hot path costs more than the crash window
    /// it closes.
    pub fn sweep_orphans(&self, conn: &Connection) -> usize {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            // No folder at all means nothing stored yet, which is the ordinary first run.
            Err(_) => return 0,
        };
        let mut gone = 0;
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy().into_owned();
            if !is_our_name(&name) && !name.ends_with(".part") {
                continue;
            }
            let base = name.strip_suffix(".part").unwrap_or(&name);
            if !is_our_name(base) {
                continue;
            }
            let rel = format!("{MEDIA_SUBFOLDER}/{name}");
            let named = conn
                .query_row(
                    "SELECT count(*) FROM media WHERE path = ?1",
                    params![rel],
                    |r| r.get::<_, i64>(0),
                )
                .unwrap_or(1);
            if named > 0 {
                continue;
            }
            if std::fs::remove_file(entry.path()).is_ok() {
                gone += 1;
            }
        }
        gone
    }

    /// Read one stored name. `Err` carries why, in the row's own words — a missing file
    /// is a named refusal, never an empty body that would be delivered as a zero-length
    /// picture or a video that never starts.
    fn read(&self, id: i64, rel: &str, want_len: i64) -> Result<Vec<u8>, ReadRefusal> {
        let path = self.path_of(rel).ok_or(ReadRefusal::UnsafePath { id })?;
        let got = std::fs::read(&path).map_err(|_| ReadRefusal::MissingFile {
            id,
            rel: rel.to_string(),
        })?;
        check_len(id, rel, want_len, got.len() as i64)?;
        Ok(got)
    }

    /// One window of a stored name, read without pulling the whole file — the same shape
    /// [`bytes_range`] keeps for a vault row, so a player seeking around a file costs the
    /// window instead of the file.
    fn read_window(
        &self,
        id: i64,
        rel: &str,
        want_len: i64,
        offset: u64,
        len: u64,
    ) -> Result<Vec<u8>, ReadRefusal> {
        let path = self.path_of(rel).ok_or(ReadRefusal::UnsafePath { id })?;
        let mut f = std::fs::File::open(&path).map_err(|_| ReadRefusal::MissingFile {
            id,
            rel: rel.to_string(),
        })?;
        let total = f.metadata().map(|m| m.len()).unwrap_or(0);
        check_len(id, rel, want_len, total as i64)?;
        if len == 0 || offset >= total {
            return Ok(Vec::new());
        }
        let take = (len.min(total - offset)) as usize;
        f.seek(std::io::SeekFrom::Start(offset))
            .map_err(|_| ReadRefusal::MissingFile {
                id,
                rel: rel.to_string(),
            })?;
        let mut buf = vec![0u8; take];
        f.read_exact(&mut buf)
            .map_err(|_| ReadRefusal::MissingFile {
                id,
                rel: rel.to_string(),
            })?;
        Ok(buf)
    }
}

/// A name a row is allowed to hold, and the only shape [`DiskStore::rel_for`] writes:
/// sixty-four lower-case hex characters — a SHA-256 in the spelling this crate uses —
/// then at most one dot and a short lower-case extension. No separator, no `..`, no
/// drive letter, not a `.part`.
///
/// Stated as a shape rather than as a list of bad characters because the threat is a
/// name the vault did not write: a hand-edited database, a folder restored from an older
/// copy, or a row written by some future version. A name that is not these sixty-four
/// characters cannot be a content hash, so opening it would be trusting text over asking
/// what it is — and the same test is what keeps [`DiskStore::sweep_orphans`] from
/// swallowing a file the user dropped into the folder themselves.
fn is_our_name(rest: &str) -> bool {
    let (hash, ext) = match rest.split_once('.') {
        Some((h, e)) => (h, Some(e)),
        None => (rest, None),
    };
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && ext.is_none_or(|e| {
            !e.is_empty()
                && e.len() <= 8
                && e.bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

/// The name written while the bytes are still being written. Nothing reads one: a file
/// the folder holds under this name is a store that did not finish.
fn part_path(path: &Path) -> PathBuf {
    let mut p = path.as_os_str().to_os_string();
    p.push(".part");
    PathBuf::from(p)
}

/// Why a media row cannot hand over its bytes (#75). Every case names itself: an empty
/// body and "there are no bytes to give" are different answers, and a delivery layer that
/// cannot tell them apart paints a 0-byte picture or hands the player a file that never
/// starts.
#[derive(Debug)]
pub enum ReadRefusal {
    /// No such row in this vault.
    NoSuchRow,
    /// A file-class row, and the name its row holds is not in the configured folder.
    MissingFile { id: i64, rel: String },
    /// A file-class row, and the file is not the size its row says it is — a truncated
    /// write, or a folder restored from an older copy.
    WrongSize {
        id: i64,
        rel: String,
        expected: i64,
        found: i64,
    },
    /// The stored name is not one this application could have written (see
    /// [`DiskStore::path_of`]).
    UnsafePath { id: i64 },
    /// The row is a file-class row and no folder is configured, so there is nothing to
    /// read it from. Reaching Settings and picking the folder back is the fix; an empty
    /// answer here would be the vault lying about a file it still has.
    NoFolder,
}

impl std::fmt::Display for ReadRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ReadRefusal::NoSuchRow => write!(f, "no media row with that id in this vault"),
            ReadRefusal::MissingFile { id, rel } => write!(
                f,
                "media {id}: the file {rel} is not in the media folder this vault points at"
            ),
            ReadRefusal::WrongSize {
                id,
                rel,
                expected,
                found,
            } => write!(
                f,
                "media {id}: {rel} holds {found} bytes, the row says {expected}"
            ),
            ReadRefusal::UnsafePath { id } => write!(
                f,
                "media {id}: the path its row holds is not a name this app writes, so it is not opened"
            ),
            ReadRefusal::NoFolder => write!(
                f,
                "this row's bytes are on disk and no media folder is set — pick one in Settings"
            ),
        }
    }
}

impl std::error::Error for ReadRefusal {}

fn check_len(id: i64, rel: &str, expected: i64, found: i64) -> Result<(), ReadRefusal> {
    if expected >= 0 && expected != found {
        return Err(ReadRefusal::WrongSize {
            id,
            rel: rel.to_string(),
            expected,
            found,
        });
    }
    Ok(())
}

/// The class for these bytes, and the file when the class is the file one.
///
/// `None` means "keep the row in the vault", which is what the vault class is, and also
/// what a folder that cannot be written to becomes: the bytes are never *lost* by a
/// folder that failed, they stay where they have always been and the reason is printed.
/// `Some(rel)` means the file exists under that name right now.
fn spill_to(
    conn: &Connection,
    kind: &str,
    mime: &str,
    animated: Option<bool>,
    bytes: &[u8],
) -> Option<String> {
    let store = DiskStore::from_conn(conn)?;
    if storage_class(Some(&store), kind, mime, animated, bytes.len() as u64) != StorageClass::File {
        return None;
    }
    let hash = sha256_hex(bytes);
    match store.write(&hash, mime, bytes) {
        Ok(rel) => Some(rel),
        Err(reason) => {
            eprintln!("media folder: {reason} — the row stays in the vault");
            None
        }
    }
}

/// One media row, read as the class it says it is: a vault row's bytes come out of the
/// database, a file row's come out of the folder, and the caller does not branch.
fn row_of(conn: &Connection, row: &MediaRow) -> Result<Vec<u8>, ReadRefusal> {
    match &row.path {
        None => Ok(row.data.clone()),
        Some(rel) => DiskStore::from_conn(conn)
            .ok_or(ReadRefusal::NoFolder)
            .and_then(|s| s.read(row.id, rel, row.bytes)),
    }
}

/// A media row as stored, including which class it is. `bytes` is the row's own size
/// fact, which is the size of a file row's file (`data` is empty for that class by
/// design — see the v18 migration).
struct MediaRow {
    id: i64,
    kind: String,
    mime: String,
    data: Vec<u8>,
    path: Option<String>,
    bytes: i64,
}

const ROW_COLS: &str = "id, kind, mime, data, path, IFNULL(bytes, length(data))";

/// The same row without its BLOB: the window read needs the class and the size, and
/// asking for `data` to get them would copy a whole video to learn where it starts.
const ROW_COLS_LIGHT: &str = "id, kind, mime, path, IFNULL(bytes, length(data))";

fn map_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<MediaRow> {
    Ok(MediaRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        mime: r.get(2)?,
        data: r.get(3)?,
        path: r.get(4)?,
        bytes: r.get(5)?,
    })
}

fn map_row_light(r: &rusqlite::Row<'_>) -> rusqlite::Result<MediaRow> {
    Ok(MediaRow {
        id: r.get(0)?,
        kind: r.get(1)?,
        mime: r.get(2)?,
        data: Vec::new(),
        path: r.get(3)?,
        bytes: r.get(4)?,
    })
}

/// Store the video bytes as the item's single `video` row (deduped by hash).
/// The mime that gets **recorded** is the one the bytes show (#46/#50); the
/// caller's mime — usually read off a file name or URL suffix — is only the
/// fallback for containers we cannot sniff, so a row never claims to be an
/// mp4 it is not.
///
/// `bytes` is written because we are holding them; `duration_ms`/`width`/
/// `height` are not guessed here — the facts probe (76-rulings B) fills them
/// from the container, and NULL means "not probed, never matches". A **file-class**
/// row is the one exception, and it is measured here instead: see
/// [`video_facts_in_hand`].
pub fn put_video(conn: &Connection, item_id: &str, mime: &str, bytes: &[u8]) -> bool {
    let sniffed = detect_video_mime(bytes).unwrap_or(mime);
    let hash = sha256_hex(bytes);
    // Asked **before** anything is written: an item that already holds these bytes must
    // not get a second copy of them in the user's folder, which is the same fact
    // `media_hash_idx` settles inside the vault.
    if row_exists(conn, item_id, "video", &hash) {
        return true;
    }
    let rel = spill_to(conn, "video", sniffed, None, bytes);
    let file = rel.is_some();
    let (duration_ms, width, height, note) = if file {
        video_facts_in_hand(bytes)
    } else {
        (None, None, None, None)
    };
    let ins = conn.execute(
        "INSERT OR IGNORE INTO media
             (item_id, kind, hash, mime, width, height, data, bytes, duration_ms, probe_note,
              probed_at, path)
         VALUES (?1, 'video', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            item_id,
            hash,
            sniffed,
            width,
            height,
            // The file class keeps an **empty** BLOB: the database must carry no copy of
            // bytes that live in the folder, and `data` is NOT NULL (SQLite cannot drop
            // a NOT NULL with ALTER TABLE), so empty is what a file row holds. v18.
            if file { &[] as &[u8] } else { bytes },
            bytes.len() as i64,
            duration_ms,
            note,
            file.then_some(crate::db::now_epoch_text()),
            rel.as_deref(),
        ],
    );
    match ins {
        Ok(n) if n == 0 && file => {
            // Nothing was inserted, so nothing names the file: it goes.
            if let Some(rel) = rel {
                release_if_last(conn, &rel);
            }
            true
        }
        Ok(_) => true,
        Err(_) => {
            if let Some(rel) = rel {
                release_if_last(conn, &rel);
            }
            false
        }
    }
}

/// The facts a **file-class** video row has to carry from the moment it is written.
///
/// `refine_stored_facts` measures a stored video by reading its atoms out of the row's
/// BLOB *inside* SQLCipher, in at most two slices. A file row's BLOB is empty by design,
/// so that job would "measure" it as nothing, stamp it read, and leave `length>` answering
/// at neither polarity forever — a fact that exists shown as one that does not (invariant
/// 27). These bytes are already in hand, so the same two reads the job would make are made
/// here from memory: a head slice and, when the container asks for one, one more.
pub fn video_facts_in_hand(
    bytes: &[u8],
) -> (Option<i64>, Option<i64>, Option<i64>, Option<String>) {
    let head_len = (bytes.len() as u64).min(crate::facts::HEAD_CAP) as usize;
    let head = &bytes[..head_len];
    let slice: &[u8];
    let mut second: Option<(u64, &[u8])> = None;
    if let Some(what) = crate::facts::plan_second(head, Some(bytes.len() as u64)) {
        let (offset, from, to) = match what {
            crate::facts::Second::At { offset, len } => {
                let start = usize::try_from(offset).unwrap_or(bytes.len());
                let take = usize::try_from(len).unwrap_or(0).min(bytes.len() - start);
                (offset, start, start + take)
            }
            crate::facts::Second::Tail { len } => {
                let take = usize::try_from(len).unwrap_or(0).min(bytes.len());
                (crate::facts::END_OF_FILE, bytes.len() - take, bytes.len())
            }
        };
        if to > from {
            slice = &bytes[from..to];
            second = Some((offset, slice));
        }
    }
    let f = crate::facts::video_facts(head, second);
    let note = f
        .answered_any()
        .then(|| "stored media file: ".to_string() + crate::facts::NOTES_NO_ATOMS);
    (
        f.duration_ms,
        f.width.map(|w| w as i64),
        f.height.map(|h| h as i64),
        note,
    )
}

/// True when this item already holds a row for exactly these bytes.
fn row_exists(conn: &Connection, item_id: &str, kind: &str, hash: &str) -> bool {
    conn.prepare("SELECT 1 FROM media WHERE item_id = ?1 AND kind = ?2 AND hash = ?3")
        .and_then(|mut s| s.exists(params![item_id, kind, hash]))
        .unwrap_or(false)
}

/// Delete a stored file when no row names it any more. Two items holding the same bytes
/// share one file, exactly as the vault shares one row's content, so the file goes with
/// the last row that named it and not before.
///
/// This is a **delete**, not the crypto-erase: the one path that overwrites bytes before
/// removing them is `goon_vault::nuke`, and it reaches these files too (#75's nuke rule).
/// Nothing here reimplements it.
pub fn release_if_last(conn: &Connection, rel: &str) {
    let named = conn
        .query_row(
            "SELECT count(*) FROM media WHERE path = ?1",
            params![rel],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(1);
    if named > 0 {
        return;
    }
    if let Some(store) = DiskStore::from_conn(conn) {
        if let Some(path) = store.path_of(rel) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// How much of this vault lives in the user's folder right now: rows and bytes. Settings
/// prints it, because a rule about where bytes went is only worth having if the screen
/// says what it did. Both counts read the row's own `bytes` fact, which is the file's
/// size for this class, so no file is opened to answer the question.
pub fn disk_usage(conn: &Connection) -> (i64, i64) {
    conn.query_row(
        "SELECT count(*), IFNULL(sum(bytes), 0) FROM media WHERE path IS NOT NULL",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap_or((0, 0))
}

/// Every file-class name an item holds, asked for **before** its rows are deleted: after
/// a cascade nothing in the vault says the file existed, and a name nobody can read is a
/// name nothing can remove (#75).
pub fn paths_for_items(conn: &Connection, item_ids: &[String]) -> Vec<String> {
    if item_ids.is_empty() {
        return Vec::new();
    }
    let holes = item_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql =
        format!("SELECT DISTINCT path FROM media WHERE path IS NOT NULL AND item_id IN ({holes})");
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    stmt.query_map(rusqlite::params_from_iter(item_ids), |r| {
        r.get::<_, String>(0)
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

/// (mime, byte size) of the stored video, if the item has one.
pub fn has_video(conn: &Connection, item_id: &str) -> Option<(String, i64)> {
    conn.query_row(
        "SELECT mime, IFNULL(bytes, length(data)) FROM media WHERE item_id = ?1 AND kind = 'video' LIMIT 1",
        params![item_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

/// The item's stored video as one body.
///
/// #75 changed what a refusal means here. A vault row whose BLOB is missing answers as it
/// always did; a **file-class** row whose file is not in the folder answers with the
/// reason it cannot be served, and never with an empty body. Serving `Some(vec![])` for a
/// file that is gone would be the vault claiming it has a video it does not have: the
/// caller would paint a 0-byte clip and the row would look fine in every list.
pub fn get_video_bytes(conn: &Connection, item_id: &str) -> Result<Vec<u8>, ReadRefusal> {
    let row = conn
        .query_row(
            &format!("SELECT {ROW_COLS} FROM media WHERE item_id = ?1 AND kind = 'video' LIMIT 1"),
            params![item_id],
            map_row,
        )
        .ok()
        .ok_or(ReadRefusal::NoSuchRow)?;
    row_of(conn, &row)
}

/// The best viewable copy an item holds (#21): full-res original first,
/// then a vault-stored video, then the thumbnail fallback. A file-class row's bytes come
/// from the folder, which is why this reads through [`row_of`] rather than selecting a
/// BLOB.
pub fn best_for(conn: &Connection, item_id: &str) -> Option<MediaBlob> {
    for kind in ["full", "video", "thumb"] {
        // `match`, not `?`: the item may hold none of this kind, which is the ordinary
        // case and means "look at the next kind", not "this item has nothing".
        let row = match conn.query_row(
            &format!("SELECT {ROW_COLS} FROM media WHERE item_id = ?1 AND kind = ?2 LIMIT 1"),
            params![item_id, kind],
            map_row,
        ) {
            Ok(row) => row,
            Err(_) => continue,
        };
        match row_of(conn, &row) {
            Ok(data) => {
                return Some(MediaBlob {
                    kind: row.kind,
                    mime: row.mime,
                    data,
                })
            }
            // A copy that cannot be read is not the best viewable copy: the strip keeps
            // looking at the item's other frames, and `media_frame_bytes` is where the
            // reason gets said out loud.
            Err(_) => continue,
        }
    }
    None
}

pub struct MediaBlob {
    pub kind: String,
    pub mime: String,
    pub data: Vec<u8>,
}

pub fn delete_video(conn: &Connection, item_id: &str) {
    let rels = conn
        .prepare(
            "SELECT path FROM media WHERE item_id = ?1 AND kind = 'video' AND path IS NOT NULL",
        )
        .and_then(|mut s| {
            s.query_map(params![item_id], |r| r.get::<_, String>(0))
                .map(|rows| rows.flatten().collect::<Vec<String>>())
        })
        .unwrap_or_default();
    let _ = conn.execute(
        "DELETE FROM media WHERE item_id = ?1 AND kind = 'video'",
        params![item_id],
    );
    for rel in rels {
        release_if_last(conn, &rel);
    }
}

/// Store original image bytes as a `full` media row (deduped by content hash).
/// Returns false for unknown/undetectable formats.
///
/// The v10 facts ride along because the bytes are already in hand: `bytes` is
/// their length, `width`/`height` come from the header without a decode, and
/// `animated` is read from the container's own chunks (`Some(true)` for APNG /
/// animated WebP / multi-frame gif, `None` for a container that cannot answer).
/// `probed_at` says this row's container has been read, which is what keeps the
/// facts job (`db::refine_stored_facts`) from re-reading a file that already
/// answered — and a `None` here is recorded as "asked, no answer", not as a
/// fact to go and invent later.
pub fn put_full_image(conn: &Connection, item_id: &str, bytes: &[u8]) -> bool {
    let Some(mime) = detect_mime(bytes) else {
        return false;
    };
    let (w, h) = image_dimensions(bytes)
        .map(|(w, h)| (w as i64, h as i64))
        .unwrap_or((0, 0));
    let animated = is_animated(bytes);
    let hash = sha256_hex(bytes);
    // Same rule as a video row: an item that already holds these bytes gets no second
    // file, so the folder is not touched before the row is needed.
    if row_exists(conn, item_id, "full", &hash) {
        return true;
    }
    let rel = spill_to(conn, "full", mime, animated, bytes);
    let file = rel.is_some();
    let ins = conn.execute(
        "INSERT OR IGNORE INTO media
             (item_id, kind, hash, mime, width, height, data, bytes, animated, probed_at, path)
         VALUES (?1, 'full', ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            item_id,
            hash,
            mime,
            // 0 is not a size: an undecodable header leaves the fact unknown
            // rather than claiming a 0 px picture.
            (w > 0).then_some(w),
            (h > 0).then_some(h),
            // Empty for a file row: the database holds no second copy of bytes that live
            // in the folder, and `data` is NOT NULL. v18.
            if file { &[] as &[u8] } else { bytes },
            bytes.len() as i64,
            animated.map(|a| a as i64),
            crate::db::now_epoch_text(),
            rel.as_deref(),
        ],
    );
    match ins {
        Ok(n) if n == 0 && file => {
            if let Some(rel) = rel {
                release_if_last(conn, &rel);
            }
            true
        }
        Ok(_) => true,
        Err(_) => {
            if let Some(rel) = rel {
                release_if_last(conn, &rel);
            }
            false
        }
    }
}

/// (mime, bytes) of the item's thumbnail, if any.
pub fn get_thumb(conn: &Connection, item_id: &str) -> Option<(String, Vec<u8>)> {
    conn.query_row(
        "SELECT mime, data FROM media WHERE item_id = ?1 AND kind = 'thumb' LIMIT 1",
        params![item_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .ok()
}

/// Batch thumbnail fetch for grid views: (item_id, mime, bytes).
pub fn thumbs_for(conn: &Connection, item_ids: &[String]) -> Vec<(String, String, Vec<u8>)> {
    if item_ids.is_empty() {
        return Vec::new();
    }
    let placeholders = item_ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
    let sql = format!(
        "SELECT item_id, mime, data FROM media WHERE kind = 'thumb' AND item_id IN ({placeholders})"
    );
    let mut stmt = match conn.prepare(&sql) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(item_ids), |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Vec<u8>>(2)?,
        ))
    }) {
        for row in rows.flatten() {
            out.push(row);
        }
    }
    out
}

/// One media row without its bytes: what the viewer's filmstrip lists (#62).
/// An item can carry a dozen originals, and a strip that pulled every BLOB to
/// draw one row of thumbnails would load the vault to paint 200 px squares.
pub struct MediaMeta {
    pub id: i64,
    pub kind: String,
    pub mime: String,
    /// bytes the row holds — `length(data)` for a vault row, the stored `bytes` fact for
    /// a file row, whose `data` is empty by design. Either way it is enough to size and
    /// label the frame without touching it.
    pub size: i64,
}

/// Every viewable frame the item holds, oldest first (#62). [`best_for`] answers
/// "which single copy is the best one to show"; the strip wants all of them, and
/// `video` rows need no special case - they are frames with kind "video".
///
/// The generated `thumb` row is dropped as soon as a real original exists: it is
/// that same picture at 360 px ([`put_thumbnail`]), so it would show up in the
/// strip twice. An item whose only media is the tile - every single-image item
/// written before #62 - still returns the tile, so those keep rendering.
///
/// `item_id` leads both the WHERE clause and media_hash_idx, so this walks one
/// item's index range and `ORDER BY id` sorts a handful of rows.
pub fn frames_for(conn: &Connection, item_id: &str) -> Vec<MediaMeta> {
    // IFNULL on the size: a file-class row's `data` is empty on purpose, so its size is
    // the `bytes` fact the store wrote, not `length(data)` (#75).
    let mut stmt = match conn.prepare(
        "SELECT id, kind, mime, IFNULL(bytes, length(data)) FROM media WHERE item_id = ?1 ORDER BY id",
    ) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    if let Ok(rows) = stmt.query_map(params![item_id], |r| {
        Ok(MediaMeta {
            id: r.get(0)?,
            kind: r.get(1)?,
            mime: r.get(2)?,
            size: r.get(3)?,
        })
    }) {
        for row in rows.flatten() {
            out.push(row);
        }
    }
    if out.iter().any(|m| m.kind != "thumb") {
        out.retain(|m| m.kind != "thumb");
    }
    out
}

/// One frame's metadata without its bytes: what `length(data)` says, not what
/// the BLOB costs. #79 asks this before deciding to hand the row to the local
/// media stream instead of inlining it — the old `media_frame_bytes` read the
/// whole BLOB just to learn it was over `INLINE_MAX` and then refuse it, which
/// for a 512 MB row is the worst possible way to print a warning.
pub fn meta_by_id(conn: &Connection, id: i64) -> Option<MediaMeta> {
    conn.query_row(
        "SELECT id, kind, mime, IFNULL(IFNULL(bytes, length(data)), 0) FROM media WHERE id = ?1",
        params![id],
        |r| {
            Ok(MediaMeta {
                id: r.get(0)?,
                kind: r.get(1)?,
                mime: r.get(2)?,
                size: r.get(3)?,
            })
        },
    )
    .ok()
}

/// One frame's bytes, by the id [`frames_for`] handed out (#62). No item_id
/// argument on purpose: media.id is unique across the vault and the caller has
/// already proven the item lives in this one.
///
/// `None` covers every case where there is nothing to give, including a file-class row
/// whose file is gone. A caller that has to *say why* uses [`read_by_id`].
pub fn bytes_for_id(conn: &Connection, id: i64) -> Option<MediaBlob> {
    read_by_id(conn, id).ok()
}

/// One frame's bytes, with the reason it cannot answer named (#75).
///
/// This is the read that knows about the two classes: a vault row's bytes come out of the
/// database, a file row's come out of the folder the user picked, and a row that cannot be
/// served says which of the four reasons it is. `bytes_for_id` is this function with the
/// reason dropped, and it stays for the callers that only ever wanted the bytes.
pub fn read_by_id(conn: &Connection, id: i64) -> Result<MediaBlob, ReadRefusal> {
    let row = conn
        .query_row(
            &format!("SELECT {ROW_COLS} FROM media WHERE id = ?1"),
            params![id],
            map_row,
        )
        .ok()
        .ok_or(ReadRefusal::NoSuchRow)?;
    row_of(conn, &row).map(|data| MediaBlob {
        kind: row.kind,
        mime: row.mime,
        data,
    })
}

/// A window of one media row's bytes, read without pulling the whole row (#79).
///
/// This is the read range-served playback is built on. A video player seeks by
/// asking for byte ranges, and the only read that existed could answer by handing
/// over the entire BLOB - so a request for the first megabyte of a stored video
/// copied the whole file, and a seek to the end copied it again. SQLite's `substr`
/// on a BLOB reads the pages holding the window, so the work tracks the window
/// rather than the row.
///
/// The distinction this function deliberately keeps: `None` means **there is no
/// such row**; `Some` with `bytes.is_empty()` means the row exists and the window
/// asked for starts past its end. A delivery layer has to tell those apart - one is
/// a 404 and the other is a 416 - so neither is folded into the other here.
pub struct MediaRange {
    pub mime: String,
    /// every byte the row holds, which is what a `Content-Range: … /total` needs
    pub total: u64,
    /// the first byte of `bytes`, counted from the start of the row
    pub offset: u64,
    /// the window: at most [`RANGE_CHUNK`] bytes, and shorter near the end of the
    /// row. Empty only when `offset >= total`.
    pub bytes: Vec<u8>,
}

/// Biggest window one call answers. This is a **transport chunk size, not a
/// ceiling**: nothing here refuses a large file, a caller simply asks again at the
/// next offset. It exists so that one call cannot be asked to allocate a whole
/// video by a caller passing `u64::MAX` as the length.
pub const RANGE_CHUNK: u64 = 4 * 1024 * 1024;

/// The highest byte offset SQLite's blob I/O can address: its positioned-read
/// offset is a C `int`, so one row is reachable up to 2 GiB - 1.
///
/// No row this application can create gets near it - an image body stops at
/// [`MAX_MEDIA_BYTES`] and a stored video at the desktop crate's `STORE_CAP` - and
/// `the_addressing_wall_is_behind_every_ceiling_we_set` fails if a future ceiling
/// ever crosses it, which is the point of writing the number down.
pub const RANGE_ADDRESS_LIMIT: u64 = i32::MAX as u64;

/// Read [`RANGE_CHUNK`] or fewer bytes of one row, starting at `offset`.
///
/// `len` is what the caller wants; the answer may be shorter, and the caller knows
/// it has reached the end of the row when `offset + bytes.len() >= total`.
///
/// The read goes through SQLite's **incremental blob I/O**, not SQL. That is not a
/// style preference: a BLOB bigger than one page lives in an overflow chain, and the
/// SQL route has to walk that chain to reach an offset. Measured on a 64 MiB row,
/// eight 1 MiB windows cost 234 ms as `substr(data, off, len)` and 3 ms as positioned
/// reads (`a_windows_read_costs_the_window_only_if_the_api_reaches_the_offset_directly`).
/// A player seeking around a file does exactly this, so the SQL route would make each
/// seek re-walk the file - which is the opposite of what range delivery is for.
///
/// A **file-class** row (#75) is answered the same way from the other half of the
/// storage ruling: a positioned read of the file, one window per request. The class is
/// the row's own, so a player cannot tell the two apart, and a file that is not there is
/// a refusal — see [`window_by_id`] for the version that says which reason.
pub fn bytes_range(conn: &Connection, id: i64, offset: u64, len: u64) -> Option<MediaRange> {
    window_by_id(conn, id, offset, len).ok()
}

/// One window of one row, with the reason it cannot answer named (#75).
pub fn window_by_id(
    conn: &Connection,
    id: i64,
    offset: u64,
    len: u64,
) -> Result<MediaRange, ReadRefusal> {
    let want = len.min(RANGE_CHUNK);
    // The mime and the size come from SQL, which touches the row header and not the
    // BLOB: `length(data)` is stored with the row, so asking it is not a read of the
    // file. Keeping that separate also means a window past the end still answers with
    // the row's real size, which is what a `Content-Range` needs. A file row's size is
    // its `bytes` fact, since its BLOB is empty by design.
    let row = conn
        .query_row(
            &format!("SELECT {ROW_COLS_LIGHT} FROM media WHERE id = ?1"),
            params![id],
            map_row_light,
        )
        .ok()
        .ok_or(ReadRefusal::NoSuchRow)?;
    let total = u64::try_from(row.bytes).unwrap_or(0);
    let bytes = match &row.path {
        Some(rel) => {
            let store = DiskStore::from_conn(conn).ok_or(ReadRefusal::NoFolder)?;
            store.read_window(id, rel, row.bytes, offset, want)?
        }
        None if want == 0 || offset >= total => Vec::new(),
        None => {
            // `data` is never selected above: asking for it here would copy the whole
            // row to answer one window, which is the thing this function exists to avoid.
            let take = (want.min(total - offset)) as usize;
            let mut blob = conn
                .blob_open(rusqlite::MAIN_DB, "media", "data", id, true)
                .map_err(|_| ReadRefusal::NoSuchRow)?;
            blob.seek(std::io::SeekFrom::Start(offset))
                .map_err(|_| ReadRefusal::NoSuchRow)?;
            let mut buf = vec![0u8; take];
            blob.read_exact(&mut buf)
                .map_err(|_| ReadRefusal::NoSuchRow)?;
            buf
        }
    };
    Ok(MediaRange {
        mime: row.mime,
        total,
        offset,
        bytes,
    })
}

/// How many media rows the item holds - tile included, so this is what the
/// vault *stores*, not what the strip shows (#62 reports and tests).
pub fn media_count(conn: &Connection, item_id: &str) -> usize {
    let rows = conn
        .query_row(
            "SELECT count(*) FROM media WHERE item_id = ?1",
            params![item_id],
            |r| r.get::<_, i64>(0),
        )
        .unwrap_or(0);
    usize::try_from(rows).unwrap_or(0)
}

/// Byte fixtures shared by this crate's tests (#76: the v10 migration test in
/// `db.rs` needs the same real gif / real PNG the fact readers are tested with,
/// and two different fixtures for one container is how a migration test starts
/// lying). Real files where a real file matters, hand-built block tables where
/// the *walk* is what is under test.
#[cfg(test)]
pub mod fixtures {
    use super::Cursor;

    /// 8x8 solid PNG used by several tests.
    pub fn sample_png() -> Vec<u8> {
        let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([10, 200, 30, 255]),
        ));
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
            .unwrap();
        buf
    }

    /// A real gif written by `image`'s own encoder, with `n` frames.
    pub fn gif_with_frames(n: u8) -> Vec<u8> {
        let mut buf = Cursor::new(Vec::new());
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut buf);
            let frames: Vec<image::Frame> = (0..n)
                .map(|i| {
                    // deliberately different colours: the gif encoder drops a
                    // frame that quantizes to the last one, and a fixture that
                    // quietly becomes one frame would test nothing
                    let shade = (u16::from(i) * 120) as u8;
                    image::Frame::new(image::RgbaImage::from_pixel(
                        4,
                        4,
                        image::Rgba([shade, 50, 90, 255]),
                    ))
                })
                .collect();
            enc.encode_frames(frames).unwrap();
            drop(enc);
        }
        buf.into_inner()
    }

    /// N image descriptors in a real GIF block structure, written by hand. The
    /// LZW payloads are placeholders — this fixture proves the block **walk**
    /// (where one block ends and the next starts), which the encoder-produced
    /// file above cannot pin on its own.
    pub fn gif_with_descriptors(n: u8) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&[4, 0, 4, 0, 0x80, 0, 0]); // 4x4, 2-entry global colour table
        out.extend_from_slice(&[10, 50, 90, 0, 0, 0]);
        for _ in 0..n {
            // graphic control extension: introducer, label, one sub-block of
            // four bytes, and the block terminator a real GIF always writes
            out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x00, 0x0A, 0x00, 0x00, 0x00]);
            out.push(0x2C); // image descriptor
            out.extend_from_slice(&[0, 0, 0, 0, 4, 0, 4, 0, 0x00]);
            out.push(2); // LZW minimum code size
            out.push(3); // one data sub-block
            out.extend_from_slice(&[0x44, 0x04, 0x00]);
            out.push(0); // end of sub-blocks
        }
        out.push(0x3B); // trailer
        out
    }

    /// A PNG chunk spliced into a real PNG after IHDR — which is exactly how a
    /// PNG says it is animated (`acTL`), and the reader walks the chunk table,
    /// it does not decode a frame.
    pub fn png_with_chunk(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = sample_png();
        let at = 8 + 8 + 13 + 4; // signature + IHDR header/len + data + CRC
        let mut chunk = Vec::new();
        chunk.extend_from_slice(&(body.len() as u32).to_be_bytes());
        chunk.extend_from_slice(kind);
        chunk.extend_from_slice(body);
        chunk.extend_from_slice(&[0, 0, 0, 0]); // the reader never checks the CRC
        out.splice(at..at, chunk);
        out
    }

    /// A RIFF/WEBP container holding exactly these chunks.
    pub fn webp(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for (kind, data) in chunks {
            body.extend_from_slice(*kind);
            body.extend_from_slice(&(data.len() as u32).to_le_bytes());
            body.extend_from_slice(data);
            if data.len() % 2 == 1 {
                body.push(0); // RIFF chunks are padded to an even length
            }
        }
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&((body.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(&body);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixtures::{
        gif_with_descriptors, gif_with_frames, png_with_chunk, sample_png, webp,
    };
    use super::*;
    use crate::facts::fixtures::{bmp_still, ico_entries, jpeg_still, tiff_pages};

    /// PNG-headed bytes that differ by one byte, for tests that need several
    /// *distinct* originals on one item (#62). They are only ever sniffed and
    /// stored, never decoded, so the payload stays synthetic.
    fn fake_png(tag: u8) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n".to_vec();
        b.extend_from_slice(&[tag; 24]);
        b
    }

    /// One item row, inserted the way every test here does it.
    fn insert_post(conn: &Connection, id: &str) {
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'post','t','0','0')",
            [id],
        )
        .unwrap();
    }

    #[test]
    fn mime_detection() {
        assert_eq!(detect_mime(&sample_png()), Some("image/png"));
        assert_eq!(detect_mime(b"GIF89a..."), Some("image/gif"));
        assert_eq!(detect_mime(b"not an image"), None);
        // #50: a real JPEG body (the 403 error page rule34's CDN hands out when
        // it does not like the User-Agent must never be stored as an image)
        assert_eq!(
            detect_mime(b"\xff\xd8\xff\xe0\x00\x10JFIF"),
            Some("image/jpeg")
        );
        assert_eq!(
            detect_mime(b"<html><body>Access denied</body></html>"),
            None
        );
    }

    /// #76 rulings A: animation is read from the container's own chunk table,
    /// so it is a fact from the file for gif, APNG and animated WebP — and an
    /// admitted unknown for everything else.
    #[test]
    fn animation_comes_from_the_container_chunks() {
        let one = gif_with_frames(1);
        let two = gif_with_frames(2);
        assert_eq!(detect_mime(&one), Some("image/gif"), "the fixture is a gif");
        assert!(
            image::load_from_memory(&two).is_ok(),
            "the two-frame fixture is a decodable file, not parser-shaped bytes"
        );
        assert_eq!(is_animated(&one), Some(false));
        assert_eq!(is_animated(&two), Some(true));
        // a hand-built block table pins the walk itself: extensions, colour
        // tables and data sub-blocks all have to be stepped over correctly
        assert_eq!(is_animated(&gif_with_descriptors(3)), Some(true));
        assert_eq!(is_animated(&gif_with_descriptors(1)), Some(false));
        assert_eq!(is_animated(&sample_png()), Some(false));
        assert_eq!(
            is_animated(&png_with_chunk(b"acTL", &[0, 0, 0, 3, 0, 0, 0, 1])),
            Some(true)
        );
        assert_eq!(
            is_animated(&webp(&[(b"VP8X", &[0x10, 0, 0, 0, 9, 0, 0, 9, 0, 0])])),
            Some(false)
        );
        assert_eq!(
            is_animated(&webp(&[
                (b"VP8X", &[0x12, 0, 0, 0, 9, 0, 0, 9, 0, 0]),
                (b"ANIM", &[0, 0, 0, 0, 2, 0]),
                (b"ANMF", &[0, 0, 0, 0, 1, 0, 1, 0, 0, 0]),
            ])),
            Some(true)
        );
        // not guessed: a motion-picture container is not probed here
        assert_eq!(is_animated(b"\x00\x00\x00\x18ftypisom\0\0\0\0"), None);
        // a truncated container is unknown, not "not animated"
        assert_eq!(is_animated(b"GIF89a"), None);
        assert_eq!(is_animated(b"\x89PNG\r\n\x1a\n\x05"), None);
        assert_eq!(is_animated(b"RIFFxxWEBP"), None);
    }

    /// #76 S7 should-fix: a format with **no animation mechanism at all** answers
    /// `Some(false)` instead of the old `None`. `None` meant "nobody could ask", so a
    /// stored jpeg kept `animated = NULL` forever, answered neither `type:image` nor
    /// `-type:gif`, and was shown to the operator as *Not measured yet* — a file that
    /// had been read being reported as a file nobody read. The evidence for these is
    /// the container itself, which is the same evidence a png with no `acTL` is
    /// already accepted on.
    #[test]
    fn a_container_that_cannot_animate_says_so() {
        let jpg = jpeg_still();
        assert_eq!(
            detect_mime(&jpg),
            Some("image/jpeg"),
            "the fixture is a jpeg"
        );
        assert!(
            image::load_from_memory(&jpg).is_ok(),
            "a real encoder's file, not magic bytes in a void"
        );
        assert_eq!(is_animated(&jpg), Some(false));
        let bmp = bmp_still();
        assert_eq!(detect_mime(&bmp), Some("image/bmp"), "the fixture is a bmp");
        assert_eq!(is_animated(&bmp), Some(false));
        // The magic is the whole answer for a format with no frame to count, so a
        // header-only file answers too. This is a different claim from a truncated
        // gif above, whose frame table ran out and stays `None`.
        assert_eq!(is_animated(b"\xff\xd8\xff\xe0\x00\x10JFIF"), Some(false));
        assert_eq!(is_animated(b"BM\x36\x00\x00\x00"), Some(false));
        // Counted containers: one page is a still, several is not one still picture,
        // and this reader refuses to decide what a page means for `type:gif`.
        assert_eq!(is_animated(&tiff_pages(1)), Some(false));
        assert_eq!(is_animated(&tiff_pages(3)), None);
        assert_eq!(is_animated(&big_endian_tiff()), Some(false));
        assert_eq!(is_animated(&ico_entries(1)), Some(false));
        assert_eq!(is_animated(&ico_entries(4)), None);
        // `None` is unchanged for everything that genuinely cannot answer: magic this
        // reader does not know, a walk that runs out part-way, a different RIFF
        // container, and a video.
        assert_eq!(is_animated(b"<html>Access denied</html>"), None);
        assert_eq!(
            is_animated(b"\xff\xd8"),
            None,
            "two bytes is not a jpeg header"
        );
        assert_eq!(is_animated(&cut(&tiff_pages(1), 6)), None);
        assert_eq!(is_animated(&cut(&tiff_pages(2), 18)), None);
        assert_eq!(is_animated(&looping_tiff()), None);
        assert_eq!(is_animated(b"\x00\x00\x01\x00\x02\x00"), None);
        assert_eq!(is_animated(&cut(&ico_entries(1), 10)), None);
        assert_eq!(
            is_animated(b"\x00\x00\x02\x00\x01\x00"),
            None,
            "a .cur is not an .ico"
        );
        assert_eq!(is_animated(b"RIFF\x10\x00\x00\x00ACON"), None);
    }

    /// The one-page fixture in the other byte order (`MM\0*`), which the walk has to
    /// read big-endian to count at all.
    fn big_endian_tiff() -> Vec<u8> {
        let mut out = b"MM\x00\x2a".to_vec();
        out.extend_from_slice(&[0, 0, 0, 8]); // first IFD, big-endian
        out.extend_from_slice(&[0, 0]); // zero entries
        out.extend_from_slice(&[0, 0, 0, 0]); // and no next IFD
        out
    }

    /// A file whose only IFD points at **itself**: counting has to stop and say it
    /// cannot tell rather than spin, because this row is in a vault someone opens.
    fn looping_tiff() -> Vec<u8> {
        let mut out = b"II\x2a\x00".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes()); // next IFD = this one, forever
        out
    }

    /// Cut a container short, so the table it declares is no longer all there.
    fn cut(bytes: &[u8], len: usize) -> Vec<u8> {
        bytes[..len.min(bytes.len())].to_vec()
    }

    /// What one `full` row says about itself, read as a row rather than five positional
    /// gets. Named because a five-slot tuple is unreadable at the call site — the order of
    /// `probed_at` and `note` in a tuple is a fact about the call, not about the vault — and
    /// because clippy's `type_complexity` says the same thing about the type itself.
    #[derive(Debug)]
    struct StoredFacts {
        animated: Option<i64>,
        probed_at: Option<String>,
        width: Option<i64>,
        height: Option<i64>,
        probe_note: Option<String>,
    }

    /// The writer, not just the reader: the row a jpeg import writes carries the
    /// motion answer **on the day it is written**, stamped and with its pixels, so no
    /// later pass has to be told to go and ask. Before the fix this row landed with
    /// `animated = NULL` and `probed_at` set, which is the combination that stays mute
    /// forever — the stored pass only reads rows nobody has stamped.
    #[test]
    fn a_stored_jpeg_answers_motion_on_the_row_that_holds_it() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "j1");
        let jpg = jpeg_still();
        assert!(put_full_image(&conn, "j1", &jpg));
        let facts = conn
            .query_row(
                "SELECT animated, probed_at, width, height, probe_note FROM media
                 WHERE item_id = 'j1' AND kind = 'full'",
                [],
                |r| {
                    Ok(StoredFacts {
                        animated: r.get(0)?,
                        probed_at: r.get(1)?,
                        width: r.get(2)?,
                        height: r.get(3)?,
                        probe_note: r.get(4)?,
                    })
                },
            )
            .unwrap();
        assert_eq!(
            facts.animated,
            Some(0),
            "the container said it does not move"
        );
        assert!(facts.probed_at.is_some(), "and the row says somebody asked");
        assert_eq!(
            (facts.width, facts.height),
            (Some(8), Some(8)),
            "the same read gave its pixels"
        );
        assert_eq!(
            facts.probe_note, None,
            "a fact came back, so there is nothing to apologise for"
        );
    }

    /// v10 writes the original's own pixels and byte size on a `full` row, so a
    /// `width>` query measures the art instead of the 360 px tile (76-map §10).
    #[test]
    fn stored_facts_are_written_with_the_row() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "f1");
        let png = sample_png();
        assert!(put_full_image(&conn, "f1", &png));
        let (bytes, w, h, animated): (i64, Option<i64>, Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT bytes, width, height, animated FROM media WHERE item_id = 'f1' AND kind = 'full'",
                [],
                |r| Ok((r.get(0).unwrap(), r.get(1).unwrap(), r.get(2).unwrap(), r.get(3).unwrap())),
            )
            .unwrap();
        assert_eq!(bytes, png.len() as i64);
        assert_eq!((w, h), (Some(8), Some(8)));
        assert_eq!(animated, Some(0));

        // an animated original says so on the row that holds it
        insert_post(&conn, "f2");
        assert!(put_full_image(&conn, "f2", &gif_with_descriptors(2)));
        let (bytes, animated, mime): (i64, Option<i64>, String) = conn
            .query_row(
                "SELECT bytes, animated, mime FROM media WHERE item_id = 'f2' AND kind = 'full'",
                [],
                |r| Ok((r.get(0).unwrap(), r.get(1).unwrap(), r.get(2).unwrap())),
            )
            .unwrap();
        assert_eq!(animated, Some(1));
        assert_eq!(mime, "image/gif");
        assert!(bytes > 10);

        // a stored video knows its size but not yet its duration: the probe
        // (S7) fills that, and until then the fact is NULL, never a guess
        insert_post(&conn, "f3");
        let mp4 = b"\x00\x00\x00\x18ftypisom\0\0\x00\x00isom";
        assert!(put_video(&conn, "f3", "video/mp4", mp4));
        let (bytes, duration, animated): (i64, Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT bytes, duration_ms, animated FROM media WHERE item_id = 'f3' AND kind = 'video'",
                [],
                |r| Ok((r.get(0).unwrap(), r.get(1).unwrap(), r.get(2).unwrap())),
            )
            .unwrap();
        assert_eq!(bytes, mp4.len() as i64);
        assert_eq!(duration, None);
        assert_eq!(animated, None);

        // `probed_at` is the facts job's resume marker: a `full` row whose
        // container was just read is marked, so the job will not re-read it; a
        // video row is not, because the duration/dimension probe has not run.
        let probed: Option<String> = conn
            .query_row("SELECT probed_at FROM media WHERE kind = 'full'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(probed.is_some(), "put_full_image read this container");
        let probed: Option<String> = conn
            .query_row(
                "SELECT probed_at FROM media WHERE kind = 'video'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(probed, None, "nothing has probed the video yet");

        // a tile carries its own byte size and deliberately no animation fact:
        // a re-encoded tile says nothing about whether the original moved
        insert_post(&conn, "f4");
        assert!(put_thumbnail(&conn, "f4", &gif_with_frames(2)));
        let (bytes, animated): (i64, Option<i64>) = conn
            .query_row(
                "SELECT bytes, animated FROM media WHERE item_id = 'f4' AND kind = 'thumb'",
                [],
                |r| Ok((r.get(0).unwrap(), r.get(1).unwrap())),
            )
            .unwrap();
        assert!(bytes > 100);
        assert_eq!(animated, None);
    }

    #[test]
    fn dimensions_come_from_the_header_not_a_decode() {
        let (w, h) = image_dimensions(&sample_png()).unwrap();
        assert_eq!((w, h), (8, 8));
        // a PNG head with no IHDR body answers nothing, and the row stores NULL
        assert_eq!(image_dimensions(&fake_png(7)), None);
        assert_eq!(image_dimensions(b"not an image at all"), None);
    }

    /// #46: f95zone answers `image/avif` for a URL ending in `.jpg`. The type
    /// comes from the bytes, and the container brand keeps AVIF from reading as
    /// the MP4 that shares its ISO-BMFF wrapper.
    #[test]
    fn avif_is_detected_from_magic_bytes_not_the_name() {
        let avif = b"ftypavif";
        let mut body = vec![0u8, 0, 0, 0x18];
        body.extend_from_slice(avif);
        body.extend_from_slice(&[0; 24]);
        assert_eq!(detect_mime(&body), Some("image/avif"));
        assert_eq!(sniff_media(&body), Sniffed::Image("image/avif"));

        // same container, video brand → video, not image
        let mut mp4 = vec![0u8, 0, 0, 0x18];
        mp4.extend_from_slice(b"ftyp");
        mp4.extend_from_slice(b"isom");
        mp4.extend_from_slice(&[0; 24]);
        assert_eq!(detect_mime(&mp4), None);
        assert_eq!(sniff_media(&mp4), Sniffed::Video("video/mp4"));

        assert_eq!(detect_mime(b"\x00\x00\x00\x18ftypheic"), Some("image/heif"));
    }

    #[test]
    fn video_containers_sniff_from_magic_bytes() {
        assert_eq!(
            detect_video_mime(b"\x1a\x45\xdf\xa3\x01\x00\x00\x00\x00\x00\x00\x1fmatroska\x90"),
            Some("video/x-matroska")
        );
        assert_eq!(
            detect_video_mime(b"\x1a\x45\xdf\xa3\x01\x00\x00\x00\x00\x00\x00\x1fwebm\x90abc"),
            Some("video/webm")
        );
        assert_eq!(
            detect_video_mime(b"RIFF\x00\x00\x00\x00AVI LIST"),
            Some("video/x-msvideo")
        );
        assert_eq!(detect_video_mime(b"FLV\x01\x05\x00"), Some("video/x-flv"));
        assert_eq!(detect_video_mime(b"\x89PNG\r\n\x1a\n"), None);
        assert_eq!(
            sniff_media(b"RIFF\x00\x00\x00\x00AVI LIST"),
            Sniffed::Video("video/x-msvideo")
        );
        assert_eq!(sniff_media(b"whatever"), Sniffed::Unknown);
    }

    /// #46/#50: the mime we *record* for stored art is the sniffed one, so a
    /// `.jpg` URL that carries AVIF is filed as AVIF and the viewer is told.
    #[test]
    fn stored_type_is_recorded_from_the_bytes() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('m6','game','t','0','0')",
            [],
        )
        .unwrap();
        let mut avif = vec![0u8, 0, 0, 0x1c];
        avif.extend_from_slice(b"ftypavif");
        avif.extend_from_slice(&[0; 32]);
        assert!(put_full_image(&conn, "m6", &avif));
        let row = best_for(&conn, "m6").expect("full row stored");
        assert_eq!(row.kind, "full");
        assert_eq!(row.mime, "image/avif");
        assert_eq!(row.data, avif);
        // #52: this build CAN decode AVIF (dav1d is linked in), so these
        // synthetic bytes produce no thumbnail because the *decode* fails, not
        // because the format is unsupported. That distinction is what keeps the
        // job report honest: unsupported is a fact about the build, a failed
        // decode is a fact about these bytes.
        assert!(thumbnailable("image/avif"));
        assert!(!put_thumbnail(&conn, "m6", &avif));
        assert!(!thumbnailable("image/heif"), "HEIF is still out of reach");
        assert!(get_thumb(&conn, "m6").is_none());
        assert!(thumbnailable("image/jpeg"));
        // an HTML error page never becomes "art"
        assert!(!put_full_image(&conn, "m6", b"<html>Access denied</html>"));
    }

    /// #52: the dav1d-backed AVIF decoder is a claim this build has to keep
    /// honouring. `image` only exports this type with the `avif-native` feature,
    /// so the line below stops compiling the moment the feature is dropped -
    /// which would otherwise pass every other test here and quietly take
    /// thumbnails away from f95's art.
    #[test]
    fn the_avif_decoder_is_actually_linked_in() {
        let never: Option<image::codecs::avif::AvifDecoder<std::io::Cursor<Vec<u8>>>> = None;
        assert!(never.is_none(), "the type exists only when dav1d is linked");
    }

    /// A real AVIF made by this project (a deterministic gradient, not a photo
    /// somebody else owns): the grid must get a thumbnail out of it. Written by
    /// `ravif`, read back by dav1d, so it also guards the two codecs agreeing on
    /// the container.
    #[test]
    fn a_real_avif_gets_a_thumbnail() {
        let bytes = include_bytes!("fixtures/avif-tiny.avif");
        assert_eq!(detect_mime(bytes), Some("image/avif"));
        assert!(thumbnailable("image/avif"));
        let t = make_thumbnail(bytes).expect("dav1d should decode what we wrote");
        assert!(
            t.width <= THUMB_MAX && t.height <= THUMB_MAX,
            "the thumbnail must fit the grid budget"
        );
        assert!(
            t.bytes.starts_with(&[0xff, 0xd8]),
            "an opaque source thumbnails to jpeg"
        );
    }

    /// A `.mkv`-looking source carrying WebM bytes is recorded as WebM: the row's
    /// mime is what the viewer and the hash-pairing read back, so it must be the
    /// container the bytes actually are.
    #[test]
    fn video_rows_record_the_sniffed_container() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        for id in ["m7", "m8"] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'post','t','0','0')",
                [id],
            )
            .unwrap();
        }
        let webm = b"\x1a\x45\xdf\xa3\x01\x00\x00\x00\x00\x00\x00\x1fwebm\x90abc";
        assert!(put_video(&conn, "m7", "video/x-matroska", webm));
        assert_eq!(has_video(&conn, "m7").unwrap().0, "video/webm");
        // an unsniffable body keeps whatever the caller asserted
        assert!(put_video(&conn, "m8", "video/mp4", b"ftypmp42"));
        assert_eq!(has_video(&conn, "m8").unwrap().0, "video/mp4");
    }

    #[test]
    fn thumbnail_generation_and_roundtrip_in_db() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('m1','post','t','0','0')",
            [],
        )
        .unwrap();
        let png = sample_png();
        assert!(put_thumbnail(&conn, "m1", &png));
        assert!(put_full_image(&conn, "m1", &png));
        let (mime, bytes) = get_thumb(&conn, "m1").expect("thumb stored");
        assert_eq!(mime, "image/jpeg"); // opaque → jpeg
        assert!(!bytes.is_empty());
        let batch = thumbs_for(&conn, &["m1".to_string()]);
        assert_eq!(batch.len(), 1);
    }

    #[test]
    fn thumbnail_replaced_not_duplicated() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('m2','post','t','0','0')",
            [],
        )
        .unwrap();
        let png = sample_png();
        let _ = put_thumbnail(&conn, "m2", &png);
        let _ = put_thumbnail(&conn, "m2", &png);
        let count: i64 = conn
            .query_row(
                "SELECT count(*) FROM media WHERE item_id='m2' AND kind='thumb'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(count, 1);
    }

    /// #21: the viewer picks the best copy that exists.
    #[test]
    fn best_for_prefers_full_then_video_then_thumb() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        for id in ["m3", "m4", "m5"] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'post','t','0','0')",
                [id],
            )
            .unwrap();
        }
        // m3: thumb + full → full wins
        let png = sample_png();
        assert!(put_thumbnail(&conn, "m3", &png));
        assert!(put_full_image(&conn, "m3", &png));
        assert_eq!(best_for(&conn, "m3").unwrap().kind, "full");
        // m4: thumb + video → video wins
        assert!(put_thumbnail(&conn, "m4", &png));
        assert!(put_video(&conn, "m4", "video/mp4", b"ftypmp42"));
        assert_eq!(best_for(&conn, "m4").unwrap().kind, "video");
        // m5: thumb only → thumb
        assert!(put_thumbnail(&conn, "m5", &png));
        assert_eq!(best_for(&conn, "m5").unwrap().kind, "thumb");
        assert!(best_for(&conn, "m1").is_none());
    }

    /// #62: one page carries many pictures, so the strip must list every stored
    /// original in the order they arrived - and must not add the tile, which is
    /// a copy of one of them, as a second frame.
    #[test]
    fn every_original_is_its_own_frame_in_insertion_order() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "f1");
        let (a, b, c) = (fake_png(1), fake_png(2), fake_png(3));
        for bytes in [&a, &b, &c] {
            assert!(put_full_image(&conn, "f1", bytes));
        }
        assert!(put_thumbnail(&conn, "f1", &sample_png()));

        let frames = frames_for(&conn, "f1");
        assert_eq!(frames.len(), 3, "the tile is not a frame of its own");
        let kinds: Vec<&str> = frames.iter().map(|f| f.kind.as_str()).collect();
        assert!(
            kinds.iter().all(|k| *k == "full"),
            "the tile must not pose as a second frame: kinds={kinds:?}"
        );
        let ids: Vec<i64> = frames.iter().map(|f| f.id).collect();
        assert!(ids.windows(2).all(|w| w[0] < w[1]), "ids ascend: {ids:?}");
        let sizes: Vec<i64> = frames.iter().map(|f| f.size).collect();
        assert_eq!(
            sizes,
            vec![a.len() as i64, b.len() as i64, c.len() as i64],
            "sizes are the stored byte counts, in insertion order"
        );
        assert!(frames.iter().all(|f| f.mime == "image/png"));
        assert!(get_thumb(&conn, "f1").is_some(), "the grid keeps its tile");
        assert_eq!(media_count(&conn, "f1"), 4, "3 originals + the tile");
    }

    /// The back-compat guarantee for a vault written before #62: an item whose
    /// only media is the generated tile still has exactly one frame to show.
    #[test]
    fn a_tile_only_item_still_yields_its_tile() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "f2");
        assert!(put_thumbnail(&conn, "f2", &sample_png()));

        let frames = frames_for(&conn, "f2");
        assert_eq!(frames.len(), 1, "the tile is the item's one frame");
        assert_eq!(frames[0].kind, "thumb");
        let tile = bytes_for_id(&conn, frames[0].id).expect("the tile's bytes are there");
        assert_eq!(tile.kind, "thumb");
        assert_eq!(tile.data.len() as i64, frames[0].size);
        // an item with no media at all is empty, not a phantom frame
        assert!(frames_for(&conn, "never-seen").is_empty());
        assert_eq!(media_count(&conn, "never-seen"), 0);
    }

    /// #62: listing frames is cheap, the bytes come one at a time by row id.
    /// Exact bytes, and an id that is not in this vault is a miss, not a panic.
    #[test]
    fn frame_bytes_come_back_exact_by_row_id() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "f3");
        let png = fake_png(7);
        assert!(put_full_image(&conn, "f3", &png));
        assert!(put_video(&conn, "f3", "video/mp4", b"ftypmp42"));

        let frames = frames_for(&conn, "f3");
        assert_eq!(frames.len(), 2, "a video row is just another frame kind");
        assert_eq!(frames[1].kind, "video");
        let full = bytes_for_id(&conn, frames[0].id).expect("frame 0");
        assert_eq!(full.kind, "full");
        assert_eq!(full.mime, "image/png");
        assert_eq!(full.data, png, "the bytes are what we stored");
        let movie = bytes_for_id(&conn, frames[1].id).expect("frame 1");
        assert_eq!(movie.mime, "video/mp4");
        assert_eq!(movie.data, b"ftypmp42".to_vec());
        assert!(
            bytes_for_id(&conn, 999_999).is_none(),
            "no such row in this vault"
        );
    }

    /// Content-hash dedup predates #62 and has to survive it: the same bytes
    /// fetched twice for one item are one frame, not two in the strip.
    #[test]
    fn identical_bytes_are_one_frame_not_two() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "f4");
        let png = fake_png(9);
        assert!(put_full_image(&conn, "f4", &png));
        assert!(put_full_image(&conn, "f4", &png));
        assert_eq!(media_count(&conn, "f4"), 1, "one row for identical bytes");
        let frames = frames_for(&conn, "f4");
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].kind, "full");
        assert_eq!(frames[0].size, png.len() as i64);
    }

    /// Deterministic byte pattern for the range tests (#79): every position is
    /// derivable from its index, so a window can be checked against the slice it
    /// should be without holding two copies of the file in the test.
    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i % 251) as u8).collect()
    }

    /// The video row every range test reads, with its row id.
    fn video_row(conn: &Connection, item: &str, len: usize) -> (i64, Vec<u8>) {
        insert_post(conn, item);
        let body = pattern(len);
        assert!(put_video(conn, item, "video/mp4", &body));
        let frames = frames_for(conn, item);
        assert_eq!(frames.len(), 1, "one video row");
        (frames[0].id, body)
    }

    /// #79's cheap question: the viewer asks a video row's size and mime before it
    /// decides anything, and the old path read the whole BLOB to learn them (and
    /// then refused the row it had just copied). This pins that `meta_by_id`
    /// answers from the row header - the same numbers the range read carries -
    /// without a window at all, and misses cleanly on an id that is not there.
    #[test]
    fn meta_by_id_answers_the_row_header_without_the_bytes() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let (id, body) = video_row(&conn, "r1m", 9_000);

        let meta = meta_by_id(&conn, id).expect("the row header is there");
        assert_eq!(meta.kind, "video");
        assert_eq!(meta.mime, "video/mp4");
        assert_eq!(meta.size, 9_000, "the size the range read agrees with");
        let range = bytes_range(&conn, id, 0, 0).expect("the same row, by window");
        assert_eq!(meta.size as u64, range.total, "no two answers disagree");
        assert_eq!(meta.mime, range.mime);
        assert_eq!(body.len(), 9_000);

        assert!(
            meta_by_id(&conn, 999_999).is_none(),
            "the same miss bytes_range reports for an absent row"
        );
    }

    /// #79 step 1, the read that range-served playback stands on. The window has to
    /// come back exactly, a window near the end has to be **short rather than
    /// padded**, and the whole-file case has to agree with the whole-file read that
    /// already existed - two reads disagreeing about what a row holds is how a
    /// player ends up seeking into garbage.
    #[test]
    fn a_range_read_returns_exactly_the_window_it_was_asked_for() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let (id, body) = video_row(&conn, "r1", 9_000);

        let head = bytes_range(&conn, id, 0, 1_000).expect("the row is there");
        assert_eq!(head.total, 9_000, "the row's real size, for Content-Range");
        assert_eq!(head.mime, "video/mp4", "the mime travels with the window");
        assert_eq!(head.bytes, &body[..1_000], "the first window, exact");

        let mid = bytes_range(&conn, id, 4_000, 1_000).expect("a mid-file window");
        assert_eq!(
            mid.offset, 4_000,
            "the caller is told where the window starts"
        );
        assert_eq!(mid.bytes, &body[4_000..5_000], "a mid-file window, exact");

        let tail = bytes_range(&conn, id, 8_500, 1_000).expect("a tail window");
        assert_eq!(tail.bytes.len(), 500, "short, not padded out to 1000");
        assert_eq!(tail.bytes, &body[8_500..], "and what is left is exact");
        assert_eq!(
            tail.offset + tail.bytes.len() as u64,
            tail.total,
            "a caller can see this window reached the end of the row"
        );

        let whole = bytes_range(&conn, id, 0, 9_000).expect("the whole row as one window");
        assert_eq!(
            whole.bytes,
            bytes_for_id(&conn, id).expect("the row").data,
            "the two reads cannot disagree about what the row holds"
        );
    }

    /// The two failure cases stay separate, because a delivery layer has to answer
    /// them differently: a row that is not in this vault and a row whose requested
    /// window starts past its end. Collapsing the second into the first is how a
    /// player gets a 404 for a file that exists and then refuses to seek.
    #[test]
    fn a_missing_row_is_none_and_a_window_past_the_end_is_an_empty_window() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let (id, _) = video_row(&conn, "r2", 2_000);

        assert!(
            bytes_range(&conn, 999_999, 0, 100).is_none(),
            "no such row in this vault - the same miss bytes_for_id reports"
        );

        let at_end = bytes_range(&conn, id, 2_000, 100).expect("the row is there");
        assert!(at_end.bytes.is_empty(), "offset == total reads nothing");
        assert_eq!(at_end.total, 2_000, "and it still reports the row's size");

        let past = bytes_range(&conn, id, 5_000, 100).expect("the row is there");
        assert!(past.bytes.is_empty(), "offset past the end reads nothing");
        assert_eq!(past.total, 2_000);

        let zero = bytes_range(&conn, id, 10, 0).expect("the row is there");
        assert!(
            zero.bytes.is_empty(),
            "a zero-length window reads nothing and is not an error"
        );
        assert_eq!(zero.total, 2_000);
    }

    /// `RANGE_CHUNK` is a transport chunk, so it has to be harmless: asking for more
    /// than one chunk returns exactly one chunk, the next call starts where that one
    /// ended, and the two windows joined are the file - no byte lost, none doubled.
    #[test]
    fn one_window_is_capped_at_the_chunk_and_the_next_window_starts_where_it_ended() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let len = RANGE_CHUNK as usize + 1_000_000;
        let (id, body) = video_row(&conn, "r3", len);

        // The shape a careless caller makes: "give me everything". This must answer
        // with a chunk, not with an allocation the size of the file.
        let first = bytes_range(&conn, id, 0, u64::MAX).expect("the first window");
        assert_eq!(
            first.bytes.len() as u64,
            RANGE_CHUNK,
            "capped at the chunk, which is what the constant is for"
        );
        assert_eq!(first.total, len as u64, "and the size is still honest");

        let second = bytes_range(&conn, id, RANGE_CHUNK, u64::MAX).expect("the second window");
        assert_eq!(second.bytes.len(), 1_000_000, "the rest of the row");
        assert_eq!(second.total, len as u64);

        let mut joined = first.bytes;
        joined.extend_from_slice(&second.bytes);
        assert_eq!(joined.len(), len, "no byte lost between the two windows");
        assert_eq!(joined, body, "and none doubled or shifted at the seam");
    }

    /// The claim #79's design rests on, measured rather than asserted: reading a
    /// window costs roughly the window, not the row.
    ///
    /// **What this does not measure, and the reason it is `#[ignore]`d:** it runs on
    /// in-memory, unencrypted SQLite, so it says nothing about what SQLCipher costs
    /// per page on a real opened vault, and nothing at all about a webview, a
    /// protocol handler or a media element. Those are #79's transport, and they need
    /// a probe against the real artifact. What it does establish is the part this
    /// crate is responsible for - that `substr` over a BLOB does the window's work
    /// and not the row's - so the design decision is not standing on an assumption.
    #[test]
    #[ignore = "cost measurement, not an assertion: cargo test -p goon-core media_range_cost -- --ignored --nocapture"]
    fn a_window_costs_the_window_and_not_the_row() {
        use std::time::Instant;
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let len = 64 * 1024 * 1024usize;
        let (id, body) = video_row(&conn, "r4", len);

        let t = Instant::now();
        let whole = bytes_for_id(&conn, id).expect("the row");
        let whole_ms = t.elapsed().as_millis();
        assert_eq!(whole.data.len(), len);

        // A player's first seconds: a handful of sequential megabyte windows.
        let t = Instant::now();
        let mut got = 0usize;
        for i in 0..8u64 {
            let w = bytes_range(&conn, id, i * 1024 * 1024, 1024 * 1024).expect("a window");
            got += w.bytes.len();
        }
        let seq_ms = t.elapsed().as_millis();
        assert_eq!(got, 8 * 1024 * 1024, "eight megabytes, eight windows");

        // And a seek: one window at the very end, which the old read would have
        // answered by copying the whole file for the last megabyte.
        let t = Instant::now();
        let seek = bytes_range(&conn, id, (len - 1_048_576) as u64, 1_048_576).expect("tail");
        let seek_ms = t.elapsed().as_millis();
        assert_eq!(seek.bytes, &body[len - 1_048_576..], "and it is exact");

        println!(
            "range cost, {} MiB row, in-memory unencrypted SQLite: whole read {whole_ms} ms \
             ({} MiB copied); 8 x 1 MiB windows {seq_ms} ms (8 MiB copied); \
             1 MiB window at the end of the row {seek_ms} ms",
            len / (1024 * 1024),
            whole.data.len() / (1024 * 1024),
        );
    }

    /// The SQL route to a window, kept **only** as the thing the cost measurement
    /// compares against. It is not a shipped path and it should not become one:
    /// reaching an offset with `substr` walks the BLOB's overflow chain from the
    /// beginning, which is what `a_windows_read_costs_the_window_only_if_the_api_reaches_the_offset_directly`
    /// measures. If #79's handler ever wants a SELECT, this is the number to beat.
    #[allow(dead_code)]
    fn substr_range(
        conn: &Connection,
        id: i64,
        offset: u64,
        len: u64,
    ) -> Option<(String, u64, Vec<u8>)> {
        let want = len.min(RANGE_CHUNK);
        conn.query_row(
            "SELECT mime, IFNULL(length(data), 0), IFNULL(substr(data, ?2, ?3), x'')
             FROM media WHERE id = ?1",
            params![
                id,
                offset.saturating_add(1),
                i64::try_from(want).unwrap_or(i64::MAX)
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    u64::try_from(r.get::<_, i64>(1)?).unwrap_or(0),
                    r.get::<_, Vec<u8>>(2)?,
                ))
            },
        )
        .ok()
    }

    /// SQLite's positioned read addresses a row through a C `int`, so one row stops
    /// being reachable at 2 GiB - 1. Every ceiling this crate sets has to stay behind
    /// that wall, or the day a ceiling moves, range delivery starts failing on the
    /// largest files first - the class of bug where the biggest item in someone's
    /// library is the one that breaks. Measured against the constants rather than a
    /// 2 GiB fixture, because the constants are what move.
    ///
    /// The other ceiling in the system, `STORE_CAP` for a stored video, lives in the
    /// desktop crate and is guarded there (`crate::tests`), since this crate cannot
    /// depend upward on it.
    #[test]
    fn the_addressing_wall_is_behind_every_ceiling_we_set() {
        assert!(
            (MAX_MEDIA_BYTES as u64) < RANGE_ADDRESS_LIMIT,
            "MAX_MEDIA_BYTES {} MiB has to stay under the {} MiB SQLite blob addressing wall",
            MAX_MEDIA_BYTES / (1024 * 1024),
            RANGE_ADDRESS_LIMIT / (1024 * 1024),
        );
        // A const check, not a runtime one: these two are constants, so clippy would
        // rather the compiler answer it (and the guard is the same either way).
        const _: () = assert!(
            RANGE_CHUNK < RANGE_ADDRESS_LIMIT,
            "one window has to fit inside the addressable range on its own"
        );
    }

    /// The measurement #79's whole design turns on, and it is **not** the one the
    /// design assumed. A video player asks for byte windows, so the question is not
    /// "can we read a window" but "what does a window cost when the row is a SQLite
    /// BLOB" - and a BLOB bigger than one page is an **overflow chain**, a linked
    /// list with no index into it. Reaching offset 50 MiB may mean walking every
    /// page before it, which would make a ranged read cost the whole file every time
    /// and make a seek loop quadratic.
    ///
    /// Both ways of reading a window are measured, because they are not the same code
    /// path: SQL's `substr(data, off, len)` (a fresh statement each call) and SQLite's
    /// incremental blob I/O (one handle for the row, then a read positioned at an
    /// offset - the API whose whole reason to exist is reaching an offset cheaply).
    /// Sequential and random orders are measured separately, because a player does
    /// both: one download from the top, then a click on the scrubber.
    ///
    /// **What this does not measure:** it is in-memory and unencrypted, so every
    /// figure here is page-cache-warm and says nothing about SQLCipher's per-page
    /// decrypt or about a cold vault on a real disk. Both have to be measured against
    /// the artifact (#79's transport probe), and a per-page cost would multiply these
    /// numbers, not forgive them.
    #[test]
    #[ignore = "cost measurement, not an assertion: cargo test -p goon-core a_windows_read_costs -- --ignored --nocapture"]
    fn a_windows_read_costs_the_window_only_if_the_api_reaches_the_offset_directly() {
        use std::time::Instant;

        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let mb = 1024u64 * 1024;
        let len = 64usize * 1024 * 1024;
        let (id, body) = video_row(&conn, "r5", len);

        // The baseline a ranged server has to beat: one whole-row read.
        let t = Instant::now();
        let whole = bytes_for_id(&conn, id).expect("the row");
        let whole_ms = t.elapsed().as_millis();
        assert_eq!(whole.data.len(), len);

        // The SQL route, in the same two orders: eight windows from the top, then
        // eight spread over the row the way scrubbing a timeline does it.
        let t = Instant::now();
        for i in 0..8u64 {
            let (_, total, bytes) = substr_range(&conn, id, i * mb, mb).expect("substr window");
            assert_eq!(total, len as u64, "substr reports the row's size too");
            assert_eq!(
                bytes,
                body[i as usize * mb as usize..(i as usize + 1) * mb as usize]
            );
        }
        let substr_seq_ms = t.elapsed().as_millis();

        let t = Instant::now();
        for i in 0..8u64 {
            let off = (i * 7 + 3) % 8 * (len as u64 / 8);
            let (_, _, bytes) = substr_range(&conn, id, off, mb).expect("substr window");
            assert_eq!(bytes, body[off as usize..off as usize + mb as usize]);
        }
        let substr_rand_ms = t.elapsed().as_millis();

        // The shipped route, same two orders. Every `bytes_range` call opens its own
        // blob handle, because that is the shape a request handler has to work in - no
        // session keeps a handle open across requests - so the handle cost is inside
        // these numbers instead of hidden behind a long-lived one.
        let t = Instant::now();
        for i in 0..8u64 {
            let w = bytes_range(&conn, id, i * mb, mb).expect("window");
            assert_eq!(w.total, len as u64);
            assert_eq!(
                w.bytes,
                body[i as usize * mb as usize..(i as usize + 1) * mb as usize]
            );
        }
        let positioned_seq_ms = t.elapsed().as_millis();

        let t = Instant::now();
        for i in 0..8u64 {
            let off = (i * 7 + 3) % 8 * (len as u64 / 8);
            let w = bytes_range(&conn, id, off, mb).expect("window");
            assert_eq!(w.bytes, body[off as usize..off as usize + mb as usize]);
        }
        let positioned_rand_ms = t.elapsed().as_millis();

        println!(
            "8 x 1 MiB windows of a 64 MiB row, page-cache warm, in-memory unencrypted: \
             whole-row read {whole_ms} ms | substr sequential {substr_seq_ms} ms | substr \
             random {substr_rand_ms} ms | positioned read (bytes_range) sequential \
             {positioned_seq_ms} ms | positioned read random {positioned_rand_ms} ms"
        );

        // The comparison is the reason the shipped path is the path it is, so it is
        // asserted and not just printed: if some future change makes `bytes_range`
        // reach an offset the way `substr` does, this fails here instead of showing up
        // as a viewer that stalls on every seek. The margin is deliberately wide (4x
        // against a measured ~78x) because these are wall-clock figures.
        assert!(
            positioned_seq_ms * 4 < substr_seq_ms,
            "positioned reads were expected to be several times cheaper than the SQL \
             route and were not ({positioned_seq_ms} ms against {substr_seq_ms} ms): \
             range delivery is back to walking the row's overflow chain per request"
        );
    }

    /// #46 (2026 shape): e-hentai delivers its previews as **one sheet plus CSS
    /// offsets**, so the picture has to be cut out here. A crop that clamped, or
    /// read the offsets wrong, would be shown to the user as if it were the art —
    /// so the exact colour of each crop is checked, and a box that does not fit
    /// the sheet is refused instead of quietly moved inside it.
    #[test]
    fn a_sprite_sheet_is_cut_at_the_box_the_page_advertises() {
        use image::ImageEncoder as _;
        // 300x100, three 100x100 tiles in different colours: red, green, blue.
        let img = image::RgbImage::from_fn(300, 100, |x, _| {
            if x < 100 {
                image::Rgb([220, 10, 10])
            } else if x < 200 {
                image::Rgb([10, 200, 10])
            } else {
                image::Rgb([10, 10, 220])
            }
        });
        let mut sheet = Vec::new();
        image::codecs::png::PngEncoder::new(&mut sheet)
            .write_image(img.as_raw(), 300, 100, image::ExtendedColorType::Rgb8)
            .unwrap();

        // The gallery cover case: the sheet is exactly the advertised box.
        let cover = crop_tile(&sheet, 0, 0, 300, 100).expect("the whole sheet is one box");
        assert_eq!((cover.width, cover.height), (300, 100));
        assert_eq!(
            cover.mime, "image/jpeg",
            "an opaque tile comes back as jpeg"
        );

        // And the grid case: the same sheet cut at the offsets the page names.
        let second = crop_tile(&sheet, 100, 0, 100, 100).expect("the second tile");
        assert_eq!((second.width, second.height), (100, 100));
        let decoded = image::load_from_memory(&second.bytes)
            .expect("the crop must be a real picture")
            .to_rgb8();
        let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
        for p in decoded.pixels() {
            r += u64::from(p[0]);
            g += u64::from(p[1]);
            b += u64::from(p[2]);
        }
        assert!(
            g > r && g > b,
            "the box at x=100 is the green tile, got averages r={r} g={g} b={b}"
        );

        // Refusals, each with the reason in the message.
        // `.err()` rather than `expect_err()`: `Thumbnail` carries the bytes, so
        // it deliberately has no `Debug` and a failed unwrap would print them.
        let off = crop_tile(&sheet, 250, 0, 100, 100)
            .err()
            .expect("hangs off the right edge");
        assert!(
            off.contains("300x100"),
            "the sheet size must be in the reason: {off}"
        );
        assert!(
            crop_tile(&sheet, 0, 100, 10, 10).is_err(),
            "starts below the sheet"
        );
        assert!(crop_tile(&sheet, 0, 0, 0, 10).is_err(), "a zero-sized box");
        assert!(
            crop_tile(&sheet, 0, 0, 5000, 4000).is_err(),
            "an advertised box bigger than any sane tile is refused"
        );
        assert!(
            crop_tile(b"not a picture at all", 0, 0, 10, 10).is_err(),
            "an undecodable sheet says so"
        );
    }

    // ---------- #75: the two storage classes ----------
    //
    // The ruling, in the card's own words: bytes go in the vault, **and on disk** for
    // games and animated content over a size the user sets, in a folder the user picks.
    // Every test below owns one half of that sentence, including the four things the card
    // says must stay true.

    /// A scratch folder under `%TEMP%\goon-75-*`, made by the test that names it and
    /// removed by that same test and nothing else (invariant 43). A guard rather than a
    /// `remove_dir_all` in the middle of a body, because a body that fails at an `assert!`
    /// would otherwise leave the folder behind — and a test that cannot fail twice cannot
    /// be checked for leaving anything behind at all.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("goon-75-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("scratch folder");
            Self(dir)
        }
        /// What the user types into the picker: the folder they chose. Not ours.
        fn picked(&self) -> String {
            self.0.display().to_string()
        }
        /// The one folder this application writes in.
        fn ours(&self) -> PathBuf {
            self.0.join(MEDIA_SUBFOLDER)
        }
        /// Every name in our folder, sorted. An empty answer is "leaves nothing behind"
        /// stated about the filesystem rather than about a row.
        fn names(&self) -> Vec<String> {
            let mut v: Vec<String> = match std::fs::read_dir(self.ours()) {
                Ok(rd) => rd
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect(),
                Err(_) => Vec::new(),
            };
            v.sort();
            v
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The feature on, at the smallest size the setting allows (1 MiB), so a fixture has
    /// to clear 1 MiB and nothing larger is needed anywhere in this block.
    fn spill_on(conn: &Connection, folder: &str) {
        crate::db::set_meta(conn, "media.folder", Some(folder)).unwrap();
        crate::db::set_meta(conn, "media.threshold_mb", Some("1")).unwrap();
    }

    /// A clip body over the threshold: a `ftyp`/`isom` header, which is what makes the
    /// sniffer call it a video, and a filler payload to the requested length. Not a
    /// recording of anything — the payload is a repeating pattern and nothing here decodes
    /// it. `facts::fixtures::ftyp()` cannot carry a payload this size, so the header is
    /// written here instead of bent to fit.
    fn big_clip(len: usize) -> Vec<u8> {
        let mut out = Vec::with_capacity(len);
        out.extend_from_slice(&[0u8, 0, 0, 0x20]);
        out.extend_from_slice(b"ftypisom");
        out.extend_from_slice(&[0u8; 12]);
        while out.len() < len {
            out.extend_from_slice(&[0xa7, 0x5c, 0x11, 0x9e]);
        }
        out.truncate(len);
        out
    }

    /// The same clip with its atoms in the front, so duration and pixel size are
    /// knowable: `ftyp` + `moov` from the container fixtures, then a body big enough to
    /// be filed in the folder.
    fn big_clip_with_atoms(len: usize) -> Vec<u8> {
        let mut out = crate::facts::fixtures::ftyp();
        out.extend_from_slice(&crate::facts::fixtures::moov(1000, 12_345, 640, 360));
        while out.len() < len {
            out.extend_from_slice(&[0x21u8; 64]);
        }
        out.truncate(len);
        out
    }

    /// A real, decodable, **uncompressible** still picture over the threshold: 1000x1000
    /// pixels written as a 24-bit BMP, which is a raw raster, so the file clears 1 MiB
    /// without a header trick and a still picture is what the ruling keeps in the vault at
    /// any size. A gradient, not a photograph of anything.
    fn big_photo() -> Vec<u8> {
        let mut img = image::RgbImage::from_pixel(1000, 1000, image::Rgb([12, 34, 56]));
        for (i, p) in img.pixels_mut().enumerate() {
            let s = ((i as u64 * 7) % 251) as u8;
            p.0 = [s, s / 2, 255 - s];
        }
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Bmp)
            .unwrap();
        assert!(
            buf.len() > 1024 * 1024,
            "the fixture has to clear the threshold or the test proves nothing"
        );
        buf
    }

    /// What one row says about where its bytes are, as three facts a test can name.
    fn where_it_lives(conn: &Connection, item: &str, kind: &str) -> (Option<String>, i64, i64) {
        conn.query_row(
            "SELECT path, length(data), IFNULL(bytes, length(data)) FROM media
             WHERE item_id = ?1 AND kind = ?2",
            params![item, kind],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    /// The whole rule at once: family **and** size, with the folder off, with the size
    /// unset, and with a size the settings cannot mean. Every arm here is an arm the
    /// ruling could have gone the other way on.
    #[test]
    fn the_size_and_the_family_decide_together() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        spill_on(&conn, "unused-until-a-write");
        let store = DiskStore::from_conn(&conn).expect("the settings make a store");
        assert_eq!(store.threshold(), 1024 * 1024, "1 MiB, as the setting says");
        let over = 1024 * 1024 + 1;

        assert_eq!(
            storage_class(Some(&store), "video", "video/mp4", None, over),
            StorageClass::File,
            "a game's clip over the size goes to the folder"
        );
        assert_eq!(
            storage_class(Some(&store), "video", "video/mp4", None, 1024 * 1024),
            StorageClass::Vault,
            "over the size, not at it"
        );
        assert_eq!(
            storage_class(Some(&store), "video", "video/mp4", None, 1_000_000),
            StorageClass::Vault,
            "a clip under the size stays in the vault"
        );
        assert_eq!(
            storage_class(Some(&store), "full", "image/gif", Some(true), over),
            StorageClass::File,
            "an animated original over the size goes to the folder"
        );
        assert_eq!(
            storage_class(Some(&store), "full", "video/webm", None, over),
            StorageClass::File,
            "a moving container is moving content whatever the probe said about frames"
        );
        assert_eq!(
            storage_class(Some(&store), "full", "image/png", Some(false), over * 64),
            StorageClass::Vault,
            "a still picture stays in the vault at any size"
        );
        assert_eq!(
            storage_class(Some(&store), "full", "image/gif", None, over * 64),
            StorageClass::Vault,
            "an unknown animation answer is an unknown, and stays where it has always been"
        );
        assert_eq!(
            storage_class(Some(&store), "thumb", "image/jpeg", Some(true), over * 64),
            StorageClass::Vault,
            "a generated thumbnail never goes to the folder"
        );
        assert_eq!(
            storage_class(None, "video", "video/mp4", None, 1 << 30),
            StorageClass::Vault,
            "no folder is the feature off, whatever the size"
        );
    }

    /// The settings half of #102: an empty folder is off, not "somewhere else", and a size
    /// the setting cannot mean is the printed default rather than "everything".
    #[test]
    fn an_unset_folder_is_off_and_an_unmeaningful_size_is_the_printed_default() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        assert!(
            DiskStore::from_conn(&conn).is_none(),
            "a vault nobody has set a folder for holds everything"
        );
        crate::db::set_meta(&conn, "media.folder", Some("   ")).unwrap();
        assert!(
            DiskStore::from_conn(&conn).is_none(),
            "a folder of spaces is a folder nobody picked"
        );
        crate::db::set_meta(&conn, "media.folder", Some("some_folder")).unwrap();
        let store = DiskStore::from_conn(&conn).expect("the folder is set");
        assert_eq!(
            store.threshold(),
            DEFAULT_SPILL_MB as u64 * 1024 * 1024,
            "no size set is the size Settings prints"
        );
        assert_eq!(
            store.dir().file_name().unwrap().to_string_lossy(),
            MEDIA_SUBFOLDER,
            "the app writes in a folder of its own inside the one the user picked"
        );
        for junk in ["0", "-4", "many"] {
            crate::db::set_meta(&conn, "media.threshold_mb", Some(junk)).unwrap();
            assert_eq!(
                DiskStore::from_conn(&conn).unwrap().threshold(),
                DEFAULT_SPILL_MB as u64 * 1024 * 1024,
                "`{junk}` cannot mean every row is a file"
            );
        }
        crate::db::set_meta(&conn, "media.threshold_mb", Some("5")).unwrap();
        assert_eq!(
            DiskStore::from_conn(&conn).unwrap().threshold(),
            5 * 1024 * 1024
        );
        crate::db::set_meta(&conn, "media.folder", None).unwrap();
        assert!(
            DiskStore::from_conn(&conn).is_none(),
            "clearing the folder in Settings turns the feature off again"
        );
    }

    /// The ruling's first sentence, in both directions: the file is the clip, whole, and
    /// the database holds a name and a size fact and nothing else. Every reader the app
    /// already has follows the class without knowing about it.
    #[test]
    fn a_clip_over_the_size_lands_in_the_folder_and_its_row_holds_only_a_name() {
        let s = Scratch::new("clip");
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "c1");
        spill_on(&conn, &s.picked());
        let body = big_clip(1_572_864);
        assert!(put_video(&conn, "c1", "video/mp4", &body));

        let hash = sha256_hex(&body);
        let rel = format!("{MEDIA_SUBFOLDER}/{hash}.mp4");
        let (path, data_len, size) = where_it_lives(&conn, "c1", "video");
        assert_eq!(
            path.as_deref(),
            Some(rel.as_str()),
            "the row holds a name inside our folder, not a path to anywhere"
        );
        assert_eq!(
            data_len, 0,
            "the database holds no copy of bytes that live in the folder"
        );
        assert_eq!(size, body.len() as i64, "and its size is the file's");

        let file = s.ours().join(format!("{hash}.mp4"));
        assert!(file.is_file(), "the clip is in our folder: {:?}", s.names());
        assert_eq!(std::fs::read(&file).unwrap(), body, "the file is the clip");
        assert_eq!(s.names(), vec![format!("{hash}.mp4")], "one file");

        assert_eq!(get_video_bytes(&conn, "c1").unwrap(), body);
        assert_eq!(has_video(&conn, "c1").unwrap().1, body.len() as i64);
        let frame = frames_for(&conn, "c1").remove(0);
        assert_eq!(frame.size, body.len() as i64, "the strip sizes it");
        assert_eq!(meta_by_id(&conn, frame.id).unwrap().size, body.len() as i64);
        assert_eq!(bytes_for_id(&conn, frame.id).expect("bytes").data, body);
        let w = bytes_range(&conn, frame.id, 1_000_000, 4_096).expect("a window");
        assert_eq!(w.total, body.len() as u64, "a window knows the whole size");
        assert_eq!(
            w.bytes,
            body[1_000_000..1_004_096],
            "and costs only the window"
        );
        assert_eq!(best_for(&conn, "c1").unwrap().data, body);
        let (rows, bytes) = disk_usage(&conn);
        assert_eq!(
            (rows, bytes),
            (1, body.len() as i64),
            "Settings counts what is out there"
        );
    }

    /// The ruling's second sentence: a still picture, and a thumbnail, keep today's
    /// vault-only behaviour at any size. Nothing is written to the folder at all.
    #[test]
    fn a_still_picture_and_a_thumbnail_never_land_in_the_folder() {
        let s = Scratch::new("still");
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "g1");
        spill_on(&conn, &s.picked());
        let photo = big_photo();
        assert!(put_full_image(&conn, "g1", &photo), "the still stores");
        assert!(
            put_thumbnail(&conn, "g1", &photo),
            "and its thumbnail stores"
        );
        let (path, data_len, size) = where_it_lives(&conn, "g1", "full");
        assert_eq!(path, None, "a still picture has no file to point at");
        assert_eq!(data_len, photo.len() as i64, "and its bytes are in the row");
        assert_eq!(size, photo.len() as i64);
        let (thumb_path, thumb_len, _) = where_it_lives(&conn, "g1", "thumb");
        assert_eq!(
            thumb_path, None,
            "a thumbnail is vault-only, whatever the item's class"
        );
        assert!(thumb_len > 0, "and it holds the tile the grid draws");
        assert!(
            s.names().is_empty(),
            "a still picture at any size writes nothing to the folder: {:?}",
            s.names()
        );
        // A clip of the same size **does** go out: the difference between these two rows
        // is the family, not the length, which is the whole of the ruling's second half.
        assert!(put_video(&conn, "g1", "video/mp4", &big_clip(photo.len())));
        assert_eq!(s.names().len(), 1, "one file, and it is the clip's");
        assert_eq!(
            where_it_lives(&conn, "g1", "full").0,
            None,
            "the still is still in the vault"
        );
        assert!(
            where_it_lives(&conn, "g1", "video").0.is_some(),
            "the clip is not"
        );
    }

    /// The card's second must-stay-true rule: nothing decrypted is ever written to that
    /// folder by any path that does not end in a row. Three ways a store can fail, and the
    /// sweep for the one case a store cannot close by itself — a process that died between
    /// the file and the row.
    #[test]
    fn a_refused_or_half_finished_store_leaves_nothing_in_the_folder() {
        let s = Scratch::new("refused");
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "r1");
        // A folder that cannot be created: the picked path runs through a plain file.
        let blocker = s.0.join("blocker");
        std::fs::write(&blocker, b"not a folder").unwrap();
        crate::db::set_meta(&conn, "media.folder", Some(&blocker.display().to_string())).unwrap();
        crate::db::set_meta(&conn, "media.threshold_mb", Some("1")).unwrap();
        let body = big_clip(1_572_864);
        assert!(
            put_video(&conn, "r1", "video/mp4", &body),
            "the store still answers"
        );
        let (path, data_len, _) = where_it_lives(&conn, "r1", "video");
        assert_eq!(
            path, None,
            "a folder that will not be made does not lose the row"
        );
        assert_eq!(
            data_len,
            body.len() as i64,
            "it keeps the bytes in the vault instead"
        );
        assert_eq!(
            get_video_bytes(&conn, "r1").unwrap(),
            body,
            "and still serves them"
        );
        assert!(
            std::fs::metadata(&blocker).unwrap().is_file(),
            "the refusal did not turn the blocker into a folder"
        );
        assert!(
            !s.ours().exists(),
            "and nothing was created on the way to that refusal"
        );

        // Now the folder is fine, on a fresh item, and the same bytes are asked for
        // twice: one file, and the second store does not touch it. (A fresh item
        // because the row the refusal left behind already holds these bytes, which is
        // its own rule, tested next.)
        insert_post(&conn, "r2");
        spill_on(&conn, &s.picked());
        assert!(put_video(&conn, "r2", "video/mp4", &body));
        let hash = sha256_hex(&body);
        assert_eq!(
            s.names(),
            vec![format!("{hash}.mp4")],
            "one file for one content hash"
        );
        let kept = std::fs::metadata(s.ours().join(format!("{hash}.mp4")))
            .unwrap()
            .len();
        assert!(put_video(&conn, "r2", "video/mp4", &body));
        assert_eq!(
            s.names(),
            vec![format!("{hash}.mp4")],
            "a repeat store writes nothing"
        );
        assert_eq!(
            std::fs::metadata(s.ours().join(format!("{hash}.mp4")))
                .unwrap()
                .len(),
            kept
        );
        // and the same bytes on the item that already holds them get no file either,
        // which is the vault's own dedup rule reaching the folder
        assert!(
            put_video(&conn, "r1", "video/mp4", &body),
            "the row that has them still answers"
        );
        assert_eq!(
            where_it_lives(&conn, "r1", "video").0,
            None,
            "and it stays a vault row"
        );
        assert_eq!(s.names().len(), 1, "one file, still");

        // The crash window: bytes that were written and a row that never arrived, plus a
        // `.part` left by a write that stopped half-way. Both are decrypted content that no
        // part of the vault can show, so neither is the app's to keep.
        let orphan = format!("{:064}", 7u128);
        std::fs::write(s.ours().join(format!("{orphan}.mp4")), &body).unwrap();
        std::fs::write(s.ours().join(format!("{hash}.mp4.part")), b"half a clip").unwrap();
        // Two things the sweep must not touch: the user's own file in the folder they
        // picked, and a file of theirs inside our subfolder whose name is not a hash.
        std::fs::write(s.0.join("my folder.txt"), b"the user's own").unwrap();
        std::fs::write(s.ours().join("readme.txt"), b"not ours either").unwrap();
        let store = DiskStore::from_conn(&conn).unwrap();
        assert_eq!(
            store.sweep_orphans(&conn),
            2,
            "the orphan and the half write"
        );
        assert_eq!(
            s.names(),
            vec![format!("{hash}.mp4"), "readme.txt".to_string()],
            "the row's file and the user's file are both still there"
        );
        assert!(
            s.0.join("my folder.txt").is_file(),
            "outside our folder nothing is touched"
        );
        assert_eq!(
            get_video_bytes(&conn, "r1").unwrap(),
            body,
            "and the kept file still reads"
        );
    }

    /// A file is shared by every row that names its content hash, exactly as the vault
    /// shares one row's content, so it goes with the **last** row that named it and not
    /// one row earlier. A merge counts as such a hand-over.
    #[test]
    fn a_file_goes_only_with_the_last_row_that_named_it() {
        let s = Scratch::new("shared");
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        for id in ["a1", "a2", "a3"] {
            insert_post(&conn, id);
        }
        spill_on(&conn, &s.picked());
        let body = big_clip(1_572_864);
        let hash = sha256_hex(&body);
        let file = s.ours().join(format!("{hash}.mp4"));
        assert!(put_video(&conn, "a1", "video/mp4", &body));
        assert!(put_video(&conn, "a2", "video/mp4", &body));
        assert!(file.is_file(), "two rows, one file");
        assert_eq!(s.names(), vec![format!("{hash}.mp4")]);

        crate::db::delete_item(&conn, "a1").unwrap();
        assert!(file.is_file(), "one row is gone, the other still names it");
        assert_eq!(get_video_bytes(&conn, "a2").unwrap(), body);
        assert_eq!(disk_usage(&conn).0, 1, "and the count says so");

        crate::db::delete_item(&conn, "a2").unwrap();
        assert!(!file.exists(), "the last row went, so the file goes");
        assert!(s.names().is_empty(), "{:?}", s.names());
        assert_eq!(disk_usage(&conn), (0, 0), "nothing is on disk any more");

        // The drop-the-clip path, and a merge, which moves a row from one item to another.
        assert!(put_video(&conn, "a3", "video/mp4", &body));
        assert!(file.is_file(), "stored again, same name");
        delete_video(&conn, "a3");
        assert!(!file.exists(), "dropping the clip drops the file");

        // The two items are gone (that was the point above), so they come back as new
        // items holding the same clip — and a row for an item that is not there is
        // refused by the foreign key, which is the store failing for a real reason.
        for id in ["a1", "a2"] {
            insert_post(&conn, id);
            assert!(
                put_video(&conn, id, "video/mp4", &body),
                "{id} gets its clip"
            );
        }
        assert!(file.is_file(), "two rows, one file again");
        crate::db::merge_items(&conn, "a1", "a2").unwrap();
        assert!(
            file.is_file(),
            "a merge does not orphan the file it did not copy"
        );
        assert_eq!(
            get_video_bytes(&conn, "a1").unwrap(),
            body,
            "and the kept item can read it"
        );
        assert_eq!(
            where_it_lives(&conn, "a1", "video").0.as_deref(),
            Some(format!("{MEDIA_SUBFOLDER}/{hash}.mp4").as_str()),
            "the kept row still names it by the same name"
        );
    }

    /// The card's third must-stay-true rule, on the read side: a file row whose file is
    /// gone says which of the reasons it is, and an empty body is never one of the
    /// answers. A row that answers empty is a 0-byte picture on the grid and a video that
    /// never starts, and the vault claiming it has content it does not have.
    #[test]
    fn a_file_that_is_not_there_names_itself_and_never_answers_empty() {
        let s = Scratch::new("missing");
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "m1");
        spill_on(&conn, &s.picked());
        let body = big_clip(1_572_864);
        let hash = sha256_hex(&body);
        assert!(put_video(&conn, "m1", "video/mp4", &body));
        // a thumbnail the item does hold, so `best_for` has somewhere to go
        assert!(put_thumbnail(&conn, "m1", &big_photo()));
        let id = conn
            .query_row(
                "SELECT id FROM media WHERE item_id = 'm1' AND kind = 'video'",
                [],
                |r| r.get::<_, i64>(0),
            )
            .unwrap();

        std::fs::remove_file(s.ours().join(format!("{hash}.mp4"))).unwrap();

        let why = get_video_bytes(&conn, "m1").expect_err("a file row with no file");
        assert!(
            why.to_string().contains(MEDIA_SUBFOLDER),
            "the refusal names the file it could not find: {why}"
        );
        match read_by_id(&conn, id).err().expect("the same refusal by id") {
            ReadRefusal::MissingFile { rel, .. } => assert!(rel.ends_with(".mp4"), "{rel}"),
            other => panic!("expected a missing file, got {other}"),
        }
        assert!(
            bytes_for_id(&conn, id).is_none(),
            "the plain read says nothing"
        );
        assert!(
            bytes_range(&conn, id, 0, 1024).is_none(),
            "nor does the window read"
        );
        assert!(
            matches!(
                window_by_id(&conn, id, 0, 1024).err(),
                Some(ReadRefusal::MissingFile { .. })
            ),
            "and the window read names it too"
        );
        assert_eq!(
            best_for(&conn, "m1").expect("the fallback").kind,
            "thumb",
            "an unreadable copy is not the best viewable copy"
        );
        assert_eq!(
            frames_for(&conn, "m1").len(),
            1,
            "the strip still lists the clip, and drops the tile because an original exists"
        );
        assert_eq!(
            frames_for(&conn, "m1")[0].size,
            body.len() as i64,
            "and it sizes the unreadable frame from the row's own fact, not from the file"
        );

        // The other refusal: the row is on disk and the folder is no longer set, which is
        // a different sentence from "the file is not there".
        crate::db::set_meta(&conn, "media.folder", None).unwrap();
        let why = get_video_bytes(&conn, "m1").expect_err("no folder, no read");
        assert!(why.to_string().contains("Settings"), "{why}");
        // A name the app could not have written is refused rather than opened.
        spill_on(&conn, &s.picked());
        conn.execute(
            "UPDATE media SET path = ?1 WHERE id = ?2",
            params!["goon-media/../../etc/hosts", id],
        )
        .unwrap();
        assert!(
            matches!(
                read_by_id(&conn, id).err(),
                Some(ReadRefusal::UnsafePath { .. })
            ),
            "a row cannot name a parent folder, a drive or anything else"
        );
    }

    /// The card's third must-stay-true rule, on the storage side: the database on its own
    /// leaks nothing viewable, because a file-class row holds no bytes. Checked against the
    /// file on disk, not against a query — a query is allowed to be told where the bytes
    /// are, the database file is not.
    #[test]
    fn the_database_on_its_own_holds_nothing_viewable_for_a_file_row() {
        let s = Scratch::new("leak");
        let body = big_clip(1_572_864);
        let db_path = s.0.join("vault.db");
        {
            let conn = Connection::open(&db_path).unwrap();
            crate::db::init_schema(&conn).unwrap();
            insert_post(&conn, "x1");
            spill_on(&conn, &s.picked());
            assert!(put_video(&conn, "x1", "video/mp4", &body));
        }
        let raw = std::fs::read(&db_path).unwrap();
        assert!(
            !raw.windows(8).any(|w| w == b"ftypisom"),
            "the container's own magic survives in the database file"
        );
        let block = &body[1_000_000..1_000_512];
        assert!(
            !raw.windows(block.len()).any(|w| w == block),
            "512 bytes from the middle of the clip survive in the database file"
        );
        assert!(
            s.ours()
                .join(format!("{}.mp4", sha256_hex(&body)))
                .is_file(),
            "the bytes do exist — they are just not in the database"
        );
        let conn = Connection::open(&db_path).unwrap();
        let (path, data_len, _) = where_it_lives(&conn, "x1", "video");
        assert!(path.is_some(), "the row names the file");
        assert_eq!(data_len, 0, "and holds no bytes to be read out of it");
    }

    /// A file row is measured **when it is written**, from the bytes in hand: the stored
    /// facts job reads atoms out of the row's BLOB inside SQLCipher, and a file row's BLOB
    /// is empty on purpose, so a job that walked these rows would stamp them read and
    /// leave `length>` answering at neither polarity for a clip whose duration is perfectly
    /// knowable (invariant 27).
    #[test]
    fn a_file_row_is_measured_when_it_is_written_and_never_un_measured_after() {
        let s = Scratch::new("facts");
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        insert_post(&conn, "f1");
        spill_on(&conn, &s.picked());
        let body = big_clip_with_atoms(1_572_864);
        assert!(put_video(&conn, "f1", "video/mp4", &body));
        let (duration, width, height, probed): (
            Option<i64>,
            Option<i64>,
            Option<i64>,
            Option<String>,
        ) = conn
            .query_row(
                "SELECT duration_ms, width, height, probed_at FROM media
                 WHERE item_id = 'f1' AND kind = 'video'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(
            duration,
            Some(12_345),
            "the atoms were read from the bytes in hand"
        );
        assert_eq!((width, height), (Some(640), Some(360)));
        assert!(
            probed.is_some(),
            "and the row says somebody asked, on the day it was written"
        );

        let scan = crate::db::refine_stored_facts(&conn, 10).unwrap();
        assert_eq!(
            scan.scanned, 0,
            "the stored-bytes job never reads a file row"
        );
        assert_eq!(
            scan.video, 0,
            "and never mistakes it for a vault row it has measured"
        );
        assert_eq!(
            conn.query_row(
                "SELECT duration_ms FROM media WHERE item_id = 'f1' AND kind = 'video'",
                [],
                |r| r.get::<_, Option<i64>>(0),
            )
            .unwrap(),
            Some(12_345),
            "the fact survives the pass that could not have read it"
        );

        // The same guard's other half, which no writer reaches today: `put_video` stamps
        // `probed_at` on every file row it writes, measured or not, so an **unmeasured**
        // file row is planted here rather than stored. That row is what a vault looks
        // like when its folder comes back from a copy, or when the row was written by
        // something that never measured anything. The job must still keep out: a file
        // row's `data` is an empty BLOB, so a pass over it reads nothing, answers
        // nothing, and stamps it read — a knowable duration turned permanently unknown.
        insert_post(&conn, "f2");
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes, path)
             VALUES ('f2', 'video', ?1, 'video/mp4', X'', 4096, ?2)",
            params!["e".repeat(64), format!("goon-media/{}.mp4", "e".repeat(64))],
        )
        .unwrap();
        let scan = crate::db::refine_stored_facts(&conn, 10).unwrap();
        assert_eq!(
            scan.scanned, 0,
            "a file row is out of this job even unmeasured"
        );
        assert_eq!(
            conn.query_row(
                "SELECT probed_at FROM media WHERE item_id = 'f2'",
                [],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap(),
            None,
            "and it stays unmeasured instead of being stamped from an empty BLOB"
        );
    }

    /// A row may only name a file this application could have written, and the store's own
    /// answer is that shape: the content hash, in our subfolder, with the extension the
    /// mime spells its files with. A name is chosen by the bytes, which is what makes it
    /// unable to collide with the user's files or to be a path.
    #[test]
    fn a_stored_name_is_a_hash_in_our_folder_and_nothing_else() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        spill_on(&conn, "some_folder");
        let store = DiskStore::from_conn(&conn).unwrap();
        let hash = "a".repeat(64);
        assert_eq!(
            DiskStore::rel_for(&hash, "video/mp4"),
            format!("goon-media/{hash}.mp4")
        );
        assert_eq!(
            DiskStore::rel_for(&hash, "application/octet-stream"),
            format!("goon-media/{hash}")
        );
        assert_eq!(
            DiskStore::name_for(&hash, "image/gif"),
            format!("{hash}.gif")
        );
        // the two shapes a row could hold that are not names
        for bad in [
            "goon-media/../../windows/win.ini",
            "goon-media//nested/deep.mp4",
            "other/notes.txt",
            "goon-media/readme.txt",
            "goon-media/short.mp4",
            "goon-media/AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA.mp4",
            "goon-media/deadbeef.mp4.part",
            "C:/some/path",
            "",
        ] {
            assert!(
                store.path_of(bad).is_none(),
                "`{bad}` is not a name this app writes, so it is not opened"
            );
        }
        assert!(store
            .path_of(&DiskStore::rel_for(&hash, "video/mp4"))
            .is_some());
    }
}
