//! WASAPI endpoint capture that survives unplugged, switched and busy devices.

use crate::{device_id, StereoResampler};
use anl_encode::OPUS_FRAME_SAMPLES;
use std::collections::VecDeque;
use std::time::{Duration, Instant};
use windows::core::{GUID, PCWSTR};
use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::{CoCreateInstance, CoTaskMemFree, CLSCTX_ALL};

type WinResult<T> = windows::core::Result<T>;

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const SUBTYPE_IEEE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// How often the wanted endpoint is compared with the opened one.
const DEVICE_CHECK: Duration = Duration::from_millis(1000);
const REOPEN_DELAY: Duration = Duration::from_millis(250);
/// Half a second, so a busy CPU (a loading game) cannot overrun the capture buffer.
const BUFFER_100NS: i64 = 5_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Health {
    Ok = 0,
    /// The chosen device is not plugged in, the Windows default is used instead.
    Fallback = 1,
    NoDevice = 2,
    Failed = 3,
    /// Blocked by the Windows privacy settings.
    Blocked = 4,
}

impl Health {
    pub fn from_code(c: u8) -> Self {
        match c {
            1 => Self::Fallback,
            2 => Self::NoDevice,
            3 => Self::Failed,
            4 => Self::Blocked,
            _ => Self::Ok,
        }
    }

    pub fn system_text(self) -> Option<&'static str> {
        match self {
            Self::Ok => None,
            Self::Fallback => {
                Some("Seçtiğiniz hoparlör/kulaklık bağlı değil. Ses, Windows'un varsayılan çıkışından kaydediliyor.")
            }
            Self::NoDevice => Some("Bağlı hoparlör ya da kulaklık yok. Bilgisayar sesi kaydedilemiyor."),
            Self::Failed | Self::Blocked => {
                Some("Bilgisayar sesi açılamadı. Başka bir program ses aygıtını tek başına kullanıyor olabilir.")
            }
        }
    }

    pub fn mic_text(self) -> Option<&'static str> {
        match self {
            Self::Ok => None,
            Self::Fallback => Some("Seçtiğiniz mikrofon bağlı değil. Varsayılan mikrofon kullanılıyor."),
            Self::NoDevice => Some("Bağlı mikrofon yok. Sesin kaydedilmeyecek."),
            Self::Failed => Some("Mikrofon açılamadı. Başka bir program onu tek başına kullanıyor olabilir."),
            Self::Blocked => {
                Some("Windows mikrofona izin vermiyor. Ayarlar > Gizlilik > Mikrofon bölümünden masaüstü uygulamalarına izin ver.")
            }
        }
    }
}

#[derive(Clone, Copy)]
enum SampleFmt {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}

struct Stream {
    client: IAudioClient,
    capture: IAudioCaptureClient,
    channels: usize,
    fmt: SampleFmt,
    resampler: StereoResampler,
}

impl Stream {
    fn open(dev: &IMMDevice, loopback: bool) -> WinResult<Self> {
        unsafe {
            let client: IAudioClient = dev.Activate(CLSCTX_ALL, None)?;
            let mix_ptr = client.GetMixFormat()?;
            let sample_rate = (*mix_ptr).nSamplesPerSec;
            let channels = (*mix_ptr).nChannels.max(1) as usize;
            let fmt = parse_sample_fmt(mix_ptr);
            let flags = if loopback { AUDCLNT_STREAMFLAGS_LOOPBACK } else { 0 };
            let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, BUFFER_100NS, 0, mix_ptr, None);
            CoTaskMemFree(Some(mix_ptr as _));
            init?;
            let capture: IAudioCaptureClient = client.GetService()?;
            client.Start()?;
            Ok(Self { client, capture, channels, fmt, resampler: StereoResampler::new(sample_rate) })
        }
    }

    /// Append everything queued as 48 kHz stereo. An error means the stream is gone.
    fn drain(&mut self, raw: &mut Vec<f32>, out: &mut Vec<f32>) -> WinResult<()> {
        raw.clear();
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let (mut frames, mut flags) = (0u32, 0u32);
                self.capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let n = frames as usize;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 || data.is_null() {
                    raw.resize(raw.len() + n * 2, 0.0);
                } else {
                    convert_to_stereo(data, n, self.channels, self.fmt, raw);
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        if !raw.is_empty() {
            self.resampler.push(raw, out);
        }
        Ok(())
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        unsafe {
            let _ = self.client.Stop();
        }
    }
}

/// A capture stream that follows its endpoint: the chosen device while it is
/// plugged in, the Windows default otherwise, reopened whenever either changes.
pub(crate) struct LiveCapture {
    loopback: bool,
    preferred: Option<String>,
    enumerator: Option<IMMDeviceEnumerator>,
    stream: Option<(String, Stream)>,
    next_check: Instant,
    health: Health,
    raw: Vec<f32>,
}

impl LiveCapture {
    pub fn new(loopback: bool, preferred: Option<String>) -> Self {
        Self {
            loopback,
            preferred,
            enumerator: None,
            stream: None,
            next_check: Instant::now(),
            health: Health::Ok,
            raw: Vec::new(),
        }
    }

    pub fn health(&self) -> Health {
        self.health
    }

    /// Release the device (the microphone-in-use indicator goes away with it).
    pub fn close(&mut self) {
        self.stream = None;
        self.next_check = Instant::now();
    }

    /// Append queued audio to `out`, reopening the device first if needed.
    pub fn drain(&mut self, out: &mut Vec<f32>) {
        if Instant::now() >= self.next_check {
            self.next_check = Instant::now() + DEVICE_CHECK;
            self.follow_endpoint();
        }
        if let Some((id, s)) = &mut self.stream {
            if let Err(e) = s.drain(&mut self.raw, out) {
                log::warn!("audio device lost ({id}): {e}");
                self.stream = None;
                self.next_check = Instant::now() + REOPEN_DELAY;
            }
        }
    }

    fn follow_endpoint(&mut self) {
        if self.enumerator.is_none() {
            self.enumerator = unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }.ok();
        }
        let Some(en) = &self.enumerator else {
            self.health = Health::Failed;
            return;
        };
        let Some((dev, id, fell_back)) = resolve_endpoint(en, self.loopback, self.preferred.as_deref()) else {
            self.stream = None;
            self.health = Health::NoDevice;
            return;
        };
        let already_open = matches!(&self.stream, Some((open, _)) if *open == id);
        if !already_open {
            self.stream = None;
            match Stream::open(&dev, self.loopback) {
                Ok(s) => {
                    log::info!("audio device opened (loopback={}): {id}", self.loopback);
                    self.stream = Some((id, s));
                }
                Err(e) => {
                    log::warn!("audio device could not be opened ({id}): {e}");
                    self.health = if e.code() == E_ACCESSDENIED { Health::Blocked } else { Health::Failed };
                    return;
                }
            }
        }
        self.health = if fell_back { Health::Fallback } else { Health::Ok };
    }
}

/// The preferred endpoint if it is plugged in, else the default one (flag = fell back).
fn resolve_endpoint(
    en: &IMMDeviceEnumerator,
    loopback: bool,
    preferred: Option<&str>,
) -> Option<(IMMDevice, String, bool)> {
    unsafe {
        if let Some(id) = preferred {
            let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
            if let Ok(dev) = en.GetDevice(PCWSTR(wide.as_ptr())) {
                // GetDevice also succeeds for unplugged devices, so the state decides.
                if dev.GetState().is_ok_and(|s| s == DEVICE_STATE_ACTIVE) {
                    return Some((dev, id.to_string(), false));
                }
            }
        }
        let flow = if loopback { eRender } else { eCapture };
        let dev = en.GetDefaultAudioEndpoint(flow, eConsole).ok()?;
        let id = device_id(&dev)?;
        Some((dev, id, preferred.is_some()))
    }
}

unsafe fn parse_sample_fmt(wf: *const WAVEFORMATEX) -> SampleFmt {
    let tag = (*wf).wFormatTag;
    let bits = (*wf).wBitsPerSample;
    let pcm = match bits {
        32 => SampleFmt::Pcm32,
        24 => SampleFmt::Pcm24,
        _ => SampleFmt::Pcm16,
    };
    match tag {
        WAVE_FORMAT_IEEE_FLOAT => SampleFmt::Float32,
        WAVE_FORMAT_PCM => pcm,
        WAVE_FORMAT_EXTENSIBLE => {
            let sub = std::ptr::addr_of!((*(wf as *const WAVEFORMATEXTENSIBLE)).SubFormat).read_unaligned();
            if sub == SUBTYPE_PCM {
                pcm
            } else {
                debug_assert!(sub == SUBTYPE_IEEE_FLOAT);
                SampleFmt::Float32
            }
        }
        _ => SampleFmt::Float32,
    }
}

unsafe fn convert_to_stereo(ptr: *const u8, frames: usize, ch: usize, fmt: SampleFmt, out: &mut Vec<f32>) {
    out.reserve(frames * 2);
    let read = |i: usize| -> f32 {
        match fmt {
            SampleFmt::Float32 => (ptr as *const f32).add(i).read_unaligned(),
            SampleFmt::Pcm16 => (ptr as *const i16).add(i).read_unaligned() as f32 / 32768.0,
            SampleFmt::Pcm24 => {
                let p = ptr.add(i * 3);
                let v = i32::from_le_bytes([0, *p, *p.add(1), *p.add(2)]);
                v as f32 / 2_147_483_648.0
            }
            SampleFmt::Pcm32 => (ptr as *const i32).add(i).read_unaligned() as f32 / 2_147_483_648.0,
        }
    };
    for f in 0..frames {
        let b = f * ch;
        let (l, r) = match ch {
            1 => (read(b), read(b)),
            2 => (read(b), read(b + 1)),
            3 => (read(b) + read(b + 2) * 0.707, read(b + 1) + read(b + 2) * 0.707),
            // Quad: front + rear.
            4 | 5 => (read(b) + read(b + 2) * 0.5, read(b + 1) + read(b + 3) * 0.5),
            // 5.1 / 7.1: front + centre + the last pair of surrounds, or game effects go missing.
            _ => {
                let c = read(b + 2) * 0.707;
                let (mut l, mut r) = (read(b) + c, read(b + 1) + c);
                let mut k = 4;
                while k + 1 < ch.min(8) {
                    l += read(b + k) * 0.5;
                    r += read(b + k + 1) * 0.5;
                    k += 2;
                }
                (l, r)
            }
        };
        out.push(l.clamp(-1.0, 1.0));
        out.push(r.clamp(-1.0, 1.0));
    }
}

const BLOCK: usize = OPUS_FRAME_SAMPLES * 2;
/// Audio kept in hand so an uneven delivery never tears a hole into the sound.
pub(crate) const RESERVE_FRAMES: usize = OPUS_FRAME_SAMPLES;

/// Turns uneven device deliveries into steady 20 ms blocks.
///
/// One block is held in reserve. Slow drift between the sound card clock and the
/// system clock is absorbed by stretching a block by two samples (inaudible).
pub(crate) struct JitterFifo {
    buf: VecDeque<f32>,
    primed: bool,
    level: f32,
}

impl JitterFifo {
    pub fn new() -> Self {
        Self { buf: VecDeque::with_capacity(BLOCK * 6), primed: false, level: RESERVE_FRAMES as f32 }
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.buf.extend(samples);
    }

    /// Forget everything but the reserve (used while recording is paused).
    pub fn keep_reserve(&mut self) {
        let max = RESERVE_FRAMES * 2 + BLOCK;
        if self.buf.len() > max {
            let n = self.buf.len() - max;
            self.buf.drain(..n);
        }
    }

    /// Fill one 20 ms block. Returns false if there was nothing but silence to give.
    pub fn pop(&mut self, dst: &mut [f32]) -> bool {
        debug_assert_eq!(dst.len(), BLOCK);
        if !self.primed {
            if self.buf.len() < BLOCK + RESERVE_FRAMES * 2 {
                dst.fill(0.0);
                return false;
            }
            self.primed = true;
            self.level = RESERVE_FRAMES as f32;
        }
        let have = self.buf.len() / 2;
        if have < OPUS_FRAME_SAMPLES + 2 {
            // The source went quiet (or is late): play what is left, then refill the reserve.
            dst.fill(0.0);
            for (d, s) in dst.iter_mut().zip(self.buf.drain(..)) {
                *d = s;
            }
            self.primed = false;
            return have > 0;
        }
        let take = if self.level < RESERVE_FRAMES as f32 * 0.5 {
            OPUS_FRAME_SAMPLES - 2
        } else if self.level > RESERVE_FRAMES as f32 * 1.8 {
            OPUS_FRAME_SAMPLES + 2
        } else {
            OPUS_FRAME_SAMPLES
        };
        if take == OPUS_FRAME_SAMPLES {
            for (d, s) in dst.iter_mut().zip(self.buf.iter()) {
                *d = *s;
            }
        } else {
            let step = (take - 1) as f32 / (OPUS_FRAME_SAMPLES - 1) as f32;
            for i in 0..OPUS_FRAME_SAMPLES {
                let x = i as f32 * step;
                let k = (x as usize).min(take - 2);
                let t = x - k as f32;
                for c in 0..2 {
                    let a = self.buf[k * 2 + c];
                    let b = self.buf[(k + 1) * 2 + c];
                    dst[i * 2 + c] = a + (b - a) * t;
                }
            }
        }
        self.buf.drain(..take * 2);
        let left = self.buf.len() / 2;
        self.level += (left as f32 - self.level) * 0.05;
        if left > RESERVE_FRAMES * 6 {
            // Far behind (the thread was starved): jump back to live.
            let n = (left - RESERVE_FRAMES) * 2;
            self.buf.drain(..n);
            self.level = RESERVE_FRAMES as f32;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(frames: usize, from: usize) -> Vec<f32> {
        (from..from + frames)
            .flat_map(|i| {
                let s = ((i as f64 * 440.0 * std::f64::consts::TAU / 48000.0).sin() * 0.5) as f32;
                [s, s]
            })
            .collect()
    }

    /// Run `secs` of audio through the FIFO with uneven deliveries from a device whose
    /// clock is off by `ppm`, and return the largest jump between neighbouring samples.
    fn largest_step(secs: usize, ppm: f64) -> f32 {
        let mut f = JitterFifo::new();
        let (mut fed, mut prev, mut worst, mut started) = (0usize, 0.0f32, 0.0f32, false);
        let mut out = [0.0f32; BLOCK];
        for blk in 0..secs * 50 {
            // Device time seen at this pop wobbles by up to 10 ms.
            let wobble = [0usize, 480, 240, 480, 0][blk % 5];
            let due = ((blk + 3) as f64 * 960.0 * (1.0 + ppm / 1e6)) as usize - wobble;
            if due > fed {
                f.push(&tone(due - fed, fed));
                fed = due;
            }
            let real = f.pop(&mut out);
            for s in out.chunks_exact(2) {
                if started {
                    worst = worst.max((s[0] - prev).abs());
                }
                prev = s[0];
            }
            started |= real;
        }
        worst
    }

    #[test]
    fn uneven_delivery_and_clock_drift_stay_seamless() {
        // A 440 Hz tone at half scale never moves more than ~0.029 per sample.
        for ppm in [0.0, 200.0, -200.0] {
            let s = largest_step(120, ppm);
            assert!(s < 0.035, "step {s} at {ppm} ppm");
        }
    }

    #[test]
    fn silence_then_sound_recovers() {
        let mut f = JitterFifo::new();
        let mut out = [1.0f32; BLOCK];
        assert!(!f.pop(&mut out));
        assert!(out.iter().all(|s| *s == 0.0));
        f.push(&tone(960 * 3, 0));
        assert!(f.pop(&mut out));
        assert!(out.iter().any(|s| s.abs() > 0.4));
    }
}
