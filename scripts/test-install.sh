#!/usr/bin/env bash
# Tests for scripts/install.sh. Only --dry-run is used; no real build or systemd call happens.
set -u
cd "$(dirname "$0")/.." || exit 2

fail=0
check() { # check <name> <command that expresses the condition...>
  local name=$1; shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; fail=1; fi
}

# Put the real cargo on PATH before replacing HOME (the no-cargo test is done separately).
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home"
mkdir -p "$HOME"

# 1. Default: install the two crates with --locked; do not touch systemd.
out=$(scripts/install.sh --dry-run 2>&1); code=$?
check "default: exit 0" [ "$code" -eq 0 ]
check "default: installs cueferryd" grep -q 'cargo install --path crates/cueferryd --locked' <<<"$out"
check "default: installs cueferry" grep -q 'cargo install --path crates/cueferry --locked' <<<"$out"
check "default: does not call systemctl" bash -c '! grep -q systemctl <<<"$0"' "$out"

# 2. --service: install the unit and enable it.
out=$(scripts/install.sh --dry-run --service 2>&1); code=$?
check "service: exit 0" [ "$code" -eq 0 ]
check "service: installs the unit" grep -q 'systemd/user/cueferryd.service' <<<"$out"
check "service: daemon-reload" grep -q 'systemctl --user daemon-reload' <<<"$out"
check "service: enable --now" grep -q 'systemctl --user enable --now cueferryd' <<<"$out"

# 3. --soloist: write the drop-in (absolute paths only).
out=$(scripts/install.sh --dry-run --service --soloist /opt/soloist 2>&1)
check "soloist: drop-in" grep -q 'cueferryd.service.d/soloist.conf' <<<"$out"
scripts/install.sh --dry-run --service --soloist relative/soloist >/dev/null 2>&1
check "soloist: relative path is rejected" [ "$?" -ne 0 ]

# 3b. --restart and --soloist need --service.
scripts/install.sh --dry-run --restart >/dev/null 2>&1
check "restart alone is rejected" [ "$?" -ne 0 ]

# 3c. A running service needs a restart to use the new binary; a service that was not running does not.
# Real (non-dry) runs with fake cargo and systemctl; the fake systemctl keeps its state in a file,
# and `enable --now` makes it active, as the real one does.
fake="$tmp/fake-bin"
state="$tmp/unit-state"
mkdir -p "$fake" "$tmp/home-fake"
printf '#!/usr/bin/env bash\nexit 0\n' > "$fake/cargo"
cat > "$fake/systemctl" <<EOF2
#!/usr/bin/env bash
case "\$2" in
  is-active) [ "\$(cat "$state")" = active ] ;;
  enable) echo active > "$state" ;;
  restart) echo "restarted" >> "$tmp/calls" ;;
esac
EOF2
chmod +x "$fake/cargo" "$fake/systemctl"
fake_run() { # fake_run <initial state> <args...>
  echo "$1" > "$state"; : > "$tmp/calls"; shift
  HOME="$tmp/home-fake" PATH="$fake:$PATH" scripts/install.sh "$@" 2>&1
}
out=$(fake_run active --service)
check "running before: asks for a restart" grep -q 'is running' <<<"$out"
out=$(fake_run active --service --restart)
check "running before: --restart restarts" grep -q restarted "$tmp/calls"
out=$(fake_run inactive --service)
check "just started: no restart note" bash -c '! grep -q "is running" <<<"$0"' "$out"
out=$(fake_run inactive --service --restart)
check "just started: no restart" bash -c '! grep -q restarted "$0"' "$tmp/calls"

# 3d. --setup-config: create client_id.txt from a prompt (only on a terminal; never echo the value).
# A terminal is needed for the prompt, so `script` provides a pty. cargo is the fake one from above.
id32=0123456789abcdef0123456789abcdef
cfg_run() { # cfg_run <home> <stdin text, or NONE for /dev/null> <args...>
  local h=$1 input=$2; shift 2
  if [ "$input" = NONE ]; then
    HOME="$h" PATH="$fake:$PATH" scripts/install.sh "$@" </dev/null 2>&1
  else
    # Type after the prompt is up (input sent earlier would be echoed by the pty before `read -s` turns echo off).
    { sleep 1; printf '%s\n' "$input"; sleep 1; } | HOME="$h" PATH="$fake:$PATH" script -qec "scripts/install.sh $*" /dev/null 2>&1
  fi
}
mode_of() { stat -c %a "$1"; }

h="$tmp/h-dry"; mkdir -p "$h"
out=$(cfg_run "$h" NONE --dry-run --setup-config)
check "setup-config dry-run: shows the file" grep -q 'cueferry/client_id.txt' <<<"$out"
check "setup-config dry-run: writes nothing" bash -c '[ ! -e "$0/.config" ]' "$h"

h="$tmp/h-notty"; mkdir -p "$h"
out=$(cfg_run "$h" NONE --setup-config); code=$?
check "setup-config without a terminal: exit 0" [ "$code" -eq 0 ]
check "setup-config without a terminal: skips with a hint" grep -q 'CUEFERRY_CLIENT_ID' <<<"$out"
check "setup-config without a terminal: no file" bash -c '[ ! -e "$0/.config/cueferry/client_id.txt" ]' "$h"

h="$tmp/h-create"; mkdir -p "$h"
out=$(cfg_run "$h" "$id32" --setup-config)
f="$h/.config/cueferry/client_id.txt"
check "setup-config: creates the file" bash -c '[ "$(cat "$0")" = "$1" ]' "$f" "$id32"
check "setup-config: file mode is 600" [ "$(mode_of "$f")" = 600 ]
check "setup-config: directory mode is 700" [ "$(mode_of "$h/.config/cueferry")" = 700 ]
check "setup-config: never prints the value" bash -c '! grep -q "$1" <<<"$0"' "$out" "$id32"
check "setup-config: no warning for a 32-digit hex value" bash -c '! grep -qi "warning" <<<"$0"' "$out"

h="$tmp/h-keep"; mkdir -p "$h/.config/cueferry"
printf 'keepme\n' > "$h/.config/cueferry/client_id.txt"
out=$(cfg_run "$h" "$id32" --setup-config)
check "setup-config: an existing file is left alone" bash -c '[ "$(cat "$0")" = keepme ]' "$h/.config/cueferry/client_id.txt"
check "setup-config: says it left the file alone" grep -q 'already exists' <<<"$out"

h="$tmp/h-short"; mkdir -p "$h"
out=$(cfg_run "$h" "short" --setup-config)
check "setup-config: odd value is still written" bash -c '[ "$(cat "$0")" = short ]' "$h/.config/cueferry/client_id.txt"
check "setup-config: odd value gets a warning" grep -qi 'warning' <<<"$out"

h="$tmp/h-empty"; mkdir -p "$h"
out=$(cfg_run "$h" "" --setup-config)
check "setup-config: empty input writes nothing" bash -c '[ ! -e "$0/.config/cueferry/client_id.txt" ]' "$h"

h="$tmp/h-xdg"; mkdir -p "$h"
out=$(XDG_CONFIG_HOME="$tmp/xdg-cfg" cfg_run "$h" "$id32" --setup-config)
check "setup-config: honours XDG_CONFIG_HOME" [ -f "$tmp/xdg-cfg/cueferry/client_id.txt" ]

# 4. An invalid argument fails.
scripts/install.sh --nope >/dev/null 2>&1
check "invalid argument exits non-zero" [ "$?" -ne 0 ]

# 5. --dry-run writes nothing.
check "dry-run: HOME stays empty" bash -c '[ -z "$(ls -A "$0")" ]' "$HOME"

# 6. Without cargo, fail and show how to install it.
out=$(PATH=/usr/bin:/bin scripts/install.sh --dry-run 2>&1); code=$?
if command -v cargo >/dev/null 2>&1 && [ "$(dirname "$(command -v cargo)")" = /usr/bin ]; then
  echo "skip: no-cargo test (cargo is in /usr/bin)"
else
  check "no cargo: exits non-zero" [ "$code" -ne 0 ]
  check "no cargo: points to rustup" grep -q 'rustup' <<<"$out"
fi

exit "$fail"
