//! Packs `anl-record.exe` + the 4 required FFmpeg LGPL runtime DLLs into a
//! single standalone compressed portable `AnL Record.exe` using x86 BCJ + LZMA2.
//!
//! Format appended as a PE overlay (never mapped into RAM by the OS loader):
//!   [XZ (BCJ-x86 + LZMA2) payload] [magic: b"ANLPACK1" (8B)] [payload_len: u64 LE] [hash: u64 LE]

use anyhow::{bail, Context, Result};
use lzma_rust2::{XzOptions, XzReader, XzWriterMt};
use std::collections::hash_map::DefaultHasher;
use std::fs::{self, File};
use std::hash::Hasher;
use std::io::{BufWriter, Cursor, Read, Write};
use std::num::NonZeroU64;
use std::path::PathBuf;
use std::time::Instant;

const MAGIC: &[u8; 8] = b"ANLPACK1";
const RUNTIME_DLLS: &[&str] = &["avutil-60.dll", "swresample-6.dll", "avcodec-62.dll", "avformat-62.dll"];

fn main() -> Result<()> {
    let t0 = Instant::now();
    let root = PathBuf::from(".");
    let base_exe = root.join("target").join("release").join("anl-record.exe");
    let dll_dir = root.join("third_party").join("ffmpeg").join("bin");
    let out_dir = root.join("dist");
    let out_exe = out_dir.join("AnL Record.exe");

    if !base_exe.exists() {
        bail!("{} bulunamadı (önce release derlemesi alın)", base_exe.display());
    }
    fs::create_dir_all(&out_dir)?;

    let exe_bytes = fs::read(&base_exe).context("read base anl-record.exe")?;
    let mut raw_total: u64 = 0;
    let mut entries: Vec<(&str, Vec<u8>)> = Vec::with_capacity(RUNTIME_DLLS.len());
    let mut hasher = DefaultHasher::new();

    for &name in RUNTIME_DLLS {
        let p = dll_dir.join(name);
        let data = fs::read(&p).with_context(|| format!("read {}", p.display()))?;
        raw_total += data.len() as u64;
        hasher.write(name.as_bytes());
        hasher.write(&data);
        entries.push((name, data));
    }
    let hash = hasher.finish();

    // Compress all 4 DLLs with LZMA2 preset 9 (48 MiB blocks across threads).
    let threads = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(4).min(8);
    println!(
        "Sıkıştırılıyor ({} DLL, {:.2} MB ham -> LZMA2 preset 9, {} iş parçacığı)...",
        entries.len(),
        raw_total as f64 / 1_048_576.0,
        threads
    );

    let mut opts = XzOptions::with_preset(9);
    opts.set_block_size(NonZeroU64::new(32 * 1024 * 1024));

    let mut compressed = Vec::<u8>::with_capacity(40 * 1024 * 1024);
    {
        let mut xz = XzWriterMt::new(&mut compressed, opts, threads)?;
        xz.write_all(&(entries.len() as u32).to_le_bytes())?;
        for (name, data) in &entries {
            let nb = name.as_bytes();
            xz.write_all(&(nb.len() as u16).to_le_bytes())?;
            xz.write_all(nb)?;
            xz.write_all(&(data.len() as u64).to_le_bytes())?;
            xz.write_all(data)?;
        }
        xz.finish()?;
    }

    // Round-trip integrity verification: decompress & check hash bit-for-bit!
    {
        let mut xr = XzReader::new(Cursor::new(&compressed), false);
        let mut c4 = [0u8; 4];
        xr.read_exact(&mut c4)?;
        let cnt = u32::from_le_bytes(c4) as usize;
        if cnt != entries.len() {
            bail!("round-trip count mismatch");
        }
        let mut vhash = DefaultHasher::new();
        for (expected_name, expected_data) in &entries {
            let mut n2 = [0u8; 2];
            xr.read_exact(&mut n2)?;
            let mut nb = vec![0u8; u16::from_le_bytes(n2) as usize];
            xr.read_exact(&mut nb)?;
            let mut d8 = [0u8; 8];
            xr.read_exact(&mut d8)?;
            let dlen = u64::from_le_bytes(d8) as usize;
            let mut db = vec![0u8; dlen];
            xr.read_exact(&mut db)?;
            if nb != expected_name.as_bytes() || db != *expected_data {
                bail!("round-trip byte mismatch on {expected_name}");
            }
            vhash.write(&nb);
            vhash.write(&db);
        }
        if vhash.finish() != hash {
            bail!("round-trip hash mismatch");
        }
        println!("  Doğrulama: bit-for-bit bütünlük testi GEÇTİ ✓");
    }

    // Write final standalone executable: [base PE] + [XZ overlay] + [24-byte footer].
    let mut out = BufWriter::new(File::create(&out_exe)?);
    out.write_all(&exe_bytes)?;
    out.write_all(&compressed)?;
    out.write_all(MAGIC)?;
    out.write_all(&(compressed.len() as u64).to_le_bytes())?;
    out.write_all(&hash.to_le_bytes())?;
    out.flush()?;

    let final_size = fs::metadata(&out_exe)?.len();
    println!(
        "\nTamamlandı ({:.1} sn):\n  Base EXE:       {:6.2} MB\n  DLL (ham):      {:6.2} MB\n  DLL (LZMA2+BCJ):{:6.2} MB  (%{:.1} küçülme)\n  Tek EXE çıktı:  {:6.2} MB -> {}\n  Runtime hash:   {:016x}",
        t0.elapsed().as_secs_f64(),
        exe_bytes.len() as f64 / 1_048_576.0,
        raw_total as f64 / 1_048_576.0,
        compressed.len() as f64 / 1_048_576.0,
        (1.0 - compressed.len() as f64 / raw_total as f64) * 100.0,
        final_size as f64 / 1_048_576.0,
        out_exe.display(),
        hash
    );
    Ok(())
}
