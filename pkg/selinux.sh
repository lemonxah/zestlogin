#!/bin/bash
set -euo pipefail

USAGE="usage: pkg/selinux.sh install | remove"
RULES="$(cd "$(dirname "$0")/.." && pwd)/data/selinux/zestlogin.cil"
FILES=(/usr/bin/zestlogin /usr/lib/zestlogin /var/lib/zestlogin)

command -v semodule >/dev/null && selinuxenabled || exit 0
case "${1:?$USAGE}" in
    install)
        semodule -X 200 -i "$RULES"
        restorecon -R "${FILES[@]}"
        ;;
    remove)
        ! semodule -l | grep -x zestlogin >/dev/null || semodule -X 200 -r zestlogin
        [ ! -e /var/lib/zestlogin ] || restorecon -R /var/lib/zestlogin
        ;;
    *) echo "$USAGE" >&2; exit 1 ;;
esac
