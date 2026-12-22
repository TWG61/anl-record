# AnL Record

**English** | [Türkçe](README.tr.md)

A light screen and game recorder for Windows 10/11 and Linux, written in Rust, Tauri 2, Svelte 5 and FFmpeg.

**[Download the latest version](https://github.com/anl61/anl-record/releases/latest)**

- Windows: `AnL-Record-Setup.exe`
- Linux: `AnL-Record-x86_64.AppImage` (any distribution: make it executable and open it), `anl-record_amd64.deb` (Ubuntu, Mint, Debian) or `anl-record.x86_64.rpm` (Fedora, openSUSE)

## What it does

- **Recording:** Full screen, a single window or a region you select. In full screen the picture stays on the graphics card and is compressed there (NVENC, AMF or QuickSync; the processor if none is available). Window recording uses `PrintWindow` and costs more, so use full screen for games.
- **Sound:** Computer sound and microphone are recorded together, and optionally on separate tracks for editing. If the chosen device is unplugged, the Windows default is used and the app shows a warning.
- **Weak PCs:** The "Light" setting scales the picture down to 720p. Together with 30 FPS it puts the least load on the graphics card.
- **Graphics card or processor:** In the settings you choose what compresses the video: Automatic (whichever is less busy), Graphics card or Processor. Computers without a graphics card use the processor.
- **Linux:** The same features. On Wayland the desktop asks once which screen or window to share; on X11 recording starts right away. The graphics card compresses through VA-API (AMD, Intel) or NVENC (NVIDIA). Shortcuts work on X11 and, on Wayland, through the desktop's own shortcut settings.
- **Support:** Our email address is at the bottom of the settings. The app goes online only to check for updates.
- **Instant replay:** Keeps the last 30 seconds, 1 minute or 5 minutes in memory and saves them with a shortcut. It shares the encoder with normal recording.
- **Marks:** Press the clip key during a recording to mark that moment. The player shows the marks on the timeline and as minute:second buttons; one click jumps there. They are stored in the video as chapters, so other players can show them too.
- **Editor:** Shorten, split, reorder and join videos, change their speed, crop the picture (9:16 for phones, for example), add text, fade in and out, and set computer sound and microphone apart. The result is a new video; the recording itself stays as it is. A quick cut takes seconds, because nothing is compressed again.
- **Player:** Jumps to any moment of hours-long videos at once and shows the picture of that moment above the time bar.
- **Crash-safe files:** Recordings are written as MKV first and converted to MP4 at the end without compressing again. A recording that a crash or a power cut ended is repaired at the next start.
- **Updates:** When a new version is out, the app tells you at start, lists what is new and updates itself with one click. You can also do it later or skip that version.
- **Shortcuts:** F9 record, F10 pause, F8 save a clip / mark a moment, Ctrl+Shift+M microphone. They can be changed in the settings.
- **Start with Windows:** Optional, in the settings. The app then waits next to the clock without opening a window.
- **Languages:** English, Turkish, Spanish and French. The app follows the language chosen in the installer and can be changed at the top of the settings.

## Building

You need Rust (MSVC), Node.js and the files below. They are too large for this repository:

- `third_party\ffmpeg`: the Windows x64 **shared**, **LGPL** development package of FFmpeg 8.1 (`bin`, `include`, `lib`)
- `tools\libclang\libclang.dll`
- `tools\nsis`: NSIS 3.08 (only for the installer)

```powershell
# UI + app + installer -> dist\AnL-Record-Setup.exe
powershell -ExecutionPolicy Bypass -File .\scripts\build-setup.ps1
```

```powershell
# Opens the UI in a browser with sample data (http://localhost:1420)
npm --prefix app run dev
```

### Linux

The Linux packages are built in Ubuntu 22.04 (for example in WSL); `scripts/linux/setup.sh` installs what is needed once.

```bash
bash scripts/linux/build.sh          # AppImage, .deb and .rpm -> dist/linux/
bash scripts/linux/build.sh --check  # only checks and tests
```

## Measuring

```powershell
# Records the screen for 10 seconds and prints frame, processor, memory and graphics card figures
.\target\release\anl-bench.exe record --seconds 10 --fps 60 --no-mic
```

## License

AnL Record is licensed under [GPL-3.0](LICENSE): you may read, use and change the code. If you distribute a changed version, you must publish its source code under the same license.

The installer contains the [FFmpeg](https://ffmpeg.org) libraries (LGPL-3.0, version `n8.1.4-3-gdda796fddf`) as separate DLL files; the Linux packages contain them as separate `.so` files (version `n8.1.4-43-gfc652537fd`). FFmpeg source code: <https://github.com/FFmpeg/FFmpeg>.
