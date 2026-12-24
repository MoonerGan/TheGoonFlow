<script lang="ts">
  // #61: the app's own data — the web engine's profile included — is meant to stay beside the exe.
  // When the folder cannot be written the app falls back to the system folder, and this is the one
  // place that says so; where it is shown is up to the caller. Same shape as the panic-key pill: a
  // capability that is not where it should be is said out loud for as long as it is true, and
  // *Settings → Where the app writes* names the folder.
  import type { AppData } from "../lib/api";

  let {
    data,
    variant = "line",
    onclick,
  }: {
    data: AppData | null;
    variant?: "line" | "pill";
    onclick?: () => void;
  } = $props();

  const sentence = "browser data is not staying in the app folder";
</script>

{#if data && !data.inside}
  {#if variant === "pill"}
    <button
      class="pill danger"
      title={`${data.reason ?? "the folder beside the exe cannot be written"} · ${data.path}`}
      {onclick}
    >
      {sentence}
    </button>
  {:else}
    <p class="error" title={`${data.reason ?? "the folder beside the exe cannot be written"} · ${data.path}`}>
      {sentence}
    </p>
  {/if}
{/if}
