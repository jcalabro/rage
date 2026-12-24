"""The network, its file format, and the exact integer arithmetic of the engine.

This file and the crate `rage-nnue` describe the same network. `check.py` compares the two on
a million positions.
"""

import pathlib
import struct
import zlib

import numpy as np
import torch
from torch import Tensor, nn
from torch.nn import functional

KING_BUCKETS = 4
SET = 2 * 6 * 64
INPUTS = KING_BUCKETS * SET
HIDDEN = 768
OUTPUT_BUCKETS = 8
HIDDEN_ONE = 255
OUTPUT_ONE = 64
SCALE = 400

MAGIC = b"RAGENET\x01"
SHAPE = struct.pack(
    "<6I", INPUTS, HIDDEN, OUTPUT_BUCKETS, HIDDEN_ONE, OUTPUT_ONE, SCALE
)

# The engine multiplies and adds in 16 bits; these keep every sum inside.
LARGEST_HIDDEN = 1.98
LARGEST_LAST = 127 / OUTPUT_ONE


class Network(nn.Module):
    """One hidden layer seen from both sides, squared and clipped, then one number."""

    def __init__(self) -> None:
        super().__init__()
        # The weights of an input are the sum of a part for its king bucket and a part that all
        # buckets share, so that what is learned with the king on one square helps the others.
        self.own = nn.Parameter(torch.zeros(INPUTS, HIDDEN))
        self.shared = nn.Parameter(torch.empty(SET, HIDDEN).uniform_(-0.1, 0.1))
        self.bias = nn.Parameter(torch.zeros(HIDDEN))
        self.last = nn.Parameter(
            torch.empty(OUTPUT_BUCKETS, 2 * HIDDEN).uniform_(-0.05, 0.05)
        )
        self.last_bias = nn.Parameter(torch.zeros(OUTPUT_BUCKETS))

    def hidden_weights(self) -> Tensor:
        """The weights the engine uses."""
        return self.own + self.shared.repeat(KING_BUCKETS, 1)

    def forward(self, ours: Tensor, theirs: Tensor, buckets: Tensor) -> Tensor:
        """Values for the side to move; the logistic function turns them into expected points."""
        weights = torch.cat([self.hidden_weights(), self.own.new_zeros(1, HIDDEN)])
        both = functional.embedding_bag(
            torch.cat([ours, theirs]), weights, mode="sum", padding_idx=INPUTS
        )
        active = (both + self.bias).clamp(0, 1).square()
        first, second = active.chunk(2)
        rows = self.last[buckets]
        value = (first * rows[:, :HIDDEN]).sum(1) + (second * rows[:, HIDDEN:]).sum(1)
        return value + self.last_bias[buckets]

    @torch.no_grad()
    def clip(self) -> None:
        """Keep the weights in the range that the file can hold."""
        self.own.clamp_(-LARGEST_HIDDEN / 2, LARGEST_HIDDEN / 2)
        self.shared.clamp_(-LARGEST_HIDDEN / 2, LARGEST_HIDDEN / 2)
        self.last.clamp_(-LARGEST_LAST, LARGEST_LAST)

    @torch.no_grad()
    def save(self, path: pathlib.Path) -> None:
        """Write the file that the engine reads."""

        def whole(weights: Tensor, one: int, kind: str) -> bytes:
            return (weights * one).round().cpu().numpy().astype(kind).tobytes()

        body = whole(self.hidden_weights(), HIDDEN_ONE, "<i2")
        body += whole(self.bias, HIDDEN_ONE, "<i2")
        body += whole(self.last, OUTPUT_ONE, "<i2")
        body += whole(self.last_bias, HIDDEN_ONE * OUTPUT_ONE, "<i4")
        header = MAGIC + SHAPE + struct.pack("<I", zlib.crc32(body))
        path.write_bytes(header.ljust(64, b"\0") + body)


class Whole:
    """A network file evaluated in whole numbers, written from the definition."""

    def __init__(self, path: pathlib.Path, device: torch.device) -> None:
        data = path.read_bytes()
        body = data[64:]
        if data[:8] != MAGIC or data[8:32] != SHAPE:
            raise ValueError("the network has another shape")
        if data[32:36] != struct.pack("<I", zlib.crc32(body)):
            raise ValueError("the network is damaged")

        at = 0

        def take(kind: str, *shape: int) -> Tensor:
            nonlocal at
            count = int(np.prod(shape))
            part = np.frombuffer(body, kind, count, at).reshape(shape)
            at += part.nbytes
            return torch.from_numpy(part.astype(np.int64)).to(device)

        hidden = take("<i2", INPUTS, HIDDEN)
        self.hidden = torch.cat([hidden, hidden.new_zeros(1, HIDDEN)])
        self.bias = take("<i2", HIDDEN)
        self.last = take("<i2", OUTPUT_BUCKETS, 2 * HIDDEN)
        self.last_bias = take("<i4", OUTPUT_BUCKETS)

    def evaluate(self, ours: Tensor, theirs: Tensor, buckets: Tensor) -> Tensor:
        """The engine's score for each position."""
        rows = self.last[buckets]
        total = torch.zeros_like(buckets)
        for inputs, part in [(ours, rows[:, :HIDDEN]), (theirs, rows[:, HIDDEN:])]:
            sums = self.hidden[inputs].sum(1) + self.bias
            total += (sums.clamp(0, HIDDEN_ONE).square() * part).sum(1)
        value = (
            torch.div(total, HIDDEN_ONE, rounding_mode="trunc")
            + self.last_bias[buckets]
        )
        return torch.div(value * SCALE, HIDDEN_ONE * OUTPUT_ONE, rounding_mode="trunc")
