<script lang="ts">
  // Linux bölge seçici: ekranı kaplayan, yarı karartılmış pencerede fareyle alan çizilir.
  // Saydam pencere açılamayan masaüstünde (X11, birleştirici yok) arkaya ekranın anlık görüntüsü konur.
  import { onMount } from "svelte";
  import { api } from "./api";
  import { t } from "./i18n.svelte";

  type Point = { x: number; y: number };

  let start = $state<Point | null>(null);
  let end = $state<Point | null>(null);
  let backdrop = $state(false);
  let canvas: HTMLCanvasElement;
  let done = false;

  const box = $derived(
    start && end
      ? {
          left: Math.min(start.x, end.x),
          top: Math.min(start.y, end.y),
          width: Math.abs(end.x - start.x),
          height: Math.abs(end.y - start.y),
        }
      : null,
  );
  const scale = () => window.devicePixelRatio || 1;
  const px = (v: number) => Math.round(v * scale());

  function finish(area: { x: number; y: number; width: number; height: number } | null) {
    if (done) return;
    done = true;
    api.regionPicked(area).catch(() => {});
  }

  function down(e: PointerEvent) {
    if (e.button !== 0) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    start = { x: e.clientX, y: e.clientY };
    end = start;
  }
  function move(e: PointerEvent) {
    if (start) end = { x: e.clientX, y: e.clientY };
  }
  function up(e: PointerEvent) {
    if (e.button !== 0 || !box) return;
    // Bir tıklama ya da çok küçük bir alan seçim sayılmaz; yeniden sürüklenebilir.
    if (px(box.width) < 16 || px(box.height) < 16) {
      start = end = null;
      return;
    }
    finish({ x: px(box.left), y: px(box.top), width: px(box.width), height: px(box.height) });
  }

  onMount(() => {
    document.documentElement.style.background = "transparent";
    document.body.style.background = "transparent";
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") finish(null);
    };
    window.addEventListener("keydown", onKey);
    window.focus();
    api
      .regionBackdrop()
      .then((buf) => {
        if (!buf || buf.byteLength <= 8) return;
        const v = new DataView(buf);
        const w = v.getUint32(0, true);
        const h = v.getUint32(4, true);
        if (buf.byteLength < 8 + w * h * 4) return;
        canvas.width = w;
        canvas.height = h;
        canvas.getContext("2d")?.putImageData(new ImageData(new Uint8ClampedArray(buf, 8, w * h * 4), w, h), 0, 0);
        backdrop = true;
      })
      .catch(() => {});
    return () => window.removeEventListener("keydown", onKey);
  });
</script>

<!-- svelte-ignore a11y_no_static_element_interactions -->
<div
  class="layer"
  onpointerdown={down}
  onpointermove={move}
  onpointerup={up}
  oncontextmenu={(e) => {
    e.preventDefault();
    finish(null);
  }}
>
  <canvas bind:this={canvas} class:hidden={!backdrop}></canvas>
  {#if !box}<div class="shade"></div>{/if}
  <p class="tip">{t("dragArea")}</p>
  {#if box}
    <div class="box" style:left="{box.left}px" style:top="{box.top}px" style:width="{box.width}px" style:height="{box.height}px">
      <span class="size num">{px(box.width)} × {px(box.height)}</span>
    </div>
  {/if}
</div>

<style>
  .layer {
    position: fixed;
    inset: 0;
    cursor: crosshair;
    overflow: hidden;
  }
  .shade {
    position: absolute;
    inset: 0;
    background: rgb(0 0 0 / 0.45);
  }
  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }
  .hidden {
    display: none;
  }
  .tip {
    position: absolute;
    top: 32px;
    left: 50%;
    transform: translateX(-50%);
    margin: 0;
    padding: 8px 14px;
    border-radius: 6px;
    background: rgb(23 23 26 / 0.92);
    color: var(--color-ink);
    font-size: 14px;
    pointer-events: none;
    white-space: nowrap;
  }
  .box {
    position: absolute;
    border: 1px solid #fff;
    box-shadow: 0 0 0 100vmax rgb(0 0 0 / 0.45);
    pointer-events: none;
  }
  .size {
    position: absolute;
    left: 0;
    top: -26px;
    padding: 2px 6px;
    border-radius: 4px;
    background: rgb(23 23 26 / 0.92);
    color: var(--color-ink);
    font-size: 12px;
  }
</style>
