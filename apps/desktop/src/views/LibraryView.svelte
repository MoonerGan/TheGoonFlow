<script lang="ts">
  // Shell only: tabs, the live job strip, lock, and the clip dialog.
  import { onMount } from "svelte";
  import {
    getChrome,
    getKindStats,
    getPanicStatus,
    listWindows,
    openWindow,
    type AppStatus,
    type ClipReport,
    type ChromeInfo,
    type PanicStatus,
    type WindowInfo,
  } from "../lib/api";
  import { activityTick, answerJob, startWatching, stopWatching } from "../lib/activity.svelte";
  import { info, warn } from "../lib/toast.svelte";
  import ActivityBar from "../components/ActivityBar.svelte";
  import AppDataNote from "../components/AppDataNote.svelte";
  import ClipDialog from "../components/ClipDialog.svelte";
  import SettingsPanel from "../components/SettingsPanel.svelte";
  import GamesView from "./GamesView.svelte";
  import MediaView from "./MediaView.svelte";

  let {
    status,
    onLock,
  }: {
    status: AppStatus;
    onLock: () => Promise<void>;
  } = $props();

  let tab = $state<"games" | "media" | "settings">("games");
  let clipOpen = $state(false);
  let counts = $state<Record<string, number>>({});
  // #27: a stored decoy title also dresses the in-app brand.
  let chrome = $state<ChromeInfo | null>(null);
  // #41: an unregistered panic key must be said out loud.
  let panic = $state<PanicStatus | null>(null);
  // #22: how many windows this app has. A second window shares the vault, the jobs and the
  // companion port, and keeps its own filters, scroll and viewer — the page holds all of
  // that, so opening one hands nothing over and takes nothing back.
  let windows = $state<WindowInfo[]>([]);
  let opening = $state(false);

  async function openAnotherWindow() {
    opening = true;
    try {
      const w = await openWindow();
      windows = await listWindows();
      // A window the app cannot place is still a window the user has to find, so the
      // uncertainty is said rather than swallowed.
      if (!w.placed) warn(`opened ${w.label} — the app cannot tell where it is`);
    } catch (e) {
      warn(String(e));
    } finally {
      opening = false;
    }
  }

  const gamesCount = $derived(counts["game"] ?? 0);
  const mediaCount = $derived((counts["gallery"] ?? 0) + (counts["post"] ?? 0));

  async function loadCounts() {
    try {
      counts = Object.fromEntries(await getKindStats());
    } catch {
      // locked or busy — counts stay stale for a moment
    }
  }

  $effect(() => {
    activityTick.n;
    void loadCounts();
  });

  onMount(() => {
    startWatching();
    void loadCounts();
    getPanicStatus()
      .then((p) => (panic = p))
      .catch(() => {});
    getChrome()
      .then((c) => (chrome = c))
      .catch(() => {});
    listWindows()
      .then((w) => (windows = w))
      .catch(() => {});
    // A window count that nobody refreshes is a wrong number waiting to be read: another
    // window can open or close while this one is not looking, so the count is re-read
    // whenever this window is looked at again.
    const recount = () =>
      listWindows()
        .then((w) => (windows = w))
        .catch(() => {});
    window.addEventListener("focus", recount);
    return () => {
      window.removeEventListener("focus", recount);
      stopWatching();
    };
  });

  /** A clip's outcome is one toast line (#88), and the reason the backend gave is the
   *  detail behind it (#38/#46: that note used to be thrown away). */
  function announceClip(r: ClipReport): void {
    const parts = [
      r.storedImage ? "image stored" : null,
      r.thumb ? "thumbnail made" : null,
      r.tags ? `${r.tags} tags` : null,
    ].filter((s): s is string => s !== null);
    if (!r.created) {
      info(`already in the flow as one item (${r.site})`);
      return;
    }
    // The clip dialog claimed this job, so the strip is quiet about it and this is the run's
    // one answer; a clip the browser extension started is claimed by nobody, and the strip
    // stays the answer to that one (#88).
    answerJob(
      "clip",
      `clipped from ${r.site}: "${r.title}"`,
      [...parts, ...(r.note ? [r.note] : [])],
      r.note ? "warn" : "info",
    );
  }
</script>

<div class="shell">
  <header class="topbar">
    <span class="brand">{chrome?.decoy ?? "The Goon Flow"}</span>
    <nav class="tabs">
      <button class="tab" class:active={tab === "games"} onclick={() => (tab = "games")}>
        Games <span class="count">{gamesCount}</span>
      </button>
      <button class="tab" class:active={tab === "media"} onclick={() => (tab = "media")}>
        Media <span class="count">{mediaCount}</span>
      </button>
      <button class="tab" class:active={tab === "settings"} onclick={() => (tab = "settings")}>
        Settings
      </button>
    </nav>
    <span class="spacer"></span>
    {#if panic && !panic.armed}
      <button class="pill danger" title={panic.fault ?? panic.hotkey} onclick={() => (tab = "settings")}>
        panic key not armed
      </button>
    {/if}
    <!-- #61: the same shape as the panic pill above: a capability that is not where it should be is
         said out loud, in the chrome, for as long as it is true. Settings names the folder. -->
    <AppDataNote data={status.appData} variant="pill" onclick={() => (tab = "settings")} />
    {#if status.companion}
      <span class="pill" title="companion port">:{status.companion.port}</span>
    {/if}
    <!-- #22: no key binding is claimed here. Ctrl+Shift+N is the obvious chord, and whether
         the webview runtime hands that chord to the page at all has never been measured, so
         this is a button and nothing else until it is. -->
    <button
      class="pill"
      title="open another window on this vault"
      disabled={opening}
      onclick={openAnotherWindow}
    >
      Window{#if windows.length > 1}
        <span class="count">{windows.length}</span>
      {/if}
    </button>
    <button class="danger" onclick={onLock} title="close the vault, stop every job">Lock</button>
  </header>

  <ActivityBar />

  {#if tab === "games"}
    <GamesView {status} />
  {:else if tab === "media"}
    <MediaView {status} onClip={() => (clipOpen = true)} />
  {:else}
    <main class="content settings-page">
      <SettingsPanel />
    </main>
  {/if}
</div>

{#if clipOpen}
  <ClipDialog onClose={() => (clipOpen = false)} onDone={announceClip} />
{/if}
