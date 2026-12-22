"""How far can we trust games of one second? Measures what each search feature is worth at a slow
time control too, and compares.

The fast results are the ones `just ablate` left in lab/results.jsonl. The slow games run here,
unless they are in the log already.
"""

import argparse
import json
import math
import pathlib
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
LOG = ROOT / "lab/results.jsonl"
NOTE = "ablation at 10+0.1"


def results() -> tuple[dict[str, dict], dict[str, dict]]:
    """The newest fast and slow result for each feature."""
    fast, slow = {}, {}
    for line in LOG.read_text().splitlines():
        row = json.loads(line)
        if row["verdict"] == "spoiled":
            continue
        name, _, on = row["change"].partition("=")
        if name.startswith("use_") and on == "1":
            if row["note"] == NOTE:
                slow[name] = row
            elif not row["time"] or row["time"] == "1+0.01":
                fast[name] = row
    return fast, slow


def correlation(xs: list[float], ys: list[float]) -> float:
    """Pearson's coefficient."""
    mx, my = sum(xs) / len(xs), sum(ys) / len(ys)
    top = sum((x - mx) * (y - my) for x, y in zip(xs, ys, strict=True))
    return top / math.sqrt(
        sum((x - mx) ** 2 for x in xs) * sum((y - my) ** 2 for y in ys)
    )


def ranks(xs: list[float]) -> list[float]:
    """The place of each number in order of size."""
    order = sorted(range(len(xs)), key=xs.__getitem__)
    places = [0.0] * len(xs)
    for place, at in enumerate(order):
        places[at] = place
    return places


def main() -> int:
    """Play what is missing, then print both results side by side."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", nargs="?", default="tune")
    parser.add_argument("--pairs", type=int, default=150)
    parser.add_argument("--slots", default="30")
    options = parser.parse_args()
    fast, slow = results()
    for name in fast:
        if name not in slow:
            command = [ROOT / "data/lab/bin/rage-lab", "batch"]
            command += ["--engine", ROOT / "data/lab/bin" / options.engine]
            command += ["--time", "10+0.1", "--pairs", str(options.pairs)]
            command += ["--slots", options.slots, "--log", LOG, "--note", NOTE]
            command += [
                "--faults",
                ROOT / "data/lab/faults.txt",
                "--try",
                f"{name}=1/0",
            ]
            subprocess.run(command, stdout=subprocess.DEVNULL, cwd=ROOT, check=False)
    fast, slow = results()
    names = sorted(slow, key=lambda n: -slow[n]["nelo"])
    print(f"{'feature':26}{'1+0.01':>16}{'10+0.1':>16}   nElo")
    for name in names:
        cells = [
            f"{r[name]['nelo']:+.0f} ± {r[name]['margin']:.0f}" for r in (fast, slow)
        ]
        print(f"{name:26}{cells[0]:>16}{cells[1]:>16}")
    xs = [fast[n]["nelo"] for n in names]
    ys = [slow[n]["nelo"] for n in names]
    if len(names) > 2:
        print(f"correlation {correlation(xs, ys):.2f}, of ranks", end=" ")
        print(f"{correlation(ranks(xs), ranks(ys)):.2f}, {len(names)} features")
        # How much of the spread that is left is more than the error margins explain.
        chi = sum(
            (x - y) ** 2 / ((fast[n]["margin"] ** 2 + slow[n]["margin"] ** 2) / 1.96**2)
            for x, y, n in zip(xs, ys, names, strict=True)
        )
        print(
            f"differences: chi squared {chi:.0f} with {len(names)} degrees of freedom"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
