"""Build the engine for each level of x86-64 processor and check where each build runs.

Every build is started on emulated processors of every level. It must work where it should, with
the same node count everywhere, and refuse politely where it cannot.
"""

import concurrent.futures
import os
import pathlib
import shutil
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TARGET = "x86_64-unknown-linux-gnu"
LEVELS = ["x86-64-v2", "x86-64-v3", "x86-64-avx512"]
# Processors that have a level's instructions and not the next one's.
EMULATED = {
    "x86-64-v2": "Nehalem",
    "x86-64-v3": "Haswell",
}
REFUSAL = "needs a newer processor"


def build(level: str) -> pathlib.Path:
    """Build one level and return where the program is."""
    flags = subprocess.run(
        [sys.executable, ROOT / "scripts/rustflags.py", level],
        capture_output=True,
        text=True,
        check=True,
    ).stdout.strip()
    name = f"CARGO_TARGET_{TARGET.upper().replace('-', '_')}_RUSTFLAGS"
    subprocess.run(
        ["cargo", "build", "-q", "--release", "--bin", "rage-chess"]
        + ["--target-dir", f"target/play-{level}"],
        env={
            **os.environ,
            name: flags,
            "RUSTC_WRAPPER": str(ROOT / "scripts/rustc_old_start.sh"),
        },
        cwd=ROOT,
        check=True,
    )
    out = ROOT / "data/release" / f"rage-chess-{level}"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.unlink(missing_ok=True)
    shutil.copy2(ROOT / "target" / f"play-{level}" / TARGET / "release/rage-chess", out)
    return out


def bench(command: list[str]) -> str:
    """Run a short bench and return the node count, or what the program said instead."""
    done = subprocess.run(
        [*command, "bench", "6"],
        capture_output=True,
        text=True,
        timeout=300,
        check=False,
    )
    if done.returncode == 3 and REFUSAL in done.stdout:
        return "refused"
    if done.returncode == 0 and " nodes " in done.stdout:
        return done.stdout.split()[0]
    return f"failed with {done.returncode}: {done.stdout}{done.stderr}"[:300]


def main() -> int:
    """Build, run everywhere, and compare with what should happen."""
    with concurrent.futures.ThreadPoolExecutor() as pool:
        builds = dict(zip(LEVELS, pool.map(build, LEVELS), strict=True))
        jobs = {}
        for level, program in builds.items():
            for has, model in EMULATED.items():
                command = ["qemu-x86_64", "-cpu", model, str(program)]
                fits = LEVELS.index(level) <= LEVELS.index(has)
                jobs[level, model, fits] = pool.submit(bench, command)
            jobs[level, "this one", True] = pool.submit(bench, [str(program)])
        results = {key: job.result() for key, job in jobs.items()}
    counts = {r for (_, _, should), r in results.items() if should}
    good = len(counts) == 1 and all(c.isdigit() for c in counts)
    for (level, model, should), result in results.items():
        right = result.isdigit() if should else result == "refused"
        good &= right
        print(f"{level} on {model}: {result}{'' if right else '  WRONG'}")
    for program in builds.values():
        print(f"{program.relative_to(ROOT)}: {program.stat().st_size / 1e6:.1f} MB")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
