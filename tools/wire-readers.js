// tools\wire-readers.js - every row the app puts on the wire, its whole sorted key set, and who
// reads each key.
//
//   node tools\wire-readers.js                      the sweep, reported
//   node tools\wire-readers.js --self-check         doctored fixture trees must answer as promised
//   node tools\wire-readers.js --lib <f> --crates <dirs> --readers <dirs>   point it at a fixture
//
// Why. #60 deleted five wire fields nothing read, under the standing rule "a field nothing reads
// gets deleted, not wired up to look used", and named a sixth - EnrichReport.images_found, written
// by the re-enrich loop, asserted by 4 tests, read by no screen - instead of touching it. That
// sweep was one hand over the names one card happened to mention. This is the same grep made into a
// tool so it cannot rot. Nothing here deletes anything: a key with no reader is a FINDING, and each
// deletion stays its own ruling.
//
// Where the key set comes from, and the case it cannot see.
//   The keys come out of the Rust source: every command in tauri::generate_handler![...] is found,
//   its declared return type resolved through Result/Option/Vec/Box/tuples/type aliases, and the
//   struct's fields read with serde's rename and rename_all applied - so the name counted is the one
//   the CLIENT sees, never the Rust field name. The run prints, for every row where the two differ,
//   how often each name appears in client code, so the choice is shown and not asserted.
//   The other route was a Rust dump: a test that serialises each row and prints its keys. It reads
//   renames and skips the way serde applies them rather than the way this file re-implements them,
//   and it cannot see a row it never constructs - a row no test builds is quietly absent from the
//   census, which is the CLEAN-for-a-row-never-read bug #138 just fixed in char-audit. So the source
//   route was taken, and what it cannot see is PRINTED, never passed:
//     * a field whose keys the source does not name - HashMap, BTreeMap, serde_json::Value - or a
//       field or row serialised through serde's into / serialize_with / with, where the shape is
//       whatever a function writes: printed as dynamic, NOT MEASURED;
//     * an enum's variant tags, which are wire names but are not a key set: printed, NOT MEASURED;
//     * a registered command whose fn was never found, or carries no command attribute, or whose
//       return row has no definition, or resolves to two definitions, or is a qualified name whose
//       module was never read; a struct body that does not balance; a client file that will not
//       open, or whose quotes do not balance: each printed as COULD NOT READ / READERS NOT READ, and
//       the run cannot answer 0.
//   A field with serde's skip or skip_serializing never reaches the client, so it is not a key and
//   not a finding - it is counted in the header, because a tool that drops keys silently is the same
//   bug in a hat.
//
// Two names decide everything, so both are said.
//   Which fn is the wire: only a fn carrying the command attribute. An inner helper of the same name
//   (db::search_items behind the command search_items) is not a second candidate - treating it as one
//   made 30 of the 95 commands read as ambiguous on this tool's first run.
//   Which file a row lives in: the crate's Cargo name, not its directory. crates/locator is package
//   goon-locator, so the row a command returns as goon_locator::Volume sits behind a directory of a
//   different name; naming the module from the directory left that row unread. Every crates/*/src is
//   read for the same reason. A qualified name is decided by its module and never guessed from a
//   same-named struct at home.
//
// The reader count.
//   A reader is a hit in client code (apps/desktop/src and extensions/, code files only) where the
//   wire key appears as a property access (.key or ?.key), as a bracket string (["key"]), or as a
//   destructured or shorthand name inside braces. Comment text does not count - it is blanked first,
//   so a name in prose is not a reader. A property followed by ( is a method call, not a field: the
//   wire key `at` and Array.prototype.at are different things. A `key: Type` line - the TypeScript
//   mirror in api.ts, or an object literal that writes the key - is counted as DECLARED, never as
//   read: the mirror mirrors, and a mirror nobody reads is exactly the field this tool exists for.
//   A ' or " quote ends with its line, which is what JavaScript allows: markup and CSS say vault's
//   and don't, and a frame opened by that apostrophe ran to the next quote anywhere in the file and
//   blanked five real reads in GamesView.svelte. A quote left open at the end of a file, or a string
//   longer than any string in these trees really is, is printed as READERS NOT READ.
//   Counting is by key name across both trees, so the same name in a different row counts as read.
//   That can hide a finding; it cannot invent one. The run prints how many keys are in that position.
//
// Exit, and what outranks what. 0 every key of every row that was read has a reader / 4 a key has
// none / 2 something was not read. A reader gap outranks a finding: while a tree that might read a
// key was never opened, no key may be called unread and none may be called read. Below that, a
// finding outranks an unread row, because the finding is the thing the operator rules on. A row that
// was never read is never counted as clean.

"use strict";

const fs = require("node:fs");
const path = require("node:path");
const os = require("node:os");
const { spawnSync } = require("node:child_process");

const ROOT = path.resolve(__dirname, "..");
const SELF = __filename;

// Every local crate is a row source: a command returns goon_locator::Volume, which lives in
// crates/locator, outside the two crates a narrower default would name (measured on the first run:
// that row came out unread).
const DEF_CRATES = ["apps/desktop/src-tauri/src", ...crateSrcDirs()];
const DEF_READERS = ["apps/desktop/src", "extensions"];
const DEF_LIB = "apps/desktop/src-tauri/src/lib.rs";

const CODE_EXT = /\.(ts|mts|cts|js|mjs|cjs|svelte|html)$/;
const SKIP_DIRS = new Set(["node_modules", "dist", "target", ".git", ".svelte-kit", "build"]);

const PRIM = new Set([
  "String", "str", "bool", "char", "usize", "isize", "u8", "u16", "u32", "u64", "u128", "i8", "i16",
  "i32", "i64", "i128", "f32", "f64", "PathBuf", "Path", "SystemTime", "Duration", "DateTime",
  "NaiveDateTime", "Number", "WindowLabel", "IpAddr", "SocketAddr", "HeaderMap", "Bytes", "Uuid",
]);
// Wrappers that carry the row inside them. HashMap/BTreeMap are deliberately NOT here: their keys
// come from data at run time, so they are a dynamic field, not a row.
const WRAP = new Set(["Box", "Option", "Vec", "VecDeque", "SmallVec", "Arc", "Rc", "Cow", "Result", "Pin", "Cell", "RefCell", "ManuallyDrop", "NonZeroUsize"]);
const DYN = new Set(["HashMap", "BTreeMap", "IndexMap", "HashSet", "BTreeSet", "Value", "Map", "HashMapString"]);
// serde attributes that change what lands on the wire beyond a name
const SHAPE_ATTRS = new Set(["into", "from", "serialize_with", "with", "deserialize_with", "try_from"]);

function argOf(argv, name, dflt) {
  const i = argv.indexOf("--" + name);
  return i === -1 ? dflt : argv[i + 1];
}
function argList(argv, name) {
  const out = [];
  argv.forEach((a, i) => {
    if (a === "--" + name && argv[i + 1] !== undefined) out.push(...argv[i + 1].split(",").map((s) => s.trim()).filter(Boolean));
  });
  return out;
}
const rel = (p) => path.relative(ROOT, p).replace(/\\/g, "/");
const lineOf = (src, idx) => 1 + (idx <= 0 ? 0 : src.slice(0, idx).split("\n").length - 1);
function dedupe(list) {
  const seen = new Set();
  const out = [];
  for (const x of list) {
    if (seen.has(x)) continue;
    seen.add(x);
    out.push(x);
  }
  return out;
}

// Comments, string/char/raw-string bodies: blanked to spaces, so a brace written in prose cannot
// move a struct body's end. The copy is blanked IN PLACE on an array of the source's own length, so
// every offset in the result is the same offset in the file - the tool reads a declaration's serde
// attributes out of the raw text at offsets found in the blanked text, and a blanker that changed
// length would read the wrong bytes (measured on this tool's first run: an appending blanker lost
// 640 bytes over apps/desktop/src-tauri/src/lib.rs and every rename_all in that file read as none).
// Newlines are kept, so line numbers stay true.
function blankNonRust(src) {
  const a = src.split("");
  const n = a.length;
  const blank = (from, to) => {
    for (let k = Math.max(0, from); k < Math.min(to, n); k++) if (src[k] !== "\n") a[k] = " ";
  };
  let i = 0;
  while (i < n) {
    const c = src[i];
    if (c === "/" && src[i + 1] === "/") {
      while (i < n && src[i] !== "\n") { a[i] = " "; i++; }
      continue;
    }
    if (c === "/" && src[i + 1] === "*") {
      let depth = 1, start = i;
      i += 2;
      while (i < n && depth > 0) {
        if (src[i] === "/" && src[i + 1] === "*") { depth++; i += 2; continue; }
        if (src[i] === "*" && src[i + 1] === "/") { depth--; i += 2; continue; }
        i++;
      }
      blank(start, i);
      continue;
    }
    if (c === "r" && !/[A-Za-z0-9_]/.test(src[i - 1] || " ")) {
      const m = /^r(#*)"/.exec(src.slice(i, i + 40));
      if (m) {
        const close = '"' + m[1];
        let j = i + m[0].length;
        while (j < n && src.slice(j, j + close.length) !== close) j++;
        blank(i, j + close.length);
        i = j + close.length;
        continue;
      }
    }
    if (c === '"') {
      let j = i + 1;
      while (j < n && src[j] !== '"') { if (src[j] === "\\") { j += 2; continue; } j++; }
      blank(i, j + 1);
      i = j + 1;
      continue;
    }
    if (c === "'") {
      const hit = /^'(?:[^'\\\n]|\\(?:.|\n))?'/.exec(src.slice(i, i + 8));
      if (hit) { blank(i, i + hit[0].length); i += hit[0].length; continue; }
    }
    i++;
  }
  return a.join("");
}

// Split on commas that are not inside <...> (...) {...}. Returns {text, at} so a field's line can
// be found by offset instead of by guessing.
function splitTop(s) {
  const out = [];
  let depth = 0, cur = "", start = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (c === "<" || c === "(" || c === "[") depth++;
    else if (c === ">" || c === ")" || c === "]") depth--;
    else if (c === "," && depth === 0) { out.push({ text: cur, at: start }); cur = ""; start = i + 1; continue; }
    cur += c;
  }
  if (cur.trim()) out.push({ text: cur, at: start });
  return out;
}

// serde's case conversions, written out so the wire key is derived the way serde derives it.
function renameCase(rule, name) {
  const parts = name.split("_").filter(Boolean);
  const cap = (s) => (s ? s[0].toUpperCase() + s.slice(1) : s);
  switch (rule) {
    case "camelCase": return parts.length ? parts[0].toLowerCase() + parts.slice(1).map(cap).join("") : name;
    case "PascalCase": return parts.map(cap).join("");
    case "snake_case": return parts.join("_").toLowerCase();
    case "SCREAMING_SNAKE_CASE": return parts.join("_").toUpperCase();
    case "kebab-case": return parts.join("-").toLowerCase();
    case "SCREAMING-KABAB-CASE": return parts.join("-").toUpperCase();
    case "lowercase": return name.replace(/_/g, "").toLowerCase();
    case "UPPERCASE": return name.replace(/_/g, "").toUpperCase();
    default: return null;
  }
}

function bodyFrom(src, openIdx) {
  let depth = 0;
  for (let i = openIdx; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}") {
      depth--;
      if (depth === 0) return { body: src.slice(openIdx + 1, i), end: i };
    }
  }
  return { body: src.slice(openIdx + 1), end: src.length - 1, unbalanced: true };
}

// One chunk of source (a declaration's attributes, a field, a variant): what serde says about it.
function serdeAttrs(chunk) {
  const out = { rename: null, renameAll: null, skip: false, skipSer: false, untagged: false, tag: null, shape: [], other: [] };
  for (const m of String(chunk).matchAll(/#\[serde\(([\s\S]*?)\)\]/g)) {
    for (const part of splitTop(m[1])) {
      const p = part.text.trim();
      if (!p) continue;
      const key = /^([A-Za-z_][A-Za-z0-9_]*)/.exec(p);
      if (!key) { out.other.push(p); continue; }
      const name = key[1];
      const quoted = /"([^"]*)"/.exec(p);
      if (name === "rename") out.rename = quoted ? quoted[1] : out.rename;
      else if (name === "rename_all") out.renameAll = quoted ? quoted[1] : out.renameAll;
      else if (name === "skip") out.skip = true;
      else if (name === "skip_serializing") out.skipSer = true;
      else if (name === "skip_deserializing") out.other.push(p);
      else if (name === "untagged") out.untagged = true;
      else if (name === "tag") out.tag = quoted ? quoted[1] : out.tag;
      else if (SHAPE_ATTRS.has(name)) out.shape.push(p);
      else out.other.push(p);
    }
  }
  return out;
}

// ---------------------------------------------------------------- rust definitions

// Every crates/*/src that exists, so a row living in another crate is read instead of reported as
// a name this tool could not find.
function crateSrcDirs() {
  const out = [];
  let entries;
  try { entries = fs.readdirSync(path.join(ROOT, "crates"), { withFileTypes: true }); } catch (e) { return out; }
  for (const e of entries) {
    if (!e.isDirectory()) continue;
    if (fs.existsSync(path.join(ROOT, "crates", e.name, "src"))) out.push(`crates/${e.name}/src`);
  }
  return out.sort();
}

// The module a crate's sources are imported under. It is the crate's Cargo name, not its directory:
// crates/locator is package goon-locator, so the wire name goon_locator::Volume lives behind a
// directory of a different name (measured: naming the module from the directory left that row
// unread). The crate that holds the command list is `crate::` from inside itself, which is the form
// its own source uses, so that one keeps the word `crate`.
function crateModuleOf(crateRoot, libCrateRoot) {
  if (libCrateRoot && crateRoot === libCrateRoot) return "crate";
  let pkg = null, lib = null;
  try {
    let section = "";
    for (const ln of fs.readFileSync(path.join(crateRoot, "Cargo.toml"), "latin1").split(/\r?\n/)) {
      const s = ln.replace(/#.*$/, "").trim();
      const sec = /^\[([^\]]+)\]$/.exec(s);
      if (sec) { section = sec[1].trim(); continue; }
      const nm = /^name\s*=\s*"([^"]*)"/.exec(s);
      if (!nm) continue;
      if (section === "lib") { lib = nm[1]; break; }
      if (section === "" || section === "package") pkg = pkg || nm[1];
    }
  } catch (e) { /* no Cargo.toml above this source dir: the directory is the only name it has */ }
  return (lib || pkg || path.basename(crateRoot)).replace(/-/g, "_");
}

// The module path a file's definitions live at, so a qualified name (`goon_core::db::ItemDetail`)
// is matched to the right file instead of to whichever same-named struct was read first.
function moduleOf(file, crateModule) {
  const r = rel(file);
  const m = /^(.*(?:^|\/))src\/(.*)$/.exec(r);
  const prefix = crateModule || (m ? path.basename(m[1]).replace(/-/g, "_") : null);
  if (!prefix) return r.replace(/\.rs$/, "").replace(/\//g, "::");
  let rest = (m ? m[2] : "").replace(/\.rs$/, "");
  if (rest === "lib" || rest === "mod") return prefix;
  return [prefix, ...rest.split("/").filter((p) => p && p !== "mod")].join("::");
}

function closeBracket(s, i) {
  let depth = 0;
  for (; i < s.length; i++) {
    if (s[i] === "[") depth++;
    else if (s[i] === "]") { depth--; if (depth === 0) return i; }
  }
  return -1;
}

// A field or variant chunk: its attributes, its name, its type, and where the name starts.
function leadParse(text) {
  let i = 0;
  let attrs = "";
  for (;;) {
    while (i < text.length && /\s/.test(text[i])) i++;
    if (text[i] === "#") {
      const end = closeBracket(text, i);
      if (end < 0) return null;
      attrs += " " + text.slice(i, end + 1);
      i = end + 1;
      continue;
    }
    break;
  }
  const rest = text.slice(i);
  const m = /^(?:pub(?:\([^)]*\))?\s+)?([A-Za-z0-9_]+)\s*:/.exec(rest);
  if (m) return { attrs, name: m[1], type: rest.slice(m[0].length).trim(), at: i };
  const bare = /^(?:pub(?:\([^)]*\))?\s+)?([A-Za-z0-9_]+)\s*(?:\(([\s\S]*)\)|\{([\s\S]*)\})?\s*(?:=\s*[\s\S]*)?$/.exec(rest);
  if (!bare) return null;
  return { attrs, name: bare[1], type: bare[2] !== undefined ? bare[2] : bare[3] || "", at: i, payload: bare[2] !== undefined ? "tuple" : bare[3] !== undefined ? "struct" : "unit" };
}

// Walk back from a `struct`/`enum`/`type`/`fn` keyword over the `pub`, the modifiers, and the
// `#[...]` attribute blocks above it, stopping at the first thing that is not one of those. Done by
// walking rather than by a regex over the whole prefix, because a whole-prefix regex with nested
// `\s*` quantifiers backtracks over a 200 KB file (measured: it made a bare run take minutes). The
// modifiers matter: a walk that only knows `pub` stops at `async` and the command attribute above it
// is never seen - 24 of this app's 95 commands are `async fn` and read as unattributed that way.
const DECL_WORDS = ["pub", "async", "const", "unsafe", "extern", "safe"];
function declAttrStart(src, kw) {
  let i = kw;
  for (;;) {
    while (i > 0 && /\s/.test(src[i - 1])) i--;
    let moved = false;
    for (const w of DECL_WORDS) {
      const at = i - w.length;
      if (at >= 0 && src.startsWith(w, at) && !/[\w$]/.test(src[at - 1] || " ")) { i = at; moved = true; break; }
    }
    if (moved) continue;
    if (i > 0 && src[i - 1] === ")") {
      let depth = 0, k = i - 1;
      for (; k >= 0; k--) {
        if (src[k] === ")") depth++;
        else if (src[k] === "(") { depth--; if (depth === 0) break; }
      }
      let j = k;
      while (j > 0 && /[\w]/.test(src[j - 1])) j--;
      if (j >= 0 && DECL_WORDS.includes(src.slice(j, k)) && !/[\w$]/.test(src[j - 1] || " ")) { i = j; continue; }
      break;
    }
    if (i > 0 && src[i - 1] === "]") {
      let depth = 0, k = i - 1;
      for (; k >= 0; k--) {
        if (src[k] === "]") depth++;
        else if (src[k] === "[") { depth--; if (depth === 0) break; }
      }
      if (k >= 1 && src[k - 1] === "#") { i = k - 1; continue; }
      break;
    }
    break;
  }
  return i;
}

function parseRust(file, crateModule) {
  const raw = fs.readFileSync(file, "utf8");
  const src = blankNonRust(raw);
  const lineStarts = [0];
  for (let i = 0; i < src.length; i++) if (src[i] === "\n") lineStarts.push(i + 1);
  const lineAt = (idx) => {
    let lo = 0, hi = lineStarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (lineStarts[mid] <= idx) lo = mid; else hi = mid - 1;
    }
    return lo + 1;
  };
  const module = moduleOf(file, crateModule);
  const defs = [];
  const decl = /\b(struct|enum|union|type)\s+([A-Za-z0-9_]+)/g;
  let m;
  while ((m = decl.exec(src))) {
    const kind = m[1];
    const name = m[2];
    const at = m.index;
    if (at < (defs.length ? defs[defs.length - 1].consumedTo : 0)) continue;
    // The declaration's own attributes sit above it, past the `pub` that the keyword match starts
    // after. They are read out of the RAW text, not the blanked one: blankNonRust erases a string
    // body, and serde's rename_all value is a string body - reading it from the blanked copy loses
    // the one word that decides every key name in the row (measured on this tool's first run).
    const attrStart = declAttrStart(src, at);
    const rawAttrs = raw.slice(attrStart, at);
    let j = at + m[0].length;
    while (j < src.length && src[j] !== "{" && src[j] !== ";" && src[j] !== "(") j++;
    const head = src.slice(at + m[0].length, j);
    const attrs = serdeAttrs(rawAttrs + " " + head);
    if (src[j] === "(") {
      let depth = 0, k = j;
      for (; k < src.length; k++) {
        if (src[k] === "(") depth++;
        else if (src[k] === ")") { depth--; if (depth === 0) break; }
      }
      const semi = src.indexOf(";", k);
      const payload = src.slice(j + 1, k);
      defs.push({ kind: "struct", tuple: true, name, file, module, line: lineAt(at), attrs, fields: [], tuplePayload: payload, bodyOk: semi >= 0, transparent: /#\[\s*serde\s*\(\s*transparent\s*\)\s*\]/.test(rawAttrs), consumedTo: Math.max(semi, k) + 1 });
      decl.lastIndex = Math.max(semi + 1, k + 1, decl.lastIndex + 1);
      continue;
    }
    if (src[j] === ";") {
      let alias = null;
      if (kind === "type") {
        const eq = src.indexOf("=", at + m[0].length);
        if (eq > 0 && eq < j) alias = src.slice(eq + 1, j).trim();
      }
      defs.push({ kind, name, file, module, line: lineAt(at), attrs, fields: [], alias, bodyOk: true, consumedTo: j + 1 });
      decl.lastIndex = Math.max(j + 1, decl.lastIndex + 1);
      continue;
    }
    const { body, end, unbalanced } = bodyFrom(src, j);
    if (kind === "enum") {
      const variants = [];
      for (const piece of splitTop(body)) {
        const p = leadParse(piece.text);
        if (!p) continue;
        const va = serdeAttrs(raw.slice(j + 1 + piece.at, j + 1 + piece.at + p.at));
        let wire = p.name;
        if (va.rename) wire = va.rename;
        else if (attrs.renameAll) { const c = renameCase(attrs.renameAll, p.name); if (c) wire = c; }
        variants.push({ name: p.name, wire, skip: va.skip || va.skipSer, payload: p.type, shape: va.shape, line: lineAt(j + 1 + piece.at + p.at) });
      }
      defs.push({ kind, name, file, module, line: lineAt(at), attrs, variants, fields: [], bodyOk: !unbalanced, consumedTo: end + 1 });
      decl.lastIndex = Math.max(end + 1, decl.lastIndex + 1);
      continue;
    }
    const fields = [];
    for (const piece of splitTop(body)) {
      const p = leadParse(piece.text);
      if (!p) continue;
      const rawFieldAttrs = raw.slice(j + 1 + piece.at, j + 1 + piece.at + p.at);
      const fa = serdeAttrs(rawFieldAttrs);
      let wire = p.name;
      if (fa.rename) wire = fa.rename;
      else if (attrs.renameAll) { const c = renameCase(attrs.renameAll, p.name); if (c) wire = c; }
      fields.push({
        rust: p.name, wire, type: p.type, attrs: fa, renamed: wire !== p.name,
        flatten: /#\[\s*serde\s*\(\s*flatten\s*\)\s*\]/.test(rawFieldAttrs),
        line: lineAt(j + 1 + piece.at + p.at),
      });
    }
    defs.push({ kind: "struct", name, file, module, line: lineAt(at), attrs, fields, bodyOk: !unbalanced, consumedTo: end + 1 });
    decl.lastIndex = Math.max(end + 1, decl.lastIndex + 1);
  }
  return defs;
}

// `use crate::ingest::StorePictureReport;` and friends: what short name came from which module.
function parseUses(file) {
  const src = blankNonRust(fs.readFileSync(file, "utf8"));
  const map = new Map();
  for (const m of src.matchAll(/\buse\s+((?:[A-Za-z_][\w]*|self|super|crate)(?:::(?:[A-Za-z_][\w]*|self|super|\{[^}]*\}|\*))*)\s*;/g)) {
    const pathStr = m[1];
    const segs = pathStr.split("::");
    const last = segs[segs.length - 1];
    if (last === "*") { map.set("*", segs.slice(0, -1).join("::")); continue; }
    if (last.startsWith("{")) {
      const base = segs.slice(0, -1).join("::");
      for (const nm of last.slice(1, -1).split(",")) {
        const clean = nm.trim().split(/\s+as\s+/)[0];
        if (/^[A-Z]/.test(clean)) map.set(clean, base);
      }
      continue;
    }
    if (/^[A-Z]/.test(last)) map.set(last, segs.slice(0, -1).join("::"));
  }
  return map;
}

// ---------------------------------------------------------------- client reading
// One pass, two texts, both with comments blanked (line, block, and the svelte/html kinds):
//   code     string bodies blanked too - where a property access or a destructured name counts
//   strings  string bodies kept - where ["key"] counts, because there the string IS the key
// A name written inside a template or a label is not a field read, and counting it as one would
// hide a finding; a bracket access is a read, and it only shows up in the second text.
//
// A `'` or `"` frame ends at the end of its line, because that is what JavaScript and TypeScript
// allow: those strings cannot hold a raw newline. A svelte or html file has prose text and CSS
// outside its script, and prose says vault's and don't - a frame opened by that apostrophe ran to
// the next quote anywhere in the file and blanked the real reads in between (measured: in
// GamesView.svelte it covered lines 201 to 303, so five keys the view does read were printed as
// findings). A frame that is still open at the end of the file, or one that spans more lines than
// any real string here spans, is returned as a gap and named in the report: the code it covered was
// not read, and that is said instead of answered.
function stripClient(text) {
  const code = [];
  const keystr = [];
  const frames = [{ kind: "code", depth: 0 }];
  const longStrings = [];
  const maxStringLines = 30;
  let i = 0;
  let lineNo = 1;
  const n = text.length;
  const put = (a, b) => {
    for (let k = 0; k < b.length; k++) if (b[k] === "\n") lineNo++;
    code.push(a); keystr.push(b);
  };
  while (i < n) {
    const top = frames[frames.length - 1];
    const c = text[i];
    if (top.kind === "str") {
      if (c === "\n" && top.q !== "`") {
        frames.pop();
        put("\n", "\n");
        i++;
        continue;
      }
      if (c === "\\") { put("  ", text.slice(i, i + 2)); i += 2; continue; }
      if (top.q === "`" && c === "$" && text[i + 1] === "{") { put("$ ", "${"); frames.push({ kind: "code", expr: true, depth: 0 }); i += 2; continue; }
      if (c === top.q) {
        const span = lineNo - top.line + 1;
        if (span > maxStringLines) longStrings.push({ line: top.line, q: top.q, span });
        put(" ", c); frames.pop(); i++; continue;
      }
      put(c === "\n" ? "\n" : " ", c);
      i++;
      continue;
    }
    // code frame
    if (top.expr && c === "}") {
      if (top.depth === 0) { put("}", "}"); frames.pop(); i++; continue; }
      top.depth--;
    }
    if (c === '"' || c === "'" || c === "`") { put(" ", c); frames.push({ kind: "str", q: c, line: lineNo }); i++; continue; }
    if (c === "/" && text[i + 1] === "/") { while (i < n && text[i] !== "\n") { put(" ", " "); i++; } continue; }
    if (c === "/" && text[i + 1] === "*") {
      let j = i + 2;
      while (j < n && !(text[j] === "*" && text[j + 1] === "/")) {
        put(text[j] === "\n" ? "\n" : " ", text[j] === "\n" ? "\n" : " ");
        j++;
      }
      put("  ", "  ");
      i = j + 2;
      continue;
    }
    if (c === "<" && text.startsWith("<!--", i)) {
      let j = i + 4;
      while (j < n && !text.startsWith("-->", j)) {
        put(text[j] === "\n" ? "\n" : " ", text[j] === "\n" ? "\n" : " ");
        j++;
      }
      put("   ", "   ");
      i = j + 3;
      continue;
    }
    if (c === "{" && top.expr) top.depth++;
    put(c, c);
    i++;
  }
  const open = [];
  for (const f of frames) if (f.kind === "str") open.push({ line: f.line, q: f.q, span: lineNo - f.line + 1 });
  return { code: code.join(""), keystr: keystr.join(""), open, longStrings };
}

function walkFiles(dir, re, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    if (SKIP_DIRS.has(e.name)) continue;
    const p = path.join(dir, e.name);
    if (e.isDirectory()) walkFiles(p, re, out);
    else if (re.test(e.name)) out.push(p);
  }
  return out;
}


// ---------------------------------------------------------------- the sweep
// A type string is resolved into the rows it carries. `unknown` is never silent: a name this file
// cannot resolve might hold fields, so it is reported, not skipped.
function makeTypeResolver(defs) {
  const LIFETIME = /^'[A-Za-z_][A-Za-z0-9_]*$/;
  const PRIMITIVE = /^(str|bool|char|usize|isize|u8|u16|u32|u64|u128|i8|i16|i32|i64|i128|f32|f64|String|PathBuf|Path|SystemTime|Duration|WindowLabel|SocketAddr|HeaderMap|Bytes)$/;

  function typeRows(typeStr) {
    const out = { rows: [], dynamic: [], unknown: [] };
    const s = String(typeStr || "").replace(/\s+/g, " ").trim();
    if (!s) return out;
    if (s === "()") return out;
    if (/^dyn\s|impl\s/.test(s) || /\bdyn\s/.test(s)) { out.dynamic.push(s); return out; }
    if (s.startsWith("fn(") || s.startsWith("for<")) return out;
    if (LIFETIME.test(s)) return out;
    if (/^\(.*\)$/.test(s)) {
      for (const part of splitTop(s.slice(1, -1))) {
        const sub = typeRows(part.text);
        out.rows.push(...sub.rows); out.dynamic.push(...sub.dynamic); out.unknown.push(...sub.unknown);
      }
      return out;
    }
    if (/^\[.*\]$/.test(s)) {
      const inner = s.slice(1, -1).split(";")[0];
      const sub = typeRows(inner);
      out.rows.push(...sub.rows); out.dynamic.push(...sub.dynamic); out.unknown.push(...sub.unknown);
      return out;
    }
    const amp = /^&+(?:'[A-Za-z_][A-Za-z0-9_]*\s*)?(.*)$/.exec(s);
    if (amp && amp[1]) {
      const sub = typeRows(amp[1]);
      out.rows.push(...sub.rows); out.dynamic.push(...sub.dynamic); out.unknown.push(...sub.unknown);
      return out;
    }
    const wrap = /^([A-Za-z0-9_:]+)\s*<([\s\S]*)>$/.exec(s);
    if (wrap) {
      const head = wrap[1];
      const short = head.replace(/^.*::/, "");
      if (DYN.has(short) || DYN.has(head)) { out.dynamic.push(s); return out; }
      if (WRAP.has(short)) {
        for (const part of splitTop(wrap[2])) {
          const sub = typeRows(part.text);
          out.rows.push(...sub.rows); out.dynamic.push(...sub.dynamic); out.unknown.push(...sub.unknown);
        }
        return out;
      }
      out.rows.push(head);
      for (const part of splitTop(wrap[2])) {
        const sub = typeRows(part.text);
        out.rows.push(...sub.rows); out.dynamic.push(...sub.dynamic); out.unknown.push(...sub.unknown);
      }
      return out;
    }
    if (DYN.has(s) || DYN.has(s.replace(/^.*::/, ""))) { out.dynamic.push(s); return out; }
    const bare = s.replace(/<[\s\S]*$/, "").trim();
    const short = bare.replace(/^.*::/, "");
    if (PRIMITIVE.test(short) || PRIM.has(short)) return out;
    if (defs.has(short)) { out.rows.push(bare); return out; }
    if (/^[A-Z]/.test(short)) { out.unknown.push(s); return out; }
    return out;
  }
  return typeRows;
}

function sweep(opts) {
  const libPath = path.resolve(ROOT, opts.lib);
  const crateDirs = opts.crates.map((d) => path.resolve(ROOT, d));
  const readerDirs = opts.readers.map((d) => path.resolve(ROOT, d));
  const couldNotRead = [];   // something was never read: the run cannot answer 0
  const notMeasured = [];    // keys that exist and cannot be enumerated: named, never clean

  // 1 the wire: the commands the app registers
  const commands = [];
  let libSrc = null;
  try {
    libSrc = fs.readFileSync(libPath, "utf8");
  } catch (e) {
    couldNotRead.push(`command list ${rel(libPath)} could not be opened (${e.code || e.message}) - no command was read, so nothing here is measured`);
  }
  if (libSrc !== null) {
    const h = /generate_handler!\[([\s\S]*?)\]/.exec(libSrc);
    if (!h) couldNotRead.push(`no generate_handler![...] block in ${rel(libPath)} - the command list was never read`);
    else commands.push(...dedupe(h[1].split(",").map((s) => s.trim()).filter((s) => /^[a-z0-9_]+$/.test(s))));
  }

  // 2 the row sources: every .rs file of the crates named. Each crate is named by its Cargo name,
  // because that is the name a qualified wire type arrives under; the crate holding the command list
  // keeps the word `crate`, which is what its own source writes.
  const libCrateRoot = path.basename(path.dirname(libPath)) === "src" ? path.dirname(path.dirname(libPath)) : null;
  const crateModule = new Map();
  for (const d of crateDirs) crateModule.set(d, crateModuleOf(path.basename(d) === "src" ? path.dirname(d) : d, libCrateRoot));
  const moduleFor = (f) => {
    let best = null;
    for (const d of crateDirs) if (f.startsWith(d + path.sep) && (!best || d.length > best.length)) best = d;
    return best ? crateModule.get(best) : null;
  };

  let rustFiles = [];
  for (const d of crateDirs) {
    if (!fs.existsSync(d)) { couldNotRead.push(`row source ${rel(d)} is not there - no struct could be read from it`); continue; }
    try { rustFiles.push(...walkFiles(d, /\.rs$/)); } catch (e) { couldNotRead.push(`row source ${rel(d)} could not be listed (${e.code || e.message})`); }
  }
  rustFiles = dedupe(rustFiles);

  const defs = new Map();   // short name -> [def]
  const uses = new Map();
  const srcBlank = new Map();
  for (const f of rustFiles) {
    let list;
    try {
      const raw = fs.readFileSync(f, "utf8");
      srcBlank.set(rel(f), blankNonRust(raw));
      list = parseRust(f, moduleFor(f));
    } catch (e) {
      couldNotRead.push(`row source ${rel(f)} could not be read (${e.code || e.message})`);
      continue;
    }
    for (const d of list) {
      if (!defs.has(d.name)) defs.set(d.name, []);
      defs.get(d.name).push(d);
    }
    uses.set(rel(f), parseUses(f));
  }
  const typeRows = makeTypeResolver(defs);

  // 3 every registered command's fn and its declared return type. Only a fn carrying the command
  // attribute is the wire: an inner helper of the same name (`db::search_items` behind the command
  // `search_items`) is not a second candidate, and treating it as one made 30 of the 95 commands read
  // as ambiguous on the first run of this tool.
  const fnOf = new Map();
  const plainFn = new Map();
  const ambiguous = new Set();
  for (const [r, src] of srcBlank) {
    for (const m of src.matchAll(/\bfn\s+([a-z0-9_]+)\s*(?:<[^<>]*>)?\s*\(/g)) {
      const name = m[1];
      if (!commands.includes(name)) continue;
      const attrs = src.slice(declAttrStart(src, m.index), m.index);
      if (!/#\[\s*(?:(?:tauri|crate|self)::\s*)?command\b/.test(attrs)) { if (!plainFn.has(name)) plainFn.set(name, r); continue; }
      let k = src.indexOf("(", m.index);
      let depth = 0;
      for (; k < src.length; k++) {
        if (src[k] === "(") depth++;
        else if (src[k] === ")") { depth--; if (depth === 0) break; }
      }
      let type = "";
      let j = k + 1;
      while (j < src.length && /\s/.test(src[j])) j++;
      if (src.startsWith("->", j)) {
        j += 2;
        let d2 = 0;
        let buf = "";
        for (; j < src.length; j++) {
          const c = src[j];
          if (c === "<" || c === "(" || c === "[") d2++;
          else if (c === ">" || c === ")" || c === "]") d2--;
          else if (d2 === 0 && c === "{") break;
          else if (d2 === 0 && src.startsWith("where", j)) break;
          else if (d2 === 0 && c === ";") break;
          buf += c;
        }
        type = buf.trim();
      }
      if (ambiguous.has(name)) continue;
      if (fnOf.has(name)) {
        couldNotRead.push(`command ${name} has two command fns (${fnOf.get(name).file}, ${r}) - which one the wire carries cannot be told, so neither was read`);
        fnOf.delete(name);
        ambiguous.add(name);
        continue;
      }
      fnOf.set(name, { file: r, type, line: lineOf(src, m.index) });
    }
  }
  for (const c of commands) {
    if (fnOf.has(c) || ambiguous.has(c)) continue;
    if (plainFn.has(c)) couldNotRead.push(`command ${c} is in the handler list, and a fn of that name is at ${plainFn.get(c)}, but it carries no command attribute - the row it sends was never read`);
    else couldNotRead.push(`command ${c} is in the handler list but no fn of that name was found in the row sources - its row was never read`);
  }

  // 4 resolve a row name. A qualified name is decided by its module: a same-named struct in another
  // crate is a different row, and a tie-break by file or directory would answer for the wrong one
  // (measured: with a same-named struct at home, the qualified row resolved to the home one and its
  // keys were printed as the wire's). An unqualified name goes to the file that names it, then a
  // `use`, then the directory, then, only when one definition exists, to that.
  function resolveRow(rawName, fromFile) {
    const short = rawName.replace(/<[\s\S]*$/, "").replace(/^.*::/, "");
    const qualified = rawName.indexOf("::") >= 0 ? rawName.replace(/<[\s\S]*$/, "").split("::").slice(0, -1).join("::") : null;
    const cands = defs.get(short) || [];
    if (!cands.length) return { missing: true, short };
    if (qualified) {
      const byModule = cands.filter((d) => d.module === qualified || d.module.endsWith("::" + qualified) || d.module.split("::")[0] === qualified);
      if (byModule.length === 1) return { def: byModule[0] };
      if (byModule.length > 1) return { ambiguous: true, short, cands: byModule };
      return { noModule: true, short, qualified, cands };
    }
    let pool = cands;
    if (pool.length > 1 && fromFile && uses.has(fromFile)) {
      const u = uses.get(fromFile);
      const byUse = pool.filter((d) => u.get(short) !== undefined && (u.get(short) === "" || d.module === u.get(short) || d.module.endsWith("::" + u.get(short)) || d.module === `crate::${u.get(short)}`));
      if (byUse.length === 1) pool = byUse;
    }
    if (pool.length > 1 && fromFile) {
      const sameFile = pool.filter((d) => rel(d.file) === fromFile);
      if (sameFile.length === 1) pool = sameFile;
    }
    if (pool.length > 1 && fromFile) {
      const here = path.dirname(fromFile);
      const sameDir = pool.filter((d) => path.dirname(rel(d.file)) === here);
      if (sameDir.length === 1) pool = sameDir;
    }
    if (pool.length > 1) {
      return { ambiguous: true, short, cands: pool };
    }
    return { def: pool[0] };
  }

  // 5 walk every row the commands send. `want` records why each name was asked for, so a row
  // reached by two commands names both instead of only the first one queued.
  const rows = new Map();
  const want = new Map();
  const queue = [];
  const push = (name, why) => {
    const key = name.replace(/<[\s\S]*$/, "");
    if (!want.has(key)) {
      want.set(key, []);
      queue.push({ name, key });
    }
    want.get(key).push(why);
  };
  for (const c of commands) {
    const f = fnOf.get(c);
    if (!f) continue;
    const t = typeRows(f.type);
    for (const d of t.dynamic) notMeasured.push(`command ${c} returns ${d} - its keys are written by a function, not named by the source, so they cannot be enumerated`);
    for (const u of t.unknown) couldNotRead.push(`command ${c} returns ${u} - no definition of that name was found in the row sources, so its keys were never read`);
    for (const n of t.rows) push(n, { text: `command ${c}`, file: f.file, command: c });
  }

  while (queue.length) {
    const { name, key } = queue.shift();
    const froms = want.get(key) || [];
    const r = resolveRow(name, froms.length ? froms[0].file : null);
    if (r.missing) { couldNotRead.push(`row ${r.short}, named by ${froms.map((f) => f.text).join(" / ")}, has no definition in the row sources - it was never read`); continue; }
    if (r.noModule) {
      couldNotRead.push(`row ${r.qualified}::${r.short}, named by ${froms.map((f) => f.text).join(" / ")}, is a qualified name and none of the ${r.cands.length} definition(s) of ${r.short} sits in that module (${dedupe(r.cands.map((d) => d.module)).join(", ")}) - the row the wire carries was never read, and the one at home was not counted in its place`);
      continue;
    }
    if (r.ambiguous) {
      couldNotRead.push(`row ${r.short}, named by ${froms.map((f) => f.text).join(" / ")}, is defined in ${r.cands.length} places (${dedupe(r.cands.map((d) => `${rel(d.file)}:${d.line}`)).join(", ")}) - the one the wire carries cannot be told, so it was not read`);
      continue;
    }
    const def = r.def;
    if (!rows.has(def.name)) rows.set(def.name, { def, senders: [], nested: [] });
    const row = rows.get(def.name);
    for (const f of froms) { if (f.command) row.senders.push(f.command); else row.nested.push(f.text); }
    if (row.walked) continue;
    row.walked = true;
    if (!def.bodyOk) { couldNotRead.push(`row ${def.name} at ${rel(def.file)}:${def.line} has a body that does not balance - its fields were not read`); continue; }
    if (def.attrs.shape.length) { notMeasured.push(`row ${def.name} at ${rel(def.file)}:${def.line} is serialised through serde's ${def.attrs.shape.join(", ")} - the keys are whatever that writes, so they cannot be enumerated`); }
    if (def.kind === "union") { notMeasured.push(`row ${def.name} at ${rel(def.file)}:${def.line} is a union - its fields overlap by definition, so which key the wire carries cannot be read from the source`); continue; }
    if (def.kind === "type" && def.alias) {
      const t = typeRows(def.alias);
      for (const d of t.dynamic) notMeasured.push(`row ${def.name} aliases ${def.alias}, which is ${d} - dynamic keys, not enumerated`);
      for (const u of t.unknown) couldNotRead.push(`row ${def.name} aliases ${def.alias}, whose ${u} has no definition - its keys were never read`);
      for (const n of t.rows) push(n, { text: `alias of ${def.name}`, file: rel(def.file) });
      continue;
    }
    if (def.kind === "enum") {
      for (const v of def.variants) {
        if (v.skip) continue;
        if (v.shape.length) { notMeasured.push(`row ${def.name} variant ${v.name} is serialised through serde's ${v.shape.join(", ")} - its keys cannot be enumerated`); }
        if (!v.payload) continue;
        const t = typeRows(v.payload);
        for (const d of t.dynamic) notMeasured.push(`row ${def.name} variant ${v.name} holds ${d} - dynamic keys, not enumerated`);
        for (const u of t.unknown) couldNotRead.push(`row ${def.name} variant ${v.name} holds ${u} - no definition found, so its keys were never read`);
        for (const n of t.rows) push(n, { text: `row ${def.name} variant ${v.name}`, file: rel(def.file) });
      }
      continue;
    }
    if (def.tuple) {
      const t = typeRows(def.tuplePayload || "");
      for (const d of t.dynamic) notMeasured.push(`row ${def.name} is a tuple struct holding ${d} - dynamic keys, not enumerated`);
      for (const u of t.unknown) couldNotRead.push(`row ${def.name} is a tuple struct holding ${u} - no definition found, so its keys were never read`);
      for (const n of t.rows) push(n, { text: `row ${def.name} (tuple)`, file: rel(def.file) });
      continue;
    }
    for (const f of def.fields) {
      if (f.attrs.skip || f.attrs.skipSer) continue;
      if (f.attrs.shape.length) { notMeasured.push(`field ${def.name}.${f.rust} is serialised through serde's ${f.attrs.shape.join(", ")} - its keys cannot be enumerated`); }
      const t = typeRows(f.type);
      f.dynamic = t.dynamic.length ? t.dynamic.join(", ") : null;
      if (f.flatten) notMeasured.push(`field ${def.name}.${f.rust} is serde-flattened - its keys arrive on ${def.name} itself, listed under ${t.rows.join(", ") || "a row this file could not name"}`);
      for (const d of t.dynamic) notMeasured.push(`field ${def.name}.${f.rust} is ${d} - its keys are named by data at run time, not by the source, so they cannot be enumerated`);
      for (const u of t.unknown) couldNotRead.push(`field ${def.name}.${f.rust} is ${u} - no definition of that name was found, so its inner keys were never read`);
      for (const n of t.rows) push(n, { text: `row ${def.name} field ${f.rust}`, file: rel(def.file) });
    }
  }

  // 6 the readers: client code only, comments blanked before anything is counted. A reader tree or
  // file that cannot be opened is a gap of its own (`readerGaps`), because it makes every count in
  // this run incomplete: no key may then be called unread, and no key may be called read.
  let readerFiles = [];
  const readerGaps = [];
  for (const d of readerDirs) {
    if (!fs.existsSync(d)) { readerGaps.push(`reader tree ${rel(d)} is not there - nothing can be counted as read or unread without it`); continue; }
    try { readerFiles.push(...walkFiles(d, CODE_EXT)); } catch (e) { readerGaps.push(`reader tree ${rel(d)} could not be listed (${e.code || e.message}) - its reads were not counted`); }
  }
  readerFiles = dedupe(readerFiles);
  const code = [];
  let unreadable = 0;
  for (const f of readerFiles) {
    try {
      const t = stripClient(fs.readFileSync(f, "utf8"));
      code.push({ f: rel(f), code: t.code, keystr: t.keystr });
      for (const o of t.open) readerGaps.push(`client file ${rel(f)} opens a ${o.q} string at line ${o.line} that never closes by the end of the file - the ${o.span} line(s) after it were read as string text, so a key read only there was not counted`);
      for (const o of t.longStrings) readerGaps.push(`client file ${rel(f)} has a ${o.q} string at line ${o.line} spanning ${o.span} lines - more than a string of this kind spans anywhere else here, so what it covers was not counted as code`);
    } catch (e) {
      unreadable++;
      readerGaps.push(`client file ${rel(f)} could not be opened (${e.code || e.message}) - a key read only there would not have been counted`);
    }
  }

  // One pass over the client code, before any key is named: every name the code reads is collected
  // once, with the lines it appears on. Counting per key over every line of every file costs minutes
  // on this tree (measured: a bare run took over two minutes), and a single token pass answers the
  // same question in a second. The forms are the ones the header names - a property access, a
  // bracket string, a destructured or shorthand name - and a declaration, kept apart from a read.
  const readSites = new Map();     // name -> Set("file:line")
  const declSites = new Map();     // name -> Set("file:line")
  const note = (map, name, site) => {
    if (!name) return;
    if (!map.has(name)) map.set(name, new Set());
    map.get(name).add(site);
  };
  const reProp = /(?:\?\.|\.)\s*([A-Za-z_$][\w$]*)(?!\s*\()/g;
  const reBrace = /[{,]\s*([A-Za-z_$][\w$]*)\s*[,}]/g;
  const reBracket = /\[\s*["'`]([A-Za-z_$][\w$-]*)["'`]\s*\]/g;
  const reDecl = /(?:^|[{,;])\s*([A-Za-z_$][\w$]*)\s*:/gm;
  for (const f of code) {
    const cLines = f.code.split(/\r?\n/);
    const sLines = f.keystr.split(/\r?\n/);
    cLines.forEach((ln, i) => {
      const site = `${f.f}:${i + 1}`;
      reProp.lastIndex = 0;
      let m;
      while ((m = reProp.exec(ln))) note(readSites, m[1], site);
      reBrace.lastIndex = 0;
      while ((m = reBrace.exec(ln))) note(readSites, m[1], site);
      reDecl.lastIndex = 0;
      while ((m = reDecl.exec(ln))) note(declSites, m[1], site);
    });
    sLines.forEach((ln, i) => {
      reBracket.lastIndex = 0;
      let m;
      while ((m = reBracket.exec(ln))) note(readSites, m[1], `${f.f}:${i + 1}`);
    });
  }

  const memo = new Map();
  function countName(key) {
    if (memo.has(key)) return memo.get(key);
    const sites = readSites.get(key) || new Set();
    const where = [...sites];
    const at = [...(declSites.get(key) || new Set())].filter((d) => !sites.has(d));
    const out = { readers: where.length, where: where.slice(0, 3), declared: at.length, declaredAt: at.slice(0, 2) };
    memo.set(key, out);
    return out;
  }

  // 7 each row's key set, sorted, with the wire name counted and the Rust name kept for the proof
  const table = [];
  for (const name of [...rows.keys()].sort()) {
    const row = rows.get(name);
    const def = row.def;
    const entry = {
      name, def,
      sentBy: dedupe(row.senders),
      nestedIn: dedupe(row.nested),
      kind: def.kind,
      keys: [],
      tags: def.kind === "enum" ? def.variants.filter((v) => !v.skip).map((v) => v.wire) : [],
    };
    if (def.kind === "enum") {
      notMeasured.push(`row ${name} at ${rel(def.file)}:${def.line} is an enum${def.attrs.untagged ? " and is marked #[serde(untagged)]" : ""} - a variant tag is a wire name, not a key set, so its ${entry.tags.length} tag(s) were not counted as keys: ${entry.tags.join(", ") || "(none read)"}`);
      table.push(entry);
      continue;
    }
    for (const f of def.fields) {
      if (f.attrs.skip || f.attrs.skipSer) { entry.keys.push({ rust: f.rust, wire: null, skipped: true, readers: 0, line: f.line }); continue; }
      const c = countName(f.wire);
      entry.keys.push({
        rust: f.rust, wire: f.wire, renamed: f.renamed, skipped: false, dynamic: f.dynamic || null, line: f.line,
        readers: c.readers, where: c.where, declared: c.declared, declaredAt: c.declaredAt,
        rustReaders: f.renamed ? countName(f.rust).readers : c.readers,
      });
    }
    entry.keys.sort((a, b) => String(a.wire || a.rust).localeCompare(String(b.wire || b.rust)));
    table.push(entry);
  }

  return {
    commands, fnOf, table, notMeasured, couldNotRead, readerGaps, countName,
    rustFiles: rustFiles.length, readerFiles: code.length, unreadable,
    libPath: rel(libPath), crateDirs: crateDirs.map(rel), readerDirs: readerDirs.map(rel),
  };
}


// ---------------------------------------------------------------- report
function report(r) {
  console.log("wire-readers - the rows the app sends, their whole key sets, and who reads each key");
  console.log(`command list:  ${r.libPath}`);
  console.log(`row sources:   ${r.crateDirs.join(", ")}  (${r.rustFiles} .rs file(s))`);
  console.log(`reader trees:  ${r.readerDirs.join(", ")}  (${r.readerFiles} code file(s), ${r.unreadable} unreadable)`);

  const enums = r.table.filter((x) => x.kind === "enum").length;
  const structs = r.table.length - enums;
  const allKeys = r.table.flatMap((x) => x.keys);
  const live = allKeys.filter((k) => !k.skipped);
  const renamed = live.filter((k) => k.renamed);
  const skipped = allKeys.filter((k) => k.skipped);
  const dyn = live.filter((k) => k.dynamic);
  console.log("");
  console.log(`commands registered ${r.commands.length} | command fns read ${r.fnOf.size} | rows on the wire ${r.table.length} (${structs} struct(s), ${enums} enum(s))`);
  console.log(`keys counted ${live.length} | renamed by serde ${renamed.length} | skipped, never on the wire ${skipped.length} | fields whose keys are dynamic ${dyn.length}`);

  console.log("");
  console.log("TABLE - one line per row, then its sorted keys as key=readers (0 is a finding)");
  for (const row of r.table) {
    const from = row.sentBy.length ? "command " + row.sentBy.join(", ") : (row.nestedIn.length ? row.nestedIn.join(" / ") : "never reached");
    console.log(`${row.name}  ${rel(row.def.file)}:${row.def.line}  <- ${from}`);
    if (row.kind === "enum") {
      console.log(`  NO KEYS COUNTED - an enum carries variant tags, not keys: ${row.tags.join(", ") || "(none read)"}`);
      continue;
    }
    if (!row.keys.length) { console.log("  (no named fields)"); continue; }
    console.log("  " + row.keys.map((k) => (k.skipped ? `${k.rust}(skipped)` : `${k.wire}${k.dynamic ? "(dynamic keys)" : ""}=${k.readers}`)).join(" "));
  }

  const findings = [];
  for (const row of r.table) {
    for (const k of row.keys) {
      if (k.skipped || k.dynamic) continue;
      if (k.readers === 0) findings.push({ row, k });
    }
  }
  console.log("");
  console.log(`FINDINGS - wire keys with no reader in ${r.readerDirs.join(" or ")}: ${findings.length}`);
  for (const { row, k } of findings) {
    const sent = row.sentBy.length ? "command " + row.sentBy.join(", ") : row.nestedIn.join(" / ") || "nothing that was read";
    console.log(`  NO READER  ${k.wire}  row ${row.name}  ${rel(row.def.file)}:${k.line}  sent by ${sent}`);
    if (k.renamed) console.log(`             the Rust field is ${k.rust} and serde renames it; the key the client sees is ${k.wire}, and ${k.wire} is what was counted`);
    console.log(k.declared
      ? `             named only where it is declared, at ${k.declaredAt.join(", ")} - a mirror is not a reader`
      : "             client code names the key nowhere, not even as a declaration");
  }

  const wireProof = [];
  const snakeTrap = [];
  for (const row of r.table) {
    for (const k of row.keys) {
      if (!k.renamed || k.skipped) continue;
      if (k.readers > 0 && k.rustReaders === 0) wireProof.push(`${k.wire} (Rust ${row.name}.${k.rust}) reads ${k.readers}, the Rust name reads 0`);
      if (k.readers === 0 && k.rustReaders > 0) snakeTrap.push(`${k.wire} (Rust ${row.name}.${k.rust}) reads 0 while the Rust name reads ${k.rustReaders} - counting the Rust name would have hidden this finding`);
    }
  }
  console.log("");
  console.log("WIRED NAMES - every reader count is taken against the name the client sees, never the Rust field name.");
  console.log(`renamed keys ${renamed.length}; read under the wire name and never under the Rust name: ${wireProof.length}`);
  for (const p of wireProof.slice(0, 10)) console.log("  " + p);
  if (wireProof.length > 10) console.log(`  ... and ${wireProof.length - 10} more of the same shape`);
  console.log(`renamed keys whose Rust name IS read while the wire name is not: ${snakeTrap.length}`);
  for (const p of snakeTrap) console.log("  " + p);

  // What this count cannot see, printed instead of assumed. Counting is by key name across both
  // trees, so a name two rows share cannot be told apart: a read in one row counts for the other,
  // which can hide a finding (it cannot invent one). The run prints how many keys are in that
  // position, so the size of the blind spot is a number rather than a sentence.
  const byRow = new Map();
  for (const row of r.table) for (const k of row.keys) {
    if (k.skipped || k.dynamic) continue;
    if (!byRow.has(k.wire)) byRow.set(k.wire, []);
    byRow.get(k.wire).push(row.name);
  }
  const shared = [...byRow.entries()].filter(([, names]) => names.length > 1);
  const sharedRead = shared.filter(([name]) => (r.countName(name).readers || 0) > 0);
  console.log("");
  console.log("LIMITS - what a count of names cannot tell, and the direction each one errs");
  console.log(`  shared names: ${shared.length} wire key name(s) are carried by more than one row; ${sharedRead.length} of them are read somewhere, so that read is credited to every row that carries the name - it can hide a finding, it cannot invent one`);
  for (const [name, names] of sharedRead.slice(0, 10)) console.log(`    ${name} carried by ${names.join(", ")}`);
  if (sharedRead.length > 10) console.log(`    ... and ${sharedRead.length - 10} more of the same shape`);
  console.log("  computed access: a key reached as obj[variable] is not a name in the source, so a read done that way counts as none - that errs toward printing a finding, never toward hiding one");
  console.log(`  reader trees: ${r.readerDirs.join(", ")} - a key read in another tree (a test, a doc, the Rust side) is not a client read and is not counted`);

  const nm = dedupe(r.notMeasured);
  const cn = dedupe(r.couldNotRead);
  const rg = dedupe(r.readerGaps);
  if (nm.length) {
    console.log("");
    console.log(`NOT MEASURED - keys that exist but cannot be enumerated: ${nm.length}`);
    for (const x of nm) console.log(`  ${x}`);
  }
  if (cn.length) {
    console.log("");
    console.log(`COULD NOT READ - ${cn.length}`);
    for (const x of cn) console.log(`  ${x}`);
  }
  if (rg.length) {
    console.log("");
    console.log(`READERS NOT READ - ${rg.length}`);
    for (const x of rg) console.log(`  ${x}`);
  }

  // Precedence, and why it is in this order. A reader gap outranks everything: while a tree that
  // might read a key was never opened, no key may be called unread (the finding could be false) and
  // none may be called read (the count is short), so the run cannot answer 0 or 4 honestly. Below
  // that, a finding outranks an unread row: a key nobody reads is a real result even when another
  // row could not be read, and it is the one the operator has to rule on. A row that was never read
  // can never be counted as clean.
  const rowGaps = nm.length + cn.length;
  if (rg.length) {
    console.log("");
    console.log(`VERDICT: not measured - ${rg.length} reader tree(s) or file(s) were never opened, so no key in this run can be called read or unread`);
    return 2;
  }
  if (findings.length) {
    console.log("");
    console.log(`VERDICT: ${findings.length} wire key(s) have no reader; each is a ruling for the operator, nothing here deletes it (keys not measured: ${nm.length}, rows never read: ${cn.length})`);
    return 4;
  }
  if (rowGaps) {
    console.log("");
    console.log(`VERDICT: not measured - ${rowGaps} key set(s) above were never read, so a clean answer here would be a claim about nothing`);
    return 2;
  }
  console.log("");
  console.log("VERDICT: pass - every key of every row that was read has a reader");
  return 0;
}

// ---------------------------------------------------------------- self-check
// Doctored fixture crates under %TEMP%\goon-wire-readers-*, deleted on the way out. Each case says
// what a broken tool would answer, because a case that passes either way is not a guard - measured
// twice in docs\GATES.md, once by doc-headings and once by mutate.js.
function selfCheck() {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "goon-wire-readers-"));
  const cases = [];

  const writeAll = (name, files) => {
    const root = path.join(dir, name);
    for (const [p, body] of Object.entries(files)) {
      const full = path.join(root, p);
      fs.mkdirSync(path.dirname(full), { recursive: true });
      fs.writeFileSync(full, body.join("\n") + "\n");
    }
    return root;
  };
  const spawn = (root, readers, crates) => spawnSync(process.execPath, [
    SELF,
    "--lib", path.join(root, "src/lib.rs"),
    "--crates", crates || path.join(root, "src"),
    "--readers", readers || [path.join(root, "ui"), path.join(root, "ext")].join(","),
  ], { encoding: "latin1" });
  const clone = (o) => JSON.parse(JSON.stringify(o));
  const add = (root, what, want, words, broken, extra) => cases.push({ root, what, want, words, broken, extra });

  // The base fixture: two commands, three rows (one of them nested), one #[serde(skip)] field, a
  // camelCase rename, one key read from the UI tree and one from the extension tree.
  const base = {
    "src/lib.rs": [
      "// fixture crate: the wire is what the handler list registers",
      "#[tauri::command]",
      "fn app_status() -> AppStatus { unimplemented!() }",
      "#[tauri::command]",
      "fn get_item() -> ItemDetail { unimplemented!() }",
      "fn main() {",
      "    tauri::Builder::new().invoke_handler(tauri::generate_handler![app_status, get_item]);",
      "}",
    ],
    "src/model.rs": [
      "#[derive(Serialize)]",
      "#[serde(rename_all = \"camelCase\")]",
      "pub struct AppStatus {",
      "    pub has_vault: bool,",
      "    pub vault_root: Option<String>,",
      "    #[serde(skip)]",
      "    pub secret_token: String,",
      "}",
      "",
      "#[derive(Serialize)]",
      "#[serde(rename_all = \"camelCase\")]",
      "pub struct ItemDetail {",
      "    pub file_name: String,",
      "    pub sources: Vec<SourceRow>,",
      "}",
      "",
      "#[derive(Serialize)]",
      "#[serde(rename_all = \"camelCase\")]",
      "pub struct SourceRow {",
      "    pub fetched_at: Option<String>,",
      "}",
    ],
    "ui/App.svelte": [
      "<script lang=\"ts\">",
      "  const st = await getStatus();",
      "  let root = st.vaultRoot;",
      "  let s = first.fetchedAt;",
      "  let list = item.sources;",
      "</script>",
      "<div>{st.hasVault}</div>",
    ],
    "ui/api.ts": [
      "export type AppStatus = { hasVault: boolean; vaultRoot: string | null };",
      "export const getStatus = () => invoke<AppStatus>(\"app_status\");",
    ],
    "ext/background.js": [
      "// the extension reads one key of one row",
      "const name = row.fileName;",
      "send({ name });",
    ],
  };

  let ok = 0;
  const failed = [];
  const unmeasured = [];
  try {
    // 1. the clean fixture: every key of every row has a reader, and the skipped field never
    //    reaches the client at all.
    add(writeAll("clean", base), "a clean fixture answers 0 and says pass", 0, /VERDICT: pass/,
      "a tool that ignores #[serde(skip)] reports secretToken and answers 4");

    // 2. one field re-added to a row: the finding must name the WIRE key of the added field.
    const readd = clone(base);
    readd["src/model.rs"].splice(12, 0, "    pub images_found: usize,");
    add(writeAll("readded", readd), "a field re-added to a row produces the finding that names its wire key", 4,
      /NO READER  imagesFound  row ItemDetail/,
      "a tool that cannot see a re-added field answers 0; one that counts Rust names names images_found, which is not a key on the wire");

    // 3. the dangerous direction of the rename rule: the client names only the Rust field name.
    add(writeAll("snakeonly", (() => {
      const s = clone(base);
      s["ui/App.svelte"] = [
        "<script>",
        "  const st = await getStatus();",
        "  let root = st.vault_root;",
        "  let s = first.fetched_at;",
        "  let list = item.sources;",
        "</script>",
        "<div>{st.has_vault}</div>",
      ];
      s["ext/background.js"] = ["const name = row.file_name;", "send({ name });"];
      s["ui/api.ts"] = ["export const getStatus = () => invoke<AppStatus>(\"app_status\");"];
      return s;
    })()), "a client that names only the Rust field name leaves the wire key unread - the finding still fires", 4,
      /NO READER  vaultRoot/,
      "a rename-blind tool counts vault_root as a reader of vaultRoot and answers 0 - the missed-finding direction, not the noisy one");

    // 4. an explicit #[serde(rename = "widget")]: the finding names widget, never gadget.
    add(writeAll("explicit", {
      "src/lib.rs": [
        "#[tauri::command]",
        "fn the_widget() -> Widget { unimplemented!() }",
        "#[tauri::command]",
        "fn other() -> Other { unimplemented!() }",
        "fn main() { tauri::generate_handler![the_widget, other]; }",
      ],
      "src/model.rs": [
        "#[derive(Serialize)]",
        "pub struct Widget {",
        "    #[serde(rename = \"widget\")]",
        "    pub gadget: String,",
        "}",
        "#[derive(Serialize)]",
        "pub struct Other { pub label: String }",
      ],
      "ui/App.svelte": ["<script>", "  let g = w.gadget;", "  let l = o.label;", "</script>"],
      "ext/background.js": ["x();"],
    }), "an explicit serde rename is the wire key: the finding names widget, not gadget", 4,
      /NO READER  widget  row Widget/,
      "a tool that applies rename_all but not rename reports gadget, and the words the case looks for never appear");

    // 5. a nested row's own key with no reader. A tool that only reads what a command returns
    //    never opens SourceRow and answers 0.
    const nested = clone(base);
    nested["ui/App.svelte"] = [
      "<script>",
      "  const st = await getStatus();",
      "  let root = st.vaultRoot;",
      "  let list = item.sources;",
      "</script>",
      "<div>{st.hasVault}</div>",
    ];
    add(writeAll("nestedrow", nested), "a key of a nested row with no reader is a finding naming that row", 4,
      /NO READER  fetchedAt  row SourceRow/,
      "a tool that stops at the struct a command returns never reads SourceRow and answers 0");

    // 6. prose is not a reader.
    add(writeAll("comment", (() => {
      const s = clone(base);
      s["ui/App.svelte"] = [
        "<script>",
        "  // st.vaultRoot was read here before the panel went away",
        "  const st = await getStatus();",
        "  let s = first.fetchedAt;",
        "  let list = item.sources;",
        "</script>",
        "<div>{st.hasVault}</div>",
      ];
      s["ext/background.js"] = ["/* row.fileName used to be printed here */", "x();"];
      return s;
    })()), "a key named only in a comment has no reader - the finding fires", 4, /NO READER  vaultRoot/,
      "a tool that counts comment text calls vaultRoot and fileName read and answers 0");

    // 7. a method call is not a field read: `at` is a wire key, `.at(0)` is Array.prototype.at.
    add(writeAll("methodcall", {
      "src/lib.rs": ["#[tauri::command]", "fn ticked() -> Ticked { unimplemented!() }", "fn main() { tauri::generate_handler![ticked]; }"],
      "src/model.rs": ["#[derive(Serialize)]", "pub struct Ticked { pub at: u64, pub done: bool }"],
      "ui/App.svelte": ["<script>", "  const first = rows.at(0);", "  let d = row.done;", "</script>"],
      "ext/background.js": ["other.at(2);"],
    }), "a method call like .at(0) does not count as reading a key named at", 4, /NO READER  at  row Ticked/,
      "a tool that reads .at( as a property access calls the key read and answers 0");

    // 8. a dynamic field: the source does not name its keys, so the row is not fully measured.
    //    Every other key here is read, so a tool that ignores the map says pass.
    const dyn = clone(base);
    dyn["src/model.rs"].splice(12, 0, "    pub by_site: BTreeMap<String, usize>,");
    dyn["ui/App.svelte"] = [
      "<script>",
      "  const st = await getStatus();",
      "  let root = st.vaultRoot;",
      "  let s = first.fetchedAt;",
      "  let list = item.sources;",
      "  for (const k of Object.keys(row.bySite)) { use(k); }",
      "</script>",
      "<div>{st.hasVault}</div>",
    ];
    add(writeAll("dynamic", dyn), "a BTreeMap field prints its keys as not measured and the run cannot answer 0", 2,
      /NOT MEASURED - keys that exist but cannot be enumerated/,
      "a tool that treats the map as an ordinary field answers 0 and calls the row measured");

    // 9. an enum row: variant tags are wire names, not a key set.
    add(writeAll("enumrow", {
      "src/lib.rs": ["#[tauri::command]", "fn verdict() -> Verdict { unimplemented!() }", "fn main() { tauri::generate_handler![verdict]; }"],
      "src/model.rs": ["#[derive(Serialize)]", "pub enum Verdict { Ok(String), Refused(String) }"],
      "ui/App.svelte": ["<script>", "  const v = await getVerdict();", "</script>", "<div>{v}</div>"],
      "ext/background.js": ["x();"],
    }), "an enum row is reported as keys not measured, never as clean", 2, /is an enum/,
      "a tool that reads an enum as a struct with no fields answers 0 for a row whose wire names it never counted");

    // 10. a command the handler list registers whose fn is gone: its row was never read.
    const ghost = clone(base);
    ghost["src/lib.rs"] = [
      "#[tauri::command]",
      "fn app_status() -> AppStatus { unimplemented!() }",
      "fn main() { tauri::generate_handler![app_status, get_item]; }",
    ];
    add(writeAll("ghostfn", ghost), "a registered command whose fn cannot be found answers 2, never pass", 2,
      /no fn of that name was found/,
      "a tool that enumerates only the fns it happens to find reports a clean wire with one row missing");

    // 11. a reader tree that is not there: nothing can be counted as read, and no key may be
    //     called unread either - the tree that might have read it was never opened. The fixture
    //     does have keys that look unread in the tree that is left, so this also proves the
    //     precedence: an incomplete scan answers 2, never 4 and never 0.
    const gone = writeAll("goneui", base);
    const g = spawn(gone, [path.join(gone, "no-such-tree"), path.join(gone, "ext")].join(","));
    const gOut = (g.stdout || "") + (g.stderr || "");
    if (g.status === null) unmeasured.push("a reader tree that is not there - the child produced no exit code at all");
    else if (g.status === 2 && /is not there/.test(gOut)) ok++;
    else failed.push(`a reader tree that is not there answers 2 even when keys look unread - exit ${g.status} wanted 2, words ${/is not there/.test(gOut)}; a broken tool would answer: ${"a tool that counts reads over a tree it never opened prints CLEAN over nothing, or reports findings from a scan it knows is short"}`);

    // 12. the same field with the skip attribute removed: now it IS on the wire and nobody reads it.
    const noskip = clone(base);
    noskip["src/model.rs"].splice(5, 1);
    add(writeAll("noskip", noskip), "the same field without serde skip is a finding naming its wire key", 4,
      /NO READER  secretToken  row AppStatus/,
      "a tool that treats every field it cannot match as off the wire answers 0");

    // 13. a command and an inner helper of the same name: only the attributed fn is the wire. This
    //     is what the first run got wrong - a helper named like its command made 30 of 95 commands
    //     read as ambiguous, so 30 rows were called unread by a tool that was not blind at all.
    add(writeAll("helper", {
      "src/lib.rs": [
        "#[tauri::command]",
        "fn search() -> Found { unimplemented!() }",
        "fn main() { tauri::generate_handler![search]; }",
      ],
      "src/model.rs": [
        "#[derive(Serialize)]",
        "#[serde(rename_all = \"camelCase\")]",
        "pub struct Found { pub hit_count: u64 }",
        "// the inner helper the command calls: same name, no command attribute, a row of its own",
        "pub fn search() -> Inner { unimplemented!() }",
        "#[derive(Serialize)]",
        "pub struct Inner { pub neverSentAnywhere: String }",
      ],
      "ui/App.svelte": ["<script>", "  let n = found.hitCount;", "</script>"],
      "ext/background.js": ["x();"],
    }), "a helper fn of the same name as a command is not a second wire row - the command's row is read", 0,
      /VERDICT: pass/,
      "a tool that treats any same-named fn as the command reports 30 commands ambiguous on this repo and calls their rows unread");

    // 14. a row in another crate, named the way the source names it. The module comes from the
    //     crate's Cargo name, not its directory: this crate lives in other/ and is called wire_crate.
    //     Two structs share the short name, so a tool that names the module from the directory cannot
    //     tell them apart and answers 2 for a row that is sitting there readable.
    const xroot = writeAll("crosscrate", {
      "src/lib.rs": [
        "#[tauri::command]",
        "fn spare() -> wire_crate::Extra { unimplemented!() }",
        "fn main() { tauri::generate_handler![spare]; }",
      ],
      "src/model.rs": [
        "#[derive(Serialize)]",
        "pub struct Extra { pub onlyInThisCrate: String }",
      ],
      "other/Cargo.toml": ["[package]", "name = \"wire-crate\"", "version = \"0.0.0\""],
      "other/src/extra.rs": [
        "#[derive(Serialize)]",
        "#[serde(rename_all = \"camelCase\")]",
        "pub struct Extra { pub spare_key: String }",
      ],
      "ui/App.svelte": ["<script>", "  let k = e.spareKey;", "</script>"],
      "ext/background.js": ["x();"],
    });
    add(xroot, "a row named by its crate's Cargo name resolves to that crate's file, not to a same-named struct at home", 0,
      /Extra\s+\S*other\/src\/extra\.rs:\d+\s+<- command spare/,
      "a tool that derives the module from the directory name cannot match wire_crate to other/, sees two candidates, and calls the row unread",
      { crates: [path.join(xroot, "src"), path.join(xroot, "other", "src")].join(",") });

    // 15. prose braces and raw strings must not move anything, and the blanked copy must keep the
    //     file's length: the serde attribute of the row below is read out of the RAW text at offsets
    //     found in the blanked one. It lost 640 bytes over lib.rs on the first run and every rename
    //     in that file then read as no rename.
    add(writeAll("blanker", {
      "src/lib.rs": [
        "#[tauri::command]",
        "fn ticked() -> Ticked { unimplemented!() }",
        "fn main() { tauri::generate_handler![ticked]; }",
      ],
      "src/model.rs": [
        "pub const PROSE: &str = r##\"{ not a struct } #[serde(rename_all = \"SCREAMING_SNAKE_CASE\")]\"##;",
        "// a brace in a comment { } cannot open a row",
        "/* nested /* brace } in */ prose { */",
        "#[derive(Serialize)]",
        "#[serde(rename_all = \"camelCase\")]",
        "pub struct Ticked { pub hit_count: u64 }",
      ],
      "ui/App.svelte": ["<script>", "  let n = t.hitCount;", "</script>"],
      "ext/background.js": ["x();"],
    }), "prose braces and a raw string cannot move a row, and the rename below them still applies", 0,
      /VERDICT: pass/,
      "a blanker that appends instead of blanking in place shifts every later offset: the rename_all is read from the wrong bytes and the row's keys come out under names no client ever saw");

    // 14b. a handler entry whose fn carries no command attribute: the row it sends was never read.
    const noAttr = clone(base);
    noAttr["src/lib.rs"].splice(3, 1);
    add(writeAll("noattr", noAttr), "a handler entry whose fn has no command attribute answers 2, never pass", 2,
      /carries no command attribute/,
      "a tool that takes any fn of that name reads a helper's row and calls the real row measured");

    // 17. the command attribute above `async` still belongs to the fn. An attribute walk that only
    //     knows `pub` stops at the word `async` and the command looks unattributed: 24 of this app's
    //     95 commands are async, and that walk called all 24 rows unread.
    add(writeAll("asyncfn", {
      "src/lib.rs": [
        "#[tauri::command]",
        "pub async fn slow() -> SlowRow { unimplemented!() }",
        "fn main() { tauri::generate_handler![slow]; }",
      ],
      "src/model.rs": ["#[derive(Serialize)]", "pub struct SlowRow { pub waited: u64 }"],
      "ui/App.svelte": ["<script>", "  let w = s.waited;", "</script>"],
      "ext/background.js": ["x();"],
    }), "an async command fn is still a command - its row is read", 0, /VERDICT: pass/,
      "a walk back that stops at `async` finds no command attribute and answers 2 for 24 of the 95 commands here");

    // 18. prose is not a string. A svelte file says vault's and don't in its markup, and an
    //     apostrophe there opened a string frame that ran to the next quote anywhere in the file,
    //     blanking the reads between the two - five keys GamesView really reads were printed as
    //     findings that way. A `'` or `"` ends with its line; a template may still span lines.
    add(writeAll("prose", {
      "src/lib.rs": ["#[tauri::command]", "fn thing() -> Thing { unimplemented!() }", "fn main() { tauri::generate_handler![thing]; }"],
      "src/model.rs": ["#[derive(Serialize)]", "#[serde(rename_all = \"camelCase\")]", "pub struct Thing { pub found_key: String }"],
      "ui/App.svelte": [
        "<script>",
        "  const v = await getThing();",
        "</script>",
        "<p>the vault's own folder</p>",
        "<div>{v.foundKey}</div>",
      ],
      "ext/background.js": ["x();"],
    }), "an apostrophe in prose cannot blank the reads after it", 0, /VERDICT: pass/,
      "a quote frame that runs to the next quote anywhere in the file blanked lines 201 to 303 of GamesView.svelte and printed five read keys as findings");

    // 19. a quote that never closes is said, not answered: whatever it covered was not counted as
    //     code, so no key in that file may be called unread.
    add(writeAll("unclosed", {
      "src/lib.rs": ["#[tauri::command]", "fn thing() -> Thing { unimplemented!() }", "fn main() { tauri::generate_handler![thing]; }"],
      "src/model.rs": ["#[derive(Serialize)]", "pub struct Thing { pub found_key: String }"],
      "ui/App.svelte": [
        "<script>",
        "  const v = await getThing();",
        "  const note = `a backtick that opens and never closes",
        "  let k = v.foundKey;",
        "</script>",
      ],
      "ext/background.js": ["x();"],
    }), "a string that never closes makes the run answer 2 and name the line it opened at", 2,
      /never closes by the end of the file/,
      "a tool that says nothing about an unclosed frame prints CLEAN over the code it blanked, which is the #138 bug in another hat");

    // 20. a mirror is not a reader. The key is named in the TypeScript mirror and by nobody else:
    //     counting a `key: Type` line as a read is how a deleted field keeps looking used.
    add(writeAll("mirroronly", {
      "src/lib.rs": ["#[tauri::command]", "fn thing() -> Thing { unimplemented!() }", "fn main() { tauri::generate_handler![thing]; }"],
      "src/model.rs": ["#[derive(Serialize)]", "#[serde(rename_all = \"camelCase\")]", "pub struct Thing { pub kept_key: String, pub mirror_only: String }"],
      "ui/App.svelte": ["<script>", "  let k = t.keptKey;", "</script>"],
      "ui/api.ts": ["export type Thing = { keptKey: string; mirrorOnly: string };"],
      "ext/background.js": ["x();"],
    }), "a key named only in the TypeScript mirror has no reader - the finding fires and says where it is named", 4,
      /NO READER  mirrorOnly  row Thing[\s\S]*named only where it is declared/,
      "a tool that counts a `key: Type` line as a read calls the mirror a reader and answers 0 for a field no screen ever touches");

    // 21. a quote that closes but swallows half the file is said too. A template that spans more
    //     lines than any real string here spans is a mangle, not a string: the code it covered is
    //     not read, and the run says so instead of answering. Added in review on 2027-01-01 - the
    //     rule was in the tool and no fixture reached it, so turning it off changed nothing
    //     (measured: the guard run still answered 20/20 with the span check disabled).
    add(writeAll("longstring", {
      "src/lib.rs": ["#[tauri::command]", "fn thing() -> Thing { unimplemented!() }", "fn main() { tauri::generate_handler![thing]; }"],
      "src/model.rs": ["#[derive(Serialize)]", "pub struct Thing { pub found_key: String }"],
      "ui/App.svelte": [
        "<script>",
        "  const v = await getThing();",
        "  const blob = `a template that opens here",
        ...Array.from({ length: 34 }, () => "    filler line"),
        "  `;",
        "  let k = v.foundKey;",
        "</script>",
      ],
      "ext/background.js": ["x();"],
    }), "a string spanning more lines than any real string here spans makes the run answer 2 and name it", 2,
      /more than a string of this kind spans/,
      "a tool that treats a 36-line string as ordinary text counts whatever it covered and answers 0 - a mangled reader file passes as clean");

    for (const c of cases) {
      const r = spawn(c.root, c.extra && c.extra.readers, c.extra && c.extra.crates);
      if (r.status === null) { unmeasured.push(`${c.what} - the child produced no exit code at all`); continue; }
      const out = (r.stdout || "") + (r.stderr || "");
      if (r.status === c.want && c.words.test(out)) { ok++; continue; }
      failed.push(`${c.what} - exit ${r.status} wanted ${c.want}, words ${c.words.test(out) ? "matched" : "not found"}; ${c.broken}`);
      for (const l of out.split(/\r?\n/).filter(Boolean).slice(0, 8)) failed.push("        " + l);
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }

  const total = cases.length + 1;
  if (unmeasured.length) {
    console.log(`NOT MEASURED ${ok}/${total} guard cases OK, ${unmeasured.length} not measured`);
    for (const u of unmeasured) console.log(`  ${u}`);
    process.exit(2);
  }
  console.log(`${ok}/${total} guard cases OK`);
  if (failed.length) {
    for (const f of failed) console.log(`  FAIL  ${f}`);
    process.exit(1);
  }
  process.exit(0);
}

// ---------------------------------------------------------------- main
const argv = process.argv.slice(2);
if (argv.includes("--help") || argv.includes("-h")) {
  console.log("usage: node tools\\wire-readers.js [--lib <file>] [--crates <dir,dir>] [--readers <dir,dir>] [--self-check]");
  process.exit(0);
}
if (argv.includes("--self-check")) selfCheck();
const opts = {
  lib: argOf(argv, "lib", DEF_LIB),
  crates: argList(argv, "crates").length ? argList(argv, "crates") : DEF_CRATES,
  readers: argList(argv, "readers").length ? argList(argv, "readers") : DEF_READERS,
};
process.exit(report(sweep(opts)));
