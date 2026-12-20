<script lang="ts">
  import { levelScale, type AppAudioRule, type AppSettings, type AudioAppInfo, type AudioLevels } from "./api";

  let {
    settings,
    apps,
    levels,
    recording = false,
    onRefreshApps,
    onToggleMaster,
    onMasterVolume,
    onAppRule,
    onTogglePerAppMode,
  }: {
    settings: AppSettings;
    apps: AudioAppInfo[];
    levels: AudioLevels;
    recording: boolean;
    onRefreshApps: () => void;
    onToggleMaster: (target: "system_muted" | "mic_muted" | "mic_noise_suppression" | "mic_limiter") => void;
    onMasterVolume: (target: "system" | "mic", vol: number) => void;
    onAppRule: (appKey: string, volume: number, muted: boolean) => void;
    onTogglePerAppMode: (enabled: boolean) => void;
  } = $props();

  function ruleOf(key: string): AppAudioRule {
    return settings.audio.app_rules[key] ?? { volume: 1.0, muted: false };
  }
  const perApp = $derived(settings.audio.per_app_mixer);

</script>

{#snippet channel(opts: {
  label: string;
  icon?: string | null;
  volume: number;
  muted: boolean;
  peak: number;
  disabled?: boolean;
  onVolume: (v: number) => void;
  onMute: () => void;
})}
  {@const scale = opts.muted ? 0 : levelScale(opts.peak)}
  <div class="channel" class:off={opts.disabled}>
    <span class="name">
      {#if opts.icon}<img src={opts.icon} alt="" />{/if}
      <span class="truncate" class:text-mute={opts.muted}>{opts.label}</span>
    </span>
    <div class="flex min-w-0 flex-1 flex-col gap-2">
      <input
        type="range"
        min="0"
        max="1.5"
        step="0.01"
        aria-label="{opts.label} ses düzeyi"
        disabled={opts.disabled}
        value={opts.volume}
        oninput={(e) => opts.onVolume(Number(e.currentTarget.value))}
      />
      <div class="level" aria-hidden="true"><i class:hot={scale > 0.9} style:transform="scaleX({scale})"></i></div>
    </div>
    <span class="num w-11 text-right">%{Math.round(opts.volume * 100)}</span>
    <button class="btn w-[92px]" aria-pressed={opts.muted} disabled={opts.disabled} onclick={opts.onMute}>
      {opts.muted ? "Sesi aç" : "Sustur"}
    </button>
  </div>
{/snippet}

<div class="flex items-start justify-between gap-4">
  <div>
    <h1 class="page-title">Sesler</h1>
    <p class="hint m-0 mt-1">Buradaki ayarlar yalnızca kaydı etkiler, duyduğunuz ses değişmez.</p>
  </div>
  <button class="btn" onclick={onRefreshApps}>Yenile</button>
</div>

{#each levels.warnings as w (w)}
  <p class="warning m-0" role="status">{w}</p>
{/each}

<section class="panel">
  {@render channel({
    label: "Bilgisayar sesi",
    volume: settings.audio.system_volume,
    muted: settings.audio.system_muted,
    peak: levels.system_peak,
    onVolume: (v) => onMasterVolume("system", v),
    onMute: () => onToggleMaster("system_muted"),
  })}
  {@render channel({
    label: "Mikrofon",
    volume: settings.audio.mic_volume,
    muted: settings.audio.mic_muted,
    peak: levels.mic_peak,
    onVolume: (v) => onMasterVolume("mic", v),
    onMute: () => onToggleMaster("mic_muted"),
  })}
  <div class="options">
    <label>
      <input
        type="checkbox"
        checked={settings.audio.mic_noise_suppression}
        onchange={() => onToggleMaster("mic_noise_suppression")}
      />
      Mikrofondaki arka plan gürültüsünü temizle
    </label>
    <label>
      <input type="checkbox" checked={settings.audio.mic_limiter} onchange={() => onToggleMaster("mic_limiter")} />
      Bağırınca sesin patlamasını önle
    </label>
  </div>
</section>

<section class="flex flex-col gap-2">
  <div class="flex items-center justify-between gap-4">
    <h2 class="section-title">Uygulamalar</h2>
    <label class="flex cursor-pointer items-center gap-2">
      <input
        type="checkbox"
        checked={perApp}
        disabled={recording}
        onchange={(e) => onTogglePerAppMode(e.currentTarget.checked)}
      />
      Her uygulamayı ayrı ayarla
    </label>
  </div>
  <div class="panel">
    {#each apps as app (app.app_key)}
      {@const rule = ruleOf(app.app_key)}
      {@render channel({
        label: app.name,
        icon: app.icon,
        volume: rule.volume,
        muted: perApp && rule.muted,
        peak: levels.app_peaks[app.app_key] ?? app.peak,
        disabled: !perApp,
        onVolume: (v) => onAppRule(app.app_key, v, rule.muted),
        onMute: () => onAppRule(app.app_key, rule.volume, !rule.muted),
      })}
    {:else}
      <p class="hint m-0 p-4">Şu anda ses çıkaran bir uygulama yok. Oyunu ya da müziği açıp Yenile'ye basın.</p>
    {/each}
  </div>
</section>

<style>
  .channel {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 12px 14px;
  }
  .channel + .channel,
  .options {
    border-top: 1px solid var(--line);
  }
  .channel.off {
    opacity: 0.5;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 9px;
    width: 150px;
    flex-shrink: 0;
  }
  .name img {
    width: 20px;
    height: 20px;
  }
  .options {
    display: flex;
    flex-wrap: wrap;
    gap: 8px 22px;
    padding: 12px 14px;
  }
  .options label {
    display: flex;
    align-items: center;
    gap: 8px;
    cursor: pointer;
  }
  .warning {
    padding: 8px 12px;
    border-left: 3px solid var(--color-warn);
    background: var(--color-panel);
    line-height: 1.45;
  }
</style>
