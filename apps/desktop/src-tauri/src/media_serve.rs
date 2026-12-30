//! #79: the app's own media stream — range delivery for video bytes straight to
//! the player, so a stored row past the old inline ceiling plays, and so a video
//! that lives on disk or at a link plays without a copy.
//!
//! **Why this transport, and not the two the card offered.** The card said "a
//! Tauri protocol handler or the loopback companion port". TESTING item 55
//! measured the loopback-http transport in this shipping runtime (the real exe,
//! its own WebView2): the player sends `Range:` whether or not `Accept-Ranges` is
//! advertised, honours `206`, cannot seek at all against a host that keeps
//! answering `200`, and pays **the whole file** when `bytes=0-` is answered with
//! the whole file. A custom Tauri scheme had been measured for none of that, and
//! the companion port is built to be reachable *from browsers* — its token is
//! handed to a paired browser extension, and it never stops. Serving decrypted
//! vault bytes there would widen the exact surface #23 keeps shut. So this is a
//! third thing, deliberately narrower than both: a loopback-only listener that
//!
//! - is born when a vault opens and dies in `end_vault_session` — lock, Nuke and
//!   panic-lock all funnel there, the same one path that wipes the media cache;
//! - carries a 128-bit session key no other process can know: nothing pairs for
//!   it, nothing writes it down, and it is re-drawn every unlock;
//! - answers only what this session granted: rows of the open vault, disk paths
//!   this app resolved from an item's own `file:///` source, and link URLs this
//!   app probed for range support — the grant list the #79 invariant demands;
//! - says `Cache-Control: no-store` on every response, because the webview's HTTP
//!   cache writing decrypted bytes to a file would break #23 through no fault of
//!   this module.
//!
//! The refusal semantics of `facts::ranged` carry over: a host that ignores the
//! `Range:` this module sent and starts sending the whole file is refused, not
//! swallowed. And answering `bytes=0-` with everything is the measured trap from
//! item 55, so an open-ended window is served [`RANGE_CHUNK`] at a time — legal
//! per RFC 9110 (a `206` may be shorter than requested), and `Content-Range`
//! still tells the player the row's real size, which is what makes seeking work.
//!
//! No HTTP dependency on purpose: the transport is a request line, headers, and
//! one window. A server framework would be more code to audit, not less.

use goon_core::media::{sniff_media, Sniffed, RANGE_CHUNK};
use rand::rngs::OsRng;
use rand::RngCore;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Bytes the player may get per request. The same constant the vault's
/// positioned reads already speak ([`RANGE_CHUNK`]): transport chunk, not a
/// ceiling — the player simply asks again at the next offset.
const WINDOW: u64 = RANGE_CHUNK;

/// How many disk/link grants one session may hold. Re-viewing an item reuses its
/// token, so this only bounds a session that walks hundreds of link-only items.
const MAX_GRANTS: usize = 64;

/// What a row's bytes cost to reach: the resolver re-reads a window from the
/// open vault per request (SQLCipher decrypts inside the engine, and SQLite's
/// positioned read touches only the pages holding the window — goon-core's
/// `bytes_range` was measured at 3 ms per 1 MiB window on a 64 MiB row).
pub struct VaultWindow {
    pub mime: String,
    pub total: u64,
    pub bytes: Vec<u8>,
}

/// `(media row id, offset, length) -> the window`. `None` means there is no such
/// row — or no open vault, which is the same answer to a webview.
pub type VaultResolver = Arc<dyn Fn(i64, u64, u64) -> Option<VaultWindow> + Send + Sync + 'static>;

/// What one grant token stands for. `Link` carries its own client because the
/// grant was probed through it: the same proxy policy that proved the host
/// answers `206` is the one that has to serve it.
enum Grant {
    Disk {
        path: PathBuf,
        mime: String,
    },
    Link {
        url: String,
        mime: String,
        total: u64,
        client: reqwest::Client,
    },
    /// #94: one entry inside a container on this machine. The bytes are read out of
    /// the archive per window and never written out first — that is the card's rule
    /// ("without extracting to disk"), and it is why this is its own grant shape
    /// rather than a `Disk` grant at a path that does not exist.
    Archive {
        path: PathBuf,
        entry: String,
        mime: String,
    },
}

#[derive(Default)]
struct GrantBook {
    by_token: HashMap<String, Grant>,
    /// insertion order, so the cap drops the oldest grant, not a random one
    order: Vec<String>,
}

struct Shared {
    key: String,
    locked: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    grants: Mutex<GrantBook>,
    vault: VaultResolver,
    rt: tokio::runtime::Runtime,
}

/// One unlocked session's listener. `stop()` is forever: the port closes, the
/// grants are dropped, and the next unlock draws a new key and a new port.
pub struct Session {
    port: u16,
    key: String,
    shared: Arc<Shared>,
    accept: Mutex<Option<std::thread::JoinHandle<()>>>,
}

/// `bytes=0-1023` style planning, kept apart from the transport so every form can
/// be pinned by name. Every malformed shape **ignores the header** (RFC 9110: an
/// invalid `Range` must be treated as if absent) rather than 400-ing a player
/// that asked in a dialect this module does not speak.
#[derive(Debug, PartialEq, Eq)]
enum Plan {
    /// no usable `Range:`: answer the whole row.
    Whole,
    /// `206` with these inclusive bounds, already clipped to one [`WINDOW`].
    Partial { start: u64, end: u64 },
    /// the window starts past the end: `416` with `bytes */{total}`.
    Unsatisfiable,
}

fn plan(range: Option<&str>, total: u64) -> Plan {
    let Some(spec) = range.and_then(|r| r.strip_prefix("bytes=")) else {
        return Plan::Whole;
    };
    if spec.contains(',') {
        // A multipart range wants several windows in one answer. The media stack
        // measured in item 55 never asks for one, and one window per response is
        // what this transport is; ignoring the header is the prescribed fallback.
        return Plan::Whole;
    }
    let Some((from, to)) = spec.split_once('-') else {
        return Plan::Whole;
    };
    if total == 0 {
        // An empty row has no window to name. The suffix case gets this the same
        // way the first-byte case does: `bytes */0` is the honest answer.
        return Plan::Unsatisfiable;
    }
    let (start, end) = if from.is_empty() {
        // suffix form: the last N bytes
        let Ok(n) = to.parse::<u64>() else {
            return Plan::Whole;
        };
        if n == 0 {
            return Plan::Unsatisfiable;
        }
        (total.saturating_sub(n), total - 1)
    } else {
        let Ok(start) = from.parse::<u64>() else {
            return Plan::Whole;
        };
        if start >= total {
            return Plan::Unsatisfiable;
        }
        let end = if to.is_empty() {
            // open-ended: to the end of the row, before the window clip below
            total - 1
        } else {
            match to.parse::<u64>() {
                Ok(e) => e.min(total - 1),
                Err(_) => return Plan::Whole,
            }
        };
        if end < start {
            // `bytes=1000-999` is not a window; ignoring an invalid header is
            // what RFC 9110 prescribes, and no player sends one.
            return Plan::Whole;
        }
        (start, end)
    };
    Plan::Partial {
        start,
        end: end.min(start + WINDOW - 1),
    }
}

/// A plan with no window in it — a plain `GET`, or a `Range:` shape this module does
/// not speak — is answered with **one window from the front** on every route, so the
/// `206` names the bytes the answer really sent. Three measured reasons:
///
/// - item 55: the player always sends `Range: bytes=0-`, so a whole-body answer is
///   not something the player ever asked for;
/// - item 55 again: a first answer of "everything from 0" costs the whole file, and
///   the file is the thing #79 exists to stop moving in one piece;
/// - this box, 400 s / 6 400 549 B fixture over this stream: **4 of 5 whole-file
///   answers stalled** and never finished (`docs/TESTING.md` item 66), while every
///   one-window answer finished in tens of milliseconds.
///
/// So a `200` with no `Content-Range` is only what this stream says when it has no
/// bytes to name — an empty row, an empty file.
fn clip_whole(plan: Plan, total: u64) -> Plan {
    match plan {
        Plan::Whole if total > 0 => Plan::Partial {
            start: 0,
            end: (total - 1).min(WINDOW - 1),
        },
        other => other,
    }
}

impl Session {
    /// Bind the loopback listener and start answering. Called when a vault opens;
    /// `locked` is the app's own flag, checked on **every** request so the gap
    /// between a panic-lock landing and `stop()` running is still closed.
    pub fn start(vault: VaultResolver, locked: Arc<AtomicBool>) -> Result<Session, String> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|e| format!("cannot bind the loopback media stream: {e}"))?;
        let port = listener
            .local_addr()
            .map_err(|e| format!("the media stream port is unreadable: {e}"))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("the media stream socket cannot idle: {e}"))?;
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("the media stream has no async runtime: {e}"))?;
        let shared = Arc::new(Shared {
            key: secret(),
            locked,
            shutdown: Arc::new(AtomicBool::new(false)),
            grants: Mutex::new(GrantBook::default()),
            vault,
            rt,
        });
        let accept_shared = shared.clone();
        let thread = std::thread::spawn(move || {
            while !accept_shared.shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((stream, peer)) => {
                        // Bound to 127.0.0.1, so every peer is loopback by
                        // construction; ask anyway, because the address a socket
                        // reports is the one fact a listener can check itself.
                        if !peer.ip().is_loopback() {
                            drop(stream);
                            continue;
                        }
                        let shared = accept_shared.clone();
                        // One thread per connection: the media stack keeps several
                        // range reads open at once, and a serial accept loop would
                        // park a seek behind a body — which is how a working
                        // server would come to look exactly like a stalled one.
                        std::thread::spawn(move || {
                            let _ = serve_conn(stream, &shared);
                        });
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(40));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Session {
            port,
            key: shared.key.clone(),
            shared,
            accept: Mutex::new(Some(thread)),
        })
    }

    /// Tear the session down. Grants go first: anything still on the wire loses
    /// its answer rather than finishing a read from a vault the user just closed.
    pub fn stop(&self) {
        {
            let mut book = self.shared.grants.lock().unwrap();
            book.by_token.clear();
            book.order.clear();
        }
        self.shared.shutdown.store(true, Ordering::SeqCst);
        if let Some(thread) = self.accept.lock().unwrap().take() {
            let _ = thread.join();
        }
        // The Arcs drop the listener with them; the port answers nothing this
        // process still holds. The next unlock binds a new one and draws a new key.
    }

    pub fn vault_url(&self, id: i64) -> String {
        format!("http://127.0.0.1:{}/{}/vault/{id}", self.port, self.key)
    }

    /// Grant a disk path this app resolved from an item's own source. Re-granting
    /// the same path returns the same url, so re-opening a clip costs no new token
    /// and the player keeps whatever it already buffered.
    pub fn grant_disk(&self, path: PathBuf, mime: String) -> String {
        let token = {
            let mut book = self.shared.grants.lock().unwrap();
            match book
                .by_token
                .iter()
                .find(|(_, g)| matches!(g, Grant::Disk { path: p, .. } if *p == path))
                .map(|(t, _)| t.clone())
            {
                Some(existing) => existing,
                None => {
                    let token = secret();
                    book.by_token
                        .insert(token.clone(), Grant::Disk { path, mime });
                    book.order.push(token.clone());
                    evict_oldest(&mut book);
                    token
                }
            }
        };
        format!("http://127.0.0.1:{}/{}/disk/{token}", self.port, self.key)
    }

    /// Grant a link URL whose host was probed for range support ([`probe_link`]).
    pub fn grant_link(
        &self,
        url: String,
        mime: String,
        total: u64,
        client: reqwest::Client,
    ) -> String {
        let token = {
            let mut book = self.shared.grants.lock().unwrap();
            match book
                .by_token
                .iter()
                .find(|(_, g)| matches!(g, Grant::Link { url: u, .. } if *u == url))
                .map(|(t, _)| t.clone())
            {
                Some(existing) => existing,
                None => {
                    let token = secret();
                    book.by_token.insert(
                        token.clone(),
                        Grant::Link {
                            url,
                            mime,
                            total,
                            client,
                        },
                    );
                    book.order.push(token.clone());
                    evict_oldest(&mut book);
                    token
                }
            }
        };
        format!("http://127.0.0.1:{}/{}/link/{token}", self.port, self.key)
    }

    /// #94: grant one entry of an archive this app resolved from the item's own
    /// `file:///` source. Re-granting the same entry returns the same url, so a
    /// player that re-opens the same clip keeps its buffer. The archive's path never
    /// crosses to the webview, and neither does the entry name it was granted under
    /// beyond the token that stands for it.
    pub fn grant_archive(&self, path: PathBuf, entry: String, mime: String) -> String {
        let token = {
            let mut book = self.shared.grants.lock().unwrap();
            match book
                .by_token
                .iter()
                .find(|(_, g)| {
                    matches!(g, Grant::Archive { path: p, entry: e, .. } if *p == path && *e == entry)
                })
                .map(|(t, _)| t.clone())
            {
                Some(existing) => existing,
                None => {
                    let token = secret();
                    book.by_token.insert(
                        token.clone(),
                        Grant::Archive { path, entry, mime },
                    );
                    book.order.push(token.clone());
                    evict_oldest(&mut book);
                    token
                }
            }
        };
        format!(
            "http://127.0.0.1:{}/{}/archive/{token}",
            self.port, self.key
        )
    }
}

fn evict_oldest(book: &mut GrantBook) {
    while book.order.len() > MAX_GRANTS {
        let oldest = book.order.remove(0);
        book.by_token.remove(&oldest);
    }
}

fn secret() -> String {
    let mut raw = [0u8; 16];
    OsRng.fill_bytes(&mut raw);
    raw.iter().map(|b| format!("{b:02x}")).collect()
}

// ---------- the transport ----------

#[derive(Debug)]
enum Body {
    /// One window's bytes. Every answer this stream gives carries at most
    /// [`WINDOW`] of body — see [`clip_whole`] for why there is no whole-body
    /// answer left to write.
    Bytes(Vec<u8>),
}

#[derive(Debug)]
struct Outcome {
    status: u16,
    reason: &'static str,
    ctype: String,
    length: u64,
    content_range: Option<String>,
    body: Option<Body>,
}

fn text(status: u16, reason: &'static str, line: String) -> Outcome {
    let bytes = line.into_bytes();
    let length = bytes.len() as u64;
    Outcome {
        status,
        reason,
        ctype: "text/plain; charset=utf-8".into(),
        length,
        content_range: None,
        body: Some(Body::Bytes(bytes)),
    }
}

fn not_found() -> Outcome {
    // 404, not 403: a wrong key and a missing row are the same nothing to a
    // listener only this app's webview can reach anyway.
    text(404, "Not Found", "no such media for this session\n".into())
}

fn partial_outcome(mime: String, start: u64, bytes: Vec<u8>, total: u64) -> Outcome {
    let end = start + bytes.len() as u64 - 1;
    Outcome {
        status: 206,
        reason: "Partial Content",
        ctype: mime,
        length: bytes.len() as u64,
        content_range: Some(format!("bytes {start}-{end}/{total}")),
        body: Some(Body::Bytes(bytes)),
    }
}

/// The disk file was there when the size was taken and was not there for the read.
fn read_failed() -> Outcome {
    text(
        500,
        "Internal Server Error",
        "the disk read failed\n".into(),
    )
}

fn unsatisfiable(total: u64) -> Outcome {
    Outcome {
        status: 416,
        reason: "Range Not Satisfiable",
        ctype: "text/plain; charset=utf-8".into(),
        length: 0,
        content_range: Some(format!("bytes */{total}")),
        body: None,
    }
}

fn whole_outcome(mime: String, total: u64, body: Body) -> Outcome {
    Outcome {
        status: 200,
        reason: "OK",
        ctype: mime,
        length: total,
        content_range: None,
        body: Some(body),
    }
}

fn serve_conn(mut stream: TcpStream, shared: &Shared) -> std::io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    stream.set_write_timeout(Some(Duration::from_secs(10)))?;
    let Some((method, target, range)) = read_head(&mut stream) else {
        let out = text(400, "Bad Request", "unparsable request\n".into());
        return write_outcome(&mut stream, false, &out);
    };
    let out = route(&method, &target, range.as_deref(), shared);
    eprintln!(
        "media stream {} {target} {}",
        out.status,
        match out.content_range.as_deref() {
            Some(cr) => format!("range={cr}"),
            None => format!("len={}", out.length),
        }
    );
    write_outcome(&mut stream, method == "HEAD", &out)
}

/// Request line + headers, up to the blank line. 64 KiB of headers is a
/// generous ceiling; anything past it is not a player.
fn read_head(stream: &mut TcpStream) -> Option<(String, String, Option<String>)> {
    let mut buf = Vec::new();
    {
        let mut reader = BufReader::new(&*stream);
        let mut line = Vec::new();
        loop {
            line.clear();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) if buf.is_empty() => return None,
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => return None,
            }
            if line.len() + buf.len() > 64 * 1024 {
                return None;
            }
            if line == b"\r\n" || line == b"\n" {
                break;
            }
            buf.extend_from_slice(&line);
        }
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.lines();
    let request = lines.next()?.trim_end();
    let mut parts = request.split_whitespace();
    let method = parts.next()?.to_ascii_uppercase();
    let target = parts.next()?.to_string();
    let mut range = None;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("range") {
            range = Some(value.trim().to_string());
        }
    }
    Some((method, target, range))
}

fn route(method: &str, target: &str, range: Option<&str>, shared: &Shared) -> Outcome {
    if method != "GET" && method != "HEAD" {
        return text(405, "Method Not Allowed", "this stream only reads\n".into());
    }
    if shared.locked.load(Ordering::SeqCst) {
        // The port may stay open for microseconds while a panic-lock runs; the
        // answer it gives during them is the one a locked vault gives every
        // other caller, and it is checked before the key and before any row.
        return text(403, "Forbidden", "the vault is locked\n".into());
    }
    let path = target.split(['?', '#']).next().unwrap_or(target);
    let path = path.trim_start_matches('/');
    let Some((key, rest)) = path.split_once('/') else {
        return not_found();
    };
    if key != shared.key {
        return not_found();
    }
    let Some((kind, ident)) = rest.split_once('/') else {
        return not_found();
    };
    match kind {
        "vault" => vault_window(ident, range, shared),
        "disk" => disk_window(ident, range, shared),
        "link" => link_window(ident, range, shared),
        "archive" => archive_window(ident, range, shared),
        _ => not_found(),
    }
}

fn vault_window(ident: &str, range: Option<&str>, shared: &Shared) -> Outcome {
    let Ok(id) = ident.parse::<i64>() else {
        return not_found();
    };
    // The first window doubles as the row's metadata: `bytes_range` answers
    // `mime` and `total` from the row header without touching the BLOB, which is
    // what `plan` needs before it can clip anything.
    let Some(first) = (shared.vault)(id, 0, WINDOW) else {
        return not_found();
    };
    let total = first.total;
    match clip_whole(plan(range, total), total) {
        // Nothing to name: an empty row has no window, so it answers 200 and sends
        // no body. Any byte at all goes out as a window with numbers.
        Plan::Whole => whole_outcome(first.mime, 0, Body::Bytes(Vec::new())),
        Plan::Unsatisfiable => unsatisfiable(total),
        Plan::Partial { start, end } => {
            let want = end - start + 1;
            if start == 0 && want <= first.bytes.len() as u64 {
                // The read that planned this window is the window; no second read.
                let VaultWindow {
                    mime, mut bytes, ..
                } = first;
                bytes.truncate(want as usize);
                return partial_outcome(mime, 0, bytes, total);
            }
            let Some(w) = (shared.vault)(id, start, want) else {
                return not_found();
            };
            if w.bytes.is_empty() {
                // the row went away (or shrank) between planning and reading
                return unsatisfiable(w.total);
            }
            partial_outcome(w.mime, start, w.bytes, w.total)
        }
    }
}

fn lookup_grant(shared: &Shared, token: &str) -> Option<Grant> {
    // Cloned out of the book, so no mutex is held across a file read or an
    // origin request; a reqwest Client clone is an Arc on purpose.
    shared
        .grants
        .lock()
        .unwrap()
        .by_token
        .get(token)
        .map(|g| match g {
            Grant::Disk { path, mime } => Grant::Disk {
                path: path.clone(),
                mime: mime.clone(),
            },
            Grant::Link {
                url,
                mime,
                total,
                client,
            } => Grant::Link {
                url: url.clone(),
                mime: mime.clone(),
                total: *total,
                client: client.clone(),
            },
            Grant::Archive { path, entry, mime } => Grant::Archive {
                path: path.clone(),
                entry: entry.clone(),
                mime: mime.clone(),
            },
        })
}

fn disk_window(ident: &str, range: Option<&str>, shared: &Shared) -> Outcome {
    let Some(Grant::Disk { path, mime }) = lookup_grant(shared, ident) else {
        return not_found();
    };
    // The size is re-statted per request: a file replaced on disk since the
    // grant gets `Content-Range` numbers matching what this response actually
    // reads, not numbers remembered from the grant.
    let Ok(meta) = std::fs::metadata(&path) else {
        return text(410, "Gone", "the file is gone from this machine\n".into());
    };
    let total = meta.len();
    match clip_whole(plan(range, total), total) {
        // An empty file has no window to name. Anything else goes out as one
        // window, including a plain GET, whose numbers then describe the bytes
        // this answer really read.
        Plan::Whole => whole_outcome(mime, 0, Body::Bytes(Vec::new())),
        Plan::Unsatisfiable => unsatisfiable(total),
        Plan::Partial { start, end } => {
            let want = (end - start + 1) as usize;
            let mut file = match std::fs::File::open(&path) {
                Ok(f) => f,
                Err(_) => return text(410, "Gone", "the file is gone from this machine\n".into()),
            };
            if file.seek(SeekFrom::Start(start)).is_err() {
                return unsatisfiable(total);
            }
            let mut bytes = vec![0u8; want];
            // Fill the window: a short read would otherwise leave the answer
            // claiming bytes it never sent.
            let mut got = 0usize;
            while got < want {
                match file.read(&mut bytes[got..]) {
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(_) => return read_failed(),
                }
            }
            bytes.truncate(got);
            if bytes.is_empty() {
                return unsatisfiable(total);
            }
            partial_outcome(mime, start, bytes, total)
        }
    }
}

fn link_window(ident: &str, range: Option<&str>, shared: &Shared) -> Outcome {
    let Some(Grant::Link {
        url,
        mime,
        total,
        client,
    }) = lookup_grant(shared, ident)
    else {
        return not_found();
    };
    // A plain GET of a link is one window from 0, like every other route here:
    // see [`clip_whole`].
    let planned = clip_whole(plan(range, total), total);
    match planned {
        Plan::Unsatisfiable => unsatisfiable(total),
        Plan::Partial { start, end } => {
            match shared
                .rt
                .block_on(link_window_bytes(&client, &url, start, end))
            {
                Ok((bytes, remote_total)) => {
                    partial_outcome(mime, start, bytes, total.max(remote_total))
                }
                Err((status, reason)) => text(
                    status,
                    if status == 404 {
                        "Not Found"
                    } else {
                        "Bad Gateway"
                    },
                    format!("{reason}\n"),
                ),
            }
        }
        Plan::Whole => unsatisfiable(total), // total == 0: an empty body answers nothing
    }
}

/// #94: one window of one entry inside an archive, read **in memory** per request.
/// The window numbers come from the entry's own unpacked size, not the archive's
/// file size, which is what lets a player seek an entry that never existed as a
/// file. A stored entry is a positioned read inside the archive; a deflated entry is
/// walked from the start of its stream, and `archive::read_window`'s measured cost
/// for that walk is in `docs/TESTING.md` — it is the reason the grant step refuses an
/// entry over the ceiling instead of letting a player stall on one.
fn archive_window(ident: &str, range: Option<&str>, shared: &Shared) -> Outcome {
    let Some(Grant::Archive { path, entry, mime }) = lookup_grant(shared, ident) else {
        return not_found();
    };
    // The head window doubles as the metadata, exactly as `vault_window` does: the
    // entry's unpacked size is what `plan` clips against, and it is re-read per
    // request, so an archive replaced on disk since the grant is answered with the
    // numbers of the bytes this response really reads.
    let head = match crate::archive::read_window(&path, &entry, 0, WINDOW) {
        Ok(w) => w,
        Err(e) => return archive_says(e),
    };
    let total = head.total;
    match clip_whole(plan(range, total), total) {
        Plan::Whole => whole_outcome(mime, 0, Body::Bytes(Vec::new())),
        Plan::Unsatisfiable => unsatisfiable(total),
        Plan::Partial { start, end } => {
            let want = end - start + 1;
            if start == 0 && want <= head.bytes.len() as u64 {
                let mut bytes = head.bytes;
                bytes.truncate(want as usize);
                return partial_outcome(mime, 0, bytes, total);
            }
            match crate::archive::read_window(&path, &entry, start, want) {
                Ok(w) if w.bytes.is_empty() => unsatisfiable(w.total),
                Ok(w) => partial_outcome(mime, start, w.bytes, w.total),
                Err(e) => archive_says(e),
            }
        }
    }
}

/// The answer when the container is there, the entry is named in it, and the bytes
/// still refuse to come out. Not 404 (the grant exists) and not 416 (the seek is
/// fine): the archive is the thing that failed, and its sentence is what is sent.
fn archive_says(e: String) -> Outcome {
    text(422, "Unprocessable Entity", format!("{e}\n"))
}

async fn link_window_bytes(
    client: &reqwest::Client,
    url: &str,
    start: u64,
    end: u64,
) -> Result<(Vec<u8>, u64), (u16, String)> {
    let want = end - start + 1;
    let resp = client
        .get(url)
        .header(reqwest::header::RANGE, format!("bytes={start}-{end}"))
        // `identity` on purpose: a gzip-decoded body would not be the bytes the
        // window names, and this module's whole answer is byte windows.
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|e| (502, format!("the host did not answer: {e}")))?;
    let status = resp.status().as_u16();
    if status == 416 {
        return Err((416, "the host says that window is past the file".into()));
    }
    if status == 404 {
        return Err((404, "the host says the file is not there".into()));
    }
    if status != 206 {
        // The grant exists because this host answered `206` to the probe. A `200`
        // now means it stopped honouring ranges — the same answer `facts::ranged`
        // refuses, and swallowing a whole body here is #79's measured trap.
        return Err((
            502,
            format!("the host answered {status} to a range request it was probed honouring"),
        ));
    }
    let remote_total = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.parse::<u64>().ok());
    if let Some(n) = resp.content_length() {
        if n > want {
            return Err((
                502,
                format!("the host sent {n} bytes for a {want}-byte window"),
            ));
        }
    }
    let body = resp
        .bytes()
        .await
        .map_err(|e| (502, format!("the window did not arrive: {e}")))?;
    if body.len() as u64 > want {
        return Err((
            502,
            format!(
                "the host sent {} bytes for a {want}-byte window",
                body.len()
            ),
        ));
    }
    Ok((body.to_vec(), remote_total.unwrap_or(0)))
}

/// What one `GET` with `Range: bytes=0-65535` says about a host — #79 point 4.
/// The answer decides whether this player may stream from the link, and the
/// `Accept-Ranges` header is deliberately not part of it: item 55 measured the
/// player asking for ranges whether or not a host advertises them, and the
/// card's reported clip answered `206` with no advertisement at all.
pub enum LinkVerdict {
    /// `206`, a length, and bytes that sniff as a video container.
    Video {
        mime: &'static str,
        total: u64,
    },
    /// `200` to the range request: it would download, but this player cannot
    /// seek a file it cannot range (measured in item 55: `currentTime` stayed 0
    /// and `seekable` was empty while the whole body buffered).
    IgnoresRange {
        declared: Option<u64>,
    },
    /// answered, but the bytes are not a video container — a hotlink wall
    /// answers `200` with an HTML page more often than apps expect (#46).
    NotVideo,
    /// `206` that never said how big the file is: windows are meaningless.
    PartialWithoutLength,
    /// 404, 403, …
    Status(u16),
    Unreachable(String),
}

pub async fn probe_link(client: reqwest::Client, url: String) -> LinkVerdict {
    const PROBE_WINDOW: u64 = 65_535;
    let resp = match client
        .get(&url)
        .header(reqwest::header::RANGE, format!("bytes=0-{PROBE_WINDOW}"))
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => return LinkVerdict::Unreachable(format!("the host is unreachable: {e}")),
    };
    let status = resp.status().as_u16();
    if status >= 400 {
        return LinkVerdict::Status(status);
    }
    if status != 206 {
        return LinkVerdict::IgnoresRange {
            declared: resp.content_length(),
        };
    }
    let total = resp
        .headers()
        .get(reqwest::header::CONTENT_RANGE)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.parse::<u64>().ok());
    let Some(total) = total else {
        return LinkVerdict::PartialWithoutLength;
    };
    if resp.content_length().unwrap_or(0) > PROBE_WINDOW + 1 {
        return LinkVerdict::IgnoresRange {
            declared: resp.content_length(),
        };
    }
    let Ok(body) = resp.bytes().await else {
        return LinkVerdict::Unreachable("the probe body did not arrive".into());
    };
    match sniff_media(&body) {
        Sniffed::Video(mime) => LinkVerdict::Video { mime, total },
        _ => LinkVerdict::NotVideo,
    }
}

fn write_outcome(stream: &mut TcpStream, head_only: bool, out: &Outcome) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\n\
         Accept-Ranges: bytes\r\nCache-Control: no-store\r\nPragma: no-cache\r\n\
         Connection: close\r\n",
        out.status, out.reason, out.ctype, out.length
    );
    if let Some(cr) = &out.content_range {
        head.push_str(&format!("Content-Range: {cr}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    if head_only {
        return stream.flush();
    }
    match &out.body {
        None => {}
        Some(Body::Bytes(b)) => stream.write_all(b)?,
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use goon_core::db;
    use goon_core::media;
    use goon_core::model::{Item, ItemKind, Status};

    /// Deterministic filler: no allocator noise, so a window can be compared to
    /// the fixture bytewise and a mistake cannot hide behind randomness.
    fn filler(len: usize) -> Vec<u8> {
        (0..len)
            .map(|i| ((i as u64 * 31 + 7) % 251) as u8)
            .collect()
    }

    /// Bytes that sniff as a video container (`RIFF....AVI `) with a body long
    /// enough that windowing is visible.
    fn avi_body(len: usize) -> Vec<u8> {
        let mut b = filler(len);
        b[0..4].copy_from_slice(b"RIFF");
        b[8..12].copy_from_slice(b"AVI ");
        b
    }

    fn get(url: &str, range: Option<&str>) -> (u16, Vec<String>, Vec<u8>) {
        let rest = url.strip_prefix("http://127.0.0.1:").expect("loopback url");
        let (port, path) = rest.split_once('/').expect("path after the port");
        let addr: std::net::SocketAddr = format!("127.0.0.1:{port}")
            .parse()
            .expect("numeric loopback address");
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
            .expect("the media stream refuses a connection");
        let mut req = format!("GET /{path} HTTP/1.1\r\nHost: 127.0.0.1\r\n");
        if let Some(r) = range {
            req.push_str(&format!("Range: {r}\r\n"));
        }
        req.push_str("Connection: close\r\n\r\n");
        stream.write_all(req.as_bytes()).expect("request went out");
        stream.flush().expect("request flushed");
        let mut all = Vec::new();
        stream
            .read_to_end(&mut all)
            .expect("answer read to the close");
        let split = all
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("a header block ended");
        let head = String::from_utf8_lossy(&all[..split]).to_string();
        let mut lines = head.lines();
        let status: u16 = lines
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse().ok())
            .expect("a status line");
        let headers: Vec<String> = lines.map(|l| l.to_ascii_lowercase()).collect();
        (status, headers, all[split + 4..].to_vec())
    }

    fn has(headers: &[String], want: &str) -> bool {
        headers.iter().any(|h| h.starts_with(&format!("{want}:")))
    }

    fn header(headers: &[String], name: &str) -> Option<String> {
        headers
            .iter()
            .find(|h| h.starts_with(&format!("{name}:")))
            .map(|h| h[name.len() + 1..].trim().to_string())
    }

    /// A vault-shaped resolver over an in-memory schema: one item, one stored
    /// video row of `total` bytes. `bytes_range` is the same function the
    /// shipping resolver closes over in `lib.rs`, so what these tests measure is
    /// the read the app actually serves — only without SQLCipher underneath.
    fn vault_fixture(total: usize) -> (Arc<Mutex<rusqlite::Connection>>, i64) {
        let conn = rusqlite::Connection::open_in_memory().expect("in-memory schema");
        db::init_schema(&conn).expect("schema");
        let now = db::now_epoch_text();
        let item = Item {
            id: crate::new_id("v"),
            kind: ItemKind::Game,
            title: "a stored clip".into(),
            original_title: None,
            circle: None,
            status: Status::Downloaded,
            dnf: false,
            rating: None,
            notes: String::new(),
            version: None,
            created_at: now.clone(),
            updated_at: now,
        };
        db::insert_item(&conn, &item).expect("item row");
        assert!(media::put_video(
            &conn,
            &item.id,
            "video/x-msvideo",
            &filler(total)
        ));
        let row: i64 = conn
            .query_row(
                "SELECT id FROM media WHERE item_id = ?1",
                rusqlite::params![&item.id],
                |r| r.get(0),
            )
            .expect("the video row");
        (Arc::new(Mutex::new(conn)), row)
    }

    fn vault_session(total: usize) -> (Arc<AtomicBool>, Session, String) {
        let (conn, row) = vault_fixture(total);
        let locked = Arc::new(AtomicBool::new(false));
        let inner = conn;
        let resolver: VaultResolver = Arc::new(move |id, offset, len| {
            let c = inner.lock().unwrap();
            goon_core::media::bytes_range(&c, id, offset, len).map(|r| VaultWindow {
                mime: r.mime,
                total: r.total,
                bytes: r.bytes,
            })
        });
        let session = Session::start(resolver, locked.clone()).expect("the stream binds");
        let url = session.vault_url(row);
        (locked, session, url)
    }

    /// Six MiB: past one window, so the clip is visible against the row total.
    const ROW: usize = 6 * 1024 * 1024;

    #[test]
    fn every_window_form_answers_the_window_it_names() {
        let (_locked, _session, url) = vault_session(ROW);
        let total = ROW as u64;

        // No `Range:` at all: one window from the front, and nothing cached about
        // it. This row is 6 MiB, so a window is 4 MiB of it and the numbers say so
        // — a whole 6 MiB body over this stream is the answer that stalled on this
        // box (item 66), which is why no route here sends one.
        let (status, headers, body) = get(&url, None);
        assert_eq!(status, 206);
        assert_eq!(body.len() as u64, WINDOW);
        assert_eq!(
            header(&headers, "content-length").as_deref(),
            Some(WINDOW.to_string().as_str())
        );
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some(format!("bytes 0-{}/{}", WINDOW - 1, total).as_str())
        );
        assert!(
            has(&headers, "cache-control")
                && header(&headers, "cache-control")
                    .unwrap()
                    .contains("no-store")
        );

        // an exact window: 206, the content range names it, the bytes are those bytes.
        let (status, headers, body) = get(&url, Some("bytes=0-1023"));
        assert_eq!(status, 206);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some(format!("bytes 0-1023/{total}").as_str())
        );
        assert_eq!(body, filler(1024));

        // `bytes=0-` answered with everything is the trap item 55 measured — this
        // transport clips an open-ended window to one chunk and says the real total.
        let (status, headers, body) = get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(body.len() as u64, WINDOW);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some(format!("bytes 0-{}/{}", WINDOW - 1, total).as_str())
        );

        // the window that runs off the end of the row: the short tail, not padding.
        let tail_start = 5 * 1024 * 1024;
        let (status, headers, body) = get(&url, Some(&format!("bytes={tail_start}-")));
        assert_eq!(status, 206);
        assert_eq!(body.len() as u64, total - tail_start);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some(format!("bytes {}-{}/{total}", tail_start, total - 1).as_str())
        );

        // a suffix range asks for the last N bytes.
        let (status, headers, body) = get(&url, Some("bytes=-2048"));
        assert_eq!(status, 206);
        assert_eq!(body.len(), 2048);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some(format!("bytes {}-{}/{total}", total - 2048, total - 1).as_str())
        );

        // past the end is 416 with the row size — not a 404, because the row
        // exists, which is the distinction goon-core's `bytes_range` keeps.
        let (status, headers, body) = get(&url, Some(&format!("bytes={}-", total + 7)));
        assert_eq!(status, 416);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some(format!("bytes */{total}").as_str())
        );
        assert!(body.is_empty());

        // a bounded request wider than one chunk still answers one chunk: the
        // player asks again, and no response may be asked to carry a whole video.
        let (status, _headers, body) = get(&url, Some(&format!("bytes=0-{}", total - 1)));
        assert_eq!(status, 206);
        assert_eq!(body.len() as u64, WINDOW);
    }

    #[test]
    fn malformed_ranges_are_ignored_not_argued_with() {
        let (_locked, _session, url) = vault_session(ROW);
        for spec in [
            "bytes=1000-999",
            "bytes=0-1,4-5",
            "bytes=abc",
            "items=0-9",
            "garbage",
        ] {
            let (status, headers, body) = get(&url, Some(spec));
            // RFC 9110 says treat an invalid Range as absent; "absent" on this
            // stream is one window from the front, not a whole body.
            assert_eq!(
                status, 206,
                "{spec} must fall back to the one-window answer"
            );
            assert_eq!(body.len() as u64, WINDOW, "{spec}");
            assert!(has(&headers, "cache-control"));
        }
    }

    /// The rule the whole transport rests on, said once in code: a plan with no
    /// window in it becomes one window from the front, and only an empty body is
    /// allowed to answer 200 with no `Content-Range`.
    #[test]
    fn no_route_answers_a_body_whole() {
        assert_eq!(
            clip_whole(Plan::Whole, 1),
            Plan::Partial { start: 0, end: 0 }
        );
        assert_eq!(
            clip_whole(Plan::Whole, WINDOW),
            Plan::Partial {
                start: 0,
                end: WINDOW - 1
            }
        );
        assert_eq!(
            clip_whole(Plan::Whole, WINDOW * 3),
            Plan::Partial {
                start: 0,
                end: WINDOW - 1
            }
        );
        // Nothing to name: an empty row or file keeps its 200-with-no-body answer.
        assert_eq!(clip_whole(Plan::Whole, 0), Plan::Whole);
        // A window that was already planned is nobody's business to widen.
        assert_eq!(
            clip_whole(Plan::Partial { start: 40, end: 99 }, 500),
            Plan::Partial { start: 40, end: 99 }
        );
        assert_eq!(clip_whole(Plan::Unsatisfiable, 500), Plan::Unsatisfiable);
    }

    #[test]
    fn a_wrong_key_and_a_missing_row_are_the_same_nothing() {
        let (_locked, _session, url) = vault_session(ROW);
        let key = url
            .split('/')
            .nth(3)
            .expect("the key sits in the path")
            .to_string();
        let base = url.replace(&format!("{key}/vault"), &format!("{:0>32}x/vault", "dead"));
        let (status, _, _) = get(&base, Some("bytes=0-15"));
        assert_eq!(status, 404);
        let missing = url.replace("/vault/", "/vault/999999");
        let (status, _, _) = get(&missing, Some("bytes=0-15"));
        assert_eq!(status, 404);
    }

    #[test]
    fn locked_answers_the_locked_answer_before_anything_else() {
        let (locked, _session, url) = vault_session(ROW);
        locked.store(true, Ordering::SeqCst);
        // checked before the key and before the row: even a well-formed request
        // for a row this session could read is the locked answer while locked.
        let (status, headers, body) = get(&url, Some("bytes=0-15"));
        assert_eq!(status, 403);
        assert!(!body.starts_with(&filler(8)));
        assert!(has(&headers, "cache-control"));
        locked.store(false, Ordering::SeqCst);
        let (status, _, body) = get(&url, Some("bytes=0-15"));
        assert_eq!(status, 206);
        assert_eq!(body, filler(16));
    }

    #[test]
    fn stop_closes_the_port_for_good() {
        let (_locked, session, url) = vault_session(ROW);
        let (status, _, _) = get(&url, Some("bytes=0-15"));
        assert_eq!(status, 206);
        let addr = url
            .strip_prefix("http://")
            .and_then(|r| r.split('/').next())
            .unwrap()
            .to_string();
        session.stop();
        let err = TcpStream::connect(addr.as_str());
        assert!(err.is_err(), "the port answered after stop(): {addr}");
    }

    #[test]
    fn a_disk_grant_reads_the_current_file() {
        let (_locked, session, _) = vault_session(1024);
        let dir = std::env::temp_dir().join(format!("goon-media-serve-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let file = dir.join("clip.avi");
        let body = avi_body(100_000);
        std::fs::write(&file, &body).expect("fixture file");
        let url = session.grant_disk(file.clone(), "video/x-msvideo".into());

        let (status, headers, body1) = get(&url, Some("bytes=1000-2047"));
        assert_eq!(status, 206);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 1000-2047/100000")
        );
        assert_eq!(body1, &body[1000..2048]);

        // A plain GET is one window, and this file is smaller than a window, so the
        // window is the file — with numbers that say so, which a whole `200` would not.
        let (status, headers, whole) = get(&url, None);
        assert_eq!(status, 206);
        assert_eq!(whole.len(), 100_000);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 0-99999/100000")
        );

        // The same url re-granted is the same grant: re-opening a clip must not
        // mint a second token for one file.
        assert_eq!(
            session.grant_disk(file.clone(), "video/x-msvideo".into()),
            url
        );

        // The file shrank under the grant: the answer follows the file, not the
        // number remembered at grant time. A suffix longer than what is there
        // now is the whole file (RFC 9110), with the *current* length in the
        // content range — the player re-learns the size from that answer.
        std::fs::write(&file, &body[..10]).expect("replaced fixture");
        let (status, headers, tail) = get(&url, Some("bytes=-2048"));
        assert_eq!(status, 206);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 0-9/10")
        );
        assert_eq!(tail, &body[..10]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// #94: an entry inside an archive answers over the same stream as a stored row
    /// or a loose file, and the numbers it answers with are the entry's **unpacked**
    /// size. That is the point of the whole path: no file holding those bytes ever
    /// existed, so a size taken from anywhere else would be somebody else's number.
    #[test]
    fn an_archive_entry_answers_ranges_over_the_session_stream() {
        let (_locked, session, _) = vault_session(1024);
        let b = crate::Scratch::new("goon-archive-serve", "windows");
        let z = b.join("pack.zip");
        let body = avi_body(60_000);
        let file = std::fs::File::create(&z).expect("archive file");
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::FileOptions::<()>::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("clip.avi", opts).expect("entry");
        std::io::Write::write_all(&mut zw, &body).expect("entry bytes");
        zw.finish().expect("central directory");
        // The container is bigger than the entry it holds, so a `total` read from
        // the file would be visibly wrong below.
        assert!(z.metadata().unwrap().len() > body.len() as u64);

        let url = session.grant_archive(z.clone(), "clip.avi".into(), "video/x-msvideo".into());
        let (status, headers, win) = get(&url, Some("bytes=1000-2047"));
        assert_eq!(status, 206);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 1000-2047/60000")
        );
        assert_eq!(win, &body[1000..2048]);

        // A plain GET is one window of the entry, as with a disk grant.
        let (status, headers, head) = get(&url, None);
        assert_eq!(status, 206);
        assert_eq!(head.len(), body.len());
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 0-59999/60000")
        );

        // Past the end of the **entry**, not past the end of the archive file: the
        // file has bytes at that offset and they are not the player's bytes.
        let (status, headers, _) = get(&url, Some(&format!("bytes={}-", body.len() + 1)));
        assert_eq!(status, 416);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes */60000")
        );

        // Re-granting the same entry is the same token, so a player that re-opens a
        // clip keeps its buffer instead of minting a second window into one entry.
        assert_eq!(
            session.grant_archive(z.clone(), "clip.avi".into(), "video/x-msvideo".into()),
            url
        );

        // An entry the archive does not hold is a sentence, not an empty 200 and not
        // a 404 that hides the reason.
        let bad = session.grant_archive(z, "nope.avi".into(), "video/x-msvideo".into());
        let (status, _, answer) = get(&bad, Some("bytes=0-99"));
        assert_eq!(status, 422);
        let said = String::from_utf8_lossy(&answer).to_string();
        assert!(said.contains("nope.avi"), "sentence was: {said}");

        // A grant survives the archive being deleted; the answer says the file is
        // gone rather than serving zeroes, which is the failure #79 refuses
        // everywhere else in this module.
        let gone = b.join("was-here.zip");
        std::fs::write(&gone, b"PK\x05\x06 then nothing").expect("junk archive");
        let url2 = session.grant_archive(gone.clone(), "clip.avi".into(), "video/x-msvideo".into());
        std::fs::remove_file(&gone).expect("removed the archive");
        let (status, _, answer) = get(&url2, Some("bytes=0-99"));
        assert_eq!(status, 422);
        let said = String::from_utf8_lossy(&answer).to_string();
        assert!(said.contains("cannot open"), "sentence was: {said}");
    }

    #[test]
    fn an_archive_grant_is_not_a_way_to_read_a_whole_archive() {
        // The token stands for one entry of one container. Asking it for more than
        // the transport chunk is clipped to the chunk, so no request can make the app
        // allocate an entry it was never going to show.
        let (_locked, session, _) = vault_session(1024);
        let b = crate::Scratch::new("goon-archive-serve", "clip");
        let z = b.join("big.zip");
        let body = avi_body(900_000);
        let file = std::fs::File::create(&z).expect("archive file");
        let mut zw = zip::ZipWriter::new(file);
        let opts = zip::write::FileOptions::<()>::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("clip.avi", opts).expect("entry");
        std::io::Write::write_all(&mut zw, &body).expect("entry bytes");
        zw.finish().expect("central directory");
        let url = session.grant_archive(z, "clip.avi".into(), "video/x-msvideo".into());
        let (status, headers, win) = get(
            &url,
            Some(&format!("bytes=0-{}", media::RANGE_CHUNK + 1000)),
        );
        assert_eq!(status, 206);
        assert!(
            (win.len() as u64) <= media::RANGE_CHUNK,
            "one request asked for {} bytes",
            win.len()
        );
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 0-899999/900000")
        );
    }

    #[test]
    fn grants_stop_at_the_cap_and_the_oldest_goes_first() {
        let (_locked, session, _) = vault_session(1024);
        let dir = std::env::temp_dir().join(format!("goon-media-serve-cap-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("scratch dir");
        let file = dir.join("f");
        std::fs::write(&file, b"x").expect("fixture");
        let first = session.grant_disk(dir.join("f0"), "video/x-msvideo".into());
        for i in 1..=(MAX_GRANTS + 6) {
            session.grant_disk(dir.join(format!("f{i}")), "video/x-msvideo".into());
        }
        assert_eq!(
            session.shared.grants.lock().unwrap().by_token.len(),
            MAX_GRANTS
        );
        let (status, _, _) = get(&first, Some("bytes=0-0"));
        assert_eq!(
            status, 404,
            "the oldest grant must be the one that stopped answering"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ---------- the link branch: a fake host with three manners ----------

    struct FakeHost {
        base: String,
    }

    impl FakeHost {
        /// Three manners, named by the first path segment, so the same code that
        /// decides "may this link play" is pinned against each: honours ranges,
        /// ignores them, answers not-a-video, or answers 404.
        fn start() -> FakeHost {
            let listener = TcpListener::bind("127.0.0.1:0").expect("loopback host");
            let port = listener.local_addr().unwrap().port();
            let body = std::sync::Arc::new(avi_body(300_000));
            std::thread::spawn(move || {
                for accepted in listener.incoming() {
                    let Ok(mut stream) = accepted else { continue };
                    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
                    let mut head = Vec::new();
                    let mut line = Vec::new();
                    {
                        let mut reader = BufReader::new(&stream);
                        loop {
                            line.clear();
                            match reader.read_until(b'\n', &mut line) {
                                Ok(0) | Err(_) => break,
                                Ok(_) => {}
                            }
                            head.extend_from_slice(&line);
                            if line == b"\r\n" || line == b"\n" {
                                break;
                            }
                        }
                    }
                    let text = String::from_utf8_lossy(&head).to_string();
                    let path = text.split_whitespace().nth(1).unwrap_or("").to_string();
                    let range = text
                        .lines()
                        .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                        .and_then(|l| l.split_once(':'))
                        .map(|(_, v)| v.trim().to_string());
                    let answer = Self::answer(&path, range.as_deref(), &body);
                    let _ = stream.write_all(&answer);
                }
            });
            FakeHost {
                base: format!("http://127.0.0.1:{port}"),
            }
        }

        fn answer(path: &str, range: Option<&str>, body: &[u8]) -> Vec<u8> {
            let total = body.len() as u64;
            if path.starts_with("/gone") {
                return b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec();
            }
            if path.starts_with("/html") {
                // a hotlink wall: 206-shaped, but the bytes are a page
                let page = b"<html>log in first</html>";
                return format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Type: text/html\r\n\
                     Content-Range: bytes 0-{}/{}\r\nContent-Length: {}\r\n\r\n",
                    page.len() - 1,
                    total,
                    page.len()
                )
                .into_bytes()
                .into_iter()
                .chain(page.iter().copied())
                .collect();
            }
            if path.starts_with("/ignore") || range.is_none() {
                // the `no-range` manner of item 55: `200` to everything
                return format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: video/x-msvideo\r\n\
                     Content-Length: {total}\r\n\r\n"
                )
                .into_bytes()
                .into_iter()
                .chain(body.iter().copied())
                .collect();
            }
            let spec = range
                .unwrap()
                .strip_prefix("bytes=")
                .unwrap_or("")
                .to_string();
            let (from, to) = spec.split_once('-').unwrap_or((spec.as_str(), ""));
            let start: u64 = from.parse().unwrap_or(0);
            let end = if to.is_empty() {
                (start + WINDOW - 1).min(total - 1)
            } else {
                to.parse::<u64>().unwrap_or(total - 1).min(total - 1)
            };
            if start >= total {
                return format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total}\r\n\
                     Content-Length: 0\r\n\r\n"
                )
                .into_bytes();
            }
            let slice = &body[start as usize..=end as usize];
            format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: video/x-msvideo\r\n\
                 Content-Range: bytes {start}-{end}/{total}\r\n\
                 Content-Length: {}\r\n\r\n",
                slice.len()
            )
            .into_bytes()
            .into_iter()
            .chain(slice.iter().copied())
            .collect()
        }

        fn url(&self, route: &str) -> String {
            format!("{}{route}", self.base)
        }
    }

    #[test]
    fn the_link_probe_asks_the_host_and_believes_the_answer_not_the_header() {
        // #79 point 4, pinned: the verdict comes from a `bytes=0-65535` request,
        // and none of these manners looks at `Accept-Ranges` in either direction.
        let host = FakeHost::start();
        let client = reqwest::Client::new();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();

        let verdict = rt.block_on(probe_link(client.clone(), host.url("/honour")));
        assert!(
            matches!(verdict, LinkVerdict::Video { mime, total } if mime == "video/x-msvideo" && total == 300_000),
            "a host that answers 206 to the probe must read as streamable"
        );

        let verdict = rt.block_on(probe_link(client.clone(), host.url("/ignore")));
        assert!(
            matches!(verdict, LinkVerdict::IgnoresRange { declared: Some(n) } if n == 300_000),
            "a 200 to a range request is the answer that cannot be seeked (item 55)"
        );

        let verdict = rt.block_on(probe_link(client.clone(), host.url("/html")));
        assert!(
            matches!(verdict, LinkVerdict::NotVideo),
            "a 200-or-206 HTML wall is not a video"
        );

        let verdict = rt.block_on(probe_link(client.clone(), host.url("/gone")));
        assert!(matches!(verdict, LinkVerdict::Status(404)));
    }

    #[test]
    fn a_link_grant_forwards_the_window_and_refuses_a_whole_file() {
        let host = FakeHost::start();
        let (_locked, session, _) = vault_session(1024);
        let client = reqwest::Client::new();
        let body = avi_body(300_000);

        let url = session.grant_link(
            host.url("/honour"),
            "video/x-msvideo".into(),
            300_000,
            client.clone(),
        );
        let (status, headers, got) = get(&url, Some("bytes=1000-2047"));
        assert_eq!(status, 206);
        assert_eq!(
            header(&headers, "content-range").as_deref(),
            Some("bytes 1000-2047/300000")
        );
        assert_eq!(got, &body[1000..2048]);

        // `bytes=0-` through the proxy is one chunk, not the origin's whole body.
        let (status, _, got) = get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(got.len() as u64, WINDOW.min(300_000));

        // A host that stopped honouring ranges after the probe is refused with
        // its own answer, not swallowed: grant it directly to get past the probe.
        let lazy = session.grant_link(
            host.url("/ignore"),
            "video/x-msvideo".into(),
            300_000,
            client.clone(),
        );
        let (status, _, _) = get(&lazy, Some("bytes=0-1023"));
        assert_eq!(
            status, 502,
            "a 200 to a range request must not become a body"
        );

        // Re-granting the same link reuses the grant.
        assert_eq!(
            session.grant_link(
                host.url("/honour"),
                "video/x-msvideo".into(),
                300_000,
                client
            ),
            url
        );

        let (status, _, _) = get(&url, Some("bytes=400000-"));
        assert_eq!(status, 416);
    }

    #[test]
    fn plan_names_every_window() {
        assert_eq!(plan(None, 100), Plan::Whole);
        assert_eq!(
            plan(Some("bytes=0-99"), 100),
            Plan::Partial { start: 0, end: 99 }
        );
        assert_eq!(
            plan(Some("bytes=40-"), 100),
            Plan::Partial { start: 40, end: 99 }
        );
        assert_eq!(
            plan(Some("bytes=-10"), 100),
            Plan::Partial { start: 90, end: 99 }
        );
        assert_eq!(
            plan(Some("bytes=50-1000000000"), 100),
            Plan::Partial { start: 50, end: 99 }
        );
        // one chunk, always: even a request that spans a 400 MiB row
        assert_eq!(
            plan(Some("bytes=0-"), 400 * 1024 * 1024),
            Plan::Partial {
                start: 0,
                end: WINDOW - 1
            }
        );
        assert_eq!(plan(Some("bytes=100-"), 100), Plan::Unsatisfiable);
        assert_eq!(plan(Some("bytes=-0"), 100), Plan::Unsatisfiable);
        assert_eq!(plan(Some("bytes=0-"), 0), Plan::Unsatisfiable);
        assert_eq!(plan(Some("bytes=-5"), 0), Plan::Unsatisfiable);
        // starts past the end of the row: the 416 answer says where the file
        // stops, which is more than "no header" would — that wins over calling
        // the inverted end malformed.
        assert_eq!(plan(Some("bytes=1000-999"), 100), Plan::Unsatisfiable);
        // inside the row but malformed (end before start): ignore the header.
        assert_eq!(plan(Some("bytes=50-49"), 100), Plan::Whole);
        assert_eq!(plan(Some("bytes=0-1,4-5"), 100), Plan::Whole);
        assert_eq!(plan(Some("bytes="), 100), Plan::Whole);
        assert_eq!(plan(Some("items=0-9"), 100), Plan::Whole);
        assert_eq!(plan(Some("bytes=x-y"), 100), Plan::Whole);
    }
}
