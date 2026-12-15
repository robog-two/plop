#!/usr/bin/env bash
# Draws the app's windows to PNG files on Linux, offscreen, with no display:
#   scripts/preview-linux.sh [output-dir]      (default /tmp/plop-preview)
# It writes, for light and dark, <dir>/demo-<appearance>.png (the document with
# the status message) and demo-<appearance>.png.{related,comment,extracted}.png
# (the related-text, yellow comment and purple extracted bubbles, open), and
# update-<appearance>.png shows the new version notice.
# the same with .min (minimized to the glass droplet) or .mid (part way) before .png.
#
# These are approximations of the macOS app: no glass blur or vibrancy, and
# text is set in Inter (system font if it is missing) instead of Avenir, so
# widths and line breaks differ. Colors, gradients, shapes and shadows are the
# app's own.
#
# Needs: a Vulkan driver (Debian/Ubuntu: mesa-vulkan-drivers, whose lavapipe is a
# CPU rasterizer), libxkbcommon-x11-dev, libxkbcommon-dev, libfontconfig1-dev,
# libwayland-dev, libxcb1-dev, libx11-xcb-dev, and fonts-inter for the font.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:-/tmp/plop-preview}
mkdir -p "$out" "$out/home"
cargo build -p plop-app --features snapshot
for appearance in light dark; do
  PLOP_SNAPSHOT_DEMO=1 PLOP_SNAPSHOT="$out/demo-$appearance.png" PLOP_APPEARANCE=$appearance \
    HOME="$out/home" target/debug/plop-app
done
# The Bubbled Text panel, with one shown and one dismissed bubble.
for appearance in light dark; do
  PLOP_SNAPSHOT_DEMO=1 PLOP_SNAPSHOT_BUBBLED=1 PLOP_SNAPSHOT="$out/bubbled-$appearance.png" PLOP_APPEARANCE=$appearance \
    HOME="$out/home" target/debug/plop-app
done
# The new version notice, drawn without asking the network.
for appearance in light dark; do
  PLOP_SNAPSHOT_UPDATE=1 PLOP_SNAPSHOT="$out/update-$appearance.png" PLOP_APPEARANCE=$appearance \
    HOME="$out/home" target/debug/plop-app
done
ls "$out"/*.png
