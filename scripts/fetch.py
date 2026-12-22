"""Fetch the opening books and the opponents used for testing, each pinned by its hash.

Nothing here is part of the engine. Opponents are run as black boxes; of their archives only the
executable is unpacked, never the source code.
"""

import hashlib
import io
import pathlib
import sys
import tarfile
import urllib.request
import zipfile

ROOT = pathlib.Path(__file__).resolve().parent.parent / "data"
BOOKS = "https://raw.githubusercontent.com/official-stockfish/books/426eca422c202ef381a1380ada1873a7f185c4b9"
STOCKFISH = "https://github.com/official-stockfish/Stockfish/releases/download"
FASTCHESS = "https://github.com/Disservin/fastchess/releases/download"

# Where from, the hash of the download, the member to unpack, where to.
ITEMS = [
    # CC0-1.0.
    (
        f"{BOOKS}/UHO_Lichess_4852_v1.epd.zip",
        "4e298f11e8acfa106babe02968f2e61582145e7874c59284690b20b9650e0e07",
        "UHO_Lichess_4852_v1.epd",
        "books/UHO_Lichess_4852_v1.epd",
    ),
    # GPL-3.0, only played against.
    (
        f"{STOCKFISH}/sf_19/stockfish-linux-x86-64-universal.tar.gz",
        "9defc0d4e55d49c65a6d042f3e571a39fcea499ade6dbe741b53b8c65e03611f",
        "stockfish/stockfish-linux-x86-64-universal",
        "opponents/stockfish-19",
    ),
    # MIT, to check our own match runner.
    (
        f"{FASTCHESS}/v1.8.3-alpha/fastchess-linux-x86-64.tar",
        "7ab4879eda78de88f210d87c04c65f9ea274d20e18d4f1745c6a3ddd8ef35d7e",
        "fastchess-linux-x86-64/fastchess",
        "opponents/fastchess",
    ),
]


def unpack(data: bytes, name: str, member: str) -> bytes:
    """Return one member of an archive."""
    if name.endswith(".zip"):
        with zipfile.ZipFile(io.BytesIO(data)) as archive:
            return archive.read(member)
    with tarfile.open(fileobj=io.BytesIO(data)) as archive:
        found = archive.extractfile(member)
        if found is None:
            raise ValueError(f"{member} is not a file")
        return found.read()


def main() -> int:
    """Fetch whatever is missing."""
    for url, digest, member, target in ITEMS:
        path = ROOT / target
        if path.exists():
            continue
        print(f"fetching {target}")
        with urllib.request.urlopen(url, timeout=120) as reply:
            data = reply.read()
        if hashlib.sha256(data).hexdigest() != digest:
            print(f"{url} is not the file it used to be")
            return 1
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(unpack(data, url, member))
        path.chmod(0o755 if "opponents" in target else 0o644)
    return 0


if __name__ == "__main__":
    sys.exit(main())
