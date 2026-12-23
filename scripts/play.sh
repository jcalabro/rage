#!/usr/bin/env bash
# Play training games for ever with the network named in the file `net`, in the folder this script
# is in. `scripts/farm.sh` puts it there and starts it. usage: play.sh <letter> <threads> <positions>
set -euo pipefail
cd "$(dirname "$0")"
letter=$1 threads=$2 positions=$3
while true; do
    net=$(cat net)
    out=games/$net-$(date -u +%m%d-%H%M%S)$letter
    # Games differ by their seed, so no two runs may have the same.
    nice -n 19 ./rage-data generate --out "$out" --net "nets/$net.net" --nodes 3000 \
        --threads "$threads" --positions "$positions" --seed "$(date +%s%N)" \
        --note "$(cat version), net $(sha256sum "nets/$net.net" | cut -c1-12), machine $letter" \
        2> "$out.log" || sleep 5
done
