#!/usr/bin/env bash
# Unpack the crates.io crates gacast patches and apply patches/<crate>-<version>.patch to each.
#
#   scripts/patch-crates.sh                 unpack and patch whatever is missing or out of date
#   scripts/patch-crates.sh --diff <crate>  rewrite patches/<crate>-*.patch from your edits
#                                           in .patched/<crate>
#
# The patched sources land in .patched/<crate>, which the root Cargo.toml points
# [patch.crates-io] at. Cargo cannot apply patch files itself, so run this once after a
# clone and again whenever a file in patches/ changes. scripts/*.sh and CI run it for you.
#
# Each patch file starts with free text and a "sha256: <hex>" line, the checksum crates.io
# lists for the .crate file. The tarball comes from cargo's download cache when it is there,
# otherwise from static.crates.io, and is checked against that line either way.
#
# Edits made in .patched/<crate> are thrown away when its patch changes. To change a patch,
# edit .patched/<crate>, run --diff, and commit the patch file.
#
# Needs bash, curl, tar, patch, diff and sha256sum or shasum.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
patches=$root/patches
out=$root/.patched
stamp_name=.gacast-patch-sha256

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1
  fi
}

# Print the path of a verified <crate>-<version>.crate, downloading it into $2 if needed.
fetch() {
  local name=$1 tmp=$2 want=$3 file
  for file in "${CARGO_HOME:-$HOME/.cargo}"/registry/cache/*/"$name.crate"; do
    if [ -f "$file" ] && [ "$(sha256 "$file")" = "$want" ]; then
      echo "$file"
      return
    fi
  done
  local crate=${name%-*} version=${name##*-}
  file=$tmp/$name.crate
  curl -fsSL --retry 3 -o "$file" "https://static.crates.io/crates/$crate/$crate-$version.crate"
  local got
  got=$(sha256 "$file")
  if [ "$got" != "$want" ]; then
    echo "$name.crate has sha256 $got, the patch file expects $want." >&2
    exit 1
  fi
  echo "$file"
}

# Unpack the pristine crate for patch file $1 into $2/a.
unpack() {
  local patch=$1 tmp=$2 name want crate
  name=$(basename "$patch" .patch)
  want=$(sed -n 's/^sha256: *\([0-9a-f]\{64\}\) *$/\1/p' "$patch" | head -n1)
  [ -n "$want" ] || { echo "$patch has no \"sha256: <hex>\" line." >&2; exit 1; }
  crate=$(fetch "$name" "$tmp" "$want")
  tar -xzf "$crate" -C "$tmp"
  mv "$tmp/$name" "$tmp/a"
}

if [ "${1:-}" = "--diff" ]; then
  crate=${2:?usage: scripts/patch-crates.sh --diff <crate>}
  set -- "$patches/$crate"-*.patch
  [ $# = 1 ] && [ -f "$1" ] || { echo "Expected one patches/$crate-<version>.patch." >&2; exit 1; }
  patch=$1
  [ -d "$out/$crate" ] || { echo "No $out/$crate to diff, run without --diff first." >&2; exit 1; }
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  unpack "$patch" "$tmp"
  cp -R "$out/$crate" "$tmp/b"
  rm -f "$tmp/b/$stamp_name"
  # Keep the free text, replace everything from the first diff on. Timestamps are dropped
  # from the ---/+++ lines so the patch only changes when the code does.
  sed '/^diff /,$d' "$patch" >"$tmp/new.patch"
  (cd "$tmp" && LC_ALL=C command diff -ruN a b || [ $? = 1 ]) |
    sed -E 's/^(---|\+\+\+) ([^	]*)	.*/\1 \2/' >>"$tmp/new.patch"
  mv "$tmp/new.patch" "$patch"
  sha256 "$patch" >"$out/$crate/$stamp_name"
  echo "Wrote ${patch#"$root"/}."
  exit 0
fi

[ $# = 0 ] || { sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }

for patch in "$patches"/*.patch; do
  [ -f "$patch" ] || continue
  name=$(basename "$patch" .patch)
  crate=${name%-*}
  dest=$out/$crate
  sum=$(sha256 "$patch")
  if [ -f "$dest/$stamp_name" ] && [ "$(cat "$dest/$stamp_name")" = "$sum" ]; then
    continue
  fi

  tmp=$(mktemp -d)
  unpack "$patch" "$tmp"
  # --fuzz 0: a patch that no longer fits should fail here, not apply somewhere else.
  patch -s -p1 -F 0 -d "$tmp/a" -i "$patch"
  echo "$sum" >"$tmp/a/$stamp_name"
  mkdir -p "$out"
  rm -rf "$dest"
  mv "$tmp/a" "$dest"
  rm -rf "$tmp"
  echo "Patched $name into ${dest#"$root"/}."
done
