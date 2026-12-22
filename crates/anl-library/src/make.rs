//! New videos made from others: copies in another format, edits, and recordings that ended too
//! early. Each is written under a name the gallery does not show and gets its real name once it
//! is complete.

use crate::jobs::{Job, JobKind, Jobs};
use crate::media::{probe_video_meta, transcode_mp4, Look};
use crate::render::{self, EditPlan};
use crate::{cut, plain};
use anl_core::{Error, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Follows the name of a video that is still being written.
const PART: &str = ".part";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscodeResult {
    pub output_path: String,
    pub original_mb: f64,
    pub output_mb: f64,
    pub saved_percent: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyKind {
    /// H.264 with AAC sound, plays everywhere.
    Share,
    /// Much smaller, AV1.
    Small,
}

/// `None` if the user stopped it.
fn make_video(
    jobs: &Jobs,
    kind: JobKind,
    mut files: Vec<PathBuf>,
    dst: &Path,
    work: impl FnOnce(&Path, &Job) -> Result<()>,
) -> Result<Option<TranscodeResult>> {
    let original_mb = std::fs::metadata(&files[0])?.len() as f64 / 1_048_576.0;
    let part = part_of(dst);
    files.push(part.clone());
    files.push(dst.to_path_buf());
    let job = jobs.start(kind, files);
    let done = work(&part, &job).and_then(|_| job.go_on()).and_then(|_| Ok(std::fs::rename(&part, dst)?));
    if let Err(e) = done {
        let _ = std::fs::remove_file(&part);
        return if job.stopped() { Ok(None) } else { Err(e) };
    }
    let output_mb = std::fs::metadata(dst)?.len() as f64 / 1_048_576.0;
    Ok(Some(TranscodeResult {
        output_path: plain(dst),
        original_mb,
        output_mb,
        saved_percent: if original_mb > 0.0 { (1.0 - output_mb / original_mb) * 100.0 } else { 0.0 },
    }))
}

fn part_of(dst: &Path) -> PathBuf {
    let mut name = dst.file_name().unwrap_or_default().to_os_string();
    name.push(PART);
    dst.with_file_name(name)
}

fn stem(p: &Path) -> &str {
    p.file_stem().and_then(|s| s.to_str()).unwrap_or("video")
}

pub fn make_copy(jobs: &Jobs, src: &Path, kind: CopyKind) -> Result<Option<TranscodeResult>> {
    let (end, look, job_kind) = match kind {
        CopyKind::Share => ("h264", Look::Share, JobKind::Share),
        CopyKind::Small => ("compact_av1", Look::Small, JobKind::Small),
    };
    let dst = src.with_file_name(format!("{}_{end}.mp4", stem(src)));
    make_video(jobs, job_kind, vec![src.into()], &dst, |part, job| transcode_mp4(src, part, look, job))
}

/// Writes an edit next to the first of its videos. With `quick` the pieces are copied as they are.
pub fn export_edit(jobs: &Jobs, plan: EditPlan, quick: bool) -> Result<Option<TranscodeResult>> {
    let plan = plan.checked()?;
    let files = plan.files();
    let dst = edit_name(&files[0]);
    make_video(jobs, JobKind::Edit, files, &dst, |part, job| {
        if quick {
            cut::cut(&plan.clips, part, job)
        } else {
            render::export(&plan, part, job)
        }
    })
}

/// `x.mp4` becomes `x_edit.mp4`, then `x_edit2.mp4` and so on; an edit of an edit counts on.
fn edit_name(src: &Path) -> PathBuf {
    let stem = stem(src);
    let base = match stem.rsplit_once("_edit") {
        Some((b, n)) if !b.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) => b,
        _ => stem,
    };
    (1..)
        .map(|n| src.with_file_name(if n == 1 { format!("{base}_edit.mp4") } else { format!("{base}_edit{n}.mp4") }))
        .find(|p| !p.exists() && !part_of(p).exists())
        .unwrap()
}

// ─────────────────────────── Recordings that ended too early ───────────────────────────

/// Everything in the recordings folder and the folders in it.
fn files_in(dir: &Path) -> Vec<PathBuf> {
    let list = |d: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(d).map(|r| r.flatten().map(|e| e.path()).collect()).unwrap_or_default()
    };
    list(dir).into_iter().flat_map(|p| if p.is_dir() { list(&p) } else { vec![p] }).collect()
}

/// Removes videos that were still being made when the app or the computer went off.
pub fn remove_leftovers(dir: &Path) {
    let end = format!(".mp4{PART}");
    for p in files_in(dir) {
        if p.to_str().is_some_and(|s| s.ends_with(&end)) {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Recordings that were cut off (power cut, crash): complete, but without their table of
/// contents, so they show no length and cannot be jumped in.
pub fn unfinished(dir: &Path, before: SystemTime) -> Vec<PathBuf> {
    let old = |p: &Path| p.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < before);
    files_in(dir)
        .into_iter()
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv")) && old(p))
        .filter(|p| {
            let mp4 = p.with_extension("mp4");
            if mp4.exists() {
                // The MP4 was being written when everything stopped.
                old(&mp4) && probe_video_meta(&mp4).codec.is_empty() && !probe_video_meta(p).codec.is_empty()
            } else {
                let meta = probe_video_meta(p);
                meta.duration_secs <= 0.0 && !meta.codec.is_empty()
            }
        })
        .collect()
}

/// Finishes such a recording as if it had been stopped normally. The original goes only after
/// the new file has been checked, and never if `keep` is set. `None` if the user stopped it.
pub fn repair(jobs: &Jobs, src: &Path, keep: bool) -> Result<Option<PathBuf>> {
    let dst = src.with_extension("mp4");
    let recorded = std::fs::metadata(src)?.modified().ok();
    let size = std::fs::metadata(src)?.len().max(1) as f64;
    let made = make_video(jobs, JobKind::Repair, vec![src.into()], &dst, |part, job| {
        let report = anl_mux::remux_to_mp4_watched(src, part, &mut |at| {
            job.set_progress(at as f64 / size);
            !job.stopped()
        })?;
        let meta = probe_video_meta(part);
        let whole = report.packets_out == report.packets_in && meta.duration_secs >= report.duration_secs * 0.98;
        if report.packets_out == 0 || meta.duration_secs <= 0.0 || meta.codec.is_empty() || !whole {
            return Err(Error::msg("the repaired file is not complete"));
        }
        let f = std::fs::OpenOptions::new().write(true).open(part)?;
        if let Some(t) = recorded {
            let _ = f.set_modified(t);
        }
        Ok(f.sync_all()?)
    })?;
    if made.is_none() {
        return Ok(None);
    }
    if !keep {
        std::fs::remove_file(src)?;
    }
    Ok(Some(dst))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_get_their_own_names() {
        let dir = std::env::temp_dir().join(format!("anl-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let name = |s: &str| edit_name(&dir.join(s)).file_name().unwrap().to_str().unwrap().to_string();
        assert_eq!(name("a.mp4"), "a_edit.mp4");
        std::fs::write(dir.join("a_edit.mp4"), b"").unwrap();
        assert_eq!(name("a.mkv"), "a_edit2.mp4");
        assert_eq!(name("a_edit.mp4"), "a_edit2.mp4");
        assert_eq!(name("my_edits.mp4"), "my_edits_edit.mp4");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
