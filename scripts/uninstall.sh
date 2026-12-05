#!/usr/bin/env bash
# Remove what scripts/install.sh installed. The login and the settings are kept unless --purge is given.
#
#   scripts/uninstall.sh                stop and remove the service, uninstall headspot and headspotd
#   scripts/uninstall.sh --purge        + log out (delete the stored tokens) and delete ~/.config/headspot
#   scripts/uninstall.sh --purge --yes  the same without the confirmation
#   scripts/uninstall.sh --dry-run      only print what would run; change nothing
# Soloist is not touched. A backup made by install.sh (headspotd.service.bak) is kept.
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
cfg_dir="$cfg_home/headspot"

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
if [ "$purge" -eq 1 ] && command -v headspot >/dev/null 2>&1; then
  try headspot logout
fi

if command -v systemctl >/dev/null 2>&1; then
  try systemctl --user disable --now headspotd
fi

run rm -f "$unit_dir/headspotd.service" "$unit_dir/headspotd.service.d/soloist.conf"
[ -d "$unit_dir/headspotd.service.d" ] && try rmdir "$unit_dir/headspotd.service.d"
if command -v systemctl >/dev/null 2>&1; then
  try systemctl --user daemon-reload
fi

if [ -f "$unit_dir/headspotd.service.bak" ]; then
  echo "note: kept $unit_dir/headspotd.service.bak (your earlier unit); delete it if you do not need it."
fi

if command -v cargo >/dev/null 2>&1; then
  try cargo uninstall headspot headspotd
else
  echo "note: cargo not found; remove headspot and headspotd from ~/.cargo/bin yourself."
fi

if [ "$purge" -eq 1 ]; then
  run rm -rf "$cfg_dir"
else
  echo "note: kept your login and settings ($cfg_dir). Run again with --purge to delete them."
fi

echo "Done."
