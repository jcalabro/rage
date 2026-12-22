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
FATHOM = "https://raw.githubusercontent.com/jdart1/Fathom/c9c6fef0dddc05d2e242c183acf5833149ab676d"
FASTCHESS = "https://github.com/Disservin/fastchess/releases/download"

FATHOM_FILES = {
    "LICENSE": "c8038055839bd02f995cd7d1bba19657720097f5604411a7977ebcb5b4a37759",
    "src/tbprobe.c": "7ed0cc80626271342bfe413d6c421756b6851f977a064461f5f555e1b598df35",
    "src/tbprobe.h": "dc7808dc58c2a1af921a612f94041b917dfac94d3215a76a2b2b0c53c94ea561",
    "src/tbchess.c": "119f19fa8714686798ca7be011e5b234f99c93aec751e9492f2664757d6c029d",
    "src/tbconfig.h": "69fe1821b471164bd759cf46c486d55b7fa727e348a5ee306b18d19537ac3a03",
    "src/stdendian.h": "e5b8187eec89ef83e731ea92be8ca0df4b533d8d21075fc4e2c86b4b00d7b7c3",
}

# Where from, the hash of the download, the member to unpack if it is an archive, where to.
ITEMS = [
    # MIT, to check our endgame tables.
    *(
        (f"{FATHOM}/{path}", digest, "", f"fathom/{path.removeprefix('src/')}")
        for path, digest in FATHOM_FILES.items()
    ),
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
    """Return one member of an archive, or the whole file if it is none."""
    if not member:
        return data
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
