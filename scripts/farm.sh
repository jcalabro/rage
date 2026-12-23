#!/usr/bin/env bash
# Play training games on several machines at the lowest priority.
#
#   scripts/farm.sh start NET    copy the generator and a network everywhere, and play
#   scripts/farm.sh net NET      go on with this network from now on
#   scripts/farm.sh pull         fetch the games that other machines have played so far
#   scripts/farm.sh status       what has each machine done?
#   scripts/farm.sh stop         stop everywhere; the games stay
#
# data/farm/machines has a line for each machine: a letter, `-` or where ssh finds it, the level of
# its processor (see rustflags.py), how many threads, and how many million positions to put in one
# set of files.
set -euo pipefail
cd "$(dirname "$0")/.."
farm=data/farm
command=${1:-status} net=${2:-}
name=$(basename "$net" .net)

# Runs a shell command in the machine's folder.
at() {
    local where=$1
    shift
    if [ "$where" = - ]; then (cd "$farm" && bash -c "$*"); else ssh -n "$where" "cd rage-games && $*"; fi
}
# Copies files into the machine's folder.
put() {
    local where=$1 to=$2
    shift 2
    if [ "$where" = - ]; then rsync -a "$@" "$farm/$to"; else rsync -a "$@" "$where:rage-games/$to"; fi
}
prepare_net() {
    [ -f "$net" ] || { echo "there is no network $net"; exit 1; }
    put "$1" nets/ "$net"
    at "$1" "echo $name > net.new && mv net.new net"
}

start() {
    local letter=$1 where=$2 level=$3 threads=$4 millions=$5
    if [ "$where" = - ]; then
        mkdir -p "$farm/nets" data/games
        ln -sfn ../games "$farm/games"
    else
        ssh -n "$where" "mkdir -p rage-games/nets rage-games/games"
    fi
    at "$where" "! systemctl --user -q is-active rage-games" || { echo "$letter plays already"; return; }
    put "$where" rage-data "data/lab/bin/rage-data-$level"
    put "$where" "" scripts/play.sh
    at "$where" "echo $version > version"
    prepare_net "$where"
    at "$where" "systemd-run --user -q --collect --unit rage-games -p CPUSchedulingPolicy=idle \
        -p IOSchedulingClass=idle -p MemoryMax=8G -p Restart=on-failure -p RestartSec=10 \
        \"\$PWD/play.sh\" $letter $threads ${millions}000000"
    echo "$letter plays with $name"
}
switch() {
    prepare_net "$2"
    # Its last games are lost, a few seconds' worth for each thread.
    # The brackets keep it from finding this very command; a trainer also runs a rage-data.
    # Return only when the next one plays: a match that starts in between could not pause it.
    at "$2" "pkill -f '[r]age-data generate'; for i in {1..20}; do sleep 1; pgrep -f '[r]age-data generate' > /dev/null && break; done"
    echo "$1 goes on with $name"
}
pull() {
    [ "$2" = - ] || rsync -a --partial "$2:rage-games/games/" data/games/
}
status() {
    # Games that were fetched from others are in the same folder here.
    echo "$1: $(at "$2" "systemctl --user is-active rage-games; cat net; ls -t games/*$1.log | head -n 1 | xargs tail -qn 1" | tr '\n' ' ')"
}
stop() {
    at "$2" "systemctl --user stop rage-games; true"
    echo "$1 has stopped"
}

case $command in
start)
    version=$(git describe --always --dirty)
    for level in $(awk '!/^#/ { print $3 }' "$farm/machines" | sort -u); do
        PROGRAM=rage-data RAGE_CPU=$level ./scripts/snapshot.sh "rage-data-$level" > /dev/null
    done
    ;;
net) command=switch ;;
pull | status | stop) ;;
*) sed -n '2,13s/^# \?//p' "$0"; exit 2 ;;
esac
while read -r letter where level threads millions; do
    [[ $letter = \#* || -z $letter ]] || "$command" "$letter" "$where" "$level" "$threads" "$millions" < /dev/null
done < "$farm/machines"
