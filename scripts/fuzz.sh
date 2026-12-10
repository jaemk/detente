#!/usr/bin/env bash
#
# Runs the randomized checks (crates/detente-core/tests/fuzz.rs) with limits, so a runaway case
# cannot take the machine down: at most 1 GiB of memory and no swap, two CPUs, the lowest
# priority, and a hard stop shortly after the time asked for. The limits come from a systemd
# user scope; without one the memory limit is a ulimit.
#
# Usage: scripts/fuzz.sh [SECONDS]          (default 60)
#        scripts/fuzz.sh replay TARGET SEED
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

if [[ ${1:-} == replay ]]; then
  export FUZZ_TARGET=$2 FUZZ_SEED=$3
  seconds=10
else
  seconds=${1:-60}
fi
export FUZZ_SECONDS=$seconds

# Built once and copied, so later builds do not wait on the run or replace its binary.
built=$(cargo test -q -p detente-core --test fuzz --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .target.name == "fuzz") | .executable')
mkdir -p local/fuzz
cp "$built" local/fuzz/fuzz

limited=(nice -n 19 timeout --kill-after=10 "$((seconds + 60))" local/fuzz/fuzz --ignored --nocapture)
if systemd-run --user --scope -q true 2>/dev/null; then
  exec systemd-run --user --scope -q -p MemoryMax=1G -p MemorySwapMax=0 -p CPUQuota=200% \
    -p TasksMax=32 "${limited[@]}"
fi
ulimit -v $((1024 * 1024)) 2>/dev/null || echo "warning: no memory limit" >&2
exec "${limited[@]}"
