#!/usr/bin/env bash
# Tests for scripts/uninstall.sh. Real runs use fake cargo, systemctl and headspot; HOME is a temp directory.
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
cfg="$HOME/.config/headspot"

fake="$tmp/fake-bin"
calls="$tmp/calls"
mkdir -p "$fake"
for tool in cargo systemctl headspot; do
  printf '#!/usr/bin/env bash\necho "%s $*" >> "%s"\n' "$tool" "$calls" > "$fake/$tool"
  chmod +x "$fake/$tool"
done
export PATH="$fake:$PATH"

setup() { # an installed state: unit, drop-in, backup, and a config directory
  rm -rf "$HOME" "$calls"
  mkdir -p "$unit_dir/headspotd.service.d" "$cfg"
  echo unit > "$unit_dir/headspotd.service"
  echo bak > "$unit_dir/headspotd.service.bak"
  echo dropin > "$unit_dir/headspotd.service.d/soloist.conf"
  echo lang > "$cfg/lang"
}
ran() { grep -q "$1" "$calls" 2>/dev/null; }

# 1. --dry-run changes nothing and lists the steps.
setup
out=$(scripts/uninstall.sh --dry-run 2>&1); code=$?
check "dry-run: exit 0" [ "$code" -eq 0 ]
check "dry-run: mentions disabling the service" grep -q 'systemctl --user disable --now headspotd' <<<"$out"
check "dry-run: mentions cargo uninstall" grep -q 'cargo uninstall' <<<"$out"
check "dry-run: unit is untouched" [ -f "$unit_dir/headspotd.service" ]
check "dry-run: nothing was executed" [ ! -e "$calls" ]

# 2. Default: stop the service, remove the unit and drop-in, uninstall the binaries; keep the login, config and backup.
setup
scripts/uninstall.sh >/dev/null 2>&1; code=$?
check "default: exit 0" [ "$code" -eq 0 ]
check "default: service disabled" ran 'systemctl --user disable --now headspotd'
check "default: daemon-reload" ran 'systemctl --user daemon-reload'
check "default: unit removed" [ ! -e "$unit_dir/headspotd.service" ]
check "default: drop-in removed" [ ! -e "$unit_dir/headspotd.service.d/soloist.conf" ]
check "default: drop-in directory removed" [ ! -d "$unit_dir/headspotd.service.d" ]
check "default: binaries uninstalled" ran 'cargo uninstall headspot headspotd'
check "default: config kept" [ -f "$cfg/lang" ]
check "default: backup kept" [ -f "$unit_dir/headspotd.service.bak" ]
check "default: no logout" bash -c '! grep -q "headspot logout" "$0"' "$calls"

# 3. Running it again (nothing installed) still succeeds.
scripts/uninstall.sh >/dev/null 2>&1
check "second run: exit 0" [ "$?" -eq 0 ]

# 4. --purge --yes: log out first (while the daemon runs), then remove the config.
setup
scripts/uninstall.sh --purge --yes >/dev/null 2>&1; code=$?
check "purge: exit 0" [ "$code" -eq 0 ]
check "purge: config removed" [ ! -e "$cfg" ]
check "purge: logged out" ran 'headspot logout'
check "purge: logout comes before the service stops" bash -c \
  '[ "$(grep -n "headspot logout" "$0" | cut -d: -f1)" -lt "$(grep -n "disable --now" "$0" | cut -d: -f1)" ]' "$calls"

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
check "purge dry-run: lists logout" grep -q 'headspot logout' <<<"$out"
check "purge dry-run: lists the config removal" grep -q 'rm -rf .*headspot' <<<"$out"
check "purge dry-run: config untouched" [ -f "$cfg/lang" ]

# 7. XDG_CONFIG_HOME is honoured.
setup
mkdir -p "$tmp/xdg/systemd/user" "$tmp/xdg/headspot"
echo unit > "$tmp/xdg/systemd/user/headspotd.service"
XDG_CONFIG_HOME="$tmp/xdg" scripts/uninstall.sh --purge --yes >/dev/null 2>&1
check "xdg: unit removed" [ ! -e "$tmp/xdg/systemd/user/headspotd.service" ]
check "xdg: config removed" [ ! -e "$tmp/xdg/headspot" ]

# 8. Bad arguments.
scripts/uninstall.sh --nope >/dev/null 2>&1
check "unknown argument is rejected" [ "$?" -eq 2 ]
scripts/uninstall.sh --help >/dev/null 2>&1
check "--help exits 0" [ "$?" -eq 0 ]

exit $fail
