"""How much faster does the engine search with more threads?

Searches the same middlegames for the same time with each number of threads. Every thread count
runs once in each round, in a new random order, so that heat and clock speed affect all alike.
"""

import argparse
import math
import random
import statistics
import subprocess
import sys

POSITIONS = [
    "r1bqkb1r/pp4pp/2n1pn2/8/2PN4/4B3/PP3PPP/RN1QKB1R b KQkq - 0 8",
    "rnbq1rk1/1p2bppp/p1pppn2/8/2PPP3/2N1BN2/PP2BPPP/R2QK2R w KQ - 0 8",
    "r4rk1/pp1b1ppp/1qn1pn2/3p4/1b1P1B2/2NBPN2/PP3PPP/R2Q1RK1 w - - 6 12",
    "r1b2rk1/2q1bppp/p2ppn2/1p6/3BPP2/2NB1Q2/PPP3PP/R4RK1 b - - 3 13",
]


class Engine:
    """A running engine."""

    def __init__(self, path: str, threads: int, hash_mb: int) -> None:
        self.process = subprocess.Popen(
            [path], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1
        )
        self.tell(f"setoption name Hash value {hash_mb}")
        self.tell(f"setoption name Threads value {threads}")
        self.ask("isready", "readyok")

    def tell(self, line: str) -> None:
        """Send one line."""
        assert self.process.stdin
        self.process.stdin.write(line + "\n")

    def ask(self, line: str, until: str) -> list[str]:
        """Send one line and return what comes back, up to a line that starts like `until`."""
        self.tell(line)
        assert self.process.stdout
        heard = []
        for reply in self.process.stdout:
            heard.append(reply)
            if reply.startswith(until):
                return heard
        raise SystemExit(f"the engine died after {line}")

    def speed(self, fen: str, millis: int) -> float:
        """Nodes per second in one search."""
        self.ask("ucinewgame\nisready", "readyok")
        self.tell(f"position fen {fen}")
        lines = self.ask(f"go movetime {millis}", "bestmove")
        words = [line for line in lines if " nodes " in line][-1].split()
        nodes = int(words[words.index("nodes") + 1])
        return nodes * 1000 / max(1, int(words[words.index("time") + 1]))

    def quit(self) -> None:
        """End the program."""
        self.tell("quit")
        self.process.wait()


def main() -> int:
    """Measure and print a table."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine")
    parser.add_argument("--threads", default="1,2,4,8,16,32")
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--millis", type=int, default=700)
    parser.add_argument("--hash", type=int, default=1024, help="in megabytes")
    options = parser.parse_args()
    counts = [int(n) for n in options.threads.split(",")]
    rates: dict[int, list[list[float]]] = {n: [] for n in counts}
    for _ in range(options.rounds):
        for count in random.sample(counts, len(counts)):
            engine = Engine(options.engine, count, options.hash)
            rates[count].append([engine.speed(p, options.millis) for p in POSITIONS])
            engine.quit()

    def typical(count: int) -> float:
        """The median of the rounds for each position, then the geometric mean."""
        each = [statistics.median(r) for r in zip(*rates[count], strict=True)]
        return math.exp(statistics.fmean(math.log(r) for r in each))

    single = typical(counts[0])
    print("threads  million nodes/s  speed-up")
    for count in counts:
        rate = typical(count)
        print(f"{count:7} {rate / 1e6:16.2f} {rate / single:9.2f}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
