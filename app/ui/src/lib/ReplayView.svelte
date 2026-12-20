<script lang="ts">
  import Pills from "./Pills.svelte";
  import type { EngineSnapshot, HotkeyConfig } from "./api";
  import { duration, saveLast, t } from "./i18n.svelte";

  let {
    status,
    durationSecs = $bindable(60),
    hotkeys,
    maxrateKbps = 6500,
    busy = false,
    onToggleArm,
    onSaveClip,
    onChangeDuration,
  }: {
    status: EngineSnapshot | null;
    durationSecs: number;
    hotkeys: HotkeyConfig;
    maxrateKbps: number;
    busy: boolean;
    onToggleArm: () => void;
    onSaveClip: () => void;
    onChangeDuration: (secs: number) => void;
  } = $props();

  const armed = $derived(status?.replay_armed ?? false);

  const estRamMb = $derived(Math.round(((maxrateKbps * 0.5) * durationSecs) / 8000));
  const fill = $derived(armed ? Math.min(1, (status?.replay_buffered_secs ?? 0) / durationSecs) : 0);

  const durationItems = $derived([30, 60, 300].map((s) => ({ id: String(s), label: duration(s) })));
</script>

<div>
  <h1 class="page-title">{t("replayTitle")}</h1>
  <p class="hint m-0 mt-1">
    {t("replayIntro")}
  </p>
</div>

<section class="flex flex-col gap-2">
  <h2 class="section-title">{t("howMuch")}</h2>
  <Pills
    items={durationItems}
    value={String(durationSecs)}
    disabled={busy}
    onselect={(id: string) => {
      durationSecs = Number(id);
      onChangeDuration(durationSecs);
    }}
  />
  <p class="hint m-0">{t("replayMemory", estRamMb)}</p>
</section>

<section class="panel flex flex-col gap-4 p-4">
  <div class="flex items-center justify-between gap-4">
    <div>
      <div class="font-semibold">{armed ? t("isOn") : t("isOff")}</div>
      <div class="hint num">
        {#if armed}
          {t("replayBuffered", Math.min(durationSecs, Math.round(status?.replay_buffered_secs ?? 0)), (status?.replay_ram_mb ?? 0).toFixed(0))}
        {:else}
          {t("replayIndependent")}
        {/if}
      </div>
    </div>
    <button class="btn" class:primary={!armed} disabled={busy} onclick={onToggleArm}>{armed ? t("turnOff") : t("turnOn")}</button>
  </div>
  {#if armed}
    <div class="level" aria-hidden="true"><i style:transform="scaleX({fill})"></i></div>
  {/if}
  <div class="flex items-center justify-between gap-4">
    <span class="hint">
      {hotkeys.save_clip ? t("replayKey", hotkeys.save_clip) : t("replayNoKey")}
    </span>
    <button class="btn" class:primary={armed} disabled={!armed || busy} onclick={onSaveClip}>
      {saveLast(durationSecs)}
    </button>
  </div>
</section>
