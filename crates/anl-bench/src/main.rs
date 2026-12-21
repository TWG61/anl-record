//! `anl-bench`: hardware probe, recording benchmark and end-to-end checks of the hotkeys,
//! pause and Instant Replay. It measures with Windows' own counters, so it runs there only.

#[cfg(windows)]
mod win;

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    win::main()
}

#[cfg(not(windows))]
fn main() {
    eprintln!("anl-bench runs on Windows only.");
    std::process::exit(2);
}