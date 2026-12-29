#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "this needs root: sudo ./uninstall.sh" >&2; exit 1; }
if systemctl is-enabled --quiet zestlogin 2>/dev/null; then
    echo "zestlogin is the login manager. Disable it and enable another one first" >&2
    exit 1
fi
pkg/unstage.sh /usr
pkg/selinux.sh remove
[ ! -d /run/systemd/system ] || systemctl daemon-reload
echo "zestlogin and zestsecrets are removed. /etc/zestlogin, /var/lib/zestlogin and /var/lib/zestsecrets are kept."
