#!/usr/bin/env bash
#
# Does random things to the app (crates/detente-gui/tests/monkey.rs: actions, keys, clicks,
# scrolls, and window sizes, against fixture repositories) in gpui's headless test platform, and
# fails when one panics or hangs. Each seed is a run of its own, which sees a read-only
# filesystem apart from a temporary home and no network (bubblewrap), within 3 GiB of memory.
#
# Usage: scripts/monkey.sh [SEEDS] [STEPS]   (default 10 seeds of 300 steps, from FIRST or 1)
#        scripts/monkey.sh replay SEED [STEPS]
#
# What each seed did is in local/monkey/SEED.log.
#
set -euo pipefail

root=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
cd "$root"

if [[ ${1:-} == replay ]]; then
  first=${2:?usage: scripts/monkey.sh replay SEED [STEPS]}
  seeds=1
  steps=${3:-300}
else
  first=${FIRST:-1}
  seeds=${1:-10}
  steps=${2:-300}
fi

built=$(cargo test -q -p detente-gui --test monkey --locked -j 2 --no-run --message-format=json |
  jq -r 'select(.reason == "compiler-artifact" and .target.name == "monkey") | .executable')
mkdir -p local/monkey
cp "$built" local/monkey/monkey

failed=()
for ((seed = first; seed < first + seeds; seed++)); do
  log=local/monkey/$seed.log
  code=0
  systemd-run --user --scope -q -p MemoryMax=3G -p MemorySwapMax=0 -p TasksMax=256 \
    nice -n 19 timeout --kill-after=10 300 \
    bwrap --ro-bind / / --dev /dev --proc /proc --tmpfs /tmp --tmpfs /run --dir /tmp/home \
    --unshare-net --unshare-pid --die-with-parent --clearenv \
    --setenv PATH /usr/bin:/bin --setenv HOME /tmp/home --setenv RUST_BACKTRACE 1 \
    --setenv GIT_CONFIG_NOSYSTEM 1 --setenv GIT_AUTHOR_NAME t --setenv GIT_AUTHOR_EMAIL t@example.com \
    --setenv GIT_COMMITTER_NAME t --setenv GIT_COMMITTER_EMAIL t@example.com \
    --setenv MONKEY_SEED "$seed" --setenv MONKEY_STEPS "$steps" --setenv SEED "$seed" \
    "$root/local/monkey/monkey" --ignored --nocapture >"$log" 2>&1 || code=$?
  if [[ $code -eq 0 ]]; then
    echo "$seed ok"
  elif grep -A1 "panicked at .*/gpui-.*/src/platform/test/" "$log" | grep -q "not implemented"; then
    echo "$seed ok for $(grep -c '^[0-9]*: ' "$log") steps, which came to what gpui's test platform lacks"
  else
    # The machine may only have been busy: replay it.
    case $code in 124 | 137) why="was not done in 5 minutes" ;; *) why=FAILED ;; esac
    echo "$seed $why, see $log"
    failed+=("$seed")
  fi
done
[[ ${#failed[@]} -eq 0 ]] || { echo "failed: ${failed[*]}" >&2; exit 1; }
