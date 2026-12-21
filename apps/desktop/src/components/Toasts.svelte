<script lang="ts">
  // The toast stack and its details modal (#88): a failure is one line here, and the
  // long reason list only appears when that line is clicked. The detail never goes
  // into a strip, a file or a log. The modal holds ONE action (#88's kick-back):
  // *Dismiss* and *Close* were two buttons and nothing on screen said how they
  // differed. Closing returns the toast to the stack, and the toast still leaves on
  // its own — dismissal was never a choice the user needed.
  import {
    closeToastDetails,
    dismissToast,
    openToastDetails,
    toasts,
  } from "../lib/toast.svelte";
</script>

<div class="toasts" role="status" aria-live="polite">
  {#each toasts.list.filter((t) => toasts.open?.id !== t.id) as t (t.id)}
    <button
      class="toast {t.kind}"
      title={t.detail?.length ? "show details" : "dismiss"}
      onclick={() => (t.detail?.length ? openToastDetails(t.id) : dismissToast(t.id))}
    >
      <span class="toast-text">{t.text}</span>
    </button>
  {/each}
</div>

{#if toasts.open}
  <div
    class="modal-backdrop toast-modal"
    role="presentation"
    onclick={closeToastDetails}
    onkeydown={(e) => e.key === "Escape" && closeToastDetails()}
  >
    <div
      class="modal card"
      role="dialog"
      aria-modal="true"
      tabindex="-1"
      onclick={(e) => e.stopPropagation()}
      onkeydown={(e) => e.stopPropagation()}
    >
      <h1>{toasts.open.text}</h1>
      <ul class="modal-detail">
        {#each toasts.open.detail ?? [] as line (line)}
          <li>{line}</li>
        {/each}
      </ul>
      <div class="row modal-actions">
        <button class="ghost" onclick={closeToastDetails}>Close</button>
      </div>
    </div>
  </div>
{/if}
