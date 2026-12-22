"""Check the shape of a release binary: static, position independent, no interpreter, and no
segment that is both writable and executable."""

import pathlib
import struct
import sys

PT_DYNAMIC, PT_INTERP, PT_GNU_STACK = 2, 3, 0x6474E551
DT_NEEDED = 1
ET_DYN = 3


def main() -> int:
    data = pathlib.Path(sys.argv[1]).read_bytes()
    problems: list[str] = []
    if data[:4] != b"\x7fELF" or struct.unpack_from("<H", data, 16)[0] != ET_DYN:
        problems.append("not a position independent ELF file")
    offset = struct.unpack_from("<Q", data, 32)[0]
    size, count = struct.unpack_from("<HH", data, 54)
    for i in range(count):
        kind, flags, start, _, _, length = struct.unpack_from(
            "<IIQQQQ", data, offset + i * size
        )
        if kind == PT_INTERP:
            problems.append("has an interpreter")
        if flags & 3 == 3 or (kind == PT_GNU_STACK and flags & 1):
            problems.append("has a writable and executable segment")
        if kind == PT_DYNAMIC:
            tags = struct.iter_unpack("<qQ", data[start : start + length])
            if any(tag == DT_NEEDED for tag, _ in tags):
                problems.append("needs a shared library")
    for problem in problems:
        print(f"{sys.argv[1]}: {problem}", file=sys.stderr)
    return int(bool(problems))


if __name__ == "__main__":
    sys.exit(main())
