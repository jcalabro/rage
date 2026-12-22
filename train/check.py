"""Compare the engine's evaluation with the network's definition, position by position.

scripts/train.sh check.py data/nets/first.net data/games/first-*.games
"""

import argparse
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import torch
from network import Whole
from stream import Stream


def main() -> int:
    """Fail unless every evaluation is the same."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("net", type=pathlib.Path)
    parser.add_argument("files", nargs="+", type=pathlib.Path)
    parser.add_argument("--positions", type=int, default=1_000_000)
    options = parser.parse_args()

    whole = Whole(options.net, torch.device("cuda"))
    size, seen, wrong, largest = 4096, 0, 0, 0
    with Stream(options.files, size, 7, net=options.net, pool=400_000) as stream:
        for batch in stream:
            expected = whole.evaluate(batch.ours, batch.theirs, batch.buckets)
            wrong += int((expected != batch.evals).sum())
            largest = max(largest, int(expected.abs().max()))
            seen += size
            if seen >= options.positions:
                break
    print(f"{seen} positions, {wrong} different, scores up to {largest}")
    return int(wrong > 0)


if __name__ == "__main__":
    sys.exit(main())
