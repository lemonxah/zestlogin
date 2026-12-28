#!/bin/bash
set -euo pipefail

usage() {
    cat >&2 <<'EOT'
Choose where zestwall-engine, a library of zestshell, comes from.

usage: just engine [REV | --local]

  REV       A commit of zestshell on GitHub, default: the newest one of main
  --local   The folder ../zestshell, to change both together. Such a version
            cannot be released.
EOT
    exit 1
}

URL="https://github.com/lemonxah/zestshell"
cd "$(dirname "$0")/.."
case "${1:-}" in
    --local) ROOT='path = "../zestshell/crates/wallpaper-engine"' SETTINGS='path = "../../zestshell/crates/wallpaper-engine"' ;;
    "" | [0-9a-f]*)
        REV="${1:-$(git ls-remote "$URL" refs/heads/main | cut -f1)}"
        [[ "$REV" =~ ^[0-9a-f]{40}$ ]] || { echo "give a commit of $URL with 40 digits" >&2; exit 1; }
        ROOT="git = \"$URL\", rev = \"$REV\"" SETTINGS="$ROOT"
        ;;
    *) usage ;;
esac
sed -i "s|^zestwall-engine = .*|zestwall-engine = { $ROOT }|" Cargo.toml
sed -i "s|^zestwall-engine = .*|zestwall-engine = { $SETTINGS }|" settings/Cargo.toml
cargo metadata --format-version 1 >/dev/null
echo "zestwall-engine = { $ROOT }"
