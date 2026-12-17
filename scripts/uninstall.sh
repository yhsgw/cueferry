#!/usr/bin/env bash
# Remove what scripts/install.sh installed. The login and the settings are kept unless --purge is given.
#
#   scripts/uninstall.sh                stop and remove the service, uninstall cueferry and cueferryd
#   scripts/uninstall.sh --purge        + log out (delete the stored tokens) and delete ~/.config/cueferry
#   scripts/uninstall.sh --purge --yes  the same without the confirmation
#   scripts/uninstall.sh --dry-run      only print what would run; change nothing
# Soloist is not touched. A backup made by install.sh (cueferryd.service.bak) is kept.
set -eu

usage() {
  sed -n '2,8p' "$0" | sed 's/^# \{0,1\}//'
}

purge=0 yes=0 dry=0
while [ $# -gt 0 ]; do
  case $1 in
    --purge) purge=1 ;;
    --yes) yes=1 ;;
    --dry-run) dry=1 ;;
    -h|--help) usage; exit 0 ;;
    *) echo "error: unknown argument: $1" >&2; usage >&2; exit 2 ;;
  esac
  shift
done

run() {
  echo "+ $*"
  [ "$dry" -eq 1 ] || "$@"
}
# Like run, but a failure is only noted (the thing may already be gone).
try() {
  echo "+ $*"
  [ "$dry" -eq 1 ] || "$@" || echo "  (ignored: it failed, probably nothing to do)"
}

cfg_home="${XDG_CONFIG_HOME:-$HOME/.config}"
unit_dir="$cfg_home/systemd/user"
cfg_dir="$cfg_home/cueferry"

if [ "$purge" -eq 1 ] && [ "$yes" -eq 0 ] && [ "$dry" -eq 0 ]; then
  echo "--purge deletes the stored login (tokens) and $cfg_dir."
  if [ ! -t 0 ]; then
    echo "error: no terminal to ask on; add --yes to confirm" >&2
    exit 1
  fi
  printf 'Continue? [y/N] '
  read -r answer
  case $answer in
    y|Y|yes) ;;
    *) echo "Cancelled."; exit 1 ;;
  esac
fi

# Log out first: the daemon holds the tokens, so it has to be running.
logout_failed=0
if [ "$purge" -eq 1 ]; then
  if command -v cueferry >/dev/null 2>&1; then
    echo "+ cueferry logout"
    [ "$dry" -eq 1 ] || cueferry logout || logout_failed=1
  else
    logout_failed=1
  fi
fi

mac=0
[ "$(uname -s)" != Darwin ] || mac=1

if [ "$mac" -eq 1 ]; then
  label=io.github.yhsgw.cueferryd
  plist="$HOME/Library/LaunchAgents/$label.plist"
  if command -v launchctl >/dev/null 2>&1; then
    try launchctl bootout "gui/$(id -u)/$label"
  fi
  run rm -f "$plist"
  if [ -f "$plist.bak" ]; then
    echo "note: kept $plist.bak (your earlier agent); delete it if you do not need it."
  fi
else
  if command -v systemctl >/dev/null 2>&1; then
    try systemctl --user disable --now cueferryd
  fi

  run rm -f "$unit_dir/cueferryd.service" "$unit_dir/cueferryd.service.d/soloist.conf"
  [ -d "$unit_dir/cueferryd.service.d" ] && try rmdir "$unit_dir/cueferryd.service.d"
  if command -v systemctl >/dev/null 2>&1; then
    try systemctl --user daemon-reload
  fi

  if [ -f "$unit_dir/cueferryd.service.bak" ]; then
    echo "note: kept $unit_dir/cueferryd.service.bak (your earlier unit); delete it if you do not need it."
  fi
fi

if command -v cargo >/dev/null 2>&1; then
  try cargo uninstall cueferry cueferryd
else
  echo "note: cargo not found; remove cueferry and cueferryd from ~/.cargo/bin yourself."
fi

if [ "$purge" -eq 1 ]; then
  run rm -rf "$cfg_dir"
  if [ "$mac" -eq 1 ]; then
    run rm -rf "$HOME/Library/Logs/cueferry" "$HOME/Library/Caches/cueferry"
  fi
else
  echo "note: kept your login and settings ($cfg_dir). Run again with --purge to delete them."
fi

if [ "$logout_failed" -eq 1 ]; then
  echo "warning: could not log out, so the tokens may still be stored." >&2
  echo "  Delete the 'cueferry' entry from your keyring (Keychain Access on macOS)." >&2
  exit 1
fi
echo "Done."
