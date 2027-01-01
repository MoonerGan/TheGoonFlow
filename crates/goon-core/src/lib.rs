//! Domain model + storage schema for The Goon Flow.

pub mod db;
/// #78 / #76 stage S7: container readers — what a file's own atoms say about its
/// length, duration and original pixels, with no decoder involved.
pub mod facts;
pub mod media;
pub mod model;
pub mod query;

/// The repository's own privacy audit. Test-only: it exists to be run, not to
/// ship, and it is here rather than in a script because the suite is the one
/// place every change is guaranteed to pass through.
#[cfg(test)]
mod audit;

/// Storage schema version, tracked in `meta.schema_version`.
///
/// 18 (#75) added `media.path` — the name a file-class row's bytes are filed under inside
/// the folder the user picked, NULL for a vault row, whose `data` still holds the bytes;
/// 17 (#125) added `items.last_launched` — the whole second this app last spawned a game,
/// NULL until it does — which is what the games grid now orders itself by;
/// 16 (#109) added `items.fact_tags` — the kept tag count `sort:tags` orders by — with the
/// `fact_tags_*` triggers and the two indexes for that order; 15 (#107) re-derived
/// `items.fact_source` as the item's first non-empty source URL and rebuilt the fact-key
/// triggers to match; 14 (#106) padded every stamp to
/// `seconds.microseconds`; 13 (#97) added the fact-order indexes; 12 (#97) stored the four
/// sort keys as columns on `items`; 11 (#76 stage S7 / #78) adds the two probe-note columns
/// and the "still waiting to be measured" partial indexes; 10 (#76 stage S1) is the
/// tag-provenance and media-facts rebuild.
pub const SCHEMA_VERSION: i64 = 19;

/// True when a game's self-reported title identifies the *tool* rather than the
/// game. Repack installers and RPG Maker / NW.js projects ship placeholder
/// `gameTitle` / `name` values (`mmnz-game`, `game`, `sample`, `untitled`,
/// `new folder`) and the importer would otherwise use them as the library title —
/// which then pairs every game from that tool as a duplicate (#47) and makes the
/// library unreadable. Callers fall back to the folder/archive name instead.
pub fn title_is_placeholder(title: &str) -> bool {
    const NOISE: [&str; 10] = [
        "game", "games", "demo", "sample", "test", "untitled", "data", "folder", "new", "maker",
    ];
    let words: Vec<String> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase())
        .collect();
    if words.is_empty() {
        return true;
    }
    // "game", "demo test", "new folder" …
    if words.iter().all(|w| NOISE.contains(&w.as_str())) {
        return true;
    }
    // "<slug>-game" / "<slug> game" is the RPG Maker placeholder shape
    // (mmnz-game), where <slug> is the installer's own tag.
    words.len() == 2 && words[1] == "game"
}

#[cfg(test)]
mod tests {
    use super::title_is_placeholder;

    #[test]
    fn tool_placeholders_are_recognised() {
        for t in [
            "mmnz-game",
            "MMNZ GAME",
            "game",
            "Game",
            "demo",
            "sample",
            "untitled",
            "new folder",
            "sample game",
            "",
            "   ",
            "_maker",
        ] {
            assert!(title_is_placeholder(t), "{t:?} should be refused");
        }
    }

    #[test]
    fn real_titles_survive() {
        for t in [
            "Summer Witch",
            "Summer Witch [v0.12] [renpy]",
            "Pumpkin Days",
            "Kana Game 2",
            "Himehib! Hyper",
            "NEOGAMES", // one word, not the "<slug> game" shape
        ] {
            assert!(!title_is_placeholder(t), "{t:?} must stay a title");
        }
    }
}
