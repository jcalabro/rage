#!/usr/bin/env bash
# Build the engine for this kind of machine and keep the binary under data/lab/bin.
# usage: scripts/snapshot.sh <name> [features] [git revision]
set -euo pipefail
cd "$(dirname "$0")/.."
name=$1 features=${2:-} revision=${3:-}
cpu=${RAGE_CPU:-x86-64-v3}
source=$PWD
if [ -n "$revision" ]; then
    source=$(mktemp -d)
    trap 'git worktree remove --force "$source"' EXIT
    git worktree add -q --detach "$source" "$revision"
fi
flags=$(./scripts/env.sh default python3 scripts/rustflags.py "$cpu")
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS=$flags ./scripts/env.sh default \
    cargo build -q --release --bin rage-chess --features "$features" \
    --manifest-path "$source/Cargo.toml" --target-dir "target/$cpu"
mkdir -p data/lab/bin
# A running engine keeps its old file; writing over it would fail.
cp --remove-destination "target/$cpu/x86_64-unknown-linux-gnu/release/rage-chess" "data/lab/bin/$name"
echo "data/lab/bin/$name"
