#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')
WORK=target/package
ARCHIVE="$WORK/zestlogin-${VERSION/-/}.tar"
SHARED=../zestshell
LOCAL=$(grep -c '^zestwall-engine = { path' Cargo.toml || true)
if [ "$LOCAL" = 1 ] && [ ! -f "$SHARED/crates/wallpaper-engine/Cargo.toml" ]; then
    echo "zestshell is needed beside this folder: git clone https://github.com/lemonxah/zestshell $SHARED" >&2
    exit 1
fi
mkdir -p "$WORK"
cp pkg/arch/zestlogin/PKGBUILD "$WORK/PKGBUILD"
git ls-files --cached --others --exclude-standard -z |
    tar --null --files-from=- --transform "s|^|zestlogin-$VERSION/|" -cf "$ARCHIVE"
if [ "$LOCAL" = 1 ]; then
    tar --append --file "$ARCHIVE" --transform "s|^|zestshell/|" \
        --directory "$SHARED" Cargo.toml LICENSE crates/wallpaper-engine
fi
gzip --force "$ARCHIVE"
cd "$WORK"
OLD="src/zestlogin-$VERSION"
[ ! -d "$OLD" ] || find "$OLD" -mindepth 1 -maxdepth 1 ! -name target -exec rm -rf {} +
makepkg --force --nodeps --noconfirm
makepkg --packagelist
