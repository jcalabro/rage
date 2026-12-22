"""Print the path of the newest built test or bench binary: newest.py <profile> <name>."""

import pathlib
import re
import sys

profile, name = sys.argv[1:3]
root = pathlib.Path(__file__).resolve().parent.parent
base = root / "target" / "x86_64-unknown-linux-gnu" / profile
found = [
    path
    for path in base.rglob(f"{name}-*")
    if path.is_file() and re.fullmatch(rf"{name}-[0-9a-f]+", path.name)
]
print(max(found, key=lambda path: path.stat().st_mtime))
