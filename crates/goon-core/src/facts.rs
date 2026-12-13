//! #76 stage S7 / #78: what a **container says about itself**, read out of its own
//! atoms — no decoder, no FFmpeg, no guess.
//!
//! Three containers, because they are the whole of [`crate::query::VIDEO_EXTS`]:
//!
//! | extension | container | duration lives in | original pixels live in |
//! |---|---|---|---|
//! | `mp4`, `mov` | ISO base media file format | `moov` → `mvhd` (timescale + duration) | `moov` → `trak` → `tkhd` (16.16 fixed) |
//! | `webm`, `mkv` | EBML / Matroska | `Segment` → `Info` → `Duration` × `TimecodeScale` | `Tracks` → `TrackEntry` → `Video` → `PixelWidth`/`PixelHeight` |
//! | `avi` | RIFF AVI | `hdrl` → `strh` (`dwLength` frames at `dwRate`/`dwScale`) | `avih`'s `dwWidth`/`dwHeight` |
//!
//! Why a byte parser and not the OS decoder the plan first proposed (decision 5,
//! #78's table): a COM/Shell handler wants a **path**, which would mean writing
//! decrypted vault bytes to `%TEMP%` — forbidden by DEVELOPMENT §4. A buffer
//! parser reads the bytes the vault already holds, is testable against containers
//! the tests in this file build, and keeps D18's no-FFmpeg rule.
//!
//! **A missing atom is `None`, never 0.** A truncated read, a container whose
//! index sits past the bytes we were willing to read, and a file that is not a
//! video at all are three different answers, and all three leave the fact NULL
//! (invariant 27): a NULL fact matches neither `length>30s` nor `-length>30s`.
//!
//! [`plan_second`] is what lets a link answer without downloading a body: the
//! caller reads [`HEAD_CAP`] bytes, this module says whether that was enough and,
//! if not, exactly which second range to ask for (`Range: bytes=…`).

/// The first ranged read of a file the vault does not hold. Measured on the
/// rule34 clip #78 reported (`59 083 373 B`): its `moov` sat at byte 32 and the
/// whole index was 225 KB, so this covers the fact set for a booru-laid-out file.
pub const HEAD_CAP: u64 = 256 * 1024;

/// The second read's cap — one index atom or the file tail, never more. A host
/// that answers with a whole 900 MB body gets that body discarded and the fact
/// left NULL, with the refusal named: the cap is what makes a filter word cheap.
pub const SECOND_CAP: u64 = 256 * 1024;

/// Marks a `second` buffer that begins at the end of the file rather than at an
/// absolute offset — the `moov`-after-`mdat` layout, where the index is the last
/// thing in the file.
pub const END_OF_FILE: u64 = u64::MAX;

/// The one sentence for "the bytes are here, the atoms are not", shared by the
/// stored probe, the disk probe and the link probe so that a row's `probe_note`,
/// the job's report and the docs describe one event in one set of words. It is
/// deliberately not "this video is 0 seconds long": a container that will not say
/// leaves the fact NULL, and a NULL fact answers neither `length>30s` nor its
/// negation (invariant 27).
pub const NOTES_NO_ATOMS: &str = "its own atoms said nothing: no duration and no pixel size \
                                 in the bytes this job is willing to read";

/// Which container these bytes are, by magic — never by a file name, the same
/// rule as [`crate::media::detect_mime`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Container {
    IsoBmff,
    Ebml,
    Avi,
    /// Not a container this module can answer for. The fact stays NULL and the
    /// job report names the container, which is a different sentence from
    /// "this video has no duration".
    NotRecognised,
}

/// What the container answered. Every field is optional on purpose: `mvhd` and
/// `tkhd` are separate atoms, and a real file can carry one and not the other.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VideoFacts {
    pub duration_ms: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

impl VideoFacts {
    /// True when the container answered at least one question. A probe that
    /// answered nothing still stamps `probed_at` — so the job never re-reads the
    /// same file forever — and leaves every fact NULL.
    pub fn answered_any(&self) -> bool {
        self.duration_ms.is_some() || self.width.is_some() || self.height.is_some()
    }
}

pub fn container_of(head: &[u8]) -> Container {
    if head.starts_with(b"\x1a\x45\xdf\xa3") {
        Container::Ebml
    } else if head.len() >= 12 && &head[4..8] == b"ftyp" {
        Container::IsoBmff
    } else if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"AVI " {
        Container::Avi
    } else {
        Container::NotRecognised
    }
}

/// The second ranged read the container needs, given the head already in hand and
/// the file's total length (`Content-Length`, or `stat` for a file on disk).
///
/// * `None` — the head already holds everything, or no second read could answer
///   the question. EBML and AVI keep their metadata at the front of the file, so
///   asking for their tail buys nothing: the honest report is "the head was not
///   enough", not a second request that cannot help.
/// * `Second::At` — the atom's *header* is in the head but its body is not: ask
///   for exactly that atom. This is the `moov`-before-`mdat` layout #78 measured.
/// * `Second::Tail` — no `moov` anywhere in the head and the file is longer than
///   the head: the index is at the end, so ask for the last [`SECOND_CAP`] bytes.
///   With no total length known this is still answerable, because `Range: bytes=-N`
///   is a suffix range and needs no length from the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Second {
    At { offset: u64, len: u64 },
    Tail { len: u64 },
}

pub fn plan_second(head: &[u8], total_len: Option<u64>) -> Option<Second> {
    match container_of(head) {
        Container::IsoBmff => {
            if let Some((start, declared)) = top_level_box(head, b"moov") {
                let size = if declared == 0 {
                    // `size 0` means "to end of file". Without a length there is
                    // nothing honest to ask for — guessing one would invent a fact.
                    total_len?.checked_sub(start)?
                } else {
                    declared
                };
                if start.checked_add(size)? <= head.len() as u64 {
                    return None; // the head already holds the whole atom
                }
                return Some(Second::At {
                    offset: start,
                    len: size.min(SECOND_CAP),
                });
            }
            // No `moov` in the head at all. Either the file is exactly the head we
            // read (and this file has no index, so nothing will answer), or the
            // index is the usual `mdat`-then-`moov` layout and its bytes are at the
            // end of the file.
            if let Some(total) = total_len {
                if total <= head.len() as u64 {
                    return None;
                }
            }
            let len = total_len.map(|t| t.min(SECOND_CAP)).unwrap_or(SECOND_CAP);
            Some(Second::Tail { len })
        }
        Container::Ebml | Container::Avi | Container::NotRecognised => None,
    }
}

/// Read the facts. `second` is the buffer [`plan_second`] asked for, paired with
/// where it starts: an absolute offset, or [`END_OF_FILE`] for the last bytes of
/// the file. `None` means the caller read no second range, which is a legal
/// answer — the head may already be enough.
pub fn video_facts(head: &[u8], second: Option<(u64, &[u8])>) -> VideoFacts {
    match container_of(head) {
        Container::IsoBmff => bmff_facts(head, second),
        Container::Ebml => ebml_facts(head),
        Container::Avi => avi_facts(head),
        Container::NotRecognised => VideoFacts::default(),
    }
}

// ---------- ISO base media file format (mp4, mov) ----------

/// One box: where its header starts, and its body (empty when the box was cut
/// off by the read limit, which the caller must not turn into a number).
#[derive(Debug, Clone, Copy)]
struct Box<'a> {
    at: u64,
    /// declared size, 0 meaning "to end of file"
    size: u64,
    kind: [u8; 4],
    body: &'a [u8],
}

/// Walks the top-level box list of `buf`, looking for `kind`. Returns
/// `(offset, declared size)`; a header cut off by the read limit yields `None`.
fn top_level_box(buf: &[u8], kind: &[u8; 4]) -> Option<(u64, u64)> {
    let b = top_level_boxes(buf, 256)?
        .into_iter()
        .find(|b| &b.kind == kind)?;
    Some((b.at, b.size))
}

/// The top-level boxes of an ISO-BMFF buffer, bounded by `limit` so a corrupt
/// size field cannot spin. A box whose body runs past the buffer is returned with
/// whatever bytes are actually there.
fn top_level_boxes(buf: &[u8], limit: usize) -> Option<Vec<Box<'_>>> {
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut guard = 0usize;
    while at + 8 <= buf.len() {
        guard += 1;
        if guard > limit {
            return None;
        }
        let declared = u32::from_be_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]]) as u64;
        let kind = [buf[at + 4], buf[at + 5], buf[at + 6], buf[at + 7]];
        let (size, header) = match declared {
            1 => {
                if at + 16 > buf.len() {
                    return Some(out);
                }
                let big = u64::from_be_bytes([
                    buf[at + 8],
                    buf[at + 9],
                    buf[at + 10],
                    buf[at + 11],
                    buf[at + 12],
                    buf[at + 13],
                    buf[at + 14],
                    buf[at + 15],
                ]);
                (big, 16usize)
            }
            0 => (0, 8usize),
            n => (n, 8usize),
        };
        let body_start = at + header;
        let body_end = if size == 0 {
            buf.len()
        } else {
            (at + size as usize).min(buf.len())
        };
        let body = if body_end > body_start {
            &buf[body_start..body_end]
        } else {
            &[]
        };
        out.push(Box {
            at: at as u64,
            size,
            kind,
            body,
        });
        if size == 0 {
            break;
        }
        if size < header as u64 {
            return Some(out); // a box smaller than its own header: stop, do not loop
        }
        at += size as usize;
    }
    Some(out)
}

/// Finds `kind` among the boxes inside a container box's body.
fn inner_box<'a>(body: &'a [u8], kind: &[u8; 4]) -> Option<Box<'a>> {
    top_level_boxes(body, 256)?
        .into_iter()
        .find(|b| &b.kind == kind)
}

/// Where a box of `kind` starts inside a buffer that cannot be walked from the
/// front — the file's **tail**, where the index atom lives. A box's fourcc sits
/// four bytes into its header, so the header starts four bytes before the match;
/// a match with no room for a size field in front of it cannot be a header.
fn find_box_header(buf: &[u8], kind: &[u8; 4]) -> Option<usize> {
    let mut from = 0usize;
    while let Some(rel) = buf[from..].windows(4).position(|w| w == kind) {
        let at = from + rel;
        if at >= 4 {
            let size =
                u32::from_be_bytes([buf[at - 4], buf[at - 3], buf[at - 2], buf[at - 1]]) as usize;
            // `0` means "to the end of the file" and a size larger than what is
            // here is a truncated read, which the reader handles; anything under
            // one header is not a box at all.
            if size == 0 || size >= 8 {
                return Some(at - 4);
            }
        }
        from = at + 4;
    }
    None
}

fn bmff_facts(head: &[u8], second: Option<(u64, &[u8])>) -> VideoFacts {
    let mut out = VideoFacts::default();
    // Every place a `moov` might be, in the order it became available.
    let mut moovs: Vec<&[u8]> = Vec::new();
    if let Some(boxes) = top_level_boxes(head, 256) {
        for b in boxes.iter().filter(|b| &b.kind == b"moov") {
            if !b.body.is_empty() {
                moovs.push(b.body);
            }
        }
    }
    if let Some((offset, buf)) = second {
        if offset != END_OF_FILE {
            // A targeted read that starts at the atom's own header, so the first
            // box in this buffer is the atom we asked for.
            if let Some(b) =
                top_level_boxes(buf, 4).and_then(|bs| bs.into_iter().find(|b| &b.kind == b"moov"))
            {
                if !b.body.is_empty() {
                    moovs.push(b.body);
                }
            }
        } else if let Some(start) = find_box_header(buf, b"moov") {
            // The file's tail. Boxes are only walkable from a known header, so
            // start there and read the rest of the buffer as that box.
            if let Some(b) = top_level_boxes(&buf[start..], 4)
                .and_then(|bs| bs.into_iter().find(|b| &b.kind == b"moov"))
            {
                if !b.body.is_empty() {
                    moovs.push(b.body);
                }
            }
        }
    }
    for moov in moovs {
        if out.duration_ms.is_none() {
            out.duration_ms = bmff_duration(moov);
        }
        if out.width.is_none() && out.height.is_none() {
            if let Some((w, h)) = bmff_track_size(moov) {
                out.width = Some(w);
                out.height = Some(h);
            }
        }
        if out.duration_ms.is_some() && out.width.is_some() {
            break;
        }
    }
    out
}

/// `moov` → `mvhd` → duration in milliseconds. `timescale` is the unit the
/// duration counts; a header cut off by the read limit is `None`, and so is a
/// zero timescale or a zero duration, because neither is a measurement.
fn bmff_duration(moov: &[u8]) -> Option<i64> {
    let mvhd = inner_box(moov, b"mvhd")?;
    let body = mvhd.body;
    if body.is_empty() {
        return None;
    }
    let version = body[0];
    let (timescale, duration) = if version == 1 {
        if body.len() < 32 {
            return None;
        }
        (
            u32::from_be_bytes([body[20], body[21], body[22], body[23]]) as u64,
            u64::from_be_bytes([
                body[24], body[25], body[26], body[27], body[28], body[29], body[30], body[31],
            ]),
        )
    } else {
        if body.len() < 20 {
            return None;
        }
        (
            u32::from_be_bytes([body[12], body[13], body[14], body[15]]) as u64,
            u32::from_be_bytes([body[16], body[17], body[18], body[19]]) as u64,
        )
    };
    if timescale == 0 || duration == 0 {
        return None;
    }
    Some((duration as i64 * 1000) / timescale as i64)
}

/// `moov` → `trak` → `tkhd` → the presentation size. `width`/`height` are 16.16
/// fixed in the **last eight bytes** of the box body, which is why a body that is
/// shorter than that is a truncated read rather than a tiny video.
fn bmff_track_size(moov: &[u8]) -> Option<(u32, u32)> {
    let trak = inner_box(moov, b"trak")?;
    let tkhd = inner_box(trak.body, b"tkhd")?;
    let body = tkhd.body;
    if body.len() < 8 {
        return None;
    }
    let tail = &body[body.len() - 8..];
    let w = u32::from_be_bytes([tail[0], tail[1], tail[2], tail[3]]) >> 16;
    let h = u32::from_be_bytes([tail[4], tail[5], tail[6], tail[7]]) >> 16;
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h))
}

// ---------- EBML / Matroska / WebM ----------

mod ebml_id {
    // Only the elements this reader actually asks for. The walk starts at the file's
    // root and descends, so the `EBML` header and `Segment` wrappers do not need an
    // id of their own: `Duration` is found wherever `Info` turns up.
    pub const INFO: &[u8] = &[0x15, 0x49, 0xa9, 0x66];
    pub const TIMECODE_SCALE: &[u8] = &[0x2a, 0xd7, 0xb1];
    pub const DURATION: &[u8] = &[0x44, 0x89];
    pub const VIDEO: &[u8] = &[0xe0];
    pub const PIXEL_WIDTH: &[u8] = &[0xb0];
    pub const PIXEL_HEIGHT: &[u8] = &[0xba];
}

/// One EBML element: its id and the bytes of its body. An element whose size is
/// "unknown" (every value bit set) gets the rest of its parent as its body, which
/// is exactly what the spec says it means.
#[derive(Debug)]
struct Elem<'a> {
    id: Vec<u8>,
    body: &'a [u8],
}

/// Reads a Matroska variable-length integer. The leading zero bits count the
/// total bytes, and the marker bit is part of the value. The third value says
/// whether this is the spec's "unknown size": that means **every value bit set**,
/// not merely the marker bit — which every one-byte length has. Confusing the two
/// makes a 9-byte header claim the rest of the file, and the `Info` element inside
/// it disappears with the duration.
fn vint(buf: &[u8], at: usize) -> Option<(u64, usize, bool)> {
    let first = *buf.get(at)?;
    let len = first.leading_zeros() as usize + 1;
    if len > 8 || at + len > buf.len() {
        return None;
    }
    let mask = 0xffu8 >> len;
    let mut v = (buf[at] & mask) as u64;
    for b in &buf[at + 1..at + len] {
        v = (v << 8) | *b as u64;
    }
    let unknown = v == (1u64 << (7 * len)) - 1;
    Some((v, len, unknown))
}

/// The sibling elements that start at `at`, bounded so a corrupt size field
/// cannot spin. `max` caps how many elements are read.
fn siblings(buf: &[u8], at: usize, max: usize) -> Vec<Elem<'_>> {
    let mut out = Vec::new();
    let mut p = at;
    while out.len() < max {
        let Some((id, id_len)) = element_id(buf, p) else {
            break;
        };
        let after_id = p + id_len;
        let Some((size, size_len, unknown)) = vint(buf, after_id) else {
            break;
        };
        let content = after_id + size_len;
        if content > buf.len() {
            break;
        }
        let end = if unknown {
            buf.len()
        } else {
            (content + size as usize).min(buf.len())
        };
        out.push(Elem {
            id,
            body: &buf[content..end],
        });
        if !unknown && size == 0 {
            break;
        }
        if unknown {
            break; // nothing follows an element that claims the rest of the file
        }
        let next = content + size as usize;
        if next <= p {
            break;
        }
        p = next;
    }
    out
}

fn element_id(buf: &[u8], at: usize) -> Option<(Vec<u8>, usize)> {
    let first = *buf.get(at)?;
    // The same marker-bit rule as [`vint`], but element ids are one to four bytes.
    let len = first.leading_zeros() as usize + 1;
    if len > 4 || at + len > buf.len() {
        return None;
    }
    Some((buf[at..at + len].to_vec(), len))
}

/// Depth-first search for `id`, descending at most `depth` levels.
fn find_elem<'a>(buf: &'a [u8], depth: usize, id: &[u8]) -> Option<Elem<'a>> {
    if depth == 0 {
        return None;
    }
    for e in siblings(buf, 0, 512) {
        if e.id == id {
            return Some(e);
        }
    }
    for e in siblings(buf, 0, 512) {
        if let Some(hit) = find_elem(e.body, depth - 1, id) {
            return Some(hit);
        }
    }
    None
}

fn uint_body(body: &[u8]) -> Option<u64> {
    if body.is_empty() || body.len() > 8 {
        return None;
    }
    let mut v = 0u64;
    for b in body {
        v = (v << 8) | *b as u64;
    }
    Some(v)
}

fn float_body(body: &[u8]) -> Option<f64> {
    match body {
        [a, b, c, d] => Some(f32::from_be_bytes([*a, *b, *c, *d]) as f64),
        [a, b, c, d, e, f, g, h] => Some(f64::from_be_bytes([*a, *b, *c, *d, *e, *f, *g, *h])),
        _ => None,
    }
}

fn ebml_facts(head: &[u8]) -> VideoFacts {
    let mut out = VideoFacts::default();
    if container_of(head) != Container::Ebml {
        return out;
    }
    // `Duration` is scaled by `TimecodeScale`, whose spec default is 1 ms ticks.
    if let Some(info) = find_elem(head, 4, ebml_id::INFO) {
        let scale = find_elem(info.body, 2, ebml_id::TIMECODE_SCALE)
            .and_then(|e| uint_body(e.body))
            .unwrap_or(1_000_000);
        if scale > 0 {
            if let Some(d) =
                find_elem(info.body, 2, ebml_id::DURATION).and_then(|e| float_body(e.body))
            {
                let ms = d * scale as f64 / 1_000_000.0;
                if ms.is_finite() && ms > 0.0 {
                    out.duration_ms = Some(ms.round() as i64);
                }
            }
        }
    }
    if let Some(v) = find_elem(head, 6, ebml_id::VIDEO) {
        let w = find_elem(v.body, 2, ebml_id::PIXEL_WIDTH).and_then(|e| uint_body(e.body));
        let h = find_elem(v.body, 2, ebml_id::PIXEL_HEIGHT).and_then(|e| uint_body(e.body));
        if let (Some(w), Some(h)) = (w, h) {
            if w > 0 && h > 0 && w <= u32::MAX as u64 && h <= u32::MAX as u64 {
                out.width = Some(w as u32);
                out.height = Some(h as u32);
            }
        }
    }
    out
}

// ---------- RIFF AVI ----------

/// `hdrl` → `avih` for the frame size (`dwWidth`/`dwHeight` at offsets 20 and 24 of
/// the chunk body), and the first video stream's `strh` for the length:
/// `dwLength` frames at `dwRate`/`dwScale` frames per second. Both live in the
/// header list, so the head slice answers them — no `idx1` walk, no decode.
///
/// RIFF is little-endian and byte-aligned, unlike the two containers above.
fn avi_facts(head: &[u8]) -> VideoFacts {
    let mut out = VideoFacts::default();
    if let Some(avih) = riff_chunk(head, b"avih") {
        if avih.len() >= 28 {
            let w = u32_le(avih, 20);
            let h = u32_le(avih, 24);
            if w > 0 && h > 0 {
                out.width = Some(w);
                out.height = Some(h);
            }
        }
    }
    for strh in riff_chunks(head, b"strh") {
        // fccType is the chunk's first fourcc: only the video stream counts frames.
        if strh.len() < 36 || &strh[0..4] != b"vids" {
            continue;
        }
        let scale = u32_le(strh, 20);
        let rate = u32_le(strh, 24);
        let frames = u32_le(strh, 32);
        if rate > 0 && frames > 0 && scale > 0 {
            out.duration_ms = Some((frames as i64 * scale as i64 * 1000) / rate as i64);
            break;
        }
    }
    out
}

/// One RIFF chunk body, found by its fourcc anywhere in the head.
fn riff_chunk<'a>(head: &'a [u8], fourcc: &[u8; 4]) -> Option<&'a [u8]> {
    riff_chunks(head, fourcc).into_iter().next()
}

/// Every chunk with this fourcc, in file order. A fourcc inside some chunk's data
/// can produce a candidate, which is why the size field has to point inside the
/// buffer for the chunk to count at all.
fn riff_chunks<'a>(head: &'a [u8], fourcc: &[u8; 4]) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    let mut from = 0usize;
    while let Some(rel) = head[from..].windows(4).position(|w| w == fourcc) {
        let at = from + rel;
        let Some(size_bytes) = head.get(at + 4..at + 8) else {
            break;
        };
        let size = u32::from_le_bytes([size_bytes[0], size_bytes[1], size_bytes[2], size_bytes[3]])
            as usize;
        let body = at + 8;
        if size >= 4 && body + size <= head.len() {
            out.push(&head[body..body + size]);
        }
        from = at + 4;
    }
    out
}

fn u32_le(buf: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([buf[at], buf[at + 1], buf[at + 2], buf[at + 3]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::fixtures::*;

    #[test]
    fn containers_are_decided_by_magic() {
        assert_eq!(container_of(&mp4_index_first()), Container::IsoBmff);
        assert_eq!(container_of(&webm(1.0, 1_000_000, 2, 2)), Container::Ebml);
        assert_eq!(container_of(&avi()), Container::Avi);
        // A png is not a video, and the answer is "not recognised" rather than a
        // duration of 0.
        assert_eq!(container_of(b"\x89PNG\r\n\x1a\n"), Container::NotRecognised);
        assert_eq!(container_of(b""), Container::NotRecognised);
    }

    #[test]
    fn mp4_with_the_index_in_the_head_needs_no_second_read() {
        let file = mp4_index_first();
        let planned = plan_second(&file, Some(file.len() as u64));
        assert_eq!(planned, None, "the whole atom is already here");
        let f = video_facts(&file, None);
        assert_eq!(f.duration_ms, Some(12_345));
        assert_eq!((f.width, f.height), (Some(640), Some(360)));
        assert!(f.answered_any());
    }

    #[test]
    fn an_index_atom_beyond_the_head_is_asked_for_by_offset() {
        let file = mp4_index_first();
        let index_len = moov(1000, 12_345, 640, 360).len();
        let at = ftyp().len(); // 20: the moov header starts here
                               // ftyp plus the moov's own 8-byte header, and nothing of its body.
        let head = &file[..at + 8];
        let planned = plan_second(head, Some(file.len() as u64));
        assert_eq!(
            planned,
            Some(Second::At {
                offset: at as u64,
                len: index_len as u64, // the moov box, not the media body
            }),
            "the header is in the head, the body is not"
        );
        // Reading the head alone answers nothing.
        assert!(!video_facts(head, None).answered_any());
        let atom = &file[at..at + index_len];
        let f = video_facts(head, Some((at as u64, atom)));
        assert_eq!(f.duration_ms, Some(12_345));
        assert_eq!((f.width, f.height), (Some(640), Some(360)));
    }

    #[test]
    fn an_index_at_the_end_of_the_file_is_asked_for_as_a_tail() {
        let (file, moov_at) = mp4_index_last();
        let head = &file[..32];
        let planned = plan_second(head, Some(file.len() as u64));
        assert_eq!(
            planned,
            Some(Second::Tail { len: SECOND_CAP }),
            "no moov in the head, and the file is longer than it"
        );
        // A caller that does not know the length can still ask: `Range: bytes=-N`.
        assert_eq!(
            plan_second(head, None),
            Some(Second::Tail { len: SECOND_CAP })
        );
        let tail = &file[moov_at..];
        let f = video_facts(head, Some((END_OF_FILE, tail)));
        assert_eq!(f.duration_ms, Some(45_000));
        assert_eq!((f.width, f.height), (Some(1280), Some(720)));
    }

    #[test]
    fn a_file_whose_head_is_the_whole_file_asks_for_nothing() {
        let file = mp4_index_first();
        assert_eq!(plan_second(&file[..24], Some(24)), None);
    }

    #[test]
    fn the_second_read_never_outruns_its_cap() {
        // A moov that declares 4 MB: the plan asks for the cap, not the 4 MB.
        let mut out = ftyp();
        let huge_body = vec![0u8; 4 * 1024 * 1024 - 8];
        out.extend_from_slice(&iso_box(b"moov", &huge_body));
        let head = &out[..32];
        assert_eq!(
            plan_second(head, Some(out.len() as u64)),
            Some(Second::At {
                offset: ftyp().len() as u64,
                len: SECOND_CAP,
            })
        );
    }

    #[test]
    fn a_truncated_container_answers_nothing() {
        // The moov header is there and says 800-odd bytes; the read stopped at 40.
        let file = mp4_index_first();
        let head = &file[..40];
        let f = video_facts(head, None);
        assert_eq!(f.duration_ms, None, "a cut mvhd header is not a duration");
        assert_eq!((f.width, f.height), (None, None));
        assert!(!f.answered_any());
        // and the plan is honest about what it still wants
        assert!(matches!(
            plan_second(head, Some(file.len() as u64)),
            Some(Second::At { .. })
        ));
    }

    #[test]
    fn a_broken_or_zero_atom_header_is_not_a_measurement() {
        // timescale 0: the file claims a unit of nothing
        let mut out = ftyp();
        out.extend_from_slice(&moov(0, 12_345, 640, 360));
        assert_eq!(video_facts(&out, None).duration_ms, None);
        // duration 0: "we did not measure this", wearing a number
        let mut out = ftyp();
        out.extend_from_slice(&moov(1000, 0, 640, 360));
        assert_eq!(video_facts(&out, None).duration_ms, None);
        // a tkhd that says 0 px is the same lie
        let mut out = ftyp();
        out.extend_from_slice(&moov(1000, 1000, 0, 0));
        let f = video_facts(&out, None);
        assert_eq!(f.duration_ms, Some(1000));
        assert_eq!((f.width, f.height), (None, None));
    }

    #[test]
    fn webm_duration_and_size_come_from_its_own_atoms() {
        let file = webm(1234.0, 1_000_000, 640, 360);
        let f = video_facts(&file, None);
        assert_eq!(f.duration_ms, Some(1234));
        assert_eq!((f.width, f.height), (Some(640), Some(360)));
        // TimecodeScale is a real unit: 1234 ticks at a 0.5 ms scale is 617 ms.
        assert_eq!(
            video_facts(&webm(1234.0, 500_000, 4, 4), None).duration_ms,
            Some(617)
        );
        // EBML keeps its metadata at the front, so there is no tail to ask for.
        assert_eq!(plan_second(&file, Some(file.len() as u64)), None);
    }

    #[test]
    fn an_unknown_element_size_is_all_value_bits_set() {
        // The one place where a length means "to the end of my parent": every value
        // bit set. A normal one-byte length also has its marker bit set, and reading
        // that as "unknown" made an `EBML` header swallow the `Segment` after it —
        // which showed up as a WebM with no duration at all.
        assert_eq!(vint(&[0x89], 0), Some((9, 1, false)));
        assert_eq!(vint(&[0xff], 0), Some((0x7f, 1, true)));
        assert_eq!(vint(&[0x7f, 0xff], 0), Some((0x3fff, 2, true)));
        assert_eq!(vint(&[0x41, 0xff], 0), Some((0x1ff, 2, false)));
    }

    #[test]
    fn a_webm_cut_before_the_answer_says_nothing() {
        let file = webm(1234.0, 1_000_000, 640, 360);
        // Find the `Duration` element and cut one byte into its body: the element's
        // header is there, the eight bytes of the float are not. The old version of
        // this test cut the tail of the file instead, which is inside `Tracks` and
        // leaves `Info` intact — a test that could not fail for the reason it claims.
        let at = file
            .windows(2)
            .position(|w| w == [0x44, 0x89])
            .expect("the fixture writes a Duration element");
        let cut = at + 2 + 1 + 1; // id, one-byte size, one body byte
        let f = video_facts(&file[..cut], None);
        assert_eq!(
            f.duration_ms, None,
            "0 is not the answer to a truncated read"
        );
        assert_eq!((f.width, f.height), (None, None));
    }

    #[test]
    fn avi_length_and_size_come_from_its_header_list() {
        let file = avi();
        let f = video_facts(&file, None);
        assert_eq!(f.duration_ms, Some(2000));
        assert_eq!((f.width, f.height), (Some(320), Some(240)));
        assert_eq!(plan_second(&file, Some(file.len() as u64)), None);
    }

    #[test]
    fn a_container_that_is_not_a_video_answers_nothing() {
        let png = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR";
        let f = video_facts(png, None);
        assert!(!f.answered_any());
        assert_eq!(f, VideoFacts::default());
        assert_eq!(plan_second(png, Some(png.len() as u64)), None);
    }
}

/// Container fixtures, written out byte by byte, because the format *is* the
/// test: a reader that passes against a committed mp4 might be pattern-matching
/// that file instead of walking the atom list. These builders say which offsets
/// the reader may depend on — and the vault-side tests store, and the loopback
/// probe test serves, the very same bytes, so "the probe reads the real format"
/// is one claim rather than three.
///
/// It is a public module rather than a `#[cfg(test)]` one so the desktop crate's
/// tests (the job and the range probe) can use the same fixtures instead of
/// inventing a second set that might quietly disagree with the first.
pub mod fixtures {

    pub fn iso_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = (body.len() as u32 + 8).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    pub fn ftyp() -> Vec<u8> {
        let mut body = b"isom".to_vec();
        body.extend_from_slice(&[0u8; 4]); // minor version
        body.extend_from_slice(b"isom"); // one compatible brand
        iso_box(b"ftyp", &body)
    }

    /// version 0 `mvhd`: timescale at body offset 12, duration at 16.
    pub fn mvhd(timescale: u32, duration: u32) -> Vec<u8> {
        let mut body = vec![0u8; 20];
        body[12..16].copy_from_slice(&timescale.to_be_bytes());
        body[16..20].copy_from_slice(&duration.to_be_bytes());
        iso_box(b"mvhd", &body)
    }

    /// version 0 `tkhd`: presentation width/height are 16.16 fixed, in the **last
    /// eight bytes** of the body (84 bytes for version 0).
    pub fn tkhd(width: u32, height: u32) -> Vec<u8> {
        let mut body = vec![0u8; 84];
        body[76..80].copy_from_slice(&(width << 16).to_be_bytes());
        body[80..84].copy_from_slice(&(height << 16).to_be_bytes());
        iso_box(b"tkhd", &body)
    }

    pub fn moov(timescale: u32, duration: u32, width: u32, height: u32) -> Vec<u8> {
        let mut body = mvhd(timescale, duration);
        body.extend_from_slice(&iso_box(b"trak", &tkhd(width, height)));
        iso_box(b"moov", &body)
    }

    /// An mp4 laid out the way a booru serves one: index near the front, body after.
    /// Timescale 1000 with duration 12 345 means 12 345 ms.
    pub fn mp4_index_first() -> Vec<u8> {
        let mut out = ftyp();
        out.extend_from_slice(&moov(1000, 12_345, 640, 360));
        out.extend_from_slice(&iso_box(b"mdat", &vec![0x21u8; 512]));
        out
    }

    /// The other layout: `mdat` first (its declared size carries the body away) and
    /// the index at the very end, which is what a tail range read is for.
    pub fn mp4_index_last() -> (Vec<u8>, usize) {
        let index = moov(1000, 45_000, 1280, 720);
        let body_len = 900 * 1024;
        let mut out = ftyp();
        out.extend_from_slice(&iso_box(b"mdat", &vec![0x7fu8; body_len]));
        let moov_at = out.len();
        out.extend_from_slice(&index);
        (out, moov_at)
    }

    // ---------- EBML / WebM ----------

    /// EBML ids are written as their own bytes; lengths use the vint form, and the
    /// fixtures stay small enough for a one-byte length (`0x80 | len`).
    pub fn ebml(id: &[u8], body: &[u8]) -> Vec<u8> {
        assert!(body.len() < 0x80, "fixture too big for a one-byte vint");
        let mut out = id.to_vec();
        out.push(0x80 | body.len() as u8);
        out.extend_from_slice(body);
        out
    }

    /// `Duration` counts `TimecodeScale` units, so 1234 ticks at the 1 ms default is
    /// 1234 ms.
    pub fn webm(duration: f64, timecode_scale: u32, width: u32, height: u32) -> Vec<u8> {
        let header = ebml(&[0x1A, 0x45, 0xDF, 0xA3], &ebml(&[0x42, 0x82], b"webm"));
        let info = ebml(
            &[0x15, 0x49, 0xA9, 0x66],
            &[
                ebml(&[0x2A, 0xD7, 0xB1], &timecode_scale.to_be_bytes()),
                ebml(&[0x44, 0x89], &duration.to_be_bytes()),
            ]
            .concat(),
        );
        let video = ebml(
            &[0xE0],
            &[
                ebml(&[0xB0], &width.to_be_bytes()),
                ebml(&[0xBA], &height.to_be_bytes()),
            ]
            .concat(),
        );
        let tracks = ebml(&[0x16, 0x54, 0xAE, 0x6B], &ebml(&[0xAE], &[video].concat()));
        let segment = ebml(&[0x18, 0x53, 0xCA, 0x67], &[info, tracks].concat());
        [header, segment].concat()
    }

    // ---------- RIFF AVI ----------

    pub fn riff(fourcc: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = fourcc.to_vec();
        out.extend_from_slice(&(body.len() as u32).to_le_bytes());
        out.extend_from_slice(body);
        out
    }

    /// One gif frame: graphic-control extension, image descriptor (4x4), one LZW
    /// sub-block. Real block structure, because `is_animated` counts the real table.
    fn gif_frame() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&[0x21, 0xF9, 0x04, 0x08, 0x0A, 0x00, 0x00, 0x00]);
        out.push(0x2C); // image descriptor
        out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x04, 0x00, 0x04, 0x00, 0x00]);
        out.push(0x04); // LZW minimum code size
        out.extend_from_slice(&[0x02, 0x44, 0x01, 0x00]); // one sub-block, then end
        out
    }

    /// A GIF89a with `frames` image descriptors, 4x4.
    pub fn gif_frames(frames: usize) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        // logical screen descriptor: 4x4, no colour table
        out.extend_from_slice(&[0x04, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00]);
        for _ in 0..frames {
            out.extend_from_slice(&gif_frame());
        }
        out.push(0x3B); // trailer
        out
    }

    /// A gif whose **second** frame starts past [`super::HEAD_CAP`]. A reader that
    /// only took the head slice counts one image descriptor and reports "still" —
    /// a fact nobody measured — which is why the stored pass reads an image whole.
    /// The padding is a comment extension (`21 FE` + length-prefixed sub-blocks), so
    /// the file is a valid gif rather than junk a parser would refuse.
    pub fn gif_second_frame_beyond_head() -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&[0x04, 0x00, 0x04, 0x00, 0x00, 0x00, 0x00]);
        out.extend_from_slice(&gif_frame());
        out.extend_from_slice(&[0x21, 0xFE]);
        while out.len() <= super::HEAD_CAP as usize {
            out.push(0xFF);
            out.extend_from_slice(&[b'g'; 255]);
        }
        out.push(0x00); // end of the comment's sub-blocks
        out.extend_from_slice(&gif_frame());
        out.push(0x3B);
        out
    }

    // ---------- containers that cannot animate ----------

    /// A real JPEG from `image`'s own encoder: 8x8, opaque, with a readable SOF, so
    /// storing it also records pixel size the way the writers do. JPEG is the format
    /// the motion reader used to shrug at, and the operator's mute rows are jpegs
    /// (#76 S7 should-fix), so this is an encoder's file rather than three magic
    /// bytes: a row built from it has to answer `type:image` like a row that came off
    /// a real import.
    pub fn jpeg_still() -> Vec<u8> {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
            8,
            8,
            image::Rgb([200, 40, 10]),
        ))
        .write_to(
            &mut std::io::Cursor::new(&mut buf),
            image::ImageFormat::Jpeg,
        )
        .expect("the jpeg encoder is enabled in this build (Cargo.toml features)");
        buf
    }

    /// A real BMP, for the same reason: a format with no animation mechanism, in a
    /// file a decoder accepts rather than two magic bytes in a void.
    pub fn bmp_still() -> Vec<u8> {
        let mut buf = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            8,
            8,
            image::Rgba([200, 40, 10, 255]),
        ))
        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Bmp)
        .expect("the bmp encoder is enabled in this build (Cargo.toml features)");
        buf
    }

    /// A hand-built little-endian TIFF whose IFDs chain through each other's `next`
    /// field, `pages` of them. Built by hand on purpose: `image`'s tiff decoder is
    /// not in this build (its features are the five formats the app can show), and
    /// what is under test is the chain walk, not a decoder. Each IFD is the minimal
    /// real shape — zero entries and a `next` offset — because that is all a reader
    /// counting pages needs.
    pub fn tiff_pages(pages: usize) -> Vec<u8> {
        let mut out = b"II\x2a\x00".to_vec();
        out.extend_from_slice(&8u32.to_le_bytes()); // first IFD straight after the header
        for page in 0..pages {
            out.extend_from_slice(&0u16.to_le_bytes()); // zero directory entries
            let next = if page + 1 < pages {
                (8 + 6 * (page + 1)) as u32 // this IFD is 2 + 0 entries + 4 bytes
            } else {
                0u32 // a zero `next` is how TIFF says "that was the last page"
            };
            out.extend_from_slice(&next.to_le_bytes());
        }
        out
    }

    /// An ICO container declaring `entries` directory entries, each the 16 bytes a
    /// real entry is, so a file that claims several entries really holds them.
    pub fn ico_entries(entries: usize) -> Vec<u8> {
        let mut out = b"\x00\x00\x01\x00".to_vec(); // reserved 0, type 1 = icon
        out.extend_from_slice(&(entries as u16).to_le_bytes());
        for _ in 0..entries {
            // width, height, palette, reserved, planes, bpp, data size, data offset
            out.extend_from_slice(&[8, 8, 0, 0, 1, 0, 24, 0, 16, 0, 0, 0, 40, 0, 0, 0]);
        }
        out
    }

    /// 50 frames at 25 fps (`dwRate` 25 / `dwScale` 1) is 2000 ms, in a 320x240
    /// stream. Offsets follow `MAINAVIHEADER` and `AVISTREAMHEADER`.
    pub fn avi() -> Vec<u8> {
        let mut avih = vec![0u8; 36];
        avih[0..4].copy_from_slice(&40_000u32.to_le_bytes()); // dwMicroSecPerFrame
        avih[20..24].copy_from_slice(&320u32.to_le_bytes()); // dwWidth
        avih[24..28].copy_from_slice(&240u32.to_le_bytes()); // dwHeight
        let mut strh = vec![0u8; 48];
        strh[0..4].copy_from_slice(b"vids");
        strh[20..24].copy_from_slice(&1u32.to_le_bytes()); // dwScale
        strh[24..28].copy_from_slice(&25u32.to_le_bytes()); // dwRate
        strh[32..36].copy_from_slice(&50u32.to_le_bytes()); // dwLength
        let mut hdrl = riff(b"avih", &avih);
        hdrl.extend_from_slice(&riff(
            b"strl",
            &[riff(b"strh", &strh), riff(b"strf", &[0u8; 40])].concat(),
        ));
        let mut out = b"RIFF".to_vec();
        out.extend_from_slice(&((4 + hdrl.len() + 8) as u32).to_le_bytes());
        out.extend_from_slice(b"AVI ");
        out.extend_from_slice(&riff(b"LIST", &[b"hdrl".to_vec(), hdrl].concat()));
        out
    }
}
