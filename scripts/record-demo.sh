#!/usr/bin/env bash
# Record docs/img/demo.gif with `vhs` against the demo daemon (made-up data, no account, no network).
# Needs `vhs`, `ttyd`, and `ffmpeg` on PATH. Run it from the repository root.
set -euo pipefail

cd "$(dirname "$0")/.."
for tool in vhs ttyd ffmpeg; do
  command -v "$tool" >/dev/null || { echo "error: $tool is not on PATH" >&2; exit 1; }
done

cargo build -q -p cueferry -p cueferryd --example demo_daemon
dir=$(mktemp -d)
chmod 700 "$dir"
daemon=
cleanup() {
  [ -z "$daemon" ] || kill "$daemon" 2>/dev/null || true
  rm -rf "$dir"
}
trap cleanup EXIT

target/debug/examples/demo_daemon "$dir" >"$dir/socket-path" &
daemon=$!
for _ in $(seq 1 50); do
  [ -s "$dir/socket-path" ] && break
  sleep 0.1
done
[ -s "$dir/socket-path" ] || { echo "error: the demo daemon did not start" >&2; exit 1; }

export CUEFERRY_SOCKET
CUEFERRY_SOCKET=$(cat "$dir/socket-path")
export CUEFERRY_LANG=en CUEFERRY_COVER=off
export PATH="$PWD/target/debug:$PATH"
vhs contrib/demo/demo.tape
