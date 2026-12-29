#!/bin/bash
set -euo pipefail

cd "$(dirname "$0")/.."
[ $# -gt 0 ] || { echo "usage: pkg/try.sh IMAGE..." >&2; exit 1; }
ENGINE=$(command -v podman || command -v docker || true)
[ -n "$ENGINE" ] || { echo "podman or docker is required" >&2; exit 1; }
VERSION=$(grep '^version' Cargo.toml | head -1 | sed 's/.*"\(.*\)".*/\1/')

inside() {
    set -Eeuo pipefail
    trap 'echo "FAILED on $IMAGE: $BASH_COMMAND" >&2' ERR
    export DEBIAN_FRONTEND=noninteractive
    fails() {
        if "$@"; then
            return 1
        fi
    }
    installed() {
        [ "$(zestlogin --version)" = "zestlogin $EXPECTED" ]
        [ "$(zestsecrets --version)" = "zestsecrets $EXPECTED" ]
        for program in /usr/lib/zestlogin/compositor /usr/lib/zestlogin/settings "$(ls /usr/lib*/security/pam_zestsecrets.so /usr/lib/*/security/pam_zestsecrets.so 2>/dev/null | head -1)"; do
            fails eval 'ldd "$program" | grep "not found"'
        done
        [ "$(stat -c %U /var/lib/zestlogin/state)" = zestlogin ]
        [ -s /usr/lib/systemd/system/zestlogin.service ]
        [ ! -e /etc/systemd/system/display-manager.service ]
        id tester >/dev/null 2>&1 || useradd -m tester
        echo tester:orange | chpasswd
        cat > /tmp/password.py <<'PY'
import ctypes, sys

class Message(ctypes.Structure):
    _fields_ = [("style", ctypes.c_int), ("text", ctypes.c_char_p)]

class Response(ctypes.Structure):
    _fields_ = [("text", ctypes.c_void_p), ("code", ctypes.c_int)]

Talk = ctypes.CFUNCTYPE(ctypes.c_int, ctypes.c_int, ctypes.POINTER(ctypes.POINTER(Message)), ctypes.POINTER(ctypes.POINTER(Response)), ctypes.c_void_p)

class Conversation(ctypes.Structure):
    _fields_ = [("talk", Talk), ("data", ctypes.c_void_p)]

libc, pam = ctypes.CDLL("libc.so.6"), ctypes.CDLL("libpam.so.0")
libc.calloc.restype = libc.strdup.restype = ctypes.c_void_p
rules, password = sys.argv[1:]

@Talk
def talk(count, messages, answers, _):
    space = libc.calloc(count, ctypes.sizeof(Response))
    answers[0] = ctypes.cast(space, ctypes.POINTER(Response))
    for place in range(count):
        if messages[place].contents.style in (1, 2):
            answers[0][place].text = libc.strdup(password.encode())
    return 0

handle = ctypes.c_void_p()
conversation = Conversation(talk, None)
assert pam.pam_start(rules.encode(), b"tester", ctypes.byref(conversation), ctypes.byref(handle)) == 0
sys.exit(pam.pam_authenticate(handle, 0) or pam.pam_acct_mgmt(handle, 0))
PY
        command -v python3 >/dev/null || apt-get install -y -qq python3 >/dev/null 2>&1 || dnf install -y -q python3 >/dev/null
        for rules in zestlogin zestlogin-kwallet zestlogin-lock; do
            python3 -I /tmp/password.py "$rules" orange
            fails python3 -I /tmp/password.py "$rules" lemon
        done
        python3 -I /tmp/password.py zestlogin-autologin none
        fails python3 -I /tmp/password.py zestlogin-fingerprint orange
        echo "OK $1 on $IMAGE"
    }
    . /etc/os-release
    shopt -s nullglob
    tried=
    release="$ID${VERSION_ID%%.*}"
    if [ "$ID" = ubuntu ]; then
        [ "${VERSION_ID%%.*}" -ge 24 ] && release=debian13 || release=debian12
    fi
    debs=(/packages/*"-${release}"_*.deb)
    if [ "$ID" != fedora ] && [ ${#debs[@]} -gt 0 ]; then
        apt-get update -qq
        apt-get install -y -qq --no-install-recommends "${debs[@]}" >/dev/null 2>&1
        installed deb
        apt-get remove -y -qq zestlogin zestsecrets >/dev/null 2>&1
        tried=1
    fi
    rpms=(/packages/*.rpm)
    if [ "$ID" = fedora ] && [ ${#rpms[@]} -gt 0 ]; then
        dnf install -y -q --setopt=install_weak_deps=False "${rpms[@]}" >/dev/null
        systemd-tmpfiles --create zestlogin.conf
        installed rpm
        dnf remove -y -q --no-autoremove zestlogin zestsecrets >/dev/null
        tried=1
    fi
    tarball=(/packages/*.tar.xz)
    if [ ${#tarball[@]} -gt 0 ]; then
        if [ "$ID" = fedora ]; then
            dnf install -y -q fontconfig libinput libseat libxkbcommon mesa-libgbm pam systemd >/dev/null
        else
            apt-get update -qq
            apt-get install -y -qq --no-install-recommends fontconfig libgbm1 libinput10 libpam-systemd libseat1 libxkbcommon0 systemd xz-utils >/dev/null 2>&1
        fi
        mkdir -p /tmp/tree
        tar -xJf "${tarball[0]}" -C /tmp/tree
        /tmp/tree/*/install.sh
        installed tarball
        /tmp/tree/*/uninstall.sh
        [ ! -e /usr/bin/zestlogin ] && [ ! -e /usr/bin/zestsecrets ]
        tried=1
    fi
    [ -n "$tried" ] || { echo "no package for $IMAGE in target/packages" >&2; exit 1; }
}

for image in "$@"; do
    "$ENGINE" run --rm -v "$PWD/target/packages:/packages:ro,Z" -e "IMAGE=$image" -e "EXPECTED=$VERSION" \
        "$image" bash -c "$(declare -f inside); inside"
done
