"""Compare our source with other chess engines and print scores, never code.

The other engines are mostly GPL, and nobody working on this engine may read them. So their
source is downloaded into memory, turned into hashes, and dropped; only totals are printed.

Three scores for each pair of programs, as the share of the first one's fingerprints that the
second has too:
  exact   runs of 12 tokens with names and numbers as written
  shape   runs of 30 tokens where every name and every number counts as the same
  table   runs of 8 numbers in a row, as in piece-square tables
The scores of unrelated engines with each other show what is normal.
"""

import argparse
import hashlib
import io
import pathlib
import re
import subprocess
import sys
import tarfile
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent
OTHERS = {
    "Stockfish": "official-stockfish/Stockfish",
    "Viridithas": "cosmobobak/viridithas",
    "Reckless": "codedeliveryservice/Reckless",
    "Ethereal": "AndyGrant/Ethereal",
    "Berserk": "jhonnold/berserk",
    "Black Marlin": "jnlt3/blackmarlin",
    "Simbelmyne": "sroelants/simbelmyne",
    "Fathom": "jdart1/Fathom",
}
SOURCE = {".rs", ".c", ".cc", ".cpp", ".h", ".hpp"}
COMMENT = re.compile(r"//[^\n]*|/\*.*?\*/", re.DOTALL)
TOKEN = re.compile(
    r"(?P<text>\"(?:\\.|[^\"\\])*\")|(?P<number>\d[\w.]*)|(?P<name>[A-Za-z_]\w*)|(?P<mark>[^\s\w])"
)
KEYWORDS = {
    "as",
    "break",
    "const",
    "continue",
    "else",
    "enum",
    "fn",
    "for",
    "if",
    "impl",
    "in",
    "let",
    "loop",
    "match",
    "mod",
    "mut",
    "pub",
    "ref",
    "return",
    "self",
    "Self",
    "static",
    "struct",
    "super",
    "trait",
    "type",
    "unsafe",
    "use",
    "where",
    "while",
    "int",
    "void",
    "bool",
    "char",
    "double",
    "float",
    "case",
    "class",
    "default",
    "do",
    "goto",
    "inline",
    "namespace",
    "operator",
    "private",
    "public",
    "sizeof",
    "switch",
    "template",
    "typedef",
    "typename",
    "union",
    "unsigned",
    "using",
    "virtual",
}
Prints = dict[str, set[bytes]]


def runs(tokens: list[str], length: int) -> set[bytes]:
    """The hashes of all runs of this many tokens."""
    return {
        hashlib.blake2b(
            "\0".join(tokens[at : at + length]).encode(), digest_size=8
        ).digest()
        for at in range(len(tokens) - length + 1)
    }


def fingerprints(sources: list[str]) -> Prints:
    """Turn source files into hashes."""
    prints: Prints = {"exact": set(), "shape": set(), "table": set()}
    for source in sources:
        exact, shape, numbers = [], [], []
        for found in TOKEN.finditer(COMMENT.sub(" ", source)):
            text, kind = found[0], found.lastgroup
            exact.append(text)
            if kind == "number":
                numbers.append(text.rstrip("uUlLf"))
                shape.append("0")
            elif kind == "name" and text not in KEYWORDS:
                shape.append("x")
            else:
                shape.append('""' if kind == "text" else text)
                # Anything but commas and signs ends a table.
                if kind == "name" or text not in ",-()[]{}S":
                    prints["table"] |= table_runs(numbers)
                    numbers = []
        prints["exact"] |= runs(exact, 12)
        # A run of nothing but numbers and commas has no shape to speak of.
        prints["shape"] |= runs([t for t in shape if t not in "0,"], 30)
        prints["table"] |= table_runs(numbers)
    return prints


def table_runs(numbers: list[str]) -> set[bytes]:
    """Runs of numbers that are not all alike, nor simply counting."""
    kept = set()
    for at in range(len(numbers) - 7):
        run = numbers[at : at + 8]
        if len(set(run)) >= 5 and not all(n.isdigit() and int(n) < 64 for n in run):
            kept |= runs(run, 8)
    return kept


def ours() -> list[str]:
    """Our own source as committed or about to be."""
    names = subprocess.run(
        ["git", "ls-files", "-co", "--exclude-standard", "crates", "tools"],
        capture_output=True,
        text=True,
        check=True,
        cwd=ROOT,
    ).stdout.split()
    return [
        (ROOT / n).read_text() for n in names if pathlib.PurePath(n).suffix in SOURCE
    ]


def theirs(repository: str) -> list[str]:
    """The source of another program, which only ever exists in this process."""
    url = f"https://codeload.github.com/{repository}/tar.gz/HEAD"
    with urllib.request.urlopen(url, timeout=120) as reply:
        packed = io.BytesIO(reply.read())
    sources = []
    with tarfile.open(fileobj=packed, mode="r:gz") as archive:
        for member in archive:
            if member.isfile() and pathlib.PurePath(member.name).suffix in SOURCE:
                file = archive.extractfile(member)
                if file and member.size < 2_000_000:
                    sources.append(file.read().decode("utf-8", "replace"))
    return sources


def main() -> int:
    """Print the table."""
    argparse.ArgumentParser(
        description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter
    ).parse_args()
    programs = {"rage": fingerprints(ours())}
    for name, repository in OTHERS.items():
        programs[name] = fingerprints(theirs(repository))
    for score in ("exact", "shape", "table"):
        print(f"\n{score}: % of the row's fingerprints that the column has too")
        print(
            " " * 14 + "".join(f"{name[:10]:>12}" for name in programs) + "      count"
        )
        for name, prints in programs.items():
            mine = prints[score]
            row = [
                100 * len(mine & other[score]) / max(1, len(mine))
                for other in programs.values()
            ]
            cells = "".join(
                f"{'-' if other == name else f'{share:.2f}':>12}"
                for other, share in zip(programs, row, strict=True)
            )
            print(f"{name:14}{cells}{len(mine):11}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
