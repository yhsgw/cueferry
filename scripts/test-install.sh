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
