#!/usr/bin/env bash
# Build cueferry / cueferryd and install them into ~/.cargo/bin.
#
#   scripts/install.sh                      build and install only
#   scripts/install.sh --service            + install and enable the service (systemd user unit; LaunchAgent on macOS)
#   scripts/install.sh --service --restart  + restart a running cueferryd (playback pauses briefly)
#   scripts/install.sh --soloist /path      + set the Soloist path in the service (needs --service)
#   scripts/install.sh --name NAME          + set the Spotify device name (default: cueferry-<host name>; needs --service)
#   scripts/install.sh --no-now-playing     + turn off the macOS media keys and Now Playing (kept on a reinstall; --now-playing turns them on)
#   scripts/install.sh --pair               + pair Soloist as the device before the service starts (needs --service and a terminal)
#   scripts/install.sh --setup-config       + ask for the Client ID and save it (mode 600) if there is none
#   scripts/install.sh --dry-run            only print what would run; change nothing
set -eu

usage() {
  sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//'
}

service=0 restart=0 dry=0 setup_config=0 pair=0 paired=0 np_off=0 np_on=0 soloist="" name="" name_given=0
while [ $# -gt 0 ]; do
  case $1 in
    --service) service=1 ;;
    --restart) restart=1 ;;
    --dry-run) dry=1 ;;
    --setup-config) setup_config=1 ;;
    --pair) pair=1 ;;
    --no-now-playing) np_off=1 ;;
    --now-playing) np_on=1 ;;
    --soloist)
      [ $# -ge 2 ] || { echo "error: --soloist needs a path" >&2; exit 2; }
      soloist=$2; shift ;;
    --name)
      [ $# -ge 2 ] || { echo "error: --name needs a device name" >&2; exit 2; }
      name=$2; name_given=1; shift ;;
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
  # The systemd drop-in cannot hold these. A plist can (macOS paths often have spaces).
  if [ "$(uname -s)" = Darwin ]; then
    case $soloist in
      *[[:cntrl:]]*) echo "error: --soloist path contains an unsupported character" >&2; exit 2 ;;
    esac
  else
    case $soloist in
      *[[:space:]\"\'\\\$%]*) echo "error: --soloist path contains an unsupported character" >&2; exit 2 ;;
    esac
  fi
fi
if [ "$name_given" -eq 1 ]; then
  [ "$service" -eq 1 ] || { echo "error: --name must be used with --service" >&2; exit 2; }
  # It is written into the service definition and passed to `soloist -n`, so keep it plain.
  case $name in
    ""|-*|*[!A-Za-z0-9-]*) echo "error: --name must be letters, digits and hyphens, and not start with a hyphen" >&2; exit 2 ;;
  esac
  [ "${#name}" -le 32 ] || { echo "error: --name must be at most 32 characters" >&2; exit 2; }
fi
[ "$np_off" -eq 0 ] || [ "$np_on" -eq 0 ] || { echo "error: --no-now-playing and --now-playing cannot be used together" >&2; exit 2; }
{ [ "$np_off" -eq 0 ] && [ "$np_on" -eq 0 ]; } || [ "$service" -eq 1 ] || { echo "error: --no-now-playing and --now-playing must be used with --service" >&2; exit 2; }
[ "$pair" -eq 0 ] || [ "$service" -eq 1 ] || { echo "error: --pair must be used with --service" >&2; exit 2; }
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

run cargo install --path crates/cueferryd --locked
run cargo install --path crates/cueferry --locked

# The default device name: cueferry-<host name>, so that several machines on one network differ.
# Letters are lowercased, anything else becomes a hyphen, and the whole name is at most 32 characters.
default_device_name() {
  local host=""
  if [ "$(uname -s)" = Darwin ] && command -v scutil >/dev/null 2>&1; then
    host=$(scutil --get LocalHostName 2>/dev/null || true)
  fi
  [ -n "$host" ] || host=$(hostname -s 2>/dev/null || hostname 2>/dev/null || true)
  host=$(printf '%s' "$host" | LC_ALL=C tr '[:upper:]' '[:lower:]' | LC_ALL=C tr -c 'a-z0-9' '-' | LC_ALL=C tr -s '-' | cut -c1-23 | sed -e 's/^-*//' -e 's/-*$//')
  if [ -n "$host" ]; then echo "cueferry-$host"; else echo "cueferry-soloist"; fi
}

# Pick the name: --name, else the one already installed (unless it is the old default), else the default.
choose_device_name() { # choose_device_name <name already installed, or empty>
  if [ "$name_given" -eq 1 ]; then return 0; fi
  if [ -n "$1" ] && [ "$1" != cueferry-soloist ]; then name=$1; else name=$(default_device_name); fi
}

report_device_name() {
  echo "device name: $name"
  [ "$paired" -eq 0 ] || return 0
  echo "  Not paired yet? The service has started Soloist, and pairing fails while it is up. Stop the service first:"
  if [ "$(uname -s)" = Darwin ]; then
    echo "    launchctl bootout gui/$(id -u)/io.github.yhsgw.cueferryd"
    echo "    soloist -n $name --pair"
    echo "    launchctl bootstrap gui/$(id -u) $HOME/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist"
  else
    echo "    systemctl --user stop cueferryd"
    echo "    soloist -n $name --pair"
    echo "    systemctl --user start cueferryd"
  fi
}

# What an earlier run wrote into the service definition (empty if nothing).
launchd_plist() { echo "$HOME/Library/LaunchAgents/io.github.yhsgw.cueferryd.plist"; }
systemd_dropin() { echo "${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/cueferryd.service.d/$1.conf"; }
installed_device_name() {
  if [ "$(uname -s)" = Darwin ]; then
    [ ! -f "$(launchd_plist)" ] || sed -n '/<key>CUEFERRY_SOLOIST_NAME<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}' "$(launchd_plist)"
  else
    [ ! -f "$(systemd_dropin name)" ] || sed -n 's/^Environment=CUEFERRY_SOLOIST_NAME=//p' "$(systemd_dropin name)"
  fi
}
installed_soloist() {
  if [ "$(uname -s)" = Darwin ]; then
    [ ! -f "$(launchd_plist)" ] || sed -n '/<key>CUEFERRY_SOLOIST_BIN<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}' "$(launchd_plist)" \
      | sed -e 's/&lt;/</g' -e 's/&gt;/>/g' -e 's/&amp;/\&/g'
  else
    [ ! -f "$(systemd_dropin soloist)" ] || sed -n 's/^Environment=CUEFERRY_SOLOIST_BIN=//p' "$(systemd_dropin soloist)"
  fi
}

service_is_up() {
  if [ "$(uname -s)" = Darwin ]; then
    case $(launchctl print "gui/$(id -u)/io.github.yhsgw.cueferryd" 2>/dev/null) in *"state = running"*) return 0 ;; esac
    return 1
  fi
  command -v systemctl >/dev/null 2>&1 && systemctl --user is-active --quiet cueferryd 2>/dev/null
}

# Pair Soloist as the device before the service starts: pairing fails while a Soloist is running on the
# same data directory. The directory is the one cueferryd uses.
pair_device() {
  local bin data_dir
  choose_device_name "$(installed_device_name)"
  bin=$soloist
  [ -n "$bin" ] || bin=$(installed_soloist)
  if [ -z "$bin" ]; then
    bin="$HOME/.local/bin/soloist"
    [ -x "$bin" ] || bin=$(command -v soloist || true)
  fi
  [ -n "$bin" ] || { echo "error: soloist not found. Put it at ~/.local/bin/soloist or pass --soloist" >&2; exit 1; }
  if [ "$(uname -s)" = Darwin ]; then
    data_dir="$HOME/Library/Application Support/soloist"
  else
    data_dir="${XDG_DATA_HOME:-$HOME/.local/share}/soloist"
  fi
  if [ "$dry" -eq 1 ]; then
    echo "+ $bin -n $name -D $data_dir --pair"
    paired=1
    return 0
  fi
  if service_is_up; then
    echo "error: cueferryd is already running, and pairing fails while its Soloist is up. Stop the service first (it pauses playback), then run this again." >&2
    exit 1
  fi
  if [ ! -t 0 ]; then
    echo "note: no terminal to pair on. Run this yourself, then start the service:"
    echo "  $bin -n $name -D \"$data_dir\" --pair"
    return 0
  fi
  echo "+ $bin -n $name -D $data_dir --pair"
  "$bin" -n "$name" -D "$data_dir" --pair || { echo "error: pairing failed; the service was not started" >&2; exit 1; }
  paired=1
}

install_systemd() {
  command -v systemctl >/dev/null 2>&1 || { echo "error: systemctl not found" >&2; exit 1; }
  unit_dir="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
  unit="$unit_dir/cueferryd.service"

  run mkdir -p "$unit_dir"
  if [ -f "$unit" ] && ! cmp -s contrib/systemd/cueferryd.service "$unit"; then
    run cp "$unit" "$unit.bak"
    echo "  (the existing unit differs; saving it as $unit.bak)"
  fi
  run install -m 644 contrib/systemd/cueferryd.service "$unit"

  if [ -n "$soloist" ]; then
    dropin="$unit_dir/cueferryd.service.d/soloist.conf"
    run mkdir -p "$unit_dir/cueferryd.service.d"
    echo "+ write $dropin"
    if [ "$dry" -eq 0 ]; then
      printf '[Service]\nEnvironment=CUEFERRY_SOLOIST_BIN=%s\n' "$soloist" > "$dropin"
    fi
  fi

  dropin_name="$unit_dir/cueferryd.service.d/name.conf"
  choose_device_name "$(installed_device_name)"
  run mkdir -p "$unit_dir/cueferryd.service.d"
  echo "+ write $dropin_name"
  if [ "$dry" -eq 0 ]; then
    printf '[Service]\nEnvironment=CUEFERRY_SOLOIST_NAME=%s\n' "$name" > "$dropin_name"
  fi

  # Check before enabling: `enable --now` starts a stopped service with the new binary,
  # so only a service that was already running needs a restart.
  was_running=0
  if systemctl --user is-active --quiet cueferryd 2>/dev/null; then was_running=1; fi

  run systemctl --user daemon-reload
  run systemctl --user enable --now cueferryd

  if [ "$was_running" -eq 1 ]; then
    if [ "$restart" -eq 1 ]; then
      run systemctl --user restart cueferryd
    else
      echo "note: cueferryd is running. Restart it to use the new binary (playback pauses briefly):"
      echo "  systemctl --user restart cueferryd    (or run this script again with --restart)"
    fi
  fi
}

# XML text for a plist value.
xml_escape() {
  printf '%s' "$1" | sed -e 's/&/\&amp;/g' -e 's/</\&lt;/g' -e 's/>/\&gt;/g'
}

# Fill contrib/launchd/*.plist. Uses $daemon, $soloist_xml, $name, $log and $extra_env ($name is plain letters, digits and hyphens; the rest is escaped).
render_plist() {
  local line
  while IFS= read -r line; do
    case $line in
      *@DAEMON@*) printf '%s\n' "${line%%@DAEMON@*}$daemon${line#*@DAEMON@}" ;;
      *@SOLOIST@*) printf '%s\n' "${line%%@SOLOIST@*}$soloist_xml${line#*@SOLOIST@}" ;;
      *@NAME@*) printf '%s\n' "${line%%@NAME@*}$name${line#*@NAME@}" ;;
      *@LOG@*) printf '%s\n' "${line%%@LOG@*}$log${line#*@LOG@}" ;;
      @EXTRA_ENV@) [ -z "$extra_env" ] || printf '%s\n' "$extra_env" ;;
      *) printf '%s\n' "$line" ;;
    esac
  done < "contrib/launchd/$label.plist"
}

# Right after `bootout`, launchd may still be tearing the job down, so `bootstrap` is tried a few times.
bootstrap_agent() {
  echo "+ launchctl bootstrap $domain $plist"
  [ "$dry" -eq 1 ] && return 0
  local i
  for i in 1 2 3 4 5; do
    launchctl bootstrap "$domain" "$plist" && return 0
    sleep 1
  done
  echo "error: launchctl bootstrap failed" >&2
  return 1
}

install_launchd() {
  command -v launchctl >/dev/null 2>&1 || { echo "error: launchctl not found" >&2; exit 1; }
  label=io.github.yhsgw.cueferryd
  domain="gui/$(id -u)"
  plist="$HOME/Library/LaunchAgents/$label.plist"
  log_dir="$HOME/Library/Logs/cueferry"
  daemon=$(xml_escape "$HOME/.cargo/bin/cueferryd")
  log=$(xml_escape "$log_dir/cueferryd.log")

  # launchd has a minimal PATH, so the Soloist path is written out: --soloist, else the one already
  # chosen, else ~/.local/bin, else the one on this shell's PATH.
  soloist_xml=""
  if [ -n "$soloist" ]; then
    soloist_xml=$(xml_escape "$soloist")
  elif [ -f "$plist" ]; then
    soloist_xml=$(sed -n '/<key>CUEFERRY_SOLOIST_BIN<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}' "$plist")
  fi
  if [ -z "$soloist_xml" ]; then
    found="$HOME/.local/bin/soloist"
    [ -x "$found" ] || found=$(command -v soloist || echo "$found")
    soloist_xml=$(xml_escape "$found")
  fi

  choose_device_name "$(installed_device_name)"

  # A config directory set only in the shell would not reach the daemon.
  extra_env=""
  if [ -n "${XDG_CONFIG_HOME:-}" ]; then
    extra_env="    <key>XDG_CONFIG_HOME</key>
    <string>$(xml_escape "$XDG_CONFIG_HOME")</string>"
  fi

  # Now Playing and the media keys: --no-now-playing / --now-playing, else what an earlier run chose.
  np_current=""
  if [ -f "$plist" ]; then
    np_current=$(sed -n '/<key>CUEFERRY_NOW_PLAYING<\/key>/{n;s/.*<string>\(.*\)<\/string>.*/\1/p;}' "$plist")
  fi
  if [ "$np_off" -eq 0 ] && [ "$np_on" -eq 0 ]; then
    case $np_current in 0|off|false) np_off=1 ;; esac
  fi
  if [ "$np_off" -eq 1 ]; then
    [ -z "$extra_env" ] || extra_env="$extra_env
"
    extra_env="$extra_env    <key>CUEFERRY_NOW_PLAYING</key>
    <string>0</string>"
  fi

  loaded=0 running=0 changed=1
  if info=$(launchctl print "$domain/$label" 2>/dev/null); then
    loaded=1
    case $info in *"state = running"*) running=1 ;; esac
  fi
  if [ -f "$plist" ] && render_plist | cmp -s - "$plist"; then changed=0; fi

  run mkdir -p "$HOME/Library/LaunchAgents" "$log_dir"
  if [ "$changed" -eq 1 ]; then
    if [ -f "$plist" ]; then
      run cp "$plist" "$plist.bak"
      echo "  (the existing agent differs; saving it as $plist.bak)"
    fi
    echo "+ write $plist"
    [ "$dry" -eq 1 ] || render_plist > "$plist"
  fi
  run launchctl enable "$domain/$label"

  if [ "$loaded" -eq 0 ]; then
    bootstrap_agent
  elif [ "$restart" -eq 1 ] || { [ "$running" -eq 0 ] && [ "$changed" -eq 1 ]; }; then
    # launchd keeps the definition it loaded, so reload it rather than only restarting the process.
    run launchctl bootout "$domain/$label"
    bootstrap_agent
  elif [ "$running" -eq 0 ]; then
    run launchctl kickstart "$domain/$label"
  else
    echo "note: cueferryd is running. Restart it to use the new binary and settings (playback pauses briefly):"
    echo "  scripts/install.sh --service --restart"
  fi
}

# Save the Client ID from a prompt. The value is never echoed or printed.
if [ "$setup_config" -eq 1 ]; then
  cfg_dir="${XDG_CONFIG_HOME:-$HOME/.config}/cueferry"
  cfg_file="$cfg_dir/client_id.txt"
  if [ -f "$cfg_file" ]; then
    echo "note: $cfg_file already exists; leaving it as it is"
  elif [ "$dry" -eq 1 ]; then
    echo "+ ask for the Client ID and write $cfg_file (mode 600, directory 700)"
  elif [ ! -t 0 ]; then
    echo "note: no terminal to ask for the Client ID. Put it in $cfg_file (mode 600) or set CUEFERRY_CLIENT_ID,"
    echo "      or run this script again from a terminal with --setup-config"
  else
    printf 'Spotify Client ID (input is hidden; empty to skip): '
    IFS= read -r -s client_id || client_id=""
    echo
    client_id=$(printf '%s' "$client_id" | tr -d '[:space:]')
    if [ -z "$client_id" ]; then
      echo "note: no Client ID entered; nothing was written"
    else
      case $client_id in
        *[!0-9a-fA-F]*) echo "warning: this does not look like a Client ID (32 hexadecimal digits); saved anyway" ;;
        *) [ "${#client_id}" -eq 32 ] || echo "warning: this does not look like a Client ID (32 hexadecimal digits); saved anyway" ;;
      esac
      (
        umask 077
        mkdir -p "$cfg_dir"
        chmod 700 "$cfg_dir"
        printf '%s\n' "$client_id" > "$cfg_file"
      )
      echo "saved: $cfg_file"
    fi
  fi
fi

[ "$pair" -eq 0 ] || pair_device

if [ "$service" -eq 1 ]; then
  if [ "$(uname -s)" = Darwin ]; then install_launchd; else install_systemd; fi
  if [ "$(uname -s)" != Darwin ] && { [ "$np_off" -eq 1 ] || [ "$np_on" -eq 1 ]; }; then
    echo "note: --no-now-playing and --now-playing have no effect on Linux (MPRIS is turned off with CUEFERRY_MPRIS=0)"
  fi
  report_device_name
fi

case ":$PATH:" in
  *":$HOME/.cargo/bin:"*) ;;
  *) echo "note: ~/.cargo/bin is not on PATH. Add this to your shell profile:  . \"\$HOME/.cargo/env\"" ;;
esac

echo "Done. Next: cueferry doctor"
