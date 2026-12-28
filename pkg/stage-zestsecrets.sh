#!/bin/bash
set -euo pipefail

USAGE="usage: [ZESTSECRETS_MODULES=lib/security] pkg/stage-zestsecrets.sh DESTINATION [RELEASE_DIR]"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:?$USAGE}"
BUILD="${2:-$ROOT/target/release}"

modules() {
    for folder in lib/x86_64-linux-gnu lib lib64; do
        [ ! -e "/usr/$folder/security/pam_unix.so" ] || { echo "$folder/security"; return; }
    done
}

MODULES="${ZESTSECRETS_MODULES:-$(modules)}"
[ -n "$MODULES" ] || { echo "the folder of the PAM modules is not known. $USAGE" >&2; exit 1; }

install -Dm755 "$BUILD/zestsecrets" "$DEST/bin/zestsecrets"
install -Dm755 "$BUILD/libpam_zestsecrets.so" "$DEST/$MODULES/pam_zestsecrets.so"
install -Dm644 -t "$DEST/lib/systemd/user" "$ROOT"/zestsecrets/data/zestsecrets.{service,socket}
install -Dm644 "$ROOT/zestsecrets/README.md" "$DEST/share/doc/zestsecrets/README.md"
