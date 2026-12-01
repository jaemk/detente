#!/usr/bin/env bash
# Full local check; CI runs this same script.
set -euo pipefail

cd "$(dirname "$0")/.."

cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test --package detente --no-default-features --locked
if command -v cargo-audit >/dev/null 2>&1; then
    cargo audit
else
    echo "cargo-audit not installed; skipping the advisory scan"
fi
