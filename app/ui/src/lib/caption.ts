// Yazıların çizimi. Ekranda görünen de kaydedilen de buradan çıkar, ikisi aynı olur.

import type { TextPicture } from "./api";
import type { Caption } from "./editor";

/** Yazıyı `w`×`h` piksellik bir görüntü için çizer; yeri ve boyu görüntüye oranla döner. */
export function drawCaption(c: Caption, w: number, h: number, canvas = document.createElement("canvas")) {
  const ctx = canvas.getContext("2d", { willReadFrequently: true })!;
  const size = Math.max(6, c.size * h);
  const font = `600 ${size}px "Segoe UI", system-ui, sans-serif`;
  ctx.font = font;
  const lines = c.text.split("\n").flatMap((l) => wrap(ctx, l, w * 0.94));
  const step = size * 1.22;
  const pad = Math.ceil(size * (c.box ? 0.38 : 0.16));
  const widest = Math.max(size * 0.5, ...lines.map((l) => ctx.measureText(l).width));
  canvas.width = Math.ceil(widest) + 2 * pad;
  canvas.height = Math.ceil(step * lines.length) + 2 * pad;

  // Boyu değişen tuval bütün ayarlarını unutur.
  ctx.font = font;
  ctx.textAlign = "center";
  ctx.textBaseline = "middle";
  ctx.lineJoin = "round";
  if (c.box) {
    ctx.fillStyle = "rgba(0, 0, 0, 0.62)";
    corners(ctx, canvas.width, canvas.height, size * 0.22);
    ctx.fill();
  }
  lines.forEach((l, i) => {
    const [x, y] = [canvas.width / 2, pad + step * (i + 0.5)];
    if (!c.box) {
      ctx.strokeStyle = "rgba(0, 0, 0, 0.85)";
      ctx.lineWidth = size * 0.14;
      ctx.strokeText(l, x, y);
    }
    ctx.fillStyle = c.color;
    ctx.fillText(l, x, y);
  });
  const [cw, ch] = [canvas.width / w, canvas.height / h];
  return { canvas, x: c.x - cw / 2, y: c.y - ch / 2, w: cw, h: ch };
}

function wrap(ctx: CanvasRenderingContext2D, line: string, most: number): string[] {
  const out: string[] = [];
  let now = "";
  for (const word of line.split(" ")) {
    const longer = now ? `${now} ${word}` : word;
    if (now && ctx.measureText(longer).width > most) {
      out.push(now);
      now = word;
    } else {
      now = longer;
    }
  }
  return [...out, now];
}

function corners(ctx: CanvasRenderingContext2D, w: number, h: number, r: number) {
  ctx.beginPath();
  ctx.moveTo(r, 0);
  ctx.arcTo(w, 0, w, h, r);
  ctx.arcTo(w, h, 0, h, r);
  ctx.arcTo(0, h, 0, 0, r);
  ctx.arcTo(0, 0, w, 0, r);
  ctx.closePath();
}

/** Kaydedilecek videonun boyunda çizilmiş yazı. */
export function captionPicture(c: Caption, w: number, h: number): TextPicture {
  const d = drawCaption(c, w, h);
  const [pw, ph] = [d.canvas.width, d.canvas.height];
  const { data } = d.canvas.getContext("2d")!.getImageData(0, 0, pw, ph);
  let bytes = "";
  for (let i = 0; i < data.length; i += 0x8000) {
    bytes += String.fromCharCode(...data.subarray(i, i + 0x8000));
  }
  return { x: d.x, y: d.y, w: d.w, h: d.h, start: c.start, end: c.end, pixels_w: pw, pixels_h: ph, rgba: btoa(bytes) };
}
