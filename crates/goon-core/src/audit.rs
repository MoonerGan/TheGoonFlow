// The repo's own fixture audit: **no tracked file may name a real item on a
// content site.** This repository is public, and a committed url that addresses
// one specific post, gallery, thread or file is a fact about somebody's library
// — unrecoverable once pushed, even when the item itself is publicly reachable,
// because what it discloses is which items someone keeps.
//
// So the rule the audit enforces is:
//
//   * a committed fixture url must be **self-evidently fake**: placeholder ids
//     (`9000001`), placeholder hashes (`1111…aaaa`), `example.org`, `x.to`,
//     `.invalid`/`.localhost`, or a loopback address. A fixture that is obviously
//     made up is the only kind an audit can check without guessing, and this audit
//     is not allowed to guess.
//   * an url counts as **naming one item** when a number sits anywhere in its
//     address: a query id, a `/post/show/`, a `/g/` or `/s/` pair, a `<slug>.<NNN>`
//     thread, a `/images/` or `/upload/` store, a content hash, a numeric file stem,
//     **a digit run inside a file name** (`/2026-11-9000015_first.png`) or a
//     product-code digit tail (`works/RJ4812345.jpg`). Every one of those must then
//     read as a placeholder. The blind spot that remains is an un-numbered file: a
//     hex-named static asset or a tile sheet is not an item and cannot be policed.
//   * a **live probe** cannot use a fake url — it would "succeed" by being
//     refused, and the printout would then describe a policy no host holds. So a
//     live probe takes its target from the environment (`probe_url` in the
//     desktop crate) and says out loud when it was given none.
//
// It runs inside the suite because a rule nobody runs is a rule nobody keeps:
// the sweep that found this repo's 33 such urls found them in files that had
// already been reviewed and merged.
#![cfg(test)]
use std::collections::BTreeSet;

/// Tracked text files are the surface. `git ls-files` is the list, which is
/// also what keeps the audit honest: an untracked file (the operator's own
/// probe case list, say) may hold real urls precisely because it never
/// leaves the machine.
fn tracked_text_files(root: &std::path::Path) -> Result<Vec<String>, String> {
    let out = std::process::Command::new("git")
        .args(["ls-files"])
        .current_dir(root)
        .output()
        .map_err(|e| format!("git ls-files: {e}"))?;
    if !out.status.success() {
        return Err("git ls-files exited non-zero".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    Ok(text
        .lines()
        .map(str::trim)
        .filter(|f| {
            [
                ".rs", ".md", ".ts", ".svelte", ".js", ".mjs", ".json", ".toml", ".ps1", ".css",
                ".html", ".yml", ".yaml", ".txt", ".example", ".conf", ".slim",
            ]
            .iter()
            .any(|e| f.ends_with(e))
        })
        .map(str::to_string)
        .collect())
}

/// Where a url stops: the delimiters a url appears between in Rust,
/// Markdown and JSON.
const URL_END: [char; 12] = [
    '"', '\'', '`', ')', ']', '<', '>', ' ', '\t', ',', ';', '\\',
];

/// Path+query only: ids live there, and a host or a port is not an item.
fn address_of(url: &str) -> String {
    let after = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    match after.find('/') {
        Some(i) => after[i..].to_ascii_lowercase(),
        None => String::new(),
    }
}

/// Digit-run length of the tail of a `key=value` pair.
fn value_digits(v: &str) -> usize {
    v.chars().take_while(|c| c.is_ascii_digit()).count()
}

/// Hosts that **cannot** name a real item, whatever their path looks like, because
/// the address itself is reserved for not-existing: `example.*` and `.invalid`/
/// `.localhost` are reserved by IANA (RFC 6761 / RFC 2606), the loopback literals
/// are this repo's fixture hosts, and `x.to` is the repo's standing stand-in.
/// Every one of these is part of the house's self-evidently-synthetic vocabulary,
/// so a url carrying one is exempt from the id rule — it is the *host* that is
/// obviously made up, not the id.
fn reserved_host(url: &str) -> bool {
    let after = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let host = after
        .split('/')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    host == "x.to"
        || host.ends_with(".example.org")
        || host.ends_with(".example.com")
        || host.ends_with(".example.net")
        || host.ends_with(".example")
        || host == "example.org"
        || host == "example.com"
        || host == "example.net"
        || host.ends_with(".invalid")
        || host.ends_with(".localhost")
        || host == "localhost"
        || host.starts_with("127.")
        || host == "[::1]"
        || host == "::1"
}

/// A url is *content-shaped* when it addresses one item rather than a site:
/// a file on a CDN, a numbered post, a gallery, a thread. Site roots and
/// documentation links are not content.
fn content_shaped(url: &str) -> bool {
    if reserved_host(url) {
        return false;
    }
    let a = address_of(url);
    let seg: Vec<&str> = a.split('/').filter(|s| !s.is_empty()).collect();
    // a booru file link: the file, with the post id as its query
    let file_link = [
        ".gif?", ".jpg?", ".jpeg?", ".png?", ".webp?", ".mp4?", ".webm?",
    ]
    .iter()
    .any(|e| a.contains(e));
    // ?id=NNNN or &id=NNNN (a post page or a dapi call)
    let named_post = a
        .split(['?', '&'])
        .any(|kv| kv.strip_prefix("id=").is_some_and(|v| value_digits(v) >= 4))
        || a.contains("/post/show/");
    // a forum thread addressed as <slug>.<numeric id> (f95)
    let thread = seg.iter().any(|s| {
        s.contains('.')
            && s.rsplit('.')
                .next()
                .is_some_and(|t| value_digits(t.trim_end_matches('/')) >= 3)
    });
    // a file store, or the e-hentai gallery/show shapes: /g/<gid>/…, /s/<key>/…
    let store = a.contains("/images/") || a.contains("/upload/");
    let eh = seg.windows(2).any(|w| {
        (w[0] == "g" || w[0] == "s")
            && w[1]
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit() || c.is_ascii_hexdigit())
            && w[1].len() >= 4
    });
    // a content hash sitting in the path
    let hash = seg.iter().any(|s| {
        s.len() >= 16
            && s.chars().all(|c| c.is_ascii_hexdigit())
            && s.chars().any(|c| c.is_ascii_digit())
    });
    // a file named by its number alone (a CDN whose file name is a timestamp)
    let numeric_file = seg.iter().any(|s| {
        let stem = s.split('.').next().unwrap_or(s);
        stem.len() >= 6 && stem.chars().all(|c| c.is_ascii_digit())
    });
    // a number **inside a file name**. An attachment host names its file by date
    // and attachment id — `/2026-11-9000015_first.png` — and not one of the
    // clauses above can see that id: `-`, `_` and `.` are file-name punctuation,
    // not path separators, so the id is neither a path segment nor a numeric stem.
    // Before this clause the audit did not look at such a url at all, which is how
    // a real attachment url stayed green: `placeholders_only` reads the id inside
    // the name perfectly well, it was simply never reached.
    let named_by_number = seg.iter().any(|s| {
        s.split(['.', '-', '_'])
            .any(|p| p.len() >= 4 && p.chars().all(|c| c.is_ascii_digit()))
    });
    // a product code bolted onto the file name (`works/RJ4812345.jpg`): the
    // letters are the store's grammar and the digits are the item.
    let product_code = seg
        .iter()
        .any(|s| digit_tail(s.split('.').next().unwrap_or(s), 4));
    file_link
        || named_post
        || thread
        || store
        || eh
        || hash
        || numeric_file
        || named_by_number
        || product_code
}

/// True when `s` is letters followed by at least `min` digits (`RJ4812345`). The
/// letters carry no information — they say which store, not which item — so the
/// digit tail is what addresses one specific work.
fn digit_tail(s: &str, min: usize) -> bool {
    let letters = s.chars().take_while(|c| c.is_ascii_alphabetic()).count();
    if letters < 2 {
        return false;
    }
    let digits: String = s.chars().skip(letters).collect();
    digits.len() >= min && digits.chars().all(|c| c.is_ascii_digit())
}

/// An id is obviously a placeholder when it is one repeated digit, a `1`
/// followed by nothing but zeros, or starts with `9` (the range the sweep
/// chose). Real content ids are handed out by the site and are not shaped
/// like that: an assigned post id or gallery id is seven or eight digits that
/// start with 1-8, and none of them are made of one repeated character.
fn id_is_placeholder(id: &str) -> bool {
    if id.len() < 4 || !id.chars().all(|c| c.is_ascii_digit()) {
        return true; // too short to name a specific item
    }
    if id.chars().all(|c| c == id.chars().next().unwrap()) || id.starts_with('9') {
        return true;
    }
    if id.starts_with('1') && id[1..].chars().all(|c| c == '0') {
        return true;
    }
    // a four-digit year is a date, not an item number: attachment urls carry
    // one (`/2026-11-<attach>.jpg`) and policing it would bury the finding.
    // A real assigned id is longer than this and never a year.
    if id.len() == 4 {
        let year: i32 = id.parse().unwrap_or(0);
        if (1900..=2199).contains(&year) {
            return true;
        }
    }
    // counting up or down: `0123456789`, `123456`. An assigned id can be
    // lucky enough to look like this, and that is the accepted cost of the
    // rule - the alternative is an audit that has to guess.
    let d: Vec<i32> = id.chars().map(|c| c as i32 - 48).collect();
    let up = d.windows(2).all(|w| w[1] - w[0] == 1);
    let down = d.windows(2).all(|w| w[0] - w[1] == 1);
    up || down
}

/// A content hash is a placeholder when it barely varies: at most four
/// distinct characters (`1111…aaaa`), or it counts up from zero.
fn hash_is_placeholder(h: &str) -> bool {
    let distinct: BTreeSet<char> = h.chars().collect();
    distinct.len() <= 4 || h.starts_with("0123456789abcdef") || h.starts_with("0123456789")
}

/// Every id-like token in the address must read as a placeholder, or the url
/// names a real item.
fn placeholders_only(url: &str) -> bool {
    let flat: String = address_of(url)
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { ' ' })
        .collect();
    for tok in flat.split(' ').filter(|t| !t.is_empty()) {
        let all_digits = tok.chars().all(|c| c.is_ascii_digit());
        if all_digits && tok.len() >= 4 && !id_is_placeholder(tok) {
            return false;
        }
        // a product code: `rj4812345` — the letters name the store, the digits name
        // the item, so the digits have to read as a placeholder like any other id.
        if digit_tail(tok, 4) {
            let letters = tok.chars().take_while(|c| c.is_ascii_alphabetic()).count();
            let digits: String = tok.chars().skip(letters).collect();
            if !id_is_placeholder(&digits) {
                return false;
            }
        }
        let all_hex = tok.chars().all(|c| c.is_ascii_hexdigit());
        let has_digit = tok.chars().any(|c| c.is_ascii_digit());
        if all_hex && has_digit && tok.len() >= 16 && !hash_is_placeholder(tok) {
            return false;
        }
    }
    true
}

#[test]
fn fixture_urls_in_the_repo_are_never_real() {
    // crates/goon-core -> the repository root
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .expect("crates/goon-core sits two levels below the repo root")
        .to_path_buf();
    if !root.join(".git").exists() {
        eprintln!(
            "SKIP fixture audit: {} is not a git checkout",
            root.display()
        );
        return;
    }
    let files = match tracked_text_files(&root) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("SKIP fixture audit: {e}");
            return;
        }
    };
    let mut bad: Vec<String> = Vec::new();
    let mut seen = 0usize;
    let mut bad_local: Vec<String> = Vec::new();
    let mut seen_local = 0usize;
    for f in &files {
        let Ok(text) = std::fs::read_to_string(root.join(f)) else {
            continue; // binary, or a path this checkout cannot open
        };
        for (i, line) in text.lines().enumerate() {
            let mut rest = line;
            while let Some(i0) = rest.find("http") {
                let from = &rest[i0..];
                let url = &from[..from.find(URL_END).unwrap_or(from.len())];
                rest = &from[url.len().max(1)..];
                if !content_shaped(url) {
                    continue;
                }
                seen += 1;
                if !placeholders_only(url) {
                    bad.push(format!("{f}:{}  {url}", i + 1));
                }
            }
            for path in local_paths_in(line) {
                seen_local += 1;
                if names_someones_library(&path, line) {
                    bad_local.push(format!("{f}:{}  {path}", i + 1));
                }
            }
        }
    }
    println!(
        "fixture audit: {} tracked text files, {seen} content-shaped urls, {} not obviously fake",
        files.len(),
        bad.len()
    );
    // A second line, deliberately: the first one is quoted verbatim in docs and in
    // review records, so changing its wording would silently invalidate every past
    // measurement of it. The local-path half is reported as its own number.
    println!(
        "local-path audit: {seen_local} local path mentions, {} not obviously fake",
        bad_local.len()
    );
    assert!(
        bad.is_empty(),
        "these committed urls name a real item, which discloses part of someone's library:\n{}\n\
         make them self-evidently fake (placeholder id, example.org, x.to). If this is a live \
         probe, take the url from the environment instead - probe_url in the desktop crate.",
        bad.join("\n")
    );
    assert!(
        bad_local.is_empty(),
        "these committed local paths look like a real folder on someone's machine, which \
         discloses part of someone's library just as surely as a real url does - it names the \
         machine, the folder layout and the item:\n{}\n\
         make them self-evidently fake (a user folder called `example`, names like `clip-one`, \
         `some folder`). Keep the **shape** the test depends on - a drive letter, a `%20` \
         nesting, a bracketed group tag, percent-encoded non-ASCII - and change only the names. \
         If the path is a real one the app itself uses (its own data dir, a probe's scratch \
         folder), add it to the exempt list in `local_paths_in` and say why.",
        bad_local.join("\n")
    );
}

// ---------- the local-path half of the same rule ----------
//
// Why this exists at all: the repo once carried six local `file:///` fixtures pointing into
// `Videos` and `Documents\...\Media` under a **real user folder** on the operator's machine,
// copied out of a real bookmark export into a `#[cfg(test)]` array in `ingest.rs` and into a
// bookmark HTML string in `bookmarks.rs`. Writing that path here would be the same leak in a
// different file, which is the point of this half of the rule. The url half above never saw
// them. It looks for `http`, and a local path has no host and no id token - the **folder and
// file names are themselves the identifiers**, which is exactly what makes a real one a leak in
// a public repository. A rule with one check is a rule with a hole in it.

/// A user folder that is self-evidently invented, so a path under it cannot name a real
/// person's machine. Deliberately short: the burden is on the fixture to declare itself fake.
fn fake_user_folder(seg: &str) -> bool {
    matches!(
        seg.to_ascii_lowercase().as_str(),
        "example"
            | "exampleuser"
            | "you"
            | "u"
            | "user"
            | "someuser"
            | "someone"
            | "fake"
            | "op"
            | "tester"
    )
}

/// Documented fake names. A line carrying one of these is a fixture that has declared itself,
/// so a `%20` or a bracket group inside it is a **shape** under test and not a leak. Written
/// in lower case and matched against a lower-cased line.
const FAKE_MARKERS: &[&str] = &[
    "example",
    "examplegroup",
    "example folder",
    "sample",
    "some folder",
    "some_folder",
    "my folder",
    "clip-one",
    "clip one",
    "fix one",
    "some item",
    "test media",
    "dummy",
    "path/to",
    "c:/path",
    "/tmp/",
    "サンプル", // "sample"
    "例の動画", // "example video"
    "goon-viewer-probe",
    "goon-filter-probe",
    "goon-exit-test",
    "goon-panic-sandbox",
];

/// A character that cannot be part of a path written inside source text or a document, so it
/// ends one. Written as a function rather than a `matches!` list because `'}'` inside a macro
/// in a closure is exactly the kind of thing that makes a parser complain, and a name is
/// clearer than the list anyway. `]` is deliberately **not** in the list: a real release-group
/// tag is part of the folder name (`[Group] something.mp4`), so ending a path there would
/// truncate the one shape most worth catching.
fn path_end(c: char) -> bool {
    matches!(
        c,
        '"' | '\'' | '`' | '<' | '>' | ' ' | ')' | '}' | '\r' | '\n' | ','
    )
}

/// The `file:///…` occurrences and the bare drive-letter ones on one line. Split on the
/// characters that cannot appear in a path inside source text, so a fixture in Rust, JS,
/// Markdown or HTML all read the same way.
fn local_paths_in(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(i0) = rest.find("file:///") {
        let from = &rest[i0..];
        let end = from.find(path_end).unwrap_or(from.len());
        let path = &from[..end];
        if path.len() > "file:///".len() {
            out.push(path.to_string());
        }
        rest = &from[path.len().max(1)..];
    }
    // A bare drive-letter path with no scheme - `X:\…` - is the same disclosure wearing
    // different clothes: it is what a real export looks like once the scheme is stripped,
    // and it is how a doc or a note quotes one. It is collected when it carries a
    // tell-tale, which includes **any path under a `Users` folder, and any media file on
    // any drive**: a library is not obliged to sit under a `Users` folder on the system
    // drive, and a clip filed on a second drive names the drive layout and the item just as
    // directly. That is why this half cannot stop at a username.
    // The letter has to stand **alone** in front of the colon. Without that test the scan
    // reads the end of a url scheme as a drive letter - the last letter of `https`, then
    // `:/`, then the url's path - so every CDN link in the repository would come back
    // reported as a local path, and a rule with that many false positives gets switched off
    // rather than obeyed. The same test also keeps a `file:///` path out of this half: it is
    // already collected once by its scheme, so it is not counted twice.
    let bytes = line.as_bytes();
    let mut i = 0usize;
    while i + 2 < bytes.len() {
        let standalone = i == 0
            || (!(bytes[i - 1] as char).is_ascii_alphanumeric()
                && !matches!(bytes[i - 1], b'/' | b'\\' | b'.' | b'%' | b'-' | b':'));
        let drive = standalone
            && (bytes[i] as char).is_ascii_alphabetic()
            && bytes[i + 1] == b':'
            && matches!(bytes[i + 2], b'\\' | b'/');
        if !drive {
            i += 1;
            continue;
        }
        // Every delimiter `path_end` accepts is ASCII, so `j` always stops on a character
        // boundary and the slice below cannot panic on multi-byte UTF-8.
        let mut j = i + 3;
        while j < bytes.len() && !path_end(bytes[j] as char) {
            j += 1;
        }
        let path = &line[i..j];
        let flat = path.to_ascii_lowercase().replace('\\', "/");
        if flat.contains("users")
            || media_extension(&flat)
            || flat.contains('[')
            || percent_coded(&flat)
        {
            out.push(path.to_string());
        }
        i = j;
    }
    out
}

/// One of the extensions a media library is made of, at the end of the path.
fn media_extension(flat: &str) -> bool {
    [
        ".mp4", ".mkv", ".webm", ".avi", ".mov", ".wmv", ".flv", ".png", ".jpg", ".jpeg", ".gif",
        ".webp", ".avif",
    ]
    .iter()
    .any(|e| flat.ends_with(e))
}

/// Any `%XX` run, which is what a real folder name looks like once something has to
/// quote it. `substr` semantics on purpose: `t[..2]` is ASCII hex here by construction.
fn percent_coded(flat: &str) -> bool {
    flat.split('%')
        .skip(1)
        .any(|t| t.len() >= 2 && t[..2].bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Paths that declare themselves not somebody's library: build output, the repository's
/// own checkout, the OS temp folder this application's probes write into, and the
/// placeholder roots the test suite uses (`C:/no-such-dir/…`, `C:/dir/…`). Kept short for
/// the same reason as `FAKE_MARKERS` - the burden is on the path to be obviously not a
/// person's, and a long list here would be the rule quietly giving up.
fn declared_root(flat: &str) -> bool {
    [
        "no-such-dir",
        "does-not-exist",
        "nonexistent",
        "c:/dir/",
        "appdata/local/temp",
        "/temp/",
        "/tmp/",
        "/target/",
        "c:/source/thegoonflow",
        "program files",
        "c:/path",
        "path/to",
    ]
    .iter()
    .any(|r| flat.contains(r))
}

/// True when a local path reads like a folder that exists on someone's disk rather than an
/// invented fixture. Four tell-tales, in order of how much they give away:
///
/// 1. a user folder that is not one of the invented names - the username is the disclosure;
/// 2. a percent-encoded name (`%20`, or any `%XX` run): real folder names are what get
///    percent-encoded, and an invented fixture normally just writes the space;
/// 3. a **media file on any drive**: a clip filed on a second drive needs no username to say
///    which item sits in whose library, which is why this rule cannot stop at a `Users` folder;
/// 4. a bracketed group tag (`[Group]`): the tag names a real release group and whatever
///    surrounds it names a real item.
///
/// A path escapes in exactly two ways, both of which are a declaration rather than a
/// judgement: the line carries a name from `FAKE_MARKERS`, or the path sits under a root in
/// `declared_root` (an invented user folder, build output, this checkout's own tree, the
/// temp folder the probes write into, `C:/no-such-dir`). Both lists are kept short on
/// purpose: the burden is on the fixture to be obviously fake, and an exemption list that
/// grows is a rule quietly stopping.
fn names_someones_library(path: &str, line: &str) -> bool {
    let low_line = line.to_ascii_lowercase();
    let flat = path
        .to_ascii_lowercase()
        .replace("\\\\", "/")
        .replace('\\', "/");
    if FAKE_MARKERS.iter().any(|m| low_line.contains(m)) || declared_root(&flat) {
        return false;
    }
    if flat.contains("users/") {
        let user = flat
            .split("users/")
            .nth(1)
            .and_then(|rest| rest.split('/').next())
            .unwrap_or("");
        // An invented user folder is the fixture declaring itself; anything else under a
        // `Users` folder is somebody's account.
        return !fake_user_folder(user);
    }
    if percent_coded(&flat) || media_extension(&flat) {
        return true;
    }
    flat.contains('[') && flat.contains(']')
}

/// The local-path half has to fail on the thing it exists for, or it is decoration.
///
/// Like `the_audit_refuses_a_real_shaped_url`, these are assembled at run time: this file is
/// a tracked text file, so a library-shaped path written out in full here would be -
/// correctly - flagged by the audit above. The prefix pieces below are how it stays a test
/// about the shape without becoming the leak it is checking for.
#[test]
fn the_audit_refuses_a_real_shaped_local_path() {
    let scheme = String::from("file:") + "//" + "/";
    let users = String::from("C:/") + "Users" + "/";
    let users_win = String::from("C:") + "\\" + "Users" + "\\";
    let user = "Admin";
    let group_a = "Kimochi";
    let item_a = "Cissia";
    let cjk = "%E3%82%A2%E3%83%8B%E3%83%A1";
    for path in [
        // 1. a bare file name in someone's Videos folder: the user folder is the disclosure
        format!("{scheme}{users}{user}/Videos/clip.mp4"),
        // 2. percent-encoded folder names, which is what a real export looks like
        format!("{scheme}{users}{user}/Documents/New%20folder/Media/Group/clip%20name.mp4"),
        // 3. a bracketed release-group tag with an escaped apostrophe
        format!("{scheme}{users}{user}/Videos/[{group_a}]%20{item_a}%27s%20clip/fix.mp4"),
        // 4. percent-encoded non-ASCII folder and file names
        format!("{scheme}{users}{user}/Media/[{cjk}]/clip.mp4"),
        // the same disclosure with the scheme stripped, which is how a bookmark import
        // leaves it in a note or a doc
        format!("{users_win}{user}\\Videos\\clip.mp4"),
        // and the case a `Users`-only rule cannot see at all: a media file on another
        // drive, with no username anywhere in it. The drive layout and the item name are
        // still somebody's library.
        String::from("file:") + "//" + "/D:/Videos/some-clip-name.mp4",
        String::from("D:") + "\\" + "Media" + "\\" + "some-group-release-2025" + "\\" + "clip.mp4",
    ] {
        assert!(
            local_paths_in(&path).contains(&path),
            "{path} should be found by the scanner at all"
        );
        assert!(
            names_someones_library(&path, &path),
            "{path} should read as a real library path"
        );
    }

    // And the fixtures this repository actually uses have to pass, or the rule is noise:
    // every one of these keeps a shape the tests depend on (drive letter, `%20` nesting,
    // bracketed group, percent-encoded CJK) while naming nothing real.
    for path in [
        "file:///C:/Users/example/Videos/clip-one.mp4",
        "file:///C:/Users/example/Documents/Example%20folder/Media/ExampleGroup/ExampleGroup_Animations_2025-08_Update/sample%20clip%20one%20two.mp4",
        "file:///C:/Users/example/Videos/[ExampleGroup]%20Sample's%20clip%20animation/fix%20one.mp4",
        "file:///C:/Users/example/Documents/Example%20folder/Media/[%E3%82%B5%E3%83%B3%E3%83%97%E3%83%AB]/[%E3%82%B5%E3%83%B3%E3%83%97%E3%83%AB]%20%E4%BE%8B%E3%81%AE%E5%8B%95%E7%94%BB.mp4",
        "file:///C:/Users/u/Videos/clip.mp4",
        "C:\\Users\\you\\Downloads\\bookmarks.html",
        "C:\\Users\\op\\build\\release\\GoonFlow.exe",
        "file:///tmp/goon-viewer-probe/media/pic.png",
        // the declared roots: a fixture directory that announces it does not exist, the
        // build output, and this checkout's own tree
        "C:/no-such-dir/b-9000013.mp4",
        "C:/dir/file.mp4",
        "C:\\Source\\TheGoonFlow\\target\\release\\GoonFlow.exe",
    ] {
        assert!(
            !names_someones_library(path, path),
            "{path} should read as an invented fixture"
        );
    }

    // Percent-encoding must be decided on the encoding, not on any `%`: a fixture that
    // writes the space out (`Some folder`) is not the same as one that encodes it.
    let enc = format!("{scheme}{users}example/clip%20name.mp4");
    assert!(
        !names_someones_library(&enc, &enc),
        "example is a fake user"
    );
}

/// The half that matters: the audit has to catch what it exists for. These
/// urls are assembled at run time so that this file does not itself contain
/// a content-shaped url that the audit above would - correctly - flag.
#[test]
fn the_audit_refuses_a_real_shaped_url() {
    let (booru, eh, cdn) = ("rule34", "e-hentai", "wimg.rule34");
    let (post, gid, key, thread) = (1234987u64, 2468135u64, "deadbeef01", 321420u64);
    let (att_host, attach, work) = ("attachments.f95zone", 4812345u64, 4812345u64);
    for url in [
        format!("https://{booru}.xxx/index.php?page=post&s=view&id={post}"),
        format!("https://{booru}.xxx/post/show/{post}"),
        format!(
            "https://{cdn}.xxx//images/9000/{}abcd.jpeg?{post}",
            "a".repeat(28)
        ),
        format!(
            "https://{cdn}.xxx/images/9001/{}.jpeg",
            "a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6"
        ),
        format!("https://{eh}.org/g/{gid}/{key}/"),
        format!("https://{eh}.org/s/{key}/{gid}-7"),
        format!("https://f95zone.to/threads/some-game-name.{thread}/"),
        format!("https://f95zone.to/data/avatars/m/9005/{}.jpg", 1121990u64),
        format!("https://i.4cdn.org/h/{}.jpg", 1743761874698456u64),
        // The two shapes that used to be invisible to this audit: an id that lives
        // **inside a file name**, and a product code bolted onto one. Both name one
        // specific file on a real content host, which is the whole thing the audit
        // exists for; the file-name clauses simply could not reach the digits.
        format!("https://{att_host}.to/2023-09-{attach}_cover.png"),
        format!("https://img.dlsite.jp/works/RJ{work}.jpg"),
    ] {
        assert!(content_shaped(&url), "{url} should count as content");
        assert!(
            !placeholders_only(&url),
            "{url} should NOT read as a placeholder"
        );
    }
    // and the fakes this repo actually uses must pass, or the audit is noise
    for url in [
        "https://rule34.xxx/index.php?page=post&s=view&id=9000004",
        "https://wimg.rule34.xxx//images/9001/1111111111111111111111111111aaaa.gif?9000001",
        "https://e-hentai.org/g/9000009/0123456789/",
        "https://e-hentai.org/s/aaaaaaaaaa/9000009-7",
        "https://f95zone.to/threads/some-game.9000013/",
        "https://attachments.f95zone.to/2026-11-9000015_third.jpg?sig=1&t=24",
        "https://i.4cdn.org/h/1000000000000.jpg",
        "https://rule34.xxx/index.php?page=post&s=view&id=123456",
        // The shapes #73's page fixtures use, and the two this audit newly started
        // looking at. Each one is content-shaped now, so the id inside the name has
        // to read as a placeholder — `9000015` is the house's `9`-range series and
        // `2026`/`11` are the date a dated path always carries (a four-digit year is
        // a date, not an item number, `id_is_placeholder`).
        "http://attachments.f95zone.to/2026-11-9000015_first.png",
        "http://attachments.f95zone.to/2026-11-9000016_second.png",
        "https://img.dlsite.jp/works/RJ123456.jpg",
        // e-hentai's own file host. The old list called this a site link; that was
        // wrong — `/w/02/546/900009-aaaaaaaaaa.webp` addresses one specific file,
        // which is why it now counts as content. It stays allowed because the gid
        // (`900009`) and the key (`aaaaaaaaaa`) are both placeholder-shaped.
        "https://ehgt.org/w/02/546/900009-aaaaaaaaaa.webp",
    ] {
        assert!(content_shaped(url), "{url} should count as content");
        assert!(placeholders_only(url), "{url} should read as a placeholder");
    }
    // reserved hosts are exempt whatever they carry: the address itself cannot
    // exist, so no item of anyone's can live behind it. `127.0.0.1` and `.invalid`
    // are the repo's own fixture vocabulary, so they belong with `example.org`.
    for url in [
        "https://example.org/images/55/66/556677889900aabbccddeeff1122334455.mp4?7654321",
        // a NON-placeholder id on a reserved host is still not an item disclosure,
        // which is the whole point of exempting the host rather than the digits
        "http://127.0.0.1:50123/4812345_first.png",
        "http://cdn.invalid/4812345_first.png",
        "http://localhost:8123/g/1234567/abcdef0123/",
    ] {
        assert!(!content_shaped(url), "{url} sits on a reserved host");
    }
}

/// And the shapes that are *not* one item must not be policed, or the audit
/// gets switched off by its own noise. This is also where the audit's limits
/// are written down. What it looks for is a **number** — in a path segment, in a
/// file name, in a query, or as a product-code digit tail — because that is what
/// addresses one item. So the accepted blind spot is an un-numbered file: a site's
/// own static asset or a tile sheet named by a hex build stamp is outside what this
/// can see, exactly as it always was. What is no longer in the blind spot is a file
/// whose name carries its id (`/2026-11-9000015_first.png`), which the file-name
/// clauses now reach.
#[test]
fn site_links_are_not_content() {
    for url in [
        "https://rule34.xxx",
        "https://e-hentai.org/",
        "https://exhentai.org/g/",
        "https://rule34.xxx/index.php?page=post&s=view&id=1",
        "https://www.dlsite.com/maniax/work/=/product_id/RJ1.html",
        "https://i.4cdn.org/",
        "http://127.0.0.1:9004/a/b.webm",
        "https://docs.rs/rusqlite",
        // the accepted limit, pinned: a static asset named by a hex stamp, and a
        // sheet that carries no number at all, are not items
        "https://www.f95zone.to/css/sprites-4940c0f9.png",
        "https://ehgt.org/w/spreadsheet.webp",
    ] {
        assert!(!content_shaped(url), "{url} is a site/link, not an item");
    }
}
