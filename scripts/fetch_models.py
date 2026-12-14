#!/usr/bin/env python3
"""Download pinned model assets and the ONNX Runtime library. Inference never calls this script."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import platform
import sys
import tarfile
import tempfile
from urllib.request import Request, urlopen
import zipfile

ROOT = Path(__file__).resolve().parents[1]


def download(url, size, digest, destination):
    """Stream to a temporary file, enforce the pinned size and SHA-256, then move into place."""
    print(f"Downloading {destination.name}", flush=True)
    hasher = hashlib.sha256()
    received = 0
    request = Request(url, headers={"User-Agent": "Top-Frame-Detect-setup/0.3"})
    with tempfile.NamedTemporaryFile(dir=destination.parent, delete=False) as temporary:
        path = Path(temporary.name)
        try:
            with urlopen(request, timeout=60) as response:
                while chunk := response.read(1024 * 1024):
                    received += len(chunk)
                    if received > size:
                        raise ValueError(f"Unexpected download size for {destination.name}")
                    hasher.update(chunk)
                    temporary.write(chunk)
            temporary.close()
            if received != size or hasher.hexdigest() != digest:
                raise ValueError(f"Checksum mismatch for {destination.name}")
            path.chmod(0o644)  # mkstemp files are owner-only; packaged models must be world-readable.
            path.replace(destination)
        finally:
            path.unlink(missing_ok=True)


def verified(path, size, digest):
    if not path.is_file() or path.stat().st_size != size:
        return False
    with path.open("rb") as current:
        return hashlib.file_digest(current, "sha256").hexdigest() == digest


def host_platform():
    machine = {"amd64": "x64", "x86_64": "x64", "aarch64": "arm64", "arm64": "arm64"}.get(platform.machine().lower(), platform.machine())
    system = {"darwin": "macos", "win32": "windows"}.get(sys.platform, "linux")
    return f"{system}-{machine}"


def install_runtime(directory, target):
    runtime = json.loads((ROOT / "runtime.json").read_text())
    if target not in runtime:
        raise SystemExit(f"No pinned ONNX Runtime for {target}. Choose one of: {', '.join(k for k in runtime if k != 'version')}")
    asset = runtime[target]
    library = directory / asset["name"]
    stamp = directory / "runtime.sha256"
    if library.is_file() and stamp.is_file() and stamp.read_text().strip() == asset["sha256"]:
        return
    archive = directory / Path(asset["url"]).name
    if not verified(archive, asset["bytes"], asset["sha256"]):
        download(asset["url"], asset["bytes"], asset["sha256"], archive)
    data = archive.read_bytes()
    prefix = asset["library"].split("/")[0]
    wanted = {asset["library"]: asset["name"], f"{prefix}/LICENSE": "onnxruntime-LICENSE.txt",
              f"{prefix}/ThirdPartyNotices.txt": "onnxruntime-ThirdPartyNotices.txt"}
    if archive.suffix == ".zip":
        with zipfile.ZipFile(io.BytesIO(data)) as zipped:
            for member, name in wanted.items():
                (directory / name).write_bytes(zipped.read(member))
    else:
        with tarfile.open(fileobj=io.BytesIO(data)) as tarred:
            for member, name in wanted.items():
                (directory / name).write_bytes(tarred.extractfile(member).read())
    archive.unlink()
    stamp.write_text(asset["sha256"] + "\n")


def install(directory, target=None):
    directory.mkdir(parents=True, exist_ok=True)
    manifest = json.loads((ROOT / "models.json").read_text())
    for name, asset in manifest.items():
        destination = directory / name
        if not verified(destination, asset["bytes"], asset["sha256"]):
            download(asset["url"], asset["bytes"], asset["sha256"], destination)
    install_runtime(directory, target or host_platform())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=ROOT / "models")
    parser.add_argument("--platform", help="macos-arm64, linux-x64 or windows-x64 (default: this machine)")
    args = parser.parse_args()
    install(args.directory, args.platform)
