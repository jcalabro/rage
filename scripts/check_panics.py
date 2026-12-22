"""Fail if engine code in the play build can panic.

Reads the disassembly of the play build with symbols, builds the graph of direct calls and looks
for paths from our own functions to the panic machinery. A path through carbyne is accepted only
for the functions listed below, each for a stated reason.
"""

import collections
import re
import subprocess
import sys

OURS = re.compile(r"\brage_(core|search|nnue|tb|simd|uci|os|chess)::")
PANIC = re.compile(
    r"core::(panicking|option::(unwrap|expect)_failed|result::unwrap_failed)|slice_index_fail"
)

# Functions that may contain a panic, and why that is acceptable.
ACCEPTED = {
    r"rage_chess::bench::": "a developer command, never used in a game",
    r"carbyne_runtime::platform::thread::": "carbyne checks its own thread bookkeeping; the "
    "closures of ours that end up inlined there are reported by name when they are not",
    r"carbyne_runtime::platform::process_linux::": "starting a child, in the supervisor only",
    r"rage_os::child::Child>::start$": "the same, inlined",
}

# Calls through a register that cannot be followed, and what they are.
UNFOLLOWED = {
    r"rage_search::search::Search<.*>::(poll|report)$": "the clock, a function the kernel provides",
    r"rage_search::think::Worker<.*>::line::": "the same",
    r"core::fmt::": "text formatting, which calls back into the buffer it writes to",
}

FUNCTION = re.compile(r"^[0-9a-f]+ <(.*)>:$")
CALL = re.compile(r"\b(?:call|jmp|j[a-z]+)\s+[0-9a-f]+ <(.*?)(?:\+0x[0-9a-f]+)?>$")
THROUGH_TABLE = re.compile(r"\bcall\s+QWORD PTR \[rip.*# ([0-9a-f]+)(?: <(\w+)\$got>)?")
LOADED = re.compile(r"\bmov\s+r[a-z0-9]+,QWORD PTR \[rip.*<(\w+)\$got>")
INDIRECT = re.compile(r"\bcall\s+(?:QWORD PTR|r[a-z0-9]+|\*)")
SYMBOL = re.compile(r"^([0-9a-f]+) [tTwWvV] (.*)$")
RELATIVE = re.compile(r"^([0-9a-f]+)\s+[0-9a-f]+\s+R_\w+_RELATIVE\s+([0-9a-f]+)")


def output(*command: str) -> str:
    """Run a tool and return what it prints."""
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout


def table_targets(binary: str) -> dict[int, str]:
    """Which function each pointer in the relocated tables of the binary leads to."""
    names = {}
    for line in output("nm", "-C", binary).splitlines():
        if found := SYMBOL.match(line):
            names[int(found[1], 16)] = found[2]
    targets = {}
    for line in output("readelf", "-rW", binary).splitlines():
        if found := RELATIVE.match(line.strip()):
            targets[int(found[1], 16)] = names.get(int(found[2], 16), "")
    return targets


def main() -> int:
    """Check one binary."""
    text = output(
        "objdump", "-d", "--no-show-raw-insn", "-C", "-M", "intel", sys.argv[1]
    )
    targets = table_targets(sys.argv[1])
    calls: dict[str, set[str]] = collections.defaultdict(set)
    indirect: dict[str, int] = collections.defaultdict(int)
    loaded: set[str] = set()
    current = ""
    for line in text.splitlines():
        if found := FUNCTION.match(line):
            current = found[1]
            calls[current]
        elif found := CALL.search(line):
            if found[1] != current:
                calls[current].add(found[1])
        elif (found := THROUGH_TABLE.search(line)) and (
            target := found[2] or targets.get(int(found[1], 16))
        ):
            calls[current].add(target)
        elif found := LOADED.search(line):
            # Called through a register later on, any number of times.
            calls[current].add(found[1])
            loaded.add(current)
        elif INDIRECT.search(line) and current not in loaded:
            indirect[current] += 1

    ours = [name for name in calls if OURS.search(name)]
    if len(ours) < 5:
        print("no functions of ours found; is this a build with symbols?")
        return 1
    accepted = [re.compile(pattern) for pattern in ACCEPTED]
    unfollowed = [re.compile(pattern) for pattern in UNFOLLOWED]
    bad = 0
    for start in sorted(ours):
        if any(pattern.search(start) for pattern in accepted):
            continue
        seen, queue = {start: ""}, collections.deque([start])
        while queue:
            name = queue.popleft()
            if PANIC.search(name):
                path = [name]
                while seen[path[-1]]:
                    path.append(seen[path[-1]])
                print("can panic: " + "\n        <- ".join(path))
                bad += 1
                break
            for callee in calls.get(name, ()):
                if callee not in seen and not any(p.search(callee) for p in accepted):
                    seen[callee] = name
                    queue.append(callee)
        unknown = sum(
            indirect[n] for n in seen if not any(p.search(n) for p in unfollowed)
        )
        if "rage_search" in start and unknown:
            print(f"cannot follow {unknown} calls from {start}")
            bad += 1
    print(f"{len(ours)} functions checked, {bad} can panic")
    return min(bad, 1)


if __name__ == "__main__":
    sys.exit(main())
