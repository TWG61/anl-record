fn main() {
    // Delay-load FFmpeg DLLs so `bootstrap::init_runtime()` can extract them
    // from our compressed PE overlay into %LOCALAPPDATA% and call SetDllDirectoryW
    // before the first FFmpeg symbol is ever resolved.
    println!("cargo:rustc-link-arg=/DELAYLOAD:avcodec-62.dll");
    println!("cargo:rustc-link-arg=/DELAYLOAD:avformat-62.dll");
    println!("cargo:rustc-link-arg=/DELAYLOAD:avutil-60.dll");
    println!("cargo:rustc-link-lib=delayimp");
    tauri_build::build()
}
