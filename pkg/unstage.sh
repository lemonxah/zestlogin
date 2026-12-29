#!/bin/bash
set -euo pipefail

cd "${1:?usage: pkg/unstage.sh DESTINATION}"
rm -f bin/zestlogin \
    lib/pam.d/zestlogin{,-autologin,-fingerprint,-greeter,-kwallet,-lock} \
    lib/systemd/system/zestlogin.service \
    lib/{sysusers.d,tmpfiles.d}/zestlogin.conf \
    share/dbus-1/services/org.zest.Login.service \
    share/polkit-1/actions/org.zest.Login.policy \
    share/zestshell/settings/zestlogin.toml
rm -f bin/zestsecrets \
    lib/systemd/user/zestsecrets.{service,socket} \
    lib/systemd/user/default.target.wants/zestsecrets.service \
    lib/systemd/user/sockets.target.wants/zestsecrets.socket \
    share/dbus-1/services/org.zest.Secrets.service \
    share/dbus-1/services/org.freedesktop.impl.portal.desktop.zestsecrets.service \
    share/polkit-1/actions/org.zest.Secrets.policy \
    share/xdg-desktop-portal/portals/zestsecrets.portal \
    share/zestshell/settings/zestsecrets.toml \
    lib/security/pam_zestsecrets.so \
    lib/x86_64-linux-gnu/security/pam_zestsecrets.so \
    lib64/security/pam_zestsecrets.so
rm -rf lib/zestlogin share/zestlogin share/doc/zestlogin share/doc/zestsecrets
