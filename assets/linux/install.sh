#!/bin/sh
# Installs Patina from an unpacked release archive for the current user:
#   ~/.local/bin/patina, a desktop launcher and icons. No root needed.
#   ./install.sh              install (or update in place)
#   ./install.sh --uninstall  remove what install.sh put there
# PREFIX=/usr/local sudo -E ./install.sh installs system-wide instead.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
prefix=${PREFIX:-"$HOME/.local"}
bin="$prefix/bin"
share="$prefix/share"
apps="$share/applications"
icons="$share/icons/hicolor"
doc="$share/doc/patina"

refresh() {
    command -v update-desktop-database >/dev/null 2>&1 &&
        update-desktop-database -q "$apps" 2>/dev/null || true
    command -v gtk-update-icon-cache >/dev/null 2>&1 &&
        gtk-update-icon-cache -q -t "$icons" 2>/dev/null || true
    # KDE Plasma picks up new launchers after a cache rebuild.
    command -v kbuildsycoca6 >/dev/null 2>&1 && kbuildsycoca6 >/dev/null 2>&1 || true
    command -v kbuildsycoca5 >/dev/null 2>&1 && kbuildsycoca5 >/dev/null 2>&1 || true
}

if [ "${1:-}" = "--uninstall" ]; then
    rm -f "$bin/patina" "$apps/patina.desktop"
    rm -f "$icons"/*/apps/patina.png "$icons/scalable/apps/patina.svg"
    rm -rf "$doc"
    refresh
    echo "Patina removed from $prefix (settings in ~/.config/patina are kept)."
    exit 0
fi

mkdir -p "$bin" "$apps" "$doc"
install -m 755 "$here/patina" "$bin/patina"
for dir in "$here"/icons/hicolor/*/apps; do
    size=$(basename "$(dirname "$dir")")
    mkdir -p "$icons/$size/apps"
    cp "$dir"/* "$icons/$size/apps/"
done
# The launcher runs the absolute path, so it works even when ~/.local/bin
# is not on the PATH of the desktop session.
sed "s|^Exec=patina|Exec=$bin/patina|" "$here/patina.desktop" > "$apps/patina.desktop"
chmod 644 "$apps/patina.desktop"
for f in LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES THIRD_PARTY_LICENSES.txt; do
    [ -f "$here/$f" ] && cp "$here/$f" "$doc/"
done
refresh

echo "Installed $("$bin/patina" --version 2>/dev/null | head -n1 || echo Patina) to $bin/patina"
case ":$PATH:" in
    *":$bin:"*) ;;
    *) echo "Note: $bin is not on your PATH; the desktop launcher works anyway." ;;
esac
