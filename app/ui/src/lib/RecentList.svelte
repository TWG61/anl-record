<script lang="ts">
  import { thumbUrl, type RecordingEntry } from "./api";
  let {
    items,
    onplay,
    onopen,
    ondelete,
  }: {
    items: RecordingEntry[];
    onplay: (r: RecordingEntry) => void;
    onopen: (r: RecordingEntry) => void;
    ondelete: (r: RecordingEntry) => void;
  } = $props();

  let confirming = $state<string | null>(null);

  function ago(unix: number): string {
    const s = Math.max(0, Date.now() / 1000 - unix);
    if (s < 60) return "az önce";
    if (s < 3600) return `${Math.floor(s / 60)} dk önce`;
    if (s < 86400) return `${Math.floor(s / 3600)} saat önce`;
    return `${Math.floor(s / 86400)} gün önce`;
  }
  function dur(s: number): string {
    if (!s || s <= 0) return "";
    const t = Math.round(s);
    return `${Math.floor(t / 60)}:${String(t % 60).padStart(2, "0")}`;
  }
  function size(mb: number): string {
    return mb >= 1024 ? `${(mb / 1024).toFixed(2)} GB` : `${mb.toFixed(1)} MB`;
  }
  function del(r: RecordingEntry) {
    if (confirming === r.path) {
      confirming = null;
      ondelete(r);
    } else {
      confirming = r.path;
      setTimeout(() => confirming === r.path && (confirming = null), 2500);
    }
  }
</script>

<div class="panel">
  {#each items as r (r.path)}
    {@const src = thumbUrl(r.thumbnail)}
    <div class="row flex items-center gap-3 p-2 pr-3">
      <button class="thumb" onclick={() => onplay(r)} aria-label="{r.folder} kaydını oynat">
        {#if src}
          <img {src} alt="" loading="lazy" />
        {:else}
          <svg width="14" height="14" viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z" /></svg>
        {/if}
      </button>
      <div class="min-w-0 flex-1">
        <div class="truncate">{r.folder}{r.is_clip ? " (klip)" : ""}</div>
        <div class="hint num">{ago(r.modified_unix)}{dur(r.duration_secs) ? `, ${dur(r.duration_secs)}` : ""}, {size(r.size_mb)}</div>
      </div>
      <button class="btn icon" title="Klasörde göster" aria-label="Klasörde göster" onclick={() => onopen(r)}>
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round"><path d="M3 7a2 2 0 012-2h4l2 2h8a2 2 0 012 2v8a2 2 0 01-2 2H5a2 2 0 01-2-2z" /></svg>
      </button>
      <button class="btn" class:danger={confirming === r.path} onclick={() => del(r)}>
        {confirming === r.path ? "Emin misiniz?" : "Sil"}
      </button>
    </div>
  {:else}
    <div class="hint p-4">Henüz kayıt yok. İlk kaydınız burada görünecek.</div>
  {/each}
</div>

<style>
  .row + .row {
    border-top: 1px solid var(--line);
  }
  .thumb {
    display: grid;
    place-items: center;
    width: 72px;
    height: 40px;
    flex-shrink: 0;
    padding: 0;
    border: none;
    border-radius: 4px;
    overflow: hidden;
    background: var(--color-raised);
    color: var(--color-mute);
    cursor: pointer;
  }
  .thumb img {
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
