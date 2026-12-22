<script lang="ts">
  import { onDestroy } from "svelte";
  import { api, type AppSettings, type AudioDeviceInfo, type Codec, type SystemInfo } from "./api";
  import { i18n, languages, t, type Lang } from "./i18n.svelte";

  let {
    settings,
    sys,
    hotkeyWarnings = [],
    onSave,
    onPickFolder,
    onCheckUpdate,
    onError,
  }: {
    settings: AppSettings;
    sys: SystemInfo | null;
    hotkeyWarnings: string[];
    onSave: (s: AppSettings) => void;
    onPickFolder: () => void;
    onCheckUpdate: () => void;
    onError: (message: string) => void;
  } = $props();

  let capturingKey = $state<keyof AppSettings["hotkeys"] | null>(null);

  const hotkeyRows = [
    { key: "record", label: "keyRecord", hint: null },
    { key: "pause", label: "keyPause", hint: null },
    { key: "save_clip", label: "keyClip", hint: "keyClipHint" },
    { key: "mute_mic", label: "keyMic", hint: null },
  ] as const;

  let version = $state("");
  api.version().then((v) => (version = v), () => {});

  // Bu ayar Windows'ta durur; Görev Yöneticisi'nden de değişebildiği için her açılışta oradan okunur.
  let autostart = $state(false);
  api.autostart().then((v) => (autostart = v), () => {});

  async function changeAutostart(on: boolean) {
    autostart = on;
    try {
      autostart = await api.setAutostart(on);
    } catch (e) {
      autostart = !on;
      onError(String(e));
    }
  }

  function update(patch: (draft: AppSettings) => void) {
    const draft: AppSettings = JSON.parse(JSON.stringify(settings));
    patch(draft);
    onSave(draft);
  }

  function startCapture(field: keyof AppSettings["hotkeys"]) {
    capturingKey = field;
    // Pause OS-level global hook so pressing F9/F8 binds the key instead of firing it!
    api.setHotkeysSuspended(true).catch(() => {});
  }

  function cancelCapture() {
    if (capturingKey !== null) {
      capturingKey = null;
      api.setHotkeysSuspended(false).catch(() => {});
    }
  }

  onDestroy(() => {
    if (capturingKey !== null) {
      api.setHotkeysSuspended(false).catch(() => {});
    }
  });

  function mapCodeToKeyName(ev: KeyboardEvent): string | null {
    const c = ev.code;
    if (["ControlLeft", "ControlRight", "ShiftLeft", "ShiftRight", "AltLeft", "AltRight", "MetaLeft", "MetaRight"].includes(c)) {
      return null;
    }
    if (/^F([1-9]|1[0-9]|2[0-4])$/.test(c)) return c;
    if (c.startsWith("Key") && c.length === 4) return c.slice(3);
    if (c.startsWith("Digit") && c.length === 6) return c.slice(5);
    if (c.startsWith("Numpad")) return c;
    const map: Record<string, string> = {
      Space: "Space",
      Tab: "Tab",
      Insert: "Insert",
      Delete: "Delete",
      Home: "Home",
      End: "End",
      PageUp: "PageUp",
      PageDown: "PageDown",
      PrintScreen: "PrintScreen",
      ScrollLock: "ScrollLock",
      Pause: "Pause",
      ArrowUp: "Up",
      ArrowDown: "Down",
      ArrowLeft: "Left",
      ArrowRight: "Right",
      Minus: "-",
      Equal: "=",
      BracketLeft: "[",
      BracketRight: "]",
      Semicolon: ";",
      Quote: "'",
      Comma: ",",
      Period: ".",
      Slash: "/",
      Backslash: "\\",
      IntlBackslash: "\\",
      Backquote: "`",
    };
    if (map[c]) return map[c];
    // Fallback for layout-specific keys (e.g. Turkish-Q ğ/ü/ş/ö/ç/i) via native Windows VK code.
    if (ev.keyCode >= 8 && ev.keyCode <= 254) {
      return `VK${ev.keyCode}`;
    }
    return null;
  }

  function onWindowKeyDown(ev: KeyboardEvent) {
    if (!capturingKey) return;
    ev.preventDefault();
    ev.stopPropagation();

    if (ev.code === "Escape") {
      cancelCapture();
      return;
    }
    if (ev.code === "Backspace" && !ev.ctrlKey && !ev.altKey && !ev.shiftKey) {
      const target = capturingKey;
      cancelCapture();
      update((d) => (d.hotkeys[target] = ""));
      return;
    }

    const keyName = mapCodeToKeyName(ev);
    if (!keyName) return; // Still waiting for the non-modifier key

    const parts: string[] = [];
    if (ev.ctrlKey) parts.push("Ctrl");
    if (ev.altKey) parts.push("Alt");
    if (ev.shiftKey) parts.push("Shift");
    parts.push(keyName);

    const target = capturingKey;
    cancelCapture();
    update((d) => (d.hotkeys[target] = parts.join("+")));
  }
</script>

<svelte:window onkeydowncapture={onWindowKeyDown} />

{#snippet toggle(label: string, sub: string, checked: boolean, set: (v: boolean) => void)}
  <label class="row cursor-pointer">
    <span>
      {label}
      {#if sub}<span class="hint block">{sub}</span>{/if}
    </span>
    <input type="checkbox" {checked} onchange={(e) => set(e.currentTarget.checked)} />
  </label>
{/snippet}

{#snippet device(label: string, value: string | null, list: AudioDeviceInfo[], set: (v: string | null) => void)}
  <div class="row">
    <span>{label}</span>
    <select class="field w-[280px]" aria-label={label} value={value ?? ""} onchange={(e) => set(e.currentTarget.value || null)}>
      <option value="">{t(sys?.platform === "linux" ? "systemDefault" : "windowsDefault")}</option>
      {#if value && sys && !list.some((d) => d.id === value)}
        <option {value}>{t("unplugged")}</option>
      {/if}
      {#each list as d (d.id)}
        <option value={d.id}>{d.name}</option>
      {/each}
    </select>
  </div>
{/snippet}

<div>
  <h1 class="page-title">{t("navSettings")}</h1>
  <p class="hint m-0 mt-1">{t("savedAtOnce")}</p>
</div>

<section class="panel">
  <div class="row">
    <!-- Dili anlamayan biri de bulabilsin diye İngilizcesi hep yazar. -->
    <span>{t("language")}{#if i18n.lang !== "en"}<span class="hint block" lang="en">Language</span>{/if}</span>
    <select
      class="field w-[280px]"
      aria-label={t("language")}
      value={i18n.lang}
      onchange={(e) => {
        const v = e.currentTarget.value as Lang;
        update((d) => (d.language = v));
      }}
    >
      {#each languages as l}<option value={l.id}>{l.name}</option>{/each}
    </select>
  </div>
  {@render toggle(t("autostart"), t("autostartHint"), autostart, changeAutostart)}
</section>

<section class="flex flex-col gap-2">
  <h2 class="section-title">{t("shortcuts")}</h2>
  <div class="panel">
    {#each hotkeyRows as item}
      <div class="row">
        <span>
          {t(item.label)}
          {#if item.hint}<span class="hint block">{t(item.hint)}</span>{/if}
        </span>
        <button
          class="btn w-[200px]"
          class:primary={capturingKey === item.key}
          onclick={() => (capturingKey === item.key ? cancelCapture() : startCapture(item.key))}
        >
          {capturingKey === item.key ? t("pressKey") : settings.hotkeys[item.key] || t("none")}
        </button>
      </div>
    {/each}
  </div>
  <p class="hint m-0">{t("shortcutHint")}</p>
  {#if hotkeyWarnings.length > 0}
    <p class="warning m-0" role="status">{hotkeyWarnings.join(" ")}</p>
  {/if}
</section>

<section class="flex flex-col gap-2">
  <h2 class="section-title">{t("video")}</h2>
  <div class="panel">
    <div class="row">
      <span class="min-w-0">
        {t("outputFolder")}
        <span class="hint block truncate" title={settings.output_dir}>{settings.output_dir}</span>
      </span>
      <button class="btn" onclick={onPickFolder}>{t("change")}</button>
    </div>
    <div class="row">
      <span>
        {t("format")}
        <span class="hint block">{t("formatHint")}</span>
      </span>
      <select
        class="field"
        aria-label={t("format")}
        value={settings.codec ?? "auto"}
        onchange={(e) => {
          const v = e.currentTarget.value;
          update((d) => (d.codec = v === "auto" ? null : (v as Codec)));
        }}
      >
        <option value="auto">{t("auto")}</option>
        <option value="hevc">HEVC</option>
        <option value="h264">H.264</option>
        {#if sys?.codecs_available.includes("av1")}<option value="av1">AV1</option>{/if}
      </select>
    </div>
    <div class="row">
      <span>
        {t("encoderDevice")}
        <span class="hint block">
          {#if sys && !sys.gpu_encoder}
            {t("noGpuEncoder")}
          {:else if sys && !sys.cpu_encoder && settings.encoder_device === "cpu"}
            {t("noCpuEncoder")}
          {:else}
            {t(
              settings.encoder_device === "cpu"
                ? "deviceCpuHint"
                : settings.encoder_device === "gpu"
                  ? "deviceGpuHint"
                  : "deviceAutoHint",
            )}
          {/if}
        </span>
      </span>
      <select
        class="field"
        aria-label={t("encoderDevice")}
        value={settings.encoder_device ?? "auto"}
        onchange={(e) => {
          const v = e.currentTarget.value as AppSettings["encoder_device"];
          update((d) => (d.encoder_device = v));
        }}
      >
        <option value="auto">{t("recommended", t("auto"))}</option>
        <option value="gpu">{t("deviceGpu")}</option>
        <option value="cpu">{t("deviceCpu")}</option>
      </select>
    </div>
    {@render toggle(t("showCursor"), "", settings.capture_cursor, (v) => update((d) => (d.capture_cursor = v)))}
    {@render toggle(t("byGame"), t("byGameHint"), settings.auto_organize_by_game, (v) =>
      update((d) => (d.auto_organize_by_game = v)),
    )}
  </div>
</section>

<section class="flex flex-col gap-2">
  <h2 class="section-title">{t("sound")}</h2>
  <div class="panel">
    {@render toggle(t("recordSystem"), "", settings.audio.capture_system, (v) => update((d) => (d.audio.capture_system = v)))}
    {@render device(t("speakers"), settings.audio.system_device_id, sys?.audio_devices.outputs ?? [], (v) =>
      update((d) => (d.audio.system_device_id = v)),
    )}
    {@render toggle(t("recordMic"), "", settings.audio.capture_mic, (v) => update((d) => (d.audio.capture_mic = v)))}
    {@render device(t("microphone"), settings.audio.mic_device_id, sys?.audio_devices.inputs ?? [], (v) =>
      update((d) => (d.audio.mic_device_id = v)),
    )}
    <div class="row">
      <span>{t("soundQuality")}</span>
      <select
        class="field"
        aria-label={t("soundQuality")}
        value={String(settings.audio.bitrate_kbps)}
        onchange={(e) => update((d) => (d.audio.bitrate_kbps = Number(e.currentTarget.value)))}
      >
        <option value="64">64 kbps</option>
        <option value="96">{t("recommended", "96 kbps")}</option>
        <option value="128">128 kbps</option>
        <option value="160">160 kbps</option>
      </select>
    </div>
    {@render toggle(
      t("multiTrack"),
      t("multiTrackHint"),
      settings.audio.multi_track,
      (v) => update((d) => (d.audio.multi_track = v)),
    )}
  </div>
</section>

<section class="flex flex-col gap-2">
  <h2 class="section-title">{t("windowAndNotes")}</h2>
  <div class="panel">
    {@render toggle(t("showNotes"), t("showNotesHint"), settings.show_notifications, (v) =>
      update((d) => (d.show_notifications = v)),
    )}
    {@render toggle(t("noteSound"), "", settings.notification_sounds, (v) => update((d) => (d.notification_sounds = v)))}
    {@render toggle(t("closeWhileRecording"), t("closeWhileRecordingHint"), settings.zero_overhead_mode, (v) =>
      update((d) => (d.zero_overhead_mode = v)),
    )}
    <!-- Linux'ta bir pencereyi ekran kaydından saklamanın yolu yok. -->
    {#if sys?.platform !== "linux"}
      {@render toggle(t("hideWindow"), t("hideWindowHint"), settings.hide_from_capture, (v) =>
        update((d) => (d.hide_from_capture = v)),
      )}
    {/if}
  </div>
</section>

<section class="flex flex-col gap-2">
  <h2 class="section-title">{t("about")}</h2>
  <div class="panel">
    <div class="row">
      <span class="num">{t("version", version)}</span>
      <button class="btn" onclick={onCheckUpdate}>{t("checkUpdates")}</button>
    </div>
    <div class="row">
      <span class="select-text">{t("supportLine", "tahaanilts@gmail.com")}</span>
    </div>
  </div>
</section>

<style>
  .row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 20px;
    min-height: 46px;
    padding: 7px 14px;
  }
  .row + .row {
    border-top: 1px solid var(--line);
  }
  .row > input,
  .row > button,
  .row > select {
    flex-shrink: 0;
  }
  .warning {
    padding: 8px 12px;
    border-left: 3px solid var(--color-warn);
    background: var(--color-panel);
    line-height: 1.45;
  }
</style>
