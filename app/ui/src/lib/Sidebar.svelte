<script lang="ts">
  export type View = "record" | "mixer" | "replay" | "gallery" | "settings";
  let {
    view = $bindable(),
    replayArmed = false,
    recording = false,
  }: { view: View; replayArmed?: boolean; recording?: boolean } = $props();

  const items: { id: View; label: string }[] = [
    { id: "record", label: "Kayıt" },
    { id: "mixer", label: "Sesler" },
    { id: "replay", label: "Anında Tekrar" },
    { id: "gallery", label: "Kayıtlarım" },
    { id: "settings", label: "Ayarlar" },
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
      {it.label}
      {#if it.id === "record" && recording}
        <span class="state rec">Kayıtta</span>
      {:else if it.id === "replay" && replayArmed}
        <span class="state">Açık</span>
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
