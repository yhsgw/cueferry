#!/usr/bin/env bash
# Tests for scripts/uninstall.sh. Real runs use fake cargo, systemctl and cueferry; HOME is a temp directory.
set -u
cd "$(dirname "$0")/.." || exit 2
root=$PWD

fail=0
check() { # check <name> <command that expresses the condition...>
  local name=$1; shift
  if "$@"; then echo "ok   $name"; else echo "FAIL $name"; fail=1; fi
}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export HOME="$tmp/home"
unset XDG_CONFIG_HOME
unit_dir="$HOME/.config/systemd/user"
cfg="$HOME/.config/cueferry"

fake="$tmp/fake-bin"
calls="$tmp/calls"
mkdir -p "$fake"
for tool in cargo systemctl cueferry; do
  printf '#!/usr/bin/env bash\necho "%s $*" >> "%s"\n' "$tool" "$calls" > "$fake/$tool"
  chmod +x "$fake/$tool"
done
for os in Linux Darwin; do
  mkdir -p "$tmp/os-$os"
  printf '#!/usr/bin/env bash\necho %s\n' "$os" > "$tmp/os-$os/uname"
  chmod +x "$tmp/os-$os/uname"
done
printf '#!/usr/bin/env bash\necho "launchctl $*" >> "%s"\n' "$calls" > "$fake/launchctl"
chmod +x "$fake/launchctl"
real_path=$PATH
export PATH="$tmp/os-Linux:$fake:$PATH"

setup() { # an installed state: unit, drop-in, backup, and a config directory
  rm -rf "$HOME" "$calls"
  mkdir -p "$unit_dir/cueferryd.service.d" "$cfg"
  echo unit > "$unit_dir/cueferryd.service"
  echo bak > "$unit_dir/cueferryd.service.bak"
  echo dropin > "$unit_dir/cueferryd.service.d/soloist.conf"
  echo lang > "$cfg/lang"
}
ran() { grep -q "$1" "$calls" 2>/dev/null; }

# 1. --dry-run changes nothing and lists the steps.
setup
out=$(scripts/uninstall.sh --dry-run 2>&1); code=$?
check "dry-run: exit 0" [ "$code" -eq 0 ]
check "dry-run: mentions disabling the service" grep -q 'systemctl --user disable --now cueferryd' <<<"$out"
check "dry-run: mentions cargo uninstall" grep -q 'cargo uninstall' <<<"$out"
check "dry-run: unit is untouched" [ -f "$unit_dir/cueferryd.service" ]
check "dry-run: nothing was executed" [ ! -e "$calls" ]

# 2. Default: stop the service, remove the unit and drop-in, uninstall the binaries; keep the login, config and backup.
setup
scripts/uninstall.sh >/dev/null 2>&1; code=$?
check "default: exit 0" [ "$code" -eq 0 ]
check "default: service disabled" ran 'systemctl --user disable --now cueferryd'
check "default: daemon-reload" ran 'systemctl --user daemon-reload'
check "default: unit removed" [ ! -e "$unit_dir/cueferryd.service" ]
check "default: drop-in removed" [ ! -e "$unit_dir/cueferryd.service.d/soloist.conf" ]
check "default: drop-in directory removed" [ ! -d "$unit_dir/cueferryd.service.d" ]
check "default: binaries uninstalled" ran 'cargo uninstall cueferry cueferryd'
check "default: config kept" [ -f "$cfg/lang" ]
check "default: backup kept" [ -f "$unit_dir/cueferryd.service.bak" ]
check "default: no logout" bash -c '! grep -q "cueferry logout" "$0"' "$calls"

# 3. Running it again (nothing installed) still succeeds.
scripts/uninstall.sh >/dev/null 2>&1
check "second run: exit 0" [ "$?" -eq 0 ]

# 4. --purge --yes: log out first (while the daemon runs), then remove the config.
setup
scripts/uninstall.sh --purge --yes >/dev/null 2>&1; code=$?
check "purge: exit 0" [ "$code" -eq 0 ]
check "purge: config removed" [ ! -e "$cfg" ]
check "purge: logged out" ran 'cueferry logout'
check "purge: logout comes before the service stops" bash -c \
  '[ "$(grep -n "cueferry logout" "$0" | cut -d: -f1)" -lt "$(grep -n "disable --now" "$0" | cut -d: -f1)" ]' "$calls"

# 5. --purge without --yes asks; with no terminal (stdin closed) it stops and changes nothing.
setup
scripts/uninstall.sh --purge </dev/null >/dev/null 2>&1
check "purge without --yes: refused" [ "$?" -ne 0 ]
check "purge without --yes: nothing removed" [ -f "$cfg/lang" ] 
check "purge without --yes: no calls" [ ! -e "$calls" ]

# 6. --purge --dry-run lists the extra steps without asking.
setup
out=$(scripts/uninstall.sh --purge --dry-run </dev/null 2>&1); code=$?
check "purge dry-run: exit 0" [ "$code" -eq 0 ]
check "purge dry-run: lists logout" grep -q 'cueferry logout' <<<"$out"
check "purge dry-run: lists the config removal" grep -q 'rm -rf .*cueferry' <<<"$out"
check "purge dry-run: config untouched" [ -f "$cfg/lang" ]

# 7. XDG_CONFIG_HOME is honoured.
setup
mkdir -p "$tmp/xdg/systemd/user" "$tmp/xdg/cueferry"
echo unit > "$tmp/xdg/systemd/user/cueferryd.service"
XDG_CONFIG_HOME="$tmp/xdg" scripts/uninstall.sh --purge --yes >/dev/null 2>&1
check "xdg: unit removed" [ ! -e "$tmp/xdg/systemd/user/cueferryd.service" ]
check "xdg: config removed" [ ! -e "$tmp/xdg/cueferry" ]

# 7b. macOS: unload the agent and remove its plist; --purge also removes the logs and the runtime directory.
label=io.github.yhsgw.cueferryd
agents="$HOME/Library/LaunchAgents"
mac_setup() {
  setup
  mkdir -p "$agents" "$HOME/Library/Logs/cueferry" "$HOME/Library/Caches/cueferry"
  echo plist > "$agents/$label.plist"
}
mac() { PATH="$tmp/os-Darwin:$fake:$real_path" scripts/uninstall.sh "$@" 2>&1; }

mac_setup
out=$(mac); code=$?
check "mac: exit 0" [ "$code" -eq 0 ]
check "mac: agent unloaded" ran 'launchctl bootout'
check "mac: plist removed" [ ! -e "$agents/$label.plist" ]
check "mac: no systemctl" bash -c '! grep -q systemctl "$0"' "$calls"
check "mac: config and logs kept" [ -f "$cfg/lang" -a -d "$HOME/Library/Logs/cueferry" ]

mac_setup
mac --purge --yes >/dev/null
check "mac purge: logs removed" [ ! -e "$HOME/Library/Logs/cueferry" ]
check "mac purge: runtime directory removed" [ ! -e "$HOME/Library/Caches/cueferry" ]

# 7c. A logout that fails is reported: the tokens may still be stored.
setup
printf '#!/usr/bin/env bash\nexit 1\n' > "$fake/cueferry"
out=$(scripts/uninstall.sh --purge --yes 2>&1); code=$?
check "failed logout: non-zero exit" [ "$code" -ne 0 ]
check "failed logout: says the tokens may remain" grep -q 'tokens may still be stored' <<<"$out"
check "failed logout: still uninstalls" [ ! -e "$unit_dir/cueferryd.service" ]

# 8. Bad arguments.
scripts/uninstall.sh --nope >/dev/null 2>&1
check "unknown argument is rejected" [ "$?" -eq 2 ]
scripts/uninstall.sh --help >/dev/null 2>&1
check "--help exits 0" [ "$?" -eq 0 ]

exit $fail
