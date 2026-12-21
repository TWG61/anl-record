//! WASAPI endpoint capture that survives unplugged, switched and busy devices.

use crate::fifo::Health;
use crate::{device_id, StereoResampler};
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
