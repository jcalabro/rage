"""How well do networks predict the results of games they were not trained on?

scripts/train.sh judge.py data/nets/a.net data/nets/b.net --games data/games/first-31.games

Each network may stretch its scores by the factor that suits it best, because a search only cares
about which of two positions is better, and by how much compared with others.
"""

import argparse
import pathlib
import sys

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import torch
from network import SCALE, Whole
from stream import Stream


def main() -> int:
    """Print one line for each network."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("nets", nargs="+", type=pathlib.Path)
    parser.add_argument("--games", nargs="+", type=pathlib.Path, required=True)
    parser.add_argument("--positions", type=int, default=4_000_000)
    options = parser.parse_args()
    size = 16384
    with Stream(options.games, size, 3, readers=1, pool=3_000_000) as stream:
        count = options.positions // size
        batches = [batch for _, batch in zip(range(count), stream, strict=False)]
    stretches = torch.linspace(0.3, 3.0, 55, device="cuda")
    for path in options.nets:
        whole = Whole(path, torch.device("cuda"))
        results = torch.zeros(len(stretches), device="cuda")
        scores = torch.zeros(len(stretches), device="cuda")
        for batch in batches:
            value = whole.evaluate(batch.ours, batch.theirs, batch.buckets).float()
            expected = torch.sigmoid(value[:, None] * stretches / SCALE)
            results += (expected - batch.results[:, None]).square().mean(0)
            searched = torch.sigmoid(batch.scores / SCALE)[:, None]
            scores += (expected - searched).square().mean(0)
        best = int(results.argmin())
        print(
            f"{path.stem:20} results {results[best].item() / len(batches):.6f}"
            f" (scores times {stretches[best].item():.2f}),"
            f" search {scores.min().item() / len(batches):.6f}"
        )
    return 0


if __name__ == "__main__":
    sys.exit(main())
