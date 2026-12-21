use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.parent().unwrap().parent().unwrap().to_path_buf();

    let linux = env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux");
    let ffmpeg = env::var("FFMPEG_DIR").map(PathBuf::from).unwrap_or_else(|_| {
        root.join("third_party").join(if linux { "ffmpeg-linux" } else { "ffmpeg" })
    });
    // A Linux build checked from Windows reads the Windows copy of the same headers.
    let ffmpeg = if ffmpeg.join("include").exists() { ffmpeg } else { root.join("third_party").join("ffmpeg") };
    let include = ffmpeg.join("include");
    let lib_msvc = ffmpeg.join("lib-msvc");
    let lib = if lib_msvc.join("avcodec.lib").exists() {
        lib_msvc
    } else {
        ffmpeg.join("lib")
    };
    let bin = ffmpeg.join("bin");
    assert!(
        include.join("libavcodec").join("avcodec.h").exists(),
        "FFmpeg not found at {} (see README.md or set FFMPEG_DIR)",
        ffmpeg.display()
    );

    // libclang for bindgen: use the bundled copy if LIBCLANG_PATH is not set.
    if env::var_os("LIBCLANG_PATH").is_none() {
        let bundled = root.join("tools").join("libclang");
        if bundled.join("libclang.dll").exists() {
            env::set_var("LIBCLANG_PATH", &bundled);
        }
    }

    println!("cargo:rustc-link-search=native={}", lib.display());
    let libs: &[&str] = if linux {
        &["avcodec", "avformat", "avutil", "swscale"]
    } else {
        &["avcodec", "avformat", "avutil"]
    };
    for l in libs {
        println!("cargo:rustc-link-lib=dylib={l}");
    }
    println!("cargo:rerun-if-changed=wrapper.h");
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");

    let mut builder = bindgen::Builder::default();
    if linux {
        builder = builder.clang_arg("-DANL_LINUX");
        if cfg!(windows) {
            // Only a type check (no Linux system headers here): same 64-bit layout.
            builder = builder.clang_arg("--target=x86_64-pc-windows-msvc");
        }
    }
    let bindings = builder
        .header(manifest.join("wrapper.h").to_string_lossy())
        .clang_arg(format!("-I{}", manifest.join("stub").display()))
        .clang_arg(format!("-I{}", include.display()))
        .allowlist_function("(av|avcodec|avformat|avio|avutil|sws)_.*")
        .allowlist_type("(AV|ff_|Sws).*")
        .allowlist_var("(AV|FF|LIBAV|SWS).*")
        .default_enum_style(bindgen::EnumVariation::Consts)
        .prepend_enum_name(false)
        .derive_default(true)
        .layout_tests(false)
        .generate_comments(false)
        .generate()
        .expect("bindgen failed");
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings.write_to_file(out.join("bindings.rs")).unwrap();

    // Copy runtime DLLs next to the built binaries (target/<profile>/ and deps/).
    // Cargo's build-dir layout differs between versions, so locate target/<profile> by name.
    let profile = env::var("PROFILE").unwrap_or_else(|_| "debug".into());
    if let Some(profile_dir) = out
        .ancestors()
        .find(|p| p.file_name().map(|n| n == profile.as_str()).unwrap_or(false))
    {
        if !linux {
            copy_dlls(&bin, profile_dir);
            copy_dlls(&bin, &profile_dir.join("deps"));
        }
    }
}

fn copy_dlls(from: &Path, to: &Path) {
    if fs::create_dir_all(to).is_err() {
        return;
    }
    if let Ok(rd) = fs::read_dir(from) {
        for e in rd.flatten() {
            let p = e.path();
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(
                name,
                "avcodec-62.dll" | "avformat-62.dll" | "avutil-60.dll" | "swresample-6.dll"
            ) {
                let dst = to.join(name);
                if !dst.exists() {
                    let _ = fs::copy(&p, dst);
                }
            }
        }
    }
}
