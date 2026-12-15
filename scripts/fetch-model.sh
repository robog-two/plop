#!/bin/sh
# Downloads the embedding model into models/granite-embedding-small-english-r2
# (gitignored): the original IBM weights, which Candle reads. Pinned to one
# Hugging Face revision and checked by SHA-256.
# This is the only network use besides Cargo dependencies. Nothing is installed.
#
#   scripts/fetch-model.sh [target folder]
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
dest="${1:-$root/models/granite-embedding-small-english-r2}"
rev=2ab6fa8ea2d674564defd37171ae19079b864b33
base="https://huggingface.co/ibm-granite/granite-embedding-small-english-r2/resolve/$rev"

mkdir -p "$dest"
# path-in-repo  sha256
while read -r file sum; do
  out="$dest/$(basename "$file")"
  if [ -f "$out" ] && [ "$(shasum -a 256 "$out" | cut -d' ' -f1)" = "$sum" ]; then
    echo "ok $out"
    continue
  fi
  curl -fL --retry 3 -o "$out.part" "$base/$file"
  got=$(shasum -a 256 "$out.part" | cut -d' ' -f1)
  if [ "$got" != "$sum" ]; then
    rm -f "$out.part"
    echo "checksum mismatch for $file" >&2
    exit 1
  fi
  mv "$out.part" "$out"
  echo "fetched $out"
done <<LIST
model.safetensors dcbfaf2ee50d358763cbc0c08e5b045ecbf6aeb02dc0e86ffb910029bf9ebb5f
config.json 154518e6452854eb11123ce433d165f2773437aa0f36935d2204249b2c327198
tokenizer.json 6c8aaa9a542084f2457eab775d4eeb51f92a70c0fd9de28d5edb0ddec3c08d30
LIST
