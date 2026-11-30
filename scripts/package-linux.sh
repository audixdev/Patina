#!/usr/bin/env bash
# Packs a built `patina` binary into a release archive:
#   patina-<version>-linux-<arch>.tar.gz (+ .sha256) in target/dist/
# containing the binary, the desktop launcher, icons, install.sh and the
# license texts.
#
#   scripts/package-linux.sh [BINARY]   (default: target/release/patina)
#
# Needs `rsvg-convert` (librsvg) to rasterize the icons and python3 for
# the license bundle. Release builds come from CI (.github/workflows/
# release.yml): a binary built in nix-shell links against /nix/store and
# only runs there.
set -euo pipefail

cd "$(dirname "$0")/.."
bin=${1:-target/release/patina}
[ -x "$bin" ] || { echo "no binary at $bin (cargo build --release -p patina-app)" >&2; exit 1; }
command -v rsvg-convert >/dev/null || { echo "rsvg-convert not found (librsvg)" >&2; exit 1; }

version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -n1)
arch=$(uname -m)
name="patina-$version-linux-$arch"
dist=target/dist
stage="$dist/$name"
rm -rf "$stage"
mkdir -p "$stage"

install -m 755 "$bin" "$stage/patina"
strip "$stage/patina" 2>/dev/null || true
install -m 644 assets/linux/patina.desktop "$stage/"
install -m 755 assets/linux/install.sh "$stage/"
install -m 644 LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES "$stage/"
python3 scripts/third-party-licenses.py -o "$stage/THIRD_PARTY_LICENSES.txt"

# Icons: the simplified mark below 48 px (docs/brand.md), the full one above.
for size in 16 24 32 48 64 128 256 512; do
    src=assets/brand/icon.svg
    [ "$size" -lt 48 ] && src=assets/brand/icon-small.svg
    dir="$stage/icons/hicolor/${size}x${size}/apps"
    mkdir -p "$dir"
    rsvg-convert -w "$size" -h "$size" "$src" -o "$dir/patina.png"
done
mkdir -p "$stage/icons/hicolor/scalable/apps"
cp assets/brand/icon.svg "$stage/icons/hicolor/scalable/apps/patina.svg"

cat > "$stage/README.txt" <<TXT
Patina $version for Linux ($arch)

  ./install.sh              installs to ~/.local (binary, launcher, icons)
  ./install.sh --uninstall  removes it again
  ./patina [PATH]           runs it without installing

Needs glibc 2.35 or newer and the usual desktop libraries (Wayland or X11,
libxkbcommon, Vulkan or OpenGL, fontconfig).
TXT

tar -C "$dist" -czf "$dist/$name.tar.gz" "$name"
(cd "$dist" && sha256sum "$name.tar.gz" > "$name.tar.gz.sha256")
echo "$dist/$name.tar.gz"
