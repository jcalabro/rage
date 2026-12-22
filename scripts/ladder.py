"""Measure an engine against Stockfish 19 held to a number of nodes per move.

Full Stockfish would win every game and teach nothing. This looks for the node count at which the
two are equal; as our engine improves, the number climbs.
"""

import argparse
import math
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
LAB = ROOT / "target/x86_64-unknown-linux-gnu/release/rage-lab"
RESULT = re.compile(r"([+-][0-9.]+) ± ([0-9.]+) Elo, (\d+) games")


def play(
    engine: str, nodes: int, pairs: int, time: str, extra: list[str]
) -> tuple[float, float]:
    """Return the Elo difference to Stockfish at this many nodes, and its error margin."""
    command = [str(LAB), "match", "--new", str(ROOT / "data/lab/bin" / engine)]
    command += [
        "--old",
        str(ROOT / "data/opponents/stockfish-19"),
        "--old-nodes",
        str(nodes),
    ]
    command += [
        "--time",
        time,
        "--pairs",
        str(pairs),
        "--faults",
        "data/lab/faults.txt",
        *extra,
    ]
    text = subprocess.run(
        command, capture_output=True, text=True, cwd=ROOT, check=False
    ).stdout
    found = RESULT.search(text)
    if not found:
        sys.exit(f"the match failed:\n{text}")
    return float(found[1]), float(found[2])


def main() -> int:
    """Climb the ladder until the engine no longer wins, then settle between the rungs."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", help="a name under data/lab/bin")
    parser.add_argument("--time", default="1+0.01", help="time control of our engine")
    parser.add_argument(
        "--pairs", type=int, default=150, help="pairs of games per rung"
    )
    parser.add_argument(
        "--start", type=int, default=1000, help="nodes on the first rung"
    )
    known, extra = parser.parse_known_args()

    rungs: dict[int, tuple[float, float]] = {}
    nodes = known.start
    while nodes not in rungs and 50 <= nodes <= 100_000_000:
        rungs[nodes] = play(known.engine, nodes, known.pairs, known.time, extra)
        elo, margin = rungs[nodes]
        print(f"{nodes:>12,} nodes: {elo:+7.1f} ± {margin:.1f} Elo", flush=True)
        # A step of two is worth roughly 100 Elo at these speeds.
        nodes = nodes * 2 if elo > 0 else nodes // 2
    below = max((n for n, (elo, _) in rungs.items() if elo > 0), default=None)
    above = min((n for n, (elo, _) in rungs.items() if elo <= 0), default=None)
    if below is None or above is None:
        print("no rung on one of the sides")
        return 1
    # Between the last rung won and the first one lost, Elo falls evenly with the logarithm.
    share = rungs[below][0] / (rungs[below][0] - rungs[above][0])
    equal = math.exp(math.log(below) + share * math.log(above / below))
    slope = (rungs[below][0] - rungs[above][0]) / math.log2(above / below)
    error = math.hypot(rungs[below][1], rungs[above][1]) / 2 / max(slope, 1)
    print(
        f"equal to Stockfish 19 at {equal:,.0f} nodes a move (within a factor of {2**error:.2f})"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
