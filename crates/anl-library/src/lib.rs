//! SQLite recording index, thumbnails, the local media server, copies, edits and repairs
//! (zero external CLI tools required).

mod cut;
mod jobs;
mod make;
mod media;
mod picture;
pub mod player_server;
mod render;
mod sound;
#[cfg(test)]
mod tests;

pub use jobs::{Job, JobInfo, JobKind, Jobs};
pub use make::{export_edit, make_copy, remove_leftovers, repair, unfinished, CopyKind, TranscodeResult};
pub use player_server::{EditPreview, MediaServer, PlaybackSource};
pub use render::{Clip, Crop, EditPlan, Quality, TextPicture};

use anl_core::{Error, Result};
use media::probe_video_meta;
use picture::{small_jpeg, VideoSource};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecordingEntry {
    pub path: String,
    pub name: String,
    pub folder: String,
    pub size_mb: f64,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub is_clip: bool,
    pub thumbnail: Option<String>,
    pub modified_unix: u64,
}

pub struct Library {
    conn: Mutex<Connection>,
    thumb_dir: PathBuf,
}

impl Library {
    pub fn open_default() -> Result<Self> {
        let base = directories::ProjectDirs::from("app", "AnLRecord", "AnL Record")
            .map(|d| d.data_local_dir().to_path_buf())
            .unwrap_or_else(|| PathBuf::from(".anl_data"));
        std::fs::create_dir_all(&base)?;
        let thumb_dir = base.join("thumbs");
        std::fs::create_dir_all(&thumb_dir)?;
        let db_path = base.join("library.db");
        let conn = Connection::open(db_path).map_err(|e| Error::msg(format!("sqlite open: {e}")))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS recordings (
                path          TEXT PRIMARY KEY,
                name          TEXT NOT NULL,
                folder        TEXT NOT NULL,
                size_bytes    INTEGER NOT NULL,
                duration_secs REAL NOT NULL DEFAULT 0,
                width         INTEGER NOT NULL DEFAULT 0,
                height        INTEGER NOT NULL DEFAULT 0,
                codec         TEXT NOT NULL DEFAULT '',
                is_clip       INTEGER NOT NULL DEFAULT 0,
                thumbnail     TEXT,
                modified_unix INTEGER NOT NULL
            );",
        )
        .map_err(|e| Error::msg(format!("sqlite init: {e}")))?;
        Ok(Self { conn: Mutex::new(conn), thumb_dir })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn index_file(
        &self,
        path: &Path,
        folder: &str,
        duration_secs: f64,
        width: u32,
        height: u32,
        codec: &str,
        is_clip: bool,
    ) -> Result<RecordingEntry> {
        let md = std::fs::metadata(path)?;
        let size_bytes = md.len();
        let modified = md
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("video.mp4").to_string();
        let thumb = self.ensure_thumbnail(path, duration_secs);
        let pstr = path.display().to_string();

        let conn = self.conn.lock().unwrap();
        let _ = conn.execute(
            "INSERT INTO recordings (path, name, folder, size_bytes, duration_secs, width, height, codec, is_clip, thumbnail, modified_unix)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(path) DO UPDATE SET
               size_bytes=excluded.size_bytes,
               duration_secs=excluded.duration_secs,
               width=excluded.width,
               height=excluded.height,
               codec=excluded.codec,
               thumbnail=COALESCE(excluded.thumbnail, recordings.thumbnail),
               modified_unix=excluded.modified_unix",
            params![
                pstr,
                name,
                folder,
                size_bytes as i64,
                duration_secs,
                width as i64,
                height as i64,
                codec,
                if is_clip { 1 } else { 0 },
                thumb.as_deref(),
                modified as i64
            ],
        );

        Ok(RecordingEntry {
            path: pstr,
            name,
            folder: folder.to_string(),
            size_mb: size_bytes as f64 / 1_048_576.0,
            duration_secs,
            width,
            height,
            codec: codec.to_string(),
            is_clip,
            thumbnail: thumb,
            modified_unix: modified,
        })
    }

    /// `now`: the recording that is being written, not to be listed yet.
    pub fn sync_and_list(&self, output_dir: &Path, limit: usize, now: Option<&Path>) -> Vec<RecordingEntry> {
        let mut disk_files = Vec::<(PathBuf, String, u64)>::new();
        if let Ok(entries) = std::fs::read_dir(output_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    let folder = e.file_name().to_string_lossy().into_owned();
                    if let Ok(sub) = std::fs::read_dir(&p) {
                        for fe in sub.flatten() {
                            collect_video(fe.path(), &folder, &mut disk_files);
                        }
                    }
                } else {
                    collect_video(p, "Desktop", &mut disk_files);
                }
            }
        }

        if let Some(now) = now {
            // Its MP4 appears while the MKV is still there.
            disk_files.retain(|f| f.0.file_stem() != now.file_stem());
        }

        for (fp, folder, size) in &disk_files {
            let pstr = fp.display().to_string();
            let exists_same = {
                let conn = self.conn.lock().unwrap();
                conn.query_row(
                    "SELECT size_bytes, thumbnail FROM recordings WHERE path = ?1",
                    params![&pstr],
                    |row| Ok((row.get::<_, i64>(0)?, row.get::<_, Option<String>>(1)?)),
                )
                .ok()
            };
            let needs_index = match exists_same {
                Some((sz, ref th))
                    if sz as u64 == *size && th.as_deref().map(|t| Path::new(t).exists()).unwrap_or(false) =>
                {
                    false
                }
                _ => true,
            };
            if needs_index {
                let meta = probe_video_meta(fp);
                let is_clip = fp
                    .file_name()
                    .and_then(|n| n.to_str())
                    .map(|n| n.starts_with("Clip_"))
                    .unwrap_or(false);
                let _ = self.index_file(fp, folder, meta.duration_secs, meta.width, meta.height, &meta.codec, is_clip);
            }
        }

        let conn = self.conn.lock().unwrap();
        let mut stmt = match conn.prepare(
            "SELECT path, name, folder, size_bytes, duration_secs, width, height, codec, is_clip, thumbnail, modified_unix
             FROM recordings ORDER BY modified_unix DESC",
        ) {
            Ok(s) => s,
            Err(_) => return Vec::new(),
        };
        let rows: Vec<RecordingEntry> = stmt
            .query_map([], |row| {
                let sz: i64 = row.get(3)?;
                Ok(RecordingEntry {
                    path: row.get(0)?,
                    name: row.get(1)?,
                    folder: row.get(2)?,
                    size_mb: sz as f64 / 1_048_576.0,
                    duration_secs: row.get(4)?,
                    width: row.get::<_, i64>(5)? as u32,
                    height: row.get::<_, i64>(6)? as u32,
                    codec: row.get(7)?,
                    is_clip: row.get::<_, i64>(8)? != 0,
                    thumbnail: row.get(9)?,
                    modified_unix: row.get::<_, i64>(10)? as u64,
                })
            })
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .collect();
        drop(stmt);

        let mut kept = Vec::new();
        for r in rows {
            if Path::new(&r.path).exists() {
                kept.push(r);
            } else {
                let _ = conn.execute("DELETE FROM recordings WHERE path = ?1", params![&r.path]);
                if let Some(t) = &r.thumbnail {
                    let _ = std::fs::remove_file(t);
                }
            }
        }
        kept.truncate(limit);
        kept
    }

    pub fn remove_entry(&self, path: &Path) {
        let pstr = plain(path);
        let conn = self.conn.lock().unwrap();
        if let Ok(Some(t)) = conn.query_row::<Option<String>, _, _>(
            "SELECT thumbnail FROM recordings WHERE path = ?1",
            params![&pstr],
            |r| r.get(0),
        ) {
            let _ = std::fs::remove_file(t);
        }
        let _ = conn.execute("DELETE FROM recordings WHERE path = ?1", params![&pstr]);
    }

    fn ensure_thumbnail(&self, video_path: &Path, duration_secs: f64) -> Option<String> {
        let mut h = DefaultHasher::new();
        video_path.display().to_string().hash(&mut h);
        let thumb = self.thumb_dir.join(format!("{:016x}.jpg", h.finish()));
        if thumb.exists() {
            return Some(thumb.display().to_string());
        }
        let at = if duration_secs > 2.5 { 1.0 } else { duration_secs * 0.2 };
        let picture = VideoSource::open(video_path, true).and_then(|mut v| small_jpeg(&mut v, at, 270));
        match picture.and_then(|p| Ok(std::fs::write(&thumb, p)?)) {
            Ok(()) => Some(thumb.display().to_string()),
            Err(e) => {
                log::debug!("thumbnail skipped for {}: {e}", video_path.display());
                None
            }
        }
    }
}

fn collect_video(fp: PathBuf, folder: &str, out: &mut Vec<(PathBuf, String, u64)>) {
    let ext = fp
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if ext != "mp4" && ext != "mkv" {
        return;
    }
    if let Ok(md) = std::fs::metadata(&fp) {
        out.push((fp, folder.to_string(), md.len()));
    }
}

/// A path the way the user knows it. Windows puts `\\?\` before paths it has looked up.
pub fn plain(p: &Path) -> String {
    let s = p.display().to_string();
    match s.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}"),
        None => s.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(s),
    }
}

#[cfg(test)]
mod path_tests {
    use super::*;

    #[test]
    fn paths_are_shown_without_windows_prefix() {
        assert_eq!(plain(Path::new(r"\\?\C:\v\a.mp4")), r"C:\v\a.mp4");
        assert_eq!(plain(Path::new(r"\\?\UNC\nas\v\a.mp4")), r"\\nas\v\a.mp4");
        assert_eq!(plain(Path::new("/home/a.mp4")), "/home/a.mp4");
    }
}
