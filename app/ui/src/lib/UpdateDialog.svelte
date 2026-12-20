<script lang="ts">
  import { onMount } from "svelte";
  import type { Notes } from "./api";
  import { i18n, t } from "./i18n.svelte";

  let {
    installed,
    available = null,
    notes,
    step = null,
    blocked = null,
    onUpdate,
    onLater,
    onSkip,
    onGithub,
    onClose,
  }: {
    /** Kurulu sürüm. */
    installed: string;
    /** Kurulabilecek yeni sürüm. Boşsa pencere, yapılmış bir güncellemeyi anlatır. */
    available?: string | null;
    notes: Notes;
    step?: string | null;
    blocked?: string | null;
    onUpdate?: () => void;
    onLater?: () => void;
    onSkip?: () => void;
    onGithub: () => void;
    onClose: () => void;
  } = $props();

  const list = $derived(notes[i18n.lang] ?? notes.en ?? []);
  let main = $state<HTMLButtonElement | null>(null);

  onMount(() => main?.focus());

  function onKey(e: KeyboardEvent) {
    if (e.key === "Escape" && step === null) onClose();
  }
</script>

<svelte:window onkeydown={onKey} />

<div class="backdrop" role="dialog" aria-modal="true" aria-labelledby="update-title">
  <div class="box">
    <div>
      <h2 id="update-title" class="page-title">{available ? t("updateTitle") : t("updatedTitle")}</h2>
      <p class="hint num m-0 mt-1">{available ? t("updateFromTo", installed, available) : t("updatedTo", installed)}</p>
    </div>

    {#if list.length}
      <div class="news">
        <h3 class="section-title">{t("whatsNew")}</h3>
        <ul>
          {#each list as line}<li>{line}</li>{/each}
        </ul>
      </div>
    {/if}

    {#if available}
      <p class="hint m-0">{blocked ?? t("updateNote")}</p>
    {/if}

    <div class="buttons">
      <button class="btn" onclick={onGithub}>{t("seeOnGithub")}</button>
      <span class="flex-1"></span>
      {#if available}
        <button class="btn" disabled={step !== null} onclick={onSkip}>{t("updateSkip")}</button>
        <button class="btn" disabled={step !== null} onclick={onLater}>{t("updateLater")}</button>
        <button bind:this={main} class="btn primary num" disabled={step !== null || blocked !== null} onclick={onUpdate}>
          {step ?? t("updateNow")}
        </button>
      {:else}
        <button bind:this={main} class="btn primary" onclick={onClose}>{t("ok")}</button>
      {/if}
    </div>
  </div>
</div>

<style>
  .backdrop {
    position: absolute;
    inset: 0;
    z-index: 65;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.6);
  }
  .box {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: 560px;
    max-width: 92%;
    max-height: 86%;
    padding: 18px;
    border: 1px solid var(--line-strong);
    border-radius: 10px;
    background: var(--color-base);
  }
  .news {
    display: flex;
    flex-direction: column;
    gap: 8px;
    min-height: 0;
    padding: 12px 14px;
    border: 1px solid var(--line);
    border-radius: 8px;
    background: var(--color-panel);
    overflow-y: auto;
  }
  ul {
    margin: 0;
    padding-left: 18px;
    list-style: disc;
    line-height: 1.5;
    user-select: text;
  }
  li + li {
    margin-top: 5px;
  }
  .buttons {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
  }
</style>
