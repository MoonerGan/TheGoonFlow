//! #134: the tool list is generated from the app, not copied into this crate.
//!
//! `tauri::generate_handler![…]` in `apps\desktop\src-tauri\src\lib.rs` is the only place that
//! knows which commands exist. A hand-kept copy of it here would drift the first time a command
//! is added, and a `tools/list` that names a command the app does not have is worse than no
//! list: the client is told the door exists. So the build script reads the macro and fails the
//! build when this crate's read/write table and the macro disagree in either direction.

use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets this"));
    let desktop_src = manifest.join("../../apps/desktop/src-tauri/src");
    let lib_rs = desktop_src.join("lib.rs");
    let app_dirs = desktop_src.join("app_dirs.rs");
    let kinds = manifest.join("command-kinds.txt");
    for watch in [&lib_rs, &app_dirs, &kinds] {
        println!("cargo:rerun-if-changed={}", watch.display());
    }

    let names = handler_names(&read(&lib_rs), &lib_rs);
    let table = kind_table(&read(&kinds), &kinds);

    let missing: Vec<&str> = names
        .iter()
        .filter(|n| !table.contains_key(*n))
        .map(String::as_str)
        .collect();
    let extra: Vec<&String> = table
        .keys()
        .filter(|n| !names.iter().any(|m| m.as_str() == n.as_str()))
        .collect();
    if !missing.is_empty() || !extra.is_empty() {
        panic!(
            "command-kinds.txt and tauri::generate_handler! disagree.\n  \
             in the app but not classified (add one `name read|write` line): {missing:?}\n  \
             classified but not in the app (remove it): {extra:?}"
        );
    }

    let mut lines: Vec<String> = names.iter().map(|n| format!("{n}\t{}", table[n])).collect();
    lines.sort();
    let out =
        PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets this")).join("commands.txt");
    std::fs::write(&out, format!("{}\n", lines.join("\n")))
        .unwrap_or_else(|e| panic!("cannot write {}: {e}", out.display()));

    println!("cargo:rustc-env=GOONFLOW_COMMAND_COUNT={}", names.len());
    println!(
        "cargo:rustc-env=GOONFLOW_APP_DATA_DIR={}",
        app_data_dir_name(&read(&app_dirs), &app_dirs)
    );
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()))
}

/// The command names inside every `tauri::generate_handler![…]` in `src`.
///
/// Only the token after the last `::` matters: that is the name tauri registers the handler
/// under, and it is the name the frontend and the MCP client both call.
fn handler_names(src: &str, file: &Path) -> Vec<String> {
    const OPEN: &str = "generate_handler![";
    let mut out: Vec<String> = Vec::new();
    let mut rest = src;
    while let Some(at) = rest.find(OPEN) {
        let body = &rest[at + OPEN.len()..];
        let Some(end) = find_close_bracket(body) else {
            panic!("{}: `generate_handler![` is never closed", file.display());
        };
        for token in split_items(&body[..end]) {
            let name = token.rsplit("::").next().unwrap_or_default().trim();
            if name.is_empty() {
                continue;
            }
            assert_valid_name(name, token.as_str(), file);
            if !out.iter().any(|n| n == name) {
                out.push(name.to_string());
            }
        }
        rest = &body[end..];
    }
    if out.is_empty() {
        panic!(
            "{}: no `tauri::generate_handler!` found — the tool list cannot be generated from a \
             macro that is not there",
            file.display()
        );
    }
    out
}

/// Index of the `]` that closes the macro's bracket, counting nested `[`/`]` and skipping
/// line comments and string literals.
fn find_close_bracket(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 1usize;
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn split_items(body: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut depth = 0i32;
    for line in body.lines() {
        let line = match line.find("//") {
            Some(at) => &line[..at],
            None => line,
        };
        for ch in line.chars() {
            match ch {
                '[' | '(' | '{' => depth += 1,
                ']' | ')' | '}' => depth -= 1,
                ',' if depth == 0 => {
                    if !current.trim().is_empty() {
                        out.push(std::mem::take(&mut current).trim().to_string());
                    }
                    current.clear();
                    continue;
                }
                _ => {}
            }
            current.push(ch);
        }
        current.push('\n');
    }
    if !current.trim().is_empty() {
        out.push(current.trim().to_string());
    }
    out
}

fn assert_valid_name(name: &str, token: &str, file: &Path) {
    let ok = !name.is_empty()
        && name.starts_with(|c: char| c == '_' || c.is_ascii_alphabetic())
        && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric());
    if !ok {
        panic!(
            "{}: `{token}` inside generate_handler! is not a command name this crate can put in \
             tools/list",
            file.display()
        );
    }
}

/// `name read` / `name write`, one per line; `#` starts a comment.
fn kind_table(src: &str, file: &Path) -> std::collections::BTreeMap<String, String> {
    let mut out = std::collections::BTreeMap::new();
    for (n, line) in src.lines().enumerate() {
        let line = match line.find('#') {
            Some(at) => &line[..at],
            None => line,
        };
        let mut parts = line.split_whitespace();
        let (Some(name), Some(kind)) = (parts.next(), parts.next()) else {
            if !line.trim().is_empty() {
                panic!(
                    "{}:{}: expected `name read` or `name write`, found `{line}`",
                    file.display(),
                    n + 1
                );
            }
            continue;
        };
        if parts.next().is_some() {
            panic!("{}:{}: too many fields on `{line}`", file.display(), n + 1);
        }
        if kind != "read" && kind != "write" {
            panic!(
                "{}:{}: `{name}` is classified `{kind}` — a command is either read or write",
                file.display(),
                n + 1
            );
        }
        if out.insert(name.to_string(), kind.to_string()).is_some() {
            panic!("{}:{}: `{name}` is classified twice", file.display(), n + 1);
        }
    }
    if out.is_empty() {
        panic!("{}: no command kinds to check", file.display());
    }
    out
}

/// The folder the app roots its own data in (`app_dirs.rs`, ruling #61). Read from the app
/// rather than repeated here, so the two cannot name different folders.
fn app_data_dir_name(src: &str, file: &Path) -> String {
    const KEY: &str = "APP_DATA_DIR_NAME";
    for line in src.lines() {
        let Some(after) = line.split(KEY).nth(1) else {
            continue;
        };
        let Some(value) = after.split('"').nth(1) else {
            continue;
        };
        if !value.is_empty() && !value.contains(['/', '\\']) {
            return value.to_string();
        }
    }
    panic!(
        "{}: APP_DATA_DIR_NAME is no longer a plain string constant — the pointer file's folder \
         cannot be derived, so this crate's default pointer path would be a guess",
        file.display()
    );
}
