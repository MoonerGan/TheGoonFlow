import { invoke } from "@tauri-apps/api/core";

export type Volume = {
  letter: string;
  label: string | null;
  root: string;
  removable: boolean;
};

export type PairedBrowser = {
  /** What the extension said about itself when it paired. A label, not a
   *  credential: a browser can write anything here once it holds the token. */
  version: string;
  at: number;
};

export type CompanionStatus = {
  port: number;
  token: string;
  /** #66: the last browser that paired by the one-click route this run, or null
   *  when none did. Nobody in the app trusts it — it is there to be read. */
  paired: PairedBrowser | null;
};

/** #61: where the app's own data lives. The webview's profile is what this is about, and the
 *  answer is a property of the machine, not of the vault: `inside` is false when the folder beside
 *  the exe could not be written and the app fell back to the system folder, `reason` is the words
 *  the OS used, and `path` is where the data actually is. */
export type AppData = {
  inside: boolean;
  path: string;
  reason: string | null;
};

export type AppStatus = {
  hasVault: boolean;
  vaultResolved: boolean;
  unlocked: boolean;
  vaultRoot: string | null;
  companion: CompanionStatus | null;
  appData: AppData;
  /** Bumped by the backend on lock / nuke / attach. Anything caching decrypted
   * vault material in the page must be dropped when this changes (#44). */
  generation: number;
};


export const getStatus = () => invoke<AppStatus>("app_status");

/** #99: which bytes this window is running. `commit` is empty when git could not be
 *  asked at build time and `dirty` is null when the count was never known - null is
 *  not zero, and a sha from a folder that disagreed with its commit names the folder,
 *  not the commit (#80). `exeSha256` is the file this process runs from, so two builds
 *  of one commit are still told apart. */
export type BuildInfo = {
  version: string;
  commit: string;
  dirty: number | null;
  builtAt: number;
  exeSha256: string;
  exeBytes: number;
};

export const getBuildInfo = () => invoke<BuildInfo>("build_info");
export const getDefaultVaultDir = () => invoke<string>("default_vault_dir");
export const listVolumes = () => invoke<Volume[]>("list_volumes");

/** #22: another window on the same vault core. `placed` is the app's own report that the OS
 *  said where the window is and that it chose that place — false means the window opened
 *  somewhere nobody could confirm, which the button says out loud rather than hiding. */
export interface WindowInfo {
  label: string;
  title: string;
  visible: boolean;
  x: number;
  y: number;
  width: number;
  height: number;
  monitor: { x: number; y: number; width: number; height: number } | null;
  placed: boolean;
}

export const openWindow = () => invoke<WindowInfo>("open_window");
export const listWindows = () => invoke<WindowInfo[]>("list_windows");

/** #66: what one click of "Pair a browser" did. `url` is the offer's address — the
 *  panel does not print it, but it is here for a probe to ask for and for a person
 *  whose browser did not open to reach by hand. `opened` is whether the system took
 *  the address; `system` is that system's own answer when it did not. */
export interface PairOffer {
  url: string;
  opened: boolean;
  system: string;
}

export const pairBrowser = () => invoke<PairOffer>("pair_browser");
export const createVault = (dir: string, passphrase: string) =>
  invoke<void>("create_vault", { dir, passphrase });
export const attachVault = (dir: string) => invoke<void>("attach_vault", { dir });
export const unlockVault = (passphrase: string) =>
  invoke<void>("unlock", { passphrase });
export const lockVault = () => invoke<void>("lock");
export const nukeVault = (confirm: string, dir?: string) =>
  invoke<void>("nuke_vault", { confirm, dir: dir ?? null });
export const resetPointer = () => invoke<void>("reset_pointer");
export const getKindStats = () => invoke<Array<[string, number]>>("kind_stats");

export type ItemSummary = {
  id: string;
  kind: string;
  title: string;
  status: string;
  version: string | null;
  hasThumb: boolean;
  updatedAt: string;
  /** #112: how many clipped pages this entry stands for when the gallery switch is on.
   *  `null` is a row that names no gallery, or any row while the switch is off; `0` is a
   *  gallery this vault holds no numbered page of. Either way the tile prints nothing. It
   *  never changes the count line, which still counts rows. */
  pages: number | null;
};

export type SourceRow = {
  id: number;
  site: string;
  url: string;
  sourceId: string | null;
  fetchedAt: string | null;
  dead: boolean;
};

export type TagOnItem = {
  id: number;
  name: string;
  typeKey: string;
};

export type ItemDetail = {
  id: string;
  kind: string;
  title: string;
  originalTitle: string | null;
  circle: string | null;
  status: string;
  version: string | null;
  notes: string;
  launchPath: string | null;
  /** unix seconds of this app's own last spawn; null = never launched from here (#125) */
  lastLaunched: number | null;
  createdAt: string;
  updatedAt: string;
  hasThumb: boolean;
  sources: SourceRow[];
  tags: TagOnItem[];
};

export type ThumbPayload = { id: string; mime: string; data: string };

export type GameImportReport = {
  imported: number;
  skipped: number;
  withThumb: number;
  stopped: boolean;
  titles: string[];
  failures: string[];
};

export type ImageImportReport = {
  itemId: string;
  title: string;
  imagesStored: number;
  failed: number;
  stopped: boolean;
};

export type VideoImportReport = {
  imported: number;
  skipped: number;
  withThumb: number;
  stopped: boolean;
  titles: string[];
};

export type EnrichReport = {
  sources: number;
  enriched: number;
  stopped: boolean;
  notes: string[];
  failures: { url: string; reason: string }[];
};

export type JobInfo = {
  id: number;
  kind: string;
  done: number;
  total: number;
  current: string;
  note: string;
  finished: boolean;
  cancelled: boolean;
  startedAt: number;
  finishedAt: number;
};

export type FailureDetail = { url: string; reason: string };

export type BookmarkReport = {
  parsed: number;
  imported: number;
  duplicates: number;
  unrecognized: number;
  disabled: number;
  thumbnailed: number;
  tagsAdded: number;
  fetchFailures: number;
  stopped: boolean;
  bySite: Record<string, number>;
  failures: FailureDetail[];
  unrecognizedSample: string[];
};

export type ClipReport = {
  itemId: string;
  title: string;
  site: string;
  created: boolean;
  storedImage: boolean;
  thumb: boolean;
  tags: number;
  note: string | null;
};

export type SiteInfo = {
  site: string;
  kind: string;
  mirror: boolean;
  defaultRateMs: number;
  /** #38: f95, e-hentai and exhentai ask for a login; nothing else does. */
  needsCookie: boolean;
};

export type SiteSetting = {
  site: string;
  enabled: boolean;
  cookieSet: boolean;
  rateMs: number;
  /** #38: what the last cookie check said. null = never checked, which the UI
   * must show as unknown rather than as a failure. */
  cookieOk: boolean | null;
  cookieCheckedAt: string | null;
};

/** #38: one named yes/no about a pasted cookie, plus the overall verdict. */
export type CookieCheck = { name: string; ok: boolean };
export type CookieVerdict = {
  site: string;
  ok: boolean;
  checks: CookieCheck[];
  /** null = the site was not asked (the paste was refused first). */
  live: boolean | null;
  note: string;
};

export type UpdateRow = {
  itemId: string;
  title: string;
  site: string;
  oldVersion: string | null;
  newVersion: string | null;
  seenAt: string;
  hasMods: boolean;
};

export type UpdateReport = {
  checked: number;
  updated: number;
  failures: number;
  stopped: boolean;
  updatedTitles: string[];
};

export type SiteCount = {
  site: string;
  count: number;
};

export type PairSuggestion = {
  aId: string;
  aTitle: string;
  aSites: string;
  aSrc: string;
  bId: string;
  bTitle: string;
  bSites: string;
  bSrc: string;
};


// ---------- the query box (#76): the wire for one predicate ----------
/** `view` is which vocabulary the box speaks: `media` (galleries + posts) or
 *  `games`. The server ANDs that scope into the SQL, so a query can never open
 *  the other view — a wrong word is an error, not a silent default. */
export type QueryView = "media" | "games";

/** One grid page **plus** the size of the whole result it came from. `total` is
 *  not the page length: 300 rows out of 64 000 matches has to say 64 000
 *  (rulings C). `null` means the call asked for the page only (`withCount: false`)
 *  — the shape a keystroke pays, because the count is a second statement over the
 *  whole result (measured at 100k items: 46-151 ms of count, against a page that is
 *  3 ms for a fact query and 196 ms for a dense tag). A view holding `null` renders
 *  **no total at all**: not a spinner, not last time's number, and never a zero
 *  (invariant 27). `needsFacts` means the query read a fact this vault may never have
 *  measured, so a zero `total` is "not measured yet", not an answer. `shapes` prints
 *  how each tag term was planned — `big_breasts: 60164 of 80000 items -> probe`, in
 *  typed order — which is what makes "this grid is slow" a report someone can check
 *  (decision 13, condition 4). `nextCursor` is where this page stopped, in the order the
 *  query asked for: the grid hands it back unchanged for the next page (#90), and `null`
 *  means the page was empty, so there is nothing to continue after. */
export type SearchPage = {
  items: ItemSummary[];
  total: number | null;
  needsFacts: boolean;
  shapes: string[];
  nextCursor: PageCursor | null;
};

/** One autocomplete row. `token` is the whole term to insert — `-type:video`
 *  including the minus already typed — so clicking it replaces the token instead
 *  of appending to it. `count` is the number of items the candidate matches **on
 *  top of the query already typed**, or `null` for a candidate that is grammar
 *  rather than a fact about this vault — or a fact this vault has not measured yet.
 *
 *  `field` is a colon the vault's own tags spell but no keyword owns (`sub:`): the
 *  typing has named a field, and its count would need a second statement, so it
 *  carries no number (#95). The box must not close that token with a space.
 *  `computed` is #110's named band (`size:>100mb`): a whole predicate of a measured
 *  fact, offered before any value is typed, counted like every other row. */
export type Suggestion = {
  token: string;
  kind: "keyword" | "value" | "tag" | "site" | "field" | "computed";
  count: number | null;
};

/** What `filter_suggest` answers: the candidates, and whether the box is **typing** a
 *  token the grammar can read at all. An empty list alone cannot tell "no such word in
 *  this vault" from "the box does not parse yet", and only the first deserves a sentence
 *  (#95: silence under a prefix read as a broken box). */
export type SuggestAnswer = {
  rows: Suggestion[];
  typing: boolean;
};

/** Where the grid stopped: the sort key(s) of the last row actually on screen, plus the
 *  id that breaks every tie. The next page means "the rows after this one", never "skip
 *  N rows" — a bulk delete during a paged walk shifts an offset, and at 100k items one
 *  delete hid 1 200 surviving rows from a reader that used one (TESTING item 45).
 *
 *  The backend mints this from the row its own page ended on (`SearchPage.nextCursor`),
 *  which is what #90 needs: a `sort:` term can order the grid by a column the tile never
 *  shows, so the view cannot build a cursor out of what it was printed. `sort` names the
 *  order the keys belong to (`updated:desc`, `size:desc,title:asc`); one read from a
 *  different order is not a position in this one, so it answers page 1 — that is what
 *  changing the sort does to the page you were on. A key keeps its own type: a stamp is
 *  text, a byte count is a number, and `null` is a fact nobody measured, which is the
 *  group that sorts last. */
export type PageCursor = { sort: string; keys: (number | string | null)[]; id: string };

export const searchItems = (
  view: QueryView,
  query?: string,
  limit = 300,
  after?: PageCursor,
  withCount = true,
  grouped = false,
) =>
  invoke<SearchPage>("search_items", {
    view,
    query: query ?? null,
    limit,
    after: after ?? null,
    withCount,
    grouped,
  });

/** Every id the query matches, in grid order, no page limit: what "select all"
 *  means now that the grid is a query, so the bulk actions can reach the whole
 *  match set (rulings C). */
export const searchItemIds = (view: QueryView, query?: string) =>
  invoke<string[]>("search_item_ids", { view, query: query ?? null });

/** The typed autocomplete for the half-typed box. An empty list is a normal
 *  answer: no partial token, or a box that does not parse yet. */
export const filterSuggest = (view: QueryView, text: string, limit = 12) =>
  invoke<SuggestAnswer>("filter_suggest", { view, text, limit });

/** There is no stage-count call here either: the five pipeline counts reach the games view
 *  as the `status:` autocomplete rows, each wearing the count that term answers on top of
 *  the query already typed (plan §5). A second wire for the same numbers would be a facet
 *  badge under another name, and a facet badge above a filtered grid is the bug this card
 *  exists to end. */

// ---------- the facts job (#76 stage S7, #78) ----------
/** The two questions the *Measure my files* button asks, kept as **two fields** on
 *  purpose: "this vault has rows nobody has read yet" and "a measurement is running
 *  right now" are different sentences, and a label that prints one of them for both
 *  is the lie invariant 27 is about. Neither is a count — the backend answers each
 *  with a `LIMIT 1` existence probe, so a library of any size answers in one read. */
export type FactsStatus = { pending: boolean; running: boolean };
export const factsStatus = () => invoke<FactsStatus>("facts_status");

/** One run of the facts job: the row counts it earned, the refusal reasons it found,
 *  and `summaryText`, the sentence the activity strip shows. The command refuses a
 *  second concurrent run with its own sentence, which is why the button calls this
 *  without asking first. */
export type FactsReport = {
  mediaRows: number;
  mediaPixels: number;
  mediaMotion: number;
  mediaVideos: number;
  mediaDurations: number;
  mediaSilent: number;
  diskRows: number;
  diskMeasured: number;
  diskChanged: number;
  diskGone: number;
  linkRows: number;
  linkMeasured: number;
  linkRefused: number;
  extFromUrl: number;
  extFromMime: number;
  extFromPath: number;
  extIgnorant: number;
  /** The one-time motion re-derive (#76 S7): stamped `full` rows whose `animated` was
   *  NULL, what their own containers answered, and what still cannot answer.
   *  `motionAlreadyRan` is the run-after-the-first answer — the sweep remembers
   *  finishing, so this run read nothing. */
  motionRows: number;
  motionDerived: number;
  motionMute: number;
  motionAlreadyRan: boolean;
  stopped: boolean;
  elapsedMs: number;
  refusals: string[];
  errors: string[];
  /** Where the wall-clock went, per pass, so a long run says which of its four
   *  things was slow. */
  storedMs: number;
  diskMs: number;
  linkMs: number;
  tagsMs: number;
  /** The motion re-derive's own seconds, kept out of the four-pass tail because that
   *  pass runs once per vault, not every run. */
  motionMs: number;
  summaryText: string;
};
export const measureFiles = () => invoke<FactsReport>("measure_files");

export const siteStats = (kind?: string) =>
  invoke<SiteCount[]>("site_stats", { kind: kind ?? null });

export const getThumbs = (ids: string[]) =>
  invoke<ThumbPayload[]>("get_thumbs", { ids });

// ---------- full viewer (#21, and many frames per item #62) ----------
/** One row of an item's filmstrip: metadata only, no bytes (#62). An item can
 * hold several originals - a `+Images` import stores one per file, and #53's
 * stored attachments do the same. A "thumb" kind only appears when it is the
 * item's only media, which is every single-picture item written before #62. */
export type MediaFrame = {
  id: number;
  kind: "full" | "video" | "thumb";
  mime: string;
  /** bytes the vault holds for this frame, so the strip can label it cheaply */
  size: number;
};
export const getFrames = (itemId: string) => invoke<MediaFrame[]>("media_for_item", { itemId });
/** One frame's bytes, asked for by the id `getFrames` handed out. A video is no
 * longer inlined at all (#79): it answers with its header and `play`, a stream
 * url on the app's own loopback media stream, and the player seeks it by range.
 * `tooBig` past 96 MB is one warning line, not a refusal. `play: null` means the
 * stream is not running (a vault that is open without it) and the viewer says so. */
export type MediaFrameBytes = {
  kind: "full" | "video" | "thumb";
  mime: string;
  data: string | null;
  tooBig: number | null;
  play: string | null;
};
export const getFrameBytes = (id: number) =>
  invoke<MediaFrameBytes | null>("media_frame_bytes", { id });
/** #79: stream a video that only exists as a path on this machine (the item's
 * own `file:///` source), without copying it into the vault. `null` = the item
 * has no playable local file behind it. */
export const diskPlayUrl = (itemId: string) =>
  invoke<string | null>("disk_play_url", { itemId });
/** #79: stream a linked video whose host **answered** a range request. Rejected
 * with the reason when the host cannot be streamed (item 55: no ranges means no
 * seeking) — the point is to say so, not to silently download it. */
export const linkPlayUrl = (itemId: string) => invoke<string>("link_play_url", { itemId });
export const updateItem = (
  id: string,
  title: string,
  circle: string | null,
  status: string,
  version: string | null,
  // omitted/undefined keeps the stored note; "" clears it (the Rust command
  // distinguishes the two, which is why this is not just `string`)
  notes?: string,
) => invoke<void>("update_item", { id, title, circle, status, version, notes });
export const deleteItem = (id: string) => invoke<void>("delete_item", { id });
export const deleteItems = (ids: string[]) => invoke<number>("delete_items", { ids });
export const setComplete = (id: string, complete: boolean) =>
  invoke<void>("set_complete", { id, complete });
export const importGameFolder = (dir: string) =>
  invoke<GameImportReport>("import_game_folder", { dir });
export const importGameExe = (exe: string) =>
  invoke<GameImportReport>("import_game_exe", { exe });
export const importGameArchive = (archivePath: string) =>
  invoke<GameImportReport>("import_game_archive", { archivePath });
export const importImageFiles = (paths: string[]) =>
  invoke<ImageImportReport>("import_image_files", { paths });
export const importVideoFiles = (paths: string[]) =>
  invoke<VideoImportReport>("import_video_files", { paths });
export const importBookmarks = (path: string, fetchOnline: boolean) =>
  invoke<BookmarkReport>("import_bookmarks", { path, fetchOnline });

// ---------- M1: clip + tags ----------
export const clipUrl = (url: string) => invoke<ClipReport>("clip_url", { url });
export const getItem = (id: string) => invoke<ItemDetail | null>("get_item", { id });

// ---------- pictures the page offered (#53) ----------
/** A candidate picture on an item: the attachment url a fetch found, and whether
 * the user has stored it. Nothing here was downloaded - the list is the feature,
 * and each row can be stored one picture at a time. No mime field on purpose:
 * a candidate's type is only knowable once its bytes arrive (#46 - f95zone serves
 * `image/avif` from a `.jpg` url), so advertising one would be always-empty. */
export type CandidateImage = {
  url: string;
  /** epoch seconds, as text, like every other timestamp on this wire */
  foundAt: string;
  storedAt: string | null;
};
export const getSourceImages = (itemId: string) =>
  invoke<CandidateImage[]>("source_images", { itemId });
export type StorePictureReport = {
  url: string;
  mime: string;
  bytes: number;
  /** media rows the item holds now, so the viewer can re-list its strip */
  frames: number;
  /** the vault already had these exact bytes (content-hash dedup) */
  already: boolean;
  /** this picture also became the item's grid tile */
  tile: boolean;
  note: string | null;
};
/** There is no unscoped `top_tags` command any more (#76 ruling 1): a tag list that
 *  ignores the current query shows counts the page cannot agree with, so the only
 *  survivor is the query-scoped one the sidebar uses. Nothing here may re-add a
 *  binding to a command that no longer exists. */
export const storeSourceImage = (itemId: string, url: string) =>
  invoke<StorePictureReport>("store_source_image", { itemId, url });
/** `site` records **who spells this tag** (schema v10): the site slug that uses
 *  that exact name, so `tags.site` is real provenance rather than a guess
 *  (invariant 21). Omit it for a tag you typed yourself, whose provenance is
 *  nobody's. A slug GoonFlow does not know is refused by the command. */
export const addItemTag = (
  id: string,
  name: string,
  kind?: "content" | "site" | "status",
  site?: string,
) => invoke<void>("add_item_tag", { id, name, kind: kind ?? null, site: site ?? null });
export const removeItemTag = (id: string, tagId: number) =>
  invoke<void>("remove_item_tag", { id, tagId });

// ---------- M2: sources, updates, pairing ----------
export const knownSites = () => invoke<SiteInfo[]>("known_sites");
export const getSiteSettings = () => invoke<SiteSetting[]>("get_site_settings");
export const setSiteSetting = (
  site: string,
  enabled?: boolean,
  cookie?: string,
  rateMs?: number,
) =>
  invoke<CookieVerdict | null>("set_site_setting", {
    site,
    enabled: enabled ?? null,
    cookie: cookie ?? null,
    rateMs: rateMs ?? null,
  });
/** #38: re-check the cookie already in the vault (one page fetch, polite lane). */
export const checkSiteCookie = (site: string) =>
  invoke<CookieVerdict>("check_site_cookie", { site });
/** #38: take the saved cookie back out. `set_site_setting` cannot do this — its
 * cookie argument treats "absent" as "keep what is stored" — so this is the only
 * way a stale or wrong paste leaves the vault. */
export const clearSiteCookie = (site: string) => invoke<boolean>("clear_site_cookie", { site });
export const checkUpdates = () => invoke<UpdateReport>("check_updates");
export const listUpdates = (limit = 100) => invoke<UpdateRow[]>("list_updates", { limit });
export const pairingSuggestions = (kind?: "game" | "media") =>
  invoke<PairSuggestion[]>("pairing_suggestions", { kind: kind ?? null });
export const mergeItems = (keepId: string, dropId: string) =>
  invoke<void>("merge_items", { keepId, dropId });
export const dismissPair = (aId: string, bId: string) =>
  invoke<void>("dismiss_pair", { aId, bId });

// ---------- per-item source + re-enrichment (M2.6) ----------
export const reEnrichItem = (itemId: string) =>
  invoke<EnrichReport>("re_enrich_item", { itemId });
// #36: batch re-fetch; the job strip carries progress, this is the tally
export type RefetchSummary = {
  items: number;
  enriched: number;
  sources: number;
  failed: number;
  stopped: boolean;
};
export const reEnrichItems = (itemIds: string[]) =>
  invoke<RefetchSummary>("re_enrich_items", { itemIds });

// #73: *Store selected* — a bulk action over the whole match set. The ids come from
// `searchItemIds`, so the whole query is in scope, not the loaded page. Every number
// here is real and comes from the backend (D15): `applicable` is what it could fetch,
// `stored`/`already`/`refused` partition the set, `reasons` counts every refusal, and
// `stopped`/`reached`/`remaining` name the boundary when it was cancelled.
export type BulkRefusalRow = {
  id: string;
  title: string;
  code: string;
  reason: string;
};
/** One item whose bytes **did** reach the vault and still left the user something to
 *  look at: the picture would not decode into a tile, the video has no first frame.
 *  Not a refusal — `refused` counts items nothing was stored for — this is the
 *  sentence the store path that saved the item produced, the same one the Sources
 *  button prints for one item. */
export type BulkStoreNoteRow = {
  id: string;
  title: string;
  note: string;
};
export type BulkStoreReport = {
  requested: number;
  applicable: number;
  stored: number;
  already: number;
  refused: number;
  videoStored: number;
  pictureStored: number;
  stopped: boolean;
  reached: number;
  remaining: number;
  /** reason category -> count, over every refusal; the tally is never truncated */
  reasons: [string, number][];
  /** a capped per-item detail sample; `refused` already counts them all */
  details: BulkRefusalRow[];
  detailsTruncated: boolean;
  /** every stored item the store path left a sentence for (bytes in the vault, and
   *  still nothing to draw in the grid). The list is capped like `details`; the
   *  count in `summary` is the full set. */
  notes: BulkStoreNoteRow[];
  notesTruncated: boolean;
  summary: string;
};
export const storeSelected = (itemIds: string[]) =>
  invoke<BulkStoreReport>("store_selected", { itemIds });
export const addSource = (itemId: string, url: string) =>
  invoke<string>("add_source", { itemId, url });
export const removeSource = (itemId: string, sourceId: number) =>
  invoke<void>("remove_source", { itemId, sourceId });

// ---------- launch (#18) ----------
export type LaunchPlan = {
  ok: boolean;
  exe: string | null;
  cwd: string | null;
  engine: string | null;
  note: string | null;
  pid: number | null;
};
export const previewLaunch = (itemId: string) =>
  invoke<LaunchPlan>("preview_launch", { itemId });
export const launchItem = (itemId: string) =>
  invoke<LaunchPlan>("launch_item", { itemId });
export const setLaunchPath = (itemId: string, path: string | null) =>
  invoke<void>("set_launch_path", { itemId, path });

// #122: the folder a game's files live in. `gameFolder` is asked before the button is
// drawn, so a game with nothing on disk never gets a control that cannot work (#119).
export type FolderTarget = { path: string; why: string };
export const gameFolder = (itemId: string) =>
  invoke<FolderTarget | null>("game_folder", { itemId });
export const openGameFolder = (itemId: string) =>
  invoke<FolderTarget>("open_game_folder", { itemId });

// ---------- online match suggestions (#14) ----------
export type MatchSuggestion = {
  itemId: string;
  itemTitle: string;
  site: string;
  url: string;
  title: string;
  confidence: number;
  foundAt: string;
};
export type MatchReport = {
  scanned: number;
  withSuggestions: number;
  suggestions: number;
  failures: string[];
  stopped: boolean;
};
export const findMatches = () => invoke<MatchReport>("find_matches");
export const listMatchSuggestions = (limit = 200) =>
  invoke<MatchSuggestion[]>("list_match_suggestions", { limit });
export const dismissSuggestion = (itemId: string, site: string, url: string) =>
  invoke<void>("dismiss_suggestion", { itemId, site, url });
export const clearItemSuggestions = (itemId: string) =>
  invoke<void>("clear_item_suggestions", { itemId });

// ---------- vault video storage (#16) ----------
export type VideoInfo = {
  hasSource: boolean;
  sourceSize: number | null;
  sourceKind: string | null;
  stored: boolean;
  storedSize: number | null;
};
export type VideoStoreReport = {
  storedBytes: number;
  thumbAdded: boolean;
  note: string | null;
};
export const videoInfo = (itemId: string) => invoke<VideoInfo>("video_info", { itemId });
export const storeVideo = (itemId: string) => invoke<VideoStoreReport>("store_video", { itemId });
export const removeStoredVideo = (itemId: string) =>
  invoke<void>("remove_stored_video", { itemId });

// ---------- proxy / Tor (#24) ----------
export type ProxySettings = { proxyUrl: string | null };
export const getProxy = () => invoke<ProxySettings>("get_proxy");
export const setProxy = (url: string | null) =>
  invoke<ProxySettings>("set_proxy", { url });

// ---------- panic hotkey + nuke drill (#23) ----------
export type PanicInfo = {
  hotkey: string;
  stored: string | null;
  lastDrill: string | null;
  // #41: the key is only real if registration succeeded. The UI must say so.
  armed: boolean;
  fault: string | null;
};
export const getPanicInfo = () => invoke<PanicInfo>("panic_info");
export type PanicStatus = {
  hotkey: string;
  armed: boolean;
  fault: string | null;
};
export const getPanicStatus = () => invoke<PanicStatus>("panic_status");
export const setPanicHotkey = (hotkey: string | null) =>
  invoke<PanicInfo>("set_panic_hotkey", { hotkey });
export const nukeDrill = () => invoke<string>("nuke_drill");

// ---------- scrubber (#23) ----------
export type ScrubReport = {
  webviewCleared: boolean;
  thumbcacheRemoved: number;
  thumbcacheLocked: number;
  mediaFolderThumbs: number;
};
export type ScrubSettings = { scrubOnLock: boolean };
export const scrubNow = () => invoke<ScrubReport>("scrub_now");
export const getScrubSettings = () => invoke<ScrubSettings>("get_scrub_settings");
export const setScrubOnLock = (on: boolean) =>
  invoke<ScrubSettings>("set_scrub_on_lock", { on });

// ---------- playback (#108) ----------
/** How a clip plays, kept with the vault. The defaults are what the viewer's markup did
 *  before there was a setting: loop and controls on, sound on (so `muted` off). */
export type PlaybackSettings = {
  loopVideo: boolean;
  showControls: boolean;
  muted: boolean;
};
export const getPlaybackSettings = () => invoke<PlaybackSettings>("get_playback_settings");
export const setPlaybackSettings = (s: PlaybackSettings) =>
  invoke<PlaybackSettings>("set_playback_settings", {
    loopVideo: s.loopVideo,
    showControls: s.showControls,
    muted: s.muted,
  });

// ---------- media on disk (#75 + #102) ----------
/** Where a clip's bytes live: in the vault, or as plain files under `folder` when they are
 *  game or animated content over `thresholdMb`. `folder` empty is the rule off. */
export type MediaStoreSettings = {
  folder: string;
  subfolder: string;
  thresholdMb: number;
  defaultThresholdMb: number;
  onDiskRows: number;
  onDiskBytes: number;
};
export const getMediaStoreSettings = () =>
  invoke<MediaStoreSettings>("get_media_store_settings");
export const setMediaStoreFolder = (folder: string | null) =>
  invoke<MediaStoreSettings>("set_media_store_folder", { folder });
export const setMediaStoreThreshold = (mb: number) =>
  invoke<MediaStoreSettings>("set_media_store_threshold", { mb });

// ---------- browser profile location (#101) ----------
/** Where this machine keeps the webview's profile (`EBWebView` inside `path`). The
 *  default is the app's own data folder; a chosen folder replaces it. A move asked for
 *  here runs at the next app start, while no window holds the folder. */
export type ProfileInfo = {
  path: string;
  defaultPath: string;
  isDefault: boolean;
  pending: { from: string; to: string } | null;
  failed: { to: string; reason: string } | null;
  note: string | null;
};
export const getProfileLocation = () => invoke<ProfileInfo>("get_profile_location");
export const setProfileLocation = (folder: string | null) =>
  invoke<ProfileInfo>("set_profile_location", { folder });

// ---------- deniability / decoy chrome (#27) ----------
export type ChromeInfo = { decoy: string | null };
export const getChrome = () => invoke<ChromeInfo>("get_chrome");
export const setChrome = (title: string | null) =>
  invoke<ChromeInfo>("set_chrome", { title });

// ---------- archive extraction (#17, rar added by #137) ----------
export type ExtractPlan = {
  /** the archive that would be unpacked: a `.zip`, or since #137 a `.rar` */
  archive: string;
  dest: string;
  alreadyExtracted: boolean;
};
export type ExtractReport = {
  dest: string;
  entries: number;
  bytes: number;
  sourceAdded: boolean;
  note: string | null;
};
export const extractPlan = (itemId: string) =>
  invoke<ExtractPlan | null>("extract_plan", { itemId });
export const extractGame = (itemId: string) =>
  invoke<ExtractReport>("extract_game", { itemId });

// ---------- archive contents (#94) ----------
export type ArchiveEntry = {
  name: string;
  /** what the archive's own index says the entry unpacks to; 0 is what a streamed
   *  zip says before it has written its data, and it is printed as 0 */
  bytes: number;
  /** size as stored in the archive */
  packed: number;
  media: "picture" | "video" | "other" | "dir";
  /** the mime the entry's **name** claims. A name is a claim: the bytes decide
   *  what an entry is when one is read (#46) */
  mime: string | null;
  /** why this entry cannot be read as it stands, in one line */
  problem: string | null;
};
export type ArchiveContents = {
  /** the container’s file name. Its folder is deliberately not sent: the
   *  listing is fetched on every dialog open and a page can do nothing with a path
   *  (#79’s rule, inherited by #94) */
  label: string;
  container: "zip" | "rar" | "7z" | "unknown";
  /** false means this build has no reader for this container at all, which is a
   *  different answer from an empty archive and is said in notes */
  readable: boolean;
  entries: ArchiveEntry[];
  pictures: number;
  videos: number;
  other: number;
  problems: number;
  notes: string[];
};
export type ArchiveFrame = {
  name: string;
  kind: "picture" | "video" | "other" | "dir";
  mime: string | null;
  /** inline bytes for a still, base64 — the shape a vault frame arrives in */
  data: string | null;
  /** a session-stream url for a video; nothing is written out to get it */
  play: string | null;
  note: string | null;
};
export const archiveContents = (itemId: string) =>
  invoke<ArchiveContents[]>("archive_contents", { itemId });
export const archiveEntry = (itemId: string, archiveIndex: number, entry: string) =>
  invoke<ArchiveFrame>("archive_entry", { itemId, archiveIndex, entry });

// ---------- mods / tools (#25) ----------
export type ModRow = {
  id: number;
  name: string;
  kind: "mtool" | "cheat" | "other" | "dll";
  path: string;
  args: string;
  createdAt: string;
  status: "linked" | "applied";
  manifest: string | null;
};
export type ModLaunch = {
  ok: boolean;
  exe: string | null;
  args: string[];
  cwd: string | null;
  note: string | null;
  /// text the app put on the clipboard for the user (NW.js MTool hand-off)
  clipboard: string | null;
  pid: number | null;
};
export const listMods = (itemId: string) => invoke<ModRow[]>("list_mods", { itemId });
export const addMod = (
  itemId: string,
  name: string,
  kind: string,
  path: string,
  args: string,
) => invoke<ModRow>("add_mod", { itemId, name, kind, path, args });
export const deleteMod = (itemId: string, modId: number) =>
  invoke<void>("delete_mod", { itemId, modId });
export const launchMod = (itemId: string, modId: number) =>
  invoke<ModLaunch>("launch_mod", { itemId, modId });
export const applyMod = (itemId: string, modId: number) =>
  invoke<ModRow>("apply_mod", { itemId, modId });
export const revertMod = (itemId: string, modId: number) =>
  invoke<string[]>("revert_mod", { itemId, modId });

// ---------- activity (jobs) ----------
export const listJobs = () => invoke<JobInfo[]>("list_jobs");
export const cancelJob = (id: number) => invoke<void>("cancel_job", { id });
