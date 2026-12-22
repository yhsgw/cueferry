#!/usr/bin/env bash
# Try the TUI with made-up data: no account, no network, no sound, and none of your settings.
#
#   scripts/demo.sh                 # the TUI (this source tree, not the installed one)
#   scripts/demo.sh <command ...>   # another command against the demo, for example: cueferry now
#
# It starts the demo daemon (crates/cueferryd/examples/demo_daemon) in a temporary directory and stops it at the end.
# Your real daemon is not touched. CUEFERRY_LANG chooses the language, as usual.
set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
(cd "$root" && cargo build -q -p cueferry -p cueferryd --bins --example demo_daemon)

# Directly under /tmp: the path of a Unix socket has to be short (macOS: 103 bytes).
dir=$(mktemp -d /tmp/cfdemo.XXXXXX)
daemon=
cleanup() {
  [ -z "$daemon" ] || kill "$daemon" 2>/dev/null || true
  rm -rf "$dir"
}
trap cleanup EXIT

"$root/target/debug/examples/demo_daemon" "$dir" >"$dir/socket-path" &
daemon=$!
for _ in $(seq 1 50); do
  [ -s "$dir/socket-path" ] && break
  sleep 0.1
done
[ -s "$dir/socket-path" ] || { echo "error: the demo daemon did not start" >&2; exit 1; }

CUEFERRY_SOCKET=$(cat "$dir/socket-path")
# Your keys.conf and saved language are neither read nor written.
XDG_CONFIG_HOME="$dir/config"
export CUEFERRY_SOCKET XDG_CONFIG_HOME CUEFERRY_COVER=off
export PATH="$root/target/debug:$PATH"
if [ $# -eq 0 ]; then
  set -- cueferry tui
fi
"$@"
