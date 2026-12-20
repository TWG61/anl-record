<script lang="ts">
  import { thumbUrl, type RecordingEntry } from "./api";

  let {
    items,
    busyPath = null,
    onRefresh,
    onPlay,
    onOpen,
    onDelete,
    onExportH264,
    onOptimizeAv1,
  }: {
    items: RecordingEntry[];
    busyPath: string | null;
    onRefresh: () => void;
    onPlay: (r: RecordingEntry) => void;
    onOpen: (r: RecordingEntry) => void;
    onDelete: (r: RecordingEntry) => void;
    onExportH264: (r: RecordingEntry) => void;
    onOptimizeAv1: (r: RecordingEntry) => void;
  } = $props();

  let query = $state("");
  let filter = $state("ALL");
  let confirming = $state<string | null>(null);

  const folders = $derived.by(() => {
    const set = new Set<string>();
    for (const r of items) set.add(r.folder);
    return ["ALL", "CLIPS", ...Array.from(set)];
  });

  const filtered = $derived(
    items.filter((r) => {
      if (filter === "CLIPS" && !r.is_clip) return false;
      if (filter !== "ALL" && filter !== "CLIPS" && r.folder !== filter) return false;
      if (query.trim()) {
        const q = query.trim().toLowerCase();
        return r.name.toLowerCase().includes(q) || r.folder.toLowerCase().includes(q);
      }
      return true;
    }),
  );

  const totalMb = $derived(filtered.reduce((a, b) => a + b.size_mb, 0));

  function dur(s: number): string {
    if (!s || s <= 0) return "";
    const t = Math.round(s);
    const h = Math.floor(t / 3600);
    const m = Math.floor((t % 3600) / 60);
    return h > 0
      ? `${h}:${String(m).padStart(2, "0")}:${String(t % 60).padStart(2, "0")}`
      : `${m}:${String(t % 60).padStart(2, "0")}`;
  }
  function when(unix: number): string {
    return new Date(unix * 1000).toLocaleString("tr-TR", { day: "numeric", month: "long", hour: "2-digit", minute: "2-digit" });
  }
  function fmtSize(mb: number): string {
    return mb >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${mb.toFixed(1)} MB`;
  }
  function del(r: RecordingEntry) {
    if (confirming === r.path) {
      confirming = null;
      onDelete(r);
    } else {
      confirming = r.path;
      setTimeout(() => confirming === r.path && (confirming = null), 2500);
    }
  }
</script>

<div class="flex items-center justify-between gap-4">
  <div>
    <h1 class="page-title">Kayıtlarım</h1>
    <p class="hint num m-0 mt-1">{filtered.length} video, {fmtSize(totalMb)}</p>
  </div>
  <div class="flex items-center gap-2">
    <input class="field w-[200px]" type="search" placeholder="Oyun ya da dosya ara" aria-label="Ara" bind:value={query} />
    <select class="field max-w-[180px]" aria-label="Klasör" bind:value={filter}>
      {#each folders as f}
        <option value={f}>{f === "ALL" ? "Tümü" : f === "CLIPS" ? "Klipler" : f}</option>
      {/each}
    </select>
    <button class="btn" onclick={onRefresh}>Yenile</button>
  </div>
</div>

<div class="grid grid-cols-3 gap-4">
  {#each filtered as r (r.path)}
    {@const src = thumbUrl(r.thumbnail)}
    {@const busy = busyPath === r.path}
    <article class="panel flex flex-col overflow-hidden">
      <button class="thumb" onclick={() => onPlay(r)} aria-label="{r.folder} kaydını oynat">
        {#if src}
          <img {src} alt="" loading="lazy" />
        {:else}
          <svg width="26" height="26" viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z" /></svg>
        {/if}
        {#if dur(r.duration_secs)}<span class="num">{dur(r.duration_secs)}</span>{/if}
      </button>
      <div class="flex flex-col gap-2 p-3">
        <div class="min-w-0">
          <div class="truncate font-semibold">{r.folder}{r.is_clip ? " (klip)" : ""}</div>
          <div class="hint num truncate" title={r.name}>{when(r.modified_unix)}, {fmtSize(r.size_mb)}</div>
        </div>
        <div class="flex items-center gap-1">
          <select
            class="field min-w-0 flex-1"
            aria-label="Kopya oluştur"
            disabled={busyPath !== null}
            value=""
            onchange={(e) => {
              const v = e.currentTarget.value;
              e.currentTarget.value = "";
              if (v === "share") onExportH264(r);
              else if (v === "small") onOptimizeAv1(r);
            }}
          >
            <option value="">{busy ? "Hazırlanıyor…" : "Kopya oluştur"}</option>
            <option value="share">Paylaşım için (her yerde açılır)</option>
            <option value="small">Arşiv için (daha küçük dosya)</option>
          </select>
          <button class="btn icon" title="Klasörde göster" aria-label="Klasörde göster" onclick={() => onOpen(r)}>
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z" /></svg>
          </button>
          <button
            class="btn icon"
            class:danger={confirming === r.path}
            title={confirming === r.path ? "Silmek için yeniden tıklayın" : "Sil"}
            aria-label={confirming === r.path ? "Silmeyi onayla" : "Sil"}
            onclick={() => del(r)}
          >
            <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M4 7h16M10 11v6M14 11v6M6 7l1 12a2 2 0 002 2h6a2 2 0 002-2l1-12M9 7V4h6v3" /></svg>
          </button>
        </div>
      </div>
    </article>
  {:else}
    <p class="hint col-span-3 m-0">{items.length ? "Aramaya uyan kayıt yok." : "Henüz kayıt yok."}</p>
  {/each}
</div>

<style>
  .thumb {
    position: relative;
    display: grid;
    place-items: center;
    width: 100%;
    aspect-ratio: 16 / 9;
    padding: 0;
    border: none;
    background: var(--color-raised);
    color: var(--color-mute);
    cursor: pointer;
  }
  .thumb:focus-visible {
    outline-offset: -3px;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .thumb span {
    position: absolute;
    right: 6px;
    bottom: 6px;
    padding: 1px 6px;
    border-radius: 4px;
    background: rgba(0, 0, 0, 0.75);
    color: #fff;
    font-size: 11.5px;
  }
</style>
