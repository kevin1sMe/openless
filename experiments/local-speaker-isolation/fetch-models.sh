#!/usr/bin/env bash
set -euo pipefail
out=${1:?"Usage: $0 MODEL_DIR"}
base=https://github.com/k2-fsa/sherpa-onnx/releases/download
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
curl -fLSs --retry 2 "$base/speech-enhancement-models/sherpa-onnx-voxlock-int8.tar.bz2" -o "$tmp/voxlock.tar.bz2"
for f in enroll.onnx chunk_int8.onnx; do
  tar -xOf "$tmp/voxlock.tar.bz2" "sherpa-onnx-voxlock-int8/$f" > "$tmp/$f"
done
curl -fLSs --retry 2 "$base/speaker-recongition-models/3dspeaker_speech_campplus_sv_zh-cn_16k-common.onnx" -o "$tmp/campplus.onnx"
(cd "$tmp" && shasum -a 256 -c <<'EOF_SHA'
5d06048c156bb8cd422d29848e6d38fb26a7b39f6f7fd92eccf2a6ed1ce003c6  enroll.onnx
df61a9d0062b0adbcf1182302b1eb8b815f15ac47ea4923e8e164c1aff64121d  chunk_int8.onnx
e6af4d4c444f3dab01d991bb9b7d5af98eb979e329f6c8880a19d5553561ed25  campplus.onnx
EOF_SHA
)
mkdir -p "$out"
for f in enroll.onnx chunk_int8.onnx campplus.onnx; do
  install -m 644 "$tmp/$f" "$out/$f"
done
