#!/usr/bin/env bash
# Play one network against another in the engine as it is now.
# usage: scripts/try_net.sh <new.net> <old.net> [rage-lab options]
set -euo pipefail
cd "$(dirname "$0")/.."
new=$1 old=$2
shift 2
for net in "$new" "$old"; do
    name=net-$(basename "$net" .net)
    RAGE_NET=$(realpath "$net") ./scripts/snapshot.sh "$name" > /dev/null 2> target/snapshot.log ||
        { grep -A5 "^error" target/snapshot.log; exit 1; }
done
# Games are made at all hours; they can wait for a moment.
trap 'pkill -CONT -x rage-data || true' EXIT
pkill -STOP -x rage-data || true
data/lab/bin/rage-lab match --new "data/lab/bin/net-$(basename "$new" .net)" \
    --old "data/lab/bin/net-$(basename "$old" .net)" --test 0,8 --risk 0.05,0.2 --pairs 4000 \
    --log lab/results.jsonl --faults data/lab/faults.txt \
    --note "net $(basename "$new" .net) against $(basename "$old" .net)" "$@"
