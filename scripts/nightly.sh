#!/usr/bin/env bash
# Do the improvements found in fast games hold in slow ones? Plays the committed engine against the
# last version that was confirmed, at 10+0.1. If it is better it becomes the confirmed one.
# usage: scripts/nightly.sh [rage-lab options]
set -euo pipefail
cd "$(dirname "$0")/.."
mark=lab/confirmed
now=$(git rev-parse HEAD)
last=$(cat "$mark")
if [ "$last" = "$now" ]; then
    echo "nothing new since $last"
    exit 0
fi
./scripts/snapshot.sh nightly-new "" "$now" > /dev/null
./scripts/snapshot.sh nightly-old "" "$last" > /dev/null
log=target/nightly.log
data/lab/bin/rage-lab match --new data/lab/bin/nightly-new --old data/lab/bin/nightly-old \
    --time 10+0.1 --test 0,5 --pairs 10000 --progress 300 --log lab/results.jsonl \
    --faults data/lab/faults.txt --note "nightly: ${now:0:7} against ${last:0:7}" "$@" | tee "$log" || true
if tail -3 "$log" | grep -q accepted; then
    echo "$now" > "$mark"
    echo "confirmed ${now:0:7}"
else
    echo "NOT confirmed: look at the changes since ${last:0:7} one by one"
    git log --oneline "$last..$now"
    exit 1
fi
