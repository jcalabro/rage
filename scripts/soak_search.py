"""Search for hours on every thread with a large hash table, and watch for trouble.

Mixes what an analyst's computer goes through: long searches, short ones, pondering, many lines,
tables, new games, and changes of hash size and threads. Short searches (--longest 10) find faults
of starting and stopping sooner; memory that keeps growing shows in the reports. Fails if the engine restarts, plays an
illegal move, answers late, or keeps taking more memory.
"""

import argparse
import itertools
import os
import pathlib
import random
import select
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
POSITIONS = [
    "startpos",
    "fen r4rk1/pp1b1ppp/1qn1pn2/3p4/1b1P1B2/2NBPN2/PP3PPP/R2Q1RK1 w - - 6 12",
    "fen r3k2r/p1ppqpb1/bn2pnp1/3PN3/1p2P3/2N2Q1p/PPPBBPPP/R3K2R w KQkq - 0 1",
    "fen 8/5pk1/3p2p1/2pPp2p/2P1P2P/4KPP1/8/8 w - - 0 40",
    "fen 8/2k5/4p3/1nb2p2/2K5/8/6B1/8 w - - 0 52",
    "fen 6k1/5ppp/8/8/1r6/5P2/R5PP/6K1 w - - 0 35",
    "fen r1b2rk1/2q1bppp/p2ppn2/1p6/3BPP2/2NB1Q2/PPP3PP/R4RK1 b - - 3 13",
]


# The supervisor restarted the engine, the search ran on, a move was not legal, or memory ran out.
BAD = [
    "failed",
    "does not stop",
    "illegal",
    "not legal",
    "not enough memory",
    "dropped",
]


class Trouble(Exception):
    """Something that must not happen."""


class Engine:
    """The engine under test."""

    def __init__(self, path: str) -> None:
        # At the lowest priority, because somebody may want to work in the meantime.
        self.process = subprocess.Popen(
            ["nice", "-n", "19", path],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            bufsize=0,
        )
        assert self.process.stdin
        assert self.process.stdout
        self.input, self.output = self.process.stdin, self.process.stdout
        self.rest = b""
        self.nodes = 0
        self.searched = 0
        self.said: set[str] = set()

    def tell(self, line: str) -> None:
        """Send one line."""
        self.input.write(line.encode() + b"\n")

    def wait_for(self, start: str, seconds: float) -> str:
        """Read until a line starts like this."""
        end = time.monotonic() + seconds
        while True:
            line, found, rest = self.rest.partition(b"\n")
            if found:
                self.rest = rest
                text = line.decode()
                if any(sign in text for sign in BAD):
                    raise Trouble(text)
                if text.startswith("info string") and text not in self.said:
                    self.said.add(text)
                    print(text, flush=True)
                if " nodes " in text:
                    words = text.split()
                    self.nodes = int(words[words.index("nodes") + 1])
                if text.startswith(start):
                    return text
                continue
            left = end - time.monotonic()
            if left <= 0 or not select.select([self.output], [], [], left)[0]:
                raise Trouble(f"no {start} within {seconds:.1f} s")
            more = os.read(self.output.fileno(), 1 << 16)
            if not more:
                raise Trouble("the engine has gone")
            self.rest += more

    def ready(self) -> None:
        """Wait until everything said so far is done."""
        self.tell("isready")
        self.wait_for("readyok", 120)

    def memory(self) -> int:
        """Megabytes in use by the engine and its children."""
        pids, total = [self.process.pid], 0
        for pid in pids:
            for task in pathlib.Path(f"/proc/{pid}/task").iterdir():
                pids += [int(c) for c in (task / "children").read_text().split()]
            fields = pathlib.Path(f"/proc/{pid}/statm").read_text().split()
            total += int(fields[1]) * os.sysconf("SC_PAGESIZE")
        return total >> 20


def search(engine: Engine, rng: random.Random, longest: float) -> None:
    """One search of a random kind."""
    engine.tell(f"setoption name MultiPV value {rng.choice([1, 1, 1, 1, 4])}")
    if rng.random() < 0.3:
        engine.tell("ucinewgame")
    engine.ready()
    position = rng.choice(POSITIONS)
    engine.tell(f"position {position}")
    seconds = min(longest, rng.expovariate(1 / (longest / 5)) + 0.05)
    kind = rng.randrange(4)
    if kind == 0:
        engine.tell("go infinite")
        time.sleep(seconds)
        engine.tell("stop")
        answer = engine.wait_for("bestmove", 2)
    elif kind == 1:
        engine.tell(f"go ponder movetime {seconds * 500:.0f}")
        time.sleep(seconds / 2)
        engine.tell("ponderhit")
        answer = engine.wait_for("bestmove", seconds / 2 + 2)
    elif kind == 2:
        clock = round(seconds * 20_000)
        engine.tell(f"go wtime {clock} btime {clock} winc 100 binc 100")
        answer = engine.wait_for("bestmove", clock / 1000)
    else:
        engine.tell(f"go movetime {seconds * 1000:.0f}")
        answer = engine.wait_for("bestmove", seconds + 2)
    engine.searched += engine.nodes
    # Playing the move complains if it is not legal; the rules are tested elsewhere.
    engine.tell(f"position {position} moves {answer.split()[1]}")
    engine.ready()


def main() -> int:
    """Run until the time is up."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine")
    parser.add_argument("--hours", type=float, default=24)
    parser.add_argument("--threads", type=int, default=32)
    parser.add_argument("--hash", type=int, default=65536, help="in megabytes")
    parser.add_argument("--longest", type=float, default=120, help="seconds a search")
    parser.add_argument("--seed", type=int, default=1)
    options = parser.parse_args()
    rng = random.Random(options.seed)
    engine = Engine(options.engine)
    engine.tell(f"setoption name Threads value {options.threads}")
    engine.tell(f"setoption name Hash value {options.hash}")
    if (ROOT / "data/tb").exists():
        engine.tell(f"setoption name SyzygyPath value {ROOT / 'data/tb'}")
    engine.ready()
    begun, shown, largest = time.monotonic(), 0, 0
    try:
        for count in itertools.count(1):
            search(engine, rng, options.longest)
            if rng.random() < 0.02:
                # Another size and number of threads for a moment, then back.
                engine.tell(f"setoption name Hash value {rng.choice([1, 100, 5000])}")
                engine.tell(f"setoption name Threads value {rng.randint(1, 64)}")
                search(engine, rng, 1)
                engine.tell(f"setoption name Hash value {options.hash}")
                engine.tell(f"setoption name Threads value {options.threads}")
            memory = engine.memory()
            largest = max(largest, memory)
            if memory > options.hash * 1.1 + 2000:
                raise Trouble(f"{memory} MB in use")
            hours = (time.monotonic() - begun) / 3600
            if hours >= options.hours or hours >= shown + 0.1:
                shown = hours
                print(
                    f"{hours:.2f} h, {count} searches, {engine.searched / 1e12:.3f} trillion "
                    f"nodes, {memory} MB in use, at most {largest}",
                    flush=True,
                )
            if hours >= options.hours:
                break
    except Trouble as trouble:
        print(f"TROUBLE after {(time.monotonic() - begun) / 3600:.2f} h: {trouble}")
        engine.process.kill()
        return 1
    engine.tell("quit")
    return engine.process.wait(10)


if __name__ == "__main__":
    sys.exit(main())
