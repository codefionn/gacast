#!/usr/bin/env bash
# Build target/appimage/gacast-<version>-x86_64.AppImage.
#
#   scripts/appimage.sh            build the binary in a container, then package it
#   scripts/appimage.sh --host     build with the host's cargo instead (runs only on
#                                  distributions with a glibc at least as new as this one)
#
# The container is Ubuntu 24.04 by default, so the AppImage runs where glibc is 2.39 or
# newer. glibc, PipeWire, ALSA and fontconfig come from the user's system and are not
# bundled: PipeWire and ALSA load plugins that must match the running daemon.
# FFmpeg is not bundled: videos play through the user's own, so the AppImage carries no
# patented codec.
#
# Environment:
#   ENGINE            podman or docker (default: podman if installed, else docker)
#   BASE_IMAGE        container base image (default: ubuntu:24.04)
#   CARGO_BUILD_JOBS  passed on to cargo
#   APPIMAGETOOL      an appimagetool to use instead of downloading the pinned release
#   APPIMAGE_RUNTIME  a type2 runtime to use instead of downloading the pinned release
#   GACAST_RELEASE_KEY, GACAST_RELEASE_REPO
#                     built into the binary, so it checks for and installs signed releases
#                     (crates/gacast-update). Without the key it never looks for one.
#   APPIMAGE_OUT      the AppImage to write (default: target/appimage/gacast-<version>-x86_64.AppImage)
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cd "$root"
id=eu.codefionn.gacast
out=$root/target/appimage
arch=x86_64

tool_version=1.9.1
tool_sha256=ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0
runtime_version=20251108
runtime_sha256=2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d

mode=container
case "${1:-}" in
  --host) mode=host ;;
  "") ;;
  *)
    sed -n '2,23p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac

[ "$(uname -m)" = "$arch" ] || { echo "Only $arch is supported, this is $(uname -m)." >&2; exit 1; }

version=$(sed -n '/^\[workspace.package\]/,/^\[/s/^version = "\(.*\)"/\1/p' Cargo.toml)
rev=$(git describe --always --dirty 2>/dev/null || echo unknown)
mkdir -p "$out"
scripts/patch-crates.sh

# Build the release binary.
if [ "$mode" = host ]; then
  cargo build --release --locked -p gacast
  bin=$root/target/release/gacast
else
  engine=${ENGINE:-$(command -v podman >/dev/null && echo podman || echo docker)}
  base=${BASE_IMAGE:-ubuntu:24.04}
  rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' rust-toolchain.toml)
  image=gacast-appimage-build:$rust-$(echo "$base" | tr -c 'a-zA-Z0-9.\n' -)

  "$engine" build -t "$image" \
    --build-arg BASE_IMAGE="$base" --build-arg RUST_VERSION="$rust" \
    -f packaging/appimage/Containerfile packaging/appimage

  # Rootless engines map the container's root to the calling user. A rootful engine would
  # leave root-owned files in target/, so the build runs as the calling user there.
  user=()
  if ! "$engine" info 2>/dev/null | grep -Eqi '^\s*(name=)?rootless(: true)?\s*$'; then
    user=(--user "$(id -u):$(id -g)")
  fi
  mkdir -p "$out/cargo-home"
  "$engine" run --rm "${user[@]}" \
    -v "$root:/src/gacast" \
    -v "$out/cargo-home:/cargo-home" \
    -e HOME=/tmp -e CARGO_HOME=/cargo-home \
    -e CARGO_TARGET_DIR=/src/gacast/target/appimage/build \
    ${CARGO_BUILD_JOBS:+-e CARGO_BUILD_JOBS="$CARGO_BUILD_JOBS"} \
    ${GACAST_RELEASE_KEY:+-e GACAST_RELEASE_KEY} \
    ${GACAST_RELEASE_REPO:+-e GACAST_RELEASE_REPO} \
    -w /src/gacast "$image" \
    cargo build --release --locked -p gacast
  bin=$out/build/release/gacast
fi

# Lay out the AppDir.
appdir=$out/AppDir
rm -rf "$appdir"
install -Dm755 "$bin" "$appdir/usr/bin/gacast"
# Keep the symbol table: the release profile keeps it so a panic's backtrace in the log
# names functions. A full strip turns every frame into <unknown>.
strip --strip-debug "$appdir/usr/bin/gacast"
install -Dm644 "packaging/$id.desktop" "$appdir/usr/share/applications/$id.desktop"
install -Dm644 "packaging/$id.svg" "$appdir/usr/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "packaging/$id.metainfo.xml" "$appdir/usr/share/metainfo/$id.metainfo.xml"
cp "packaging/$id.desktop" "packaging/$id.svg" "$appdir/"
ln -s "$id.svg" "$appdir/.DirIcon"
cat >"$appdir/AppRun" <<'APPRUN'
#!/bin/sh
here=$(dirname "$(readlink -f "$0")")
exec "$here/usr/bin/gacast" "$@"
APPRUN
chmod 755 "$appdir/AppRun"

# Package it.
# fetch URL SHA256 FILE: download once into target/appimage/tools and check the hash.
# In container mode the build image's curl downloads it, so a host proxy or CA bundle
# that rejects GitHub does not matter.
fetch() {
  [ -x "$3" ] && return
  mkdir -p "$(dirname "$3")"
  if [ "$mode" = host ]; then
    curl -fsSL -o "$3.part" "$1"
  else
    "$engine" run --rm "$image" curl -fsSL "$1" >"$3.part"
  fi
  echo "$2  $3.part" | sha256sum -c --quiet
  chmod 755 "$3.part"
  mv "$3.part" "$3"
}
tool=${APPIMAGETOOL:-}
if [ -z "$tool" ]; then
  tool=$out/tools/appimagetool-$tool_version-$arch.AppImage
  fetch "https://github.com/AppImage/appimagetool/releases/download/$tool_version/appimagetool-$arch.AppImage" \
    "$tool_sha256" "$tool"
fi
# appimagetool would download the latest runtime itself, with its own HTTP client that
# ignores the system's proxy and CA settings. A pinned one also makes builds repeatable.
runtime=${APPIMAGE_RUNTIME:-}
if [ -z "$runtime" ]; then
  runtime=$out/tools/runtime-$runtime_version-$arch
  fetch "https://github.com/AppImage/type2-runtime/releases/download/$runtime_version/runtime-$arch" \
    "$runtime_sha256" "$runtime"
fi
appimage=${APPIMAGE_OUT:-$out/gacast-$version-$arch.AppImage}
mkdir -p "$(dirname "$appimage")"
rm -f "$appimage"
# appimagetool's own AppStream check (--no-appstream turns it off) may go online; this one
# does not.
if command -v appstreamcli >/dev/null; then
  appstreamcli validate --no-net "packaging/$id.metainfo.xml"
fi
# Extract-and-run: no FUSE needed on the build machine.
ARCH=$arch VERSION="$version-$rev" APPIMAGE_EXTRACT_AND_RUN=1 \
  "$tool" --no-appstream --runtime-file "$runtime" "$appdir" "$appimage"
echo "Built $appimage"
