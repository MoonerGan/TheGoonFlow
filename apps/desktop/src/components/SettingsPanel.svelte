<script lang="ts">
  // Settings: which sites are used, how the app reaches them, what it does when you
  // need it gone, and how the browser extension pairs. Explanations live in tooltips
  // (#87); the panel itself is labels and controls.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import {
    checkSiteCookie,
    clearSiteCookie,
    getBuildInfo,
    getChrome,
    getMediaStoreSettings,
    getPanicInfo,
    getProxy,
    getScrubSettings,
    getSiteSettings,
    getStatus,
    knownSites,
    nukeDrill,
    pairBrowser,
    scrubNow,
    setChrome,
    setMediaStoreFolder,
    setMediaStoreThreshold,
    setPanicHotkey,
    setProxy,
    setScrubOnLock,
    setSiteSetting,
    siteStats,
    type BuildInfo,
    type AppData,
    type ChromeInfo,
    type CompanionStatus,
    type CookieVerdict,
    type MediaStoreSettings,
    type PanicInfo,
    type SiteCount,
    type SiteInfo,
    type SiteSetting,
  } from "../lib/api";
  // One-shot results are toasts; persistent state (a site off, a key unarmed, a
  // cookie stale) stays here, where it can still be read after the moment passes.
  import { loadPlayback, playback, savePlayback } from "../lib/playback.svelte";
  import { bad, info, toast, warn } from "../lib/toast.svelte";
  import ProfileLocation from "./ProfileLocation.svelte";

  let siteInfos = $state<SiteInfo[]>([]);
  let siteSettings = $state<Record<string, SiteSetting>>({});
  let cookieDraft = $state<Record<string, string>>({});
  let cookieVerdict = $state<Record<string, CookieVerdict>>({});
  let checking = $state<Record<string, boolean>>({});
  let clearing = $state<Record<string, boolean>>({});
  let counts = $state<SiteCount[]>([]);

  const gameSites = $derived(siteInfos.filter((s) => s.kind === "games"));
  const mirrorSites = $derived(siteInfos.filter((s) => s.kind.includes("repack mirror")));
  const mediaSites = $derived(
    siteInfos.filter((s) => s.kind === "posts" || s.kind === "galleries"),
  );
  const localSites = $derived(siteInfos.filter((s) => s.site === "local"));

  let proxyUrl = $state<string | null>(null);
  let proxyDraft = $state("");
  let companion = $state<CompanionStatus | null>(null);
  let panic = $state<PanicInfo | null>(null);
  let panicDraft = $state("");
  let drilling = $state(false);
  let scrubOnLock = $state(false);
  let scrubbing = $state(false);
  let chrome = $state<ChromeInfo | null>(null);
  let chromeDraft = $state("");
  /** #75 + #102: where a big clip's bytes live. Read from the vault, because the rule is
   *  the vault's, not this machine's, and the panel has to print what it has already done. */
  let media = $state<MediaStoreSettings | null>(null);
  let mediaMbDraft = $state("");

  const mediaOut = $derived(
    media
      ? `${media.onDiskRows} file${media.onDiskRows === 1 ? "" : "s"} · ${(
          media.onDiskBytes / (1024 * 1024)
        ).toFixed(1)} MB outside the vault`
      : "",
  );
  /** #99: what this window is running. Read once - the answer is a property of the
   *  file, not of the session, and reading it means hashing the exe. */
  let build = $state<BuildInfo | null>(null);
  let buildErr = $state("");
  /** #61: where this run put its own data. Read from the same status the rest of the panel
   *  reads: it is a fact about the machine, and the panel has to be able to name it after the
   *  startup warning has been dismissed. */
  let appData = $state<AppData | null>(null);

  onMount(async () => {
    try {
      siteInfos = await knownSites();
      const rows = await getSiteSettings();
      siteSettings = Object.fromEntries(rows.map((r) => [r.site, r]));
      counts = await siteStats();
    } catch (e) {
      bad(`settings unavailable: ${e}`);
    }
    try {
      proxyUrl = (await getProxy()).proxyUrl;
    } catch {}
    try {
      const s = await getStatus();
      companion = s.companion;
      appData = s.appData;
    } catch {}
    try {
      panic = await getPanicInfo();
    } catch {}
    try {
      scrubOnLock = (await getScrubSettings()).scrubOnLock;
    } catch {}
    // #108: how a clip plays lives in the vault, and the viewer reads the same record.
    await loadPlayback();
    try {
      media = await getMediaStoreSettings();
    } catch {}
    try {
      chrome = await getChrome();
    } catch {}
    try {
      build = await getBuildInfo();
    } catch (e) {
      buildErr = String(e);
    }
  });

  /** #99: the same facts twice, on purpose: as one sentence for the tooltip, and as one
   *  line that is both the clipboard payload and text on the page. The probe measured the
   *  clipboard refusing a write, so an identity that only exists in the clipboard is an
   *  identity a window cannot always give. The dirty count says which question it
   *  answered: a sha taken where tracked files disagreed with the commit names the
   *  folder, not the commit (#80). */
  const buildHint = $derived(
    build
      ? `this window's own bytes · sha256 ${build.exeSha256} · ${build.exeBytes.toLocaleString()} bytes` +
        ` · version ${build.version} · compiled ${new Date(build.builtAt * 1000).toLocaleString()}` +
        ` · built from ${build.commit || "a tree with no git"}` +
        (build.dirty === null
          ? " · whether any tracked file differed from that commit is unknown, so this sha may name a folder"
          : build.dirty === 0
            ? " · nothing tracked differed from that commit, so this sha names it"
            : ` · ${build.dirty} tracked file(s) differed from that commit, so this sha names this folder, not the commit`)
      : "",
  );

  const buildRecord = $derived(
    build
      ? `sha256 ${build.exeSha256} · ${build.exeBytes} B · commit ${build.commit || "unknown"}` +
        ` · dirty ${build.dirty === null ? "unknown" : build.dirty}` +
        ` · built ${new Date(build.builtAt * 1000).toISOString()}`
      : "",
  );

  /** #66: one click → the app mints a single-use offer and the OS opens it. The
   *  answer comes back from the browser, not from this window, so the panel looks
   *  for the report for a little while and then says what it knows instead of
   *  spinning: the port and token underneath still pair by hand. */
  async function doPair() {
    try {
      const offer = await pairBrowser();
      if (!offer.opened) {
        warn(
          `no browser opened - ${offer.system || "the system took the address and gave nothing back"}. The port and token below still pair by hand.`,
        );
        return;
      }
      for (let i = 0; i < 12 && !companion?.paired; i += 1) {
        await new Promise((r) => setTimeout(r, 1500));
        try {
          companion = (await getStatus()).companion;
        } catch {}
      }
      if (companion?.paired) info(`paired - GoonFlow Clip ${companion.paired.version}`);
      else info("pairing offered for a minute - if the page says the extension is not installed, paste the port and token below");
    } catch (e) {
      bad(`could not offer pairing: ${e}`);
    }
  }

  async function saveSite(
    site: string,
    patch: { enabled?: boolean; rateMs?: number; cookie?: string },
  ) {
    try {
      const verdict = await setSiteSetting(site, patch.enabled, patch.cookie, patch.rateMs);
      siteSettings = Object.fromEntries((await getSiteSettings()).map((r) => [r.site, r]));
      cookieDraft[site] = "";
      if (verdict) cookieVerdict[site] = verdict;
    } catch (e) {
      bad(`could not save ${site}: ${e}`);
    }
  }

  /** One page fetch, on the polite lane. */
  async function checkCookie(site: string) {
    if (checking[site]) return;
    checking[site] = true;
    try {
      const v = await checkSiteCookie(site);
      cookieVerdict[site] = v;
      siteSettings = Object.fromEntries((await getSiteSettings()).map((r) => [r.site, r]));
    } catch (e) {
      bad(`could not check ${site}: ${e}`);
    } finally {
      checking[site] = false;
    }
  }

  async function clearCookie(site: string) {
    if (clearing[site]) return;
    clearing[site] = true;
    try {
      const had = await clearSiteCookie(site);
      siteSettings = Object.fromEntries((await getSiteSettings()).map((r) => [r.site, r]));
      delete cookieVerdict[site];
      delete cookieDraft[site];
      info(had ? `${site}: cookie forgotten` : `${site}: no cookie was saved`);
    } catch (e) {
      bad(`could not clear ${site}: ${e}`);
    } finally {
      clearing[site] = false;
    }
  }

  /** Under the cookie box. "never checked" reads as unknown, not broken. */
  function cookieLine(s: SiteInfo): { text: string; cls: string } {
    if (checking[s.site]) return { text: "asking the site…", cls: "" };
    const fresh = cookieVerdict[s.site];
    if (fresh) return { text: fresh.note, cls: fresh.ok ? "good" : "bad" };
    const cur = siteSettings[s.site];
    if (!cur?.cookieSet) {
      return {
        text: s.needsCookie ? "no cookie — art may be refused" : "no cookie needed",
        cls: "",
      };
    }
    const when = cur.cookieCheckedAt
      ? new Date(Number(cur.cookieCheckedAt) * 1000).toLocaleDateString()
      : "";
    if (cur.cookieOk === true) return { text: `accepted${when ? ` · ${when}` : ""}`, cls: "good" };
    if (cur.cookieOk === false)
      return { text: `refused${when ? ` · ${when}` : ""} — re-copy it`, cls: "bad" };
    return { text: "saved — never checked", cls: "" };
  }

  async function saveProxy() {
    try {
      const r = await setProxy(proxyDraft.trim() || null);
      proxyUrl = r.proxyUrl;
      proxyDraft = "";
      info(r.proxyUrl ? `traffic routes through ${r.proxyUrl}` : "proxy cleared");
    } catch (e) {
      bad(`could not set the proxy: ${e}`);
    }
  }

  async function savePanic() {
    try {
      panic = await setPanicHotkey(panicDraft.trim() || null);
      panicDraft = "";
      info(panic.stored ? `panic key now ${panic.hotkey}` : "back to the default panic key");
    } catch (e) {
      bad(`could not set the panic key: ${e}`);
    }
  }

  async function doDrill() {
    if (drilling) return;
    drilling = true;
    try {
      const r = await nukeDrill();
      info("drill ok", [r]);
      panic = await getPanicInfo();
    } catch (e) {
      bad(`drill failed: ${e}`);
    } finally {
      drilling = false;
    }
  }

  async function toggleScrubOnLock() {
    try {
      scrubOnLock = (await setScrubOnLock(!scrubOnLock)).scrubOnLock;
    } catch (e) {
      bad(`could not change the scrub setting: ${e}`);
    }
  }

  async function doScrub() {
    if (scrubbing) return;
    scrubbing = true;
    try {
      const r = await scrubNow();
      const line = `webview ${r.webviewCleared ? "cleared" : "not cleared"} · thumbcache ${r.thumbcacheRemoved} gone`;
      const notes = [`${r.thumbcacheLocked} thumbnails still held by Explorer`];
      if (r.mediaFolderThumbs > 0) {
        notes.push(`${r.mediaFolderThumbs} Explorer thumbnails gone from the media folder`);
      }
      toast(line, r.webviewCleared ? "info" : "warn", 0, notes);
    } catch (e) {
      bad(`scrub failed: ${e}`);
    } finally {
      scrubbing = false;
    }
  }

  /** #102: the folder big clips may live in. The dialog is the one the vault's own folder
   *  uses, and only this app's subfolder inside it is ever written. */
  async function pickMediaFolder() {
    const picked = await open({
      directory: true,
      title: "Folder to keep big clips in",
      defaultPath: media?.folder || undefined,
    });
    if (typeof picked === "string") await saveMediaFolder(picked);
  }

  async function saveMediaFolder(folder: string | null) {
    try {
      media = await setMediaStoreFolder(folder);
      info(folder ? `big clips go to ${media.subfolder} in there` : "every byte back in the vault");
    } catch (e) {
      bad(`could not use that folder: ${e}`);
    }
  }

  async function saveMediaSize(draft: string) {
    const mb = draft.trim() === "" ? media?.defaultThresholdMb : Number.parseInt(draft, 10);
    if (mb === undefined || !Number.isInteger(mb) || mb < 1) {
      warn(`the size is a whole number of MB, or blank for ${media?.defaultThresholdMb}`);
      return;
    }
    try {
      media = await setMediaStoreThreshold(mb);
      mediaMbDraft = "";
      info(`over ${media.thresholdMb} MB goes to the folder`);
    } catch (e) {
      bad(`could not set the size: ${e}`);
    }
  }

  async function saveChrome() {
    try {
      chrome = await setChrome(chromeDraft.trim() || null);
      info(chrome.decoy ? `window title now "${chrome.decoy}"` : "decoy cleared");
      chromeDraft = "";
    } catch (e) {
      bad(`could not set the decoy title: ${e}`);
    }
  }

  async function copy(label: string, value: string) {
    try {
      await navigator.clipboard.writeText(value);
      info(`${label} copied`);
    } catch {
      warn("copy failed — select it by hand");
    }
  }

</script>

<h2 class="panel-title">Settings</h2>

<div class="group-title" title="a site that is off has its links skipped on import and clip; stored items are never deleted">
  Game sites
</div>
{#if counts.length > 0}
  <div class="chips">
    {#each counts as c (c.site)}
      <span class="chip">{c.site} · {c.count}</span>
    {/each}
  </div>
{/if}

{#snippet siteRows(list: SiteInfo[])}
  {#each list as s (s.site)}
    {@const cur = siteSettings[s.site]}
    <div class="site-row">
      <div class="site-name">
        <strong>{s.site}</strong>
        <span class="hint">{s.kind}{s.mirror ? " · off by default" : ""}</span>
      </div>
      <label class="inline-check">
        <input
          type="checkbox"
          checked={cur ? cur.enabled : !s.mirror}
          onchange={(e) => saveSite(s.site, { enabled: e.currentTarget.checked })}
        />
        on
      </label>
      <div class="site-rate" title="delay between requests to this site">
        <input
          type="text"
          inputmode="numeric"
          value={cur ? String(cur.rateMs) : String(s.defaultRateMs)}
          onchange={(e) => {
            const n = Number(e.currentTarget.value);
            if (Number.isFinite(n)) saveSite(s.site, { rateMs: Math.round(n) });
          }}
        />
        <span class="hint">ms</span>
      </div>
      {#if s.needsCookie}
        <div class="site-cookie">
          <input
            type="text"
            placeholder={cur?.cookieSet ? "replace cookie" : "cookie"}
            bind:value={cookieDraft[s.site]}
            onkeydown={(e) =>
              e.key === "Enter" && cookieDraft[s.site] && saveSite(s.site, { cookie: cookieDraft[s.site] })}
          />
          <button onclick={() => cookieDraft[s.site] && saveSite(s.site, { cookie: cookieDraft[s.site] })}>
            Set
          </button>
          <button
            class="ghost"
            disabled={!cur?.cookieSet || checking[s.site]}
            title="one page fetch"
            onclick={() => checkCookie(s.site)}
          >
            {checking[s.site] ? "…" : "Check"}
          </button>
          <button
            class="ghost"
            disabled={!cur?.cookieSet || clearing[s.site]}
            title="forget the cookie; the rate and switch stay"
            onclick={() => clearCookie(s.site)}
          >
            {clearing[s.site] ? "…" : "Forget"}
          </button>
        </div>
        <p class="cookie-state {cookieLine(s).cls}" title={cookieLine(s).text}>
          {cookieLine(s).text}
        </p>
      {/if}
    </div>
  {/each}
{/snippet}

{@render siteRows(gameSites)}

<div class="group-title" title="DLsite re-uploads, not new works; off by default (D8)">
  Repack mirrors
</div>
{@render siteRows(mirrorSites)}

<div class="group-title" title="f95 and e-hentai show art to members; see Cookie below">
  Imageboards
</div>
{@render siteRows(mediaSites)}

<div class="group-title" title="the folder and file side of the vault; nothing to enable">
  Local files
</div>
{@render siteRows(localSites)}

<div class="field-label" title="game clips and animated originals bigger than this can live as plain files in a folder you pick; everything else stays encrypted in the vault">
  Media on disk
</div>
<div class="row">
  <span
    class="chip token-chip"
    title="only the {media?.subfolder} folder inside it is written; your own files in there are never touched, and Nuke destroys what this app put in it"
    >{media?.folder || "no folder — everything stays in the vault"}</span
  >
  <button onclick={pickMediaFolder}>Choose</button>
  {#if media?.folder}
    <button class="ghost" onclick={() => void saveMediaFolder(null)} title="new items go back into the vault; files already out there stop playing until a folder is picked again">
      Clear
    </button>
  {/if}
</div>
<div class="row">
  <input
    type="text"
    class="proxy-input"
    inputmode="numeric"
    placeholder={String(media?.defaultThresholdMb ?? 32)}
    title="MB, whole numbers only; blank means the default; it decides what you store from now on, not what is already stored"
    bind:value={mediaMbDraft}
    onkeydown={(e) => e.key === "Enter" && void saveMediaSize(mediaMbDraft)}
  />
  <button onclick={() => void saveMediaSize(mediaMbDraft)} title="turns the rule on as soon as a folder is picked">Set</button>
  {#if media && media.thresholdMb !== media.defaultThresholdMb}
    {@const back = media.defaultThresholdMb}
    <button class="ghost" onclick={() => void saveMediaSize(String(back))} title="the size this app ships with">
      Default
    </button>
  {/if}
  <span class="hint" title="what this vault keeps outside itself right now">{mediaOut}</span>
</div>

<div class="group-title" title="how a clip plays when you open one; kept with the vault, not this machine">
  Player
</div>
<div class="row">
  <label class="inline-check" title="play again from the start when a clip ends">
    <input
      type="checkbox"
      checked={playback.loopVideo}
      onchange={() => void savePlayback({ loopVideo: !playback.loopVideo })}
    />
    loop
  </label>
  <label class="inline-check" title="the browser's own play / pause / seek bar">
    <input
      type="checkbox"
      checked={playback.showControls}
      onchange={() => void savePlayback({ showControls: !playback.showControls })}
    />
    show controls
  </label>
  <label class="inline-check" title="the clip plays without sound">
    <input
      type="checkbox"
      checked={playback.muted}
      onchange={() => void savePlayback({ muted: !playback.muted })}
    />
    mute
  </label>
</div>

<div class="group-title" title="every fetch goes through it: clip, enrich, update checks, match search, video">
  Network
</div>
<div class="row">
  <input
    type="text"
    class="proxy-input"
    placeholder="socks5://127.0.0.1:9150"
    title="stored in the vault, not this machine; leave empty to go direct"
    bind:value={proxyDraft}
    onkeydown={(e) => e.key === "Enter" && saveProxy()}
  />
  <button onclick={saveProxy}>{proxyUrl ? "Replace" : "Set"}</button>
  {#if proxyUrl}
    <button class="ghost" onclick={() => { proxyDraft = ""; void saveProxy(); }}>Clear</button>
  {/if}
</div>

<div class="group-title" title="what the app does when you need it gone">Privacy</div>

<div class="field-label" title="global hotkey, works unfocused: a short press locks and hides, holding 3 s crypto-erases">
  Panic key
</div>
{#if panic && !panic.armed}
  <p class="error">not armed: {panic.fault ?? "registration failed"}</p>
{/if}
<div class="row">
  <span class="chip">{panic?.hotkey ?? "CommandOrControl+Alt+L"}</span>
  <input
    type="text"
    class="proxy-input"
    placeholder="e.g. CommandOrControl+Alt+K"
    bind:value={panicDraft}
    onkeydown={(e) => e.key === "Enter" && savePanic()}
  />
  <button onclick={savePanic}>Set</button>
  {#if panic?.stored}
    <button
      class="ghost"
      onclick={() => {
        panicDraft = "";
        void setPanicHotkey(null).then((p) => (panic = p)).catch((e) => bad(`could not set the panic key: ${e}`));
      }}
    >
      Default
    </button>
  {/if}
  <button disabled={drilling} onclick={doDrill} title="proves the nuke destroys a throwaway vault">
    {drilling ? "…" : "Drill"}
  </button>
  <span class="hint" title="last crypto-erase drill">
    {panic?.lastDrill
      ? new Date(Number(panic.lastDrill) * 1000).toLocaleDateString()
      : "never drilled"}
  </span>
</div>

<div class="field-label" title="clears what the vault never held: the webview session and Explorer thumbnails">
  Scrubber
</div>
<div class="row">
  <button disabled={scrubbing} onclick={doScrub}>{scrubbing ? "…" : "Scrub"}</button>
  <label class="inline-check">
    <input type="checkbox" checked={scrubOnLock} onchange={toggleScrubOnLock} />
    on every lock
  </label>
</div>

<div class="field-label" title="renaming the exe already works; this dresses the window title too, and lands in chrome.cfg beside the exe">
  Decoy title
</div>
<div class="row">
  <input
    type="text"
    class="proxy-input"
    placeholder="e.g. Flow Notes"
    bind:value={chromeDraft}
    onkeydown={(e) => e.key === "Enter" && saveChrome()}
  />
  <button onclick={saveChrome}>Set</button>
  {#if chrome?.decoy}
    <button
      class="ghost"
      onclick={() => {
        chromeDraft = "";
        void setChrome(null).then((c) => (chrome = c)).catch((e) => bad(`could not clear the decoy: ${e}`));
      }}
    >
      Clear
    </button>
  {/if}
</div>

<div class="group-title" title="for the GoonFlow Clip extension; the token is fresh every start and never leaves this machine">
  Browser
</div>
{#if companion}
  {@const c = companion}
  <div class="row">
    <button
      onclick={doPair}
      title="opens a one-minute offer in your default browser; GoonFlow Clip answers it and stores the port and token itself — nothing to type, and the offer is dead once used"
    >
      Pair a browser
    </button>
    {#if c.paired}
      <span
        class="chip"
        title="what that browser's extension called itself, at {new Date(c.paired.at * 1000).toLocaleString()}"
        >paired · GoonFlow Clip {c.paired.version}</span
      >
    {/if}
  </div>
  <div class="row">
    <span class="chip">port <strong>{c.port}</strong></span>
    <button class="ghost" onclick={() => copy("port", String(c.port))}>Copy</button>
    <span class="chip token-chip">token <strong>{c.token}</strong></span>
    <button class="ghost" onclick={() => copy("token", c.token)}>Copy</button>
  </div>
{:else}
  <p class="hint">companion port unavailable — clipping is off this run</p>
{/if}
<details class="details">
  <summary>install</summary>
  <ol class="hint steps">
    <li>Chrome/Edge: chrome://extensions → developer mode → <em>Load unpacked</em> → <code>extensions/goonflow-clip</code>.</li>
    <li>Firefox: about:add-ons → gear → <em>Load Temporary Add-on</em> → <code>extensions/goonflow-clip-firefox/manifest.json</code>.</li>
    <li>Press <em>Pair a browser</em> above, then <em>Pair</em> on the page that opens.</li>
    <li>No page answered there? The toolbar icon's <em>Pairing</em> tab still takes the port and token above.</li>
  </ol>
</details>

<details class="details">
  <summary>cookie</summary>
  <ol class="hint steps">
    <li>Log in in your browser first.</li>
    <li>F12 → Network → reload → the first request.</li>
    <li>Copy everything after <code>Cookie:</code> — one line, no quotes.</li>
    <li>Paste above, press <em>Set</em>, then <em>Check</em>.</li>
  </ol>
  <p class="hint">
    f95 wants <code>xf_session</code>; e-hentai wants
    <code>ipb_member_id</code> and <code>ipb_pass_hash</code>. The app refuses a paste that
    cannot be a session and names the key that is missing.
  </p>
</details>

<!-- #99: the window has to be able to say what it is. The title bar carries the decoy
     name on purpose, so identity lives here: one chip and a Copy button, the full
     sentence in the tooltip. -->
<div class="group-title" title="what these bytes are, so a report can name them instead of saying “the app”">
  This build
</div>
{#if build}
  <div class="row">
    <span class="chip build-id" title={buildHint}>
      build {build.commit || "no commit"} · sha {build.exeSha256.slice(0, 8)}
    </span>
    <button class="ghost" onclick={() => copy("build id", buildRecord)}>Copy</button>
  </div>
  <code class="build-record" title="select it if the button is refused">{buildRecord}</code>
{:else}
  <p class="hint build-id">{buildErr || "this build cannot name its own bytes"}</p>
{/if}

<!-- #61: the app's own data — config, caches, logs and the browser profile — is supposed to stay
     beside the exe, and a window that could not do that says so here as well as in the warning. -->
<div class="group-title" title="where this run keeps its own data; the browser profile has its own line below, because it may live elsewhere">
  Where the app writes
</div>
{#if appData}
  {#if appData.inside}
    <p class="hint" title="config, caches and logs all live under this folder">
      {appData.path}
    </p>
  {:else}
    <p class="error" title={`${appData.reason ?? "the folder beside the exe cannot be written"} — it is in this folder instead, outside the app's own folder`}>
      {appData.path}
    </p>
  {/if}
{:else}
  <p class="hint">this window cannot say where its own data lives</p>
{/if}

<!-- #101: the same advanced control first-run setup offers: where the browser profile is,
     and the choice to move it. The move runs at the next start, before any window holds the
     folder, which is the only moment a copy of it can be checked as complete. -->
<ProfileLocation />
