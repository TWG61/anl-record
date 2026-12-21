//! Linux: pictures from the X server or the desktop's screen sharing, converted on the
//! processor and encoded on the graphics card (NVENC, VA-API) or the processor (OpenH264).

use crate::{start_audio, SessionInfo, SharedCounters};
use anl_audio::AudioShared;
use anl_capture::{Poll, ScreenSource};
use anl_core::i18n::{fill, tr, Text};
use anl_core::{
    AudioStreamParams, Backend, CpuFrame, EncodedPacket, EncoderDevice, Error, MediaClock, PixelLayout, RecordConfig,
    Result, StreamParams,
};
use anl_encode::{pick_encoder, probe_backend, vaapi_vendor, EncoderChoice, VideoEncoder, VIDEO_TIME_BASE};
use anl_gpu::{cards, system_load, Card};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, SyncSender};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const NVIDIA: u32 = 0x10DE;

/// Encoders of the cards from `vendor_id`, probed once and only when asked.
pub fn encoders_for_vendor(vendor_id: u32) -> &'static [EncoderChoice] {
    static NV: OnceLock<Vec<EncoderChoice>> = OnceLock::new();
    static VA: OnceLock<Vec<EncoderChoice>> = OnceLock::new();
    match Backend::from_vendor_id(vendor_id) {
        Some(Backend::Nvenc) => NV.get_or_init(|| probe_backend(Backend::Nvenc)),
        // VA-API opens one card: only that card's maker has these encoders.
        Some(Backend::Vaapi) if vaapi_vendor() == vendor_id => VA.get_or_init(|| probe_backend(Backend::Vaapi)),
        _ => &[],
    }
}

/// Encoders that open on the cards in this machine; the processor's if there are none.
pub fn available_encoders() -> Vec<EncoderChoice> {
    let mut out: Vec<EncoderChoice> = Vec::new();
    for c in cards() {
        for e in encoders_for_vendor(c.vendor_id) {
            if !out.contains(e) {
                out.push(*e);
            }
        }
    }
    if out.is_empty() {
        out.extend(probe_backend(Backend::Software));
    }
    out
}

/// The monitors in the order `CaptureMode::Monitor` numbers them. Without an X server
/// (Wayland only) the connected outputs from /sys, which the screen-sharing dialog offers.
pub fn displays() -> Vec<crate::Display> {
    let (vendor_id, gpu) = encoding_card().map(|c| (c.vendor_id, c.name)).unwrap_or_else(|| (0, cpu_name()));
    let shown = |name: String, width: u32, height: u32| crate::Display { name, width, height, vendor_id, gpu: gpu.clone() };
    let x: Vec<crate::Display> = anl_capture::monitors().into_iter().map(|m| shown(m.name, m.width, m.height)).collect();
    if !x.is_empty() {
        return x;
    }
    let mut outs = connected_outputs(std::path::Path::new("/sys/class/drm"));
    if outs.is_empty() {
        outs.push(("Screen".into(), 1920, 1080));
    }
    outs.into_iter().map(|(n, w, h)| shown(n, w, h)).collect()
}

/// `(name, width, height)` of every connected output, built-in panels first.
fn connected_outputs(drm: &std::path::Path) -> Vec<(String, u32, u32)> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(drm) else { return out };
    let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    for n in names {
        // card0-eDP-1 -> eDP-1
        let Some((_, connector)) = n.split_once('-').filter(|(card, _)| card.starts_with("card")) else { continue };
        let dir = drm.join(&n);
        if std::fs::read_to_string(dir.join("status")).map(|s| s.trim() != "connected").unwrap_or(true) {
            continue;
        }
        let mode = std::fs::read_to_string(dir.join("modes")).unwrap_or_default();
        let Some((w, h)) = mode.lines().next().and_then(|m| m.split_once('x')) else { continue };
        let h: String = h.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let (Ok(w), Ok(h)) = (w.parse(), h.parse()) {
            out.push((connector.to_string(), w, h));
        }
    }
    out.sort_by_key(|(n, _, _)| !(n.starts_with("eDP") || n.starts_with("LVDS") || n.starts_with("DSI")));
    out
}

/// Names of the graphics cards.
pub fn graphics_cards() -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for c in cards() {
        if !names.contains(&c.name) {
            names.push(c.name);
        }
    }
    names
}

fn boot_vga(c: &Card) -> bool {
    std::fs::read_to_string(c.sysfs.join("boot_vga")).is_ok_and(|s| s.trim() == "1")
}

/// The card that encodes: the one showing the desktop if it can (like Windows, which uses
/// the monitor's card), else any card with an encoder.
fn encoding_card() -> Option<Card> {
    let all = cards();
    let usable = |c: &&Card| !encoders_for_vendor(c.vendor_id).is_empty();
    all.iter()
        .filter(usable)
        .find(|c| boot_vga(c))
        .or_else(|| all.iter().filter(usable).find(|c| c.vendor_id == NVIDIA))
        .or_else(|| all.iter().find(usable))
        .cloned()
}

/// The processor's name, e.g. "AMD Ryzen 5 7535HS with Radeon Graphics".
fn cpu_name() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_string())
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "CPU".into())
}

// ─────────────────────────── Sources ───────────────────────────

/// Moving bars for tests on machines without a screen.
struct TestPattern {
    data: Vec<u8>,
    width: u32,
    height: u32,
    n: u32,
}

impl TestPattern {
    fn new(width: u32, height: u32) -> Self {
        Self { data: vec![0; (width * height * 4) as usize], width, height, n: 0 }
    }

    fn draw(&mut self) {
        const BARS: [[u8; 3]; 8] =
            [[255, 255, 255], [0, 255, 255], [255, 255, 0], [0, 255, 0], [255, 0, 255], [0, 0, 255], [255, 0, 0], [0, 0, 0]];
        let (w, h) = (self.width as usize, self.height as usize);
        let shift = (self.n as usize * 4) % w.max(1);
        for y in 0..h {
            let row = &mut self.data[y * w * 4..(y + 1) * w * 4];
            for x in 0..w {
                let [r, g, b] = BARS[((x + shift) % w) * 8 / w];
                row[x * 4..x * 4 + 4].copy_from_slice(&[b, g, r, 255]);
            }
        }
        self.n = self.n.wrapping_add(1);
    }
}

enum Source {
    Screen(ScreenSource),
    Test(TestPattern),
}

impl Source {
    fn size(&self) -> (u32, u32) {
        match self {
            Source::Screen(s) => s.size(),
            Source::Test(t) => (t.width, t.height),
        }
    }

    fn poll(&mut self, timeout_ms: u32) -> Result<Poll> {
        match self {
            Source::Screen(s) => s.poll(timeout_ms),
            Source::Test(t) => {
                t.draw();
                Ok(Poll::NewFrame)
            }
        }
    }

    fn frame(&self) -> Option<CpuFrame<'_>> {
        match self {
            Source::Screen(s) => s.frame(),
            Source::Test(t) => Some(CpuFrame {
                data: &t.data,
                stride: t.width as usize * 4,
                width: t.width,
                height: t.height,
                layout: PixelLayout::Bgrx,
            }),
        }
    }
}

// ─────────────────────────── Capture + Encode Thread ───────────────────────────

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
        Source,
        VideoEncoder,
        Option<anl_audio::AudioSession>,
        Option<std::thread::JoinHandle<()>>,
        SessionInfo,
        StreamParams,
        Vec<AudioStreamParams>,
    )> {
        let card = encoding_card();
        let vendor = card.as_ref().map_or(0, |c| c.vendor_id);
        let hw = encoders_for_vendor(vendor);
        // Automatic mode looks at how busy the machine is while the capture opens.
        let load_probe = (cfg.encoder_device == EncoderDevice::Auto && !hw.is_empty()).then(|| {
            let c = card.clone();
            std::thread::spawn(move || system_load(c, Duration::from_millis(300)))
        });

        let src = if cfg.synthetic {
            log::warn!("using a SYNTHETIC test pattern instead of the screen");
            let m = anl_capture::monitors();
            let (w, h) = m.first().map_or((1280, 720), |m| (m.width, m.height));
            Source::Test(TestPattern::new(w & !1, h & !1))
        } else {
            Source::Screen(ScreenSource::open(&cfg.mode, cfg.capture_cursor, cfg.fps)?)
        };
        let (pic_w, pic_h) = src.size();
        if pic_w < 2 || pic_h < 2 {
            return Err(Error::msg(tr(Text::NoMonitor)));
        }
        let (out_w, out_h) = cfg.profile.output_size(pic_w, pic_h);

        let choice = pick_encoder(hw, vendor, cfg.codec, cfg.encoder_device, (out_w, out_h, cfg.fps), || {
            load_probe.and_then(|j| j.join().ok())
        })?;
        let rc = cfg.profile.rate_control(choice.codec, out_w, out_h, cfg.fps);
        let short_gop = cfg.replay_secs > 0 || cfg.fps > 60;
        let encoder = VideoEncoder::new(choice, out_w, out_h, cfg.fps, rc, short_gop)?;
        let (audio_session, audio_params, synth_audio_join) = start_audio(&cfg, audio_shared, &clock, &stop, &pkt_tx);

        let adapter = match (choice.backend, &card) {
            (Backend::Software, _) | (_, None) => cpu_name(),
            (_, Some(c)) => c.name.clone(),
        };
        if let Source::Screen(s) = &src {
            log::info!("capture: {} {}x{} -> {}x{} @ {} fps with {}", s.kind(), pic_w, pic_h, out_w, out_h, cfg.fps, choice.name);
        }
        let info = SessionInfo {
            adapter,
            encoder: choice,
            width: out_w,
            height: out_h,
            fps: cfg.fps,
            audio_tracks: audio_params.len(),
        };
        let vparams = encoder.params.clone();
        Ok((src, encoder, audio_session, synth_audio_join, info, vparams, audio_params))
    };

    let (mut src, mut encoder, audio_session, synth_audio_join, info, vparams, aparams) = match setup() {
        Ok(v) => v,
        Err(e) => {
            let _ = init_tx.send(Err(e));
            return;
        }
    };
    let _ = init_tx.send(Ok((info, vparams, aparams)));

    let fail = |msg: String| {
        log::error!("capture stopped: {msg}");
        *counters.error.lock().unwrap() = Some(msg);
    };
    let fps = cfg.fps.max(1) as f64;
    let ticks_per_frame = (VIDEO_TIME_BASE as f64 / fps).round() as i64;
    let drop_threshold = Duration::from_secs_f64((3.0 / fps).max(0.035));
    let mut frame_idx: i64 = 0;
    let mut have_picture = false;

    // Wait briefly for the first image so frame 0 isn't blank.
    let first = Instant::now();
    while !have_picture && first.elapsed() < Duration::from_millis(1200) && !stop.load(Ordering::Relaxed) {
        match src.poll(50) {
            Ok(Poll::NewFrame) => {
                if let Some(f) = src.frame() {
                    have_picture = encoder.convert(&f).is_ok();
                }
            }
            Ok(_) => std::thread::sleep(Duration::from_millis(5)),
            Err(e) => {
                fail(fill(Text::PictureLost, &[&e]));
                break;
            }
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

        // Linux sleeps are accurate to well under a millisecond.
        let target = Duration::from_secs_f64(frame_idx as f64 / fps);
        let now = clock.time();
        if target > now {
            std::thread::sleep(target - now);
        } else if now - target > drop_threshold {
            let skip = ((now - target).as_secs_f64() * fps).floor() as i64;
            if skip > 0 {
                frame_idx += skip;
                counters.dropped.fetch_add(skip as u64, Ordering::Relaxed);
            }
        }

        match src.poll(0) {
            Ok(Poll::NewFrame) => {
                counters.captured.fetch_add(1, Ordering::Relaxed);
                // A picture of a new size (game resolution change, resized window) is fitted
                // into the size the file was started with.
                if let Some(f) = src.frame() {
                    if let Err(e) = encoder.convert(&f) {
                        fail(fill(Text::ConvertFailed, &[&e]));
                        break;
                    }
                    have_picture = true;
                }
            }
            Ok(Poll::NoChange) => {}
            Ok(Poll::Lost) => {
                fail(tr(Text::ShareRefused).into());
                break;
            }
            Err(e) => {
                fail(fill(Text::PictureLost, &[&e]));
                break;
            }
        }
        if !have_picture {
            frame_idx += 1;
            continue;
        }
        let idr = force_idr.swap(false, Ordering::AcqRel);
        let pts_90k = frame_idx * ticks_per_frame;
        if let Err(e) = encoder.encode(pts_90k, idr, &mut |pkt| {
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
    // The synthetic sound watches `stop`; make sure it ends when capture failed by itself.
    stop.store(true, Ordering::SeqCst);
    if let Some(a) = audio_session {
        a.stop();
    }
    if let Some(j) = synth_audio_join {
        let _ = j.join();
    }
    drop(src);
}

fn local_now() -> (libc::tm, u32) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = now.as_secs() as libc::time_t;
    // SAFETY: localtime_r only writes into `tm`.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&secs, &mut tm) };
    (tm, now.subsec_millis())
}

pub(crate) fn timestamp_sec() -> String {
    let (t, _) = local_now();
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec
    )
}

pub(crate) fn timestamp_ms() -> String {
    let (t, ms) = local_now();
    format!(
        "{:04}-{:02}-{:02}_{:02}-{:02}-{:02}_{:03}",
        t.tm_year + 1900,
        t.tm_mon + 1,
        t.tm_mday,
        t.tm_hour,
        t.tm_min,
        t.tm_sec,
        ms
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_look_like_on_windows() {
        let s = timestamp_sec();
        assert_eq!(s.len(), 19, "{s}");
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[10..11], "_");
        assert_eq!(timestamp_ms().len(), 23);
    }

    #[test]
    fn connected_outputs_come_from_sys() {
        let dir = std::env::temp_dir().join(format!("anl-drm-{}", std::process::id()));
        let out = |name: &str, status: &str, modes: &str| {
            let d = dir.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("status"), status).unwrap();
            std::fs::write(d.join("modes"), modes).unwrap();
        };
        out("card1-HDMI-A-1", "connected\n", "2560x1440\n1920x1080\n");
        out("card1-DP-1", "disconnected\n", "");
        out("card0-eDP-1", "connected\n", "1920x1200i\n");
        std::fs::create_dir_all(dir.join("renderD128")).unwrap();
        let got = connected_outputs(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, vec![("eDP-1".to_string(), 1920, 1200), ("HDMI-A-1".to_string(), 2560, 1440)]);
    }

    #[test]
    fn test_pattern_fills_the_picture() {
        let mut t = TestPattern::new(64, 8);
        t.draw();
        assert_eq!(&t.data[0..4], &[255, 255, 255, 255]);
        assert_eq!(&t.data[63 * 4..64 * 4], &[0, 0, 0, 255]);
    }
}
