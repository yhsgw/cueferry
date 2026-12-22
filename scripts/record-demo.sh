#!/usr/bin/env bash
# Record docs/img/demo.gif with `vhs` against the demo daemon (made-up data, no account, no network).
# Needs `vhs`, `ttyd`, and `ffmpeg` on PATH.
set -euo pipefail

cd "$(dirname "$0")/.."
for tool in vhs ttyd ffmpeg; do
  command -v "$tool" >/dev/null || { echo "error: $tool is not on PATH" >&2; exit 1; }
done

export CUEFERRY_LANG=en
scripts/demo.sh vhs contrib/demo/demo.tape
