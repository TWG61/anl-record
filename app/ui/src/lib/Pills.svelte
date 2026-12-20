<script lang="ts">
  export interface PillItem {
    id: string;
    label: string;
    sub?: string;
    disabled?: boolean;
  }
  let {
    items,
    value = $bindable(),
    disabled = false,
    onselect,
  }: { items: PillItem[]; value: string; disabled?: boolean; onselect?: (id: string) => void } = $props();
</script>

<div class="seg" role="radiogroup">
  {#each items as it}
    <button
      role="radio"
      aria-checked={value === it.id}
      class:on={value === it.id}
      disabled={disabled || it.disabled}
      onclick={() => {
        value = it.id;
        onselect?.(it.id);
      }}
    >
      <span>{it.label}</span>
      {#if it.sub}<span class="sub">{it.sub}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .seg {
    display: flex;
    border: 1px solid var(--line);
    border-radius: 8px;
    overflow: hidden;
  }
  button {
    flex: 1;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 1px;
    min-height: 34px;
    padding: 6px 10px;
    border: none;
    border-right: 1px solid var(--line);
    background: var(--color-panel);
    color: var(--color-mute);
    font: inherit;
    cursor: pointer;
  }
  button:last-child {
    border-right: none;
  }
  button:hover:not(:disabled):not(.on) {
    background: var(--hover);
    color: var(--color-ink);
  }
  button.on {
    background: var(--color-raised);
    color: var(--color-ink);
    font-weight: 600;
  }
  button:focus-visible {
    outline-offset: -3px;
  }
  button:disabled {
    cursor: default;
  }
  button:disabled:not(.on) {
    opacity: 0.45;
  }
  .sub {
    font-size: 11.5px;
    font-weight: 400;
    color: var(--color-mute);
  }
</style>
