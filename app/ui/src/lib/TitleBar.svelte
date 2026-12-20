<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import { inTauri } from "./api";
  let {
    update = null,
    step = null,
    blocked = null,
    onUpdate,
  }: {
    /** Kurulabilecek yeni sürümün numarası. */
    update?: string | null;
    step?: string | null;
    /** Şu an güncellenemiyorsa nedeni. */
    blocked?: string | null;
    onUpdate: () => void;
  } = $props();
  const win = inTauri ? getCurrentWindow() : null;
</script>

<header data-tauri-drag-region class="flex h-9 shrink-0 items-center justify-between pl-4">
  <span data-tauri-drag-region class="text-mute text-[12px]">AnL Record</span>
  <div class="flex h-full items-center">
    {#if update}
      <button
        class="update num"
        disabled={step !== null || blocked !== null}
        title={blocked ?? `Sürüm ${update} indirilip kurulur, uygulama yeniden açılır`}
        onclick={onUpdate}
      >
        {step ?? "Yeni sürüme güncelle"}
      </button>
    {/if}
    <button class="win-btn" aria-label="Simge durumuna küçült" onclick={() => win?.minimize()}>
      <svg width="12" height="12" viewBox="0 0 12 12"><path d="M2 6h8" stroke="currentColor" /></svg>
    </button>
    <button class="win-btn close" aria-label="Kapat" onclick={() => win?.close()}>
      <svg width="12" height="12" viewBox="0 0 12 12"><path d="M2 2l8 8m0-8l-8 8" stroke="currentColor" /></svg>
    </button>
  </div>
</header>

<style>
  .update {
    height: 24px;
    margin-right: 8px;
    padding: 0 12px;
    border: none;
    border-radius: 6px;
    background: var(--color-ink);
    color: var(--color-base);
    font: inherit;
    font-size: 12px;
    font-weight: 600;
    cursor: pointer;
  }
  .update:hover:not(:disabled) {
    background: #fff;
  }
  .update:disabled {
    background: var(--color-raised);
    color: var(--color-mute);
    cursor: default;
  }
  .win-btn {
    display: grid;
    place-items: center;
    width: 44px;
    height: 100%;
    color: var(--color-mute);
    background: transparent;
    border: none;
  }
  .win-btn:hover {
    background: var(--color-raised);
    color: var(--color-ink);
  }
  .win-btn.close:hover {
    background: var(--color-crimson);
    color: white;
  }
</style>
