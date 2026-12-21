<script lang="ts">
  // Live activity strip: what is running right now, which item it is on, and a Stop
  // button. Finished jobs are not rows here any more (#88) — they are a toast, and a
  // toast that can be clicked for the long reason. Jobs a view answers itself are not
  // announced here either: that answer has already been printed once.
  import { activity, answerLine, jobLabel, stopJob, takeUnannounced } from "../lib/activity.svelte";
  import { toast } from "../lib/toast.svelte";

  $effect(() => {
    for (const j of takeUnannounced(activity.jobs)) {
      const line = answerLine(j.kind, j.note ?? "", j.cancelled);
      // Same rule as `runAnswer`: a detail line appears once — the modal keys its list
      // by the line itself, and a duplicate key kills the render (#88).
      const extra = [...new Set([j.note, j.current].filter((s) => s && !line.includes(s)))];
      toast(line, j.cancelled ? "warn" : "info", 12_000, extra.length ? extra : undefined);
    }
  });
</script>

{#if activity.jobs.some((j) => !j.finished)}
  <div class="activity activity-live">
    {#each activity.jobs.filter((j) => !j.finished) as j (j.id)}
      <div class="activity-row">
        <div class="activity-main">
          <span class="activity-label">
            <strong>{jobLabel(j)}</strong>
            {#if j.note}<span class="hint">{j.note}</span>{/if}
          </span>
          {#if j.total > 0}
            <span class="bar">
              <span class="bar-fill" style="width: {Math.min(100, Math.round((j.done / j.total) * 100))}%"></span>
            </span>
          {/if}
          {#if j.current}
            <span class="activity-current" title={j.current}>{j.current}</span>
          {/if}
        </div>
        <button class="danger" onclick={() => stopJob(j.id)}>
          {j.cancelled ? "stopping…" : "Stop"}
        </button>
      </div>
    {/each}
  </div>
{/if}
