#!/usr/bin/env bash
#
# Runs and drives the detente app on a virtual X display, for agents and the acceptance suite
# (scripts/acceptance.sh). Linux only. See .claude/skills/gui/SKILL.md.
#
# Usage: scripts/gui.sh COMMAND [ARGS...]
#   start              build detente; start Xvfb on the display if nothing answers there, then
#                      `detente serve` with its own socket under the state directory
#   stop               stop the app, and Xvfb when start started it
#   send JSON [--window N | --new-window]
#                      send one command (ARCH-6) and print its outcome as JSON
#   cli ARGS...        run `detente ARGS` against the app, which has to be running
#   shot NAME          screenshot the display to STATE/NAME.png once a frame is drawn; prints
#                      the path
#   key KEYS...        send keystrokes (X keysym names: alt+v F8 ctrl+backslash Return)
#   type TEXT          type text into the focused window
#   click X Y [BUTTON] click at screen coordinates (button 2 is the middle)
#   drag X1 Y1 X2 Y2   press the left button at one screen position and release it at another
#   scroll X Y N       turn the wheel N notches at screen coordinates (down; negative is up)
#   windows            list the app's windows: id, geometry, title
#   log                print the app's log
#
# Env:
#   GUI_STATE    state directory (default ./local/gui): socket, pids, log, screenshots
#   GUI_DISPLAY  X display (default :99)
#   GUI_SCREEN   screen of an Xvfb this starts (default 1600x1000x24; windows are 1400x860)
#   GUI_OFFLINE  when 1, the app gets no GitHub token, so nothing reaches GitHub
#   GUI_HOME     with GUI_OFFLINE, the home directory the app sees (default: the user's)
#   GUI_PROFILE  the cargo profile to build and run: debug (default) or release, for timing
#   DETENTE_CONFIG  settings file (default config.toml in the state directory, which starts
#                with language servers off), not the user's own
#   GUI_BIN      the binary to run, in every command; without it, `start` builds one
#   GUI_CWD      the directory `cli` runs in (default the repository root): a pull request is
#                fetched into the work tree `review` runs in, so name that repository's clone
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

state=${GUI_STATE:-$root/local/gui}
case "$state" in /*) ;; *) state="$root/$state" ;; esac
mkdir -p "$state"
export DISPLAY=${GUI_DISPLAY:-:99}
export DETENTE_SOCKET="$state/detente.sock"
# Pull requests and folders opened here are kept here, not in the user's own state.
export DETENTE_RECENT="$state/recent.json"
# Its own settings too, kept between runs, with no language servers unless turned on there.
if [ -z "${DETENTE_CONFIG:-}" ]; then
  export DETENTE_CONFIG="$state/config.toml"
  [ -f "$DETENTE_CONFIG" ] || printf '[lsp]\nenabled = false\n[update]\ncheck = false\n' >"$DETENTE_CONFIG"
fi
# The user's shell is not asked for its environment, which would put its PATH before this one.
export DETENTE_SHELL_ENV=1
# No GPU under Xvfb: gpui draws with Mesa's software Vulkan driver (lavapipe).
lvp=/usr/share/vulkan/icd.d/lvp_icd.json
export VK_ICD_FILENAMES=$lvp VK_DRIVER_FILES=$lvp
profile=${GUI_PROFILE:-debug}
bin=${GUI_BIN:-${CARGO_TARGET_DIR:-$root/target}/$profile/detente}

alive() { [ -f "$1" ] && kill -0 "$(cat "$1")" 2>/dev/null; }

# Takes the way to GitHub from what runs after this, when the app was started without one.
go_offline() {
  [ -f "$state/offline.on" ] || return 0
  unset GH_TOKEN GITHUB_TOKEN
  export PATH="$state/offline:$PATH" HOME="${GUI_HOME:-$HOME}"
  # Requests without a token, e.g. for the pictures of accounts, go to a proxy that is not there.
  export ALL_PROXY="http://127.0.0.1:9"
  # A session bus that is not there keeps it from the token `detente auth set-token` stored in
  # the keychain.
  export DBUS_SESSION_BUS_ADDRESS="unix:path=$state/offline/no-bus"
}

# A command that finds no app becomes the app: not one this knows of, nor kept off GitHub.
running() {
  alive "$state/app.pid" && [ -S "$DETENTE_SOCKET" ] && return
  echo "the app is not running: scripts/gui.sh start" >&2
  exit 1
}

start() {
  for tool in Xvfb xdpyinfo xdotool scrot convert; do
    command -v "$tool" >/dev/null || {
      echo "missing $tool: see .claude/skills/gui/SKILL.md for the packages" >&2
      exit 1
    }
  done
  [ -f "$lvp" ] || { echo "missing $lvp: install mesa-vulkan-drivers" >&2; exit 1; }
  if [ -n "${GUI_BIN:-}" ]; then
    :
  elif [ "$profile" = release ]; then cargo build -q -j 4 --release -p detente; else cargo build -q -p detente; fi
  if ! xdpyinfo >/dev/null 2>&1; then
    Xvfb "$DISPLAY" -screen 0 "${GUI_SCREEN:-1600x1000x24}" -nolisten tcp >"$state/xvfb.log" 2>&1 &
    echo $! >"$state/xvfb.pid"
    for _ in $(seq 50); do xdpyinfo >/dev/null 2>&1 && break; sleep 0.1; done
    xdpyinfo >/dev/null 2>&1 || { echo "Xvfb did not start; see $state/xvfb.log" >&2; exit 1; }
  fi
  if alive "$state/app.pid"; then
    echo "running: pid $(cat "$state/app.pid") on $DISPLAY"
    return
  fi
  rm -f "$DETENTE_SOCKET"
  rm -f "$state/offline.on"
  if [ "${GUI_OFFLINE:-}" = 1 ]; then
    # `gh auth token` finds the user's token even with an empty GH_CONFIG_DIR (the system
    # keyring), so the app gets a `gh` that has none.
    mkdir -p "$state/offline"
    printf '#!/bin/sh\necho "offline: no GitHub token" >&2\nexit 1\n' >"$state/offline/gh"
    # A browser would take the keyboard: what it would show is written down instead.
    printf '#!/bin/sh\necho "$@" >>"%s"\n' "$state/opened.log" >"$state/offline/xdg-open"
    rm -f "$state/opened.log"
    chmod +x "$state/offline/gh" "$state/offline/xdg-open"
    touch "$state/offline.on"
  fi
  go_offline
  RUST_LOG="${RUST_LOG:-info}" "$bin" serve >"$state/app.log" 2>&1 &
  echo $! >"$state/app.pid"
  for _ in $(seq 100); do [ -S "$DETENTE_SOCKET" ] && break; sleep 0.1; done
  if [ ! -S "$DETENTE_SOCKET" ]; then
    echo "no socket after 10s; log:" >&2
    cat "$state/app.log" >&2
    exit 1
  fi
  echo "started: pid $(cat "$state/app.pid") on $DISPLAY"
}

stop() {
  for pid in app xvfb; do
    if [ -f "$state/$pid.pid" ]; then
      kill "$(cat "$state/$pid.pid")" 2>/dev/null || true
      rm -f "$state/$pid.pid"
    fi
  done
  rm -f "$DETENTE_SOCKET"
  echo stopped
}

# Screenshots taken before the first frame is drawn are all black: retry until one is not.
shot() {
  local out="$state/${1:?usage: shot NAME}.png"
  for _ in $(seq 30); do
    scrot --overwrite "$out"
    if [ "$(convert "$out" -format '%[fx:mean>0.01]' info:)" = 1 ]; then
      echo "$out"
      return
    fi
    sleep 0.2
  done
  echo "$out (still black after 6s)"
}

cmd=${1:?usage: scripts/gui.sh start|stop|send|cli|shot|key|type|click|drag|scroll|windows|log}
shift
case "$cmd" in
  start) start ;;
  stop) stop ;;
  send)
    json=${1:?usage: send JSON [--window N | --new-window]}
    shift
    running
    go_offline
    "$bin" send "$@" "$json"
    ;;
  cli)
    running
    go_offline
    cd "${GUI_CWD:-$root}"
    "$bin" "$@"
    ;;
  shot) shot "$@" ;;
  # Not `xdotool key`, which adds Alt to function keys under Xvfb (see scripts/xkey.py).
  key) python3 "$root/scripts/xkey.py" "$@" ;;
  type) xdotool type --delay 20 -- "$*" ;;
  click) xdotool mousemove "${1:?X}" "${2:?Y}" click "${3:-1}" ;;
  scroll)
    n=${3:?N}
    button=5
    if [ "$n" -lt 0 ]; then
      button=4
      n=$((-n))
    fi
    xdotool mousemove "$1" "$2" click --repeat "$n" --delay 50 "$button"
    ;;
  drag)
    xdotool mousemove "${1:?X1}" "${2:?Y1}" mousedown 1
    # In two steps: a drag is noticed once the mouse moves with the button down.
    xdotool mousemove "$((($1 + ${3:?X2}) / 2))" "$((($2 + ${4:?Y2}) / 2))" sleep 0.1
    xdotool mousemove "$3" "$4" sleep 0.1 mouseup 1
    ;;
  windows)
    for id in $(xdotool search --classname detente 2>/dev/null || true); do
      geometry=$(xdotool getwindowgeometry "$id" | tr '\n' ' ')
      echo "$id $geometry$(xdotool getwindowname "$id")"
    done
    ;;
  log) cat "$state/app.log" ;;
  *)
    echo "unknown command $cmd" >&2
    exit 2
    ;;
esac
