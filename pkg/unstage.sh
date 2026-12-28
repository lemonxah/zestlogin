#!/bin/bash
set -euo pipefail

cd "${1:?usage: pkg/unstage.sh DESTINATION}"
rm -f bin/zestlogin \
    lib/pam.d/zestlogin{,-greeter,-kwallet,-lock} \
    lib/systemd/system/zestlogin.service \
    lib/{sysusers.d,tmpfiles.d}/zestlogin.conf \
    share/dbus-1/services/org.zest.Login.service \
    share/polkit-1/actions/org.zest.Login.policy \
    share/zestshell/settings/zestlogin.toml
rm -f bin/zestsecrets \
    lib/systemd/user/zestsecrets.{service,socket} \
    lib/security/pam_zestsecrets.so \
    lib/x86_64-linux-gnu/security/pam_zestsecrets.so \
    lib64/security/pam_zestsecrets.so
rm -rf lib/zestlogin share/zestlogin share/doc/zestlogin share/doc/zestsecrets
