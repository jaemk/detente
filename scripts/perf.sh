#!/usr/bin/env bash
# Times the release build of the app on a virtual display (scripts/gui.sh) against budgets:
# start, a large file, and large diffs of this repository's own history. Exits 1 when one takes
# longer. Run it before a release, on a machine that is doing nothing else; it needs the tags
# (`git fetch --tags`). Nothing reaches GitHub.
#
#   bash scripts/perf.sh           # the budgets below
#   PERF_SCALE=3 bash scripts/perf.sh   # three times as long, for a slow machine
set -euo pipefail
cd "$(dirname "$0")/.."

state=local/perf/state
mkdir -p "$state"
export GUI_PROFILE=release GUI_OFFLINE=1 GUI_STATE="$PWD/$state"
failed=0

gui() { bash scripts/gui.sh "$@"; }

now() { date +%s%N; }

# timed BUDGET_MS LABEL COMMAND...
timed() {
  local budget=$(($1 * ${PERF_SCALE:-1})) label=$2 from took said=ok
  shift 2
  from=$(now)
  "$@" >"$state/last.out" 2>&1 || {
    said='FAILED (did not run)'
    failed=1
  }
  took=$((($(now) - from) / 1000000))
  if [ "$took" -gt "$budget" ]; then
    said='FAILED (over budget)'
    failed=1
  fi
  printf '%6d ms of %5d  %-42s %s\n' "$took" "$budget" "$label" "$said"
}

gui stop >/dev/null 2>&1 || true
cargo build --release --locked -q -p detente
trap 'gui stop >/dev/null 2>&1 || true' EXIT

timed 2000 'start, to its first answer' gui start
timed 400 'a file of 6,000 lines' gui cli open crates/detente-core/src/github.rs
timed 400 'the diff of that file since v0.6.0' \
  gui cli diff v0.6.0 HEAD -- crates/detente-core/src/github.rs
timed 800 'a diff of 176 files (v0.1.0 to v0.9.0)' gui cli diff v0.1.0 v0.9.0
gui click 900 500 >/dev/null
all_files() {
  gui key alt+a
  gui send '{"command":"get_layout"}'
}
timed 1000 'all of its files in one scroll' all_files
exit "$failed"
