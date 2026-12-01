#!/usr/bin/env bash
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
[[ "$(uname -s)" == Linux && "$(uname -m)" == x86_64 ]] || { echo 'This script targets Linux x86_64.' >&2; exit 2; }
cache="$here/work/native"
mkdir -p "$cache"
archive=sherpa-onnx-v2.0.3-linux-x64-static-lib.tar.bz2
if [[ ! -s "$cache/$archive" ]]; then
  curl -fLSs --retry 2 "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/$archive" -o "$cache/$archive.part"
  mv "$cache/$archive.part" "$cache/$archive"
fi
export SHERPA_ONNX_ARCHIVE_DIR="$cache"
export CARGO_TARGET_DIR="$here/target"
cargo test --locked --release --manifest-path "$here/Cargo.toml"
cargo build --locked --release --manifest-path "$here/Cargo.toml"
