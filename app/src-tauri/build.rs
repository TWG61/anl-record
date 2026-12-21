fn main() {
    match std::env::var("CARGO_CFG_TARGET_OS").as_deref() {
        Ok("windows") => {
            // Delay-load FFmpeg DLLs so `bootstrap::init_runtime()` can extract them
            // from our compressed PE overlay into %LOCALAPPDATA% and call SetDllDirectoryW
            // before the first FFmpeg symbol is ever resolved.
            println!("cargo:rustc-link-arg=/DELAYLOAD:avcodec-62.dll");
            println!("cargo:rustc-link-arg=/DELAYLOAD:avformat-62.dll");
            println!("cargo:rustc-link-arg=/DELAYLOAD:avutil-60.dll");
            println!("cargo:rustc-link-lib=delayimp");
        }
        Ok("linux") => {
            // The packages put FFmpeg in /usr/lib/anl-record (inside the AppImage too), next
            // to bin/, so the program finds it wherever it is installed or unpacked.
            println!("cargo:rustc-link-arg-bins=-Wl,-rpath,$ORIGIN/../lib/anl-record");
            // Development builds run straight from target/ with the copy in third_party.
            if std::env::var("PROFILE").as_deref() == Ok("debug") {
                let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../third_party/ffmpeg-linux/lib");
                if let Ok(dir) = root.canonicalize() {
                    println!("cargo:rustc-link-arg-bins=-Wl,-rpath,{}", dir.display());
                }
            }
        }
        _ => {}
    }
    tauri_build::build()
}
