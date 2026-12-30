//! Probe: does the #76 query grammar hold up at the design target of **100k
//! items**? Plan §6 asks for measurement instead of assumption, and plan §8.3
//! names this file: it builds a throwaway vault (100k items, ~1M `item_tags`)
//! and prints p50/p95 for every worked example of plan §4, through the stage S3
//! entry points themselves — `db::search_items` (the grid page plus its paired
//! total, the one call the desktop makes) and `db::count_matches` (that total on
//! its own, so the difference between the columns is what the page alone costs).
//!
//! Run: `cargo run -p goon-core --release --example filter_scale_probe`
//!
//! Two honesty notes about what this measures:
//!
//! * the database is **plaintext** SQLite, not SQLCipher, because the point is
//!   the plan shape (index seeks vs scans), not the codec's per-page cost. Read
//!   these numbers as a floor, not as the number a locked vault shows;
//! * the fixture is synthetic on purpose (ids, titles and tag names that cannot
//!   be mistaken for a real library), and `media.bytes` is a made-up number: the
//!   vault rows hold an 8-byte stub, not 6 MB of picture.
//!
//! It writes its database under `%TEMP%` and deletes it again; nothing here
//! touches a real vault.

use goon_core::db;
use goon_core::media;
use goon_core::query::{self, Dir, Scope, SortField};
use rusqlite::{Connection, OptionalExtension};
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// How many items the fixture holds, and how many tags each one carries. The
/// plan's target is 100k items; 10 tags each is the ~1M `item_tags` row count
/// plan §8.3 names, because that table - not `items` - is what a tag query walks.
const ITEMS: i64 = 100_000;
const TAGS_PER_ITEM: usize = 10;
const TAG_POOL: usize = 20_000;
const REPS: usize = 21;

/// The grid's ceiling, the same one the desktop command has always passed.
const PAGE: i64 = 300;

/// The queries being timed: plan §4's worked examples plus the shapes the grid
/// actually runs (a date window, a bare tag, a fact range, a negation, and the
/// free-text phrase that stays an un-indexed `LIKE`).
const QUERIES: &[&str] = &[
    "big_breasts",
    "female:big_breasts",
    "source:ehentai tag:\"female:big_breasts\"",
    "big_breasts -anal",
    "\"summer witch\" -source:local",
    "type:video length<1:30",
    "size>100mb type:image",
    "stored:vault type:video",
    "-has:tags source:ehentai",
    "width<400 type:image -has:thumb",
    "ratio:>2 height>800",
    "circle:\"Red Sun\" rating:>3",
    "added:>=2024-06-01 updated:>2023-01-15",
    "-size>1gb type:gif",
    "stored:local-only",
    "type:video length>2m -stored:vault",
    "ext:gif ext:mp4",
    "ext:gif",
    // Stage S7 moved `-ext:` from `NOT (name = ?)` to the term's own `name <> ?`, so
    // the negation is measured next to the positive form it is supposed to cost the
    // same as.
    "-ext:gif",
    // #90: the order became something the box can say, so a typed order is part of what
    // the grid pays for, not a free re-render. These are the shapes the dropdown offers:
    // a plain column, a fact key (a materialized column since #97's schema v12), two
    // keys, a fact under a filter, and the default order flipped. The walk in a typed
    // order is its own section below.
    "sort:title",
    "sort:size",
    "sort:circle sort:title",
    "big_breasts sort:size:asc",
    "sort:updated:asc",
    // #109: a count kept as a column, so the same two spellings the other facts have. This
    // fixture has both ends of it: ten tags on most items, and nothing at all on one item in
    // twelve, so `:asc` walks a block of ~6 600 tied 0s before it finds anything — which is
    // the case a tie-heavy order and its cursor have to survive.
    "sort:tags",
    "sort:tags:asc",
    // #111: the duration filter the report says stops the app, and the two it has to be
    // compared against — the same filter with the kind said out loud, and the name search
    // the card holds up as the price. The near end (`length:<1s`) is in the list because it
    // is the other spelling of the same word and it is not the same statement.
    "length:>1s",
    "type:video length:>1s",
    "length:<1s",
];

fn main() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "goon-filter-scale-{}-{}",
        date_stamp(),
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{dir:?}: {e}"))?;
    // The fixture goes away on **every** exit path. The explicit removals below only run
    // when a run reaches the end of the file, and a section that fails part-way through
    // (one of them did, on this same fixture) otherwise leaves a 100 k-item vault sitting
    // in `%TEMP%` — a probe deletes the folder it made, whether or not it answered
    // (DEVELOPMENT invariant 43).
    let _fixture = Scratch(dir.clone());
    let path: PathBuf = dir.join("scale.db");
    let _ = std::fs::remove_file(&path);

    println!(
        "fixture: {ITEMS} items, ~{} item_tags rows, {} distinct tags",
        ITEMS as usize * TAGS_PER_ITEM,
        TAG_POOL
    );
    let built = Instant::now();
    let conn = Connection::open(&path).map_err(|e| e.to_string())?;
    conn.pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| e.to_string())?;
    conn.pragma_update(None, "synchronous", "OFF")
        .map_err(|e| e.to_string())?;
    db::init_schema(&conn).map_err(|e| e.to_string())?;
    seed(&conn).map_err(|e| format!("seed: {e}"))?;
    conn.execute("ANALYZE", []).map_err(|e| e.to_string())?;
    let build_ms = built.elapsed().as_millis();
    let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    println!("build: {build_ms} ms, db {} MiB\n", bytes / 1_048_576);

    // A run that asks for one section skipped the others, and it has to say so in its own log:
    // a #95-only re-run must not read as a full scale record.
    if std::env::var("GOON_SCALE_SUGGEST_ONLY").is_ok() {
        suggest_costs(&conn).map_err(|e| format!("the typed prefix read: {e}"))?;
        println!("\nNOT MEASURED in this run: the grid page and its paired total, the typed");
        println!("orders, paging, the cardinality crossover, the predicate shapes and the shape");
        println!("choice — GOON_SCALE_SUGGEST_ONLY asked for the #95 keystroke read only.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // #104: one fact filter spelled two ways, on this fixture. Its own gate because the
    // sections below it — the worked-example table, and #97's upgrade-and-index study — are
    // minutes of machine time and neither is what this card asks. It names in its own log
    // the sections it never ran.
    if std::env::var("GOON_SCALE_FACT_FILTERS_ONLY").is_ok() {
        fact_filter_costs(&conn).map_err(|e| format!("fact filter forms: {e}"))?;
        println!("\nNOT MEASURED in this run: the worked-example table, the index and cursor");
        println!("forms, the descending pair, the tag predicate shape, the fact-key write and");
        println!("upgrade costs, the typed orders, the typed prefix read, paging and the delete");
        println!("shift — GOON_SCALE_FACT_FILTERS_ONLY asked for the #104 column-vs-walk read");
        println!("only. Same fixture, same machine, same shipping statements as a full run.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // #97 (2026-12-23 ruling: the indexes get built): which index shapes the planner
    // actually uses, with and without statistics, and what each one costs the write side.
    // Its own gate, because the sections after it are minutes of machine time and none of
    // them is the question the ruling asks. It names in its own log what it never ran.
    if std::env::var("GOON_SCALE_FACT_INDEXES_ONLY").is_ok() {
        fact_index_ship_costs(&conn).map_err(|e| format!("fact order indexes: {e}"))?;
        println!("\nNOT MEASURED in this run: the worked-example table, the fact-key column and");
        println!("upgrade costs, the #104 column-vs-walk read, the index and cursor forms, the");
        println!("descending pair, the tag predicate shape, the typed orders, the typed prefix");
        println!("read, paging and the delete shift — GOON_SCALE_FACT_INDEXES_ONLY asked for the");
        println!("index study only. Same fixture, same machine, same shipping statements.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // #109: the tag count as a sortable fact. Its own gate because the study takes the
    // shipping triggers down and puts them back, and the rest of the file is minutes of
    // machine time that is not this card's question. It names what it never ran.
    if std::env::var("GOON_SCALE_TAG_SORT_ONLY").is_ok() {
        tag_count_ship_costs(&conn).map_err(|e| format!("the tag count order: {e}"))?;
        println!("\nNOT MEASURED in this run: the worked-example table, the fact-key columns,");
        println!("the #104 column-vs-walk read, #97's fact-order index study, the index and");
        println!("cursor forms, the descending pair, the tag predicate shape, the typed orders,");
        println!("the typed prefix read, paging, the cardinality crossover and the delete shift");
        println!("— GOON_SCALE_TAG_SORT_ONLY asked for the #109 count study only. Same fixture,");
        println!("same machine, same shipping statements and triggers as a full run.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // #111: `length:>1s`. Its own gate because the rest of the file is minutes of machine
    // time and none of it is the question the report asks, and because this section is the
    // **database half** of that report: it prints what the statements cost and what the page
    // drags behind it, and it says in its own log that the running app is a separate claim.
    if std::env::var("GOON_SCALE_LENGTH_FILTER_ONLY").is_ok() {
        length_filter_ship_costs(&conn).map_err(|e| format!("the length filter: {e}"))?;
        println!("\nNOT MEASURED in this run: the worked-example table, the fact-key columns,");
        println!("the #104 column-vs-walk read, #97's fact-order index study, #109's tag count,");
        println!("the index and cursor forms, the descending pair, the tag predicate shape, the");
        println!("typed orders, the typed prefix read, paging, the cardinality crossover and the");
        println!("delete shift — GOON_SCALE_LENGTH_FILTER_ONLY asked for the #111 length read");
        println!("only. Same fixture, same machine, same shipping statements as a full run.");
        println!("Also not measured here, and said rather than implied: the running app. That");
        println!("half of the report is a different claim, and this section is the SQL under it.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // #110: the meta tags the dropdown now offers. Its own gate because the rest of the
    // file is minutes of machine time and none of it is the card's question — which is
    // what the counted rows cost to open, and whether they tell the truth. Read-only.
    if std::env::var("GOON_SCALE_META_TAG_ONLY").is_ok() {
        meta_tag_ship_costs(&conn).map_err(|e| format!("the meta tag dropdown: {e}"))?;
        println!("\nNOT MEASURED in this run: the worked-example table, the fact-key columns,");
        println!("the #104 column-vs-walk read, #97's fact-order index study, #109's tag count,");
        println!("#111's length read, the index and cursor forms, the descending pair, the tag");
        println!("predicate shape, the typed orders, the typed prefix read, paging, the");
        println!("cardinality crossover and the delete shift — GOON_SCALE_META_TAG_ONLY asked");
        println!("for the #110 dropdown read only. Same fixture, same machine, same shipping");
        println!("statements as a full run. Also not measured here: the running app.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // Every number below comes out of stage S3's own functions, not out of a
    // copy of their SQL: a probe that rebuilt the statements by hand would be
    // timing something that never runs in production. `search_items` is the one
    // call the grid makes (page **and** paired total); `count_matches` is the
    // total by itself, so the difference between the two columns is what the page
    // alone costs, which is the number stage S5 needs when it decides what to
    // re-run on every keystroke.
    query_table(&conn).map_err(|e| format!("the worked examples: {e}"))?;

    // The cost the grammar knowingly accepts, printed instead of left to be
    // discovered later: `CAST(created_at AS INTEGER)` makes an index on the TEXT
    // stamps useless, so a date window is a scan of `items`.
    println!("\nwhy a date query is a scan (EXPLAIN QUERY PLAN):");
    explain(&conn, "added:>=2024-06-01");
    explain(&conn, "big_breasts");
    explain(&conn, "\"summer witch\"");
    explain(&conn, "size>100mb");
    explain(&conn, "type:video");

    // The three order sections, and nothing else. A full run of this file is minutes,
    // and a card about the sort needs the orders, not the tag-shape study: this gate
    // makes a run that fits the machine's foreground ceiling, and it says in its own log
    // which sections it never ran (#97).
    if std::env::var("GOON_SCALE_ORDERS_ONLY").is_ok() {
        fact_key_costs(&conn).map_err(|e| format!("fact key columns: {e}"))?;
        sort_costs(&conn).map_err(|e| format!("typed orders: {e}"))?;
        println!("\nNOT MEASURED in this run: the index and cursor forms, the descending pair,");
        println!("the tag predicate shape, the typed prefix read, paging and the delete shift,");
        println!("the cardinality crossover and the shape choice: GOON_SCALE_ORDERS_ONLY asked");
        println!("for the typed orders and the fact-key columns only. Every number above is the");
        println!("same fixture, the same machine and the same shipping statements as a full run.");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
        return Ok(());
    }

    // Decision 9 and the two cursor forms, measured with and without an index on the
    // grid sort key. Each of these sections creates and drops what it needs, so the
    // ones after it still describe the schema the app creates.
    index_and_cursor_forms(&conn).map_err(|e| format!("index options: {e}"))?;
    descending_pair(&conn).map_err(|e| format!("descending pair: {e}"))?;
    // The last unmeasured option in plan §9 decision 9, and the one that decides
    // whether the ~50 ms target is a budget the board has to restate or one the
    // code can meet.
    tag_predicate_shape(&conn).map_err(|e| format!("tag predicate shape: {e}"))?;

    // #97: the fact order reads a materialized column now, so the card's open questions
    // are measured here — what keeping the column current costs a fact write, what one
    // 100 k-item upgrade pays, and whether an index on the key buys anything. It leaves
    // the schema as the app creates it, so `sort_costs` after it times the shipping shape.
    fact_key_costs(&conn).map_err(|e| format!("fact key columns: {e}"))?;
    fact_filter_costs(&conn).map_err(|e| format!("fact filter forms: {e}"))?;
    fact_index_ship_costs(&conn).map_err(|e| format!("fact order indexes: {e}"))?;

    // #90: the order is now a term in the box, so a typed order is part of what the grid
    // pays for. Read-only, and before `paging`, which ends by deleting rows.
    sort_costs(&conn).map_err(|e| format!("typed orders: {e}"))?;

    // #95: what one keystroke of the query box pays for now that the typed prefix runs
    // inside the SQL. Read-only, so it sits with the other read-only sections.
    suggest_costs(&conn).map_err(|e| format!("the typed prefix read: {e}"))?;

    // #110: the meta-tag rows the dropdown added to that keystroke read — their honesty
    // checks first, then their cost, in the section right after the read they extend.
    meta_tag_ship_costs(&conn).map_err(|e| format!("the meta tag dropdown: {e}"))?;

    // Last of the read-only sections, because it ends by deleting rows: decision 10
    // (plan §9), measured instead of argued.
    paging(&conn).map_err(|e| format!("paging: {e}"))?;

    // After everything else, because it is the only section that adds rows: the
    // synthetic alias tags its cardinality ladder needs are dropped again before it
    // returns.
    cardinality_crossover(&conn).map_err(|e| format!("cardinality crossover: {e}"))?;

    // Decision 13: which predicate shape the planner should get, measured in the three
    // states of planner knowledge a real vault can be in, with the AND and the negation
    // measured rather than reasoned about. Last because it is the only section that
    // touches `sqlite_stat1`, and it leaves the database the way the app makes it.
    shape_choice(&conn).map_err(|e| format!("shape choice: {e}"))?;

    drop(conn);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// Removes the probe's own scratch folder when the run ends, by whatever route it ended
/// — including a section that returned `Err` halfway through. Only this folder, which this
/// process made and named (`DEVELOPMENT` invariant 43).
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        // This fixture is 100+ MB of plaintext SQLite, so leaving it behind is real
        // damage, and it did get left behind: `%TEMP%` had seven of these folders from
        // earlier runs of this probe, each still holding `scale.db` (and one its
        // `-wal`/`-shm` pair), because a single `remove_dir_all` right after the
        // connection closes is refused on Windows — the WAL and its shared-memory map
        // go away a moment after the handle does. So this retries, and says which
        // happened instead of swallowing the error (`DEVELOPMENT` invariant 43).
        for attempt in 0..8 {
            match std::fs::remove_dir_all(&self.0) {
                Ok(()) => {
                    eprintln!("probe scratch {} removed", self.0.display());
                    return;
                }
                // Somebody else got to it first; that is the outcome we wanted.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return,
                Err(last) => {
                    if attempt == 7 {
                        eprintln!(
                            "probe scratch {} is STILL THERE after 8 attempts ({last}) - \
                             delete it by hand",
                            self.0.display()
                        );
                    } else {
                        std::thread::sleep(std::time::Duration::from_millis(250));
                    }
                }
            }
        }
    }
}

/// The grid order, read from `db::GRID_ORDER` rather than written out again here:
/// the page, the select-all list and this probe's counter-example have to sort the
/// same way, and a probe that invented its own order would be measuring a query
/// production never runs. TEXT on both sides, which is stage S3's order.
const ORDER: &str = db::GRID_ORDER;

/// Where `updated_at` sits in `db::page_columns`. Both page readers take it from
/// that column, so the cursor the probe measures is built from the same value the
/// `ORDER BY` compares — and both shapes return the same columns, which is what makes
/// their timings comparable. #90 made the column list a function of the order and gave
/// the grid's own order one extra column, `items.updated_at AS _key0`: that is the
/// value the cursor is minted from, and a stamp column costs nothing to read twice.
const UPDATED_AT_COLUMN: usize = 6;

/// A cursor in the grid's own order, made by hand. Production mints a cursor from the
/// page it came from (`db::page_rows`), but this probe measures the shipping statement
/// against statements it writes itself, so it has to be able to say "the run stopped on
/// this row" without reading a page first - and `sort` has to be spelled the way the
/// order spells it, or `page_statement` reads the cursor as belonging to another sort
/// and answers page 1.
fn grid_cursor(stamp: String, id: String) -> db::PageCursor {
    db::PageCursor {
        sort: query::Sort::spec(query::Sort::GRID),
        keys: vec![Some(db::CursorValue::Text(stamp))],
        id,
    }
}

/// The stamp a grid-order cursor stopped on. The hand-written statements below bind
/// their own parameters, so they want the value rather than the cursor, and `_key0` is
/// `items.updated_at`, which is why it is always text here.
fn stamp_of(cursor: &db::PageCursor) -> String {
    match cursor.keys.first() {
        Some(Some(db::CursorValue::Text(stamp))) => stamp.clone(),
        other => panic!("the grid cursor's first key is a stamp, got {other:?}"),
    }
}

/// The page shape this stage **replaced**, kept here as the counter-example: the
/// page statement production runs contains no offset anywhere in it.
fn offset_page(
    conn: &Connection,
    where_sql: &str,
    plan: &query::Plan,
    offset: i64,
) -> Vec<(String, String)> {
    let sql = format!(
        "{}{where_sql}{ORDER} LIMIT ? OFFSET ?",
        db::page_columns(query::Sort::GRID)
    );
    let mut params = plan.params.clone();
    params.push(query::Value::Int(PAGE));
    params.push(query::Value::Int(offset));
    let mut stmt = conn.prepare_cached(&sql).expect("offset page prepares");
    stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
        Ok((r.get(0)?, r.get(UPDATED_AT_COLUMN)?))
    })
    .expect("offset page runs")
    .collect::<Result<Vec<_>, _>>()
    .expect("offset page rows")
}

/// The page shape production runs, taken from `db::page_statement` itself: the
/// timings and the `EXPLAIN` below are of the shipping SQL, not a paraphrase of it.
fn cursor_page(
    conn: &Connection,
    plan: &query::Plan,
    cursor: Option<&db::PageCursor>,
) -> Vec<(String, String)> {
    let (sql, params) = db::page_statement(Scope::Media, plan, cursor, PAGE);
    let mut stmt = conn.prepare_cached(&sql).expect("cursor page prepares");
    stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
        Ok((r.get(0)?, r.get(UPDATED_AT_COLUMN)?))
    })
    .expect("cursor page runs")
    .collect::<Result<Vec<_>, _>>()
    .expect("cursor page rows")
}

/// Decision 10 (plan §9): does the grid page by `OFFSET`, or by a cursor over its
/// own sort key? Two things decide it, and both are measured here rather than
/// argued: the **cost** at depth (an offset has to produce the rows before the page
/// and throw them away), and the **correctness** of continuing a page walk across a
/// bulk delete, which is what #73's *Delete selected* does to a grid the user is
/// looking at.
fn paging(conn: &Connection) -> rusqlite::Result<()> {
    for text in ["big_breasts", "big_breasts -anal", "-size>1gb type:gif"] {
        page_costs(conn, text)?;
    }
    // Last, and only once, because it deletes rows: every number above is measured
    // on the fixture exactly as the table above printed it.
    delete_shift(conn, "big_breasts")
}

/// The cost half: the plan SQLite picks for both shapes, and the page time at
/// several depths. `EXPLAIN` is printed rather than summarised because it is the
/// diagnosis - whether a deep page pays for a sort of the whole match set or an
/// index walk that stops early is visible in the text.
fn page_costs(conn: &Connection, text: &str) -> rusqlite::Result<()> {
    let plan = query::parse(text, Scope::Media)
        .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
        .plan();
    let where_sql = db::planned_where(Scope::Media, &plan);
    let total = db::count_matches(conn, Scope::Media, &plan)?;
    let pages = (total + PAGE - 1) / PAGE;
    println!("\npaging {text:?}: {total} matches in {pages} pages of {PAGE}");

    // A real cursor to explain against: the last row of page 1, read with the
    // statement production runs.
    let first = cursor_page(conn, &plan, None);
    let last = first.last().expect("page 1 has rows");
    let seed = grid_cursor(last.1.clone(), last.0.clone());
    let mut off_params = plan.params.clone();
    off_params.push(query::Value::Int(PAGE));
    off_params.push(query::Value::Int((pages.max(1) - 1) * PAGE));
    explain_shape(
        conn,
        "offset page",
        &format!(
            "{}{where_sql}{ORDER} LIMIT ? OFFSET ?",
            db::page_columns(query::Sort::GRID),
        ),
        &off_params,
    );
    let (cur_sql, cur_params) = db::page_statement(Scope::Media, &plan, Some(&seed), PAGE);
    explain_shape(conn, "cursor page", &cur_sql, &cur_params);

    println!(
        "  {:>6} {:>9} {:>14} {:>14} {:>9} {:>6}",
        "page", "offset", "offset p50/p95", "cursor p50/p95", "delta", "rows"
    );
    // Depth is the whole point: page 1 is where both shapes cost the same, and the
    // last page is where an offset has walked every row before it. Never past the
    // end: a page that does not exist measures an empty result, not a deep one.
    let mut depths: Vec<i64> = vec![1, 4, pages.min(40), pages];
    depths.retain(|&p| p >= 1);
    depths.sort_unstable();
    depths.dedup();
    let mut cursor: Option<db::PageCursor> = None;
    let mut walked = 0_i64;
    for &page in &depths {
        while walked < page - 1 {
            match cursor_page(conn, &plan, cursor.as_ref()).last() {
                Some((id, at)) => cursor = Some(grid_cursor(at.clone(), id.clone())),
                None => break,
            }
            walked += 1;
        }
        let offset = (page - 1) * PAGE;
        let offs = timed(|| offset_page(conn, &where_sql, &plan, offset));
        let cur = cursor.clone();
        let key = timed(|| cursor_page(conn, &plan, cur.as_ref()));
        // Both shapes must land on the same page. If they ever stop agreeing, the
        // timings are comparing different work, so the probe says so instead of
        // printing a pretty difference.
        let off_rows = offset_page(conn, &where_sql, &plan, offset).len();
        let cur_rows = cursor_page(conn, &plan, cur.as_ref()).len();
        assert_eq!(
            off_rows, cur_rows,
            "{text:?} page {page}: offset and cursor returned different page sizes"
        );
        println!(
            "  {:>6} {:>9} {:>7}/{:<6} {:>7}/{:<6} {:>8} ms {:>6}",
            page,
            offset,
            offs.0,
            offs.1,
            key.0,
            key.1,
            offs.0 as i64 - key.0 as i64,
            off_rows,
        );
    }
    Ok(())
}

/// The worked examples of plan §4, timed through the shipping entry points: the grid
/// page **and** its paired total (`search_items`, the one call the desktop makes), and
/// `count_matches` on its own, so the difference between the columns is what the page
/// alone costs. Split out of `main` so the orders-only gate prints the same table a full
/// run prints instead of a paraphrase of it.
fn query_table(conn: &Connection) -> rusqlite::Result<()> {
    println!(
        "{:<44} {:>9} {:>9} {:>9} {:>9} {:>9}",
        "query", "grid+tot", "p95", "count p50", "count p95", "matches"
    );
    let mut worst = (0_u128, String::new());
    for text in QUERIES {
        let plan = query::parse(text, Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
            .plan();
        let matches = db::count_matches(conn, Scope::Media, &plan)?;
        let page =
            timed(|| db::search_items(conn, Scope::Media, &plan, PAGE, None, true).expect("page"));
        let total = timed(|| db::count_matches(conn, Scope::Media, &plan).expect("counts"));
        println!(
            "{:<44} {:>8} ms {:>8} ms {:>8} ms {:>8} ms {:>9}",
            text, page.0, page.1, total.0, total.1, matches
        );
        if page.1 > worst.0 {
            worst = (page.1, (*text).to_string());
        }
    }
    println!(
        "\nslowest grid call (page + total): {:?} at {} ms",
        worst.1, worst.0
    );
    Ok(())
}

/// #97: the fact sort keys stopped being a subquery and became columns on `items`
/// filled by triggers (schema v12). Three questions the card left open, measured rather
/// than inherited:
///
/// * the **write side**: the facts job writes `BATCH` = 200 measurements at a time
///   (`apps/desktop/src-tauri/src/facts.rs`), so 200 stored-row updates are timed with
///   the triggers keeping the keys, then again with the columns and triggers gone. The
///   delta is what keeping one key current costs. The fixture's `media` rows hold an
///   8-byte stub, so a row rewrite costs less here than in a real vault, which makes the
///   trigger's share of the write **larger** here than it is in an app vault — a floor
///   pointing the wrong way, and the record says so;
/// * the **upgrade**: one 100 k-item vault rewound to v11 (columns and triggers dropped,
///   one fact written while nothing was keeping the keys), then migrated as a single
///   timed pass, with every column checked against its own definition afterwards;
/// * the **index options**: the card's second option, an index over fact-carrying items,
///   tried in three shapes — plain, partial, and one shaped like the shipping
///   `ORDER BY` (`fact_bytes IS NULL, fact_bytes DESC, id`) — each created, `ANALYZE`d
///   so the planner is not guessing, printed from `EXPLAIN QUERY PLAN`, and timed. Each
///   is dropped again: the app creates no index on the key.
fn fact_key_costs(conn: &Connection) -> rusqlite::Result<()> {
    const TRIGGERS: [&str; 6] = [
        "fact_keys_media_ai",
        "fact_keys_media_au",
        "fact_keys_media_ad",
        "fact_keys_sources_ai",
        "fact_keys_sources_au",
        "fact_keys_sources_ad",
    ];
    const COLUMNS: [&str; 4] = [
        "fact_bytes",
        "fact_duration_ms",
        "fact_width",
        "fact_source",
    ];

    println!("\n=== #97: what the fact keys as columns cost ===");

    // The facts job's own batch. `SET bytes = bytes` writes the same value on purpose:
    // the trigger fires because the column is written, and re-measuring must not drift
    // the numbers every later section reads.
    let batch: Vec<i64> = conn
        .prepare("SELECT id FROM media WHERE kind = 'full' LIMIT 200")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if batch.len() < 200 {
        panic!(
            "the fixture offered {} stored rows to write, not 200",
            batch.len()
        );
    }
    let write_batch = |c: &Connection| {
        for id in &batch {
            c.execute(
                "UPDATE media SET bytes = bytes WHERE id = ?1",
                rusqlite::params![id],
            )
            .expect("fact write");
        }
    };

    let with = timed(|| write_batch(conn));
    for t in TRIGGERS {
        conn.execute(&format!("DROP TRIGGER {t}"), [])?;
    }
    // The v13 indexes cover these columns, and SQLite refuses to drop a column an index still
    // names — `error in index items_fact_bytes_asc_idx after drop column: no such column:
    // fact_bytes`, which is how this section stopped on 2026-12-25. The order is index first,
    // column second, for the same reason `db.rs`'s v12-backfill test drops the triggers first;
    // the upgrade pass below re-runs every step, so the indexes come back with the columns.
    for (name, _) in db::fact_index_ddls() {
        conn.execute(&format!("DROP INDEX IF EXISTS {name}"), [])?;
    }
    for c in COLUMNS {
        conn.execute(&format!("ALTER TABLE items DROP COLUMN {c}"), [])?;
    }
    conn.execute(
        "UPDATE meta SET value = '11' WHERE key = 'schema_version'",
        [],
    )?;
    // One write in the state a real upgrade arrives in: no columns, nothing keeping
    // them. The v12 backfill reads the fact tables rather than a journal, so this row
    // is counted by the upgrade below.
    conn.execute(
        "UPDATE media SET bytes = bytes WHERE id = ?1",
        rusqlite::params![batch[0]],
    )?;
    let without = timed(|| write_batch(conn));
    let delta = with.0 as i64 - without.0 as i64;
    println!(
        "  one facts batch ({} stored measurements): {} ms with the keys kept, {} ms with them gone",
        batch.len(),
        with.0,
        without.0
    );
    println!(
        "    keeping a key current costs {delta} ms a batch, {:.1} us a row (p95 {} vs {} ms)",
        (delta as f64 * 1000.0) / batch.len() as f64,
        with.1,
        without.1
    );

    let upgraded = Instant::now();
    db::init_schema(conn)?;
    // The label says what the run does now: `init_schema` carries a v11 vault all the way to
    // the shipped version, so this pass includes every step since — as of #107, the v15
    // re-derive of `items.fact_source` is part of the same measured pass.
    println!(
        "  v11 -> v{} over {ITEMS} items, one pass: {} ms ({} columns backfilled, {} triggers \
         created, plus every step since v12)",
        goon_core::SCHEMA_VERSION,
        upgraded.elapsed().as_millis(),
        COLUMNS.len(),
        TRIGGERS.len()
    );

    // Right, not just fast: every column against the definition the query box filters
    // by, read from `query::fact_key` itself rather than paraphrased here.
    let defs = [
        ("fact_bytes", query::fact_key("bytes")),
        ("fact_duration_ms", query::fact_key("duration_ms")),
        ("fact_width", query::fact_key("width")),
        ("fact_source", query::source_key()),
    ];
    let mut disagree = 0_i64;
    for (col, expr) in &defs {
        let rows: i64 = conn.query_row(
            &format!(
                "SELECT count(*) FROM items WHERE ({col} IS NULL) <> ({expr} IS NULL) \
                 OR ({col} IS NOT NULL AND {expr} IS NOT NULL AND {col} <> {expr})"
            ),
            [],
            |r| r.get(0),
        )?;
        disagree += rows;
    }
    println!("  rows whose column disagrees with its definition after the upgrade: {disagree}");

    // The reads, in the two shapes the card names: the fact order over the whole view,
    // and a fact order under a tag filter. The plan SQLite picks is printed each time,
    // because whether the index is used at all is the answer, not a detail.
    let read_orders = |label: &str| -> rusqlite::Result<()> {
        for text in ["sort:size", "big_breasts sort:size:asc"] {
            let plan = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
                .plan();
            let page = timed(|| {
                db::search_items(conn, Scope::Media, &plan, PAGE, None, true).expect("page + total")
            });
            let first = db::search_items(conn, Scope::Media, &plan, PAGE, None, false)?;
            let (sql, params) =
                db::page_statement(Scope::Media, &plan, first.next_cursor.as_ref(), PAGE);
            explain_shape(conn, &format!("{label} | {text}"), &sql, &params);
            println!(
                "    {text}: page 1 + its total p50 {} ms, p95 {} ms",
                page.0, page.1
            );
        }
        Ok(())
    };

    println!("\n  the schema the app creates (no index on the key):");
    // Since v13 the app *does* create an index for every fact order, so this section's
    // "no index" baseline has to take them off to mean anything, and put them back
    // afterwards — otherwise item 65's table reads as though nothing shipped.
    let shipped_ddls: Vec<String> = db::fact_index_ddls()
        .into_iter()
        .map(|(_, ddl)| ddl)
        .collect();
    for (name, _) in db::fact_index_ddls() {
        conn.execute(&format!("DROP INDEX IF EXISTS {name}"), [])?;
    }
    read_orders("no index")?;
    for (label, name, ddl) in [
        (
            "plain",
            "items_fact_bytes_plain",
            "CREATE INDEX items_fact_bytes_plain ON items (fact_bytes)",
        ),
        (
            "order-shaped",
            "items_fact_bytes_order",
            "CREATE INDEX items_fact_bytes_order ON items \
             ((fact_bytes IS NULL), fact_bytes DESC, id)",
        ),
        (
            "partial",
            "items_fact_bytes_partial",
            "CREATE INDEX items_fact_bytes_partial ON items (fact_bytes) \
             WHERE fact_bytes IS NOT NULL",
        ),
    ] {
        let made = Instant::now();
        conn.execute(ddl, [])?;
        let made_ms = made.elapsed().as_millis();
        let analyzed = Instant::now();
        conn.execute("ANALYZE", [])?;
        println!(
            "\n  {label} index ({ddl}) — built in {made_ms} ms, ANALYZE {} ms:",
            analyzed.elapsed().as_millis()
        );
        read_orders(label)?;
        conn.execute(&format!("DROP INDEX {name}"), [])?;
    }
    // And the shipped ones back, so `sort_costs` after this section times the schema the
    // app actually creates rather than the stripped-down one this section compared against.
    for ddl in &shipped_ddls {
        conn.execute(ddl, [])?;
    }
    println!(
        "\n  this section's three experimental indexes are dropped again, and the {} indexes \
         v13 ships are back.",
        shipped_ddls.len()
    );
    Ok(())
}

/// #97's second half, per the operator's ruling of 2026-12-23 that the indexes get
/// built. It measures the candidate shapes in the order the decision has to be made in:
///
/// * **does the planner use the index at all, and does it need `ANALYZE` first?** That is
///   the first question, not a footnote: an index SQLite ignores is write cost with no
///   read, and a vault that predates the migration already has `sqlite_stat1` rows for its
///   older indexes with no row for a new one, while SQLite's automatic `ANALYZE` only runs
///   when that table is *empty*. Each shape is therefore read twice — once with the index
///   created and its statistics absent, once after an `ANALYZE` — and the `sqlite_stat1`
///   rows for the new index are printed in both states.
/// * **which shape, at which depth**: page 1 and page 20 by cursor, over the whole view and
///   under a tag, for every sortable fact key in both directions, since an index answers
///   one direction only ([`query::Sort::index_terms`]).
/// * **what it costs on the write side**: one facts batch of 200 stored measurements with
///   no fact index, with the default-direction set, and with both directions; then what
///   each index costs to build and to hold on disk.
///
/// Every index it creates it drops again, and the section says so in its own output.
fn fact_index_ship_costs(conn: &Connection) -> rusqlite::Result<()> {
    // Fewer reps than the file's 21, because this section runs the same read in several
    // index states and the whole point is that it finishes inside the machine's ceiling.
    // Every line this prints names the rep count it used.
    const REPS: usize = 9;
    println!("\n=== #97: do the fact-order indexes get used, and what do they cost ===");
    println!("  every number in this section is a p50 of {REPS} reps (the other sections use 21),");
    println!("  on the same fixture, same machine, same shipping statements.");

    // The plan line that matters: how the page reaches `items`, and whether it still has
    // to sort. The shipping page also carries the thumbnail `EXISTS`, whose own
    // `USE TEMP B-TREE` is identical in every one of these shapes — the reason
    // [`driving_step`] explains an id-only statement, and the reason this one prints only
    // the lines that can change.
    let plan_of = |sql: &str, params: &[query::Value]| -> rusqlite::Result<()> {
        let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
        let lines: Vec<String> = stmt
            .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                r.get::<_, String>(3)
            })?
            .flatten()
            .map(|l| l.trim().to_string())
            .collect();
        let drive = lines
            .iter()
            .find(|l| l.contains("items"))
            .cloned()
            .unwrap_or_else(|| "nothing in the plan names items".to_string());
        let sort = lines
            .iter()
            .find(|l| l.contains("TEMP B-TREE"))
            .cloned()
            .unwrap_or_else(|| "no sort step".to_string());
        println!("      plan: {drive} ; {sort}");
        Ok(())
    };

    // One page, timed, with its plan printed. `depth` is how many pages in, walked with
    // the cursor the page before left — the way the grid actually gets deep, since the
    // shipping statement has no offset.
    let read = |text: &str, depth: usize| -> rusqlite::Result<()> {
        let plan = query::parse(text, Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
            .plan();
        let mut cursor = None;
        for _ in 1..depth {
            let page = db::search_items(conn, Scope::Media, &plan, PAGE, cursor.as_ref(), false)
                .expect("a page before the timed one runs");
            cursor = page.next_cursor;
        }
        let (sql, params) = db::page_statement(Scope::Media, &plan, cursor.as_ref(), PAGE);
        plan_of(&sql, &params)?;
        let t = timed_n(REPS, || {
            let page = db::search_items(conn, Scope::Media, &plan, PAGE, cursor.as_ref(), true)
                .expect("page + total runs");
            (page.items.len(), page.total)
        });
        let (p50, p95) = t;
        println!("    {text:<26} page {depth:<3} p50 {p50} ms (p95 {p95}) — {REPS} reps");
        Ok(())
    };

    // What the planner knows about each of these indexes: its `sqlite_stat1` row, or the
    // printed absence of one. Whether statistics exist decides whether the index gets used,
    // so every shape prints the rows rather than being described as "with no statistics".
    let stat_rows = |names: &[&str]| -> rusqlite::Result<String> {
        let mut out = Vec::new();
        for name in names {
            let row: Option<String> = conn
                .query_row(
                    "SELECT stat FROM sqlite_stat1 WHERE idx = ?1",
                    [name],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            out.push(match row {
                Some(stat) => format!("{name}={stat}"),
                None => format!("{name}=NO STAT ROW"),
            });
        }
        Ok(out.join("  "))
    };

    // The orders the ruling is about: every sortable fact, both directions, and the same
    // fact under a tag — the shape #97's own table still puts at ~96 ms a page.
    const ORDERS: [(&str, usize); 10] = [
        ("sort:size", 1),
        ("sort:size", 20),
        ("sort:size:asc", 1),
        ("sort:size:asc", 20),
        ("sort:length", 1),
        ("sort:width", 1),
        ("sort:source:desc", 1),
        ("big_breasts sort:size", 1),
        ("big_breasts sort:size", 20),
        ("big_breasts sort:size:asc", 1),
    ];
    // The baseline is the schema **before** v13, so this takes the shipped indexes off
    // first: since v13, `init_schema` — which built the fixture — creates them, and a
    // "no index" line read with them present would be a lie. They go back at the end of
    // the section, and every shape measured in between is created and dropped by name.
    let shipped: Vec<(String, String)> = db::fact_index_ddls();
    for (name, _) in &shipped {
        conn.execute(&format!("DROP INDEX IF EXISTS {name}"), [])?;
    }
    println!(
        "\n  the schema before v13 — no index over a fact key (the {} indexes v13 ships, \
         dropped for this baseline):",
        shipped.len()
    );
    for (text, depth) in ORDERS {
        read(text, depth)?;
    }

    // Both directions of one key, since an index answers one direction; the DDL comes from
    // `db::fact_index_ddl`, which is what a migration would create — so what is measured
    // here is the shipped string, not a paraphrase of it.
    const SHAPES: [(Option<Scope>, &str); 2] = [
        (None, "whole table"),
        (Some(Scope::Media), "partial on the media view"),
    ];
    for (scope, shape_label) in SHAPES {
        let made = [
            db::fact_index_ddl(SortField::Size, Dir::Desc, scope),
            db::fact_index_ddl(SortField::Size, Dir::Asc, scope),
        ];
        let built = Instant::now();
        for (_, ddl) in &made {
            conn.execute(ddl, [])?;
        }
        println!(
            "\n  {} index, both directions of `size` — built in {} ms:\n    {}",
            shape_label,
            built.elapsed().as_millis(),
            made.iter()
                .map(|(n, _)| n.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );
        println!(
            "    statistics: {}",
            stat_rows(&[made[0].0.as_str(), made[1].0.as_str()])?
        );
        println!("    as a vault meets it — index created, no ANALYZE since:");
        for text in ["sort:size", "sort:size:asc", "big_breasts sort:size"] {
            read(text, 1)?;
        }
        let analyzed = Instant::now();
        conn.execute("ANALYZE", [])?;
        println!(
            "    after ANALYZE ({} ms): {}",
            analyzed.elapsed().as_millis(),
            stat_rows(&[made[0].0.as_str(), made[1].0.as_str()])?
        );
        for text in ["sort:size", "sort:size:asc", "big_breasts sort:size"] {
            read(text, 1)?;
        }
        for (name, _) in &made {
            conn.execute(&format!("DROP INDEX {name}"), [])?;
        }
    }

    // The whole set, in both states: four keys × two directions. Whether an index over a
    // key whose measured share is low (only `width` on a video, say) gets used at all is
    // this loop's answer, key by key.
    for (scope, shape_label) in SHAPES {
        let set = IndexSet::defaults(conn, scope)?;
        println!(
            "\n  the default-direction set in the {shape_label} shape: {} indexes, built in {} ms",
            set.names.len(),
            set.built_ms
        );
        println!("    no ANALYZE since:");
        for (text, _) in ORDERS.iter().take(7) {
            read(text, 1)?;
        }
        conn.execute("ANALYZE", [])?;
        println!("    after ANALYZE:");
        for (text, _) in ORDERS.iter().take(7) {
            read(text, 1)?;
        }
        set.drop_all(conn)?;
    }

    // The write side, because every index here is over a column six triggers rewrite on
    // every facts pass. Same batch as the column-cost section: 200 stored measurements,
    // written the way `apps/desktop/src-tauri/src/facts.rs` writes them.
    let batch: Vec<i64> = conn
        .prepare("SELECT id FROM media WHERE kind = 'full' LIMIT 200")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    if batch.len() < 200 {
        panic!(
            "the fixture offered {} stored rows to write, not 200",
            batch.len()
        );
    }
    let write_batch = |c: &Connection| {
        for id in &batch {
            c.execute(
                "UPDATE media SET bytes = bytes WHERE id = ?1",
                rusqlite::params![id],
            )
            .expect("a fact write runs");
        }
    };
    let none_ms = timed_n(REPS, || write_batch(conn)).0;
    println!(
        "\n  one facts batch ({} stored measurements), {REPS} reps:",
        batch.len()
    );
    println!("    no fact index           p50 {none_ms} ms");
    for (scope, shape_label) in SHAPES {
        let four = IndexSet::defaults(conn, scope)?;
        let ms = timed_n(REPS, || write_batch(conn)).0;
        println!(
            "    {shape_label}, 4 indexes  p50 {ms} ms (+{} ms a batch)",
            ms - none_ms
        );
        four.drop_all(conn)?;
        let eight = IndexSet::both_directions(conn, scope)?;
        let ms = timed_n(REPS, || write_batch(conn)).0;
        println!(
            "    {shape_label}, 8 indexes  p50 {ms} ms (+{} ms a batch), after the 4 were dropped",
            ms - none_ms
        );
        eight.drop_all(conn)?;
    }
    let after = timed_n(REPS, || write_batch(conn)).0;
    println!("    after dropping them again p50 {after} ms (nothing shipped changed)");

    // The configuration that actually ships, read at every depth this section reads. These
    // are the same strings `migrate_v13` runs, so the record quotes the shipping set rather
    // than a candidate that was only ever measured.
    let made = Instant::now();
    for (_, ddl) in &shipped {
        conn.execute(ddl, [])?;
    }
    // Statistics state that matches what v13 delivers on a real first open. The shapes above
    // each ran an `ANALYZE`, and those rows are still in `sqlite_stat1` under these very
    // names, so this read would otherwise be an indexed *and analysed* vault — which the
    // migration does not produce. The probe removes them here and says so; the same read
    // after an `ANALYZE` is the "after ANALYZE" line of the shape comparisons above.
    let has_stats: i64 = conn.query_row(
        "SELECT count(*) FROM sqlite_master WHERE type = 'table' AND name = 'sqlite_stat1'",
        [],
        |r| r.get(0),
    )?;
    let mut stale = 0;
    if has_stats > 0 {
        // `sqlite_stat1`'s own columns are `tbl`, `idx`, `stat` — not the names a
        // `sqlite_master` query uses, which is what this line first asked for.
        stale = conn.query_row(
            "SELECT count(*) FROM sqlite_stat1 WHERE tbl = 'items' AND idx LIKE 'items_fact_%'",
            [],
            |r| r.get(0),
        )?;
        conn.execute(
            "DELETE FROM sqlite_stat1 WHERE tbl = 'items' AND idx LIKE 'items_fact_%'",
            [],
        )?;
    }
    println!(
        "\n  the shipped set — {} indexes, both directions of four keys, whole table, built in \
         {} ms, no ANALYZE:",
        shipped.len(),
        made.elapsed().as_millis()
    );
    println!(
        "    statistics: {} leftover rows for these names from the ANALYZE runs above, removed \
         by this probe — a vault that just migrated has none",
        stale
    );
    let shipped_names: Vec<&str> = shipped.iter().map(|(n, _)| n.as_str()).collect();
    println!("    statistics now: {}", stat_rows(&shipped_names[..4])?);
    println!("                    {}", stat_rows(&shipped_names[4..])?);
    for (text, depth) in ORDERS {
        read(text, depth)?;
    }

    // The upgrade a real vault pays, timed: v12 (fact columns filled, nothing indexed) to
    // v13. The drop and the version stamp are this probe's own rewind and are printed
    // separately, so nobody reads them as part of the migration's cost.
    for (name, _) in &shipped {
        conn.execute(&format!("DROP INDEX {name}"), [])?;
    }
    conn.execute(
        "UPDATE meta SET value = '12' WHERE key = 'schema_version'",
        [],
    )?;
    let started = Instant::now();
    db::init_schema(conn)?;
    println!(
        "\n  v12 -> v13 over {ITEMS} items: {} ms — {} indexes in one transaction, no ANALYZE",
        started.elapsed().as_millis(),
        shipped.len()
    );

    // What one index costs to build, and what it costs to sit in the file. Size is the
    // change in *used* pages (`page_count - freelist_count`), measured around one create:
    // a bare page-count delta reads as noise on a file with a free list, because a dropped
    // index's pages are handed to the next one instead of being left behind.
    println!("\n  what one index costs at 100k items (built, dropped, one at a time):");
    let page_size: i64 = conn.query_row("PRAGMA page_size", [], |r| r.get(0))?;
    let used_pages = |c: &Connection| -> rusqlite::Result<i64> {
        let total: i64 = c.query_row("PRAGMA page_count", [], |r| r.get(0))?;
        let free: i64 = c.query_row("PRAGMA freelist_count", [], |r| r.get(0))?;
        Ok(total - free)
    };
    for field in [
        SortField::Size,
        SortField::Length,
        SortField::Width,
        SortField::Source,
    ] {
        for dir in [field.default_dir(), other_dir(field.default_dir())] {
            let (name, ddl) = db::fact_index_ddl(field, dir, None);
            // It comes down before it goes up, untimed: the `init_schema` run above created
            // this index, and timing `CREATE INDEX IF NOT EXISTS` over an index that is
            // already there would read 0 ms — which is what this line first read.
            conn.execute(&format!("DROP INDEX IF EXISTS {name}"), [])?;
            let before = used_pages(conn)?;
            let made = Instant::now();
            conn.execute(&ddl, [])?;
            let built_ms = made.elapsed().as_millis();
            let pages = used_pages(conn)? - before;
            println!(
                "    {name:<34} {built_ms:>4} ms to build, {} KiB on disk",
                pages * page_size / 1024
            );
            conn.execute(&format!("DROP INDEX {name}"), [])?;
        }
    }
    // Back to the state a vault is left in after opening: the shipped set, present.
    for (_, ddl) in &shipped {
        conn.execute(ddl, [])?;
    }
    println!(
        "  this section's experimental creates and drops are done, and the {} shipped indexes \
         are back:",
        shipped.len()
    );
    println!("  the schema is what `init_schema` leaves.");
    Ok(())
}

/// The direction that is not this one — so the probe can time the reversed order, which is
/// the one the default set does not index.
fn other_dir(dir: Dir) -> Dir {
    match dir {
        Dir::Asc => Dir::Desc,
        Dir::Desc => Dir::Asc,
    }
}

/// The candidate set of fact-order indexes: the four sortable fact keys, in the default
/// direction or in both, in one shape (whole table, or partial on a view). Created and
/// dropped as one unit so a section cannot leave the fixture holding an index a later
/// section reads.
struct IndexSet {
    names: Vec<String>,
    built_ms: u128,
}

impl IndexSet {
    fn defaults(conn: &Connection, scope: Option<Scope>) -> rusqlite::Result<Self> {
        Self::build(conn, scope, false)
    }

    fn both_directions(conn: &Connection, scope: Option<Scope>) -> rusqlite::Result<Self> {
        Self::build(conn, scope, true)
    }

    fn build(conn: &Connection, scope: Option<Scope>, both: bool) -> rusqlite::Result<Self> {
        let made = Instant::now();
        let mut names = Vec::new();
        for field in [
            SortField::Size,
            SortField::Length,
            SortField::Width,
            SortField::Source,
        ] {
            let dirs = [field.default_dir(), other_dir(field.default_dir())];
            for dir in if both { &dirs[..] } else { &dirs[..1] } {
                let (name, ddl) = db::fact_index_ddl(field, *dir, scope);
                conn.execute(&ddl, [])?;
                names.push(name);
            }
        }
        Ok(Self {
            names,
            built_ms: made.elapsed().as_millis(),
        })
    }

    fn drop_all(self, conn: &Connection) -> rusqlite::Result<()> {
        for name in &self.names {
            conn.execute(&format!("DROP INDEX {name}"), [])?;
        }
        Ok(())
    }
}

/// #104: one fact predicate spelled **two ways** on the same fixture — the stored
/// column the app reads now, and the pair walk it read before — timed side by side,
/// with their row counts required to agree. The speed-up is only a speed-up if both
/// spellings answer the same items, and at 100 k that is cheap to check rather than
/// reason about.
///
/// Each case is timed in three shapes (paired total, page, page deep in the answer
/// set), because the page alone is the shape that hides the difference: it stops at
/// `PAGE` rows off a newest-first scan, so it never answers the filter often enough to
/// show a cost. The cases that plan to the walk anyway are printed with their own cost
/// rather than skipped: `height>` has no stored column, and a near-end comparison
/// cannot be answered by a maximum, so an unchanged number is part of the record too.
fn fact_filter_costs(conn: &Connection) -> rusqlite::Result<()> {
    println!("\n=== #104: one fact filter, stored column vs pair walk ===");
    const CASES: [(&str, &str, &str, i64); 6] = [
        ("size>100mb", "bytes", ">", 100 * 1024 * 1024),
        ("size>=1mb", "bytes", ">=", 1024 * 1024),
        ("width>1200", "width", ">", 1200),
        ("length>2m", "duration_ms", ">", 120_000),
        // The near end: a maximum cannot answer "is any side below the bound", so
        // the planner keeps the walk and the number should not move.
        ("size<100mb", "bytes", "<", 100 * 1024 * 1024),
        // The far end, but no stored column for this fact.
        ("height>800", "height", ">", 800),
    ];
    // Three shapes per case, because one of them hides the difference and two do not.
    // A grid page stops at `PAGE` rows off a newest-first scan, so a filter that
    // matches most of the library costs almost nothing either way — that is the number
    // a page reports, and it is not the number this card is about. The **paired total**
    // `search_items` runs beside every page answers the filter once per row, and a
    // **deep page** answers it once per row it skips on the way in. Those are where a
    // per-row definition walk costs what the card says it costs.
    let count_sql = |fragment: &str| {
        format!(
            "SELECT count(*) FROM items WHERE items.kind IN ('gallery','post') \
             AND ({fragment})"
        )
    };
    // The offset is a bind, never text, so this builder takes only the fragment; the
    // caller passes `LIMIT` and `OFFSET` in the parameter list, in the order the
    // shipping statement binds them.
    let page_sql = |fragment: &str| {
        format!(
            "{} WHERE items.kind IN ('gallery','post') AND ({fragment}){ORDER} \
             LIMIT ? OFFSET ?",
            db::page_columns(query::Sort::GRID)
        )
    };
    // Half way into the answer set, capped: past the cap the depth stops telling this
    // card anything new, and the fixture's answer sets are bigger than the cap.
    const DEEP: i64 = 20_000;
    for (label, fact, op, bound) in CASES {
        let mut column_params: Vec<query::Value> = Vec::new();
        let column = query::fact_pair(fact, op, query::Value::Int(bound), &mut column_params);
        let mut walk_params: Vec<query::Value> = Vec::new();
        let walk = query::fact_pair_walk(fact, op, query::Value::Int(bound), &mut walk_params);
        let one_spelling = column == walk;
        // The page's own `LIMIT ?` and `OFFSET ?` are binds too, so they travel with
        // the fragment's parameters — the order the shipping statement binds them in.
        let page_params = |params: &[query::Value], offset: i64| {
            let mut all = params.to_vec();
            all.push(query::Value::Int(PAGE));
            all.push(query::Value::Int(offset));
            all
        };
        let run_page = |sql: &str, params: &[query::Value]| -> usize {
            let mut stmt = conn.prepare(sql).expect("the page prepares");
            stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
                r.get::<_, String>(0)
            })
            .expect("the page runs")
            .count()
        };
        let run_count = |sql: &str, params: &[query::Value]| -> i64 {
            conn.query_row(sql, rusqlite::params_from_iter(params.iter()), |r| {
                r.get::<_, i64>(0)
            })
            .expect("the count runs")
        };
        let column_count = count_sql(&column);
        let walk_count = count_sql(&walk);
        let column_total = run_count(&column_count, &column_params);
        let walk_total = run_count(&walk_count, &walk_params);
        if column_total != walk_total {
            panic!(
                "{label}: the stored column answered {column_total} items and the walk \
                 answered {walk_total}; the two forms disagree, so the numbers below would \
                 be a comparison of two different answers"
            );
        }
        let depth = (column_total / 2).min(DEEP);
        if one_spelling {
            // Nothing was chosen for this case: `{op}` is not the far end of the pair
            // (`height` has no stored column either), so there is one spelling and no
            // comparison to make. Its cost is still printed, because "unchanged" needs
            // a number beside it or it reads as an assumption.
            let count_ms = timed(|| run_count(&column_count, &column_params));
            let page_stmt = page_sql(&column);
            let page_ms = timed(|| run_page(&page_stmt, &page_params(&column_params, 0)));
            let deep_ms = timed(|| run_page(&page_stmt, &page_params(&column_params, depth)));
            println!(
                "  {label:<12} {column_total} items answer — one spelling only: {op} is not \
                 the far end of the pair, so the planner kept the walk and there is nothing \
                 to compare. What that unchanged walk costs: paired total p50 {} ms (p95 {}), \
                 page p50 {} ms (p95 {}), page at {depth} p50 {} ms (p95 {})",
                count_ms.0, count_ms.1, page_ms.0, page_ms.1, deep_ms.0, deep_ms.1
            );
            continue;
        }
        // One page statement per spelling: the depth is a bind, not text, so the deep
        // page is the same SQL with a different `OFFSET ?`.
        let column_page = page_sql(&column);
        let walk_page = page_sql(&walk);
        let c_total_ms = timed(|| run_count(&column_count, &column_params));
        let w_total_ms = timed(|| run_count(&walk_count, &walk_params));
        let c_page_ms = timed(|| run_page(&column_page, &page_params(&column_params, 0)));
        let w_page_ms = timed(|| run_page(&walk_page, &page_params(&walk_params, 0)));
        let c_deep_ms = timed(|| run_page(&column_page, &page_params(&column_params, depth)));
        let w_deep_ms = timed(|| run_page(&walk_page, &page_params(&walk_params, depth)));
        println!(
            "  {label:<12} {column_total} items answer both forms — the column reads \
             {column}, the walk reads the two EXISTS arms"
        );
        println!(
            "      paired total  column p50 {} ms (p95 {}) vs walk p50 {} ms (p95 {})",
            c_total_ms.0, c_total_ms.1, w_total_ms.0, w_total_ms.1
        );
        println!(
            "      page          column p50 {} ms (p95 {}) vs walk p50 {} ms (p95 {})",
            c_page_ms.0, c_page_ms.1, w_page_ms.0, w_page_ms.1
        );
        println!(
            "      page at {depth}  column p50 {} ms (p95 {}) vs walk p50 {} ms (p95 {})",
            c_deep_ms.0, c_deep_ms.1, w_deep_ms.0, w_deep_ms.1
        );
        // The plan that matters is the total's: the page's plan is the grid scan with a
        // subquery bolted on either way, which is why its number barely moves.
        explain_shape(conn, "total/column", &column_count, &column_params);
        explain_shape(conn, "total/walk", &walk_count, &walk_params);
    }
    println!(
        "\n  the fixture is plaintext SQLite with synthetic facts, so these are a floor, not \
         the number a locked vault shows."
    );
    Ok(())
}

/// #90: what a typed order costs at the design target, and what it costs to **keep
/// reading** in it. The grid's own order has `items_updated_idx` behind it and its cursor
/// form written out beside it; a `sort:` over a fact has the first and not the second —
/// since #97 its key is a materialized column, with no index behind it, and the keyset
/// comparison mentions that column once per arm. So the sort and the walk are measured
/// here instead of assumed free: the deep-page line is the one that decides whether a
/// sorted grid still meets the ~50 ms budget decision 9 set for the page.
fn sort_costs(conn: &Connection) -> rusqlite::Result<()> {
    for text in [
        "sort:title",
        "sort:size",
        "sort:circle sort:title",
        "big_breasts sort:size:asc",
        "sort:updated:asc",
    ] {
        let plan = query::parse(text, Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
            .plan();
        let spec = query::Sort::spec(plan.order());
        let total = db::count_matches(conn, Scope::Media, &plan)?;
        // How many rows the order's first key holds a value for. An all-NULL key is a
        // different query from a filled one — every row ties, so the id carries the walk —
        // and the record has to say which of the two these timings describe.
        let where_sql = db::planned_where(Scope::Media, &plan);
        let key = plan.order()[0].field.expr();
        let filled: i64 = conn.query_row(
            &format!("SELECT COUNT(*) FROM items {where_sql} AND ({key}) IS NOT NULL"),
            rusqlite::params_from_iter(plan.params.iter()),
            |r| r.get(0),
        )?;
        println!("\ntyped order {text:?} -> {spec}");
        println!("  {total} matches; first key non-null on {filled} of them");

        let page = timed(|| {
            db::search_items(conn, Scope::Media, &plan, PAGE, None, true).expect("page + total")
        });
        println!(
            "  page 1 with its paired total: p50 {} ms, p95 {} ms",
            page.0, page.1
        );

        // The plan SQLite picks to continue in this order, printed rather than summarised.
        let first = db::search_items(conn, Scope::Media, &plan, PAGE, None, false)?;
        let Some(cursor) = first.next_cursor.clone() else {
            println!("  no cursor: page 1 came back empty, so there is nothing to walk");
            continue;
        };
        let (sql, params) = db::page_statement(Scope::Media, &plan, Some(&cursor), PAGE);
        explain_shape(conn, "sort page 2", &sql, &params);

        // The walk: untimed up to each depth, timed at it, and every row it passes checked
        // against every row it has already shown. An order the cursor cannot resume in
        // shows up here as the same id twice, not as a pretty number.
        let mut seen: std::collections::HashSet<String> =
            first.items.iter().map(|it| it.id.clone()).collect();
        if seen.len() != first.items.len() {
            panic!("{text:?} page 1 showed one item twice");
        }
        let mut cur = Some(cursor);
        let mut walked = 1_i64;
        for depth in [2_i64, 5, 10, 20] {
            while walked < depth - 1 {
                let step = db::search_items(conn, Scope::Media, &plan, PAGE, cur.as_ref(), false)?;
                for it in &step.items {
                    if !seen.insert(it.id.clone()) {
                        panic!(
                            "{text:?} page {}: item {} showed twice in the walk",
                            walked + 1,
                            it.id
                        );
                    }
                }
                cur = step.next_cursor;
                walked += 1;
            }
            let t = timed(|| {
                db::search_items(conn, Scope::Media, &plan, PAGE, cur.as_ref(), false)
                    .expect("deep page")
            });
            println!(
                "  page {depth:>2} (page alone): p50 {} ms, p95 {} ms",
                t.0, t.1
            );
        }
        println!(
            "  the walk held {} distinct items over {walked} pages",
            seen.len()
        );
    }
    Ok(())
}

/// #109: the tag count as a sortable fact. The card makes three claims, and each section here
/// answers one of them on the same 100 k-item fixture:
///
/// * the grid can order by how many tags an item has **without counting per row**, so the read
///   is measured twice — kept column, and the same order spelled as the live count;
/// * an old vault ends up **indexed**, so the one statement v16 runs over a full vault is
///   timed instead of assumed cheap;
/// * the column is worth **what three triggers charge every link**, so a tag batch runs with
///   the shipping triggers down and up again, and the restore is checked rather than assumed.
///
/// Everything is the shipping statement or the shipping DDL: [`db::page_statement`],
/// [`db::fact_index_ddl`] and [`db::tag_count_trigger_ddls`]. The one hand-built statement is
/// named as hand-built where it appears, because it is the spelling #109 replaced.
fn tag_count_ship_costs(conn: &Connection) -> rusqlite::Result<()> {
    let definition = query::tag_count_key();

    // The fixture's own shape, before any timing. An order over a column that answers the same
    // number on every row measures nothing, and the thin end the card is about has to be
    // visible in the log or `sort:tags:asc` stays an unmeasured sentence.
    let shape: Vec<(i64, i64)> = conn
        .prepare(
            "SELECT fact_tags, COUNT(*) FROM items WHERE items.kind IN ('gallery','post') \
             GROUP BY fact_tags ORDER BY fact_tags",
        )?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    let media: i64 = shape.iter().map(|(_, held)| held).sum();
    println!("the fixture's tag counts, over {media} media items:");
    for (count, held) in shape.iter().take(14) {
        println!("    {count:>3} tags on {held} items");
    }
    println!("    {} distinct counts in all", shape.len());
    let zero = shape
        .iter()
        .find(|(count, _)| *count == 0)
        .map(|(_, held)| *held)
        .unwrap_or(0);
    println!(
        "    {zero} items answer 0 and none is NULL: that block is what `sort:tags:asc` puts first"
    );

    // The kept column against the one definition over the whole vault — #109's suite check at
    // 600 rows, here at 100 k rows and ~1 M links. Timed as well as checked, because this scan
    // is also the number the card is about: what counting every row costs when nothing keeps
    // the answer.
    let drift_sql = format!("SELECT count(*) FROM items WHERE fact_tags <> {definition}");
    let drift: i64 = conn.query_row(&drift_sql, [], |r| r.get(0))?;
    if drift != 0 {
        panic!("the kept count is out of step with the links on {drift} rows");
    }
    let drift_ms = timed_n(3, || {
        conn.query_row(&drift_sql, [], |r| r.get::<_, i64>(0))
            .expect("the one definition runs over the vault")
    });
    println!(
        "    every kept count answers its links; that whole-vault check is p50 {} ms \
              (p95 {}) over 3 reps",
        drift_ms.0, drift_ms.1
    );

    println!("\nthe order the card asks for, page and paired total:");
    for text in ["sort:tags", "sort:tags:asc", "big_breasts sort:tags"] {
        let plan = query::parse(text, Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
            .plan();
        let dir = plan.order()[0].dir;
        let (index, _) = db::fact_index_ddl(SortField::Tags, dir, None);
        let (sql, params) = db::page_statement(Scope::Media, &plan, None, PAGE);
        explain_shape(conn, "page 1", &sql, &params);
        // Where page 1 actually sits in the count: a page of ties at 0 and a page of the
        // library's fattest items cost different things, and the log has to say which one it
        // just timed.
        let mut edge_params: Vec<query::Value> = plan.params.clone();
        edge_params.push(query::Value::Int(PAGE));
        let edge = conn.query_row(
            &format!(
                "SELECT MIN(fact_tags), MAX(fact_tags) FROM (SELECT items.fact_tags FROM items{}\
                 {} LIMIT ?)",
                db::planned_where(Scope::Media, &plan),
                query::Sort::order_clause(plan.order())
            ),
            rusqlite::params_from_iter(edge_params.iter()),
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
        )?;
        let page = timed(|| {
            db::search_items(conn, Scope::Media, &plan, PAGE, None, true).expect("page + total")
        });
        let total = timed(|| db::count_matches(conn, Scope::Media, &plan).expect("paired total"));
        println!(
            "  {text} -> {index}: paired total p50 {} ms (p95 {}), page 1 with its paired total \
             p50 {} ms (p95 {}), counts on that page {}..{}",
            total.0, total.1, page.0, page.1, edge.0, edge.1
        );

        let first = db::search_items(conn, Scope::Media, &plan, PAGE, None, false)?;
        let Some(cursor) = first.next_cursor.clone() else {
            println!("    no cursor: page 1 came back empty, so there is nothing to walk");
            continue;
        };
        let (csql, cparams) = db::page_statement(Scope::Media, &plan, Some(&cursor), PAGE);
        explain_shape(conn, "page 2", &csql, &cparams);
        let mut seen: std::collections::HashSet<String> =
            first.items.iter().map(|it| it.id.clone()).collect();
        if seen.len() != first.items.len() {
            panic!("{text:?} page 1 showed one item twice");
        }
        let mut cur = Some(cursor);
        let mut walked = 1_i64;
        // Depth 25 is 7 500 rows in: past the block of items that answer 0, so the page that
        // leaves the ties behind is the one this walk is here to time.
        for depth in [2_i64, 5, 25] {
            while walked < depth - 1 {
                let step = db::search_items(conn, Scope::Media, &plan, PAGE, cur.as_ref(), false)?;
                for it in &step.items {
                    if !seen.insert(it.id.clone()) {
                        panic!(
                            "{text:?} page {}: item {} showed twice in the walk",
                            walked + 1,
                            it.id
                        );
                    }
                }
                cur = step.next_cursor;
                walked += 1;
            }
            let t = timed(|| {
                db::search_items(conn, Scope::Media, &plan, PAGE, cur.as_ref(), false)
                    .expect("a deep page runs")
            });
            println!(
                "    page {depth:>2} (page alone): p50 {} ms, p95 {} ms",
                t.0, t.1
            );
        }
        println!(
            "    the walk held {} distinct items over {walked} pages",
            seen.len()
        );
    }

    // What the same order costs when nothing keeps the count: the definition spelled where the
    // order reads, so every row is counted before `LIMIT` can stop anything. Hand-built, and
    // built from the order's own clause with **only** the key swapped, so the two statements
    // differ by nothing else. Both with `LIMIT ? OFFSET ?` — the one shape they share, since a
    // cursor needs a stored key to key on and this spelling has none.
    let plan = query::parse("sort:tags", Scope::Media)
        .unwrap_or_else(|e| panic!("sort:tags must parse for the probe: {}", e.message))
        .plan();
    let where_sql = db::planned_where(Scope::Media, &plan);
    let kept_order = query::Sort::order_clause(plan.order());
    let per_row = kept_order.replace(&SortField::Tags.expr(), &format!("({definition})"));
    if per_row == kept_order {
        panic!("the counted spelling did not replace the key: {kept_order}");
    }
    let kept_sql = format!("SELECT items.id FROM items{where_sql}{kept_order} LIMIT ? OFFSET ?");
    let row_sql = format!("SELECT items.id FROM items{where_sql}{per_row} LIMIT ? OFFSET ?");
    let binds = |offset: i64| vec![query::Value::Int(PAGE), query::Value::Int(offset)];
    explain_shape(conn, "kept column", &kept_sql, &binds(0));
    explain_shape(conn, "counted row", &row_sql, &binds(0));
    let run = |sql: &str, offset: i64| -> usize {
        let mut stmt = conn.prepare(sql).expect("the page prepares");
        stmt.query_map(rusqlite::params_from_iter(binds(offset).iter()), |r| {
            r.get::<_, String>(0)
        })
        .expect("the page runs")
        .count()
    };
    // Past the block of 0s, so the deep line is a page into the counted half rather than a page
    // of ties.
    const DEEP: i64 = 6_000;
    let kept_one = timed(|| run(&kept_sql, 0));
    let kept_deep = timed(|| run(&kept_sql, DEEP));
    let row_one = timed_n(3, || run(&row_sql, 0));
    let row_deep = timed_n(3, || run(&row_sql, DEEP));
    println!("\nthe same order spelled as the live count, with nothing kept:");
    println!(
        "    page 1        kept column p50 {} ms (p95 {})   counted per row p50 {} ms \
         (p95 {}), 3 reps",
        kept_one.0, kept_one.1, row_one.0, row_one.1
    );
    println!(
        "    page at {DEEP}  kept column p50 {} ms (p95 {})   counted per row p50 {} ms \
         (p95 {}), 3 reps",
        kept_deep.0, kept_deep.1, row_deep.0, row_deep.1
    );

    // The one statement v16 runs over a vault that predates it (`recompute_tag_counts` in
    // `db.rs`), timed rather than assumed cheap: it is the whole-library cost of the column,
    // paid once per upgrade. `items` carries no other trigger, so this is the pass and nothing
    // beside it.
    let upgrade_sql = format!("UPDATE items SET fact_tags = {definition}");
    let rows_written = conn.execute(&upgrade_sql, [])?;
    let upgrade_ms = timed_n(3, || {
        conn.execute(&upgrade_sql, [])
            .expect("the recompute pass runs")
    });
    println!(
        "\nthe v16 recompute pass over this vault: {rows_written} rows, p50 {} ms (p95 {}) over \
         3 reps",
        upgrade_ms.0, upgrade_ms.1
    );

    // And what keeping the count charges the write side: one recompute per link, on the three
    // ways a link moves. A batch is 500 links added and 500 removed — the shapes the *Tag*
    // editor and an ingest make — inside a savepoint rolled back after every rep, so the
    // fixture keeps its shape and the counts stay honest. The triggers come back from
    // [`db::tag_count_trigger_ddls`], which is the strings that ship, and the run checks they
    // really are what `sqlite_master` holds afterwards.
    const LINK_BATCH: usize = 500;
    const WRITE_REPS: usize = 7;
    let ids: Vec<String> = conn
        .prepare("SELECT id FROM items WHERE items.kind IN ('gallery','post') ORDER BY id LIMIT ?")?
        .query_map(rusqlite::params![LINK_BATCH as i64], |r| {
            r.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let (probe_ns, probe_fold) = db::tag_ns_fold("fixture_count_probe");
    let batch = |c: &Connection| -> rusqlite::Result<()> {
        c.execute("SAVEPOINT link_batch", [])?;
        c.execute(
            "INSERT INTO tags (id, name, type_id, site, ns, fold) \
             VALUES (999999, 'fixture_count_probe', 3, 'fixture', ?1, ?2)",
            rusqlite::params![probe_ns, probe_fold],
        )?;
        for id in &ids {
            c.execute(
                "INSERT INTO item_tags (item_id, tag_id) VALUES (?1, 999999)",
                rusqlite::params![id],
            )?;
        }
        for id in &ids {
            c.execute(
                "DELETE FROM item_tags WHERE item_id = ?1 AND tag_id = 999999",
                rusqlite::params![id],
            )?;
        }
        c.execute("ROLLBACK TO SAVEPOINT link_batch", [])?;
        c.execute("RELEASE SAVEPOINT link_batch", [])?;
        Ok(())
    };
    println!(
        "\nwhat keeping the count costs a tag write, {} reps of {} links added and the same \
         {} removed:",
        WRITE_REPS,
        ids.len(),
        ids.len()
    );
    let with_ms = timed_n(WRITE_REPS, || batch(conn).expect("the link batch runs"));
    println!(
        "    triggers up     p50 {} ms, p95 {} ms",
        with_ms.0, with_ms.1
    );
    for name in [
        "fact_tags_item_tags_ai",
        "fact_tags_item_tags_au",
        "fact_tags_item_tags_ad",
    ] {
        conn.execute(&format!("DROP TRIGGER {name}"), [])?;
    }
    let without_ms = timed_n(WRITE_REPS, || batch(conn).expect("the link batch runs"));
    println!(
        "    triggers down   p50 {} ms, p95 {} ms — the difference is what the vault pays to \
         be able to sort by it",
        without_ms.0, without_ms.1
    );

    // Back up with the shipping DDL, and a check that this is that DDL rather than a
    // paraphrase of it: the same comparison #109's suite test makes, at the size where a
    // paraphrase would have shown up as drift.
    let shipped = db::tag_count_trigger_ddls();
    for ddl in &shipped {
        conn.execute(ddl, [])?;
    }
    let squash = |s: &str| {
        s.replace("IF NOT EXISTS ", "")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    for (name, ddl) in [
        "fact_tags_item_tags_ai",
        "fact_tags_item_tags_au",
        "fact_tags_item_tags_ad",
    ]
    .iter()
    .zip(&shipped)
    {
        let stored: String = conn.query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'trigger' AND name = ?1",
            rusqlite::params![name],
            |r| r.get(0),
        )?;
        if squash(&stored) != squash(ddl) {
            panic!("{name} did not come back as the DDL that ships: {stored}");
        }
    }
    let after: i64 = conn.query_row(&drift_sql, [], |r| r.get(0))?;
    println!(
        "    the three triggers are back byte for byte and the vault still answers its links \
         on every row (drift: {after})"
    );
    Ok(())
}

/// The correctness half. Read four pages the way the grid used to read them, delete
/// 20 000 of the matched rows in grid order through the same predicate - the size of
/// #73's *Delete selected* - and then continue the walk both ways. Ranks are
/// positions in `search_item_ids`, stage S4's own endpoint, which is the id list the
/// UI would be holding while the user pages.
fn delete_shift(conn: &Connection, text: &str) -> rusqlite::Result<()> {
    let plan = query::parse(text, Scope::Media)
        .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
        .plan();
    let where_sql = db::planned_where(Scope::Media, &plan);
    let total = db::count_matches(conn, Scope::Media, &plan)?;
    let seen: Vec<String> = (0..4)
        .flat_map(|p| {
            offset_page(conn, &where_sql, &plan, p * PAGE)
                .into_iter()
                .map(|(id, _)| id)
        })
        .collect();
    // The cursor of the last row on screen, taken by the shipping shape.
    let mut cursor: Option<db::PageCursor> = None;
    for _ in 0..4 {
        match cursor_page(conn, &plan, cursor.as_ref()).last() {
            Some((id, at)) => cursor = Some(grid_cursor(at.clone(), id.clone())),
            None => break,
        }
    }
    let page4 = cursor.expect("four pages of a dense query exist");

    let doomed = std::cmp::min(20_000_i64, total);
    let mut doomed_params = plan.params.clone();
    doomed_params.push(query::Value::Int(doomed));
    conn.execute(
        &format!(
            "DELETE FROM items WHERE id IN (SELECT items.id FROM items{where_sql}{ORDER} LIMIT ?)"
        ),
        rusqlite::params_from_iter(doomed_params.iter()),
    )?;
    let survivors = db::search_item_ids(conn, Scope::Media, &plan)?;
    let rank: std::collections::HashMap<String, usize> = survivors
        .iter()
        .enumerate()
        .map(|(i, id)| (id.clone(), i))
        .collect();
    let cont_off = offset_page(conn, &where_sql, &plan, 4 * PAGE);
    let cont_key = cursor_page(conn, &plan, Some(&page4));
    let describe = |row: Option<&(String, String)>| -> String {
        match row {
            None => "nothing left".to_string(),
            Some((id, _)) => match rank.get(id) {
                Some(r) => format!("survivor #{r}, so {r} surviving rows were passed over"),
                None => "a row the survivor list does not contain".to_string(),
            },
        }
    };
    println!(
        "\ndelete shift {text:?}: {total} matches, {doomed} deleted in grid order \
         ({} of the {} rows on screen were among them)",
        seen.iter()
            .filter(|id| !rank.contains_key(id.as_str()))
            .count(),
        seen.len()
    );
    println!(
        "    offset continuation starts at {}",
        describe(cont_off.first())
    );
    println!(
        "    cursor continuation starts at {}",
        describe(cont_key.first())
    );
    Ok(())
}

/// #111: the sentences the duration numbers rest on, printed **before** they are. Each one can be
/// wrong. A duration term that stopped reading the kept column, read a second as something other
/// than 1000 ms, or stopped reporting the fact as unmeasured, fails here instead of quietly
/// turning every millisecond printed below into a measurement of something else.
///
/// The first run of this function found something the card did not guess: the two ends of
/// `length:` do not compile the same way. `>1s` reads `items.fact_duration_ms`; `<1s` walks
/// `media` and `sources`, because "is **any** copy shorter" is not a question a column that keeps
/// one copy can answer. So the two ends are priced separately below, and the expensive one is not
/// the term the report names.
fn length_filter_ship_shape(conn: &Connection) -> rusqlite::Result<()> {
    let far = query::parse("length:>1s", Scope::Media)
        .unwrap_or_else(|e| panic!("`length:>1s` must parse for the probe: {}", e.message))
        .plan();
    let near = query::parse("length:<1s", Scope::Media)
        .unwrap_or_else(|e| panic!("`length:<1s` must parse for the probe: {}", e.message))
        .plan();
    let shown = |plan: &query::Plan| plan.sql.replace('\n', " ");
    let one_second = |plan: &query::Plan| {
        plan.params
            .iter()
            .any(|v| matches!(v, query::Value::Int(1000)))
    };
    let bound = |plan: &query::Plan| {
        plan.params
            .iter()
            .map(|v| match v {
                query::Value::Int(i) => i.to_string(),
                query::Value::Real(f) => f.to_string(),
                query::Value::Text(s) => format!("{s:?}"),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    let check = |label: &str, held: bool, detail: String| {
        println!(
            "    {:<12} {label} — {detail}",
            if held { "passed" } else { "failed" }
        );
        assert!(held, "{label} — {detail}");
    };

    let far_sql = shown(&far);
    let near_sql = shown(&near);
    println!("\nwhat the duration term has to be for the numbers below to mean anything:");
    check(
        "`length:>1s` reads the kept duration column, with no walk back to the source tables",
        far_sql.contains("fact_duration_ms")
            && !far_sql.contains("FROM media")
            && !far_sql.contains("FROM sources"),
        far_sql.clone(),
    );
    check(
        "one second binds as 1000 ms",
        far.params.len() == 1 && one_second(&far),
        format!("bound values: {}", bound(&far)),
    );
    // Measured, not assumed: the two ends of the same fact do not compile the same way. `>1s`
    // reads the one kept value; `<1s` walks `media` and `sources` because it asks a different
    // question — "is any copy shorter" cannot be answered from a column that keeps one copy.
    check(
        "`length:` compiles its two ends differently, because they ask different questions",
        near_sql.contains("FROM media")
            && near_sql.contains("FROM sources")
            && near.params.len() == 2
            && one_second(&near),
        format!("far reads the kept copy ({far_sql}); near walks every copy ({near_sql})"),
    );
    check(
        "`length:` reports the duration fact as unmeasured, so a zero total is never an answer",
        far.unmeasured.contains(&query::FactKey::Duration)
            && near.unmeasured.contains(&query::FactKey::Duration),
        format!("far {:?}, near {:?}", far.unmeasured, near.unmeasured),
    );

    // The far end, checked against the column it reads rather than against the other end: a term
    // whose operator had flipped would print a plausible number below instead of saying so. A
    // fixture that answers no length at all fails here too, because then nothing below does.
    let over: i64 = conn.query_row(
        "SELECT COUNT(*) FROM items WHERE items.kind IN ('gallery','post') \
         AND items.fact_duration_ms > 1000",
        [],
        |r| r.get(0),
    )?;
    let under: i64 = conn.query_row(
        "SELECT COUNT(*) FROM items WHERE items.kind IN ('gallery','post') \
         AND items.fact_duration_ms < 1000",
        [],
        |r| r.get(0),
    )?;
    let far_matches = db::count_matches(conn, Scope::Media, &far)?;
    check(
        "`length:>1s` answers exactly the items whose kept duration is over one second",
        far_matches == over && over > 0,
        format!("{far_matches} matches, {over} items keep a duration over 1000 ms"),
    );

    // The near end, checked against the tables it walks: no copy of anything in this fixture is
    // under a second, so it answers nothing — and the walk is still paid for in full, which is
    // the part the card's "seconds" would have to come from if it came from the SQL at all.
    let copies: (i64, i64) = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM media WHERE media.kind IN ('full','video') \
                 AND media.duration_ms < 1000), \
                (SELECT COUNT(*) FROM sources WHERE sources.duration_ms < 1000)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let near_matches = db::count_matches(conn, Scope::Media, &near)?;
    check(
        "`length:<1s` answers nothing here because no copy is that short, and it walks both \
         source tables to find that out",
        (near_matches == 0) == (copies.0 == 0 && copies.1 == 0),
        format!(
            "{near_matches} matches; {} media rows and {} source rows hold a duration under \
             1000 ms, and {under} items keep a duration under 1000 ms",
            copies.0, copies.1
        ),
    );
    Ok(())
}

/// #111: the duration filter the report says stops the app for seconds, measured on the
/// fixture the card names. Nothing here blames a cause; it prints two things.
///
/// * the fixture's own duration shape **before** any timing — a filter over a column that is
///   blank on most rows, or the same number on every row, measures nothing;
/// * every call the query box actually makes: the page a debounced keystroke runs
///   (`with_count: false`), the total Enter pays, the two together, the autocomplete for each
///   prefix of the typed word, the tiles that page asks for afterwards, and what "select all"
///   costs over the same predicate.
///
/// The report's other half — the running app sitting still — is not this function's claim and
/// is not measured here; `docs/TESTING.md` says which half was.
fn length_filter_ship_costs(conn: &Connection) -> rusqlite::Result<()> {
    let shape: (i64, i64, i64, i64) = conn.query_row(
        "SELECT COUNT(*), \
                SUM(items.fact_duration_ms IS NULL), \
                SUM(items.fact_duration_ms > 1000), \
                SUM(items.fact_duration_ms BETWEEN 1 AND 1000) \
         FROM items WHERE items.kind IN ('gallery','post')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    let (media_rows, source_rows): (i64, i64) = conn.query_row(
        "SELECT (SELECT COUNT(*) FROM media WHERE duration_ms IS NOT NULL), \
                (SELECT COUNT(*) FROM sources WHERE duration_ms IS NOT NULL)",
        [],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    println!(
        "the fixture's duration shape, over {} media items:",
        shape.0
    );
    println!(
        "    {} answer a length, {} answer nothing at all",
        shape.0 - shape.1,
        shape.1
    );
    println!(
        "    {} answer more than 1 s (what `length:>1s` selects), {} answer 1 ms to 1 s",
        shape.2, shape.3
    );
    println!(
        "    the kept value is the larger of {} media rows and {} source rows. A fixture puts a \
         duration on a probed source of **any** kind, where a scraped library puts one on video \
         posts, so the match count below is dense on purpose: dense is the case that costs.",
        media_rows, source_rows
    );
    length_filter_ship_shape(conn)?;

    println!("\nthe filter the card names, next to the two it has to be compared with:");
    let mut name_price: Option<(u128, u128)> = None;
    for text in [
        "length:>1s",
        "type:video length:>1s",
        "length:<1s",
        "big_breasts",
    ] {
        let plan = query::parse(text, Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
            .plan();
        println!("  {text} — the statement that ships:");
        println!("      {}", plan.sql.replace('\n', " "));
        let (sql, params) = db::page_statement(Scope::Media, &plan, None, PAGE);
        explain_shape(conn, "page", &sql, &params);
        let count_sql = format!(
            "SELECT COUNT(*) FROM items{}",
            db::planned_where(Scope::Media, &plan)
        );
        explain_shape(conn, "total", &count_sql, &plan.params);
        let matched = db::count_matches(conn, Scope::Media, &plan)?;
        let page = timed(|| {
            db::search_items(conn, Scope::Media, &plan, PAGE, None, false)
                .expect("the page alone runs")
        });
        let total =
            timed(|| db::count_matches(conn, Scope::Media, &plan).expect("the total alone runs"));
        let pair =
            timed(|| db::search_items(conn, Scope::Media, &plan, PAGE, None, true).expect("pair"));
        println!(
            "      matches {matched}: page p50 {} ms (p95 {}), total p50 {} ms (p95 {}), \
             page+total p50 {} ms (p95 {})",
            page.0, page.1, total.0, total.1, pair.0, pair.1
        );

        // What the page drags after it: the grid asks for a tile per item it drew, on the same
        // connection the next keystroke needs, and the tiles cross the command bridge as
        // base64 — so the read and the byte count are both printed.
        let first = db::search_items(conn, Scope::Media, &plan, PAGE, None, false)?;
        let want: Vec<String> = first
            .items
            .iter()
            .filter(|it| it.has_thumb)
            .map(|it| it.id.clone())
            .collect();
        let tiles = media::thumbs_for(conn, &want);
        let bytes: usize = tiles.iter().map(|(_, _, data)| data.len()).sum();
        let tile_ms = timed_n(3, || media::thumbs_for(conn, &want));
        println!(
            "      page 1 drew {} items, {} of them with a tile; thumbs_for p50 {} ms (p95 {}), \
             {} bytes — these tiles are 8-byte stubs, so the read is measured here and the \
             transfer is not",
            first.items.len(),
            tiles.len(),
            tile_ms.0,
            tile_ms.1,
            bytes
        );

        // "Select all" on the same predicate: a bulk action takes the whole match set, so a
        // filter that answers most of the library costs an id list most of the library long.
        let all = db::search_item_ids(conn, Scope::Media, &plan)?;
        let all_ms = timed_n(3, || {
            db::search_item_ids(conn, Scope::Media, &plan).expect("select all runs")
        });
        println!(
            "      select-all over the same predicate: {} ids, p50 {} ms (p95 {})",
            all.len(),
            all_ms.0,
            all_ms.1
        );

        if text == "big_breasts" {
            name_price = Some(pair);
        }
    }
    if let Some((p50, p95)) = name_price {
        println!(
            "\n      the price the card asks a duration filter to come in at is the name search \
             above: p50 {p50} ms (p95 {p95}) for the same page+total call"
        );
    }

    println!("\nthe keystroke path, typing `length:>1s` one character at a time:");
    let typed = "length:>1s";
    for n in 1..=typed.chars().count() {
        let sofar: String = typed.chars().take(n).collect();
        let ctx = query::parse_suggestion(&sofar, Scope::Media);
        let suggest = timed(|| match &ctx {
            Some(ctx) => db::suggest(conn, Scope::Media, ctx, 12).expect("the autocomplete runs"),
            None => Vec::new(),
        });
        let offered = match &ctx {
            Some(ctx) => db::suggest(conn, Scope::Media, ctx, 12)?.len(),
            None => 0,
        };
        // The debounced page the view runs on the same tick (`withCount: false`). A prefix the
        // grammar refuses is form state, not a query, and the row says which of the two it is.
        match query::parse(&sofar, Scope::Media) {
            Ok(parsed) => {
                let plan = parsed.plan();
                let page = timed(|| {
                    db::search_items(conn, Scope::Media, &plan, PAGE, None, false)
                        .expect("the keystroke page runs")
                });
                println!(
                    "    typed {:>10}  suggest p50 {} ms (p95 {}), {} offered  —  page p50 {} ms \
                     (p95 {})",
                    sofar, suggest.0, suggest.1, offered, page.0, page.1
                );
            }
            Err(_) => println!(
                "    typed {:>10}  suggest p50 {} ms (p95 {}), {} offered  —  the box does not \
                 parse this yet, so no page runs",
                sofar, suggest.0, suggest.1, offered
            ),
        }
    }
    Ok(())
}

/// #110: the meta tags the dropdown now offers — `type:video`, `size:>100mb`, `has:tags` —
/// priced, and checked for honesty **before** any number is quoted. The card's whole claim
/// is one number: the figure beside a row is the figure pressing Enter prints (invariant
/// 27), so a cost table standing on a wrong count would be pricing fiction. Every check
/// prints its own `passed`/`failed` line before asserting, #111's pattern, so the log says
/// which check stopped a run rather than leaving that to be inferred from an exit code.
///
/// Every read goes through the shipping functions — `db::suggest` builds the list and
/// `db::count_matches` is what the grid's count line answers — never a hand-written copy.
fn meta_tag_ship_costs(conn: &Connection) -> rusqlite::Result<()> {
    const REPS: usize = 5; // same budget as `suggest_costs`: this is the same heavy read.
    let boxes: &[&str] = &[
        "type:",
        "has:",
        "stored:",
        "size:",
        "length:",
        "width:",
        "-type:",
        "-size:",
        "sort:",
        "big_br",
        "big_breasts size:",
        "big_breasts type:",
        "type:video length:",
    ];
    let check = |label: &str, held: bool, detail: String| {
        println!(
            "    {:<12} {label} — {detail}",
            if held { "passed" } else { "failed" }
        );
        assert!(held, "{label} — {detail}");
    };

    // The fixture's fact shape before any timing: a dropdown over a library that measured
    // nothing answers nothing, and every millisecond below would then measure an empty list.
    let facts: (i64, i64, i64, i64) = conn.query_row(
        "SELECT COALESCE(SUM(items.fact_bytes IS NOT NULL), 0), \
                COALESCE(SUM(items.fact_duration_ms IS NOT NULL), 0), \
                COALESCE(SUM(items.fact_width IS NOT NULL), 0), \
                COUNT(*) \
         FROM items WHERE items.kind IN ('gallery','post')",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    println!(
        "the fixture's measured facts, over {} media items: {} with a size, {} with a \
         duration, {} with a width",
        facts.3, facts.0, facts.1, facts.2
    );

    // The card's first set, as the code names it, printed at its own answers — this is
    // what each row will claim at the top of an empty box, library-wide.
    println!("\nwhat each named predicate answers on its own:");
    for band in query::COMPUTED_SET.iter() {
        let plan = query::parse(band, Scope::Media)
            .unwrap_or_else(|e| panic!("`{band}` must parse for the probe: {}", e.message))
            .plan();
        let n = db::count_matches(conn, Scope::Media, &plan)?;
        println!("    {band:<14} {n}");
    }

    // The honesty check, run rather than promised, at every box the card's rows can open:
    // a counted row must equal Enter on the completed query, and no row may wear a 0.
    println!("\nhonesty check — every counted row against Enter's own answer:");
    let mut checked = 0_i64;
    for box_text in boxes {
        let ctx = query::parse_suggestion(box_text, Scope::Media)
            .unwrap_or_else(|| panic!("{box_text:?} must have a token to complete"));
        let base = box_text.rsplit_once(' ').map_or("", |(b, _)| b);
        for row in db::suggest(conn, Scope::Media, &ctx, 12)? {
            if row.count == Some(0) {
                check(
                    "no row wears a zero",
                    false,
                    format!("{box_text:?} offers {} with 0", row.token),
                );
            }
            let Some(count) = row.count else { continue };
            let full = if base.is_empty() {
                row.token.clone()
            } else {
                format!("{base} {}", row.token)
            };
            let plan = query::parse(&full, Scope::Media)
                .unwrap_or_else(|e| panic!("{full:?} must parse: {}", e.message))
                .plan();
            let enter = db::count_matches(conn, Scope::Media, &plan)?;
            check(
                "row count is Enter's answer",
                enter == count,
                format!(
                    "{box_text:?} → {} shows {count}, Enter answers {enter}",
                    row.token
                ),
            );
            checked += 1;
        }
    }
    check(
        "the check ran at all",
        checked > 0,
        format!("the boxes above offered {checked} counted rows in total"),
    );

    // The card's set, discoverable: a predicate that answers something must **be on** the
    // list at its own box wearing that number, and under a base query at the narrowed
    // number. A zero-answer predicate must not be on it at all — the dead-end chip rule.
    println!("\ndiscoverability — the set is on the list, scoped, when it answers:");
    for band in query::COMPUTED_SET.iter() {
        let key = band.split(':').next().unwrap_or("");
        let box_text = format!("{key}:");
        let ctx = query::parse_suggestion(&box_text, Scope::Media)
            .unwrap_or_else(|| panic!("{box_text:?} must have a token to complete"));
        let n = db::count_matches(
            conn,
            Scope::Media,
            &query::parse(band, Scope::Media)
                .unwrap_or_else(|e| panic!("`{band}` must parse: {}", e.message))
                .plan(),
        )?;
        let rows = db::suggest(conn, Scope::Media, &ctx, 12)?;
        let shown = rows.iter().find(|r| r.token == *band).and_then(|r| r.count);
        check(
            "the set is offered, counted, when it answers",
            if n > 0 {
                shown == Some(n)
            } else {
                shown.is_none()
            },
            format!("{box_text} → {band} answers {n}, the list shows {shown:?}"),
        );
    }
    for band in ["size:>100mb", "size:<1mb", "length:>1m", "length:<10s"] {
        let base = "big_breasts";
        let key = band.split(':').next().unwrap_or("");
        let box_text = format!("{base} {key}:");
        let scoped = format!("{base} {band}");
        let n = db::count_matches(
            conn,
            Scope::Media,
            &query::parse(&scoped, Scope::Media)
                .unwrap_or_else(|e| panic!("{scoped:?} must parse: {}", e.message))
                .plan(),
        )?;
        let ctx = query::parse_suggestion(&box_text, Scope::Media)
            .unwrap_or_else(|| panic!("{box_text:?} must have a token to complete"));
        let rows = db::suggest(conn, Scope::Media, &ctx, 12)?;
        let shown = rows.iter().find(|r| r.token == *band).and_then(|r| r.count);
        check(
            "a scoped band wears the scoped number, not the library's",
            if n > 0 {
                shown == Some(n)
            } else {
                shown.is_none()
            },
            format!("{box_text} → {band} answers {n} under {base:?}, the list shows {shown:?}"),
        );
    }

    // Grammar checks: the bands complete nothing that is half-typed, and the Games view
    // — which has no originals to size, length or widen — gets none of them.
    println!(
        "\ngrammar — nothing completes a typed value, and the Games view gets no media bands:"
    );
    for mid in ["size:>1", "size:100", "length:>1m", "width:19", "type:v"] {
        let ctx = query::parse_suggestion(mid, Scope::Media)
            .unwrap_or_else(|| panic!("{mid:?} must have a token to complete"));
        let rows = db::suggest(conn, Scope::Media, &ctx, 12)?;
        check(
            "a half-typed value is left alone",
            rows.iter().all(|r| r.kind != "computed"),
            format!(
                "{mid} offers {:?}",
                rows.iter().map(|r| &r.token).collect::<Vec<_>>()
            ),
        );
    }
    for gbox in ["size:", "length:", "width:", "type:", "has:"] {
        let rows = match query::parse_suggestion(gbox, Scope::Games) {
            Some(ctx) => db::suggest(conn, Scope::Games, &ctx, 12)?,
            None => Vec::new(),
        };
        check(
            "the Games view offers no media band",
            rows.iter().all(|r| r.kind != "computed"),
            format!(
                "{gbox} in Games offers {:?}",
                rows.iter().map(|r| &r.token).collect::<Vec<_>>()
            ),
        );
    }

    // The cost, once the checks above say the numbers mean what they say. This is the
    // dropdown-open read, the only tick #110 added work to; every other keystroke takes
    // the old path (#111's ladder above times those).
    println!("\nthe dropdown-open cost, {REPS} reps per box (same budget as the #95 prefix read):");
    for box_text in boxes {
        match query::parse_suggestion(box_text, Scope::Media) {
            Some(ctx) => {
                let (p50, p95) = timed_n(REPS, || {
                    db::suggest(conn, Scope::Media, &ctx, 12).expect("the dropdown runs")
                });
                let offered = db::suggest(conn, Scope::Media, &ctx, 12)?.len();
                println!("    {box_text:<24} p50 {p50} ms (p95 {p95}), {offered} offered");
            }
            None => println!("    {box_text:<24} the box does not open a dropdown at all"),
        }
    }

    // Typing `size:` one character at a time, the way a hand does it: the ticks that
    // count nothing must not pay for the ones that count, and the ladder shows which
    // tick the whole bill actually sits on.
    println!("\nthe keystroke path, typing `size:` one character at a time:");
    for n in 1..="size:".chars().count() {
        let sofar: String = "size:".chars().take(n).collect();
        let ctx = query::parse_suggestion(&sofar, Scope::Media);
        let (p50, p95) = timed_n(REPS, || match &ctx {
            Some(ctx) => db::suggest(conn, Scope::Media, ctx, 12).expect("the autocomplete runs"),
            None => Vec::new(),
        });
        let offered = match &ctx {
            Some(ctx) => db::suggest(conn, Scope::Media, ctx, 12)?.len(),
            None => 0,
        };
        println!(
            "    typed {:>6}  p50 {p50} ms (p95 {p95}), {offered} offered",
            sofar
        );
    }
    Ok(())
}

/// Prints the plan SQLite chooses for one page shape, values and all, so a sort of
/// the whole match set is visible in the log instead of inferred from a number.
fn explain_shape(conn: &Connection, label: &str, sql: &str, params: &[query::Value]) {
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("explain prepares");
    for row in stmt
        .query_map(rusqlite::params_from_iter(params.iter()), |r| {
            r.get::<_, String>(3)
        })
        .expect("explain runs")
    {
        println!("  {:<12} {}", label, row.expect("explain row"));
    }
}

/// The composite index the review asked about, by name and by DDL. An index's column
/// list takes bare column names, so the DDL writes `id` where the SQL writes `items.id`.
const COMPOSITE_INDEX: &str = "items_updated_id_idx";
const COMPOSITE_DDL: &str = "CREATE INDEX items_updated_id_idx ON items (updated_at DESC, id)";

fn index_exists(conn: &Connection, name: &str) -> rusqlite::Result<bool> {
    conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?1)",
        [name],
        |r| r.get::<_, bool>(0),
    )
}

/// Puts the schema in one of the two worlds and refreshes the planner's statistics,
/// because comparing plans without re-running `ANALYZE` compares one informed planner
/// against one guessing.
fn set_index(conn: &Connection, want: bool) -> rusqlite::Result<()> {
    if index_exists(conn, COMPOSITE_INDEX)? == want {
        return Ok(());
    }
    if want {
        conn.execute_batch(COMPOSITE_DDL)?;
    } else {
        conn.execute_batch(&format!("DROP INDEX {COMPOSITE_INDEX}"))?;
    }
    conn.execute("ANALYZE", [])?;
    Ok(())
}

/// The page on its own, read through the shipping function rather than a copy of
/// its SQL: `db::page_items` is what a keystroke calls when `with_count` is false,
/// and `db::search_items` is that plus the count. Timing the two is the split the
/// review asked for - what a keystroke can afford, and what it cannot.
fn page_only(
    conn: &Connection,
    plan: &query::Plan,
    cursor: Option<&db::PageCursor>,
) -> Vec<String> {
    db::page_items(conn, Scope::Media, plan, PAGE, cursor)
        .expect("page runs")
        .into_iter()
        .map(|row| row.id)
        .collect()
}

/// The other cursor form: SQLite's row-value comparison, legal since 3.15, which
/// compares componentwise with **one operator for every component**. Whether that
/// means the same thing as `updated_at DESC, items.id ASC` is exactly the question, so
/// it is measured here and pinned by a fixture test.
fn row_value_page(
    conn: &Connection,
    where_sql: &str,
    plan: &query::Plan,
    cursor: &db::PageCursor,
) -> Result<Vec<String>, String> {
    let sql = row_value_sql(where_sql);
    let mut params = plan.params.clone();
    params.push(query::Value::Text(stamp_of(cursor)));
    params.push(query::Value::Text(cursor.id.clone()));
    params.push(query::Value::Int(PAGE));
    let mut stmt = match conn.prepare_cached(&sql) {
        Ok(s) => s,
        Err(e) => return Err(format!("row-value form does not prepare: {e}")),
    };
    stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
        r.get::<_, String>(0)
    })
    .map(|rows| rows.collect::<Result<Vec<_>, _>>().expect("row-value rows"))
    .map_err(|e| format!("row-value form does not run: {e}"))
}

fn row_value_sql(where_sql: &str) -> String {
    format!(
        "{}{where_sql} AND (items.updated_at, items.id) < (?,?){ORDER} LIMIT ?",
        db::page_columns(query::Sort::GRID)
    )
}

fn row_value_params(plan: &query::Plan, cursor: &db::PageCursor) -> Vec<query::Value> {
    let mut params = plan.params.clone();
    params.push(query::Value::Text(stamp_of(cursor)));
    params.push(query::Value::Text(cursor.id.clone()));
    params.push(query::Value::Int(PAGE));
    params
}

/// Plan §9 decision 9, measured rather than argued. Two hypotheses and one split:
///
/// * does an index on the grid's **own** sort key (`updated_at DESC, id`) remove the
///   `USE TEMP B-TREE FOR ORDER BY` the tag queries pay, and what does it do to a
///   query matching most of the library versus one matching 646 rows;
/// * does a row-value cursor become a range **seek** where the `OR` form filters - and
///   is it even the same comparison as a mixed-direction order;
/// * how much of a grid call is the page and how much is the paired `COUNT(*)`.
///
/// Every timing is printed beside its row count, because a deep page that returns
/// nothing is fast for a reason that has nothing to do with the question. The index is
/// left exactly as `init_schema` made it, so `paging` and `delete_shift` still
/// describe what ships.
fn index_and_cursor_forms(conn: &Connection) -> rusqlite::Result<()> {
    let version: String = conn.query_row("SELECT sqlite_version()", [], |r| r.get(0))?;
    let shipped = index_exists(conn, COMPOSITE_INDEX)?;
    println!("\nsqlite {version}; the app schema creates {COMPOSITE_INDEX}: {shipped}");

    for want_index in [false, true] {
        set_index(conn, want_index)?;
        println!(
            "\n=== cursor page, {} the composite index ===",
            if want_index { "WITH" } else { "WITHOUT" }
        );
        for text in [
            "big_breasts",
            "female:big_breasts",
            "size>100mb type:image",
            "width<400 type:image -has:thumb",
        ] {
            let plan = query::parse(text, Scope::Media)
                .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
                .plan();
            let where_sql = db::planned_where(Scope::Media, &plan);
            let total = db::count_matches(conn, Scope::Media, &plan)?;
            let pages = (total + PAGE - 1) / PAGE;
            println!("\n{text:?}: {total} matches in {pages} pages of {PAGE}");

            let (p1_sql, p1_params) = db::page_statement(Scope::Media, &plan, None, PAGE);
            explain_shape(conn, "page 1", &p1_sql, &p1_params);

            // A cursor for the **last** page, built from the last row of the page
            // before it. The cursor is a value, and walking 213 pages to get one would
            // time the walk instead of the seek; taking it from the last page itself
            // would ask for the page after the end and time an empty result.
            let mut deep: Option<db::PageCursor> = None;
            if pages >= 2 {
                if let Some((id, at)) =
                    offset_page(conn, &where_sql, &plan, (pages - 2) * PAGE).last()
                {
                    deep = Some(grid_cursor(at.clone(), id.clone()));
                }
            }
            if let Some(cursor) = &deep {
                let (sql, params) = db::page_statement(Scope::Media, &plan, Some(cursor), PAGE);
                explain_shape(conn, "deep cursor", &sql, &params);
                explain_shape(
                    conn,
                    "row-value",
                    &row_value_sql(&where_sql),
                    &row_value_params(&plan, cursor),
                );
            }

            let first = timed(|| page_only(conn, &plan, None));
            let first_rows = page_only(conn, &plan, None).len();
            let deep_page = deep.as_ref().map(|c| {
                (
                    timed(|| page_only(conn, &plan, Some(c))),
                    page_only(conn, &plan, Some(c)).len(),
                )
            });
            let with_total =
                timed(|| db::search_items(conn, Scope::Media, &plan, PAGE, None, true));
            let count_only = timed(|| db::count_matches(conn, Scope::Media, &plan));
            println!(
                "  page alone, page 1: {} rows, {} ms p50 / {} ms p95",
                first_rows, first.0, first.1
            );
            if let Some(((p50, p95), rows)) = deep_page {
                println!(
                    "  page alone, page {pages} (deep cursor): {rows} rows, {p50} ms p50 / {p95} ms p95"
                );
            }
            println!(
                "  page + total (the call the grid makes today): {} ms p50 / {} ms p95; count alone {} ms / {} ms",
                with_total.0, with_total.1, count_only.0, count_only.1
            );

            // Are the two cursor forms the same question? They have to answer with the
            // same rows in the same order, or one of them is paging a different order,
            // and the timings below are not comparable.
            if let Some(cursor) = &deep {
                let truth: Vec<String> = offset_page(conn, &where_sql, &plan, (pages - 1) * PAGE)
                    .into_iter()
                    .map(|(id, _)| id)
                    .collect();
                let by_or = page_only(conn, &plan, Some(cursor));
                match row_value_page(conn, &where_sql, &plan, cursor) {
                    Ok(by_row) => {
                        let shared = by_or.iter().filter(|id| by_row.contains(id)).count();
                        println!(
                            "  page {pages} by three reads: offset {} rows; shipping cursor {} rows {}; row-value {} rows {}",
                            truth.len(),
                            by_or.len(),
                            if by_or == truth { "matches" } else { "DIFFERS FROM" },
                            by_row.len(),
                            if by_row == truth { "matches" } else { "DIFFERS FROM" },
                        );
                        if by_or != by_row {
                            let first_only = by_row
                                .iter()
                                .find(|id| !by_or.contains(id))
                                .cloned()
                                .unwrap_or_else(|| "none".to_string());
                            println!(
                                "    the forms disagree: {shared} rows in common, first row the row-value read shows and the cursor read does not: {first_only}"
                            );
                        }
                    }
                    Err(e) => println!("  {e}"),
                }
            }
        }
    }

    set_index(conn, shipped)?;
    println!("\nindex left as the app schema makes it: {shipped}");
    Ok(())
}

/// The cursor form that can be correct **and** seekable. A row-value comparison uses
/// one direction for every component, so it means the grid's order only when both
/// halves of that order go the same way - and the tie-break direction is a free
/// choice, because the ids are opaque. So: order `updated_at DESC, items.id DESC`,
/// compare `(updated_at, id) < (?, ?)`, and index exactly that pair.
///
/// This SQL is written **here**, not in `db.rs`, because it is the candidate, not the
/// decision. If it wins, `GRID_ORDER`, `AFTER_CURSOR` and `page_statement` take it
/// over and this section calls them instead of writing its own. The correctness check
/// is an offset read on the same order: a form that paged a different order gets
/// caught here rather than timed.
const DESC_INDEX: &str = "items_updated_id_desc_idx";
const DESC_INDEX_DDL: &str =
    "CREATE INDEX items_updated_id_desc_idx ON items (updated_at DESC, id DESC)";
const DESC_ORDER: &str = " ORDER BY updated_at DESC, items.id DESC";

fn desc_page(
    conn: &Connection,
    where_sql: &str,
    plan: &query::Plan,
    cursor: Option<&(String, String)>,
    offset: Option<i64>,
) -> Vec<(String, String)> {
    let filter = if cursor.is_some() {
        " AND (items.updated_at, items.id) < (?,?)"
    } else {
        ""
    };
    let tail = if offset.is_some() {
        " LIMIT ? OFFSET ?"
    } else {
        " LIMIT ?"
    };
    let sql = format!(
        "{}{where_sql}{filter}{DESC_ORDER}{tail}",
        db::page_columns(query::Sort::GRID)
    );
    let mut params = plan.params.clone();
    if let Some((_, at)) = cursor {
        params.push(query::Value::Text(at.clone()));
    }
    if let Some((id, _)) = cursor {
        params.push(query::Value::Text(id.clone()));
    }
    params.push(query::Value::Int(PAGE));
    if let Some(off) = offset {
        params.push(query::Value::Int(off));
    }
    let mut stmt = conn.prepare_cached(&sql).expect("desc page prepares");
    stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
        Ok((r.get(0)?, r.get(UPDATED_AT_COLUMN)?))
    })
    .expect("desc page runs")
    .collect::<Result<Vec<_>, _>>()
    .expect("desc page rows")
}

fn desc_params(plan: &query::Plan, cursor: Option<&(String, String)>) -> Vec<query::Value> {
    let mut params = plan.params.clone();
    if let Some((_, at)) = cursor {
        params.push(query::Value::Text(at.clone()));
    }
    if let Some((id, _)) = cursor {
        params.push(query::Value::Text(id.clone()));
    }
    params.push(query::Value::Int(PAGE));
    params
}

fn descending_pair(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(DESC_INDEX_DDL)?;
    conn.execute("ANALYZE", [])?;
    println!("\n=== both halves DESC, row-value cursor, index on that pair ===");
    for text in [
        "big_breasts",
        "female:big_breasts",
        "size>100mb type:image",
        "width<400 type:image -has:thumb",
    ] {
        let plan = query::parse(text, Scope::Media)
            .unwrap_or_else(|e| panic!("{text:?} must parse for the probe: {}", e.message))
            .plan();
        let where_sql = db::planned_where(Scope::Media, &plan);
        let total = db::count_matches(conn, Scope::Media, &plan)?;
        let pages = (total + PAGE - 1) / PAGE;
        println!("\n{text:?}: {total} matches in {pages} pages of {PAGE}");

        let seed = if pages >= 2 {
            desc_page(conn, &where_sql, &plan, None, Some((pages - 2) * PAGE))
                .last()
                .cloned()
        } else {
            None
        };
        explain_shape(
            conn,
            "page 1",
            &format!(
                "{}{where_sql}{DESC_ORDER} LIMIT ?",
                db::page_columns(query::Sort::GRID)
            ),
            &desc_params(&plan, None),
        );
        let mut deep: Vec<(String, String)> = Vec::new();
        if let Some(cursor) = &seed {
            explain_shape(
                conn,
                "row-value",
                &format!(
                    "{}{where_sql} AND (items.updated_at, items.id) < (?,?){DESC_ORDER} LIMIT ?",
                    db::page_columns(query::Sort::GRID)
                ),
                &desc_params(&plan, Some(cursor)),
            );
            deep = desc_page(conn, &where_sql, &plan, Some(cursor), None);
        }
        let truth: Vec<String> = desc_page(conn, &where_sql, &plan, None, Some((pages - 1) * PAGE))
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        let deep_ids: Vec<String> = deep.iter().map(|(id, _)| id.clone()).collect();
        println!(
            "  page {pages}: offset read {} rows, row-value cursor {} rows {}",
            truth.len(),
            deep_ids.len(),
            if deep_ids == truth {
                "matches"
            } else {
                "DIFFERS FROM"
            }
        );
        let first = timed(|| desc_page(conn, &where_sql, &plan, None, None).len());
        println!(
            "  page 1, no cursor predicate: {} ms p50 / {} ms p95",
            first.0, first.1
        );
        if seed.is_some() {
            let deep_time = timed(|| desc_page(conn, &where_sql, &plan, seed.as_ref(), None).len());
            println!(
                "  page {pages} by row-value cursor: {} ms p50 / {} ms p95",
                deep_time.0, deep_time.1
            );
        }
    }
    conn.execute_batch(&format!("DROP INDEX {DESC_INDEX}"))?;
    conn.execute("ANALYZE", [])?;
    Ok(())
}

/// The third option plan §9 never wrote down. The dense-tag page is slow because the
/// predicate is **tag-first**: `items.id IN (SELECT it.item_id FROM item_tags ...)`
/// hands SQLite a list of every matching id (64 092 of them) which it then sorts to
/// apply `LIMIT`. The other shape is **row-first**: walk `items` in the grid's own
/// order and ask each row whether it carries the tag, which can stop as soon as the
/// page is full. Row-first is what the fact predicates already do, and it is the
/// shape plan §6 rejected for tags without a number beside it.
///
/// Measured dense and rare, with and without the composite index, because a shape
/// that wins on `big_breasts` and loses on a tag only 30 items carry is not a win.
/// Both shapes are written out **here**: `TAG_FIRST` is a copy of `query.rs::TAG_SEMI`
/// with the same `fold`/`name` test, `ROW_FIRST` is the candidate, and the only
/// difference between them is which side of the join the planner starts from. The
/// rare tags are read out of the fixture instead of named, so the sparse rows are
/// real rows and not a guess about the data.
const TAG_FIRST: &str = "items.id IN (SELECT it.item_id FROM item_tags AS it \
                         JOIN tags AS t ON t.id = it.tag_id \
                         WHERE (t.fold = ? OR t.name = ?))";
const ROW_FIRST: &str = "EXISTS (SELECT 1 FROM item_tags AS it \
                          JOIN tags AS t ON t.id = it.tag_id \
                          WHERE it.item_id = items.id AND (t.fold = ? OR t.name = ?))";

fn tag_sql(predicate: &str, with_cursor: bool) -> String {
    format!(
        "{} WHERE items.kind IN ('gallery','post') AND ({}){}{ORDER} LIMIT ?",
        db::page_columns(query::Sort::GRID),
        predicate,
        if with_cursor { db::AFTER_CURSOR } else { "" },
    )
}

fn tag_params(fold: &str, cursor: Option<&db::PageCursor>) -> Vec<query::Value> {
    let mut params = vec![
        query::Value::Text(fold.to_string()),
        query::Value::Text(fold.to_string()),
    ];
    if let Some(c) = cursor {
        params.push(query::Value::Text(stamp_of(c)));
        params.push(query::Value::Text(stamp_of(c)));
        params.push(query::Value::Text(c.id.clone()));
    }
    params.push(query::Value::Int(PAGE));
    params
}

fn tag_page(
    conn: &Connection,
    predicate: &str,
    fold: &str,
    cursor: Option<&db::PageCursor>,
) -> Vec<String> {
    let sql = tag_sql(predicate, cursor.is_some());
    let params = tag_params(fold, cursor);
    let mut stmt = conn
        .prepare_cached(&sql)
        .unwrap_or_else(|e| panic!("{fold:?} tag page prepares: {e}"));
    stmt.query_map(rusqlite::params_from_iter(params.iter()), |r| {
        r.get::<_, String>(0)
    })
    .unwrap_or_else(|e| panic!("{fold:?} tag page runs: {e}"))
    .collect::<Result<Vec<_>, _>>()
    .expect("tag page rows")
}

fn tag_count(conn: &Connection, predicate: &str, fold: &str) -> i64 {
    let sql = format!(
        "SELECT COUNT(*) FROM items WHERE items.kind IN ('gallery','post') AND ({predicate})"
    );
    let mut stmt = conn
        .prepare_cached(&sql)
        .unwrap_or_else(|e| panic!("{fold:?} tag count prepares: {e}"));
    stmt.query_row(rusqlite::params![fold, fold], |r| r.get::<_, i64>(0))
        .unwrap_or_else(|e| panic!("{fold:?} tag count runs: {e}"))
}

/// The sparsest tags in the fixture, so the "rare" half of this comparison is data
/// the library actually has rather than a tag name that happens to match nothing.
fn sparse_folds(conn: &Connection) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT t.fold, COUNT(*) AS c FROM tags AS t \
         JOIN item_tags AS it ON it.tag_id = t.id \
         WHERE t.fold IS NOT NULL GROUP BY t.fold HAVING c BETWEEN 3 AND 200 \
         ORDER BY c ASC LIMIT 3",
    )?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
    rows.collect::<Result<Vec<_>, _>>()
}

fn tag_predicate_shape(conn: &Connection) -> rusqlite::Result<()> {
    let mut rare = sparse_folds(conn)?;
    rare.push("big_breasts".to_string());
    rare.push("anal".to_string());
    println!("\n=== tag predicate shape: tag-first (`IN`) against row-first (`EXISTS`) ===");
    for want_index in [false, true] {
        set_index(conn, want_index)?;
        println!(
            "\n=== {} the composite index ===",
            if want_index { "WITH" } else { "WITHOUT" }
        );
        for fold in &rare {
            let total = tag_count(conn, TAG_FIRST, fold);
            let pages = (total + PAGE - 1) / PAGE;
            println!("\n{fold:?}: {total} matched items in {pages} pages of {PAGE}");
            if total == 0 {
                println!("  no such tag in the fixture - nothing to time, skipped");
                continue;
            }
            for (label, predicate) in [("tag-first", TAG_FIRST), ("row-first", ROW_FIRST)] {
                let rows = tag_page(conn, predicate, fold, None);
                let page1 = timed(|| tag_page(conn, predicate, fold, None).len());
                let count = timed(|| tag_count(conn, predicate, fold));
                println!(
                    "  {label:<10} page 1: {} rows, {} ms p50 / {} ms p95; count alone {} ms / {} ms",
                    rows.len(),
                    page1.0,
                    page1.1,
                    count.0,
                    count.1
                );
                if pages >= 2 {
                    let seed_sql = format!(
                        "SELECT items.id, items.updated_at FROM items WHERE items.kind IN \
                         ('gallery','post') AND ({predicate}){ORDER} LIMIT ? OFFSET ?"
                    );
                    let mut stmt = conn.prepare_cached(&seed_sql).expect("seed prepares");
                    let seed = stmt
                        .query_map(
                            rusqlite::params![fold, fold, PAGE, (pages - 2) * PAGE],
                            |r| Ok(grid_cursor(r.get(1)?, r.get(0)?)),
                        )
                        .expect("seed runs")
                        .collect::<Result<Vec<_>, _>>()
                        .expect("seed rows")
                        .last()
                        .cloned()
                        .expect("a page before the last one");
                    drop(stmt);
                    let deep = tag_page(conn, predicate, fold, Some(&seed));
                    let deep_time = timed(|| tag_page(conn, predicate, fold, Some(&seed)).len());
                    println!(
                        "             page {pages} by cursor: {} rows, {} ms p50 / {} ms p95",
                        deep.len(),
                        deep_time.0,
                        deep_time.1
                    );
                }
                let plan_sql = tag_sql(predicate, false);
                let mut stmt = conn.prepare(&plan_sql).expect("plan prepares");
                let details = stmt
                    .query_map(rusqlite::params![fold, fold, PAGE], |r| {
                        r.get::<_, String>(3)
                    })
                    .expect("plan runs")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("plan rows");
                drop(stmt);
                for line in details {
                    if line.contains("items") || line.contains("TEMP") || line.contains("SCAN") {
                        println!("    plan: {line}");
                    }
                }
            }
        }
    }
    set_index(conn, false)?;
    Ok(())
}

/// Where the two tag shapes cross over, measured.
///
/// `tag_predicate_shape` shows the two shapes disagree about which queries are cheap:
/// `big_breasts` (64 092 matches) pages in 204 ms tag-first and 1 ms row-first, while
/// a tag 8 items carry pages in 0 ms tag-first and 145 ms row-first. Neither shape may
/// be shipped as the only shape, so the plan has to choose between them, and a
/// threshold that is chosen by the planner needs a number under it.
///
/// The fixture's own tag pool sits at ~50 postings per tag, which is one point on the
/// curve, so this section builds the rest of the curve: synthetic alias tags that point
/// at the first *n* postings of `big_breasts`, for n in a ladder. They are added here
/// and dropped here, so every other section still measures the schema the app creates.
///
/// The last row of each measurement is the price of deciding at all: the posting-count
/// query the planner would have to run before it picks a shape. A decision that costs
/// 40 ms per keystroke is not a decision, it is a second query.
/// The tag cardinalities the crossover is measured at. `20_000` and `30_000` are in the
/// list because they are a third and a half of the fixture's 60 000 media rows: the log
/// then shows which shape wins at the fractions the shipping rule (`query::PROBE_MIN_RATIO`)
/// could plausibly draw its line at, instead of leaving a gap wide enough to hide the
/// crossing inside.
const CARDINALITY_LADDER: [i64; 8] = [1, 20, 200, 2_000, 10_000, 20_000, 30_000, 40_000];

fn add_alias_tags(conn: &Connection) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut made = Vec::new();
    for n in CARDINALITY_LADDER {
        let name = format!("fixture_alias_{n}");
        let (ns, fold) = db::tag_ns_fold(&name);
        conn.execute(
            "INSERT INTO tags (name, type_id, site, ns, fold) VALUES (?1, 3, 'fixture', ?2, ?3)",
            rusqlite::params![&name, ns, fold],
        )?;
        conn.execute(
            // `DISTINCT`, because the fold `big_breasts` belongs to **two** tags in the
            // fixture (`big_breasts` and `female:big_breasts`), and an item carrying
            // both spellings would otherwise be offered twice to one alias tag. That
            // duplication is the fold semantics the query box relies on, and it is the
            // reason the ladder counts items and not postings.
            "INSERT INTO item_tags (tag_id, item_id) \
             SELECT (SELECT id FROM tags WHERE fold = ?1), it.item_id \
             FROM item_tags AS it JOIN tags AS t ON t.id = it.tag_id \
             WHERE t.fold = 'big_breasts' GROUP BY it.item_id LIMIT ?2",
            rusqlite::params![&name, n],
        )?;
        made.push((name, n));
    }
    conn.execute("ANALYZE", [])?;
    Ok(made)
}

fn drop_alias_tags(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM item_tags WHERE tag_id IN \
         (SELECT id FROM tags WHERE fold LIKE 'fixture_alias_%')",
        [],
    )?;
    conn.execute("DELETE FROM tags WHERE fold LIKE 'fixture_alias_%'", [])?;
    conn.execute("ANALYZE", [])?;
    Ok(())
}

/// What the planner would pay to know the shape: count the postings for one token, the
/// way `item_tags_tag_idx` can answer it.
fn decision_cost(conn: &Connection, fold: &str) -> (u128, u128, i64) {
    let sql = "SELECT COUNT(*) FROM item_tags AS it JOIN tags AS t ON t.id = it.tag_id \
               WHERE t.fold = ? OR t.name = ?";
    let count = timed(|| {
        let mut stmt = conn.prepare_cached(sql).expect("decision prepares");
        stmt.query_row(rusqlite::params![fold, fold], |r| r.get::<_, i64>(0))
            .expect("decision runs")
    });
    let mut stmt = conn.prepare_cached(sql).expect("decision prepares");
    let rows = stmt
        .query_row(rusqlite::params![fold, fold], |r| r.get::<_, i64>(0))
        .expect("decision runs");
    (count.0, count.1, rows)
}

fn cardinality_crossover(conn: &Connection) -> rusqlite::Result<()> {
    let ladder = add_alias_tags(conn)?;
    println!("\n=== where the two tag shapes cross over ===");
    for (fold, wanted) in &ladder {
        let total = tag_count(conn, TAG_FIRST, fold);
        let pages = (total + PAGE - 1) / PAGE;
        println!(
            "\n{fold:?}: asked for {wanted} postings, the tag matches {total} items in {pages} pages"
        );
        if total == 0 {
            println!("  the alias has no postings - nothing to time");
            continue;
        }
        for (label, predicate) in [("tag-first", TAG_FIRST), ("row-first", ROW_FIRST)] {
            let rows = tag_page(conn, predicate, fold, None);
            let page1 = timed(|| tag_page(conn, predicate, fold, None).len());
            let count = timed(|| tag_count(conn, predicate, fold));
            let mut deep = String::new();
            if pages >= 2 {
                let seed_sql = format!(
                    "SELECT items.id, items.updated_at FROM items WHERE items.kind IN \
                     ('gallery','post') AND ({predicate}){ORDER} LIMIT ? OFFSET ?"
                );
                let mut stmt = conn.prepare_cached(&seed_sql).expect("seed prepares");
                let seed = stmt
                    .query_map(
                        rusqlite::params![fold, fold, PAGE, (pages - 2) * PAGE],
                        |r| Ok(grid_cursor(r.get(1)?, r.get(0)?)),
                    )
                    .expect("seed runs")
                    .collect::<Result<Vec<_>, _>>()
                    .expect("seed rows")
                    .last()
                    .cloned()
                    .expect("a page before the last one");
                drop(stmt);
                let n = tag_page(conn, predicate, fold, Some(&seed));
                let t = timed(|| tag_page(conn, predicate, fold, Some(&seed)).len());
                deep = format!(
                    "page {pages} by cursor {} rows, {} ms p50 / {} ms p95",
                    n.len(),
                    t.0,
                    t.1
                );
            }
            println!(
                "  {label:<10} page 1: {} rows, {} ms p50 / {} ms p95; count alone {} ms / {} ms{}",
                rows.len(),
                page1.0,
                page1.1,
                count.0,
                count.1,
                if deep.is_empty() {
                    String::new()
                } else {
                    format!("; {deep}")
                }
            );
        }
        let (d50, d95, postings) = decision_cost(conn, fold);
        println!(
            "  the shape decision itself (count this token's postings): {} ms p50 / {} ms p95, {} postings",
            d50, d95, postings
        );
    }
    drop_alias_tags(conn)?;
    println!("\nalias tags dropped; schema back to what the app creates");
    Ok(())
}

/// Decision 13, measured under the four conditions the review set.
///
/// * **Statistics.** There is no `PRAGMA analyze` anywhere in this repo, so production's
///   planner has never seen the library it plans for. This probe has run `ANALYZE` at
///   fixture build since its first run, which means every number in the earlier logs
///   describes a planner the app never has. Three worlds are measured: no statistics,
///   statistics that predate the postings (what a vault looks like right after a bulk
///   import), and statistics taken after them.
/// * **The mixed AND.** `dense AND rare` in both typing orders, and `dense AND dense`,
///   because "anchor on the rare term" is a claim about what the planner does, not about
///   what the code intends.
/// * **Negated tag terms.** A negated dense tag has to stay a row-side probe; as an
///   anti-join it is the catastrophic shape, and that is measured, not assumed.
/// * **Print the shape.** Every timing line carries the planner's own driving step and
///   whether it sorts the whole match set, so a regression is visible in the log instead
///   of inferred from a changed number.
fn shape_choice(conn: &Connection) -> rusqlite::Result<()> {
    println!("\n=== decision 13: statistics, the AND, and negated tags ===");
    println!(
        "  semi = `db::page_items` with the term written as the tag-first semi-join, which is what \
         every earlier section of this file measured; probe = the same term written as `EXISTS`, \
         hand-built here. The section after the ladder runs the shipping path instead, where the \
         code picks the shape itself. Page of {PAGE}, p50/p95 over {REPS} reps, row count beside \
         every timing."
    );

    // ---- the statistics the app never takes ---------------------------------------
    println!("\n--- one tag, three states of the planner's knowledge (the ladder) ---");
    for n in CARDINALITY_LADDER {
        let fold = format!("fixture_alias_{n}");
        alias_down(conn, &fold)?;
        // Stale first: statistics exist but do not know these postings exist, which is
        // exactly the state of a vault after an import that never re-ran ANALYZE.
        conn.execute("ANALYZE", [])?;
        let before = stats_age(conn)?;
        alias_up(conn, &fold, n)?;
        let stale = shape_row(conn, &fold);
        let probe_stale = probe_row(conn, &fold, false);
        let analyzed = timed(|| conn.execute("ANALYZE", []).expect("analyze runs"));
        let fresh = stats_age(conn)?;
        let line_fresh = shape_row(conn, &fold);
        let probe_fresh = probe_row(conn, &fold, false);
        conn.execute("DROP TABLE IF EXISTS sqlite_stat1", [])?;
        let line_none = shape_row(conn, &fold);
        let probe_none = probe_row(conn, &fold, false);
        println!(
            "\n{fold:?}: {n} postings | sqlite_stat1 rows {before} before, {fresh} after \
             | ANALYZE costs {} ms p50 / {} ms p95",
            analyzed.0, analyzed.1
        );
        println!("  stats stale   {stale}");
        println!("  stats stale   {probe_stale}");
        println!("  stats fresh   {line_fresh}");
        println!("  stats fresh   {probe_fresh}");
        println!("  no stats      {line_none}");
        println!("  no stats      {probe_none}");
    }
    alias_reset(conn)?;

    // ---- the dense tags the fixture already has, in production's world ------------
    println!("\n--- the dense tags already in the fixture: no statistics, then fresh ---");
    conn.execute("DROP TABLE IF EXISTS sqlite_stat1", [])?;
    for fold in ["big_breasts", "female:big_breasts", "anal"] {
        let none = shape_row(conn, fold);
        let none_probe = probe_row(conn, fold, false);
        let none_neg = probe_row(conn, fold, true);
        conn.execute("ANALYZE", [])?;
        let fresh = shape_row(conn, fold);
        let fresh_probe = probe_row(conn, fold, false);
        conn.execute("DROP TABLE IF EXISTS sqlite_stat1", [])?;
        println!("\n{fold:?}");
        println!("  no stats      {none}");
        println!("  no stats      {none_probe}");
        println!("  no stats      {none_neg}");
        println!("  stats fresh   {fresh}");
        println!("  stats fresh   {fresh_probe}");
    }

    // ---- the AND: both typing orders, dense AND dense, and the negations ----------
    println!(
        "\n--- the AND under the rule decision 13 proposes: positive tag terms semi-join, \
         negated tag terms stay row-side probes (no statistics, production's world) ---"
    );
    conn.execute("DROP TABLE IF EXISTS sqlite_stat1", [])?;
    let rare = sparse_folds(conn)?
        .into_iter()
        .next()
        .expect("the fixture seeds 20 000 tags, so a tag with 3-200 postings exists");
    println!("  (the sparse term below is {rare:?})");
    and_ladder(conn, &rare)?;

    // ---- the rule as production runs it -------------------------------------------
    //
    // Everything above builds its SQL by hand, because production did not have the other
    // shape yet. This is the part that does: `query::parse` → `Query::plan_with` →
    // `db::page_items`, with the plan's own note beside the timing, and the same page
    // compared id-for-id against the all-semi-join answer. If the rule changed a row, this
    // log says so.
    println!(
        "\n--- the rule in the shipping code: `plan_with` + `db::page_items`, no hand-built SQL ---"
    );
    let shipped: Vec<(&str, String)> = vec![
        ("one dense tag", "big_breasts".to_string()),
        ("one rare tag", rare.clone()),
        ("exact form tag:\"…\"", format!("tag:\"{rare}\"")),
        ("rare AND dense", format!("{rare} big_breasts")),
        ("dense AND rare", format!("big_breasts {rare}")),
        ("dense AND dense", "big_breasts anal".to_string()),
        ("dense AND -dense", "big_breasts -anal".to_string()),
        ("rare AND -dense", format!("{rare} -big_breasts")),
        ("-dense alone", "-big_breasts".to_string()),
    ];
    for (label, text) in &shipped {
        shipped_row(conn, label, text);
    }

    // ---- what a hand-rolled estimator would cost ----------------------------------
    println!("\n--- the cost of knowing: count one token's postings before choosing ---");
    for fold in ["big_breasts", "anal", rare.as_str()] {
        let (d50, d95, postings) = decision_cost(conn, fold);
        println!("  {fold:<22} {postings:>7} postings, counted in {d50} ms p50 / {d95} ms p95");
    }
    // The rule compares a token's postings to the view's rows, and those two numbers are
    // only comparable if the postings are counted **inside the same view**: the fixture
    // hangs tags on game rows too, so a postings count that ignores `kind` reports 20 000
    // for a token only 16 018 media rows carry, and the threshold is then reading a
    // different population at the top and the bottom of the fraction. Both counts are
    // timed, because the honest one is only worth using if it is affordable.
    println!("\n  the same counts, taken inside the view the query runs on:");
    for fold in ["big_breasts", "anal", rare.as_str()] {
        let sql = "SELECT COUNT(*) FROM items \
                   WHERE items.kind IN ('gallery','post') \
                   AND EXISTS (SELECT 1 FROM item_tags AS it JOIN tags AS t ON t.id = it.tag_id \
                                WHERE it.item_id = items.id AND (t.fold = ?1 OR t.name = ?1))";
        let one = || -> i64 {
            let mut stmt = conn.prepare_cached(sql).expect("view count prepares");
            stmt.query_row([fold], |r| r.get::<_, i64>(0))
                .expect("view count runs")
        };
        let n = one();
        let t = timed(one);
        println!(
            "  {fold:<22} {n:>7} view rows carry it, counted in {} ms p50 / {} ms p95",
            t.0, t.1
        );
    }
    // The cheaper way to compare like with like: count **distinct items** carrying the
    // token over the whole library, against the library's own row count, both through an
    // index the engine can walk without touching the `items` table per candidate. If this
    // stays in the same order of magnitude as the raw postings count, it is what the rule
    // should use; if it does not, the raw count and a whole-library denominator do.
    println!("\n  distinct items carrying it, over the whole library (the affordable fix):");
    for fold in ["big_breasts", "anal", rare.as_str()] {
        let sql = "SELECT COUNT(DISTINCT it.item_id) FROM item_tags AS it \
                   JOIN tags AS t ON t.id = it.tag_id WHERE (t.fold = ?1 OR t.name = ?1)";
        let one = || -> i64 {
            let mut stmt = conn.prepare_cached(sql).expect("distinct count prepares");
            stmt.query_row([fold], |r| r.get::<_, i64>(0))
                .expect("distinct count runs")
        };
        let n = one();
        let t = timed(one);
        println!(
            "  {fold:<22} {n:>7} items carry it, counted in {} ms p50 / {} ms p95",
            t.0, t.1
        );
    }
    let all_items = || -> i64 {
        let mut stmt = conn
            .prepare_cached("SELECT COUNT(*) FROM items")
            .expect("library count prepares");
        stmt.query_row([], |r| r.get::<_, i64>(0))
            .expect("library count runs")
    };
    let items = all_items();
    let items_t = timed(all_items);
    println!(
        "\n  the library's row count, unscoped (the comparable denominator): {items} rows, \
         {} ms p50 / {} ms p95",
        items_t.0, items_t.1
    );
    // The rule needs a denominator too — "how big is this view" — and that count is not
    // free either, so it is measured before the rule is written down as cheap.
    let plain_sql = "SELECT COUNT(*) FROM items WHERE items.kind IN ('gallery','post')";
    let index_sql = "SELECT COUNT(*) FROM items WHERE items.kind IS NOT NULL \
                     AND items.kind IN ('gallery','post')";
    let est_sql = "SELECT (SELECT COUNT(*) FROM item_tags AS it JOIN tags AS t \
                   ON t.id = it.tag_id WHERE t.fold = ?1 OR t.name = ?1), \
                   (SELECT COUNT(*) FROM items WHERE items.kind IN ('gallery','post'))";
    let one_count = |sql: &str| -> i64 {
        let mut stmt = conn.prepare_cached(sql).expect("count prepares");
        stmt.query_row([], |r| r.get::<_, i64>(0))
            .expect("count runs")
    };
    let rows_plain = one_count(plain_sql);
    let t_plain = timed(|| one_count(plain_sql));
    let rows_index = one_count(index_sql);
    let t_index = timed(|| one_count(index_sql));
    // The one statement a real estimator would run: this token's postings **and** the
    // denominator, so the decision is one round trip rather than two.
    let estimate = || -> (i64, i64) {
        let mut stmt = conn.prepare_cached(est_sql).expect("estimator prepares");
        stmt.query_row(["big_breasts"], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })
        .expect("estimator runs")
    };
    let (est_postings, est_rows) = estimate();
    let t_est = timed(estimate);
    println!(
        "  view row count, as written:    {rows_plain} rows, {} ms p50 / {} ms p95",
        t_plain.0, t_plain.1
    );
    println!(
        "  view row count, kind not null: {rows_index} rows, {} ms p50 / {} ms p95",
        t_index.0, t_index.1
    );
    println!(
        "  postings + denominator, one statement: {est_postings} of {est_rows} | \
         {} ms p50 / {} ms p95",
        t_est.0, t_est.1
    );
    println!(
        "\nleft as the app leaves it: sqlite_stat1 = {}",
        stats_age(conn)?
    );
    Ok(())
}

/// Creates one ladder tag with `n` postings and does **not** run `ANALYZE`, so the
/// statistics stay exactly as old as the postings are new.
fn alias_up(conn: &Connection, fold: &str, n: i64) -> rusqlite::Result<()> {
    let (ns, norm) = db::tag_ns_fold(fold);
    conn.execute(
        "INSERT INTO tags (name, type_id, site, ns, fold) VALUES (?1, 3, 'fixture', ?2, ?3)",
        rusqlite::params![fold, ns, norm],
    )?;
    conn.execute(
        "INSERT INTO item_tags (tag_id, item_id) \
         SELECT (SELECT id FROM tags WHERE fold = ?1), it.item_id \
         FROM item_tags AS it JOIN tags AS t ON t.id = it.tag_id \
         WHERE t.fold = 'big_breasts' GROUP BY it.item_id LIMIT ?2",
        rusqlite::params![fold, n],
    )?;
    Ok(())
}

fn alias_down(conn: &Connection, fold: &str) -> rusqlite::Result<()> {
    conn.execute(
        "DELETE FROM item_tags WHERE tag_id IN (SELECT id FROM tags WHERE fold = ?1)",
        [fold],
    )?;
    conn.execute("DELETE FROM tags WHERE fold = ?1", [fold])?;
    Ok(())
}

fn alias_reset(conn: &Connection) -> rusqlite::Result<()> {
    for n in CARDINALITY_LADDER {
        alias_down(conn, &format!("fixture_alias_{n}"))?;
    }
    Ok(())
}

/// What the planner knows: the number of `sqlite_stat1` rows, or `absent`.
fn stats_age(conn: &Connection) -> rusqlite::Result<String> {
    let exists: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'sqlite_stat1')",
        [],
        |r| r.get(0),
    )?;
    if !exists {
        return Ok("absent".to_string());
    }
    conn.query_row("SELECT COUNT(*) FROM sqlite_stat1", [], |r| {
        r.get::<_, i64>(0).map(|n| n.to_string())
    })
}

/// The planner's own words for how it reaches `items`, plus whether the query has to sort
/// the whole match set. Printed beside every timing, because "which shape ran" is the thing
/// a later regression has to be visible in.
///
/// Callers pass the **id-only** form of the statement, and that is not a shortcut: the
/// shipping page also carries a correlated thumbnail `EXISTS` with an ORDER BY of its own,
/// whose `USE TEMP B-TREE` shows up in the plan list with no cheap way to tell it apart
/// from the outer query's sort (a subquery's rows hang off row 0, the same parent as the
/// outer steps). Since the thumbnail is identical in both shapes, explaining it away is the
/// honest reading, not a lost measurement.
fn driving_step(conn: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) -> String {
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("explain prepares");
    let rows = stmt
        .query_map(params, |r| r.get::<_, String>(3))
        .expect("explain runs");
    let mut reach = String::new();
    let mut sort: Option<String> = None;
    for row in rows.flatten() {
        let line = row.trim();
        if reach.is_empty() && line.contains("items") {
            reach = line.to_string();
        }
        if line.contains("TEMP B-TREE") {
            sort = Some(line.to_string());
        }
    }
    // The sort step is printed verbatim rather than as a yes/no, because the two shapes
    // differ in *which* sort they run and that is the whole cost: the semi-join's is
    // `USE TEMP B-TREE FOR ORDER BY` over every matching id, the probe's is
    // `… FOR LAST TERM OF ORDER BY`, the id tie-break inside one stamp.
    format!(
        "{}{}",
        if reach.is_empty() {
            "nothing in the plan names items".to_string()
        } else {
            reach
        },
        match sort {
            Some(line) => format!(" ; {line}"),
            None => " ; no sort step".to_string(),
        }
    )
}

/// The page as the shipping code builds it — `db::page_items`, not a copy of its SQL —
/// for one tag term.
fn shape_row(conn: &Connection, fold: &str) -> String {
    let plan = query::parse(fold, Scope::Media)
        .unwrap_or_else(|e| panic!("{fold:?} must parse: {}", e.message))
        .plan();
    let sql = format!(
        "SELECT items.id FROM items{}{ORDER} LIMIT ?",
        db::planned_where(Scope::Media, &plan)
    );
    let limit = PAGE;
    let params: Vec<&dyn rusqlite::ToSql> = plan
        .bind()
        .into_iter()
        .chain(std::iter::once(&limit as &dyn rusqlite::ToSql))
        .collect();
    let drive = driving_step(conn, &sql, &params);
    let rows = db::page_items(conn, Scope::Media, &plan, PAGE, None)
        .expect("page runs")
        .len();
    let t = timed(|| {
        db::page_items(conn, Scope::Media, &plan, PAGE, None)
            .expect("page runs")
            .len()
    });
    format!(
        "shipping page {rows} rows, {} ms p50 / {} ms p95 | {drive}",
        t.0, t.1
    )
}

/// The id-only form of a hand-built predicate statement, for `EXPLAIN QUERY PLAN`: the
/// thumbnail `EXISTS` in [`db::page_columns`] is identical in every shape, and its own
/// `USE TEMP B-TREE` would be read as the page's sort. See [`driving_step`].
fn probe_explain(predicate: &str) -> String {
    format!(
        "SELECT items.id FROM items WHERE items.kind IN ('gallery','post') \
         AND ({predicate}){ORDER} LIMIT ?"
    )
}

/// The same term as a row-side probe, and the negated form of it.
fn probe_row(conn: &Connection, fold: &str, negated: bool) -> String {
    let predicate = if negated {
        format!("NOT {ROW_FIRST}")
    } else {
        ROW_FIRST.to_string()
    };
    let params = tag_params(fold, None);
    let bound: Vec<&dyn rusqlite::ToSql> =
        params.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
    let drive = driving_step(conn, &probe_explain(&predicate), &bound);
    let rows = tag_page(conn, &predicate, fold, None).len();
    let t = timed(|| tag_page(conn, &predicate, fold, None).len());
    format!(
        "{} probe {rows} rows, {} ms p50 / {} ms p95 | {drive}",
        if negated { "negated row" } else { "row-side" },
        t.0,
        t.1
    )
}

/// The two shapes a tag term can take in SQL, measured term by term.
///
/// * [`Shape::Semi`] is what production writes today: `items.id IN (SELECT …)`, which
///   starts at the tag and gathers every posting.
/// * [`Shape::Probe`] is the candidate: `EXISTS (… it.item_id = items.id …)`, which walks
///   `items` in the grid's own order and can stop when the page is full.
/// * A negated tag term is measured both ways ([`Shape::AntiProbe`] and
///   [`Shape::AntiSemi`]), because the rule under test says a negated token takes the
///   first, and that claim needs a number beside it rather than a warning.
#[derive(Clone, Copy)]
enum Shape {
    Semi,
    Probe,
    AntiProbe,
    AntiSemi,
}

impl Shape {
    fn label(self) -> &'static str {
        match self {
            Shape::Semi => "semi",
            Shape::Probe => "probe",
            Shape::AntiProbe => "anti-probe",
            Shape::AntiSemi => "anti-semi",
        }
    }
}

/// One AND, printed with the shapes it used, the matched total, and the planner's own
/// driving step. Typing order is exactly as given, so a difference between two rows is
/// the shape's doing and not the planner re-ordering the terms.
fn and_row(conn: &Connection, label: &str, terms: &[(&str, Shape)]) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut params: Vec<query::Value> = Vec::new();
    let mut shapes: Vec<&str> = Vec::new();
    for (fold, shape) in terms {
        let frag = match shape {
            Shape::Semi => TAG_FIRST.to_string(),
            Shape::Probe => ROW_FIRST.to_string(),
            Shape::AntiProbe => format!("NOT {ROW_FIRST}"),
            Shape::AntiSemi => format!("NOT {TAG_FIRST}"),
        };
        params.push(query::Value::Text((*fold).to_string()));
        params.push(query::Value::Text((*fold).to_string()));
        parts.push(format!("({frag})"));
        shapes.push(shape.label());
    }
    let body = parts.join(" AND ");
    let count_sql =
        format!("SELECT COUNT(*) FROM items WHERE items.kind IN ('gallery','post') AND ({body})");
    let total: i64 = {
        let mut stmt = conn.prepare_cached(&count_sql).expect("count prepares");
        stmt.query_row(rusqlite::params_from_iter(params.iter()), |r| r.get(0))
            .expect("count runs")
    };
    let drive = {
        let limit = PAGE;
        let mut bound: Vec<&dyn rusqlite::ToSql> =
            params.iter().map(|v| v as &dyn rusqlite::ToSql).collect();
        bound.push(&limit as &dyn rusqlite::ToSql);
        driving_step(conn, &probe_explain(&body), &bound)
    };
    let ids = and_page(conn, &body, &params);
    let t = timed(|| and_page(conn, &body, &params).len());
    println!(
        "    {:<40} {:<26} {:>7} matches | page {} rows, {} ms p50 / {} ms p95 | {drive}",
        label,
        shapes.join("+"),
        total,
        ids.len(),
        t.0,
        t.1
    );
    ids
}

/// A token and the shape to ask it in. Named because the ladder below nests three of these
/// tuples inside two more, and clippy is right that the bare type stops being readable.
type Trial<'a> = (&'a str, Shape);
/// One labelled way of running the same set of tokens.
type Set<'a> = (&'a str, Vec<Trial<'a>>);
/// One query, measured several ways.
type Group<'a> = (&'a str, Vec<Set<'a>>);

/// Condition 2 of decision 13: the AND, measured under the rule rather than under
/// production's single shape. Each group holds **one set of tokens** measured several
/// ways, and every row of a group has to return the same ids in the same order — which is
/// the equivalence the rule depends on, checked here instead of asserted.
fn and_ladder(conn: &Connection, rare: &str) -> rusqlite::Result<()> {
    let groups: Vec<Group> = vec![
        (
            "rare AND dense",
            vec![
                (
                    "both semi, rare typed first (today)",
                    vec![(rare, Shape::Semi), ("big_breasts", Shape::Semi)],
                ),
                (
                    "semi + probe, rare typed first (rule)",
                    vec![(rare, Shape::Semi), ("big_breasts", Shape::Probe)],
                ),
                (
                    "both semi, dense typed first (today)",
                    vec![("big_breasts", Shape::Semi), (rare, Shape::Semi)],
                ),
                (
                    "probe + semi, dense typed first (rule)",
                    vec![("big_breasts", Shape::Probe), (rare, Shape::Semi)],
                ),
                (
                    "both probe",
                    vec![("big_breasts", Shape::Probe), (rare, Shape::Probe)],
                ),
            ],
        ),
        (
            "dense AND dense",
            vec![
                (
                    "both semi (today)",
                    vec![("big_breasts", Shape::Semi), ("anal", Shape::Semi)],
                ),
                (
                    "semi + probe",
                    vec![("big_breasts", Shape::Semi), ("anal", Shape::Probe)],
                ),
                (
                    "both probe (rule)",
                    vec![("big_breasts", Shape::Probe), ("anal", Shape::Probe)],
                ),
            ],
        ),
        (
            "dense AND -dense",
            vec![
                (
                    "semi + anti-semi (today)",
                    vec![("big_breasts", Shape::Semi), ("anal", Shape::AntiSemi)],
                ),
                (
                    "semi + anti-probe",
                    vec![("big_breasts", Shape::Semi), ("anal", Shape::AntiProbe)],
                ),
                (
                    "probe + anti-probe (rule)",
                    vec![("big_breasts", Shape::Probe), ("anal", Shape::AntiProbe)],
                ),
            ],
        ),
        (
            "rare AND -dense",
            vec![
                (
                    "semi + anti-probe (rule)",
                    vec![(rare, Shape::Semi), ("big_breasts", Shape::AntiProbe)],
                ),
                (
                    "semi + anti-semi (the wrong choice)",
                    vec![(rare, Shape::Semi), ("big_breasts", Shape::AntiSemi)],
                ),
            ],
        ),
        (
            "-dense alone",
            vec![
                ("anti-semi (today)", vec![("big_breasts", Shape::AntiSemi)]),
                ("anti-probe (rule)", vec![("big_breasts", Shape::AntiProbe)]),
            ],
        ),
    ];
    for (group, rows) in groups {
        println!("\n  {group}");
        let mut first: Option<Vec<String>> = None;
        let mut first_label = "";
        for (label, terms) in rows {
            let ids = and_row(conn, label, &terms);
            match &first {
                None => {
                    first = Some(ids);
                    first_label = label;
                }
                Some(want) => {
                    if *want != ids {
                        println!(
                            "    !! DISAGREEMENT against {first_label:?}: {} vs {} rows, and the ids differ",
                            want.len(),
                            ids.len()
                        );
                    }
                }
            }
        }
    }
    Ok(())
}

/// `tag_page` binds one fold twice; an AND carries a pair of parameters per term, so the
/// page reader takes the list the caller built.
fn and_page(conn: &Connection, body: &str, params: &[query::Value]) -> Vec<String> {
    let sql = tag_sql(body, false);
    let limit = PAGE;
    let mut stmt = conn.prepare_cached(&sql).expect("page prepares");
    stmt.query_map(
        rusqlite::params_from_iter(
            params
                .iter()
                .map(|v| v as &dyn rusqlite::ToSql)
                .chain(std::iter::once(&limit as &dyn rusqlite::ToSql)),
        ),
        |r| r.get::<_, String>(0),
    )
    .expect("page runs")
    .collect::<Result<Vec<_>, _>>()
    .expect("page rows")
}

/// The same query through the **shipping** path: parse, plan with the vault's own numbers,
/// run `db::page_items`. It prints the plan's shape note (decision 13, condition 4), the
/// timing against the semi-join's, and whether the page is id-for-id the page the
/// semi-join shape returns — the claim the whole rule rests on, checked at 100 000 items
/// instead of argued.
fn shipped_row(conn: &Connection, label: &str, text: &str) {
    let parsed = query::parse(text, Scope::Media)
        .unwrap_or_else(|e| panic!("{text:?} must parse: {}", e.message));
    let stats = db::VaultStats::new(conn);
    let shaped = parsed.plan_with(&stats);
    let plain = parsed.plan();
    let shaped_ids = db::page_items(conn, Scope::Media, &shaped, PAGE, None).expect("shaped page");
    let plain_ids = db::page_items(conn, Scope::Media, &plain, PAGE, None).expect("plain page");
    let ids = |p: &Vec<db::ItemSummary>| p.iter().map(|i| i.id.clone()).collect::<Vec<_>>();
    let same = ids(&shaped_ids) == ids(&plain_ids);
    let shaped_t = timed(|| {
        db::page_items(conn, Scope::Media, &shaped, PAGE, None)
            .expect("shaped page")
            .len()
    });
    let plain_t = timed(|| {
        db::page_items(conn, Scope::Media, &plain, PAGE, None)
            .expect("plain page")
            .len()
    });
    // The shape print explains the id-only form of the statement, for the reason
    // `driving_step` states: the thumbnail `EXISTS` is the same in both shapes.
    let explained = format!(
        "SELECT items.id FROM items{}{ORDER} LIMIT ?",
        db::planned_where(Scope::Media, &shaped)
    );
    let mut bound = shaped.bind();
    let limit = PAGE;
    bound.push(&limit as &dyn rusqlite::ToSql);
    println!(
        "\n  {label:<18} {text}\n    {} | {} rows, {} ms p50 / {} ms p95 as shaped, {} ms p50 / {} ms p95 as semi-join | {}",
        shaped
            .shapes
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .join(", "),
        shaped_ids.len(),
        shaped_t.0,
        shaped_t.1,
        plain_t.0,
        plain_t.1,
        driving_step(conn, &explained, &bound),
    );
    println!(
        "    same rows as the semi-join page: {}",
        if same {
            "yes"
        } else {
            "NO — the rule changed the answer"
        }
    );
    println!("    plan: {}", full_plan(conn, &explained, &bound));
}

/// Every line the planner gives for one statement, in one string. The shape print above
/// names the step that reaches `items`; this is the whole plan, so a later regression can
/// be read out of the log instead of re-created from a changed number.
fn full_plan(conn: &Connection, sql: &str, params: &[&dyn rusqlite::ToSql]) -> String {
    let mut stmt = conn
        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
        .expect("explain prepares");
    let rows = stmt
        .query_map(params, |r| r.get::<_, String>(3))
        .expect("explain runs");
    rows.flatten()
        .map(|d| d.trim().to_string())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// #95: the typed prefix moved **inside** the SQL, because the old suggester took the
/// twelve most common tags and filtered the typing through them in memory — so a tag
/// outside those twelve could never be offered, however exactly it was typed. The
/// keystroke is what pays for the fix, so both forms are timed here and SQLite's plan for
/// the shipping statement is printed rather than inferred. `db::tag_read` is the builder
/// production prepares, not a copy of it, which is what makes the plan lines honest.
fn suggest_costs(conn: &Connection) -> rusqlite::Result<()> {
    // Five reps, because one of these queries is measured in minutes. A single run over
    // `SLOW_RUN_MS` is named as one run in its own line rather than repeated five times, so the
    // log says what it counted instead of trading honesty for wall time.
    const REPS: usize = 5;
    const SLOW_RUN_MS: u128 = 5_000;
    let tag_rows: i64 = conn.query_row("SELECT COUNT(*) FROM item_tags", [], |r| r.get(0))?;
    let tag_words: i64 = conn.query_row("SELECT COUNT(*) FROM tags", [], |r| r.get(0))?;
    println!("\n#95 the typed prefix read - 12 rows over {tag_words} tags, {tag_rows} tag links");
    println!("  (milliseconds; the last column names how many runs that line counted)");
    println!("  box typing              rows       p50   slowest   on top of");
    // The two bases a keystroke really runs on: an empty box, and a query already typed,
    // because a candidate's count is measured on the query minus the token being typed.
    for (label, base) in [
        ("empty box", query::Plan::default()),
        (
            "big_breasts",
            query::parse("big_breasts", Scope::Media)
                .expect("fixture query")
                .plan(),
        ),
    ] {
        // `big` is a word the fixture holds, `fem` is one its folds do not start with
        // (the `female:` spelling folds away), `fixture_tag_0` names a tenth of the tag
        // pool, `fixture_tag_0000` ten tags — the pair is what shows whether a keystroke
        // costs what it considers or something else — `fixture_tag_00012` one tag, `zzz`
        // nothing at all.
        for prefix in [
            "big",
            "fem",
            "female:big",
            "fixture_tag_0",
            "fixture_tag_0000",
            "fixture_tag_00012",
            "zzz",
        ] {
            let rows = db::tags_matching_prefix(conn, Scope::Media, &base, prefix, 12)?;
            // One run first: a keystroke that takes minutes gets its single measurement named
            // as one run instead of five of them, because five is an afternoon and a quiet
            // number is a lie either way.
            let started = Instant::now();
            std::hint::black_box(
                db::tags_matching_prefix(conn, Scope::Media, &base, prefix, 12)
                    .expect("prefix read"),
            );
            let single = started.elapsed().as_millis();
            let (fast, slow, runs) = if single < SLOW_RUN_MS {
                let c = timed_n(REPS, || {
                    db::tags_matching_prefix(conn, Scope::Media, &base, prefix, 12)
                        .expect("prefix read")
                });
                (c.0, c.1, REPS)
            } else {
                (single, single, 1)
            };
            println!(
                "  {prefix:<22} {:>5} {:>8} ms {:>8} ms   {label}  {runs} run{s}",
                rows.len(),
                fast,
                slow,
                s = if runs == 1 { "" } else { "s" },
                label = label,
            );
            {
                // #100: the plan and the family count are printed for **both** bases, not only
                // the empty box. The number the card quotes (9.9 s) is the dense base's read, and
                // a reader of the log should be able to see the plan behind it rather than infer
                // one from a timing.
                let read = db::tag_read(Scope::Media, &base, Some(prefix), 12);
                explain_shape(
                    conn,
                    &format!("{prefix} on {label}"),
                    &read.sql,
                    &read.params,
                );
                // How many families the typed prefix reaches, counted with the **same**
                // pattern the read builds, and how many of them the cap lets it rank. The
                // cost of a keystroke is proportional to the second number, so a reader of
                // this log can tell what the cap gave up.
                let pattern = db::like_prefix(prefix);
                let reached: i64 = conn
                    .query_row(
                        "SELECT COUNT(DISTINCT fold) FROM tags \
                         WHERE fold LIKE ?1 ESCAPE '\\' OR name LIKE ?1 ESCAPE '\\'",
                        rusqlite::params![pattern],
                        |r| r.get(0),
                    )
                    .expect("family count");
                if prefix.contains(':') {
                    println!(
                        "  {prefix:<22} reaches {reached} distinct folds on {label}; the colon arm \
                         groups by spelling, so no family cap applies"
                    );
                } else {
                    println!(
                        "  {prefix:<22} reaches {reached} fold families on {label}; the cap ranks \
                         the first {}",
                        reached.min(db::SUGGEST_FAMILY_CAP)
                    );
                }
            }
        }
    }
    // #100's first shape: the box holds nothing but `-`. The parser lets that token through
    // (`completable`) and its value comes out **empty**, so this is the read the app really
    // makes — `suggest` hands `tags_matching_prefix` the token's value, and `tag_read` drops an
    // empty prefix. No `LIKE` belongs in the statement then, so it groups the whole result to
    // choose its twelve: that is #89's "every candidate on offer", priced.
    println!("  the lone -               rows       p50   slowest   on");
    for (label, base) in [
        ("empty box", query::Plan::default()),
        (
            "big_breasts",
            query::parse("big_breasts", Scope::Media)
                .expect("fixture query")
                .plan(),
        ),
    ] {
        let rows = db::tags_matching_prefix(conn, Scope::Media, &base, "", 12)?;
        let started = Instant::now();
        std::hint::black_box(
            db::tags_matching_prefix(conn, Scope::Media, &base, "", 12).expect("lone dash read"),
        );
        let single = started.elapsed().as_millis();
        let (fast, slow, runs) = if single < SLOW_RUN_MS {
            let c = timed_n(REPS, || {
                db::tags_matching_prefix(conn, Scope::Media, &base, "", 12).expect("lone dash read")
            });
            (c.0, c.1, REPS)
        } else {
            (single, single, 1)
        };
        println!(
            "  {:<22} {:>5} {:>8} ms {:>8} ms   {label}  {runs} run{s}",
            "- (empty value)",
            rows.len(),
            fast,
            slow,
            s = if runs == 1 { "" } else { "s" },
            label = label,
        );
        let read = db::tag_read(Scope::Media, &base, Some(""), 12);
        explain_shape(conn, &format!("- on {label}"), &read.sql, &read.params);
    }
    // What every keystroke used to pay for before it filtered anything: the same
    // statement with no prefix, which groups the whole result to choose its twelve. Both
    // bases, because the old read ran on the query that was already typed — without the
    // dense line there is no apples-to-apples before-and-after for the worst case above.
    for (label, base) in [
        ("empty box", query::Plan::default()),
        (
            "big_breasts",
            query::parse("big_breasts", Scope::Media)
                .expect("fixture query")
                .plan(),
        ),
    ] {
        let pool = db::top_tags_matching(conn, Scope::Media, &base, 12)?;
        let started = Instant::now();
        std::hint::black_box(
            db::top_tags_matching(conn, Scope::Media, &base, 12).expect("pool read"),
        );
        let single = started.elapsed().as_millis();
        let (fast, slow, runs) = if single < SLOW_RUN_MS {
            let c = timed_n(REPS, || {
                db::top_tags_matching(conn, Scope::Media, &base, 12).expect("pool read")
            });
            (c.0, c.1, REPS)
        } else {
            (single, single, 1)
        };
        println!(
            "  {:<22} {:>5} {:>8} ms {:>8} ms   the pool the in-memory filter chose from, \
             {label}  {runs} run{s}",
            "no typing yet",
            pool.len(),
            fast,
            slow,
            s = if runs == 1 { "" } else { "s" },
        );
        if label == "empty box" {
            let read = db::tag_read(Scope::Media, &base, None, 12);
            explain_shape(conn, "no prefix", &read.sql, &read.params);
        }
    }
    // The field read rides on the same keystroke and touches only the tag table, so its
    // cost is the tag table's: no items, no count, no index to ride on (item 62).
    println!("  field prefix           words       p50   slowest   on");
    for prefix in ["f", "fixture_tag_0", "zzz"] {
        let words = db::fields_matching_prefix(conn, prefix, 12)?;
        let cost = timed_n(REPS, || {
            db::fields_matching_prefix(conn, prefix, 12).expect("field read")
        });
        println!(
            "  {prefix:<22} {:>5} {:>8} ms {:>8} ms   tags table only  {REPS} runs",
            words.len(),
            cost.0,
            cost.1
        );
    }
    Ok(())
}
/// Times one closure `REPS` times and returns (p50, p95) in milliseconds. The
/// closure returns a value on purpose: a statement whose rows are never drained
/// measures a half-finished query, which is the mistake this file exists to avoid.
fn timed<T>(f: impl Fn() -> T) -> (u128, u128) {
    timed_n(REPS, f)
}

/// The same at a named rep count, for a section whose queries are minutes rather than
/// milliseconds. Whatever the count is, the section that prints it names it.
fn timed_n<T>(reps: usize, f: impl Fn() -> T) -> (u128, u128) {
    let mut times: Vec<u128> = Vec::with_capacity(reps);
    for _ in 0..reps {
        let started = Instant::now();
        std::hint::black_box(f());
        times.push(started.elapsed().as_millis());
    }
    times.sort_unstable();
    let pct = |q: f64| times[((times.len() as f64 * q) as usize).min(times.len() - 1)];
    (pct(0.5), pct(0.95))
}

/// Prints SQLite's chosen plan, so a scan is visible in the log rather than
/// inferred from a number.
fn explain(conn: &Connection, text: &str) {
    let plan = query::parse(text, Scope::Media).expect("parses").plan();
    let sql = format!(
        "EXPLAIN QUERY PLAN SELECT items.id FROM items{}",
        db::planned_where(Scope::Media, &plan)
    );
    let params: Vec<&dyn rusqlite::ToSql> = plan.bind();
    let mut stmt = conn.prepare(&sql).expect("explain prepares");
    let rows = stmt
        .query_map(params.as_slice(), |r| r.get::<_, String>(3))
        .expect("explain runs");
    for row in rows.flatten() {
        println!("  {text:<24} {row}");
    }
}

/// The fixture itself: everything synthetic, everything in one transaction.
fn seed(conn: &Connection) -> rusqlite::Result<()> {
    let tx = conn.unchecked_transaction()?;
    let tags = (0..TAG_POOL)
        .map(|i| format!("fixture_tag_{i:05}"))
        .collect::<Vec<String>>();
    {
        // `fold` is written by the schema's own helper, so the probe measures the
        // index the real library has, not one the fixture invented.
        let mut stmt = tx.prepare(
            "INSERT INTO tags (name, type_id, site, ns, fold) VALUES (?1, 3, 'fixture', ?2, ?3)",
        )?;
        for name in &tags {
            let (ns, fold) = db::tag_ns_fold(name);
            stmt.execute(rusqlite::params![name, ns, fold])?;
        }
    }
    // Names the worked examples actually ask for, so the timed queries are not all
    // guaranteed misses. Deliberately **dense** - the three named tags land in
    // three of every item's ten slots, so `big_breasts` selects most of the
    // library. A rare tag is cheap to time; a tag that matches 70 000 items and
    // still has to sort its way to `LIMIT 300` is the case worth measuring.
    for name in ["big_breasts", "female:big_breasts", "anal", "renpy"] {
        let (ns, fold) = db::tag_ns_fold(name);
        tx.execute(
            "INSERT OR IGNORE INTO tags (name, type_id, site, ns, fold) VALUES (?1, 3, 'fixture', ?2, ?3)",
            rusqlite::params![name, ns, fold],
        )?;
    }
    // The `extension` tags #77 will start writing in stage S4/S7. Nothing writes
    // them today - that is the backfill gap the review named - so the probe seeds
    // them deliberately: otherwise `ext:` and `type:video`'s extension arm measure
    // an empty index instead of the predicate.
    for name in ["png", "jpg", "gif", "mp4", "webm"] {
        let (ns, fold) = db::tag_ns_fold(name);
        tx.execute(
            "INSERT OR IGNORE INTO tags (name, type_id, site, ns, fold) VALUES (?1, 4, '', ?2, ?3)",
            rusqlite::params![name, ns, fold],
        )?;
    }
    let extra_tag_ids: Vec<i64> = tx
        .prepare("SELECT id FROM tags WHERE name LIKE 'fixture_tag_%' ORDER BY id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<i64>, _>>()?;
    let named: Vec<i64> = tx
        .prepare(
            "SELECT id FROM tags WHERE type_id = 3 AND name NOT LIKE 'fixture_tag_%' ORDER BY id",
        )?
        .query_map([], |r| r.get(0))?
        .collect::<Result<Vec<i64>, _>>()?;
    let ext_ids: Vec<(String, i64)> = tx
        .prepare("SELECT name, id FROM tags WHERE type_id = 4 ORDER BY id")?
        .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
        .collect::<Result<Vec<(String, i64)>, _>>()?;

    // The slugs the fixture writes. `local` is the disk copy (invariant 10: the
    // site vocabulary is code-owned), the rest stand in for whatever galleries a
    // real vault happens to hold.
    const REMOTE: [&str; 4] = ["ehentai", "gelbooru", "rule34", "f95"];
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
    {
        let mut items = tx.prepare(
            "INSERT INTO items (id, kind, title, original_title, circle, status, dnf,
                                rating, notes, version, created_at, updated_at)
             VALUES (?1, ?2, ?3, NULL, ?4, ?5, 0, ?6, '', NULL, ?7, ?8)",
        )?;
        // A `local` source carries the facts of a file the vault did not store, so
        // the probe seeds them the way #77's probe will: 70 % measured, 30 % NULL,
        // which is the half of invariant 27 the `size>`/`width>`/`length>`
        // predicates have to respect for a disk or link item too.
        let mut sources = tx.prepare(
            "INSERT OR IGNORE INTO sources (item_id, site, url, source_id, fetched_at,
                                            bytes, duration_ms, width, height, probed_at)
             VALUES (?1, ?2, ?3, NULL, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?;
        let mut media = tx.prepare(
            "INSERT INTO media (item_id, kind, hash, mime, width, height, data,
                                bytes, duration_ms, animated, probed_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, x'89504e470d0a1a0a', ?7, ?8, ?9, ?10)",
        )?;
        let mut item_tags =
            tx.prepare("INSERT OR IGNORE INTO item_tags (item_id, tag_id) VALUES (?1, ?2)")?;
        for n in 0..ITEMS {
            let id = format!("s-{n:06}");
            let kind = match n % 5 {
                0..=2 => "gallery",
                3 => "post",
                _ => "game",
            };
            let title = if n % 97 == 0 {
                format!("Summer Witch fixture {n}")
            } else {
                format!("Fixture item {n}")
            };
            let circle = if n % 11 == 0 { Some("Red Sun") } else { None };
            let status = ["seen", "tracking", "wishlist", "downloaded", "played"][(n % 5) as usize];
            let rating: Option<i64> = if n % 3 == 0 { Some(1 + n % 5) } else { None };
            // Four years of stamps, so `added:` windows select a real slice.
            let created = 1_600_000_000 + n * 1_300 % 130_000_000;
            let created_at = created.to_string();
            let updated_at = (created + 60).to_string();
            items.execute(rusqlite::params![
                id, kind, title, circle, status, rating, created_at, updated_at
            ])?;
            // Storage shapes are mixed so every `stored:` value selects a slice of
            // the fixture rather than an empty set: a fifth are folder imports
            // whose only source is the disk copy (the old local-only queue), a
            // tenth were scraped *and* kept, and the rest are links. 70 % of those
            // sources have been probed, and the other 30 % are the NULL that a
            // `size>`/`width>`/`length>` must never match (invariant 27).
            let local_only = n % 5 == 1;
            let also_local = !local_only && n % 10 == 3;
            // `shape` is what the media facts and the extension are derived from,
            // and 24 cases is wide enough that no other rule in this fixture lands
            // on the same residue. An earlier version wrote video as `n % 20` and
            // animation as `n % 40`, which quietly made every animated item a
            // video, so `type:gif` timed an empty set - a timing table of empty
            // sets is the trap this whole file is here to avoid.
            let shape = (n % 24) as usize;
            let vaulted = n % 2 == 0;
            let is_video = vaulted && matches!(shape, 4 | 8 | 12);
            let is_animated = vaulted && !is_video && matches!(shape, 2 | 14);
            let source_facts = if n % 10 < 7 {
                (
                    Some(40_000 + (n * 104_729) % 1_500_000_000),
                    Some(1_000 + n * 37 % 600_000),
                    Some(200 + n % 3_000),
                    Some(200 + n % 2_000),
                    Some(updated_at.as_str()),
                )
            } else {
                (None, None, None, None, None)
            };
            let (sbytes, sdur, sw, sh, sprobe) = source_facts;
            if local_only || also_local {
                let url = format!("file:///D:/fixture/{id}.png");
                sources.execute(rusqlite::params![
                    id, "local", url, updated_at, sbytes, sdur, sw, sh, sprobe
                ])?;
            }
            if !local_only {
                // The remote slug moves on two different residues, so the untagged
                // fifth and the vaulted half are not all on one site.
                let site = REMOTE[(n / 3 + n / 7) as usize % REMOTE.len()];
                let url = format!("https://fixture.example/{site}/{id}");
                sources.execute(rusqlite::params![
                    id, site, url, updated_at, sbytes, sdur, sw, sh, sprobe
                ])?;
            }
            // What the file calls itself, derived the way #77's writer will derive
            // it: from the stored container for a vaulted item, from the URL for a
            // link or a disk file. Five in six items know; the rest are the pre-v10
            // rows whose extension nobody wrote, which is the backfill gap #77 has
            // to close before `ext:` means what it says.
            let ext = if vaulted {
                if is_video {
                    if shape == 4 {
                        "webm"
                    } else {
                        "mp4"
                    }
                } else if is_animated {
                    "gif"
                } else if shape.is_multiple_of(2) {
                    "png"
                } else {
                    "jpg"
                }
            } else {
                match shape {
                    0..=11 => "jpg",
                    12..=17 => "mp4",
                    _ => "png",
                }
            };
            // Half the items are vaulted; 70 % of those have been probed, and the
            // rest are the honest NULL the grammar must never match.
            if vaulted {
                let probed = (n / 2) % 10 < 7;
                // A vaulted video is its own media row, and its `animated` stays
                // NULL: the picture probe cannot answer that about a container,
                // and inventing 0 would make `-type:gif` a lie (invariant 27).
                let (w, h): (Option<i64>, Option<i64>) = if probed {
                    (Some(200 + n % 3_000), Some(200 + n % 2_000))
                } else {
                    (None, None)
                };
                let animated: Option<i64> = if probed && !is_video {
                    Some(is_animated as i64)
                } else {
                    None
                };
                let duration: Option<i64> = if probed && is_video {
                    Some(1_000 + n * 37 % 300_000)
                } else {
                    None
                };
                // Up to ~1.5 GB, so `size>100mb` and `-size>1gb` each select a real
                // slice instead of all of nothing.
                let bytes = 40_000 + (n * 7_919) % 1_500_000_000;
                let mime = if is_video {
                    format!("video/{ext}")
                } else {
                    "image/png".to_string()
                };
                media.execute(rusqlite::params![
                    id,
                    if is_video { "video" } else { "full" },
                    format!("fixture-hash-{n}"),
                    mime,
                    w,
                    h,
                    bytes,
                    duration,
                    animated,
                    if probed {
                        Some(updated_at.as_str())
                    } else {
                        None
                    }
                ])?;
                if n % 3 == 0 {
                    media.execute(rusqlite::params![
                        id,
                        "thumb",
                        format!("fixture-thumb-{n}"),
                        "image/webp",
                        Some(360),
                        Some(360),
                        4_096_i64,
                        None::<i64>,
                        None::<i64>,
                        Some(updated_at.as_str())
                    ])?;
                }
            }
            // 10 tags each. A Zipf-ish draw: the named tags land on a few thousand
            // items each, the pool tags are spread thin, which is what a real
            // library looks like and what makes a tag query's cost honest. One in
            // twelve carries none at all, because that is the population the
            // `-has:tags` rail and the old `no_tags` badge exist for.
            if n % 12 != 5 {
                for k in 0..TAGS_PER_ITEM {
                    let pick = rng.next();
                    let tag_id = if k < 3 {
                        named[(pick as usize) % named.len()]
                    } else {
                        extra_tag_ids[(pick as usize) % extra_tag_ids.len()]
                    };
                    item_tags.execute(rusqlite::params![id, tag_id])?;
                }
            }
            // Five in six items know their own extension, which is what #77's
            // writer will produce; the rest are the pre-v10 rows nobody backfilled
            // yet, and `ext:` must not match those. One tag per item, as
            // `db::set_item_extension_tag` writes it - so a conjunction like
            // `ext:gif ext:mp4` selects nothing by construction, and the timing
            // line says so rather than hiding it.
            if n % 12 != 5 && !rng.next().is_multiple_of(6) {
                if let Some((_, tag_id)) = ext_ids.iter().find(|(name, _)| name == ext) {
                    item_tags.execute(rusqlite::params![id, tag_id])?;
                }
            }
        }
    }
    tx.commit()
}

/// A deterministic xorshift: the fixture has to be reproducible, and a random
/// one makes a timing difference impossible to tell apart from luck.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

fn date_stamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Days since the epoch, rendered as YYYYMMDD, so the log file name reads as a
    // date without pulling in a date crate.
    let days = (secs / 86_400) as i64;
    let (y, m, d) = civil_from_days(days);
    format!("{y:04}{m:02}{d:02}")
}

fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
