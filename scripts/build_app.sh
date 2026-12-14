#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
python="${PYTHON:-python3}"
models="${MODELS_DIR:-$root/models}"
out="${OUTPUT_DIR:-$root/dist}"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
"$python" scripts/fetch_models.py "$models"
cargo build --release --locked
swift build --disable-sandbox -c release
binary="$(swift build --disable-sandbox -c release --show-bin-path)/TopFrameDetect"

stage="$(mktemp -d "$out/.app-XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/Top Frame Detect.app"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources/models" "$resources/worker" "$resources/RuntimeLicenses"
cp "$binary" "$app/Contents/MacOS/"
cp scripts/Info.plist "$app/Contents/Info.plist"
swift scripts/icon.swift "$stage/AppIcon.png"
mkdir "$stage/AppIcon.iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" "$stage/AppIcon.png" --out "$stage/AppIcon.iconset/icon_${size}x${size}.png" >/dev/null
  sips -z "$((size * 2))" "$((size * 2))" "$stage/AppIcon.png" --out "$stage/AppIcon.iconset/icon_${size}x${size}@2x.png" >/dev/null
done
iconutil -c icns "$stage/AppIcon.iconset" -o "$resources/AppIcon.icns"
cp target/release/topframe-detect "$resources/worker/detector"
cp -R browser "$resources/BrowserExtension"
cp LICENSE THIRD_PARTY.md "$resources/"
"$python" scripts/runtime_licenses.py "$resources/RuntimeLicenses" "$models"
cp "$models/"{image.onnx,text.onnx,tokenizer.json,c2pa-trust.pem,libonnxruntime.dylib} models.json "$resources/models/"
codesign --force --sign - "$resources/worker/detector" "$resources/models/libonnxruntime.dylib"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
TOPFRAME_WORKER="$resources/worker/detector" "$python" tests/package_probe.py
"$resources/worker/detector" --ui-smoke
name="Top-Frame-Detect-macOS-$(uname -m).zip"
ditto -c -k --keepParent "$app" "$stage/$name"
if [[ -e "$out/Top Frame Detect.app" ]]; then
  rm -rf "$out/Top Frame Detect.app"
fi
mv "$app" "$out/"
mv -f "$stage/$name" "$out/$name"
(cd "$out" && shasum -a 256 "$name" > "$name.sha256")
echo "$out/$name"
