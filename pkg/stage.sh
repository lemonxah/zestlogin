#!/bin/bash
set -euo pipefail

USAGE="usage: [ZESTLOGIN_PAM=arch|debian|fedora] pkg/stage.sh DESTINATION [RELEASE_DIR]"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
DEST="${1:?$USAGE}"
BUILD="${2:-$ROOT/target/release}"

family() {
    if [ -e /etc/pam.d/common-auth ]; then
        echo debian
    elif [ -e /etc/pam.d/system-local-login ]; then
        echo arch
    elif [ -e /etc/pam.d/postlogin ]; then
        echo fedora
    fi
}

PAM="${ZESTLOGIN_PAM:-$(family)}"
[ -n "$PAM" ] && [ -d "$ROOT/data/pam/$PAM" ] || { echo "there are no PAM rules for this system. $USAGE" >&2; exit 1; }

install -Dm755 "$BUILD/zestlogin" "$DEST/bin/zestlogin"
install -Dm755 "$BUILD/zestlogin-compositor" "$DEST/lib/zestlogin/compositor"
install -Dm755 "$BUILD/zestlogin-settings" "$DEST/lib/zestlogin/settings"
install -Dm644 "$ROOT/data/org.zest.Login.service" "$DEST/share/dbus-1/services/org.zest.Login.service"
install -Dm644 "$ROOT/data/org.zest.Login.policy" "$DEST/share/polkit-1/actions/org.zest.Login.policy"
install -Dm644 "$ROOT/data/zestshell-settings.toml" "$DEST/share/zestshell/settings/zestlogin.toml"
install -Dm644 "$ROOT/data/config.toml" "$DEST/share/zestlogin/config.toml"
install -Dm644 -t "$DEST/share/zestlogin/console-sessions" "$ROOT"/data/console-sessions/*.desktop
install -Dm644 "$ROOT/data/zestlogin.service" "$DEST/lib/systemd/system/zestlogin.service"
install -Dm644 "$ROOT/data/sysusers.conf" "$DEST/lib/sysusers.d/zestlogin.conf"
install -Dm644 -t "$DEST/lib/pam.d" "$ROOT"/data/pam/zestlogin-{greeter,kwallet} "$ROOT/data/pam/$PAM"/zestlogin{,-lock}
install -Dm644 "$ROOT/data/tmpfiles.conf" "$DEST/lib/tmpfiles.d/zestlogin.conf"
install -Dm644 "$ROOT/README.md" "$DEST/share/doc/zestlogin/README.md"
