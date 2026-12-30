<script lang="ts">
  // #95: the query box and its dropdown, in one file. Both views had their own copy of this
  // markup, and one fix had to be written twice — which is how a suggestion came to be drawn
  // in the row where an applied chip is drawn, and to vanish before the click reached it.
  //
  // Two rules hold it together:
  //   * the list **floats from the input's own bottom edge**, over the panel, so it is never
  //     read as one of the applied chips below it;
  //   * the list never takes focus. A row answers `mousedown` with `preventDefault`, so the
  //     box keeps the caret. Clearing the list on blur, and letting the click blur first, is
  //     what made a clicked suggestion only hide the chip.
  import { filterSuggest, type QueryView, type Suggestion } from "../lib/api";
  import { completable, completeToken, moveActive, partialToken } from "../lib/query-suggest";

  let {
    view,
    placeholder,
    label,
    hint = "",
    text = $bindable(""),
    oncommit,
    onblur,
    ontype,
  }: {
    view: QueryView;
    placeholder: string;
    label: string;
    hint?: string;
    text?: string;
    /** Enter with nothing highlighted: the query is settled as typed. */
    oncommit: () => void;
    /** Leaving the box: the view decides whether that is worth a total. */
    onblur: () => void;
    /** Every keystroke, and every taken candidate: re-run the live preview. */
    ontype: () => void;
  } = $props();

  let rows = $state<Suggestion[]>([]);
  /** Whether the box is mid-token at all. An empty list while the box *is* typing means
   *  "nothing in this vault starts with that"; an empty list while it is not says nothing.
   *  The two are not distinguishable from the rows alone (#95). */
  let typing = $state(false);
  let prefix = $state("");
  let active = $state(-1);
  /** Escape hides the answer until the next keystroke. */
  let hidden = $state(false);
  let seq = 0;

  const open = $derived(!hidden && rows.length > 0);
  const empty = $derived(!hidden && typing && rows.length === 0 && prefix !== "");

  /** #110's computed group: the named fact predicates a person cannot discover by typing —
   *  the bands (`size:>100mb`) and the closed fact values (`type:video`). Rows that already
   *  arrive counted (`tag`, `site`, `ext:`) are not in it: typing finds those on their own. */
  function computedRow(s: Suggestion): boolean {
    return (
      s.kind === "computed" ||
      (s.kind === "value" && /^-?(type:|has:|stored:)/.test(s.token))
    );
  }
  const groupStart = $derived(rows.findIndex((s) => computedRow(s)));

  let inputEl: HTMLInputElement | undefined = $state(undefined);
  /** The room the window has under the box, in px. A list drawn past the bottom of the window it
   *  hangs in shows options no hand can reach (measured at a 420px window: 3 of 12 options and
   *  9 087 points of the list outside the window), so the list takes the room that is there
   *  instead of a fixed height (#95). Measured from the box rather than from the list, so the
   *  number does not move when the list itself grows. */
  let room = $state(0);
  $effect(() => {
    const el = inputEl;
    if (!open) return;
    const measure = () => {
      const r = el?.getBoundingClientRect();
      room = r ? Math.max(0, Math.floor(window.innerHeight - r.bottom - 8)) : 0;
    };
    measure();
    window.addEventListener("resize", measure);
    return () => window.removeEventListener("resize", measure);
  });

  async function ask() {
    const mine = ++seq;
    const token = partialToken(text);
    prefix = token;
    active = -1;
    hidden = false;
    // Nothing under the caret worth completing — a mid-phrase quote, or a comparison being
    // typed: there is no word to finish, so there is nothing to ask about it.
    if (!completable(token)) {
      rows = [];
      typing = false;
      return;
    }
    try {
      const answer = await filterSuggest(view, text);
      if (mine !== seq) return; // the box moved while the call was in flight
      rows = answer.rows;
      typing = answer.typing;
    } catch {
      if (mine === seq) {
        rows = [];
        typing = false;
      }
    }
  }

  function hide() {
    rows = [];
    typing = false;
    active = -1;
    hidden = true;
  }

  function take(row: Suggestion) {
    text = completeToken(text, row);
    hide();
    ontype();
  }

  function onKey(e: KeyboardEvent) {
    if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      if (rows.length === 0) return;
      e.preventDefault();
      active = moveActive(active, e.key === "ArrowDown" ? 1 : -1, rows);
      return;
    }
    if (e.key === "Escape") {
      if (rows.length > 0 || typing) {
        e.preventDefault();
        hide();
      }
      return;
    }
    if (e.key === "Enter") {
      e.preventDefault();
      if (active >= 0 && active < rows.length) take(rows[active]);
      else oncommit();
    }
  }

  /** One line per row, and it says what the number is — or why there is none (#87 puts the
   *  explanation here rather than in the panel). */
  function hintFor(s: Suggestion): string {
    if (s.count === null) {
      if (s.kind === "field") return "a field this vault spells — type the value";
      if (s.kind === "tag") return "two tags spell this word — the term picks both";
      return "grammar, not a count from this vault";
    }
    return s.token.startsWith("-")
      ? `${s.count} items carry this — they leave the grid`
      : `${s.count} match this on top of the query typed`;
  }

  function onBlur(e: FocusEvent) {
    // A click in the list is not a blur: `mousedown` is cancelled, so the box never loses
    // focus. The guard is here anyway, because a Tab into a row must not tear the row out
    // from under the focus that just landed on it.
    const to = e.relatedTarget;
    if (to instanceof HTMLElement && to.closest(".query-suggest")) return;
    hide();
    onblur();
  }
</script>

<div class="query-anchor">
  <input
    class="search-box query-box"
    type="text"
    bind:this={inputEl}
    {placeholder}
    aria-label={label}
    role="combobox"
    aria-haspopup="listbox"
    aria-autocomplete="list"
    aria-expanded={open || empty}
    aria-controls="query-completions"
    aria-activedescendant={active >= 0 ? `query-completion-${active}` : undefined}
    title={hint}
    bind:value={text}
    oninput={() => {
      ontype();
      void ask();
    }}
    onkeydown={onKey}
    onblur={onBlur}
  />
  {#if open || empty}
    <div
      class="query-suggest"
      id="query-completions"
      role="listbox"
      aria-label="completions"
      style:max-height={room > 0 ? `min(16rem, ${room}px)` : undefined}
    >
      {#if empty}
        <p class="suggest-none">nothing starts with <code>{prefix}</code></p>
      {:else}
        {#each rows as s, i (s.token)}
          {#if i === groupStart}
            <p class="suggest-group" role="presentation">computed — facts of this vault</p>
          {/if}
          <button
            class="suggest"
            id={`query-completion-${i}`}
            class:is-active={i === active}
            role="option"
            aria-selected={i === active}
            title={hintFor(s)}
            onpointerenter={(e) => {
              // The pointer is what says which row a press will take, so a row is on while the
              // pointer is on it — before the button is released, not after. Measured on the
              // shipped build: a pointer press reached a row with no row on at all, while the
              // arrow keys had one, so the list had a keyboard selection and no pointer
              // selection (#95).
              if (e.pointerType !== "touch") active = i;
            }}
            onmousedown={(e) => {
              // The row answers the press, not the click: a click waits for a mouseup that
              // follows a blur, and the blur clears this list.
              e.preventDefault();
              active = i;
              take(s);
            }}
            onclick={(e) => {
              // A click with no mouse behind it — Space or Enter on the focused row.
              if (e.detail === 0) take(s);
            }}
          >
            <code>{s.token}</code>
            <span class="suggest-count">{s.count === null ? "" : s.count}</span>
          </button>
        {/each}
      {/if}
    </div>
  {/if}
</div>
