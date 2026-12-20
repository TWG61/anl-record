//! Windows 10 22H2+ WASAPI Per-Application Audio Enumeration & Process Loopback
//! (`ActivateAudioInterfaceAsync(VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK)`).
//!
//! Captures each audio-producing application's stream independently so AnL Record
//! can apply recording-only volume sliders and mutes without ever changing
//! Windows speaker volume.

use anl_core::{Error, Result};
use anl_encode::OPUS_SAMPLE_RATE;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::mem::{size_of, ManuallyDrop};
use std::path::Path;
use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Duration;
use windows::core::{implement, Interface, IUnknown};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::StructuredStorage::{
    PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, IAgileObject, IAgileObject_Impl, BLOB, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VT_BLOB;

const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioAppInfo {
    /// Stable lowercase key used for per-app rules (e.g. `"discord"`, `"spotify"`, `"chrome"`).
    pub app_key: String,
    /// Human-friendly label shown in the Audio Mixer UI.
    pub name: String,
    /// All active audio PIDs currently belonging to this app.
    pub pids: Vec<u32>,
    /// Live peak level 0.0..=1.0 read from Windows session meter.
    pub peak: f32,
    /// Cached 32×32 transparent PNG app icon (`data:image/png;base64,...`).
    pub icon: Option<String>,
}

fn icon_cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_exe_icon(exe_path: &str) -> Option<String> {
    let mut map = icon_cache().lock().unwrap();
    if let Some(v) = map.get(exe_path) {
        return v.clone();
    }
    let icon = anl_capture::extract_exe_icon_png(exe_path);
    map.insert(exe_path.to_string(), icon.clone());
    icon
}

fn process_exe_path(pid: u32) -> Option<String> {
    unsafe {
        let h: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 512];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            h,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(h);
        if !ok || len == 0 {
            return None;
        }
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

fn friendly_app_label(exe_stem: &str) -> String {
    match exe_stem.to_ascii_lowercase().as_str() {
        "chrome" => "Google Chrome".into(),
        "msedge" => "Microsoft Edge".into(),
        "firefox" => "Firefox".into(),
        "brave" => "Brave".into(),
        "opera" | "opera_gx" => "Opera".into(),
        "discord" | "discordptb" | "discordcanary" => "Discord".into(),
        "spotify" => "Spotify".into(),
        "vlc" => "VLC Media Player".into(),
        "steamwebhelper" | "steam" => "Steam".into(),
        "valorant-win64-shipping" | "valorant" => "Valorant".into(),
        "cs2" => "Counter-Strike 2".into(),
        "league of legends" => "League of Legends".into(),
        "fortniteclient-win64-shipping" => "Fortnite".into(),
        "r5apex" => "Apex Legends".into(),
        "whatsapp" => "WhatsApp".into(),
        "telegram" => "Telegram".into(),
        _ => {
            let trimmed = exe_stem
                .trim_end_matches("-Win64-Shipping")
                .trim_end_matches("-Win32-Shipping");
            let mut chars = trimmed.chars();
            match chars.next() {
                Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
                None => "App".into(),
            }
        }
    }
}

/// Every app that currently has an audio session on any active output device,
/// grouped by executable.
pub fn enumerate_audio_apps(with_icons: bool) -> Vec<AudioAppInfo> {
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let res = unsafe { enumerate_audio_apps_inner(with_icons) }.unwrap_or_default();
    if hr.is_ok() {
        unsafe { CoUninitialize() };
    }
    res
}

unsafe fn enumerate_audio_apps_inner(with_icons: bool) -> windows::core::Result<Vec<AudioAppInfo>> {
    let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
    let devices = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
    let mut grouped: BTreeMap<String, AudioAppInfo> = BTreeMap::new();
    for i in 0..devices.GetCount()? {
        // One broken device must not hide the apps on the others.
        if let Ok(dev) = devices.Item(i) {
            let _ = collect_sessions(&dev, with_icons, &mut grouped);
        }
    }
    let mut list: Vec<AudioAppInfo> = grouped.into_values().collect();
    list.sort_by_key(|a| a.name.to_lowercase());
    Ok(list)
}

unsafe fn collect_sessions(
    dev: &IMMDevice,
    with_icons: bool,
    grouped: &mut BTreeMap<String, AudioAppInfo>,
) -> windows::core::Result<()> {
    let mgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None)?;
    let sessions = mgr.GetSessionEnumerator()?;
    let self_pid = GetCurrentProcessId();
    for i in 0..sessions.GetCount()? {
        let Ok(ctrl) = sessions.GetSession(i) else { continue };
        if ctrl.GetState().unwrap_or(AudioSessionStateExpired) == AudioSessionStateExpired {
            continue;
        }
        let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else { continue };
        let pid = ctrl2.GetProcessId().unwrap_or(0);
        if pid == 0 || pid == self_pid {
            continue;
        }
        let Some(exe_path) = process_exe_path(pid) else { continue };
        let stem = Path::new(&exe_path)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("app")
            .to_string();
        let app_key = stem.to_ascii_lowercase();
        if app_key == "anl-record" || app_key == "anl record" || app_key == "audiodg" {
            continue;
        }
        let peak = ctrl
            .cast::<IAudioMeterInformation>()
            .ok()
            .and_then(|m| m.GetPeakValue().ok())
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let entry = grouped.entry(app_key.clone()).or_insert_with(|| AudioAppInfo {
            app_key,
            name: friendly_app_label(&stem),
            pids: Vec::new(),
            peak: 0.0,
            icon: if with_icons { cached_exe_icon(&exe_path) } else { None },
        });
        if !entry.pids.contains(&pid) {
            entry.pids.push(pid);
        }
        entry.peak = entry.peak.max(peak);
    }
    Ok(())
}

/// Processes to open for per-app recording.
pub(crate) fn capture_targets() -> Vec<(u32, String)> {
    let sessions: Vec<(u32, String)> = enumerate_audio_apps(false)
        .into_iter()
        .flat_map(|a| a.pids.into_iter().map(move |p| (p, a.app_key.clone())))
        .collect();
    if sessions.len() < 2 {
        return sessions;
    }
    without_overlaps(sessions, &parent_pids())
}

/// Process loopback records a whole process tree, so a process and its child must not
/// both be opened or the child is heard twice. Same app: the parent covers both.
/// Different apps (a launcher and the game it started): the child keeps its own volume.
fn without_overlaps(sessions: Vec<(u32, String)>, parents: &HashMap<u32, u32>) -> Vec<(u32, String)> {
    let mut drop = HashSet::new();
    for (pid, key) in &sessions {
        let mut cur = *pid;
        for _ in 0..32 {
            let Some(&up) = parents.get(&cur) else { break };
            if up == 0 || up == cur {
                break;
            }
            if let Some((_, up_key)) = sessions.iter().find(|(p, _)| *p == up) {
                drop.insert(if up_key == key { *pid } else { up });
            }
            cur = up;
        }
    }
    sessions.into_iter().filter(|(p, _)| !drop.contains(p)).collect()
}

fn parent_pids() -> HashMap<u32, u32> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return map;
        };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut e).is_ok();
        while ok {
            map.insert(e.th32ProcessID, e.th32ParentProcessID);
            ok = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    map
}

#[cfg(test)]
mod tests {
    use super::without_overlaps;
    use std::collections::HashMap;

    #[test]
    fn process_trees_are_opened_once() {
        let s = |v: &[(u32, &str)]| v.iter().map(|(p, k)| (*p, k.to_string())).collect::<Vec<_>>();
        // chrome(10) -> chrome(11); steam(20) -> launcher(21, silent) -> game(22); spotify(30)
        let parents = HashMap::from([(10, 1), (11, 10), (20, 1), (21, 20), (22, 21), (30, 1)]);
        let got = without_overlaps(s(&[(10, "chrome"), (11, "chrome"), (20, "steam"), (22, "game"), (30, "spotify")]), &parents);
        assert_eq!(got, s(&[(10, "chrome"), (22, "game"), (30, "spotify")]));
    }
}
// ─────────────────────────── Per-Process Loopback Capture ───────────────────────────

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct ActivationHandler {
    tx: Mutex<Option<mpsc::Sender<Result<IAudioClient>>>>,
}

impl IAgileObject_Impl for ActivationHandler_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for ActivationHandler_Impl {
    fn ActivateCompleted(
        &self,
        activateoperation: windows::core::Ref<IActivateAudioInterfaceAsyncOperation>,
    ) -> windows::core::Result<()> {
        let result = (|| -> Result<IAudioClient> {
            let op = activateoperation
                .as_ref()
                .ok_or_else(|| Error::Win("null activate operation".into()))?;
            let mut hr = windows::core::HRESULT(0);
            let mut iface: Option<IUnknown> = None;
            unsafe {
                op.GetActivateResult(&mut hr, &mut iface)
                    .map_err(|e| Error::Win(format!("GetActivateResult: {e}")))?;
            }
            hr.ok().map_err(|e| Error::Win(format!("ProcessLoopback activate hr: {e}")))?;
            let unk = iface.ok_or_else(|| Error::Win("null activated interface".into()))?;
            unk.cast::<IAudioClient>()
                .map_err(|e| Error::Win(format!("cast IAudioClient: {e}")))
        })();
        if let Some(tx) = self.tx.lock().unwrap().take() {
            let _ = tx.send(result);
        }
        Ok(())
    }
}

/// Captures 48 kHz stereo `f32` audio exclusively from a single target process tree.
pub struct ProcessLoopbackCapture {
    pub pid: u32,
    pub app_key: String,
    client: IAudioClient,
    capture: IAudioCaptureClient,
}

impl ProcessLoopbackCapture {
    pub fn open(pid: u32, app_key: String) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let handler: IActivateAudioInterfaceCompletionHandler =
            ActivationHandler { tx: Mutex::new(Some(tx)) }.into();

        let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
            ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
            Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
                ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                    TargetProcessId: pid,
                    ProcessLoopbackMode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            },
        };

        // Wrap in ManuallyDrop so PROPVARIANT::drop never tries to CoTaskMemFree our stack params!
        let prop = ManuallyDrop::new(PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_BLOB,
                    wReserved1: 0,
                    wReserved2: 0,
                    wReserved3: 0,
                    Anonymous: PROPVARIANT_0_0_0 {
                        blob: BLOB {
                            cbSize: size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
                            pBlobData: &mut params as *mut _ as *mut u8,
                        },
                    },
                }),
            },
        });

        let _op = unsafe {
            ActivateAudioInterfaceAsync(
                VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
                &IAudioClient::IID,
                Some(&*prop as *const PROPVARIANT),
                &handler,
            )
        }
        .map_err(|e| Error::Win(format!("ActivateAudioInterfaceAsync(pid={pid}): {e}")))?;

        let client = rx
            .recv_timeout(Duration::from_secs(3))
            .map_err(|_| Error::Win(format!("ProcessLoopback timeout (pid={pid})")))??;

        let wf = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT,
            nChannels: 2,
            nSamplesPerSec: OPUS_SAMPLE_RATE,
            nAvgBytesPerSec: OPUS_SAMPLE_RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let flags = AUDCLNT_STREAMFLAGS_LOOPBACK
            | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
            | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        unsafe {
            client
                .Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 1_000_000, 0, &wf, None)
                .map_err(|e| Error::Win(format!("ProcessLoopback Initialize(pid={pid}): {e}")))?;
            let capture: IAudioCaptureClient = client
                .GetService()
                .map_err(|e| Error::Win(format!("ProcessLoopback GetService: {e}")))?;
            client
                .Start()
                .map_err(|e| Error::Win(format!("ProcessLoopback Start: {e}")))?;
            Ok(Self { pid, app_key, client, capture })
        }
    }

    /// Drain all queued 48 kHz interleaved stereo `f32` samples from this process.
    pub fn drain_stereo(&self, out: &mut Vec<f32>) -> bool {
        unsafe {
            loop {
                let next = match self.capture.GetNextPacketSize() {
                    Ok(n) => n,
                    Err(_) => return false, // process likely exited
                };
                if next == 0 {
                    break;
                }
                let mut data_ptr: *mut u8 = std::ptr::null_mut();
                let mut num_frames = 0u32;
                let mut flags = 0u32;
                if self
                    .capture
                    .GetBuffer(&mut data_ptr, &mut num_frames, &mut flags, None, None)
                    .is_err()
                {
                    return false;
                }
                let n = num_frames as usize;
                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data_ptr.is_null();
                if silent {
                    out.resize(out.len() + n * 2, 0.0);
                } else {
                    let src = std::slice::from_raw_parts(data_ptr as *const f32, n * 2);
                    out.extend_from_slice(src);
                }
                let _ = self.capture.ReleaseBuffer(num_frames);
            }
        }
        true
    }
}

impl Drop for ProcessLoopbackCapture {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}
