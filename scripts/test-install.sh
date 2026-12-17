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

# 3g. The device name: cueferry-<host name>, so several machines on one network do not collide.
# The host name comes from a fake `hostname` and `scutil` (a file each; no file means the command fails).
host_dir="$tmp/host-bin"
mkdir -p "$host_dir"
printf '#!/usr/bin/env bash\n[ -f "%s/hn" ] && cat "%s/hn" || exit 1\n' "$tmp" "$tmp" > "$host_dir/hostname"
printf '#!/usr/bin/env bash\n[ -f "%s/lhn" ] && cat "%s/lhn" || exit 1\n' "$tmp" "$tmp" > "$host_dir/scutil"
chmod +x "$host_dir/hostname" "$host_dir/scutil"
set_hn() { printf '%s\n' "$1" > "$tmp/hn"; }
set_lhn() { printf '%s\n' "$1" > "$tmp/lhn"; }
rm -f "$tmp/hn" "$tmp/lhn"
mac_run() { # mac_run <home> <args...> (the fake host name commands come first)
  local h=$1; shift
  : > "$tmp/launchctl-calls"
  HOME="$h" PATH="$host_dir:$tmp/os-Darwin:$fake:$real_path" scripts/install.sh "$@" 2>&1
}
lin_run() { # lin_run <home> <args...>
  local h=$1; shift
  echo inactive > "$state"
  HOME="$h" PATH="$host_dir:$fake:$PATH" scripts/install.sh "$@" 2>&1
}
lin_name() { sed -n 's/^Environment=CUEFERRY_SOLOIST_NAME=//p' "$1/.config/systemd/user/cueferryd.service.d/name.conf"; }
mac_name() { sed -n '/<key>CUEFERRY_SOLOIST_NAME<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}' "$1/Library/LaunchAgents/$label.plist"; }

# Linux
h="$tmp/n-lin1"; mkdir -p "$h"; set_hn "My-Laptop"
out=$(lin_run "$h" --service)
check "name linux: cueferry-<lowercased host>" [ "$(lin_name "$h")" = cueferry-my-laptop ]
check "name linux: the name is shown" grep -q 'device name: cueferry-my-laptop' <<<"$out"
check "name linux: hints at pairing" grep -q 'soloist -n cueferry-my-laptop --pair' <<<"$out"
set_hn "other"; lin_run "$h" --service >/dev/null
check "name linux: a reinstall keeps the chosen name" [ "$(lin_name "$h")" = cueferry-my-laptop ]
lin_run "$h" --service --name desk >/dev/null
check "name linux: --name changes it" [ "$(lin_name "$h")" = desk ]
printf '[Service]\nEnvironment=CUEFERRY_SOLOIST_NAME=cueferry-soloist\n' > "$h/.config/systemd/user/cueferryd.service.d/name.conf"
lin_run "$h" --service >/dev/null
check "name linux: the old default is replaced" [ "$(lin_name "$h")" = cueferry-other ]

h="$tmp/n-lin2"; mkdir -p "$h"; set_hn "Dev Box_01"
lin_run "$h" --service >/dev/null
check "name linux: spaces and symbols become hyphens" [ "$(lin_name "$h")" = cueferry-dev-box-01 ]
h="$tmp/n-lin3"; mkdir -p "$h"; set_hn "ホスト"
lin_run "$h" --service >/dev/null
check "name linux: a host name with no ASCII falls back" [ "$(lin_name "$h")" = cueferry-soloist ]
h="$tmp/n-lin4"; mkdir -p "$h"; rm -f "$tmp/hn"
lin_run "$h" --service >/dev/null
check "name linux: no host name falls back" [ "$(lin_name "$h")" = cueferry-soloist ]
h="$tmp/n-lin5"; mkdir -p "$h"; set_hn "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
lin_run "$h" --service >/dev/null
long_name=$(lin_name "$h")
check "name linux: at most 32 characters, not empty" bash -c '[ "${#1}" -gt 8 ] && [ "${#1}" -le 32 ]' _ "$long_name"
set_hn "aaaaaaaaaaaaaaaaaaaaaa-bbbbbbbbbbbbb"; h="$tmp/n-lin5b"; mkdir -p "$h"
lin_run "$h" --service >/dev/null
check "name linux: no trailing hyphen after cutting" bash -c '[ "${1%-}" = "$1" ] && [ "$1" = cueferry-aaaaaaaaaaaaaaaaaaaaaa ]' _ "$(lin_name "$h")"
h="$tmp/n-lin6"; mkdir -p "$h"
out=$(lin_run "$h" --service --dry-run --name desk)
check "name linux: dry-run writes nothing" [ ! -e "$h/.config" ]
check "name linux: dry-run names the drop-in" grep -q 'cueferryd.service.d/name.conf' <<<"$out"

for bad in "a b" "-x" "a_b" "" "$(printf 'a%.0s' $(seq 1 33))"; do
  lin_run "$tmp/n-bad" --service --dry-run --name "$bad" >/dev/null; code=$?
  check "name: '$bad' is rejected (exit 2)" [ "$code" -eq 2 ]
done
lin_run "$tmp/n-bad" --dry-run --name desk >/dev/null; code=$?
check "name: --name needs --service" [ "$code" -eq 2 ]
lin_run "$tmp/n-bad" --service --dry-run --name >/dev/null; code=$?
check "name: --name needs a value" [ "$code" -eq 2 ]

# macOS: LocalHostName first, then hostname -s
h="$tmp/n-mac1"; mkdir -p "$h"; rm -f "$mac_state" "$tmp/hn"; set_lhn "Yohei-MacBook"
out=$(mac_run "$h" --service)
check "name mac: from LocalHostName" [ "$(mac_name "$h")" = cueferry-yohei-macbook ]
check "name mac: the name is shown" grep -q 'device name: cueferry-yohei-macbook' <<<"$out"
check "name mac: no placeholder left" bash -c '! grep -q "@[A-Z_]*@" "$0"' "$h/Library/LaunchAgents/$label.plist"
set_lhn "Other"; mac_run "$h" --service >/dev/null
check "name mac: a reinstall keeps the chosen name" [ "$(mac_name "$h")" = cueferry-yohei-macbook ]
mac_run "$h" --service --name studio >/dev/null
check "name mac: --name changes it" [ "$(mac_name "$h")" = studio ]
sed 's/<string>studio<\/string>/<string>cueferry-soloist<\/string>/' "$h/Library/LaunchAgents/$label.plist" > "$tmp/p" \
  && cp "$tmp/p" "$h/Library/LaunchAgents/$label.plist"
mac_run "$h" --service >/dev/null
check "name mac: the old default is replaced" [ "$(mac_name "$h")" = cueferry-other ]

h="$tmp/n-mac2"; mkdir -p "$h"; rm -f "$mac_state" "$tmp/lhn"; set_hn "Foo"
mac_run "$h" --service >/dev/null
check "name mac: falls back to hostname -s" [ "$(mac_name "$h")" = cueferry-foo ]
h="$tmp/n-mac3"; mkdir -p "$h"; rm -f "$mac_state" "$tmp/lhn" "$tmp/hn"
mac_run "$h" --service >/dev/null
check "name mac: no host name falls back" [ "$(mac_name "$h")" = cueferry-soloist ]
rm -f "$tmp/hn" "$tmp/lhn"

# 3h. --pair: pair Soloist before the service starts. A fake soloist records its arguments and whether the
# service was already up (a real Soloist refuses to pair while another one uses the data directory).
mkdir -p "$tmp/soloist-bin"
cat > "$tmp/soloist-bin/soloist" <<EOF2
#!/usr/bin/env bash
echo "args: \$*" >> "$tmp/pair-calls"
if [ -f "$mac_state" ]; then echo "mac: loaded" >> "$tmp/pair-calls"; else echo "mac: not loaded" >> "$tmp/pair-calls"; fi
echo "linux: \$(cat "$state" 2>/dev/null)" >> "$tmp/pair-calls"
[ -z "\${SOLOIST_FAIL:-}" ]
EOF2
chmod +x "$tmp/soloist-bin/soloist"
fake_soloist="$tmp/soloist-bin/soloist"
pty_exec() { # run scripts/install.sh on a terminal (an environment prefix is passed on)
  python3 -I -c '
import os, pty, sys
pid, fd = pty.fork()
if pid == 0:
    os.execv("scripts/install.sh", ["install.sh"] + sys.argv[1:])
out = b""
while True:
    try:
        chunk = os.read(fd, 4096)
    except OSError:
        break
    if not chunk:
        break
    out += chunk
sys.stdout.buffer.write(out)
sys.exit(os.waitpid(pid, 0)[1] >> 8)
' "$@" 2>&1
}

h="$tmp/p-mac1"; mkdir -p "$h"; rm -f "$mac_state"; : > "$tmp/pair-calls"; : > "$tmp/launchctl-calls"; set_lhn "Pair-Mac"
out=$(HOME="$h" PATH="$host_dir:$tmp/os-Darwin:$fake:$real_path" pty_exec --service --pair --soloist "$fake_soloist"); code=$?
check "pair mac: exit 0" [ "$code" -eq 0 ]
check "pair mac: soloist gets the name, the data directory and --pair" \
  grep -qF "args: -n cueferry-pair-mac -D $h/Library/Application Support/soloist --pair" "$tmp/pair-calls"
check "pair mac: paired before the service was loaded" grep -q 'mac: not loaded' "$tmp/pair-calls"
check "pair mac: the service is started afterwards" called bootstrap
check "pair mac: no pairing hint after pairing" bash -c '! grep -q "Not paired yet" <<<"$0"' "$out"

# The service is up: refuse, and start nothing.
echo running > "$mac_state"; : > "$tmp/pair-calls"; : > "$tmp/launchctl-calls"
out=$(HOME="$h" PATH="$host_dir:$tmp/os-Darwin:$fake:$real_path" pty_exec --service --pair --soloist "$fake_soloist"); code=$?
check "pair mac: refused while the service is up" [ "$code" -ne 0 ]
check "pair mac: says to stop the service" grep -q 'Stop the service first' <<<"$out"
check "pair mac: soloist was not run" bash -c '[ ! -s "$0" ]' "$tmp/pair-calls"
check "pair mac: nothing was restarted" bash -c '! grep -qE "^(bootout|bootstrap|kickstart)" "$0"' "$tmp/launchctl-calls"
rm -f "$mac_state"

# Pairing fails: the service is not started.
: > "$tmp/pair-calls"; : > "$tmp/launchctl-calls"
out=$(SOLOIST_FAIL=1 HOME="$h" PATH="$host_dir:$tmp/os-Darwin:$fake:$real_path" pty_exec --service --pair --soloist "$fake_soloist"); code=$?
check "pair mac: a failed pairing fails the install" [ "$code" -ne 0 ]
check "pair mac: a failed pairing starts no service" bash -c '! grep -q "^bootstrap" "$0"' "$tmp/launchctl-calls"

# No terminal: print the command and go on.
: > "$tmp/pair-calls"; rm -f "$mac_state"
out=$(mac_run "$h" --service --pair --soloist "$fake_soloist" </dev/null); code=$?
check "pair without a terminal: exit 0" [ "$code" -eq 0 ]
check "pair without a terminal: soloist was not run" bash -c '[ ! -s "$0" ]' "$tmp/pair-calls"
check "pair without a terminal: prints the command" grep -q -- '-n cueferry-pair-mac -D .* --pair' <<<"$out"
check "pair without a terminal: the service still starts" called bootstrap

# Dry run: only the plan.
: > "$tmp/pair-calls"; rm -f "$mac_state"
out=$(mac_run "$h" --service --pair --dry-run --soloist "$fake_soloist")
check "pair dry-run: prints the command" grep -q -- '-n cueferry-pair-mac -D .* --pair' <<<"$out"
check "pair dry-run: soloist was not run" bash -c '[ ! -s "$0" ]' "$tmp/pair-calls"

lin_run "$tmp/p-bad" --pair >/dev/null; code=$?
check "pair: needs --service" [ "$code" -eq 2 ]

# Linux: the data directory follows XDG_DATA_HOME; paired before the unit is enabled.
h="$tmp/p-lin1"; mkdir -p "$h"; set_hn "Pair-Lin"; : > "$tmp/pair-calls"; echo inactive > "$state"
out=$(HOME="$h" XDG_DATA_HOME="$tmp/xdg-data" PATH="$host_dir:$fake:$PATH" pty_exec --service --pair --soloist "$fake_soloist"); code=$?
check "pair linux: exit 0" [ "$code" -eq 0 ]
check "pair linux: soloist gets the name and the data directory" \
  grep -qF "args: -n cueferry-pair-lin -D $tmp/xdg-data/soloist --pair" "$tmp/pair-calls"
check "pair linux: paired before the unit was enabled" grep -q 'linux: inactive' "$tmp/pair-calls"
check "pair linux: the unit is enabled afterwards" bash -c '[ "$(cat "$0")" = active ]' "$state"
rm -f "$tmp/hn" "$tmp/lhn"

# 3i. --no-now-playing / --now-playing: turn the macOS media keys off or on in the LaunchAgent, and keep the choice.
np_val() { sed -n '/<key>CUEFERRY_NOW_PLAYING<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}' "$1/Library/LaunchAgents/$label.plist"; }
h="$tmp/np-mac"; mkdir -p "$h"; rm -f "$mac_state"
mac_run "$h" --service >/dev/null
check "no-now-playing: not set by default" [ -z "$(np_val "$h")" ]
mac_run "$h" --service --no-now-playing >/dev/null
check "no-now-playing: written as 0" [ "$(np_val "$h")" = 0 ]
if command -v plutil >/dev/null 2>&1; then
  check "no-now-playing: plist is valid" plutil -lint "$h/Library/LaunchAgents/$label.plist"
else
  check "no-now-playing: plist is valid XML" python3 -I -c 'import plistlib,sys; plistlib.load(open(sys.argv[1],"rb"))' "$h/Library/LaunchAgents/$label.plist"
fi
mac_run "$h" --service >/dev/null
check "no-now-playing: a reinstall keeps it" [ "$(np_val "$h")" = 0 ]
XDG_CONFIG_HOME=/x/cfg mac_run "$h" --service >/dev/null
check "no-now-playing: kept next to XDG_CONFIG_HOME" bash -c '[ "$(sed -n "/<key>CUEFERRY_NOW_PLAYING<\\/key>/{n;s/.*<string>\\(.*\\)<\\/string>.*/\\1/p;}" "$0")" = 0 ] && grep -q "<string>/x/cfg</string>" "$0"' "$h/Library/LaunchAgents/$label.plist"
mac_run "$h" --service --now-playing >/dev/null
check "now-playing: turns it on again" [ -z "$(np_val "$h")" ]
mac_run "$h" --service >/dev/null
check "now-playing: and a reinstall keeps it on" [ -z "$(np_val "$h")" ]
out=$(mac_run "$h" --service --no-now-playing --now-playing); code=$?
check "now-playing: both flags are rejected" [ "$code" -eq 2 ]
out=$(mac_run "$h" --no-now-playing); code=$?
check "no-now-playing: needs --service" [ "$code" -eq 2 ]
h="$tmp/np-lin"; mkdir -p "$h"; set_hn "np"
out=$(lin_run "$h" --service --no-now-playing); code=$?
check "no-now-playing on Linux: accepted" [ "$code" -eq 0 ]
check "no-now-playing on Linux: says it has no effect" grep -q 'no effect' <<<"$out"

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
