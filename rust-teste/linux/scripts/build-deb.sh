#!/usr/bin/env bash
# Build a standalone Debian/SCALEOS package (`wacos-gpui`) for the GPUI + Skia Linux desktop shell.
# Usage:
#   ./rust-teste/linux/scripts/build-deb.sh [--skip-build] [--version <ver>] [--out <dir>]
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
LINUX_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"
REPO_ROOT="$(cd "$LINUX_DIR/../.." && pwd)"

SKIP_BUILD=0
VERSION=""
OUT_DIR="$LINUX_DIR/dist"
PKG_NAME="wacos-gpui"

usage() {
    cat <<EOF
Usage: $0 [options]

Options:
  --skip-build       Package existing target/release/wacos-linux-gpui without rebuilding
  --version <ver>    Override Debian package version (default: <cargo_ver>+git<date>.<sha>)
  --out <dir>        Output directory for the .deb file (default: $LINUX_DIR/dist)
  -h, --help         Show this help
EOF
}

while (($# > 0)); do
    case "$1" in
        --skip-build) SKIP_BUILD=1; shift ;;
        --version) VERSION="${2:?}"; shift 2 ;;
        --out) OUT_DIR="${2:?}"; shift 2 ;;
        -h|--help) usage; exit 0 ;;
        *) echo "Unknown option: $1" >&2; usage; exit 2 ;;
    esac
done

command -v dpkg-deb >/dev/null || { echo "Missing dpkg-deb (install dpkg)" >&2; exit 1; }

if [[ ! -f "$REPO_ROOT/rust-teste/gpui/Cargo.toml" ]]; then
    echo "Error: GPUI submodule missing at rust-teste/gpui. Run:" >&2
    echo "  git -C \"$REPO_ROOT\" submodule update --init --recursive" >&2
    exit 1
fi

if [[ ! -d "$REPO_ROOT/icones" ]]; then
    echo "Error: Missing asset directory $REPO_ROOT/icones" >&2
    exit 1
fi

BIN_PATH="$LINUX_DIR/target/release/wacos-linux-gpui"
if (( SKIP_BUILD == 0 )); then
    export PATH="$HOME/.cargo/bin:$PATH"
    command -v cargo >/dev/null || { echo "Missing cargo in PATH" >&2; exit 1; }
    echo "==> Building wacos-linux-gpui (release, GPUI + Skia)..."
    # Run inside LINUX_DIR so rustup picks up rust-toolchain.toml cleanly.
    (cd "$LINUX_DIR" && cargo build --release -p wacos-gpui --bin wacos-linux-gpui)
fi

if [[ ! -x "$BIN_PATH" ]]; then
    echo "Error: Compiled binary not found at $BIN_PATH" >&2
    exit 1
fi

if [[ -z "$VERSION" ]]; then
    CARGO_VER="$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$LINUX_DIR/crates/wacos-gpui/Cargo.toml" | head -n1)"
    CARGO_VER="${CARGO_VER:-0.1.0}"
    GIT_SHA="$(git -C "$REPO_ROOT" rev-parse --short HEAD 2>/dev/null || echo "nogit")"
    VERSION="${CARGO_VER}+git$(date +%Y%m%d).${GIT_SHA}"
fi

ARCH="$(dpkg --print-architecture)"
STAGE="$(mktemp -d "${TMPDIR:-/tmp}/${PKG_NAME}-deb.XXXXXX")"
chmod 0755 "$STAGE"
trap 'rm -rf "$STAGE"' EXIT

install -d -m 0755 \
    "$STAGE/DEBIAN" \
    "$STAGE/opt/wacos-gpui/bin" \
    "$STAGE/usr/bin" \
    "$STAGE/usr/share/applications"

install -m 0755 "$BIN_PATH" "$STAGE/opt/wacos-gpui/bin/wacos-aios"
cp -a "$REPO_ROOT/icones" "$STAGE/opt/wacos-gpui/icones"
find "$STAGE/opt/wacos-gpui/icones" -type d -exec chmod 0755 {} +
find "$STAGE/opt/wacos-gpui/icones" -type f -exec chmod 0644 {} +

ln -s /opt/wacos-gpui/bin/wacos-aios "$STAGE/usr/bin/wacos-gpui"
ln -s /opt/wacos-gpui/bin/wacos-aios "$STAGE/usr/bin/wacos-aios"

cat >"$STAGE/usr/share/applications/wacos-gpui.desktop" <<'DESKTOP'
[Desktop Entry]
Type=Application
Name=WacOS Desktop Shell (GPUI · Skia)
Comment=GPU-accelerated GPUI + Skia desktop shell
Exec=/usr/bin/wacos-gpui --skia=gl
Icon=/opt/wacos-gpui/icones/tahoe/Finder.png
Terminal=false
Categories=System;Utility;
DESKTOP
chmod 0644 "$STAGE/usr/share/applications/wacos-gpui.desktop"

INSTALLED_KB="$(du -sk "$STAGE/opt" "$STAGE/usr" | awk '{s+=$1} END{print s}')"

cat >"$STAGE/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: x11
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_KB}
Maintainer: coderleex <coderleex@users.noreply.github.com>
Depends: libc6, libstdc++6, libglib2.0-0, libxkbcommon0, libxkbcommon-x11-0, libxcb1, libxcb-xkb1, libegl1, libgl1, libwayland-client0, libfontconfig1
Recommends: fonts-noto-cjk
Description: GPUI + Skia Linux desktop shell
 Hardware-accelerated GPUI desktop shell powered by Skia (EGL/OpenGL with
 CPU raster fallback), providing Dock, menu bar, Control Center, Spotlight,
 Launchpad, Settings, and Finder surfaces. Installs /opt/wacos-gpui/bin/wacos-aios
 for standalone preview or integration with aios-desktop.
EOF
chmod 0644 "$STAGE/DEBIAN/control"

mkdir -p "$OUT_DIR"
DEB_FILE="$OUT_DIR/${PKG_NAME}_${VERSION}_${ARCH}.deb"
echo "==> Packaging $DEB_FILE ..."
dpkg-deb --root-owner-group --build "$STAGE" "$DEB_FILE"

echo "==> Package built successfully:"
ls -lh "$DEB_FILE"
dpkg-deb -I "$DEB_FILE" | sed -n '/^ Package:/,$p'
