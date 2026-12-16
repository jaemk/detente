#!/usr/bin/env bash
#
# Runs the randomized checks (crates/detente-core/tests/fuzz.rs) with limits, so a runaway case
# cannot take the machine down: at most 1 GiB of memory and no swap, two CPUs, the lowest
# priority, and a hard stop shortly after the time asked for. The limits come from a systemd
# user scope; without one the memory limit is a ulimit.
#
# Usage: scripts/fuzz.sh [SECONDS]          (default 60)
#        scripts/fuzz.sh replay TARGET SEED
#        scripts/fuzz.sh coverage [SECONDS] [TARGET...]
#
# `coverage` runs the coverage-guided targets in fuzz/ (cargo-fuzz, nightly), each for SECONDS
# (default 60), one at a time. Each sees a read-only filesystem apart from its own directory
# under local/fuzz and no network (bubblewrap), within the same limits except 2 GiB of memory.
# Its corpus is kept there, and an input that fails is saved there as crash-*, timeout-* or
# oom-*; `cargo +nightly fuzz run TARGET FILE` replays one.
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

if [[ ${1:-} == coverage ]]; then
  shift
  seconds=${1:-60}
  [[ $# -gt 0 ]] && shift
  targets=("$@")
  [[ ${#targets[@]} -gt 0 ]] || targets=(merge markers diff motions settings mcp github positions protocol session)
  host=$(rustc -vV | sed -n 's/^host: //p')
  # No sanitizer: the workspace forbids unsafe code, and it would take most of the memory.
  # The larger stack is for LLVM, which has overflowed the default building the instrumented crate.
  RUST_MIN_STACK=16777216 CARGO_BUILD_JOBS=2 cargo +nightly fuzz build -s none
  failed=()
  for target in "${targets[@]}"; do
    dir=$root/local/fuzz/coverage/$target
    mkdir -p "$dir/corpus" "$root/fuzz/seeds/$target"
    cp "fuzz/target/$host/release/$target" "$dir/fuzz"
    echo "== $target"
    if ! systemd-run --user --scope -q -p MemoryMax=2G -p MemorySwapMax=0 -p CPUQuota=200% \
      -p TasksMax=32 nice -n 19 timeout --kill-after=10 "$((seconds + 120))" \
      bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --bind "$dir" "$dir" \
      --unshare-net --unshare-pid --die-with-parent --clearenv \
      --setenv PATH /nonexistent --setenv HOME /tmp \
      "$dir/fuzz" "$dir/corpus" "$root/fuzz/seeds/$target" -artifact_prefix="$dir/" \
      -max_total_time="$seconds" -max_len=8192 -timeout=20 -rss_limit_mb=1500 \
      -print_final_stats=1 -verbosity=0; then
      failed+=("$target")
    fi
  done
  [[ ${#failed[@]} -eq 0 ]] || { echo "failed: ${failed[*]}" >&2; exit 1; }
  exit 0
fi

if [[ ${1:-} == replay ]]; then
  export FUZZ_TARGET=${2:?usage: scripts/fuzz.sh replay TARGET SEED} \
    FUZZ_SEED=${3:?usage: scripts/fuzz.sh replay TARGET SEED}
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
