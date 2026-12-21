#!/usr/bin/env bash
# Builds the Linux packages (AppImage, .deb, .rpm) from the Windows checkout, inside WSL.
#
#   bash scripts/linux/build.sh            # packages -> dist/linux/
#   bash scripts/linux/build.sh --check    # only cargo check + tests of the whole workspace
#
# The UI (app/dist) is built on Windows first (npm run build): node_modules there holds
# Windows programs. The sources are copied into the Linux file system, which builds many
# times faster than /mnt/c, and build paths are hidden from the program.
set -euo pipefail
src="$(cd "$(dirname "$0")/../.." && pwd)"
work="$HOME/anl-src"
export CARGO_TARGET_DIR="$HOME/anl-target"
source "$HOME/.cargo/env"

[ -f "$src/app/dist/index.html" ] || { echo "app/dist is missing: run 'npm --prefix app run build' on Windows first"; exit 1; }

mkdir -p "$work"
rsync -a --delete \
  --exclude '/target' --exclude '/dist' --exclude '/backups' --exclude '/recordings' --exclude '/tools' \
  --exclude '/third_party/ffmpeg' --exclude '/third_party/ffmpeg.zip' --exclude '/third_party/ffmpeg-linux' \
  --exclude 'node_modules' --exclude '/.git' \
  "$src/" "$work/"

# FFmpeg 8.1 (LGPL, shared), unpacked once with its library links intact.
ff="$work/third_party/ffmpeg-linux"
archive="$(ls "$src"/third_party/ffmpeg-n8.1-*-linux64-lgpl-shared-*.tar.xz | head -n1)"
stamp="$ff/.from-$(basename "$archive")"
if [ ! -f "$stamp" ]; then
  rm -rf "$ff" && mkdir -p "$ff"
  tar -xJf "$archive" -C "$ff" --strip-components=1
  # The libraries find each other (libavcodec needs libswresample) in their own folder.
  for l in "$ff"/lib/lib*.so.*.*.*; do patchelf --set-rpath '$ORIGIN' "$l"; done
  touch "$stamp"
fi
export FFMPEG_DIR="$ff"
export LD_LIBRARY_PATH="$ff/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"
export RUSTFLAGS="--remap-path-prefix=$work=. --remap-path-prefix=$HOME/.cargo/registry/src=crates --remap-path-prefix=$HOME/vendor=crates --remap-path-prefix=$HOME/.rustup=rustup"
# The Tauri tool: the npm copy (same version as on Windows) or `cargo install tauri-cli`.
[ -d "$HOME/node/bin" ] && export PATH="$HOME/node/bin:$PATH"
if command -v tauri >/dev/null 2>&1; then tauri=(tauri); else tauri=(cargo tauri); fi

cd "$work"
if [ "${1:-}" = "--check" ]; then
  cargo check --workspace --all-targets
  cargo test --workspace --exclude anl-bench -- --test-threads=1
  exit 0
fi

cd app/src-tauri
# Packages of an earlier build would be picked up below.
rm -rf "$CARGO_TARGET_DIR/release/bundle"
"${tauri[@]}" build --config '{"build":{"beforeBuildCommand":""}}'

b="$CARGO_TARGET_DIR/release/bundle"
out="$src/dist/linux"
rm -rf "$out" && mkdir -p "$out"
cp "$(ls "$b"/appimage/*.AppImage | head -n1)" "$out/AnL-Record-x86_64.AppImage"
cp "$(ls "$b"/deb/*.deb | head -n1)" "$out/anl-record_amd64.deb"
cp "$(ls "$b"/rpm/*.rpm | head -n1)" "$out/anl-record.x86_64.rpm"
ls -l "$out"
