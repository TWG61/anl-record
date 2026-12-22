<script lang="ts">
  // Düzenleyicinin zaman çizgisi: film şeridi, ses dalgası, parçaları kısaltma ve sıralama, yazılar.
  import { onDestroy, tick, untrack } from "svelte";
  import type { PlaybackSource } from "./api";
  import {
    marksOf,
    moveClip,
    place,
    setCaption,
    span,
    starts,
    total,
    trim,
    type Caption,
    type Clip,
    type Edit,
    type Media,
    type Picked,
  } from "./editor";
  import { clock, preciseClock, short, t } from "./i18n.svelte";
  import { drag } from "./pointer";

  let {
    edit,
    media,
    time,
    picked,
    onscrubstart,
    onscrub,
    onscrubend,
    onpick,
    onedit,
  }: {
    edit: Edit;
    media: Media;
    time: number;
    picked: Picked;
    onscrubstart: () => void;
    onscrub: (t: number) => void;
    onscrubend: () => void;
    onpick: (p: Picked) => void;
    /** Aynı `key` ile gelenler tek bir geri alma adımıdır. */
    onedit: (next: Edit, key: string) => void;
  } = $props();

  /** Baştaki ve sondaki uçlardan tutulabilsin diye bırakılan pay. */
  const PAD = 14;
  const ROW = 56;
  const WAVE = 22;
  const MOST = 400;

  let box = $state<HTMLDivElement | null>(null);
  let canvas = $state<HTMLCanvasElement | null>(null);
  let view = $state(600);
  let left = $state(0);
  /** Saniye başına piksel; boşsa her şey sığar. */
  let zoom = $state<number | null>(null);
  /** Bir uç çekilirken ölçek değişmesin. */
  let held = $state<number | null>(null);
  /** Baştan kısaltılan parçanın solunda, bırakılana kadar duran boşluk. */
  let gap = $state.raw<{ from: number; secs: number } | null>(null);
  let moving = $state.raw<{ id: number; dx: number; to: number } | null>(null);
  let scrubbing = false;
  let drags = 0;

  const all = $derived(total(edit));
  const begins = $derived(starts(edit));
  const fit = $derived((view - 2 * PAD) / all);
  const pps = $derived(held ?? Math.max(fit, zoom ?? 0));
  const width = $derived(Math.max(view, Math.round((all + (gap?.secs ?? 0)) * pps + 2 * PAD)));
  const marks = $derived(marksOf(edit, media));

  function x(s: number): number {
    return PAD + (s + (gap && s >= gap.from - 1e-6 ? gap.secs : 0)) * pps;
  }

  // ─────────── Ölçek ───────────

  export async function zoomBy(k: number, anchor?: number) {
    if (!box) return;
    // Yakınlaştırırken bakılan yer (fare ya da beyaz çizgi) yerinde kalır.
    // `left` bir sonraki karede yenilenir; art arda gelen basışlar onu beklemez.
    const seen = x(time) - box.scrollLeft;
    const px = anchor ?? (seen >= 0 && seen <= view ? seen : view / 2);
    const s = (box.scrollLeft + px - PAD) / pps;
    const next = pps * k;
    zoom = next <= fit * 1.001 ? null : Math.min(MOST, next);
    await tick();
    box.scrollLeft = s * pps + PAD - px;
    left = box.scrollLeft;
  }
  export function zoomFit() {
    zoom = null;
  }

  function wheel(e: WheelEvent) {
    if (!box) return;
    if (e.ctrlKey) {
      e.preventDefault();
      zoomBy(e.deltaY < 0 ? 1.25 : 0.8, e.clientX - box.getBoundingClientRect().left);
    } else if (Math.abs(e.deltaY) > Math.abs(e.deltaX)) {
      e.preventDefault();
      box.scrollLeft += e.deltaY;
    }
  }

  // Beyaz çizgi görünür kalsın.
  $effect(() => {
    const at = time;
    untrack(() => {
      if (!box || scrubbing || held !== null) return;
      const px = x(at) - box.scrollLeft;
      if (px < 0 || px > view - 24) box.scrollLeft = x(at) - 60;
    });
  });

  const step = $derived([0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600].find((s) => s * pps >= 66) ?? 7200);
  const ticks = $derived.by(() => {
    const from = Math.max(0, Math.floor((left - PAD) / pps / step));
    const to = Math.min(Math.floor(all / step), Math.ceil((left + view) / pps / step));
    return Array.from({ length: Math.max(0, to - from + 1) }, (_, i) => (from + i) * step);
  });

  // ─────────── Film şeridi ───────────

  /** Parçanın görünen kareleri. Kareler videodaki yerlerine bağlıdır, uç çekilirken kaymaz. */
  function tiles(c: Clip, at: number) {
    const m = media[c.path];
    if (!m?.frame_url) return [];
    const wide = Math.max(28, ROW * (m.width / m.height || 1.78));
    const secs = (wide / pps) * c.speed;
    const seen = (px: number) => (c.start + ((px - x(at)) / pps) * c.speed) / secs;
    const from = Math.max(Math.floor(c.start / secs), Math.floor(seen(left)));
    const to = Math.min(Math.ceil(c.end / secs), Math.ceil(seen(left + view)));
    const grid = secs > 4 ? 1 : 0.5;
    return Array.from({ length: Math.max(0, to - from) }, (_, i) => {
      const mid = Math.min((from + i + 0.5) * secs, m.duration_secs - 0.2);
      return {
        key: from + i,
        x: (((from + i) * secs - c.start) / c.speed) * pps,
        wide,
        src: `${m.frame_url}&t=${(Math.max(0, Math.round(mid / grid)) * grid).toFixed(1)}&h=${ROW * 2}`,
      };
    });
  }

  // ─────────── Ses dalgası ───────────

  let waves = $state.raw<Record<string, { data: Uint8Array; got: number }>>({});
  const asked = new Set<string>();
  const leaving = new AbortController();
  onDestroy(() => leaving.abort());

  $effect(() => {
    for (const c of edit.clips) {
      if (!asked.has(c.path) && media[c.path]?.wave_url) {
        asked.add(c.path);
        loadWave(c.path, media[c.path]).catch(() => {});
      }
    }
  });

  async function loadWave(path: string, m: PlaybackSource) {
    const n = Math.max(400, Math.min(20000, Math.ceil(m.duration_secs * 10)));
    const res = await fetch(`${m.wave_url}&n=${n}`, { signal: leaving.signal });
    if (!res.ok || !res.body) return;
    const data = new Uint8Array(n);
    const reader = res.body.getReader();
    let got = 0;
    let shown = 0;
    for (;;) {
      const { done, value } = await reader.read();
      if (value) {
        const part = value.subarray(0, n - got);
        data.set(part, got);
        got += part.length;
      }
      // Uzun videoda dalga soldan sağa dolar.
      if (done || performance.now() - shown > 120) {
        shown = performance.now();
        waves = { ...waves, [path]: { data, got } };
      }
      if (done) return;
    }
  }

  $effect(() => {
    if (!canvas) return;
    const dpr = window.devicePixelRatio || 1;
    canvas.width = Math.round(view * dpr);
    canvas.height = Math.round(WAVE * dpr);
    const ctx = canvas.getContext("2d")!;
    ctx.scale(dpr, dpr);
    ctx.fillStyle = "rgba(255, 255, 255, 0.8)";
    edit.clips.forEach((c, i) => {
      const wave = waves[c.path];
      const secs = media[c.path]?.duration_secs;
      if (!wave || !secs || moving?.id === c.id) return;
      const x0 = x(begins[i]) - left;
      const x1 = x0 + span(c) * pps;
      const n = wave.data.length;
      for (let px = Math.max(0, Math.ceil(x0)); px < Math.min(view, x1); px++) {
        const s = c.start + ((px - x0) / pps) * c.speed;
        const a = Math.floor((s / secs) * n);
        const b = Math.min(wave.got, Math.max(a + 1, Math.floor(((s + c.speed / pps) / secs) * n)));
        let peak = 0;
        for (let k = a; k < b; k++) peak = Math.max(peak, wave.data[k]);
        const h = Math.min(1, (peak / 255) * Math.sqrt(c.volume)) * WAVE;
        if (h >= 0.5) ctx.fillRect(px, WAVE - h, 1, h);
      }
    });
  });

  // ─────────── Fare ───────────

  function scrub(e: PointerEvent) {
    if (e.button !== 0 || !box) return;
    const edge = box.getBoundingClientRect().left;
    const go = (px: number) => onscrub(Math.max(0, Math.min(all, (px - edge + box!.scrollLeft - PAD) / pps)));
    const from = e.clientX;
    scrubbing = true;
    onscrubstart();
    go(from);
    drag(
      e,
      (dx) => go(from + dx),
      () => {
        scrubbing = false;
        onscrubend();
      },
      0,
    );
  }

  /** Beyaz çizgiye ve işaretlere yaklaşınca tam üstüne oturur. */
  function snap(v: number, near: number[], reach: number): number {
    const best = near.reduce((a, b) => (Math.abs(b - v) < Math.abs(a - v) ? b : a), Infinity);
    return Math.abs(best - v) <= reach ? best : v;
  }

  function pull(e: PointerEvent, clip: Clip, i: number, side: "start" | "end") {
    const before = edit;
    const [scale, key, length] = [pps, `drag${++drags}`, span(clip)];
    const m = media[clip.path];
    const now = place(before, time);
    const near = [...(m?.marks ?? []), ...(now.clip.id === clip.id ? [now.source] : [])];
    onpick({ kind: "clip", id: clip.id });
    onscrubstart();
    held = scale;
    drag(
      e,
      (dx) => {
        const reach = (7 / scale) * clip.speed;
        const at = snap(clip[side] + (dx / scale) * clip.speed, near, reach);
        const next = trim(before, clip.id, side, at, m?.duration_secs ?? clip.end);
        const now = span(next.clips[i]);
        const from = starts(next)[i];
        gap = side === "start" ? { from, secs: length - now } : null;
        onedit(next, key);
        // Ekranda çekilen ucun karesi görünsün.
        onscrub(side === "start" ? from : from + now - 0.001);
      },
      () => {
        gap = null;
        held = null;
        onscrubend();
      },
    );
  }

  function grab(e: PointerEvent, clip: Clip, i: number) {
    if (e.button !== 0) return;
    onpick({ kind: "clip", id: clip.id });
    // Tek parçanın sırası olmaz; sürüklemek videoyu sarar.
    if (edit.clips.length === 1) return scrub(e);
    const from = e.clientX;
    const middle = (k: number) => begins[k] + span(edit.clips[k]) / 2;
    drag(
      e,
      (dx) => {
        const at = middle(i) + dx / pps;
        const to = edit.clips.filter((c, k) => c.id !== clip.id && middle(k) < at).length;
        moving = { id: clip.id, dx, to };
      },
      (moved) => {
        const to = moving?.to;
        moving = null;
        if (moved && to !== undefined) {
          const next = moveClip(edit, clip.id, to);
          onedit(next, `drag${++drags}`);
          onscrub(starts(next)[next.clips.findIndex((c) => c.id === clip.id)]);
        } else if (box) {
          onscrub((from - box.getBoundingClientRect().left + box.scrollLeft - PAD) / pps);
        }
      },
    );
  }

  /** Taşınan parçanın gireceği yer. */
  const slot = $derived.by(() => {
    if (!moving) return null;
    const id = moving.id;
    const from = edit.clips.findIndex((c) => c.id === id);
    if (moving.to === from) return null;
    const k = moving.to > from ? moving.to + 1 : moving.to;
    return k < edit.clips.length ? x(begins[k]) : x(all);
  });

  function caption(e: PointerEvent, c: Caption, part: "start" | "end" | "both") {
    const before = edit;
    const key = `drag${++drags}`;
    onpick({ kind: "caption", id: c.id });
    drag(e, (dx) => {
      const by = dx / pps;
      const reach = 7 / pps;
      const near = [time, ...begins, all];
      if (part === "both") {
        const start = Math.max(0, Math.min(all - (c.end - c.start), snap(c.start + by, near, reach)));
        onedit(setCaption(before, c.id, { start, end: start + c.end - c.start }), key);
      } else {
        onedit(setCaption(before, c.id, { [part]: snap(c[part] + by, near, reach) }), key);
      }
    });
  }
</script>

<div
  bind:this={box}
  bind:clientWidth={view}
  class="box"
  role="group"
  aria-label={t("timeline")}
  onscroll={(e) => (left = e.currentTarget.scrollLeft)}
  onwheel={wheel}
>
  <div class="content" style:width="{width}px" role="presentation" onpointerdown={scrub}>
    <div class="ruler num">
      {#each ticks as s (s)}
        <span style:left="{x(s)}px">{step < 1 ? preciseClock(s) : clock(s)}</span>
      {/each}
    </div>

    <div class="clips" style:height="{ROW}px">
      {#each edit.clips as c, i (c.id)}
        {@const at = begins[i]}
        {@const wide = span(c) * pps}
        {@const on = picked?.kind === "clip" && picked.id === c.id}
        {#if x(at) < left + view + 40 && x(at) + wide > left - 40}
          <div
            class="clip"
            class:on
            class:moving={moving?.id === c.id}
            style:left="{x(at)}px"
            style:width="{Math.max(3, wide - 2)}px"
            style:transform={moving?.id === c.id ? `translateX(${moving.dx}px)` : undefined}
            role="presentation"
            onpointerdown={(e) => grab(e, c, i)}
          >
            {#each tiles(c, at) as f (f.key)}
              <img src={f.src} alt="" draggable="false" style:left="{f.x}px" style:width="{f.wide + 1}px" />
            {/each}
            {#if c.speed !== 1 && wide > 44}<b class="num">{short(c.speed)}×</b>{/if}
            <i class="edge start" role="presentation" onpointerdown={(e) => pull(e, c, i, "start")}></i>
            <i class="edge end" role="presentation" onpointerdown={(e) => pull(e, c, i, "end")}></i>
          </div>
        {/if}
      {/each}
      <canvas bind:this={canvas} class="wave" style:width="{view}px" style:height="{WAVE}px" style:transform="translateY({ROW - WAVE}px)"></canvas>
      {#each marks as m}<span class="mark" style:left="{x(m)}px"></span>{/each}
      {#if slot !== null}<span class="slot" style:left="{slot}px"></span>{/if}
    </div>

    <div class="captions">
      {#each edit.captions as c (c.id)}
        <div
          class="caption"
          class:on={picked?.kind === "caption" && picked.id === c.id}
          style:left="{x(c.start)}px"
          style:width="{Math.max(10, (c.end - c.start) * pps)}px"
          role="presentation"
          onpointerdown={(e) => caption(e, c, "both")}
        >
          <span>{c.text}</span>
          <i class="edge start" role="presentation" onpointerdown={(e) => caption(e, c, "start")}></i>
          <i class="edge end" role="presentation" onpointerdown={(e) => caption(e, c, "end")}></i>
        </div>
      {/each}
    </div>

    <span class="head" style:left="{x(time)}px"></span>
  </div>
</div>

<style>
  .box {
    flex-shrink: 0;
    border-top: 1px solid var(--line);
    background: var(--color-panel);
    /* Yeri hep ayrılır; yakınlaştırınca üstteki görüntü oynamasın. */
    overflow-x: scroll;
    overflow-y: hidden;
  }
  .box::-webkit-scrollbar {
    height: 10px;
  }
  .content {
    position: relative;
    padding-bottom: 6px;
    cursor: pointer;
    touch-action: none;
  }
  .ruler {
    position: relative;
    height: 22px;
    color: var(--color-mute);
    font-size: 11px;
    line-height: 20px;
    overflow: hidden;
  }
  .ruler span {
    position: absolute;
    padding-left: 5px;
    border-left: 1px solid var(--line-strong);
    white-space: nowrap;
  }
  .clips {
    position: relative;
  }
  .clip {
    position: absolute;
    top: 0;
    height: 100%;
    border-radius: 5px;
    background: var(--color-raised);
    overflow: hidden;
    cursor: grab;
  }
  .clip.moving {
    z-index: 4;
    opacity: 0.8;
    cursor: grabbing;
  }
  .clip::after {
    content: "";
    position: absolute;
    inset: 0;
    border: 1px solid rgba(255, 255, 255, 0.14);
    border-radius: 5px;
    background: linear-gradient(transparent 45%, rgba(0, 0, 0, 0.6));
    pointer-events: none;
  }
  .clip.on::after {
    border: 2px solid var(--color-ink);
  }
  .clip img {
    position: absolute;
    top: 0;
    height: 100%;
    max-width: none;
    object-fit: cover;
    pointer-events: none;
  }
  .clip b {
    position: absolute;
    top: 5px;
    left: 11px;
    padding: 0 5px;
    border-radius: 3px;
    background: rgba(0, 0, 0, 0.75);
    font-size: 11px;
    font-weight: 600;
    pointer-events: none;
  }
  .edge {
    position: absolute;
    top: 0;
    bottom: 0;
    z-index: 2;
    width: 9px;
    max-width: 34%;
    cursor: ew-resize;
  }
  .edge.start {
    left: 0;
  }
  .edge.end {
    right: 0;
  }
  .edge::after {
    content: "";
    position: absolute;
    inset: 32% 3px;
    border-radius: 2px;
    background: var(--color-ink);
    opacity: 0;
  }
  .on > .edge::after,
  .edge:hover::after {
    opacity: 1;
  }
  .wave {
    position: sticky;
    left: 0;
    z-index: 1;
    display: block;
    margin-bottom: -22px;
    pointer-events: none;
  }
  .mark {
    position: absolute;
    top: -4px;
    z-index: 3;
    width: 3px;
    height: 10px;
    margin-left: -1.5px;
    border-radius: 1.5px;
    background: var(--color-crimson);
    pointer-events: none;
  }
  .slot {
    position: absolute;
    top: -3px;
    bottom: -3px;
    z-index: 5;
    width: 4px;
    margin-left: -3px;
    border-radius: 2px;
    background: var(--color-warn);
  }
  .captions {
    position: relative;
    height: 24px;
    margin-top: 4px;
  }
  .caption {
    position: absolute;
    top: 0;
    height: 22px;
    padding: 0 10px;
    border: 1px solid var(--line-strong);
    border-radius: 4px;
    background: #3a3a42;
    font-size: 11.5px;
    line-height: 20px;
    overflow: hidden;
    cursor: grab;
  }
  .caption.on {
    border-color: var(--color-ink);
  }
  .caption span {
    display: block;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .head {
    position: absolute;
    top: 0;
    bottom: 2px;
    z-index: 6;
    width: 2px;
    margin-left: -1px;
    background: #fff;
    box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.5);
    pointer-events: none;
  }
  .head::before {
    content: "";
    position: absolute;
    top: 0;
    left: -5px;
    width: 12px;
    height: 12px;
    border-radius: 3px 3px 6px 6px;
    background: #fff;
  }
</style>
