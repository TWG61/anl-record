<script lang="ts">
  // Görüntünün üstünde duran yazı; kaydedilecek olanla aynı yerden çizilir.
  import { drawCaption } from "./caption";
  import type { Caption } from "./editor";

  let {
    caption,
    width,
    height,
    on,
    onpointerdown,
  }: {
    caption: Caption;
    /** Görüntünün ekrandaki boyu. */
    width: number;
    height: number;
    on: boolean;
    onpointerdown: (e: PointerEvent) => void;
  } = $props();

  let canvas = $state<HTMLCanvasElement | null>(null);
  let at = $state.raw({ x: 0, y: 0, w: 0, h: 0 });

  $effect(() => {
    if (!canvas || width < 2) return;
    const dpr = window.devicePixelRatio || 1;
    const { x, y, w, h } = drawCaption(caption, width * dpr, height * dpr, canvas);
    at = { x, y, w, h };
  });
</script>

<canvas
  bind:this={canvas}
  class:on
  style:left="{at.x * 100}%"
  style:top="{at.y * 100}%"
  style:width="{at.w * 100}%"
  style:height="{at.h * 100}%"
  {onpointerdown}
></canvas>

<style>
  canvas {
    position: absolute;
    cursor: move;
    touch-action: none;
  }
  canvas:hover {
    outline: 1px dashed rgba(255, 255, 255, 0.6);
  }
  canvas.on {
    outline: 1px solid #fff;
  }
</style>
