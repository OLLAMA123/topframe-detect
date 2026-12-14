#!/usr/bin/env python3
"""Collect license texts for every crate linked into the release binary, plus ONNX Runtime's notices."""
import json
from pathlib import Path
import shutil
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]


def host_triple():
    info = subprocess.run(["rustc", "-vV"], capture_output=True, text=True, check=True).stdout
    return next(line.split(": ", 1)[1] for line in info.splitlines() if line.startswith("host: "))


def main(target, models):
    target.mkdir(parents=True, exist_ok=True)
    metadata = json.loads(subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", host_triple()],
        cwd=ROOT, capture_output=True, check=True).stdout)
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    root = metadata["resolve"]["root"]
    # Walk normal dependencies only: build-script and dev-only crates never ship.
    shipped, stack = set(), [root]
    while stack:
        for dependency in nodes[stack.pop()]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]) and dependency["pkg"] not in shipped:
                shipped.add(dependency["pkg"])
                stack.append(dependency["pkg"])
    for package_id in sorted(shipped, key=lambda item: packages[item]["name"]):
        package = packages[package_id]
        source = Path(package["manifest_path"]).parent
        folder = target / f"{package['name']}-{package['version']}"
        folder.mkdir(exist_ok=True)
        found = False
        for entry in sorted(source.iterdir()):
            if entry.is_file() and entry.name.upper().startswith(("LICENSE", "LICENCE", "COPYING", "NOTICE")):
                shutil.copyfile(entry, folder / entry.name)
                found = True
        if not found or package.get("license"):
            (folder / "LICENSE-EXPRESSION.txt").write_text(
                f"{package['name']} {package['version']}\nLicense: {package.get('license') or 'see repository'}\n"
                f"Repository: {package.get('repository') or 'n/a'}\n", encoding="utf-8")
    for notice in ("onnxruntime-LICENSE.txt", "onnxruntime-ThirdPartyNotices.txt"):
        if (models / notice).is_file():
            shutil.copyfile(models / notice, target / notice)
    print(f"{len(shipped)} crates", file=sys.stderr)


if __name__ == "__main__":
    main(Path(sys.argv[1]), Path(sys.argv[2]) if len(sys.argv) > 2 else ROOT / "models")
