<script lang="ts">
  import { onMount, onDestroy } from "svelte";
  import {
    api,
    listenEvent,
    type AppSettings,
    type AudioAppInfo,
    type AudioLevels,
    type CaptureMode,
    type ClipResult,
    type EngineSnapshot,
    type EditPlan,
    type FinishedDto,
    type JobInfo,
    type PickedRegion,
    type Profile,
    type ProfileId,
    type ProfileInfo,
    type RecordingEntry,
    type SystemInfo,
    type TranscodeResult,
    type UpdateInfo,
    type WhatsNew,
    type WindowInfo,
  } from "./lib/api";
  import { clock, fileSize, mb, percent, saveLast, setLang, t, type TextKey } from "./lib/i18n.svelte";
  import TitleBar from "./lib/TitleBar.svelte";
  import Sidebar, { type View } from "./lib/Sidebar.svelte";
  import Pills from "./lib/Pills.svelte";
  import VuMeter from "./lib/VuMeter.svelte";
  import RecentList from "./lib/RecentList.svelte";
  import ReplayView from "./lib/ReplayView.svelte";
  import GalleryView from "./lib/GalleryView.svelte";
  import SettingsView from "./lib/SettingsView.svelte";
  import WindowPickerModal from "./lib/WindowPickerModal.svelte";
  import AudioMixerPanel from "./lib/AudioMixerPanel.svelte";
  import VideoPlayerModal from "./lib/VideoPlayerModal.svelte";
  import UpdateDialog from "./lib/UpdateDialog.svelte";
  import HeldDialog from "./lib/HeldDialog.svelte";
  import EditorView from "./lib/EditorView.svelte";
  import Select from "./lib/Select.svelte";

  let view = $state<View>("record");
  // Bunlar hep bütün olarak değiştirilir; derin izleme boşuna iş olurdu.
  let sys = $state.raw<SystemInfo | null>(null);
  let settings = $state.raw<AppSettings | null>(null);
  let profiles = $state.raw<ProfileInfo[]>([]);
  let recordings = $state.raw<RecordingEntry[]>([]);
  let windows = $state.raw<WindowInfo[]>([]);
  let audioApps = $state.raw<AudioAppInfo[]>([]);
  let status = $state.raw<EngineSnapshot | null>(null);
  let levels = $state.raw<AudioLevels>({
    system_peak: 0,
    mic_peak: 0,
    system_muted: false,
    mic_muted: false,
    app_peaks: {},
    warnings: [],
  });

  let modeKind = $state<"full" | "window" | "region">("full");
  let monitor = $state(0);
  let selectedWindow = $state<WindowInfo | null>(null);
  let showWindowPicker = $state(false);
  let loadingWindows = $state(false);
  let region = $state<PickedRegion | null>(null);
  let profileId = $state<ProfileId>("balanced");
  let replaySecs = $state(60);

  let playingRecording = $state<RecordingEntry | null>(null);
  let editing = $state.raw<RecordingEntry | null>(null);
  /** Hazırlanan kopyalar, düzenlemeler ve onarımlar. */
  let jobs = $state.raw<JobInfo[]>([]);
  let deletingPath = $state<string | null>(null);
  /** Silinemeyen video ve onu açık tutan programlar. */
  let held = $state.raw<{ recording: RecordingEntry; programs: string[] } | null>(null);
  let busy = $state(false);
  let toast = $state<{ text: string; kind: "info" | "err" } | null>(null);
  let toastTimer: ReturnType<typeof setTimeout> | undefined;
  let hotkeyWarnings = $state<string[]>([]);
  let update = $state.raw<UpdateInfo | null>(null);
  /** Kurulum sürerken yüzde (100 = kuruluyor), hazırlanırken -1. */
  let updatePct = $state<number | null>(null);
  let askUpdate = $state(false);
  let whatsNew = $state.raw<WhatsNew | null>(null);
  let version = $state("");
  const unlisteners: (() => void)[] = [];

  const recording = $derived(status?.recording ?? false);
  const paused = $derived(status?.paused ?? false);
  const replayArmed = $derived(status?.replay_armed ?? false);
  const pipelineLocked = $derived(recording || replayArmed);

  const updateStep = $derived(
    updatePct === null
      ? null
      : updatePct < 0
        ? t("preparing")
        : updatePct >= 100
          ? t("installing")
          : t("downloading", percent(updatePct)),
  );
  const updateBlocked = $derived(recording ? t("updateAfterRecording") : jobs.length ? t("updateAfterCopy") : null);
  /** Atlanan sürüm için düğme gösterilmez. */
  const updateOffer = $derived(update && update.version !== settings?.skipped_update ? update.version : null);

  function clone<T>(v: T): T {
    return JSON.parse(JSON.stringify(v));
  }

  function showToast(text: string, kind: "info" | "err" = "info") {
    clearTimeout(toastTimer);
    toast = { text, kind };
    toastTimer = setTimeout(() => (toast = null), 4200);
  }

  const profileNames: Record<ProfileId, TextKey> = {
    light: "profileLight",
    compact: "profileCompact",
    balanced: "profileBalanced",
    hq: "profileHq",
  };

  function toProfileEnum(id: string): Profile {
    return id === "light" ? "light" : id === "compact" ? "ultracompact" : id === "hq" ? "highquality" : "balanced";
  }
  function fromProfileEnum(p: Profile): ProfileId {
    return p === "light" ? "light" : p === "ultracompact" ? "compact" : p === "highquality" ? "hq" : "balanced";
  }

  function currentCaptureMode(): CaptureMode {
    if (modeKind === "window" && selectedWindow) {
      return { kind: "window", hwnd: selectedWindow.hwnd, title: selectedWindow.title };
    }
    if (modeKind === "region" && region) {
      return { kind: "region", ...region };
    }
    return { kind: "fullscreen", monitor };
  }

  const modeItems = $derived([
    { id: "full", label: t("modeFull") },
    { id: "window", label: t("modeWindow") },
    { id: "region", label: t("modeRegion") },
  ]);

  const profileItems = $derived(
    profiles.length
      ? profiles.map((p) => ({
          id: p.id,
          label: t(profileNames[p.id]),
          sub: t("perMinute", p.est_mb_per_min),
        }))
      : Object.entries(profileNames).map(([id, key]) => ({ id, label: t(key) })),
  );

  const currentMaxrate = $derived(profiles.find((p) => p.id === profileId)?.maxrate_kbps ?? 6500);

  async function refreshRecordings() {
    recordings = await api.listRecordings(80).catch(() => recordings);
  }
  async function refreshProfiles() {
    profiles = await api.profiles(monitor, settings?.fps ?? 60, settings?.codec ?? null).catch(() => []);
  }
  async function refreshAudioApps() {
    audioApps = await api.listAudioApps().catch(() => audioApps);
  }
  async function openVisualWindowPicker() {
    showWindowPicker = true;
    loadingWindows = true;
    try {
      windows = await api.listWindows(true);
    } finally {
      loadingWindows = false;
    }
  }

  onMount(async () => {
    const syncBlur = () => {
      document.documentElement.dataset.blurred = String(document.hidden || !document.hasFocus());
    };
    syncBlur();
    const blockF10Menu = (ev: KeyboardEvent) => {
      if (ev.code === "F10" && !ev.ctrlKey && !ev.altKey && !ev.shiftKey) {
        ev.preventDefault();
      }
    };
    window.addEventListener("blur", syncBlur);
    window.addEventListener("focus", syncBlur);
    window.addEventListener("keydown", blockF10Menu);
    document.addEventListener("visibilitychange", syncBlur);
    unlisteners.push(() => {
      window.removeEventListener("blur", syncBlur);
      window.removeEventListener("focus", syncBlur);
      window.removeEventListener("keydown", blockF10Menu);
      document.removeEventListener("visibilitychange", syncBlur);
    });

    try {
      const [s, info, st] = await Promise.all([api.getSettings(), api.systemInfo(), api.engineStatus()]);
      settings = s;
      sys = info;
      status = st;
      hotkeyWarnings = info.hotkey_warnings;
      profileId = fromProfileEnum(s.profile);
      replaySecs = s.replay.duration_secs;
      monitor = info.monitors[0]?.index ?? 0;
      await Promise.all([refreshProfiles(), refreshAudioApps(), refreshRecordings()]);
    } catch (e) {
      showToast(String(e), "err");
    }

    unlisteners.push(await listenEvent<AudioLevels>("audio-levels", (lv) => (levels = lv)));
    unlisteners.push(await listenEvent<EngineSnapshot>("engine-status", (st) => (status = st)));
    unlisteners.push(
      await listenEvent<FinishedDto>("recording-finished", (f) => {
        showToast(savedText(f), f.warning ? "err" : "info");
        refreshRecordings();
      }),
    );
    unlisteners.push(
      await listenEvent<ClipResult>("clip-saved", (c) => {
        showToast(t("savedClip", c.folder, mb(c.size_mb)));
        refreshRecordings();
      }),
    );
    unlisteners.push(await listenEvent<JobInfo[]>("jobs", (list) => (jobs = list)));
    unlisteners.push(await listenEvent<void>("recordings-changed", () => refreshRecordings()));
    jobs = await api.listJobs().catch(() => []);
    unlisteners.push(await listenEvent<number>("moment-marked", (at) => showToast(t("marked", clock(at)))));
    unlisteners.push(
      await listenEvent<string>("hotkey-error", (msg) => {
        showToast(msg, "err");
      }),
    );
    unlisteners.push(
      await listenEvent<number>("update-progress", (pct) => {
        updatePct = pct;
      }),
    );
    version = await api.version().catch(() => "");
    whatsNew = await api.whatsNew().catch(() => null);
    checkUpdate();
    const updateTimer = setInterval(checkUpdate, 3 * 60 * 60 * 1000);
    unlisteners.push(() => clearInterval(updateTimer));
  });

  onDestroy(() => {
    clearTimeout(toastTimer);
    for (const fn of unlisteners) fn();
  });

  $effect(() => {
    api.setActiveView(view).catch(() => {});
    if (view === "mixer") {
      refreshAudioApps();
    }
  });

  async function onModeChange(id: string) {
    modeKind = id as "full" | "window" | "region";
    if (id === "window" && sys?.windows_by_system) {
      // Wayland: masaüstü, kayıt başlarken hangi pencerenin kaydedileceğini kendisi sorar.
      selectedWindow = { hwnd: 0, title: "", exe_name: "", width: 0, height: 0, thumbnail: null, icon: null };
    } else if (id === "window") {
      await openVisualWindowPicker();
    } else if (id === "region" && !region) {
      await pickRegionNow();
    }
  }

  function onSelectWindow(w: WindowInfo) {
    // Keep only tiny icon metadata on selectedWindow and drop the heavy preview array immediately to free RAM.
    selectedWindow = { ...w, thumbnail: null };
    modeKind = "window";
    showWindowPicker = false;
    windows = [];
  }

  async function pickRegionNow() {
    try {
      const r = await api.pickRegion();
      if (r) {
        region = r;
        monitor = r.monitor;
      } else if (!region) {
        modeKind = "full";
      }
    } catch (e) {
      showToast(String(e), "err");
      modeKind = "full";
    }
  }

  async function toggleRecord() {
    if (busy) return;
    if (modeKind === "window" && !selectedWindow && !recording) {
      await openVisualWindowPicker();
      return;
    }
    busy = true;
    try {
      if (!recording) {
        status = await api.startRecording(
          currentCaptureMode(),
          toProfileEnum(profileId),
          settings?.fps ?? 60,
          settings?.codec ?? null,
        );
      } else {
        const f = await api.stopRecording();
        status = await api.engineStatus();
        showToast(savedText(f), f.warning ? "err" : "info");
        // Not awaited: the buttons must not stay locked while the list reloads.
        void refreshRecordings();
      }
    } catch (e) {
      showToast(String(e), "err");
    } finally {
      busy = false;
    }
  }

  async function togglePause() {
    try {
      await api.togglePause();
      status = await api.engineStatus();
    } catch (e) {
      showToast(String(e), "err");
    }
  }

  async function toggleReplayArm() {
    if (busy) return;
    busy = true;
    try {
      if (replayArmed) {
        status = await api.disarmReplay();
        showToast(t("replayTurnedOff"));
      } else {
        status = await api.armReplay(currentCaptureMode(), replaySecs);
        showToast(t("replayTurnedOn"));
      }
    } catch (e) {
      showToast(String(e), "err");
    } finally {
      busy = false;
    }
  }

  async function changeReplayDuration(secs: number) {
    replaySecs = secs;
    if (replayArmed) {
      status = await api.armReplay(currentCaptureMode(), secs).catch(() => status);
    } else if (settings) {
      const next = clone(settings);
      next.replay.duration_secs = secs;
      await saveSettings(next);
    }
  }

  async function saveClipNow() {
    if (busy) return;
    busy = true;
    try {
      const c = await api.saveClip();
      showToast(t("savedClip", c.folder, mb(c.size_mb)));
      void refreshRecordings();
    } catch (e) {
      showToast(String(e), "err");
    } finally {
      busy = false;
    }
  }

  async function toggleAudio(target: "system_muted" | "mic_muted" | "mic_noise_suppression" | "mic_limiter") {
    if (!settings) return;
    const nextVal = !settings.audio[target];
    settings = { ...settings, audio: { ...settings.audio, [target]: nextVal } };
    levels = await api.setAudioToggle(target, nextVal).catch(() => levels);
  }

  async function setMasterVolume(target: "system" | "mic", vol: number) {
    if (!settings) return;
    const next = clone(settings);
    if (target === "system") next.audio.system_volume = vol;
    else next.audio.mic_volume = vol;
    settings = next;
    await api.setMasterVolume(target, vol).catch(() => {});
  }

  async function setAppAudioRule(appKey: string, volume: number, muted: boolean) {
    if (!settings) return;
    const next = clone(settings);
    next.audio.app_rules[appKey] = { volume, muted };
    settings = next;
    await api.setAppAudioRule(appKey, volume, muted).catch(() => {});
  }

  async function togglePerAppMode(enabled: boolean) {
    if (!settings) return;
    const next = clone(settings);
    next.audio.per_app_mixer = enabled;
    settings = next;
    await api.setAudioToggle("per_app_mixer", enabled).catch(() => {});
  }

  async function saveSettings(next: AppSettings) {
    settings = next;
    if (next.language) setLang(next.language);
    profileId = fromProfileEnum(next.profile);
    try {
      hotkeyWarnings = await api.saveSettings(next);
      sys = await api.systemInfo();
      await refreshProfiles();
    } catch (e) {
      showToast(String(e), "err");
    }
  }

  async function checkUpdate(asked = false) {
    try {
      update = await api.checkUpdate(asked === true);
      if (update?.ask) askUpdate = true;
      else if (asked === true) showToast(t("upToDate"));
    } catch (e) {
      if (asked === true) showToast(String(e), "err");
    }
  }

  async function installUpdate() {
    if (updatePct !== null) return;
    updatePct = -1;
    try {
      await api.installUpdate(); // Başarılıysa uygulama kapanıp yeni sürümle açılır.
    } catch (e) {
      showToast(String(e), "err");
    } finally {
      updatePct = null;
    }
  }

  function postponeUpdate() {
    askUpdate = false;
    if (update) api.postponeUpdate(update.version).catch(() => {});
  }

  async function skipUpdate() {
    askUpdate = false;
    if (!settings || !update) return;
    const next = clone(settings);
    next.skipped_update = update.version;
    await saveSettings(next);
  }

  function openRelease(v: string) {
    api.openRelease(v).catch((e) => showToast(String(e), "err"));
  }

  async function pickFolder() {
    if (!settings) return;
    const dir = await api.pickOutputFolder().catch(() => null);
    if (dir) {
      const next = clone(settings);
      next.output_dir = dir;
      await saveSettings(next);
      await refreshRecordings();
    }
  }

  function onPlayInApp(r: RecordingEntry) {
    playingRecording = r;
  }
  async function onOpen(r: RecordingEntry) {
    await api.openFolder(r.path).catch((e) => showToast(String(e), "err"));
  }
  async function onDelete(r: RecordingEntry, force = false) {
    // Önce kendi oynatıcımız bıraksın.
    if (playingRecording?.path === r.path) playingRecording = null;
    held = null;
    deletingPath = r.path;
    try {
      const res = await api.deleteRecording(r.path, force);
      if (!res.done) held = { recording: r, programs: res.used_by };
    } catch (e) {
      showToast(String(e), "err");
    }
    await refreshRecordings();
    deletingPath = null;
  }

  function onEdit(r: RecordingEntry) {
    playingRecording = null;
    editing = r;
  }

  /** Bir video hazırlanırken bekler; kullanıcı durdurduysa null döner. */
  async function make(work: Promise<TranscodeResult | null>, done: (res: TranscodeResult) => string | null) {
    try {
      const res = await work;
      if (res) {
        const text = done(res);
        if (text) showToast(text);
        await refreshRecordings();
      }
      return res;
    } catch (e) {
      showToast(String(e), "err");
      return null;
    }
  }
  const onExportH264 = (r: RecordingEntry) => make(api.exportH264(r.path), (res) => t("shareReady", mb(res.output_mb)));
  const onOptimizeAv1 = (r: RecordingEntry) =>
    make(api.optimizeAv1(r.path), (res) => t("smallReady", mb(res.original_mb), mb(res.output_mb)));
  // Düzenleyici açıksa bittiğini kendi penceresinde söyler.
  const onExportEdit = (plan: EditPlan, quick: boolean) =>
    make(api.editExport(plan, quick), (res) => (editing ? null : t("editReady", mb(res.output_mb))));
  const onStopJob = (id: number) => api.cancelJob(id).catch(() => {});

  /** Hazırlanan video listeye girmiştir; yolundan bulunur. */
  function made(path: string): RecordingEntry | undefined {
    return recordings.find((r) => r.path === path);
  }

  function savedText(f: FinishedDto): string {
    const base = t("savedRecording", fmtTime(f.duration_secs), mb(f.size_mb));
    return f.warning ? `${base}. ${f.warning}` : base;
  }

  function fmtTime(s: number): string {
    const all = Math.max(0, Math.floor(s));
    const two = (n: number) => String(Math.floor(n)).padStart(2, "0");
    return `${two(all / 3600)}:${two((all % 3600) / 60)}:${two(all % 60)}`;
  }
</script>

<div class="relative flex h-full flex-col overflow-hidden">
  <TitleBar
    update={updateOffer}
    step={updateStep}
    blocked={updateBlocked}
    onUpdate={installUpdate}
  />

  <div class="relative flex min-h-0 flex-1">
    <Sidebar bind:view {replayArmed} {recording} />

    <main class="flex min-w-0 flex-1 flex-col gap-6 overflow-y-auto px-6 pt-2 pb-6">
      {#if view === "record"}
        <section class="deck panel">
          <button class="rec" class:on={recording} disabled={busy} onclick={toggleRecord}>
            <i></i>{recording ? t("stop") : t("start")}
          </button>
          <div class="min-w-0 flex-1">
            <div class="time num" class:live={recording && !paused}>{fmtTime(status?.elapsed_secs ?? 0)}</div>
            <div class="hint num">
              {#if recording && status}
                {paused ? t("statePaused") : t("stateRecording")}, {fileSize(status.bytes_written / 1048576)}{#if status.marks}, {t("markCount", status.marks)}{:else if settings?.hotkeys.save_clip}, {t("markHint", settings.hotkeys.save_clip)}{/if}
                {#if status.frames_dropped}<span class="text-warn">, {t("framesSkipped", status.frames_dropped)}</span>{/if}
              {:else if settings?.hotkeys.record}
                {t("startHint", settings.hotkeys.record)}
              {:else}
                {t("stateReady")}
              {/if}
            </div>
          </div>
          {#if recording}
            <button class="btn" onclick={togglePause}>{paused ? t("resume") : t("pause")}</button>
          {/if}
          {#if replayArmed}
            <button class="btn" disabled={busy} onclick={saveClipNow}>{saveLast(replaySecs)}</button>
          {/if}
        </section>

        <section class="flex flex-col gap-2">
          <div class="head">
            <h2 class="section-title">{t("area")}</h2>
            {#if modeKind === "full"}
              <Select
                label={t("screen")}
                value={monitor}
                disabled={pipelineLocked}
                options={(sys?.monitors ?? []).map((m) => ({
                  value: m.index,
                  label: t("screenItem", m.index + 1, m.width, m.height),
                }))}
                onselect={(v) => {
                  monitor = v;
                  refreshProfiles();
                }}
              />
            {:else if modeKind === "window" && sys?.windows_by_system}
              <span class="hint">{t("systemPicksWindow")}</span>
            {:else if modeKind === "window"}
              <div class="flex min-w-0 items-center gap-2">
                {#if selectedWindow?.icon}<img src={selectedWindow.icon} alt="" class="h-4 w-4" />{/if}
                {#if selectedWindow}<span class="max-w-[220px] truncate">{selectedWindow.title}</span>{/if}
                <button class="btn" disabled={pipelineLocked} onclick={openVisualWindowPicker}>
                  {selectedWindow ? t("change") : t("pickWindow")}
                </button>
              </div>
            {:else}
              <div class="flex items-center gap-2">
                <span class="hint num">{region ? `${region.width}×${region.height}` : t("notPicked")}</span>
                <button class="btn" disabled={pipelineLocked} onclick={pickRegionNow}>{t("pickRegion")}</button>
              </div>
            {/if}
          </div>
          <Pills items={modeItems} value={modeKind} disabled={pipelineLocked} onselect={onModeChange} />
          {#if modeKind === "window"}
            <p class="hint m-0">{t(sys?.windows_by_system ? "systemPicksWindowHint" : "windowHint")}</p>
          {/if}
        </section>

        <section class="flex flex-col gap-2">
          <div class="head">
            <h2 class="section-title">{t("quality")}</h2>
            <Select
              label={t("fps")}
              value={settings?.fps ?? 60}
              disabled={pipelineLocked}
              options={[30, 60, 120].map((v) => ({ value: v, label: `${v} FPS` }))}
              onselect={(v) => {
                if (!settings) return;
                const next = clone(settings);
                next.fps = v;
                saveSettings(next);
              }}
            />
          </div>
          <Pills
            items={profileItems}
            bind:value={profileId}
            disabled={pipelineLocked}
            onselect={(id: string) => {
              if (!settings) return;
              const next = clone(settings);
              next.profile = toProfileEnum(id);
              saveSettings(next);
            }}
          />
          <p class="hint m-0">{t("lightHint")}</p>
        </section>

        <section class="flex flex-col gap-2">
          <div class="head">
            <h2 class="section-title">{t("sound")}</h2>
            <button class="btn" onclick={() => (view = "mixer")}>{t("adjustApps")}</button>
          </div>
          {#each levels.warnings as w (w)}
            <p class="warning m-0" role="status">{w}</p>
          {/each}
          {#if settings?.audio.capture_system !== false}
          <VuMeter
            label={t("computerSound")}
            level={levels.system_peak}
            muted={settings?.audio.system_muted ?? levels.system_muted}
            onToggleMute={() => toggleAudio("system_muted")}
          />
          {:else}
            <p class="hint m-0">{t("systemOff")}</p>
          {/if}
          {#if settings?.audio.capture_mic !== false}
          <VuMeter
            label={t("microphone")}
            level={levels.mic_peak}
            muted={settings?.audio.mic_muted ?? levels.mic_muted}
            onToggleMute={() => toggleAudio("mic_muted")}
          />
          {:else}
            <p class="hint m-0">{t("micOff")}</p>
          {/if}
        </section>

        <section class="flex flex-col gap-2">
          <div class="head">
            <h2 class="section-title">{t("recent")}</h2>
            {#if recordings.length > 3}
              <button class="btn" onclick={() => (view = "gallery")}>{t("showAll", recordings.length)}</button>
            {/if}
          </div>
          <RecentList items={recordings.slice(0, 3)} onplay={onPlayInApp} onopen={onOpen} ondelete={onDelete} />
        </section>
      {:else if view === "mixer" && settings}
        <AudioMixerPanel
          {settings}
          apps={audioApps}
          {levels}
          {recording}
          onRefreshApps={refreshAudioApps}
          onToggleMaster={toggleAudio}
          onMasterVolume={setMasterVolume}
          onAppRule={setAppAudioRule}
          onTogglePerAppMode={togglePerAppMode}
        />
      {:else if view === "replay" && settings}
        <ReplayView
          {status}
          bind:durationSecs={replaySecs}
          hotkeys={settings.hotkeys}
          maxrateKbps={currentMaxrate}
          {busy}
          onToggleArm={toggleReplayArm}
          onSaveClip={saveClipNow}
          onChangeDuration={changeReplayDuration}
        />
      {:else if view === "gallery"}
        <GalleryView
          items={recordings}
          {jobs}
          {deletingPath}
          {onStopJob}
          {onEdit}
          onRefresh={refreshRecordings}
          onPlay={onPlayInApp}
          onOpen={onOpen}
          onDelete={onDelete}
          onExportH264={onExportH264}
          onOptimizeAv1={onOptimizeAv1}
        />
      {:else if view === "settings" && settings}
        <SettingsView {settings} {sys} {hotkeyWarnings} onSave={saveSettings} onPickFolder={pickFolder} onCheckUpdate={() => checkUpdate(true)} onError={(e) => showToast(e, "err")} />
      {/if}
    </main>

    {#key editing}{#if editing}
      <EditorView
        recording={editing}
        {recordings}
        {jobs}
        locked={playingRecording !== null || whatsNew !== null || askUpdate}
        onClose={() => (editing = null)}
        onExport={onExportEdit}
        {onStopJob}
        onPlay={(path) => {
          const r = made(path);
          if (r) onPlayInApp(r);
        }}
        onOpen={(path) => api.openFolder(path).catch((e) => showToast(String(e), "err"))}
      />
    {/if}{/key}
  </div>

  {#if showWindowPicker}
    <WindowPickerModal
      {windows}
      selectedHwnd={selectedWindow?.hwnd ?? 0}
      loading={loadingWindows}
      onSelect={onSelectWindow}
      onRefresh={openVisualWindowPicker}
      onClose={() => {
        showWindowPicker = false;
        windows = [];
        if (!selectedWindow) modeKind = "full";
      }}
    />
  {/if}

  {#if playingRecording}
    <VideoPlayerModal
      recording={playingRecording}
      onClose={() => (playingRecording = null)}
      onOpenFolder={onOpen}
      {onEdit}
      onDelete={onDelete}
    />
  {/if}

  {#if held}
    {@const r = held.recording}
    <HeldDialog programs={held.programs} onDelete={() => onDelete(r, true)} onCancel={() => (held = null)} />
  {/if}

  {#if whatsNew}
    {@const v = whatsNew.version}
    <UpdateDialog installed={v} notes={whatsNew.notes} onGithub={() => openRelease(v)} onClose={() => (whatsNew = null)} />
  {:else if askUpdate && update}
    {@const v = update.version}
    <UpdateDialog
      installed={version}
      available={v}
      notes={update.notes}
      step={updateStep}
      blocked={updateBlocked}
      onUpdate={installUpdate}
      onLater={postponeUpdate}
      onSkip={skipUpdate}
      onGithub={() => openRelease(v)}
      onClose={postponeUpdate}
    />
  {/if}

  {#if toast}
    <div class="toast" class:err={toast.kind === "err"} role="status">{toast.text}</div>
  {/if}
</div>

<style>
  .head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    min-height: 30px;
  }
  .deck {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 14px 16px;
  }
  .rec {
    display: inline-flex;
    align-items: center;
    gap: 10px;
    height: 44px;
    padding: 0 20px;
    border: none;
    border-radius: 8px;
    background: var(--color-crimson);
    color: #fff;
    font: inherit;
    font-size: 14px;
    font-weight: 600;
    white-space: nowrap;
    cursor: pointer;
  }
  .rec:hover:not(:disabled) {
    background: #d63d42;
  }
  .rec:disabled {
    opacity: 0.6;
    cursor: default;
  }
  .rec i {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: #fff;
  }
  .rec.on {
    background: var(--color-ink);
    color: var(--color-base);
  }
  .rec.on i {
    border-radius: 2px;
    background: var(--color-crimson);
  }
  .time {
    font-size: 24px;
    font-weight: 600;
    line-height: 1.2;
    color: var(--color-mute);
  }
  .time.live {
    color: var(--color-ink);
  }
  .warning {
    padding: 8px 12px;
    border-left: 3px solid var(--color-warn);
    background: var(--color-panel);
    line-height: 1.45;
  }
  .toast {
    position: absolute;
    right: 16px;
    bottom: 16px;
    z-index: 70;
    max-width: 420px;
    padding: 10px 14px;
    border: 1px solid var(--line-strong);
    border-radius: 8px;
    background: var(--color-raised);
    line-height: 1.45;
  }
  .toast.err {
    border-color: var(--color-crimson);
  }
</style>
