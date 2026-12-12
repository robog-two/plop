#!/bin/sh
# Downloads the embedding model into models/granite-embedding-small-english-r2
# (gitignored). Pinned to one Hugging Face revision and checked by SHA-256.
# This is the only network use besides Cargo dependencies. Nothing is installed.
#
#   scripts/fetch-model.sh [target folder]
set -eu

root=$(cd "$(dirname "$0")/.." && pwd)
dest="${1:-$root/models/granite-embedding-small-english-r2}"
rev=1dc7835ba0cb9c76a3618d0bf0c427c97671b3c8
base="https://huggingface.co/onnx-community/granite-embedding-small-english-r2-ONNX/resolve/$rev"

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
onnx/model_quantized.onnx a3fad524afc3f060216a8ddbb1ac89c9b6498fba8995b5718bde879076a2e9ba
onnx/model_quantized.onnx_data 1f4cf47e4adec7f7ae09db03d071ba8667e07f9a4203142c7efa8d37fe453597
tokenizer.json feeb83348dcb033bc6b9d2e1f7906ca9eb2d122845000c9416d894d7c2927149
LIST
