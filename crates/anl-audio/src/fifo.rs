//! What every platform's capture shares: steady 20 ms blocks out of uneven device
//! deliveries, and the device state shown to the user as a warning.

use anl_core::i18n::{tr, Text};
use anl_encode::OPUS_FRAME_SAMPLES;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Health {
    Ok = 0,
    /// The chosen device is not plugged in, the system default is used instead.
    Fallback = 1,
    NoDevice = 2,
    Failed = 3,
    /// Blocked by the Windows privacy settings.
    #[cfg_attr(not(windows), allow(dead_code))]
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
            Self::Fallback => Some(tr(Text::SpeakerFallback)),
            Self::NoDevice => Some(tr(Text::SpeakerNone)),
            Self::Failed | Self::Blocked => Some(tr(Text::SpeakerFailed)),
        }
    }

    pub fn mic_text(self) -> Option<&'static str> {
        match self {
            Self::Ok => None,
            Self::Fallback => Some(tr(Text::MicFallback)),
            Self::NoDevice => Some(tr(Text::MicNone)),
            Self::Failed => Some(tr(Text::MicFailed)),
            Self::Blocked => Some(tr(Text::MicBlocked)),
        }
    }
}

const BLOCK: usize = OPUS_FRAME_SAMPLES * 2;
/// Audio kept in hand so an uneven delivery never tears a hole into the sound. The Linux
/// sound server hands sound over in bigger pieces (PipeWire: about 21 ms) than Windows (10 ms).
#[cfg(windows)]
pub(crate) const RESERVE_FRAMES: usize = OPUS_FRAME_SAMPLES;
#[cfg(not(windows))]
pub(crate) const RESERVE_FRAMES: usize = OPUS_FRAME_SAMPLES * 2;

/// Turns uneven device deliveries into steady 20 ms blocks.
///
/// One block is held in reserve. Slow drift between the sound card clock and the
/// system clock is absorbed by stretching a block by two samples (inaudible).
pub(crate) struct JitterFifo {
    buf: VecDeque<f32>,
    primed: bool,
    level: f32,
    reserve: usize,
}

impl JitterFifo {
    pub fn new() -> Self {
        Self::with_reserve(RESERVE_FRAMES)
    }

    pub fn with_reserve(reserve: usize) -> Self {
        Self { buf: VecDeque::with_capacity(BLOCK * 6), primed: false, level: reserve as f32, reserve }
    }

    pub fn push(&mut self, samples: &[f32]) {
        self.buf.extend(samples);
    }

    /// Forget everything but the reserve (used while recording is paused).
    pub fn keep_reserve(&mut self) {
        let max = self.reserve * 2 + BLOCK;
        if self.buf.len() > max {
            let n = self.buf.len() - max;
            self.buf.drain(..n);
        }
    }

    /// Fill one 20 ms block. Returns false if there was nothing but silence to give.
    pub fn pop(&mut self, dst: &mut [f32]) -> bool {
        debug_assert_eq!(dst.len(), BLOCK);
        if !self.primed {
            if self.buf.len() < BLOCK + self.reserve * 2 {
                dst.fill(0.0);
                return false;
            }
            self.primed = true;
            self.level = self.reserve as f32;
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
        let take = if self.level < self.reserve as f32 * 0.5 {
            OPUS_FRAME_SAMPLES - 2
        } else if self.level > self.reserve as f32 * 1.8 {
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
        if left > self.reserve * 6 {
            // Far behind (the thread was starved): jump back to live.
            let n = (left - self.reserve) * 2;
            self.buf.drain(..n);
            self.level = self.reserve as f32;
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
    fn big_sound_server_pieces_stay_seamless() {
        // PipeWire hands over 1024 frames (21.3 ms) at a time; the thread looks every 10 ms
        // or so. The Linux reserve (two blocks) must never run dry.
        let mut f = JitterFifo::with_reserve(OPUS_FRAME_SAMPLES * 2);
        let (mut fed, mut prev, mut worst, mut started) = (0usize, 0.0f32, 0.0f32, false);
        let mut out = [0.0f32; BLOCK];
        for blk in 0..50 * 120 {
            let now = (blk + 4) * 960 - [0usize, 480, 240, 480, 0][blk % 5];
            let due = now / 1024 * 1024;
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
        assert!(worst < 0.035, "step {worst}");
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
