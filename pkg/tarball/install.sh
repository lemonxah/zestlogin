#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")"
[ "$(id -u)" = 0 ] || { echo "the login service needs root: sudo ./install.sh" >&2; exit 1; }
pkg/stage.sh /usr bin
pkg/stage-zestsecrets.sh /usr bin
systemd-sysusers zestlogin.conf
systemd-tmpfiles --create zestlogin.conf
pkg/selinux.sh install
[ ! -d /run/systemd/system ] || systemctl daemon-reload
echo "zestlogin is installed. The login manager is not changed. README.md has the commands for that."
