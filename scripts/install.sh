#!/usr/bin/env bash
# Build headspot / headspotd and install them into ~/.cargo/bin.
#
#   scripts/install.sh                      build and install only
#   scripts/install.sh --service            + install and enable the systemd user service
#   scripts/install.sh --service --restart  + restart a running headspotd (playback pauses briefly)
#   scripts/install.sh --soloist /path      + set the Soloist path in the service (needs --service)
#   scripts/install.sh --dry-run            only print what would run; change nothing
set -eu

usage() {
  sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
}

service=0 restart=0 dry=0 soloist=""
while [ $# -gt 0 ]; do
  case $1 in
    --service) service=1 ;;
    --restart) restart=1 ;;
    --dry-run) dry=1 ;;
    --soloist)
      [ $# -ge 2 ] || { echo "error: --soloist needs a path" >&2; exit 2; }
      soloist=$2; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

if [ -n "$soloist" ]; then
  [ "$service" -eq 1 ] || { echo "error: --soloist must be used with --service" >&2; exit 2; }
  case $soloist in
    /*) ;;
    *) echo "error: --soloist must be an absolute path: $soloist" >&2; exit 2 ;;
  esac
  case $soloist in
    *[[:space:]\"\'\\\$%]*) echo "error: --soloist path contains an unsupported character" >&2; exit 2 ;;
  esac
fi
[ "$restart" -eq 0 ] || [ "$service" -eq 1 ] || { echo "error: --restart must be used with --service" >&2; exit 2; }

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"

run() {
  echo "+ $*"
  [ "$dry" -eq 1 ] || "$@"
}

# If cargo is not on PATH, load rustup's environment (for example in a shell opened right after installing).
if ! command -v cargo >/dev/null 2>&1 && [ -f "$HOME/.cargo/env" ]; then
  # shellcheck disable=SC1091
  . "$HOME/.cargo/env"
fi
if ! command -v cargo >/dev/null 2>&1; then
  echo "error: cargo not found. Install Rust: https://rustup.rs (then run . \"\$HOME/.cargo/env\")" >&2
  exit 1
fi

run cargo install --path crates/headspotd --locked
run cargo install --path crates/headspot --locked

if [ "$service" -eq 1 ]; then
  command -v systemctl >/dev/null 2>&1 || { echo "error: systemctl not found" >&2; exit 1; }
  unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
  unit="$unit_dir/headspotd.service"

  run mkdir -p "$unit_dir"
  if [ -f "$unit" ] && ! cmp -s contrib/systemd/headspotd.service "$unit"; then
    run cp "$unit" "$unit.bak"
    echo "  (the existing unit differs; saving it as $unit.bak)"
  fi
  run install -m 644 contrib/systemd/headspotd.service "$unit"

  if [ -n "$soloist" ]; then
    dropin="$unit_dir/headspotd.service.d/soloist.conf"
    run mkdir -p "$unit_dir/headspotd.service.d"
    echo "+ write $dropin"
    if [ "$dry" -eq 0 ]; then
      printf '[Service]\nEnvironment=HEADSPOT_SOLOIST_BIN=%s\n' "$soloist" > "$dropin"
    fi
  fi

  # Check before enabling: `enable --now` starts a stopped service with the new binary,
  # so only a service that was already running needs a restart.
  was_running=0
  if systemctl --user is-active --quiet headspotd 2>/dev/null; then was_running=1; fi

  run systemctl --user daemon-reload
  run systemctl --user enable --now headspotd

  if [ "$was_running" -eq 1 ]; then
    if [ "$restart" -eq 1 ]; then
      run systemctl --user restart headspotd
    else
      echo "note: headspotd is running. Restart it to use the new binary (playback pauses briefly):"
      echo "  systemctl --user restart headspotd    (or run this script again with --restart)"
    fi
  fi
fi

case ":$PATH:" in
  *":$HOME/.cargo/bin:"*) ;;
  *) echo "note: ~/.cargo/bin is not on PATH. Add this to ~/.bashrc or similar:  . \"\$HOME/.cargo/env\"" ;;
esac

echo "Done. Next: headspot doctor"
