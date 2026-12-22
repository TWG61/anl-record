<script lang="ts">
  // Oynatıcının zaman çubuğu. Sürüklerken video da görüntü de eli izler.
  import { clock, t } from "./i18n.svelte";
  import { newestPicture } from "./pointer";

  let {
    duration,
    time,
    marks = [],
    frameUrl = "",
    aspect = 16 / 9,
    onstart,
    onmove,
    onend,
  }: {
    duration: number;
    time: number;
    marks?: number[];
    frameUrl?: string;
    aspect?: number;
    onstart: () => void;
    onmove: (t: number) => void;
    onend: (t: number) => void;
  } = $props();

  let bar = $state<HTMLDivElement | null>(null);
  let width = $state(1);
  let hover = $state<number | null>(null);
  let picture = $state("");
  let dragging = false;

  const bubble = $derived(aspect >= 1 ? 168 : 168 * aspect * 0.9);
  const left = $derived(Math.max(bubble / 2, Math.min(width - bubble / 2, ((hover ?? 0) / duration) * width)));

  const load = newestPicture((img) => (picture = img.src));

  function at(e: PointerEvent): number {
    const r = bar!.getBoundingClientRect();
    return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)) * duration;
  }

  function look(e: PointerEvent): number {
    const s = at(e);
    hover = s;
    // Uzun videoda yakın anların resmi aynıdır; bir kez istenir.
    const step = Math.max(0.5, Math.round(duration / 600));
    if (frameUrl) load(`${frameUrl}&t=${(Math.round(s / step) * step).toFixed(1)}&h=180`);
    return s;
  }

  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    e.preventDefault();
    bar!.setPointerCapture(e.pointerId);
    dragging = true;
    onstart();
    onmove(look(e));
  }

  function move(e: PointerEvent) {
    const s = look(e);
    if (dragging) onmove(s);
  }

  function up(e: PointerEvent) {
    if (!dragging) return;
    dragging = false;
    onend(at(e));
    if (e.pointerType !== "mouse") hover = null;
  }
</script>

<!-- Klavyede oklar bütün oynatıcıda çalışır, burada ayrıca dinlenmez. -->
<div
  bind:this={bar}
  bind:clientWidth={width}
  class="bar"
  role="slider"
  tabindex="0"
  aria-label={t("position")}
  aria-valuemin={0}
  aria-valuemax={Math.round(duration)}
  aria-valuenow={Math.round(time)}
  aria-valuetext={clock(time)}
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  onpointercancel={up}
  onpointerleave={() => !dragging && (hover = null)}
>
  <div class="track"><i style:transform="scaleX({Math.min(1, time / duration)})"></i></div>
  {#each marks as m}
    <span class="tick" style:left="{Math.min(1, m / duration) * 100}%"></span>
  {/each}
  <span class="knob" style:left="{Math.min(1, time / duration) * 100}%"></span>
  {#if hover !== null}
    <div class="bubble num" style:left="{left}px" style:width="{bubble}px">
      {#if picture}<img src={picture} alt="" style:aspect-ratio={aspect} />{/if}
      <span>{clock(hover)}</span>
    </div>
  {/if}
</div>

<style>
  .bar {
    position: relative;
    flex: 1;
    min-width: 0;
    height: 30px;
    border-radius: 4px;
    cursor: pointer;
    touch-action: none;
  }
  .track {
    position: absolute;
    inset: 12px 0;
    border-radius: 3px;
    background: var(--line-strong);
    overflow: hidden;
  }
  .track i {
    display: block;
    height: 100%;
    background: var(--color-ink);
    transform-origin: left;
  }
  .knob {
    position: absolute;
    top: 8px;
    width: 14px;
    height: 14px;
    margin-left: -7px;
    border-radius: 50%;
    background: var(--color-ink);
  }
  .tick {
    position: absolute;
    top: 3px;
    width: 3px;
    height: 9px;
    margin-left: -1.5px;
    border-radius: 1.5px;
    background: var(--color-crimson);
  }
  .bubble {
    position: absolute;
    bottom: 32px;
    z-index: 5;
    display: flex;
    flex-direction: column;
    align-items: center;
    transform: translateX(-50%);
    border: 1px solid var(--line-strong);
    border-radius: 6px;
    background: var(--color-raised);
    font-size: 12px;
    line-height: 22px;
    overflow: hidden;
    pointer-events: none;
  }
  .bubble img {
    width: 100%;
    object-fit: cover;
    background: #000;
  }
</style>
