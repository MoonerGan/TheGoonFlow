<script lang="ts">
  // #21: full in-app viewer for media items. Clicking a media card opens this
  // instead of the editor (edit is one button away). Full-res image bytes come
  // straight from the encrypted vault — never from a re-download.
  // #42: fullscreen means the picture only. The bar floats over it, hides after
  // 2 s without the pointer, and Esc still leaves fullscreen before it closes.
  // #44: navigation is served from a bounded in-memory cache, a i-2..i+2 window
  // is warmed in both directions, a jump drops the queued speculative reads,
  // the stored thumbnail is the stand-in, and the full copy is decoded off the
  // main thread (createImageBitmap -> bitmaprenderer) instead of a base64 <img>.
  // #62: an item can hold several pictures - a `+Images` folder import stores one
  // per file, #53's stored attachments do the same - so the viewer now walks
  // *inside* an item first: ←/→ step through its frames, and only at the edge do
  // they move to the next item. A strip under the stage shows where you are.
  import { onDestroy, onMount } from "svelte";
  import {
    diskPlayUrl,
    linkPlayUrl,
    type ItemSummary,
    type MediaFrame,
  } from "../lib/api";
  import { loadPlayback, playback } from "../lib/playback.svelte";
  import { SLIDE_DEFAULT_SECONDS, slideIntervalMs, slidePace } from "../lib/slide-pace";
  import { toast } from "../lib/toast.svelte";
  import {
    clampScale,
    drawnSize,
    fitEnlarges,
    fitIsOneToOne,
    fitScale,
    isOneToOne,
    oneToOneScale,
    scaleCeiling,
    scalePercent,
    type Size,
  } from "../lib/view-zoom";
  import {
    cancelOutsideWindow,
    hasMedia,
    isCancelled,
    loadFrames,
    loadMedia,
    mediaCache,
    PREFETCH_RADIUS,
    type MediaEntry,
  } from "../lib/mediacache.svelte";

  let {
    items,
    index,
    thumbs = {},
    onClose,
    onEdit,
  }: {
    items: ItemSummary[];
    index: number;
    /** the tile thumbnails, so the first frame is already in memory (#44) */
    thumbs?: Record<string, string>;
    onClose: () => void;
    onEdit: (item: ItemSummary) => void;
  } = $props();

  // The viewer is mounted per click, so capturing the initial index is intended.
  // svelte-ignore state_referenced_locally
  let idx = $state(index);
  // $state.raw: a 10-40 MB payload must not be walked by the deep proxy
  let entry = $state.raw<MediaEntry | null>(null);
  // #62: the pictures this item holds, and which one is on screen. `frames` is
  // metadata only (id, kind, mime, size), so a 40-picture gallery lists cheaply
  // and pulls one frame's bytes at a time.
  let frames = $state<MediaFrame[]>([]);
  let f = $state(0);
  let loading = $state(false);
  let err = $state<string | null>(null);
  let fitMode = $state(true); // Fit: the picture is as big as the stage allows
  let absScale = $state(1); // screen px per picture px, once the user takes over
  let slideshow = $state(false);
  // #123: how long a slide stays up, in seconds. Per session on purpose — the ruling is that a pace
  // belongs to the run in hand and nothing is stored, so a new session starts at 4 s again. The field
  // and the timer read the same value; `paceNote` is why a typed value did not become the pace.
  let paceSec = $state(SLIDE_DEFAULT_SECONDS);
  let paceText = $state(String(SLIDE_DEFAULT_SECONDS));
  let paceNote = $state("");
  let frameReady = $state(false);

  const item = $derived(items[idx]);

  // #34: views re-load their item list whenever any job ticks, handing us a
  // NEW array with the same items. Keying on the primitive id means "same
  // picture" never re-triggers a fetch (that was the flicker), and the old
  // frame stays visible while the next one loads.
  const itemId = $derived(item?.id ?? null);
  const shown = $derived(frames[f] ?? null);

  // #44: the card's stored thumbnail is already in memory, so it stands in for
  // the full copy instead of a spinner, and is replaced when the real bytes land.
  const poster = $derived(itemId ? thumbs[itemId] ?? null : null);

  const isVideo = $derived(!!entry && entry.mime.startsWith("video/"));
  // animated gifs stay on the plain <img> path: createImageBitmap decodes frame
  // one only, and gif payloads are small enough for a data: url.
  const isGif = $derived(!!entry && entry.mime === "image/gif");
  const isStill = $derived(!!entry && !!entry.bytes && !isVideo && !isGif);
  const elementSrc = $derived(entry?.raw ? `data:${entry.mime};base64,${entry.raw}` : null);
  /**
   * #79: what a `<video>` here plays. A vault row's frames come with `play`, a
   * url on the app's own loopback media stream; `altPlay` is a grant for this
   * item's file on disk or at its link (points 3 and 4). Both are session urls:
   * the webview never sees a file path, an origin address, or the key, and no
   * video byte ever enters the JS heap.
   */
  let altPlay = $state<string | null>(null);
  const playSrc = $derived(isVideo && entry?.play ? entry.play : altPlay);
  // #62: an oversized stored video keeps its own kind and reports its size —
  // now a warning line, not a refusal: #79 streams any size by range.
  // `INLINE_MAX` in src-tauri/src/lib.rs is where that line is drawn, so the
  // sentence states it instead of blaming the file.
  const tooBigMB = $derived(
    entry?.tooBig ? Math.max(1, Math.round(entry.tooBig / 1048576)) : 0,
  );
  /** the byte size of the frame on screen, for the notes that have to be specific */
  const shownMB = $derived(
    shown ? Math.max(1, Math.round(shown.size / 1048576)) : 0,
  );
  /**
   * The number the size warning states: `INLINE_MAX` in `src-tauri/src/lib.rs`
   * (96 MB), the size up to which a frame used to travel as one inline copy.
   * It is repeated here so the sentence can name it; changing one without the
   * other makes the sentence a lie, so both say where the other lives.
   */
  const INLINE_MAX_MB = 96;

  /** own pixels of a <video>, once the container header has been read */
  function sizeOfVideo(el: EventTarget | null): Size | null {
    if (!(el instanceof HTMLVideoElement) || !el.videoWidth) return null;
    return { w: el.videoWidth, h: el.videoHeight };
  }

  /** natural size of an <img> that just loaded (the tile stand-in, or a gif) */
  function sizeOf(el: EventTarget | null): Size | null {
    if (!(el instanceof HTMLImageElement) || !el.naturalWidth) return null;
    return { w: el.naturalWidth, h: el.naturalHeight };
  }

  /**
   * An item with no media row in the vault, described accurately: the picture is
   * a link or a path on this machine, and #79 can play the second without a
   * copy. The old sentence told people to "open it from its source link" and
   * promised that a video on disk "is not played here yet" — both are untrue now,
   * so the stage tries the disk stream by itself and offers the link as a button.
   */
  const noMediaNote =
    "nothing viewable is stored for this item — it is kept as a link or as a path on this " +
    "machine, and its editor shows where. Press *Store* under Sources (one picture) or " +
    "*Store copy in vault* (a video) to bring bytes in; a video file on disk plays here " +
    "without a copy.";

  /**
   * #79 points 3 and 4: the fallbacks for an item with no vault media. A local
   * file behind the item's own `file:///` source is granted automatically; a
   * link needs the host's answer first, so it stays a deliberate click.
   * `altProbe` keeps one attempt per item: `idle` (nothing tried), `busy` (an
   * answer is on the wire), `done` (this side of the stage is finished trying).
   */
  let altProbe = $state<"idle" | "busy" | "done">("idle");
  $effect(() => {
    // one reset per item; the item id is the only thing read here
    void itemId;
    altPlay = null;
    altProbe = "idle";
  });
  $effect(() => {
    const id = itemId;
    if (!id || altProbe !== "idle") return;
    if (loading || frames.length > 0 || entry || err) return;
    altProbe = "busy";
    void diskPlayUrl(id)
      .then((u) => {
        if (itemId !== id) return;
        if (u) altPlay = u;
        altProbe = "done";
      })
      .catch(() => {
        if (itemId === id) altProbe = "done";
      });
  });

  /** Ask the item's linked video host whether it answers range requests
   * (#79 point 4). The backend refuses hosts that would force a whole-file
   * download — item 55 measured that this player cannot seek one — and the
   * refusal reason is exactly what the user needs, so it goes to the toast. */
  function tryLinkPlay() {
    const id = itemId;
    if (!id || altProbe === "busy") return;
    altProbe = "busy";
    void linkPlayUrl(id)
      .then((u) => {
        if (itemId !== id) return;
        altPlay = u;
        altProbe = "done";
      })
      .catch((x) => {
        if (itemId !== id) return;
        altProbe = "done";
        toast(String(x), "warn");
      });
  }

  // ---------- zoom ----------
  // The arithmetic lives in `lib/view-zoom.ts` so it can be run and asserted
  // (`node tools/view-zoom-check.js`). It used to live here as
  // `natural.w * zoom / mediaEl.offsetWidth` — with `mediaEl` written without its
  // `()`, so the divisor was `undefined`, the button set the scale to `NaN%`, and
  // the picture sat still while the bar read `NaN%` (2026-11-15 review).
  //
  // `natural` is the picture actually on screen: the stored tile while the full
  // copy loads, then the frame itself. `stageBox` is the space the stage has for
  // it, measured from the stage's *border box* less its own padding. Measuring the
  // media box instead (what shipped until 2026-11-22) made the number depend on
  // whether the stage was showing scrollbars: a zoomed picture raised them, which
  // shrank the box under the button that had just used it, and 1:1 drew 2367 px of
  // a 2400 px frame while the bar read 99%.
  let natural = $state<Size | null>(null);
  let stageEl = $state<HTMLDivElement | null>(null);
  let stageBox = $state<Size | null>(null);

  $effect(() => {
    const el = stageEl;
    if (!el) return;
    const measure = () => {
      const cs = getComputedStyle(el);
      const num = (v: string) => (Number.isFinite(parseFloat(v)) ? parseFloat(v) : 0);
      stageBox = {
        w: Math.max(0, el.getBoundingClientRect().width - num(cs.paddingLeft) - num(cs.paddingRight)),
        h: Math.max(0, el.getBoundingClientRect().height - num(cs.paddingTop) - num(cs.paddingBottom)),
      };
    };
    measure();
    const ro = new ResizeObserver(measure);
    ro.observe(el);
    return () => ro.disconnect();
  });

  /**
   * A video's own pixels, and nothing else's. The tile that stands in for a clip
   * while it decrypts is the wrong thing to describe — measured live on 2026-11-23,
   * the bar read "360×268 px, shown at 285%" about a clip that is 1280×954 — so the
   * claim is dropped as soon as the `<video>` takes the stage and only comes back
   * from its own `loadedmetadata`.
   */
  let videoEl = $state<HTMLVideoElement | null>(null);
  /**
   * #108: how a clip plays belongs to the person watching, not to this file. The three switches
   * live in the vault and in one shared record, so the panel that writes them and the viewer that
   * reads them cannot hold two different answers.
   *
   * The read happens before the `<video>` is built (`playbackReady` gates that branch) because a
   * switch that arrives after the element exists arrives after the element was asked to load. What
   * the browser actually decides about `autoplay`, muted or not, has not been read off this runtime
   * — `tools/playback-autoplay-probe.js` is the tool for that, and `docs/TESTING.md` records that it
   * has not run.
   */
  let playbackReady = $state(false);
  onMount(() => {
    // `finally` rather than `then`: the read already turns a refused command into the defaults, and
    // the gate must open whatever it answers with. A `<video>` that never gets built because a
    // setting could not be read is a worse failure than a clip that plays by the defaults.
    void loadPlayback().finally(() => {
      playbackReady = true;
    });
  });
  // No effect here to push `muted` onto the element: the compiler already writes it as a property
  // (`video.muted = …`, measured from svelte 5.57.3's emit) before the element is appended, and
  // re-runs that write when the switch moves. A second copy here would be a second owner.
  $effect(() => {
    const v = videoEl;
    if (!v) return;
    natural = null;
    const claim = () => {
      natural = sizeOfVideo(v);
    };
    if (v.readyState >= 1 /* HAVE_METADATA: the header is already read */) claim();
    v.addEventListener("loadedmetadata", claim);
    return () => v.removeEventListener("loadedmetadata", claim);
  });

  /** Do we know how big this picture is at all? A frame that has not decoded yet,
   * or one whose bitmap came back empty, has no size to talk about — and the UI
   * has to say "not known" rather than print `0×0 px, shown at ?%`. */
  const sized = $derived(!!natural && natural.w > 0 && natural.h > 0);
  /** the scale that puts the whole picture inside the stage: it shrinks a frame
   *  bigger than the window and enlarges one smaller than it (2026-11-23) */
  const fit = $derived(fitScale(natural, stageBox));
  /** Manual + stops at the ordinary ceiling, but never below where Fit already put
   *  the picture: pressing − after Fit has to be one step out, not a jump from 299%
   *  to 800% or back down past what the button in front of the user just did. */
  const ceiling = $derived(Math.max(scaleCeiling(natural), fit));
  /** screen pixels per picture pixel, right now */
  const scale = $derived(fitMode ? fit : clampScale(absScale, ceiling));
  /** the box the media is laid out at, in CSS px; null means "let CSS contain it",
   *  which is what a frame whose own size is not known yet gets */
  const drawn = $derived(drawnSize(natural, scale));
  const frameStyle = $derived(drawn ? `width: ${drawn.w}px; height: ${drawn.h}px` : "");
  /** the honest readout: the picture's own pixels, never the transform */
  const scalePct = $derived(sized ? scalePercent(scale) : null);
  const fitPct = $derived(sized ? scalePercent(fit) : null);
  const atOne = $derived(sized && isOneToOne(scale));
  /**
   * Fit lands on 1:1 only when the stage is already the picture's own size, which is
   * rare, and the bar says so in words rather than leaving two lit buttons to be read
   * as a bug. The other case worth naming is the one the 2026-11-23 report was about:
   * a picture smaller than the window, where Fit has to enlarge it and the readout is
   * therefore above 100%.
   */
  const fitAtOne = $derived(fitIsOneToOne(natural, stageBox));
  const fitUpscales = $derived(fitEnlarges(natural, stageBox));
  /**
   * One clause, printed after the percentage, that says how this zoom relates to the
   * window. Two cases are worth the words: Fit has enlarged a picture smaller than
   * the window, so a number above 100% is the honest answer and not a broken zoom;
   * and the user has zoomed by hand, in which case the bar says what Fit itself would
   * have done.
   */
  const zoomNote = $derived.by(() => {
    if (!sized) return "";
    if (fitMode && fitUpscales) return " · Fit is enlarging it to fill the window";
    if (fitMode && fitAtOne) return " · at this window size Fit is 1:1";
    if (fitPct !== null && scalePct !== null && fitPct !== scalePct) return ` · Fit would be ${fitPct}%`;
    return "";
  });

  /**
   * The bar's whole fact line, built once. The bar is one line (#71), so this is
   * the string that gets clipped at a narrow window — and it is the same string
   * the tooltip carries, because a line and its tooltip that were written twice
   * are two sentences that can disagree.
   */
  const infoLine = $derived.by(() => {
    const bits: string[] = [`${idx + 1}/${items.length}`];
    if (frames.length > 1) bits.push(`picture ${f + 1}/${frames.length}`);
    if (shown?.kind === "full") bits.push("full-res in vault");
    else if (shown?.kind === "video") bits.push("stored video");
    else if (shown) bits.push("preview only");
    if (shown) bits.push(shown.mime);
    if (sized) bits.push(`${natural?.w}×${natural?.h} px, shown at ${scalePct ?? "?"}%${zoomNote}`);
    if (mediaCache.bytes > 0)
      bits.push(`${mediaCache.entries} in cache · ${Math.round(mediaCache.bytes / 1048576)} MB`);
    return bits.join(" · ");
  });

  /** The clipped line in full, plus the one thing the short form cannot say. */
  const infoTitle = $derived(
    mediaCache.bytes > 0
      ? `${infoLine} · this cache holds still pictures in memory; a streamed video is not held here`
      : infoLine,
  );

  /** + / −: leaving Fit means the user owns the number from here on. */
  function zoomBy(factor: number) {
    if (!sized) return;
    fitMode = false;
    absScale = clampScale(scale * factor, ceiling);
  }

  /** Fit (key `0`): the whole picture inside the stage, enlarged to fill it if it is
   *  smaller than the space the window gives. */
  function fitToWindow() {
    fitMode = true;
  }

  /**
   * One picture pixel per screen pixel (key `a`). In this model that is scale 1
   * whatever the picture is, and the media box is laid out at the frame's own
   * pixel count, so the stage scrolls to the whole picture rather than clipping it
   * behind a centred transform. If the frame's own size is not known yet the button
   * says so out loud instead of moving the picture to NaN.
   */
  function actualPixels() {
    if (!sized) {
      toast("this picture's own size is not known yet, so 1:1 cannot be worked out", "warn");
      return;
    }
    fitMode = false;
    absScale = clampScale(oneToOneScale(), ceiling);
  }

  /** New picture on screen, so start at Fit: whatever zoom the last frame was left
   *  at must not decide how this one opens. The size goes with it: a stale number
   *  from the previous frame is what made a 25 MB video open as "360×268 px" — the
   *  tile that stood in for it had claimed the size, and nothing took it back. */
  function resetView() {
    fitMode = true;
    absScale = 1;
    natural = null;
  }

  /** the zoom buttons' shared tooltip: what this picture is, and where we are */
  const zoomHint = $derived(
    natural && natural.w > 0 && natural.h > 0
      ? `this frame is ${natural.w}×${natural.h} px · shown at ${scalePct ?? "?"}% of that` +
        ` · Fit (0) = the whole picture inside the window, enlarged to fill it if it is smaller` +
        ` · 1:1 (a) = one picture pixel per screen pixel` +
        (fitAtOne
          ? " · at this window size Fit is 1:1"
          : fitUpscales && fitMode
            ? " · Fit is enlarging this picture to fill the window"
            : "")
      : "this picture's own pixel size is not known yet, so Fit and 1:1 cannot be measured",
  );

  // #44: bumped on every navigation. A payload that lands after the user moved
  // on is dropped by this token; queued speculative reads are cancelled before
  // they are issued at all (an invoke already on the wire cannot be aborted).
  let nav = 0;

  /** Pull one frame's bytes. `mine` is the navigation token that still owns the
   * screen; a payload answering an older token is thrown away. */
  function openFrame(frameId: number | undefined, mine: number): Promise<void> {
    if (frameId === undefined) {
      entry = null; // the item holds no media at all: the link-only note shows
      loading = false;
      return Promise.resolve();
    }
    return loadMedia(frameId, { urgent: true })
      .then((e) => {
        if (mine !== nav) return;
        entry = e;
      })
      .catch((x) => {
        if (mine !== nav || isCancelled(x)) return;
        entry = null;
        err = String(x);
      })
      .finally(() => {
        if (mine === nav) loading = false;
      });
  }

  function openItem(id: string) {
    const mine = ++nav;
    loading = true;
    err = null;
    resetView();
    f = 0;
    frames = [];
    loadFrames(id)
      .then((list) => {
        if (mine !== nav) return;
        frames = list;
        return openFrame(list[0]?.id, mine);
      })
      .catch((x) => {
        if (mine !== nav || isCancelled(x)) return;
        entry = null;
        err = String(x);
        loading = false;
      });
  }

  $effect(() => {
    if (itemId) openItem(itemId);
  });

  // #44: warm a window on both sides, so backwards is as instant as forwards.
  const windowIds = $derived.by(() => {
    const n = items.length;
    if (n === 0) return [];
    const ids: string[] = [];
    for (let d = -PREFETCH_RADIUS; d <= PREFETCH_RADIUS; d += 1) {
      if (d === 0) continue;
      const at = (((idx + d) % n) + n) % n;
      const id = items[at]?.id;
      if (id && id !== itemId && !ids.includes(id)) ids.push(id);
    }
    return ids;
  });

  /** #62: the frames next to this one, inside the same item. Cheap to know (the
   * list is already in memory) and the ones a step is most likely to want. */
  const nearFrames = $derived.by(() => {
    const here = shown?.id;
    const out: number[] = [];
    for (let i = Math.max(0, f - PREFETCH_RADIUS); i <= Math.min(frames.length - 1, f + PREFETCH_RADIUS); i += 1) {
      const fr = frames[i];
      if (fr && fr.id !== here) out.push(fr.id);
    }
    return out;
  });

  /** #62: warm a neighbour item's frame list (one small metadata read) and only
   * then its first frame, so the item next door costs one BLOB, not forty. */
  function warmItems(itemIds: string[]) {
    for (const id of itemIds) {
      loadFrames(id)
        .then((list) => {
          const first = list[0];
          if (!first || hasMedia(first.id)) return;
          return loadMedia(first.id).catch(() => {});
        })
        .catch(() => {});
    }
  }

  $effect(() => {
    const current = itemId;
    if (!current) return;
    const inside = nearFrames;
    // arrow spam / slideshow skip: anything queued outside the new window dies
    // before it can cost a 40 MB read
    cancelOutsideWindow(new Set(inside.map(String)));
    for (const id of inside) {
      if (hasMedia(id)) continue;
      loadMedia(id).catch(() => {});
    }
    warmItems(windowIds);
  });

  function move(d: number) {
    if (d > 0) idx = idx + 1 < items.length ? idx + 1 : 0; // slideshow wraps
    else idx = idx - 1 >= 0 ? idx - 1 : items.length - 1;
  }

  /** #62: ←/→ walk the pictures inside this item first, and only at the edge do
   * they leave for the next item - which starts at its first picture, because
   * guessing its last frame would mean reading a list we do not have yet. */
  function step(d: number) {
    const next = f + d;
    if (next >= 0 && next < frames.length) {
      f = next;
      const mine = ++nav;
      loading = true;
      err = null;
      resetView();
      void openFrame(frames[next].id, mine);
      return;
    }
    move(d);
  }

  /** #62: jump straight to one picture of this item - the strip is clickable, so
   * a 40-picture gallery does not need 40 arrow presses. */
  function gotoFrame(i: number) {
    if (i === f || i < 0 || i >= frames.length) return;
    f = i;
    const mine = ++nav;
    loading = true;
    err = null;
    resetView();
    void openFrame(frames[i].id, mine);
  }

  /** Anything that takes typed text rather than a click. Written on `tagName`, not `type`, because a
   *  checkbox answers a space and a `select` answers arrows too. */
  function isFormField(el: HTMLElement) {
    return el.tagName === "INPUT" || el.tagName === "TEXTAREA" || el.tagName === "SELECT" ||
      el.isContentEditable;
  }

  function onkey(e: KeyboardEvent) {
    // A field in the bar owns its own typing (#123). Every key this bar answers is a shortcut: a `0`
    // typed into the pace field would run the Fit shortcut, a space would start or stop the slide
    // show, and ←/→ would step pictures mid-edit. Escape still closes the viewer from anywhere — it
    // is not a character anybody types into a number, and a dialog you cannot leave is worse than the
    // bug this guard fixes.
    const typed = e.target as HTMLElement | null;
    if (e.key !== "Escape" && typed && isFormField(typed)) return;
    if (full) showChrome();
    switch (e.key) {
      case "Escape":
        // #35 + #42: the first Esc belongs to the Fullscreen API (WebView2
        // leaves fullscreen before this handler sees the key); a second Esc —
        // arriving with no fullscreenElement — closes the viewer. The chrome
        // autohide below never touches Escape.
        if (document.fullscreenElement) return;
        onClose();
        break;
      case "ArrowRight":
        step(1);
        break;
      case "ArrowLeft":
        step(-1);
        break;
      case " ":
        e.preventDefault();
        slideshow = !slideshow;
        break;
      case "+":
      case "=":
        zoomBy(1.25);
        break;
      case "-":
        zoomBy(1 / 1.25);
        break;
      case "0":
        fitToWindow();
        break;
      case "a":
        actualPixels();
        break;
      case "i":
        if (item) onEdit(item);
        break;
      case "f":
        toggleFull();
        break;
    }
  }

  // #123: the field's text becomes the pace, or it is refused and says so. A refused value leaves the
  // running pace alone — a person who typed 301 gets five seconds and no way to tell.
  function applyPace() {
    const p = slidePace(paceText);
    if (!p.ok) {
      paceNote = p.note;
      return;
    }
    paceSec = p.seconds;
    // What is on screen is what is running: "007" becomes 7, so the field cannot drift from the timer.
    paceText = String(p.seconds);
    paceNote = "";
  }

  // slideshow: one picture (or one video) every `paceSec` seconds (#62: per picture, not per item;
  // #123: the same pace for both), wrapping through the library - step() leaves the item at its last
  // frame, so nothing is skipped. `paceSec` is read inside the effect, which is what makes a pace
  // changed mid-run take effect at once: the effect re-runs, the old timer is cleared, a new one starts.
  $effect(() => {
    if (!slideshow) return;
    const t = setInterval(() => step(1), slideIntervalMs(paceSec));
    return () => clearInterval(t);
  });

  let root = $state<HTMLDivElement | null>(null);
  onMount(() => root?.focus());

  // #35: fullscreen mode (WebView2 supports the Fullscreen API). Esc leaves
  // fullscreen first (native behavior, synced via the event below); a second
  // Esc then closes the viewer.
  let full = $state(false);
  function toggleFull() {
    if (document.fullscreenElement) void document.exitFullscreen();
    else if (root) void root.requestFullscreen().catch(() => {});
  }
  $effect(() => {
    const h = () => (full = !!document.fullscreenElement);
    document.addEventListener("fullscreenchange", h);
    return () => document.removeEventListener("fullscreenchange", h);
  });

  // #42: the bar is an overlay in fullscreen and hides itself again after two
  // seconds of no pointer and no key. Any movement brings it back.
  const CHROME_HIDE_MS = 2000;
  let chromeUp = $state(true);
  let barHover = $state(false);
  let chromeTimer: ReturnType<typeof setTimeout> | undefined;

  function hideChromeSoon() {
    clearTimeout(chromeTimer);
    chromeTimer = setTimeout(() => {
      if (barHover) hideChromeSoon(); // pointer is on the bar: keep it usable
      else chromeUp = false;
    }, CHROME_HIDE_MS);
  }

  function showChrome() {
    chromeUp = true;
    hideChromeSoon();
  }

  $effect(() => {
    if (!full) {
      clearTimeout(chromeTimer);
      chromeUp = true;
      return;
    }
    showChrome();
    return () => clearTimeout(chromeTimer);
  });

  // ---------- image frames (#44) ----------
  let frame = $state<HTMLCanvasElement | null>(null);
  let paintSeq = 0;
  /** the canvas element that currently holds a transferred bitmap */
  let painted: HTMLCanvasElement | null = null;
  /** the bytes are stills-sized but the decoder said no (HEIF, a broken file) */
  let decodeFailed = $state(false);

  $effect(() => {
    const current = entry;
    const cv = frame;
    if (decodeFailed) decodeFailed = false;
    if (!current || !cv || !isStill || !current.bytes) return;
    const ctx = cv.getContext("bitmaprenderer");
    if (!ctx) {
      decodeFailed = true; // no bitmaprenderer: the stand-in stays on screen
      return;
    }
    if (cv !== painted) frameReady = false; // fresh element: nothing on it yet
    const mine = ++paintSeq;
    // createImageBitmap wants a Blob (the standard source, and the decode runs
    // off the main thread). The Blob is born and dies inside this call: it
    // never gets an object URL, and the cache itself stays a plain Uint8Array.
    const source = new Blob([current.bytes], { type: current.mime });
    createImageBitmap(source)
      .then((bmp) => {
        if (mine !== paintSeq || frame !== cv) {
          bmp.close(); // a newer navigation won while this was decoding
          return;
        }
        // The size has to be read BEFORE the transfer: `transferFromImageBitmap`
        // detaches the bitmap, and a detached ImageBitmap reports 0x0. Reading it
        // after (which is what shipped) made every full-res frame report 0x0, so
        // the fit factor was 0, 1:1 was disabled, the readout fell back to
        // "zoom 100%" and the info line said "0×0 px, shown at ?%" — measured live
        // on 2026-11-22 with tools\viewer-layout-probe.js (a 2400x1600 frame drawn
        // at 1085x723 reported no size at all).
        const w = bmp.width;
        const h = bmp.height;
        cv.width = w;
        cv.height = h;
        ctx.transferFromImageBitmap(bmp);
        painted = cv;
        frameReady = true;
        // the numbers the Fit / 1:1 buttons and the info line need
        natural = { w, h };
      })
      .catch(() => {
        // decoder refused this image: keep the stand-in rather than a spinner.
        // `decodeFailed` is what says so — the stage no longer guesses.
        if (mine === paintSeq) decodeFailed = true;
      });
  });

  // ---------- what may be said about this frame ----------
  // One of the stage's branches can put this frame on screen?
  const onStage = $derived(
    !!playSrc || (isGif && !!elementSrc) || isStill,
  );

  // Anything the stage *cannot* show is a toast, not a line inside the stage: the
  // review measured the note taking horizontal space from the picture it described
  // (and it was being shown for every picture, because the old condition tested
  // `shown` — the frame's metadata row — which is always present).
  const warnedAbout = new Set<string>();
  $effect(() => {
    const fr = shown;
    const e = entry;
    if (!fr || loading || err) return;
    let line: string | null = null;
    if (e && e.tooBig !== null) {
      line =
        `this clip is ${tooBigMB} MB in the vault — past the ${INLINE_MAX_MB} MB this app used to ` +
        `hand over in one piece, so it streams by range; *Remove stored video* in the editor ` +
        `drops the copy again.`;
    } else if (isVideo && !playSrc) {
      // the vault is open but its media stream is not (the bind failed at
      // unlock): video has no other way to reach this player
      line = "the local media stream is not running, so this session cannot play video";
    } else if (!onStage) {
      // Nothing to show at all is the stage's own message, not a warning; the
      // two real cases (bytes the backend would not inline, a format this build
      // cannot decode) are the sentences below.
      if (!e || e.kind === "none") return;
      line = `this frame is stored as ${e.mime} (${shownMB} MB in the vault) and this build cannot show that format`;
    } else if (isStill && decodeFailed) {
      line =
        `the stored ${e?.mime ?? fr.mime} frame (${shownMB} MB) could not be decoded by this build, ` +
        `so the saved thumbnail is on screen instead`;
    }
    if (!line) return;
    // One sentence per frame per reason: walking a hundred pictures must not
    // queue a hundred toasts, and a real repeat still re-arms the timer.
    const key = `${fr.id}|${line}`;
    if (warnedAbout.has(key)) return;
    warnedAbout.add(key);
    if (warnedAbout.size > 80) warnedAbout.clear();
    toast(line, "warn");
  });

  /** Lets go of whatever the canvas is showing (TS lib has no reset() on the
   * bitmaprenderer context; a 0x0 backing store drops the frame). */
  function dropFrame() {
    paintSeq += 1;
    if (frame) {
      frame.width = 0;
      frame.height = 0;
    }
    painted = null;
    frameReady = false;
    // no picture on screen, so no picture size to claim
    natural = null;
  }

  // #44 privacy: if the cache is wiped under this view (Lock, Nuke, panic-hidden
  // window), the frame it holds goes with it. Asking again is correct either
  // way: a locked vault answers "vault is locked", a merely minimised one just
  // refills from the still-open vault.
  let cacheEpoch = mediaCache.epoch;
  $effect(() => {
    if (mediaCache.epoch === cacheEpoch) return;
    cacheEpoch = mediaCache.epoch;
    dropFrame();
    entry = null;
    err = null;
    // #79: a stream grant dies with the session too. Dropping `altPlay` takes the
    // `<video>` element out of the DOM, so nothing keeps rendering from what the
    // player already buffered; the re-open below re-probes, and a locked vault
    // refuses a fresh grant.
    altPlay = null;
    altProbe = "idle";
    if (itemId) openItem(itemId);
  });

  onDestroy(() => {
    clearTimeout(chromeTimer);
    dropFrame();
    entry = null;
  });
</script>

<svelte:window onkeydown={onkey} />

<div
  class="viewer"
  class:fullscreen={full}
  class:chrome-down={full && !chromeUp}
  bind:this={root}
  tabindex="-1"
  role="dialog"
  aria-label="media viewer"
  onpointermove={() => full && showChrome()}
>
  <div class="viewer-stage" bind:this={stageEl}>
    <!-- The media always sits inside a box that already fills the stage, so the
         strip and the control bar stop moving when a picture lands: the stage
         used to be sized by whatever happened to be on it, so a card with a
         360 px tile opened into a stage that grew twice in the first second. -->
    <div class="frame-box">
      {#if playSrc && playbackReady}
        <!-- svelte-ignore a11y_media_has_caption -->
        <!-- #79: the bytes stream by range from the app's own loopback media
             stream — `playSrc` is a session url, never a path or an origin.
             A video is sized like every other frame: its own pixels come from
             loadedmetadata, so Fit / 1:1 / + / - have a number to work against
             (see videoEl below). Measured live on 2026-11-23 without this: the
             element was laid out at 1280×954 inside a stage that had 712 px of
             height, Fit and 1:1 did nothing, and the bar described the tile that
             had stood in for it ("360×268 px").
             #108: `controls`, `loop` and `muted` come from the vault's player
             record instead of this markup. Measured from the installed compiler
             (tools/svelte-muted-check.js): all three are written as element
             properties before the element is appended, so a mute is on the element
             by the time the page asks it to load. What the browser then decides
             about `autoplay` is not measured here. -->
        <video
          src={playSrc}
          controls={playback.showControls}
          loop={playback.loopVideo}
          autoplay
          muted={playback.muted}
          bind:this={videoEl}
          class:sized={!!drawn}
          style={frameStyle}
        ></video>
      {:else if isGif && elementSrc}
        <img
          src={elementSrc}
          alt={item?.title ?? ""}
          class:sized={!!drawn}
          style={frameStyle}
          onload={(e) => (natural = sizeOf(e.currentTarget))}
        />
      {:else if isStill}
        {#if poster && !frameReady}
          <img
            class="frame-poster"
            class:sized={!!drawn}
            src={poster}
            alt={item?.title ?? ""}
            onload={(e) => (natural = sizeOf(e.currentTarget))}
            style={frameStyle}
          />
        {/if}
        <canvas
          class="viewer-frame"
          class:shown={frameReady}
          class:sized={!!drawn}
          bind:this={frame}
          style={frameStyle}
        ></canvas>
      {:else if poster && !err}
        <!-- The tile is genuinely what is on screen here, so its pixels are the
             honest size - except for a video, where this tile is only the stand-in
             while the file decrypts, and the video element reports its own size
             when it arrives. Claiming the tile's size for the video is how a
             25 MB clip opened as "360×268 px". -->
        <img
          class="frame-poster"
          class:sized={!!drawn}
          src={poster}
          alt={item?.title ?? ""}
          onload={(e) => {
            if (!isVideo) natural = sizeOf(e.currentTarget);
          }}
          style={frameStyle}
        />
      {/if}
    </div>

    <!-- Stage text floats over the stage (see .viewer-note): a sentence must
         never take horizontal space away from the picture it is talking about.
         Anything that is a *warning* rather than the stage's own content is a
         toast instead, and disappears by itself. -->
    {#if loading}
      <div class="viewer-note stage-note">loading…</div>
    {:else if err}
      <div class="viewer-note stage-note">{err}</div>
    {:else if !onStage && (!entry || entry.kind === "none")}
      <!-- The two ways a thing with no vault row can still play: `disk_play_url`
           (the tick: the app is asking whether a file on this machine is behind the
           item) and `link_play_url` (the button: ask the host for a stream grant).
           The button only appears when the probe found no local file. -->
      <div class="viewer-note">
        {noMediaNote}
        {#if altProbe === "busy"}
          <span class="note-tick"> · checking for a file on this machine…</span>
        {:else if altProbe === "done" && frames.length === 0}
          <button class="note-button" onclick={tryLinkPlay}>Play from link</button>
        {/if}
      </div>
    {/if}
  </div>

  {#if frames.length > 1}
    <!-- #62: every picture this item holds. Chips rather than real thumbnails on
         purpose: the vault keeps one tile per item (#54), so 40 tiles would mean
         decoding 40 full-res copies to paint 40 small squares. The title says what
         each frame is, including its size in the vault. -->
    <div class="viewer-strip" role="group" aria-label="pictures in this item">
      {#each frames as fr, i (fr.id)}
        <button
          class="strip-tile"
          class:here={i === f}
          onclick={() => gotoFrame(i)}
          title={`${fr.kind} · ${fr.mime} · ${Math.max(1, Math.round(fr.size / 1024))} KB in the vault`}
          aria-label={`picture ${i + 1} of ${frames.length}`}
        >{i + 1}</button>
      {/each}
      <span class="strip-hint">
        {frames.length} pictures in this item — ← / → step through them, then the next item
      </span>
    </div>
  {/if}

  <div
    class="viewer-bar"
    role="group"
    aria-label="viewer controls"
    onpointerenter={() => (barHover = true)}
    onpointerleave={() => {
      barHover = false;
      if (full) hideChromeSoon();
    }}
  >
    <div class="viewer-info">
      <strong title={item?.title ?? ""}>{item?.title ?? ""}</strong>
      <!-- One line, clipped, full text on hover (#71): the bar's height is the
           stage's leftover, and the stage is what Fit measures against. -->
      <span class="hint" title={infoTitle}>{infoLine}</span>
    </div>
    <div class="row">
      <button onclick={() => step(-1)} title="previous picture, then the previous item (←)">◀</button>
      <button onclick={() => step(1)} title="next picture, then the next item (→)">▶</button>
      <button class:active={slideshow} onclick={() => (slideshow = !slideshow)} title="slideshow (space)">
        ▶▶ {slideshow ? "Stop" : "Slideshow"}
      </button>
      {#if slideshow}
        <!-- The pace is only worth a control while a run is going (#123). One line; the bound and the
             per-session rule live in the tooltip. -->
        <label
          class="viewer-pace"
          title="seconds each picture or video stays up. 1 to 300. This session only — a new one starts at 4 s."
        >
          every
          <input
            type="text"
            inputmode="numeric"
            spellcheck="false"
            bind:value={paceText}
            onchange={applyPace}
            onkeydown={(e) => e.key === "Enter" && applyPace()}
            aria-label="seconds per slide"
          />
          s
        </label>
        {#if paceNote}
          <span class="pace-note" title={paceNote}>{paceNote}</span>
        {/if}
      {/if}
      <span class="viewer-zoom" role="group" aria-label="zoom">
        <button
          onclick={() => zoomBy(1 / 1.25)}
          disabled={!sized}
          title={sized
            ? "zoom out: 1.25 steps, counted against the picture's own pixels (−)"
            : "zooming needs the picture's own pixel size, which is not known yet"}
        >
          −
        </button>
        <button
          class:active={fitMode}
          aria-pressed={fitMode}
          onclick={fitToWindow}
          title="Fit: the whole picture inside the window, enlarged to fill it if it is smaller (0)"
        >
          Fit
        </button>
        <button
          class:active={atOne}
          aria-pressed={atOne}
          disabled={!sized}
          onclick={actualPixels}
          title={sized
            ? `1:1: one screen pixel per picture pixel — this frame is ${natural?.w}×${natural?.h} px, drawn at exactly that` +
              (fitUpscales ? ` · Fit shows it bigger than that, at ${fitPct ?? "?"}%` : "") +
              " (a)"
            : "1:1 needs the picture's own pixel size, which is not known yet"}
        >
          1:1
        </button>
        <button
          onclick={() => zoomBy(1.25)}
          disabled={!sized}
          title={sized
            ? `zoom in: 1.25 steps, up to ${Math.round(ceiling * 100)}% of the picture's own pixels (+)`
            : "zooming needs the picture's own pixel size, which is not known yet"}
        >
          +
        </button>
        <!-- The number is always the picture's own pixels: there is no transform to
             report any more, the media is laid out at `own pixels x scale` in CSS px.
             "100%" used to be a button label that meant "fit", which is how the
             2026-11-15 "Actual is NaN%" report and its follow-up both read as
             broken. Unknown is shown as "?" and explained on hover. -->
        <span
          class="zoom-readout"
          class:unknown={scalePct === null}
          title={zoomHint}
          aria-label="scale against the picture's own pixels"
        >
          {scalePct === null ? "?" : `${scalePct}%`}
        </span>
      </span>
      <button onclick={() => item && onEdit(item)} title="open the editor (i)">Edit</button>
      <button class:active={full} onclick={toggleFull} title="fullscreen (f)">⛶</button>
      <button class="ghost" onclick={onClose} title="close (Esc)">Close</button>
    </div>
  </div>
</div>
