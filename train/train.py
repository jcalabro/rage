"""Train a network on games that `rage-data generate` played.

scripts/train.sh train.py data/games/first-*.games --out data/nets/first
"""

import argparse
import json
import math
import pathlib
import sys
import time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import torch
from network import SCALE, Network
from stream import Batch, Stream
from torch import Tensor


def loss_of(model: Network, batch: Batch, trust: float) -> Tensor:
    """How far the network is from a blend of the search's opinion and the game's result."""
    expected = torch.sigmoid(model(batch.ours, batch.theirs, batch.buckets))
    target = trust * torch.sigmoid(batch.scores / SCALE) + (1 - trust) * batch.results
    return (expected - target).square().mean()


class Unseen:
    """Positions of games that are not trained on, to tell learning from memorising."""

    def __init__(self, files: list[pathlib.Path], batch: int) -> None:
        with Stream(files, batch, 1, readers=1, pool=1_500_000) as stream:
            self.batches = [batch for _, batch in zip(range(64), stream, strict=False)]

    @torch.no_grad()
    def losses(self, model: Network) -> dict[str, float]:
        """How well the network predicts the search's score, and how the game ends.

        Networks trained on different mixtures can only be compared by the second.
        """
        return {
            name: round(
                torch.stack([loss_of(model, b, trust) for b in self.batches])
                .mean()
                .item(),
                6,
            )
            for name, trust in (("unseen_scores", 1.0), ("unseen_results", 0.0))
        }


def main() -> int:
    """Train, print progress, and save the network."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("files", nargs="+", type=pathlib.Path)
    parser.add_argument(
        "--out", type=pathlib.Path, required=True, help="path without ending"
    )
    parser.add_argument(
        "--positions",
        type=float,
        default=200,
        help="in millions; 9 times the data was too much for 88 million positions, and 10 times"
        " still better than 5 for 430 million",
    )
    parser.add_argument("--batch", type=int, default=16384)
    parser.add_argument(
        "--rate", type=float, default=1e-3, help="learning rate at the start"
    )
    parser.add_argument("--final-rate", type=float, default=3e-6)
    parser.add_argument(
        "--trust", type=float, default=0.8, help="weight of the search's score"
    )
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--readers", type=int, default=4)
    parser.add_argument(
        "--start", type=pathlib.Path, help="continue from these weights (.pt)"
    )
    parser.add_argument(
        "--unseen",
        type=pathlib.Path,
        nargs="*",
        help="files that are only for checking",
    )
    options = parser.parse_args()
    files = [f for f in options.files if f not in (options.unseen or [])]

    torch.manual_seed(options.seed)
    torch.set_float32_matmul_precision("high")
    model = Network().cuda()
    if options.start:
        model.load_state_dict(torch.load(options.start, weights_only=True))
    learner = torch.optim.AdamW(
        model.parameters(), lr=options.rate, weight_decay=0.0, fused=True
    )
    steps = max(1, int(options.positions * 1e6 / options.batch))
    warm = min(1000, steps // 10 + 1)
    lowest = options.final_rate / options.rate

    def pace(step: int) -> float:
        if step < warm:
            return (step + 1) / warm
        done = (step - warm) / max(1, steps - warm)
        return lowest + (1 - lowest) * (1 + math.cos(math.pi * done)) / 2

    schedule = torch.optim.lr_scheduler.LambdaLR(learner, pace)
    measure = torch.compile(loss_of)
    options.out.parent.mkdir(parents=True, exist_ok=True)
    options.out.with_suffix(".net").unlink(missing_ok=True)
    log = options.out.with_suffix(".jsonl")
    log.write_text(json.dumps({k: str(v) for k, v in vars(options).items()}) + "\n")

    total, since, begun = (
        torch.zeros((), device="cuda"),
        time.monotonic(),
        time.monotonic(),
    )
    report = max(1, min(2000, steps // 10))
    unseen = Unseen(options.unseen, options.batch) if options.unseen else None
    with Stream(files, options.batch, options.seed, readers=options.readers) as stream:
        for step, batch in enumerate(stream, 1):
            loss = measure(model, batch, options.trust)
            learner.zero_grad(set_to_none=True)
            loss.backward()
            learner.step()
            schedule.step()
            model.clip()
            total += loss.detach()
            if step % report == 0 or step == steps:
                count = (step - 1) % report + 1
                now = time.monotonic()
                line = {
                    "millions": round(step * options.batch / 1e6, 1),
                    "loss": round(total.item() / count, 6),
                    "rate": schedule.get_last_lr()[0],
                    "positions_per_second": round(
                        count * options.batch / (now - since)
                    ),
                    "seconds": round(now - begun),
                }
                if unseen:
                    line |= unseen.losses(model)
                print(json.dumps(line), flush=True)
                with log.open("a") as file:
                    file.write(json.dumps(line) + "\n")
                total.zero_()
                since = now
                # Only a finished network gets its real name, so that no other is tested.
                unfinished = options.out.with_suffix(".unfinished")
                model.save(unfinished)
                if step == steps:
                    unfinished.replace(options.out.with_suffix(".net"))
                torch.save(model.state_dict(), options.out.with_suffix(".pt"))
            if step == steps:
                break
    return 0


if __name__ == "__main__":
    sys.exit(main())
