<script lang="ts">
  // Shared editor. Pipeline fields (status/version/circle/complete) render only
  // for games — a booru post has no "wishlist" state and no "I finished it"
  // marker (D14 + field report #2: "Complete has nothing to do with them").
  // M2.6 also adds the source editor: attach/remove source links and re-fetch
  // metadata, so a folder-only game can be pointed at its DLsite/f95 page.
  //
  // #43: all of that on one screen measured ~40 inputs and dwarfed the window.
  // So the dialog opens as a read-only view of the facts, grouped into folded
  // sections, and the form appears only when Edit is pressed. Deliberately not
  // a viewer-only mode: everything that is an *action* rather than a field edit
  // (launch, re-fetch, link a source, add a tag or a recipe, extract, store a
  // video copy) stays reachable while reading. Only changing stored field
  // values needs Edit mode.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    addItemTag,
    addMod,
    addSource,
    applyMod,
    archiveContents,
    archiveEntry,
    deleteItem,
    deleteMod,
    gameFolder,
    getItem,
    getSourceImages,
    launchItem,
    launchMod,
    listMods,
    openGameFolder,
    previewLaunch,
    removeItemTag,
    removeSource,
    reEnrichItem,
    setComplete,
    setLaunchPath,
    removeStoredVideo,
    revertMod,
    extractGame,
    extractPlan,
    storeSourceImage,
    storeVideo,
    updateItem,
    videoInfo,
    type ArchiveContents,
    type ArchiveEntry,
    type ArchiveFrame,
    type CandidateImage,
    type EnrichReport,
    type ExtractPlan,
    type FolderTarget,
    type ItemDetail,
    type ItemSummary,
    type LaunchPlan,
    type ModRow,
    type VideoInfo,
  } from "../lib/api";
  // one-shot results ("stored image/webp, 240 KB", "could not save") are toasts
  // now, so they no longer take a line inside the section they came from
  import { bad, info, toast } from "../lib/toast.svelte";
  import { answerJob, noteJobStart } from "../lib/activity.svelte";
  import { evictMedia } from "../lib/mediacache.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import Section from "./Section.svelte";

  let {
    item,
    onClose,
    onChanged,
  }: {
    item: ItemSummary;
    onClose: () => void;
    onChanged: () => void;
  } = $props();

  const isGame = $derived(item.kind === "game");

  // #43: the dialog opens as a view, Edit switches to the form, a successful
  // Save goes back to the view. Callers keep passing the same three props.
  let editing = $state(false);

  // The modal is mounted per item, so capturing the prop's initial values here
  // is exactly what we want.
  // svelte-ignore state_referenced_locally
  let title = $state(item.title);
  let circle = $state("");
  // svelte-ignore state_referenced_locally
  let status = $state(item.status);
  // svelte-ignore state_referenced_locally
  let version = $state(item.version ?? "");
  let complete = $state(false);
  // notes were read-only until #43: the dialog now has a Notes section, and a
  // section you can only look at is not an editor
  let notes = $state("");

  // What the vault holds right now. Leaving a draft behind must never be
  // silent (#43), so "unsaved changes" is a comparison against these values
  // and discarding restores them.
  // svelte-ignore state_referenced_locally
  let saved = $state({
    title: item.title,
    circle: "",
    status: item.status,
    version: item.version ?? "",
    complete: false,
    notes: "",
  });

  const dirty = $derived(
    title !== saved.title ||
      circle !== saved.circle ||
      status !== saved.status ||
      version !== saved.version ||
      complete !== saved.complete ||
      notes !== saved.notes,
  );

  let newTag = $state("");
  let error = $state<string | null>(null);
  let detail = $state<ItemDetail | null>(null);
  let saving = $state(false);
  let confirming = $state(false);
  // #43: leaving Edit mode with unsaved edits is its own confirmation, because
  // the repo dropped window.confirm() in favour of in-app dialogs (#6)
  let discardFor = $state<null | "close" | "view">(null);

  // source editing
  let newSource = $state("");
  let enriching = $state(false);
  let enrichReport = $state<EnrichReport | null>(null);

  // #53: the pictures a source page offered, kept as candidates. Nothing was
  // downloaded to build this list - the default stays one cover per clip - and
  // each row has its own Store action, so pulling the art the user actually wants
  // is one polite fetch per chosen picture instead of a mirror of the thread.
  let images = $state<CandidateImage[]>([]);
  let storingImage = $state<string | null>(null);
  let showAllImages = $state(false);
  // a page can offer 100+ attachments; the section shows a screenful and says so
  const IMAGE_PAGE = 24;

  // launch (#18, games only)
  let launchPlan = $state<LaunchPlan | null>(null);
  let launching = $state(false);

  // #122: the folder this game's files are in. Asked before **Open Folder** is drawn, so
  // a game with nothing on disk gets no control that cannot work — the shape #119 shipped.
  let folder = $state<FolderTarget | null>(null);
  let openingFolder = $state(false);

  // archive extraction + folder linking (#17 zip, #137 rar; games only)
  let xplan = $state<ExtractPlan | null>(null);
  let extracting = $state(false);
  let confirmExtract = $state(false);

  // #94: what the archive sources of this item hold. A listing reads only the
  // container's index, so it is cheap enough to run whenever the dialog opens, and
  // it runs for every kind of item — an art pack in a zip is a gallery, not a game.
  let archives = $state<ArchiveContents[]>([]);
  const ARCHIVE_PAGE = 24;
  let showAllArchive = $state(false);
  let readingArchive = $state<string | null>(null);
  // One entry open at a time: a hundred pictures in a zip would otherwise be a
  // hundred unpacked bodies sitting in the webview.
  let openArchive = $state<{ key: string; frame: ArchiveFrame } | null>(null);

  // mods / tool recipes (#25, games only)
  let mods = $state<ModRow[]>([]);
  let modKind = $state<"mtool" | "cheat" | "other" | "dll">("mtool");
  let modName = $state("");
  let modPath = $state("");
  let modArgs = $state("");
  let launchingMod = $state<number | null>(null);

  // vault video storage (#16, media only, strictly opt-in)
  let vinfo = $state<VideoInfo | null>(null);
  let storing = $state(false);
  let confirmStore = $state(false);

  // read-only facts for view mode; until get_item lands, the summary the caller
  // already had is a good enough placeholder
  const vTitle = $derived(detail?.title ?? item.title);
  const vStatus = $derived(detail?.status ?? item.status);
  const vVersion = $derived(detail?.version ?? item.version ?? "");
  const vCircle = $derived(detail?.circle ?? "");
  const vNotes = $derived(detail?.notes ?? "");
  const tags = $derived(detail?.tags ?? []);
  const sources = $derived(detail?.sources ?? []);
  const isComplete = $derived(
    tags.some((t) => t.name === "complete" && t.typeKey === "user_status"),
  );

  // how many paths the Files section really shows, so a closed section still
  // says something (#43)
  const fileFacts = $derived(
    (launchPlan?.ok ? 1 : 0) +
      (launchPlan?.cwd ? 1 : 0) +
      (detail?.launchPath ? 1 : 0) +
      (xplan ? 2 : 0) +
      (vinfo?.stored || vinfo?.hasSource ? 1 : 0),
  );

  // a folded Technical header still names the pipeline facts inside it, so
  // nothing is hidden blindly (#43, D16)
  const techHint = $derived(
    editing
      ? `— ${status}${version ? ` v${version}` : ""}${complete ? " · complete" : ""}`
      : `— ${vStatus}${vVersion ? ` v${vVersion}` : ""}${isComplete ? " · complete" : ""}`,
  );

  // one dialog on screen at a time: a nested ConfirmDialog owns the keys, so a
  // second Escape must not queue another question
  const asking = $derived(
    confirming || confirmExtract || confirmStore || discardFor !== null,
  );

  onMount(async () => {
    try {
      const d = await getItem(item.id);
      if (d) {
        detail = d;
        circle = d.circle ?? "";
        notes = d.notes ?? "";
        complete = d.tags.some((t) => t.name === "complete" && t.typeKey === "user_status");
        saved = {
          title: d.title,
          circle: d.circle ?? "",
          status: d.status,
          version: d.version ?? "",
          complete,
          notes: d.notes ?? "",
        };
      }
      // #53: what pictures the source pages offered. Games too - an f95 thread
      // clip is a game item whose art lives in attachments.
      await loadImages();
      // #94: what this item's archives hold. An item with no archive source
      // answers a refusal, which is the same visible nothing as having none.
      try {
        archives = await archiveContents(item.id);
      } catch {
        // advisory, like the launch preview beside it
      }
      if (isGame) {
        try {
          launchPlan = await previewLaunch(item.id);
        } catch {
          // launch preview is advisory; ignore
        }
        try {
          xplan = await extractPlan(item.id);
        } catch {
          // advisory too
        }
        try {
          mods = await listMods(item.id);
        } catch {
          // advisory too
        }
        await refreshFolder();
      } else {
        try {
          vinfo = await videoInfo(item.id);
        } catch {
          // advisory too
        }
      }
    } catch (e) {
      error = String(e);
    }
  });

  function restoreSaved() {
    title = saved.title;
    circle = saved.circle;
    status = saved.status;
    version = saved.version;
    complete = saved.complete;
    notes = saved.notes;
  }

  /** leaving Edit mode either needs no apology or an explicit one (#43) */
  function leaveEditor(where: "close" | "view") {
    if (editing && dirty) {
      discardFor = where;
      return;
    }
    restoreSaved();
    if (where === "close") onClose();
    else editing = false;
  }

  function requestClose() {
    if (asking) return;
    leaveEditor("close");
  }

  /** #43: leave Edit mode and **stay in the entry**. The edit footer used to offer
   * Save and a second button that closed the whole dialog, so the only way out of
   * the form was to save or to throw the entry away — the path back to the view
   * (`leaveEditor("view")`) existed and nothing called it. Cancel now means
   * cancel the edit, and unsaved field changes still ask first. */
  function requestCancelEdit() {
    if (asking) return;
    leaveEditor("view");
  }

  function requestEdit() {
    error = null;
    editing = true;
  }

  function doDiscard() {
    const where = discardFor;
    discardFor = null;
    if (where === null) return;
    restoreSaved();
    if (where === "close") onClose();
    else editing = false;
  }

  async function save() {
    if (saving) return;
    // #37: an empty title is how an import goes unfindable; refuse it here
    // instead of writing a blank row the grid can barely show
    if (!title.trim()) {
      error = "Title can't be empty — nothing would be saved.";
      return;
    }
    saving = true;
    error = null;
    try {
      // media has no real status — send the existing one through untouched
      await updateItem(
        item.id,
        title,
        circle || null,
        isGame ? status : item.status,
        version || null,
        notes,
      );
      await setComplete(item.id, isGame ? complete : false);
      saved = { title, circle, status, version, complete, notes };
      // the view must show what the vault now holds, not what was typed
      const d = await getItem(item.id);
      if (d) detail = d;
      editing = false;
      onChanged();
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }

  async function addTag() {
    if (!newTag.trim()) return;
    try {
      await addItemTag(item.id, newTag.trim());
      newTag = "";
      detail = await getItem(item.id);
      onChanged();
    } catch (e) {
      error = String(e);
    }
  }

  async function dropTag(tagId: number) {
    try {
      await removeItemTag(item.id, tagId);
      detail = await getItem(item.id);
      onChanged();
    } catch (e) {
      error = String(e);
    }
  }

  async function attachSource() {
    const url = newSource.trim();
    if (!url) return;
    try {
      const site = await addSource(item.id, url);
      info(`linked to ${site}`);
      newSource = "";
      detail = await getItem(item.id);
      onChanged();
    } catch (e) {
      bad(String(e));
    }
  }

  async function detachSource(sourceId: number) {
    try {
      await removeSource(item.id, sourceId);
      detail = await getItem(item.id);
      onChanged();
    } catch (e) {
      bad(String(e));
    }
  }

  async function refetch() {
    if (enriching) return;
    enriching = true;
    enrichReport = null;
    // The report belongs in this dialog, where there is room for a source list, so this view
    // answers the run and the strip keeps quiet about that job (#88). The strip still shows it
    // *running*, with its Stop control, which is what a fetch that takes minutes needs.
    noteJobStart("enrich", true);
    try {
      enrichReport = await reEnrichItem(item.id);
      detail = await getItem(item.id);
      // #53: a re-fetch is also how the candidate list gets refreshed - threads
      // gain attachments over time, and a stale list would hide the newest one.
      await loadImages();
      onChanged();
    } catch (e) {
      bad(String(e));
    } finally {
      enriching = false;
    }
  }

  /** #53: what the last fetch found for this item. Advisory: a vault that locks
   * mid-load just leaves the list empty. */
  async function loadImages() {
    try {
      images = await getSourceImages(item.id);
    } catch {
      images = [];
    }
  }

  /** #53: store one chosen picture. The backend runs this as a job - a line in
   * the activity strip, a Stop button, given up on by Lock or Nuke - through the
   * site's rate lane, and it types the bytes by sniffing them, so a blocked
   * hotlink page never enters the vault pretending to be a jpg. */
  async function storeImage(url: string) {
    if (storingImage) return;
    storingImage = url;
    noteJobStart("image", true);
    try {
      const r = await storeSourceImage(item.id, url);
      // The line is what happened to *these bytes*; why a repeat costs nothing is the
      // explanation behind the click (#88).
      answerJob(
        "image",
        r.already
          ? "these exact bytes were already in the vault"
          : `stored ${r.mime}, ${Math.max(1, Math.round(r.bytes / 1024))} KB${r.tile ? ", and it became the grid tile" : ""}`,
        r.already ? ["stored once, deduped by content hash"] : [],
      );
      evictMedia([item.id]);
      detail = await getItem(item.id);
      await loadImages();
      onChanged();
    } catch (e) {
      bad(String(e));
    } finally {
      storingImage = null;
    }
  }

  /** #53: attachment urls are long, and their tail is what identifies them. The
   * full url stays on the element for hover and for the store call itself. */
  function shortUrl(url: string): string {
    const tail = url.split("/").pop() ?? url;
    return tail.length > 46 ? `…${tail.slice(-45)}` : tail;
  }

  async function doLaunch() {
    if (launching) return;
    launching = true;
    try {
      const r = await launchItem(item.id);
      launchPlan = r;
      if (r.ok) {
        // The launch is the value this row shows and the value the games grid now orders
        // itself by, so both are re-read rather than left showing the second before it (#125).
        detail = await getItem(item.id);
        onChanged();
      }
      toast(
        r.ok ? `launched${r.pid ? ` (pid ${r.pid})` : ""} — ${r.exe}` : (r.note ?? "the launch did not start, and gave no reason"),
        r.ok ? "info" : "warn",
      );
    } catch (e) {
      bad(String(e));
    } finally {
      launching = false;
    }
  }

  async function chooseLauncher() {
    const path = await open({
      title: "Pick this game's launcher .exe",
      filters: [{ name: "Executable", extensions: ["exe"] }],
    });
    if (typeof path !== "string") return;
    try {
      await setLaunchPath(item.id, path);
      launchPlan = await previewLaunch(item.id);
      await refreshFolder();
      info("saved as this game's launcher");
    } catch (e) {
      bad(String(e));
    }
  }

  async function clearLauncher() {
    try {
      await setLaunchPath(item.id, null);
      launchPlan = await previewLaunch(item.id);
      await refreshFolder();
      info("launcher override cleared");
    } catch (e) {
      bad(String(e));
    }
  }

  async function doExtract() {
    if (extracting) return;
    extracting = true;
    noteJobStart("extract", true);
    try {
      const r = await extractGame(item.id);
      // The count is the line; where the bytes went is a path, and a path is never a line.
      answerJob(
        "extract",
        `extracted ${r.entries} entries` + (r.sourceAdded ? " · folder linked as a source" : ""),
        [r.dest, ...(r.note ? [r.note] : [])],
        r.note ? "warn" : "info",
      );
      launchPlan = await previewLaunch(item.id);
      xplan = await extractPlan(item.id);
      detail = await getItem(item.id);
      // The extracted folder is now the game's folder, so the button follows it.
      await refreshFolder();
      onChanged();
    } catch (e) {
      bad(String(e));
    } finally {
      extracting = false;
    }
  }

  // #122: where this game lives on disk, straight from the vault. Advisory like the
  // launch preview beside it: no folder is not an error, it is the button not appearing.
  async function refreshFolder() {
    try {
      folder = await gameFolder(item.id);
    } catch {
      folder = null;
    }
  }

  async function doOpenFolder() {
    if (openingFolder) return;
    openingFolder = true;
    try {
      const t = await openGameFolder(item.id);
      folder = t;
      info(`opened ${t.path}`);
    } catch (e) {
      bad(String(e));
    } finally {
      openingFolder = false;
    }
  }

  const KIND_HINT: Record<string, string> = {
    mtool: "starts MTool with this game; MTool does the injecting",
    cheat: "starts the tool; attach to the game inside it (Cheat Engine)",
    other: "starts the tool with the arguments below ({game} = the game's exe)",
    dll: "deployed into the game folder on Apply — originals kept as .flowbak, one-click Revert",
  };

  async function pickModPayload(asFolder: boolean) {
    const p = asFolder
      ? await open({ multiple: false, directory: true })
      : await open({
          multiple: false,
          filters:
            modKind === "dll"
              ? [{ name: "Mod payload", extensions: ["zip", "dll"] }]
              : [{ name: "Executable", extensions: ["exe"] }],
        });
    if (typeof p === "string") modPath = p;
  }

  async function doAddMod() {
    try {
      await addMod(item.id, modName, modKind, modPath, modArgs);
      mods = await listMods(item.id);
      modName = modPath = modArgs = "";
      info("recipe added");
      onChanged();
    } catch (e) {
      bad(String(e));
    }
  }

  async function doDeleteMod(m: ModRow) {
    try {
      await deleteMod(item.id, m.id);
      mods = await listMods(item.id);
    } catch (e) {
      bad(String(e));
    }
  }

  async function doLaunchMod(m: ModRow) {
    if (launchingMod !== null) return;
    launchingMod = m.id;
    try {
      const r = await launchMod(item.id, m.id);
      info(`started ${m.name}`, r.note ? [r.note] : undefined);
    } catch (e) {
      bad(String(e));
    } finally {
      launchingMod = null;
    }
  }

  async function doApplyMod(m: ModRow) {
    try {
      const r = await applyMod(item.id, m.id);
      mods = await listMods(item.id);
      info(`deployed ${m.name}`, ["originals kept as .flowbak"]);
      void r;
      onChanged();
    } catch (e) {
      bad(String(e));
    }
  }

  async function doRevertMod(m: ModRow) {
    try {
      const log = await revertMod(item.id, m.id);
      mods = await listMods(item.id);
      info(log.length ? `reverted with notes: ${log.join("; ")}` : `reverted ${m.name}`);
      onChanged();
    } catch (e) {
      bad(String(e));
    }
  }

  /** an entry's size in the unit that fits it; a 40 KB picture is not "0.0 MB" */
  function entrySize(n: number): string {
    if (n >= 1024 * 1024) return mb(n);
    if (n >= 1024) return `${(n / 1024).toFixed(0)} KB`;
    return `${n} B`;
  }

  /**
   * Read one entry of one archive and show it (#94). Nothing is extracted: the still
   * arrives as inline bytes and the video plays from the session stream, so the
   * game's own folder and its archive stay exactly as they are. Pressing the entry
   * that is already open closes it. The key is the archive's index and the entry's
   * position in the listing rather than its name, because a zip is allowed two
   * entries with the same name and a name-keyed preview would light up both rows.
   */
  async function openArchiveEntry(at: number, i: number, e: ArchiveEntry) {
    const key = `${at}:${i}`;
    if (openArchive?.key === key) {
      openArchive = null;
      return;
    }
    readingArchive = key;
    try {
      openArchive = { key, frame: await archiveEntry(item.id, at, e.name) };
    } catch (err) {
      bad(String(err));
    } finally {
      readingArchive = null;
    }
  }

  function mb(n: number | null): string {
    return n ? `${(n / (1024 * 1024)).toFixed(1)} MB` : "unknown size";
  }

  async function doStoreVideo() {
    if (storing) return;
    storing = true;
    // The strip shows the job running with its Stop button, so a toast announcing that the
    // store has begun is a second message about one action (#88).
    noteJobStart("video", true);
    try {
      const r = await storeVideo(item.id);
      answerJob(
        "video",
        `stored ${mb(r.storedBytes)} in the vault` +
          (r.thumbAdded ? " · first-frame thumbnail added" : ""),
        r.note ? [r.note] : [],
        r.note ? "warn" : "info",
      );
      vinfo = await videoInfo(item.id);
      onChanged();
    } catch (e) {
      bad(String(e));
    } finally {
      storing = false;
    }
  }

  async function doRemoveVideo() {
    try {
      await removeStoredVideo(item.id);
      info("stored copy removed — the link is untouched");
      vinfo = await videoInfo(item.id);
      onChanged();
    } catch (e) {
      bad(String(e));
    }
  }

  async function remove() {
    if (!confirming) {
      confirming = true;
      return;
    }
    try {
      await deleteItem(item.id);
      evictMedia([item.id]);
      onClose();
      onChanged();
    } catch (e) {
      error = String(e);
    }
  }

  function when(epoch: string): string {
    const n = Number(epoch);
    return Number.isFinite(n) && n > 0 ? new Date(n * 1000).toLocaleString() : "—";
  }
</script>

<div
  class="modal-backdrop"
  role="presentation"
  onclick={requestClose}
  onkeydown={(e) => e.key === "Escape" && requestClose()}
>
  <!-- #45: header, body and footer are three real parts. The action row used
       to be position: sticky (it painted over the fields as they scrolled
       underneath) and its four nowrap buttons were wider than the card, so the
       whole card scrolled sideways. The body scrolls on its own now, and the
       footer's buttons wrap onto a second row when the card is narrow. -->
  <!-- #43: every key except Escape stays inside the card so the grid behind
       cannot react to typing; Escape is let through on purpose - the sections
       are native details/summary, which only answer Enter and Space, so a
       focused section header can never swallow the key that closes the dialog. -->
  <div
    class="modal card modal-editor"
    role="dialog"
    tabindex="-1"
    onclick={(e) => e.stopPropagation()}
    onkeydown={(e) => {
      if (e.key !== "Escape") e.stopPropagation();
    }}
  >
    <div class="modal-head">
      <h1>{editing ? "Edit item" : vTitle}</h1>
      <p class="sub">{item.kind} · imported {when(item.updatedAt)}</p>
      {#if editing && dirty}
        <p class="dirty-flag">unsaved changes</p>
      {/if}
    </div>

    <div class="modal-body">
      <Section
        title="Overview"
        hint="— what this entry is and how it starts"
        open={true}
      >
        {#if editing}
          <label for="ed-title">Title</label>
          <input id="ed-title" type="text" bind:value={title} />
          {#if isGame}
            <label for="ed-circle">Circle / developer</label>
            <input id="ed-circle" type="text" bind:value={circle} />
          {/if}
        {:else}
          <div class="fact-row">
            <span class="fact-key">Kind</span>
            <span class="fact-val">{item.kind}</span>
          </div>
          {#if isGame}
            <div class="fact-row">
              <span class="fact-key">Circle / dev</span>
              <span class="fact-val">{vCircle || "not recorded"}</span>
            </div>
          {/if}
          {#if detail?.originalTitle && detail.originalTitle !== vTitle}
            <div class="fact-row">
              <span class="fact-key">As imported</span>
              <span class="fact-val path">{detail.originalTitle}</span>
            </div>
          {/if}
        {/if}

        {#if isGame}
          <div class="field-label">
            Launch
            <span class="hint">— {launchPlan?.engine ? `detected ${launchPlan.engine}` : "start it from the library"}</span>
          </div>
          {#if detail}
            <div class="fact-row">
              <span class="fact-key">Last launched</span>
              {#if detail.lastLaunched}
                <span class="fact-val">{when(String(detail.lastLaunched))}</span>
              {:else}
                <span
                  class="fact-val"
                  title="only a launch this app started itself is recorded; one opened by hand is not"
                >
                  never
                </span>
              {/if}
            </div>
          {/if}
          {#if launchPlan?.note && !launchPlan?.ok}
            <p class="hint">{launchPlan.note}</p>
          {/if}
          <div class="row">
            <button class="primary" disabled={launching || !launchPlan?.ok} onclick={doLaunch}>
              {launching ? "Launching…" : "▶ Launch"}
            </button>
            {#if xplan && !launchPlan?.ok}
              <button class="primary" disabled={extracting} onclick={() => (confirmExtract = true)}>
                {extracting ? "Extracting… (see strip)" : "Extract…"}
              </button>
            {/if}
            {#if folder}
              <button onclick={doOpenFolder} title={`${folder.why} — ${folder.path}`}>
                {openingFolder ? "Opening…" : "Open Folder"}
              </button>
            {/if}
            {#if editing}
              <button onclick={chooseLauncher} title="If auto-detect picked the wrong .exe, point at the right one">
                Set launcher…
              </button>
              {#if detail?.launchPath}
                <button class="ghost" onclick={clearLauncher}>Clear override</button>
              {/if}
            {/if}
          </div>
        {/if}
      </Section>

      <Section
        title="Sources"
        count={sources.length}
        hint="— link the page, then re-fetch art/tags"
      >
        {#if sources.length > 0}
          {#each sources as s (s.id)}
            <div class="source-row">
              <span class="chip">{s.site}</span>
              <code>{s.url}</code>
              {#if editing}
                <button class="chip-x" title="detach this source" onclick={() => detachSource(s.id)}>×</button>
              {:else if s.fetchedAt}
                <span class="hint">fetched {when(s.fetchedAt)}</span>
              {/if}
            </div>
          {/each}
        {:else}
          <p class="hint">No sources yet.</p>
        {/if}
        <div class="row">
          <input type="text" placeholder="paste a source URL, press Enter" bind:value={newSource} onkeydown={(e) => e.key === "Enter" && attachSource()} />
          <button onclick={attachSource}>Link source</button>
        </div>
        <div class="row">
          <button onclick={refetch} disabled={enriching}>{enriching ? "Re-fetching…" : "Re-fetch metadata"}</button>
          <span class="hint">asks each source above again; nothing is merged by itself</span>
        </div>
        {#if enrichReport}
          <p class="report-inline">
            {enrichReport.enriched}/{enrichReport.sources} sources gave something
            {#if enrichReport.stopped}(stopped){/if}
          </p>
          {#if enrichReport.failures.length > 0}
            <details class="details">
              <summary>{enrichReport.failures.length} source problem{enrichReport.failures.length === 1 ? "" : "s"}</summary>
              <ul>
                {#each enrichReport.failures as f}
                  <li><code>{f.url}</code> — {f.reason}</li>
                {/each}
              </ul>
            </details>
          {/if}
          {#each enrichReport.notes as n}
            <p class="hint">{n}</p>
          {/each}
        {/if}
        {#if images.length > 0}
          <!-- #53: the attachments the last fetch found. They are candidates, not
               vault contents: the clip still downloaded one cover, and every
               picture here costs one deliberate, polite fetch when it is pressed. -->
          <p class="hint">
            {images.length} picture{images.length === 1 ? "" : "s"} this page offered
            — storing one fetches only that one
          </p>
          {#each images.slice(0, showAllImages ? images.length : IMAGE_PAGE) as im (im.url)}
            <div class="source-row">
              <code title={im.url}>{shortUrl(im.url)}</code>
              {#if im.storedAt}
                <span class="chip">stored {when(im.storedAt)}</span>
              {:else}
                <button
                  onclick={() => storeImage(im.url)}
                  disabled={storingImage !== null}
                  title="fetch this one picture through the site's polite lane"
                >
                  {storingImage === im.url ? "Storing…" : "Store"}
                </button>
              {/if}
            </div>
          {/each}
          {#if images.length > IMAGE_PAGE}
            <div class="row">
              <button class="ghost" onclick={() => (showAllImages = !showAllImages)}>
                {showAllImages ? "Show fewer" : `Show all ${images.length}`}
              </button>
              <span class="hint">
                {images.filter((i) => i.storedAt).length} of {images.length} stored
              </span>
            </div>
          {/if}
        {/if}
      </Section>

      {#if archives.length > 0}
        <Section
          title="Archive contents"
          count={archives.length}
          hint="— read inside the container; nothing is written out"
        >
          {#each archives as a, at (at)}
            <div class="field-label">
              {a.label}
              <span class="hint">
                — {a.container}, {a.pictures} picture{a.pictures === 1 ? "" : "s"},{" "}
                {a.videos} video{a.videos === 1 ? "" : "s"}
                {#if a.problems}, {a.problems} that cannot be read{/if}
              </span>
            </div>
            {#each a.notes as n}
              <p class="hint">{n}</p>
            {/each}
            {#if a.readable && a.entries.length > 0}
              {#each a.entries.slice(0, showAllArchive ? a.entries.length : ARCHIVE_PAGE) as e, i (i)
              }
                {@const key = `${at}:${i}`}
                <div class="source-row">
                  {#if e.problem}
                    <code title={e.name}>{e.name}</code>
                    <span class="hint" title={e.problem}>{e.problem}</span>
                  {:else if e.media === "picture" || e.media === "video"}
                    <button
                      class="ghost"
                      disabled={readingArchive !== null}
                      onclick={() => openArchiveEntry(at, i, e)}
                      title="read this entry into memory; nothing is written to disk"
                    >
                      {readingArchive === key ? "Reading…" : e.name}
                    </button>
                    <span class="hint">{entrySize(e.bytes)}</span>
                  {:else}
                    <code title={e.name}>{e.name}</code>
                    <span class="hint">{entrySize(e.bytes)}</span>
                  {/if}
                </div>
                {#if openArchive?.key === key}
                  <div class="archive-preview">
                    {#if openArchive.frame.data && openArchive.frame.mime}
                      <img
                        src={`data:${openArchive.frame.mime};base64,${openArchive.frame.data}`}
                        alt={e.name}
                      />
                    {:else if openArchive.frame.play}
                      <!-- svelte-ignore a11y_media_has_caption -->
                      <!-- #94: the entry's bytes stream over the app's own session
                           stream; there is no file and no caption track to point at. -->
                      <video src={openArchive.frame.play} controls preload="metadata"></video>
                    {/if}
                    {#if openArchive.frame.note}
                      <p class="hint">{openArchive.frame.note}</p>
                    {/if}
                  </div>
                {/if}
              {/each}
              {#if a.entries.length > ARCHIVE_PAGE}
                <div class="row">
                  <button class="ghost" onclick={() => (showAllArchive = !showAllArchive)}>
                    {showAllArchive ? "Show fewer" : `Show all ${a.entries.length}`}
                  </button>
                  <span class="hint">{a.entries.filter((x) => !x.problem).length} can be read</span>
                </div>
              {/if}
            {/if}
          {/each}
        </Section>
      {/if}

      {#if isGame}
        <Section
          title="Mods"
          count={mods.length}
          hint="— launch recipes only; nothing is injected"
        >
          {#if mods.length}
            {#each mods as m (m.id)}
              <div class="row mod-row">
                {#if m.kind === "dll"}
                  {#if m.status === "applied"}
                    <button class="primary" disabled={launchingMod !== null} onclick={() => doRevertMod(m)}>
                      ↺ Revert {m.name}
                    </button>
                    <span class="chip">deployed</span>
                  {:else}
                    <button class="primary" disabled={launchingMod !== null} onclick={() => doApplyMod(m)}>
                      Apply {m.name}
                    </button>
                    <span class="hint mod-kind">dll · not deployed</span>
                  {/if}
                {:else}
                  <button
                    class="primary"
                    disabled={launchingMod !== null}
                    onclick={() => doLaunchMod(m)}
                    title={KIND_HINT[m.kind]}
                  >
                    {launchingMod === m.id ? "Starting…" : `▶ ${m.name}`}
                  </button>
                  <span class="hint mod-kind">{m.kind}</span>
                {/if}
                <span class="hint path mod-path" title={m.path + (m.args ? ` ${m.args}` : "")}>
                  {m.path}{#if m.args} <em>{m.args}</em>{/if}
                </span>
                {#if editing}
                  <button class="ghost" onclick={() => doDeleteMod(m)} title="remove this recipe">×</button>
                {/if}
              </div>
            {/each}
          {:else}
            <p class="hint">Nothing registered — add MTool, Cheat Engine or any patcher tool for this game.</p>
          {/if}
          <p class="hint">{KIND_HINT[modKind]}</p>
          <div class="row">
            <select bind:value={modKind}>
              <option value="mtool">MTool recipe</option>
              <option value="cheat">Cheat Engine recipe</option>
              <option value="other">Other tool</option>
              <option value="dll">DLL / patch mod (apply/revert)</option>
            </select>
            <input type="text" placeholder="name (optional)" bind:value={modName} />
          </div>
          <div class="row">
            <input
              type="text"
              class="proxy-input"
              placeholder={modKind === "dll" ? "mod zip / .dll / folder path" : "tool .exe path"}
              bind:value={modPath}
            />
            <button onclick={() => pickModPayload(false)}>
              {modKind === "dll" ? "Zip/dll…" : "Exe…"}
            </button>
            {#if modKind === "dll"}
              <button onclick={() => pickModPayload(true)}>Folder…</button>
            {/if}
          </div>
          <div class="row">
            <input
              type="text"
              class="proxy-input"
              placeholder={'extra arguments, e.g. --target "{game}" --silent'}
              bind:value={modArgs}
              onkeydown={(e) => e.key === "Enter" && modPath && doAddMod()}
            />
            <button disabled={!modPath} onclick={doAddMod}>Add recipe</button>
          </div>
        </Section>
      {/if}

      <Section
        title="Files & video"
        count={fileFacts}
        hint="— where the bytes really are"
      >
        {#if isGame}
          {#if launchPlan?.ok}
            <div class="fact-row">
              <span class="fact-key">Launches</span>
              <span class="fact-val path">{launchPlan.exe}</span>
            </div>
            {#if launchPlan.cwd}
              <div class="fact-row">
                <span class="fact-key">Working dir</span>
                <span class="fact-val path">{launchPlan.cwd}</span>
              </div>
            {/if}
          {/if}
          {#if detail?.launchPath}
            <div class="fact-row">
              <span class="fact-key">Override</span>
              <span class="fact-val path">{detail.launchPath}</span>
            </div>
          {/if}
          {#if xplan}
            <div class="fact-row">
              <span class="fact-key">Archive</span>
              <span class="fact-val path">{xplan.archive}</span>
            </div>
            <div class="fact-row">
              <span class="fact-key">Unpacks to</span>
              <span class="fact-val path">
                {xplan.dest}{#if xplan.alreadyExtracted} · that folder is already there{/if}
              </span>
            </div>
          {/if}
          {#if !launchPlan?.ok && !xplan && !detail?.launchPath}
            <p class="hint">Nothing on disk yet — add the game's folder or archive with <em>+ folder</em> / <em>+ archive</em>.</p>
          {/if}
        {:else if vinfo?.hasSource || vinfo?.stored}
          <div class="field-label">
            Video
            <span class="hint">— kept as a {vinfo?.sourceKind ?? "link"} by default</span>
          </div>
          {#if vinfo?.stored}
            <div class="fact-row">
              <span class="fact-key">In vault</span>
              <span class="fact-val path">encrypted copy · {mb(vinfo.storedSize)}</span>
            </div>
            <div class="row">
              <button class="danger" onclick={doRemoveVideo}>Remove stored copy</button>
            </div>
          {:else}
            <div class="fact-row">
              <span class="fact-key">On disk</span>
              <span class="fact-val path">
                {vinfo?.sourceKind ?? "link"} · {mb(vinfo?.sourceSize ?? null)}
              </span>
            </div>
            <div class="row">
              <button disabled={storing} onclick={() => (confirmStore = true)}>
                Store copy in vault
              </button>
            </div>
          {/if}
        {:else}
          <p class="hint">No video file tracked for this item — it is stored art only.</p>
        {/if}
      </Section>

      <Section
        title="Notes & tags"
        count={tags.length}
        hint="— the complete marker is a tag (D9)"
      >
        <label for="ed-tag">Tags</label>
        <div class="chips">
          {#if detail}
            {#each tags as t (t.id)}
              <span class="chip" class:chip-status={t.typeKey === "user_status"} class:chip-site={t.typeKey === "site_flag"}>
                {t.name}
                {#if editing}
                  <button class="chip-x" title="remove" onclick={() => dropTag(t.id)}>×</button>
                {/if}
              </span>
            {/each}
          {/if}
          {#if !detail || tags.length === 0}
            <span class="hint">No tags.</span>
          {/if}
        </div>
        <div class="row">
          <input id="ed-tag" type="text" placeholder="add a tag, press Enter" bind:value={newTag} onkeydown={(e) => e.key === "Enter" && addTag()} />
          <button onclick={addTag}>Add</button>
        </div>

        <div class="field-label">
          Notes
          <span class="hint">— what the importer or the clip wrote</span>
        </div>
        {#if editing}
          <textarea
            id="ed-notes"
            rows="4"
            bind:value={notes}
            placeholder="Your own note about this item. Clearing this and saving removes it."
          ></textarea>
        {:else}
          <p class="hint note-block">{vNotes || "No notes."}</p>
        {/if}
      </Section>

      {#if isGame}
        <Section title="Technical" hint={techHint}>
          {#if editing}
            <div class="row two-col">
              <div>
                <label for="ed-status">Status</label>
                <select id="ed-status" bind:value={status}>
                  {#each ["seen", "tracking", "wishlist", "downloaded", "played"] as s}
                    <option value={s}>{s}</option>
                  {/each}
                </select>
              </div>
              <div>
                <label for="ed-version">Version</label>
                <input id="ed-version" type="text" bind:value={version} placeholder="0.12" />
              </div>
            </div>

            <label class="inline-check">
              <input type="checkbox" bind:checked={complete} />
              ✓ Complete <span class="hint">(personal marker — never hides an update)</span>
            </label>
          {:else}
            <div class="fact-row">
              <span class="fact-key">Status</span>
              <span class="fact-val">{vStatus}</span>
            </div>
            <div class="fact-row">
              <span class="fact-key">Version</span>
              <span class="fact-val">{vVersion || "unknown"}</span>
            </div>
            <div class="fact-row">
              <span class="fact-key">Complete</span>
              <span class="fact-val">{isComplete ? "yes (your marker)" : "not marked"}</span>
            </div>
            <p class="hint">Press <em>Edit</em> to change status, version or the marker.</p>
          {/if}
        </Section>
      {/if}

      {#if error}
        <p class="error">{error}</p>
      {/if}
    </div>

    <div class="row modal-foot">
      {#if editing}
        <button class="primary" disabled={saving} onclick={save}>Save</button>
        <button
          class="ghost"
          disabled={saving}
          title="leave Edit mode and keep the entry open; field changes you never saved are thrown away, after asking"
          onclick={requestCancelEdit}
        >
          Cancel
        </button>
      {:else}
        <button class="primary" onclick={requestEdit}>Edit</button>
        <button class="ghost" onclick={requestClose}>Close</button>
      {/if}
      <button class="danger foot-danger" onclick={remove}>Remove from vault</button>
    </div>
  </div>
</div>

{#if confirmExtract && xplan}
  <ConfirmDialog
    title="Extract archive"
    message={`Unpacks ${xplan.archive} into ${xplan.dest} and links that folder so the game can launch. The archive itself is never touched, and nothing already in ${xplan.dest} is overwritten.`}
    confirmLabel="Extract"
    onConfirm={() => { confirmExtract = false; void doExtract(); }}
    onCancel={() => (confirmExtract = false)}
  />
{/if}

{#if confirmStore}
  <ConfirmDialog
    title="Store video in the vault"
    message={`This copies ${mb(vinfo?.sourceSize ?? null)} into the encrypted database. The vault (and your backups) grow accordingly; Nuke destroys this copy with everything else. The original link stays either way.`}
    confirmLabel="Store copy"
    onConfirm={() => { confirmStore = false; void doStoreVideo(); }}
    onCancel={() => (confirmStore = false)}
  />
{/if}

{#if discardFor !== null}
  <ConfirmDialog
    title={discardFor === "close" ? "Close without saving?" : "Leave the form?"}
    message="This entry has field changes that were never saved. Discarding throws them away; the vault keeps what it already has."
    confirmLabel="Discard changes"
    onConfirm={doDiscard}
    onCancel={() => (discardFor = null)}
  />
{/if}

{#if confirming}
  <ConfirmDialog
    title="Remove from vault"
    message={`Remove "${vTitle}"? Entries and vault-stored images are deleted; files on your disk are never touched.`}
    confirmLabel="Remove"
    onConfirm={remove}
    onCancel={() => (confirming = false)}
  />
{/if}
