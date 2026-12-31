# Rar fixtures

Four real `.rar` archives, 10.5 KB in total, used by the tests in `../../src`
(`archive::tests`; `importer::tests` imports `crypted.rar` and `archive.part1.rar`
through the game-import door, #120). Real archives are the only possible RAR5
fixtures: the unrar library is read-only — its own licence forbids re-creating
the compressor — and RAR5 headers are checked with BLAKE2sp, so nothing this
build can synthesise parses as RAR5. The hand-rolled fixtures in the tests are
therefore old-generation stored files, and these four carry the real-world
half of the coverage.

| file | format | what it pins |
| --- | --- | --- |
| `comment.rar` | RAR5, unencrypted | listing a real RAR5 and reading one entry's bytes |
| `crypted.rar` | old generation, one password-protected entry | the refusal answers by name, not an empty list |
| `unicode-entry.rar` | RAR5, name contains U+2764 U+FE0F | the entry name crosses the crate and the listing intact |
| `archive.part1.rar` | RAR4-era multipart, part 2 absent | a missing volume answers a named note, not a short list |

Provenance and licence: all four come from the `unrar` Rust crate (v0.5.8,
`muja/unrar.rs`), which is dual-licensed MIT / Apache-2.0 and ships these files
in its published package under `data/`; the copies are byte-for-byte. Their
content is trivial (`target`/`Cargo.lock` lines, `foobar`), authored inside
that project. The `unrar` crate itself wraps the unRAR C source under the
UnRAR licence, which forbids re-creating the compressor — this repository
reads archives only, never writes them, and `archive.rs` has no write path at
all (invariant 52), so nothing here is in tension with that licence.
