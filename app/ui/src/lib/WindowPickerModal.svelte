<script lang="ts">
  import type { WindowInfo } from "./api";
  import { t } from "./i18n.svelte";

  let {
    windows,
    selectedHwnd = 0,
    loading = false,
    onSelect,
    onRefresh,
    onClose,
  }: {
    windows: WindowInfo[];
    selectedHwnd: number;
    loading: boolean;
    onSelect: (w: WindowInfo) => void;
    onRefresh: () => void;
    onClose: () => void;
  } = $props();

  let query = $state("");

  const filtered = $derived(
    windows.filter((w) => {
      if (!query.trim()) return true;
      const q = query.trim().toLowerCase();
      return w.title.toLowerCase().includes(q) || w.exe_name.toLowerCase().includes(q);
    }),
  );

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape") onClose();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop" role="dialog" aria-modal="true" aria-label={t("pickWindow")}>
  <div class="modal">
    <div class="flex items-center justify-between gap-3 p-4">
      <h2 class="page-title">{t("whichWindow")}</h2>
      <div class="flex items-center gap-2">
        <input class="field w-[180px]" type="search" placeholder={t("searchWindow")} aria-label={t("searchWindow")} bind:value={query} />
        <button class="btn" onclick={onRefresh} disabled={loading}>{loading ? t("scanning") : t("refresh")}</button>
        <button class="btn" onclick={onClose}>{t("close")}</button>
      </div>
    </div>
    <div class="grid flex-1 auto-rows-min grid-cols-3 gap-3 overflow-y-auto px-4 pb-4">
      {#each filtered as w (w.hwnd)}
        <button class="card" class:selected={w.hwnd === selectedHwnd} onclick={() => onSelect(w)}>
          <div class="preview">
            {#if w.thumbnail}<img src={w.thumbnail} alt="" />{:else}<span class="hint">{t("noPreview")}</span>{/if}
          </div>
          <div class="flex items-center gap-2 p-2.5">
            {#if w.icon}<img src={w.icon} alt="" class="h-5 w-5 shrink-0" />{/if}
            <div class="min-w-0 flex-1">
              <div class="truncate">{w.title}</div>
              <div class="hint num">{w.width}×{w.height}</div>
            </div>
          </div>
        </button>
      {:else}
        <p class="hint col-span-3 m-0">{loading ? t("scanningWindows") : t("noWindows")}</p>
      {/each}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: absolute;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.6);
  }
  .modal {
    display: flex;
    flex-direction: column;
    width: 800px;
    max-width: 94%;
    max-height: 88%;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: var(--color-base);
    overflow: hidden;
  }
  .card {
    padding: 0;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--color-panel);
    color: inherit;
    font: inherit;
    text-align: left;
    overflow: hidden;
    cursor: pointer;
  }
  .card:hover {
    border-color: var(--line-strong);
    background: var(--hover);
  }
  .card.selected {
    border-color: var(--color-ink);
  }
  .preview {
    display: grid;
    place-items: center;
    aspect-ratio: 16 / 9;
    background: #000;
  }
  .preview img {
    width: 100%;
    height: 100%;
    object-fit: contain;
  }
</style>
