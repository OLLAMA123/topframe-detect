#!/usr/bin/env python3
"""Build and smoke-test a native Windows or Linux portable release on its host."""
import argparse
import hashlib
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile

from fetch_models import install

ROOT = Path(__file__).resolve().parents[1]


def run(*args, timeout=240, **kwargs):
    subprocess.run(args, cwd=ROOT, check=True, timeout=timeout, **kwargs)


def archive_folder(output, app, windows):
    if windows:
        with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED, compresslevel=3) as zipped:
            for item in sorted(app.rglob("*")):
                if item.is_file():
                    zipped.write(item, item.relative_to(app.parent))
    else:
        with tarfile.open(output, "w:gz", compresslevel=3) as zipped:
            zipped.add(app, arcname=app.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    parser.add_argument("--models", type=Path, default=ROOT / "models")
    parser.add_argument("--smoke-ui", action="store_true")
    args = parser.parse_args()
    windows = sys.platform == "win32"
    if not (windows or sys.platform.startswith("linux")):
        parser.error("Use scripts/build_app.sh on macOS.")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    models = args.models.resolve()
    install(models)
    with tempfile.TemporaryDirectory(prefix="top-frame-build-") as directory:
        build = Path(directory)
        frozen = build / "frozen"
        scratch = build / "work"
        spec = build / "spec"
        spec.mkdir()
        run(sys.executable, "-m", "PyInstaller", "--noconfirm", "--onedir", "--name", "TopFrameDetect",
            "--distpath", str(frozen), "--workpath", str(scratch), "--specpath", str(spec),
            "--collect-binaries", "c2pa", "--collect-binaries", "onnxruntime",
            "--exclude-module", "huggingface_hub", "--exclude-module", "sympy",
            str(ROOT / "engine" / "detect.py"))
        app = build / "Top Frame Detect"
        app.mkdir()
        shutil.move(frozen / "TopFrameDetect", app / "worker")
        shutil.copytree(ROOT / "browser", app / "browser")
        release_models = app / "models"
        release_models.mkdir()
        for model in ("image.onnx", "text.onnx", "tokenizer.json", "c2pa-trust.pem"):
            shutil.copy2(models / model, release_models / model)
        shutil.copy2(ROOT / "engine" / "models.json", release_models / "models.json")
        for document in ("LICENSE", "README.md", "THIRD_PARTY.md"):
            shutil.copy2(ROOT / document, app / document)
        licenses = app / "RuntimeLicenses"
        licenses.mkdir()
        run(sys.executable, "scripts/runtime_licenses.py", str(licenses))
        if windows:
            launcher = app / "Start Top Frame Detect.cmd"
            launcher.write_text('@echo off\nstart "" /MIN "%~dp0worker\\TopFrameDetect.exe" --gui\n', encoding="ascii")
        else:
            launcher = app / "topframe-detect"
            launcher.write_text('#!/bin/sh\nexec "$(dirname "$0")/worker/TopFrameDetect" "$@"\n', encoding="utf-8")
            launcher.chmod(0o755)
        binary = app / "worker" / ("TopFrameDetect.exe" if windows else "TopFrameDetect")
        env = os.environ.copy()
        env.pop("TOPFRAME_MODELS", None)
        env["TOPFRAME_STATE"] = str(build / "smoke-state")
        if args.smoke_ui:
            prefix = [] if windows else ["xvfb-run", "--auto-servernum"]
            run(*prefix, str(binary), "--ui-smoke", env=env, timeout=40)
        env["TOPFRAME_WORKER"] = str(binary)
        run(sys.executable, "tests/package_probe.py", env=env, timeout=150)
        architecture = {"amd64": "x64", "x86_64": "x64", "aarch64": "arm64"}.get(platform.machine().lower(), platform.machine())
        artifact = output / f"Top-Frame-Detect-{'Windows' if windows else 'Linux'}-{architecture}.{'zip' if windows else 'tar.gz'}"
        archive_folder(artifact, app, windows)
        with artifact.open("rb") as source:
            digest = hashlib.file_digest(source, "sha256").hexdigest()
        (output / f"{artifact.name}.sha256").write_text(f"{digest}  {artifact.name}\n", encoding="ascii")
        print(artifact)


if __name__ == "__main__":
    main()
