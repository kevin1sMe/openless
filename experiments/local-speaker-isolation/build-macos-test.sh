#!/usr/bin/env bash
# Native-only build, no publishing, installer signing is ad-hoc by default.
set -euo pipefail
if [[ "$(uname -s)" != Darwin ]]; then
  echo 'Run on macOS 14+ with Xcode command-line tools, Rust 1.99+, Node.js and npm.' >&2
  exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
app=$(cd "$here/../../openless-all/app" && pwd)
xcode-select -p >/dev/null
case "$(uname -m)" in
  arm64) arch=arm64 ;;
  x86_64) arch=x64 ;;
  *) echo 'Unsupported Mac architecture' >&2; exit 2 ;;
esac
assets="$here/work/macos-assets"
cache="$here/work/native"
mkdir -p "$assets" "$cache"
archive="sherpa-onnx-v2.0.3-osx-$arch-static-lib.tar.bz2"
if [[ ! -s "$cache/$archive" ]]; then
  curl -fLSs --retry 2 "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.3/$archive" -o "$cache/$archive.part"
  mv "$cache/$archive.part" "$cache/$archive"
fi
export SHERPA_ONNX_ARCHIVE_DIR="$cache"
export CARGO_TARGET_DIR="$here/target"
"$here/fetch-models.sh" "$assets"
cargo build --locked --release --manifest-path "$here/Cargo.toml"
install -m 755 "$here/target/release/openless-speaker-gate" "$assets/openless-speaker-gate"
"$assets/openless-speaker-gate" check-models "$assets"
codesign --force --sign "${APPLE_SIGNING_IDENTITY:--}" "$assets/openless-speaker-gate"

export APPLE_SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:--}"
export OPENLESS_SPEAKER_LAB_DIRECTORY="OpenLess Speaker Lab"
export OPENLESS_SPEAKER_LAB_BUNDLE_ID="com.openless.speakerlab"
export OPENLESS_SPEAKER_LAB_CREDENTIAL_SERVICE="com.openless.speakerlab.siwc"
unset CARGO_TARGET_DIR
# The output config is ignored and stays adjacent to its resources.
config="$here/work/macos-speakerlab.json"
node --input-type=module - "$config" "$assets" "$here/notices" <<'JS'
import {writeFileSync} from 'node:fs';
const [config, assets, notices] = process.argv.slice(2);
writeFileSync(config, JSON.stringify({
  productName:"OpenLess Speaker Lab", identifier:"com.openless.speakerlab",
  bundle:{ createUpdaterArtifacts:false, resources:{
    [assets+"/openless-speaker-gate"]:"speaker-gate/openless-speaker-gate",
    [assets+"/enroll.onnx"]:"speaker-gate/enroll.onnx",
    [assets+"/chunk_int8.onnx"]:"speaker-gate/chunk_int8.onnx",
    [assets+"/campplus.onnx"]:"speaker-gate/campplus.onnx",
    [notices]:"speaker-gate/notices"
  }},
  plugins:{updater:{endpoints:[]}}
}));
JS
cd "$app"
source ../macos/scripts/macos-build-env.sh
npm ci
npm run tauri -- build --ci --bundles app,dmg --config "$config" -- --locked
APP="src-tauri/target/release/bundle/macos/OpenLess Speaker Lab.app"
test -x "$APP/Contents/Resources/speaker-gate/openless-speaker-gate"
"$APP/Contents/Resources/speaker-gate/openless-speaker-gate" check-models "$APP/Contents/Resources/speaker-gate"
codesign --verify --deep --strict "$APP"
ls -lh src-tauri/target/release/bundle/dmg/*.dmg
