#!/usr/bin/env bash
# Build the engine for this kind of machine and keep the binary under data/lab/bin.
# usage: scripts/snapshot.sh <name> [features] [git revision]
set -euo pipefail
cd "$(dirname "$0")/.."
name=$1 features=${2:-} revision=${3:-}
# The best that this machine can run, as our opponents do.
if grep -q avx512_vnni /proc/cpuinfo; then best=x86-64-avx512; else best=x86-64-v3; fi
cpu=${RAGE_CPU:-$best}
source=$PWD built=$PWD/target/play-$cpu
if [ -n "$revision" ]; then
    source=$(mktemp -d)
    # In a shared folder cargo takes what was built from the other revision for up to date.
    built=$source/target
    trap 'git worktree remove --force "$source"' EXIT
    git worktree add -q --detach "$source" "$revision"
fi
flags=$(./scripts/env.sh default python3 scripts/rustflags.py "$cpu")
CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS=$flags \
    RUSTC_WRAPPER=$PWD/scripts/rustc_old_start.sh ./scripts/env.sh default \
    cargo build -q --release --bin rage-chess --features "$features" \
    --manifest-path "$source/Cargo.toml" --target-dir "$built"
mkdir -p data/lab/bin
# A running engine keeps its old file; writing over it would fail.
cp --remove-destination "$built/x86_64-unknown-linux-gnu/release/rage-chess" "data/lab/bin/$name"
echo "data/lab/bin/$name"
