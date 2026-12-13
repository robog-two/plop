#!/bin/sh
# Writes the license notices for everything shipped in the app: the Rust crates
# linked into it, ONNX Runtime and the embedding model.
#
#   scripts/make-notices.sh OUTPUT_FILE
#
# build-bundle.sh puts the result in the bundle. Nothing is installed.
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
[ $# -eq 1 ] || { echo "usage: scripts/make-notices.sh OUTPUT_FILE" >&2; exit 1; }
case "$1" in
  /*) output="$1" ;;
  *) output="$PWD/$1" ;;
esac
. "$root/scripts/cargo-env.sh"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cd "$root"
host=$("${RUSTC:-rustc}" -vV | awk '/^host:/ { print $2 }')
"$cargo_bin" metadata --locked --format-version 1 --filter-platform "$host" > "$work/metadata.json"
# What ends up in the binary: no build or test dependencies, and no procedural
# macros, which only run while building.
"$cargo_bin" tree --locked -p plop-app --target "$host" -e normal,no-proc-macro \
  --prefix none -f '{p}' > "$work/linked.txt"
python3 -I scripts/make-notices.py "$work/metadata.json" "$work/linked.txt" "$host" "$output"
