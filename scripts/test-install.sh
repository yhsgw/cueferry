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

# The OS is chosen with a fake `uname`, so both branches run on either OS.
for os in Linux Darwin; do
  mkdir -p "$tmp/os-$os"
  printf '#!/usr/bin/env bash\necho %s\n' "$os" > "$tmp/os-$os/uname"
  chmod +x "$tmp/os-$os/uname"
done
# The Linux branch needs a systemctl, which a Mac does not have (nothing is running: every query fails).
printf '#!/usr/bin/env bash\nexit 1\n' > "$tmp/os-Linux/systemctl"
chmod +x "$tmp/os-Linux/systemctl"
real_path=$PATH
export PATH="$tmp/os-Linux:$PATH"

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
    # A pty made by Python: the options of `script` differ between Linux and macOS. The input is typed
    # after the prompt is up (sent earlier, the pty would echo it before `read -s` turns echo off).
    HOME="$h" PATH="$fake:$PATH" PTY_INPUT="$input" python3 -I -c '
import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execv("scripts/install.sh", ["install.sh"] + sys.argv[1:])
out, sent = b"", False
while True:
    try:
        chunk = os.read(fd, 4096)
    except OSError:
        break
    if not chunk:
        break
    out += chunk
    if not sent and b"empty to skip" in out:
        import time
        time.sleep(0.3)
        os.write(fd, os.environ["PTY_INPUT"].encode() + b"\n")
        sent = True
sys.stdout.buffer.write(out)
sys.exit(os.waitpid(pid, 0)[1] >> 8)
' "$@" 2>&1
  fi
}
mode_of() { ls -ld "$1" | cut -c1-10; }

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
check "setup-config: file mode is 600" [ "$(mode_of "$f")" = -rw------- ]
check "setup-config: directory mode is 700" [ "$(mode_of "$h/.config/cueferry")" = drwx------ ]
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

# 3e. The Client ID is saved before the service starts (a daemon without one fails at once).
h="$tmp/h-order"; mkdir -p "$h"
out=$(cfg_run "$h" NONE --dry-run --service --setup-config)
check "setup-config comes before the service" bash -c \
  '[ "$(grep -n client_id.txt <<<"$0" | head -1 | cut -d: -f1)" -lt "$(grep -n "enable --now" <<<"$0" | cut -d: -f1)" ]' "$out"

# 3f. macOS: a LaunchAgent. The fake launchctl keeps "stopped" or "running" in a file, or none if not loaded.
label=io.github.yhsgw.cueferryd
mac_state="$tmp/agent-state"
cat > "$fake/launchctl" <<EOF2
#!/usr/bin/env bash
echo "\$*" >> "$tmp/launchctl-calls"
case "\$1" in
  print) [ -f "$mac_state" ] || exit 113; echo "state = \$(cat "$mac_state")" ;;
  bootstrap) echo running > "$mac_state" ;;
  bootout) rm -f "$mac_state" ;;
  kickstart) echo running > "$mac_state" ;;
esac
EOF2
chmod +x "$fake/launchctl"
mac_run() { # mac_run <home> <args...>
  local h=$1; shift
  : > "$tmp/launchctl-calls"
  HOME="$h" PATH="$tmp/os-Darwin:$fake:$real_path" scripts/install.sh "$@" 2>&1
}
called() { grep -q "^$1" "$tmp/launchctl-calls"; }

h="$tmp/h mac & <x>"; mkdir -p "$h"
plist="$h/Library/LaunchAgents/$label.plist"
rm -f "$mac_state"
out=$(mac_run "$h" --service --dry-run)
check "mac dry-run: names the plist" grep -q "LaunchAgents/$label.plist" <<<"$out"
check "mac dry-run: writes nothing" [ ! -e "$h/Library" ]
out=$(mac_run "$h" --service --soloist "/opt/my tools/soloist"); code=$?
check "mac: exit 0" [ "$code" -eq 0 ]
check "mac: no systemctl" bash -c '! grep -q systemctl <<<"$0"' "$out"
check "mac: plist written" [ -f "$plist" ]
check "mac: log directory made" [ -d "$h/Library/Logs/cueferry" ]
check "mac: bootstrapped" called bootstrap
check "mac: absolute daemon path, XML escaped" grep -q "<string>$tmp/h mac &amp; &lt;x&gt;/.cargo/bin/cueferryd</string>" "$plist"
check "mac: soloist path may contain a space" grep -q '<string>/opt/my tools/soloist</string>' "$plist"
check "mac: no placeholder left" bash -c '! grep -q "@[A-Z_]*@" "$0"' "$plist"
check "mac: no XDG_CONFIG_HOME unless set" bash -c '! grep -q XDG_CONFIG_HOME "$0"' "$plist"
if command -v plutil >/dev/null 2>&1; then
  check "mac: plist is valid" plutil -lint "$plist"
else
  check "mac: plist is valid XML" python3 -I -c 'import plistlib,sys; plistlib.load(open(sys.argv[1],"rb"))' "$plist"
fi

out=$(mac_run "$h" --service)
check "mac: the chosen soloist path is kept" grep -q '<string>/opt/my tools/soloist</string>' "$plist"
check "mac running: not restarted" bash -c '! grep -qE "^(bootout|bootstrap|kickstart)" "$0"' "$tmp/launchctl-calls"
check "mac running: says so" grep -q 'is running' <<<"$out"

out=$(mac_run "$h" --service --soloist /opt/other)
check "mac changed plist: still not restarted" bash -c '! grep -qE "^(bootout|bootstrap)" "$0"' "$tmp/launchctl-calls"
check "mac changed plist: old one saved" grep -q '/opt/my tools/soloist' "$plist.bak"

mac_run "$h" --service --restart >/dev/null
check "mac restart: bootout then bootstrap" bash -c \
  '[ "$(grep -n ^bootout "$0" | cut -d: -f1)" -lt "$(grep -n ^bootstrap "$0" | cut -d: -f1)" ]' "$tmp/launchctl-calls"

echo stopped > "$mac_state"
out=$(mac_run "$h" --service)
check "mac loaded but stopped: started" called kickstart
check "mac loaded but stopped: no restart note" bash -c '! grep -q "is running" <<<"$0"' "$out"

XDG_CONFIG_HOME=/x/cfg mac_run "$h" --service --restart >/dev/null
check "mac: XDG_CONFIG_HOME is passed on" grep -q '<string>/x/cfg</string>' "$plist"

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
