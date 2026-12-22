/**
 * Basılan öğeyi bırakılana kadar izler. `dx` ve `dy` basılan yere olan uzaklıktır.
 * Parmak ya da fare biraz oynamadan sürükleme sayılmaz; o zaman `end(false)` gelir.
 */
export function drag(
  e: PointerEvent,
  move: (dx: number, dy: number) => void,
  end: (moved: boolean) => void = () => {},
  threshold = 4,
) {
  if (e.button !== 0) return;
  e.preventDefault();
  e.stopPropagation();
  const el = e.currentTarget as HTMLElement;
  const [x, y] = [e.clientX, e.clientY];
  let moved = threshold === 0;
  el.setPointerCapture(e.pointerId);
  const onmove = (ev: PointerEvent) => {
    const [dx, dy] = [ev.clientX - x, ev.clientY - y];
    if (!moved && Math.hypot(dx, dy) < threshold) return;
    moved = true;
    move(dx, dy);
  };
  const stop = () => {
    el.removeEventListener("pointermove", onmove);
    el.removeEventListener("pointerup", stop);
    el.removeEventListener("pointercancel", stop);
    end(moved);
  };
  el.addEventListener("pointermove", onmove);
  el.addEventListener("pointerup", stop);
  el.addEventListener("pointercancel", stop);
}

/** Resimleri birer birer yükler. Beklerken yenisi istenirse aradakiler atlanır, hep en son istenen gelir. */
export function newestPicture(show: (img: HTMLImageElement) => void) {
  let busy = false;
  let next: string | null = null;
  const load = (url: string) => {
    if (busy) {
      next = url;
      return;
    }
    busy = true;
    const img = new Image();
    const done = (ok: boolean) => {
      busy = false;
      if (ok) show(img);
      if (next !== null) {
        const url = next;
        next = null;
        load(url);
      }
    };
    img.onload = () => done(true);
    img.onerror = () => done(false);
    img.src = url;
  };
  return load;
}
