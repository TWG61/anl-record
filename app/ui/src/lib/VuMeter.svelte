<script lang="ts">
  import { levelScale } from "./api";
  import { t } from "./i18n.svelte";
  let {
    label,
    level = 0,
    muted = false,
    onToggleMute,
  }: {
    label: string;
    level: number;
    muted: boolean;
    onToggleMute: () => void;
  } = $props();

  const scale = $derived(muted ? 0 : levelScale(level));
</script>

<div class="flex items-center gap-3">
  <span class="w-[110px] shrink-0 {muted ? 'text-mute' : ''}">{label}</span>
  <div class="level flex-1" aria-hidden="true"><i class:hot={scale > 0.9} style:transform="scaleX({scale})"></i></div>
  <button class="btn w-[92px]" aria-pressed={muted} onclick={onToggleMute}>{muted ? t("unmute") : t("mute")}</button>
</div>
