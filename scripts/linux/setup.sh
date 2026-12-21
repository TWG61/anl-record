#!/usr/bin/env bash
# Prepares an Ubuntu 22.04 (or newer) machine, for example WSL, to build and test the
# Linux packages. Run once as root:   sudo bash scripts/linux/setup.sh <user>
set -euo pipefail
user="${1:-${SUDO_USER:-}}"
[ -n "$user" ] || { echo "usage: setup.sh <user who builds>"; exit 1; }

export DEBIAN_FRONTEND=noninteractive
apt-get update -q
apt-get install -y -q --no-install-recommends \
  build-essential pkg-config clang libclang-dev curl ca-certificates file rsync xz-utils patchelf \
  libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev \
  libpulse-dev libpipewire-0.3-dev libva-dev \
  xvfb xauth dbus-x11 pulseaudio pulseaudio-utils x11-utils xdotool \
  desktop-file-utils dpkg-dev rpm \
  gstreamer1.0-plugins-base gstreamer1.0-plugins-good gstreamer1.0-libav

# Rust for the building user (the same version as on Windows comes from rust-toolchain, if any).
if ! sudo -u "$user" bash -lc 'command -v cargo' >/dev/null 2>&1; then
  sudo -u "$user" bash -lc 'curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal'
fi
sudo -u "$user" bash -lc 'source ~/.cargo/env && (cargo tauri --version 2>/dev/null || cargo install tauri-cli --version "^2" --locked)'
echo "ready"
