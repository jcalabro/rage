env := "./scripts/env.sh default"
target := "x86_64-unknown-linux-gnu"
armed := "target/" + target + "/armed"

# List the recipes
default:
    @just --list --unsorted

# Everything that must pass before a commit; runs its parts in parallel
[parallel]
check: fmt-check lint rules test binary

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
