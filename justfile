env := "./scripts/env.sh default"
target := "x86_64-unknown-linux-gnu"
armed := "target/" + target + "/armed"

# List the recipes
default:
    @just --list --unsorted

# Everything that must pass before a commit; runs its parts in parallel
[parallel]
check: fmt-check lint rules test binary panics

# Inner loop for one crate: lint it, then run its tests (optionally only those matching a filter)
fast crate filter="":
    {{env}} cargo clippy -q -p {{crate}} --all-targets
    {{env}} cargo test -q -p {{crate}} --profile armed -- {{filter}}

# Run every test suite in the armed build
test filter="":
    {{env}} cargo test -q --workspace --profile armed -- {{filter}}

# Show how long each test takes
test-times:
    RAGE_TIMES=1 {{env}} cargo test -q --workspace --profile armed 2>&1 | sort -rn | head -40

# Lint with warnings denied, for this machine
lint:
    {{env}} cargo clippy -q --workspace --all-targets

# Lint the portable crates for wasm and ARM too
lint-cross:
    {{env}} cargo clippy -q --target wasm32-unknown-unknown --target aarch64-unknown-linux-gnu -p rage-core -p rage-simd -p rage-nnue -p rage-tb -p rage-search -p rage-uci

fmt:
    {{env}} cargo fmt --all
    {{env}} ruff format -q scripts

fmt-check:
    {{env}} cargo fmt --all --check
    {{env}} ruff format -q --check scripts

# Architecture rules: dependency direction, no unsafe, no foreign crates, script lints
rules:
    {{env}} python3 scripts/check_rules.py
    {{env}} ruff check -q scripts

# The play build, as fast as we can make it
build:
    {{env}} cargo build -q --release --bin rage-chess

# Check that the play binary is static, position independent and has no writable code
binary: build
    {{env}} python3 scripts/check_binary.py target/{{target}}/release/rage-chess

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

# Mutation testing: does any test notice when a line of this crate is broken? A mutant that hangs
# (exit code 3) was noticed too.
mutants crate="rage-core" jobs="12":
    nice {{env}} cargo mutants -p {{crate}} --profile mutants -j {{jobs}} --no-shuffle --colors never -o target/mutants --timeout 60 || [ $? -eq 3 ]
