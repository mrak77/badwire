#!/bin/bash
set -e

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PROJECT_DIR="$(dirname "$SCRIPT_DIR")"
cd "$PROJECT_DIR"

APP_NAME="badwire"
BIN_NAME="badwire"
VERSION="${VERSION:-$(sed -nE 's/^version[[:space:]]*=[[:space:]]*"([^"]+)".*/\1/p' Cargo.toml | head -1)}"
if [ -z "$VERSION" ]; then
    echo "Error: cannot read version from Cargo.toml" >&2
    exit 1
fi
DIST_DIR="builds"
DEB_FILE="${BIN_NAME}_${VERSION}_amd64.deb"
ARCHIVE_FILE="${BIN_NAME}-${VERSION}.tar.gz"
PKGBUILD_FILE="PKGBUILD"

echo "=== Building $APP_NAME ==="

mkdir -p "$DIST_DIR"

# 1. Бинарник
if [ ! -f "target/release/$APP_NAME" ]; then
    echo "Building release binary..."
    cargo build --release
else
    echo "Binary already exists."
fi

# 2. Deb-пакет
if [ -f "scripts/build-deb.sh" ]; then
    echo "Building .deb package..."
    bash scripts/build-deb.sh
else
    echo "WARNING: scripts/build-deb.sh not found, skipping .deb"
fi

# 3. Архив исходников (исключая лишнее)
echo "Creating source archive $ARCHIVE_FILE..."
git archive --format=tar.gz --prefix="${BIN_NAME}-${VERSION}/" --output="$DIST_DIR/$ARCHIVE_FILE" HEAD

if [ -f "$PKGBUILD_FILE" ]; then
    echo "Updating PKGBUILD..."
    sed -i "s/^pkgver=.*/pkgver=$VERSION/" "$PKGBUILD_FILE"

    TAG_URL="https://github.com/mrak77/badwire/archive/refs/tags/v${VERSION}.tar.gz"
    TAG_TARBALL="$DIST_DIR/v${VERSION}.tar.gz"
    if curl -fsSL "$TAG_URL" -o "$TAG_TARBALL"; then
        SHA256=$(sha256sum "$TAG_TARBALL" | awk '{print $1}')
        echo "SHA256 of tag tarball: $SHA256"
        if grep -q '^sha256sums=' "$PKGBUILD_FILE"; then
            sed -i "s/^sha256sums=.*/sha256sums=('$SHA256')/" "$PKGBUILD_FILE"
        else
            sed -i "/^source=/a sha256sums=('$SHA256')" "$PKGBUILD_FILE"
        fi
    else
        echo "WARNING: tag v$VERSION not found on GitHub ($TAG_URL);"
        echo "         sha256sums in PKGBUILD not updated (release workflow syncs them)."
    fi
else
    echo "Error: PKGBUILD not found in project root" >&2
    exit 1
fi

echo ""
echo "=== Done ==="
echo "Source archive: $DIST_DIR/$ARCHIVE_FILE"
echo "Deb package:    $DIST_DIR/$DEB_FILE (if built)"
echo "PKGBUILD:       $PKGBUILD_FILE (updated with SHA256)"
echo ""