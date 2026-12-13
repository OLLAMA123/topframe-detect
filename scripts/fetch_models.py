#!/usr/bin/env python3
"""Download pinned model assets. Inference never calls this script."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from urllib.request import Request, urlopen

ROOT = Path(__file__).resolve().parents[1]


def install(directory):
    directory.mkdir(parents=True, exist_ok=True)
    manifest = json.loads((ROOT / "engine/models.json").read_text())
    for name, asset in manifest.items():
        destination = directory / name
        if destination.is_file() and destination.stat().st_size == asset["bytes"]:
            with destination.open("rb") as current:
                if hashlib.file_digest(current, "sha256").hexdigest() == asset["sha256"]:
                    continue
        print(f"Downloading {name}", flush=True)
        digest = hashlib.sha256()
        size = 0
        request = Request(asset["url"], headers={"User-Agent": "Top-Frame-Detect-setup/0.1"})
        with tempfile.NamedTemporaryFile(dir=directory, delete=False) as temporary:
            path = Path(temporary.name)
            try:
                with urlopen(request, timeout=40) as response:
                    while chunk := response.read(1024 * 1024):
                        size += len(chunk)
                        if size > asset["bytes"]:
                            raise ValueError(f"Unexpected download size for {name}")
                        digest.update(chunk)
                        temporary.write(chunk)
                temporary.close()
                if size != asset["bytes"] or digest.hexdigest() != asset["sha256"]:
                    raise ValueError(f"Checksum mismatch for {name}")
                path.replace(destination)
            finally:
                path.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", nargs="?", type=Path, default=ROOT / "models")
    install(parser.parse_args().directory)
