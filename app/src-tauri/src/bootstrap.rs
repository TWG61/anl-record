//! Single-EXE portable runtime bootstrapper.
//!
//! If this binary was packed with `anl-pack`, the last 24 bytes carry an
//! `ANLPACK1` footer pointing to an x86-BCJ + LZMA2 archive embedded in the PE
//! overlay. On first launch the 4 LGPL FFmpeg DLLs are unpacked into
//! `%LOCALAPPDATA%\AnL Record\runtime\<hash>\`; subsequent launches skip
//! extraction completely (<1 ms) and immediately call `SetDllDirectoryW` so
//! MSVC `/DELAYLOAD` resolves all FFmpeg imports transparently with ZERO loose
//! files next to `AnL Record.exe`.

use lzma_rust2::XzReaderMt;
use std::fs::{self, File};
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use windows::core::PCWSTR;
use windows::Win32::System::LibraryLoader::{
    LoadLibraryExW, SetDllDirectoryW, LOAD_WITH_ALTERED_SEARCH_PATH,
};

const MAGIC: &[u8; 8] = b"ANLPACK1";
const FOOTER_LEN: u64 = 24;

/// A `Read + Seek` slice over the PE overlay region of the current executable.
struct SubFile {
    file: File,
    start: u64,
    len: u64,
    pos: u64,
}

impl SubFile {
    fn new(mut file: File, start: u64, len: u64) -> io::Result<Self> {
        file.seek(SeekFrom::Start(start))?;
        Ok(Self { file, start, len, pos: 0 })
    }
}

impl Read for SubFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let rem = self.len.saturating_sub(self.pos) as usize;
        if rem == 0 {
            return Ok(0);
        }
        let to_read = buf.len().min(rem);
        let n = self.file.read(&mut buf[..to_read])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for SubFile {
    fn seek(&mut self, style: SeekFrom) -> io::Result<u64> {
        let next: i64 = match style {
            SeekFrom::Start(n) => n as i64,
            SeekFrom::End(off) => self.len as i64 + off,
            SeekFrom::Current(off) => self.pos as i64 + off,
        };
        if next < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before start"));
        }
        let clamped = (next as u64).min(self.len);
        self.file.seek(SeekFrom::Start(self.start + clamped))?;
        self.pos = clamped;
        Ok(self.pos)
    }
}

/// Must be called on line 1 of `main()`, before ANY FFmpeg call.
pub fn init_runtime() -> Result<Option<PathBuf>, String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe: {e}"))?;
    let mut f = File::open(&exe).map_err(|e| format!("open exe: {e}"))?;
    let total_len = f.metadata().map_err(|e| format!("stat exe: {e}"))?.len();
    if total_len < FOOTER_LEN {
        return Ok(None);
    }

    f.seek(SeekFrom::End(-(FOOTER_LEN as i64))).map_err(|e| e.to_string())?;
    let mut footer = [0u8; 24];
    f.read_exact(&mut footer).map_err(|e| e.to_string())?;
    if &footer[0..8] != MAGIC {
        // Unpacked dev build — DLLs live next to the executable.
        return Ok(None);
    }

    let payload_len = u64::from_le_bytes(footer[8..16].try_into().unwrap());
    let hash = u64::from_le_bytes(footer[16..24].try_into().unwrap());
    if payload_len == 0 || payload_len + FOOTER_LEN > total_len {
        return Err("bozuk gömülü paket boyutu".into());
    }
    let payload_start = total_len - FOOTER_LEN - payload_len;

    let rt_root = directories::ProjectDirs::from("app", "AnLRecord", "AnL Record")
        .map(|d| d.data_local_dir().join("runtime"))
        .unwrap_or_else(|| std::env::temp_dir().join("AnLRecord_runtime"));
    let tag = format!("{hash:016x}");
    let rt_dir = rt_root.join(&tag);
    let ready_flag = rt_dir.join(".ready");

    if !ready_flag.exists() || !rt_dir.join("avcodec-62.dll").exists() {
        let tmp_dir = rt_root.join(format!("{tag}.tmp.{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_dir);
        fs::create_dir_all(&tmp_dir).map_err(|e| format!("create runtime dir: {e}"))?;

        let sub = SubFile::new(f, payload_start, payload_len).map_err(|e| e.to_string())?;
        let workers = std::thread::available_parallelism()
            .map(|n| n.get() as u32)
            .unwrap_or(2)
            .clamp(1, 4);
        let mut reader = BufReader::with_capacity(
            256 * 1024,
            XzReaderMt::new(sub, false, workers).map_err(|e| format!("xz init: {e}"))?,
        );
        unpack_archive(&mut reader, &tmp_dir)?;
        fs::write(&tmp_dir.join(".ready"), b"ok").map_err(|e| e.to_string())?;

        // Atomic swap into place (handles two instances racing cleanly).
        if fs::rename(&tmp_dir, &rt_dir).is_err() {
            if !ready_flag.exists() {
                let _ = fs::remove_dir_all(&rt_dir);
                fs::rename(&tmp_dir, &rt_dir).map_err(|e| format!("finalize runtime dir: {e}"))?;
            } else {
                let _ = fs::remove_dir_all(&tmp_dir);
            }
        }
        cleanup_stale_runtimes(&rt_root, &tag);
    }

    register_dll_dir(&rt_dir)?;
    Ok(Some(rt_dir))
}

fn unpack_archive<R: Read>(r: &mut R, dst_dir: &Path) -> Result<(), String> {
    let mut u32b = [0u8; 4];
    r.read_exact(&mut u32b).map_err(|e| format!("read count: {e}"))?;
    let count = u32::from_le_bytes(u32b);
    let mut copy_buf = vec![0u8; 256 * 1024];

    for _ in 0..count {
        let mut u16b = [0u8; 2];
        r.read_exact(&mut u16b).map_err(|e| format!("read name len: {e}"))?;
        let nlen = u16::from_le_bytes(u16b) as usize;
        let mut nb = vec![0u8; nlen];
        r.read_exact(&mut nb).map_err(|e| format!("read name: {e}"))?;
        let name = String::from_utf8(nb).map_err(|e| format!("utf8 name: {e}"))?;
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            return Err(format!("geçersiz dosya adı: {name}"));
        }

        let mut u64b = [0u8; 8];
        r.read_exact(&mut u64b).map_err(|e| format!("read size: {e}"))?;
        let mut rem = u64::from_le_bytes(u64b);

        let mut out = File::create(dst_dir.join(&name)).map_err(|e| format!("create {name}: {e}"))?;
        while rem > 0 {
            let chunk = (rem as usize).min(copy_buf.len());
            r.read_exact(&mut copy_buf[..chunk]).map_err(|e| format!("extract {name}: {e}"))?;
            out.write_all(&copy_buf[..chunk]).map_err(|e| format!("write {name}: {e}"))?;
            rem -= chunk as u64;
        }
    }
    Ok(())
}

fn cleanup_stale_runtimes(rt_root: &Path, keep_tag: &str) {
    if let Ok(rd) = fs::read_dir(rt_root) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name != keep_tag {
                let _ = fs::remove_dir_all(e.path());
            }
        }
    }
}

fn register_dll_dir(dir: &Path) -> Result<(), String> {
    let wide: Vec<u16> = dir
        .as_os_str()
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    unsafe {
        SetDllDirectoryW(PCWSTR(wide.as_ptr())).map_err(|e| format!("SetDllDirectoryW: {e}"))?;
    }
    if let Ok(cur) = std::env::var("PATH") {
        std::env::set_var("PATH", format!("{};{}", dir.display(), cur));
    }
    // Pre-load the 4 runtime DLLs by full path in dependency order so MSVC
    // /DELAYLOAD resolves instantly from memory regardless of DLL search policy.
    for name in ["avutil-60.dll", "swresample-6.dll", "avcodec-62.dll", "avformat-62.dll"] {
        let p = dir.join(name);
        let wp: Vec<u16> = p
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            LoadLibraryExW(PCWSTR(wp.as_ptr()), None, LOAD_WITH_ALTERED_SEARCH_PATH)
                .map_err(|e| format!("LoadLibrary({name}): {e}"))?;
        }
    }
    Ok(())
}
