<script lang="ts">
  // Media view. One query box in the sidebar drives the whole grid (#76); facet rails
  // and preset chips are gone, counts come back inside the autocomplete rows.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    deleteItems,
    factsStatus,
    getKindStats,
    getThumbs,
    importBookmarks,
    importImageFiles,
    importVideoFiles,
    measureFiles,
    mergeItems,
    dismissPair,
    pairingSuggestions,
    reEnrichItems,
    searchItemIds,
    searchItems,
    storeSelected,
    type AppStatus,
    type ItemSummary,
    type PairSuggestion,
    type PageCursor,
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
    storeAnswerLine,
  } from "../lib/activity.svelte";
  import ConfirmDialog from "../components/ConfirmDialog.svelte";
  import ItemEditor from "../components/ItemEditor.svelte";
  import QuerySuggest from "../components/QuerySuggest.svelte";
  import TileGrid from "../components/TileGrid.svelte";
  import Viewer from "../components/Viewer.svelte";

  let {
    status,
    onClip,
  }: {
    status: AppStatus;
    onClip: () => void;
  } = $props();

  let items = $state<ItemSummary[]>([]);
  let thumbs = $state<Record<string, string>>({});
  let panel = $state<"library" | "pairs">("library");
  let enrichOnline = $state(true);
  let selected = $state<ItemSummary | null>(null);
  // #21: media cards open the full viewer; the editor is one button away.
  let viewerIndex = $state<number | null>(null);

  // batch selection (#12)
  let selectMode = $state(false);
  let selectedIds = $state<Set<string>>(new Set());
  let confirmBatchDelete = $state(false);

  // dupes (#10)
  let pairs = $state<PairSuggestion[]>([]);

  const imagesJob = $derived(jobState("images"));
  const videosJob = $derived(jobState("videos"));
  const bookmarksJob = $derived(jobState("bookmarks"));
  /** #73 *Store selected*: what the button must read is whether a store job is
   *  **unfinished right now**, not what the last store row in the snapshot says. A
   *  cancelled run still holds its lane slot until its last in-flight item gives up, so
   *  Stop has to stay reachable through `stopping` too; but a run that has *finished*
   *  cancelled must re-arm the button, because the backend keeps finished rows in the
   *  snapshot until some unrelated job prunes them (`KEEP_FINISHED`, jobs.rs) — reading
   *  that as busy would strand the button on "Storing…" with nothing running, and a
   *  stale verdict is a wrong one (invariant 24). A real race is answered by the backend
   *  instead: a second store while one runs returns "a bulk store is already running —
   *  see the activity strip", which is the same bargain the *Measure my files* button
   *  makes by having no `disabled` at all. */
  const storeRunning = $derived(jobRunning("store"));
  const storeStopping = $derived(jobStopping("store"));
  /** `cancelled` counts as running: the sweep is still reading files until its last
   *  batch notices Stop, and a button that offered "Measure my files" then would
   *  start a second one. */
  const factsJob = $derived(jobState("facts"));
  const measuring = $derived(factsJob === "running" || factsJob === "cancelled");
  const pairCount = $derived(pairs.length);

  // ---------- the query box (#76 stage S5) ----------
  // One text box is the source of truth; the chips below are a *view* of it, so a
  // chip click edits the text rather than setting a second filter state (plan §5).
  const PAGE = 300;
  let text = $state("");
  let committed = $state("");
  let queryError = $state<string | null>(null);
  let total = $state<number | null>(null);
  let needsFacts = $state(false);
  let shapes = $state<string[]>([]);
  let hasMore = $state(false);
  let libraryCount = $state(0);
  /** #112: one tile per gallery instead of one per clipped page. Off is the row set this
   *  grid showed before the switch existed, and it is the **default, not a ruling** (the
   *  card asks where the switch lives and what it does; nobody has answered). It lives here,
   *  in the media view, for the length of the session — the games grid has no gallery keys
   *  to group, so a global switch would offer a control that does nothing there, and saving
   *  it would be a setting the card did not ask for.
   *
   *  It moves what is on screen and nothing else: the count line stays `total`, which counts
   *  rows, and *Select all* still fills every matched page (`searchItemIds`). */
  let grouped = $state(false);
  // A dense tag page can outlive the keystroke that started it, so the response that
  // is applied has to be the one the *current* query asked for. Without this, a slow
  // `big_breasts` page lands on top of the empty grid the user typed after it.
  let seq = 0;

  // The debounce is not decoration: at 100k items one keystroke-replan of a dense
  // tag costs more than the page it re-runs, and the count is a second statement
  // over the whole result (46-151 ms). So a tick re-runs the **page** (withCount
  // false) and the total belongs to the query the user commits to with Enter or blur.
  let timer: ReturnType<typeof setTimeout> | undefined;
  function retype() {
    clearTimeout(timer);
    timer = setTimeout(() => {
      const next = text.trim();
      if (next === committed) return;
      committed = next;
      // A typed query is about the grid, so the queue panels give way to it (#85).
      panel = "library";
      // The total is dropped the moment the query changes (inv 27): a number on screen
      // either belongs to the query on screen or is not shown at all.
      total = null;
      needsFacts = false;
      shapes = [];
      void runQuery(next === "");
    }, 300);
  }

  /** A query is one or more tokens separated by spaces; a quoted phrase ("summer
   *  witch", circle:"Red Garden") is a single token and stays quoted, or the chip
   *  row would write back something that no longer parses. */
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

  /** The media view has no "cannot both be true" check: its only subject was `ext:`, and
   *  one import can make one item out of several files, so `ext:gif ext:mp4` is simply a
   *  zero the grid reports honestly. `status:` is single-valued, and games check that. */

  /** Where the last page stopped. The backend mints it from the row its page ended on
   *  (#90), so the view never has to know what the current order is: `sort:size` hands
   *  back a size, the default order hands back a stamp, and a cursor belonging to a
   *  different order answers page 1 — which is the grid starting over when the user
   *  changes the sort, rather than skipping rows it cannot locate. */
  let nextCursor = $state<PageCursor | null>(null);
  const querying = $derived(text.trim() !== "");

  async function runQuery(withCount: boolean, append = false) {
    queryError = null;
    const mine = ++seq;
    try {
      const page = await searchItems(
        "media",
        committed || undefined,
        PAGE,
        append ? (nextCursor ?? undefined) : undefined,
        withCount,
        grouped,
      );
      if (mine !== seq) return;
      items = append ? [...items, ...page.items] : page.items;
      nextCursor = page.nextCursor;
      // A page never changes the query, so `withCount: false` answering `total: null`
      // must not wipe a total this query already paid for: the number on screen either
      // belongs to the query on screen or is not shown at all (invariant 27). Every
      // path that *does* change the query clears it first (`retype`, the error arm).
      if (page.total !== null) total = page.total;
      needsFacts = page.needsFacts;
      shapes = page.shapes;
      // A full page usually means another one exists, but when the total is known the
      // count is the authority: offering *Load more* over a result the count says is
      // exhausted is a button that can only ever do nothing.
      //
      // #112: that authority holds only while the page and the count measure the same
      // thing. Grouped, the page counts **entries** and the count counts **rows** — a
      // gallery is one entry and as many rows as it has clipped pages — so a short
      // grouped page is the whole result and the total may not be allowed to overrule
      // it, which would leave *Load more* offering a page that can only come back empty.
      hasMore =
        page.items.length === PAGE &&
        (grouped || page.total === null || items.length < page.total);
      await loadThumbs();
    } catch (e) {
      if (mine !== seq) return;
      // A parse error is form state: inline under the box, un-dismissed, readable a
      // minute later while the box still holds the mistake (invariant 24). It is not
      // a toast. The grid goes empty rather than keeping the last good page: rows
      // sitting under a sentence that says the query is broken would claim those rows
      // match something that does not parse.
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
   *  paid for. `withCount: true` is a second statement over the whole result — 46-151 ms
   *  at 100k items — which is exactly why it is not what a keystroke runs. */
  function commitQuery() {
    clearTimeout(timer);
    committed = text.trim();
    panel = "library";
    void runQuery(true);
  }

  function loadMore() {
    if (hasMore) void runQuery(false, true);
  }

  function backToStart() {
    // The same query, only page 1 again, so the total is already paid for and this
    // request does not buy a second one (`runQuery` keeps the number it already has).
    void runQuery(total === null);
  }

  /** The gallery switch (#112). Moving it re-reads page 1 and nothing else: the query did
   *  not change, so the total it paid for is still its total, and a page-2 cursor read
   *  under the other position is a position in a row set that no longer matches what is on
   *  screen. The count line does not move either way — grouping changes the tiles, not what
   *  the query matched (the card's default, pinned in the backend by
   *  `a_group_is_one_tile_on_screen_but_never_one_row_in_the_total`). */
  function setGrouped(next: boolean) {
    if (next === grouped) return;
    grouped = next;
    backToStart();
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

  /** The `M` in "N matches · M total": what the media library holds, from the kind
   *  counts. It is one statement, and it is the number the old "Everything" rail
   *  wore; the per-facet counts moved into the autocomplete rows. */
  async function loadLibraryCount() {
    try {
      const kinds = Object.fromEntries(await getKindStats());
      libraryCount = (kinds["gallery"] ?? 0) + (kinds["post"] ?? 0);
    } catch (e) {
      bad(`media could not be counted: ${e}`);
    }
  }

  /** The full read: page + total, and the library count for the header line. Called on
   *  mount and whenever a job moves, which is how imported cards (and their art)
   *  arrive one by one. A facet count is no longer loaded here at all: it is paid for
   *  inside an autocomplete row, scoped to the query already typed (plan §5). */
  async function load() {
    committed = text.trim();
    await runQuery(true);
    await loadLibraryCount();
  }

  // re-read whenever job state moves, so cards (and their art) arrive one by one
  onMount(() => {
    void load();
    return onActivityChange(() => void load());
  });

  /** *Measure my files*: one click starts the one facts job; a second concurrent click
   *  is refused by the backend with its own sentence. The job's numbers arrive as a
   *  toast when it ends; `facts_status` answers the one thing it cannot say from
   *  inside — whether any row is left un-asked. */
  async function measureFilesNow() {
    try {
      // The strip must be looking while the job starts, or its Stop control never shows.
      noteJobStart("facts");
      await measureFiles();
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
   *  query now, so the bulk actions have to reach everything the predicate matches
   *  (plan §9 rulings C). */
  async function selectAllMatches() {
    try {
      const ids = await searchItemIds("media", committed || undefined);
      selectedIds = new Set(ids);
    } catch (e) {
      bad(`select all failed: ${e}`);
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

  async function doImportImages() {
    const files = await open({
      multiple: true,
      title: "Pick images to store in the vault",
      filters: [{ name: "Images", extensions: ["png", "jpg", "jpeg", "webp", "gif", "bmp"] }],
    });
    if (!files) return;
    const paths = Array.isArray(files) ? files : [files];
    if (paths.length === 0) return;
    // This view answers the run: the command returns its counts, so the strip keeps quiet
    // about that job (#88, one answer per action). noteJobStart is also what brings the row
    // with its Stop control up inside the first poll, so a short import stays cancellable.
    noteJobStart("images", true);
    try {
      const r = await importImageFiles(paths);
      answerJob(
        "images",
        `images: ${r.imagesStored} stored as "${r.title}"` +
          (r.failed ? `, ${r.failed} skipped` : "") +
          (r.stopped ? ", stopped early" : ""),
        [],
        r.failed || r.stopped ? "warn" : "info",
        r.stopped,
      );
      await load();
    } catch (e) {
      bad(`image import failed: ${e}`);
    }
  }

  async function doImportVideos() {
    const files = await open({
      multiple: true,
      title: "Pick videos to track (files stay where they are)",
      filters: [{ name: "Videos", extensions: ["mp4", "webm", "mkv", "mov", "avi"] }],
    });
    if (!files) return;
    const paths = Array.isArray(files) ? files : [files];
    if (paths.length === 0) return;
    noteJobStart("videos", true);
    try {
      const r = await importVideoFiles(paths);
      answerJob(
        "videos",
        `videos: ${r.imported} tracked by path` +
          (r.withThumb ? `, ${r.withThumb} with previews` : "") +
          (r.skipped ? `, ${r.skipped} skipped` : "") +
          (r.stopped ? ", stopped early" : ""),
        [],
        r.skipped || r.stopped ? "warn" : "info",
        r.stopped,
      );
      await load();
    } catch (e) {
      bad(`video import failed: ${e}`);
    }
  }

  async function doImportBookmarks() {
    const file = await open({
      title: "Bookmarks export (HTML)",
      filters: [{ name: "Bookmarks HTML", extensions: ["html", "htm"] }],
    });
    if (typeof file !== "string") return;
    noteJobStart("bookmarks", true);
    try {
      const r = await importBookmarks(file, enrichOnline);
      const bySite = Object.entries(r.bySite)
        .map(([site, n]) => `${site} ${n}`)
        .join(", ");
      const line =
        `bookmarks: ${r.imported} of ${r.parsed} imported` +
        (r.duplicates ? `, ${r.duplicates} dupes` : "") +
        (r.disabled ? `, ${r.disabled} site off` : "") +
        (r.unrecognized ? `, ${r.unrecognized} unknown site` : "") +
        (r.fetchFailures ? `, ${r.fetchFailures} fetch failed` : "") +
        (r.stopped ? ", stopped early" : "");
      // The link is imported even when its online art failed, so the failures are
      // detail behind the line, not a second strip (#88). The per-site tally goes
      // behind the click with them: counts are what a line cannot carry.
      const detail = [
        ...(bySite ? [bySite] : []),
        ...r.failures.map((f) => `${f.url} — ${f.reason}`),
        ...r.unrecognizedSample,
      ];
      answerJob(
        "bookmarks",
        line,
        detail,
        r.fetchFailures || r.stopped ? "warn" : "info",
        r.stopped,
      );
      await load();
    } catch (e) {
      bad(`bookmark import failed: ${e}`);
    }
  }

  function openPairs() {
    panel = "pairs";
    pairingSuggestions("media")
      .then((p) => (pairs = p))
      .catch((e) => bad(String(e)));
  }

  async function doMerge(s: PairSuggestion, keep: "a" | "b") {
    try {
      await mergeItems(keep === "a" ? s.aId : s.bId, keep === "a" ? s.bId : s.aId);
      pairs = await pairingSuggestions("media");
      info(`merged into "${keep === "a" ? s.aTitle : s.bTitle}"`);
      await load();
    } catch (e) {
      bad(`merge failed: ${e}`);
    }
  }

  async function doKeepBoth(p: PairSuggestion) {
    try {
      await dismissPair(p.aId, p.bId);
      pairs = await pairingSuggestions("media");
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

  // #73 *Store selected*: one cancellable job over the whole match set. It acts on
  // `selectedIds`, which *Select all* fills from `searchItemIds`, so it reaches every
  // row the query matches (rulings C) — not just the loaded page. The refusal list is
  // shown beneath the report so no "skipped" is left unexplained.
  let storing = $state(false);
  // "A store is happening in front of me": my own invoke has not returned yet, or the
  // strip still holds an **unfinished** store job. A finished one — including a run the
  // user stopped — re-arms this, on purpose (see `storeRunning` above).
  const storeBusy = $derived(storing || storeRunning);
  /** Which phase the unfinished run is in. The examination is the first phase and it is
   *  the long one — measured at tens of seconds over a 100 000-row selection, both
   *  profiles (TESTING item 54) — and it asks for no bytes at all. A button reading only
   *  `storeBusy` would say `Storing…` across all of it, which claims work that has not
   *  been started; the strip already prints the backend's own note, so the button names
   *  the same phase instead of guessing one. (#73) */
  const storeExamining = $derived(storeBusy && jobPhase("store") === STORE_PHASE_EXAMINING);
  async function doBatchStore() {
    const ids = [...selectedIds];
    if (ids.length === 0 || storeBusy) return;
    storing = true;
    // Look now: a store that starts and finishes inside one idle poll still has to
    // have shown its Stop control (noteJobStart). The strip stays out of the answer:
    // this command returns the run's sentence, so it is printed here once, short, with
    // the sentence and the per-item lines behind the click (#88).
    noteJobStart("store", true);
    try {
      const r = await storeSelected(ids);
      // Skips and half-stored items are the detail behind the one line (#88), each in
      // the backend's own words.
      const detail = [
        ...r.details.map((f) => `${f.title || f.id} — ${f.reason}`),
        ...r.notes.map((n) => `${n.title || n.id} — ${n.note}`),
      ];
      if (r.detailsTruncated || r.notesTruncated)
        detail.push("list capped; the count is the full set");
      // the report's own `stopped`, not the strip's idea of it: this run was cancelled
      // or it was not, and the run knows (#88). A finished run gets its typed counts as
      // the line — a report shortened to `done` was the kick-back — and the full sentence
      // leads the detail behind the click (#88).
      answerJob(
        "store",
        r.stopped ? r.summary : storeAnswerLine(r),
        [r.summary, ...detail],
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
</script>

<div class="view-toolbar">
  <button class="primary" onclick={onClip} title="a post, a gallery, a direct media URL, or file:///">+ Clip URL</button>
  <button disabled={imagesJob === "running"} onclick={doImportImages} title="copy image files into the vault">+ Images</button>
  <button disabled={videosJob === "running"} onclick={doImportVideos} title="track video files by path; nothing is copied">+ Video</button>
  <button disabled={bookmarksJob === "running"} onclick={doImportBookmarks} title="Netscape HTML export from any browser">+ Bookmarks</button>
  <label class="inline-check" title="during bookmark import only: fetch art and tags for known posts, one request at a time">
    <input type="checkbox" bind:checked={enrichOnline} />
    enrich online
  </label>
  <label
    class="inline-check"
    title="one tile per gallery, wearing the number of its clipped pages; the count line and Select all still count every page"
  >
    <input
      type="checkbox"
      checked={grouped}
      onchange={(e) => setGrouped(e.currentTarget.checked)}
    />
    group galleries
  </label>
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
    <QuerySuggest
      view="media"
      placeholder='type:video source:ehentai big_breasts -anal'
      label="Query the media library"
      hint="per session, never saved to disk; tags match exactly as spelled"
      bind:text
      oncommit={commitQuery}
      onblur={() => {
        if (text.trim() !== committed) commitQuery();
      }}
      ontype={retype}
    />
    {#if queryError}
      <p class="query-error">{queryError}</p>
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
    <button class="nav-item" class:active={panel === "pairs"} onclick={openPairs}>
      Possible dupes <span class="count">{pairCount || ""}</span>
    </button>

    <div class="section">Vault</div>
    <div class="vault-info" title={status.vaultRoot}>{status.vaultRoot}</div>
  </nav>

  <main class="content">
    {#if panel === "pairs"}
      <h2 class="panel-title">Possible duplicates</h2>
      <p class="hint">Identical stored image bytes. Nothing merges itself.</p>
      {#if pairs.length === 0}
        <div class="empty" title="remote links are compared by their fetched copy, so enrich has to have run">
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

    {:else if (needsFacts || measuring) && items.length === 0}
      <div class="empty facts-row">
        {#if measuring}
          <strong>Measuring now.</strong><br />
          <span class="hint" title="its progress and its Stop button are in the strip above; this grid re-reads itself when the job ends">
            the strip above shows its progress
          </span>
        {:else}
          <strong>Not measured yet.</strong><br />
          <span class="hint" title="sizes, durations, picture dimensions, whether a file is animated, the extension a file carries. A NULL fact never matches, so this is nobody has looked — not nothing has it.">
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
        title="Tags match exactly, case and all: Big_Breasts finds nothing where big_breasts does. A bare word is one tag, tag:“…” is an exact name with its namespace, a quoted phrase searches titles, and source:ehentai pins provenance. A fact nobody has read says Not measured yet rather than counting as absent."
      >
        <strong>{queryError
          ? "Nothing shown: the box does not parse."
          : querying
            ? `Nothing matches "${committed}".`
            : "No media in the vault."}</strong><br />
        {#if querying}
          <button class="ghost" onclick={() => rewrite("")}>clear the box</button>
        {:else}
          <span class="hint">
            + Clip URL takes one link. + Images stores files in the vault, + Video tracks by path,
            + Bookmarks imports a browser export.
          </span>
        {/if}
      </div>
    {:else}
      <TileGrid
        items={items}
        {thumbs}
        showStatus={false}
        {selectMode}
        selected={selectedIds}
        onOpen={(item) => (viewerIndex = items.indexOf(item))}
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

{#if viewerIndex !== null && items[viewerIndex]}
  <Viewer
    items={items}
    index={viewerIndex}
    {thumbs}
    onClose={() => (viewerIndex = null)}
    onEdit={(it) => {
      viewerIndex = null;
      selected = it;
    }}
  />
{/if}

{#if confirmBatchDelete}
  <ConfirmDialog
    title="Remove selected from vault"
    message={`Remove ${selectedIds.size} entries? Vault-stored images are deleted; linked files on disk are never touched.`}
    confirmLabel="Remove {selectedIds.size}"
    onConfirm={doBatchDelete}
    onCancel={() => (confirmBatchDelete = false)}
  />
{/if}

<style>

  .facts-row button {
    margin-top: 0.5rem;
  }
</style>
