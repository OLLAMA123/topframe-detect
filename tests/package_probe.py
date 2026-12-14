"""Exercise the final packaged models over the same transport used by the UI."""
import base64
import json
import os
from pathlib import Path
import struct
import subprocess
from threading import Timer
import zlib

EXAMPLE = (
    "The river had risen in the night and left a thin line of mud on the garden wall. "
    "My brother wanted to walk down to the bridge anyway, so we went the long way past the station. "
    "There was a crowd at the far end of the road, where two council workers were moving a yellow barrier. "
    "We stopped at the bakery and watched the buses turn around at the corner. I remember buying one bun and cutting it in half."
)


def png(width=390, height=410):
    """A textured RGB test card built with the standard library only."""
    rows = b"".join(b"\0" + bytes(
        channel for x in range(width)
        for channel in ((x * 7 + y * 3) % 256, (x * y // 9) % 256, (x ^ y) % 256)
    ) for y in range(height))
    chunk = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def check_worker(worker):
    image = base64.b64encode(png()).decode()
    requests = [
        {"kind": "text", "data": EXAMPLE},
        {"kind": "text", "data": EXAMPLE},
        {"kind": "image", "data": image},
    ]
    worker_path = str(Path(worker).resolve())
    print("Verifying hashes in packaged worker…", flush=True)
    verify = subprocess.run([worker_path, "--verify-models"], capture_output=True, check=True, timeout=40)
    assets = json.loads(verify.stdout)
    assert len(assets) == 4 and all(asset["ok"] for asset in assets.values()), assets
    print("Checking one-shot inference in packaged worker…", flush=True)
    oneshot = subprocess.run([worker_path, "--stdin"], input=EXAMPLE.encode(), capture_output=True, check=True, timeout=45)
    assert json.loads(oneshot.stdout)["score"] is not None, oneshot.stdout
    print("Checking persistent binary pipe…", flush=True)
    with subprocess.Popen([worker_path, "--desktop"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as process:
        def terminate():
            if process.poll() is None:
                process.kill()

        timeout = Timer(50, terminate)
        timeout.daemon = True
        timeout.start()
        try:
            for index, request in enumerate(requests):
                data = json.dumps(request).encode()
                process.stdin.write(struct.pack("<I", len(data)) + data)
                process.stdin.flush()
                header = process.stdout.read(4)
                assert len(header) == 4, (header, process.poll())
                size = struct.unpack("<I", header)[0]
                assert 0 < size <= 32_768, size
                result = json.loads(process.stdout.read(size))
                assert result["kind"] == request["kind"] and result["score"] is not None, result
                if index == 1:
                    assert result["cached"] is True, result
                print(f"{request['kind']} model · {result['milliseconds']} ms · {result['verdict']}", flush=True)
        finally:
            timeout.cancel()
            process.stdin.close()
            try:
                process.wait(timeout=12)
            except subprocess.TimeoutExpired:
                terminate()
                process.wait(timeout=5)
    assert process.returncode == 0, process.returncode


if __name__ == "__main__":
    check_worker(os.environ["TOPFRAME_WORKER"])
