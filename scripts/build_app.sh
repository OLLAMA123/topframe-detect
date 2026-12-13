#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."
root="$PWD"
python="${PYTHON:-$root/.venv/bin/python}"
models="${MODELS_DIR:-$root/models}"
out="${OUTPUT_DIR:-$root/dist}"
mkdir -p "$out" .build/pyinstaller
out="$(cd "$out" && pwd)"
"$python" scripts/fetch_models.py "$models"
swift build --disable-sandbox -c release
binary="$(swift build --disable-sandbox -c release --show-bin-path)/TopFrameDetect"

PYINSTALLER_CONFIG_DIR="$root/.build/pyinstaller/cache" "$python" -m PyInstaller --noconfirm --clean --onedir   --name detector --distpath "$root/.build/pyinstaller/dist"   --workpath "$root/.build/pyinstaller/work" --specpath "$root/.build/pyinstaller"   --collect-binaries c2pa --collect-binaries onnxruntime   --exclude-module sympy --exclude-module huggingface_hub engine/detect.py

stage="$(mktemp -d "$out/.app-XXXXXXXX")"
trap 'rm -rf "$stage"' EXIT
app="$stage/Top Frame Detect.app"
resources="$app/Contents/Resources"
mkdir -p "$app/Contents/MacOS" "$resources/models"
cp "$binary" "$app/Contents/MacOS/"
cp scripts/Info.plist "$app/Contents/Info.plist"
swift scripts/icon.swift "$stage/AppIcon.png"
"$python" -c 'from PIL import Image; import sys; Image.open(sys.argv[1]).save(sys.argv[2])' "$stage/AppIcon.png" "$resources/AppIcon.icns"
cp -R "$root/.build/pyinstaller/dist/detector" "$resources/worker"
cp -R browser "$resources/BrowserExtension"
cp LICENSE THIRD_PARTY.md "$resources/"
mkdir -p "$resources/RuntimeLicenses"
"$python" scripts/runtime_licenses.py "$resources/RuntimeLicenses"
cp "$models/"{image.onnx,text.onnx,tokenizer.json,c2pa-trust.pem} "$resources/models/"
cp engine/models.json "$resources/models/models.json"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"
TOPFRAME_WORKER="$resources/worker/detector" "$python" tests/package_probe.py
name="Top-Frame-Detect-macOS-$(uname -m).zip"
ditto -c -k --keepParent "$app" "$stage/$name"
if [[ -e "$out/Top Frame Detect.app" ]]; then
  rm -rf "$out/Top Frame Detect.app"
fi
mv "$app" "$out/"
mv -f "$stage/$name" "$out/$name"
(cd "$out" && shasum -a 256 "$name" > "$name.sha256")
echo "$out/$name"
