#!/usr/bin/env bash
# Run a script of the trainer. PyTorch needs the system's graphics driver, so this uses a Python
# that uv manages instead of the one from Nix. usage: scripts/train.sh <script> [arguments]
set -euo pipefail
cd "$(dirname "$0")/.."
export UV_PYTHON_PREFERENCE=only-managed UV_PYTHON_DOWNLOADS=automatic
unset UV_PYTHON
script=$1
shift
exec uv run -q --project train --frozen python -I "train/$script" "$@"
