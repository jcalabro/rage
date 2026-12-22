"""Print the workspace's rustflags plus those for a level of processor, because the environment
variable that adds flags would otherwise replace the ones in .cargo/config.toml."""

import pathlib
import sys
import tomllib

# The fourth level of x86-64 is ten years old. Processors that are fast with 512-bit registers also
# have these. Compilers still avoid wide registers at that level, for the sake of the first ones.
LEVELS = {
    "x86-64-avx512": "-C target-cpu=x86-64-v4 -C target-feature=+avx512vnni,+avx512vbmi,+avx512vbmi2,"
    "+avx512bitalg,+avx512vpopcntdq,+avx512ifma,+gfni,+vaes,+vpclmulqdq,-prefer-256-bit",
}
root = pathlib.Path(__file__).resolve().parent.parent
config = tomllib.loads((root / ".cargo" / "config.toml").read_text())
flags = config["target"]["x86_64-unknown-linux-gnu"]["rustflags"]
level = sys.argv[1]
print(" ".join([*flags, LEVELS.get(level, f"-C target-cpu={level}")]))
