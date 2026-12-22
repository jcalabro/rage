#!/usr/bin/env bash
# Compare our answers from the endgame tables with Fathom's, on all cores.
# usage: scripts/check_tables.sh <positions of each table> <seed>
set -euo pipefail
cd "$(dirname "$0")/.."
count=$1 seed=$2
lab=target/x86_64-unknown-linux-gnu/release/rage-lab
check=target/check-endings
./scripts/env.sh reference cc -O2 -w -std=gnu17 -I data/fathom tools/endings.c -o "$check" -lpthread
parts=$(nproc)
running=()
for part in $(seq 0 $((parts - 1))); do
    (nice "$lab" endings --tables data/tb --count "$count" --seed "$seed" \
        --part "$part" --parts "$parts" 2>/dev/null | nice "$check" data/tb) &
    running+=($!)
done
status=0
for job in "${running[@]}"; do wait "$job" || status=1; done
exit "$status"
