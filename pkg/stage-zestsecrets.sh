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
DATA="$ROOT/zestsecrets/data"
UNITS="$DEST/lib/systemd/user"
install -Dm644 -t "$UNITS" "$DATA"/zestsecrets.{service,socket}
install -d "$UNITS/default.target.wants" "$UNITS/sockets.target.wants"
ln -sfn ../zestsecrets.service "$UNITS/default.target.wants/zestsecrets.service"
ln -sfn ../zestsecrets.socket "$UNITS/sockets.target.wants/zestsecrets.socket"
install -Dm644 -t "$DEST/share/dbus-1/services" "$DATA"/org.*.service
install -Dm644 -t "$DEST/share/polkit-1/actions" "$DATA/org.zest.Secrets.policy"
install -Dm644 -t "$DEST/share/xdg-desktop-portal/portals" "$DATA/zestsecrets.portal"
install -Dm644 "$DATA/zestshell-settings.toml" "$DEST/share/zestshell/settings/zestsecrets.toml"
install -Dm644 "$ROOT/zestsecrets/README.md" "$DEST/share/doc/zestsecrets/README.md"
