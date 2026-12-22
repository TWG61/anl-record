// Düzenlemenin hesapları: parçalar, kırpma, yazılar. Hiçbir işlev kendisine verileni değiştirmez,
// yenisini döndürür; geri alma, eski hâlleri saklamaktan ibarettir.

import type { Crop, EditPlan, PlanClip, PlaybackSource } from "./api";

export interface Clip extends PlanClip {
  id: number;
}

/** Videonun üstündeki yazı. */
export interface Caption {
  id: number;
  text: string;
  /** Ortasının yeri ve harflerin boyu, görüntüye oranla. */
  x: number;
  y: number;
  size: number;
  color: string;
  /** Arkasında koyu bir zemin olsun mu. */
  box: boolean;
  /** Düzenlenen videoda göründüğü süre (saniye). */
  start: number;
  end: number;
}

export type Shape = "none" | "free" | "16:9" | "9:16" | "1:1" | "4:5";

export interface Edit {
  clips: Clip[];
  shape: Shape;
  crop: Crop | null;
  /** Bilgisayar sesi ve mikrofonun düzeyi; boşsa kaydın kendi karışımı. */
  tracks: number[];
  fadeIn: number;
  fadeOut: number;
  captions: Caption[];
}

export type Media = Record<string, PlaybackSource>;
export type Picked = { kind: "clip" | "caption"; id: number } | null;

/** Bir parçanın en kısa hâli, videodaki saniye olarak. */
export const SHORTEST = 0.1;

const clamp = (v: number, min: number, max: number) => Math.max(min, Math.min(max, v));

export function newEdit(path: string, secs: number): Edit {
  return {
    clips: [{ id: 1, path, start: 0, end: secs, speed: 1, volume: 1 }],
    shape: "none",
    crop: null,
    tracks: [],
    fadeIn: 0,
    fadeOut: 0,
    captions: [],
  };
}

function nextId(e: Edit): number {
  return 1 + Math.max(0, ...e.clips.map((c) => c.id), ...e.captions.map((c) => c.id));
}

/** Parçanın düzenlenen videoda kapladığı süre. */
export function span(c: Clip): number {
  return (c.end - c.start) / c.speed;
}

export function total(e: Edit): number {
  return e.clips.reduce((sum, c) => sum + span(c), 0);
}

/** Her parçanın başladığı an. */
export function starts(e: Edit): number[] {
  let at = 0;
  return e.clips.map((c) => {
    const begins = at;
    at += span(c);
    return begins;
  });
}

export interface Place {
  index: number;
  clip: Clip;
  begins: number;
  /** Parçanın videosundaki saniye. */
  source: number;
}

/** `t` anında hangi parçanın neresi var. */
export function place(e: Edit, t: number): Place {
  let begins = 0;
  for (let index = 0; ; index++) {
    const clip = e.clips[index];
    if (t < begins + span(clip) - 1e-6 || index === e.clips.length - 1) {
      return { index, clip, begins, source: clamp(clip.start + (t - begins) * clip.speed, clip.start, clip.end) };
    }
    begins += span(clip);
  }
}

/** Aynı görüntünün düzenlemedeki yeri. */
function find(e: Edit, clip: Clip, source: number, near: number): number | null {
  let begins = 0;
  let best: number | null = null;
  for (const c of e.clips) {
    if (c.path === clip.path && source >= c.start - 1e-6 && source < c.end) {
      const t = begins + (source - c.start) / c.speed;
      if (c.id === clip.id) return t;
      if (best === null || Math.abs(t - near) < Math.abs(best - near)) best = t;
    }
    begins += span(c);
  }
  return best;
}

/** Yazı, üstünde durduğu görüntüyle birlikte yer değiştirir; görüntüsü silinirse o da gider. */
function follow(old: Edit, next: Edit, c: Caption): Caption[] {
  const steps = 24;
  for (let i = 0; i < steps; i++) {
    const t = c.start + ((c.end - c.start) * i) / steps;
    const p = place(old, t);
    const start = find(next, p.clip, p.source, t);
    if (start !== null) return [{ ...c, start, end: Math.min(total(next), start + c.end - t) }];
  }
  return [];
}

function withClips(e: Edit, clips: Clip[]): Edit {
  if (!clips.length) return e;
  const next = { ...e, clips };
  next.captions = e.captions.flatMap((c) => follow(e, next, c)).filter((c) => c.end - c.start >= 0.05);
  return next;
}

// ─────────────────────────── Parçalar ───────────────────────────

export function split(e: Edit, t: number): Edit {
  const { index, clip, source } = place(e, t);
  if (source - clip.start < SHORTEST || clip.end - source < SHORTEST) return e;
  const parts = [
    { ...clip, end: source },
    { ...clip, id: nextId(e), start: source },
  ];
  return withClips(e, [...e.clips.slice(0, index), ...parts, ...e.clips.slice(index + 1)]);
}

/** Son parça silinmez; düzenlenecek bir şey kalmalı. */
export function removeClip(e: Edit, id: number): Edit {
  return withClips(
    e,
    e.clips.filter((c) => c.id !== id),
  );
}

export function duplicate(e: Edit, id: number): Edit {
  const i = e.clips.findIndex((c) => c.id === id);
  if (i < 0) return e;
  return withClips(e, [...e.clips.slice(0, i + 1), { ...e.clips[i], id: nextId(e) }, ...e.clips.slice(i + 1)]);
}

export function addVideo(e: Edit, path: string, secs: number): Edit {
  return withClips(e, [...e.clips, { id: nextId(e), path, start: 0, end: secs, speed: 1, volume: 1 }]);
}

/** Parçayı, kalan parçaların arasında `to` numaralı yere koyar. */
export function moveClip(e: Edit, id: number, to: number): Edit {
  const from = e.clips.findIndex((c) => c.id === id);
  const at = clamp(to, 0, e.clips.length - 1);
  if (from < 0 || from === at) return e;
  const rest = e.clips.filter((c) => c.id !== id);
  return withClips(e, [...rest.slice(0, at), e.clips[from], ...rest.slice(at)]);
}

export function setClip(e: Edit, id: number, patch: Partial<Pick<Clip, "speed" | "volume">>): Edit {
  return withClips(
    e,
    e.clips.map((c) => (c.id === id ? { ...c, ...patch } : c)),
  );
}

/** Parçanın başını ya da sonunu videonun `source` saniyesine getirir. */
export function trim(e: Edit, id: number, side: "start" | "end", source: number, secs: number): Edit {
  return withClips(
    e,
    e.clips.map((c) => {
      if (c.id !== id) return c;
      return side === "start"
        ? { ...c, start: clamp(source, 0, c.end - SHORTEST) }
        : { ...c, end: clamp(source, c.start + SHORTEST, Math.max(secs, c.end)) };
    }),
  );
}

/** `t` anından öncesini ya da sonrasını atar. */
export function cutAway(e: Edit, t: number, side: "before" | "after"): Edit {
  const { index, clip, source } = place(e, t);
  if (side === "before") {
    if (clip.end - source < SHORTEST) return withClips(e, e.clips.slice(index + 1));
    return withClips(e, [{ ...clip, start: source }, ...e.clips.slice(index + 1)]);
  }
  if (source - clip.start < SHORTEST) return withClips(e, e.clips.slice(0, index));
  return withClips(e, [...e.clips.slice(0, index), { ...clip, end: source }]);
}

/** Kayıt sırasında işaretlenen anların düzenlemedeki yerleri. */
export function marksOf(e: Edit, media: Media): number[] {
  const at = starts(e);
  return e.clips.flatMap((c, i) =>
    (media[c.path]?.marks ?? []).filter((m) => m >= c.start && m < c.end).map((m) => at[i] + (m - c.start) / c.speed),
  );
}

// ─────────────────────────── Yazılar ───────────────────────────

export function addCaption(e: Edit, t: number, text: string): Edit {
  const all = total(e);
  const start = clamp(t, 0, Math.max(0, all - 0.5));
  const c: Caption = {
    id: nextId(e),
    text,
    x: 0.5,
    y: 0.84,
    size: 0.08,
    color: "#ffffff",
    box: false,
    start,
    end: Math.min(all, start + 4),
  };
  return { ...e, captions: [...e.captions, c] };
}

export function setCaption(e: Edit, id: number, patch: Partial<Caption>): Edit {
  const all = total(e);
  return {
    ...e,
    captions: e.captions.map((old) => {
      if (old.id !== id) return old;
      const c = { ...old, ...patch };
      c.start = clamp(c.start, 0, all - SHORTEST);
      c.end = clamp(c.end, c.start + SHORTEST, all);
      return c;
    }),
  };
}

export function removeCaption(e: Edit, id: number): Edit {
  return { ...e, captions: e.captions.filter((c) => c.id !== id) };
}

// ─────────────────────────── Kırpma ───────────────────────────

/** Görüntünün en/boy oranı olarak bir kırpma biçimi. */
export function shapeRatio(s: Shape): number | null {
  if (s === "none" || s === "free") return null;
  const [w, h] = s.split(":").map(Number);
  return w / h;
}

/** Bu biçimde sığan en büyük çerçeve, ortada. `aspect`: kaydın en/boy oranı. */
export function cropFor(s: Shape, aspect: number): Crop | null {
  if (s === "none") return null;
  const ratio = shapeRatio(s);
  if (ratio === null) return { x: 0.1, y: 0.1, w: 0.8, h: 0.8 };
  const [w, h] = [Math.min(1, ratio / aspect), Math.min(1, aspect / ratio)];
  return { x: (1 - w) / 2, y: (1 - h) / 2, w, h };
}

export function moveCrop(c: Crop, dx: number, dy: number): Crop {
  return { ...c, x: clamp(c.x + dx, 0, 1 - c.w), y: clamp(c.y + dy, 0, 1 - c.h) };
}

/** Bir köşesinden çekilen çerçeve; karşı köşe yerinde kalır. `ratio`: korunacak en/boy (oranların oranı). */
export function sizeCrop(c: Crop, right: boolean, bottom: boolean, dx: number, dy: number, ratio: number | null): Crop {
  const smallest = 0.1;
  const [roomX, roomY] = [right ? 1 - c.x : c.x + c.w, bottom ? 1 - c.y : c.y + c.h];
  let w = clamp(c.w + (right ? dx : -dx), smallest, roomX);
  let h = clamp(c.h + (bottom ? dy : -dy), smallest, roomY);
  if (ratio !== null) {
    w = Math.min(Math.max(w, h * ratio), roomX, roomY * ratio);
    h = w / ratio;
  }
  return { x: right ? c.x : c.x + c.w - w, y: bottom ? c.y : c.y + c.h - h, w, h };
}

// ─────────────────────────── Kaydetme ───────────────────────────

/** Bitmiş görüntünün boyu: ilk parçanın videosu, kırpılmış hâliyle. */
export function pictureSize(e: Edit, media: Media, cropped = true): { w: number; h: number } {
  const m = media[e.clips[0].path];
  const [w, h] = [m?.width || 1920, m?.height || 1080];
  const c = cropped ? e.crop : null;
  return c ? { w: Math.max(2, w * c.w), h: Math.max(2, h * c.h) } : { w, h };
}

const even = (v: number) => Math.max(64, Math.min(4096, Math.round(v / 2) * 2));

/** `side`: görüntünün kısa kenarı kaç piksel olsun; verilmezse olduğu gibi. */
export function outputSize(e: Edit, media: Media, side: number | null = null, cropped = true) {
  const s = pictureSize(e, media, cropped);
  const k = side === null ? 1 : side / Math.min(s.w, s.h);
  return { width: even(s.w * k), height: even(s.h * k) };
}

export function planOf(e: Edit, media: Media, side: number | null = null, cropped = true): EditPlan {
  return {
    clips: e.clips.map(({ path, start, end, speed, volume }) => ({ path, start, end, speed, volume })),
    crop: cropped ? e.crop : null,
    ...outputSize(e, media, side, cropped),
    track_volumes: e.tracks,
    fade_in: e.fadeIn,
    fade_out: e.fadeOut,
    texts: [],
    quality: "good",
  };
}

/** Yalnızca kesilip atılmışsa görüntü yeniden işlenmeden, saniyeler içinde kaydedilebilir. */
export function onlyCuts(e: Edit): boolean {
  return (
    !e.crop &&
    !e.captions.length &&
    !e.tracks.length &&
    e.fadeIn === 0 &&
    e.fadeOut === 0 &&
    e.clips.every((c) => c.path === e.clips[0].path && c.speed === 1 && c.volume === 1)
  );
}

// ─────────────────────────── Yarım kalan düzenlemeler ───────────────────────────

const STORE = "anl-edits";

type Drafts = Record<string, { edit: Edit; at: number }>;

function drafts(): Drafts {
  try {
    return JSON.parse(localStorage.getItem(STORE) ?? "{}");
  } catch {
    return {};
  }
}

export function loadDraft(path: string): Edit | null {
  return drafts()[path]?.edit ?? null;
}

/** Pencere kapansa da düzenleme kaldığı yerden sürsün. Boş verilirse unutulur. */
export function saveDraft(path: string, edit: Edit | null) {
  const all = drafts();
  delete all[path];
  if (edit) all[path] = { edit, at: Date.now() };
  const newest = Object.entries(all)
    .sort((a, b) => b[1].at - a[1].at)
    .slice(0, 12);
  try {
    localStorage.setItem(STORE, JSON.stringify(Object.fromEntries(newest)));
  } catch {
    // Yer yoksa düzenleme yalnızca bu pencerede durur.
  }
}
