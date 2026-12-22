<script lang="ts">
  // Silinecek videoyu başka bir program açık tutuyorsa sorulur.
  import { onMount } from "svelte";
  import { t } from "./i18n.svelte";

  let { programs, onDelete, onCancel }: { programs: string[]; onDelete: () => void; onCancel: () => void } = $props();

  let cancel = $state<HTMLButtonElement | null>(null);
  onMount(() => cancel?.focus());
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && onCancel()} />

<div class="dialog-back" role="alertdialog" aria-modal="true" aria-labelledby="held-title" aria-describedby="held-text">
  <div class="dialog w-[440px]">
    <h2 id="held-title" class="page-title">{t("heldTitle")}</h2>
    <p id="held-text" class="m-0 leading-normal">{t("heldText", programs.join(", "))}</p>
    <div class="flex justify-end gap-2">
      <button bind:this={cancel} class="btn" onclick={onCancel}>{t("cancel")}</button>
      <button class="btn danger" onclick={onDelete}>{t("heldDelete")}</button>
    </div>
  </div>
</div>
