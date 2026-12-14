<script lang="ts">
  // Media view: booru posts, galleries, stored images, local file links.
  // No pipeline filters here — seen/tracking/wishlist are game concepts (D14).
  // What matters for media is *the query box*: one grammar for tags, provenance,
  // storage shape and file facts (#76). The four facet rails (source-state badges,
  // sites, tag cloud) and their badge counts are gone: per-facet counts live inside
  // the autocomplete rows, scoped to the query already typed, and the three #40
  // queues survive as preset chips that write the equivalent predicate into the box.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    deleteItems,
    factsStatus,
    filterSuggest,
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
    type BulkRefusalRow,
    type BulkStoreNoteRow,
    type FailureDetail,
    type ItemSummary,
    type PairSuggestion,
    type PageCursor,
    type Suggestion,
  } from "../lib/api";
  import { bad, info } from "../lib/toast.svelte";
  import { evictMedia } from "../lib/mediacache.svelte";
  import {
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
  import ReportBar from "../components/ReportBar.svelte";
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
  let report = $state<string | null>(null);
  let bmFailures = $state<FailureDetail[]>([]);
  let bmUnrecognized = $state<string[]>([]);
  let loadError = $state<string | null>(null);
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
  /** The summary of the last measurement this view asked for. `report` is the strip
   *  that carries the one-sentence outcome of every action here, so the numbers the
   *  job counted are not left inside the activity strip alone. */
  let factsNote = $state<string | null>(null);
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
  let suggest = $state<Suggestion[]>([]);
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
      // A keystroke page has no total, and it must not show the previous query's
      // number either: the total is dropped the moment the query changes (inv 27).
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

  function insertTerm(term: string) {
    const all = tokens();
    if (!all.includes(term)) all.push(term);
    rewrite(all.join(" "));
  }

  /** A preset is one click and visible in the grammar: it writes (or clears) the
   *  predicate, it does not keep a parallel filter state of its own. */
  const PRESETS: { label: string; term: string; why: string }[] = [
    {
      label: "no tags",
      term: "-has:tags",
      why: "items with no tags at all — bare file links and imports no post could be matched to",
    },
    {
      label: "local only",
      term: "stored:local-only",
      why: "a local file or folder and no online source — the queue for adding links and tags by hand",
    },
    {
      label: "no local file",
      term: "-stored:disk",
      why: "nothing stored in the vault and nothing on disk: links only",
    },
  ];

  /** Stage S7 deleted the media view's "cannot both be true" check. Its only subject
   *  was `ext:`, and an item is no longer limited to one `extension` tag — one import
   *  can make one item out of several files — so a hint that says `ext:gif ext:mp4`
   *  cannot be true is now a lie about the vault's own data, and a query like that is
   *  simply a zero the grid reports honestly. `status:` really is single-valued (one
   *  column on `items`), and the games view keeps that check. */

  const cursor = $derived<PageCursor | undefined>(
    items.length
      ? { updatedAt: items[items.length - 1].updatedAt, id: items[items.length - 1].id }
      : undefined,
  );
  const querying = $derived(text.trim() !== "");

  async function runQuery(withCount: boolean, append = false) {
    queryError = null;
    const mine = ++seq;
    try {
      const page = await searchItems(
        "media",
        committed || undefined,
        PAGE,
        append ? cursor : undefined,
        withCount,
      );
      if (mine !== seq) return;
      items = append ? [...items, ...page.items] : page.items;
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
      hasMore = page.items.length === PAGE && (page.total === null || items.length < page.total);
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

  /** The autocomplete reads the box as the parser does: the query minus the token under
   *  the caret, and that token. `filter_suggest` splits it again on its own side, so
   *  candidate counts are measured on top of the query already typed. No candidates is
   *  a normal answer (no partial token, or a box that does not parse yet). */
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
      const rows = await filterSuggest("media", value);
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

  /** The `M` in "N matches · M total": what the media library holds, from the kind
   *  counts. It is one statement, and it is the number the old "Everything" rail
   *  wore; the per-facet counts moved into the autocomplete rows. */
  async function loadLibraryCount() {
    try {
      const kinds = Object.fromEntries(await getKindStats());
      libraryCount = (kinds["gallery"] ?? 0) + (kinds["post"] ?? 0);
    } catch (e) {
      loadError = `media could not be counted: ${e}`;
    }
  }

  /** The full read: page + total, and the library count for the header line. Called on
   *  mount and whenever a job moves, which is how imported cards (and their art)
   *  arrive one by one. A facet count is no longer loaded here at all: it is paid for
   *  inside an autocomplete row, scoped to the query already typed (plan §5). */
  async function load() {
    loadError = null;
    committed = text.trim();
    await runQuery(true);
    await loadLibraryCount();
  }

  // re-read whenever job state moves, so cards (and their art) arrive one by one
  onMount(() => {
    void load();
    return onActivityChange(() => void load());
  });

  /** *Measure my files* (#76 stage S7): one click starts the one facts job. The
   *  command answers a second concurrent click with its own sentence — "already
   *  running" — which is a different sentence from the card's "not measured yet",
   *  and the two must never be printed by the same label. When the job ends, the
   *  activity subscription above re-runs this view's query, so `needsFacts` is
   *  re-read from the vault instead of the card sitting there claiming the library
   *  has never been looked at. */
  async function measureFilesNow() {
    try {
      // Ask the strip to look now: while the app is idle it polls every ~4 s, and a
      // sweep over a few thousand disk rows can start and finish inside one interval,
      // leaving no Stop button on screen for the job that is, right now, reading files.
      noteJobStart("facts");
      const r = await measureFiles();
      // The job's own sentence, plus the one thing it cannot tell from inside: whether
      // any row is **left** un-asked. A host that refuses still answers its row, and a
      // sweep that was stopped leaves rows behind, so "stopped early" and "this vault is
      // still un-measured" are two statements and only `facts_status` separates them.
      const after = await factsStatus().catch(() => null);
      factsNote =
        after === null
          ? r.summaryText
          : `${r.summaryText} — ${
              after.pending
                ? "rows are still waiting, and the next run resumes where this one stopped"
                : "every row in this vault has been asked"
            }`;
      report = factsNote;
      // Re-read the grid here rather than waiting for the activity poll to notice: a
      // small vault can start and finish the job between two polls, and a card that
      // keeps saying "not measured yet" after the sweep did finish is the lie this
      // stage exists to remove. The subscription is still what refreshes the grid for a
      // job started from the other view.
      void load();
    } catch (e) {
      factsNote = `${e}`;
      report = `${e}`;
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
      report = `select all failed: ${e}`;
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
      report = `batch delete failed: ${e}`;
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
    report = null;
    try {
      const r = await importImageFiles(paths);
      report =
        `images: ${r.imagesStored} stored as "${r.title}" (encrypted in the vault)` +
        (r.failed ? `, ${r.failed} skipped` : "") +
        (r.stopped ? ", stopped early — everything before that is stored" : "");
      await load();
    } catch (e) {
      report = `image import failed: ${e}`;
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
    report = null;
    try {
      const r = await importVideoFiles(paths);
      report =
        `videos: ${r.imported} tracked by path (${r.withThumb} with first-frame previews)` +
        (r.skipped ? `, ${r.skipped} skipped (already tracked / not a video)` : "") +
        " — the files stay on disk; only links live in the vault (Store copy is per item)" +
        (r.stopped ? ", stopped early" : "");
      await load();
    } catch (e) {
      report = `video import failed: ${e}`;
    }
  }

  async function doImportBookmarks() {
    const file = await open({
      title: "Bookmarks export (HTML)",
      filters: [{ name: "Bookmarks HTML", extensions: ["html", "htm"] }],
    });
    if (typeof file !== "string") return;
    report = null;
    bmFailures = [];
    bmUnrecognized = [];
    try {
      const r = await importBookmarks(file, enrichOnline);
      bmFailures = r.failures;
      bmUnrecognized = r.unrecognizedSample;
      const bySite = Object.entries(r.bySite)
        .map(([site, n]) => `${site} ${n}`)
        .join(", ");
      report =
        `bookmarks: ${r.parsed} parsed → ${r.imported} imported` +
        (bySite ? ` (${bySite})` : "") +
        (r.thumbnailed ? `, ${r.thumbnailed} thumbnails` : "") +
        (r.tagsAdded ? `, ${r.tagsAdded} tags` : "") +
        (r.duplicates ? `, ${r.duplicates} dupes` : "") +
        (r.disabled ? `, ${r.disabled} skipped (site off)` : "") +
        (r.unrecognized ? `, ${r.unrecognized} unrecognized` : "") +
        (r.fetchFailures ? `, ${r.fetchFailures} fetch failures (see details)` : "") +
        (r.stopped ? " — stopped early; everything already imported is kept" : "");
      await load();
    } catch (e) {
      report = `bookmark import failed: ${e}`;
    }
  }

  function openPairs() {
    panel = "pairs";
    pairingSuggestions("media")
      .then((p) => (pairs = p))
      .catch((e) => bad(String(e)));
  }

  function backToLibrary() {
    panel = "library";
    void load();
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
    try {
      const r = await reEnrichItems(ids);
      report =
        `re-fetched ${r.items} item(s): ${r.enriched} of ${r.sources} sources gave something` +
        (r.failed ? `, ${r.failed} item(s) failed` : "") +
        (r.stopped ? ", stopped early" : "");
      await load();
    } catch (e) {
      report = `re-fetch failed: ${e}`;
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
  let storeRefusals = $state<BulkRefusalRow[]>([]);
  let storeTruncated = $state(false);
  // Ties the refusal-details block to the store run that produced it, so it cannot
  // sit under a later action's report (invariants 24: a stale verdict is a wrong one).
  let storeRefusalsOpen = $state(false);
  // The other half of the answer: items whose bytes **did** reach the vault and still
  // left a card the grid cannot draw (no tile from an undecodable picture, no first
  // frame from a video). Kept apart from `storeRefusals` on purpose — an item that is
  // in the vault was not "skipped", and a run that stored 20 things with 3 holes must
  // read as neither 3 refusals nor 20 clean stores. The sentence is the store path's
  // own, the same one the Sources panel prints for one item. (#73)
  let storeNotes = $state<BulkStoreNoteRow[]>([]);
  let storeNotesTruncated = $state(false);
  let storeNotesOpen = $state(false);
  async function doBatchStore() {
    const ids = [...selectedIds];
    if (ids.length === 0 || storeBusy) return;
    storing = true;
    storeRefusals = [];
    storeTruncated = false;
    storeRefusalsOpen = false;
    storeNotes = [];
    storeNotesTruncated = false;
    storeNotesOpen = false;
    // Ask the strip to look now, so a store that starts and finishes inside one idle
    // poll still shows its Stop control while it runs (noteJobStart, activity.svelte).
    noteJobStart("store");
    try {
      const r = await storeSelected(ids);
      report = r.summary;
      storeRefusals = r.details;
      storeTruncated = r.detailsTruncated;
      storeRefusalsOpen = r.details.length > 0;
      storeNotes = r.notes;
      storeNotesTruncated = r.notesTruncated;
      storeNotesOpen = r.notes.length > 0;
      await load();
    } catch (e) {
      report = `store failed: ${e}`;
    } finally {
      storing = false;
    }
  }
</script>

<div class="view-toolbar">
  <button class="primary" onclick={onClip}>+ Clip URL</button>
  <button disabled={imagesJob === "running"} onclick={doImportImages} title="Image files are copied into the encrypted vault">
    + Images
  </button>
  <button disabled={videosJob === "running"} onclick={doImportVideos} title="Videos are tracked by path — the file is never copied into the vault">
    + Video
  </button>
  <button disabled={bookmarksJob === "running"} onclick={doImportBookmarks} title="Netscape HTML export from any browser">
    + Bookmarks
  </button>
  <label class="inline-check" title="During bookmark import only: fetch thumbnails + tags for known booru/DLsite links. One request at a time, politely rate-limited. Not the browser integration — that arrives with the companion extension.">
    <input type="checkbox" bind:checked={enrichOnline} />
    enrich online <span class="hint">(fetch art for bookmarked posts)</span>
  </label>
  <input
    class="search-box query-box"
    type="text"
    placeholder="type:video source:ehentai big_breasts -anal"
    aria-label="Query the media library"
    aria-autocomplete="list"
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
  <span class="spacer"></span>
  {#if selectMode}
    <span class="hint">{selectedIds.size} selected</span>
    <button onclick={() => void selectAllMatches()}>Select all</button>
    <button
      disabled={storeBusy || selectedIds.size === 0}
      onclick={doBatchStore}
      title="store the bytes for whatever the selection can fetch — already-in-vault and unfetchable items are reported with a reason, not guessed; runs as one job you can stop"
    >
      {storeStopping ? "stopping…" : storeBusy ? (storeExamining ? "Examining…" : "Storing…") : "Store selected"}
    </button>
    <button disabled={refetching || selectedIds.size === 0} onclick={doBatchRefetch} title="re-fetch art/tags/online info for the selection — runs as a job you can stop">
      {refetching ? "Re-fetching…" : "Re-fetch metadata"}
    </button>
    <button
      class="danger"
      disabled={selectedIds.size === 0}
      onclick={() => (confirmBatchDelete = true)}
    >
      Delete selected
    </button>
    <button class="ghost" onclick={() => { selectMode = false; selectedIds = new Set(); }}>Done</button>
  {:else}
    <button class="ghost" onclick={() => (selectMode = true)}>Select…</button>
  {/if}
</div>

{#if report}
  <ReportBar
    text={report}
    onDismiss={() => {
      report = null;
      storeRefusalsOpen = false;
      storeNotesOpen = false;
    }}
  />
  {#if storeRefusalsOpen && storeRefusals.length > 0}
    <div class="report">
      <details class="details" open>
        <summary>
          why {storeRefusals.length} item{storeRefusals.length === 1 ? " was" : "s were"} skipped
          {#if storeTruncated}<span class="hint">(list capped; the report's count is the full set)</span>{/if}
        </summary>
        <ul>
          {#each storeRefusals as f (f.id)}
            <li>
              <strong>{f.title || f.id}</strong> — {f.reason}
            </li>
          {/each}
        </ul>
      </details>
    </div>
  {/if}
  {#if storeNotesOpen && storeNotes.length > 0}
    <div class="report">
      <details class="details" open>
        <summary>
          {storeNotes.length} stored item{storeNotes.length === 1 ? "" : "s"} with nothing to show in the grid
          {#if storeNotesTruncated}<span class="hint">(list capped; the report's count is the full set)</span>{/if}
        </summary>
        <ul>
          {#each storeNotes as n (n.id)}
            <li>
              <strong>{n.title || n.id}</strong> — {n.note}
            </li>
          {/each}
        </ul>
      </details>
    </div>
  {/if}
  {#if bmFailures.length > 0 || bmUnrecognized.length > 0}
    <div class="report">
      <details class="details">
        <summary>details ({bmFailures.length} failures{bmUnrecognized.length ? `, ${bmUnrecognized.length}+ unrecognized` : ""})</summary>
        {#if bmFailures.length > 0}
          <p class="hint">Bookmark fetch failures (the link is still imported — only the online art/tags failed):</p>
          <ul>
            {#each bmFailures as f}
              <li><code>{f.url}</code> — {f.reason}</li>
            {/each}
          </ul>
        {/if}
        {#if bmUnrecognized.length > 0}
          <p class="hint">Not a known site yet (skipped; site support is added over time):</p>
          <ul>
            {#each bmUnrecognized as u}
              <li><code>{u}</code></li>
            {/each}
          </ul>
        {/if}
      </details>
    </div>
  {/if}
{/if}
{#if loadError}
  <ReportBar text={loadError} tone="error" onDismiss={() => (loadError = null)} />
{/if}

{#if panel === "library"}
  {#if queryError}
    <p class="query-error">{queryError}</p>
  {/if}

  <div class="query-presets">
    <span class="hint">presets</span>
    {#each PRESETS as p (p.term)}
      <button
        class="preset"
        class:on={tokens().includes(p.term)}
        title={p.why}
        onclick={() => (tokens().includes(p.term) ? removeTerm(p.term) : insertTerm(p.term))}
      >
        {p.label}
      </button>
    {/each}
  </div>

  {#if suggest.length > 0}
    <div class="query-suggest">
      {#each suggest as s (s.token)}
        <button
          class="suggest"
          aria-label="use {s.token}"
          title={s.count === null
            ? "grammar, not a count from this vault"
            : s.token.startsWith("-")
              ? `${s.count} items carry this, and those are the rows that leave the grid`
              : `${s.count} items match this on top of the query already typed`}
          onclick={() => acceptSuggestion(s)}
        >
          <code>{s.token}</code>
          <span class="suggest-count">{s.count === null ? "" : s.count}</span>
        </button>
      {/each}
    </div>
  {/if}

  <div class="query-chips">
    {#if querying}
      <span class="hint">filters</span>
      {#each tokens() as term (term)}
        <button class="chip" title="click to remove this term from the box" onclick={() => removeTerm(term)}>
          {term}<span class="chip-x" aria-hidden="true">×</span>
        </button>
      {/each}
      <button class="link" onclick={() => rewrite("")}>clear</button>
    {:else}
      <span class="hint">no filters — the whole media library</span>
    {/if}
    <span class="spacer"></span>
    <span class="query-count">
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
    </span>
    {#if shapes.length > 0}
      <details class="details query-diagnostic">
        <summary>how this query ran ({shapes.length} tag term{shapes.length === 1 ? "" : "s"})</summary>
        <ul>
          {#each shapes as note (note)}
            <li><code>{note}</code></li>
          {/each}
        </ul>
      </details>
    {/if}
  </div>
{/if}

<div class="main">
  <nav class="sidebar">
    <div class="section">Library</div>
    <button class="nav-item" class:active={panel === "library"} onclick={backToLibrary}>
      Everything <span class="count">{libraryCount}</span>
    </button>

    <div class="section">Keep current</div>
    <button class="nav-item" class:active={panel === "pairs"} onclick={openPairs}>
      Possible dupes <span class="count">{pairCount || ""}</span>
    </button>

    <div class="section">Vault</div>
    <div class="vault-info">{status.vaultRoot}</div>
    <div class="hint">The query box is per session and is never saved to disk, and it is
      not case-folded for tags: a tag matches exactly as it is spelled.</div>
  </nav>

  <main class="content">
    {#if panel === "pairs"}
      <h2 class="panel-title">Possible duplicates</h2>
      <p class="hint">Media whose <em>stored image bytes are identical</em> — the same picture imported twice or
        reposted across boorus. Nothing merges itself; you decide which entry to keep.</p>
      {#if pairs.length === 0}
        <div class="empty"><strong>No duplicates found.</strong><br />Two entries holding the exact same stored
          image show up here (remote links are compared by their fetched copy, so enrich must have run).</div>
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
          One job is reading what each file says about itself: sizes, durations, picture
          dimensions, the extension each file carries. Its progress is in the activity
          strip, where it can also be stopped — and this grid re-reads itself when it ends,
          because a measurement that was cancelled halfway is not a library that was measured.
        {:else}
          <strong>Not measured yet.</strong><br />
          This query asks about facts the vault has never read off the files —
          sizes, durations, picture dimensions, whether a file is animated, what extension it
          calls itself. A NULL fact never matches, so this is not "nothing has it", it is
          "nobody has looked".
          <br /><br />
          <button
            onclick={measureFilesNow}
            title="one cancellable job that reads the vault's own files, the first bytes of each file on disk, and a range request per link — never a whole body to answer a filter word"
          >
            Measure my files
          </button>
          {#if factsNote}<span class="hint">{factsNote}</span>{/if}
        {/if}
      </div>
    {:else if items.length === 0}
      <div class="empty">
        <strong>{queryError
          ? "Nothing is shown: the box does not parse."
          : querying
            ? `Nothing matches "${committed}".`
            : "No media in the vault."}</strong><br />
        {#if querying}
          Tags match exactly, case and all: <code>Big_Breasts</code> finds nothing where
          <code>big_breasts</code> does. A bare word is one tag, <code>tag:"…"</code> is an exact
          name including its namespace, a quoted phrase searches titles, and
          <code>source:ehentai</code> pins provenance. An <code>ext:</code> value is the name a
          file carries: one file, one value, and a gallery that imported three formats answers
          <code>ext:</code> three times over — a value the writers recorded, never a suffix the
          query guessed. A fact this vault has never read off a file would say
          *Not measured yet* rather than sit in this zero: a NULL column never matches, so an
          unmeasured vault is not a vault without it.
          <br /><br />
        {/if}
        <em>+ Clip URL</em> takes a single link — a booru post, a gallery, a direct image/video URL, or a
        <code>file:///</code> link to media you already have. <em>+ Images</em> stores image files inside the
        encrypted vault; <em>+ Video</em> tracks video files by path; <em>+ Bookmarks</em> imports a whole browser export.
        <br /><br />
        <span class="hint">Videos stay links (they are too big for the vault); images are stored encrypted.</span>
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
