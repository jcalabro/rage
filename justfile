env := "./scripts/env.sh default"
target := "x86_64-unknown-linux-gnu"
armed := "target/" + target + "/armed"

# List the recipes
default:
    @just --list --unsorted

# Everything that must pass before a commit; runs its parts in parallel
[parallel]
check: fmt-check lint rules test explore binary panics

# Inner loop for one crate: lint it, then run its tests (optionally only those matching a filter)
fast crate filter="":
    {{env}} cargo clippy -q -p {{crate}} --all-targets
    {{env}} cargo test -q -p {{crate}} --profile armed -- {{filter}}

# Run every test suite in the armed build
test filter="":
    {{env}} cargo test -q --workspace --exclude rage-explore --profile armed -- {{filter}}

# Run the lock-free code under every possible thread schedule; `just explore all` for the slow ones
explore which="":
    {{env}} cargo test -q -p rage-explore --profile armed -- {{which}}

# Show how long each test takes
test-times:
    RAGE_TIMES=1 {{env}} cargo test -q --workspace --exclude rage-explore --profile armed 2>&1 | sort -rn | head -40

# Lint with warnings denied, for this machine
lint:
    {{env}} cargo clippy -q --workspace --all-targets
    {{env}} cargo clippy -q -p rage --features tune

# Lint the portable crates for wasm and ARM too
lint-cross:
    {{env}} cargo clippy -q --target wasm32-unknown-unknown --target aarch64-unknown-linux-gnu -p rage-core -p rage-nnue -p rage-search -p rage-uci

fmt:
    {{env}} cargo fmt --all
    {{env}} ruff format -q scripts train

fmt-check:
    {{env}} cargo fmt --all --check
    {{env}} ruff format -q --check scripts train

# Architecture rules: dependency direction, no unsafe, no foreign crates, script lints
rules:
    {{env}} python3 scripts/check_rules.py
    {{env}} ruff check -q scripts train

# The play build, as fast as we can make it
build:
    {{env}} cargo build -q --release --bin rage-chess

# Check that the play binary is static, position independent and has no writable code
binary: build
    {{env}} python3 scripts/check_binary.py target/{{target}}/release/rage-chess

# Build the engine for each level of processor into data/release, and check where each one runs
release:
    ./scripts/env.sh release python3 scripts/release.py

# Compare the network's fast code with its definition, built for each level of processor
test-levels scale="20":
    #!/usr/bin/env bash
    set -uo pipefail
    # All levels at once, each with its own folder and a share of the processor.
    parts=()
    for level in x86-64 x86-64-v2 x86-64-v3 x86-64-avx512; do
        (
            flags=$({{env}} python3 scripts/rustflags.py $level) || { echo "$level: no such level"; exit 1; }
            export CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="$flags" RAGE_SCALE={{scale}}
            {{env}} cargo test -q -j 6 -p rage-nnue --profile armed --target-dir target/levels-$level > target/levels-$level.log 2>&1
            code=$?
            echo "$level: $(grep -E " passed, |FAIL|^error" target/levels-$level.log)"
            exit $code
        ) &
        parts+=($!)
    done
    failed=0
    for part in "${parts[@]}"; do wait "$part" || failed=1; done
    exit $failed

# Compare our source with other engines. Prints scores only: nobody may read the others' code
similarity:
    {{env}} python3 scripts/similarity.py

# Check that no engine code in the play build can reach a panic
panics:
    {{env}} cargo build -q --profile profiling --bin rage-chess
    {{env}} python3 scripts/check_panics.py target/{{target}}/profiling/rage-chess

# Move generator speed in the play build
bench-perft cpu="x86-64-v3":
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="$({{env}} python3 scripts/rustflags.py {{cpu}})" {{env}} cargo bench -q -p rage-core --bench perft --target-dir target/{{cpu}}

# Compare the rules with the reference implementation for about `millions` million plies, on all cores
soak-rules millions="1000" seed="1":
    #!/usr/bin/env bash
    set -euo pipefail
    {{env}} cargo test -q -p rage-core --profile armed --no-run
    bin=$({{env}} python3 scripts/newest.py armed rules)
    scale=$(( {{millions}} * 1000000 / 32 / 62000 + 1 ))
    seq 32 | RAGE_SCALE=$scale RAGE_TIMES=1 xargs -P 32 -I{} env RAGE_SEED=$(( {{seed}} * 1000 )){} nice "$bin" agrees > target/soak-rules.log 2>&1 || true
    grep -h FAIL -A1 target/soak-rules.log && exit 1
    awk '/plies compared/ { n += $3 } END { printf "%.0f million plies compared, no difference\n", n / 1e6 }' target/soak-rules.log

# Random UCI sessions with random kills, on all cores
soak-sessions minutes="1" seed="1":
    #!/usr/bin/env bash
    set -euo pipefail
    {{env}} cargo test -q -p rage --profile armed --no-run
    bin=$({{env}} python3 scripts/newest.py armed engine)
    export bin end=$(( $(date +%s) + {{minutes}} * 60 ))
    seq 32 | xargs -P 32 -I{} bash -c 'n=0; while [ $(date +%s) -lt $end ]; do n=$((n + 1)); RAGE_SEED=$(( {{seed}} * 1000000 + {} * 10000 + n )) RAGE_SCALE=20 nice "$bin" survives_random || exit 255; done' > target/soak-sessions.log 2>&1 || { grep -h -A2 FAIL target/soak-sessions.log; exit 1; }
    awk '/ passed/ { n += 160 } END { printf "%d sessions of 40 commands, no fault\n", n }' target/soak-sessions.log

# Search for hours on all threads with a large hash table
soak-search engine hours="24" *options:
    {{env}} python3 scripts/soak_search.py data/lab/bin/{{engine}} --hours {{hours}} {{options}}

# Mutation testing: does any test notice when a line of this crate is broken? A mutant that hangs
# (exit code 3) was noticed too.
mutants crate="rage-core" jobs="12":
    nice {{env}} cargo mutants -p {{crate}} --profile mutants -j {{jobs}} --no-shuffle --colors never -o target/mutants --timeout 60 || [ $? -eq 3 ]

# Fetch opening books and opponents, pinned by hash
fetch:
    {{env}} python3 scripts/fetch.py

# Build the lab
lab:
    {{env}} cargo build -q --release -p rage-lab
    mkdir -p data/lab/bin
    # A copy, so that building goes on while matches run.
    cp --remove-destination target/{{target}}/release/rage-lab data/lab/bin/

# Keep a copy of the engine for matches: `just snapshot new`, `just snapshot old "" main`
snapshot name features="" revision="":
    ./scripts/snapshot.sh "{{name}}" "{{features}}" "{{revision}}"

# Is `new` stronger than `old`? Fast games, stops as soon as it is clear
try new old test="0,8" *options: lab
    data/lab/bin/rage-lab match --new data/lab/bin/{{new}} --old data/lab/bin/{{old}} --test {{test}} --risk 0.05,0.2 --log lab/results.jsonl --faults data/lab/faults.txt --progress 30 {{options}}

# Test several option changes in the same games: `just batch tune 0,8 null_base=5 singular_depth=6`
batch engine test="0,8" *changes: lab
    #!/usr/bin/env bash
    # Whatever starts with -- and all that follows goes to rage-lab as it is.
    set -euo pipefail
    options=()
    for change in {{changes}}; do
        [[ ${#options[@]} = 0 && $change != --* ]] && tries+=(--try "$change") || options+=("$change")
    done
    data/lab/bin/rage-lab batch --engine data/lab/bin/{{engine}} --test {{test}} --risk 0.05,0.2 --log lab/results.jsonl --faults data/lab/faults.txt --progress 30 "${tries[@]}" "${options[@]}"

# What is each search feature worth? The whole engine against the engine without it, one by one
ablate engine="tune" *features: lab
    #!/usr/bin/env bash
    set -uo pipefail
    names="{{features}}"
    [ -n "$names" ] || names=$(grep -oE "^    use_[a-z_]+" crates/rage-search/src/params.rs)
    for name in $names; do
        data/lab/bin/rage-lab batch --engine data/lab/bin/{{engine}} --test 0,10 --risk 0.05,0.2 --pairs 6000 --log lab/results.jsonl --faults data/lab/faults.txt --note ablation --try "$name=1/0" | grep "^use_"
    done

# Are fast games a good guide? The same features at 10+0.1, next to the results of `just ablate`
compare-times *options: lab
    {{env}} python3 scripts/compare_times.py {{options}}

# The same question at a slower time control, for the patches that passed
confirm new old test="0,5" *options: lab
    data/lab/bin/rage-lab match --new data/lab/bin/{{new}} --old data/lab/bin/{{old}} --time 10+0.1 --test {{test}} --log lab/results.jsonl --faults data/lab/faults.txt --progress 60 {{options}}

# Every night: do the changes since the last confirmed version hold at a slow time control?
nightly *options: lab
    ./scripts/nightly.sh {{options}}

# How much faster is `new` than `old`?
speed new old *options: lab
    data/lab/bin/rage-lab speed --new data/lab/bin/{{new}} --old data/lab/bin/{{old}} {{options}}

# Where does the time of a search go? Needs microscope
phases cpu="x86-64-avx512":
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS="$({{env}} python3 scripts/rustflags.py {{cpu}})" {{env}} cargo build -q --profile profiling --bin rage-chess --target-dir target/{{cpu}}
    python3 scripts/phases.py target/{{cpu}}/{{target}}/profiling/rage-chess

# How many nodes a move does Stockfish 19 need to be as strong as this engine?
ladder engine *options: lab
    {{env}} python3 scripts/ladder.py {{engine}} {{options}}

# How much faster is the engine with more threads?
scaling engine *options:
    {{env}} python3 scripts/scaling.py data/lab/bin/{{engine}} {{options}}

# Kill engine processes at random during a match; no game may be lost by it
chaos seconds="45": lab
    cp --remove-destination target/{{target}}/release/rage-chess data/lab/bin/rage-chaos
    python3 scripts/chaos.py rage-chaos {{seconds}} 0.05 & data/lab/bin/rage-lab match --new data/lab/bin/rage-chaos --old data/lab/bin/rage-chaos --pairs 250 --faults data/lab/faults.txt; wait

# Play training games: `just games first 100000000 --nodes 5000 --net data/nets/x.net`
games name positions *options:
    PROGRAM=rage-data ./scripts/snapshot.sh rage-data
    mkdir -p data/games
    nice data/lab/bin/rage-data generate --out data/games/{{name}} --positions {{positions}} {{options}}

# Train a network: `just train second data/games/second-*.games --positions 200`
train name *options:
    PROGRAM=rage-data ./scripts/snapshot.sh rage-data
    ./scripts/train.sh train.py {{options}} --out data/nets/{{name}}

# Does the engine compute exactly what the trainer thinks it does?
check-net net *files:
    PROGRAM=rage-data ./scripts/snapshot.sh rage-data
    ./scripts/train.sh check.py {{net}} {{files}}

# How well do networks predict games they have not seen? `just judge "a.net b.net" games...`
judge nets *games:
    ./scripts/train.sh judge.py {{nets}} --games {{games}}

# Play one network against another in the engine as it is now
try-net new old *options: lab
    ./scripts/try_net.sh {{new}} {{old}} {{options}}

# Fetch endgame tables, about 1 GB; `just tables --six 6` adds 6 GB of six-man tables
tables *options:
    {{env}} python3 scripts/tables.py {{options}}

# Compare our reading of the endgame tables with Fathom's, on many positions of every table
check-tables count="20000" seed="1": lab
    ./scripts/check_tables.sh {{count}} {{seed}}
