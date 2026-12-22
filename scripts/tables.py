"""Fetch Syzygy endgame tablebases from the Internet Archive into data/tb, one file at a time.

By default all tables with up to five men, about 1 GB. With `--six GB` also as many of the
smallest six-man tables as fit, which the tests use as a sample.
"""

import argparse
import hashlib
import json
import pathlib
import sys
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent / "data" / "tb"
ARCHIVE = "https://archive.org"


def files(item: str) -> dict[str, tuple[int, str]]:
    """Return the size and SHA-1 of each table of an archive item."""
    with urllib.request.urlopen(f"{ARCHIVE}/metadata/{item}", timeout=120) as reply:
        listed = json.load(reply)["files"]
    return {
        f["name"]: (int(f["size"]), f["sha1"])
        for f in listed
        if f["name"].endswith((".rtbw", ".rtbz"))
    }


def fetch(item: str, name: str, digest: str) -> bool:
    """Fetch one table unless it is there already."""
    path = ROOT / name
    if path.exists():
        return True
    part = path.with_suffix(path.suffix + ".part")
    sha1 = hashlib.sha1(usedforsecurity=False)
    with (
        urllib.request.urlopen(
            f"{ARCHIVE}/download/{item}/{name}", timeout=120
        ) as reply,
        part.open("wb") as file,
    ):
        while data := reply.read(1 << 20):
            sha1.update(data)
            file.write(data)
    if sha1.hexdigest() != digest:
        part.unlink()
        print(f"{name} arrived damaged")
        return False
    part.rename(path)
    return True


def main() -> int:
    """Fetch what is missing."""
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--six", type=float, default=0, help="GB of six-man tables")
    options = parser.parse_args()
    ROOT.mkdir(parents=True, exist_ok=True)

    wanted = [
        ("Syzygy345", name, sha1) for name, (_, sha1) in files("Syzygy345").items()
    ]
    if options.six:
        wins, distances = files("Syzygy6WDL"), files("Syzygy6DTZ")
        sizes = {
            name.removesuffix(".rtbw"): size + distances[name[:-1] + "z"][0]
            for name, (size, _) in wins.items()
            if name[:-1] + "z" in distances
        }
        room = options.six * 1e9
        for name, size in sorted(sizes.items(), key=lambda pair: pair[1]):
            room -= size
            if room < 0:
                break
            wanted.append(("Syzygy6WDL", f"{name}.rtbw", wins[f"{name}.rtbw"][1]))
            wanted.append(("Syzygy6DTZ", f"{name}.rtbz", distances[f"{name}.rtbz"][1]))
    good = True
    for count, (item, name, digest) in enumerate(wanted, 1):
        good &= fetch(item, name, digest)
        if count % 25 == 0:
            print(f"{count} of {len(wanted)}", flush=True)
    return int(not good)


if __name__ == "__main__":
    sys.exit(main())
