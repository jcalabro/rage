"""Reads batches of positions from `rage-data`, several processes at once."""

import pathlib
import queue
import subprocess
import threading
from collections.abc import Iterator
from typing import IO, NamedTuple, Self

import torch
from torch import Tensor

ROOT = pathlib.Path(__file__).resolve().parent.parent
TOOL = ROOT / "target/x86_64-unknown-linux-gnu/release/rage-data"
ACTIVE = 32
SAMPLE = 4 * ACTIVE + 2 + 4 + 1 + 1


class Batch(NamedTuple):
    """Positions and what became of them, all from the side to move's point of view."""

    ours: Tensor
    theirs: Tensor
    evals: Tensor
    scores: Tensor
    results: Tensor
    buckets: Tensor


def split(raw: Tensor, count: int) -> Batch:
    """Cut the bytes of a batch into its parts."""

    def take(size: int, kind: torch.dtype) -> Tensor:
        nonlocal raw
        part, raw = raw[: count * size], raw[count * size :]
        return part.view(kind)

    return Batch(
        ours=take(2 * ACTIVE, torch.uint16).view(count, ACTIVE).int(),
        theirs=take(2 * ACTIVE, torch.uint16).view(count, ACTIVE).int(),
        evals=take(4, torch.int32).long(),
        scores=take(2, torch.int16).float(),
        results=take(1, torch.uint8).float() / 2,
        buckets=take(1, torch.uint8).long(),
    )


class Stream:
    """An endless supply of batches on the graphics card."""

    def __init__(
        self,
        files: list[pathlib.Path],
        batch: int,
        seed: int,
        *,
        readers: int = 4,
        net: pathlib.Path | None = None,
        pool: int = 4_000_000,
    ) -> None:
        self.batch = batch
        self.ready: queue.Queue[Tensor | None] = queue.Queue(16)
        self.readers: list[subprocess.Popen[bytes]] = []
        readers = min(readers, len(files))
        for k in range(readers):
            command = [str(TOOL), "batches", *map(str, files[k::readers])]
            command += ["--batch", str(batch), "--seed", str(seed * 1000 + k)]
            command += ["--pool", str(pool // readers)]
            if net:
                command += ["--net", str(net)]
            reader = subprocess.Popen(command, stdout=subprocess.PIPE)
            self.readers.append(reader)
            assert reader.stdout is not None
            threading.Thread(
                target=self.pump, args=(reader.stdout,), daemon=True
            ).start()

    def pump(self, pipe: IO[bytes]) -> None:
        """Move batches from a pipe into memory that the graphics card can fetch by itself."""
        while True:
            header = pipe.read(8)
            if header != b"BTCH" + self.batch.to_bytes(4, "little"):
                self.ready.put(None)
                return
            memory = torch.empty(
                self.batch * SAMPLE, dtype=torch.uint8, pin_memory=True
            )
            view = memoryview(memory.numpy())
            while view:
                got = pipe.readinto(view)  # type: ignore[attr-defined]
                if not got:
                    self.ready.put(None)
                    return
                view = view[got:]
            self.ready.put(memory)

    def __iter__(self) -> Iterator[Batch]:
        """Yield batches for as long as anybody asks."""
        while (raw := self.ready.get()) is not None:
            yield split(raw.to("cuda", non_blocking=True), self.batch)
        raise RuntimeError("a reader has stopped; its message is above")

    def __enter__(self) -> Self:
        return self

    def __exit__(self, *_: object) -> None:
        for reader in self.readers:
            reader.kill()
            reader.wait()
