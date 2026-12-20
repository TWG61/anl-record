<script lang="ts">
  import Pills from "./Pills.svelte";
  import type { EngineSnapshot, HotkeyConfig } from "./api";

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

  const durationItems = [
    { id: "30", label: "30 saniye" },
    { id: "60", label: "1 dakika" },
    { id: "300", label: "5 dakika" },
  ];
</script>

<div>
  <h1 class="page-title">Anında Tekrar</h1>
  <p class="hint m-0 mt-1">
    Açıkken son anlarınız hep hazır bekler. Güzel bir şey olunca tek tuşla video olarak kaydedersiniz.
  </p>
</div>

<section class="flex flex-col gap-2">
  <h2 class="section-title">Ne kadarı saklansın?</h2>
  <Pills
    items={durationItems}
    value={String(durationSecs)}
    disabled={busy}
    onselect={(id: string) => {
      durationSecs = Number(id);
      onChangeDuration(durationSecs);
    }}
  />
  <p class="hint m-0">Yaklaşık {estRamMb} MB bellek kullanır, diske yazmaz.</p>
</section>

<section class="panel flex flex-col gap-4 p-4">
  <div class="flex items-center justify-between gap-4">
    <div>
      <div class="font-semibold">{armed ? "Açık" : "Kapalı"}</div>
      <div class="hint num">
        {#if armed}
          {Math.min(durationSecs, Math.round(status?.replay_buffered_secs ?? 0))} saniye hazır, {(status?.replay_ram_mb ?? 0).toFixed(0)} MB
        {:else}
          Kayıttan bağımsız çalışır, ikisi aynı anda açık olabilir.
        {/if}
      </div>
    </div>
    <button class="btn" class:primary={!armed} disabled={busy} onclick={onToggleArm}>{armed ? "Kapat" : "Aç"}</button>
  </div>
  {#if armed}
    <div class="level" aria-hidden="true"><i style:transform="scaleX({fill})"></i></div>
  {/if}
  <div class="flex items-center justify-between gap-4">
    <span class="hint">
      {hotkeys.save_clip ? `Oyun içinde ${hotkeys.save_clip} tuşuna basın.` : "Ayarlar'dan bir kısayol tuşu seçebilirsiniz."}
    </span>
    <button class="btn" class:primary={armed} disabled={!armed || busy} onclick={onSaveClip}>
      Son {durationSecs >= 60 ? `${durationSecs / 60} dakikayı` : `${durationSecs} saniyeyi`} kaydet
    </button>
  </div>
</section>
