//! Short notifications when recording starts, stops, saves a clip and so on, with an
//! optional soft sound. Windows: a small popup of our own, hidden from recordings. Linux:
//! the desktop's notifications.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    Start,
    Stop,
    Pause,
    Clip,
    Mark,
    MicMuted,
    MicUnmuted,
    Ready,
    Info,
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::Notifier;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::Notifier;

/// A gentle, non-intrusive 16-bit PCM WAV chime for `kind`, made in memory.
pub(crate) fn chime_wav(kind: NotifyKind) -> Option<Vec<u8>> {
    let notes: &[(f32, u32)] = match kind {
        NotifyKind::Start => &[(587.3, 65), (880.0, 95)],       // soft rising D5 -> A5
        NotifyKind::Stop => &[(784.0, 65), (523.2, 100)],       // soft falling G5 -> C5
        NotifyKind::Clip => &[(659.2, 55), (987.8, 55), (1318.5, 110)], // crisp triad
        NotifyKind::Pause => &[(622.2, 70)],
        NotifyKind::MicMuted => &[(440.0, 55), (330.0, 75)],    // low muted pip
        NotifyKind::MicUnmuted => &[(392.0, 55), (587.3, 75)],  // bright unmute pip
        NotifyKind::Info => &[(660.0, 60)],
        // Silent: a mark is set in the middle of a recording and the sound would end up in the
        // video; "ready" appears by itself at every start of the computer.
        NotifyKind::Mark | NotifyKind::Ready => return None,
    };
    Some(build_wav(notes))
}

fn build_wav(notes: &[(f32, u32)]) -> Vec<u8> {
    const SR: u32 = 22_050;
    let total_samples: usize = notes.iter().map(|&(_, ms)| (SR as usize * ms as usize) / 1000).sum();
    let data_bytes = (total_samples * 2) as u32;
    let mut wav = Vec::with_capacity(44 + data_bytes as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + data_bytes).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SR.to_le_bytes());
    wav.extend_from_slice(&(SR * 2).to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&data_bytes.to_le_bytes());

    let volume = 0.14f32; // subtle, pleasant, never startling
    for &(freq, ms) in notes {
        let n = (SR as usize * ms as usize) / 1000;
        let fade = (n / 5).max(1) as f32;
        for i in 0..n {
            let t = i as f32 / SR as f32;
            let env = (i as f32 / fade).min(1.0) * (((n - 1 - i) as f32) / fade).min(1.0);
            let s = (2.0 * std::f32::consts::PI * freq * t).sin() * env * volume;
            let sample = (s * 32767.0) as i16;
            wav.extend_from_slice(&sample.to_le_bytes());
        }
    }
    wav
}
