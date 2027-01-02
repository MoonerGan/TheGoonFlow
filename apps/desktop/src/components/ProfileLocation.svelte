<script lang="ts">
  // #101: the one place that names where the browser profile lives and lets it
  // change — the advanced section of first-run setup, and the same section in
  // Settings. The move itself waits for the next app start, while no webview
  // holds the folder; that is what the pending line says.
  import { onMount } from "svelte";
  import { open } from "@tauri-apps/plugin-dialog";
  import { getProfileLocation, setProfileLocation, type ProfileInfo } from "../lib/api";

  let info = $state<ProfileInfo | null>(null);
  let busy = $state(false);
  let error = $state("");

  onMount(async () => {
    try {
      info = await getProfileLocation();
    } catch (e) {
      error = String(e);
    }
  });

  async function pick() {
    const picked = await open({
      directory: true,
      title: "Folder for the browser profile",
      defaultPath: info?.path || undefined,
    });
    if (typeof picked === "string") await save(picked);
  }

  async function save(folder: string | null) {
    if (busy) return;
    busy = true;
    error = "";
    try {
      info = await setProfileLocation(folder);
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<div class="field-label" title="what the app's own web view remembers: pairing, cache, and pages; the scrubber clears it">
  Browser profile
</div>
{#if info}
  <div class="row">
    <span
      class="chip token-chip"
      title={info.isDefault
        ? "the app's own folder — the default, where it has always been"
        : "your chosen folder"}
    >
      {info.path}
    </span>
    <button disabled={busy} onclick={pick} title="copies every file to the new folder, checks each arrived at its full size, and only then deletes the old one; the move happens when you next start the app, while no window is open">
      Move…
    </button>
    {#if !info.isDefault}
      <button class="ghost" disabled={busy} onclick={() => void save(null)} title={"back to " + info.defaultPath + ", the same way — copy, check, then delete"}>
        Default
      </button>
    {/if}
  </div>
  {#if info.pending}
    <p class="hint" title={"this window is using " + info.pending.from + " right now, so the app moves it before any window opens"}>
      moves to {info.pending.to} on the next start
    </p>
  {/if}
  {#if info.failed}
    <p class="error" title={info.failed.reason}>
      the move to {info.failed.to} did not finish — this window uses {info.path}
    </p>
  {/if}
  {#if info.note}
    <p class="hint" title={info.note}>the chosen folder was not usable this start — this window uses the one above</p>
  {/if}
{:else}
  <p class="hint">{error || "this window cannot say where the browser profile lives"}</p>
{/if}
{#if error && info}
  <p class="error" title={error}>{error}</p>
{/if}
