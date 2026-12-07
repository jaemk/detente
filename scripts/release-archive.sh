#!/usr/bin/env bash
# Create a binary release archive: detente-<version>-<target>.tar.gz with the
# executable and the licenses.
#
# Usage: release-archive.sh <version> <target> <binary> <out-dir>
set -euo pipefail
[ "$#" -eq 4 ] || { echo "usage: $0 VERSION TARGET BINARY OUTDIR" >&2; exit 2; }
version=$1 target=$2 binary=$3 out=$4
mkdir -p "$out"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cp "$binary" "$work/detente"
cp LICENSE-MIT LICENSE-APACHE "$work/"
tar -czf "$out/detente-${version}-${target}.tar.gz" -C "$work" detente LICENSE-MIT LICENSE-APACHE
