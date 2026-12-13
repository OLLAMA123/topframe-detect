"""Exercise the final packaged models over the same transport used by the UI."""
import base64
import io
import json
import os
from pathlib import Path
import struct
import subprocess

from PIL import Image

EXAMPLE = (
    "The river had risen in the night and left a thin line of mud on the garden wall. "
    "My brother wanted to walk down to the bridge anyway, so we went the long way past the station. "
    "There was a crowd at the far end of the road, where two council workers were moving a yellow barrier. "
    "We stopped at the bakery and watched the buses turn around at the corner. I remember buying one bun and cutting it in half."
)


def check_worker(worker):
    with Image.effect_mandelbrot((390, 410), (-2, -1, .75, 1), 60).convert("RGB") as picture, io.BytesIO() as source:
        picture.save(source, "PNG")
        image = base64.b64encode(source.getvalue()).decode()
    requests = [
        {"kind": "text", "data": EXAMPLE},
        {"kind": "text", "data": EXAMPLE},
        {"kind": "image", "data": image},
    ]
    worker_path = str(Path(worker).resolve())
    verify = subprocess.run([worker_path, "--verify-models"], capture_output=True, check=True, timeout=40)
    assets = json.loads(verify.stdout)
    assert len(assets) == 4 and all(asset["ok"] for asset in assets.values()), assets
    with subprocess.Popen([worker_path, "--desktop"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        try:
            for index, request in enumerate(requests):
                data = json.dumps(request).encode()
                process.stdin.write(struct.pack("<I", len(data)) + data)
                process.stdin.flush()
                header = process.stdout.read(4)
                assert len(header) == 4, header
                size = struct.unpack("<I", header)[0]
                result = json.loads(process.stdout.read(size))
                assert result["kind"] == request["kind"] and result["score"] is not None, result
                if index == 1:
                    assert result["cached"] is True, result
                print(f"{request['kind']} model · {result['milliseconds']} ms · {result['verdict']}", flush=True)
        finally:
            process.stdin.close()
            process.wait(timeout=12)
    assert process.returncode == 0, process.returncode


if __name__ == "__main__":
    check_worker(os.environ["TOPFRAME_WORKER"])
