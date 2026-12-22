import { getVersion } from "@tauri-apps/api/app";
import { convertFileSrc, invoke as tauriInvoke } from "@tauri-apps/api/core";
import { listen as tauriListen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Lang } from "./i18n.svelte";

export const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export type Codec = "av1" | "hevc" | "h264";
/** Kaydı hangi birimin sıkıştıracağı: otomatik, ekran kartı ya da işlemci. */
export type EncoderDevice = "auto" | "gpu" | "cpu";
export type Platform = "windows" | "linux";
export type ProfileId = "light" | "compact" | "balanced" | "hq";
export type Profile = "light" | "ultracompact" | "balanced" | "highquality";
export type HudPosition = "top-left" | "top-right" | "bottom-left" | "bottom-right";

export type CaptureMode =
  | { kind: "fullscreen"; monitor: number }
  | { kind: "window"; hwnd: number; title: string }
  | { kind: "region"; monitor: number; x: number; y: number; width: number; height: number };

export interface AudioDeviceInfo {
  id: string;
  name: string;
  is_default: boolean;
}
export interface AudioDevices {
  outputs: AudioDeviceInfo[];
  inputs: AudioDeviceInfo[];
}
export interface AudioAppInfo {
  app_key: string;
  name: string;
  pids: number[];
  peak: number;
  icon: string | null;
}
export interface AppAudioRule {
  volume: number;
  muted: boolean;
}
export interface MonitorInfo {
  index: number;
  name: string;
  width: number;
  height: number;
  gpu: string;
  encoder: string | null;
}
export interface SystemInfo {
  gpus: string[];
  monitors: MonitorInfo[];
  encoders: string[];
  codecs_available: Codec[];
  audio_devices: AudioDevices;
  hotkey_warnings: string[];
  platform: Platform;
  /** Hangi pencerenin kaydedileceğini kayıt başlarken masaüstünün kendi penceresi sorar (Wayland). */
  windows_by_system: boolean;
  /** Ekran kartında çalışan bir kodlayıcı var mı. */
  gpu_encoder: boolean;
  /** İşlemciyle kayıt (H.264) bu bilgisayarda açılıyor mu. */
  cpu_encoder: boolean;
}
export interface ProfileInfo {
  id: ProfileId;
  label: string;
  cq: number;
  maxrate_kbps: number;
  est_mb_per_min: number;
}
export interface WindowInfo {
  hwnd: number;
  title: string;
  exe_name: string;
  width: number;
  height: number;
  thumbnail: string | null;
  icon: string | null;
}
/** Bu bilgisayardan gönderilmiş bir hata raporu. */
export interface SentReport {
  /** Kısa kod, örneğin "K7Q2MZ". */
  id: string;
  sent_at: number;
  excerpt: string;
}
export interface ReportState {
  status: "open" | "closed" | "cancelled";
  replies: { at: string; text: string }[];
}
export interface PickedRegion {
  monitor: number;
  x: number;
  y: number;
  width: number;
  height: number;
}
export interface HotkeyConfig {
  record: string;
  pause: string;
  save_clip: string;
  mute_mic: string;
}
export interface AudioConfig {
  capture_system: boolean;
  system_device_id: string | null;
  system_muted: boolean;
  system_volume: number;
  per_app_mixer: boolean;
  app_rules: Record<string, AppAudioRule>;
  capture_mic: boolean;
  mic_device_id: string | null;
  mic_muted: boolean;
  mic_volume: number;
  mic_noise_suppression: boolean;
  mic_limiter: boolean;
  multi_track: boolean;
  bitrate_kbps: number;
}
export interface ReplayConfig {
  enabled: boolean;
  duration_secs: number;
}
export interface AppSettings {
  output_dir: string;
  fps: number;
  profile: Profile;
  codec: Codec | null;
  encoder_device: EncoderDevice;
  capture_cursor: boolean;
  auto_organize_by_game: boolean;
  hide_from_capture: boolean;
  zero_overhead_mode: boolean;
  show_notifications: boolean;
  notification_sounds: boolean;
  hud_position: HudPosition;
  keep_mkv: boolean;
  /** Boşsa kurulumda seçilen dil, o da yoksa Windows'un dili kullanılır. */
  language: Lang | null;
  skipped_update: string | null;
  last_version: string | null;
  audio: AudioConfig;
  replay: ReplayConfig;
  hotkeys: HotkeyConfig;
}
export type EngineState = "idle" | "recording" | "paused" | "replay_buffering";
export interface EngineSnapshot {
  state: EngineState;
  pipeline_running: boolean;
  recording: boolean;
  paused: boolean;
  replay_armed: boolean;
  replay_duration_secs: number;
  replay_buffered_secs: number;
  replay_ram_mb: number;
  elapsed_secs: number;
  frames_encoded: number;
  frames_dropped: number;
  bytes_written: number;
  /** Süren kayıtta işaretlenen anların sayısı. */
  marks: number;
  encoder_label: string | null;
  adapter: string | null;
  resolution: string | null;
  fps: number;
  error: string | null;
}
export interface AudioLevels {
  system_peak: number;
  mic_peak: number;
  system_muted: boolean;
  mic_muted: boolean;
  app_peaks: Record<string, number>;
  /** Kullanıcının bilmesi gereken ses sorunları (takılı olmayan aygıt, izin yok...). */
  warnings: string[];
}
export interface FinishedDto {
  path: string;
  folder: string;
  size_mb: number;
  duration_secs: number;
  frames_dropped: number;
  warning: string | null;
}
export interface ClipResult {
  path: string;
  folder: string;
  size_mb: number;
  duration_secs: number;
  width: number;
  height: number;
  codec: string;
}
export interface RecordingEntry {
  path: string;
  name: string;
  folder: string;
  size_mb: number;
  duration_secs: number;
  width: number;
  height: number;
  codec: string;
  is_clip: boolean;
  thumbnail: string | null;
  modified_unix: number;
}
export interface PlaybackSource {
  url: string;
  live_transcode: boolean;
  duration_secs: number;
  width: number;
  height: number;
  codec: string;
  /** Kayıt sırasında işaretlenen anlar (saniye). */
  marks: number[];
}
export interface TranscodeResult {
  output_path: string;
  original_mb: number;
  output_mb: number;
  saved_percent: number;
}

export function thumbUrl(path: string | null): string | null {
  if (!path) return null;
  return inTauri ? convertFileSrc(path) : null;
}

/** Tepe değerini kulağın duyduğu ölçeğe çevirir: 0..1, alt sınır -48 dB. */
export function levelScale(peak: number): number {
  if (peak <= 0.002) return 0;
  const db = Math.max(-48, 20 * Math.log10(Math.min(1, peak)));
  return (db + 48) / 48;
}

// ─────────────────────────── Browser Preview Mock ───────────────────────────

function svgThumb(title: string, c1: string, c2: string): string {
  const svg = `<svg xmlns='http://www.w3.org/2000/svg' width='256' height='144'><defs><linearGradient id='g' x1='0' y1='0' x2='1' y2='1'><stop offset='0' stop-color='${c1}'/><stop offset='1' stop-color='${c2}'/></linearGradient></defs><rect width='256' height='144' fill='url(#g)'/><rect x='14' y='14' width='228' height='116' rx='8' fill='rgba(13,15,20,0.55)' stroke='rgba(255,255,255,0.16)'/><text x='128' y='78' text-anchor='middle' fill='#e8eaf1' font-family='Segoe UI,sans-serif' font-size='16' font-weight='600'>${title}</text></svg>`;
  return `data:image/svg+xml;base64,${btoa(svg)}`;
}
function svgIcon(letter: string, bg: string): string {
  const svg = `<svg xmlns='http://www.w3.org/2000/svg' width='32' height='32'><rect width='32' height='32' rx='8' fill='${bg}'/><text x='16' y='21' text-anchor='middle' fill='#fff' font-family='Segoe UI,sans-serif' font-size='15' font-weight='700'>${letter}</text></svg>`;
  return `data:image/svg+xml;base64,${btoa(svg)}`;
}

let mockSettings: AppSettings = {
  output_dir: "C:\\Users\\ornek\\Videos\\AnL Record",
  fps: 60,
  profile: "balanced",
  codec: null,
  encoder_device: "auto",
  capture_cursor: true,
  auto_organize_by_game: true,
  hide_from_capture: false,
  zero_overhead_mode: false,
  show_notifications: true,
  notification_sounds: true,
  hud_position: "bottom-right",
  keep_mkv: false,
  language: null,
  skipped_update: null,
  last_version: null,
  audio: {
    capture_system: true,
    system_device_id: null,
    system_muted: false,
    system_volume: 1.0,
    per_app_mixer: true,
    app_rules: {
      discord: { volume: 0.85, muted: false },
      spotify: { volume: 0.45, muted: false },
    },
    capture_mic: true,
    mic_device_id: null,
    mic_muted: false,
    mic_volume: 1.0,
    mic_noise_suppression: true,
    mic_limiter: true,
    multi_track: true,
    bitrate_kbps: 96,
  },
  replay: { enabled: false, duration_secs: 60 },
  hotkeys: { record: "F9", pause: "F10", save_clip: "F8", mute_mic: "Ctrl+Shift+M" },
};
// Önizleme adresi: ?dil=es&guncelle&yeni&uyari
const mockQuery = new URLSearchParams(inTauri ? "" : location.search);
const ownNotes: Notes = { en: ["First change", "Second change"] };
let mockRec = false;
let mockPaused = false;
let mockReplay = false;
let mockStart = 0;
let mockAutostart = false;

async function mockInvoke(cmd: string, args?: any): Promise<any> {
  await new Promise((r) => setTimeout(r, 60));
  switch (cmd) {
    case "get_settings":
      return JSON.parse(JSON.stringify(mockSettings));
    case "save_settings":
      mockSettings = JSON.parse(JSON.stringify(args.settings));
      return [];
    case "ui_language":
      return mockQuery.get("dil") ?? "en";
    case "get_autostart":
      return mockAutostart;
    case "set_autostart":
      return (mockAutostart = args.on);
    case "check_update":
      return mockQuery.has("guncelle")
        ? { version: "9.9.9", notes: ownNotes, ask: args.force || mockSettings.skipped_update !== "9.9.9" }
        : null;
    case "whats_new":
      return mockQuery.has("yeni") ? { version: "0.0.0", notes: ownNotes } : null;
    case "install_update":
      throw "No update in the browser preview.";
    case "set_hotkeys_suspended":
    case "set_active_view":
      return undefined;
    case "system_info":
      return {
        gpus: ["NVIDIA GeForce RTX 3050 Laptop GPU", "AMD Radeon(TM) Graphics"],
        monitors: [
          {
            index: 0,
            name: "DISPLAY6",
            width: 1920,
            height: 1080,
            gpu: "NVIDIA GeForce RTX 3050 Laptop GPU",
            encoder: (mockSettings.codec === "h264" ? "H.264" : "HEVC") + " · NVENC",
          },
          {
            index: 1,
            name: "DISPLAY1",
            width: 1536,
            height: 864,
            gpu: "AMD Radeon(TM) Graphics",
            encoder: (mockSettings.codec === "h264" ? "H.264" : "HEVC") + " · AMF",
          },
        ],
        encoders: ["HEVC · NVENC", "H.264 · NVENC", "HEVC · AMF", "H.264 · AMF"],
        codecs_available: ["hevc", "h264"],
        audio_devices: {
          outputs: [{ id: "out-1", name: "Hoparlör (Realtek High Definition Audio)", is_default: true }],
          inputs: [{ id: "in-1", name: "Mikrofon (Realtek Array)", is_default: true }],
        },
        hotkey_warnings: [],
        platform: "windows",
        windows_by_system: false,
        gpu_encoder: true,
        cpu_encoder: true,
      };
    case "get_profiles":
      return [
        { id: "light", label: "Hafif", cq: args?.codec === "h264" ? 25 : 29, maxrate_kbps: 3810, est_mb_per_min: 11 },
        { id: "compact", label: "Ultra-Kompakt", cq: args?.codec === "h264" ? 28 : 32, maxrate_kbps: 3600, est_mb_per_min: 10 },
        { id: "balanced", label: "Dengeli", cq: args?.codec === "h264" ? 24 : 28, maxrate_kbps: 8000, est_mb_per_min: 23 },
        { id: "hq", label: "Yüksek Kalite", cq: args?.codec === "h264" ? 20 : 24, maxrate_kbps: 16000, est_mb_per_min: 46 },
      ];
    case "list_windows":
      return [
        {
          hwnd: 101,
          title: "VALORANT",
          exe_name: "VALORANT-Win64-Shipping",
          width: 1920,
          height: 1080,
          thumbnail: svgThumb("VALORANT - 1080p", "#3b1024", "#0f172a"),
          icon: svgIcon("V", "#f43f5e"),
        },
        {
          hwnd: 102,
          title: "Discord — #genel",
          exe_name: "Discord",
          width: 1280,
          height: 800,
          thumbnail: svgThumb("Discord", "#2b2f77", "#141625"),
          icon: svgIcon("D", "#5865f2"),
        },
        {
          hwnd: 103,
          title: "Google Chrome — YouTube",
          exe_name: "chrome",
          width: 1600,
          height: 900,
          thumbnail: svgThumb("Chrome", "#0e3a4d", "#141720"),
          icon: svgIcon("C", "#22d3ee"),
        },
        {
          hwnd: 104,
          title: "Spotify Premium",
          exe_name: "Spotify",
          width: 1200,
          height: 760,
          thumbnail: svgThumb("Spotify", "#0d3b26", "#111618"),
          icon: svgIcon("S", "#10b981"),
        },
      ];
    case "list_audio_apps":
      return [
        { app_key: "valorant-win64-shipping", name: "Valorant", pids: [4120], peak: 0.62, icon: svgIcon("V", "#f43f5e") },
        { app_key: "discord", name: "Discord", pids: [2190], peak: 0.44, icon: svgIcon("D", "#5865f2") },
        { app_key: "spotify", name: "Spotify", pids: [5304], peak: 0.35, icon: svgIcon("S", "#10b981") },
        { app_key: "chrome", name: "Google Chrome", pids: [8812], peak: 0.18, icon: svgIcon("C", "#22d3ee") },
      ];
    case "set_master_volume":
      if (args.target === "system") mockSettings.audio.system_volume = args.volume;
      if (args.target === "mic") mockSettings.audio.mic_volume = args.volume;
      return undefined;
    case "set_app_audio_rule":
      mockSettings.audio.app_rules[args.appKey ?? args.app_key] = { volume: args.volume, muted: args.muted };
      return undefined;
    case "set_audio_toggle":
      (mockSettings.audio as any)[args.args.target] = args.args.value;
      return mockInvoke("audio_levels");
    case "send_report":
      return { id: "K7Q2MZ", sent_at: Math.floor(Date.now() / 1000), excerpt: String(args?.message ?? "").slice(0, 80) };
    case "report_server_state":
      return "online";
    case "my_reports":
      return [{ id: "B4XN8D", sent_at: Math.floor(Date.now() / 1000) - 86400, excerpt: "Anında tekrar açıkken kayıt başlamıyor" }];
    case "report_state":
      return { status: "open", replies: [{ at: new Date().toISOString(), text: "Teşekkürler, bir sonraki sürümde düzeltildi." }] };
    case "cancel_report":
      return { status: "cancelled", replies: [] };
    case "pick_capture_region":
      return { monitor: 0, x: 160, y: 90, width: 1280, height: 720 };
    case "start_recording":
      mockRec = true;
      mockPaused = false;
      mockStart = Date.now();
      return mockInvoke("engine_status");
    case "stop_recording":
      mockRec = false;
      mockPaused = false;
      return { path: "a", folder: "Valorant", size_mb: 1.8, duration_secs: 12, frames_dropped: 0, warning: null };
    case "toggle_pause":
      mockPaused = !mockPaused;
      return mockPaused;
    case "arm_replay":
      mockReplay = true;
      return mockInvoke("engine_status");
    case "disarm_replay":
      mockReplay = false;
      return mockInvoke("engine_status");
    case "save_clip":
      return { path: "b", folder: "Valorant", size_mb: 9.2, duration_secs: 30, width: 1920, height: 1080, codec: "HEVC" };
    case "audio_levels": {
      const t = Date.now() / 180;
      return {
        system_peak: mockSettings.audio.system_muted ? 0 : Math.abs(Math.sin(t)) * 0.62 * mockSettings.audio.system_volume,
        mic_peak: mockSettings.audio.mic_muted ? 0 : Math.abs(Math.cos(t * 1.4)) * 0.44 * mockSettings.audio.mic_volume,
        system_muted: mockSettings.audio.system_muted,
        mic_muted: mockSettings.audio.mic_muted,
        app_peaks: {
          "valorant-win64-shipping": Math.abs(Math.sin(t * 1.1)) * 0.65,
          discord: Math.abs(Math.cos(t * 0.9)) * 0.45,
          spotify: Math.abs(Math.sin(t * 0.7)) * 0.35,
          chrome: Math.abs(Math.cos(t * 1.6)) * 0.2,
        },
        warnings: mockQuery.has("uyari")
          ? ["The microphone you chose is not connected. The default microphone is used."]
          : [],
      };
    }
    case "engine_status": {
      const s = mockRec ? (Date.now() - mockStart) / 1000 : 0;
      return {
        state: mockRec ? (mockPaused ? "paused" : "recording") : mockReplay ? "replay_buffering" : "idle",
        pipeline_running: mockRec || mockReplay,
        recording: mockRec,
        paused: mockPaused,
        replay_armed: mockReplay,
        replay_duration_secs: mockSettings.replay.duration_secs,
        replay_buffered_secs: mockReplay ? 24 : 0,
        replay_ram_mb: mockReplay ? 10.4 : 0,
        elapsed_secs: s,
        frames_encoded: Math.floor(s * 60),
        frames_dropped: 0,
        bytes_written: Math.floor(s * 180_000),
        marks: Math.floor(s / 5),
        encoder_label: "HEVC · NVENC",
        adapter: "NVIDIA GeForce RTX 3050 Laptop GPU",
        resolution: "1920×1080",
        fps: mockSettings.fps,
        error: null,
      };
    }
    case "list_recordings":
      return [
        { path: "a", name: "2026-12-06_15-42-10.mp4", folder: "Valorant", size_mb: 4.8, duration_secs: 64, width: 1920, height: 1080, codec: "HEVC", is_clip: false, thumbnail: null, modified_unix: Date.now() / 1000 - 180 },
        { path: "b", name: "Clip_2026-12-06_15-10-05.mp4", folder: "Counter-Strike 2", size_mb: 2.9, duration_secs: 30, width: 1920, height: 1080, codec: "HEVC", is_clip: true, thumbnail: null, modified_unix: Date.now() / 1000 - 2400 },
        { path: "c", name: "2026-12-06_13-10-05.mp4", folder: "Desktop", size_mb: 3.1, duration_secs: 45, width: 1920, height: 1080, codec: "H.264", is_clip: false, thumbnail: null, modified_unix: Date.now() / 1000 - 7200 },
      ];
    case "get_playback_source":
      return { url: "", live_transcode: true, duration_secs: 4864, width: 1920, height: 1080, codec: "HEVC", marks: [34.2, 754, 1601.5, 3845, 4790] };
    default:
      return undefined;
  }
}

const invoke = <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> =>
  inTauri ? tauriInvoke<T>(cmd, args) : mockInvoke(cmd, args);

let lastChange: Promise<unknown> = Promise.resolve();
/** Ayarlara yazan komutlar sırayla gider. Aynı anda giderlerse hızlı iki değişiklikten eskisi kalabilir. */
const inOrder = <T,>(cmd: string, args?: Record<string, unknown>): Promise<T> => {
  const p = lastChange.then(() => invoke<T>(cmd, args));
  lastChange = p.catch(() => {});
  return p;
};

export async function listenEvent<T>(name: string, cb: (payload: T) => void): Promise<UnlistenFn> {
  if (inTauri) {
    return tauriListen<T>(name, (ev) => cb(ev.payload));
  }
  if (name === "audio-levels") {
    const id = setInterval(async () => cb(await mockInvoke("audio_levels")), 90);
    return () => clearInterval(id);
  }
  if (name === "engine-status") {
    const id = setInterval(async () => cb(await mockInvoke("engine_status")), 500);
    return () => clearInterval(id);
  }
  return () => {};
}

/** Dil kodundan ("en", "tr"...) o dilde yazılmış değişiklik listesine. */
export type Notes = Partial<Record<Lang, string[]>>;

export interface UpdateInfo {
  version: string;
  notes: Notes;
  /** Kullanıcıya pencere açıp şimdi sorulsun mu? */
  ask: boolean;
}

export interface WhatsNew {
  version: string;
  notes: Notes;
}

export const api = {
  version: () => (inTauri ? getVersion() : Promise.resolve("0.0.0")),
  uiLanguage: () => invoke<Lang>("ui_language"),
  checkUpdate: (force: boolean) => invoke<UpdateInfo | null>("check_update", { force }),
  installUpdate: () => invoke<void>("install_update"),
  postponeUpdate: (version: string) => invoke<void>("postpone_update", { version }),
  whatsNew: () => invoke<WhatsNew | null>("whats_new"),
  openRelease: (version: string) => invoke<void>("open_release", { version }),
  systemInfo: () => invoke<SystemInfo>("system_info"),
  getSettings: () => invoke<AppSettings>("get_settings"),
  saveSettings: (settings: AppSettings) => inOrder<string[]>("save_settings", { settings }),
  autostart: () => invoke<boolean>("get_autostart"),
  setAutostart: (on: boolean) => invoke<boolean>("set_autostart", { on }),
  setHotkeysSuspended: (suspended: boolean) => invoke<void>("set_hotkeys_suspended", { suspended }),
  setActiveView: (view: string) => invoke<void>("set_active_view", { view }),
  profiles: (monitor: number, fps: number, codec: Codec | null) =>
    invoke<ProfileInfo[]>("get_profiles", { monitor, fps, codec }),
  listWindows: (withPreviews = true) => invoke<WindowInfo[]>("list_windows", { withPreviews }),
  pickRegion: () => invoke<PickedRegion | null>("pick_capture_region"),
  sendReport: (message: string, withSystem: boolean) => invoke<SentReport>("send_report", { message, withSystem }),
  myReports: () => invoke<SentReport[]>("my_reports"),
  reportServerState: () => invoke<"online" | "offline" | "closed" | "blocked">("report_server_state"),
  reportState: (id: string) => invoke<ReportState>("report_state", { id }),
  cancelReport: (id: string) => invoke<ReportState>("cancel_report", { id }),
  /** Linux bölge seçme penceresinden: sürüklenen alan (ekran pikseli) ya da vazgeçildiyse null. */
  regionPicked: (area: { x: number; y: number; width: number; height: number } | null) =>
    invoke<void>("region_picked", { area }),
  /** Saydam pencere olmayan masaüstünde seçicinin altına konan ekran görüntüsü (genişlik, yükseklik, RGBA). */
  regionBackdrop: () => invoke<ArrayBuffer>("region_backdrop"),
  listAudioApps: () => invoke<AudioAppInfo[]>("list_audio_apps"),
  setAudioToggle: (target: string, value: boolean) =>
    inOrder<AudioLevels>("set_audio_toggle", { args: { target, value } }),
  setMasterVolume: (target: "system" | "mic", volume: number) =>
    inOrder<void>("set_master_volume", { target, volume }),
  setAppAudioRule: (appKey: string, volume: number, muted: boolean) =>
    inOrder<void>("set_app_audio_rule", { appKey, volume, muted }),
  startRecording: (mode: CaptureMode, profile?: Profile, fps?: number, codec?: Codec | null) =>
    inOrder<EngineSnapshot>("start_recording", { mode, profile, fps, codec }),
  stopRecording: () => invoke<FinishedDto>("stop_recording"),
  togglePause: () => invoke<boolean>("toggle_pause"),
  armReplay: (mode: CaptureMode, durationSecs: number) =>
    inOrder<EngineSnapshot>("arm_replay", { mode, durationSecs }),
  disarmReplay: () => inOrder<EngineSnapshot>("disarm_replay"),
  saveClip: () => invoke<ClipResult>("save_clip"),
  engineStatus: () => invoke<EngineSnapshot>("engine_status"),
  audioLevels: () => invoke<AudioLevels>("audio_levels"),
  listRecordings: (limit?: number) => invoke<RecordingEntry[]>("list_recordings", { limit }),
  getPlaybackSource: (path: string) => invoke<PlaybackSource>("get_playback_source", { path }),
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
  playRecording: (path: string) => invoke<void>("play_recording", { path }),
  deleteRecording: (path: string) => invoke<void>("delete_recording", { path }),
  exportH264: (path: string) => invoke<TranscodeResult>("export_h264", { path }),
  optimizeAv1: (path: string) => invoke<TranscodeResult>("optimize_av1", { path }),
  pickOutputFolder: () => invoke<string | null>("pick_output_folder"),
};
