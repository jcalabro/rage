"""Kill engine workers at random while a match runs, to show that no game is lost by it."""

import os
import pathlib
import random
import resource
import signal
import sys
import time


def workers(name: str) -> list[int]:
    """The worker processes of engines whose executable is called `name`."""
    found = []
    for entry in pathlib.Path("/proc").iterdir():
        if not entry.name.isdigit():
            continue
        try:
            command = (entry / "cmdline").read_bytes().split(b"\0")
            target = os.readlink(entry / "exe")
        except OSError:
            continue
        if b"--worker" in command and pathlib.Path(target).name == name:
            found.append(int(entry.name))
    return found


def main() -> int:
    """Kill workers until told to stop or the time is up."""
    name, seconds, pause = sys.argv[1], float(sys.argv[2]), float(sys.argv[3])
    kills, end = 0, time.monotonic() + seconds
    signals = [signal.SIGKILL, signal.SIGSEGV, signal.SIGABRT, signal.SIGBUS]
    while time.monotonic() < end:
        victims = workers(name)
        if victims:
            try:
                victim = random.choice(victims)
                # Our own kills are not worth a memory dump on disk.
                resource.prlimit(victim, resource.RLIMIT_CORE, (0, 0))
                os.kill(victim, random.choice(signals))
                kills += 1
            except (ProcessLookupError, PermissionError):
                pass
        time.sleep(pause)
    print(f"{kills} workers killed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
