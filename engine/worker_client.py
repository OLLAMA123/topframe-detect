"""Desktop subprocess client. Only the worker keeps model weights resident."""
import json
import os
import struct
import subprocess
import sys
from threading import Timer


class WorkerClient:
    def __init__(self):
        self.process = None

    def stop(self):
        process, self.process = self.process, None
        if process is not None:
            if process.poll() is None:
                process.kill()
            try:
                process.wait(timeout=1)
            except subprocess.TimeoutExpired:
                pass
            process.stdin.close()
            process.stdout.close()

    def run(self, request):
        binary = [sys.executable] + ([] if getattr(sys, "frozen", False) else [os.path.join(os.path.dirname(__file__), "detect.py")])
        data = json.dumps(request).encode()
        if len(data) > 17 * 1024 * 1024:
            return {"error": "This input exceeds the scan size limit."}
        for attempt in range(2):
            try:
                if self.process is None or self.process.poll() is not None:
                    self.stop()
                    kwargs = {"creationflags": subprocess.CREATE_NO_WINDOW} if os.name == "nt" else {}
                    self.process = subprocess.Popen(binary + ["--desktop"], stdin=subprocess.PIPE,
                                                    stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, **kwargs)
                process = self.process
                watchdog = Timer(25, process.kill)
                watchdog.daemon = True
                watchdog.start()
                try:
                    process.stdin.write(struct.pack("<I", len(data)) + data)
                    process.stdin.flush()
                    header = process.stdout.read(4)
                    if len(header) != 4:
                        raise OSError("Worker closed.")
                    length = struct.unpack("<I", header)[0]
                    if not 0 < length <= 32_768:
                        raise ValueError("Invalid worker frame.")
                    return json.loads(process.stdout.read(length))
                finally:
                    watchdog.cancel()
            except (OSError, ValueError):
                self.stop()
                if attempt:
                    break
        return {"error": "Local scan did not finish. Check the models or scan a smaller file."}
