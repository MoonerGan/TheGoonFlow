<script lang="ts">
  // Games view: one grammar box in the sidebar drives the grid (#76), plus version,
  // updates, dupe pairing and online matches. Media concepts stay in the media view
  // (D14 is enforced in SQL, not here). Actions and select-all reach the whole match
  // set, not the loaded page.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    addSource,
    checkUpdates,
    clearItemSuggestions,
    deleteItems,
    dismissSuggestion,
    factsStatus,
    filterSuggest,
    findMatches,
    getKindStats,
    getThumbs,
    importGameExe,
    importGameFolder,
    importGameZip,
    listMatchSuggestions,
    listUpdates,
    measureFiles,
    mergeItems,
    dismissPair,
    pairingSuggestions,
    reEnrichItem,
    reEnrichItems,
    searchItemIds,
    searchItems,
    storeSelected,
    type AppStatus,
    type GameImportReport,
    type ItemSummary,
    type MatchSuggestion,
    type PageCursor,
    type PairSuggestion,
    type Suggestion,
    type UpdateRow,
  } from "../lib/api";
  import { bad, info, warn } from "../lib/toast.svelte";
  import { evictMedia } from "../lib/mediacache.svelte";
  import {
    answerJob,
    jobPhase,
    jobRunning,
    jobState,
    jobStopping,
    noteJobStart,
    onActivityChange,
    STORE_PHASE_EXAMINING,
  } from "../lib/activity.svelte";
  import ConfirmDialog from "../components/ConfirmDialog.svelte";
  import ItemEditor from "../components/ItemEditor.svelte";
  import TileGrid from "../components/TileGrid.svelte";

  let { status }: { status: AppStatus } = $props();

  let items = $state<ItemSummary[]>([]);
  let thumbs = $state<Record<string, string>>({});
  let panel = $state<"library" | "updates" | "pairs" | "matches">("library");
  let updates = $state<UpdateRow[]>([]);
  let pairs = $state<PairSuggestion[]>([]);
  let checkingUpdates = $state(false);
  let matches = $state<MatchSuggestion[]>([]);
  let attaching = $state<string | null>(null);
  let selected = $state<ItemSummary | null>(null);

  // batch selection (#12)
  let selectMode = $state(false);
  let selectedIds = $state<Set<string>>(new Set());
  let confirmBatchDelete = $state(false);

  const importJob = $derived(jobState("games"));
  const updatesJob = $derived(jobState("updates"));
  const matchesJob = $derived(jobState("matches"));
  /** `cancelled` counts as running: the sweep is still reading files until its last
   *  batch notices Stop, so a second *Measure my files* is not on offer yet. */
  const factsJob = $derived(jobState("facts"));
  const measuring = $derived(factsJob === "running" || factsJob === "cancelled");
  /** #73 *Store selected*: the button reads whether a store job is **unfinished right
   *  now** (`jobRunning`/`jobStopping`), not what the last store row says — the backend
   *  keeps finished rows until an unrelated job prunes them, so reading a finished,
   *  cancelled run as busy would leave this button disabled and reading "Storing…" with
   *  nothing running (invariant 24). A stopped run re-arms it. The protection against a
   *  genuine second run is the backend's own: it refuses the same kind while one runs and
   *  says "a bulk store is already running — see the activity strip", which is what the
   *  *Measure my files* button relies on too (it has no `disabled` at all). */
  const storeRunning = $derived(jobRunning("store"));
  const storeStopping = $derived(jobStopping("store"));
  const updateCount = $derived(updates.length);

  // ---------- the query box (#76 stage S6) ----------
  // One text box is the source of truth; the chips are a *view* of it, so a chip click
  // edits the text rather than setting a second filter state (plan §5). The old view had
  // four of those parallel states — `filter`, `tagFilter`, `sourceFilter`, and the
  // `filtered` derived that applied one of them in the browser after fetching 300 rows.
  const PAGE = 300;
  let text = $state("");
  let committed = $state("");
  let queryError = $state<string | null>(null);
  let total = $state<number | null>(null);
  let needsFacts = $state(false);
  let shapes = $state<string[]>([]);
  let hasMore = $state(false);
  let libraryCount = $state(0);
  let suggest = $state<Suggestion[]>([]);
  // A dense tag page can outlive the keystroke that started it, so the response that is
  // applied has to be the one the current query asked for.
  let seq = 0;

  // The debounce is not decoration, and neither is the split: at 100k items the count is
  // a second statement over the whole result (46-151 ms measured), so a tick re-runs the
  // page and the total belongs to the query the user commits to with Enter or blur.
  let timer: ReturnType<typeof setTimeout> | undefined;
  function retype() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      const next = text.trim();
      if (next === committed) return;
      committed = next;
      // A typed query is about the grid, so the queue panels give way to it (#85).
      panel = "library";
      // The total is dropped the moment the query changes (inv 27).
      total = null;
      needsFacts = false;
      shapes = [];
      void runQuery(next === "");
    }, 300);
  }

  /** A query is one or more tokens separated by spaces; a quoted phrase ("summer witch",
   *  circle:"Red Garden") is a single token and stays quoted, or the chip row would write
   *  back something that no longer parses. */
  const TOKENS = /"[^"]*"|\S+/g;
  const tokens = (): string[] => text.match(TOKENS) ?? [];

  function rewrite(next: string) {
    text = next.replace(/\s+/g, " ").trim();
    retype();
  }

  function removeTerm(term: string) {
    const kept = tokens();
    const at = kept.indexOf(term);
    if (at < 0) return;
    kept.splice(at, 1);
    rewrite(kept.join(" "));
  }

  /** Two `status:` terms cannot both be true: `items.status` is one column, so
   *  `status:seen status:played` is an empty grid by construction, not a search that
   *  found nothing. `ext:` is not on this list — the games grammar refuses it as an
   *  unknown key — and stage S7 deleted it from the media view's list for the same
   *  reason the copy-paste was wrong there: an item is not limited to one `extension`
   *  tag. `stored:` is left alone because an item can be `stored:vault` *and*
   *  `stored:disk`. */
  const SINGLE_VALUED = ["status"];
  const conflict = $derived.by(() => {
    const byKey = new Map<string, string[]>();
    for (const raw of tokens()) {
      const negated = raw.startsWith("-");
      const tok = negated ? raw.slice(1) : raw;
      const m = /^([a-z]+):/.exec(tok);
      if (!m || negated) continue;
      if (!SINGLE_VALUED.includes(m[1])) continue;
      const seen = byKey.get(m[1]) ?? [];
      if (!seen.includes(tok)) seen.push(tok);
      byKey.set(m[1], seen);
    }
    for (const [key, terms] of byKey) {
      if (terms.length > 1) {
        return `${terms.join(" ")} cannot both be true — one ${key} value per item`;
      }
    }
    return null;
  });

  /** Where the last page stopped. The backend mints it from the row its page ended on
   *  (#90), so the view never has to know what the current order is: `sort:title` hands
   *  back a title, the default order hands back a stamp, and a cursor belonging to a
   *  different order answers page 1 — the grid starts over when the sort changes instead
   *  of skipping rows it cannot locate. */
  let nextCursor = $state<PageCursor | null>(null);
  const querying = $derived(text.trim() !== "");

  async function runQuery(withCount: boolean, append = false) {
    queryError = null;
    const mine = ++seq;
    try {
      const page = await searchItems(
        "games",
        committed || undefined,
        PAGE,
        append ? (nextCursor ?? undefined) : undefined,
        withCount,
      );
      if (mine !== seq) return;
      items = append ? [...items, ...page.items] : page.items;
      nextCursor = page.nextCursor;
      // A page never changes the query, so `withCount: false` answering `total: null`
      // must not wipe a total this query already paid for (invariant 27).
      if (page.total !== null) total = page.total;
      needsFacts = page.needsFacts;
      shapes = page.shapes;
      // When the total is known the count is the authority: offering *Load more* over a
      // result the count says is exhausted is a button that can only ever do nothing.
      hasMore = page.items.length === PAGE && (page.total === null || items.length < page.total);
      await loadThumbs();
    } catch (e) {
      if (mine !== seq) return;
      // A parse error is form state: inline under the box, un-dismissed, readable a
      // minute later while the box still holds the mistake (invariant 24). The grid goes
      // empty rather than keeping the last good page under a sentence that says the
      // query is broken.
      if (append) hasMore = false;
      else {
        items = [];
        total = null;
        needsFacts = false;
        shapes = [];
        hasMore = false;
        nextCursor = null;
      }
      queryError = String(e);
    }
  }

  /** Enter (or leaving the box): the query is settled, so this is where the total is
   *  paid for. */
  function commitQuery() {
    clearTimeout(timer);
    committed = text.trim();
    void runQuery(true);
  }

  function loadMore() {
    if (hasMore) void runQuery(false, true);
  }

  function backToStart() {
    // The same query, only page 1 again, so the total is already paid for.
    void runQuery(total === null);
  }

  /** The autocomplete reads the box as the parser does: the query minus the token under
   *  the caret, and that token. This is where the old rail counts live now — the five
   *  pipeline stages included, each counted over the query minus the token being typed. */
  let suggestSeq = 0;
  async function suggestFor(value: string) {
    const mine = ++suggestSeq;
    try {
      const at = value.lastIndexOf(" ");
      const tail = value.slice(at + 1);
      if (!tail || tail.includes('"')) {
        suggest = [];
        return;
      }
      const rows = await filterSuggest("games", value);
      if (mine !== suggestSeq) return; // the box moved while the call was in flight
      suggest = rows;
    } catch {
      if (mine === suggestSeq) suggest = [];
    }
  }

  function acceptSuggestion(s: Suggestion) {
    const at = text.lastIndexOf(" ");
    text = `${text.slice(0, at + 1)}${s.token} `;
    suggest = [];
    retype();
  }

  async function loadThumbs() {
    const want = items.filter((i) => i.hasThumb && !thumbs[i.id]).map((i) => i.id);
    if (want.length === 0) return;
    try {
      const t = await getThumbs(want);
      thumbs = {
        ...thumbs,
        ...Object.fromEntries(t.map((x) => [x.id, `data:${x.mime};base64,${x.data}`])),
      };
    } catch {
      // A tile is decoration; the grid and its counts stand without it.
    }
  }

  /** The `M` in "N matches · M in the library". */
  async function loadLibraryCount() {
    try {
      const kinds = Object.fromEntries(await getKindStats());
      libraryCount = kinds["game"] ?? 0;
    } catch (e) {
      bad(`games could not be counted: ${e}`);
    }
  }

  /** The full read: page + total, the library count, the update list. Called on mount
   *  and whenever a job moves. */
  async function load() {
    committed = text.trim();
    await runQuery(true);
    await loadLibraryCount();
    try {
      updates = await listUpdates(100);
    } catch (e) {
      bad(`updates could not be read: ${e}`);
    }
  }

  // re-read whenever job state moves, so cards (and their covers) arrive one by one
  onMount(() => {
    void load();
    return onActivityChange(() => void load());
  });

  /** *Measure my files* (#76 stage S7): one click, one facts job — the same job the
   *  media view starts, because it is one sweep of the whole library, not one per
   *  view. A second concurrent click is answered by the command's "already running"
   *  sentence, and when the job ends the activity subscription above re-runs this
   *  view's query, so `needsFacts` is read from the vault again. */
  async function measureFilesNow() {
    try {
      // The strip must be looking while the job starts, or its Stop control never shows.
      noteJobStart("facts");
      await measureFiles();
      // The one thing the job cannot tell from inside: whether any row is left
      // un-asked. Its own numbers are on the toast the strip raises when it ends.
      const after = await factsStatus().catch(() => null);
      if (after?.pending) warn("rows still waiting");
      // Re-read now instead of waiting a poll: a small vault finishes between two.
      void load();
    } catch (e) {
      bad(`measure failed: ${e}`);
    }
  }

  function toggleSelect(item: ItemSummary) {
    const next = new Set(selectedIds);
    if (next.has(item.id)) next.delete(item.id);
    else next.add(item.id);
    selectedIds = next;
  }

  /** Select-all means the whole match set, not the 300 rows on screen: the grid is a
   *  query now, so the bulk actions have to reach everything the predicate matches. */
  async function selectAllMatches() {
    try {
      const ids = await searchItemIds("games", committed || undefined);
      selectedIds = new Set(ids);
    } catch (e) {
      bad(`select all failed: ${e}`);
    }
  }

  function gamesReport(r: GameImportReport): void {
    // One line, its counts behind the click (#88); the per-folder failures are detail
    // too, each in the scanner's own words.
    answerJob(
      "games",
      `games: ${r.imported} imported (${r.withThumb} with cover)` +
        (r.skipped ? `, ${r.skipped} already in vault` : "") +
        (r.stopped ? ", stopped early" : ""),
      r.failures,
      r.failures.length ? "bad" : "info",
      r.stopped,
    );
  }

  async function pickAndImport(
    opts: Parameters<typeof open>[0],
    run: (path: string) => Promise<GameImportReport>,
    failLabel: string,
  ) {
    const path = await open(opts);
    if (typeof path !== "string") return;
    // One job of kind `games` either way (folder, zip or exe), and this view answers it (#88).
    noteJobStart("games", true);
    try {
      gamesReport(await run(path));
      await load();
    } catch (e) {
      bad(`${failLabel}: ${e}`);
    }
  }

  const doImportGames = () =>
    pickAndImport(
      { directory: true, title: "Folder containing your games" },
      importGameFolder,
      "game import failed",
    );

  const doImportZip = () =>
    pickAndImport(
      { title: "Zipped game (repack .zip)", filters: [{ name: "Zip archive", extensions: ["zip"] }] },
      importGameZip,
      "zip import failed",
    );

  const doImportExe = () =>
    pickAndImport(
      { title: "The game's .exe", filters: [{ name: "Windows program", extensions: ["exe"] }] },
      importGameExe,
      "game import failed",
    );

  async function doCheckUpdates() {
    if (checkingUpdates) return;
    checkingUpdates = true;
    // The rate limits and the cookie this run respects are the button's own tooltip, and the
    // strip already says it is running: a toast saying both is a second message about one
    // action (#88).
    noteJobStart("updates", true);
    try {
      const r = await checkUpdates();
      // The count is the line; which games changed is the list behind the click, because a run
      // that found six updates does not get six sentences on screen.
      answerJob(
        "updates",
        `checked ${r.checked} source links` +
          (r.updated ? ` → ${r.updated} updated` : " → nothing new") +
          (r.failures ? ` (${r.failures} could not be reached)` : "") +
          (r.stopped ? " (stopped)" : ""),
        r.updatedTitles.map((t) => `updated: ${t}`),
        r.failures || r.stopped ? "warn" : "info",
        r.stopped,
      );
      await load();
    } catch (e) {
      bad(`update check failed: ${e}`);
    } finally {
      checkingUpdates = false;
    }
  }

  function openPairs() {
    panel = "pairs";
    pairingSuggestions("game")
      .then((p) => (pairs = p))
      .catch((e) => bad(String(e)));
  }

  async function doMerge(s: PairSuggestion, keep: "a" | "b") {
    try {
      await mergeItems(keep === "a" ? s.aId : s.bId, keep === "a" ? s.bId : s.aId);
      pairs = await pairingSuggestions();
      info(`merged into "${keep === "a" ? s.aTitle : s.bTitle}"`);
      await load();
    } catch (e) {
      bad(`merge failed: ${e}`);
    }
  }

  async function doKeepBoth(p: PairSuggestion) {
    try {
      await dismissPair(p.aId, p.bId);
      pairs = await pairingSuggestions("game");
      info("kept both — this pair will not be suggested again");
    } catch (e) {
      bad(`could not dismiss: ${e}`);
    }
  }

  let refetching = $state(false);
  async function doBatchRefetch() {
    const ids = [...selectedIds];
    if (ids.length === 0 || refetching) return;
    refetching = true;
    noteJobStart("enrich", true);
    try {
      const r = await reEnrichItems(ids);
      answerJob(
        "enrich",
        `re-fetched ${r.items}: ${r.enriched} of ${r.sources} sources gave something` +
          (r.failed ? `, ${r.failed} failed` : "") +
          (r.stopped ? ", stopped early" : ""),
        [],
        r.failed || r.stopped ? "warn" : "info",
        r.stopped,
      );
      await load();
    } catch (e) {
      bad(`re-fetch failed: ${e}`);
    } finally {
      refetching = false;
    }
  }

  // #73 *Store selected*: one cancellable job over the whole match set — Select all
  // fills `selectedIds` from `searchItemIds`, not just the loaded page. The run's long
  // answer (skips, half-stored items) is the detail behind one toast line (#88).
  let storing = $state(false);
  // "A store is happening in front of me": my own invoke has not returned, or the strip
  // still holds an **unfinished** store job. A finished one re-arms this, on purpose.
  const storeBusy = $derived(storing || storeRunning);
  /** The examination is the first and long phase (tens of seconds over a 100 000-row
   *  selection, TESTING item 54) and asks for no bytes, so the button names the
   *  backend's own phase instead of claiming work that has not started. (#73) */
  const storeExamining = $derived(storeBusy && jobPhase("store") === STORE_PHASE_EXAMINING);
  async function doBatchStore() {
    const ids = [...selectedIds];
    if (ids.length === 0 || storeBusy) return;
    storing = true;
    // The strip stays out of this one: this command returns the run's sentence, so the
    // answer is printed here once, short, with the sentence and the per-item lines behind
    // the click (#88).
    noteJobStart("store", true);
    try {
      const r = await storeSelected(ids);
      const detail = [
        ...r.details.map((f) => `${f.title || f.id} — ${f.reason}`),
        ...r.notes.map((n) => `${n.title || n.id} — ${n.note}`),
      ];
      if (r.detailsTruncated || r.notesTruncated)
        detail.push("list capped; the count is the full set");
      // the report's own `stopped`, not the strip's idea of it (#88)
      answerJob(
        "store",
        r.summary,
        detail,
        r.details.length || r.notes.length ? "warn" : "info",
        r.stopped,
      );
      await load();
    } catch (e) {
      bad(`store failed: ${e}`);
    } finally {
      storing = false;
    }
  }

  async function doBatchDelete() {
    const ids = [...selectedIds];
    confirmBatchDelete = false;
    if (ids.length === 0) return;
    try {
      await deleteItems(ids);
      evictMedia(ids);
      selectedIds = new Set();
      selectMode = false;
      await load();
    } catch (e) {
      bad(`batch delete failed: ${e}`);
    }
  }

  // ---- online match suggestions (#14) ----

  function openMatches() {
    panel = "matches";
    listMatchSuggestions()
      .then((m) => (matches = m))
      .catch((e) => bad(String(e)));
  }

  async function doFindMatches() {
    if (matchesJob === "running") return;
    // Which sites this searches, and that f95 needs its cookie, is the button's tooltip
    // already, and the strip says the run is going on: a toast for that is a second message
    // about one action (#88).
    noteJobStart("matches", true);
    try {
      const r = await findMatches();
      answerJob(
        "matches",
        `scanned ${r.scanned} local-only game${r.scanned === 1 ? "" : "s"}` +
          (r.suggestions
            ? ` → ${r.suggestions} suggestions for ${r.withSuggestions} game${r.withSuggestions === 1 ? "" : "s"}`
            : " → no confident matches") +
          (r.failures.length ? ` (${r.failures.length} site problems)` : "") +
          (r.stopped ? " (stopped)" : ""),
        r.failures,
        r.failures.length || r.stopped ? "warn" : "info",
        r.stopped,
      );
      matches = await listMatchSuggestions();
      await load();
    } catch (e) {
      bad(`match search failed: ${e}`);
    }
  }

  async function doAttach(s: MatchSuggestion) {
    if (attaching) return;
    attaching = `${s.site}|${s.url}`;
    try {
      await addSource(s.itemId, s.url);
      await clearItemSuggestions(s.itemId);
      // The link is the answer; the fetch it starts is a strip row this view waits for, so the
      // strip does not announce that job as well (#88).
      noteJobStart("enrich", true);
      try {
        const r = await reEnrichItem(s.itemId);
        answerJob("enrich", `linked ${s.site}: ${r.enriched} of ${r.sources} sources answered`);
      } catch {
        // Nothing else says the metadata did not come, so the reason stays on the line. How to
        // retry it is the item editor's own button.
        info(`linked ${s.site}; metadata waits for the queue`);
      }
      matches = await listMatchSuggestions();
      await load();
    } catch (e) {
      bad(`attach failed: ${e}`);
    } finally {
      attaching = null;
    }
  }

  async function doDismiss(s: MatchSuggestion) {
    try {
      await dismissSuggestion(s.itemId, s.site, s.url);
      matches = matches.filter((m) => !(m.itemId === s.itemId && m.site === s.site && m.url === s.url));
    } catch (e) {
      bad(`dismiss failed: ${e}`);
    }
  }

  function when(epoch: string): string {
    const n = Number(epoch);
    return Number.isFinite(n) && n > 0 ? new Date(n * 1000).toLocaleString() : "—";
  }
</script>

<div class="view-toolbar">
  <button disabled={importJob === "running"} onclick={doImportGames} title="scans the folder, nested layouts included">+ folder</button>
  <button disabled={importJob === "running"} onclick={doImportZip} title="fingerprints the engine inside; the zip stays where it is">+ zip</button>
  <button disabled={importJob === "running"} onclick={doImportExe} title="point at the launcher; its folder becomes the game">+ .exe</button>
  <span class="spacer"></span>
  {#if selectMode}
    <span class="hint">{selectedIds.size} selected</span>
    <button onclick={() => void selectAllMatches()} title="the whole match set, not the rows on screen">Select all</button>
    <button
      disabled={storeBusy || selectedIds.size === 0}
      onclick={doBatchStore}
      title="one stoppable job; every skip is named with its reason"
    >
      {storeStopping ? "stopping…" : storeBusy ? (storeExamining ? "Examining…" : "Storing…") : "Store"}
    </button>
    <button disabled={refetching || selectedIds.size === 0} onclick={doBatchRefetch} title="one stoppable job">
      {refetching ? "Re-fetching…" : "Re-fetch"}
    </button>
    <button
      class="danger"
      disabled={selectedIds.size === 0}
      onclick={() => (confirmBatchDelete = true)}
    >
      Delete
    </button>
    <button class="ghost" onclick={() => { selectMode = false; selectedIds = new Set(); }}>Done</button>
  {:else}
    <button class="ghost" onclick={() => (selectMode = true)}>Select…</button>
  {/if}
</div>

<div class="main">
  <nav class="sidebar">
    <div class="section">Query</div>
    <input
      class="search-box query-box"
      type="text"
      placeholder='status:wishlist "summer witch" renpy -stored:disk'
      aria-label="Query the games library"
      aria-autocomplete="list"
      title="per session, never saved to disk; tags match exactly as spelled"
      bind:value={text}
      oninput={(e) => {
        retype();
        void suggestFor(e.currentTarget.value);
      }}
      onkeydown={(e) => {
        if (e.key === "Enter") {
          e.preventDefault();
          commitQuery();
        } else if (e.key === "Escape") {
          suggest = [];
        }
      }}
      onblur={() => {
        suggest = [];
        if (text.trim() !== committed) commitQuery();
      }}
    />
    {#if queryError}
      <p class="query-error">{queryError}</p>
    {/if}
    {#if conflict}
      <p class="query-conflict">{conflict}</p>
    {/if}
    {#if suggest.length > 0}
      <div class="query-suggest">
        {#each suggest as s (s.token)}
          <button
            class="suggest"
            aria-label="use {s.token}"
            title={s.count === null
              ? "grammar, not a count from this vault"
              : s.token.startsWith("-")
                ? `${s.count} items carry this — they leave the grid`
                : `${s.count} games match this on top of the query typed`}
            onclick={() => acceptSuggestion(s)}
          >
            <code>{s.token}</code>
            <span class="suggest-count">{s.count === null ? "" : s.count}</span>
          </button>
        {/each}
      </div>
    {/if}
    {#if querying}
      <div class="query-chips">
        {#each tokens() as term (term)}
          <button class="chip" title="remove" onclick={() => removeTerm(term)}>
            {term}<span class="chip-x" aria-hidden="true">×</span>
          </button>
        {/each}
        <button class="link" onclick={() => rewrite("")}>clear</button>
      </div>
    {/if}
    <div class="query-count">
      {#if total === null}
        … matches
      {:else if needsFacts && measuring}
        measuring now
      {:else if needsFacts && total === 0}
        not measured yet
      {:else}
        {total} match{total === 1 ? "" : "es"}
      {/if}
      {#if libraryCount > 0} · {libraryCount} in the library{/if}
    </div>
    {#if shapes.length > 0}
      <details class="details query-diagnostic">
        <summary>how this query ran</summary>
        <ul>
          {#each shapes as note (note)}
            <li><code>{note}</code></li>
          {/each}
        </ul>
      </details>
    {/if}

    <div class="section">Queues</div>
    <button class="nav-item" class:active={panel === "updates"} onclick={() => (panel = "updates")}>
      Updates <span class="count">{updateCount}</span>
    </button>
    <button class="nav-item" class:active={panel === "pairs"} onclick={openPairs}>
      Possible dupes <span class="count">{pairs.length || ""}</span>
    </button>

    <div class="section">Match</div>
    <button class="nav-item" class:active={panel === "matches"} onclick={openMatches}>
      Online matches <span class="count">{matches.length || ""}</span>
    </button>

    <div class="section">Vault</div>
    <div class="vault-info" title={status.vaultRoot}>{status.vaultRoot}</div>
  </nav>

  <main class="content">
    {#if panel === "updates"}
      <h2 class="panel-title">Updates</h2>
      <div class="row">
        <button class="primary" disabled={updatesJob === "running" || checkingUpdates} onclick={doCheckUpdates} title="re-visits the pages of games you track and records version changes">
          {updatesJob === "running" ? "Checking… (see strip)" : "Check updates now"}
        </button>
      </div>
      {#if updates.length === 0}
        <div class="empty" title="completion is a tag, not a full stop: a Complete game still reports a new version">
          <strong>No updates recorded yet.</strong><br />
          <span class="hint">Track a game, then press <em>Check updates now</em>.</span>
        </div>
      {:else}
        {#each updates as u (`${u.itemId}-${u.seenAt}`)}
          <div class="update-row">
            <button class="link" onclick={() => {
              const item = items.find((i) => i.id === u.itemId);
              if (item) selected = item;
            }}>{u.title}</button>
            <span class="hint">
              {u.site}{u.oldVersion ? ` v${u.oldVersion}` : ""} → {u.newVersion ? `v${u.newVersion}` : "?"} · {when(u.seenAt)}
            </span>
            {#if u.hasMods}
              <span
                class="chip"
                title="This game has Mods & tools registered. A new build lands on top of that folder — anything deployed inside it (DLL mods, MTool files) gets clobbered. Clean up before updating, re-apply after."
              >⚠ mods on this game</span>
            {/if}
          </div>
        {/each}
      {/if}

    {:else if panel === "pairs"}
      <h2 class="panel-title">Possible duplicates</h2>
      <p class="hint">Same title once the version and engine brackets are dropped. Nothing merges itself.</p>
      {#if pairs.length === 0}
        <div class="empty" title="two games whose titles match once brackets like [v0.12] or [renpy] are stripped">
          <strong>No duplicates found.</strong>
        </div>
      {:else}
        {#each pairs as p (`${p.aId}-${p.bId}`)}
          <div class="pair-row">
            <div class="pair-sides">
              <div class="pair-side">
                <span class="pair-num">1</span>
                <div>
                  <strong>{p.aTitle}</strong>
                  <span class="hint">({p.aSites || "no source"})</span>
                  {#if p.aSrc}<div class="pair-src" title={p.aSrc}>{p.aSrc}</div>{/if}
                </div>
              </div>
              <div class="pair-side">
                <span class="pair-num">2</span>
                <div>
                  <strong>{p.bTitle}</strong>
                  <span class="hint">({p.bSites || "no source"})</span>
                  {#if p.bSrc}<div class="pair-src" title={p.bSrc}>{p.bSrc}</div>{/if}
                </div>
              </div>
            </div>
            <div class="row">
              <button onclick={() => doMerge(p, "a")}>Keep 1</button>
              <button onclick={() => doMerge(p, "b")}>Keep 2</button>
              <button class="ghost" title="not a real duplicate — stop suggesting this pair" onclick={() => doKeepBoth(p)}>
                Keep both
              </button>
            </div>
          </div>
        {/each}
      {/if}

    {:else if panel === "matches"}
      <h2 class="panel-title">Online matches for local games</h2>
      <div class="row">
        <button class="primary" disabled={matchesJob === "running"} onclick={doFindMatches} title="games with no online source only; polite per-site rate limits; f95 search needs its cookie in Settings">
          {matchesJob === "running" ? "Searching… (see strip)" : "Find online matches"}
        </button>
      </div>
      <p class="hint">Nothing links itself: you attach a match or dismiss it.</p>
      {#if matches.length === 0}
        <div class="empty" title="matched by title once brackets are stripped; only confident hits are proposed">
          <strong>No open suggestions.</strong><br />
          <span class="hint">Press <em>Find online matches</em>.</span>
        </div>
      {:else}
        {#each matches as s (`${s.itemId}-${s.site}-${s.url}`)}
          <div class="pair-row">
            <div>
              <strong>{s.itemTitle}</strong> <span class="hint">local</span>
              <br />
              → <strong>{s.title}</strong>
              <span class="hint">
                {s.site} · {Math.round(s.confidence * 100)}% match · {when(s.foundAt)}
              </span>
            </div>
            <div class="row">
              <button class="primary" disabled={attaching !== null} onclick={() => doAttach(s)}>Attach + fetch</button>
              <button class="ghost" onclick={() => doDismiss(s)}>Dismiss</button>
            </div>
          </div>
        {/each}
      {/if}

    {:else if (needsFacts || measuring) && items.length === 0 && conflict === null}
      <div class="empty facts-row">
        {#if measuring}
          <strong>Measuring now.</strong><br />
          <span class="hint" title="its progress and its Stop button are in the strip above; both views re-read themselves when the job ends, because a sweep stopped halfway is not a library that was measured">
            the strip above shows its progress
          </span>
        {:else}
          <strong>Not measured yet.</strong><br />
          <span class="hint" title="sizes, durations, picture dimensions, the extension a file carries. A NULL fact never matches, so this is nobody has looked — not nothing has it.">
            this query asks for file facts this vault has not read
          </span>
          <br /><br />
          <button onclick={measureFilesNow} title="one stoppable job: the vault's own files, the first bytes of each file on disk, a range request per link">
            Measure my files
          </button>
        {/if}
      </div>
    {:else if items.length === 0}
      <div
        class="empty"
        title="A stage is one word — status:wishlist — and it composes. A bare word is one tag, tag:“…” is an exact name with its namespace, a quoted phrase searches titles and circles, source:dlsite pins provenance. Tags match exactly, case and all: RenPy finds nothing where renpy does. An item has one status: value, so status:seen status:played is empty by construction."
      >
        <strong>{queryError
          ? "Nothing shown: the box does not parse."
          : conflict
            ? "Nothing shown: the box says this cannot match."
            : querying
              ? `Nothing matches "${committed}".`
              : "No games in the vault."}</strong><br />
        {#if querying}
          <button class="ghost" onclick={() => rewrite("")}>clear the box</button>
        {:else}
          <span class="hint">
            + folder, + zip, or + .exe. Everything imported is editable — click any card.
          </span>
        {/if}
      </div>
    {:else}
      <TileGrid
        items={items}
        {thumbs}
        {selectMode}
        selected={selectedIds}
        onOpen={(item) => (selected = item)}
        onToggle={toggleSelect}
      />
      <div class="query-paging">
        <button disabled={!hasMore} onclick={loadMore} title="the next page starts after the last row on screen — a cursor, not a row count, so a delete behind you cannot skip rows">
          {hasMore ? "Load more" : "That is all of it"}
        </button>
        {#if items.length > PAGE}
          <button class="ghost" onclick={backToStart} title="back to the first page">Back to start</button>
        {/if}
        <span class="hint">
          showing {items.length}{total === null ? "" : ` of ${total}`}
          {#if total === null}(press Enter for the total){/if}
        </span>
      </div>
    {/if}
  </main>
</div>

{#if selected}
  <ItemEditor
    item={selected}
    onClose={() => (selected = null)}
    onChanged={() => void load()}
  />
{/if}

{#if confirmBatchDelete}
  <ConfirmDialog
    title="Remove selected from vault"
    message={`Remove ${selectedIds.size} entries? Game folders on disk are never touched.`}
    confirmLabel="Remove {selectedIds.size}"
    onConfirm={doBatchDelete}
    onCancel={() => (confirmBatchDelete = false)}
  />
{/if}
