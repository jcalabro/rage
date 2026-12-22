"""Enforce the architecture rules that the compiler cannot: who may depend on whom, and where
unsafe code may live."""

import json
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent

# Crates each crate may use in shipped code. Order runs from the bottom of the stack up.
ALLOWED: dict[str, set[str]] = {
    "rage-core": set(),
    "rage-nnue": {"rage-core"},
    "rage-tb": {"rage-core"},
    "rage-search": {"rage-core", "rage-nnue", "rage-tb", "carbyne-sys"},
    "rage-uci": {"rage-core"},
    "rage-explore": set(),
    "rage-os": {
        "rage-core",
        "rage-tb",
        "carbyne-alloc",
        "carbyne-runtime",
        "carbyne-sys",
    },
    "rage-testkit": {"carbyne-alloc", "carbyne-prop", "carbyne-runtime", "carbyne-sys"},
    "rage-data": {
        "rage-os",
        "rage-core",
        "rage-lab",
        "rage-search",
        "rage-nnue",
        "rage-tb",
        "rage-uci",
        "carbyne-alloc",
        "carbyne-runtime",
        "carbyne-sys",
    },
    "rage-lab": {
        "rage-os",
        "rage-core",
        "rage-search",
        "rage-nnue",
        "rage-uci",
        "rage-tb",
        "carbyne-alloc",
        "carbyne-math",
        "carbyne-runtime",
        "carbyne-sys",
    },
    "rage": {
        "rage-os",
        "rage-core",
        "rage-search",
        "rage-nnue",
        "rage-uci",
        "rage-tb",
        "carbyne-alloc",
        "carbyne-runtime",
        "carbyne-sys",
    },
}
UNSAFE_OK = {"rage-os"}
CARBYNE = "git+https://github.com/jcalabro/carbyne?rev="


def main() -> int:
    problems: list[str] = []
    out = subprocess.run(
        ["cargo", "metadata", "--format-version=1", "--locked"],
        cwd=ROOT,
        check=True,
        capture_output=True,
    ).stdout
    meta = json.loads(out)
    for package in meta["packages"]:
        name = package["name"]
        source = package["source"]
        if source is not None and not source.startswith(CARBYNE):
            problems.append(f"{name}: foreign dependency from {source}")
        if source is not None:
            continue
        if name not in ALLOWED:
            problems.append(f"{name}: not listed in scripts/check_rules.py")
            continue
        used = {d["name"] for d in package["dependencies"] if d["kind"] is None}
        problems += [
            f"{name}: may not depend on {bad}" for bad in sorted(used - ALLOWED[name])
        ]
        lib = pathlib.Path(package["manifest_path"]).parent / "src" / "lib.rs"
        if lib.exists():
            text = lib.read_text()
            if "#![no_std]" not in text:
                problems.append(f"{name}: lib.rs must be no_std")
            if name not in UNSAFE_OK and "#![forbid(unsafe_code)]" not in text:
                problems.append(f"{name}: lib.rs must forbid unsafe code")
    for problem in problems:
        print(problem, file=sys.stderr)
    return int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
