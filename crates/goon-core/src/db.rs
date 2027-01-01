//! Schema v1 + tiny repository helpers. Thumbnails are encrypted BLOBs in the
//! DB (whole-vault nuke stays trivial); content-hash keyed for dedup.

use crate::model::{Item, ItemKind, Status};
use crate::query::{
    closed_values, computed_bands, keywords, Dir, Plan, Scope, Sort, SortField, SuggestCtx, Value,
    GAMES_ONLY_SORT_FIELDS,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub fn init_schema(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "BEGIN;
        CREATE TABLE IF NOT EXISTS meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS items (
            id             TEXT PRIMARY KEY,
            kind           TEXT NOT NULL CHECK (kind IN ('game','gallery','post')),
            title          TEXT NOT NULL,
            original_title TEXT,
            circle         TEXT,
            status         TEXT NOT NULL DEFAULT 'seen',
            dnf            INTEGER NOT NULL DEFAULT 0,
            rating         INTEGER,
            notes          TEXT NOT NULL DEFAULT '',
            version        TEXT,
            created_at     TEXT NOT NULL,
            updated_at     TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS sources (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            item_id    TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            site       TEXT NOT NULL,
            url        TEXT NOT NULL,
            source_id  TEXT,
            fetched_at TEXT,
            raw        TEXT,
            dead       INTEGER NOT NULL DEFAULT 0,
            UNIQUE (site, url)
        );

        CREATE TABLE IF NOT EXISTS tag_types (
            id       INTEGER PRIMARY KEY,
            key      TEXT NOT NULL UNIQUE,
            label    TEXT NOT NULL,
            priority INTEGER NOT NULL DEFAULT 0,
            color    TEXT
        );

        CREATE TABLE IF NOT EXISTS tags (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            name    TEXT NOT NULL UNIQUE,
            type_id INTEGER NOT NULL REFERENCES tag_types(id)
        );

        CREATE TABLE IF NOT EXISTS item_tags (
            item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            tag_id  INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
            PRIMARY KEY (item_id, tag_id)
        );

        CREATE TABLE IF NOT EXISTS media (
            id      INTEGER PRIMARY KEY AUTOINCREMENT,
            item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            kind    TEXT NOT NULL DEFAULT 'thumb',
            hash    TEXT NOT NULL,
            mime    TEXT NOT NULL,
            width   INTEGER,
            height  INTEGER,
            data    BLOB NOT NULL
        );

        CREATE UNIQUE INDEX IF NOT EXISTS media_hash_idx ON media (item_id, kind, hash);
        CREATE INDEX IF NOT EXISTS items_status_idx ON items (status);
        CREATE INDEX IF NOT EXISTS items_updated_idx ON items (updated_at DESC);
        CREATE INDEX IF NOT EXISTS sources_item_idx ON sources (item_id);

        INSERT OR IGNORE INTO meta (key, value) VALUES ('schema_version', '1');

        CREATE TABLE IF NOT EXISTS site_settings (
            site    TEXT PRIMARY KEY,
            enabled INTEGER NOT NULL DEFAULT 1,
            cookie  TEXT NOT NULL DEFAULT '',
            rate_ms INTEGER NOT NULL DEFAULT 700
        );

        CREATE TABLE IF NOT EXISTS updates (
            id          INTEGER PRIMARY KEY AUTOINCREMENT,
            item_id     TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            site        TEXT NOT NULL,
            old_version TEXT,
            new_version TEXT,
            seen_at     TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS updates_item_idx ON updates (item_id);

        CREATE TABLE IF NOT EXISTS match_suggestions (
            item_id    TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            site       TEXT NOT NULL,
            url        TEXT NOT NULL,
            title      TEXT NOT NULL,
            confidence REAL NOT NULL,
            found_at   TEXT NOT NULL,
            UNIQUE (item_id, site, url)
        );

        CREATE TABLE IF NOT EXISTS mods (
            id         INTEGER PRIMARY KEY AUTOINCREMENT,
            item_id    TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            name       TEXT NOT NULL,
            kind       TEXT NOT NULL DEFAULT 'other',
            path       TEXT NOT NULL,
            args       TEXT NOT NULL DEFAULT '',
            created_at TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_mods_item ON mods(item_id);

        CREATE TABLE IF NOT EXISTS pair_dismissals (
            a_id         TEXT NOT NULL,
            b_id         TEXT NOT NULL,
            dismissed_at TEXT NOT NULL,
            PRIMARY KEY (a_id, b_id)
        );

        CREATE TABLE IF NOT EXISTS source_images (
            id        INTEGER PRIMARY KEY AUTOINCREMENT,
            item_id   TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
            url       TEXT NOT NULL,
            mime      TEXT,
            found_at  INTEGER NOT NULL,
            stored_at INTEGER
        );
        CREATE UNIQUE INDEX IF NOT EXISTS source_image_url_idx ON source_images (item_id, url);

        COMMIT;",
    )?;

    // Versioned migrations, run in order. Every step is idempotent so opening
    // an old vault upgrades it in place (DESIGN §4.1: no vault has been published
    // yet, but field-test vaults exist and must keep working).
    let v = schema_version(conn).unwrap_or(1);
    if v < 2 {
        conn.execute_batch(
            "BEGIN;
            INSERT OR IGNORE INTO tag_types (id, key, label, priority, color) VALUES
                (1, 'user_status', 'Personal', 100, '#4ade80'),
                (2, 'site_flag',   'Site',      50, NULL),
                (3, 'content',     'Content',   10, NULL);

            INSERT OR IGNORE INTO tags (id, name, type_id) VALUES
                (1, 'complete', 1),
                (2, 'dnf',      1),
                (3, 'replay',   1);

            UPDATE meta SET value = '2' WHERE key = 'schema_version';
            COMMIT;",
        )?;
    }
    if v < 3 {
        // Field report: direct-file sites named after the first host label
        // ("i" for i.4cdn.org, "wimg" for wimg.rule34.xxx, "booru" for
        // booru.allthefallen.moe). Fold them into their real sites.
        conn.execute_batch(
            "BEGIN;
            UPDATE sources SET site = '4chan' WHERE site = 'i' AND url LIKE '%4cdn.org%';
            UPDATE sources SET site = 'rule34' WHERE site = 'wimg' AND url LIKE '%rule34%';
            UPDATE sources SET site = 'allthefallen' WHERE site = 'booru' AND url LIKE '%allthefallen%';
            UPDATE meta SET value = '3' WHERE key = 'schema_version';
            COMMIT;",
        )?;
    }
    if v < 4 {
        // #18: optional per-game launcher override. Kept out of the base CREATE
        // so ALTER runs exactly once on both fresh and existing vaults. Guarded
        // so re-running is a no-op (idempotent migrations).
        let has_col = conn
            .prepare("SELECT 1 FROM pragma_table_info('items') WHERE name = 'launch_path'")
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        conn.execute_batch(&format!(
            "BEGIN;
            {alter}
            UPDATE meta SET value = '4' WHERE key = 'schema_version';
            COMMIT;",
            alter = if has_col {
                ""
            } else {
                "ALTER TABLE items ADD COLUMN launch_path TEXT;"
            }
        ))?;
    }
    if v < 5 {
        // #14: online-match suggestions. The table itself is in the base batch
        // (CREATE TABLE IF NOT EXISTS), so existing vaults pick it up there —
        // this step only records the version.
        conn.execute_batch(
            "BEGIN;
            UPDATE meta SET value = '5' WHERE key = 'schema_version';
            COMMIT;",
        )?;
    }
    if v < 6 {
        // #25: mod/tool launch recipes (D10). Like suggestions, the table lives
        // in the base batch so existing vaults gain it in place.
        conn.execute_batch(
            "BEGIN;
            UPDATE meta SET value = '6' WHERE key = 'schema_version';
            COMMIT;",
        )?;
    }
    if v < 7 {
        // #25 increment 2: DLL mod deploy state. A recipe is either just
        // linked (a launch recipe) or applied (files deployed into the game
        // folder with *.flowbak backups). Guarded ALTER for existing vaults.
        let has_col = conn
            .prepare("SELECT 1 FROM pragma_table_info('mods') WHERE name = 'status'")
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        conn.execute_batch(&format!(
            "BEGIN;
            {alter}
            UPDATE meta SET value = '7' WHERE key = 'schema_version';
            COMMIT;",
            alter = if has_col {
                ""
            } else {
                "ALTER TABLE mods ADD COLUMN status TEXT NOT NULL DEFAULT 'linked';
                 ALTER TABLE mods ADD COLUMN manifest TEXT;"
            }
        ))?;
    }
    if v < 8 {
        // #31: "keep both" for duplicate suggestions. The table lives in the
        // base batch so existing vaults gain it in place; dismissed pairs never
        // resurface. (ids stored canonically: a_id < b_id.)
        conn.execute_batch(
            "BEGIN;
            UPDATE meta SET value = '8' WHERE key = 'schema_version';
            COMMIT;",
        )?;
    }
    if v < 9 {
        // #53: the candidate images a source page offered, kept whether or not
        // we ever downloaded them, so "what was on that page" survives a
        // re-fetch and a half-finished gallery can be finished later. Like
        // #14/#25/#31, the table is in the base batch (CREATE TABLE IF NOT
        // EXISTS), so existing vaults pick it up there - this step only records
        // the version.
        conn.execute_batch(
            "BEGIN;
            UPDATE meta SET value = '9' WHERE key = 'schema_version';
            COMMIT;",
        )?;
    }
    if v < 10 {
        migrate_v10(conn)?;
    }
    if v < 11 {
        migrate_v11(conn)?;
    }
    if v < 12 {
        migrate_v12(conn)?;
    }
    if v < 13 {
        migrate_v13(conn)?;
    }
    if v < 14 {
        migrate_v14(conn)?;
    }
    if v < 15 {
        migrate_v15(conn)?;
    }
    if v < 16 {
        migrate_v16(conn)?;
    }
    if v < 17 {
        migrate_v17(conn)?;
    }
    if v < 18 {
        migrate_v18(conn)?;
    }
    if v < 19 {
        migrate_v19(conn)?;
    }
    Ok(())
}

/// #76: the data model the query box reads. Three changes in one step:
///
/// * `tags` rebuilt so one row is *(origin site, the name that site spells)* —
///   `site` / `ns` / `name` / `fold` — which is what lets e-hentai's
///   `female:big_breasts` and gelbooru's `big_breasts` stay two rows and still
///   answer one bare token (plan §3.1).
/// * The **facts** the meta predicates read. In `media` for bytes the vault
///   holds (`bytes`, `duration_ms`, `animated`, plus `probed_at` marking which
///   rows a container has already answered for) and in `sources` for bytes it
///   does not (a disk path or a bare link: `bytes`, `duration_ms`, `width`,
///   `height`, `probed_at`). Every one of them is NULL until something measured
///   it — an unknown fact never matches a predicate (76-rulings B).
/// * The `extension` tag type (76-rulings A): "what the file calls itself",
///   kept separate from `type:`, which is what GoonFlow computed from bytes.
///
/// Idempotent: each ALTER is guarded on `pragma_table_info` and the tags
/// rebuild only runs while `tags.fold` is missing.
fn migrate_v10(conn: &Connection) -> rusqlite::Result<()> {
    // ---- facts columns, guarded so a half-finished upgrade is a no-op --------
    let mut adds: Vec<String> = Vec::new();
    for (table, col, decl) in [
        ("media", "bytes", "INTEGER"),
        ("media", "duration_ms", "INTEGER"),
        ("media", "animated", "INTEGER"),
        ("media", "probed_at", "TEXT"),
        ("sources", "bytes", "INTEGER"),
        ("sources", "duration_ms", "INTEGER"),
        ("sources", "width", "INTEGER"),
        ("sources", "height", "INTEGER"),
        ("sources", "probed_at", "TEXT"),
    ] {
        if !has_column(conn, table, col) {
            adds.push(format!("ALTER TABLE {table} ADD COLUMN {col} {decl};"));
        }
    }
    if !adds.is_empty() {
        conn.execute_batch(&format!("BEGIN;\n{}\nCOMMIT;", adds.join("\n")))?;
    }

    // ---- the tags rebuild ---------------------------------------------------
    if !has_column(conn, "tags", "fold") {
        rebuild_tags_v10(conn)?;
    }

    conn.execute_batch(
        "BEGIN;
        -- 76-rulings A: 'what the file calls itself' is its own tag type, so an
        -- mp4/gif/webp tag can never be mistaken for site vocabulary. Low
        -- priority: it must not crowd the Complete chip (D9).
        INSERT OR IGNORE INTO tag_types (id, key, label, priority, color) VALUES
            (4, 'extension', 'File', 5, NULL);

        -- f95's [Completed] prefix is a site fact, not a content tag (D9); it
        -- arrived as content and is corrected here (plan §9 decision 11).
        UPDATE tags SET type_id = 2 WHERE name = 'f95-completed' AND type_id = 3;

        -- The byte size of a stored row is a fact the engine can state exactly,
        -- and without moving the BLOB: length() on an encrypted row returns the
        -- plaintext length (measured through SQLCipher, TESTING item 40).
        UPDATE media SET bytes = length(data) WHERE bytes IS NULL;

        -- A pre-v10 writer wrote 0 for a header it could not read. 0 px is not a
        -- measurement, and a `width<400` query would have matched it: those
        -- become NULL, which is what 'never measured' means (invariant 27).
        UPDATE media SET width = NULL, height = NULL
         WHERE kind = 'full' AND (width = 0 OR height = 0);

        -- What v10 deliberately does NOT do: read the stored files. Pixel size
        -- and animation are facts about bytes, and getting them means reading
        -- every original once — on a large vault that is minutes of blocking
        -- right after the passphrase, which D15 forbids. So those columns stay
        -- NULL (and so never match a predicate) until refine_stored_facts runs
        -- as the facts job (stage S7); anything stored from v10 forward carries
        -- them as it is written.
        --
        -- The planner's index set (plan §6). media(item_id,kind) is deliberately
        -- missing: media_hash_idx already covers that prefix.
        CREATE INDEX IF NOT EXISTS tags_fold_idx ON tags (fold);
        CREATE INDEX IF NOT EXISTS tags_name_idx ON tags (name);
        CREATE INDEX IF NOT EXISTS tags_site_name_idx ON tags (site, name);
        CREATE INDEX IF NOT EXISTS item_tags_tag_idx ON item_tags (tag_id, item_id);
        CREATE INDEX IF NOT EXISTS sources_site_item_idx ON sources (site, item_id);

        UPDATE meta SET value = '10' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// Schema v11 (#76 stage S7 / #78): the two columns the facts job needs to say
/// **why** a fact is still missing, and the two partial indexes that let it find
/// the un-measured rows without scanning the library.
///
/// A note column is not decoration. `probed_at` says a row was looked at; it
/// cannot tell "the host ignores `Range`" from "this container has no duration
/// atom" from "the file on disk is 12 bytes". Those are different sentences to the
/// user and different bugs to whoever reads the log next, and all three leave the
/// same NULL fact — so the reason has to be stored next to the fact, not only in
/// the job's live strip note, which is gone the moment the job ends.
///
/// The indexes are partial on purpose (`WHERE probed_at IS NULL`): they stay small
/// as the library grows, and once the vault is measured they hold nothing at all.
/// Idempotent like every other step: each `ALTER` is guarded on `pragma_table_info`
/// and the indexes are `IF NOT EXISTS`.
fn migrate_v11(conn: &Connection) -> rusqlite::Result<()> {
    let mut adds: Vec<String> = Vec::new();
    for (table, col) in [("media", "probe_note"), ("sources", "probe_note")] {
        if !has_column(conn, table, col) {
            adds.push(format!(
                "ALTER TABLE {table} ADD COLUMN {col} TEXT;",
                table = table,
                col = col
            ));
        }
    }
    conn.execute_batch(&format!(
        "BEGIN;\n{}\nCOMMIT;",
        if adds.is_empty() {
            String::new()
        } else {
            adds.join("\n")
        }
    ))?;
    conn.execute_batch(
        "BEGIN;
        -- the job's own progress question, as an index seek rather than a scan:
        -- `WHERE probed_at IS NULL ORDER BY id LIMIT n` is what resume reads.
        CREATE INDEX IF NOT EXISTS media_pending_probe_idx
            ON media (id) WHERE probed_at IS NULL;
        CREATE INDEX IF NOT EXISTS sources_pending_probe_idx
            ON sources (id) WHERE probed_at IS NULL;

        UPDATE meta SET value = '11' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// Schema v12 (#97): the fact sort keys as materialized columns on `items`, kept
/// current by triggers.
///
/// Why the card asked: `sort:size` had SQLite re-evaluate the two-arm `MAX`
/// subquery for every row of the match set — once per page row in the key column,
/// again per key in the `ORDER BY`, and again in each cursor arm — measured at
/// 569 ms a page against a 100 k-item library, about eleven times plan §6
/// clause 1's budget, and flat with page depth. The card's option list was
/// measure, not inherit: as a column the order costs what a column order costs,
/// and that is what the scale probe re-measured (TESTING item 65 records the
/// numbers; none are claimed here).
///
/// Why triggers rather than refreshing at the write sites: the columns must be
/// right after **every** change to `media`/`sources` — the facts job, the store
/// writers, a source added or removed, the dedupe merge (which *moves* sources
/// with `UPDATE ... SET item_id` and re-inserts media rows), and raw fixture
/// inserts in tests and probes. A list of write sites is a list that can miss
/// one, and a missed refresh is a grid whose order lies; triggers cannot miss
/// one. And the trigger body spells exactly [`crate::query::fact_key`] — the
/// same expression the `size>`-style filters read — so the column and the
/// subquery agree by construction, not by comment.
///
/// The backfill runs **before** the triggers are created, so a 100 k-item vault
/// pays for it as one statement rather than per row. Idempotent like every
/// other step: each `ALTER` is guarded on `pragma_table_info`, the triggers are
/// `IF NOT EXISTS`, and re-running at v12 re-syncs the columns from the fact
/// tables — which also makes the step its own repair.
fn migrate_v12(conn: &Connection) -> rusqlite::Result<()> {
    let mut adds: Vec<String> = Vec::new();
    for (col, decl) in [
        ("fact_bytes", "INTEGER"),
        ("fact_duration_ms", "INTEGER"),
        ("fact_width", "INTEGER"),
        ("fact_source", "TEXT"),
    ] {
        if !has_column(conn, "items", col) {
            adds.push(format!("ALTER TABLE items ADD COLUMN {col} {decl};"));
        }
    }
    if !adds.is_empty() {
        conn.execute_batch(&format!("BEGIN;\n{}\nCOMMIT;", adds.join("\n")))?;
    }

    // The definitions the query box sorts and filters by; the columns hold exactly
    // what these spell. One pass while no trigger exists to pay it per row.
    recompute_fact_keys(conn)?;
    for ddl in fact_key_trigger_ddls() {
        conn.execute(&ddl, [])?;
    }

    conn.execute_batch(
        "BEGIN;
        UPDATE meta SET value = '12' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// The `SET` clause that fills the four kept fact columns from the live definitions. One
/// builder, read by `migrate_v12`, by `migrate_v15`, and by every trigger body — so a
/// definition change lands in the columns, the triggers and the next vault in one place.
fn fact_key_set_clause() -> String {
    format!(
        "fact_bytes = {b}, fact_duration_ms = {d}, fact_width = {w}, fact_source = {s}",
        b = crate::query::fact_key("bytes"),
        d = crate::query::fact_key("duration_ms"),
        w = crate::query::fact_key("width"),
        s = crate::query::source_key(),
    )
}

/// One pass over the vault, refilling the kept columns from the definitions.
fn recompute_fact_keys(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(&format!("UPDATE items SET {}", fact_key_set_clause()), [])
        .map(|_| ())
}

/// The six `fact_keys_*` triggers as DDL, built from the same clause so a body can never
/// hold an older definition than the column it fills.
///
/// `url` is in the watched list of the two `sources` updates because of #107: the kept
/// source key *is* a URL now, so editing one moves the item's place in `sort:source`. A
/// watched list that leaves it out is not a missed optimisation, it is a stale order.
fn fact_key_trigger_ddls() -> Vec<String> {
    let set_clause = fact_key_set_clause();
    let recompute = |item: &str| format!("UPDATE items SET {set_clause} WHERE items.id = {item};");
    // The giver's side of an update only matters when the row really changed hands, so
    // a same-item write — every facts pass, every store — pays one item update, not two.
    let recompute_giver = format!(
        "UPDATE items SET {set_clause} WHERE items.id = OLD.item_id AND \
         OLD.item_id <> NEW.item_id;"
    );
    // A `media` row only carries a fact when it is an original, so every media trigger
    // is guarded on the same rule the definition reads (`ORIGINAL_MEDIA_ROW`, pinned by
    // a test below): a thumbnail insert, re-encode or delete then costs nothing. A
    // `sources` row always carries one. Media rows never move between items in today's
    // writers (`merge_items` re-inserts them at the keeper), but `kind` and `item_id`
    // are in the watched column list so a future writer that does move or re-class one
    // cannot leave a stale key behind.
    let original = |row: &str| format!("{row}.{}", crate::query::ORIGINAL_MEDIA_ROW);
    [
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_keys_media_ai AFTER INSERT ON media \
             WHEN {new} BEGIN {} END",
            recompute("NEW.item_id"),
            new = original("NEW")
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_keys_media_au AFTER UPDATE OF bytes, \
             duration_ms, width, kind, item_id ON media \
             WHEN {new} OR {old} BEGIN {mine} {giver} END",
            mine = recompute("NEW.item_id"),
            giver = recompute_giver,
            new = original("NEW"),
            old = original("OLD")
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_keys_media_ad AFTER DELETE ON media \
             WHEN {old} BEGIN {} END",
            recompute("OLD.item_id"),
            old = original("OLD")
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_keys_sources_ai AFTER INSERT ON sources BEGIN {} END",
            recompute("NEW.item_id")
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_keys_sources_au AFTER UPDATE OF bytes, \
             duration_ms, width, site, url, item_id ON sources BEGIN {mine} {giver} END",
            mine = recompute("NEW.item_id"),
            giver = recompute_giver
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_keys_sources_ad AFTER DELETE ON sources BEGIN {} END",
            recompute("OLD.item_id")
        ),
    ]
    .into_iter()
    .collect()
}

/// #109: the `SET` clause that fills the kept tag count from the one definition
/// ([`crate::query::tag_count_key`]), and the triggers below that run it.
///
/// Kept apart from [`fact_key_set_clause`] because it watches a **different table**:
/// `item_tags`, not `media` / `sources`. Folding the count into that clause would make every
/// thumbnail write and every source row pay for a tag count it has nothing to do with, and
/// the fact triggers' watched lists would have to name `item_tags`, which they cannot —
/// `AFTER UPDATE OF … ON media` has no `item_tags` column in it.
fn tag_count_set_clause() -> String {
    format!("fact_tags = {}", crate::query::tag_count_key())
}

/// One pass over the vault, refilling the kept count from the links that exist. It runs
/// while no trigger exists, so a migration is one statement rather than one firing per link
/// — the ordering [`recompute_fact_keys`] uses for the same reason.
fn recompute_tag_counts(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(&format!("UPDATE items SET {}", tag_count_set_clause()), [])
        .map(|_| ())
}

/// The three `fact_tags_item_tags_*` triggers as DDL, built from
/// [`tag_count_set_clause`] so a body cannot hold an older definition than the column.
///
/// Three triggers on one table cover every count in the vault: `item_tags` is the only
/// writer of a tag link — the app's *Tag* editor, an ingest that arrives with tags, a
/// duplicate merge and a tag delete all go through this table, and a tag delete reaches it as
/// an `ON DELETE CASCADE` (`PRAGMA foreign_keys = ON`, `crates/vault/src/lib.rs`).
///
/// The update trigger watches `item_id` only. That is not an oversight: a count is *how many*
/// links an item has, so moving a link to another item changes two counts and renaming or
/// merging a tag (an update of `tag_id`) changes none. Watching `tag_id` as well would make
/// every merge pay two recomputes to find out nothing moved.
///
/// Public so the scale probe can take the triggers **down**, time a tag import without them,
/// and put back exactly the strings that ship — a paraphrase in a probe measures a schema the
/// app does not have, which is the reason [`fact_index_ddls`] is public too.
pub fn tag_count_trigger_ddls() -> Vec<String> {
    let set_clause = tag_count_set_clause();
    let recompute = |item: &str| format!("UPDATE items SET {set_clause} WHERE items.id = {item};");
    // The giver's count only moves when the link really changed hands; a same-item update is
    // one recompute, not two (the fact triggers read the same rule).
    let recompute_giver = format!(
        "UPDATE items SET {set_clause} WHERE items.id = OLD.item_id AND \
         OLD.item_id <> NEW.item_id;"
    );
    [
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_tags_item_tags_ai AFTER INSERT ON item_tags \
             BEGIN {} END",
            recompute("NEW.item_id")
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_tags_item_tags_au AFTER UPDATE OF item_id \
             ON item_tags BEGIN {mine} {giver} END",
            mine = recompute("NEW.item_id"),
            giver = recompute_giver
        ),
        format!(
            "CREATE TRIGGER IF NOT EXISTS fact_tags_item_tags_ad AFTER DELETE ON item_tags \
             BEGIN {} END",
            recompute("OLD.item_id")
        ),
    ]
    .into_iter()
    .collect()
}

/// #107: `sort:source` stopped ordering by site slug and started ordering by the item's first
/// non-empty source URL. The definition lives in one place (`crate::query::source_key`), but two
/// things in the vault were built from the old words and only a step can change them:
///
/// | what | why a migration has to touch it |
/// | --- | --- |
/// | `items.fact_source` | every row holds a slug. A grid ordered by the new key would put a stale slug next to a fresh URL — one order, two kinds of value |
/// | the six `fact_keys_*` triggers | each body *is* the definition text, so `CREATE OR REPLACE` does not exist and the bodies are dropped and rebuilt from `fact_key_trigger_ddls` |
///
/// The two `fact_source` indexes (#97) are built on the **column**, not on the old expression, so
/// their DDL does not change and the new values ride them. The card asked for them to be rebuilt,
/// and `REINDEX` is what a rebuild of an unchanged index means: it rebuilds the B-tree over the
/// re-derived keys, which also reclaims the pages the short slugs packed tighter. It is not needed
/// for correctness — an `UPDATE` maintains the index as it goes — and `a_migrated_vault_still_walks_the_source_index`
/// measures that the rebuilt index is the one the plan names, rather than trusting that.
///
/// The recompute runs before the triggers are rebuilt, so the pass is one statement rather than a
/// trigger firing per row. Idempotent: the recompute is a full re-derive, the drops are
/// `IF EXISTS`, and `REINDEX` on a fresh index costs a pass and changes nothing.
fn migrate_v15(conn: &Connection) -> rusqlite::Result<()> {
    recompute_fact_keys(conn)?;
    conn.execute_batch(
        "BEGIN;
        DROP TRIGGER IF EXISTS fact_keys_media_ai;
        DROP TRIGGER IF EXISTS fact_keys_media_au;
        DROP TRIGGER IF EXISTS fact_keys_media_ad;
        DROP TRIGGER IF EXISTS fact_keys_sources_ai;
        DROP TRIGGER IF EXISTS fact_keys_sources_au;
        DROP TRIGGER IF EXISTS fact_keys_sources_ad;
        COMMIT;",
    )?;
    for ddl in fact_key_trigger_ddls() {
        conn.execute(&ddl, [])?;
    }
    for (name, _) in fact_index_ddls() {
        if name.contains("fact_source") {
            conn.execute(&format!("REINDEX {name}"), [])?;
        }
    }
    conn.execute_batch(
        "BEGIN;
        UPDATE meta SET value = '15' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// #109: `sort:tags` — how many tags an item carries — kept as a column, so the order reads
/// a column instead of counting the links of every row it walks (#97's rule, applied to a
/// fact nobody had kept before). Three steps, in the order that makes them cheap:
///
/// | step | why in this order |
/// | --- | --- |
/// | `items.fact_tags INTEGER NOT NULL DEFAULT 0` | `NOT NULL` is the card's rule in one word: `COUNT` answers `0` for an item carrying nothing, and `0` is a measurement, so a thin item sorts to the top of `sort:tags:asc` rather than hiding in the group nobody measured. The `DEFAULT` is what gives an item that exists before its first tag an answer |
/// | one recompute pass, **before** the triggers exist | every row in one statement instead of a trigger firing per link — the ordering [`recompute_fact_keys`] uses |
/// | the three `fact_tags_item_tags_*` triggers, then the two indexes | the triggers keep the column from here on; the indexes go up over values that are already right, so they are built once |
///
/// The count has **one** definition ([`crate::query::tag_count_key`]) and a trigger body *is*
/// that text, so the number an order reads and the number `has:tags` and the tag rail count
/// cannot come apart — the same construction #97 and #107 used for the fact keys, and pinned
/// the same way (`the_tag_count_triggers_hold_the_one_definition`).
///
/// What it costs is measured, not assumed: one indexed count of one item's own links per link
/// written, so a 10-tag item costs 10 counts (1 + 2 + … + 10 index steps, not 10 table scans —
/// `item_tags`' own `PRIMARY KEY (item_id, tag_id)` is what the count walks). The numbers at
/// 100 k items are in `docs/TESTING.md` and come from `filter_scale_probe`'s
/// `GOON_SCALE_TAG_SORT_ONLY` section.
///
/// Idempotent, like every other step: the `ALTER` is guarded on `pragma_table_info`, the
/// recompute is a full re-derive, and the triggers and indexes are `IF NOT EXISTS`.
fn migrate_v16(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "items", "fact_tags") {
        conn.execute_batch(
            "BEGIN;
            ALTER TABLE items ADD COLUMN fact_tags INTEGER NOT NULL DEFAULT 0;
            COMMIT;",
        )?;
    }
    recompute_tag_counts(conn)?;
    for ddl in tag_count_trigger_ddls() {
        conn.execute(&ddl, [])?;
    }
    // One transaction, like v13: the DDL and the version stamp are all-or-nothing work, and
    // three write-lock round-trips on a vault being opened right now is the same mistake twice.
    let body = fact_index_ddls_for(&[SortField::Tags])
        .iter()
        .map(|(_, ddl)| format!("{ddl};"))
        .collect::<Vec<String>>()
        .join("\n");
    conn.execute_batch(&format!(
        "BEGIN;\n{body}\nUPDATE meta SET value = '16' WHERE key = 'schema_version';\nCOMMIT;"
    ))?;
    Ok(())
}

/// #125: `items.last_launched` — the whole second this app last spawned this game, NULL
/// until it does. The shape is #4's (`launch_path`), the earlier column added to `items`:
/// the column is **kept out of the base `CREATE`** so the `ALTER` runs exactly once on a
/// fresh vault and on an existing one, and it is guarded on `pragma_table_info` so a run
/// that reached this step before the version was written comes back through it as a no-op.
///
/// Two of the ruling's answers are visible as schema choices, which is where they belong:
///
/// | choice | why |
/// | --- | --- |
/// | `INTEGER` of whole seconds, not TEXT | the two stamps are TEXT because the grid's order has always read them as text, and `docs/DEVELOPMENT.md` keeps them one width for exactly that reason. A launch stamp is a count of seconds, so it orders numerically: no width rule, no padding pass, and nothing that can drift out of the identity #106 had to prove |
/// | no `DEFAULT` | every row in a vault that predates this step is **never launched** — the ruling, and `ALTER TABLE` without a default is what leaves it that way. A `DEFAULT 0` would answer 1 January 1970 for a game nobody ever opened, and that is a statement about the world the vault cannot make (invariant 27) |
/// | no index | the order ships without one, and invariant 46 in `docs/DEVELOPMENT.md` holds the reason: #97 measured that a nullable order needs one index **per direction**, and the 100 k-item scale measurement that would settle whether the games grid wants one was not run, so the choice is written down rather than guessed |
fn migrate_v17(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "items", "last_launched") {
        conn.execute_batch(
            "BEGIN;
            ALTER TABLE items ADD COLUMN last_launched INTEGER;
            COMMIT;",
        )?;
    }
    conn.execute_batch(
        "BEGIN;
        UPDATE meta SET value = '17' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// #75 (the operator's ruling of 2026-12-31: bytes go in the vault, **and on disk** for
/// games and animated content over a size the user sets, in a folder the user picks): one
/// nullable column, `media.path`, and it is the whole of the schema half of the ruling.
///
/// A row answers its own storage class out of that column:
///
/// | `path` | the row is | `data` holds | its size fact comes from |
/// | --- | --- | --- | --- |
/// | NULL | a vault row — everything the app stored before this step, and everything that stays in the vault after it | the bytes | `length(data)`, as it always has |
/// | `goon-media/<hash>.<ext>` | a file row | **nothing** — an empty BLOB | the `bytes` fact the store wrote at the same moment |
///
/// Why that shape and not another:
///
/// * **NULL means vault, not a sentinel string.** Every row in every vault that exists is
///   already a vault row, so the new class is the one that needs a value; a vault row needs
///   nothing, and an `ALTER TABLE ADD COLUMN` without a default gives exactly that. It is
///   also the same trick #17 used for `launch_path` and #125 for `last_launched`: the
///   absence of a value is the honest answer for a thing that never happened.
/// * **A name, not a path.** The column holds a name inside this app's own subfolder of
///   the folder the user picked, so the database still carries no location: moving the
///   folder does not invalidate a vault, and a stolen database cannot name a drive or a
///   user's name. It is also why [`crate::media::DiskStore::path_of`] refuses anything it
///   did not write — text in a column is not a trustworthy description of a file.
/// * **`data` stays `NOT NULL` and holds an empty BLOB.** SQLite cannot drop a `NOT NULL`
///   with `ALTER TABLE`, and rebuilding `media` to change it would rewrite every byte in
///   the vault during unlock — the opposite of what a size rule is for. An empty BLOB is
///   four bytes of header and no content, which is exactly the claim being made: *the
///   database holds no copy of these bytes*. `docs/TESTING.md` and the leak test read that
///   as the rule it is: a file-class row, plus the whole database file, leaks nothing
///   viewable.
/// * **`bytes` becomes the size fact for a file row.** Every size read in this crate was
///   `length(data)`; for an empty BLOB that would answer 0, which is a fact stated wrongly
///   rather than a fact left unknown (invariant 27). The store writes `bytes` in the same
///   statement that writes the row, and every read now goes through
///   `IFNULL(bytes, length(data))`.
/// * **No index on `path`.** It is read on the delete path only, and the 100 k-item
///   measurement that would settle whether it wants one has not been run — invariant 46 in
///   `docs/DEVELOPMENT.md` again, written down rather than guessed.
///
/// Idempotent the same way as every step above: the ALTER is guarded on
/// [`has_column`], so a vault that half-applied this upgrade, or one that reached it from a
/// fresh database where the column already exists, runs no DDL at all.
fn migrate_v18(conn: &Connection) -> rusqlite::Result<()> {
    if !has_column(conn, "media", "path") {
        conn.execute_batch(
            "BEGIN;
            ALTER TABLE media ADD COLUMN path TEXT;
            COMMIT;",
        )?;
    }
    conn.execute_batch(
        "BEGIN;
        UPDATE meta SET value = '18' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// #112 (the card's named default of 2026-12-31: group the clipped pages of one gallery,
/// keyed on the gallery id the clip already parses): two nullable columns, `items.group_key`
/// and `items.group_page`, and they are the whole of the schema half of the card.
///
/// | column | what it answers | when it is NULL |
/// | --- | --- | --- |
/// | `group_key` | which gallery this row is one page of, spelled `<site>:<gallery id>` | a direct media URL, a game page, a local import — there is nothing to group it with |
/// | `group_page` | which page of that gallery the link the clip was given names | the gallery page itself (`/g/<gid>/<token>/`) names no page |
///
/// Why that shape and not another:
///
/// * **NULL means "not grouped".** Every row in every vault that exists is already
///   correct under this step, because the new class is the one that needs a value; an
///   `ALTER TABLE` without a default is what leaves it that way. A `DEFAULT ''` would put
///   every ungrouped row in one gallery named nothing, which is a fact stated wrongly
///   rather than a fact left unknown (invariant 27). It is the same shape #17 used for
///   `launch_path`, #125 for `last_launched` and #75 for `media.path`.
/// * **The page number rides beside the key, not inside it.** The card's words are "the
///   gallery id the clip already parses, plus the page index from the URL", and a key
///   that carried the page would make every row its own group — the opposite of one entry
///   per gallery. The number is what says which page of the gallery this row is, which is
///   how the grouped grid picks a cover ([`GROUP_PAGE_ORDER`]); the key is what says which
///   gallery it belongs to.
/// * **The site is in the key.** Nothing measured here says a number clipped from
///   e-hentai and the same number clipped from exhentai are one gallery this app should
///   merge, so the key does not assume they are.
/// * **No index.** The grouped read is one pass over the match set with one window per
///   group ([`grouped_page_statement`]), not a seek per row, so there is no per-row cost
///   for an index to take away; and invariant 46 in `docs/DEVELOPMENT.md` keeps the
///   100 k-item measurement as the thing that would settle it, which has not been run.
///   Written down rather than guessed.
/// * **No backfill.** Working out which gallery each existing source row named means
///   reading every source row at unlock, which is the minutes-of-blocking D15 refuses.
///   A vault that predates this step groups what is clipped from now on; a backfill is a
///   separate card, not a hidden pass in a migration.
///
/// Idempotent like every step above: each `ALTER` is guarded on [`has_column`], so a run
/// that died between a column and the version row comes back through here and costs
/// nothing — SQLite refuses a repeated `ADD COLUMN`, so the guard is what makes a
/// half-finished upgrade recoverable.
fn migrate_v19(conn: &Connection) -> rusqlite::Result<()> {
    let mut adds: Vec<String> = Vec::new();
    for (col, decl) in [("group_key", "TEXT"), ("group_page", "INTEGER")] {
        if !has_column(conn, "items", col) {
            adds.push(format!("ALTER TABLE items ADD COLUMN {col} {decl};"));
        }
    }
    if !adds.is_empty() {
        conn.execute_batch(&format!("BEGIN;\n{}\nCOMMIT;", adds.join("\n")))?;
    }
    conn.execute_batch(
        "BEGIN;
        UPDATE meta SET value = '19' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// #112: the row is one page of this gallery. Spelled `<site>:<gallery id>` — the site
/// because two hosts are two sources this app treats separately, and the number because
/// that is what the clip parsed out of the link (`eh_gid` in the ingest layer).
///
/// Written once, at clip time, from the URL the clip was given. It is **not** a derived
/// fact kept by a trigger (invariant 47 is about a fact the grid sorts or filters by, and
/// a group key is neither): re-deriving it would mean re-parsing every source URL, and the
/// site's own URL shape is not this crate's knowledge. A row that never gets stamped is a
/// row that is never grouped, which is the card's rule for a direct media URL, a game and
/// a local import.
pub fn set_item_group(
    conn: &Connection,
    item_id: &str,
    key: Option<&str>,
    page: Option<i64>,
) -> rusqlite::Result<bool> {
    conn.execute(
        "UPDATE items SET group_key = ?2, group_page = ?3 WHERE id = ?1",
        params![item_id, key, page],
    )
    .map(|n| n > 0)
}

/// #97, second half (the operator's ruling of 2026-12-23: **the indexes get built**): an
/// index for every typed order over a stored fact key, so a fact order is an index scan
/// that stops at the page size instead of a `USE TEMP B-TREE FOR ORDER BY` over the whole
/// match set.
///
/// Three things here were measured at 100 k items (`filter_scale_probe`,
/// `GOON_SCALE_FACT_INDEXES_ONLY`) and each one is a choice that could have gone the other
/// way:
///
/// * **both directions of every key, not just the one `sort:size` means.** An index answers
///   one direction only (the unmeasured-last term `expr IS NULL` reverses with the rest of
///   the index under a backwards scan), and the wrong-direction index is worse than no
///   index at all: with only `fact_bytes DESC` present, `sort:size:asc` planned as
///   `SCAN items USING INDEX items_fact_bytes_desc_idx` plus
///   `USE TEMP B-TREE FOR LAST 2 TERMS OF ORDER BY` and paid **186 ms against 37 ms with no
///   index**, and `sort:source:desc` 152 ms against 38 ms. Shipping four indexes would have
///   been a regression for the four orders nobody indexed;
/// * **the whole-table shape, not a partial index on the grid's own view.** The partial
///   shape was faster while its statistics were absent (2-4 ms: it doubles as a covering
///   index for the paired total), went back to 15 ms once `ANALYZE` ran, and cost *more* to
///   keep current (+35 ms a 200-row facts batch against +20 ms for the whole-table set);
/// * **no `ANALYZE` in this step.** The planner uses these indexes with no `sqlite_stat1`
///   row at all, so the migration does not pay the 494-506 ms one costs at this size, and a
///   vault that already has statistics for its older indexes — which is every vault that
///   has been opened — still gets the index.
///
/// What it does not fix, measured rather than assumed: a fact order **under a tag** is
/// unchanged (209 → 213 ms), because the planner drives from the tag postings and sorts
/// what it finds; that half of "search should be faster" is not an index on the sort key.
///
/// The four keys this step indexes are frozen in [`FACT_SORT_KEYS_V13`] instead of read from
/// [`FACT_SORT_KEYS`]: #109 added a fifth (`fact_tags`), and that column does not exist until
/// v16, so a vault coming up through this step cannot be asked to index it.
///
/// The indexes are derived state like the columns they cover (invariant 47): nothing here
/// changes which rows an order answers, and a test asserts the same rows in the same order
/// with them dropped.
fn migrate_v13(conn: &Connection) -> rusqlite::Result<()> {
    // One transaction: eight separate autocommit statements mean eight write-lock
    // round-trips on a vault that is being opened right now, and the DDL is all-or-nothing
    // work anyway. `IF NOT EXISTS` is in the DDL, so a half-finished run that reached this
    // step before the version was written comes back through it and costs nothing.
    let ddls = fact_index_ddls_for(&FACT_SORT_KEYS_V13);
    let body = ddls
        .iter()
        .map(|(_, ddl)| format!("{ddl};"))
        .collect::<Vec<String>>()
        .join("\n");
    conn.execute_batch(&format!(
        "BEGIN;\n{body}\nUPDATE meta SET value = '13' WHERE key = 'schema_version';\nCOMMIT;"
    ))?;
    Ok(())
}

/// #106: every stamp becomes `seconds.microseconds`, and the stamps a vault already holds are
/// padded into the same shape rather than left as they are.
///
/// The padding is what keeps the stamp **one width**, which is the rule the grid's order leans on:
/// `sort:added` and the grid read `created_at` / `updated_at` **as text**, and a uniform width is
/// what makes text order and time order the same thing — that is what keeps the order on an index
/// instead of a sort of the whole table (`filter_scale_probe` prints what a `CAST` costs).
///
/// Mixed widths, measured rather than assumed (`%TEMP%\goon-dev\mixed-width3.log`, SQLite's own
/// order against the numeric order of the same seven stamps): a padded row and an unpadded row of
/// the same ten-digit seconds **do** come out in time order, because `.` sorts before every digit.
/// What breaks the identity is a stamp with a different number of *seconds* digits — a nine-digit
/// legacy stamp lands out of order, and did before this step existed. That is pinned by
/// `the_stamp_is_one_width_so_the_text_order_and_the_numeric_order_agree`. Padding happens anyway:
/// one shape in the vault means the width rule is one test instead of a range of them, and a padded
/// row is `x.000000` — the honest way to say a whole second.
///
/// Idempotent: `NOT LIKE '%.%'` matches only the old shape, so a vault that came through once
/// changes nothing the second time. It also means only that shape is rewritten — no other fraction
/// is touched. That is read out of the source, not measured against somebody's vault: every build
/// of this app has written whole seconds (`as_secs`) or this shape, and nothing in `apps/desktop`
/// or `crates/goon-core` writes a stamp by another route.
fn migrate_v14(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "BEGIN;
        UPDATE items SET created_at = printf('%s.000000', created_at) WHERE created_at NOT LIKE '%.%';
        UPDATE items SET updated_at = printf('%s.000000', updated_at) WHERE updated_at NOT LIKE '%.%';
        UPDATE meta SET value = '14' WHERE key = 'schema_version';
        COMMIT;",
    )?;
    Ok(())
}

/// Wall-clock microseconds since the epoch (#106).
fn clock_us() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_micros() as u64)
        .unwrap_or_default()
}

/// Every stamp this process writes is at least one microsecond after the last one. Without the
/// floor, a bulk action that writes faster than the clock ticks stamps a hundred items with the
/// same time and `sort:added` has nothing left to order them by — it falls back to the item id,
/// which is a hash and holds no time at all (#106).
///
/// The cost is a stamp ahead of the wall clock, and it is measured, not assumed: one unit of the
/// stamp per write. At **millisecond** width that cost was measured at 100 000 writes — 99 965 ms,
/// almost 100 seconds ahead — which is why the unit is the microsecond: the same 100 000-write run
/// ends at most 100 ms ahead (`stamp_drift_at_import_scale` prints it, and
/// `a_stamp_run_drifts_by_at_most_one_unit_a_write` holds the rate). A stamp ahead of the clock is a
/// stamp that can name the wrong day under `added:` near midnight, so the width of the unit is not
/// cosmetic. The alternative — letting two writes share a stamp — is a batch whose order cannot be
/// recovered at all.
fn stamp_us() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    use std::sync::atomic::Ordering;
    let clock = clock_us();
    let mut last = LAST.load(Ordering::Relaxed);
    loop {
        let take = clock.max(last + 1);
        match LAST.compare_exchange_weak(last, take, Ordering::Relaxed, Ordering::Relaxed) {
            Ok(_) => return take,
            Err(seen) => last = seen,
        }
    }
}

/// Timestamps in this schema are epoch **seconds with six decimal places of microseconds, as
/// text** — `1766700000.250123`. The seconds part is still what `added:` / `updated:` compare
/// against (`CAST(... AS INTEGER)` answers the whole second, pinned by
/// `a_microsecond_stamp_keeps_its_day`), and the whole string stays one fixed width, which is what
/// lets the grid order the TEXT column directly without a `CAST` and without losing its index
/// (`a_millisecond_stamp_still_walks_the_updated_index` reads the plan back).
///
/// The fraction exists for one reason (#106): a bulk action writes faster than the clock ticks, so
/// whole-second stamps gave a 102-bookmark import one shared time and left `sort:added` breaking
/// ties on the item id — a hash, with no time in it. The operator asked for a millisecond; the
/// microsecond is that, plus the room for the floor to cost microseconds instead of nearly two
/// minutes (see [`stamp_us`]).
pub fn now_epoch_text() -> String {
    format_epoch_us(stamp_us())
}

fn format_epoch_us(us: u64) -> String {
    format!("{}.{:06}", us / 1_000_000, us % 1_000_000)
}

/// The stamps for one bulk action: strictly increasing, whatever the clock does.
///
/// [`now_epoch_text`] already keeps a process-wide floor, so this is not the only thing standing
/// between a batch and a tie — the batch's own guard is what survives a **clock adjustment**
/// (sleep/wake, a sync moving the time backwards) in the middle of an import, when the floor's
/// `max(clock, last+1)` would otherwise hand two items the same stamp again.
pub struct StampBatch {
    last_us: u64,
}

impl Default for StampBatch {
    fn default() -> Self {
        Self::new()
    }
}

impl StampBatch {
    pub fn new() -> Self {
        StampBatch { last_us: 0 }
    }

    /// The next stamp in the batch: the process's next microsecond, or one after this batch's
    /// previous item — whichever is later.
    pub fn next_stamp(&mut self) -> String {
        let us = stamp_us().max(self.last_us + 1);
        self.last_us = us;
        format_epoch_us(us)
    }
}

/// #76 (stages S1 and S7) / #78: measure the facts that can only come from the
/// bytes themselves — a picture's own pixel size (header read, no decode), whether
/// its container says it moves (gif frame count, PNG `acTL`, WebP `ANIM`/`ANMF`),
/// and for a vaulted video its duration and original pixel size (`mvhd`/`tkhd`, the
/// EBML `Duration`, or AVI's `avih` — see [`crate::facts`]).
///
/// Not part of `migrate_v10`/`migrate_v11`: this reads the stored originals, so it
/// runs as the facts job rather than inside unlock (D15: jobs, not modal blocking).
/// It is **bounded and resumable**: `limit` rows per call, a row already looked at
/// is marked in `media.probed_at` and never re-read, and an existing measurement is
/// never replaced — `IFNULL` keeps it — so the job can be cancelled and resumed
/// without un-probing anything (invariant 27).
///
/// Two kinds of row, because the vault holds two, and they are read differently on
/// purpose. A `full` image is read whole: its animation answer is not in the header
/// (a cut-off read of a big gif can show one frame and report "still", which is
/// inventing a fact), and stored originals are bounded by `media::MAX_MEDIA_BYTES`.
/// A `video` row is read in **two slices at most** — a head slice and, when
/// [`crate::facts::plan_second`] says the index atom is elsewhere, one more slice.
/// A stored video can be 900 MB, and `substr` runs inside the encrypted engine, so
/// reading its atoms never writes a plaintext copy anywhere. `bytes` is already
/// known for a stored row, so no `Content-Length` dance is needed here.
///
/// Thumb rows stay out: a re-encoded 360 px tile says nothing about the original's
/// size or motion, so `animated` stays NULL on them.
pub fn refine_stored_facts(conn: &Connection, limit: usize) -> rusqlite::Result<FactScan> {
    let mut out = FactScan::default();
    let mut rows: Vec<(i64, String, i64)> = Vec::new();
    {
        // probed_at is the progress marker: a row whose container would not answer
        // is still a row that was read, and must not be read again.
        //
        // `path IS NULL` keeps the other storage class out of this job (#75): a file
        // row's `data` is an empty BLOB on purpose, so reading its atoms "out of the
        // encrypted engine" here would read nothing, answer nothing, and **stamp the
        // row as read** — leaving `length>` answering at neither polarity for a video
        // whose duration is perfectly knowable (invariant 27). A file row is measured
        // by [`crate::media::video_facts_in_hand`] at the moment it is written, from
        // bytes already in hand, and stamped then, so it never reaches this query.
        let mut stmt = conn.prepare(
            "SELECT id, kind, bytes FROM media
             WHERE kind IN ('full','video') AND probed_at IS NULL AND path IS NULL
             ORDER BY id LIMIT ?1",
        )?;
        let mapped = stmt.query_map(params![limit as i64], |r| {
            // bytes is a v10 column and a half-finished upgrade can leave it NULL;
            // 0 then means "the row's own length is unknown", which keeps
            // plan_second from asking for a slice past the end.
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?.unwrap_or(0),
            ))
        })?;
        for row in mapped {
            rows.push(row?);
        }
    }
    // Second slice: an absolute offset (`substr` is 1-based) or the last N bytes.
    // Both shapes take the same three parameters, so the call site stays one line;
    // for the tail shape `?2` and `?3` are the same length, which is what "the last
    // N bytes" means.
    let head_sql = "SELECT CAST(substr(data, 1, ?2) AS BLOB) FROM media WHERE id = ?1";
    let at_sql = "SELECT CAST(substr(data, ?2 + 1, ?3) AS BLOB) FROM media WHERE id = ?1";
    let tail_sql = "SELECT CAST(substr(data, (0 - ?2), ?3) AS BLOB) FROM media WHERE id = ?1";
    let whole_sql = "SELECT data FROM media WHERE id = ?1";
    // IFNULL on the measurements: a container that will not answer here must not
    // erase a size some earlier path did record (invariant 27 only lets a fact be
    // unknown, never unknown again).
    let mut upd = conn.prepare(
        "UPDATE media
         SET width = IFNULL(?2, width),
             height = IFNULL(?3, height),
             animated = IFNULL(?4, animated),
             duration_ms = IFNULL(?5, duration_ms),
             probed_at = ?6,
             probe_note = ?7
         WHERE id = ?1",
    )?;
    for (id, kind, bytes) in rows {
        out.scanned += 1;
        if kind == "video" {
            out.video += 1;
            // A stored original can be 900 MB, and reading all of it to learn one
            // number is the thing this stage exists to avoid: the atoms live in two
            // slices at most, and `substr` runs inside the encrypted engine, so no
            // plaintext copy of a vaulted file is ever written anywhere.
            let cap = crate::facts::HEAD_CAP as i64;
            let head: Vec<u8> = conn.query_row(head_sql, params![id, cap], |r| r.get(0))?;
            let total = if bytes > 0 { Some(bytes as u64) } else { None };
            // Assigned inside the `if let` below and borrowed by `second`, so it is
            // declared first: the borrow must outlive the match arm.
            let slice: Vec<u8>;
            let mut second: Option<(u64, &[u8])> = None;
            if let Some(what) = crate::facts::plan_second(&head, total) {
                let (offset, sql, a, b) = match what {
                    crate::facts::Second::At { offset, len } => {
                        (offset, at_sql, offset as i64, len as i64)
                    }
                    crate::facts::Second::Tail { len } => {
                        (crate::facts::END_OF_FILE, tail_sql, len as i64, len as i64)
                    }
                };
                slice = conn.query_row(sql, params![id, a, b], |r| r.get(0))?;
                second = Some((offset, slice.as_slice()));
            }
            let f = crate::facts::video_facts(&head, second);
            if f.duration_ms.is_some() {
                out.durations += 1;
            } else {
                out.unknown_duration += 1;
            }
            upd.execute(params![
                id,
                f.width.map(|w| w as i64),
                f.height.map(|h| h as i64),
                Option::<i64>::None,
                f.duration_ms,
                now_epoch_text(),
                probe_note("stored video bytes", &f)
            ])?;
            continue;
        }
        // An image is read whole, because its **animation** answer is not in the
        // header: a 400 KB gif cut at 256 KB can show one frame and be reported
        // "still", which is inventing a fact (invariant 27). Pixel size comes from
        // the front, but the chunk table that says `acTL`/`ANMF`/frame-count runs
        // through the file, and the stored originals are bounded by
        // `media::MAX_MEDIA_BYTES` anyway.
        let data: Vec<u8> = conn.query_row(whole_sql, params![id], |r| r.get(0))?;
        let dims = crate::media::image_dimensions(&data);
        if dims.is_some() {
            out.dims += 1;
        }
        let animated = crate::media::is_animated(&data).map(|a| a as i64);
        match animated {
            Some(1) => out.animated += 1,
            Some(_) => out.still += 1,
            None => out.unknown_animation += 1,
        }
        let (w, h) = match dims {
            Some((w, h)) if w > 0 && h > 0 => (Some(w as i64), Some(h as i64)),
            _ => (None, None),
        };
        let note = if w.is_none() && animated.is_none() {
            Some("read the stored bytes; the container answered nothing".to_string())
        } else {
            None
        };
        upd.execute(params![
            id,
            w,
            h,
            animated,
            Option::<i64>::None,
            now_epoch_text(),
            note
        ])?;
    }
    Ok(out)
}

/// The one-sentence reason a probe left a fact NULL, stored in the row's own
/// `probe_note`. Stored and not only printed: the job strip's note is gone the
/// moment the job ends, and three different refusals all leave the same NULL.
fn probe_note(what: &str, f: &crate::facts::VideoFacts) -> Option<String> {
    if f.answered_any() {
        return None;
    }
    // One vocabulary for all three probes: the stored, disk and link paths all
    // quote [`crate::facts::NOTES_NO_ATOMS`], so a row that refused says the same
    // sentence whichever way its bytes were reached.
    Some(format!("{what}: {}", crate::facts::NOTES_NO_ATOMS))
}

/// What one fact-scan pass looked at and what it learned. Returned rather than
/// logged so the job can report progress and a test can assert the numbers.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct FactScan {
    pub scanned: usize,
    pub dims: usize,
    pub animated: usize,
    pub still: usize,
    pub unknown_animation: usize,
    /// stored `video` rows this pass read
    pub video: usize,
    /// of those, how many had a duration inside their own atoms
    pub durations: usize,
    /// and how many containers could not say — still stamped `probed_at`
    pub unknown_duration: usize,
}

/// A source row the facts job has not answered, in resume order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingSource {
    pub id: i64,
    pub item_id: String,
    pub site: String,
    pub url: String,
    /// the byte size the vault already had for this row (`sources.bytes`)
    pub known_bytes: Option<i64>,
}

const PENDING_SOURCE_COLS: &str = "SELECT id, item_id, site, url, bytes FROM sources";

/// The next `limit` sources that have never been measured, after source id
/// `after_id`. `probed_at` is the marker, so a cancelled job resumes at the first
/// unanswered row and never measures one row twice.
pub fn pending_sources(
    conn: &Connection,
    limit: usize,
    after_id: i64,
) -> rusqlite::Result<Vec<PendingSource>> {
    let mut stmt = conn.prepare(&format!(
        "{PENDING_SOURCE_COLS} WHERE probed_at IS NULL AND id > ?1 ORDER BY id LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![after_id, limit as i64], map_pending_source)?;
    rows.collect()
}

/// The `file:///` sources, in id order, for the **re-stat** pass. Unlike
/// [`pending_sources`] this walks rows that were measured before: a file that moved
/// or was replaced on disk has to update its fact rather than keep a stale number,
/// and the only way to notice is to look again.
pub fn disk_sources(
    conn: &Connection,
    limit: usize,
    after_id: i64,
) -> rusqlite::Result<Vec<PendingSource>> {
    let mut stmt = conn.prepare(&format!(
        "{PENDING_SOURCE_COLS} WHERE site = 'local' AND id > ?1 ORDER BY id LIMIT ?2"
    ))?;
    let rows = stmt.query_map(params![after_id, limit as i64], map_pending_source)?;
    rows.collect()
}

fn map_pending_source(r: &rusqlite::Row<'_>) -> rusqlite::Result<PendingSource> {
    Ok(PendingSource {
        id: r.get(0)?,
        item_id: r.get(1)?,
        site: r.get(2)?,
        url: r.get(3)?,
        known_bytes: r.get(4)?,
    })
}

/// What a probe learned about one source. `None` means *this probe did not measure
/// it*, which is not the same as measuring it as zero: [`record_source_facts`] keeps
/// the old value in that case, and writes the new one when there is one — including
/// a smaller one, because a file replaced on disk is a new fact.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SourceFacts {
    pub bytes: Option<i64>,
    pub duration_ms: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

impl SourceFacts {
    pub fn answered_any(&self) -> bool {
        self.bytes.is_some()
            || self.duration_ms.is_some()
            || self.width.is_some()
            || self.height.is_some()
    }
}

/// Records a source probe. `probed_at` is written **even when nothing was
/// answered**, with the refusal in `probe_note` — that is what keeps the job from
/// re-asking a host that ignores `Range` on every run, and it is what the report
/// counts as "refused" rather than as "answered".
pub fn record_source_facts(
    conn: &Connection,
    source_id: i64,
    facts: &SourceFacts,
    note: Option<&str>,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE sources
         SET bytes = IFNULL(?2, bytes),
             duration_ms = IFNULL(?3, duration_ms),
             width = IFNULL(?4, width),
             height = IFNULL(?5, height),
             probed_at = ?6,
             probe_note = ?7
         WHERE id = ?1",
        params![
            source_id,
            facts.bytes,
            facts.duration_ms,
            facts.width,
            facts.height,
            now_epoch_text(),
            note
        ],
    )?;
    Ok(())
}

/// What the extension backfill did in one bounded pass.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ExtBackfill {
    /// items this pass looked at (never more than `limit`)
    pub scanned: usize,
    /// extension taken from a `sources.url` — the file's own name
    pub from_url: usize,
    /// extension taken from the mime of bytes the vault holds, for items whose
    /// sources name no file (that mime came from the bytes, never from what a page
    /// url looks like)
    pub from_mime: usize,
    /// items with no name and no stored bytes to ask: they stay extension-less, and
    /// this is the count `query::EXTENSION_TAGS_SEEN_SQL` exists to make visible
    pub ignorant: usize,
    /// true when the pass reached the end of the library and reset its cursor
    pub finished: bool,
}

/// #76 stage S7: the `extension` tag for vaults written before the writers recorded
/// it — every pre-v10 vault, and anything imported by a build that never called
/// [`set_item_extension_tag`] (it had no callers until this stage). Bounded and
/// resumable like the rest of the facts job: `limit` items per call, and the cursor
/// lives in `meta` under `ext_backfill_cursor`.
///
/// It deliberately does **not** run inside `migrate_v11`: deriving extensions means
/// reading rows per item, and a migration step that blocks opening the vault is what
/// D15 forbids. The order of answers is the honest one — the file's own name first
/// ([`extension_of`]), then the mime of bytes we hold — and if neither answers the
/// item keeps no extension tag, so `ext:…` will not match it and `-ext:…` will not
/// either.
pub fn backfill_extension_tags(conn: &Connection, limit: usize) -> rusqlite::Result<ExtBackfill> {
    let mut out = ExtBackfill::default();
    let cursor: String = conn
        .query_row(
            "SELECT value FROM meta WHERE key = 'ext_backfill_cursor'",
            [],
            |r| r.get(0),
        )
        .unwrap_or_default();
    // The items that carry no extension tag at all, after the cursor. `NOT EXISTS`
    // over the three joins is the honest form of "this item has no `ext:` value",
    // and it is what makes resume cheap: items that now have the tag drop out of the
    // candidate set instead of being skipped one by one.
    let mut ids: Vec<String> = Vec::new();
    {
        let mut stmt = conn.prepare(
            "SELECT i.id FROM items AS i
             WHERE i.id > ?1 AND NOT EXISTS (
                 SELECT 1 FROM item_tags AS it
                 JOIN tags AS t ON t.id = it.tag_id
                 JOIN tag_types AS tt ON tt.id = t.type_id
                 WHERE it.item_id = i.id AND tt.key = 'extension')
             ORDER BY i.id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![cursor, limit as i64], |r| r.get::<_, String>(0))?;
        for r in rows {
            ids.push(r?);
        }
    }
    // The cursor is the highest item id this pass saw. When the candidate set runs
    // out the sweep is over and the cursor resets, so an item a later import left
    // extension-less is picked up by the next full sweep.
    if let Some(last) = ids.last() {
        set_meta(conn, "ext_backfill_cursor", Some(last.as_str()))?;
    } else {
        set_meta(conn, "ext_backfill_cursor", None)?;
        out.finished = true;
    }
    for id in ids {
        out.scanned += 1;
        // A remote source url names the file the vault pulled. A `local` one is a
        // *path*, and a path may be a folder: `Games\Doctor.Who` would turn into
        // `ext:who`, a fact nobody measured, so the disk probe (which stats the path
        // and knows the difference) is what tags a local item. Non-local first.
        let url: Option<String> = conn
            .query_row(
                "SELECT url, site FROM sources WHERE item_id = ?1 \
                 ORDER BY (site = 'local'), id LIMIT 1",
                params![id],
                |r| {
                    let site: String = r.get(1)?;
                    if site == "local" {
                        Ok(None)
                    } else {
                        r.get::<_, String>(0).map(Some)
                    }
                },
            )
            .ok()
            .flatten();
        if let Some(ext) = url.as_deref().and_then(extension_of) {
            let tag = tag_get_or_create_site(conn, "", &ext, TYPE_EXTENSION)?;
            link_item_tag(conn, &id, tag)?;
            out.from_url += 1;
            continue;
        }
        let mime: Option<String> = conn
            .query_row(
                "SELECT mime FROM media WHERE item_id = ?1 AND kind IN ('full','video') LIMIT 1",
                params![id],
                |r| r.get::<_, String>(0),
            )
            .ok();
        if let Some(ext) = mime.as_deref().and_then(crate::media::mime_extension) {
            let tag = tag_get_or_create_site(conn, "", ext, TYPE_EXTENSION)?;
            link_item_tag(conn, &id, tag)?;
            out.from_mime += 1;
            continue;
        }
        out.ignorant += 1;
    }
    Ok(out)
}

/// The `meta` row that holds the motion re-derive sweep's state (#76 S7 should-fix, the
/// rows half).
/// Shaped exactly like `ext_backfill_cursor` — one row, one value, written last — with
/// one difference that is the whole design: when the sweep finishes it does **not**
/// clear the row, it remembers finishing. The extension sweep has to run again forever,
/// because an item can gain a tag later; a motion sweep must not, because every writer
/// that exists after this fix answers motion when it writes the row, so a repeating
/// sweep would be permanent rent paid to a class of row that no longer exists.
pub const MOTION_CURSOR_KEY: &str = "motion_backfill_cursor";

/// The reader's own version, written into the marker when the sweep finishes
/// (`done:<version>`). One-time means *once per thing the reader can answer*: when
/// [`crate::media::is_animated`] gains a format — animated AVIF, say — bump this and the
/// sweep runs one more sweep for the class the old reader could not name. Without it the
/// marker would be a door welded shut, and rows written between the fix and the bump
/// would stay mute with no way back except deleting the row by hand.
pub const MOTION_READER_VERSION: u32 = 1;

/// What the marker holds while a sweep is in progress: a bare `media.id`.
const MOTION_DONE_PREFIX: &str = "done:";

/// Where the motion sweep stands, read out of `meta`.
enum MotionSweep {
    /// never run, or a marker this build cannot make sense of: start from the front
    Fresh,
    /// part-way, and every `media.id` at or below this one has been read
    At(i64),
    /// finished, under the reader version named inside
    Done { version: u32 },
}

fn read_motion_sweep(conn: &Connection) -> rusqlite::Result<MotionSweep> {
    let marker = get_meta(conn, MOTION_CURSOR_KEY);
    Ok(match marker.as_deref() {
        None => MotionSweep::Fresh,
        Some(v) => {
            if let Some(rest) = v.strip_prefix(MOTION_DONE_PREFIX) {
                // A `done:<version>` marker. A **lower** version than this build's means
                // the reader has since learned a format, and the caller re-sweeps; a
                // higher one (a vault opened by a downgrade) means a reader that knew at
                // least as much already went through it. A version this build cannot read
                // at all is treated as version 0, so the cost is a sweep done twice
                // rather than a class of rows silently never read.
                MotionSweep::Done {
                    version: rest.parse().unwrap_or(0),
                }
            } else {
                match v.parse::<i64>() {
                    // A bare number is the resume cursor: a media id.
                    Ok(id) => MotionSweep::At(id),
                    // Anything else is garbage: start over rather than assume done. A
                    // row skipped forever is worse than a batch read twice.
                    Err(_) => MotionSweep::Fresh,
                }
            }
        }
    })
}

/// What one motion re-derive pass did. Returned rather than logged so a test can assert
/// the numbers and the job can print them.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct MotionBackfill {
    /// rows this pass read (never more than `limit`)
    pub scanned: usize,
    /// rows whose own container answered, so `animated` went from NULL to 0 or 1
    pub derived: usize,
    /// rows read again and still unable to answer: a container cannot be argued into
    /// speaking, so these are counted and left alone rather than retried
    pub mute: usize,
    /// this pass reached the end of the candidate set and wrote the `done` marker
    pub finished: bool,
    /// the marker already said done for this reader version, so this pass read nothing
    pub already_ran: bool,
}

/// #76 S7 should-fix: the stored stills an **older build** stamped and
/// left mute.
///
/// [`crate::media::put_full_image`] stamps `media.probed_at` and writes `animated` from
/// the bytes in hand, and [`refine_stored_facts`] only ever reads rows where
/// `probed_at IS NULL`. So a jpeg written before `is_animated` learned that jpeg has no
/// animation mechanism carries `animated = NULL` behind the very stamp that keeps anyone
/// from reading it again — forever, unable to answer `type:image` or `-type:gif`, and
/// shown as *Not measured yet* although it was measured. Fixing the reader does not fix
/// those rows; the vault has to be read once more. This is that read.
///
/// Bounded, resumable, and **one-time**:
///
/// * bounded — `limit` rows per call, one `SELECT data` each, exactly the read
///   [`refine_stored_facts`] does for an image: inside SQLCipher, no network, no decode,
///   and no decrypted copy written anywhere. `data` is `NOT NULL` since schema v1, so
///   every candidate really does hold bytes and no `IS NOT NULL` guard is needed (a
///   predicate that can never be false is not a guard); stored originals are capped by
///   [`crate::media::MAX_MEDIA_BYTES`] anyway.
/// * resumable — the cursor is the highest `media.id` this pass **finished writing**,
///   stored only after those writes, so a sweep that dies mid-batch re-reads that batch
///   instead of skipping it. Re-reading is harmless because the write is
///   `WHERE animated IS NULL`: a row that already answered is not written again, and a
///   measured fact never moves backwards (invariant 27).
/// * one-time — the marker becomes `done:<reader version>` when the candidate set runs
///   out, and a later call reads zero rows. See [`MOTION_READER_VERSION`] for the one
///   case that reopens it.
///
/// The facts job calls this **before** [`refine_stored_facts`], and the order is the
/// design, not tidiness: that pass stamps every row it reads, including the rows whose
/// container cannot answer, so a sweep running afterwards would find rows this same job had
/// just read and read them again to ask a question that had just been answered "I cannot
/// tell". Called first, the candidate set is exactly the rows stamped **before this job
/// started** — the legacy class this pass exists for, and nothing else.
///
/// It writes one column and nothing else. `animated` only where it was NULL;
/// `probed_at` is **never** written, so a row this pass touches cannot lose the stamp
/// that keeps the stored pass honest; and a row the container cannot answer is left
/// exactly as it was — NULL, which no `type:` predicate answers and the UI still reports
/// as not measured. No `probe_note`: that column explains a **refusal** to a probe
/// (invariant 38), and a row that already said "I cannot tell" gains nothing from being
/// told twice.
///
/// The candidate scan has no index behind it — `probed_at IS NOT NULL AND animated IS
/// NULL` is the complement of the v11 partial index, not its subject. That is
/// acceptable exactly because it runs once per reader version: a partial index would
/// need a new schema version, and the thing that makes this cheap is the marker.
pub fn backfill_motion_facts(conn: &Connection, limit: usize) -> rusqlite::Result<MotionBackfill> {
    let mut out = MotionBackfill::default();
    let cursor = match read_motion_sweep(conn)? {
        MotionSweep::Done { version } if version >= MOTION_READER_VERSION => {
            out.already_ran = true;
            out.finished = true;
            return Ok(out);
        }
        // A `done` marker from an older reader version: the reader learned something, so
        // the mute class the old one left behind gets one more sweep.
        MotionSweep::Done { .. } | MotionSweep::Fresh => 0i64,
        MotionSweep::At(id) => id,
    };
    let mut ids: Vec<i64> = Vec::new();
    {
        // Rows somebody has already read and left mute — the operator's vault.
        // `probed_at IS NOT NULL` is what keeps this pass from competing with
        // `refine_stored_facts`: an un-read row belongs to that pass, which now
        // answers these formats the first time it looks.
        let mut stmt = conn.prepare(
            "SELECT id FROM media
             WHERE kind = 'full' AND probed_at IS NOT NULL AND animated IS NULL AND id > ?1
             ORDER BY id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![cursor, limit as i64], |r| r.get::<_, i64>(0))?;
        for r in rows {
            ids.push(r?);
        }
    }
    // A short batch is the end of the candidate set; a full one means there may be more
    // and the caller decides whether to ask again (the facts job does, one batch per
    // iteration, with Stop between them). Either way the marker is written **last**: an
    // interrupt here means the next call re-reads this batch, which the
    // `animated IS NULL` guard below makes harmless. A marker written first would skip a
    // half-written batch forever, which is the one thing a pass that claims to resume
    // may not do.
    let finished = (ids.len() as i64) < limit as i64;
    let mark_done = |conn: &Connection| -> rusqlite::Result<()> {
        set_meta(
            conn,
            MOTION_CURSOR_KEY,
            Some(&format!("{MOTION_DONE_PREFIX}{MOTION_READER_VERSION}")),
        )
    };
    if ids.is_empty() {
        mark_done(conn)?;
        out.finished = true;
        return Ok(out);
    }
    for id in ids.iter() {
        out.scanned += 1;
        let data: Vec<u8> =
            conn.query_row("SELECT data FROM media WHERE id = ?1", params![id], |r| {
                r.get(0)
            })?;
        match crate::media::is_animated(&data) {
            Some(answer) => {
                conn.execute(
                    "UPDATE media SET animated = ?2 WHERE id = ?1 AND animated IS NULL",
                    params![id, answer as i64],
                )?;
                out.derived += 1;
            }
            None => out.mute += 1,
        }
    }
    if finished {
        mark_done(conn)?;
        out.finished = true;
    } else {
        let last = ids[ids.len() - 1];
        set_meta(conn, MOTION_CURSOR_KEY, Some(&last.to_string()))?;
    }
    Ok(out)
}

/// Does this **vault** still lack the facts a plan reads? [`Plan::needs_facts`] is a
/// statement about the query — `size>` reads `sources.bytes`, and that is true
/// whether or not anyone has measured the library. This is the other half: has the
/// job run over the rows this query could match? Both halves are needed before the
/// UI is allowed to print a number, because "nothing matched" and "nobody looked" are
/// different sentences (invariant 27) — and once the facts job has finished, the
/// first sentence has to be allowed to stand on its own.
///
/// Three `LIMIT 1` reads, each answered by an index (the v11 partial indexes, and
/// the `tags` type join) — never a count of rows.
pub fn facts_missing(conn: &Connection, keys: &[crate::query::FactKey]) -> rusqlite::Result<bool> {
    use crate::query::FactKey;
    if keys.is_empty() {
        return Ok(false);
    }
    let any = |sql: &str| -> rusqlite::Result<bool> {
        let mut stmt = conn.prepare(sql)?;
        stmt.exists([])
    };
    let reads_media = keys.iter().any(|k| {
        matches!(
            k,
            FactKey::Pixels | FactKey::Motion | FactKey::Duration | FactKey::CachedBytes
        )
    });
    if reads_media && any(crate::query::FACTS_PENDING_SQL)? {
        return Ok(true);
    }
    let reads_sources = keys
        .iter()
        .any(|k| matches!(k, FactKey::CachedBytes | FactKey::Duration));
    if reads_sources && any(crate::query::SOURCES_PENDING_SQL)? {
        return Ok(true);
    }
    // `ext:` has nothing to measure: the tag is written by the importers and filled
    // in by the job's backfill. A vault with no extension tag anywhere cannot answer
    // it, and that is the state the backfill exists to close.
    if keys.iter().any(|k| matches!(k, FactKey::Extension))
        && !any(crate::query::EXTENSION_TAGS_SEEN_SQL)?
    {
        return Ok(true);
    }
    Ok(false)
}

/// Is there anything left in this vault to measure? Two `LIMIT 1` questions the UI
/// and the command ask before offering a job — never a count and never a scan. Each
/// is answered by an index: [`crate::query::FACTS_PENDING_SQL`] for stored
/// originals, the v11 partial index for un-probed sources.
pub fn facts_pending(conn: &Connection) -> rusqlite::Result<bool> {
    for sql in [
        crate::query::FACTS_PENDING_SQL,
        crate::query::SOURCES_PENDING_SQL,
    ] {
        let pending = conn
            .prepare(sql)
            .and_then(|mut s| s.exists([]))
            .unwrap_or(false);
        if pending {
            return Ok(true);
        }
    }
    Ok(false)
}

fn has_column(conn: &Connection, table: &str, col: &str) -> bool {
    conn.prepare("SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2")
        .and_then(|mut s| s.exists(params![table, col]))
        .unwrap_or(false)
}

/// Rebuild `tags` with provenance, reusing every old id so `item_tags` needs no
/// remapping. Dropping the parent table would cascade-delete every tag link
/// (`ON DELETE CASCADE`), and `PRAGMA foreign_keys` cannot change inside a
/// transaction — so it goes off before `BEGIN` and is restored straight after
/// `COMMIT`, which is SQLite's documented sequence for this kind of rebuild.
fn rebuild_tags_v10(conn: &Connection) -> rusqlite::Result<()> {
    let mut rows: Vec<(i64, String, i64)> = Vec::new();
    {
        let mut stmt = conn.prepare("SELECT id, name, type_id FROM tags")?;
        for row in stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))? {
            rows.push(row?);
        }
    }
    conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
    let rebuilt = (|| -> rusqlite::Result<()> {
        conn.execute_batch(
            "BEGIN;
            CREATE TABLE tags_new (
                id      INTEGER PRIMARY KEY,
                site    TEXT NOT NULL DEFAULT '',
                ns      TEXT,
                name    TEXT NOT NULL,
                fold    TEXT NOT NULL,
                type_id INTEGER NOT NULL REFERENCES tag_types(id),
                UNIQUE (site, name)
            );",
        )?;
        let mut ins = conn.prepare(
            "INSERT INTO tags_new (id, site, ns, name, fold, type_id)
             VALUES (?1, '', ?2, ?3, ?4, ?5)",
        )?;
        for (id, name, type_id) in &rows {
            let (ns, fold) = tag_ns_fold(name);
            ins.execute(params![id, ns, name, fold, type_id])?;
        }
        conn.execute_batch(
            "DROP TABLE tags;
            ALTER TABLE tags_new RENAME TO tags;
            COMMIT;",
        )
    })();
    if rebuilt.is_err() {
        // leave no half-rebuild behind; the next open runs v10 again
        let _ = conn.execute_batch("ROLLBACK;");
    }
    conn.execute_batch("PRAGMA foreign_keys = ON;")?;
    rebuilt?;
    // Cheap proof the swap did not orphan a link: with FKs back on, a violated
    // or dangling key shows up here, and an upgrade that quietly lost every tag
    // would be a far worse bug than a failed one.
    let mut chk = conn.prepare("PRAGMA foreign_key_check")?;
    let broken = chk
        .query_map([], |r| r.get::<_, String>(1))?
        .collect::<Result<Vec<String>, _>>()?;
    if !broken.is_empty() {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(1),
            Some(format!(
                "v10 tag rebuild left bad keys: {}",
                broken.join(", ")
            )),
        ));
    }
    Ok(())
}

/// Tag namespaces the source sites spell in front of the name: e-hentai keeps
/// them inside the tag string it hands us (`female:big_breasts`, `artist:x`),
/// e621/danbooru use the same category words. The list is closed and code-owned
/// — it decides what `fold` strips, and a prefix that is not here is part of the
/// tag (`foo:bar` folds to itself), which is what keeps unknown namespaces from
/// silently merging two different facts (plan §9 decision 4).
pub const TAG_NAMESPACES: &[&str] = &[
    "artist",
    "character",
    "copyright",
    "species",
    "class",
    "meta",
    "general",
    "lore",
    "fanapp",
    "dragon",
    "container",
    "occasion",
    "background",
    "location",
    "parody",
    "language",
    "costuming",
    "cosmetics",
    "mixed",
    "non-h",
    "male",
    "female",
    "other",
    "temp",
    "invalid",
    "error",
    "solved",
    "reply",
    "image",
    "sound",
    "video",
];

/// Split a site-spelled tag name into its namespace and the folded name the
/// cross-site union matches on: `female:big_breasts` -> (`female`,
/// `big_breasts`), `f95-completed` -> (None, `f95-completed`). Only the leading
/// namespace is stripped, and only when it is one we know; the fold keeps the
/// site's spelling apart from it, so `big:breasts` still folds to `big:breasts`.
pub fn tag_ns_fold(name: &str) -> (Option<&str>, &str) {
    if let Some((ns, rest)) = name.split_once(':') {
        let lowered = ns.trim().to_ascii_lowercase();
        if !rest.is_empty() && TAG_NAMESPACES.iter().any(|n| *n == lowered) {
            return (Some(ns), rest);
        }
    }
    (None, name)
}

pub fn schema_version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT CAST(value AS INTEGER) FROM meta WHERE key = 'schema_version'",
        [],
        |r| r.get(0),
    )
}

// ---------- generic vault meta KV (#24: proxy_url lives here) ----------

pub fn get_meta(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
        r.get(0)
    })
    .ok()
    .filter(|v: &String| !v.is_empty())
}

pub fn set_meta(conn: &Connection, key: &str, value: Option<&str>) -> rusqlite::Result<()> {
    match value {
        Some(v) => conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, v],
        )?,
        None => conn.execute("DELETE FROM meta WHERE key = ?1", params![key])?,
    };
    Ok(())
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct StatusCount {
    pub status: &'static str,
    pub count: i64,
}

pub fn counts_by_kind(conn: &Connection) -> rusqlite::Result<Vec<(&'static str, i64)>> {
    let mut stmt = conn.prepare("SELECT kind, count(*) FROM items GROUP BY kind")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
    let mut map = std::collections::HashMap::new();
    for row in rows {
        let (kind, count) = row?;
        map.insert(kind, count);
    }
    Ok([ItemKind::Game, ItemKind::Gallery, ItemKind::Post]
        .into_iter()
        .map(|k| (k.as_str(), map.get(k.as_str()).copied().unwrap_or(0)))
        .collect())
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteCount {
    pub site: String,
    pub count: i64,
}

/// Which sites the library actually came from — drives the Media view's
/// "where is it from" filter.
pub fn counts_by_site(conn: &Connection, kind: Option<&str>) -> rusqlite::Result<Vec<SiteCount>> {
    let mut stmt = conn.prepare(
        "SELECT s.site, count(DISTINCT s.item_id) FROM sources s JOIN items i ON i.id = s.item_id
         WHERE (?1 IS NULL
                OR (?1 = 'game' AND i.kind = 'game')
                OR (?1 = 'media' AND i.kind IN ('gallery','post')))
         GROUP BY s.site
         ORDER BY count(DISTINCT s.item_id) DESC, s.site",
    )?;
    let rows = stmt.query_map(params![kind], |r| {
        Ok(SiteCount {
            site: r.get(0)?,
            count: r.get(1)?,
        })
    })?;
    rows.collect()
}

pub fn insert_item(conn: &Connection, item: &Item) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO items (id, kind, title, original_title, circle, status, dnf, rating, notes, version, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            item.id,
            item.kind.as_str(),
            item.title,
            item.original_title,
            item.circle,
            item.status.as_str(),
            item.dnf as i64,
            item.rating.map(|r| r as i64),
            item.notes,
            item.version,
            item.created_at,
            item.updated_at
        ],
    )?;
    Ok(())
}

/// Grid view row: everything the card needs without loading media.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemSummary {
    pub id: String,
    pub kind: &'static str,
    pub title: String,
    pub status: String,
    pub version: Option<String>,
    pub has_thumb: bool,
    pub updated_at: String,
    /// #112: how many rows of the current result this entry stands for — the pages of one
    /// gallery. `None` is a row that is not in a gallery (or a read with grouping off), so
    /// the tile prints nothing for it; `Some(1)` is a gallery with one clipped page, which
    /// prints nothing either. It is a count of **rows**, so it never changes what the paired
    /// total counts (`count_matches` answers rows either way — the card's default, pinned by
    /// `a_group_is_one_tile_on_screen_but_never_one_row_in_the_total`).
    pub pages: Option<i64>,
}

fn map_item_summary(r: &rusqlite::Row<'_>) -> rusqlite::Result<ItemSummary> {
    let kind: String = r.get(1)?;
    Ok(ItemSummary {
        id: r.get(0)?,
        kind: ItemKind::parse(&kind).map(|k| k.as_str()).unwrap_or("game"),
        title: r.get(2)?,
        status: r.get(3)?,
        version: r.get(4)?,
        has_thumb: r.get(5)?,
        updated_at: r.get(6)?,
        // Every reader of this mapper answers the seven columns it has always read; the
        // grouped page (`page_rows_with`) fills the count from its own extra column.
        pages: None,
    })
}

// ---------- the query box, run (stage S3) ---------------------------------------

/// The `WHERE` every query-shaped read runs: the view's own `kind` scope AND the
/// planned body, parenthesised. Two things that shape is deliberate about:
///
/// * the **view** decides which kinds exist and the query never does (D14), which
///   is why [`Scope`] and [`Plan`] stay separate arguments instead of the grammar
///   growing a `kind:` word of its own;
/// * the page, the paired total, the select-all id list, the tag cloud and the
///   site counts all come through this one function, so they cannot drift apart.
///   The library used to keep three hand-maintained copies of the same sentence
///   (`list_items`, `source_stats`, `games_needing_match`) and they had already
///   diverged; plan §9 names that, and this is the fix for it.
///
/// Public because `filter_scale_probe` feeds this exact string to
/// `EXPLAIN QUERY PLAN`: a probe that rebuilt the SQL by hand would be measuring
/// something other than what ships.
pub fn planned_where(scope: Scope, plan: &Plan) -> String {
    let scope_sql = scope_sql(scope);
    if plan.sql.is_empty() {
        format!(" WHERE {scope_sql}")
    } else {
        format!(" WHERE {scope_sql} AND ({})", plan.sql)
    }
}

/// The view the grid is showing, as SQL: the media view is everything that is not a
/// game, the games view is only games. One definition, because the same words appear in
/// a statement's `WHERE` and in a partial index's `WHERE`, and the two have to mean the
/// same set of rows for that index to be usable at all.
fn scope_sql(scope: Scope) -> &'static str {
    match scope {
        Scope::Games => "items.kind = 'game'",
        Scope::Media => "items.kind IN ('gallery','post')",
    }
}

/// #97 (2026-12-23 ruling: **the indexes get built**): the index for one typed order
/// over a stored fact key, as `(name, ddl)`.
///
/// The terms come from [`Sort::index_terms`], which is the same list
/// [`Sort::order_clause`] joins with `", "` — so the index *is* the order, in the same
/// term order, with the id tie-break last, and no `TEMP B-TREE` sort. An index written by
/// hand next to that order is the thing that quietly stops matching it the first time a
/// direction or a nulls-last rule changes, which is what the shipped shape avoids.
///
/// * one index answers one direction. `sort:size` and `sort:size:asc` are two indexes,
///   because the backwards scan of an index reverses every term and would put the
///   unmeasured group first;
/// * `scope: Some(…)` is the **partial** shape — the same terms with that view's own
///   predicate as the index's `WHERE`. It is here because the grid always carries that
///   predicate and the partial index is the only shape whose own bounds the planner can
///   see past; whether it buys anything is measured in `filter_scale_probe`, not assumed;
/// * the fact columns are the only ones this builds over. The grid's own order already
///   has `items_updated_idx`, and an order over a column that cannot be NULL needs no
///   nulls-last term to index (`Sort::index_terms` says so).
pub fn fact_index_ddl(field: SortField, dir: Dir, scope: Option<Scope>) -> (String, String) {
    let sort = [Sort { field, dir }];
    let name = format!(
        "items_{}_{}_idx{}",
        field.column(),
        dir.sql().to_lowercase(),
        match scope {
            Some(Scope::Media) => "_media",
            Some(Scope::Games) => "_games",
            None => "",
        }
    );
    // A partial index's WHERE is parsed in the indexed table's own context, which has no
    // table name in it — so the shared spelling loses its qualifier here and nowhere else.
    let where_clause = scope.map(|s| scope_sql(s).replace("items.", ""));
    let ddl = format!(
        "CREATE INDEX IF NOT EXISTS {name} ON items ({}){}",
        Sort::index_terms(&sort).join(", "),
        match where_clause {
            Some(w) => format!(" WHERE {w}"),
            None => String::new(),
        }
    );
    (name, ddl)
}

/// The sortable fact keys — the five `sort:` fields whose key is a stored fact column rather
/// than a column that was always there (#109 adds the tag count). An index for any other
/// field is either already there (`items_updated_idx` for the grid's order) or pointless (a
/// `NOT NULL` column needs no unmeasured-last term to index).
const FACT_SORT_KEYS: [SortField; 5] = [
    SortField::Size,
    SortField::Length,
    SortField::Width,
    SortField::Source,
    SortField::Tags,
];

/// The four keys v13 (#97) built indexes for, **frozen**. This is not the same list as
/// [`FACT_SORT_KEYS`] and cannot become it: a vault coming up from v12 runs v13 before v16
/// has added `items.fact_tags`, and `CREATE INDEX … ON items (fact_tags …)` answers
/// `no such column: fact_tags`. So each step builds the indexes for the columns it owns —
/// v13 its frozen four, v16 the two for the key it adds — and the pair is what a vault ends
/// up holding. `a_vault_that_predates_the_tag_count_ends_up_fully_indexed` is the check that
/// the split leaves nothing unindexed.
const FACT_SORT_KEYS_V13: [SortField; 4] = [
    SortField::Size,
    SortField::Length,
    SortField::Width,
    SortField::Source,
];

/// The shipped fact-order indexes as `(name, ddl)`, in the order a migration creates them:
/// every sortable fact key in **both** directions, whole-table shape.
///
/// Public so a test and the scale probe create, drop and explain the strings that ship,
/// rather than a paraphrase of them — the same reason `planned_where` and `page_statement`
/// are public.
pub fn fact_index_ddls() -> Vec<(String, String)> {
    fact_index_ddls_for(&FACT_SORT_KEYS)
}

/// The same two-directions-each list for a caller-chosen set of keys: [`FACT_SORT_KEYS_V13`]
/// for the step that predates the tag count, and the one new key for the step that adds it.
/// Public for the same reason as [`fact_index_ddls`], so the probe can build and drop the
/// tags pair on its own without touching the four that are already there.
pub fn fact_index_ddls_for(fields: &[SortField]) -> Vec<(String, String)> {
    fields
        .iter()
        .flat_map(|field| {
            [
                fact_index_ddl(*field, Dir::Asc, None),
                fact_index_ddl(*field, Dir::Desc, None),
            ]
        })
        .collect()
}

/// The two numbers the shape rule needs ([`query::Postings`]), read from a live
/// connection (plan §9, decision 13).
///
/// One statement per tag term plus one for the library, each memoised, because the choice
/// is made while the plan is built and a query with three tag terms must not pay for the
/// same denominator three times. Measured at 80 000 items: 2 ms for the denominator, 0 ms
/// for a 6-posting token, 9-30 ms for a token 42-60 k items carry — the count scales with
/// the postings, which is the shape of cost that makes the question worth asking, because
/// the tokens it is expensive for are exactly the tokens the answer saves. The saving, on
/// the page itself: `big_breasts` (60 164 items) 148 ms as a semi-join, 15 ms as a probe.
///
/// Both answers are `Option`, and `None` puts the term back in the semi-join: a statement
/// that cannot run — a vault mid-migration, a column a later version moves — has to cost a
/// slower query and never the search itself. That is also why the estimate is not a
/// `PRAGMA analyze`: the same three states were measured (`filter_scale_probe`, decision
/// 13), and with statistics absent, stale or fresh the planner chose the **same** plan at
/// the same speed at all eight cardinalities, while `ANALYZE` itself cost 366-405 ms per
/// run — two orders of magnitude more than the question that actually moves the plan.
pub struct VaultStats<'a> {
    conn: &'a Connection,
    rows: std::cell::Cell<Option<i64>>,
    postings: std::cell::RefCell<BTreeMap<String, i64>>,
}

impl<'a> VaultStats<'a> {
    pub fn new(conn: &'a Connection) -> Self {
        Self {
            conn,
            rows: std::cell::Cell::new(None),
            postings: std::cell::RefCell::new(BTreeMap::new()),
        }
    }

    /// The denominator: the library's row count, because that is the population the
    /// postings are counted over, and a fraction whose halves come from different
    /// populations is not a fraction. Counting it **per view** was measured at 10 ms against
    /// 2 ms, and the ratio it produces is only sharper by the tags that skip a view —
    /// measured to matter at one rung (a token on 16 018 items is 20 % of the library and
    /// 27 % of the media view), which is inside the coarseness the threshold already has.
    fn library_count(&self) -> Option<i64> {
        if let Some(n) = self.rows.get() {
            return Some(n);
        }
        let n = self
            .conn
            .query_row("SELECT COUNT(*) FROM items", [], |r| r.get::<_, i64>(0))
            .ok();
        self.rows.set(n);
        n
    }

    /// Items that carry this token, counted the way the predicate will match it: `fold`
    /// **or** name for a bare token, name only for `tag:"…"`. `exact` is what keeps the
    /// number and the predicate asking the same question, which is the only way a threshold
    /// measured against one can be trusted to choose the other.
    ///
    /// `DISTINCT`, because that is what the predicate matches: one item carrying both the
    /// gelbooru spelling and e-hentai's `female:`-prefixed one is **one** row of the result,
    /// and raw postings reported 79 407 where 60 164 items carry the token in the probe's
    /// fixture — a 32 % over-count straight into the threshold. Counting **within the view**
    /// instead (the exactly-right question) measured 80-93 ms, the same price as the page it
    /// is meant to make cheap, so it does not run; the whole-library count is 9-30 ms and
    /// scales with the token's postings, which is what keeps a rare token free.
    fn posting_count(&self, token: &str, exact: bool) -> Option<i64> {
        let key = if exact {
            format!("name {token}")
        } else {
            token.to_string()
        };
        if let Some(n) = self.postings.borrow().get(&key) {
            return Some(*n);
        }
        let sql = if exact {
            "SELECT COUNT(DISTINCT it.item_id) FROM item_tags AS it \
             JOIN tags AS t ON t.id = it.tag_id WHERE (t.name = ?1)"
        } else {
            "SELECT COUNT(DISTINCT it.item_id) FROM item_tags AS it \
             JOIN tags AS t ON t.id = it.tag_id WHERE (t.fold = ?1 OR t.name = ?1)"
        };
        let n = self
            .conn
            .query_row(sql, [token], |r| r.get::<_, i64>(0))
            .ok();
        if let Some(n) = n {
            self.postings.borrow_mut().insert(key, n);
        }
        n
    }
}

impl crate::query::Postings for VaultStats<'_> {
    fn postings(&self, token: &str, exact: bool) -> Option<i64> {
        self.posting_count(token, exact)
    }
    fn library_rows(&self) -> Option<i64> {
        self.library_count()
    }
}

/// One grid page, plus the size of the result it came from.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub items: Vec<ItemSummary>,
    /// Everything the predicate matches, not what fits on this page: 300 rows out
    /// of 64 000 matches has to say 64 000 (rulings C, and the old grid capped both
    /// numbers at `limit` without ever saying so). `None` means the caller asked for
    /// the page without the count ([`search_items`]’s `with_count`) — the shape a
    /// keystroke can afford. Measured at 100k items, the count alone is 46-151 ms: next
    /// to a fact-driven page of the same query (3 ms for `size>100mb type:image`) it is
    /// most of what a keystroke would pay, and next to a dense tag page (196 ms for
    /// `big_breasts`) it is the half worth skipping. A caller holding `None` must not
    /// render a total, not even a zero: unknown has to stay unknown (invariant 27).
    pub total: Option<i64>,
    /// The plan read a fact column **and** this vault has not measured it yet
    /// ([`Plan::needs_facts`] for the query, [`facts_missing`] for the library). A zero total **and** `needs_facts` is not an answer
    /// — stage S5 renders "not measured yet · measure my files" for it instead of
    /// a count that reads like one (invariant 27).
    pub needs_facts: bool,
    /// Every tag term's chosen SQL shape, printed (see [`Plan::shapes`] and
    /// [`crate::query::ShapeNote`]), in the order the terms were typed:
    /// `big_breasts: 60164 of 80000 items -> probe`. Diagnosis only — nothing that
    /// runs the query reads it — but it is the reason "the grid got slower" is a
    /// claim someone can check instead of a guess, and stage S5's query box prints
    /// it (decision 13, condition 4: the choice is printed, not implied).
    pub shapes: Vec<String>,
    /// The cursor for the row this page ended on, or `None` when the page was empty.
    /// The backend builds it from the row's own sort keys (#90) precisely so the caller
    /// never has to know what the current order is: a grid that pages by `sort:size`
    /// gets a cursor carrying a size, and a grid that pages by stamp gets a stamp. The
    /// same `ORDER BY` produced both, so they cannot disagree.
    pub next_cursor: Option<PageCursor>,
}
/// Where the grid stopped, so the next page can start after it: the sort keys of the
/// last row actually shown, plus the id that breaks every tie. The grid asks for "the
/// next `limit` rows after this one", never "skip N rows", because an offset is a
/// position in a list that a bulk action keeps changing: `filter_scale_probe` deletes
/// 20 000 matched rows out of a 64 092-row result and reads the next page both ways
/// (TESTING item 45), and the `OFFSET` read starts **1 200 surviving rows past** where
/// the user was, so those rows are never shown, while the cursor read starts at the
/// first survivor after the cursor and passes nothing over. #73's *Delete selected* is
/// that delete.
///
/// #90 made it a **list of keys** instead of one stamp, because a `sort:` term can
/// order the grid by any column or fact the vault holds, and a cursor has to name the
/// same position the `ORDER BY` does. The keys are that row's own sort-expression
/// values, read out of the page statement ([`page_columns`]); `None` means the row's
/// fact is unmeasured, which is the group that sorts last.
///
/// The order travels with the cursor because a cursor read against a different order is
/// a different question: `sort` is the order this cursor was read from
/// ([`Sort::spec`]), and a cursor whose order no longer matches answers page 1 - which
/// is #90's "changing the sort resets to page 1", and the only honest thing a stale
/// cursor can do, since keys from another order do not locate a row in this one.
///
/// The app mints this struct (`page_rows` hands a page back its own last row's keys),
/// so a caller cannot build half a cursor by accident: a half-cursor with the stamp but
/// not the id would drop the tie-break, and page 1 and page 2 would stop being disjoint.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PageCursor {
    /// The order it was read from, canonically spelled: `updated:desc`, or
    /// `size:desc,title:asc`.
    pub sort: String,
    /// One entry per sort key, in the same order as the `ORDER BY`. A number stays a
    /// number and a stamp stays text: `items.updated_at` is TEXT while `media.bytes` is
    /// an INTEGER, and binding a stamp as a number would compare across storage classes
    /// - `NULL < INTEGER < TEXT` - instead of comparing the values.
    pub keys: Vec<Option<CursorValue>>,
    pub id: String,
}

/// One sort key's value, exactly as the row answered it. Untagged on the wire: a stamp
/// is `"1760000500"`, a byte count is `4096`, an unmeasured fact is `null`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(untagged)]
pub enum CursorValue {
    Int(i64),
    Real(f64),
    Text(String),
}

impl CursorValue {
    /// The value as the paging predicate binds it. The type is the point: the cursor
    /// has to compare the way the `ORDER BY` compared.
    fn bind(&self) -> Value {
        match self {
            CursorValue::Int(i) => Value::Int(*i),
            CursorValue::Real(f) => Value::Real(*f),
            CursorValue::Text(t) => Value::Text(t.clone()),
        }
    }
}

/// One sort key, read straight out of the page's own `_keyN` column, so the cursor is
/// the value SQLite ordered by rather than a value somebody re-derived.
fn read_key(r: &rusqlite::Row<'_>, idx: usize) -> rusqlite::Result<Option<CursorValue>> {
    match r.get::<_, Option<rusqlite::types::Value>>(idx)? {
        None => Ok(None),
        Some(rusqlite::types::Value::Integer(i)) => Ok(Some(CursorValue::Int(i))),
        Some(rusqlite::types::Value::Real(f)) => Ok(Some(CursorValue::Real(f))),
        Some(rusqlite::types::Value::Text(t)) => Ok(Some(CursorValue::Text(t))),
        // No sortable field answers a BLOB, so landing here means the column list and
        // the sort list disagree - a bug, and reported as one instead of turned into a
        // value that would silently page to the wrong place.
        Some(rusqlite::types::Value::Blob(_)) => Err(rusqlite::Error::InvalidColumnType(
            idx,
            format!("_key{idx}"),
            rusqlite::types::Type::Blob,
        )),
        Some(rusqlite::types::Value::Null) => Ok(None),
    }
}

/// The grid's order, as one string, because three readers have to agree on it: the
/// page, the select-all id list, and `filter_scale_probe`'s counter-example. The id
/// tie-break is not decoration - an importer stamps a batch in the same second, and
/// without it the page-1 and page-2 sorts are independent, which repeats some rows and
/// silently drops others. It is also what makes a cursor possible at all: a row
/// whose place in the order is not unique cannot name a position to resume after.
///
/// #90 made the order something a query can say, so this is the **default**: it is
/// `Sort::order_clause(Sort::GRID)`, and
/// `the_grid_order_is_the_generated_sort_clause` pins the two so the fallback cannot
/// drift from the generated one.
pub const GRID_ORDER: &str = " ORDER BY items.updated_at DESC, items.id";

/// The cursor half of the **default** order, as its own fragment, because it has to
/// read exactly like [`GRID_ORDER`]: `<` on the stamp (sorted DESC) and `>` on the id
/// inside the tie (ASC). No other paging shape may use a different pair, and no row is
/// ever skipped by arithmetic. Public, and pinned by
/// `the_default_cursor_is_what_after_clause_builds`, which measures the generated
/// fragment against this string: #90 added a builder for a list of keys, and the grid's
/// own order has to keep the statement — and the index — it always had.
///
/// The parens around each arm are the builder's, not meaning: it spells one arm per key
/// the same way whatever the order is, and SQLite parses `(a) OR (b)` as `a OR b`. The
/// pin is what matters — this string is what `filter_scale_probe`'s hand-written
/// statements splice in, so a generated clause that changed shape would stop the probe
/// from measuring the shipping SQL.
pub const AFTER_CURSOR: &str =
    " AND ((items.updated_at < ?) OR (items.updated_at = ? AND items.id > ?))";

/// The **games** grid's default order (#125), spelled out for the same reason
/// [`GRID_ORDER`] is: the page, the cursor that walks it, and the select-all id list are
/// three readers of one order, and a hand-written constant is what keeps them from
/// paraphrasing it three different ways. Newest launch first; inside each group, the order
/// this grid always had; the `id` last. A game this app never spawned comes after every
/// game it did — `Sort::order_clause` puts `expr IS NULL` ahead of a nullable key, which is
/// the ruling's "never first" in SQL rather than in a UI.
///
/// The second key is not decoration. On the first run after this migration **every** game is
/// in the never-launched group, so an order that named only the launch would sort the whole
/// library by the `id` tie-break — a hash that holds no time at all, which reads as a grid
/// that shuffled itself. With `updated_at DESC` behind it, a vault nobody has ever launched
/// from this app shows the games grid exactly as it showed it yesterday, and the games that
/// *have* been launched lift to the top as they happen.
///
/// Pinned against the generated clause by `the_games_grid_order_is_the_generated_sort_clause`,
/// which also asserts that the media view's clause is still [`GRID_ORDER`] character for
/// character — the ruling is that no other view's order moved.
pub const GAMES_ORDER: &str = " ORDER BY items.last_launched IS NULL, items.last_launched DESC, \
                               items.updated_at DESC, items.id";

/// The row shape of one grid page, as its own function. Public for the same reason
/// [`planned_where`] is: `filter_scale_probe` times the `OFFSET` page this stage
/// replaced against the shipping statement, and a counter-example that selected a
/// different column list would be comparing different work - the thumbnail `EXISTS`
/// alone is a correlated subquery per row.
///
/// Beyond the columns the grid renders, it carries **one column per sort key**
/// (`_key0`, `_key1`, ...). That is what makes #90's cursor rule true rather than
/// aspirational: the cursor is rebuilt from the sort key plus the id, and the only
/// honest source for a row's size or stamp is the value SQLite ordered that row by. A
/// caller that asked for `sort:size` cannot reconstruct the key from the columns it was
/// shown, and guessing from what the tile printed is how a page 2 starts in the wrong
/// place.
pub fn page_columns(sort: &[Sort]) -> String {
    let mut keys = String::new();
    for (i, s) in sort.iter().enumerate() {
        keys.push_str(&format!(", {} AS _key{i}", s.field.expr()));
    }
    format!(
        "SELECT id, kind, title, status, version,
                EXISTS (SELECT 1 FROM media m WHERE m.item_id = items.id AND m.kind = 'thumb'),
                updated_at{keys}
         FROM items"
    )
}

/// The cursor predicate for one sort, in exactly the order `Sort::order_clause`
/// spells: the rows strictly after the cursor row. Written as one OR per key, because
/// that is what a lexicographic comparison means - "everything before this key equal,
/// and past it here" - with a final arm that ties on every key and moves on the id.
///
/// Three rules keep it honest rather than merely short:
///
/// * a key whose cursor value is `None` (an unmeasured fact, which sorts **last**) has
///   no "after" arm at all: nothing follows the last group except by a later key or the
///   id. Its "equal" arm is `expr IS NULL`.
/// * a nullable key's "after" arm is `expr IS NULL OR expr <op> ?`: an unmeasured row
///   does come after a measured one, in either direction, because nulls are last.
/// * a column that cannot be NULL gets no null arm, which is what keeps the grid's own
///   order able to range-seek on `items_updated_idx` - see the plan test.
///
/// `None` means "this cursor is not a position in this order": the cursor names the
/// order it was read from, and one from a different sort cannot locate a row here, so
/// the caller reads page 1 (#90).
pub fn after_clause(sort: &[Sort], cursor: &PageCursor) -> Option<(String, Vec<Value>)> {
    if cursor.sort != Sort::spec(sort) || cursor.keys.len() != sort.len() {
        return None;
    }
    // A column that cannot be NULL has no unmeasured group, so a cursor saying it does
    // is not a position in this order at all.
    for (i, key) in sort.iter().enumerate() {
        if !key.field.nullable() && cursor.keys[i].is_none() {
            return None;
        }
    }
    // Each arm is built left to right and its parameters are pushed in the same order
    // its `?` marks appear, which is the rule every fragment in this crate follows.
    let equal = |key: &Sort, value: &Option<CursorValue>, params: &mut Vec<Value>| {
        let expr = key.field.expr();
        if !key.field.nullable() {
            let bound = value.as_ref()?;
            params.push(bound.bind());
            return Some(format!("{expr} = ?"));
        }
        match value {
            // Rows in the unmeasured group are tied on this key by definition.
            None => Some(format!("({expr} IS NULL)")),
            Some(v) => {
                params.push(v.bind());
                Some(format!("({expr} IS NOT NULL AND {expr} = ?)"))
            }
        }
    };
    let after = |key: &Sort, value: &CursorValue, params: &mut Vec<Value>| -> String {
        let expr = key.field.expr();
        let op = if key.dir == Dir::Desc { "<" } else { ">" };
        params.push(value.bind());
        if key.field.nullable() {
            format!("({expr} IS NULL OR {expr} {op} ?)")
        } else {
            format!("{expr} {op} ?")
        }
    };

    let mut arms: Vec<String> = Vec::with_capacity(sort.len() + 1);
    let mut params: Vec<Value> = Vec::new();
    for (i, key) in sort.iter().enumerate() {
        let Some(value) = cursor.keys[i].as_ref() else {
            continue;
        };
        let mut parts: Vec<String> = Vec::with_capacity(i + 1);
        for (earlier, earlier_key) in sort.iter().zip(cursor.keys.iter()).take(i) {
            parts.push(equal(earlier, earlier_key, &mut params)?);
        }
        parts.push(after(key, value, &mut params));
        arms.push(format!("({})", parts.join(" AND ")));
    }
    let mut parts: Vec<String> = Vec::with_capacity(sort.len() + 1);
    for (key, key_value) in sort.iter().zip(cursor.keys.iter()) {
        parts.push(equal(key, key_value, &mut params)?);
    }
    parts.push("items.id > ?".to_string());
    params.push(Value::Text(cursor.id.clone()));
    arms.push(format!("({})", parts.join(" AND ")));
    Some((format!(" AND ({})", arms.join(" OR ")), params))
}

/// The order one view runs a plan in. A `sort:` the box typed wins in every view (#90);
/// with none typed, the **view** decides, the same way the view decides which kinds exist
/// (D14): the games grid leads with the newest launch ([`Sort::GAMES`], [`GAMES_ORDER`]) and
/// every other view keeps [`Sort::GRID`] — the clause, the cursor and the statement it builds
/// unchanged, byte for byte, from before this card (#125's ruling).
///
/// Public because the page statement, the cursor riding that page, and the select-all id list
/// all read it. That is the three-readers rule `GRID_ORDER` was written for; the way they
/// drift is one of them asking a different question, so they ask it of this one function.
pub fn view_order(scope: Scope, plan: &Plan) -> Vec<Sort> {
    if plan.sort.is_empty() && scope == Scope::Games {
        Sort::games_grid()
    } else {
        plan.order().to_vec()
    }
}

/// The page statement: the one predicate, then the cursor, then the order, then the
/// limit. Public so `filter_scale_probe` times and explains the string production runs
/// instead of a paraphrase of it - the `OFFSET` variant the probe compares that against
/// is the shape this replaced, and it exists nowhere else in the codebase.
///
/// The order is whatever the plan's `sort:` terms asked for (#90), and the cursor is
/// read against that same order: a cursor from a different sort is ignored, which is
/// the card's "changing the sort resets to page 1". With no `sort:` in the plan the order
/// is the **view's** own ([`view_order`]) — the games grid's newest launch (#125), every
/// other view the newest update it has always had.
pub fn page_statement(
    scope: Scope,
    plan: &Plan,
    after: Option<&PageCursor>,
    limit: i64,
) -> (String, Vec<Value>) {
    let sort = view_order(scope, plan);
    let mut sql = format!("{}{}", page_columns(&sort), planned_where(scope, plan));
    let mut params = plan.params.clone();
    if let Some(cursor) = after {
        if let Some((clause, cursor_params)) = after_clause(&sort, cursor) {
            sql.push_str(&clause);
            params.extend(cursor_params);
        }
    }
    sql.push_str(&Sort::order_clause(&sort));
    sql.push_str(" LIMIT ?");
    params.push(Value::Int(limit));
    (sql, params)
}

/// The order the rows of one gallery stand in (#112): a row that names no page first, then
/// the numbered pages in page order, then the id.
///
/// "Names no page" covers two shapes and both belong at the front. `/g/<gid>/<key>/` is the
/// gallery itself — its stored cover is the site's own cover art and its Sources list names
/// every page — so it is the entry a person means when they click a gallery. A slideshow
/// link whose tail carries no number (`/s/<key>/<gid>`) is the same gallery saying less, and
/// leading with it costs nothing: either way the group is one entry with one cover.
///
/// What the order is for is a gallery nobody clipped the page of: its numbered rows then
/// lead in page order, so the entry is page 1 rather than whichever page happens to carry
/// the newest stamp — which is what the grid's own order would otherwise pick, and is the
/// difference between a gallery tile and a random page of it.
///
/// That is the opposite of the nulls-last rule the *sortable* keys follow (invariant 46),
/// and it has to be: there NULL is "a fact nobody measured", here NULL is "this row is the
/// gallery", which is a measured fact and the leading one. Nothing in the grid sorts by this
/// order — the grid's order is [`view_order`], and `group_page` is not a sortable field — so
/// breaking the rule here costs no cursor anything.
///
/// Spelled once, as a constant, for the same reason [`GRID_ORDER`] is: the window that
/// picks the entry, the count that rides beside it and the test that pins the cover all
/// read this one sentence rather than paraphrasing it three ways.
pub const GROUP_PAGE_ORDER: &str = "items.group_page IS NULL DESC, items.group_page, items.id";

/// The count that rides on a gallery entry (#112): how many of the group's rows name a
/// **page** of that gallery. The gallery's own row is not a page of it, so it is not in
/// the number, and a vault that holds the gallery page alone gets `0` — no count, because
/// nothing about it is a measurement of how much of the gallery was clipped.
const GROUP_PAGES: &str = "SUM(items.group_page IS NOT NULL) OVER (PARTITION BY items.group_key)";

/// The grid page **with the gallery grouping applied** (#112), as a statement, in the same
/// `(sql, params)` shape [`page_statement`] answers so the cursor, the order and the limit
/// code is shared by both.
///
/// One entry per gallery, at the row that gallery's first clipped page is, plus every row
/// that names no gallery at all. Both halves come out of one pass over **the match set**,
/// which is what makes the three rules hold without a second reader to drift:
///
/// * the entry is the group's first page **among the rows the query matches**, so a
///   gallery whose page 1 the query excludes still shows — at the first page it does
///   match, and that row is what the tile's cover and its click are about;
/// * the count on the tile is the same window's [`GROUP_PAGES`], so the number a gallery
///   entry wears is how many of the *matching* rows name a page of it, while
///   [`count_matches`] keeps answering **rows** either way;
/// * the cursor is read outside the window, so the next page continues after the last
///   entry on screen and cannot hand back a second entry for a gallery that already showed
///   on page 1.
///
/// What it costs is the price of those three rules: the window runs over the whole match
/// set rather than the page, so grouping is one pass over the result instead of an
/// early-stopping index walk. The ungrouped path keeps the statement it always had —
/// [`page_statement`] is that path, byte for byte, which is why turning the switch off is
/// today's row set rather than a hope (`grouping_off_shows_the_rows_the_grid_showed_before_grouping`).
///
/// Public for the same reason as [`page_statement`]: a probe or a review that wants to read
/// the SQL the grouped grid runs reads the shipping string, not a paraphrase of it.
pub fn grouped_page_statement(
    scope: Scope,
    plan: &Plan,
    after: Option<&PageCursor>,
    limit: i64,
) -> (String, Vec<Value>) {
    let sort = view_order(scope, plan);
    // The same seven columns, in the same order, so `map_item_summary` and the `_keyN`
    // cursor reads below column 7 are shared with the ungrouped path. The page count is
    // the only addition, and it goes after the key columns for the same reason.
    let mut keys = String::new();
    for (i, s) in sort.iter().enumerate() {
        keys.push_str(&format!(", {} AS _key{i}", s.field.expr()));
    }
    // The derived table is aliased `items`, which is what lets the cursor clause, the
    // `ORDER BY` and the thumbnail `EXISTS` keep their `items.`-qualified spellings: every
    // one of those columns is in `items.*`.
    let mut sql = format!(
        "SELECT id, kind, title, status, version,
                EXISTS (SELECT 1 FROM media m WHERE m.item_id = items.id AND m.kind = 'thumb'),
                updated_at{keys},
                CASE WHEN items.group_key IS NULL THEN NULL ELSE items._pages END
         FROM (SELECT items.*,
                      ROW_NUMBER() OVER (PARTITION BY items.group_key ORDER BY {GROUP_PAGE_ORDER}) AS _rn,
                      {GROUP_PAGES} AS _pages
               FROM items{where}) AS items
         WHERE (items.group_key IS NULL OR items._rn = 1)",
        where = planned_where(scope, plan)
    );
    let mut params = plan.params.clone();
    if let Some(cursor) = after {
        if let Some((clause, cursor_params)) = after_clause(&sort, cursor) {
            sql.push_str(&clause);
            params.extend(cursor_params);
        }
    }
    sql.push_str(&Sort::order_clause(&sort));
    sql.push_str(" LIMIT ?");
    params.push(Value::Int(limit));
    (sql, params)
}

/// The grid, filtered by a parsed query: one page and the paired total.
///
/// `after` is the cursor of the last visible row ([`PageCursor`]); `None` is page
/// one. There is deliberately **no** offset: an offset counts rows that another
/// action may have deleted in the meantime, which is how a paged grid loses rows
/// without ever showing them (measured in the probe, and pinned by the test
/// `a_bulk_delete_cannot_make_a_paged_grid_skip_rows`).
///
/// The count is a separate statement on purpose, and it counts the **whole**
/// result, cursor or no cursor — "N matches · M total" is about the predicate, not
/// about the page. It is also not free, and neither is the page. At 100k items
/// `filter_scale_probe` (TESTING item 46) counts a dense tag in 86 ms and a fact
/// range in 151 ms; the 300-row page is only cheap when the predicate can walk
/// `items_updated_idx` and stop early (3 ms for `size>100mb type:image`), and it is
/// not cheap at all when a tag matches a large share of the library, because SQLite
/// gathers and sorts every matching id in a temporary B-tree before it applies `LIMIT`
/// (`USE TEMP B-TREE FOR ORDER BY`: 196 ms for `big_breasts` at 64 092 matches). Which
/// half is expensive depends on the query, so the caller decides: a keystroke belongs
/// on [`page_items`], and the total belongs on the committed query.
///
/// With no `sort:` typed the order is the view's own ([`view_order`]): the games grid leads
/// with the newest launch (#125, `GAMES_ORDER`), every other view keeps
/// `ORDER BY updated_at DESC, items.id` (`GRID_ORDER`). Either way the id tie-break is not
/// decoration. An
/// importer stamps a dozen items with the same second, and with no tie-break the
/// page-1 and page-2 sorts are independent, which repeats some rows and silently
/// drops others — and a cursor could not be built from a row whose position in the
/// order is not unique.
pub fn search_items(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    limit: i64,
    after: Option<&PageCursor>,
    with_count: bool,
) -> rusqlite::Result<SearchPage> {
    let (items, next_cursor) = page_rows(conn, scope, plan, limit, after)?;
    Ok(SearchPage {
        items,
        total: with_count
            .then(|| count_matches(conn, scope, plan))
            .transpose()?,
        needs_facts: plan.needs_facts() && facts_missing(conn, &plan.unmeasured)?,
        shapes: plan.shapes.iter().map(|note| note.to_string()).collect(),
        next_cursor,
    })
}

/// The grid page with the gallery grouping on (#112): one entry per gallery, and each
/// entry carries the number of pages it stands for.
///
/// **The paired total is the same number either way.** `count_matches` counts rows, and a
/// group is one entry on screen but not one row in the total — that is the card's default,
/// not a ruling, and it is pinned by
/// `a_group_is_one_tile_on_screen_but_never_one_row_in_the_total`. It is also the only
/// reading that keeps the count line honest about the query: the number beside "matches" is
/// what the box selected, and a gallery whose pages the box matched is exactly that many
/// pages. The alternative (counting groups) would make "20 matches" change when a switch
/// moved, which reads as though the switch changed what the query matched.
pub fn search_items_grouped(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    limit: i64,
    after: Option<&PageCursor>,
    with_count: bool,
) -> rusqlite::Result<SearchPage> {
    let (items, next_cursor) = page_rows_grouped(conn, scope, plan, limit, after)?;
    Ok(SearchPage {
        items,
        total: with_count
            .then(|| count_matches(conn, scope, plan))
            .transpose()?,
        needs_facts: plan.needs_facts() && facts_missing(conn, &plan.unmeasured)?,
        shapes: plan.shapes.iter().map(|note| note.to_string()).collect(),
        next_cursor,
    })
}

/// One page of the grid, **without** the paired total or a cursor.
///
/// The same statement, order and cursor rules as [`search_items`]; this is the half
/// a keystroke can afford while the total waits for the query the user commits to.
/// Two functions rather than one flag because the cost is not in the shape of the
/// call, it is in the second statement, which walks the whole result.
pub fn page_items(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    limit: i64,
    after: Option<&PageCursor>,
) -> rusqlite::Result<Vec<ItemSummary>> {
    Ok(page_rows(conn, scope, plan, limit, after)?.0)
}

/// One page plus the cursor for the row it ended on (#90).
///
/// The cursor is read from the same rows the caller is shown, which is the only way
/// "the cursor is rebuilt from the sort key plus id" can be true: the page's own
/// `_keyN` columns are the values SQLite ordered by, so a page two continues where
/// page one stopped whatever the order was - `sort:size`, `sort:status sort:title`, or
/// the default stamp order - without the caller knowing which.
pub fn page_rows(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    limit: i64,
    after: Option<&PageCursor>,
) -> rusqlite::Result<(Vec<ItemSummary>, Option<PageCursor>)> {
    let sort = view_order(scope, plan);
    let spec = Sort::spec(&sort);
    let keys = sort.len();
    let (sql, params) = page_statement(scope, plan, after, limit);
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
    let mut items: Vec<ItemSummary> = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    while let Some(row) = rows.next()? {
        let summary = map_item_summary(row)?;
        let mut values = Vec::with_capacity(keys);
        for i in 0..keys {
            values.push(read_key(row, 7 + i)?);
        }
        cursor = Some(PageCursor {
            sort: spec.clone(),
            keys: values,
            id: summary.id.clone(),
        });
        items.push(summary);
    }
    Ok((items, cursor))
}

/// The same page, with the gallery grouping applied (#112): one entry per gallery instead
/// of one entry per clipped page, each entry carrying the number of pages it stands for.
///
/// It is a **separate function**, not a flag on [`page_rows`], for one reason that matters
/// more than tidiness: the switch's off position then runs the statement this file has
/// always answered, byte for byte. A flag invites the two paths to share a rebuilt
/// statement, and "off means what it meant before" would become a claim about a builder
/// rather than the identity of a function. The test that pins the switch off
/// (`grouping_off_reads_the_rows_the_grid_read_before_grouping`) compares the two functions'
/// id lists, which is only a real check while they are two functions.
///
/// The cursor, the order and the `_keyN` read are the ones above: the cursor for the next
/// page comes from the **entry** the page ended on, so a gallery that showed on page 1 does
/// not show again on page 2.
pub fn page_rows_grouped(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    limit: i64,
    after: Option<&PageCursor>,
) -> rusqlite::Result<(Vec<ItemSummary>, Option<PageCursor>)> {
    let sort = view_order(scope, plan);
    let spec = Sort::spec(&sort);
    let keys = sort.len();
    let (sql, params) = grouped_page_statement(scope, plan, after, limit);
    let mut stmt = conn.prepare_cached(&sql)?;
    let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
    let mut items: Vec<ItemSummary> = Vec::new();
    let mut cursor: Option<PageCursor> = None;
    while let Some(row) = rows.next()? {
        let mut summary = map_item_summary(row)?;
        // The count is the last column, after the key columns, so the cursor read above
        // keeps its `7 + i` indexing either way.
        summary.pages = row.get(7 + keys)?;
        let mut values = Vec::with_capacity(keys);
        for i in 0..keys {
            values.push(read_key(row, 7 + i)?);
        }
        cursor = Some(PageCursor {
            sort: spec.clone(),
            keys: values,
            id: summary.id.clone(),
        });
        items.push(summary);
    }
    Ok((items, cursor))
}

/// How many items the predicate matches across the whole library. With an empty
/// plan it is the view's total, which is the `M` in "N matches · M total".
pub fn count_matches(conn: &Connection, scope: Scope, plan: &Plan) -> rusqlite::Result<i64> {
    let sql = format!("SELECT COUNT(*) FROM items{}", planned_where(scope, plan));
    let mut stmt = conn.prepare_cached(&sql)?;
    stmt.query_row(rusqlite::params_from_iter(plan.params.iter()), |r| r.get(0))
}

/// The numbers autocomplete candidates match **on top of the query already typed** (#110):
/// each token is parsed as its own term, and the whole box is then read as **one grouped
/// statement** — `SUM(CASE WHEN (candidate) THEN 1 ELSE 0 END)` over the same
/// `planned_where` fragments the grid reads. One scan of the base for the box, not one per
/// row: measured on the 100 k fixture, `big_breasts type:` cost 1 087 ms as three separate
/// `count_matches` reads and 592 ms grouped (same fixture, same machine, both runs in
/// `m110-metaprobe*.log`). The number beside a row is the number pressing
/// Enter prints (invariant 27) by construction: Enter runs `WHERE scope AND (base) AND
/// (candidate)` and this runs `CASE WHEN (candidate)` over exactly those rows — the fragment
/// comes from the same parse, so the agreement is built, not promised. It is
/// [`status_counts_matching`]'s shipped pattern, applied to the parser's own fragments.
///
/// * parsing the tokens instead of spelling SQL here is what keeps negation honest:
///   `-type:video` counts the grammar's **contrary measurement**, the same term the box
///   will run, and a hand-written `NOT (…)` here would be a second dialect to drift;
/// * the number is answerable even while a fact is unmeasured, and it is the same number
///   the grid prints: an unmeasured row holds NULL and matches neither end (#111's shape
///   check pinned that). `Plan::unmeasured` is a *static* property of the term — every
///   term over a fact column carries it, probed vault or not — so gating on it would
///   silence every count and say nothing true; the "not measured yet" note belongs to
///   the facts status, not to this number;
/// * a token that does not parse answers `None`, never a number: the suggester owns
///   these words, so an unparsable one is a bug in this file, and the honest symptom of
///   a bug is a missing number, not a wrong one. A term that selects no rows at all
///   (`sort:` — it orders, it does not filter) likewise answers `None`: the whole library
///   would be the number, and that is a number nobody asked for.
pub fn count_candidates(
    conn: &Connection,
    scope: Scope,
    base: &Plan,
    stats: &VaultStats,
    tokens: &[String],
) -> rusqlite::Result<Vec<Option<i64>>> {
    let mut answers: Vec<Option<i64>> = vec![None; tokens.len()];
    let mut cols: Vec<String> = Vec::new();
    let mut slot_of: Vec<usize> = Vec::new();
    // Params follow the order the SQL **text** runs: the candidate fragments sit in the
    // `SELECT` list ahead of the base's `WHERE`, so the binds go in that order too.
    let mut params: Vec<Value> = Vec::new();
    for (slot, token) in tokens.iter().enumerate() {
        let Ok(query) = crate::query::parse(token, scope) else {
            continue;
        };
        let plan = query.plan_with(stats);
        if plan.sql.is_empty() {
            continue;
        }
        cols.push(format!(
            "COALESCE(SUM(CASE WHEN ({}) THEN 1 ELSE 0 END), 0)",
            plan.sql
        ));
        params.extend(plan.params.iter().cloned());
        slot_of.push(slot);
    }
    if cols.is_empty() {
        return Ok(answers);
    }
    let mut where_sql = format!(" WHERE {}", scope_sql(scope));
    if !base.sql.is_empty() {
        where_sql.push_str(&format!(" AND ({})", base.sql));
        params.extend(base.params.iter().cloned());
    }
    let sql = format!("SELECT {} FROM items{where_sql}", cols.join(", "));
    let mut stmt = conn.prepare_cached(&sql)?;
    let sums = stmt.query_row(rusqlite::params_from_iter(params.iter()), |r| {
        (0..cols.len())
            .map(|c| r.get::<_, i64>(c))
            .collect::<Result<Vec<i64>, rusqlite::Error>>()
    })?;
    for (&slot, n) in slot_of.iter().zip(sums) {
        answers[slot] = Some(n);
    }
    Ok(answers)
}

/// Every id the predicate matches, in grid order, with no `LIMIT`: what "select
/// all" has to mean once the grid is a query instead of a capped page (plan §9,
/// rulings C). Same `planned_where` as the page and the count, so the header
/// number, the visible page and a bulk action on the selection are one predicate
/// seen three ways.
pub fn search_item_ids(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
) -> rusqlite::Result<Vec<String>> {
    let sql = format!(
        "SELECT items.id FROM items{}{}",
        planned_where(scope, plan),
        Sort::order_clause(&view_order(scope, plan))
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(plan.params.iter()), |r| {
        r.get::<_, String>(0)
    })?;
    rows.collect()
}

/// The tag cloud **of the current result**. With a query active, a tag that only
/// appears on rows the query excluded is not a suggestion, it is a dead end — the
/// rail used to count the whole library and then show a filtered grid, which is
/// how a chip could produce an empty page. `items` is deliberately left unaliased,
/// because every planned fragment is written against that name.
///
/// Rows are grouped by the **folded** name, because that is what a bare tag term
/// matches: `t.fold = ? OR t.name = ?`. So e-hentai's `female:big_breasts` and
/// another site's `big_breasts` are one row with one count — if they were two
/// rows, a chip for `big_breasts` would promise the count of one spelling and
/// deliver both. The displayed name is the group's **fold** and nothing else: it
/// is the word a bare term selects these rows with, so the count beside it is the
/// count pressing Enter prints (invariant 27). Stripping the leading `ns:` instead
/// — which an earlier version did with `SUBSTR(name, INSTR(name, ':') + 1)` — is
/// only the same word when the prefix is a namespace `tag_ns_fold` knows: for
/// `sub:tag` it shows `tag`, and a term of that name matches no row at all.
/// `ORDER BY c DESC, length(fold_name), fold_name` is a real total order, unlike
/// `c DESC, name` over a grouped fold.
pub fn top_tags_matching(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    limit: i64,
) -> rusqlite::Result<Vec<TagCount>> {
    tags_matching(conn, scope, plan, None, limit)
}

/// The same read with a typed prefix applied **inside the SQL** (#95).
///
///
/// The measured reason this exists: `suggest` used to ask for the top `limit` tags by
/// count and then filter the prefix in memory, so a tag outside those twelve rows could
/// never be offered however exactly it was typed — on one box, `lac` answered with
/// `lactation` and `pai` answered with nothing. With the prefix in the `WHERE`, the
/// `LIMIT` counts the candidates that match what was typed instead of the pool the
/// typing is chosen from.
///
/// Two arms, mirroring what a bare term matches (`t.fold = ? OR t.name = ?`): the
/// folded name is the cross-site union, and the site's own spelling is what a prefix
/// carrying a namespace (`female:big`) or a colon at all (`sub:ta`) names. The name arm
/// appears only once the prefix carries a colon, because every prefix without one is
/// already answered by `fold`. A colon in the typing also decides the word the row shows:
/// the **spelling** that was matched, because that term is what the row's count counts.
/// What the two arms cost on a keystroke is measured, not assumed: see item 62 of
/// `docs/TESTING.md`. The fold arm is capped at [`SUGGEST_FAMILY_CAP`] families, taken in fold
/// order, because an uncapped one was measured at 497 s for one keystroke on a dense base.
///
/// The prefix is escaped, so a tag whose name holds `%` or `_` is a literal the person
/// typed rather than a wildcard over the whole table.
pub fn tags_matching_prefix(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    prefix: &str,
    limit: i64,
) -> rusqlite::Result<Vec<TagCount>> {
    tags_matching(conn, scope, plan, Some(prefix), limit)
}

/// A typed prefix made into a `LIKE` pattern: the three characters that mean something
/// to `LIKE` are escaped, so what the box holds is what the vault must hold, and then one
/// unescaped `%` says "and anything after it". Escaping without appending the wildcard is
/// an equality test wearing a `LIKE`, which is how every prefix answered nothing the
/// first time this ran (`lac` matched only a tag spelled exactly `lac`).
///
/// Public so a measurement can ask how many families a prefix reaches with **the same
/// pattern the read uses** — `fixture_tag_0` is full of `_`, and a pattern that skips the
/// escape measures a different query than the one being timed.
pub fn like_prefix(pattern: &str) -> String {
    let escaped = pattern
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    escaped + "%"
}

/// What one tag read costs on a keystroke is the question #95 has to answer, and the
/// plan SQLite picks for it is the reason. So the statement is built in one place, and
/// `filter_scale_probe` times and explains **this** string rather than a copy of it - the
/// same bargain `planned_where` and `page_statement` make.
pub struct TagRead {
    pub sql: String,
    pub params: Vec<Value>,
    /// Which result column holds the word to show. Both spellings come back because the
    /// typing decides which one this row's count describes.
    pub name_column: usize,
}

/// How many fold families one keystroke of the query box may consider. Measured, not guessed:
/// on the 100k-item fixture a prefix reaching two thousand families, on top of a result that
/// already holds a dense tag, cost **497 s** for one keystroke — the box would hang. The cap
/// bounds the **breadth** of the ranking, never the number beside a row, which is what
/// invariant 27 protects. A prefix matching more families than this ranks the ones it looked at
/// (fold order, so which ones is stable), and nothing in the box claims the list is complete.
pub const SUGGEST_FAMILY_CAP: i64 = 200;

/// Builds the tag read of a result. `prefix` is what the box is typing; `None` reads the
/// whole result, and an empty prefix is the lone `-` still being typed (#89), where every
/// candidate is on offer and no `LIKE` belongs in the statement at all.
///
/// The prefix decides two things at once: which groups answer, and which word a group shows.
/// They cannot be decided apart, because the number beside a row is the number pressing Enter
/// prints (invariant 27) — so the count and the word must belong to the same term.
///
/// * **No colon.** The term the box will run is a bare word, which the grammar matches as
///   `t.fold = ? OR t.name = ?` — the whole fold family. So the filter goes on the *fold*,
///   through a subquery over the tag table, and the group counts **every spelling** it holds:
///   `fem` answers with `big_breasts` and the family's count, because one of that family's
///   spellings is `female:big_breasts`. Filtering the rows instead of the fold would print
///   one site's count beside a word that selects every site's rows. The families considered are
///   capped at [`SUGGEST_FAMILY_CAP`] in fold order, and that is a cost decision, stated here
///   because a partial ranking is a claim about what the list is not.
/// * **A colon.** The term the box will run is that spelling (`female:big_breasts`), which
///   selects only the rows spelled that way. So the filter goes on the *row*, the word is
///   that spelling, and the group is that spelling too.
///
/// One thing this does not close, and does not claim to: a term also matches a **fold** equal
/// to the word it types, so a colon-carrying word spelled both as a name and as another tag's
/// fold (`big:breasts`, and a tag named `female:big:breasts`) can still read one short. No
/// vault measured here spells that, and it is not measured either way.
pub fn tag_read(scope: Scope, plan: &Plan, prefix: Option<&str>, limit: i64) -> TagRead {
    let prefix = prefix.filter(|p| !p.is_empty());
    let colon = prefix.is_some_and(|p| p.contains(':'));
    // Both arms test fold and name, mirroring what a bare term matches: a family answers to a
    // prefix only its site spellings carry, not only to one its folded name starts with.
    //
    // The family arm's subquery is capped, and the cap is measured rather than guessed: on the
    // 100k-item fixture (20 012 tags, 930 162 links) a prefix reaching **10 000** families, typed
    // on top of a query that already holds a dense tag, cost a p50 of **497 s** for one keystroke
    // uncapped, against 9.9 s at this cap (TESTING item 62). The cap bounds the breadth of what a
    // keystroke considers; it never changes the number beside a row, which is what invariant 27 is
    // about.
    let prefix_arm = if prefix.is_none() {
        String::new()
    } else if colon {
        " AND (t.fold LIKE ? ESCAPE '\\' OR t.name LIKE ? ESCAPE '\\')".to_string()
    } else {
        format!(
            " AND t.fold IN (SELECT fold FROM tags \
             WHERE fold LIKE ? ESCAPE '\\' OR name LIKE ? ESCAPE '\\' \
             ORDER BY fold LIMIT {SUGGEST_FAMILY_CAP})"
        )
    };
    // Which rows one group may cover is the other half of the same choice: the group's count
    // has to be the number the completed term prints (invariant 27). A bare term matches a
    // whole fold family, so the family is the group. A colon term matches **one spelling**, so
    // the spelling is the group — `LIKE` answers case-insensitively and the term's `=` does
    // not, so grouping the family here printed one family number beside a word Enter answers
    // for a single spelling (measured: `FEMALE:big_breasts` answered 2 where its own term
    // answers 1).
    let group = if colon {
        "tt.key, t.name"
    } else {
        "tt.key, t.fold"
    };
    let sql = format!(
        "SELECT MIN(t.id) AS id,
                 MIN(t.fold) AS fold_name, MIN(t.name) AS spell_name,
                 MIN(tt.key) AS type_key,
                 count(DISTINCT it.item_id) AS c
         FROM item_tags AS it
         JOIN tags AS t ON t.id = it.tag_id
         JOIN tag_types AS tt ON tt.id = t.type_id
         JOIN items ON items.id = it.item_id
         {}{}
         GROUP BY {group}
         ORDER BY c DESC, length(fold_name), fold_name, spell_name
         LIMIT ?",
        planned_where(scope, plan),
        prefix_arm
    );
    // The plan's own parameters come first: its `?` marks are anonymous and always appear
    // before anything this statement adds — the placeholder-skipping bug `db.rs`'s old
    // list query had.
    let mut params = plan.params.clone();
    if let Some(p) = prefix {
        // Both arms opened two `?` — one per spelling — and both take the same pattern.
        let esc = Value::Text(like_prefix(p));
        params.push(esc.clone());
        params.push(esc);
    }
    params.push(Value::Int(limit));
    // Which spelling the row shows is the other half of the same choice: the family's fold
    // when the typing named only a word, the matched spelling when it carried a colon.
    // Answering `female:big` with `big_breasts` would promise the family's rows while the term
    // selects one spelling of it, which is the dead-end chip this reader exists to avoid.
    TagRead {
        sql,
        params,
        name_column: if colon { 2 } else { 1 },
    }
}

/// The field words the vault's own tags spell (`sub:`, `female:`) that a typed prefix reaches.
/// One statement over `tags`, with no items in it: a field carries **no count**, because the
/// number belonging to a field is the items carrying any tag inside it, which is a second
/// statement over the whole result, and a made-up number is refused by invariant 27. Reading
/// the tag table rather than the current result follows from that: the row claims only that
/// the vault *spells* this field. Only the part before the first colon counts, since that is
/// what a term's field is (#95).
pub fn fields_matching_prefix(
    conn: &Connection,
    prefix: &str,
    limit: i64,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare_cached(
        "SELECT DISTINCT substr(name, 1, instr(name, ':')) AS field
         FROM tags
         WHERE instr(name, ':') > 1
           AND substr(name, 1, instr(name, ':') - 1) LIKE ? ESCAPE '\\'
         ORDER BY field
         LIMIT ?",
    )?;
    let rows = stmt.query_map(params![like_prefix(prefix), limit], |r| {
        r.get::<_, String>(0)
    })?;
    rows.collect()
}

fn tags_matching(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
    prefix: Option<&str>,
    limit: i64,
) -> rusqlite::Result<Vec<TagCount>> {
    let read = tag_read(scope, plan, prefix, limit);
    let mut stmt = conn.prepare_cached(&read.sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(read.params.iter()), |r| {
        Ok(TagCount {
            id: r.get(0)?,
            name: r.get(read.name_column)?,
            type_key: r.get(3)?,
            count: r.get(4)?,
        })
    })?;
    rows.collect()
}

/// The "where is it from" counts, over the current result, for the same reason as
/// the tag cloud. A site badge counted library-wide above a filtered grid is what
/// `source_stats` was: a second copy of the predicate, free to drift from it.
pub fn counts_by_site_matching(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
) -> rusqlite::Result<Vec<SiteCount>> {
    let sql = format!(
        "SELECT s.site, count(DISTINCT s.item_id)
         FROM sources AS s
         JOIN items ON items.id = s.item_id
         {}
         GROUP BY s.site
         ORDER BY count(DISTINCT s.item_id) DESC, s.site",
        planned_where(scope, plan)
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(plan.params.iter()), |r| {
        Ok(SiteCount {
            site: r.get(0)?,
            count: r.get(1)?,
        })
    })?;
    rows.collect()
}

/// The pipeline stages **of the current result**: the same [`planned_where`] the page,
/// the paired total and the id list run, grouped by `items.status`. This replaces
/// `counts_by_status`, which counted the whole library on its own SQL and wore the
/// number as a sidebar badge above a grid that had been filtered by something else —
/// the second copy of one predicate plan §9 names, and the reason a badge could say 12
/// over a grid of 3.
///
/// Status is a partition, not a facet: every item carries exactly one, so the five rows
/// sum to the result. A status outside the five words (the schema does not constrain the
/// column) is a row of its own that no grammar term can name, which is why
/// `status_terms_answer_what_the_old_client_filter_answered` pins both halves. The five
/// known stages are re-emitted with 0 filled in, exactly as `counts_by_status` did — a
/// stage holding nothing reads as a zero, not as a missing word.
pub fn status_counts_matching(
    conn: &Connection,
    scope: Scope,
    plan: &Plan,
) -> rusqlite::Result<Vec<StatusCount>> {
    let sql = format!(
        "SELECT items.status, count(*) FROM items{} GROUP BY items.status",
        planned_where(scope, plan)
    );
    let mut stmt = conn.prepare_cached(&sql)?;
    let rows = stmt.query_map(rusqlite::params_from_iter(plan.params.iter()), |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
    })?;
    let mut map = std::collections::HashMap::new();
    for row in rows {
        let (status, count) = row?;
        map.insert(status, count);
    }
    Ok([
        Status::Seen,
        Status::Tracking,
        Status::Wishlist,
        Status::Downloaded,
        Status::Played,
    ]
    .into_iter()
    .map(|s| StatusCount {
        status: s.as_str(),
        count: map.get(s.as_str()).copied().unwrap_or(0),
    })
    .collect())
}

/// One autocomplete row. `token` is the whole term to insert, `-type:video`
/// including the minus the user already typed, so clicking it replaces the token
/// instead of appending to it. A `field` row is the exception the views honour: it
/// takes no trailing space, because the value still has to be typed after the colon.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Suggestion {
    pub token: String,
    /// `keyword` (a word of the grammar), `value` (a keyword's legal value),
    /// `tag` (a tag in this vault), `site` (a site this vault has seen), `field` (a
    /// `ns:` a tag in this vault is spelled with, offered before the value is typed),
    /// `computed` (#110's named comparison bands — whole predicates of a measured fact,
    /// offered before any value is typed).
    pub kind: &'static str,
    /// Items this candidate matches **on top of the query already typed** — plan
    /// §5's "counts scoped to the query minus the token being typed". `None` means
    /// the candidate is grammar, not a fact about this vault, and there is no
    /// honest number to show for it.
    pub count: Option<i64>,
}

/// The candidate list under the query box. One call, bounded reads, no loop over
/// candidates: each pool is a `LIMIT`ed `ORDER BY count DESC` read, and the typed prefix
/// is part of that statement rather than a filter over its rows — so the limit counts
/// the candidates that match what was typed (#95: filtering the pool in memory meant a
/// tag outside the twelve most common could never be offered, and `pai` answered nothing
/// one keystroke after `lac` answered `lactation 90`).
///
/// A candidate that would leave the result **empty** is dropped, because that is
/// the dead-end chip the old rails were known for; a candidate with no count
/// (`None`) is grammar and stays, since "this vault has nothing with that fact
/// yet" is no reason to hide the word `stored:`.
///
/// The counts come from the same SQL the query itself would run
/// ([`counts_by_site_matching`] for `source:`, [`status_counts_matching`] for
/// `status:`, [`tags_matching_prefix`] for `ext:` and for a bare word), so the number
/// beside a row is the number pressing Enter would print. #110's rows — the closed
/// values of `type:`/`has:`/`stored:` and the bands of `size:`/`length:`/`width:` — are
/// counted by [`count_candidates`], which parses each candidate as its own term and runs
/// the whole box against the query already typed **in one grouped statement**: the
/// agreement is built, not
/// promised. `tag:` is not completed: the
/// bare-word read returns the **folded** family name (`big_breasts` for
/// `female:big_breasts`), while `tag:` matches the site's own spelling exactly, so
/// completing `tag:bi` from that read would offer a word that selects nothing. `sub:ta`
/// and every other colon-carrying prefix are answered by the bare-word path, because the
/// grammar reads such a token as a tag name, not as a keyword.
///
/// A colon the vault spells gets its own row before the tags: typing `sub` where some tag
/// starts `sub:` offers the field word `sub:` with no count, because the typing has named
/// a field and the value has not been typed yet (#95). The box contract that goes with it
/// belongs to the views: a `field` candidate is **not** followed by a space, so the next
/// keystroke continues the same token and the value completes from there. Every other kind
/// completes the token and closes it.
pub fn suggest(
    conn: &Connection,
    scope: Scope,
    ctx: &SuggestCtx,
    limit: i64,
) -> rusqlite::Result<Vec<Suggestion>> {
    let minus = if ctx.negated { "-" } else { "" };
    // The pool is measured against the query *without* the token being typed, so
    // `source:ehentai bi` still offers `big_breasts`. Shaped like every other query, for
    // the same reason: this statement runs on every keystroke, and a base query holding a
    // tag a quarter of the library carries is 148 ms in the semi-join and 15 ms as a probe.
    // One `VaultStats` for the whole call: it is lazy and memoized, and every candidate
    // counted below plans against the same numbers the base did (#110).
    let stats = VaultStats::new(conn);
    let base = ctx.base.plan_with(&stats);
    let typed = ctx.value.to_lowercase();
    let completes = |name: &str| name.to_lowercase().starts_with(&typed);
    let mut rows: Vec<Suggestion> = Vec::new();

    if let Some(key) = ctx.keyword {
        // A keyword's closed values: the grammar owns these, so they are offered
        // even in a vault where they currently match nothing. `status:` is the
        // exception below — the only closed vocabulary that is also a column, so its
        // arm offers the same five words *with* the count the current query answers,
        // and emitting them twice would be two autocomplete rows per stage.
        if key != "status" {
            // #110: the three closed keywords whose values **are** facts about this
            // vault get the number the fact answers — the whole box in ONE grouped
            // read over the fragments the grid runs (see `count_candidates`), so the
            // number beside a row is the number Enter prints. `sort:` and any other
            // grammar value keep no number: there is no fact to ask, and a made-up one
            // is refused (invariant 27). A fact that answers *none* here is the
            // dead-end chip the old rails were known for, so the row goes; a fact
            // nobody measured stays, because "not yet" is not "nothing".
            let fact_key = matches!(key, "type" | "has" | "stored");
            let mut values: Vec<String> = Vec::new();
            for value in closed_values(key) {
                // The words this view cannot order by: `sort:status`, because a media item
                // has no pipeline stage (D14), and `sort:launched`, because nothing but a
                // game is ever spawned (#125). The parser refuses both in the media box, so
                // the dropdown must not offer them — and both sides read the same list
                // ([`GAMES_ONLY_SORT_FIELDS`]) rather than each keeping its own.
                if key == "sort" && scope == Scope::Media && GAMES_ONLY_SORT_FIELDS.contains(value)
                {
                    continue;
                }
                if completes(value) {
                    values.push(format!("{minus}{key}:{value}"));
                }
            }
            let counts = if fact_key {
                count_candidates(conn, scope, &base, &stats, &values)?
            } else {
                vec![None; values.len()]
            };
            for (token, count) in values.into_iter().zip(counts) {
                if count == Some(0) {
                    continue;
                }
                rows.push(Suggestion {
                    token,
                    kind: "value",
                    count,
                });
            }
        }
        // A keyword whose vocabulary is the vault's.
        match key {
            "source" => {
                for site in counts_by_site_matching(conn, scope, &base)? {
                    if completes(&site.site) && site.count > 0 {
                        rows.push(Suggestion {
                            token: format!("{minus}source:{}", site.site),
                            kind: "site",
                            count: Some(site.count),
                        });
                    }
                }
            }
            "ext" => {
                for tag in tags_matching_prefix(conn, scope, &base, &typed, limit)? {
                    if tag.type_key != "extension" || tag.count == 0 {
                        continue;
                    }
                    rows.push(Suggestion {
                        token: format!("{minus}ext:{}", tag.name),
                        kind: "tag",
                        count: Some(tag.count),
                    });
                }
            }
            // `status:` is a column, so the five stages can be counted honestly over
            // the query minus the token being typed — one grouped statement, the same
            // planned_where the grid runs. This is where the games pipeline rails'
            // numbers went: still visible while typing, with no second copy of the
            // predicate.
            "status" => {
                for c in status_counts_matching(conn, scope, &base)? {
                    if completes(c.status) {
                        rows.push(Suggestion {
                            token: format!("{minus}{key}:{}", c.status),
                            kind: "value",
                            count: Some(c.count),
                        });
                    }
                }
            }
            // #110: the numeric keywords the box can **band**. The bands are whole
            // predicates named once in `query::computed_bands`, offered only while the
            // value is still untyped: `size:>1` keeps the digits the person typed, and
            // #76's ruling stands — once a number has started, nothing completes it.
            "size" | "length" | "width" if typed.is_empty() => {
                let tokens: Vec<String> = computed_bands(key, scope)
                    .iter()
                    .map(|band| format!("{minus}{key}:{band}"))
                    .collect();
                let counts = count_candidates(conn, scope, &base, &stats, &tokens)?;
                for (token, count) in tokens.into_iter().zip(counts) {
                    if count == Some(0) {
                        continue;
                    }
                    rows.push(Suggestion {
                        token,
                        kind: "computed",
                        count,
                    });
                }
            }
            // `rating:`, `added:`, `circle:` … have no enumerable value set, and
            // inventing one is not on the table (invariant 27).
            _ => {}
        }
        return Ok(rows);
    }

    // No keyword yet: the grammar's own words.
    let mut offered: Vec<String> = Vec::new();
    for key in keywords(scope) {
        if completes(key) {
            let token = format!("{minus}{key}:");
            offered.push(token.clone());
            rows.push(Suggestion {
                token,
                kind: "keyword",
                count: None,
            });
        }
    }
    let tags = tags_matching_prefix(conn, scope, &base, &typed, limit)?;
    // A **field** word the vault spells (#95): `sub` with no colon typed names a field the
    // moment any tag here starts `sub:`, and the operator has to see that before typing the
    // rest. It carries no count, and it is read from the tag table rather than the current
    // result, because the row claims only that the vault spells the field. It appears only
    // once the typing has started — with nothing typed no field is being named, and listing
    // every field the vault happens to spell is noise, not a completion.
    if !typed.is_empty() && !typed.contains(':') {
        for field in fields_matching_prefix(conn, &typed, limit)? {
            let token = format!("{minus}{field}");
            if offered.contains(&token) {
                continue;
            }
            offered.push(token.clone());
            rows.push(Suggestion {
                token,
                kind: "field",
                count: None,
            });
        }
    }
    // No second prefix check on the rows here on purpose: the statement already applied
    // one, and a second rule written in Rust would be a second case-folding to keep in
    // step with the first — the drift between the two is what made a prefix answer
    // nothing (#95).
    for tag in tags {
        if tag.count == 0 {
            continue;
        }
        let token = format!("{minus}{}", tag.name);
        if offered.contains(&token) {
            // The same word under two tag types: each group counted only its own rows while
            // the term selects both groups, so neither number is the one Enter prints. The
            // word still completes; the number is what cannot be said honestly (#95).
            if let Some(row) = rows.iter_mut().find(|r| r.token == token) {
                row.count = None;
            }
            continue;
        }
        offered.push(token.clone());
        rows.push(Suggestion {
            token,
            kind: "tag",
            count: Some(tag.count),
        });
    }
    Ok(rows)
}

/// The editor's whole write, in one statement: the arguments **are** the editor's
/// fields, so bundling them into a struct would only add a second shape to keep in
/// step with the wire. Hence the allow rather than a refactor.
#[allow(clippy::too_many_arguments)]
pub fn update_item(
    conn: &Connection,
    id: &str,
    title: &str,
    circle: Option<&str>,
    status: Status,
    version: Option<&str>,
    notes: Option<&str>,
    updated_at: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE items
         SET title = ?2, circle = ?3, status = ?4, version = ?5,
             notes = IFNULL(?6, notes), updated_at = ?7
         WHERE id = ?1",
        params![
            id,
            title,
            circle,
            status.as_str(),
            version,
            notes,
            updated_at
        ],
    )?;
    Ok(())
}

/// Delete item + cascading sources/tags/media (FK cascade is on).
pub fn delete_item(conn: &Connection, id: &str) -> rusqlite::Result<()> {
    // #75: the names first, while the rows still say them. The cascade takes a
    // file-class row's `path` with the row, and after that nothing in the vault says
    // the file in the user's folder ever existed. Asked here rather than at the call
    // sites because this is the one path every delete goes through — a rule a caller
    // has to remember is a rule that gets forgotten.
    let paths = crate::media::paths_for_items(conn, &[id.to_string()]);
    conn.execute("DELETE FROM items WHERE id = ?1", params![id])?;
    // pair_dismissals has no FK (a row names *two* items, not one), so clean it
    // by hand: an entry that no longer exists must not leave a pair permanently
    // un-suggestable.
    conn.execute(
        "DELETE FROM pair_dismissals WHERE a_id = ?1 OR b_id = ?1",
        params![id],
    )?;
    for rel in paths {
        crate::media::release_if_last(conn, &rel);
    }
    Ok(())
}

// ---------- sources ----------

pub fn source_exists(conn: &Connection, site: &str, url: &str) -> bool {
    conn.query_row(
        "SELECT 1 FROM sources WHERE site = ?1 AND url = ?2",
        params![site, url],
        |_| Ok(()),
    )
    .is_ok()
}

/// Which item already tracks this exact url on this site (dedup guard for
/// clipping/importing: re-adding the same link must not fork a new item).
pub fn source_item_id(conn: &Connection, site: &str, url: &str) -> Option<String> {
    conn.query_row(
        "SELECT item_id FROM sources WHERE site = ?1 AND url = ?2",
        params![site, url],
        |r| r.get(0),
    )
    .ok()
}

/// Returns true if a new source row was created (false = already tracked).
pub fn insert_source(
    conn: &Connection,
    item_id: &str,
    site: &str,
    url: &str,
    source_id: Option<&str>,
    fetched_at: Option<&str>,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "INSERT OR IGNORE INTO sources (item_id, site, url, source_id, fetched_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![item_id, site, url, source_id, fetched_at],
    )?;
    Ok(n > 0)
}

/// Bump an item's updated_at without touching anything else (#17: linking a
/// freshly extracted folder reorders the library).
pub fn touch_item(conn: &Connection, id: &str, updated_at: &str) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE items SET updated_at = ?2 WHERE id = ?1",
        params![id, updated_at],
    )?;
    Ok(n > 0)
}

/// Detach one source link from an item (source row id, from ItemDetail.sources).
pub fn delete_source(conn: &Connection, item_id: &str, source_id: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "DELETE FROM sources WHERE id = ?1 AND item_id = ?2",
        params![source_id, item_id],
    )?;
    Ok(n > 0)
}

// ---------- candidate images on a source page (#53) ----------

/// One image a source page listed, stored or not. The page's attachment list is
/// what a re-fetch would otherwise lose (threads renumber, galleries get
/// trimmed), and `stored_at` records whether we ever pulled the bytes.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceImage {
    pub url: String,
    /// only known after a fetch sniffs the bytes, so a plain candidate has none
    pub mime: Option<String>,
    /// when this url was first seen; a re-fetch never rewrites it, because the
    /// row for a known url is never touched
    pub found_at: i64,
    /// set once the bytes are in `media`; None = still only a candidate
    pub stored_at: Option<i64>,
}

const SOURCE_IMAGE_COLS: &str = "url, mime, found_at, stored_at";

/// Remember the image urls a page offered. UNIQUE (item_id, url) makes this
/// idempotent, which is the whole point: re-fetching a thread lists the same
/// attachments again and again, and that must not grow the vault. Returns how
/// many rows were new, so the caller can report "12 new images" honestly.
pub fn remember_source_images(
    conn: &Connection,
    item_id: &str,
    urls: &[String],
    found_at: i64,
) -> usize {
    let mut added = 0;
    for url in urls {
        // OR IGNORE is the point: a page that lists one image twice, and the
        // same page re-fetched next week, both stay one row.
        let n = conn.execute(
            "INSERT OR IGNORE INTO source_images (item_id, url, found_at)
             VALUES (?1, ?2, ?3)",
            params![item_id, url, found_at],
        );
        added += n.unwrap_or(0);
    }
    added
}

/// The item's candidates, oldest sighting first - the order the page showed
/// them, which is how the reader expects the gallery to read.
pub fn source_images_for(conn: &Connection, item_id: &str) -> Vec<SourceImage> {
    let mut stmt = match conn.prepare(&format!(
        "SELECT {SOURCE_IMAGE_COLS} FROM source_images WHERE item_id = ?1 ORDER BY id",
    )) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let mut out = Vec::new();
    if let Ok(rows) = stmt.query_map(params![item_id], |r| {
        Ok(SourceImage {
            url: r.get(0)?,
            mime: r.get(1)?,
            found_at: r.get(2)?,
            stored_at: r.get(3)?,
        })
    }) {
        for row in rows.flatten() {
            out.push(row);
        }
    }
    out
}

/// Mark one candidate as stored (its bytes are in `media` now). False when the
/// url is not one of this item's candidates: the caller invented a link the
/// page never listed, and that should be visible instead of silent.
pub fn mark_source_image_stored(
    conn: &Connection,
    item_id: &str,
    url: &str,
    stored_at: i64,
) -> bool {
    let n = conn.execute(
        "UPDATE source_images SET stored_at = ?3 WHERE item_id = ?1 AND url = ?2",
        params![item_id, url, stored_at],
    );
    n.unwrap_or(0) > 0
}

// ---------- mods / tools (#25, D10) ----------

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModRow {
    pub id: i64,
    pub name: String,
    /// launch recipe: "mtool" | "cheat" | "other"; "dll" = deployable mod
    pub kind: String,
    /// the tool's .exe (or mod zip/folder) on disk — plain path, not a URL
    pub path: String,
    /// extra arguments recorded with the recipe (empty = none)
    pub args: String,
    pub created_at: String,
    /// "linked" (recipe only) or "applied" (files deployed, backups exist)
    pub status: String,
    /// JSON manifest of deployed files when status = applied
    #[serde(rename = "manifest")]
    pub manifest: Option<String>,
}

const MOD_COLS: &str = "id, name, kind, path, args, created_at, status, manifest";

fn row_to_mod(r: &rusqlite::Row) -> rusqlite::Result<ModRow> {
    Ok(ModRow {
        id: r.get(0)?,
        name: r.get(1)?,
        kind: r.get(2)?,
        path: r.get(3)?,
        args: r.get(4)?,
        created_at: r.get(5)?,
        status: r.get(6)?,
        manifest: r.get(7)?,
    })
}

pub fn list_mods(conn: &Connection, item_id: &str) -> rusqlite::Result<Vec<ModRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {MOD_COLS} FROM mods WHERE item_id = ?1 ORDER BY created_at, id",
    ))?;
    let rows = stmt.query_map(params![item_id], row_to_mod)?;
    rows.collect()
}

pub fn get_mod(conn: &Connection, item_id: &str, mod_id: i64) -> rusqlite::Result<Option<ModRow>> {
    Ok(conn
        .query_row(
            &format!("SELECT {MOD_COLS} FROM mods WHERE id = ?1 AND item_id = ?2",),
            params![mod_id, item_id],
            row_to_mod,
        )
        .ok())
}

pub fn add_mod(
    conn: &Connection,
    item_id: &str,
    name: &str,
    kind: &str,
    path: &str,
    args: &str,
    created_at: &str,
) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO mods (item_id, name, kind, path, args, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![item_id, name, kind, path, args, created_at],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn delete_mod(conn: &Connection, item_id: &str, mod_id: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "DELETE FROM mods WHERE id = ?1 AND item_id = ?2",
        params![mod_id, item_id],
    )?;
    Ok(n > 0)
}

/// Record a deploy/revert transition (#25 increment 2). `manifest` is the
/// JSON file list when applied, None when back to linked.
pub fn set_mod_status(
    conn: &Connection,
    item_id: &str,
    mod_id: i64,
    status: &str,
    manifest: Option<&str>,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE mods SET status = ?3, manifest = ?4 WHERE id = ?1 AND item_id = ?2",
        params![mod_id, item_id, status, manifest],
    )?;
    Ok(n > 0)
}

/// Does this game carry mods right now? (#25 update-clobber guard: a version
/// bump on a modded game deserves the "update wipes mods" warning.)
pub fn has_mods(conn: &Connection, item_id: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT 1 FROM mods WHERE item_id = ?1 LIMIT 1",
        params![item_id],
        |_| Ok(()),
    )
    .optional()
    .map(|o| o.is_some())
}

// ---------- tags ----------

pub const TYPE_USER_STATUS: i64 = 1;
pub const TYPE_SITE_FLAG: i64 = 2;
pub const TYPE_CONTENT: i64 = 3;
/// v10 (76-rulings A): what the file calls itself — `mp4`, `gif`, `png`… Taken
/// from the source that names a file, never from the bytes: `type:` is what
/// GoonFlow computed from the bytes, `ext:` is the file's own claim, and the two
/// are allowed to disagree honestly (a `.jpg` link that serves AVIF is both).
pub const TYPE_EXTENSION: i64 = 4;

/// Find or make the row for *(site, name)*. `site` is the site that spells the
/// name — `''` for a tag the user typed or one of unknown provenance, because
/// invariant 21 forbids inventing provenance the app never recorded.
pub fn tag_get_or_create_site(
    conn: &Connection,
    site: &str,
    name: &str,
    type_id: i64,
) -> rusqlite::Result<i64> {
    let (ns, fold) = tag_ns_fold(name);
    conn.execute(
        "INSERT OR IGNORE INTO tags (site, ns, name, fold, type_id) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![site, ns, name, fold, type_id],
    )?;
    conn.query_row(
        "SELECT id FROM tags WHERE site = ?1 AND name = ?2",
        params![site, name],
        |r| r.get(0),
    )
}

pub fn tag_get_or_create(conn: &Connection, name: &str, type_id: i64) -> rusqlite::Result<i64> {
    tag_get_or_create_site(conn, "", name, type_id)
}

/// Record what the file calls itself (76-rulings A). `url_or_path` is any string
/// that ends in the file's own name — a `sources.url`, a `file:///` path — and
/// the extension is stored as an `extension` tag, lowercased, on its own. A name
/// with no usable extension returns Ok(None) rather than inventing one.
pub fn set_item_extension_tag(
    conn: &Connection,
    item_id: &str,
    url_or_path: &str,
) -> rusqlite::Result<Option<i64>> {
    let Some(ext) = extension_of(url_or_path) else {
        return Ok(None);
    };
    let id = tag_get_or_create_site(conn, "", &ext, TYPE_EXTENSION)?;
    link_item_tag(conn, item_id, id)?;
    Ok(Some(id))
}

/// Does this item already carry an `extension` tag? The facts job asks before it
/// tags anything, so a job that re-walks the library cannot report an item it tagged
/// last time as a fresh answer — the counts in its report have to mean "new work".
pub fn has_extension_tag(conn: &Connection, item_id: &str) -> rusqlite::Result<bool> {
    match conn.query_row(
        "SELECT 1 FROM item_tags AS it
         JOIN tags AS t ON t.id = it.tag_id
         JOIN tag_types AS tt ON tt.id = t.type_id
         WHERE it.item_id = ?1 AND tt.key = 'extension' LIMIT 1",
        params![item_id],
        |_| Ok(true),
    ) {
        Ok(found) => Ok(found),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(false),
        Err(e) => Err(e),
    }
}

/// The extension a path or url calls its file: lowercased, alnum only, 1..8
/// characters, query string and fragment stripped. `…/1743761874698456.jpg?x=1`
/// becomes `jpg`; a site page url (`/g/1234/`) or a bare host yields None.
pub fn extension_of(url_or_path: &str) -> Option<String> {
    let path = url_or_path
        .split(['?', '#'])
        .next()
        .unwrap_or(url_or_path)
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("");
    let (_, ext) = path.rsplit_once('.')?;
    let ext = ext.trim().to_ascii_lowercase();
    if ext.is_empty()
        || ext.len() > 8
        || !ext
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    {
        return None;
    }
    Some(ext)
}

pub fn link_item_tag(conn: &Connection, item_id: &str, tag_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO item_tags (item_id, tag_id) VALUES (?1, ?2)",
        params![item_id, tag_id],
    )?;
    Ok(())
}

/// Set the item's user_status tag (complete/dnf/replay/...) — at most one.
pub fn set_user_status_tag(
    conn: &Connection,
    item_id: &str,
    tag_name: Option<&str>,
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM item_tags
         WHERE item_id = ?1 AND tag_id IN (SELECT id FROM tags WHERE type_id = ?2)",
        params![item_id, TYPE_USER_STATUS],
    )?;
    if let Some(name) = tag_name {
        let id = tag_get_or_create(conn, name, TYPE_USER_STATUS)?;
        link_item_tag(conn, item_id, id)?;
    }
    Ok(())
}

// ---------- tags: read + write side (M1 tag grid) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagOnItem {
    pub id: i64,
    pub name: String,
    pub type_key: String,
}

pub fn tags_for_item(conn: &Connection, item_id: &str) -> rusqlite::Result<Vec<TagOnItem>> {
    let mut stmt = conn.prepare(
        "SELECT t.id, t.name, tt.key FROM item_tags it
         JOIN tags t ON t.id = it.tag_id
         JOIN tag_types tt ON tt.id = t.type_id
         WHERE it.item_id = ?1
         ORDER BY tt.priority DESC, t.name",
    )?;
    let rows = stmt.query_map(params![item_id], |r| {
        Ok(TagOnItem {
            id: r.get(0)?,
            name: r.get(1)?,
            type_key: r.get(2)?,
        })
    })?;
    rows.collect()
}

pub fn add_item_tag(
    conn: &Connection,
    item_id: &str,
    name: &str,
    type_id: i64,
) -> rusqlite::Result<i64> {
    let id = tag_get_or_create(conn, name, type_id)?;
    link_item_tag(conn, item_id, id)?;
    Ok(id)
}

pub fn remove_item_tag(conn: &Connection, item_id: &str, tag_id: i64) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM item_tags WHERE item_id = ?1 AND tag_id = ?2",
        params![item_id, tag_id],
    )?;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TagCount {
    pub id: i64,
    pub name: String,
    pub type_key: String,
    pub count: i64,
}

// #76 ruling 1: `top_tags` (the unscoped tag cloud for a view) is gone. Its last
// caller was the games tag cloud that stage S6 deleted; the tag rows the filter box
// offers come from [`top_tags_matching`], which counts the *current result set*
// rather than the whole library, and a second top-tags function that ignored the
// query would be exactly the kind of number invariant 27 says not to print.

// ---------- item detail (editor / viewer) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceRow {
    pub id: i64,
    pub site: String,
    pub url: String,
    pub source_id: Option<String>,
    pub fetched_at: Option<String>,
    pub dead: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ItemDetail {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub original_title: Option<String>,
    pub circle: Option<String>,
    pub status: String,
    pub version: Option<String>,
    pub notes: String,
    /// #18: optional per-game launcher override (absolute path to the .exe
    /// to start). Empty/None = auto-detect from the engine layout.
    pub launch_path: Option<String>,
    /// #125: the whole second this app last spawned this game. `None` is **never launched
    /// from here** — the app records only its own spawn (see [`mark_launched`]), so a game
    /// started by hand outside it stays `None`, and that is the truth rather than a gap.
    pub last_launched: Option<i64>,
    pub created_at: String,
    pub updated_at: String,
    pub has_thumb: bool,
    pub sources: Vec<SourceRow>,
    pub tags: Vec<TagOnItem>,
}

pub fn get_item(conn: &Connection, id: &str) -> rusqlite::Result<Option<ItemDetail>> {
    let mut stmt = conn.prepare(
        "SELECT id, kind, title, original_title, circle, status, version, notes,
                launch_path,
                created_at, updated_at,
                EXISTS (SELECT 1 FROM media m WHERE m.item_id = items.id AND m.kind = 'thumb'),
                last_launched
         FROM items WHERE id = ?1",
    )?;
    let Some(base) = stmt
        .query_row(params![id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, Option<String>>(6)?,
                r.get::<_, String>(7)?,
                r.get::<_, Option<String>>(8)?,
                r.get::<_, String>(9)?,
                r.get::<_, String>(10)?,
                r.get::<_, bool>(11)?,
                r.get::<_, Option<i64>>(12)?,
            ))
        })
        .ok()
    else {
        return Ok(None);
    };
    let mut sstmt = conn.prepare(
        "SELECT id, site, url, source_id, fetched_at, dead FROM sources WHERE item_id = ?1 ORDER BY site",
    )?;
    let sources = sstmt
        .query_map(params![id], |r| {
            Ok(SourceRow {
                id: r.get(0)?,
                site: r.get(1)?,
                url: r.get(2)?,
                source_id: r.get(3)?,
                fetched_at: r.get(4)?,
                dead: r.get(5)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(ItemDetail {
        id: base.0,
        kind: base.1,
        title: base.2,
        original_title: base.3,
        circle: base.4,
        status: base.5,
        version: base.6,
        notes: base.7,
        launch_path: base.8,
        created_at: base.9,
        updated_at: base.10,
        has_thumb: base.11,
        last_launched: base.12,
        sources,
        tags: tags_for_item(conn, id)?,
    }))
}

/// #18: set/clear the per-game launcher override.
pub fn set_launch_path(
    conn: &Connection,
    id: &str,
    path: Option<&str>,
    updated_at: &str,
) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE items SET launch_path = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, path, updated_at],
    )?;
    Ok(n > 0)
}

/// #125: record that this app has just spawned this game. One INTEGER of whole seconds, and
/// nothing else.
///
/// Three of these are decisions, not details — all of them the ruling of 2026-12-31:
///
/// | rule | how the code says it |
/// | --- | --- |
/// | the app's own spawn, and nothing else | the only caller is the launch command. A game started by hand in Explorer is not recorded, so the column reads *never launched from here* instead of guessing at launches the app cannot see. A mod or tool launch (`mods.rs`) is not a game launch and does not stamp |
/// | a launch whose process died at once counts | the caller stamps the moment `spawn()` returns, before anything could look at the child, and `launcher.rs`'s own test spawns a process that exits on its own to show the stamp still lands |
/// | `updated_at` does **not** move | a launch is not an edit. Stamping it would make every view that orders or filters by `updated` jump on a launch, and `sort:updated` and the `updated:` predicate would start reporting openings as edits — one fact, one meaning (invariant 27) |
///
/// Answers `false` for an id with no row: a game deleted between resolving its launch plan and
/// starting it has nothing to record, and the caller has no use for the difference.
pub fn mark_launched(conn: &Connection, id: &str, at: i64) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE items SET last_launched = ?2 WHERE id = ?1",
        params![id, at],
    )?;
    Ok(n > 0)
}

// ---------- match suggestions (#14) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SuggestionRow {
    pub item_id: String,
    pub item_title: String,
    pub site: String,
    pub url: String,
    pub title: String,
    pub confidence: f64,
    pub found_at: String,
}

/// Store/replace one proposed online match for an item.
pub fn put_suggestion(
    conn: &Connection,
    item_id: &str,
    site: &str,
    url: &str,
    title: &str,
    confidence: f64,
    found_at: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT OR REPLACE INTO match_suggestions (item_id, site, url, title, confidence, found_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![item_id, site, url, title, confidence, found_at],
    )?;
    Ok(())
}

/// Drop all suggestions for an item (re-scan or after attaching).
pub fn clear_suggestions(conn: &Connection, item_id: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM match_suggestions WHERE item_id = ?1",
        params![item_id],
    )?;
    Ok(())
}

pub fn delete_suggestion(
    conn: &Connection,
    item_id: &str,
    site: &str,
    url: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM match_suggestions WHERE item_id = ?1 AND site = ?2 AND url = ?3",
        params![item_id, site, url],
    )?;
    Ok(())
}

fn suggestion_from_row(r: &rusqlite::Row) -> rusqlite::Result<SuggestionRow> {
    Ok(SuggestionRow {
        item_id: r.get(0)?,
        item_title: r.get(1)?,
        site: r.get(2)?,
        url: r.get(3)?,
        title: r.get(4)?,
        confidence: r.get(5)?,
        found_at: r.get(6)?,
    })
}

const SUGGEST_SELECT: &str =
    "SELECT s.item_id, i.title, s.site, s.url, s.title, s.confidence, s.found_at \
     FROM match_suggestions s JOIN items i ON i.id = s.item_id ";

pub fn list_suggestions(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<SuggestionRow>> {
    let mut stmt = conn.prepare(&format!(
        "{SUGGEST_SELECT} ORDER BY s.confidence DESC LIMIT ?1"
    ))?;
    let rows = stmt.query_map(params![limit], suggestion_from_row)?;
    rows.collect()
}

pub fn suggestions_for_item(
    conn: &Connection,
    item_id: &str,
) -> rusqlite::Result<Vec<SuggestionRow>> {
    let mut stmt = conn.prepare(&format!(
        "{SUGGEST_SELECT} WHERE s.item_id = ?1 ORDER BY s.confidence DESC"
    ))?;
    let rows = stmt.query_map(params![item_id], suggestion_from_row)?;
    rows.collect()
}

/// Games tracked only by a local file source — the candidates for online
/// matching (#14). Returns (id, title).
pub fn games_needing_match(conn: &Connection) -> rusqlite::Result<Vec<(String, String)>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.title FROM items i
         WHERE i.kind = 'game'
           AND EXISTS (SELECT 1 FROM sources s WHERE s.item_id = i.id AND s.site = 'local')
           AND NOT EXISTS (SELECT 1 FROM sources s WHERE s.item_id = i.id AND s.site <> 'local')
         ORDER BY i.updated_at DESC",
    )?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    rows.collect()
}

pub fn set_item_version(
    conn: &Connection,
    id: &str,
    version: &str,
    updated_at: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE items SET version = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, version, updated_at],
    )?;
    Ok(())
}

// ---------- site settings (M2: enable/disable, cookies, rate) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteSetting {
    pub site: String,
    pub enabled: bool,
    pub cookie_set: bool,
    pub rate_ms: i64,
}

pub fn get_site_settings(conn: &Connection) -> rusqlite::Result<Vec<SiteSetting>> {
    let mut stmt = conn
        .prepare("SELECT site, enabled, cookie <> '', rate_ms FROM site_settings ORDER BY site")?;
    let rows = stmt.query_map([], |r| {
        Ok(SiteSetting {
            site: r.get(0)?,
            enabled: r.get(1)?,
            cookie_set: r.get(2)?,
            rate_ms: r.get(3)?,
        })
    })?;
    rows.collect()
}

pub fn set_site_setting(
    conn: &Connection,
    site: &str,
    enabled: Option<bool>,
    cookie: Option<&str>,
    rate_ms: Option<i64>,
    default_rate_ms: i64,
) -> rusqlite::Result<()> {
    // #28: the *insert* branch (first touch of a site, e.g. just enabling it)
    // must seed the site's real default — hardcoding 700 clobbered e-hentai's
    // 10500, danbooru's 1200, etc. The update branch still keeps whatever is
    // stored when a field is absent from this call.
    conn.execute(
        "INSERT INTO site_settings (site, enabled, cookie, rate_ms)
         VALUES (?1, IFNULL(?2,1), IFNULL(?3,''), IFNULL(?4,?5))
         ON CONFLICT(site) DO UPDATE SET
           enabled  = IFNULL(?2, enabled),
           cookie   = IFNULL(?3, cookie),
           rate_ms  = IFNULL(?4, rate_ms)",
        params![
            site,
            enabled.map(|e| e as i64),
            cookie,
            rate_ms,
            default_rate_ms
        ],
    )?;
    Ok(())
}

/// #38: forget the cookie a site has, keeping its rate box and on/off state.
///
/// This could not be done through [`set_site_setting`] before: that argument is
/// `Option<&str>` and the statement uses `IFNULL(?3, cookie)`, where `None` means
/// *"leave the stored value alone"*. So "clear the cookie" from the UI wrote
/// nothing and read back as success — the stale paste stayed in the vault and
/// kept being sent. The true answer is an explicit empty write.
/// Returns whether a settings row for this site existed at all.
pub fn clear_site_cookie(conn: &Connection, site: &str) -> rusqlite::Result<bool> {
    Ok(conn.execute(
        "UPDATE site_settings SET cookie = '' WHERE site = ?1",
        params![site],
    )? > 0)
}

/// `default` matters per site: repack mirrors ship off (D8), everything else on.
pub fn site_enabled(conn: &Connection, site: &str, default: bool) -> bool {
    conn.query_row(
        "SELECT enabled FROM site_settings WHERE site = ?1",
        params![site],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(default)
}

/// Politeness delay for this site, in ms (DESIGN §6 rate limiters).
pub fn site_rate_ms(conn: &Connection, site: &str, fallback: i64) -> i64 {
    conn.query_row(
        "SELECT rate_ms FROM site_settings WHERE site = ?1",
        params![site],
        |r| r.get::<_, i64>(0),
    )
    .unwrap_or(fallback)
}

pub fn site_cookie(conn: &Connection, site: &str) -> Option<String> {
    conn.query_row(
        "SELECT cookie FROM site_settings WHERE site = ?1",
        params![site],
        |r| r.get::<_, String>(0),
    )
    .ok()
    .filter(|c| !c.trim().is_empty())
}

// ---------- update feed (M2) ----------

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRow {
    pub item_id: String,
    pub title: String,
    pub site: String,
    pub old_version: Option<String>,
    pub new_version: Option<String>,
    pub seen_at: String,
    /// #25 clobber guard: this game has mod/tool recipes registered, and an
    /// update deployed over its folder will wipe them.
    pub has_mods: bool,
}

pub fn record_update(
    conn: &Connection,
    item_id: &str,
    site: &str,
    old_version: Option<&str>,
    new_version: Option<&str>,
    seen_at: &str,
) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO updates (item_id, site, old_version, new_version, seen_at)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![item_id, site, old_version, new_version, seen_at],
    )?;
    Ok(())
}

pub fn list_updates(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<UpdateRow>> {
    let mut stmt = conn.prepare(
        "SELECT u.item_id, i.title, u.site, u.old_version, u.new_version, u.seen_at,
                EXISTS (SELECT 1 FROM mods m WHERE m.item_id = u.item_id)
         FROM updates u JOIN items i ON i.id = u.item_id
         ORDER BY u.id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map(params![limit], |r| {
        Ok(UpdateRow {
            item_id: r.get(0)?,
            title: r.get(1)?,
            site: r.get(2)?,
            old_version: r.get(3)?,
            new_version: r.get(4)?,
            seen_at: r.get(5)?,
            has_mods: r.get(6)?,
        })
    })?;
    rows.collect()
}

/// What "Check updates" should re-fetch: games the user actually cares about
/// that have a version-bearing source (DLsite product page or f95 thread).
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateTarget {
    pub item_id: String,
    pub title: String,
    pub old_version: Option<String>,
    pub site: String,
    pub url: String,
}

pub fn update_targets(conn: &Connection) -> rusqlite::Result<Vec<UpdateTarget>> {
    let mut stmt = conn.prepare(
        "SELECT i.id, i.title, i.version, s.site, s.url
         FROM items i JOIN sources s ON s.item_id = i.id
         WHERE i.kind = 'game'
           AND s.site IN ('dlsite', 'f95')
           AND i.status IN ('seen', 'tracking', 'wishlist', 'downloaded', 'played')
         ORDER BY i.updated_at DESC",
    )?;
    let rows = stmt.query_map([], |r| {
        Ok(UpdateTarget {
            item_id: r.get(0)?,
            title: r.get(1)?,
            old_version: r.get(2)?,
            site: r.get(3)?,
            url: r.get(4)?,
        })
    })?;
    rows.collect()
}

// ---------- pairing / merge (M2) ----------

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairSuggestion {
    pub a_id: String,
    pub a_title: String,
    pub a_sites: String,
    /// what this entry actually is: its source links (path/URL) — the UI needs
    /// them to tell two same-titled entries apart (#31)
    pub a_src: String,
    pub b_id: String,
    pub b_title: String,
    pub b_sites: String,
    pub b_src: String,
}

/// Comparison key for pairing: drops bracketed/parenthesised tokens (versions,
/// engines, language, "Work in progress") and all punctuation, so the DLsite
/// title "Summer Witch" matches the f95 title "Summer Witch [v0.12] [renpy]".
fn pairing_key(title: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in title.chars() {
        match c {
            '[' | '(' | '{' | '<' => depth += 1,
            ']' | ')' | '}' | '>' => depth = depth.saturating_sub(1),
            _ if depth == 0 && c.is_alphanumeric() => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    out
}

/// Suggestions grouped by view. `kind` = 'game' | 'media' | None(all).
/// - Games: titles that match once version/engine brackets are stripped — the
///   usual DLsite origin ↔ f95 thread ↔ local folder triple. Titles that name the
///   *tool* instead of the game (`mmnz-game` and friends, see
///   `goon_core::title_is_placeholder`) are never suggested — that was the #47
///   complaint of 40+ `mmnz-game` rows hiding the real pairs. A bucket is also
///   capped, and cross-site pairs come first, so one shared title cannot produce
///   N·(N-1)/2 rows.
/// - Media: **the same stored bytes** (media.hash) on two items — a repost of
///   one image across boorus, or the same file imported twice. Title matching
///   is useless for `1000000000000.jpg`, so we match content instead.
///
/// These are only ever *suggestions*; a human confirms the merge.
pub fn pairing_suggestions(
    conn: &Connection,
    kind: Option<&str>,
) -> rusqlite::Result<Vec<PairSuggestion>> {
    let want_games = matches!(kind, None | Some("game"));
    let want_media = matches!(kind, None | Some("media"));
    let mut out = Vec::new();

    if want_games {
        let mut stmt = conn.prepare(
            "SELECT id, title,
                    (SELECT group_concat(DISTINCT site) FROM sources s WHERE s.item_id = items.id),
                    (SELECT group_concat(url, ' | ') FROM sources s WHERE s.item_id = items.id)
             FROM items WHERE kind = 'game' ORDER BY title",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut groups: BTreeMap<String, Vec<(String, String, String, String)>> = BTreeMap::new();
        for (id, title, sites, src) in rows {
            let key = pairing_key(&title);
            if key.is_empty() || crate::title_is_placeholder(&title) {
                continue; // a title that names a tool is not an identity (#47)
            }
            groups.entry(key).or_default().push((id, title, sites, src));
        }

        for mut g in groups.into_values() {
            if g.len() < 2 {
                continue;
            }
            g.sort_by(|a, b| a.0.cmp(&b.0));
            // Cross-site pairs are what pairing exists for (the DLsite origin +
            // f95 thread + local folder triple). A dozen games that merely share
            // a title must not bury those, so cross-site pairs come first and a
            // bucket is capped instead of emitting N·(N-1)/2 rows (#47).
            let mut pairs: Vec<(u8, usize, usize)> = Vec::new();
            for i in 0..g.len() {
                for j in (i + 1)..g.len() {
                    pairs.push((if g[i].2 == g[j].2 { 1 } else { 0 }, i, j));
                }
            }
            pairs.sort_by_key(|p| (p.0, p.1, p.2));
            const PAIRS_PER_BUCKET: usize = 12;
            for (_, i, j) in pairs.into_iter().take(PAIRS_PER_BUCKET) {
                if pair_dismissed(conn, &g[i].0, &g[j].0)? {
                    continue; // user said "keep both" (#31)
                }
                out.push(PairSuggestion {
                    a_id: g[i].0.clone(),
                    a_title: g[i].1.clone(),
                    a_sites: g[i].2.clone(),
                    a_src: g[i].3.clone(),
                    b_id: g[j].0.clone(),
                    b_title: g[j].1.clone(),
                    b_sites: g[j].2.clone(),
                    b_src: g[j].3.clone(),
                });
            }
        }
    }

    if want_media {
        // Two items sharing one stored image/video hash are the same media.
        let mut stmt = conn.prepare(
            "SELECT m.hash, m.item_id, i.title,
                    (SELECT group_concat(DISTINCT s.site) FROM sources s WHERE s.item_id = m.item_id),
                    (SELECT group_concat(s.url, ' | ') FROM sources s WHERE s.item_id = m.item_id)
             FROM media m JOIN items i ON i.id = m.item_id
             WHERE i.kind IN ('gallery','post')
             GROUP BY m.hash, m.item_id",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?.unwrap_or_default(),
                    r.get::<_, Option<String>>(4)?.unwrap_or_default(),
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut groups: BTreeMap<String, Vec<(String, String, String, String)>> = BTreeMap::new();
        for (_hash, id, title, sites, src) in rows {
            groups
                .entry(_hash)
                .or_default()
                .push((id, title, sites, src));
        }
        for mut g in groups.into_values() {
            // distinct items only (same item can store thumb + full with the
            // same hash)
            g.sort_by(|a, b| a.0.cmp(&b.0));
            g.dedup_by(|a, b| a.0 == b.0);
            if g.len() < 2 {
                continue;
            }
            for i in 0..g.len() {
                for j in (i + 1)..g.len() {
                    if pair_dismissed(conn, &g[i].0, &g[j].0)? {
                        continue; // user said "keep both" (#31)
                    }
                    out.push(PairSuggestion {
                        a_id: g[i].0.clone(),
                        a_title: g[i].1.clone(),
                        a_sites: g[i].2.clone(),
                        a_src: g[i].3.clone(),
                        b_id: g[j].0.clone(),
                        b_title: g[j].1.clone(),
                        b_sites: g[j].2.clone(),
                        b_src: g[j].3.clone(),
                    });
                }
            }
        }
    }

    out.truncate(40);
    Ok(out)
}

/// Canonical (a < b) lookup of a "keep both" dismissal.
fn pair_dismissed(conn: &Connection, a: &str, b: &str) -> rusqlite::Result<bool> {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    conn.query_row(
        "SELECT 1 FROM pair_dismissals WHERE a_id = ?1 AND b_id = ?2",
        params![a, b],
        |_| Ok(true),
    )
    .or_else(|e| match e {
        rusqlite::Error::QueryReturnedNoRows => Ok(false),
        other => Err(other),
    })
}

/// "Keep both": the pair never resurfaces as a duplicate suggestion. Stored
/// canonically so the check is one indexed lookup either way.
pub fn dismiss_pair(conn: &Connection, a: &str, b: &str) -> rusqlite::Result<()> {
    let (a, b) = if a < b { (a, b) } else { (b, a) };
    conn.execute(
        "INSERT OR IGNORE INTO pair_dismissals (a_id, b_id, dismissed_at)
         VALUES (?1, ?2, datetime('now'))",
        params![a, b],
    )?;
    Ok(())
}

/// Merge `drop_id` into `keep_id`: sources, tags, media, updates all move,
/// then the duplicate item disappears.
pub fn merge_items(conn: &Connection, keep_id: &str, drop_id: &str) -> rusqlite::Result<()> {
    // Sources are unique by (site, url), so moving them is an UPDATE, not a
    // copy — a plain copy would collide with the keeper's own rows. Conflicting
    // duplicate links are dropped with the item.
    conn.execute(
        "UPDATE OR IGNORE sources SET item_id = ?1 WHERE item_id = ?2",
        params![keep_id, drop_id],
    )?;
    conn.execute("DELETE FROM sources WHERE item_id = ?1", params![drop_id])?;
    conn.execute(
        "INSERT OR IGNORE INTO item_tags (item_id, tag_id)
         SELECT ?1, tag_id FROM item_tags WHERE item_id = ?2",
        params![keep_id, drop_id],
    )?;
    conn.execute("DELETE FROM item_tags WHERE item_id = ?1", params![drop_id])?;
    // #75: asked for while the rows are still there. The copy below can drop a row
    // (`INSERT OR IGNORE` on a hash the kept item already holds), and a file whose row
    // was skipped is a file nothing names any more — after the DELETE, nothing in the
    // vault says it existed.
    let dropped_paths = crate::media::paths_for_items(conn, &[drop_id.to_string()]);
    // Media rows: keep hashes distinct (UNIQUE item/kind/hash). The v10 fact
    // columns travel with the row — a merge must not un-probe what was measured.
    // `path` travels too, or a file row becomes a vault row holding an empty BLOB,
    // which is a lost file wearing the row's own facts (#75).
    conn.execute(
        "INSERT OR IGNORE INTO media (item_id, kind, hash, mime, width, height, data, bytes, duration_ms, animated, probed_at, path)
         SELECT ?1, kind, hash, mime, width, height, data, bytes, duration_ms, animated, probed_at, path FROM media WHERE item_id = ?2",
        params![keep_id, drop_id],
    )?;
    conn.execute("DELETE FROM media WHERE item_id = ?1", params![drop_id])?;
    for rel in dropped_paths {
        crate::media::release_if_last(conn, &rel);
    }
    conn.execute(
        "INSERT OR IGNORE INTO updates (item_id, site, old_version, new_version, seen_at)
         SELECT ?1, site, old_version, new_version, seen_at FROM updates WHERE item_id = ?2",
        params![keep_id, drop_id],
    )?;
    conn.execute("DELETE FROM updates WHERE item_id = ?1", params![drop_id])?;
    conn.execute("DELETE FROM items WHERE id = ?1", params![drop_id])?;
    // the dropped half of any "keep both" pair goes with it
    conn.execute(
        "DELETE FROM pair_dismissals WHERE a_id = ?1 OR b_id = ?1",
        params![drop_id],
    )?;
    Ok(())
}

/// The grid read this card deleted, kept verbatim from the commit before it:
/// `list_items`'s `WHERE` with its `kind` tri-state and its source-state facet. Two pins
/// need it — the source queues in `query::tests` and the status pin in `db::tests` — and
/// both ask one question: does the grammar select the rows the rails selected? Comparing the
/// new predicate against a **live** second copy would put back the thing plan §9 removed,
/// so the old sentence lives here, frozen, where the only way it can go stale is someone
/// editing it. `#[cfg(test)]`: it is evidence, not a code path.
#[cfg(test)]
pub(crate) fn legacy_grid_rows(
    conn: &Connection,
    kind: &str,
    source: Option<&str>,
) -> rusqlite::Result<Vec<ItemSummary>> {
    let sql = "SELECT id, kind, title, status, version,
                EXISTS (SELECT 1 FROM media m WHERE m.item_id = items.id AND m.kind = 'thumb'),
                updated_at
         FROM items
         WHERE (?1 IS NULL OR (?1 = 'game' AND kind = 'game')
                  OR (?1 = 'media' AND kind IN ('gallery','post')))
           AND (?2 IS NULL
                OR (?2 = 'local_only' AND
                    EXISTS (SELECT 1 FROM sources sl WHERE sl.item_id = items.id AND sl.site = 'local')
                    AND NOT EXISTS (SELECT 1 FROM sources so WHERE so.item_id = items.id AND so.site <> 'local'))
                OR (?2 = 'no_local' AND
                    NOT EXISTS (SELECT 1 FROM sources sn WHERE sn.item_id = items.id AND sn.site = 'local'))
                OR (?2 = 'no_tags' AND
                    NOT EXISTS (SELECT 1 FROM item_tags tn WHERE tn.item_id = items.id)))
         ORDER BY updated_at DESC LIMIT 300 OFFSET 0";
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map(params![kind, source], map_item_summary)?;
    rows.collect()
}

/// `legacy_grid_rows` as a sorted id list, which is the comparison both pins make.
#[cfg(test)]
pub(crate) fn legacy_ids(conn: &Connection, kind: &str, source: Option<&str>) -> Vec<String> {
    let mut ids: Vec<String> = legacy_grid_rows(conn, kind, source)
        .unwrap()
        .into_iter()
        .map(|i| i.id)
        .collect();
    ids.sort();
    ids
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A cursor in the grid's own order, written by hand. Production mints every
    /// cursor itself (`page_rows` hands a page back the keys of its own last row), so
    /// this exists only for the tests that want to hand in a cursor no page could have
    /// produced - the row-value counter-example - and for the ones that read a page and
    /// then continue from it.
    fn stamp_cursor(stamp: &str, id: &str) -> PageCursor {
        PageCursor {
            sort: Sort::spec(Sort::GRID),
            keys: vec![Some(CursorValue::Text(stamp.to_string()))],
            id: id.to_string(),
        }
    }

    #[test]
    fn schema_initializes_and_is_idempotent() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let counts = status_counts_matching(&conn, Scope::Games, &Plan::default()).unwrap();
        assert_eq!(counts.iter().map(|c| c.count).sum::<i64>(), 0);
        let tags: i64 = conn
            .query_row("SELECT count(*) FROM tags WHERE type_id = 1", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(tags >= 3);
        // v9 (#53): the candidate table is part of a fresh vault too, not only
        // an upgrade artifact, or a new install would have nowhere to put them.
        let candidates: i64 = conn
            .query_row("SELECT count(*) FROM source_images", [], |r| r.get(0))
            .unwrap();
        assert_eq!(candidates, 0);
        // v10 (#76): the tag rows carry provenance, the media facts columns
        // exist, and the extension tag type is seeded.
        assert!(has_column(&conn, "tags", "site"));
        assert!(has_column(&conn, "tags", "ns"));
        assert!(has_column(&conn, "tags", "fold"));
        for col in ["bytes", "duration_ms", "animated", "probed_at"] {
            assert!(has_column(&conn, "media", col), "media.{col} missing");
        }
        for col in ["bytes", "duration_ms", "width", "height", "probed_at"] {
            assert!(has_column(&conn, "sources", col), "sources.{col} missing");
        }
        let ext_type: i64 = conn
            .query_row(
                "SELECT id FROM tag_types WHERE key = 'extension'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(ext_type, TYPE_EXTENSION);
    }

    /// #76: the v10 rebuild must keep every `item_tags` link (the old id space
    /// is reused, and DROP TABLE tags would otherwise cascade them away), split
    /// namespaced names into ns + fold, prove the byte lengths the engine can
    /// state without reading a file, and leave every fact that needs a file
    /// unread until `refine_stored_facts` runs. Built on a hand-made v9-shaped
    /// vault, the same shape a field-test vault arrives as.
    #[test]
    fn v10_rebuild_keeps_links_folds_names_and_backfills_facts() {
        let gif = crate::media::fixtures::gif_with_frames(3);
        let png = crate::media::fixtures::sample_png();
        // a container we can sniff but read no size or frame count out of
        let junk = b"GIF89a".to_vec();
        let (gif_len, png_len, junk_len) = (gif.len() as i64, png.len() as i64, junk.len() as i64);
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
             CREATE TABLE items (
                 id TEXT PRIMARY KEY,
                 kind TEXT NOT NULL CHECK (kind IN ('game','gallery','post')),
                 title TEXT NOT NULL, original_title TEXT, circle TEXT,
                 status TEXT NOT NULL DEFAULT 'seen', dnf INTEGER NOT NULL DEFAULT 0,
                 rating INTEGER, notes TEXT NOT NULL DEFAULT '', version TEXT,
                 created_at TEXT NOT NULL, updated_at TEXT NOT NULL);
             CREATE TABLE sources (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                 site TEXT NOT NULL, url TEXT NOT NULL, source_id TEXT,
                 fetched_at TEXT, raw TEXT, dead INTEGER NOT NULL DEFAULT 0,
                 UNIQUE (site, url));
             CREATE TABLE tag_types (
                 id INTEGER PRIMARY KEY, key TEXT NOT NULL UNIQUE, label TEXT NOT NULL,
                 priority INTEGER NOT NULL DEFAULT 0, color TEXT);
             CREATE TABLE tags (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 name TEXT NOT NULL UNIQUE,
                 type_id INTEGER NOT NULL REFERENCES tag_types(id));
             CREATE TABLE item_tags (
                 item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                 tag_id INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
                 PRIMARY KEY (item_id, tag_id));
             CREATE TABLE media (
                 id INTEGER PRIMARY KEY AUTOINCREMENT,
                 item_id TEXT NOT NULL REFERENCES items(id) ON DELETE CASCADE,
                 kind TEXT NOT NULL DEFAULT 'thumb', hash TEXT NOT NULL,
                 mime TEXT NOT NULL, width INTEGER, height INTEGER, data BLOB NOT NULL);
             INSERT INTO tag_types VALUES
                 (1,'user_status','Personal',100,'#4ade80'),
                 (2,'site_flag','Site',50,NULL),
                 (3,'content','Content',10,NULL);
             INSERT INTO items (id,kind,title,created_at,updated_at) VALUES
                 ('eh1','post','eh gallery','0','1'),('gb1','post','gelbooru post','0','1');
             INSERT INTO tags (id,name,type_id) VALUES
                 (10,'female:big_breasts',3),(11,'big_breasts',3),
                 (12,'f95-completed',3),(13,'complete',1),(14,'other:variant_set',3),
                 (15,'foo:bar',3);
             INSERT INTO item_tags (item_id,tag_id) VALUES
                 ('eh1',10),('eh1',12),('gb1',11),('gb1',13),('gb1',14),('gb1',15);
             INSERT INTO meta (key,value) VALUES ('schema_version','9');",
        )
        .unwrap();
        // The media rows go in as real files, bound as parameters: a fixture
        // that is merely shaped like a gif would prove nothing about a pass that
        // reads containers. This is what a pre-v10 writer left behind — `full`
        // rows with no size (the old writer wrote NULL there), one row with the
        // 0 px an interrupted write could leave, and a tile with its own dims.
        let mut ins = conn
            .prepare(
                "INSERT INTO media (item_id,kind,hash,mime,width,height,data)
                 VALUES (?1,?2,?3,?4,?5,?6,?7)",
            )
            .unwrap();
        ins.execute(params![
            "eh1",
            "full",
            "h1",
            "image/gif",
            None::<i64>,
            None::<i64>,
            gif
        ])
        .unwrap();
        ins.execute(params![
            "gb1",
            "full",
            "h2",
            "image/png",
            None::<i64>,
            None::<i64>,
            png
        ])
        .unwrap();
        ins.execute(params!["eh1", "full", "h3", "image/gif", 0i64, 0i64, junk])
            .unwrap();
        ins.execute(params![
            "gb1",
            "thumb",
            "h4",
            "image/gif",
            360i64,
            360i64,
            crate::media::fixtures::gif_with_frames(3)
        ])
        .unwrap();
        drop(ins);

        assert_eq!(schema_version(&conn).unwrap(), 9);

        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        // idempotent: running the whole thing again changes nothing
        let links_before: i64 = conn
            .query_row("SELECT count(*) FROM item_tags", [], |r| r.get(0))
            .unwrap();
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM item_tags", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            links_before
        );

        // every old link still points at the tag it used to
        for (item, name) in [
            ("eh1", "female:big_breasts"),
            ("eh1", "f95-completed"),
            ("gb1", "big_breasts"),
            ("gb1", "complete"),
            ("gb1", "other:variant_set"),
            ("gb1", "foo:bar"),
        ] {
            let hit: i64 = conn
                .query_row(
                    "SELECT count(*) FROM item_tags it JOIN tags t ON t.id = it.tag_id
                     WHERE it.item_id = ?1 AND t.name = ?2",
                    params![item, name],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(hit, 1, "{item} lost its tag {name}");
        }

        // provenance: nothing is guessed (every backfilled row is site ''),
        // namespaced names are split, and unknown prefixes stay part of the name
        for (name, ns, fold) in [
            ("female:big_breasts", Some("female"), "big_breasts"),
            ("big_breasts", None, "big_breasts"),
            ("other:variant_set", Some("other"), "variant_set"),
            ("foo:bar", None, "foo:bar"),
            ("f95-completed", None, "f95-completed"),
        ] {
            let (got_ns, got_fold): (Option<String>, String) = conn
                .query_row(
                    "SELECT site, ns, fold FROM tags WHERE name = ?1",
                    params![name],
                    |r| Ok((r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(got_ns.as_deref(), ns, "ns of {name}");
            assert_eq!(got_fold, fold, "fold of {name}");
        }
        assert_eq!(
            conn.query_row("SELECT count(*) FROM tags WHERE site <> ''", [], |r| r
                .get::<_, i64>(0))
                .unwrap(),
            0,
            "backfill must not invent provenance (invariant 21)"
        );

        // f95's [Completed] prefix is a site fact, not a content tag (D9)
        let type_id: i64 = conn
            .query_row(
                "SELECT type_id FROM tags WHERE name = 'f95-completed'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(type_id, TYPE_SITE_FLAG);

        // Upgrading must not read a single file: the byte length comes from
        // SQLite (no BLOB leaves the engine) and every fact that needs the
        // container is still NULL, so a `width>` or `type:gif` query matches
        // nothing yet rather than guessing (invariant 27). What a pre-v10 writer
        // left as 0 px is gone, because 0 px would match `width<400`.
        let facts = |hash: &str| -> (Option<i64>, Option<i64>, Option<i64>, Option<i64>) {
            conn.query_row(
                "SELECT bytes, width, height, animated FROM media WHERE hash = ?1",
                params![hash],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap()
        };
        assert_eq!(facts("h1"), (Some(gif_len), None, None, None));
        assert_eq!(facts("h2"), (Some(png_len), None, None, None));
        assert_eq!(facts("h3"), (Some(junk_len), None, None, None));
        assert_eq!(facts("h4"), (Some(gif_len), Some(360), Some(360), None));

        // Now the facts job's pass (stage S7 wires it to a job). Each container
        // answers for itself: the 3-frame gif says animated and 4x4, the still
        // PNG says 8x8 and *not* animated, and the 6-byte stub says nothing —
        // which stays NULL rather than becoming a 'still'.
        let one = refine_stored_facts(&conn, 2).unwrap();
        assert_eq!(
            one,
            FactScan {
                scanned: 2,
                dims: 2,
                animated: 1,
                still: 1,
                unknown_animation: 0,
                video: 0,
                durations: 0,
                unknown_duration: 0,
            },
            "the first two rows by id are the gif and the png"
        );
        assert_eq!(facts("h1"), (Some(gif_len), Some(4), Some(4), Some(1)));
        assert_eq!(facts("h2"), (Some(png_len), Some(8), Some(8), Some(0)));
        let two = refine_stored_facts(&conn, 9).unwrap();
        assert_eq!(two.scanned, 1, "the stub is the only row left to read");
        assert_eq!(
            facts("h3"),
            (Some(junk_len), None, None, None),
            "an unreadable header stays unknown"
        );
        assert_eq!(
            refine_stored_facts(&conn, 9).unwrap().scanned,
            0,
            "a row already read is not read again"
        );
        // The `IFNULL` guard: a container that cannot answer must not delete a
        // fact another path recorded. `h3` keeps its size while its animation
        // stays the unknown it always was.
        conn.execute(
            "UPDATE media SET width = 999, height = 66, probed_at = NULL WHERE hash = 'h3'",
            [],
        )
        .unwrap();
        refine_stored_facts(&conn, 9).unwrap();
        assert_eq!(facts("h3"), (Some(junk_len), Some(999), Some(66), None));
        // the tile keeps its own size and never gains an animation fact: its
        // bytes are a re-encode, so they say nothing about the original
        assert_eq!(facts("h4"), (Some(gif_len), Some(360), Some(360), None));

        // the planner's indexes exist
        for idx in [
            "tags_fold_idx",
            "tags_name_idx",
            "tags_site_name_idx",
            "item_tags_tag_idx",
            "sources_site_item_idx",
        ] {
            let n: i64 = conn
                .query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name = ?1",
                    params![idx],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(n, 1, "index {idx} missing");
        }
    }

    #[test]
    fn tag_ns_fold_is_closed_and_byte_exact() {
        assert_eq!(
            tag_ns_fold("female:big_breasts"),
            (Some("female"), "big_breasts")
        );
        assert_eq!(tag_ns_fold("artist:horosuke"), (Some("artist"), "horosuke"));
        // a prefix we do not know is part of the tag, not a namespace
        assert_eq!(tag_ns_fold("foo:bar"), (None, "foo:bar"));
        // no namespace without something behind it
        assert_eq!(tag_ns_fold("female:"), (None, "female:"));
        // only the leading one comes off
        let (_, fold) = tag_ns_fold("female:porn:gif");
        assert_eq!(fold, "porn:gif");
        // the site's spelling survives in the name
        assert_eq!(tag_ns_fold("Female:x"), (Some("Female"), "x"));
    }

    #[test]
    fn extension_tags_come_from_what_the_file_calls_itself() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES ('m1','post','clip','0','1')",
            [],
        )
        .unwrap();
        // a CDN file link with the post id in the query, and a windows path
        assert_eq!(
            set_item_extension_tag(
                &conn,
                "m1",
                "https://img3.gelbooru.com/images/00/00000000000000000000000000000000.jpg?9999999"
            )
            .unwrap(),
            Some(
                conn.query_row("SELECT id FROM tags WHERE name = 'jpg'", [], |r| r.get(0))
                    .unwrap()
            )
        );
        assert!(
            set_item_extension_tag(&conn, "m1", r"file:///D:/example/video/clip.mp4")
                .unwrap()
                .is_some(),
            "a file path names its own file type"
        );
        // a page url names no file, so no tag is invented
        assert_eq!(
            set_item_extension_tag(&conn, "m1", "https://e-hentai.org/g/1234/abcd/").unwrap(),
            None
        );
        // and a nonsense "extension" is refused rather than stored
        assert_eq!(
            set_item_extension_tag(&conn, "m1", "https://x.to/1.averylongthing").unwrap(),
            None
        );
        let linked: i64 = conn
            .query_row(
                "SELECT count(*) FROM item_tags it JOIN tags t ON t.id = it.tag_id
                 WHERE it.item_id = 'm1' AND t.name IN ('jpg','mp4')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(linked, 2);
        let total: i64 = conn
            .query_row(
                "SELECT count(*) FROM item_tags it JOIN tags t ON t.id = it.tag_id WHERE it.item_id = 'm1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(total, 2, "no invented tag should have been written");
        let kind: String = conn
            .query_row(
                "SELECT tt.key FROM tags t JOIN tag_types tt ON tt.id = t.type_id WHERE t.name = 'mp4'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kind, "extension");
    }

    /// The games grid through the query engine: the **scope** picks the kind (D14), a quoted
    /// phrase reaches title and circle, and the next page comes from a **cursor** built off the
    /// last row on screen rather than an offset. `list_items` pinned these three through its
    /// own eight-argument call; the function is gone, so the pin moved here instead of away.
    #[test]
    fn the_games_grid_scopes_searches_and_pages_by_cursor() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, kind, title, circle, updated) in [
            ("g1", "game", "Alpha Game", Some("Red Garden"), "3"),
            ("g2", "game", "Beta Game", None, "2"),
            ("b1", "post", "Gamma Post", None, "1"),
        ] {
            conn.execute(
                "INSERT INTO items (id, kind, title, circle, created_at, updated_at)
                 VALUES (?1,?2,?3,?4,'0',?5)",
                params![id, kind, title, circle, updated],
            )
            .unwrap();
        }
        let games = |text: &str| -> Vec<String> {
            let plan = query::parse(text, Scope::Games)
                .unwrap_or_else(|e| panic!("{text:?}: {}", e.message));
            search_item_ids(&conn, Scope::Games, &plan.plan()).unwrap()
        };
        assert_eq!(
            games(""),
            ["g1", "g2"],
            "the view scope, not the query, is what keeps the post out of the grid"
        );
        assert_eq!(games("\"beta\""), ["g2"], "a quoted phrase searches titles");
        assert_eq!(
            games("\"red garden\""),
            ["g1"],
            "and circles, which is what the games box searched before this card"
        );

        // Page 1, then the continuation built from the row that page ended on: the cursor is
        // that row (stamp + id), never a row count.
        let plan = query::parse("", Scope::Games).unwrap().plan();
        let first = search_items(&conn, Scope::Games, &plan, 1, None, true).unwrap();
        assert_eq!(
            first
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["g1"]
        );
        assert_eq!(
            first.total,
            Some(2),
            "the committed query pays for the total"
        );
        let cursor = first
            .next_cursor
            .clone()
            .expect("a page with a row has a cursor");
        let second = search_items(&conn, Scope::Games, &plan, 1, Some(&cursor), false).unwrap();
        assert_eq!(
            second
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["g2"]
        );
        assert_eq!(second.total, None, "a page does not buy a second count");
    }

    /// The games sidebar filtered **in the browser**: `GamesView` fetched 300 game rows and
    /// kept `items.filter((i) => i.status === key)` for whichever stage was lit. That is the
    /// behaviour `status:` has to reproduce exactly (plan §9: a rewrite may not change
    /// what a control selects), **including the row no rail could name**, so nothing can
    /// quietly disappear on the way into SQL. The stage counts are pinned too: they are the
    /// numbers the sidebar wore, and they now describe the result on screen.
    #[test]
    fn status_terms_answer_what_the_old_client_filter_answered() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        // One game per stage the grammar knows, two in one stage (a stage is not a row), and
        // one row whose status is outside the five words: the schema does not constrain the
        // column, and the old sidebar had no button for it either.
        for (id, status) in [
            ("s_seen", "seen"),
            ("s_tracking", "tracking"),
            ("s_wishlist", "wishlist"),
            ("s_wishlist_two", "wishlist"),
            ("s_downloaded", "downloaded"),
            ("s_played", "played"),
            ("s_retired", "retired"),
        ] {
            conn.execute(
                "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                 VALUES (?1,'game',?1,?2,'0','1')",
                params![id, status],
            )
            .unwrap();
        }
        // The hack, replayed against the frozen rail read: fetch the grid, then filter by
        // status in the caller. `all` meant "no status filter at all".
        let old_hack = |key: &str| -> Vec<String> {
            let mut ids: Vec<String> = legacy_grid_rows(&conn, "game", None)
                .unwrap()
                .into_iter()
                .filter(|i| key == "all" || i.status == key)
                .map(|i| i.id)
                .collect();
            ids.sort();
            ids
        };
        let grammar = |text: &str| -> Vec<String> {
            let plan = query::parse(text, Scope::Games)
                .unwrap_or_else(|e| panic!("{text:?}: {}", e.message));
            let mut ids = search_item_ids(&conn, Scope::Games, &plan.plan()).unwrap();
            ids.sort();
            ids
        };
        for key in query::STATUSES.iter().copied() {
            assert_eq!(
                grammar(&format!("status:{key}")),
                old_hack(key),
                "`status:{key}` is not the rows the {key} rail selected"
            );
        }
        assert_eq!(
            grammar("status:seen"),
            ["s_seen"],
            "seen is the column default"
        );
        assert_eq!(
            old_hack("all").len(),
            7,
            "the unfiltered grid held all seven"
        );
        assert_eq!(
            grammar(""),
            old_hack("all"),
            "no term is the Everything rail"
        );

        // The seventh row: no rail could name it and the grammar refuses the word, so it is
        // unreachable by term in both designs — but it is real, it is in the unfiltered
        // result in both, and no stage count folds it into one of the five.
        assert!(
            query::parse("status:retired", Scope::Games).is_err(),
            "a status outside the five must not parse"
        );
        assert!(grammar("").contains(&"s_retired".to_string()));
        assert!(!old_hack("seen").contains(&"s_retired".to_string()));
        let counts = |text: &str| -> Vec<(&'static str, i64)> {
            let plan = query::parse(text, Scope::Games).unwrap().plan();
            status_counts_matching(&conn, Scope::Games, &plan)
                .unwrap()
                .into_iter()
                .map(|c| (c.status, c.count))
                .collect()
        };
        assert_eq!(
            counts(""),
            [
                ("seen", 1),
                ("tracking", 1),
                ("wishlist", 2),
                ("downloaded", 1),
                ("played", 1),
            ],
            "the five stages of the whole games library, in the grammar's order"
        );
        let five: i64 = counts("").iter().map(|(_, c)| c).sum();
        assert_eq!(
            five, 6,
            "the five stages do not account for the seventh row"
        );
        assert_eq!(
            counts("status:wishlist"),
            [
                ("seen", 0),
                ("tracking", 0),
                ("wishlist", 2),
                ("downloaded", 0),
                ("played", 0),
            ],
            "one stage lit: the other four read zero rather than vanishing"
        );
    }

    /// #40's three queues, read as grammar. The rows come from the planned predicate and so
    /// do the numbers (`count_matches`), which is what replaced `source_stats` and its three
    /// `COUNT(*)` copies; the frozen rail SQL pins that the grammar selects exactly the rows
    /// the rails selected, which is what a preset chip promises (rulings C).
    #[test]
    fn the_source_queues_are_grammar_and_their_counts_come_from_the_query() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, kind, title) in [
            ("g_local", "game", "Local Only Game"),
            ("g_both", "game", "Linked Game"),
            ("g_web", "game", "Link Only Game"),
            ("m_local", "post", "Local Only Image"),
        ] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,?2,?3,'0','1')",
                params![id, kind, title],
            )
            .unwrap();
        }
        insert_source(
            &conn,
            "g_local",
            "local",
            "C:/games/local only/game.exe",
            None,
            None,
        )
        .unwrap();
        insert_source(
            &conn,
            "g_both",
            "local",
            "C:/games/linked/game.exe",
            None,
            None,
        )
        .unwrap();
        insert_source(
            &conn,
            "g_both",
            "f95",
            "https://f95zone.to/threads/x.1/",
            Some("1"),
            None,
        )
        .unwrap();
        insert_source(
            &conn,
            "g_web",
            "f95",
            "https://f95zone.to/threads/y.2/",
            Some("2"),
            None,
        )
        .unwrap();
        insert_source(
            &conn,
            "m_local",
            "local",
            "file:///D:/example/img.png",
            None,
            None,
        )
        .unwrap();
        add_item_tag(&conn, "g_both", "renpy", TYPE_CONTENT).unwrap();

        let plan_for = |text: &str, scope: Scope| -> Plan {
            query::parse(text, scope)
                .unwrap_or_else(|e| panic!("{text:?}: {}", e.message))
                .plan()
        };
        let grammar_ids = |text: &str, scope: Scope| -> Vec<String> {
            let mut ids = search_item_ids(&conn, scope, &plan_for(text, scope)).unwrap();
            ids.sort();
            ids
        };
        for (term, queue) in [
            ("stored:local-only", "local_only"),
            ("-stored:disk", "no_local"),
            ("-has:tags", "no_tags"),
        ] {
            for kind in ["game", "media"] {
                let scope = if kind == "game" {
                    Scope::Games
                } else {
                    Scope::Media
                };
                assert_eq!(
                    grammar_ids(term, scope),
                    legacy_ids(&conn, kind, Some(queue)),
                    "`{term}` in the {kind} view is not the {queue} queue"
                );
            }
        }

        // The numbers beside the chips, from the predicate itself: the six the sidebar wore as
        // `source_stats` badges on this fixture, none of which it measured with the grid.
        let count = |text: &str, scope: Scope| -> i64 {
            count_matches(&conn, scope, &plan_for(text, scope)).unwrap()
        };
        assert_eq!(count("stored:local-only", Scope::Games), 1);
        assert_eq!(count("-stored:disk", Scope::Games), 1);
        assert_eq!(count("-has:tags", Scope::Games), 2);
        assert_eq!(count("stored:local-only", Scope::Media), 1);
        assert_eq!(count("-stored:disk", Scope::Media), 0);
        assert_eq!(count("-has:tags", Scope::Media), 1);
    }

    /// #31: "Keep both" has to stick. A dismissed pair leaves the library
    /// untouched but never comes back as a suggestion.
    #[test]
    fn dismissed_pairs_stop_being_suggested() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, title) in [("p1", "Same Game Title"), ("p2", "Same Game Title")] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'game',?2,'0','1')",
                params![id, title],
            )
            .unwrap();
        }
        let sugg = pairing_suggestions(&conn, Some("game")).unwrap();
        assert_eq!(sugg.len(), 1);
        // the UI labels its rows from these — they must be the real sources
        assert_eq!((sugg[0].a_id.as_str(), sugg[0].b_id.as_str()), ("p1", "p2"));
        dismiss_pair(&conn, "p1", "p2").unwrap();
        assert!(pairing_suggestions(&conn, Some("game")).unwrap().is_empty());
        // dismissal is symmetric and keeps both rows alive
        dismiss_pair(&conn, "p2", "p1").unwrap();
        assert!(pairing_suggestions(&conn, None).unwrap().is_empty());
        assert!(get_item(&conn, "p1").unwrap().is_some());
        assert!(get_item(&conn, "p2").unwrap().is_some());
    }

    /// #31 follow-up: a dismissal row names *two* items, so there is no FK that
    /// can clean it. Deleting or merging either half must drop the row, or the
    /// vault keeps a permanently dead "never pair these" entry forever.
    #[test]
    fn dismissal_rows_follow_their_items() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, title) in [
            ("q1", "Same Game Title"),
            ("q2", "Same Game Title"),
            ("q3", "Same Game Title"),
        ] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'game',?2,'0','1')",
                params![id, title],
            )
            .unwrap();
        }
        let rows = || -> i64 {
            conn.query_row("SELECT count(*) FROM pair_dismissals", [], |r| r.get(0))
                .unwrap()
        };
        dismiss_pair(&conn, "q1", "q2").unwrap();
        dismiss_pair(&conn, "q2", "q3").unwrap();
        assert_eq!(rows(), 2);

        delete_item(&conn, "q2").unwrap();
        assert_eq!(rows(), 0, "both rows named q2");

        // merge: the dropped half's row goes with it
        dismiss_pair(&conn, "q1", "q3").unwrap();
        assert_eq!(rows(), 1);
        merge_items(&conn, "q1", "q3").unwrap();
        assert_eq!(rows(), 0);
    }

    #[test]
    fn tags_settings_updates_and_merge() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);

        for (id, kind, title) in [
            ("g1", "game", "Summer Witch"),
            ("g2", "game", "Summer Witch [renpy]"),
        ] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,?2,?3,'0','1')",
                params![id, kind, title],
            )
            .unwrap();
        }
        insert_source(
            &conn,
            "g1",
            "dlsite",
            "https://www.dlsite.com/maniax/work/=/product_id/RJ123456.html",
            Some("RJ123456"),
            None,
        )
        .unwrap();
        insert_source(
            &conn,
            "g2",
            "f95",
            "https://f95zone.to/threads/summer-witch.9999/",
            Some("9999"),
            None,
        )
        .unwrap();

        // Tag write path + tag filter + the suggestion count that replaced `top_tags`
        // (ruling 1): the number the filter box shows for a tag is the count inside
        // the current result set, which here is the whole Games library.
        add_item_tag(&conn, "g1", "renpy", TYPE_CONTENT).unwrap();
        add_item_tag(&conn, "g2", "renpy", TYPE_CONTENT).unwrap();
        let renpy = query::parse("renpy", Scope::Games).unwrap().plan();
        let tagged = search_item_ids(&conn, Scope::Games, &renpy).unwrap();
        assert_eq!(tagged.len(), 2);
        let tops = top_tags_matching(&conn, Scope::Games, &Plan::default(), 10).unwrap();
        assert_eq!(tops[0].name, "renpy");
        assert_eq!(tops[0].count, 2);
        remove_item_tag(&conn, "g2", tops[0].id).unwrap();
        assert_eq!(
            search_item_ids(&conn, Scope::Games, &renpy).unwrap().len(),
            1
        );

        // Site filter + per-site counts (Media view filters).
        let dlsite = query::parse("source:dlsite", Scope::Games).unwrap().plan();
        let from_dlsite = search_item_ids(&conn, Scope::Games, &dlsite).unwrap();
        assert_eq!(from_dlsite.len(), 1);
        let sites = counts_by_site(&conn, Some("game")).unwrap();
        assert_eq!(sites.len(), 2);
        assert!(sites.iter().any(|s| s.site == "f95" && s.count == 1));
        assert!(counts_by_site(&conn, Some("media")).unwrap().is_empty());
        assert!(
            top_tags_matching(&conn, Scope::Media, &query::Plan::default(), 10)
                .unwrap()
                .is_empty()
        );

        // Site settings upsert semantics. #28: the first touch of a site (here,
        // just enabling it) must seed that site's real rate, not a shared 700.
        set_site_setting(&conn, "ehentai", None, None, None, 10_500).unwrap();
        assert!(site_enabled(&conn, "ehentai", true));
        assert_eq!(site_rate_ms(&conn, "ehentai", 1), 10_500);
        set_site_setting(
            &conn,
            "ehentai",
            Some(false),
            Some("ipb_member_id=1"),
            None,
            700,
        )
        .unwrap();
        assert!(!site_enabled(&conn, "ehentai", true));
        assert_eq!(
            site_cookie(&conn, "ehentai").as_deref(),
            Some("ipb_member_id=1")
        );
        set_site_setting(&conn, "ehentai", Some(true), None, None, 700).unwrap();
        assert_eq!(
            site_cookie(&conn, "ehentai").as_deref(),
            Some("ipb_member_id=1")
        );
        // later calls must not clobber the rate that was seeded on insert
        assert_eq!(site_rate_ms(&conn, "ehentai", 10_500), 10_500);
        assert_eq!(site_rate_ms(&conn, "exhentai", 10_500), 10_500);
        // #38: and a cookie can actually be taken back out. Passing `None` to
        // set_site_setting means "leave it", which is why a Clear control that
        // went through it never removed anything.
        assert!(clear_site_cookie(&conn, "ehentai").unwrap());
        assert_eq!(site_cookie(&conn, "ehentai"), None);
        assert_eq!(
            get_site_settings(&conn)
                .unwrap()
                .iter()
                .find(|s| s.site == "ehentai")
                .map(|s| (s.cookie_set, s.rate_ms, s.enabled)),
            Some((false, 10_500, true)),
            "clearing the cookie leaves the rate box and the switch alone"
        );
        // a site with no settings row is reported as such, not as cleared
        assert!(!clear_site_cookie(&conn, "no-such-site").unwrap());
        assert_eq!(
            source_item_id(
                &conn,
                "dlsite",
                "https://www.dlsite.com/maniax/work/=/product_id/RJ123456.html"
            )
            .as_deref(),
            Some("g1")
        );
        assert!(source_item_id(&conn, "dlsite", "https://www.dlsite.com/nope.html").is_none());
        assert_eq!(update_targets(&conn).unwrap().len(), 2);

        // Update feed.
        set_item_version(&conn, "g1", "0.13", "2").unwrap();
        record_update(&conn, "g1", "f95", Some("0.12"), Some("0.13"), "2").unwrap();
        let ups = list_updates(&conn, 10).unwrap();
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].title, "Summer Witch");

        // Detail read includes sources + tags.
        let d = get_item(&conn, "g1").unwrap().unwrap();
        assert_eq!(d.sources.len(), 1);
        assert_eq!(d.tags.len(), 1);

        // Pairing finds the near-identical titles; merge folds g2 into g1.
        let sugg = pairing_suggestions(&conn, Some("game")).unwrap();
        assert_eq!(sugg.len(), 1);
        assert!(pairing_suggestions(&conn, Some("media"))
            .unwrap()
            .is_empty());
        merge_items(&conn, "g1", "g2").unwrap();
        assert!(get_item(&conn, "g2").unwrap().is_none());
        let d = get_item(&conn, "g1").unwrap().unwrap();
        assert_eq!(d.sources.len(), 2);
        assert_eq!(d.tags.len(), 1);
    }

    /// Field report #47: repack placeholders (`mmnz-game` comes from
    /// `www/data/System.json`'s `gameTitle`) name the *tool*, not the game, so
    /// they must never become dupe suggestions.
    #[test]
    fn placeholder_titles_are_never_suggested() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for n in 1..=9 {
            let id = format!("p{n}");
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at)
                 VALUES (?1,'game','mmnz-game','0','1')",
                rusqlite::params![id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sources (item_id, site, url) VALUES (?1,'local',?2)",
                rusqlite::params![id, format!("file:///D:/games/p{n}")],
            )
            .unwrap();
        }
        for (n, t) in ["game", "Demo", "new folder", "Sample Game"]
            .iter()
            .enumerate()
        {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at)
                 VALUES (?1,'game',?2,'0','1')",
                rusqlite::params![format!("x{n}"), t],
            )
            .unwrap();
        }
        let sugg = pairing_suggestions(&conn, Some("game")).unwrap();
        assert!(
            sugg.is_empty(),
            "placeholders paired {} rows; the tool's name is not an identity",
            sugg.len()
        );
    }

    /// Ten games sharing a real title must not bury the pair pairing exists for
    /// (the DLsite/f95/local triple), so cross-site pairs come first and a bucket
    /// is capped rather than emitting N·(N-1)/2 rows (#47).
    #[test]
    fn cross_site_pairs_win_and_a_bucket_is_capped() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for n in 1..=10 {
            let id = format!("l{n}");
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at)
                 VALUES (?1,'game','Garden Party','0','1')",
                rusqlite::params![id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sources (item_id, site, url) VALUES (?1,'local',?2)",
                rusqlite::params![id, format!("file:///D:/games/gp{n}")],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at)
             VALUES ('f1','game','Garden Party [v1.02]','0','1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES ('f1','f95','https://f95zone.to/threads/gp.1/')",
            [],
        )
        .unwrap();

        let sugg = pairing_suggestions(&conn, Some("game")).unwrap();
        let crosses = sugg
            .iter()
            .filter(|p| p.a_sites == "f95" || p.b_sites == "f95")
            .count();
        assert_eq!(crosses, 10, "every local copy vs the f95 thread");
        assert!(
            sugg.len() <= 12,
            "bucket is capped, got {} of 55 possible pairs",
            sugg.len()
        );
    }

    /// Field report #1: direct-file bookmarks stored site "i"/"wimg" — opening
    /// an old vault renames them to their real site, once.
    #[test]
    fn v3_migration_renames_mislabeled_cdn_sites() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('m1','post','art','0','1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES ('m1','i','https://i.4cdn.org/h/1000000000000.jpg')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES ('m1','wimg','https://wimg.rule34.xxx//images/9001/x.jpeg?9000004')",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE meta SET value = '2' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();

        init_schema(&conn).unwrap(); // simulate re-opening an old vault
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let d = get_item(&conn, "m1").unwrap().unwrap();
        let sites: Vec<String> = d.sources.iter().map(|s| s.site.clone()).collect();
        assert!(sites.contains(&"4chan".to_string()), "sites = {sites:?}");
        assert!(sites.contains(&"rule34".to_string()), "sites = {sites:?}");
    }

    /// Field report #10: the same image imported twice must surface as a dupe
    /// in the *media* view, matched by content hash.
    #[test]
    fn media_pairing_by_shared_content_hash() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, title) in [("m1", "1000000000000.jpg"), ("m2", "untitled jpeg")] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'post',?2,'0','1')",
                params![id, title],
            )
            .unwrap();
        }
        for id in ["m1", "m2"] {
            conn.execute(
                "INSERT INTO media (item_id, kind, hash, mime, data) VALUES (?1,'full','deadbeef','image/jpeg',X'00')",
                params![id],
            )
            .unwrap();
        }

        let sugg = pairing_suggestions(&conn, Some("media")).unwrap();
        assert_eq!(sugg.len(), 1);
        // the games panel must not offer media pairs
        assert!(pairing_suggestions(&conn, Some("game")).unwrap().is_empty());
    }

    /// #24: the vault meta KV round-trips and stores "empty = absent".
    #[test]
    fn meta_kv_roundtrip() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        assert_eq!(get_meta(&conn, "proxy_url"), None);
        set_meta(&conn, "proxy_url", Some("socks5://127.0.0.1:9150")).unwrap();
        assert_eq!(
            get_meta(&conn, "proxy_url").as_deref(),
            Some("socks5://127.0.0.1:9150")
        );
        set_meta(&conn, "proxy_url", None).unwrap();
        assert_eq!(get_meta(&conn, "proxy_url"), None);
    }

    /// #25: mod recipes are per-item CRUD; deleting the game takes them with it.
    #[test]
    fn mod_crud_and_cascade() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('g1','game','t','0','0')",
            [],
        )
        .unwrap();

        let m1 = add_mod(
            &conn,
            "g1",
            "MTool",
            "mtool",
            r"D:\games\Karryn\MTool.exe",
            "",
            "t1",
        )
        .unwrap();
        let m2 = add_mod(
            &conn,
            "g1",
            "Cheat Engine",
            "cheat",
            r"C:\CE\cheatengine.exe",
            "",
            "t2",
        )
        .unwrap();
        assert_eq!(list_mods(&conn, "g1").unwrap().len(), 2);
        assert!(has_mods(&conn, "g1").unwrap());
        assert_eq!(get_mod(&conn, "g1", m1).unwrap().unwrap().kind, "mtool");
        // the row is scoped to its item: another game can't touch it
        assert!(get_mod(&conn, "other", m1).unwrap().is_none());
        assert!(!delete_mod(&conn, "other", m1).unwrap());

        assert!(delete_mod(&conn, "g1", m1).unwrap());
        assert_eq!(list_mods(&conn, "g1").unwrap().len(), 1);
        assert_eq!(list_mods(&conn, "g1").unwrap()[0].id, m2);

        // #25 increment 2: deploy state round-trips
        assert!(set_mod_status(&conn, "g1", m2, "applied", Some(r#"[{"file":"a.dll"}]"#)).unwrap());
        let m = get_mod(&conn, "g1", m2).unwrap().unwrap();
        assert_eq!(m.status, "applied");
        assert!(m.manifest.unwrap().contains("a.dll"));
        assert!(set_mod_status(&conn, "g1", m2, "linked", None).unwrap());
        assert_eq!(get_mod(&conn, "g1", m2).unwrap().unwrap().status, "linked");

        delete_item(&conn, "g1").unwrap();
        assert!(list_mods(&conn, "g1").unwrap().is_empty());
        assert!(!has_mods(&conn, "g1").unwrap());
    }

    /// #14: suggestion rows survive re-inserts, delete individually, and
    /// disappear with the item (ON DELETE CASCADE).
    #[test]
    fn match_suggestions_roundtrip() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('g1','game','Summer Witch','0','1')",
            [],
        )
        .unwrap();
        put_suggestion(
            &conn,
            "g1",
            "dlsite",
            "https://dlsite/RJ1.html",
            "Summer Witch Art",
            0.92,
            "7",
        )
        .unwrap();
        put_suggestion(
            &conn,
            "g1",
            "dlsite",
            "https://dlsite/RJ1.html",
            "Summer Witch Art",
            0.93,
            "8",
        )
        .unwrap(); // replace
        put_suggestion(
            &conn,
            "g1",
            "f95",
            "https://f95zone.to/threads/sw.1/",
            "Summer Witch [renpy]",
            0.71,
            "7",
        )
        .unwrap();
        let all = list_suggestions(&conn, 10).unwrap();
        assert_eq!(all.len(), 2); // same url replaced, not doubled
        assert_eq!(all[0].confidence, 0.93);
        assert_eq!(all[0].item_title, "Summer Witch");
        delete_suggestion(&conn, "g1", "f95", "https://f95zone.to/threads/sw.1/").unwrap();
        assert_eq!(suggestions_for_item(&conn, "g1").unwrap().len(), 1);
        clear_suggestions(&conn, "g1").unwrap();
        assert!(suggestions_for_item(&conn, "g1").unwrap().is_empty());

        conn.execute("DELETE FROM items WHERE id = 'g1'", [])
            .unwrap();
        assert!(list_suggestions(&conn, 10).unwrap().is_empty());
    }

    /// #14 targeting: only games tracked solely by a local source are scanned.
    #[test]
    fn games_needing_match_targets_local_only_games() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES
             ('g1','game','Local Only','0','3'),
             ('g2','game','Has DLsite','0','2'),
             ('p1','post','Not A Game','0','1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES ('g1','local','file:///D:/games/g1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES ('g2','local','file:///D:/games/g2')",
            [],
        )
        .unwrap();
        conn.execute("INSERT INTO sources (item_id, site, url) VALUES ('g2','dlsite','https://www.dlsite.com/maniax/work/=/product_id/RJ1.html')", []).unwrap();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES ('p1','local','file:///D:/example/img.jpg')",
            [],
        )
        .unwrap();

        let ids: Vec<String> = games_needing_match(&conn)
            .unwrap()
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert_eq!(ids, vec!["g1".to_string()]);
    }

    /// #53: opening a vault written before this table gives it one, unique index
    /// and all, so a re-fetch of an old item still cannot double-list an image.
    #[test]
    fn v9_migration_adds_the_candidate_table() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('p1','post','art','0','1')",
            [],
        )
        .unwrap();
        // rewind it: a v8 vault has no candidate table at all
        conn.execute("DROP TABLE source_images", []).unwrap();
        conn.execute(
            "UPDATE meta SET value = '8' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();

        init_schema(&conn).unwrap(); // simulate re-opening an old vault
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let urls = vec!["https://booru/x/1.jpg".to_string()];
        assert_eq!(
            remember_source_images(&conn, "p1", &urls, 7),
            1,
            "the table came back from the upgrade"
        );
        assert_eq!(
            remember_source_images(&conn, "p1", &urls, 40),
            0,
            "and its unique index came with it"
        );
    }

    /// #53: a page's attachment list is remembered once per url. Re-fetching a
    /// thread lists the same images again, and that must not grow the vault.
    #[test]
    fn source_image_candidates_are_remembered_once_per_url() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for id in ["p1", "p2"] {
            conn.execute(
                "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES (?1,'post','art','0','1')",
                [id],
            )
            .unwrap();
        }
        let urls: Vec<String> = [
            "https://booru/x/1.jpg",
            "https://booru/x/2.jpg",
            "https://booru/x/1.jpg", // the page double-lists one of them
        ]
        .iter()
        .map(|u| u.to_string())
        .collect();
        assert_eq!(remember_source_images(&conn, "p1", &urls, 7), 2);
        assert_eq!(
            remember_source_images(&conn, "p1", &urls, 40),
            0,
            "a re-fetch of the same page adds nothing"
        );

        let rows = source_images_for(&conn, "p1");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].url, "https://booru/x/1.jpg");
        assert_eq!(rows[1].url, "https://booru/x/2.jpg");
        assert_eq!(rows[0].found_at, 7, "the first sighting is the one kept");

        // the same url on another item is that item's own candidate (#53's
        // unique key is per item, so reposts stay countable)
        assert_eq!(remember_source_images(&conn, "p2", &urls[..1], 8), 1);
        assert_eq!(source_images_for(&conn, "p2").len(), 1);
        assert_eq!(source_images_for(&conn, "p1").len(), 2);
    }

    /// #53: candidates keep their mime and stamps, turn "stored" once the bytes
    /// land, and disappear with the item (ON DELETE CASCADE).
    #[test]
    fn source_image_rows_roundtrip_and_follow_their_item() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('p1','post','art','0','1')",
            [],
        )
        .unwrap();
        let urls = vec!["https://booru/x/1.jpg".to_string()];
        let already = "https://booru/x/2.jpg";
        assert_eq!(remember_source_images(&conn, "p1", &urls, 1), 1);
        // only a fetch can fill mime/stored_at, so that row is written by hand:
        // the columns still have to round-trip in the order they were inserted
        conn.execute(
            "INSERT INTO source_images (item_id, url, mime, found_at, stored_at) VALUES ('p1',?1,'image/avif',2,3)",
            params![already],
        )
        .unwrap();

        let rows = source_images_for(&conn, "p1");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].url, urls[0], "insertion order, not url order");
        assert!(rows[0].mime.is_none(), "a plain candidate has no mime yet");
        assert_eq!(rows[0].found_at, 1);
        assert_eq!(rows[0].stored_at, None);
        assert_eq!(rows[1].mime.as_deref(), Some("image/avif"));
        assert_eq!(rows[1].found_at, 2);
        assert_eq!(rows[1].stored_at, Some(3));

        assert!(
            !mark_source_image_stored(&conn, "p1", "https://booru/x/never-listed.jpg", 9),
            "an url the page never listed is not this item's candidate"
        );
        assert!(mark_source_image_stored(&conn, "p1", &urls[0], 9));
        assert_eq!(source_images_for(&conn, "p1")[0].stored_at, Some(9));
        // scoped to the item: another post cannot mark this row
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at) VALUES ('p2','post','art','0','1')",
            [],
        )
        .unwrap();
        assert!(!mark_source_image_stored(&conn, "p2", &urls[0], 9));

        delete_item(&conn, "p1").unwrap();
        assert!(
            source_images_for(&conn, "p1").is_empty(),
            "deleting the item takes its candidates with it"
        );
    }
    // ---------- #106: stamps carry microseconds -------------------------------

    /// The shape every new stamp is written in: ten digits of seconds, a dot, six of
    /// microseconds. The fixed width is what lets `sort:added` order a TEXT column and still
    /// mean time order; a variable width would put `.` (which sorts before every digit) in the
    /// middle of a comparison.
    #[test]
    fn now_epoch_text_is_seconds_dot_microseconds() {
        let s = now_epoch_text();
        let (secs, us) = s
            .split_once('.')
            .expect("a stamp is seconds-dot-microseconds");
        assert_eq!(secs.len(), 10, "seconds part of {s}");
        assert_eq!(us.len(), 6, "microsecond part of {s}");
        assert!(
            secs.bytes().all(|c| c.is_ascii_digit()) && us.bytes().all(|c| c.is_ascii_digit()),
            "{s} is not all digits"
        );
    }

    /// The process-wide floor, checked where it is the only thing standing between two writes and
    /// the same stamp: callers that stamp one item at a time (`now_epoch_text` in a loop, which is
    /// what `+ archive`, `+Images` and the clip path do) never get a tie. Without the floor this fails,
    /// because 500 calls fit inside a few microseconds of the clock.
    #[test]
    fn fast_single_stamps_never_tie() {
        let stamps: Vec<String> = (0..500).map(|_| now_epoch_text()).collect();
        let unique: std::collections::HashSet<&String> = stamps.iter().collect();
        assert_eq!(
            unique.len(),
            stamps.len(),
            "{} stamps, {} distinct — two writes got the same time, so a date order has nothing to sort on",
            stamps.len(),
            unique.len()
        );
        for w in stamps.windows(2) {
            assert!(
                w[0] < w[1],
                "{} then {}: the stamps went backwards",
                w[0],
                w[1]
            );
        }
    }

    /// The cost of the floor in [`stamp_us`], measured rather than assumed: a run of fast
    /// stamps never runs more than one microsecond a stamp ahead of the wall clock.
    #[test]
    fn a_stamp_run_drifts_by_at_most_one_unit_a_write() {
        let before = clock_us();
        let stamps: Vec<String> = (0..200).map(|_| now_epoch_text()).collect();
        let after = clock_us();
        let last_us = stamps
            .last()
            .and_then(|s| s.replace('.', "").parse::<u64>().ok())
            .unwrap();
        assert!(
            last_us <= after + stamps.len() as u64,
            "200 stamps ended at {last_us} us, clock was {after} — the floor drifted more than 1 us a write"
        );
        assert!(last_us >= before, "a stamp went backwards in time");
    }

    /// The two costs of #106 at import scale, printed rather than extrapolated. Ignored because it
    /// measures: `cargo test -p goon-core stamp_drift_at_import_scale -- --ignored --nocapture`.
    ///
    /// Both numbers matter because they pull in opposite directions:
    ///
    /// | number | why it is a problem |
    /// | --- | --- |
    /// | ties in the run | two items with one stamp means `sort:added` orders them by the id hash, which is the complaint #106 was raised about |
    /// | drift ahead of the clock | a stamp ahead of the clock can name the wrong day under `added:` near midnight |
    #[test]
    #[ignore]
    fn stamp_drift_at_import_scale() {
        const N: usize = 100_000;
        let as_us = |s: &str| s.replace('.', "").parse::<u64>().unwrap();

        let before = clock_us();
        let singles: Vec<String> = (0..N).map(|_| now_epoch_text()).collect();
        let after_singles = clock_us();
        let distinct_singles = singles
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();

        let mut batch = StampBatch::new();
        let batched: Vec<String> = (0..N).map(|_| batch.next_stamp()).collect();
        let after = clock_us();
        let distinct_batched = batched
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len();

        println!("writes                 {N}");
        println!("clock before           {before}");
        println!("clock after singles    {after_singles}");
        println!("clock after batched    {after}");
        println!(
            "one stamp per call     {} distinct, last stamp {} us ahead of the clock",
            distinct_singles,
            as_us(singles.last().unwrap()).saturating_sub(after_singles)
        );
        println!(
            "one batch              {} distinct, last stamp {} us ahead of the clock",
            distinct_batched,
            as_us(batched.last().unwrap()).saturating_sub(after)
        );
    }

    /// The whole point of #106: a bulk action writing 300 items faster than the clock ticks still
    /// gives each one its own place in a date order — and the order is the order it was written.
    #[test]
    fn a_bulk_batch_never_gives_two_items_the_same_stamp() {
        let mut batch = StampBatch::new();
        let stamps: Vec<String> = (0..300).map(|_| batch.next_stamp()).collect();
        assert_eq!(stamps.len(), 300);
        assert_eq!(
            stamps
                .iter()
                .collect::<std::collections::HashSet<_>>()
                .len(),
            300,
            "a batch stamped two items alike"
        );
        for w in stamps.windows(2) {
            assert!(w[0] < w[1], "{} must sort before {} as text", w[0], w[1]);
        }
        for s in &stamps {
            assert_eq!(s.len(), 17, "{s} is not the fixed width");
        }
    }

    /// A vault written by an older build has 10-character stamps. Padding them gives the vault one
    /// shape instead of two, so the width rule stays one test rather than a set of cases about how a
    /// short stamp and a long one compare (`migrate_v14` records what was measured about the mix).
    #[test]
    fn an_old_vaults_stamps_are_padded_into_the_new_shape() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "UPDATE meta SET value = '13' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES
                 ('old_first','post','a','1760000000','1760000000'),
                 ('old_last','post','b','1760000001','1760000001'),
                 ('new_row','post','c','1760000000.500000','1760000000.500000');",
        )
        .unwrap();

        init_schema(&conn).unwrap();
        assert_eq!(
            schema_version(&conn).unwrap(),
            crate::SCHEMA_VERSION,
            "the step goes all the way to the shipped version"
        );
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT id, created_at FROM items ORDER BY created_at, id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            rows.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(),
            vec!["old_first", "new_row", "old_last"],
            "text order is not time order: {rows:?}"
        );
        assert!(
            rows.iter()
                .all(|(_, stamp)| stamp.len() == 17 && stamp.contains('.')),
            "every stamp is one width after the step: {rows:?}"
        );
    }

    /// `added:` still compares whole seconds. A stamp of `.999999` belongs to its own second, and the
    /// day filter must not read it into the next day.
    #[test]
    fn a_microsecond_stamp_keeps_its_day() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        // 2026-12-25T00:00:00Z = 1798156800.
        conn.execute_batch(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES
                 ('last_microsecond_of_the_24th','post','a','1798156799.999999','1798156799.999999'),
                 ('first_instant_of_the_25th','post','b','1798156800.000000','1798156800.000000');",
        )
        .unwrap();

        for (day, want) in [
            ("added:2026-12-24", "last_microsecond_of_the_24th"),
            ("added:2026-12-25", "first_instant_of_the_25th"),
        ] {
            let plan = query::parse(day, Scope::Media).unwrap().plan();
            let ids = page_items(&conn, Scope::Media, &plan, 10, None)
                .unwrap()
                .iter()
                .map(|i| i.id.clone())
                .collect::<Vec<_>>();
            assert_eq!(ids, vec![want], "{day} answered {ids:?}");
        }
    }

    /// #112: one gallery that arrived as several clipped links, a second gallery that
    /// arrived as two, one link that names no page, and a row that names no gallery at all.
    ///
    /// The stamps are what the grid's order reads (`updated_at DESC, items.id`), and they are
    /// set so that "the newest row of each group" is **not** the answer grouping gives: page 3
    /// carries the newest stamp, the gallery's own clip sits mid-list, and the second
    /// gallery's page 1 is older than its page 2. A grouped read that picked a group by
    /// newest stamp would fail every test in this block.
    ///
    /// Every row also carries the source row its clip left behind, on the site the link was
    /// clipped from, so a test can filter by site and see what grouping does to a **filtered**
    /// result — the half where "the entry is the group's first page" could quietly mean "the
    /// first page, whether the query matched it or not".
    type GroupRow = (
        &'static str,
        &'static str,
        i64,
        Option<&'static str>,
        Option<i64>,
        &'static str,
    );

    fn group_fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let rows: [GroupRow; 8] = [
            // id, title, stamp, group key, page, the site the link was clipped from
            (
                "p3",
                "first gallery, page 3",
                8,
                Some("ehentai:7000001"),
                Some(3),
                "ehentai",
            ),
            (
                "p2",
                "first gallery, page 2",
                7,
                Some("ehentai:7000001"),
                Some(2),
                "ehentai",
            ),
            (
                "p1",
                "first gallery, page 1",
                6,
                Some("ehentai:7000001"),
                Some(1),
                "ehentai",
            ),
            (
                "g_all",
                "the first gallery",
                5,
                Some("ehentai:7000001"),
                None,
                "ehentai",
            ),
            ("solo", "a booru post", 4, None, None, "e621"),
            (
                "b2",
                "second gallery, page 2",
                3,
                Some("ehentai:7000002"),
                Some(2),
                "exhentai",
            ),
            (
                "b1",
                "second gallery, page 1",
                2,
                Some("ehentai:7000002"),
                Some(1),
                "ehentai",
            ),
            (
                "loose",
                "a link naming no page",
                1,
                Some("exhentai:7000003"),
                None,
                "exhentai",
            ),
        ];
        for (id, title, n, key, page, site) in rows {
            let stamp = format!("{n}00.000000");
            insert_item(
                &conn,
                &Item {
                    id: id.to_string(),
                    kind: ItemKind::Gallery,
                    title: title.to_string(),
                    original_title: None,
                    circle: None,
                    status: Status::Seen,
                    dnf: false,
                    rating: None,
                    notes: String::new(),
                    version: None,
                    created_at: stamp.clone(),
                    updated_at: stamp.clone(),
                },
            )
            .unwrap();
            set_item_group(&conn, id, key, page).unwrap();
            insert_source(
                &conn,
                id,
                site,
                &format!("https://{site}.org/{id}"),
                None,
                Some(&stamp),
            )
            .unwrap();
        }
        conn
    }

    /// The card's first answer, read off one fixture: one entry per gallery, led by the
    /// gallery's own clip when there is one and by page 1 when there is not, with the number
    /// of clipped pages beside it.
    #[test]
    fn grouping_shows_one_entry_per_gallery_wearing_its_page_count() {
        let conn = group_fixture();
        let (items, _) =
            page_rows_grouped(&conn, Scope::Media, &Plan::default(), 300, None).unwrap();
        let seen: Vec<(&str, Option<i64>)> =
            items.iter().map(|i| (i.id.as_str(), i.pages)).collect();
        assert_eq!(
            seen,
            [
                // The gallery's own clip leads its three numbered pages and wears their number.
                ("g_all", Some(3)),
                // A row that names no gallery stays a row of its own, with nothing to print.
                ("solo", None),
                // Nobody clipped this gallery itself, so page 1 leads — not page 2, which is
                // the row the grid's own order would have put here.
                ("b1", Some(2)),
                // One clipped link naming no page: an entry, and no count, because nothing
                // about it measures how much of the gallery this vault holds.
                ("loose", Some(0)),
            ],
            "the grouped grid answered {seen:?}"
        );
    }

    /// The switch's off position is not "a page built the same way as the on position": it is
    /// the page this file answered before the switch existed. Pinned three ways — the rows,
    /// the silence about pages, and the statement itself, which must not read the new columns
    /// at all. That last one is what makes the claim about the code rather than about the
    /// result: two paths built by one builder would need this test forever, one path that is
    /// the old function needs it once.
    #[test]
    fn grouping_off_shows_the_rows_the_grid_showed_before_grouping() {
        let conn = group_fixture();
        let plan = Plan::default();
        let (rows, _) = page_rows(&conn, Scope::Media, &plan, 300, None).unwrap();
        assert_eq!(
            rows.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["p3", "p2", "p1", "g_all", "solo", "b2", "b1", "loose"],
            "off is every clipped row, in the order the grid has always used"
        );
        assert_eq!(
            rows.iter().map(|i| i.pages).collect::<Vec<_>>(),
            vec![None; 8],
            "the ungrouped read says nothing about pages"
        );
        let (sql, _) = page_statement(Scope::Media, &plan, None, 300);
        assert!(
            !sql.contains("group_key") && !sql.contains("group_page"),
            "the ungrouped statement reads the group columns: {sql}"
        );
    }

    /// The card's second open question, pinned as the default this work chose rather than as a
    /// ruling: a group is one entry **on screen** and never one row **in the total**, and
    /// *Select all* still selects every page. Both halves read the shipping entry points,
    /// because the numbers a person compares are `SearchPage.total` and the id list the bulk
    /// actions run on — not a count this test invented.
    #[test]
    fn a_group_is_one_tile_on_screen_but_never_one_row_in_the_total() {
        let conn = group_fixture();
        let plan = Plan::default();
        let grouped = search_items_grouped(&conn, Scope::Media, &plan, 300, None, true).unwrap();
        let plain = search_items(&conn, Scope::Media, &plan, 300, None, true).unwrap();
        assert_eq!(grouped.items.len(), 4, "four entries on screen");
        assert_eq!(plain.items.len(), 8, "eight rows with the switch off");
        assert_eq!(
            grouped.total, plain.total,
            "the count line does not move when the switch does"
        );
        assert_eq!(
            grouped.total,
            Some(8),
            "the count line counts rows, not entries"
        );
        // The half that costs a person real work: *Select all* fills from `search_item_ids`,
        // so an entry standing in front of two pages selects those two pages as well.
        let ids = search_item_ids(&conn, Scope::Media, &plan).unwrap();
        assert_eq!(ids.len(), 8, "select all answers every matched row");
        for hidden in ["p3", "p2", "b2"] {
            assert!(
                ids.iter().any(|i| i == hidden),
                "{hidden} stands behind an entry and is still selected"
            );
        }
    }

    /// Paging is where a grouped read goes wrong quietly: the cursor comes from the **entry**
    /// the page ended on, and every row standing behind that entry has to be behind it rather
    /// than waiting on page 2 under the same gallery's name.
    #[test]
    fn a_grouped_page_walk_never_shows_the_same_gallery_twice() {
        let conn = group_fixture();
        let plan = Plan::default();
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        for _ in 0..6 {
            let (items, next) =
                page_rows_grouped(&conn, Scope::Media, &plan, 2, cursor.as_ref()).unwrap();
            if items.is_empty() {
                break;
            }
            seen.extend(items.iter().map(|i| i.id.clone()));
            cursor = next;
        }
        assert_eq!(
            seen.join(","),
            "g_all,solo,b1,loose",
            "four entries, two at a time, each gallery once"
        );
    }

    /// The rule the derived table exists for: the window runs over **the rows the query
    /// matched**, so a gallery whose page 1 the query excludes still shows — at the first page
    /// it does match, wearing the number of pages it matched, while a gallery with no matched
    /// row does not show at all.
    ///
    /// `source:` is the filter here because a site term reaches the same SQL whatever shape
    /// #13 chose for the plan, so this test measures grouping rather than the shape rule.
    #[test]
    fn a_query_that_excludes_a_gallerys_first_page_shows_the_first_page_it_matched() {
        let conn = group_fixture();
        let plan = query::parse("source:exhentai", Scope::Media)
            .unwrap()
            .plan();
        let grouped = search_items_grouped(&conn, Scope::Media, &plan, 300, None, true).unwrap();
        let seen: Vec<(&str, Option<i64>)> = grouped
            .items
            .iter()
            .map(|i| (i.id.as_str(), i.pages))
            .collect();
        assert_eq!(
            seen,
            [
                // Page 1 of this gallery is on e-hentai, so the query does not match it: page
                // 2 is the entry, and it stands for one matched page, not two clipped ones.
                ("b2", Some(1)),
                ("loose", Some(0)),
            ],
            "a filtered grid: {seen:?}"
        );
        assert_eq!(grouped.total, Some(2), "the total counts the matched rows");
        let plain = search_items(&conn, Scope::Media, &plan, 300, None, false).unwrap();
        assert_eq!(plain.items.len(), 2, "the same two rows, ungrouped");
    }

    /// v19 over a vault that predates it, in the rewind form the v16, v17 and v18 tests use:
    /// `DROP COLUMN` both new columns, put the version back, and re-open. What has to be true
    /// is that the step **adds a class without moving anything**: every row a vault already
    /// holds names no gallery and carries no default, because a `DEFAULT ''` would file every
    /// clipped row ever stored into one gallery named nothing (invariant 27 — an unknown stays
    /// unknown rather than becoming a lie).
    #[test]
    fn a_vault_that_predates_the_gallery_group_names_no_gallery() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let stamp = "1798156800.000000".to_string();
        insert_item(
            &conn,
            &Item {
                id: "old".to_string(),
                kind: ItemKind::Gallery,
                title: "a clipped gallery".to_string(),
                original_title: None,
                circle: None,
                status: Status::Seen,
                dnf: false,
                rating: None,
                notes: String::new(),
                version: None,
                created_at: stamp.clone(),
                updated_at: stamp,
            },
        )
        .unwrap();
        set_item_group(&conn, "old", Some("ehentai:9000009"), Some(4)).unwrap();

        conn.execute("ALTER TABLE items DROP COLUMN group_key", [])
            .unwrap();
        conn.execute("ALTER TABLE items DROP COLUMN group_page", [])
            .unwrap();
        conn.execute(
            "UPDATE meta SET value = '18' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        assert!(
            !has_column(&conn, "items", "group_key"),
            "the rewind did not rewind, so this test would prove nothing"
        );

        init_schema(&conn).unwrap(); // the first open after this card ships
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        for col in ["group_key", "group_page"] {
            assert!(has_column(&conn, "items", col), "items.{col} missing");
            let dflt: Option<String> = conn
                .query_row(
                    "SELECT dflt_value FROM pragma_table_info('items') WHERE name = ?1",
                    params![col],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(
                dflt, None,
                "a default would name a gallery this row never named"
            );
        }
        let (key, page): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT group_key, group_page FROM items WHERE id = 'old'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (key.as_deref(), page),
            (None, None),
            "a row that predates the step is an ungrouped row"
        );

        // And the grid reads that vault the way it read it before the step: one row, no count.
        let (rows, _) =
            page_rows_grouped(&conn, Scope::Media, &Plan::default(), 300, None).unwrap();
        assert_eq!(
            rows.iter()
                .map(|i| (i.id.as_str(), i.pages))
                .collect::<Vec<_>>(),
            [("old", None)],
            "a pre-grouping vault groups nothing until something is clipped into it"
        );

        // The shape a crash actually leaves behind: one column added and the version row not
        // written yet. SQLite refuses a repeated `ADD COLUMN`, so a re-open has to finish the
        // job by adding only what is missing - and what the interrupted run already stamped
        // has to still be there when it finishes.
        set_item_group(&conn, "old", Some("ehentai:9000009"), Some(4)).unwrap();
        conn.execute("ALTER TABLE items DROP COLUMN group_page", [])
            .unwrap();
        conn.execute(
            "UPDATE meta SET value = '18' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        assert!(has_column(&conn, "items", "group_key"));
        assert!(!has_column(&conn, "items", "group_page"));
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert!(
            has_column(&conn, "items", "group_page"),
            "the pass did not finish the upgrade"
        );
        let (kept_key, kept_page): (Option<String>, Option<i64>) = conn
            .query_row(
                "SELECT group_key, group_page FROM items WHERE id = 'old'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            (kept_key.as_deref(), kept_page),
            (Some("ehentai:9000009"), None),
            "finishing the upgrade moved a row the interrupted pass had already stamped"
        );

        // And a plain re-open, with nothing missing, costs nothing.
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM items WHERE id = 'old'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(rows, 1, "a re-run neither duplicated nor dropped the row");
    }

    /// The claim the operator made: bookmark 12 of 102 and bookmark 13 of 102 must sort apart.
    /// Forty items stamped by one batch, then read back through the grid's own order.
    #[test]
    fn a_batch_of_items_keeps_its_import_order_under_sort_added() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let mut batch = StampBatch::new();
        let written: Vec<String> = (0..40)
            .map(|i| {
                let item = crate::model::Item {
                    id: format!("bulk-{i:02}"),
                    kind: crate::model::ItemKind::Post,
                    title: format!("imported {i}"),
                    original_title: None,
                    circle: None,
                    status: crate::model::Status::Seen,
                    dnf: false,
                    rating: None,
                    notes: String::new(),
                    version: None,
                    created_at: batch.next_stamp(),
                    updated_at: batch.next_stamp(),
                };
                insert_item(&conn, &item).unwrap();
                item.id
            })
            .collect();

        let asc = query::parse("sort:added:asc", Scope::Media).unwrap().plan();
        let page = page_items(&conn, Scope::Media, &asc, 100, None).unwrap();
        assert_eq!(
            page.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
            written,
            "sort:added:asc did not read the batch in the order it was written"
        );

        let desc = query::parse("sort:added:desc", Scope::Media)
            .unwrap()
            .plan();
        let page = page_items(&conn, Scope::Media, &desc, 100, None).unwrap();
        let mut expected = written.clone();
        expected.reverse();
        assert_eq!(
            page.iter().map(|i| i.id.clone()).collect::<Vec<_>>(),
            expected,
            "sort:added:desc did not read the batch newest first"
        );
    }

    /// #106's promise about cost, measured rather than argued: the grid's own date order still
    /// walks `items_updated_idx` when the stamps it sorts are `seconds.milliseconds`. The plan is
    /// printed, and what it prints is not the clean version of the claim:
    ///
    /// | line | meaning |
    /// | --- | --- |
    /// | `SCAN items USING INDEX items_updated_idx` | the stamp term is read in index order, not sorted |
    /// | `USE TEMP B-TREE FOR LAST TERM OF ORDER BY` | the `items.id` tie-break is sorted — true of `GRID_ORDER` before the millisecond existed, and the reason a page cannot be read without it |
    ///
    /// So the check is in two halves: the index must be there, and the temp B-tree must be for the
    /// **last term only**. A stamp shape that cannot be ordered as text moves that line to the whole
    /// order (`USE TEMP B-TREE FOR ORDER BY`), which is the cost this card must not add.
    #[test]
    fn a_fractional_stamp_still_walks_the_updated_index() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let mut batch = StampBatch::new();
        for i in 0..200 {
            conn.execute(
                "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES (?1,'post',?2,?3,?4)",
                params![format!("s{i:03}"), i.to_string(), batch.next_stamp(), batch.next_stamp()],
            )
            .unwrap();
        }
        let plan = explain_plan(
            &conn,
            &format!("SELECT items.id FROM items{GRID_ORDER} LIMIT 25"),
            &[],
        );
        assert!(
            plan.iter().any(|l| l.contains("items_updated_idx")),
            "the grid's date order does not use its index: {plan:?}"
        );
        let sorts: Vec<&String> = plan.iter().filter(|l| l.contains("TEMP B-TREE")).collect();
        assert_eq!(
            sorts,
            vec![&"USE TEMP B-TREE FOR LAST TERM OF ORDER BY".to_string()],
            "the stamp term must be read in index order; only the id tie-break may be sorted: {plan:?}"
        );
    }

    // ---------- #76 stage S3: the planned predicate, run -----------------------

    use crate::query::{self, Plan, Scope};

    /// A synthetic vault holding each storage shape and both states of a fact,
    /// written with this module's own helpers where they reach, so a fixture bug
    /// cannot hide a planner bug. Every id and title here is invented.
    ///
    /// The stamps here are all one width on purpose: `updated_at` is TEXT and the
    /// grid orders by it without a `CAST`, which is only the same thing as a
    /// numeric order while every stamp has the same width. That is the contract
    /// `now_epoch_text()` keeps — ten digits of seconds plus `.mmm` since #106 — and
    /// `items_updated_idx` is the index the page
    /// walks — a `CAST` there would trade that index for a sort of the whole table,
    /// which is exactly the cost `filter_scale_probe` prints for `added:`.
    ///
    /// * `q_big` / `q_small`: measured, tagged, from ehentai, stamped the same
    ///   second — which is what an importer does to a batch, and why the grid order
    ///   needs a tie-break;
    /// * `q_unprobed`: a stored row nobody ever measured, every fact column NULL.
    ///   It must answer neither `size>1gb` nor `-size>1gb` (invariant 27);
    /// * `q_video`: a vaulted video with a duration;
    /// * `q_disk`: a folder import, local source only, no vault row;
    /// * `q_game`: the one game, so a scope mistake cannot hide inside "media".
    fn query_fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO items (id, kind, title, status, created_at, updated_at) VALUES
                 ('q_big','gallery','Fixture big','seen','1760000000','1760000500'),
                 ('q_small','gallery','Fixture small','seen','1760000000','1760000500'),
                 ('q_unprobed','gallery','Fixture unprobed','seen','1760000000','1760000400'),
                 ('q_video','post','Fixture clip','seen','1760000000','1760000300'),
                 ('q_disk','gallery','Fixture folder import','seen','1760000000','1760000200'),
                 ('q_game','game','Fixture game','wishlist','1760000000','1760000600');",
        )
        .unwrap();
        for (id, site, url) in [
            ("q_big", "ehentai", "https://eh.example/fixture/1"),
            ("q_small", "ehentai", "https://eh.example/fixture/2"),
            ("q_unprobed", "gelbooru", "https://gb.example/fixture/3"),
            ("q_video", "gelbooru", "https://gb.example/fixture/4"),
            ("q_disk", "local", "file:///D:/example/fixture/q_disk.png"),
            ("q_game", "f95", "https://f95.example/fixture/5"),
        ] {
            insert_source(&conn, id, site, url, None, None).unwrap();
        }
        {
            // A prepared statement borrows the connection, so it is scoped.
            let mut media = conn
                .prepare(
                    "INSERT INTO media (item_id, kind, hash, mime, width, height, data,
                                        bytes, duration_ms, animated, probed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, x'89504e470d0a1a0a', ?7, ?8, ?9, ?10)",
                )
                .unwrap();
            // measured big, moving
            media
                .execute(params![
                    "q_big",
                    "full",
                    "fixture-hash-big",
                    "image/gif",
                    400,
                    300,
                    5_000_000_000_i64,
                    None::<i64>,
                    1,
                    "1760000000"
                ])
                .unwrap();
            // measured small, still
            media
                .execute(params![
                    "q_small",
                    "full",
                    "fixture-hash-small",
                    "image/png",
                    1_200,
                    400,
                    1_024_i64,
                    None::<i64>,
                    0,
                    "1760000000"
                ])
                .unwrap();
            // never asked: the row that must stay invisible to a fact predicate
            media
                .execute(params![
                    "q_unprobed",
                    "full",
                    "fixture-hash-unprobed",
                    "image/png",
                    None::<i64>,
                    None::<i64>,
                    None::<i64>,
                    None::<i64>,
                    None::<i64>,
                    None::<i64>
                ])
                .unwrap();
            // a vaulted video: duration yes, `animated` NULL, because a container
            // says nothing about frames and inventing 0 would make `-type:gif` a lie
            media
                .execute(params![
                    "q_video",
                    "video",
                    "fixture-hash-clip",
                    "video/mp4",
                    720,
                    480,
                    900_000_i64,
                    240_000_i64,
                    None::<i64>,
                    "1760000000"
                ])
                .unwrap();
        }
        add_item_tag(&conn, "q_big", "female:big_breasts", TYPE_CONTENT).unwrap();
        add_item_tag(&conn, "q_small", "big_breasts", TYPE_CONTENT).unwrap();
        conn
    }

    /// The ids one query selects through the S3 entry point, in grid order.
    fn matched(conn: &Connection, text: &str, scope: Scope) -> Vec<String> {
        let plan = query::parse(text, scope)
            .unwrap_or_else(|e| panic!("{text:?}: {}", e.message))
            .plan();
        search_item_ids(conn, scope, &plan).unwrap()
    }

    #[test]
    fn the_page_and_the_paired_total_come_from_one_predicate() {
        let conn = query_fixture();
        let plan = query::parse("big_breasts", Scope::Media).unwrap().plan();
        let page = search_items(&conn, Scope::Media, &plan, 300, None, true).unwrap();
        assert_eq!(page.items.len(), 2);
        // The fold match reaches both spellings: `big_breasts` and
        // `female:big_breasts` are one tag family for a bare word.
        let ids: Vec<&str> = page.items.iter().map(|i| i.id.as_str()).collect();
        assert_eq!(ids, ["q_big", "q_small"]);
        assert_eq!(
            page.total.unwrap(),
            2,
            "the count is the result, not the page"
        );
        assert!(!page.items.iter().any(|i| i.kind == "game"), "D14");
    }

    #[test]
    fn a_never_measured_item_matches_neither_a_fact_nor_its_negation() {
        let conn = query_fixture();
        // The row with NULL facts is invisible to both halves. If `-size>1gb`
        // selected it, the filter would be claiming to know the file is small.
        assert_eq!(matched(&conn, "size>1gb", Scope::Media), ["q_big"]);
        assert_eq!(
            matched(&conn, "-size>1gb", Scope::Media),
            ["q_small", "q_video"],
            "the contrary measurement, so only the two rows known to be smaller"
        );
        assert_eq!(matched(&conn, "width>1000", Scope::Media), ["q_small"]);
        assert_eq!(
            matched(&conn, "-width>1000", Scope::Media),
            ["q_big", "q_video"],
            "q_video is 720 px wide and measured; q_unprobed was never asked"
        );
        assert_eq!(matched(&conn, "length>2m", Scope::Media), ["q_video"]);
        assert_eq!(matched(&conn, "type:gif", Scope::Media), ["q_big"]);
        assert_eq!(
            matched(&conn, "-type:gif", Scope::Media),
            ["q_small"],
            "a video row keeps `animated` NULL on purpose, so it answers neither"
        );
    }

    #[test]
    fn the_total_counts_the_result_and_the_page_limits_the_rows() {
        let conn = query_fixture();
        let page = search_items(&conn, Scope::Media, &Plan::default(), 2, None, true).unwrap();
        assert_eq!(page.items.len(), 2, "the page is a page");
        assert_eq!(
            page.total.unwrap(),
            5,
            "the total is the whole media library"
        );
        assert_eq!(
            count_matches(&conn, Scope::Games, &Plan::default()).unwrap(),
            1,
            "and the games total is the games library"
        );
    }

    #[test]
    fn select_all_ids_are_the_whole_result_in_grid_order() {
        let conn = query_fixture();
        // Grid order, with the id breaking a stamp tie - and the tie is real here,
        // because both items were stamped the same second, which is what an
        // importer writes. Without the tie-break these two rows could swap between
        // page 1 and page 2 and a paged read would repeat one and drop the other.
        assert_eq!(
            matched(&conn, "", Scope::Media),
            ["q_big", "q_small", "q_unprobed", "q_video", "q_disk"]
        );
        let page = search_items(&conn, Scope::Media, &Plan::default(), 2, None, true).unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["q_big", "q_small"],
            "the page is a prefix of the select-all list, not a different set"
        );
        // Five pages of one row each, taken by cursor, and no row appears twice or
        // not at all. Page 2 is the interesting one: its cursor is `q_big`, which
        // shares its stamp with `q_small`, so only the id arm of the predicate can
        // find it.
        let mut paged: Vec<String> = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        for _ in 0..5 {
            let page = search_items(
                &conn,
                Scope::Media,
                &Plan::default(),
                1,
                cursor.as_ref(),
                true,
            )
            .unwrap();
            cursor = Some(
                page.next_cursor
                    .expect("a page of the fixture has a row, so a cursor"),
            );
            paged.extend(page.items.into_iter().map(|i| i.id));
        }
        assert_eq!(
            paged,
            matched(&conn, "", Scope::Media),
            "paging is lossless: every id exactly once, in grid order"
        );
        let past = search_items(
            &conn,
            Scope::Media,
            &Plan::default(),
            5,
            cursor.as_ref(),
            true,
        )
        .unwrap();
        assert!(
            past.items.is_empty(),
            "and the walk ends: the cursor past the last row matches nothing"
        );
        assert_eq!(
            past.total.unwrap(),
            5,
            "while the total still reports the whole result"
        );
    }

    /// The reason the grid has no offset. Read one page, delete the rows on it the
    /// way #73's *Delete selected* does, then continue the walk both ways. The
    /// cursor shows the surviving rows in order; an offset counts the survivors from
    /// the top of the list and so walks past rows nobody ever saw.
    #[test]
    fn a_bulk_delete_cannot_make_a_paged_grid_skip_rows() {
        let conn = query_fixture();
        let first = search_items(&conn, Scope::Media, &Plan::default(), 2, None, true).unwrap();
        let shown: Vec<String> = first.items.iter().map(|i| i.id.clone()).collect();
        assert_eq!(shown, ["q_big", "q_small"]);
        let cursor = first
            .next_cursor
            .clone()
            .expect("two rows on the page, so a cursor");
        conn.execute("DELETE FROM items WHERE id IN ('q_big','q_small')", [])
            .unwrap();

        // What production does: continue from the last row that was on screen.
        let next = search_items(
            &conn,
            Scope::Media,
            &Plan::default(),
            2,
            Some(&cursor),
            true,
        )
        .unwrap();
        assert_eq!(
            next.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["q_unprobed", "q_video"],
            "the next two survivors, in order, with nothing passed over"
        );
        assert_eq!(
            next.total.unwrap(),
            3,
            "and the total is still the whole result"
        );

        // What an offset would have done, kept here as the counter-example so the
        // hazard stays measurable. The same predicate, the same page size, the same
        // position in the walk - and two surviving rows are never shown.
        let sql = format!(
            "SELECT items.id FROM items{}{GRID_ORDER} LIMIT ? OFFSET ?",
            planned_where(Scope::Media, &Plan::default())
        );
        let mut stmt = conn.prepare(&sql).unwrap();
        let skipped: Vec<String> = stmt
            .query_map(params![2_i64, 2_i64], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(
            skipped,
            ["q_disk"],
            "the offset read lands past q_unprobed and q_video: two survivors the \
             user would never have reached, which is exactly what deleting 20 000 rows \
             does at 100k (filter_scale_probe prints the same effect at scale)"
        );
    }

    /// The cursor form that does **not** work, kept as a counter-example beside the
    /// one that ships, because "row-value comparison, isn't that neater" is exactly
    /// the tempting change that breaks a paged grid. SQLite compares a row value
    /// componentwise with **one** operator for every component, so
    /// `(updated_at, id) < (?, ?)` means "an earlier stamp, or the same stamp and a
    /// *smaller* id". The grid sorts the stamp DESC and the id ASC, so that second
    /// half runs the tie-break backwards and drops a row of the same batch. (It is
    /// also the case where an index cannot help: an index scan can only range-seek on
    /// a comparison whose components all sort the way the index does.)
    #[test]
    fn a_row_value_cursor_is_the_wrong_comparison_for_a_mixed_direction_order() {
        let conn = query_fixture();
        let cursor = stamp_cursor("1760000500", "q_big");
        // What ships: `AFTER_CURSOR`, `<` on the stamp and `>` on the id inside the tie.
        let page = search_items(
            &conn,
            Scope::Media,
            &Plan::default(),
            2,
            Some(&cursor),
            true,
        )
        .unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["q_small", "q_unprobed"],
            "q_small shares q_big's stamp and sorts after it on the id arm"
        );

        // The same question in row-value form: same predicate, same order, same limit.
        let sql = format!(
            "SELECT items.id FROM items{} AND (items.updated_at, items.id) < (?,?){GRID_ORDER} LIMIT ?",
            planned_where(Scope::Media, &Plan::default())
        );
        let mut stmt = conn.prepare(&sql).unwrap();
        let row_value: Vec<String> = stmt
            .query_map(params!["1760000500", "q_big", 2_i64], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        drop(stmt);
        assert_eq!(
            row_value,
            ["q_unprobed", "q_video"],
            "the shared-stamp row is gone: `(a, b) < (x, y)` compares b in the same \
             direction as a, which is the opposite of `updated_at DESC, items.id`"
        );
    }

    /// The assumption the paging and the date filters both lean on, written down as a
    /// check instead of as a comment. `GRID_ORDER` sorts `updated_at` **as stored**
    /// (TEXT), `added:`/`updated:` compare `CAST(updated_at AS INTEGER)`, and the
    /// cursor compares the same TEXT the order sorts. Those are one order only while
    /// every stamp has one width. Since #106 that width is seventeen — ten digits of
    /// seconds, a dot, six of microseconds — and it is held uniform by the v14 padding
    /// step (`an_old_vaults_stamps_are_padded_into_the_new_shape`), not by the clock. A
    /// stamp-format change would break the `ORDER BY`, the cursor and the date predicates
    /// together, and this is the test that notices.
    #[test]
    fn the_stamp_is_one_width_so_the_text_order_and_the_numeric_order_agree() {
        let stamp = now_epoch_text();
        assert_eq!(
            stamp.len(),
            17,
            "the app writes epoch seconds and microseconds as one fixed-width TEXT: {stamp}"
        );
        let (secs, us) = stamp.split_once('.').expect("seconds dot microseconds");
        assert_eq!(secs.len(), 10, "ten digits of seconds: {stamp}");
        assert_eq!(us.len(), 6, "six digits of microseconds: {stamp}");
        assert!(
            secs.bytes().all(|c| c.is_ascii_digit()) && us.bytes().all(|c| c.is_ascii_digit()),
            "and nothing else: {stamp}"
        );
        assert_eq!(
            stamp.replace('.', "").parse::<u64>().unwrap() / 1_000_000,
            secs.parse::<u64>().unwrap(),
            "the microseconds must not shift the second the stamp names"
        );

        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        // The two ends of the range epoch seconds stay ten digits wide, and the
        // counter-example: a nine-digit stamp (anything before 2001-09-09).
        for (id, at) in [
            ("w_early", "1000000000"),
            ("w_late", "9999999999"),
            ("w_legacy_nine", "999999999"),
        ] {
            conn.execute(
                "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                 VALUES (?1, 'gallery', ?2, 'seen', ?3, ?3)",
                rusqlite::params![id, format!("Fixture stamp {id}"), at],
            )
            .unwrap();
        }
        let grid = |sql_tail: &str| -> Vec<String> {
            let mut stmt = conn.prepare(sql_tail).unwrap();
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))
                .unwrap()
                .collect::<Result<Vec<_>, _>>()
                .unwrap();
            rows
        };
        let as_text = grid(&format!("SELECT items.id FROM items{GRID_ORDER}"));
        let as_number = grid(
            "SELECT items.id FROM items \
             ORDER BY CAST(items.updated_at AS INTEGER) DESC, items.id",
        );
        assert_eq!(
            as_text,
            ["w_late", "w_legacy_nine", "w_early"],
            "TEXT compares digit by digit: length only breaks a tie between a prefix and \
             its extension, so the nine-digit stamp outranks the 2001-era ten-digit stamp \
             whose first digit is 1"
        );
        assert_eq!(
            as_number,
            ["w_late", "w_early", "w_legacy_nine"],
            "as numbers they rank by time, and the nine-digit stamp is the oldest row \
             here - that flip is what a mixed-width vault would put on screen in the \
             wrong place, in the grid order and by the `added:` predicate at once"
        );

        // Same data minus the mixed-width row: the two orders are one order, which is
        // the whole reason the page may walk an index on the TEXT stamp.
        conn.execute("DELETE FROM items WHERE id = 'w_legacy_nine'", [])
            .unwrap();
        assert_eq!(
            grid(&format!("SELECT items.id FROM items{GRID_ORDER}")),
            grid(
                "SELECT items.id FROM items \
                 ORDER BY CAST(items.updated_at AS INTEGER) DESC, items.id"
            ),
            "one width, one order: TEXT and numeric agree, so cursor and predicate agree"
        );
    }

    /// The count is a second statement over the whole result, and at 100k items it is
    /// the expensive half: 90-171 ms of count against 2-4 ms of page for the same
    /// query (`filter_scale_probe`). So it is optional — and the page has to say out
    /// loud that it has no number, or a view that skipped the count would render a total
    /// it never asked for. `None`, not `Some(0)`: unknown stays unknown (invariant 27).
    #[test]
    fn a_page_without_the_count_says_it_has_no_number() {
        let conn = query_fixture();
        let plan = query::parse("big_breasts", Scope::Media).unwrap().plan();
        let counted = search_items(&conn, Scope::Media, &plan, 300, None, true).unwrap();
        let uncounted = search_items(&conn, Scope::Media, &plan, 300, None, false).unwrap();
        assert_eq!(counted.total, Some(2), "the counted shape still counts");
        assert_eq!(
            uncounted.total, None,
            "the page-only shape carries no number at all, and no zero pretending to be one"
        );
        assert_eq!(
            counted
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            uncounted
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            "the page is the same page either way: only the number is optional"
        );

        // The facts hint has to ride along even on a page with no count, because the
        // pair "nothing matched" and "nothing has been measured" is what S5 renders as
        // one sentence instead of the other (invariant 27).
        let facts = query::parse("size>1gb", Scope::Media).unwrap().plan();
        let page = search_items(&conn, Scope::Media, &facts, 300, None, false).unwrap();
        assert!(
            page.needs_facts,
            "a fact query says the vault may not have measured"
        );
        assert_eq!(page.total, None);
        assert_eq!(
            page_items(&conn, Scope::Media, &facts, 300, None)
                .unwrap()
                .len(),
            page.items.len(),
            "`page_items` is that same read with the count never built at all"
        );
    }

    /// Decision 13, measured at 100 000 items (`filter_scale_probe`, TESTING item 48):
    /// a tag a quarter of the library carries is 148 ms as a semi-join and 15 ms as a
    /// row-side probe, while a token six items carry is 0 ms as a semi-join and 101 ms as a
    /// probe. So the shape is chosen per token from the vault’s own counts — which only
    /// buys anything if the two shapes answer the same question. This is that pin, at
    /// fixture scale: same ids, same order, same count, whichever shape the rule picked.
    #[test]
    fn both_tag_shapes_answer_the_same_rows() {
        let conn = query_fixture();
        // 2 of the 5 media rows carry the tag family, so the rule picks the probe here;
        // a tag on one row (20 %) stays a semi-join. Both cases are in one fixture so the
        // threshold, not the data, is what differs between them.
        add_item_tag(&conn, "q_video", "fixture_rare_tag", TYPE_CONTENT).unwrap();
        let stats = VaultStats::new(&conn);

        for text in [
            "big_breasts",
            "fixture_rare_tag",
            "-big_breasts",
            "big_breasts -fixture_rare_tag",
            "fixture_rare_tag big_breasts",
        ] {
            let parsed = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?}: {}", e.message));
            let shaped = parsed.plan_with(&stats);
            let plain = parsed.plan();
            let ids = |plan: &Plan| search_item_ids(&conn, Scope::Media, plan).unwrap();
            assert_eq!(
                ids(&shaped),
                ids(&plain),
                "{text:?}: {shaped:#?}\nvs\n{plain:#?}"
            );
            assert_eq!(
                count_matches(&conn, Scope::Media, &shaped).unwrap(),
                count_matches(&conn, Scope::Media, &plain).unwrap(),
                "{text:?}: the paired total has to agree with the page"
            );
        }
    }

    /// The rule itself, on the same fixture: dense token → probe, rare token → the
    /// semi-join every earlier stage measured, and a **negated** token → the probe
    /// whatever the counts say, because its complement is the bulk of the library and a
    /// negated term must never become the step that drives the plan (decision 13,
    /// condition 1). Measured cost of getting this wrong at 100 000 items: 32 ms for the
    /// anti-join against 1 ms for the probe, and 29 ms against 0 ms inside an AND.
    #[test]
    fn the_shape_rule_reads_the_counts_and_negation_overrides_them() {
        let conn = query_fixture();
        add_item_tag(&conn, "q_video", "fixture_rare_tag", TYPE_CONTENT).unwrap();
        let stats = VaultStats::new(&conn);

        let dense = query::parse("big_breasts", Scope::Media)
            .unwrap()
            .plan_with(&stats);
        assert!(
            dense.sql.starts_with("EXISTS (SELECT 1 FROM item_tags")
                && !dense.sql.contains("items.id IN (SELECT"),
            "2 of 5 rows is a third or more, so this is the probe shape: {dense:#?}"
        );

        let rare = query::parse("fixture_rare_tag", Scope::Media)
            .unwrap()
            .plan_with(&stats);
        assert!(
            rare.sql.contains("items.id IN (SELECT"),
            "1 of 5 rows is under the crossover, so the semi-join stays: {rare:#?}"
        );

        // Even with the counts in hand — and even with none at all — a negated tag is a
        // probe. The `NOT EXISTS` spelling is also what the caller's negation rule already
        // prefers, so nothing has to know about the shape to wrap it correctly.
        for plan in [
            query::parse("-fixture_rare_tag", Scope::Media)
                .unwrap()
                .plan_with(&stats),
            query::parse("-fixture_rare_tag", Scope::Media)
                .unwrap()
                .plan(),
        ] {
            assert!(
                plan.sql.starts_with("NOT EXISTS (SELECT 1 FROM item_tags")
                    && !plan.sql.contains("NOT (items.id IN (SELECT"),
                "a rare tag's negation is still dense, and never an anti-join: {plan:#?}"
            );
        }

        // The note is what the probe and the S5 query diagnostic print (condition 4), so it
        // has to carry the numbers the decision was made on, and say so when there were none.
        let noted = query::parse("big_breasts fixture_rare_tag", Scope::Media)
            .unwrap()
            .plan_with(&stats);
        let printed: Vec<String> = noted.shapes.iter().map(|s| s.to_string()).collect();
        assert_eq!(
            printed,
            [
                "big_breasts: 2 of 6 items -> row probe",
                "fixture_rare_tag: 1 of 6 items -> semi-join",
            ],
            "the plan says which shape ran and on what estimate"
        );
        assert!(
            query::parse("big_breasts", Scope::Media)
                .unwrap()
                .plan()
                .shapes[0]
                .to_string()
                .contains("not estimated"),
            "a plan built without a vault says it guessed"
        );
    }

    #[test]
    fn the_view_scope_is_what_keeps_kinds_apart_not_the_query() {
        let conn = query_fixture();
        // `status:` parses only in the games grammar, and even a games plan run
        // through the media scope cannot reach a game row: the scope is AND-ed in
        // first, always. That is D14 enforced in SQL, not left to the UI.
        let games = query::parse("status:wishlist", Scope::Games)
            .unwrap()
            .plan();
        assert_eq!(matched(&conn, "status:wishlist", Scope::Games), ["q_game"]);
        assert!(
            search_item_ids(&conn, Scope::Media, &games)
                .unwrap()
                .is_empty(),
            "a games predicate cannot open the media view"
        );
        assert!(
            query::parse("status:wishlist", Scope::Media).is_err(),
            "and the media grammar never accepts the word in the first place"
        );
    }

    #[test]
    fn the_tag_cloud_and_the_site_counts_follow_the_query() {
        let conn = query_fixture();
        let all = top_tags_matching(&conn, Scope::Media, &Plan::default(), 10).unwrap();
        // One row per **folded** tag, because that is what a bare tag term
        // matches: `q_big`'s `female:big_breasts` and `q_small`'s `big_breasts`
        // are one family, so the rail says 2 and the grid really shows 2. The
        // site's longer spelling is not a second chip promising 1 and delivering 2.
        assert_eq!(
            all.iter()
                .map(|t| (t.name.as_str(), t.count))
                .collect::<Vec<_>>(),
            [("big_breasts", 2)]
        );
        // Narrow the result and the rail narrows with it: a tag that only exists
        // on excluded rows is not a suggestion, it is a dead end.
        let gelbooru = query::parse("source:gelbooru", Scope::Media)
            .unwrap()
            .plan();
        assert!(
            top_tags_matching(&conn, Scope::Media, &gelbooru, 10)
                .unwrap()
                .is_empty(),
            "neither tagged item came from gelbooru"
        );
        let sites = counts_by_site_matching(&conn, Scope::Media, &Plan::default()).unwrap();
        assert_eq!(
            sites
                .iter()
                .map(|s| (s.site.as_str(), s.count))
                .collect::<Vec<_>>(),
            [("ehentai", 2), ("gelbooru", 2), ("local", 1)]
        );
        let folder = query::parse("stored:local-only", Scope::Media)
            .unwrap()
            .plan();
        assert_eq!(
            counts_by_site_matching(&conn, Scope::Media, &folder)
                .unwrap()
                .iter()
                .map(|s| (s.site.as_str(), s.count))
                .collect::<Vec<_>>(),
            [("local", 1)]
        );
    }

    #[test]
    fn a_query_reading_unmeasured_facts_says_so_on_the_page() {
        let conn = query_fixture();
        let facts = query::parse("size>1gb", Scope::Media).unwrap().plan();
        assert!(
            search_items(&conn, Scope::Media, &facts, 300, None, true)
                .unwrap()
                .needs_facts,
            "a zero from this predicate is not yet an answer"
        );
        let plain = query::parse("big_breasts", Scope::Media).unwrap().plan();
        assert!(
            !search_items(&conn, Scope::Media, &plain, 300, None, true)
                .unwrap()
                .needs_facts,
            "and a tag query does not get to claim the vault is unmeasured"
        );
    }

    #[test]
    fn the_scope_is_anded_before_the_plan_never_replaced_by_it() {
        assert_eq!(
            planned_where(Scope::Games, &Plan::default()),
            " WHERE items.kind = 'game'"
        );
        let plan = query::parse("big_breasts", Scope::Media).unwrap().plan();
        let where_sql = planned_where(Scope::Media, &plan);
        assert!(
            where_sql.starts_with(" WHERE items.kind IN ('gallery','post') AND ("),
            "{where_sql}"
        );
        assert!(where_sql.ends_with(')'), "{where_sql}");
    }

    // ---------- #76 stage S4: the candidate list, counted against the query ----

    /// The candidates for a half-typed box, as (token, kind, count).
    fn suggestions(
        conn: &Connection,
        text: &str,
        scope: Scope,
    ) -> Vec<(String, &'static str, Option<i64>)> {
        let ctx = query::parse_suggestion(text, scope)
            .unwrap_or_else(|| panic!("{text:?} must have a token to complete"));
        suggest(conn, scope, &ctx, 20)
            .unwrap()
            .into_iter()
            .map(|s| (s.token, s.kind, s.count))
            .collect()
    }

    #[test]
    fn a_half_typed_word_offers_the_grammar_first_and_the_vault_second() {
        let conn = query_fixture();
        let rows = suggestions(&conn, "stor", Scope::Media);
        assert_eq!(
            rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
            ["stored:"],
            "the keyword comes first, and it is offered with its colon"
        );
        assert_eq!(rows[0].1, "keyword");
        assert_eq!(
            rows[0].2, None,
            "a word of the grammar is not a fact about this vault, so it gets no number"
        );
        // The tags of this vault come through with a count. One row per folded
        // name: e-hentai's `female:big_breasts` and a gelbooru-style
        // `big_breasts` are one tag family to a bare word, which is exactly what
        // `tag:"…"` exists to override.
        let rows = suggestions(&conn, "big", Scope::Media);
        assert_eq!(
            rows.iter().map(|r| (r.0.as_str(), r.2)).collect::<Vec<_>>(),
            [("big_breasts", Some(2))]
        );
    }

    #[test]
    fn the_suggestion_for_a_closed_keyword_is_grammar_and_never_a_made_up_number() {
        let conn = query_fixture();
        // #110 changed what a closed value row *may* carry: `type:video` is a fact this
        // vault can answer, so its number is now read from the vault — the #110 tests
        // below pin those numbers. What this test still owns is the grammar half: a
        // keyword word is never a number, and a **typed number is never completed**.
        assert_eq!(
            suggestions(&conn, "size", Scope::Media),
            [("size:".to_string(), "keyword", None)],
            "the bare word is grammar: it gets its colon, and no number"
        );
        assert!(
            suggestions(&conn, "size>10", Scope::Media).is_empty(),
            "a half-typed number stays a half-typed number: completing `size>10` to any
             band would be inventing the rest of the person's own number (#76's ruling,
             kept whole by #110 — bands appear only while *nothing* is typed)"
        );
        let games = suggestions(&conn, "status:", Scope::Games);
        assert!(games.len() >= 5, "the Games pipeline's own states");
        assert!(games.iter().all(|r| r.0.starts_with("status:")));
    }

    #[test]
    fn a_site_completion_counts_through_the_same_sql_the_query_would_run() {
        let conn = query_fixture();
        let rows = suggestions(&conn, "source:e", Scope::Media);
        assert_eq!(rows, [("source:ehentai".to_string(), "site", Some(2))]);
        // Narrow the box and the candidate narrows with it: after the folder
        // predicate, ehentai is not an answer any more, and offering it anyway is
        // the dead-end chip the old rails were known for.
        assert!(
            suggestions(&conn, "stored:local-only source:e", Scope::Media).is_empty(),
            "no ehentai row is local-only"
        );
    }

    #[test]
    fn the_minus_being_typed_survives_into_the_completion() {
        let conn = query_fixture();
        assert_eq!(
            suggestions(&conn, "-has:t", Scope::Media)
                .into_iter()
                .map(|r| r.0)
                .collect::<Vec<_>>(),
            ["-has:thumb", "-has:tags"],
            "both values that start with `t`, and the minus stays on all of them"
        );
    }

    #[test]
    fn a_bare_minus_offers_the_grammar_and_the_tags_with_the_minus_on() {
        // #89: typing `-` is how the exclude queue gets written, so it has to answer
        // with candidates instead of an empty box.
        let conn = query_fixture();
        let rows = suggestions(&conn, "-", Scope::Media);
        assert!(
            rows.iter().all(|r| r.0.starts_with('-')),
            "the minus stays on every candidate: {rows:?}"
        );
        assert!(
            rows.iter().any(|r| r.1 == "keyword"),
            "the grammar is on offer: {rows:?}"
        );
        assert!(
            rows.iter().any(|r| r.1 == "tag" && r.0 == "-big_breasts"),
            "and the vault's own tags: {rows:?}"
        );
    }

    /// A vault in which the word being typed ranks **below** the rows the suggester is
    /// allowed to read, which is the shape that made #95 answer nothing. It is built on
    /// its own because the counts are the point: fifteen tags on all twenty items answer
    /// 20 each, so they fill any pool, while `lactation` and `paizuri` answer 1.
    fn crowded_tag_fixture() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for i in 0..20 {
            conn.execute(
                "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                 VALUES (?1, 'gallery', ?2, 'seen', '1760000000', '1760000000')",
                params![format!("c{i}"), format!("Fixture item {i}")],
            )
            .unwrap();
        }
        for t in 0..15 {
            for i in 0..20 {
                add_item_tag(&conn, &format!("c{i}"), &format!("hot{t}"), TYPE_CONTENT).unwrap();
            }
        }
        add_item_tag(&conn, "c0", "lactation", TYPE_CONTENT).unwrap();
        add_item_tag(&conn, "c1", "paizuri", TYPE_CONTENT).unwrap();
        conn
    }

    #[test]
    fn a_rare_tag_answers_its_prefix_though_it_ranks_below_the_pool() {
        // #95, and the **measured** cause: the twelve rows the suggester used to read and
        // then filter in memory do not hold either word, so the prefix could never reach
        // them however exactly it was typed.
        let conn = crowded_tag_fixture();
        let pool = top_tags_matching(&conn, Scope::Media, &Plan::default(), 12).unwrap();
        assert_eq!(pool.len(), 12, "the pool is the limit, not the library");
        let names: Vec<&str> = pool.iter().map(|t| t.name.as_str()).collect();
        assert!(
            !names.contains(&"lactation") && !names.contains(&"paizuri"),
            "neither word is in the pool the in-memory filter used to choose from: {names:?}"
        );
        // 12 is the limit the desktop command passes. With the prefix in the statement,
        // all three of the operator's prefixes answer.
        for typed in ["lac", "pai", "paizuri"] {
            let ctx = query::parse_suggestion(typed, Scope::Media).unwrap();
            let rows = suggest(&conn, Scope::Media, &ctx, 12).unwrap();
            let word = if typed.starts_with("pai") {
                "paizuri"
            } else {
                "lactation"
            };
            assert!(
                rows.iter()
                    .any(|r| r.token == word && r.kind == "tag" && r.count == Some(1)),
                "`{typed}` answers {rows:?}"
            );
        }
    }

    /// One candidate as these tables read it: the token, its kind, and the count it prints —
    /// `None` when the row shows no number. Named because the tuple is hard to read in six
    /// places and clippy says so too.
    type Candidate = (&'static str, &'static str, Option<i64>);

    #[test]
    fn the_six_prefixes_the_card_names_all_answer() {
        // #95's acceptance list, each with and without the leading `-`.
        let conn = query_fixture();
        for id in ["q_big", "q_small"] {
            add_item_tag(&conn, id, "sub:tag", TYPE_CONTENT).unwrap();
        }
        let cases: [(&str, &[Candidate]); 6] = [
            ("ta", &[("tag:", "keyword", None)]),
            (
                "sub",
                &[("sub:", "field", None), ("sub:tag", "tag", Some(2))],
            ),
            ("sub:ta", &[("sub:tag", "tag", Some(2))]),
            ("-ta", &[("-tag:", "keyword", None)]),
            (
                "-sub",
                &[("-sub:", "field", None), ("-sub:tag", "tag", Some(2))],
            ),
            ("-sub:ta", &[("-sub:tag", "tag", Some(2))]),
        ];
        for (typed, want) in cases {
            assert_eq!(
                suggestions(&conn, typed, Scope::Media),
                want.iter()
                    .map(|(t, k, c)| (t.to_string(), *k, *c))
                    .collect::<Vec<_>>(),
                "`{typed}` in a vault that spells `sub:tag`"
            );
        }
    }

    #[test]
    fn a_colon_prefix_completes_to_the_word_that_selects_those_rows() {
        // A namespace the fold knows completes to the fold, because that is the bare term
        // selecting the same rows; a namespace it does not know keeps its own spelling,
        // because the stripped word would select nothing at all.
        let conn = query_fixture();
        add_item_tag(&conn, "q_big", "sub:tag", TYPE_CONTENT).unwrap();
        assert_eq!(
            suggestions(&conn, "female:big", Scope::Media),
            [("female:big_breasts".to_string(), "tag", Some(1))],
            "the spelling the typing named, with the count that term selects"
        );
        assert_eq!(
            suggestions(&conn, "sub:t", Scope::Media),
            [("sub:tag".to_string(), "tag", Some(1))],
            "not `tag`, which is a term matching no row here"
        );
        // A field word nobody spells in this vault is no candidate at all: inventing a
        // `zzz:` is the same lie invariant 27 refuses about counts.
        assert!(
            suggestions(&conn, "zzz", Scope::Media).is_empty(),
            "nothing to complete"
        );
    }

    #[test]
    fn a_prefix_a_site_spelling_carries_completes_to_the_whole_family() {
        // `fem` reaches the family through `female:big_breasts`, and the word it can promise
        // is the fold, so the number has to be the family's: the term the box ends up running
        // is `big_breasts`, which selects **both** spellings (#95).
        let conn = query_fixture();
        assert_eq!(
            suggestions(&conn, "fem", Scope::Media),
            [
                ("female:".to_string(), "field", None),
                ("big_breasts".to_string(), "tag", Some(2)),
            ],
            "the family word, with the count the family word selects"
        );
        // The count the term prints, measured the same way: pressing Enter on `big_breasts`
        // is this many rows, which is what the row above promises.
        let plan = query::parse("big_breasts", Scope::Media).unwrap().plan();
        assert_eq!(count_matches(&conn, Scope::Media, &plan).unwrap(), 2);
    }

    #[test]
    fn a_word_two_tags_share_shows_no_number_rather_than_one_of_them() {
        // Two names, one fold, two tag types: each group counts only its own rows while the
        // bare term selects both groups, so printing either count would print a number Enter
        // does not return. The word still completes (#95).
        let conn = query_fixture();
        add_item_tag(&conn, "q_video", "FEMALE:big_breasts", TYPE_USER_STATUS).unwrap();
        assert_eq!(
            suggestions(&conn, "big", Scope::Media),
            [("big_breasts".to_string(), "tag", None)],
            "the word is on offer, the number is not"
        );
    }

    #[test]
    fn a_colon_prefix_that_reaches_two_spellings_answers_two_numbers() {
        // `LIKE` is case-insensitive and `=` is not, so one colon prefix reaches both
        // `female:big_breasts` and `FEMALE:big_breasts` — two spellings, one fold — while the
        // term the box completes to selects **one** of them. Grouping those two spellings
        // together would print the family's number beside a word Enter answers for one
        // spelling (invariant 27). Each spelling is its own row, with its own count (#95).
        let conn = query_fixture();
        add_item_tag(&conn, "q_video", "FEMALE:big_breasts", TYPE_CONTENT).unwrap();
        assert_eq!(
            suggestions(&conn, "female:big", Scope::Media),
            [
                ("FEMALE:big_breasts".to_string(), "tag", Some(1)),
                ("female:big_breasts".to_string(), "tag", Some(1)),
            ],
            "two spellings, two rows, each wearing the count its own term prints"
        );
        // Measured, not asserted: each of those two numbers is what the completed term answers.
        for (term, want) in [("FEMALE:big_breasts", 1), ("female:big_breasts", 1)] {
            let plan = query::parse(term, Scope::Media).unwrap().plan();
            assert_eq!(
                count_matches(&conn, Scope::Media, &plan).unwrap(),
                want,
                "{term}"
            );
        }
    }

    #[test]
    fn a_prefix_broader_than_the_family_cap_ranks_only_what_it_considered() {
        // The cap is a cost decision, so it is pinned as behaviour rather than left in a
        // comment. The fixture spells `SUGGEST_FAMILY_CAP + 50` families under one prefix, and
        // the most common word sorts **after** the ones the cap walks, so the list is a partial
        // ranking and the test says so out loud. What it still promises is that every number
        // printed is the number that same term answers (invariant 27).
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for i in 0..(SUGGEST_FAMILY_CAP + 50) {
            conn.execute(
                "INSERT INTO items (id, kind, title, status, created_at, updated_at)
                 VALUES (?1, 'gallery', ?2, 'seen', '1760000000', '1760000000')",
                params![format!("k{i}"), format!("Fixture item {i}")],
            )
            .unwrap();
        }
        for f in 0..SUGGEST_FAMILY_CAP {
            add_item_tag(&conn, "k0", &format!("fam{f:03}"), TYPE_CONTENT).unwrap();
        }
        // The five-item word sorts after every family the cap walks, so it is the one the
        // ranking never sees.
        for i in 0..5 {
            add_item_tag(&conn, &format!("k{i}"), "fam999", TYPE_CONTENT).unwrap();
        }
        // A limit wider than the cap shows the cut directly: the read groups exactly the cap's
        // worth of families and no more, so anything spelled outside them is not there at all.
        let wide = tags_matching_prefix(&conn, Scope::Media, &Plan::default(), "fam", 400).unwrap();
        assert_eq!(
            wide.len() as i64,
            SUGGEST_FAMILY_CAP,
            "the read considered {} families, not the {} this vault spells",
            wide.len(),
            SUGGEST_FAMILY_CAP + 50
        );
        // A keystroke asks for twelve of them, and each number it prints is its own term's.
        let rows = &wide[..12];
        let want: Vec<String> = (0..12).map(|i| format!("fam{i:03}")).collect();
        assert_eq!(
            rows.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
            want.iter().map(String::as_str).collect::<Vec<_>>(),
            "the first families in fold order, each at its own count"
        );
        for row in rows {
            let plan = query::parse(&row.name, Scope::Media).unwrap().plan();
            assert_eq!(
                count_matches(&conn, Scope::Media, &plan).unwrap(),
                row.count,
                "{} answers its own number",
                row.name
            );
        }
        // And the skipped word is real: five items carry it, and the box never saw it.
        let plan = query::parse("fam999", Scope::Media).unwrap().plan();
        assert_eq!(count_matches(&conn, Scope::Media, &plan).unwrap(), 5);
        assert!(
            !wide.iter().any(|t| t.name == "fam999"),
            "the cap walked past the most common word, which is what bounding costs"
        );
    }

    #[test]
    fn an_extension_completion_reads_the_tag_the_grammar_reads() {
        let conn = query_fixture();
        set_item_extension_tag(&conn, "q_big", "https://eh.example/fixture/1.gif").unwrap();
        assert_eq!(
            suggestions(&conn, "ext:g", Scope::Media),
            [("ext:gif".to_string(), "tag", Some(1))]
        );
        // The content tags are not extension values, and they must not leak in:
        // `ext:female:big_breasts` is a predicate that can never be true.
        assert!(
            suggestions(&conn, "ext:big", Scope::Media).is_empty(),
            "big_breasts is a content tag, not a file name"
        );
    }

    // ---------- #110: the meta tags — named predicates with real numbers ----------

    #[test]
    fn the_meta_tag_bands_are_whole_predicates_named_once() {
        // Every band is a term the grammar already accepts — no new spelling exists to
        // drift — and the list is closed: only the three keywords the card's first set
        // names, and nothing for the view that has no originals to measure.
        for (key, bands) in [
            ("size", computed_bands("size", Scope::Media)),
            ("length", computed_bands("length", Scope::Media)),
            ("width", computed_bands("width", Scope::Media)),
        ] {
            assert!(!bands.is_empty(), "{key} has bands to offer");
            for band in bands {
                let token = format!("{key}:{band}");
                let plan = query::parse(&token, Scope::Media).unwrap().plan();
                assert!(
                    !plan.sql.is_empty(),
                    "{token} must select rows, not order them"
                );
            }
        }
        // The set is fixed, not derived from the vault: `height:` has no band because
        // no fact column backs it, and inventing a band for it is inventing a fact.
        assert!(computed_bands("height", Scope::Media).is_empty());
        assert!(computed_bands("ratio", Scope::Media).is_empty());
        // And the Games view has no originals to size, length or widen.
        for key in ["size", "length", "width"] {
            assert!(
                computed_bands(key, Scope::Games).is_empty(),
                "{key}: in the Games view is a row about a fact that view cannot answer"
            );
        }
    }

    #[test]
    fn the_computed_set_is_what_the_box_offers_and_nothing_else() {
        // `filter_scale_probe` prices `COMPUTED_SET`, so the measured list must be exactly
        // what the box wears numbers with: `closed_values` of the three fact keywords plus
        // `computed_bands`, nothing added and nothing left out. One list, two readers —
        // the probe cannot quietly measure a set the box stopped offering.
        for key in ["type", "has", "stored"] {
            for v in closed_values(key) {
                let token = format!("{key}:{v}");
                assert!(
                    query::COMPUTED_SET.contains(&token.as_str()),
                    "{token} is counted at the box but missing from the measured set"
                );
            }
        }
        for key in ["size", "length", "width"] {
            for b in computed_bands(key, Scope::Media) {
                let token = format!("{key}:{b}");
                assert!(
                    query::COMPUTED_SET.contains(&token.as_str()),
                    "{token} is offered with a number but missing from the measured set"
                );
            }
        }
        for token in query::COMPUTED_SET {
            let (key, rest) = token
                .split_once(':')
                .unwrap_or_else(|| panic!("{token} is keyword:value, or it does not belong"));
            let offered = (matches!(key, "type" | "has" | "stored")
                && closed_values(key).contains(&rest))
                || computed_bands(key, Scope::Media).contains(&rest);
            assert!(offered, "{token} is measured but the box never offers it");
        }
    }

    #[test]
    fn a_box_with_no_value_typed_offers_the_facts_with_real_numbers() {
        // `query_fixture` in numbers: q_big is a 5 GB animated gif 400 px wide, q_small
        // a 1 024 B still png 1 200 px, q_video a 240 s 900 KB 720 px video, q_unprobed
        // holds nothing measured, q_disk is a bare file source. Every number asserted
        // here is the number the card says the row must wear.
        let conn = query_fixture();
        assert_eq!(
            suggestions(&conn, "type:", Scope::Media),
            [
                ("type:video".to_string(), "value", Some(1)),
                ("type:image".to_string(), "value", Some(1)),
                ("type:gif".to_string(), "value", Some(1)),
            ],
            "the grammar's list, in its order, each wearing its fact's real count"
        );
        assert_eq!(
            suggestions(&conn, "size:", Scope::Media),
            [
                ("size:>100mb".to_string(), "computed", Some(1)),
                ("size:<1mb".to_string(), "computed", Some(2)),
            ],
            "the two named bands: q_big over 100 MB; under 1 MB are q_small (1 024 B) **and** \
             the clip — its 900 KB container is a size the vault measured, and the band counts \
             it like any other row"
        );
        assert_eq!(
            suggestions(&conn, "length:", Scope::Media),
            [("length:>1m".to_string(), "computed", Some(1))],
            "q_video runs 240 s; the under-10-s band answers **none** here — the two \
             pictures hold no duration at all — and a zero row is the dead-end chip, so it goes"
        );
        assert!(
            suggestions(&conn, "width:", Scope::Media).is_empty(),
            "the widest thing this vault measured is 1 200 px: `width:>1920` answers \
             none, and the honest list is empty, not a row wearing a 0"
        );
        assert_eq!(
            suggestions(&conn, "has:", Scope::Media),
            [("has:tags".to_string(), "value", Some(2))],
            "two items carry tags; no item carries a thumb, so that row is dropped"
        );
    }

    #[test]
    fn every_number_on_the_candidate_list_is_the_number_enter_prints() {
        // Invariant 27, run rather than promised: for every counted row of every box
        // below, retype the box the way the click leaves it — base plus the row's own
        // token — and count what Enter would answer. Same fixture, same connection,
        // two code paths, one agreement per row.
        let conn = query_fixture();
        for box_text in [
            "type:",
            "size:",
            "length:",
            "has:",
            "stored:",
            "-type:",
            "big_breasts type:",
            "source:ehentai size:",
            "female:big_breasts length:",
        ] {
            let rows = suggestions(&conn, box_text, Scope::Media);
            let base = box_text.rsplit_once(' ').map_or("", |(b, _)| b);
            for (token, _kind, count) in rows {
                let Some(c) = count else { continue };
                let full = if base.is_empty() {
                    token.clone()
                } else {
                    format!("{base} {token}")
                };
                let plan = query::parse(&full, Scope::Media).unwrap().plan();
                assert_eq!(
                    count_matches(&conn, Scope::Media, &plan).unwrap(),
                    c,
                    "row `{token}` of box {box_text:?} promises {c}, Enter answers otherwise"
                );
            }
        }
    }

    #[test]
    fn a_band_counts_the_query_typed_and_not_the_library() {
        // The base is the whole point of #110's numbers: the same box narrowed by a tag
        // loses the row that tag leaves empty, and keeps only the band the narrowed
        // query really answers.
        let conn = query_fixture();
        let open = suggestions(&conn, "size:", Scope::Media);
        assert_eq!(
            open.len(),
            2,
            "both bands answer something in the whole library"
        );
        let scoped = suggestions(&conn, "female:big_breasts size:", Scope::Media);
        assert_eq!(
            scoped,
            [("size:>100mb".to_string(), "computed", Some(1))],
            "under `female:big_breasts` only q_big answers, only the big band survives, \
             and `size:<1mb` is gone — its scoped count is 0: {}",
            count_matches(
                &conn,
                Scope::Media,
                &query::parse("female:big_breasts size:<1mb", Scope::Media)
                    .unwrap()
                    .plan()
            )
            .unwrap()
        );
    }

    #[test]
    fn the_games_view_gets_no_bands_and_only_facts_it_can_answer() {
        // Every row this card adds is a read over the vault. In the Games view the
        // media facts (type, thumbs, size, length, width) answer nothing about a game
        // directory — those lists are empty, not rows wearing zeros. What survives is
        // the one fact the view does hold: where the entry lives. `q_game` is an f95
        // link with no local copy, so `stored:link` wears a real 1 — the same honest
        // rule as the Media view, applied to the facts this view actually has.
        let conn = query_fixture();
        for box_text in ["size:", "length:", "width:", "type:", "has:"] {
            let rows = suggestions(&conn, box_text, Scope::Games);
            assert!(
                rows.is_empty(),
                "{box_text} in the Games view answers none of the one game's facts: {rows:?}"
            );
        }
        assert_eq!(
            suggestions(&conn, "stored:", Scope::Games),
            [("stored:link".to_string(), "value", Some(1))],
            "the fact the Games view does hold, counted like any other row"
        );
    }

    #[test]
    fn minus_keeps_the_meta_tags_and_their_numbers_countable() {
        // Typing `-` is how exclusions are written (#89); the bands and values must stay
        // on offer with the minus, counted through the grammar's own contrary arm — the
        // equality with Enter is pinned by the invariant-27 test above, this one pins
        // the shape: the minus on every token, a number on every row.
        let conn = query_fixture();
        let rows = suggestions(&conn, "-type:", Scope::Media);
        assert_eq!(
            rows.iter().map(|r| r.0.as_str()).collect::<Vec<_>>(),
            ["-type:video", "-type:image", "-type:gif"],
            "the minus survives into every completion"
        );
        assert!(
            rows.iter().all(|r| matches!(r.2, Some(n) if n > 0)),
            "every excluded row is countable through the contrary arm: {rows:?}"
        );
    }

    // ---------- #76 stage S7: what the facts job reads, and what it writes ----

    /// An item row with nothing measured on it, so a test can say "this is a vault
    /// from before stage S7" without writing the INSERT four times.
    fn bare_item(conn: &Connection, id: &str, kind: &str) {
        conn.execute(
            "INSERT INTO items (id, kind, title, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'seen', '1760000000', '1760000100')",
            params![id, kind, format!("Fixture {id}")],
        )
        .unwrap();
    }

    /// The one fact query worth asking a stored video: how long it runs. The answer
    /// is the container's own `mvhd` number — timescale included — and the row is
    /// stamped read, so the next run does not read it again.
    #[test]
    fn a_stored_videos_length_comes_from_its_own_atoms() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        bare_item(&conn, "s_front", "post");
        let file = crate::facts::fixtures::mp4_index_first();
        assert!(crate::media::put_video(
            &conn,
            "s_front",
            "video/mp4",
            &file
        ));
        let (dur, probed): (Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT duration_ms, probed_at FROM media WHERE item_id = 's_front'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(dur, None, "put_video stores bytes, it measures nothing");
        assert_eq!(probed, None, "and the row is waiting to be asked");

        let scan = refine_stored_facts(&conn, 20).unwrap();
        assert_eq!(
            (
                scan.scanned,
                scan.video,
                scan.durations,
                scan.unknown_duration
            ),
            (1, 1, 1, 0)
        );
        let (dur, note): (Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT duration_ms, probe_note FROM media WHERE item_id = 's_front'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(dur, Some(12_345), "12 345 ticks at timescale 1000");
        assert_eq!(note, None, "a row that answered has nothing to explain");

        let again = refine_stored_facts(&conn, 20).unwrap();
        assert_eq!(again.scanned, 0, "the row was asked once, and said yes");
    }

    /// The other mp4 layout, and the one that makes the second read necessary: the
    /// body first and the index at the very end, past anything a head slice reaches.
    /// The head provably contains no index, so the only way this can answer is the
    /// read of the file's end.
    #[test]
    fn a_video_indexed_at_the_end_is_measured_from_the_end() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        bare_item(&conn, "s_end", "post");
        let (file, moov_at) = crate::facts::fixtures::mp4_index_last();
        assert!(moov_at > crate::facts::HEAD_CAP as usize);
        assert!(crate::media::put_video(&conn, "s_end", "video/mp4", &file));

        let scan = refine_stored_facts(&conn, 20).unwrap();
        assert_eq!((scan.scanned, scan.durations), (1, 1));
        let dur: Option<i64> = conn
            .query_row(
                "SELECT duration_ms FROM media WHERE item_id = 's_end'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dur, Some(45_000), "the tail atom's own number");
    }

    /// A container that stops before its atoms finish is **not** a zero-length video:
    /// `duration_ms` stays NULL, `probed_at` is still stamped so nobody re-reads the
    /// same broken file, and the note says which part refused. Both layouts, because
    /// a cut file can lose its index at either end.
    #[test]
    fn a_truncated_container_answers_nothing_and_is_never_asked_again() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        bare_item(&conn, "s_cut_head", "post");
        bare_item(&conn, "s_cut_tail", "post");
        // index at the front, cut inside the movie header
        let mut front = crate::facts::fixtures::mp4_index_first();
        front.truncate(crate::facts::fixtures::ftyp().len() + 20);
        assert!(crate::media::put_video(
            &conn,
            "s_cut_head",
            "video/mp4",
            &front
        ));
        // index at the end, cut 20 bytes into it
        let (mut back, moov_at) = crate::facts::fixtures::mp4_index_last();
        back.truncate(moov_at + 20);
        assert!(crate::media::put_video(
            &conn,
            "s_cut_tail",
            "video/mp4",
            &back
        ));

        let scan = refine_stored_facts(&conn, 20).unwrap();
        assert_eq!(
            (scan.scanned, scan.durations, scan.unknown_duration),
            (2, 0, 2),
            "asked twice, answered never — and none of it is a 0"
        );
        let rows: Vec<(String, Option<i64>, Option<String>)> = conn
            .prepare("SELECT item_id, duration_ms, probe_note FROM media ORDER BY item_id")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(rows.len(), 2);
        for (id, dur, note) in rows {
            assert_eq!(dur, None, "{id}: a broken file is not a 0 second video");
            let note = note.unwrap_or_else(|| panic!("{id}: the refusal has to be named"));
            assert!(note.contains(crate::facts::NOTES_NO_ATOMS), "{id}: {note}");
        }
        assert_eq!(refine_stored_facts(&conn, 20).unwrap().scanned, 0);
    }

    /// An image is read **whole**, not head-capped: the motion answer lives in the
    /// frame table, which runs to the end of the file. A fixture whose second frame
    /// starts past the read cap turns a capped read into a lie ("still"), so this
    /// assertion is the reason the stored pass does not slice images.
    #[test]
    fn a_stored_gif_is_read_whole_because_motion_lives_past_the_header() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        bare_item(&conn, "s_gif", "gallery");
        let file = crate::facts::fixtures::gif_second_frame_beyond_head();
        assert!(file.len() > crate::facts::HEAD_CAP as usize);
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
             VALUES ('s_gif', 'full', 'fixture-gif', 'image/gif', ?1, ?2)",
            params![file, file.len() as i64],
        )
        .unwrap();

        let scan = refine_stored_facts(&conn, 20).unwrap();
        assert_eq!(
            (scan.scanned, scan.dims, scan.animated, scan.still),
            (1, 1, 1, 0),
            "moving, at the size its own header says"
        );
        let (animated, w): (Option<i64>, Option<i64>) = conn
            .query_row(
                "SELECT animated, width FROM media WHERE item_id = 's_gif'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(animated, Some(1), "two frames is an animation");
        assert_eq!(w, Some(4));
        // The bytes fact was already exact when the row was written, and a pass that
        // cannot answer must not erase it.
        assert_eq!(
            conn.query_row::<i64, _, _>(
                "SELECT bytes FROM media WHERE item_id = 's_gif'",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            file.len() as i64
        );
    }

    /// Resumability at the row level: a pass bounded to two rows leaves the third
    /// waiting, the next pass finds exactly that one, and nothing is read twice.
    /// `probed_at` is the marker for that, so the second run is cheap even on a
    /// library of ten thousand rows.
    #[test]
    fn the_stored_pass_measures_each_row_once_across_a_bounded_run() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let file = crate::facts::fixtures::mp4_index_first();
        for n in 1..=3 {
            let id = format!("s_r{n}");
            bare_item(&conn, &id, "post");
            assert!(crate::media::put_video(&conn, &id, "video/mp4", &file));
        }
        let read = |limit: usize| -> usize { refine_stored_facts(&conn, limit).unwrap().scanned };
        assert_eq!(read(2), 2, "the limit is a limit");
        assert_eq!(
            conn.query_row::<i64, _, _>(
                "SELECT COUNT(*) FROM media WHERE probed_at IS NOT NULL",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            2
        );
        assert_eq!(read(2), 1, "and it resumes where the last pass stopped");
        assert_eq!(read(2), 0, "until there is nothing left to ask");
        assert_eq!(
            conn.query_row::<i64, _, _>(
                "SELECT COUNT(*) FROM media WHERE duration_ms = 12345",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            3,
            "every row was measured, none twice"
        );
    }

    /// #76 S7 should-fix, in the vault. A row in the shape the review found:
    /// written by a build that stamped `probed_at` and left `animated = NULL` for a
    /// format its reader did not know. Hand-inserted, because the **current** writers
    /// cannot produce this shape any more — which is precisely why the sweep that fixes
    /// it is allowed to be one-time. Returns the stamp it was written with, so a test
    /// can prove the sweep did not roll it back.
    fn mute_stamped_full(conn: &Connection, id: &str, mime: &str, bytes: &[u8]) -> String {
        bare_item(conn, id, "gallery");
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes, animated, probed_at)
             VALUES (?1, 'full', ?2, ?3, ?4, ?5, NULL, '1760000000')",
            params![id, format!("fixture-{id}"), mime, bytes, bytes.len() as i64],
        )
        .unwrap();
        conn.query_row(
            "SELECT probed_at FROM media WHERE item_id = ?1",
            params![id],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// `(animated, probed_at, probe_note)` for one item's `full` row.
    fn motion_row(conn: &Connection, id: &str) -> (Option<i64>, Option<String>, Option<String>) {
        conn.query_row(
            "SELECT animated, probed_at, probe_note FROM media WHERE item_id = ?1 AND kind = 'full'",
            params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    /// The value a finished sweep leaves in `meta`, spelled the way the writer spells it
    /// so a version bump does not quietly invalidate the assertions about the shape.
    fn done_marker() -> String {
        format!("{MOTION_DONE_PREFIX}{MOTION_READER_VERSION}")
    }

    /// Every `full` row's id, in sweep order.
    fn full_row_ids(conn: &Connection) -> Vec<i64> {
        conn.prepare("SELECT id FROM media WHERE kind = 'full' ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get::<_, i64>(0))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
    }

    /// The operator's vault, in miniature: a stamped jpeg that answers nothing because
    /// the build that wrote it did not know jpeg has no animation mechanism. Re-reading
    /// those bytes once gives the row its fact — and the sweep touches that one column,
    /// leaves the stamp alone, and takes no row that belongs to `refine_stored_facts`.
    #[test]
    fn stamped_stills_that_never_answered_motion_are_read_once() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let jpg = crate::facts::fixtures::jpeg_still();
        let jpeg_stamp = mute_stamped_full(&conn, "m_jpeg", "image/jpeg", &jpg);
        // A second mute row whose bytes genuinely cannot answer: a gif header with no
        // frame table after it, which is what a cut-off download leaves behind.
        let cut_stamp = mute_stamped_full(&conn, "m_cut", "image/gif", b"GIF89a");
        // A bmp that was never stamped at all: the stored pass owns that row, and a
        // sweep that reached for it would be reading the same file twice per job.
        bare_item(&conn, "m_unread", "gallery");
        let bmp = crate::facts::fixtures::bmp_still();
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
             VALUES ('m_unread', 'full', 'fixture-unread', 'image/bmp', ?1, ?2)",
            params![bmp, bmp.len() as i64],
        )
        .unwrap();

        let one = backfill_motion_facts(&conn, 20).unwrap();
        assert_eq!(
            (one.scanned, one.derived, one.mute),
            (2, 1, 1),
            "two mute rows read, one answered, one still cannot say"
        );
        assert!(
            one.finished,
            "and the sweep reached the end of the candidate set"
        );
        assert!(!one.already_ran);

        let (animated, stamp, note) = motion_row(&conn, "m_jpeg");
        assert_eq!(animated, Some(0), "the container said what it always said");
        assert_eq!(
            stamp.as_deref(),
            Some(jpeg_stamp.as_str()),
            "probed_at was not rolled back"
        );
        assert_eq!(
            note, None,
            "and a row with a fact has no apology written into it"
        );
        let (animated, stamp, note) = motion_row(&conn, "m_cut");
        assert_eq!(
            animated, None,
            "a container that cannot answer is not talked into one"
        );
        assert_eq!(stamp.as_deref(), Some(cut_stamp.as_str()));
        assert_eq!(note, None, "this pass does not write probe_note at all");
        let (animated, stamp, _) = motion_row(&conn, "m_unread");
        assert_eq!(animated, None);
        assert_eq!(
            stamp, None,
            "the stored pass's row stayed the stored pass's row"
        );

        // The marker is what makes this one-time rather than permanent rent.
        assert_eq!(
            get_meta(&conn, MOTION_CURSOR_KEY).as_deref(),
            Some(done_marker().as_str()),
            "the sweep remembers finishing, under the reader's version"
        );
        let two = backfill_motion_facts(&conn, 20).unwrap();
        assert_eq!(
            two,
            MotionBackfill {
                finished: true,
                already_ran: true,
                ..Default::default()
            },
            "run two reads nothing at all, so the job cannot become O(library) forever"
        );
        // And the stored pass still has its own work to do on the row it owns.
        assert_eq!(refine_stored_facts(&conn, 20).unwrap().scanned, 1);
        let (animated, _, _) = motion_row(&conn, "m_unread");
        assert_eq!(
            animated,
            Some(0),
            "answered by the pass that reads un-stamped rows"
        );
    }

    /// Bounded and resumable, and in the direction that matters: the cursor is written
    /// **after** the rows it stands for, so an interrupt re-reads a batch instead of
    /// skipping one. A sweep that skipped would silently leave the operator's jpegs mute
    /// behind a `done` marker, which is the failure this whole pass exists to prevent.
    #[test]
    fn the_motion_sweep_is_bounded_and_never_runs_its_cursor_ahead_of_its_writes() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let jpg = crate::facts::fixtures::jpeg_still();
        for n in 1..=5 {
            mute_stamped_full(&conn, &format!("m{n}"), "image/jpeg", &jpg);
        }
        let ids = full_row_ids(&conn);
        assert_eq!(ids.len(), 5);

        // The limit is a limit, and the marker never names a row the pass did not write.
        let first = backfill_motion_facts(&conn, 2).unwrap();
        assert_eq!(
            (first.scanned, first.derived, first.finished),
            (2, 2, false)
        );
        assert_eq!(
            get_meta(&conn, MOTION_CURSOR_KEY).as_deref(),
            Some(ids[1].to_string().as_str()),
            "the cursor is the last row this pass finished, not the last one it looked at"
        );
        let answered: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM media WHERE animated IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            answered, 2,
            "and everything at or below it really is answered"
        );

        let at = std::time::Instant::now();
        let mut seen = 0usize;
        let mut derived = 0usize;
        loop {
            let pass = backfill_motion_facts(&conn, 2).unwrap();
            seen += pass.scanned;
            derived += pass.derived;
            if pass.finished {
                break;
            }
        }
        let ms = at.elapsed().as_millis();
        // Nothing skipped (5 left to read, 5 read) and nothing read twice.
        assert_eq!(
            (seen, derived),
            (3, 3),
            "the resume picked up exactly where it stopped"
        );

        let still_mute: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM media WHERE animated IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            still_mute, 0,
            "every stamped mute row in the vault gained its fact"
        );
        assert_eq!(
            get_meta(&conn, MOTION_CURSOR_KEY).as_deref(),
            Some(done_marker().as_str())
        );
        assert_eq!(backfill_motion_facts(&conn, 20).unwrap().scanned, 0);
        // Printed, not asserted: what one vault of mute stills costs, in the profile this
        // test happens to run in. The claim these docs quote is the shape — once per
        // reader version, `limit` rows per batch — the milliseconds are this machine's.
        println!(
            "motion re-derive over {} mute stills ({} bytes each): {ms} ms, {:.2} ms per row",
            5,
            jpg.len(),
            ms as f64 / 5.0
        );

        // A cursor that says "up to here I have been" is honoured: wipe every answer and
        // hand the marker row 3, and the next pass reads rows 4 and 5 only.
        conn.execute("UPDATE media SET animated = NULL", [])
            .unwrap();
        set_meta(&conn, MOTION_CURSOR_KEY, Some(&ids[2].to_string())).unwrap();
        let resumed = backfill_motion_facts(&conn, 20).unwrap();
        assert_eq!(
            (resumed.scanned, resumed.derived),
            (2, 2),
            "rows 1 to 3 were behind the cursor and stayed behind it"
        );

        // Garbage in the marker costs a re-read, never a skip: the sweep starts from the
        // front and finds every mute row in the library, including ones an earlier cursor
        // had walked past. This is the difference between a vault measured twice and one
        // that quietly never gets measured.
        conn.execute("UPDATE media SET animated = NULL", [])
            .unwrap();
        set_meta(&conn, MOTION_CURSOR_KEY, Some("not-a-cursor")).unwrap();
        let restarted = backfill_motion_facts(&conn, 20).unwrap();
        assert_eq!(
            (restarted.scanned, restarted.derived),
            (5, 5),
            "a lost cursor means start over, not assume done"
        );
        assert_eq!(
            get_meta(&conn, MOTION_CURSOR_KEY).as_deref(),
            Some(done_marker().as_str())
        );
    }

    /// What re-opens a finished sweep, and what does not. One-time means *once per thing
    /// the reader can answer*: a `done` written by an older reader re-sweeps the mute
    /// class it left behind, a `done` from a newer one (a vault opened by a downgrade)
    /// stays closed, and a marker this build cannot read at all is treated as the oldest
    /// possible one — work done twice beats a class of rows never read.
    #[test]
    fn the_motion_marker_reopens_only_for_a_reader_that_has_learned_a_format() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let jpg = crate::facts::fixtures::jpeg_still();
        mute_stamped_full(&conn, "m_old", "image/jpeg", &jpg);

        set_meta(&conn, MOTION_CURSOR_KEY, Some("done:0")).unwrap();
        let old = backfill_motion_facts(&conn, 20).unwrap();
        assert_eq!(
            (old.scanned, old.derived, old.already_ran),
            (1, 1, false),
            "a sweep under an older reader version runs again"
        );
        assert_eq!(
            get_meta(&conn, MOTION_CURSOR_KEY).as_deref(),
            Some("done:1"),
            "and it is remembered under this build's version"
        );

        set_meta(&conn, MOTION_CURSOR_KEY, Some("done:99")).unwrap();
        let newer = backfill_motion_facts(&conn, 20).unwrap();
        assert!(
            newer.already_ran,
            "a build that knew at least as much already read this vault"
        );
        assert_eq!((newer.scanned, newer.derived), (0, 0));

        set_meta(&conn, MOTION_CURSOR_KEY, Some("done:")).unwrap();
        mute_stamped_full(&conn, "m_cut2", "image/gif", b"GIF89a");
        let unread_marker = backfill_motion_facts(&conn, 20).unwrap();
        assert_eq!(
            (
                unread_marker.scanned,
                unread_marker.derived,
                unread_marker.mute
            ),
            (1, 0, 1),
            "an unreadable version reads as version 0, so the sweep ran again"
        );
        assert_eq!(
            get_meta(&conn, MOTION_CURSOR_KEY).as_deref(),
            Some(done_marker().as_str())
        );
    }

    /// Where an `extension` tag may come from, in order: a source url that names a
    /// file, then the mime of bytes the vault holds (sniffed from those bytes at
    /// store time). Never from a folder's path — the disk probe is what decides that
    /// one, because only it can see the file. The counts are what the UI shows.
    #[test]
    fn an_extension_tag_comes_from_the_name_then_the_mime_and_never_a_guess() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        bare_item(&conn, "e_url", "gallery");
        insert_source(
            &conn,
            "e_url",
            "gelbooru",
            "https://cdn.example/9/99/fixture.jpg?token=1",
            None,
            None,
        )
        .unwrap();
        bare_item(&conn, "e_mime", "gallery");
        // a post page names no file; the stored bytes do
        insert_source(
            &conn,
            "e_mime",
            "gelbooru",
            "https://gb.example/fixture/77",
            None,
            None,
        )
        .unwrap();
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
             VALUES ('e_mime', 'full', 'fixture-mime', 'image/gif', ?1, ?2)",
            params![crate::facts::fixtures::gif_frames(1), 35_i64],
        )
        .unwrap();
        bare_item(&conn, "e_dir", "game");
        // A folder's own name holds a dot. Tagging it would invent `ext:who`.
        insert_source(
            &conn,
            "e_dir",
            "local",
            "file:///D:/Games/Doctor.Who",
            None,
            None,
        )
        .unwrap();
        bare_item(&conn, "e_none", "game");
        insert_source(
            &conn,
            "e_none",
            "f95",
            "https://f95.example/fixture/9",
            None,
            None,
        )
        .unwrap();

        let first = backfill_extension_tags(&conn, 3).unwrap();
        assert_eq!(
            (first.scanned, first.finished),
            (3, false),
            "the limit bounds the sweep, and it says it is not finished"
        );
        let rest = backfill_extension_tags(&conn, 50).unwrap();
        assert_eq!(
            (rest.scanned, rest.finished),
            (1, false),
            "one candidate was left in this sweep"
        );
        let over = backfill_extension_tags(&conn, 50).unwrap();
        assert_eq!(
            (over.scanned, over.finished),
            (0, true),
            "the empty batch is how the sweep says it is over"
        );

        let named = |id: &str| -> Option<String> {
            conn.query_row(
                "SELECT t.name FROM item_tags AS it
                 JOIN tags AS t ON t.id = it.tag_id
                 JOIN tag_types AS tt ON tt.id = t.type_id
                 WHERE it.item_id = ?1 AND tt.key = 'extension'",
                params![id],
                |r| r.get(0),
            )
            .ok()
        };
        assert_eq!(named("e_url").as_deref(), Some("jpg"));
        assert_eq!(named("e_mime").as_deref(), Some("gif"));
        assert_eq!(named("e_none"), None, "nothing to ask, nothing to write");
        assert_eq!(
            named("e_dir"),
            None,
            "a folder is not a .who file, whatever its name says"
        );
        assert_eq!(
            (
                first.from_url + rest.from_url,
                first.from_mime + rest.from_mime
            ),
            (1, 1)
        );
        assert_eq!(first.ignorant + rest.ignorant, 2);
        // The cursor is reset at the end of a sweep, so an item an import left
        // extension-less afterwards is picked up by the next one — and so are the
        // items this sweep could not answer for, because nothing here can know they
        // will stay unanswered. Re-asking two items is cheaper than a library of
        // items that never get their turn.
        bare_item(&conn, "e_late", "gallery");
        insert_source(
            &conn,
            "e_late",
            "ehentai",
            "https://eh.example/fixture/z.webm",
            None,
            None,
        )
        .unwrap();
        let again = backfill_extension_tags(&conn, 50).unwrap();
        assert_eq!((again.scanned, again.from_url, again.ignorant), (3, 1, 2));
        assert_eq!(named("e_late").as_deref(), Some("webm"));
    }

    /// The point of the whole stage, asked as a user asks it: a vault the job has
    /// run over answers the measured queries, and the page stops saying "not
    /// measured yet" because the sentence would now be false.
    #[test]
    fn a_measured_vault_answers_the_facts_queries_and_stops_apologising() {
        let conn = query_fixture();
        let ask = |text: &str| -> (Vec<String>, bool) {
            let plan = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?}: {}", e.message))
                .plan();
            let page = search_items(&conn, Scope::Media, &plan, 300, None, true).unwrap();
            (
                page.items.iter().map(|i| i.id.clone()).collect(),
                page.needs_facts,
            )
        };
        // Before: every fact-shaped question is a promise, not an answer.
        assert!(ask("ext:gif").1, "no extension tag exists in this vault");
        assert!(ask("size>100mb").1);

        // What the desktop job does, done here with the same primitives: read the
        // stored originals, and stamp every source the job cannot learn more from.
        refine_stored_facts(&conn, 50).unwrap();
        let pending: Vec<i64> = conn
            .prepare("SELECT id FROM sources WHERE probed_at IS NULL ORDER BY id")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect();
        assert_eq!(pending.len(), 6, "the fixture has six un-probed sources");
        for id in pending {
            record_source_facts(
                &conn,
                id,
                &SourceFacts::default(),
                Some("this test stands where the network pass would"),
            )
            .unwrap();
        }
        backfill_extension_tags(&conn, 50).unwrap();

        assert_eq!(ask("ext:gif").0, ["q_big"], "the gif is the gif");
        assert_eq!(ask("type:video").0, ["q_video"]);
        assert_eq!(ask("size>100mb").0, ["q_big"]);
        assert_eq!(ask("length>30s").0, ["q_video"]);
        for text in ["ext:gif", "size>100mb", "length>30s", "type:video"] {
            assert!(
                !ask(text).1,
                "{text}: the job has been over every row, so the apology is now a lie"
            );
        }
        // The rows nobody can answer for are still invisible, in both directions:
        // `q_disk` (a folder import, no bytes, no name) and `q_game` (out of scope).
        assert_eq!(
            matched(&conn, "-ext:gif", Scope::Media),
            ["q_small", "q_unprobed", "q_video"],
            "not-a-gif is only true of the files whose name is known"
        );
    }

    /// The same two questions on a vault nobody has measured. Both directions of
    /// `ext:` match nothing, because nothing is written down — the same honesty a
    /// NULL size already keeps, and the reason `-ext:gif` cannot be a plain `NOT`.
    #[test]
    fn an_unmeasured_vault_answers_no_extension_query_in_either_direction() {
        let conn = query_fixture();
        assert!(matched(&conn, "ext:gif", Scope::Media).is_empty());
        assert!(
            matched(&conn, "-ext:gif", Scope::Media).is_empty(),
            "an unwritten name is not evidence of a different one"
        );
        let plan = query::parse("-ext:gif", Scope::Media).unwrap().plan();
        assert!(
            search_items(&conn, Scope::Media, &plan, 300, None, true)
                .unwrap()
                .needs_facts,
            "and the page is allowed to say so"
        );
    }

    // ---------- #90: the order, and the cursor that walks it ----------

    /// The grid's order exists as one hand-written string and as a generated clause,
    /// and this pins that they are the same text: the page, the select-all id list and
    /// this probe's counter-example are three readers of one order, and a fallback that
    /// drifts from the generated one means they quietly disagree.
    #[test]
    fn the_grid_order_is_the_generated_sort_clause() {
        assert_eq!(Sort::order_clause(Sort::GRID), GRID_ORDER);
        assert_eq!(Sort::order_clause(Plan::default().order()), GRID_ORDER);
    }

    /// The generated cursor for the grid's own order is the string that shipped before
    /// #90 added a builder: same `<` on the stamp, same `>` on the id inside the tie,
    /// same three binds in the same order. A clause that merely read *equivalently*
    /// would let the shipping paging statement change shape without anyone noticing.
    #[test]
    fn the_default_cursor_is_what_after_clause_builds() {
        let cursor = stamp_cursor("1760000500", "q_big");
        let (clause, params) = after_clause(Sort::GRID, &cursor).expect("a grid-order cursor");
        assert_eq!(clause, AFTER_CURSOR, "{clause}");
        assert_eq!(
            params,
            vec![
                Value::Text("1760000500".into()),
                Value::Text("1760000500".into()),
                Value::Text("q_big".into()),
            ],
            "stamp, stamp, id - the same three binds in the same order"
        );
    }

    /// Reads every page by cursor. A paging bug shows up here as a row seen twice or
    /// never at all, which is the failure that matters, rather than as a wrong first
    /// page. The page bound is the guard: a broken cursor would otherwise loop forever.
    fn walk(conn: &Connection, plan: &Plan, limit: i64) -> Vec<String> {
        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        for _ in 0..64 {
            let page =
                search_items(conn, Scope::Media, plan, limit, cursor.as_ref(), false).unwrap();
            if page.items.is_empty() {
                return seen;
            }
            seen.extend(page.items.into_iter().map(|i| i.id));
            cursor = page.next_cursor;
        }
        panic!("the walk never ended after 64 pages of {limit}: {seen:?}");
    }

    /// The kept columns answer exactly what the live definitions answer, row by row
    /// over the rich fixture (#97): the v12 trigger has to have stored the very
    /// expression the filters read, not something that happens to agree today. The
    /// fixture is the strongest case available offline because it was written through
    /// the ordinary helpers — the trigger is being checked on writes it was never
    /// told about.
    #[test]
    fn the_fact_key_columns_answer_the_definitions_row_by_row() {
        let conn = query_fixture();
        let defs = [
            ("fact_bytes", crate::query::fact_key("bytes")),
            ("fact_duration_ms", crate::query::fact_key("duration_ms")),
            ("fact_width", crate::query::fact_key("width")),
            ("fact_source", crate::query::source_key()),
            // #109: the tag count is a kept key on the same terms — the trigger stores the
            // one definition, so this row-by-row walk over a fixture written through the
            // ordinary helpers is what says the two never come apart.
            ("fact_tags", crate::query::tag_count_key()),
        ];
        for (col, expr) in defs {
            let mismatch: i64 = conn
                .query_row(
                    &format!(
                        "SELECT count(*) FROM items WHERE \
                         ({col} IS NULL) <> ({expr} IS NULL) OR \
                         ({col} IS NOT NULL AND {expr} IS NOT NULL AND {col} <> {expr})"
                    ),
                    [],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(mismatch, 0, "{col} disagrees with its definition");
        }
        // The equality above must not be earned by every column being NULL everywhere:
        // the fixture carries measured rows, and the order tests below pin their values.
        let measured: i64 = conn
            .query_row(
                "SELECT count(*) FROM items WHERE fact_bytes IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(measured > 0, "no fixture row has a measured size");
        let sited: i64 = conn
            .query_row(
                "SELECT count(*) FROM items WHERE fact_source IS NOT NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(sited > 0, "no fixture row has a source URL");
        // #109: the count is never NULL, and the fixture has both ends of it — some rows
        // carry tags, some carry none. An identity that held because every row answered 0
        // would be worth nothing, so both halves are said out loud.
        let null_tags: i64 = conn
            .query_row(
                "SELECT count(*) FROM items WHERE fact_tags IS NULL",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            null_tags, 0,
            "an item with no tags has a counted answer of zero, not a missing one"
        );
        let tagged: i64 = conn
            .query_row("SELECT count(*) FROM items WHERE fact_tags > 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(
            tagged > 0,
            "no fixture row carries a tag, so the count identity above is vacuous"
        );
        let untagged: i64 = conn
            .query_row("SELECT count(*) FROM items WHERE fact_tags = 0", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(
            untagged > 0,
            "every fixture row carries a tag, so a counted zero goes untested here"
        );
    }

    /// The columns follow **every** fact write, and only those: a stored row added,
    /// changed, or deleted moves the key; a thumbnail never does (it is not an
    /// original); a source added, measured, moved to another item, or removed moves
    /// it on both sides of the move (#97 — this is what the triggers are for, so no
    /// write site has to remember to refresh anything).
    #[test]
    fn the_fact_key_columns_follow_every_fact_write() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for id in ["it1", "it2"] {
            conn.execute(
                "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES (?1,'post','t','0','0')",
                params![id],
            )
            .unwrap();
        }
        let key = |item: &str, col: &str| -> Option<i64> {
            conn.query_row(
                &format!("SELECT {col} FROM items WHERE id = ?1"),
                params![item],
                |r| r.get(0),
            )
            .unwrap()
        };
        assert_eq!(key("it1", "fact_bytes"), None, "nothing measured yet");
        let src: Option<String> = conn
            .query_row("SELECT fact_source FROM items WHERE id = 'it1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(src, None, "no source yet");

        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,width,data,bytes) VALUES \
             ('it1','full','h1','video/mp4',10,X'00',100)",
            [],
        )
        .unwrap();
        assert_eq!(key("it1", "fact_bytes"), Some(100));
        assert_eq!(key("it1", "fact_width"), Some(10));

        // A thumbnail is not an original: its bytes must not join the key.
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('it1','thumb','h2','image/jpeg',X'00',9999)",
            [],
        )
        .unwrap();
        assert_eq!(
            key("it1", "fact_bytes"),
            Some(100),
            "a tile is not media bytes"
        );

        conn.execute("UPDATE media SET bytes = 300 WHERE hash = 'h1'", [])
            .unwrap();
        assert_eq!(key("it1", "fact_bytes"), Some(300));
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('it1','full','h3','video/mp4',X'00',500)",
            [],
        )
        .unwrap();
        assert_eq!(key("it1", "fact_bytes"), Some(500), "MAX over both rows");
        conn.execute("DELETE FROM media WHERE hash = 'h3'", [])
            .unwrap();
        assert_eq!(key("it1", "fact_bytes"), Some(300), "and back when it goes");

        conn.execute(
            "INSERT INTO sources (item_id,site,url) VALUES ('it1','z','http://z/1')",
            [],
        )
        .unwrap();
        let src: Option<String> = conn
            .query_row("SELECT fact_source FROM items WHERE id = 'it1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            src.as_deref(),
            Some("http://z/1"),
            "a source names the item's place, by its URL (#107)"
        );

        conn.execute(
            "INSERT INTO sources (item_id,site,url,bytes) VALUES ('it1','a','http://a/1',400)",
            [],
        )
        .unwrap();
        assert_eq!(key("it1", "fact_bytes"), Some(400), "the bigger side wins");
        let src: Option<String> = conn
            .query_row("SELECT fact_source FROM items WHERE id = 'it1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            src.as_deref(),
            Some("http://z/1"),
            "the key is the **first source the vault was given**, not the alphabetically \
             smallest URL — 'a' arrived second and 'z' keeps the item's place"
        );

        // Move the 'a' source to the other item: BOTH sides recompute — the receiver
        // gains the URL, the giver keeps its own first one (and its size falls back to
        // the media row).
        conn.execute(
            "UPDATE sources SET item_id = 'it2' WHERE url = 'http://a/1'",
            [],
        )
        .unwrap();
        let src1: Option<String> = conn
            .query_row("SELECT fact_source FROM items WHERE id = 'it1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            src1.as_deref(),
            Some("http://z/1"),
            "the giver keeps its own remaining source"
        );
        assert_eq!(key("it1", "fact_bytes"), Some(300));
        let src2: Option<String> = conn
            .query_row("SELECT fact_source FROM items WHERE id = 'it2'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(src2.as_deref(), Some("http://a/1"));
        assert_eq!(key("it2", "fact_bytes"), Some(400));

        // Deleting the item itself cascades over the fact rows; the trigger fires on
        // rows whose item is already gone and updates nothing, which is the harmless
        // side of the design — the surviving item's keys must not move.
        conn.execute("DELETE FROM items WHERE id = 'it2'", [])
            .unwrap();
        assert_eq!(key("it1", "fact_bytes"), Some(300));
    }

    /// #107's definition, with a row that makes each half of it matter: the source the vault was
    /// given first has to win over an alphabetically smaller URL that arrived later, and a source
    /// with an empty URL has to be skipped rather than becoming the item's place.
    #[test]
    fn the_source_key_is_the_first_non_empty_source_url() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES ('one','post','t','0','0')",
            [],
        )
        .unwrap();
        for url in ["", "http://b/1", "http://a/1"] {
            conn.execute(
                "INSERT INTO sources (item_id,site,url) VALUES ('one','x',?1)",
                params![url],
            )
            .unwrap();
        }
        let src: Option<String> = conn
            .query_row("SELECT fact_source FROM items WHERE id = 'one'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(
            src.as_deref(),
            Some("http://b/1"),
            "the empty URL is skipped and the first real one wins, whatever its text"
        );

        // And the definition the trigger stored is the one the query box reads: the same
        // subquery, row by row.
        let mismatch: i64 = conn
            .query_row(
                &format!(
                    "SELECT count(*) FROM items WHERE fact_source IS NOT NULL AND \
                     fact_source <> {}",
                    crate::query::source_key()
                ),
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(mismatch, 0, "the stored key is not the definition");
    }

    /// The watched column list, measured rather than read. Since the key **is** a URL, an edit to
    /// `sources.url` has to move the item's place in `sort:source`; a trigger list that watches
    /// `site` but not `url` leaves the old URL in the column, and this is the check that notices.
    #[test]
    fn editing_a_sources_url_moves_the_items_place() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES ('one','post','t','0','0')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id,site,url) VALUES ('one','x','http://old/1')",
            [],
        )
        .unwrap();
        let read = |conn: &Connection| -> Option<String> {
            conn.query_row("SELECT fact_source FROM items WHERE id = 'one'", [], |r| {
                r.get(0)
            })
            .unwrap()
        };
        assert_eq!(read(&conn).as_deref(), Some("http://old/1"));

        conn.execute(
            "UPDATE sources SET url = 'http://new/1' WHERE item_id = 'one'",
            [],
        )
        .unwrap();
        assert_eq!(
            read(&conn).as_deref(),
            Some("http://new/1"),
            "the kept key still holds a URL the vault no longer has"
        );

        // Clearing the only URL leaves the item with no source to sort by, which is the
        // same state as having no source at all: the column goes NULL, it does not keep
        // the last real URL.
        conn.execute("UPDATE sources SET url = '' WHERE item_id = 'one'", [])
            .unwrap();
        assert_eq!(
            read(&conn),
            None,
            "an emptied URL must not leave a stale place in the order"
        );
    }

    /// A vault written by an older build holds a **site slug** in `fact_source`. v15 re-derives
    /// every row from the new definition and rebuilds the trigger bodies, so the column, the
    /// triggers and the next write all speak URLs.
    #[test]
    fn an_old_vaults_source_keys_are_re_derived_from_urls() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "UPDATE meta SET value = '14' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        conn.execute_batch(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES
                 ('stale','post','t','1760000000.000000','1760000000.000000');
             INSERT INTO sources (item_id,site,url) VALUES ('stale','ehentai','https://e-hentai/g/1');",
        )
        .unwrap();
        // The old step's output, written by hand: the slug, as v12 would have stored it.
        conn.execute(
            "UPDATE items SET fact_source = 'ehentai' WHERE id = 'stale'",
            [],
        )
        .unwrap();
        assert_eq!(
            conn.query_row::<String, _, _>(
                "SELECT fact_source FROM items WHERE id = 'stale'",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            "ehentai",
            "the fixture is the stale shape it claims to be"
        );

        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(
            conn.query_row::<String, _, _>(
                "SELECT fact_source FROM items WHERE id = 'stale'",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            "https://e-hentai/g/1",
            "the slug survived the step"
        );

        // And the rebuilt trigger still follows a write, on both tables. A stale trigger body
        // would keep the URL, so this is the part that says the triggers were rebuilt rather
        // than the column alone.
        conn.execute(
            "INSERT INTO sources (item_id,site,url) VALUES ('stale','gelbooru','https://g/9')",
            [],
        )
        .unwrap();
        assert_eq!(
            conn.query_row::<String, _, _>(
                "SELECT fact_source FROM items WHERE id = 'stale'",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            "https://e-hentai/g/1",
            "a second source must not move the first one's place"
        );
        conn.execute("DELETE FROM sources WHERE site = 'ehentai'", [])
            .unwrap();
        assert_eq!(
            conn.query_row::<String, _, _>(
                "SELECT fact_source FROM items WHERE id = 'stale'",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            "https://g/9",
            "the delete did not recompute the key"
        );
    }

    /// The card's other half, measured: a vault carried across the step still answers
    /// `sort:source` by walking its shipped index in **both** directions and sorting nothing, on a
    /// library big enough for the planner to have a choice. Rewound to v14 holding the slugs the
    /// old step would have stored, so this is the state an upgrade arrives in, not a fresh vault.
    #[test]
    fn a_migrated_vault_still_walks_the_source_index() {
        let conn = measured_library(1_000);
        conn.execute(
            "UPDATE meta SET value = '14' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        conn.execute(
            "UPDATE items SET fact_source = (SELECT MIN(s.site) FROM sources AS s WHERE \
             s.item_id = items.id)",
            [],
        )
        .unwrap();
        assert_eq!(
            conn.query_row::<String, _, _>(
                "SELECT fact_source FROM items WHERE id = 'k00007'",
                [],
                |r| r.get(0)
            )
            .unwrap(),
            "site1",
            "the fixture is the stale slug shape it claims to be"
        );

        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let stale: i64 = conn
            .query_row(
                "SELECT count(*) FROM items WHERE fact_source NOT LIKE 'http://%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(stale, 0, "a slug survived the step");

        for (text, field, dir) in [
            ("sort:source", SortField::Source, Dir::Asc),
            ("sort:source:desc", SortField::Source, Dir::Desc),
        ] {
            let plan = query::parse(text, Scope::Media).unwrap().plan();
            let (sql, params) = page_statement(Scope::Media, &plan, None, 50);
            let lines = explain_plan(&conn, &sql, &params);
            let index = fact_index_ddl(field, dir, None).0;
            assert!(
                lines.iter().any(|l| l.contains(&index)),
                "{text} after the step: the plan never names {index}: {lines:?}"
            );
            assert!(
                !lines.iter().any(|l| l.contains("TEMP B-TREE")),
                "{text} after the step still sorts the match set: {lines:?}"
            );
        }
    }

    /// The order a person gets: `sort:source` puts items in URL order, and an item with no source
    /// to sort by goes last in **both** directions, the same rule every other fact order follows
    /// when nobody measured it (#97's nulls-last arm).
    #[test]
    fn sort_source_orders_items_by_their_source_url() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        // Deliberately inserted z-first, so an order that read insert order or site text would
        // show up as a wrong answer rather than hiding behind a lucky fixture.
        for (id, url, site) in [
            ("u_z", "http://z.example/1", "aaa"),
            ("u_m", "http://m.example/1", "zzz"),
            ("u_a", "http://a.example/1", "mmm"),
        ] {
            conn.execute(
                "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES (?1,'post',?2,'1','1')",
                params![id, id],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO sources (item_id,site,url) VALUES (?1,?2,?3)",
                params![id, site, url],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES ('u_none','post','u_none','1','1')",
            [],
        )
        .unwrap();

        let order = |text: &str| -> Vec<String> {
            let plan = query::parse(text, Scope::Media).unwrap().plan();
            page_items(&conn, Scope::Media, &plan, 100, None)
                .unwrap()
                .iter()
                .map(|i| i.id.clone())
                .collect()
        };
        assert_eq!(
            order("sort:source:asc"),
            vec!["u_a", "u_m", "u_z", "u_none"],
            "sort:source:asc is not URL order"
        );
        assert_eq!(
            order("sort:source:desc"),
            vec!["u_z", "u_m", "u_a", "u_none"],
            "sort:source:desc is not reverse URL order, or the unsource item moved"
        );
    }

    /// The dedupe merge is the sharpest write of all: it *moves* sources between
    /// items with one `UPDATE ... SET item_id` and re-inserts media rows at the
    /// keeper. The keeper's keys hold the merged library and the dropped item leaves
    /// without taking anything with it (#97: no write site had to remember this).
    #[test]
    fn a_merge_moves_fact_keys_with_the_rows() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for id in ["keep", "drop"] {
            conn.execute(
                "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES (?1,'post','t','0','0')",
                params![id],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('keep','full','h1','video/mp4',X'00',100)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id,site,url) VALUES ('keep','z','http://z/1')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('drop','full','h2','video/mp4',X'00',50)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id,site,url,bytes) VALUES ('drop','m','http://m/1',700)",
            [],
        )
        .unwrap();

        merge_items(&conn, "keep", "drop").unwrap();

        let (bytes, src): (Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT fact_bytes, fact_source FROM items WHERE id = 'keep'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            bytes,
            Some(700),
            "the moved source's measurement joins the key"
        );
        assert_eq!(
            src.as_deref(),
            Some("http://z/1"),
            "the keeper keeps the URL it was given first; the merged-in source arrived later, so \
             it sorts after it (#107 — under the old slug key this read `m`, the alphabetically \
             smaller site)"
        );
        let gone: i64 = conn
            .query_row("SELECT count(*) FROM items WHERE id = 'drop'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(gone, 0);
    }

    /// A vault measured before the columns existed gets its keys from the v12
    /// backfill, not from a facts re-run: the migration walks what `media` and
    /// `sources` already answer. Rewound by dropping the triggers and the columns
    /// and stamping v11 — the state a real upgrade arrives in — and an untracked
    /// write lands while the vault is in that state, which the backfill still
    /// counts because it reads the fact tables, not a journal (#97).
    #[test]
    fn v12_backfills_a_library_measured_before_the_columns_existed() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES ('old','post','t','0','0')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('old','full','h1','video/mp4',X'00',100)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO sources (item_id,site,url,bytes) VALUES ('old','a','http://a/1',250)",
            [],
        )
        .unwrap();

        for t in [
            "fact_keys_media_ai",
            "fact_keys_media_au",
            "fact_keys_media_ad",
            "fact_keys_sources_ai",
            "fact_keys_sources_au",
            "fact_keys_sources_ad",
        ] {
            conn.execute(&format!("DROP TRIGGER {t}"), []).unwrap();
        }
        // The v13 indexes come down **before** the columns they cover, which is not a
        // formality: SQLite refuses the other order, and this test found that out by
        // failing — `ALTER TABLE items DROP COLUMN fact_bytes` answered
        // `error in index items_fact_bytes_asc_idx after drop column: no such column:
        // fact_bytes`. Any migration that removes or rebuilds a fact column has to take
        // its indexes down first, for the same reason it drops the triggers first.
        for (name, _) in fact_index_ddls() {
            conn.execute(&format!("DROP INDEX IF EXISTS {name}"), [])
                .unwrap();
        }
        for c in [
            "fact_bytes",
            "fact_duration_ms",
            "fact_width",
            "fact_source",
        ] {
            conn.execute(&format!("ALTER TABLE items DROP COLUMN {c}"), [])
                .unwrap();
        }
        conn.execute(
            "UPDATE meta SET value = '11' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        // A write with no columns and no triggers: the v12 backfill reads the fact
        // tables, so this row is counted too.
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('old','video','h2','video/mp4',X'00',55)",
            [],
        )
        .unwrap();

        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let (bytes, src): (Option<i64>, Option<String>) = conn
            .query_row(
                "SELECT fact_bytes, fact_source FROM items WHERE id = 'old'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(
            bytes,
            Some(250),
            "the backfill fills from media and sources as they stand"
        );
        assert_eq!(
            src.as_deref(),
            Some("http://a/1"),
            "the backfill derives the source key from the URL, not the site (#107)"
        );

        // The triggers come back with the columns: a later write is followed again.
        conn.execute(
            "INSERT INTO media (item_id,kind,hash,mime,data,bytes) VALUES ('old','full','h3','video/mp4',X'00',4242)",
            [],
        )
        .unwrap();
        let bytes: Option<i64> = conn
            .query_row("SELECT fact_bytes FROM items WHERE id = 'old'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(bytes, Some(4242));

        // Idempotent: running the step again re-syncs to the same answers.
        init_schema(&conn).unwrap();
        let bytes: Option<i64> = conn
            .query_row("SELECT fact_bytes FROM items WHERE id = 'old'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(bytes, Some(4242));
        let trigs: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'fact_keys_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(trigs, 6);
    }

    /// The page a fact order actually ships (#97): the key is the column — in the
    /// key column, in the order, and therefore in the cursor arms — and the
    /// subquery appears nowhere in the statement. This is the shape the scale
    /// probe then times, so the measurement and the shipping SQL stay the same
    /// string.
    #[test]
    fn a_fact_order_pages_on_the_column_not_the_definition() {
        let plan = query::parse("sort:size", Scope::Media).unwrap().plan();
        let (sql, _) = page_statement(Scope::Media, &plan, None, 50);
        assert!(sql.contains("items.fact_bytes AS _key0"), "{sql}");
        assert!(
            sql.contains("ORDER BY items.fact_bytes IS NULL, items.fact_bytes DESC, items.id"),
            "{sql}"
        );
        assert!(
            !sql.contains("MAX(v"),
            "the page still re-evaluates the definition: {sql}"
        );
        assert!(
            !sql.contains("FROM sources AS s WHERE s.item_id = items.id"),
            "the page still re-evaluates the source key: {sql}"
        );
    }

    /// A library big enough that the planner has a choice to make: `n` gallery items whose
    /// fact keys are a spread — every fourth item unmeasured, the rest with distinct bytes,
    /// durations, widths and source sites, so every fact order is a real order and the
    /// nulls-last rule has rows to bite on. The rows arrive as raw `INSERT`s because what
    /// is being contracted with here is the migration and the triggers, not one item's
    /// lifecycle.
    fn measured_library(n: i64) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        {
            let mut item = tx
                .prepare(
                    "INSERT INTO items (id,kind,title,created_at,updated_at) \
                     VALUES (?1,'gallery',?2,'1760000000','1760000000')",
                )
                .unwrap();
            let mut media = tx
                .prepare(
                    "INSERT INTO media (item_id,kind,hash,mime,data,bytes,duration_ms,width,height) \
                     VALUES (?1,'full',?2,'image/png',X'8950',?3,?4,?5,?6)",
                )
                .unwrap();
            let mut source = tx
                .prepare("INSERT INTO sources (item_id,site,url,bytes) VALUES (?1,?2,?3,NULL)")
                .unwrap();
            for i in 0..n {
                let id = format!("k{i:05}");
                item.execute(params![&id, format!("title {i}")]).unwrap();
                if i % 4 != 0 {
                    media
                        .execute(params![
                            &id,
                            format!("h{i}"),
                            1_000 + i * 7,
                            i * 11,
                            400 + (i % 9) * 120,
                            800
                        ])
                        .unwrap();
                }
                source
                    .execute(params![
                        &id,
                        format!("site{}", i % 3),
                        format!("http://s/{i}")
                    ])
                    .unwrap();
            }
        }
        tx.commit().unwrap();
        conn
    }

    /// `EXPLAIN QUERY PLAN` for a statement the shipping builder produced, as lines. A
    /// probe or a test that rebuilt the SQL by hand would be reading a plan the app never
    /// runs, so both go through `page_statement`.
    fn explain_plan(conn: &Connection, sql: &str, params: &[Value]) -> Vec<String> {
        let mut stmt = conn
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .expect("explain prepares");
        stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
            r.get::<_, String>(3)
        })
        .expect("explain runs")
        .flatten()
        .map(|line| line.trim().to_string())
        .collect()
    }

    /// #97's ruling, read back out of the schema rather than from the builder that made it:
    /// ten indexes, both directions of each of the five sortable fact keys (#109 added the
    /// tag count to #97's four), and each one holds the order's own term list. A migration
    /// that skipped a direction, or a term
    /// list that drifted from `Sort::order_clause`, fails here — and the direction is the
    /// one that matters, because the wrong-direction index is slower than no index at all
    /// (`SCAN items USING INDEX …` plus `USE TEMP B-TREE FOR LAST 2 TERMS OF ORDER BY`,
    /// 186 ms against 37 ms in the scale probe).
    #[test]
    fn every_fact_order_has_an_index_in_its_own_shape() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let shipped = fact_index_ddls();
        assert_eq!(
            shipped.len(),
            10,
            "five sortable facts, two directions each"
        );
        let names: Vec<&str> = shipped.iter().map(|(n, _)| n.as_str()).collect();
        for field in FACT_SORT_KEYS {
            for dir in [Dir::Asc, Dir::Desc] {
                let want = format!("items_{}_{}_idx", field.column(), dir.sql().to_lowercase());
                assert!(names.contains(&want.as_str()), "{want} is missing");
            }
        }
        for (name, ddl) in &shipped {
            assert!(
                name.starts_with("items_fact_"),
                "{name} indexes a column that is not a stored fact key"
            );
            let stored: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    params![name],
                    |r| r.get(0),
                )
                .unwrap_or_else(|e| panic!("{name} is not in the schema: {e}"));
            // Whitespace-insensitive: SQLite keeps the statement text as it was typed, and
            // this runs the DDL through `execute_batch`, which joins the steps with newlines.
            // And SQLite does not keep `IF NOT EXISTS` — the stored text is the bare
            // `CREATE INDEX`, which this test found by failing against it.
            let squash = |s: &str| {
                s.replace("IF NOT EXISTS ", "")
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            assert_eq!(
                squash(&stored),
                squash(ddl),
                "{name} is not the DDL the order asks for"
            );
        }
    }

    /// An index that the planner ignores is write cost with no read, so this is the check
    /// that the shipped ones are not decoration: on a library big enough to choose between
    /// sorting and walking, a fact order names its own index and has **no** sort step.
    /// Measured at this size too rather than assumed from the 100 k-item probe.
    #[test]
    fn a_fact_order_reads_its_index_and_sorts_nothing() {
        let conn = measured_library(1_000);
        for (text, field, dir) in [
            ("sort:size", SortField::Size, Dir::Desc),
            ("sort:size:asc", SortField::Size, Dir::Asc),
            ("sort:length", SortField::Length, Dir::Desc),
            ("sort:length:asc", SortField::Length, Dir::Asc),
            ("sort:width", SortField::Width, Dir::Desc),
            ("sort:source", SortField::Source, Dir::Asc),
            ("sort:source:desc", SortField::Source, Dir::Desc),
        ] {
            let plan = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?} must parse: {}", e.message))
                .plan();
            let (sql, params) = page_statement(Scope::Media, &plan, None, 50);
            let lines = explain_plan(&conn, &sql, &params);
            let index = fact_index_ddl(field, dir, None).0;
            assert!(
                lines.iter().any(|l| l.contains(&index)),
                "{text}: the plan never names {index}: {lines:?}"
            );
            assert!(
                !lines.iter().any(|l| l.contains("TEMP B-TREE")),
                "{text} still sorts the match set: {lines:?}"
            );
        }
    }

    /// A library with a spread of tag counts: item `g{i:05}` carries `i % 25` links from a
    /// pool of 250 tags, so one row in 25 answers **0**, the order has 25 distinct keys to
    /// walk, and nothing is tied except inside a count. The links arrive as raw inserts
    /// because these three tests are about what the planner and the pager see; the writers
    /// have their own test below.
    fn tagged_library(n: i64) -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let tx = conn.unchecked_transaction().unwrap();
        {
            for t in 1..=250 {
                tx.execute(
                    "INSERT INTO tags (name, type_id, site, ns, fold) VALUES (?1, 3, 'fixture', ?2, ?3)",
                    params![format!("t{t}"), format!("t{t}"), format!("t{t}")],
                )
                .unwrap();
            }
            let mut item = tx
                .prepare(
                    "INSERT INTO items (id,kind,title,created_at,updated_at) \
                     VALUES (?1,'gallery',?1,'1760000000','1760000000')",
                )
                .unwrap();
            let mut link = tx
                .prepare("INSERT INTO item_tags (item_id, tag_id) VALUES (?1, ?2)")
                .unwrap();
            for i in 0..n {
                let id = format!("g{i:05}");
                item.execute(params![&id]).unwrap();
                for t in 1..=(i % 25) {
                    link.execute(params![&id, t]).unwrap();
                }
            }
        }
        tx.commit().unwrap();
        conn
    }

    /// Every item's count **as the links answer it right now**, keyed by id. A `BTreeMap`
    /// because iterating it is id order, which is also the tie-break the order has to use
    /// inside a block of ties — so the expected page is what the map reads, not a second
    /// guess at it.
    fn live_tag_counts(conn: &Connection) -> BTreeMap<String, i64> {
        let mut rows = conn
            .prepare(
                "SELECT id, (SELECT COUNT(*) FROM item_tags AS it WHERE it.item_id = items.id) \
                 FROM items WHERE kind <> 'game'",
            )
            .unwrap();
        let counts: BTreeMap<String, i64> = rows
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .unwrap()
            .flatten()
            .collect();
        counts
    }

    /// The kept count next to the links, over the whole vault: the number of rows whose
    /// `fact_tags` is not what `COUNT` answers for them. Zero is the only answer that means
    /// the triggers are doing their job.
    fn tag_count_mismatches(conn: &Connection) -> i64 {
        conn.query_row(
            &format!(
                "SELECT count(*) FROM items WHERE fact_tags <> {}",
                crate::query::tag_count_key()
            ),
            [],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn kept_tag_count(conn: &Connection, id: &str) -> i64 {
        conn.query_row(
            "SELECT fact_tags FROM items WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// #109's pair for #97's plan check above: the tag order names its own index in **both**
    /// directions and has no sort step. A fixture whose counts were all 0 could pass this and
    /// mean nothing, which is why it runs on [`tagged_library`].
    #[test]
    fn a_tag_count_order_reads_its_index_and_sorts_nothing() {
        let conn = tagged_library(600);
        for (text, dir) in [("sort:tags", Dir::Desc), ("sort:tags:asc", Dir::Asc)] {
            let plan = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?} must parse: {}", e.message))
                .plan();
            let (sql, params) = page_statement(Scope::Media, &plan, None, 50);
            let lines = explain_plan(&conn, &sql, &params);
            let index = fact_index_ddl(SortField::Tags, dir, None).0;
            assert!(
                lines.iter().any(|l| l.contains(&index)),
                "{text}: the plan never names {index}: {lines:?}"
            );
            assert!(
                !lines.iter().any(|l| l.contains("TEMP B-TREE")),
                "{text} still sorts the match set: {lines:?}"
            );
        }
    }

    /// The card's claim in one test: `sort:tags:asc` puts the **untagged** items first,
    /// because 0 is a counted answer and not a missing one, and the page order is monotone in
    /// the live counts either way. A block of hundreds of tied 0s is also where a broken
    /// cursor shows up, so the walk is checked at three page sizes.
    #[test]
    fn the_thin_end_of_the_library_comes_first() {
        let conn = tagged_library(600);
        let live = live_tag_counts(&conn);
        let thin: Vec<String> = live
            .iter()
            .filter(|(_, count)| **count == 0)
            .map(|(id, _)| id.clone())
            .collect();
        assert!(
            thin.len() >= 20 && thin.len() * 4 < live.len(),
            "the fixture needs a thin end that is neither empty nor most of the library: \
             {} of {} rows at 0",
            thin.len(),
            live.len()
        );

        let asc = query::parse("sort:tags:asc", Scope::Media).unwrap().plan();
        let ids = search_item_ids(&conn, Scope::Media, &asc).unwrap();
        assert_eq!(
            ids.len(),
            live.len(),
            "the count order lost or gained rows: {} against {}",
            ids.len(),
            live.len()
        );
        let mut prev = -1_i64;
        for id in &ids {
            let count = *live
                .get(id)
                .unwrap_or_else(|| panic!("{id} is not in the library"));
            assert!(
                count >= prev,
                "{id} breaks the ascending order after a row of {prev}"
            );
            prev = count;
        }
        assert_eq!(
            &ids[..thin.len()],
            &thin,
            "the untagged items are not the first block of `sort:tags:asc`"
        );
        for limit in [13_i64, 25, 50] {
            assert_eq!(walk(&conn, &asc, limit), ids, "pages of {limit}");
        }

        // The bare spelling is biggest-first, so the thin end is what a person has to ask
        // for by name — the card's sentence, measured.
        let desc = query::parse("sort:tags", Scope::Media).unwrap().plan();
        let fat = search_item_ids(&conn, Scope::Media, &desc).unwrap();
        let mut prev = i64::MAX;
        for id in &fat {
            let count = *live.get(id).unwrap();
            assert!(
                count <= prev,
                "{id} breaks the descending order after a row of {prev}"
            );
            prev = count;
        }
        assert_eq!(
            fat.last().and_then(|id| live.get(id)).copied(),
            Some(0),
            "`sort:tags` does not end at the thin end, so `:asc` is the spelling that finds it"
        );
    }

    /// Every way a tag link moves, the count follows — through the app's own writers
    /// (`add_item_tag`, `remove_item_tag`, `merge_items`) rather than hand-written SQL, plus
    /// the two shapes a writer cannot reach on its own: a link handed to another item, and a
    /// tag deleted out of `tags`, which reaches the links as an `ON DELETE CASCADE` the way a
    /// real vault has them (`PRAGMA foreign_keys = ON`, `crates/vault/src/lib.rs`).
    #[test]
    fn the_kept_tag_count_follows_every_way_a_link_moves() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        // The way a real vault holds its links: `crates/vault/src/lib.rs` opens every
        // connection with `PRAGMA foreign_keys = ON`, and that is what makes a tag delete
        // reach `item_tags` as a cascade.
        conn.execute_batch("PRAGMA foreign_keys = ON;").unwrap();
        for id in ["thin", "wide", "other"] {
            conn.execute(
                "INSERT INTO items (id,kind,title,created_at,updated_at) \
                 VALUES (?1,'gallery',?1,'0','0')",
                params![id],
            )
            .unwrap();
        }
        assert_eq!(
            kept_tag_count(&conn, "thin"),
            0,
            "an item that has never been tagged answers 0, not NULL"
        );

        for name in ["alpha", "beta", "gamma"] {
            add_item_tag(&conn, "wide", name, TYPE_CONTENT).unwrap();
        }
        assert_eq!(kept_tag_count(&conn, "wide"), 3);
        assert_eq!(
            kept_tag_count(&conn, "thin"),
            0,
            "tagging one item moved another item's count"
        );

        // One tag on two items, then the app's own remove.
        let beta = add_item_tag(&conn, "thin", "beta", TYPE_CONTENT).unwrap();
        assert_eq!(
            (kept_tag_count(&conn, "thin"), kept_tag_count(&conn, "wide")),
            (1, 3)
        );
        remove_item_tag(&conn, "wide", beta).unwrap();
        assert_eq!(
            kept_tag_count(&conn, "wide"),
            2,
            "remove_item_tag left the count behind"
        );

        // A link handed to another item: both counts move. This is the shape a duplicate
        // merge's links take, and the shape `item_tags.item_id` is the key of.
        conn.execute(
            "UPDATE item_tags SET item_id = 'other' WHERE item_id = 'thin'",
            [],
        )
        .unwrap();
        assert_eq!(
            (
                kept_tag_count(&conn, "thin"),
                kept_tag_count(&conn, "other")
            ),
            (0, 1),
            "the giver or the taker kept the old count"
        );

        // Renaming / merging the **tag** moves no count: which tag a link points at is not how
        // many links an item has, and the update trigger does not watch that column.
        let gamma = {
            let mut stmt = conn
                .prepare("SELECT id FROM tags WHERE name = 'gamma'")
                .unwrap();
            stmt.query_row([], |r| r.get::<_, i64>(0)).unwrap()
        };
        conn.execute(
            "UPDATE tags SET name = 'gamma-renamed' WHERE id = ?1",
            params![gamma],
        )
        .unwrap();
        assert_eq!(
            kept_tag_count(&conn, "wide"),
            2,
            "a tag rename moved a count"
        );

        // A tag deleted out of `tags`: its links go by cascade, and every item that held one
        // loses exactly that one.
        conn.execute("DELETE FROM tags WHERE id = ?1", params![gamma])
            .unwrap();
        assert_eq!(
            kept_tag_count(&conn, "wide"),
            1,
            "a cascade delete left a count behind"
        );

        // The app's duplicate merge, through the real function: the keeper ends up with the
        // union of the links (`INSERT OR IGNORE` over the dropped half), and the dropped item
        // is gone with its rows.
        add_item_tag(&conn, "other", "delta", TYPE_CONTENT).unwrap();
        merge_items(&conn, "wide", "other").unwrap();
        assert_eq!(
            kept_tag_count(&conn, "wide"),
            3,
            "the merge kept both halves of the links and a count from one of them"
        );
        assert_eq!(
            tag_count_mismatches(&conn),
            0,
            "some row's kept count is not its links"
        );
    }

    /// The trigger body **is** the one definition, and it watches only the column a count
    /// moves on (#109). This is pinned as text rather than as a value on purpose: a body that
    /// drifted from [`crate::query::tag_count_key`] does not show up as a wrong answer on the
    /// write that fired it — it shows up as a stale count weeks later, which no write-time
    /// assertion would catch. Watching `tag_id` as well is the other half: it would make every
    /// tag merge pay two recomputes to discover that nothing moved.
    #[test]
    fn the_tag_count_triggers_hold_the_one_definition() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let definition = crate::query::tag_count_key();
        let stored = |name: &str| -> String {
            conn.query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                params![name],
                |r| r.get(0),
            )
            .unwrap_or_else(|e| panic!("{name} is not in the schema: {e}"))
        };
        for name in [
            "fact_tags_item_tags_ai",
            "fact_tags_item_tags_au",
            "fact_tags_item_tags_ad",
        ] {
            let sql = stored(name);
            assert!(
                sql.contains(&definition),
                "{name} keeps a count that is not the one definition: {sql}"
            );
        }
        let au = stored("fact_tags_item_tags_au");
        assert!(
            au.contains("UPDATE OF item_id"),
            "the update trigger does not watch the one column a count moves on: {au}"
        );
        assert!(
            !au.contains("UPDATE OF tag_id"),
            "a tag rename or merge changes no count, so its trigger must not fire for it: {au}"
        );

        // What is in `sqlite_master` is the DDL the migration builder ships, not a paraphrase
        // of it (the same comparison #97's index test makes).
        let squash = |s: &str| {
            s.replace("IF NOT EXISTS ", "")
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        let built = tag_count_trigger_ddls();
        assert_eq!(
            built.len(),
            3,
            "the count is kept by three triggers, one per way a link changes"
        );
        for (name, ddl) in [
            "fact_tags_item_tags_ai",
            "fact_tags_item_tags_au",
            "fact_tags_item_tags_ad",
        ]
        .iter()
        .zip(built)
        {
            assert_eq!(
                squash(&stored(name)),
                squash(&ddl),
                "{name} is not the DDL the builder writes"
            );
        }
    }

    /// v16 over a vault that predates it: the column, the counts for links that were written
    /// long ago, the triggers, and **both** indexes — with a link written while the vault sat
    /// in that state, because the backfill reads the links that exist and not a journal. The
    /// rewind drops the triggers and the pair before the column, which is not a formality:
    /// SQLite refuses the other order (`v12_backfills_a_library_measured_before_the_columns_existed`
    /// found that out by failing).
    #[test]
    fn a_vault_that_predates_the_tag_count_ends_up_fully_indexed() {
        let conn = tagged_library(400);
        for t in [
            "fact_tags_item_tags_ai",
            "fact_tags_item_tags_au",
            "fact_tags_item_tags_ad",
        ] {
            conn.execute(&format!("DROP TRIGGER {t}"), []).unwrap();
        }
        for (name, _) in fact_index_ddls_for(&[SortField::Tags]) {
            conn.execute(&format!("DROP INDEX {name}"), []).unwrap();
        }
        conn.execute("ALTER TABLE items DROP COLUMN fact_tags", [])
            .unwrap();
        conn.execute(
            "UPDATE meta SET value = '15' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        assert_eq!(schema_version(&conn).unwrap(), 15);
        assert!(
            !tag_count_column(&conn),
            "the rewind did not really take the column out"
        );

        // A write the vault makes while nothing keeps its count. `g00000` is one of the rows
        // that answers 0, so this is a thin item becoming a one-tag item on the way up.
        conn.execute(
            "INSERT INTO item_tags (item_id, tag_id) VALUES ('g00000', 7)",
            [],
        )
        .unwrap();

        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(
            kept_tag_count(&conn, "g00000"),
            1,
            "v16 counted the rows it found, including the one written after the rewind"
        );
        assert_eq!(
            tag_count_mismatches(&conn),
            0,
            "v16 left a row whose kept count is not its links"
        );

        let indexes: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name LIKE 'items_fact_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            indexes, 10,
            "a vault that predates the tag count did not end up with every fact-order index"
        );
        let triggers: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'trigger' AND name LIKE 'fact_tags_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(triggers, 3, "v16 left the count unkept");

        // Idempotent, and the order it answers is the order the vault had.
        let plan = query::parse("sort:tags", Scope::Media).unwrap().plan();
        let before = search_item_ids(&conn, Scope::Media, &plan).unwrap();
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(
            search_item_ids(&conn, Scope::Media, &plan).unwrap(),
            before,
            "running v16 a second time moved the library"
        );
        assert_eq!(tag_count_mismatches(&conn), 0);

        // The triggers came back with the column: a link after the upgrade is followed.
        conn.execute(
            "INSERT INTO item_tags (item_id, tag_id) VALUES ('g00000', 8)",
            [],
        )
        .unwrap();
        assert_eq!(
            kept_tag_count(&conn, "g00000"),
            2,
            "v16 rebuilt the column but not the triggers that keep it"
        );

        // And on a migrated vault the order still reads the index v16 built.
        let asc = query::parse("sort:tags:asc", Scope::Media).unwrap().plan();
        let (sql, params) = page_statement(Scope::Media, &asc, None, 50);
        let index = fact_index_ddl(SortField::Tags, Dir::Asc, None).0;
        let lines = explain_plan(&conn, &sql, &params);
        assert!(
            lines.iter().any(|l| l.contains(&index)),
            "a migrated vault does not use {index}: {lines:?}"
        );
    }

    /// The card's rule in the schema rather than in a builder: the column **cannot** answer
    /// missing, and an item written raw — through no writer and no trigger — still answers 0
    /// because the `DEFAULT` gives it one. Without the `NOT NULL` the thin items would sit in
    /// the "nobody measured this" group at the end of `sort:tags:asc`, which is the exact
    /// mistake the card says it is fixing.
    #[test]
    fn the_tag_count_column_cannot_answer_missing() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        let (not_null, default, type_name): (i64, Option<String>, String) = conn
            .query_row(
                "SELECT \"notnull\", dflt_value, type FROM pragma_table_info('items') \
                 WHERE name = 'fact_tags'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(not_null, 1, "the tag count column accepts a missing answer");
        assert_eq!(
            default.as_deref(),
            Some("0"),
            "the column has no counted default"
        );
        assert_eq!(
            type_name, "INTEGER",
            "a count is not stored as a {}",
            type_name
        );

        // Written with no tag and no writer involved: the `DEFAULT` is what answers, and it
        // answers a number.
        conn.execute(
            "INSERT INTO items (id,kind,title,created_at,updated_at) \
             VALUES ('raw','gallery','raw','0','0')",
            [],
        )
        .unwrap();
        assert_eq!(kept_tag_count(&conn, "raw"), 0);
        conn.execute("UPDATE items SET fact_tags = NULL WHERE id = 'raw'", [])
            .expect_err("a NOT NULL column refuses a missing count");
    }

    /// Whether `items.fact_tags` is there at all — so the rewind above cannot pass by having
    /// quietly kept the column.
    fn tag_count_column(conn: &Connection) -> bool {
        conn.prepare("SELECT 1 FROM pragma_table_info('items') WHERE name = 'fact_tags'")
            .unwrap()
            .exists([])
            .unwrap()
    }

    /// The count and its two indexes are **derived** state (invariant 47): nothing about
    /// which rows the grid holds, or what order it holds them in, depends on them being
    /// there. Dropping the pair is the check — the answers and the order have to be the same
    /// ones, which is also the guarantee that a vault mid-upgrade answers correctly.
    #[test]
    fn dropping_the_tag_pair_moves_no_answer() {
        let conn = tagged_library(600);
        let plan = query::parse("sort:tags:asc", Scope::Media).unwrap().plan();
        let with = search_item_ids(&conn, Scope::Media, &plan).unwrap();
        for (name, _) in fact_index_ddls_for(&[SortField::Tags]) {
            conn.execute(&format!("DROP INDEX {name}"), []).unwrap();
        }
        let without = search_item_ids(&conn, Scope::Media, &plan).unwrap();
        assert_eq!(
            with, without,
            "the index changed the answer, not just the speed"
        );
        assert_eq!(
            without.len(),
            600,
            "an order over a counted column should answer every item"
        );
    }

    /// A library whose fact keys have every shape a reader can meet: two items tied on
    /// bytes (the id has to break the tie), one with no original row at all (its numeric
    /// keys are NULL), one measured only on the link side, and a game so a scope mistake
    /// cannot hide inside "media".
    fn keyed_library() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute_batch(
            "INSERT INTO items (id,kind,title,created_at,updated_at) VALUES
                 ('k_big','gallery','big','1760000000','1760000000'),
                 ('k_tie_a','gallery','tie a','1760000000','1760000000'),
                 ('k_tie_b','gallery','tie b','1760000000','1760000000'),
                 ('k_link_only','gallery','from the link','1760000000','1760000000'),
                 ('k_unprobed','gallery','nobody measured it','1760000000','1760000000'),
                 ('k_game','game','a game','1760000000','1760000000');
             INSERT INTO media (item_id,kind,hash,mime,data,bytes,duration_ms,width,height) VALUES
                 ('k_big','full','hb','image/png',X'8950',9000,60,1200,1800),
                 ('k_tie_a','full','ha','image/png',X'8950',4000,120,800,600),
                 ('k_tie_b','full','hab','image/png',X'8950',4000,30,600,900);
             INSERT INTO sources (item_id,site,url,bytes) VALUES
                 ('k_big','ehentai','http://e/1',NULL),
                 ('k_tie_a','gelbooru','http://g/1',NULL),
                 ('k_tie_b','gelbooru','http://g/2',NULL),
                 ('k_link_only','khronos','http://k/1',700),
                 ('k_unprobed','local','file:///C:/Users/example/Videos/clip-one.png',NULL),
                 ('k_game','f95','http://f/1',NULL);",
        )
        .unwrap();
        conn
    }

    /// The indexes are derived state (invariant 47), which is a claim about answers, not
    /// about speed: every fact order answers the same rows in the same order whether the
    /// planner walks an index or gathers and sorts the rows itself. Written as the orders a
    /// person types, with the expected id list beside each, so the order SQLite *should*
    /// produce is stated rather than inferred from whatever it did.
    #[test]
    fn the_fact_indexes_change_nothing_a_reader_sees() {
        let expected: [(&str, &[&str]); 6] = [
            (
                "sort:size",
                &["k_big", "k_tie_a", "k_tie_b", "k_link_only", "k_unprobed"],
            ),
            (
                "sort:size:asc",
                &["k_link_only", "k_tie_a", "k_tie_b", "k_big", "k_unprobed"],
            ),
            (
                "sort:length",
                &["k_tie_a", "k_big", "k_tie_b", "k_link_only", "k_unprobed"],
            ),
            (
                "sort:width",
                &["k_big", "k_tie_a", "k_tie_b", "k_link_only", "k_unprobed"],
            ),
            (
                "sort:source",
                // #107: the key is a URL now, so this is text order on URLs — and the local
                // `file:///` path sorts before every `http://` one, because `f` < `h`.
                &["k_unprobed", "k_big", "k_tie_a", "k_tie_b", "k_link_only"],
            ),
            (
                "sort:source:desc",
                &["k_link_only", "k_tie_b", "k_tie_a", "k_big", "k_unprobed"],
            ),
        ];
        let with = keyed_library();
        // A second copy of the same library with every shipped index dropped: the same
        // query on the same rows, with nothing for the planner to walk. A separate
        // connection rather than dropping them in place, so no cached statement of the
        // indexed run can be read as the unindexed one.
        let without = keyed_library();
        for (name, _) in fact_index_ddls() {
            without
                .execute(&format!("DROP INDEX {name}"), [])
                .unwrap_or_else(|e| panic!("dropping {name}: {e}"));
        }
        for (text, want) in expected {
            let plan = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?} must parse: {}", e.message))
                .plan();
            let walked: Vec<String> = page_items(&with, Scope::Media, &plan, 50, None)
                .expect("the indexed page runs")
                .into_iter()
                .map(|item| item.id)
                .collect();
            let sorted: Vec<String> = page_items(&without, Scope::Media, &plan, 50, None)
                .expect("the unindexed page runs")
                .into_iter()
                .map(|item| item.id)
                .collect();
            assert_eq!(walked, want, "{text} over the indexed library");
            assert_eq!(sorted, want, "{text} over the same library with no index");
        }
    }

    /// A facts pass has to move an item *inside* the indexed order, not merely change a
    /// column: the chain is fact write → trigger → stored column → index entry, and nothing
    /// refreshes any link by hand (invariant 47's "never refresh a key at a write site").
    /// So the only way a stale index is visible is a page that lies about the order, which
    /// is what this asserts against.
    #[test]
    fn a_fact_write_moves_an_item_within_the_indexed_order() {
        let conn = keyed_library();
        let plan = query::parse("sort:size", Scope::Media).unwrap().plan();
        let first = || -> Vec<String> {
            page_items(&conn, Scope::Media, &plan, 50, None)
                .expect("a page runs")
                .into_iter()
                .map(|item| item.id)
                .collect()
        };
        assert_eq!(first()[0], "k_big");
        conn.execute(
            "UPDATE media SET bytes = 40000 WHERE item_id = 'k_tie_b' AND kind = 'full'",
            [],
        )
        .unwrap();
        let after = first();
        assert_eq!(
            after[0], "k_tie_b",
            "the page still shows the old biggest: {after:?}"
        );
        assert_eq!(
            after,
            ["k_tie_b", "k_big", "k_tie_a", "k_link_only", "k_unprobed"],
            "the item moved, but the rows behind it did not stay in order"
        );
    }

    /// v13 over a vault that predates it: the indexes are created over rows that were
    /// already measured, the step comes back idempotently, and no answer moves (#97). The
    /// rewind is the state a real upgrade arrives in — an older vault, its fact columns
    /// filled, no index over them.
    #[test]
    fn v13_adds_the_indexes_to_a_vault_that_predates_them() {
        let conn = keyed_library();
        for (name, _) in fact_index_ddls() {
            conn.execute(&format!("DROP INDEX {name}"), []).unwrap();
        }
        conn.execute(
            "UPDATE meta SET value = '12' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        assert_eq!(schema_version(&conn).unwrap(), 12);

        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        let held: i64 = conn
            .query_row(
                "SELECT count(*) FROM sqlite_master WHERE type = 'index' AND name LIKE 'items_fact_%'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            held, 10,
            "the run up from v12 did not bring every fact-order index back"
        );

        // Idempotent, and the answers are the ones the library had before it was indexed.
        init_schema(&conn).unwrap();
        let plan = query::parse("sort:size", Scope::Media).unwrap().plan();
        let ids: Vec<String> = page_items(&conn, Scope::Media, &plan, 50, None)
            .expect("a page runs")
            .into_iter()
            .map(|item| item.id)
            .collect();
        assert_eq!(
            ids,
            ["k_big", "k_tie_a", "k_tie_b", "k_link_only", "k_unprobed"],
            "the migration reordered the library"
        );
    }

    /// The guard on a media trigger is the query box's own original-row rule (#97), and
    /// the pin is the trigger text rather than a value: a missing guard cannot show up
    /// as a wrong answer — a thumbnail write computes the same key either way — only as
    /// a slower store, which no value assertion would catch.
    #[test]
    fn the_media_triggers_guard_on_the_original_media_rule() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for name in [
            "fact_keys_media_ai",
            "fact_keys_media_au",
            "fact_keys_media_ad",
        ] {
            let sql: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
                    params![name],
                    |r| r.get(0),
                )
                .unwrap();
            assert!(
                sql.contains(crate::query::ORIGINAL_MEDIA_ROW),
                "{name} recomputes an item for a thumbnail write: {sql}"
            );
        }
        // A `sources` row always carries a fact, so its trigger carries no `WHEN` at
        // all — guarding one would drop disk measurements. (Its *body* does mention the
        // media rule: the definition reads both tables.)
        let src: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = 'fact_keys_sources_ai'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(
            !src.contains("WHEN"),
            "a source row always counts, so its trigger needs no guard: {src}"
        );
    }

    /// A page hands back the keys SQLite ordered it by - a number for a byte count, a
    /// string for a stamp, `None` for a fact nobody measured - and walking by that
    /// cursor visits every row exactly once. That is #90's whole claim in one test: the
    /// cursor is rebuilt from the sort key plus the id, whatever the sort was.
    #[test]
    fn a_page_walk_by_size_visits_every_row_once() {
        let conn = query_fixture();
        let plan = query::parse("sort:size:desc", Scope::Media).unwrap().plan();
        let all = search_item_ids(&conn, Scope::Media, &plan).unwrap();
        assert_eq!(
            all,
            ["q_big", "q_video", "q_small", "q_disk", "q_unprobed"],
            "biggest first, and the two nobody measured last, tied and broken by id"
        );
        for limit in [1, 2, 3, 4] {
            assert_eq!(walk(&conn, &plan, limit), all, "pages of {limit}");
        }
        // And the key really is the number, not the stamp: a text-bound size would
        // compare across storage classes and order by type instead of by value.
        let page = search_items(&conn, Scope::Media, &plan, 2, None, false).unwrap();
        let cursor = page.next_cursor.expect("two rows, so a cursor");
        assert_eq!(cursor.sort, "size:desc");
        assert_eq!(
            cursor.keys,
            vec![Some(CursorValue::Int(900_000))],
            "the page ended on the 900 000 B clip: {cursor:?}"
        );
    }

    /// Two keys where the first is unmeasured for every row, so it ties: the second
    /// key, then the id, have to carry the order, or the walk repeats rows and skips
    /// others. The tied key also exercises the `IS NULL` equality arm, the one place a
    /// cursor has to say "this row's fact is missing" rather than "zero".
    #[test]
    fn a_two_key_sort_with_a_tied_first_key_walks_once() {
        let conn = query_fixture();
        let plan = query::parse("sort:circle sort:title:desc", Scope::Media)
            .unwrap()
            .plan();
        let all = search_item_ids(&conn, Scope::Media, &plan).unwrap();
        assert_eq!(
            all,
            ["q_unprobed", "q_small", "q_disk", "q_video", "q_big"],
            "every circle is missing, so the titles run Z to A"
        );
        for limit in [1, 2, 3] {
            assert_eq!(walk(&conn, &plan, limit), all, "pages of {limit}");
        }
    }

    /// A fact nobody measured sorts last in **both** directions: it is the absence of a
    /// measurement, not a zero, and a zero would put it at the front of an ascending
    /// sort (invariant 27).
    #[test]
    fn an_unmeasured_fact_sorts_last_in_both_directions() {
        let conn = query_fixture();
        let asc = query::parse("sort:size:asc", Scope::Media).unwrap().plan();
        let ids = search_item_ids(&conn, Scope::Media, &asc).unwrap();
        assert_eq!(
            ids,
            ["q_small", "q_video", "q_big", "q_disk", "q_unprobed"],
            "the measured three smallest first, then the two unmeasured - never first"
        );
        let desc = query::parse("sort:size:desc", Scope::Media).unwrap().plan();
        let back = search_item_ids(&conn, Scope::Media, &desc).unwrap();
        assert_eq!(
            back[3..],
            ["q_disk", "q_unprobed"],
            "and last when it flips"
        );

        // The page that ends inside the measured group hands a **number** to the page
        // that reads the unmeasured group: a null row is after every measured one.
        let three = search_items(&conn, Scope::Media, &asc, 3, None, false).unwrap();
        let over = search_items(
            &conn,
            Scope::Media,
            &asc,
            2,
            three.next_cursor.as_ref(),
            false,
        )
        .unwrap();
        assert_eq!(
            over.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["q_disk", "q_unprobed"],
            "the two unmeasured rows, in id order, and nothing from the measured group"
        );
        // A cursor inside the unmeasured group has no "after this key" arm at all - it
        // moves on the id, and does not wrap back to the measured rows.
        let four = search_items(&conn, Scope::Media, &asc, 4, None, false).unwrap();
        let last = search_items(
            &conn,
            Scope::Media,
            &asc,
            2,
            four.next_cursor.as_ref(),
            false,
        )
        .unwrap();
        assert_eq!(
            last.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["q_unprobed"],
            "one row left, and it is the one after q_disk"
        );
    }

    /// An item has several sources and no "own" one, so #107's rule is the **first source the
    /// vault was given** (lowest `sources.id`), not the alphabetically smallest URL: a rule, not a
    /// fact the vault claimed, and pinned here so it cannot drift into "whichever row SQLite
    /// reached first" or back into `MIN(url)`. The fixture makes the two rules answer differently:
    /// the extra `file:///D:/…/again` URL arrived second, so under a smallest-URL rule `q_big`
    /// would lead the order, and under the shipped rule it does not.
    #[test]
    fn the_source_key_is_the_first_source_the_vault_was_given() {
        let conn = query_fixture();
        conn.execute(
            "INSERT INTO sources (item_id, site, url) VALUES
                ('q_big','local','file:///D:/example/fixture/again'),
                ('q_big','e-hentai','https://eh.example/fixture/0')",
            [],
        )
        .unwrap();
        let plan = query::parse("sort:source sort:title", Scope::Media)
            .unwrap()
            .plan();
        assert_eq!(
            search_item_ids(&conn, Scope::Media, &plan).unwrap(),
            ["q_disk", "q_big", "q_small", "q_unprobed", "q_video"],
            "the local path first (`file` before `http`), then q_big on the URL it was given \
             first (`…/fixture/1`, not the smaller `…/fixture/0` or the `file:///` one), then the \
             gelbooru pair, and the disk-only item last"
        );
        // The rule read out directly, rather than inferred from the order it produced.
        let key: String = conn
            .query_row(
                "SELECT fact_source FROM items WHERE id = 'q_big'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(key, "https://eh.example/fixture/1");
    }

    /// A cursor belongs to the order it was read from. Change the sort and the old keys
    /// are not a position in the new one, so the read starts at page 1 (#90) instead of
    /// comparing against columns that mean something else.
    #[test]
    fn a_cursor_from_another_sort_starts_at_page_one() {
        let conn = query_fixture();
        let by_title = query::parse("sort:title", Scope::Media).unwrap().plan();
        let first = search_items(&conn, Scope::Media, &by_title, 2, None, false).unwrap();
        assert_eq!(
            first
                .items
                .iter()
                .map(|i| i.id.as_str())
                .collect::<Vec<_>>(),
            ["q_big", "q_video"],
            "Fixture big, Fixture clip"
        );
        let cursor = first.next_cursor.expect("two rows, so a cursor");
        assert_eq!(cursor.sort, "title:asc");
        assert_eq!(
            cursor.keys,
            vec![Some(CursorValue::Text("Fixture clip".into()))],
            "the key is the value the ORDER BY used: {cursor:?}"
        );

        // The same cursor against the stamp order: not a position there, so the grid
        // starts over rather than skipping rows it cannot locate.
        let page = search_items(
            &conn,
            Scope::Media,
            &Plan::default(),
            2,
            Some(&cursor),
            false,
        )
        .unwrap();
        assert_eq!(
            page.items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["q_big", "q_small"],
            "page 1 of the newest-first order, which is what a shared stamp gives"
        );
        // And a cursor with the wrong number of keys is the same refusal.
        let two_keys = PageCursor {
            sort: "status:asc,title:asc".into(),
            keys: vec![Some(CursorValue::Text("seen".into()))],
            id: "q_big".into(),
        };
        let plan = query::parse("sort:status sort:title", Scope::Games)
            .unwrap()
            .plan();
        assert!(
            after_clause(plan.order(), &two_keys).is_none(),
            "the keys are one short of the order the cursor claims"
        );
    }

    /// The page carries the key columns it ordered by, and only when asked for them:
    /// the grid's own order pays for one extra column, a two-key sort for two, and the
    /// cursor has nowhere honest to come from if they are not there.
    #[test]
    fn a_page_selects_one_column_per_sort_key() {
        assert_eq!(page_columns(Sort::GRID).matches("_key").count(), 1);
        assert_eq!(page_columns(&[]).matches("_key").count(), 0);
        let two = query::parse("sort:size sort:title", Scope::Media)
            .unwrap()
            .sorts;
        let sql = page_columns(&two);
        assert_eq!(sql.matches("_key").count(), 2, "{sql}");
        assert!(sql.contains("items.title AS _key1"), "{sql}");
        assert!(sql.contains("_key0"), "{sql}");
    }

    /// The dropdown must not offer a word the box would then refuse: `sort:status` is
    /// grammar, but a media item has no pipeline stage to order by (D14), and `sort:launched`
    /// is grammar too and a media item is never spawned (#125). Both halves read the one
    /// list, so the count that changed is the **games** one — a new word this view takes —
    /// while the media count is the same nine it offered before this card.
    #[test]
    fn the_media_box_offers_only_the_sorts_it_accepts() {
        let conn = query_fixture();
        let media_rows = suggestions(&conn, "sort:", Scope::Media);
        assert!(
            !media_rows.iter().any(|r| r.0 == "sort:status"),
            "the media view refuses this term: {media_rows:?}"
        );
        assert_eq!(media_rows.len(), 9, "{media_rows:?}");
        assert!(
            !media_rows.iter().any(|r| r.0 == "sort:launched"),
            "a media item is never spawned, so this view cannot order by its launch: \
             {media_rows:?}"
        );
        let games_rows = suggestions(&conn, "sort:", Scope::Games);
        assert!(
            games_rows.iter().any(|r| r.0 == "sort:status"),
            "the games view does have a pipeline: {games_rows:?}"
        );
        assert_eq!(games_rows.len(), 11, "{games_rows:?}");
        assert!(
            games_rows.iter().any(|r| r.0 == "sort:launched"),
            "the games view is the one view with launches to order by: {games_rows:?}"
        );
        for (token, kind, count) in &media_rows {
            assert_eq!(*kind, "value", "{token}");
            assert_eq!(
                *count, None,
                "a sort field is grammar, not a countable fact about this vault"
            );
        }
    }

    // ---------- #125: the launch value, and the order it makes ----------

    /// A game row carrying an update stamp and no launch — the shape every game in the
    /// library is in before its first launch through this app, and the shape an existing
    /// vault is in the moment v17 adds the column.
    fn game_row(conn: &Connection, id: &str, updated: &str) {
        conn.execute(
            "INSERT INTO items (id, kind, title, status, created_at, updated_at)
             VALUES (?1, 'game', ?2, 'seen', '1760000000', ?3)",
            params![id, format!("Game {id}"), updated],
        )
        .unwrap();
    }

    fn launch_of(conn: &Connection, id: &str) -> Option<i64> {
        conn.query_row(
            "SELECT last_launched FROM items WHERE id = ?1",
            params![id],
            |r| r.get(0),
        )
        .unwrap()
    }

    fn column(conn: &Connection, item: &str, col: &str) -> String {
        conn.query_row(
            &format!("SELECT {col} FROM items WHERE id = ?1"),
            params![item],
            |r| r.get(0),
        )
        .unwrap()
    }

    /// v17 over a vault that predates it: the column arrives, and every game already in the
    /// library is **never launched** — not `0`, not the second the migration happened to
    /// run. The rewind (`DROP COLUMN`, version back to 16) is the same form #109's v16 test
    /// uses, so what is being re-opened is a vault that genuinely has no launch column.
    ///
    /// `0` is ruled out at the schema and not by convention: the `dflt_value` row is the
    /// proof that a row the migration never touched — including one inserted next month —
    /// answers NULL rather than a date in 1970 (invariant 27, and the ruling's first
    /// sentence).
    #[test]
    fn a_vault_that_predates_the_launch_gets_an_empty_one() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, updated) in [("g1", "1760000300"), ("g2", "1760000200")] {
            game_row(&conn, id, updated);
        }
        conn.execute("ALTER TABLE items DROP COLUMN last_launched", [])
            .unwrap();
        conn.execute(
            "UPDATE meta SET value = '16' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        assert!(
            !has_column(&conn, "items", "last_launched"),
            "the rewind did not rewind, so this test would prove nothing"
        );

        init_schema(&conn).unwrap(); // the first open after this card ships
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert!(has_column(&conn, "items", "last_launched"));
        for id in ["g1", "g2"] {
            assert_eq!(launch_of(&conn, id), None, "{id} got a launch it never had");
        }
        let dflt: Option<String> = conn
            .query_row(
                "SELECT dflt_value FROM pragma_table_info('items') WHERE name = 'last_launched'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(dflt, None, "a default would answer an invented date");

        game_row(&conn, "g3", "1760000400");
        assert_eq!(
            launch_of(&conn, "g3"),
            None,
            "a game added after the migration is never launched either"
        );
        // A second open does not re-run the `ALTER`, which SQLite would refuse. The guard
        // is what makes a run that died between the column and the version row recoverable.
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(launch_of(&conn, "g1"), None);
    }

    /// What a launch writes: one INTEGER of whole seconds, and nothing else. The next
    /// launch replaces it rather than counting, which is the ruling's *one date, no count*;
    /// `updated_at` holds still, which is what keeps `sort:updated` and the `updated:`
    /// predicate reporting edits instead of openings; and a row that is no longer there is
    /// answered as `false` rather than as an error, because the caller has already started
    /// the game and has no use for the difference.
    #[test]
    fn a_launch_records_one_second_and_moves_nothing_else() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        game_row(&conn, "g1", "1760000100");
        let created = column(&conn, "g1", "created_at");
        let updated = column(&conn, "g1", "updated_at");

        assert!(mark_launched(&conn, "g1", 1760000200).unwrap());
        assert_eq!(launch_of(&conn, "g1"), Some(1760000200));
        assert_eq!(
            column(&conn, "g1", "created_at"),
            created,
            "a launch is not a re-add"
        );
        assert_eq!(
            column(&conn, "g1", "updated_at"),
            updated,
            "a launch is not an edit, so the updated order and the `updated:` filter do not move"
        );

        assert!(mark_launched(&conn, "g1", 1760000900).unwrap());
        assert_eq!(
            launch_of(&conn, "g1"),
            Some(1760000900),
            "the newest launch wins"
        );
        let kept: i64 = conn
            .query_row(
                "SELECT count(last_launched) FROM items WHERE id = 'g1'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(kept, 1, "two launches, one value");
        assert_eq!(
            column(&conn, "g1", "updated_at"),
            updated,
            "and still no edit"
        );

        assert!(
            !mark_launched(&conn, "no-such-item", 1760001000).unwrap(),
            "a game deleted between its launch plan and its spawn has nothing to record"
        );
    }

    /// The grid's new default, run over a library that has both groups in it: the games this
    /// app launched come first, newest launch first, and the games it never opened come
    /// **last** — in either direction, like every other unmeasured fact (invariant 27). The
    /// never-launched games are also the newest *updates* in the library, so any order that
    /// led with a stranger would show up on the first row.
    #[test]
    fn the_games_grid_leads_with_the_newest_launch_and_never_with_a_never_launched_one() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, updated) in [
            ("g1", "1760000300"),
            ("g2", "1760000400"),
            ("g3", "1760000100"),
            ("g4", "1760000200"),
        ] {
            game_row(&conn, id, updated);
        }
        for (id, at) in [("g1", 1760000500_i64), ("g3", 1760000700)] {
            mark_launched(&conn, id, at).unwrap();
        }
        assert_eq!(
            matched(&conn, "", Scope::Games),
            ["g3", "g1", "g2", "g4"],
            "the box with nothing typed: newest launch first, then the never-launched games"
        );
        // A word that is typed still means the one key it names (#90), and the unlaunched
        // group is still last going upwards — which is the case a `0` would get wrong, since
        // a zero would lead an ascending list with a date from 1970.
        assert_eq!(
            matched(&conn, "sort:launched:desc", Scope::Games),
            ["g3", "g1", "g2", "g4"]
        );
        assert_eq!(
            matched(&conn, "sort:launched:asc", Scope::Games),
            ["g1", "g3", "g2", "g4"],
            "never launched is last, not first and not oldest"
        );
    }

    /// The other half of the ruling, measured rather than asserted: a vault in which nothing
    /// has ever been launched shows the games grid the order it showed before this card —
    /// newest update first, same rows, same positions. This is why the games order carries a
    /// second key: on that first run every row ties on the launch, and an order naming only
    /// the launch would fall through to the `id` tie-break, which is a hash and holds no
    /// time. The ids here are in the opposite order to the stamps, so an order that did fall
    /// through to the id would say so.
    #[test]
    fn a_vault_nobody_has_launched_reads_the_way_it_read() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, updated) in [
            ("a1", "1760000100"),
            ("b2", "1760000300"),
            ("c3", "1760000200"),
        ] {
            game_row(&conn, id, updated);
        }
        let bare = matched(&conn, "", Scope::Games);
        assert_eq!(
            bare,
            ["b2", "c3", "a1"],
            "newest update first, as it always was"
        );
        assert_eq!(
            bare,
            matched(&conn, "sort:updated:desc", Scope::Games),
            "and the same list a person would get by typing the order this view used to have"
        );

        // Launching one game lifts that game and moves nothing else. The launch is the
        // oldest stamp in the fixture, so this is the strongest case: it leads on the launch
        // alone, not by luck of its update stamp.
        mark_launched(&conn, "a1", 1760000000).unwrap();
        assert_eq!(matched(&conn, "", Scope::Games), ["a1", "b2", "c3"]);
    }

    /// The games default exists as a hand-written string and as a generated clause, and this
    /// pins that they are the same text — the way
    /// `the_grid_order_is_the_generated_sort_clause` pins the grid's own, and for the same
    /// reason: the page statement, the cursor that walks it, and the select-all id list are
    /// three readers of one order. The same test says the **other** view did not move: the
    /// media clause and the tail of the media page statement are still `GRID_ORDER`,
    /// character for character, which is the ruling's "games only" (#125).
    #[test]
    fn the_games_grid_order_is_the_generated_sort_clause() {
        assert_eq!(Sort::order_clause(Sort::GAMES), GAMES_ORDER);
        assert_eq!(
            Sort::order_clause(&view_order(Scope::Games, &Plan::default())),
            GAMES_ORDER
        );
        assert_eq!(
            Sort::order_clause(&view_order(Scope::Media, &Plan::default())),
            GRID_ORDER,
            "the media grid's order did not move"
        );
        assert_eq!(view_order(Scope::Media, &Plan::default()), Sort::GRID);

        // A word typed still wins in either view (#90).
        let typed = query::parse("sort:title:desc", Scope::Games)
            .unwrap()
            .plan();
        assert_eq!(
            Sort::order_clause(&view_order(Scope::Games, &typed)),
            Sort::order_clause(typed.order()),
            "a typed sort must not be quietly widened to the view's default"
        );
        assert_ne!(
            Sort::order_clause(&view_order(Scope::Games, &typed)),
            GAMES_ORDER
        );

        // The statements production runs, not a paraphrase of them.
        let (games_sql, _) = page_statement(Scope::Games, &Plan::default(), None, 60);
        assert!(
            games_sql.ends_with(&format!("{GAMES_ORDER} LIMIT ?")),
            "{games_sql}"
        );
        assert!(
            games_sql.contains("items.last_launched AS _key0"),
            "the cursor has to be rebuilt from the column the row was ordered by: {games_sql}"
        );
        let (media_sql, _) = page_statement(Scope::Media, &Plan::default(), None, 60);
        assert!(
            media_sql.ends_with(&format!("{GRID_ORDER} LIMIT ?")),
            "{media_sql}"
        );
        assert!(
            !media_sql.contains("last_launched"),
            "the media page does not order by, or even read, a launch: {media_sql}"
        );
    }

    /// Every row once and none twice, walking the games grid by cursor under the new default
    /// — the failure this pins is a page 2 that starts in the wrong place, which is what a
    /// cursor built against one order and read against another does. Both groups are in the
    /// library, and the interesting cursor is the one on a never-launched row: its first key
    /// has no value, so the predicate has to fall to the second key and then the id.
    #[test]
    fn the_games_grid_walks_every_row_once_by_cursor() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for i in 0..7 {
            game_row(&conn, &format!("g{i}"), &format!("{}", 1760000000 + i));
        }
        for (id, at) in [
            ("g1", 1760001000_i64),
            ("g3", 1760002000),
            ("g5", 1760001500),
        ] {
            mark_launched(&conn, id, at).unwrap();
        }
        let plan = query::parse("", Scope::Games).unwrap().plan();
        let whole = matched(&conn, "", Scope::Games);
        assert_eq!(whole, ["g3", "g5", "g1", "g6", "g4", "g2", "g0"]);

        let mut seen: Vec<String> = Vec::new();
        let mut cursor: Option<PageCursor> = None;
        for _ in 0..16 {
            let page = search_items(&conn, Scope::Games, &plan, 2, cursor.as_ref(), false).unwrap();
            if page.items.is_empty() {
                break;
            }
            seen.extend(page.items.into_iter().map(|i| i.id));
            cursor = page.next_cursor;
        }
        assert_eq!(
            seen, whole,
            "the pages read one after another are the whole result, in order, each row once"
        );
        assert_eq!(
            seen.len(),
            whole.len(),
            "a repeated row would still be a shorter list than the walk claims"
        );
    }

    /// The cursor names the order it was read from, and the games grid's default is not the
    /// media grid's: a cursor from one cannot locate a position in the other, so the caller
    /// starts at page 1 instead of comparing a launch stamp against an update stamp
    /// (`a_cursor_from_another_sort_starts_at_page_one` is the same rule on the media side).
    /// A never-launched row's cursor is spelled with a `null` first key, which is what
    /// `after_clause` reads as "the last group".
    #[test]
    fn a_games_cursor_names_the_launch_order_and_says_when_it_has_no_launch() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        for (id, updated) in [("g1", "1760000200"), ("g2", "1760000100")] {
            game_row(&conn, id, updated);
        }
        mark_launched(&conn, "g1", 1760000500).unwrap();
        let plan = query::parse("", Scope::Games).unwrap().plan();
        let (items, cursor) = page_rows(&conn, Scope::Games, &plan, 1, None).unwrap();
        assert_eq!(items[0].id, "g1");
        let cursor = cursor.expect("a launched row leads, and a row has a cursor");
        assert_eq!(cursor.sort, "launched:desc,updated:desc");
        assert_eq!(
            cursor.keys,
            [
                Some(CursorValue::Int(1760000500)),
                Some(CursorValue::Text("1760000200".into()))
            ],
            "the launch the row was ordered by, then the stamp, both as the row answered them"
        );
        assert!(
            after_clause(Sort::GRID, &cursor).is_none(),
            "the media grid's order must refuse this cursor, not compare a launch against a stamp"
        );

        // The never-launched row: no first key, and the predicate that walks it says
        // `last_launched IS NULL` rather than binding anything.
        let (items, cursor) = page_rows(&conn, Scope::Games, &plan, 2, None).unwrap();
        assert_eq!(
            items.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(),
            ["g1", "g2"]
        );
        let cursor = cursor.expect("the second row is the never-launched one");
        assert_eq!(cursor.id, "g2");
        assert_eq!(
            cursor.keys,
            [None, Some(CursorValue::Text("1760000100".into()))],
            "never launched is a missing key, not a zero"
        );
        let (clause, params) = after_clause(&view_order(Scope::Games, &plan), &cursor)
            .expect("a cursor from this order is a position in it");
        assert!(
            clause.contains("(items.last_launched IS NULL)"),
            "the equal arm for a key with no value: {clause}"
        );
        assert!(!clause.contains("items.last_launched <"), "{clause}");
        assert_eq!(
            params.first(),
            Some(&Value::Text("1760000100".into())),
            "the first bind is the update stamp, since the launch key has nothing to bind"
        );
    }

    /// v18 (#75) over a vault that predates it, in the same rewind form the v16 and v17
    /// tests use: `DROP COLUMN` the new column, put the version back, and re-open. What has
    /// to be true is that the migration **adds a class without moving anything**.
    ///
    /// Every media row already in a vault is a vault row: `path` NULL, `data` holding its
    /// bytes, and its size still coming from `length(data)` because the `bytes` fact was
    /// only written from v10 onward and a vault restored from before it has rows where even
    /// that is NULL. `dflt_value` is checked at the schema rather than by convention, for
    /// the reason #125 checked it: a default would make every old row answer a name it never
    /// had, and a row that names a file it does not have is a row the reader refuses
    /// (invariant 27 — an unknown stays unknown, it does not become a lie).
    #[test]
    fn a_vault_that_predates_the_media_folder_keeps_every_byte_it_had() {
        let conn = Connection::open_in_memory().unwrap();
        init_schema(&conn).unwrap();
        conn.execute(
            "INSERT INTO items (id, kind, title, created_at, updated_at)
             VALUES ('old','post','t','0','0')",
            [],
        )
        .unwrap();
        // One row with the `bytes` fact and one without it, which is what a vault that came
        // up through v10 and one restored from before it both look like.
        let png = crate::media::fixtures::sample_png();
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
             VALUES ('old','thumb','h1','image/png',?1,NULL)",
            params![png],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO media (item_id, kind, hash, mime, data, bytes)
             VALUES ('old','full','h2','image/png',?1,?2)",
            params![png, png.len() as i64],
        )
        .unwrap();

        conn.execute("ALTER TABLE media DROP COLUMN path", [])
            .unwrap();
        conn.execute(
            "UPDATE meta SET value = '17' WHERE key = 'schema_version'",
            [],
        )
        .unwrap();
        assert!(
            !has_column(&conn, "media", "path"),
            "the rewind did not rewind, so this test would prove nothing"
        );

        init_schema(&conn).unwrap(); // the first open after this card ships
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert!(has_column(&conn, "media", "path"));
        let dflt: Option<String> = conn
            .query_row(
                "SELECT dflt_value FROM pragma_table_info('media') WHERE name = 'path'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(
            dflt, None,
            "a default would name a file that was never written"
        );

        for (kind, want_bytes) in [("thumb", None), ("full", Some(png.len() as i64))] {
            let (path, data_len, bytes): (Option<String>, i64, Option<i64>) = conn
                .query_row(
                    "SELECT path, length(data), bytes FROM media
                     WHERE item_id = 'old' AND kind = ?1",
                    params![kind],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
            assert_eq!(path, None, "a row that predates this step is a vault row");
            assert_eq!(
                data_len,
                png.len() as i64,
                "{kind} still holds its own bytes"
            );
            assert_eq!(
                bytes, want_bytes,
                "the fact that was there is the fact that stayed"
            );
        }
        // The readers follow: the size comes out of `IFNULL(bytes, length(data))`, so the
        // row with no `bytes` answers its own length and the row with one answers that, and
        // neither reads 0 because the new column exists. Asked per row: `frames_for` drops
        // a tile once a real original exists, so it is not a way to see both.
        let ids: Vec<(i64, String)> = conn
            .prepare("SELECT id, kind FROM media WHERE item_id = 'old' ORDER BY id")
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                    .map(|rows| rows.flatten().collect())
            })
            .unwrap();
        assert_eq!(ids.len(), 2, "both rows survived the step");
        for (id, kind) in ids {
            assert_eq!(
                crate::media::meta_by_id(&conn, id).map(|m| m.size),
                Some(png.len() as i64),
                "the {kind} row's size survives this step"
            );
            assert!(
                crate::media::bytes_for_id(&conn, id)
                    .map(|b| b.data == png)
                    .unwrap_or(false),
                "and the {kind} row's bytes still come back"
            );
        }

        // A second open re-runs nothing, which is what makes a run that died between the
        // column and the version row recoverable — SQLite refuses a repeated `ADD COLUMN`.
        init_schema(&conn).unwrap();
        assert_eq!(schema_version(&conn).unwrap(), crate::SCHEMA_VERSION);
        assert_eq!(
            conn.query_row("SELECT count(*) FROM media WHERE path IS NULL", [], |r| r
                .get::<_, i64>(
                0
            ))
            .unwrap(),
            2,
            "both rows are still vault rows"
        );
    }
}
