#!/usr/bin/env bash
# Renders packaging/eu.codefionn.gacast.svg into the raster icons Windows needs:
#
#   packaging/windows/gacast.ico            the icon in gacast.exe and the installer
#   packaging/windows/msix/Assets/*.png     the MSIX tiles and Start menu icons
#
#   scripts/icons.sh
#
# Needs resvg and python3. The outputs are checked in, so run it only after the SVG changes.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
svg=$root/packaging/eu.codefionn.gacast.svg
windows=$root/packaging/windows
assets=$windows/msix/Assets
for program in resvg python3; do
  command -v "$program" >/dev/null || { echo "icons.sh: $program is not installed" >&2; exit 1; }
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

render() { # size out
  resvg --width "$1" --height "$1" "$svg" "$2"
}

# The ICO holds one PNG per size Explorer, the taskbar and the title bar ask for.
ico_sizes=(16 20 24 32 40 48 64 96 128 256)
for size in "${ico_sizes[@]}"; do
  render "$size" "$work/$size.png"
done
python3 -I - "$windows/gacast.ico" "${ico_sizes[@]/#/$work/}" <<'PY'
import struct, sys
out, *paths = sys.argv[1:]
images = []
for path in paths:
    data = open(path + ".png", "rb").read()
    width, height = struct.unpack(">II", data[16:24])
    images.append((width, height, data))
offset = 6 + 16 * len(images)
header = struct.pack("<HHH", 0, 1, len(images))
entries = b""
for width, height, data in images:
    # 0 means 256 in an ICONDIRENTRY.
    entries += struct.pack("<BBBBHHII", width % 256, height % 256, 0, 0, 1, 32, len(data), offset)
    offset += len(data)
with open(out, "wb") as f:
    f.write(header + entries + b"".join(d for _, _, d in images))
PY

# MSIX assets. pack.ps1 runs makepri, which picks the scale and target size variants.
rm -rf "$assets"
mkdir -p "$assets"
for scale in 100 125 150 200 400; do
  render $((44 * scale / 100)) "$assets/Square44x44Logo.scale-$scale.png"
  render $((150 * scale / 100)) "$assets/Square150x150Logo.scale-$scale.png"
  render $((50 * scale / 100)) "$assets/StoreLogo.scale-$scale.png"
done
# Taskbar and Start list icons without the accent-colored plate behind them.
for size in 16 24 32 48 256; do
  render "$size" "$assets/Square44x44Logo.targetsize-$size.png"
  cp "$assets/Square44x44Logo.targetsize-$size.png" \
    "$assets/Square44x44Logo.targetsize-${size}_altform-unplated.png"
done
echo "Wrote $windows/gacast.ico and $assets"
