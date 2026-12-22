#!/usr/bin/env bash
# Runs a command inside a pinned dev shell: scripts/env.sh <shell> <command...>
# The shell's environment is cached under target/, so repeat calls cost a few milliseconds.
set -euo pipefail
shell=$1; shift
[[ "${RAGE_SHELL:-}" == "$shell" ]] && exec "$@"
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
cache=$root/target/env
key=$(cat "$root/flake.nix" "$root/flake.lock" "$root/rust-toolchain.toml" | sha256sum | cut -c1-16)
file=$cache/$shell-$key.sh
if [[ ! -s $file ]]; then
    mkdir -p "$cache"
    tmp=$file.$$
    (cd "$root" && nix --extra-experimental-features 'nix-command flakes' \
        print-dev-env --profile "$cache/$shell-profile" ".#$shell" > "$tmp")
    mv -f "$tmp" "$file"
fi
set +u
# shellcheck disable=SC1090
source "$file"
set -u
exec "$@"
