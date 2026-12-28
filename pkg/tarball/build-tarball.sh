#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/../.."
[ "${ZESTLOGIN_INNER:-}" = 1 ] || exec pkg/container.sh tarball "${1:-ubuntu:22.04}" pkg/tarball/build-tarball.sh

VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')
NAME="zestlogin-$VERSION-linux-$(uname -m)"
OUT="$PWD/target/packages"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
TREE="$WORK/$NAME"

cargo build --workspace --release --locked
mkdir -p "$TREE/zestsecrets" "$OUT"
install -Dm755 -t "$TREE/bin" "$CARGO_TARGET_DIR"/release/{zestlogin,zestlogin-compositor,zestlogin-settings,zestsecrets,libpam_zestsecrets.so}
install -Dm755 -t "$TREE/pkg" pkg/stage.sh pkg/stage-zestsecrets.sh pkg/unstage.sh pkg/selinux.sh
install -m755 pkg/tarball/install.sh pkg/tarball/uninstall.sh "$TREE/"
cp -r data "$TREE/data"
cp -r zestsecrets/data zestsecrets/README.md "$TREE/zestsecrets/"
install -m644 LICENSE README.md "$TREE/"

tar -C "$WORK" --sort=name --owner=0 --group=0 --numeric-owner -cf - "$NAME" | xz -T0 -6 > "$OUT/$NAME.tar.xz"
echo "$OUT/$NAME.tar.xz"
