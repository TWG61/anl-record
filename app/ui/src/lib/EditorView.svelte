<script lang="ts">
  // Video düzenleyici. Dururken ve sarılırken tek tek kareler, oynarken canlı yayın gösterilir;
  // ikisi de kaydedilecek videoyu yapan yerden gelir. Yazılar burada, görüntünün üstüne çizilir.
  import { onDestroy, onMount, untrack } from "svelte";
  import {
    api,
    isBroken,
    type EditPlan,
    type EditPreview,
    type JobInfo,
    type RecordingEntry,
    type TranscodeResult,
  } from "./api";
  import CaptionView from "./CaptionView.svelte";
  import {
    addCaption,
    addVideo,
    cropFor,
    cutAway,
    duplicate,
    loadDraft,
    moveCrop,
    newEdit,
    pictureSize,
    place,
    planOf,
    removeCaption,
    removeClip,
    saveDraft,
    setCaption,
    setClip,
    shapeRatio,
    sizeCrop,
    span,
    split,
    starts,
    total,
    type Caption,
    type Edit,
    type Media,
    type Picked,
    type Shape,
  } from "./editor";
  import EditTimeline from "./EditTimeline.svelte";
  import ExportDialog from "./ExportDialog.svelte";
  import { clock, dateTime, percent, preciseClock, short, t, type TextKey } from "./i18n.svelte";
  import { drag } from "./pointer";
  import Select from "./Select.svelte";

  let {
    recording,
    recordings,
    jobs,
    locked,
    onClose,
    onExport,
    onStopJob,
    onPlay,
    onOpen,
  }: {
    recording: RecordingEntry;
    recordings: RecordingEntry[];
    jobs: JobInfo[];
    /** Üstünde başka bir pencere açık; tuşlar onundur. */
    locked: boolean;
    onClose: () => void;
    onExport: (plan: EditPlan, quick: boolean) => Promise<TranscodeResult | null>;
    onStopJob: (id: number) => void;
    onPlay: (path: string) => void;
    onOpen: (path: string) => void;
  } = $props();

  let media = $state.raw<Media>({});
  let edit = $state.raw<Edit | null>(null);
  let past = $state.raw<Edit[]>([]);
  let future = $state.raw<Edit[]>([]);
  let error = $state<string | null>(null);
  let time = $state(0);
  let picked = $state.raw<Picked>(null);
  let tab = $state<"piece" | "picture" | "sound" | "text">("piece");
  let exporting = $state(false);
  let timeline = $state<ReturnType<typeof EditTimeline> | null>(null);

  // ─────────── Açılış ───────────

  // svelte-ignore state_referenced_locally
  const path = recording.path;

  async function open(paths: string[]): Promise<Media> {
    const found = await Promise.all(paths.map((p) => api.getPlaybackSource(p).catch(() => null)));
    return Object.fromEntries(paths.flatMap((p, i) => (found[i] && found[i].duration_secs > 0 ? [[p, found[i]]] : [])));
  }

  onMount(async () => {
    const draft = loadDraft(path);
    const paths = [...new Set([path, ...(draft?.clips.map((c) => c.path) ?? [])])];
    const all = await open(paths);
    if (!all[path]) {
      error = t("editNotOpened");
      return;
    }
    // Taslaktaki videolardan silinen ya da kısalan olabilir.
    const clips = (draft?.clips ?? [])
      .filter((c) => all[c.path])
      .map((c) => ({ ...c, end: Math.min(c.end, all[c.path].duration_secs) }))
      .filter((c) => c.end - c.start > 0.05);
    media = all;
    edit = draft && clips.length ? { ...draft, clips } : fresh();
  });

  function fresh(): Edit {
    return newEdit(path, media[path].duration_secs);
  }

  // ─────────── Değişiklikler ───────────

  let lastKey = "";
  let lastAt = 0;
  let restartTimer: ReturnType<typeof setTimeout> | undefined;
  let draftTimer: ReturnType<typeof setTimeout> | undefined;

  /** `key`: aynı düğmenin art arda gelen değişiklikleri tek bir geri alma adımı olur. */
  function change(next: Edit, key = "") {
    if (!edit || next === edit) return;
    const now = performance.now();
    const same = key !== "" && key === lastKey && (key.startsWith("drag") || now - lastAt < 900);
    if (!same) past = [...past.slice(-199), edit];
    [lastKey, lastAt] = [key, now];
    future = [];
    use(next);
  }

  function use(next: Edit) {
    edit = next;
    time = Math.min(time, total(next));
    if (picked?.kind === "clip" && !next.clips.some((c) => c.id === picked!.id)) picked = null;
    if (picked?.kind === "caption" && !next.captions.some((c) => c.id === picked!.id)) picked = null;
    if (playing || restartTimer) {
      // Oynarken yapılan değişiklik de hemen duyulsun, görülsün.
      pause();
      restartTimer = setTimeout(play, 350);
    }
    clearTimeout(draftTimer);
    draftTimer = setTimeout(keep, 500);
  }

  function keep() {
    if (edit) saveDraft(path, JSON.stringify(edit) === JSON.stringify(fresh()) ? null : edit);
  }

  function undo() {
    if (!edit || !past.length) return;
    future = [edit, ...future];
    const last = past[past.length - 1];
    past = past.slice(0, -1);
    lastKey = "";
    use(last);
  }
  function redo() {
    if (!edit || !future.length) return;
    past = [...past, edit];
    const next = future[0];
    future = future.slice(1);
    lastKey = "";
    use(next);
  }

  // ─────────── Görüntü ───────────

  let stageW = $state(0);
  let stageH = $state(0);
  let canvas = $state<HTMLCanvasElement | null>(null);
  let video = $state<HTMLVideoElement | null>(null);
  let playing = $state(false);
  /** Yayının ilk karesi geldi. */
  let moving = $state(false);
  let streamSrc = $state("");
  let streamFrom = 0;

  const all = $derived(edit ? total(edit) : 0);
  /** Kırpma ayarlanırken görüntünün tamamı görünür. */
  const cropping = $derived(tab === "picture" && !!edit?.crop);
  const plan = $derived(edit && planOf(edit, media, null, !cropping));

  /** Görüntünün sahneye sığan boyu. */
  const frame = $derived.by(() => {
    if (!edit) return { w: 0, h: 0 };
    const { w, h } = pictureSize(edit, media, !cropping);
    const k = Math.min(stageW / w, stageH / h);
    return { w: Math.round(w * k), h: Math.round(h * k) };
  });
  const stillH = $derived(Math.min(1080, Math.max(120, Math.ceil((frame.h * (window.devicePixelRatio || 1)) / 60) * 60)));

  let preview: { key: string; urls: EditPreview } | null = null;
  async function previewNow(): Promise<EditPreview> {
    const key = JSON.stringify(plan);
    if (preview?.key !== key) preview = { key, urls: await api.editPreview(plan!) };
    return preview.urls;
  }

  let loading = false;
  let again = false;
  /** Bu anın karesini getirir. Beklerken yer değişirse aradakiler atlanır. */
  async function refresh() {
    if (loading) {
      again = true;
      return;
    }
    loading = true;
    do {
      again = false;
      try {
        const { still_url } = await previewNow();
        if (still_url) {
          const img = new Image();
          img.src = `${still_url}&t=${time.toFixed(3)}&h=${stillH}`;
          await img.decode();
          if (!moving) paint(img, img.naturalWidth, img.naturalHeight);
        }
      } catch (e) {
        console.warn("still", e);
      }
    } while (again && !gone);
    loading = false;
  }

  function paint(from: CanvasImageSource, w: number, h: number) {
    if (!canvas || !w) return;
    canvas.width = w;
    canvas.height = h;
    canvas.getContext("2d")!.drawImage(from, 0, 0);
  }

  $effect(() => {
    if (!plan || !frame.h || playing) return;
    void time;
    void stillH;
    untrack(refresh);
  });

  async function play() {
    clearTimeout(restartTimer);
    restartTimer = undefined;
    if (!edit || playing) return;
    if (time >= all - 0.05) time = 0;
    playing = true;
    try {
      const { stream_url } = await previewNow();
      // Bu arada durdurulmuş olabilir.
      if (!playing) return;
      streamFrom = time;
      streamSrc = stream_url && `${stream_url}&t=${time.toFixed(3)}`;
    } catch {
      playing = false;
    }
  }

  function pause() {
    clearTimeout(restartTimer);
    restartTimer = undefined;
    if (!playing) return;
    if (video && moving) {
      time = Math.min(all, streamFrom + video.currentTime);
      // Kare gelene kadar son görüntü kalsın, ekran kararmasın.
      paint(video, video.videoWidth, video.videoHeight);
    }
    playing = false;
    moving = false;
    streamSrc = "";
  }

  function toggle() {
    if (playing || restartTimer) pause();
    else play();
  }

  /** Oynarken beyaz çizgi videoyla yürür. */
  $effect(() => {
    if (!playing || !moving) return;
    let id = 0;
    const walk = () => {
      if (video) time = Math.min(all, streamFrom + video.currentTime);
      id = requestAnimationFrame(walk);
    };
    id = requestAnimationFrame(walk);
    return () => cancelAnimationFrame(id);
  });

  /** Kapanan yayının bağlantısı açık kalmasın. */
  function letGo(el: HTMLVideoElement) {
    return () => {
      el.removeAttribute("src");
      el.load();
    };
  }

  let gone = false;
  onDestroy(() => {
    gone = true;
    clearTimeout(restartTimer);
    clearTimeout(draftTimer);
    keep();
  });

  // ─────────── Gezinme ───────────

  let resume = false;
  function scrubStart() {
    resume = playing;
    pause();
  }
  function scrubEnd() {
    if (resume) play();
    resume = false;
  }

  function go(to: number) {
    const was = playing;
    pause();
    time = Math.max(0, Math.min(all, to));
    if (was) play();
  }

  function step(by: number) {
    if (!edit) return;
    pause();
    go(time + by / (media[place(edit, time).clip.path]?.fps || 60));
  }

  /** Sıradaki kesim yerine gider. */
  function nextCut(by: 1 | -1) {
    if (!edit) return;
    const cuts = [0, ...starts(edit).slice(1), all];
    const to = by > 0 ? cuts.find((c) => c > time + 0.02) : cuts.findLast((c) => c < time - 0.02);
    if (to !== undefined) go(to);
  }

  // ─────────── Parçalar ───────────

  /** Düğmelerin etkilediği parça: seçili olan, yoksa beyaz çizginin altındaki. */
  const clip = $derived.by(() => {
    if (!edit) return null;
    const id = picked?.kind === "clip" ? picked.id : null;
    return edit.clips.find((c) => c.id === id) ?? place(edit, time).clip;
  });
  const clipNumber = $derived(edit && clip ? edit.clips.indexOf(clip) : 0);
  const caption = $derived(picked?.kind === "caption" ? (edit?.captions.find((c) => c.id === picked!.id) ?? null) : null);

  function doSplit() {
    if (!edit) return;
    change(split(edit, time));
    picked = { kind: "clip", id: place(edit, time).clip.id };
  }

  function remove() {
    if (!edit || !clip) return;
    if (caption) {
      change(removeCaption(edit, caption.id));
    } else if (edit.clips.length > 1) {
      const at = starts(edit)[clipNumber];
      change(removeClip(edit, clip.id));
      picked = null;
      go(at);
    }
  }

  function doDuplicate() {
    if (edit && clip) change(duplicate(edit, clip.id));
  }

  function cut(side: "before" | "after") {
    if (!edit) return;
    change(cutAway(edit, time, side));
    if (side === "before") go(0);
  }

  function pickSpeed(speed: number) {
    if (!edit || !clip) return;
    const at = place(edit, time);
    const next = setClip(edit, clip.id, { speed });
    change(next);
    // Aynı görüntüde kalınsın.
    const i = next.clips.findIndex((c) => c.id === at.clip.id);
    go(starts(next)[i] + (at.source - at.clip.start) / next.clips[i].speed);
  }

  const others = $derived(
    recordings
      .filter((r) => !isBroken(r))
      .map((r) => ({ value: r.path, label: `${r.folder}, ${dateTime(r.modified_unix)} (${clock(r.duration_secs)})` })),
  );

  async function add(p: string) {
    if (!edit) return;
    if (!media[p]) {
      const more = await open([p]);
      if (!more[p]) return;
      media = { ...media, ...more };
    }
    const at = all;
    change(addVideo(edit, p, media[p].duration_secs));
    go(at);
  }

  // ─────────── Kırpma ───────────

  const shapes: Shape[] = ["none", "16:9", "9:16", "1:1", "4:5", "free"];
  const aspect = $derived.by(() => {
    const m = edit && media[edit.clips[0].path];
    return m && m.width && m.height ? m.width / m.height : 16 / 9;
  });
  let drags = 0;

  function pickShape(shape: Shape) {
    if (edit) change({ ...edit, shape, crop: cropFor(shape, aspect) });
  }

  function dragCrop(e: PointerEvent, corner: [right: boolean, bottom: boolean] | null) {
    const before = edit;
    if (!before?.crop) return;
    const crop = before.crop;
    const ratio = shapeRatio(before.shape);
    const key = `drag-crop${++drags}`;
    drag(e, (dx, dy) => {
      const [x, y] = [dx / frame.w, dy / frame.h];
      const next = corner
        ? sizeCrop(crop, corner[0], corner[1], x, y, ratio === null ? null : ratio / aspect)
        : moveCrop(crop, x, y);
      change({ ...before, crop: next }, key);
    });
  }

  // ─────────── Yazılar ───────────

  const colors = ["#ffffff", "#ffd84d", "#ff5a5f", "#5ad1ff", "#6be28a", "#111111"];
  let textarea = $state<HTMLTextAreaElement | null>(null);

  function newCaption() {
    if (!edit) return;
    pause();
    const next = addCaption(edit, time, t("textNew"));
    change(next);
    picked = { kind: "caption", id: next.captions[next.captions.length - 1].id };
    time = Math.max(time, next.captions[next.captions.length - 1].start);
    setTimeout(() => textarea?.select());
  }

  function dragCaption(e: PointerEvent, c: Caption) {
    const before = edit!;
    picked = { kind: "caption", id: c.id };
    tab = "text";
    const key = `drag-text${++drags}`;
    // Ortaya yaklaşınca tam ortaya oturur.
    const middle = (v: number) => (Math.abs(v - 0.5) < 0.012 ? 0.5 : Math.max(0, Math.min(1, v)));
    drag(e, (dx, dy) => {
      change(setCaption(before, c.id, { x: middle(c.x + dx / frame.w), y: middle(c.y + dy / frame.h) }), key);
    });
  }

  function patchCaption(patch: Partial<Caption>, key = "") {
    if (edit && caption) change(setCaption(edit, caption.id, patch), key && `${key}${caption.id}`);
  }

  function pick(p: Picked) {
    picked = p;
    if (p?.kind === "caption") tab = "text";
    else if (tab === "text") tab = "piece";
  }

  // ─────────── Ses ───────────

  const separate = $derived(!!edit && edit.clips.every((c) => (media[c.path]?.audio_tracks ?? 0) >= 3));

  function setTrack(i: number, v: number) {
    if (!edit) return;
    const tracks = [edit.tracks[0] ?? 1, edit.tracks[1] ?? 1];
    tracks[i] = v;
    // İkisi de olduğu gibiyse kaydın kendi karışımı kullanılır.
    change({ ...edit, tracks: tracks.every((x) => x === 1) ? [] : tracks }, `track${i}`);
  }

  // ─────────── Tuşlar ───────────

  function onkeydown(e: KeyboardEvent) {
    if (locked || exporting || !edit) return;
    const el = e.target as HTMLElement;
    if (el.matches("textarea, input:not([type=range])")) return;
    const k = e.key.length === 1 ? e.key.toLowerCase() : e.key;
    let act: (() => void) | undefined;
    if (e.ctrlKey || e.metaKey) {
      act = {
        z: () => (e.shiftKey ? redo() : undo()),
        y: redo,
        d: doDuplicate,
        ArrowRight: () => nextCut(1),
        ArrowLeft: () => nextCut(-1),
      }[k];
    } else if (!e.altKey) {
      act = {
        " ": toggle,
        k: toggle,
        s: doSplit,
        i: () => cut("before"),
        o: () => cut("after"),
        t: () => {
          tab = "text";
          newCaption();
        },
        Delete: remove,
        Backspace: remove,
        ArrowRight: () => (e.shiftKey ? go(time + 1) : step(1)),
        ArrowLeft: () => (e.shiftKey ? go(time - 1) : step(-1)),
        Home: () => go(0),
        End: () => go(all),
        "+": () => timeline?.zoomBy(1.5),
        "-": () => timeline?.zoomBy(1 / 1.5),
      }[k];
    }
    if (!act) return;
    e.preventDefault();
    act();
  }

  const tabs: { id: typeof tab; label: TextKey }[] = [
    { id: "piece", label: "tabPiece" },
    { id: "picture", label: "tabPicture" },
    { id: "sound", label: "sound" },
    { id: "text", label: "tabText" },
  ];
  const speeds = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 2, 3, 4];
</script>

<svelte:window {onkeydown} />

{#snippet icon(d: string)}
  <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path {d} /></svg>
{/snippet}
{#snippet tool(d: string, label: string, act: () => void, disabled = false)}
  <button class="btn icon" title={label} aria-label={label} {disabled} onclick={act}>{@render icon(d)}</button>
{/snippet}
{#snippet slider(label: string, value: number, max: number, by: number, shown: string, set: (v: number) => void)}
  <label class="slider">
    <span>{label}</span><span class="num text-mute">{shown}</span>
    <input type="range" min="0" {max} step={by} {value} oninput={(e) => set(Number(e.currentTarget.value))} />
  </label>
{/snippet}

<div class="editor" role="region" aria-label={t("editor")}>
  <header>
    <button class="btn" onclick={onClose}>{t("back")}</button>
    <span class="min-w-0 flex-1 truncate">{recording.folder} <span class="hint num ml-1">{recording.name}</span></span>
    {#if edit}
      {@render tool("M9 14L4 9l5-5M4 9h10a6 6 0 010 12h-3", `${t("undo")} (Ctrl+Z)`, undo, !past.length)}
      {@render tool("M15 14l5-5-5-5M20 9H10a6 6 0 000 12h3", `${t("redo")} (Ctrl+Y)`, redo, !future.length)}
      <button class="btn" onclick={() => change(fresh())}>{t("startOver")}</button>
      <Select label={t("addVideo")} options={others} onselect={add} />
      <button
        class="btn primary"
        onclick={() => {
          pause();
          exporting = true;
        }}>{t("saveVideo")}</button
      >
    {/if}
  </header>

  {#if error}
    <p class="m-auto">{error}</p>
  {:else if !edit || !clip}
    <p class="hint m-auto">{t("loading")}</p>
  {:else}
    <div class="middle">
      <div class="stage" bind:clientWidth={stageW} bind:clientHeight={stageH}>
        <div class="frame" style:width="{frame.w}px" style:height="{frame.h}px">
          <canvas bind:this={canvas}></canvas>
          {#if streamSrc}
            <!-- svelte-ignore a11y_media_has_caption -->
            <video
              bind:this={video}
              {@attach letGo}
              src={streamSrc}
              autoplay
              class:waiting={!moving}
              onplaying={() => (moving = true)}
              onended={() => {
                pause();
                time = all;
              }}
              onerror={pause}
            ></video>
          {/if}
          {#if cropping && edit.crop}
            {@const c = edit.crop}
            <div
              class="crop"
              style:left="{c.x * 100}%"
              style:top="{c.y * 100}%"
              style:width="{c.w * 100}%"
              style:height="{c.h * 100}%"
              role="presentation"
              onpointerdown={(e) => dragCrop(e, null)}
            >
              {#each [[false, false], [true, false], [false, true], [true, true]] as [right, bottom]}
                <i
                  class:right
                  class:bottom
                  style:cursor={right === bottom ? "nwse-resize" : "nesw-resize"}
                  role="presentation"
                  onpointerdown={(e) => dragCrop(e, [right, bottom])}
                ></i>
              {/each}
            </div>
          {:else}
            {#each edit.captions as c (c.id)}
              {#if time >= c.start - 0.001 && time < c.end}
                <CaptionView caption={c} width={frame.w} height={frame.h} on={caption?.id === c.id} onpointerdown={(e) => dragCaption(e, c)} />
              {/if}
            {/each}
          {/if}
        </div>
      </div>

      <aside>
        <div class="tabs" role="tablist">
          {#each tabs as it}
            <button role="tab" aria-selected={tab === it.id} class:on={tab === it.id} onclick={() => (tab = it.id)}>{t(it.label)}</button>
          {/each}
        </div>
        <div class="panel-body" role="tabpanel">
          {#if tab === "piece"}
            <div>
              <h2 class="section-title num">{t("pieceOf", clipNumber + 1, edit.clips.length)}</h2>
              <p class="hint num m-0 mt-1">{preciseClock(clip.start)} – {preciseClock(clip.end)} ({preciseClock(span(clip))})</p>
            </div>
            <div class="flex items-center justify-between gap-3">
              <span>{t("speed")}</span>
              <Select
                class="w-[96px]"
                label={t("speed")}
                value={clip.speed}
                options={speeds.map((v) => ({ value: v, label: `${short(v)}×` }))}
                onselect={pickSpeed}
              />
            </div>
            <p class="hint m-0">{t("pieceHint")}</p>
          {:else if tab === "picture"}
            <div class="flex flex-col gap-2">
              <h2 class="section-title">{t("cropShape")}</h2>
              <div class="grid grid-cols-3 gap-1.5">
                {#each shapes as s}
                  <button class="btn shape num" class:on={edit.shape === s} aria-pressed={edit.shape === s} onclick={() => pickShape(s)}>
                    {s === "none" ? t("cropNone") : s === "free" ? t("cropFree") : s}
                  </button>
                {/each}
              </div>
              <p class="hint m-0">{t(edit.crop ? "cropHint" : "cropPhone")}</p>
            </div>
            {@render slider(t("fadeIn"), edit.fadeIn, 5, 0.1, t("secsShort", short(edit.fadeIn)), (v) => change({ ...edit!, fadeIn: v }, "fadeIn"))}
            {@render slider(t("fadeOut"), edit.fadeOut, 5, 0.1, t("secsShort", short(edit.fadeOut)), (v) => change({ ...edit!, fadeOut: v }, "fadeOut"))}
          {:else if tab === "sound"}
            <h2 class="section-title num">{t("pieceOf", clipNumber + 1, edit.clips.length)}</h2>
            {@render slider(t("volume"), clip.volume, 2, 0.05, percent(clip.volume * 100), (v) => change(setClip(edit!, clip!.id, { volume: v }), `volume${clip!.id}`))}
            {#if separate}
              {@render slider(t("computerSound"), edit.tracks[0] ?? 1, 2, 0.05, percent((edit.tracks[0] ?? 1) * 100), (v) => setTrack(0, v))}
              {@render slider(t("microphone"), edit.tracks[1] ?? 1, 2, 0.05, percent((edit.tracks[1] ?? 1) * 100), (v) => setTrack(1, v))}
              <p class="hint m-0">{t("tracksHint")}</p>
            {/if}
          {:else}
            <button class="btn" title="{t('textAdd')} (T)" onclick={newCaption}>{t("textAdd")}</button>
            {#if caption}
              <textarea
                bind:this={textarea}
                class="field"
                rows="2"
                aria-label={t("tabText")}
                value={caption.text}
                oninput={(e) => patchCaption({ text: e.currentTarget.value }, "text")}
              ></textarea>
              {@render slider(t("textSize"), Math.round(caption.size * 100), 30, 1, String(Math.round(caption.size * 100)), (v) =>
                patchCaption({ size: Math.max(0.02, v / 100) }, "size"),
              )}
              <div class="flex items-center justify-between gap-2">
                <span>{t("textColor")}</span>
                <div class="flex gap-1.5">
                  {#each colors as c}
                    <button
                      class="color"
                      class:on={caption.color === c}
                      style:background={c}
                      aria-label="{t('textColor')} {c}"
                      aria-pressed={caption.color === c}
                      onclick={() => patchCaption({ color: c })}
                    ></button>
                  {/each}
                </div>
              </div>
              <label class="flex cursor-pointer items-center justify-between gap-2">
                <span>{t("textBox")}</span>
                <input type="checkbox" checked={caption.box} onchange={(e) => patchCaption({ box: e.currentTarget.checked })} />
              </label>
              <div class="grid grid-cols-2 gap-1.5">
                <button class="btn small" disabled={time >= caption.end - 0.1} onclick={() => patchCaption({ start: time })}>{t("textFrom")}</button>
                <button class="btn small" disabled={time <= caption.start + 0.1} onclick={() => patchCaption({ end: time })}>{t("textTo")}</button>
              </div>
            {:else}
              <p class="hint m-0">{t("textNone")}</p>
            {/if}
          {/if}
        </div>
      </aside>
    </div>

    <div class="tools">
      {@render tool("M15 6l-6 6 6 6M6 6v12", `${t("frameBack")} (←)`, () => step(-1))}
      <button class="btn icon" title="{playing ? t('pause') : t('play')} (Space)" aria-label={playing ? t("pause") : t("play")} onclick={toggle}>
        <svg width="18" height="18" viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d={playing ? "M7 5h4v14H7zM13 5h4v14h-4z" : "M8 5v14l11-7z"} /></svg>
      </button>
      {@render tool("M9 6l6 6-6 6M18 6v12", `${t("frameForward")} (→)`, () => step(1))}
      <span class="num time">{preciseClock(time)} <span class="text-mute">/ {preciseClock(all)}</span></span>
      <span class="line"></span>
      <button class="btn small" title="{t('splitHint')} (S)" onclick={doSplit}>{t("split")}</button>
      <button class="btn small" title="{t('cutBeforeHint')} (I)" disabled={time <= 0.05} onclick={() => cut("before")}>{t("cutBefore")}</button>
      <button class="btn small" title="{t('cutAfterHint')} (O)" disabled={time >= all - 0.05} onclick={() => cut("after")}>{t("cutAfter")}</button>
      {@render tool("M9 9h10a1 1 0 011 1v10a1 1 0 01-1 1H9a1 1 0 01-1-1V10a1 1 0 011-1zM5 15H4a1 1 0 01-1-1V4a1 1 0 011-1h10a1 1 0 011 1v1", `${t("duplicate")} (Ctrl+D)`, doDuplicate)}
      {@render tool("M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 002 2h6a2 2 0 002-2l1-12M9 7V4h6v3", `${t("remove")} (Delete)`, remove, !caption && edit.clips.length < 2)}
      <span class="flex-1"></span>
      {@render tool("M4 11a7 7 0 1014 0 7 7 0 00-14 0M16 16l4 4M8 11h6", `${t("zoomOut")} (−)`, () => timeline?.zoomBy(1 / 1.5))}
      {@render tool("M4 11a7 7 0 1014 0 7 7 0 00-14 0M16 16l4 4M8 11h6M11 8v6", `${t("zoomIn")} (+)`, () => timeline?.zoomBy(1.5))}
      {@render tool("M3 5v14M21 5v14M7 12h10M10 9l-3 3 3 3M14 9l3 3-3 3", t("zoomFit"), () => timeline?.zoomFit())}
    </div>

    <EditTimeline
      bind:this={timeline}
      {edit}
      {media}
      {time}
      {picked}
      onscrubstart={scrubStart}
      onscrub={(s) => (time = s)}
      onscrubend={scrubEnd}
      onpick={pick}
      onedit={change}
    />
  {/if}
</div>

{#if exporting && edit}
  <ExportDialog
    {edit}
    {media}
    {jobs}
    {onExport}
    {onStopJob}
    onPlay={(path) => {
      exporting = false;
      onPlay(path);
    }}
    {onOpen}
    onLeave={onClose}
    onClose={() => (exporting = false)}
  />
{/if}

<style>
  .editor {
    position: absolute;
    inset: 0;
    z-index: 40;
    display: flex;
    flex-direction: column;
    background: var(--color-base);
  }
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 2px 12px 8px;
  }
  .middle {
    display: flex;
    flex: 1;
    min-height: 0;
    border-top: 1px solid var(--line);
  }
  .stage {
    display: grid;
    place-items: center;
    flex: 1;
    min-width: 0;
    background: #0c0c0e;
    overflow: hidden;
  }
  .frame {
    position: relative;
    background: #000;
    overflow: hidden;
  }
  .frame > canvas,
  .frame > video {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .frame > video.waiting {
    opacity: 0;
  }
  .crop {
    position: absolute;
    outline: 2px solid #fff;
    outline-offset: -1px;
    box-shadow: 0 0 0 4000px rgba(0, 0, 0, 0.6);
    cursor: move;
    touch-action: none;
  }
  .crop i {
    position: absolute;
    left: 0;
    top: 0;
    width: 22px;
    height: 22px;
  }
  .crop i::after {
    content: "";
    position: absolute;
    left: 0;
    top: 0;
    width: 10px;
    height: 10px;
    background: #fff;
  }
  .crop i.right,
  .crop i.right::after {
    left: auto;
    right: 0;
  }
  .crop i.bottom,
  .crop i.bottom::after {
    top: auto;
    bottom: 0;
  }
  aside {
    display: flex;
    flex-direction: column;
    width: 248px;
    flex-shrink: 0;
    border-left: 1px solid var(--line);
  }
  .tabs {
    display: flex;
    gap: 2px;
    padding: 8px 10px 0;
  }
  .tabs button {
    flex: 1 1 auto;
    height: 28px;
    padding: 0 6px;
    border: none;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--color-mute);
    font: inherit;
    font-size: 12.5px;
    cursor: pointer;
  }
  .tabs button:hover {
    color: var(--color-ink);
  }
  .tabs button.on {
    border-color: var(--color-ink);
    color: var(--color-ink);
    font-weight: 600;
  }
  .panel-body {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    padding: 14px;
    overflow-y: auto;
  }
  .slider {
    display: grid;
    grid-template-columns: 1fr auto;
    gap: 6px 8px;
  }
  .slider input {
    grid-column: 1 / -1;
    width: 100%;
    margin: 4px 0;
  }
  .shape {
    min-width: 0;
    padding: 0 4px;
  }
  .shape.on {
    border-color: var(--color-ink);
  }
  textarea {
    width: 100%;
    padding: 7px 9px;
    line-height: 1.4;
    resize: none;
    user-select: text;
  }
  .color {
    width: 22px;
    height: 22px;
    padding: 0;
    border: 1px solid var(--line-strong);
    border-radius: 50%;
    cursor: pointer;
  }
  .color.on {
    outline: 2px solid var(--color-ink);
    outline-offset: 1px;
  }
  .tools {
    display: flex;
    align-items: center;
    gap: 4px;
    padding: 6px 12px;
    border-top: 1px solid var(--line);
  }
  .small {
    padding: 0 10px;
  }
  .time {
    min-width: 118px;
    padding-left: 6px;
    white-space: nowrap;
  }
  .line {
    width: 1px;
    height: 18px;
    margin: 0 4px;
    background: var(--line);
  }
</style>
