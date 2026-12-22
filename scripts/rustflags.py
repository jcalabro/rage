"""Print the workspace's rustflags plus a target CPU, because the environment variable that adds
flags would otherwise replace the ones in .cargo/config.toml."""

import pathlib
import sys
import tomllib

root = pathlib.Path(__file__).resolve().parent.parent
config = tomllib.loads((root / ".cargo" / "config.toml").read_text())
flags = config["target"]["x86_64-unknown-linux-gnu"]["rustflags"]
print(" ".join([*flags, "-C", f"target-cpu={sys.argv[1]}"]))
