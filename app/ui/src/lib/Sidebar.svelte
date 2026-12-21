<script lang="ts">
  import { t, type TextKey } from "./i18n.svelte";

  export type View = "record" | "mixer" | "replay" | "gallery" | "settings" | "report";
  let {
    view = $bindable(),
    replayArmed = false,
    recording = false,
  }: { view: View; replayArmed?: boolean; recording?: boolean } = $props();

  const items: { id: View; label: TextKey }[] = [
    { id: "record", label: "navRecord" },
    { id: "mixer", label: "navSounds" },
    { id: "replay", label: "navReplay" },
    { id: "gallery", label: "navRecordings" },
    { id: "settings", label: "navSettings" },
    { id: "report", label: "navReport" },
  ];
</script>

<nav class="flex w-[148px] shrink-0 flex-col gap-0.5 px-2.5 pt-2">
  {#each items as it}
    <button
      class="item"
      class:active={view === it.id}
      aria-current={view === it.id ? "page" : undefined}
      onclick={() => (view = it.id)}
    >
      {t(it.label)}
      {#if it.id === "record" && recording}
        <span class="state rec">{t("badgeRecording")}</span>
      {:else if it.id === "replay" && replayArmed}
        <span class="state">{t("badgeOn")}</span>
      {/if}
    </button>
  {/each}
</nav>

<style>
  .item {
    display: flex;
    align-items: center;
    justify-content: space-between;
    height: 34px;
    padding: 0 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--color-mute);
    font: inherit;
    text-align: left;
    white-space: nowrap;
    cursor: pointer;
  }
  .item:hover {
    color: var(--color-ink);
  }
  .item.active {
    background: var(--color-raised);
    color: var(--color-ink);
    font-weight: 600;
  }
  .state {
    font-size: 11px;
    font-weight: 400;
    color: var(--color-mute);
  }
  .state.rec {
    color: var(--color-crimson);
  }
</style>
