//! Windows: DXGI / Windows.Graphics.Capture pictures, converted and encoded on the graphics card.

use crate::{start_audio, SessionInfo, SharedCounters};
use anl_audio::{AudioSession, AudioShared};
use anl_capture::{BorderlessWindowCapture, DxgiCapture, Poll, SyntheticCapture};
use anl_core::i18n::{fill, tr, Text};
use anl_core::{AudioStreamParams, CaptureMode, EncodedPacket, EncoderDevice, Error, MediaClock, RecordConfig, Result, StreamParams};
use anl_encode::{pick_encoder, probe_backend, EncoderChoice, HwFrame, VideoEncoder, VIDEO_TIME_BASE};
use anl_gpu::{borrow_texture, enumerate_outputs, CropRect, GpuContext, Nv12Converter};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::{
    CreateWaitableTimerExW, GetCurrentThread, SetThreadPriority, SetWaitableTimer, WaitForSingleObject,
    THREAD_PRIORITY_ABOVE_NORMAL,
};

/// The monitors in the order `CaptureMode::Monitor` numbers them.
pub fn displays() -> Vec<crate::Display> {
    enumerate_outputs()
        .unwrap_or_default()
        .into_iter()
        .map(|o| crate::Display {
            name: o.device_name.trim_start_matches("\\\\.\\").to_string(),
            width: o.width,
            height: o.height,
            vendor_id: o.vendor_id,
            gpu: o.adapter_name,
        })
        .collect()
}

/// Names of the graphics cards.
pub fn graphics_cards() -> Vec<String> {
    anl_gpu::enumerate_adapters()
        .map(|v| v.into_iter().map(|(_, name, _)| name).collect())
        .unwrap_or_default()
}

/// Lazily probe encoders for a specific GPU vendor only (never loads unused AMD/Intel/NV DLLs into RAM).
pub fn encoders_for_vendor(vendor_id: u32) -> &'static [EncoderChoice] {
    static NV: OnceLock<Vec<EncoderChoice>> = OnceLock::new();
    static AMD: OnceLock<Vec<EncoderChoice>> = OnceLock::new();
    static QSV: OnceLock<Vec<EncoderChoice>> = OnceLock::new();
    match anl_core::Backend::from_vendor_id(vendor_id) {
        Some(anl_core::Backend::Nvenc) => NV.get_or_init(|| probe_backend(anl_core::Backend::Nvenc)),
        Some(anl_core::Backend::Amf) => AMD.get_or_init(|| probe_backend(anl_core::Backend::Amf)),
        Some(anl_core::Backend::Qsv) => QSV.get_or_init(|| probe_backend(anl_core::Backend::Qsv)),
        _ => &[],
    }
}

/// Encoders that actually open on GPUs physically present in this machine (probed once, cached).
pub fn available_encoders() -> Vec<EncoderChoice> {
    let mut out = Vec::new();
    let mut seen_nv = false;
    let mut seen_amd = false;
    let mut seen_qsv = false;
    if let Ok(adapters) = anl_gpu::enumerate_adapters() {
        for (_, _, vid) in adapters {
            match anl_core::Backend::from_vendor_id(vid) {
                Some(anl_core::Backend::Nvenc) if !seen_nv => {
                    seen_nv = true;
                    out.extend_from_slice(encoders_for_vendor(vid));
                }
                Some(anl_core::Backend::Amf) if !seen_amd => {
                    seen_amd = true;
                    out.extend_from_slice(encoders_for_vendor(vid));
                }
                Some(anl_core::Backend::Qsv) if !seen_qsv => {
                    seen_qsv = true;
                    out.extend_from_slice(encoders_for_vendor(vid));
                }
                _ => {}
            }
        }
    }
    if out.is_empty() {
        out.extend_from_slice(&probe_backend(anl_core::Backend::Software));
    }
    out
}

// ─────────────────────────── Capture + Encode Thread ───────────────────────────

enum CaptureSource {
    Dxgi(DxgiCapture),
    Window(BorderlessWindowCapture),
    Synthetic(SyntheticCapture),
}

impl CaptureSource {
    fn size(&self) -> (u32, u32) {
        match self {
            CaptureSource::Dxgi(c) => (c.width, c.height),
            CaptureSource::Window(c) => (c.width, c.height),
            CaptureSource::Synthetic(c) => (c.width, c.height),
        }
    }
    fn has_frame(&self) -> bool {
        match self {
            CaptureSource::Dxgi(c) => c.has_frame,
            CaptureSource::Window(c) => c.has_frame,
            CaptureSource::Synthetic(c) => c.has_frame,
        }
    }
    fn poll(&mut self, timeout_ms: u32) -> Result<Poll> {
        match self {
            CaptureSource::Dxgi(c) => c.poll(timeout_ms),
            CaptureSource::Window(c) => c.poll(timeout_ms),
            CaptureSource::Synthetic(c) => c.poll(timeout_ms),
        }
    }
    fn reacquire(&mut self) -> Result<bool> {
        match self {
            CaptureSource::Dxgi(c) => c.reacquire(),
            CaptureSource::Window(_) => Err(Error::msg(tr(Text::WindowClosed))),
            CaptureSource::Synthetic(_) => Ok(true),
        }
    }
    fn prepare_frame(&mut self) -> (&windows::Win32::Graphics::Direct3D11::ID3D11Texture2D, bool) {
        match self {
            CaptureSource::Dxgi(c) => c.prepare_frame(),
            CaptureSource::Window(c) => c.prepare_frame(),
            CaptureSource::Synthetic(c) => c.prepare_frame(),
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn capture_thread(
    cfg: RecordConfig,
    audio_shared: Arc<AudioShared>,
    stop: Arc<AtomicBool>,
    pause_capture: Arc<AtomicBool>,
    force_idr: Arc<AtomicBool>,
    counters: Arc<SharedCounters>,
    pkt_tx: SyncSender<EncodedPacket>,
    init_tx: Sender<Result<(SessionInfo, StreamParams, Vec<AudioStreamParams>)>>,
) {
    let clock = Arc::new(MediaClock::default());
    let setup = || -> Result<(
        GpuContext,
        CaptureSource,
        Nv12Converter,
        VideoEncoder,
        Option<AudioSession>,
        Option<JoinHandle<()>>,
        SessionInfo,
        StreamParams,
        Vec<AudioStreamParams>,
    )> {
        let outputs = enumerate_outputs()?;
        if outputs.is_empty() {
            return Err(Error::msg(tr(Text::NoMonitor)));
        }

        let (mon_idx, crop_opt) = match &cfg.mode {
            CaptureMode::FullScreen { monitor } => (*monitor, None),
            CaptureMode::Region { monitor, x, y, width, height } => (
                *monitor,
                Some(CropRect {
                    left: *x,
                    top: *y,
                    right: *x + *width as i32,
                    bottom: *y + *height as i32,
                }),
            ),
            CaptureMode::Window { .. } => (0, None),
        };
        let out = outputs.get(mon_idx as usize).unwrap_or(&outputs[0]).clone();
        let gpu = GpuContext::new(out.adapter_index)?;
        // Automatic mode looks at how busy the machine is while the capture opens.
        let has_hw = !encoders_for_vendor(gpu.vendor_id).is_empty();
        let load_probe = (cfg.encoder_device == EncoderDevice::Auto && has_hw).then(|| {
            let card = anl_gpu::counter_tag(&gpu);
            std::thread::spawn(move || anl_gpu::system_load(card, Duration::from_millis(300)))
        });

        let cap = if cfg.synthetic {
            log::warn!("using SYNTHETIC test pattern instead of desktop capture");
            CaptureSource::Synthetic(SyntheticCapture::new(&gpu, out.width, out.height)?)
        } else {
            match &cfg.mode {
                CaptureMode::Window { hwnd, .. } => {
                    CaptureSource::Window(BorderlessWindowCapture::new(&gpu, *hwnd, cfg.capture_cursor)?)
                }
                CaptureMode::FullScreen { .. } | CaptureMode::Region { .. } => CaptureSource::Dxgi(DxgiCapture::new(
                    &gpu,
                    out.output_index,
                    out.left,
                    out.top,
                    cfg.capture_cursor,
                )?),
            }
        };

        let (src_w, src_h) = cap.size();
        let (pic_w, pic_h) = match crop_opt {
            Some(c) => ((c.right - c.left).max(64) as u32, (c.bottom - c.top).max(64) as u32),
            None => (src_w, src_h),
        };
        let (out_w, out_h) = cfg.profile.output_size(pic_w, pic_h);

        let choice = pick_encoder(
            encoders_for_vendor(gpu.vendor_id),
            gpu.vendor_id,
            cfg.codec,
            cfg.encoder_device,
            (out_w, out_h, cfg.fps),
            || load_probe.and_then(|j| j.join().ok()),
        )?;
        let rc = cfg.profile.rate_control(choice.codec, out_w, out_h, cfg.fps);
        let short_gop = cfg.replay_secs > 0 || cfg.fps > 60;
        let encoder = VideoEncoder::new(&gpu, choice, out_w, out_h, cfg.fps, rc, short_gop)?;
        let conv = Nv12Converter::new(&gpu, src_w, src_h, out_w, out_h, cfg.fps, crop_opt)?;

        let (audio_session, audio_params, synth_audio_join) = start_audio(&cfg, audio_shared, &clock, &stop, &pkt_tx);

        let info = SessionInfo {
            adapter: gpu.adapter_name.clone(),
            encoder: choice,
            width: out_w,
            height: out_h,
            fps: cfg.fps,
            audio_tracks: audio_params.len(),
        };
        let vparams = encoder.params.clone();
        Ok((gpu, cap, conv, encoder, audio_session, synth_audio_join, info, vparams, audio_params))
    };

    let (gpu, mut cap, mut conv, mut encoder, audio_session, synth_audio_join, info, vparams, aparams) = match setup() {
        Ok(v) => v,
        Err(e) => {
            let _ = init_tx.send(Err(e));
            return;
        }
    };
    let _ = init_tx.send(Ok((info, vparams, aparams)));

    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }

    let fail = |msg: String| {
        log::error!("capture stopped: {msg}");
        *counters.error.lock().unwrap() = Some(msg);
    };
    let timer = match PacingTimer::new() {
        Ok(t) => t,
        Err(e) => return fail(e.to_string()),
    };
    let fps = cfg.fps.max(1) as f64;
    let ticks_per_frame = (VIDEO_TIME_BASE as f64 / fps).round() as i64;
    let drop_threshold = Duration::from_secs_f64((3.0 / fps).max(0.035));
    let crop = match &cfg.mode {
        CaptureMode::Region { x, y, width, height, .. } => {
            Some(CropRect { left: *x, top: *y, right: *x + *width as i32, bottom: *y + *height as i32 })
        }
        _ => None,
    };
    let mut src_size = cap.size();
    let mut frame_idx: i64 = 0;
    let mut last_reacquire = Instant::now();
    // The last converted picture; sent again as is while nothing on screen changes.
    let mut picture: Option<HwFrame> = None;

    // Wait briefly for the first image so frame 0 isn't blank.
    let first = Instant::now();
    while !cap.has_frame() && first.elapsed() < Duration::from_millis(1200) && !stop.load(Ordering::Relaxed) {
        if let Ok(Poll::Lost) = cap.poll(50) {
            let _ = cap.reacquire();
        }
    }

    // From here on picture and sound are stamped by the same clock.
    while !stop.load(Ordering::Relaxed) {
        if pause_capture.load(Ordering::Relaxed) {
            clock.hold();
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        if clock.running_time().is_none() {
            clock.run();
            force_idr.store(true, Ordering::SeqCst);
        }

        // The high-resolution timer is accurate to ~0.5 ms, so no busy-waiting is needed.
        let target = Duration::from_secs_f64(frame_idx as f64 / fps);
        let now = clock.time();
        if target > now {
            timer.sleep(target - now);
        } else if now - target > drop_threshold {
            let skip = ((now - target).as_secs_f64() * fps).floor() as i64;
            if skip > 0 {
                frame_idx += skip;
                counters.dropped.fetch_add(skip as u64, Ordering::Relaxed);
            }
        }

        match cap.poll(0) {
            Ok(Poll::NewFrame) => {
                counters.captured.fetch_add(1, Ordering::Relaxed);
            }
            Ok(Poll::NoChange) => {}
            Ok(Poll::Lost) => {
                if last_reacquire.elapsed() > Duration::from_millis(150) {
                    last_reacquire = Instant::now();
                    if let Err(e) = cap.reacquire() {
                        fail(e.to_string());
                        break;
                    }
                }
            }
            Err(e) => {
                fail(fill(Text::PictureLost, &[&e]));
                break;
            }
        }

        if cap.size() != src_size {
            // The game switched resolution or the window was resized: keep recording and
            // fit the new picture into the size the file was started with.
            src_size = cap.size();
            let (w, h) = src_size;
            let still_inside = crop.filter(|c| c.right <= w as i32 && c.bottom <= h as i32);
            match Nv12Converter::new(&gpu, w, h, encoder.width, encoder.height, cfg.fps, still_inside) {
                Ok(c) => {
                    conv = c;
                    picture = None;
                }
                Err(e) => {
                    fail(fill(Text::ResizeFailed, &[&e]));
                    break;
                }
            }
        }

        let (src_tex, frame_changed) = cap.prepare_frame();
        if frame_changed || picture.is_none() {
            let frame = match encoder.alloc_frame() {
                Ok(f) => f,
                Err(e) => {
                    fail(fill(Text::GpuMemory, &[&e]));
                    break;
                }
            };
            let ptr = frame.texture_ptr();
            let Some(dst_tex) = (unsafe { borrow_texture(&ptr) }) else {
                fail(tr(Text::SurfaceLost).into());
                break;
            };
            if let Err(e) = conv.convert(src_tex, dst_tex, frame.slice()) {
                fail(fill(Text::ConvertFailed, &[&e]));
                break;
            }
            picture = Some(frame);
        }
        let Some(hw_frame) = picture.as_ref() else { break };
        // No per-frame Flush(): encoder and converter share one device, so the GPU queue keeps order.
        let idr = force_idr.swap(false, Ordering::AcqRel);
        let pts_90k = frame_idx * ticks_per_frame;
        if let Err(e) = encoder.encode(hw_frame, pts_90k, idr, &mut |pkt| {
            let _ = pkt_tx.send(pkt);
        }) {
            fail(fill(Text::EncodeFailed, &[&e]));
            break;
        }
        counters.encoded.fetch_add(1, Ordering::Relaxed);
        frame_idx += 1;
    }

    let _ = encoder.flush(&mut |pkt| {
        let _ = pkt_tx.send(pkt);
    });
    // The synthetic source watches `stop`; make sure it ends when capture failed by itself.
    stop.store(true, Ordering::SeqCst);
    if let Some(a) = audio_session {
        a.stop();
    }
    if let Some(j) = synth_audio_join {
        let _ = j.join();
    }
}

struct PacingTimer(HANDLE);
impl PacingTimer {
    fn new() -> Result<Self> {
        const HIGH_RESOLUTION: u32 = 0x2;
        const TIMER_ALL_ACCESS: u32 = 0x1F0003;
        let h = unsafe {
            CreateWaitableTimerExW(None, PCWSTR::null(), HIGH_RESOLUTION, TIMER_ALL_ACCESS)
                .or_else(|_| CreateWaitableTimerExW(None, PCWSTR::null(), 0, TIMER_ALL_ACCESS))
        }
        .map_err(|e| Error::Win(format!("CreateWaitableTimerExW: {e}")))?;
        Ok(Self(h))
    }
    fn sleep(&self, d: Duration) {
        let due = -((d.as_nanos() / 100) as i64).max(1);
        unsafe {
            if SetWaitableTimer(self.0, &due, 0, None, None, false).is_ok() {
                WaitForSingleObject(self.0, 1000);
            }
        }
    }
}
impl Drop for PacingTimer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub(crate) fn timestamp_sec() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
    )
}

pub(crate) fn timestamp_ms() -> String {
    let t = unsafe { GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}_{:03}",
        t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds
    )
}
