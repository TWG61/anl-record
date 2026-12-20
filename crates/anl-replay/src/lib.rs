//! GOP-aligned thread-safe circular RAM buffer for Instant Replay (30 s / 1 min / 5 min).
//!
//! - Stores strictly *compressed* video + Opus audio packets (never raw RGBA/NV12 frames).
//! - Preserves HEVC VPS/SPS/PPS (or H.264 SPS/PPS) parameter sets so dumped clips
//!   always decode cleanly from Frame 0.
//! - Trims strictly on IDR video keyframe boundaries under both duration and hard byte caps.
//! - Supports fast lock-minimal snapshots so async background MP4 dumps never stall live encoding.

use anl_core::{AudioStreamParams, Codec, EncodedPacket, Result, StreamKind, StreamParams};
use anl_mux::{extract_parameter_sets, mux_packets_to_mp4, RemuxReport};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Arc, Mutex};

pub struct ReplayBuffer {
    max_duration_us: i64,
    max_bytes: usize,
    codec: Codec,
    param_sets: Vec<u8>,
    packets: VecDeque<EncodedPacket>,
    bytes: usize,
    /// Timestamp of the keyframe the buffer was last trimmed to.
    trimmed_to_us: i64,
}

impl ReplayBuffer {
    fn cap_bytes(duration_secs: u32) -> usize {
        // Strict compressed-only memory cap scaled by duration:
        // 30s -> 64 MB, 60s -> 120 MB, 300s -> 384 MB max.
        (duration_secs as usize)
            .saturating_mul(2_000_000)
            .clamp(64 * 1024 * 1024, 384 * 1024 * 1024)
    }

    pub fn new(duration_secs: u32) -> Self {
        Self::with_stream(duration_secs, Codec::Hevc, &[])
    }

    pub fn with_stream(duration_secs: u32, codec: Codec, extradata: &[u8]) -> Self {
        let dur = duration_secs.clamp(5, 600);
        Self {
            max_duration_us: dur as i64 * 1_000_000,
            max_bytes: Self::cap_bytes(dur),
            codec,
            param_sets: extract_parameter_sets(codec, extradata),
            packets: VecDeque::with_capacity(512),
            bytes: 0,
            trimmed_to_us: i64::MIN,
        }
    }

    pub fn set_duration_secs(&mut self, duration_secs: u32) {
        let dur = duration_secs.clamp(5, 600);
        self.max_duration_us = dur as i64 * 1_000_000;
        self.max_bytes = Self::cap_bytes(dur);
        self.trim();
    }

    pub fn push(&mut self, pkt: EncodedPacket) {
        if pkt.kind == StreamKind::Video && pkt.keyframe && self.param_sets.is_empty() {
            let ps = extract_parameter_sets(self.codec, &pkt.data);
            if !ps.is_empty() {
                self.param_sets = ps;
            }
        }
        self.bytes += pkt.data.len();
        self.packets.push_back(pkt);
        self.trim();
    }

    /// Cached Annex-B VPS/SPS/PPS (HEVC) or SPS/PPS (H.264) parameter sets.
    pub fn param_sets(&self) -> &[u8] {
        &self.param_sets
    }

    /// Approximate memory occupied by compressed packet payloads in RAM.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Buffered video duration currently available in seconds (measured from first IDR keyframe).
    pub fn buffered_secs(&self) -> f64 {
        let first = self
            .packets
            .iter()
            .find(|p| p.kind == StreamKind::Video && p.keyframe)
            .map(|p| p.pts_us);
        let last = self.packets.iter().rev().find(|p| p.kind == StreamKind::Video).map(|p| p.pts_us);
        match (first, last) {
            (Some(a), Some(b)) if b > a => (b - a) as f64 / 1_000_000.0,
            _ => 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.packets.clear();
        self.packets.shrink_to_fit();
        self.bytes = 0;
    }

    /// Snapshot all currently buffered packets starting from the first IDR keyframe
    /// (plus matching audio around that keyframe) for fast off-thread MP4 saving.
    pub fn snapshot(&self) -> Vec<EncodedPacket> {
        let Some(kf_idx) = self.packets.iter().position(|p| p.kind == StreamKind::Video && p.keyframe) else {
            return Vec::new();
        };
        let kf_us = self.packets[kf_idx].pts_us;
        // Include audio packets within 20 ms of the starting IDR keyframe + all packets from kf_idx onward.
        self.packets
            .iter()
            .enumerate()
            .filter(|&(i, p)| {
                if p.kind == StreamKind::Video {
                    i >= kf_idx
                } else {
                    p.pts_us + 20_000 >= kf_us
                }
            })
            .map(|(_, p)| p.clone())
            .collect()
    }

    /// Flush the current circular RAM buffer cleanly to an MP4 file on disk.
    pub fn save_to_mp4(
        &self,
        dst: &Path,
        video: &StreamParams,
        audio: &[AudioStreamParams],
    ) -> Result<RemuxReport> {
        let snap = self.snapshot();
        let mut v = video.clone();
        if v.extradata.is_empty() && !self.param_sets.is_empty() {
            v.extradata = self.param_sets.clone();
        }
        mux_packets_to_mp4(dst, &v, audio, &snap)
    }

    fn trim(&mut self) {
        let Some(latest_us) = self.packets.back().map(|p| p.pts_us) else {
            return;
        };
        let cutoff = latest_us - self.max_duration_us;
        // Find the newest video IDR keyframe <= cutoff so we keep at least `max_duration_us`
        // while always beginning cleanly on a keyframe.
        let mut drop_to_idx: Option<usize> = None;
        for (i, p) in self.packets.iter().enumerate() {
            if p.kind == StreamKind::Video && p.keyframe {
                if p.pts_us <= cutoff {
                    drop_to_idx = Some(i);
                } else {
                    break;
                }
            }
        }
        if let Some(target_idx) = drop_to_idx {
            let kf_us = self.packets[target_idx].pts_us;
            if kf_us != self.trimmed_to_us {
                self.trimmed_to_us = kf_us;
                // Pictures leave the encoder later than sound, so audio belonging to the
                // new first keyframe sits in front of it and has to be kept.
                let mut keep = Vec::new();
                for old in self.packets.drain(..target_idx) {
                    if old.kind != StreamKind::Video && old.pts_us + 20_000 >= kf_us {
                        keep.push(old);
                    } else {
                        self.bytes = self.bytes.saturating_sub(old.data.len());
                    }
                }
                for p in keep.into_iter().rev() {
                    self.packets.push_front(p);
                }
            }
        }
        // Strict memory safety cap: drop whole GOPs until below `max_bytes` so we stay IDR-aligned.
        while self.bytes > self.max_bytes && !self.packets.is_empty() {
            let next_kf = self
                .packets
                .iter()
                .enumerate()
                .skip(1)
                .find(|(_, p)| p.kind == StreamKind::Video && p.keyframe)
                .map(|(i, _)| i);
            let drop_n = next_kf.unwrap_or(1);
            for _ in 0..drop_n {
                if let Some(old) = self.packets.pop_front() {
                    self.bytes = self.bytes.saturating_sub(old.data.len());
                }
            }
        }
        if self.packets.capacity() > self.packets.len().max(1024) * 3 {
            self.packets.shrink_to_fit();
        }
    }
}

/// Thread-safe handle to the circular replay ring buffer so clip dumps can clone
/// packets directly without waiting behind the encoder packet channel.
#[derive(Clone)]
pub struct SharedReplayBuffer {
    inner: Arc<Mutex<Option<ReplayBuffer>>>,
}

impl Default for SharedReplayBuffer {
    fn default() -> Self {
        Self::new()
    }
}

impl SharedReplayBuffer {
    pub fn new() -> Self {
        Self { inner: Arc::new(Mutex::new(None)) }
    }

    pub fn arm(&self, duration_secs: u32, codec: Codec, extradata: &[u8]) {
        let mut g = self.inner.lock().unwrap();
        match g.as_mut() {
            Some(rb) => rb.set_duration_secs(duration_secs),
            None => *g = Some(ReplayBuffer::with_stream(duration_secs, codec, extradata)),
        }
    }

    pub fn disarm(&self) {
        let mut g = self.inner.lock().unwrap();
        if let Some(mut rb) = g.take() {
            rb.clear();
        }
    }

    pub fn push(&self, pkt: EncodedPacket) -> Option<(usize, f64)> {
        let mut g = self.inner.lock().unwrap();
        let rb = g.as_mut()?;
        rb.push(pkt);
        Some((rb.bytes(), rb.buffered_secs()))
    }

    /// Clone buffered packets + cached parameter sets cleanly for async disk muxing.
    pub fn snapshot(&self) -> Option<(Vec<EncodedPacket>, Vec<u8>)> {
        let g = self.inner.lock().unwrap();
        let rb = g.as_ref()?;
        Some((rb.snapshot(), rb.param_sets().to_vec()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anl_mux::has_parameter_sets;

    fn vpkt(sec: i64, kf: bool) -> EncodedPacket {
        EncodedPacket {
            kind: StreamKind::Video,
            data: vec![0u8; 1000],
            pts: sec * 90_000,
            dts: sec * 90_000,
            duration: 1500,
            pts_us: sec * 1_000_000,
            keyframe: kf,
        }
    }

    #[test]
    fn trims_on_gop_boundaries() {
        let mut rb = ReplayBuffer::new(10);
        for s in 0..25 {
            rb.push(vpkt(s, s % 2 == 0));
        }
        assert!(rb.packets.front().unwrap().keyframe);
        assert!(rb.buffered_secs() >= 10.0 && rb.buffered_secs() <= 14.0);
    }

    #[test]
    fn keeps_audio_that_arrived_before_its_keyframe() {
        let mut rb = ReplayBuffer::new(10);
        for s in 0..25 {
            // 60 ms of sound for second `s` arrives ahead of the (delayed) picture.
            for k in 0..3 {
                let mut a = vpkt(s, true);
                a.kind = StreamKind::AudioMix;
                a.pts_us = s * 1_000_000 + k * 20_000;
                rb.push(a);
            }
            rb.push(vpkt(s, s % 2 == 0));
        }
        let snap = rb.snapshot();
        let kf = snap.iter().find(|p| p.kind == StreamKind::Video).unwrap().pts_us;
        assert_eq!(snap.iter().filter(|p| p.kind != StreamKind::Video && p.pts_us < kf + 1_000_000).count(), 3);
        assert_eq!(rb.bytes(), rb.packets.iter().map(|p| p.data.len()).sum::<usize>());
    }

    #[test]
    fn extracts_hevc_vps_sps_pps() {
        // Synthetic Annex-B bitstream: VPS (32 -> 0x40), SPS (33 -> 0x42), PPS (34 -> 0x44), IDR (19 -> 0x26)
        let bs: Vec<u8> = vec![
            0, 0, 0, 1, 0x40, 0x01, 0xAA,
            0, 0, 0, 1, 0x42, 0x01, 0xBB,
            0, 0, 0, 1, 0x44, 0x01, 0xCC,
            0, 0, 0, 1, 0x26, 0x01, 0xDD,
        ];
        let ps = extract_parameter_sets(Codec::Hevc, &bs);
        assert!(has_parameter_sets(Codec::Hevc, &ps));
        // IDR alone must not contain parameter sets
        let idr_only = vec![0, 0, 0, 1, 0x26, 0x01, 0xDD];
        assert!(!has_parameter_sets(Codec::Hevc, &idr_only));
        let rb = ReplayBuffer::with_stream(30, Codec::Hevc, &bs);
        assert_eq!(rb.param_sets(), ps.as_slice());
    }
}
