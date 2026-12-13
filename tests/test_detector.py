import io
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest

from PIL import Image, PngImagePlugin

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "engine"))
from detect import Detector, InvalidInput, image_quality_limit, provenance, reply
from normalize import normalize_text


class DetectorTests(unittest.TestCase):
    def setUp(self):
        self.detector = Detector(Path(os.environ.get("TOPFRAME_MODELS", ROOT / "models")))

    def test_input_validation_abstains_before_loading_models(self):
        self.assertEqual(self.detector.text("a very short sample")["verdict"], "uncertain")
        self.assertIsNone(self.detector.session)
        self.assertIn("error", reply(self.detector, {"kind": "image", "data": "invalid!!"}))
        self.assertEqual(normalize_text("h\u200bello"), "hello")

    def test_browser_disallows_local_path_requests(self):
        self.assertIn("error", reply(self.detector, {"kind": "file", "data": "/etc/hosts"}, browser=True))

    def test_symlink_folder_and_oversize_inputs_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "file.txt"
            with target.open("wb") as file:
                file.truncate(12 * 1024 * 1024 + 1)
            with self.assertRaises(InvalidInput):
                self.detector.file(str(target))
            link = Path(directory) / "link.txt"
            try:
                link.symlink_to(target)
            except OSError:
                if os.name == "nt":
                    return
                raise
            with self.assertRaises(OSError):
                self.detector.file(str(link))

    def test_metadata_is_unsigned_and_never_proof(self):
        metadata = PngImagePlugin.PngInfo()
        metadata.add_text("parameters", "generator hint")
        with io.BytesIO() as stream:
            Image.new("RGB", (140, 140), "blue").save(stream, "PNG", pnginfo=metadata)
            contents = stream.getvalue()
            stream.seek(0)
            with Image.open(stream) as image:
                hints, trusted = provenance(image, contents)
                image_quality_limit(image)
        self.assertTrue(hints[0].startswith("Unsigned"))
        self.assertFalse(trusted)
        self.assertEqual(self.detector.image(contents)["verdict"], "uncertain")

    def test_framed_worker(self):
        worker = os.environ.get("TOPFRAME_WORKER")
        command = [worker] if worker else [sys.executable, str(ROOT / "engine/detect.py")]
        data = json.dumps({"kind": "text", "data": "short"}).encode()
        process = subprocess.run(command + ["chrome-extension://example/"], input=struct.pack("<I", len(data)) + data, capture_output=True, timeout=12, check=True)
        self.assertEqual(struct.unpack("<I", process.stdout[:4])[0], len(process.stdout[4:]))
        self.assertEqual(json.loads(process.stdout[4:])["verdict"], "uncertain")

    @unittest.skipUnless(os.environ.get("TOPFRAME_MODELS"), "set TOPFRAME_MODELS to run real inference")
    def test_real_models_and_single_session(self):
        text = (
            "I stepped outside after breakfast and found the back gate swinging in the wind. "
            "The little brass latch had finally given up after years of getting stuck in the rain. "
            "I took it off with a screwdriver that was too small and walked to the hardware shop on the corner. "
            "The person at the counter found a matching one in a dusty cardboard box under the till. "
            "When I got home the neighbor's dog was waiting for me on the front step, as if he had been elected to supervise."
        )
        result = self.detector.text(text)
        self.assertIsNotNone(result["score"])
        self.assertEqual(self.detector.active_kind, "text")
        image = Image.effect_mandelbrot((420, 390), (-2, -1.25, .75, 1.25), 100).convert("RGB")
        with io.BytesIO() as stream:
            image.save(stream, "PNG")
            result = self.detector.image(stream.getvalue())
        self.assertIsNotNone(result["score"])
        self.assertEqual(self.detector.active_kind, "image")
        self.assertIsNone(self.detector.tokenizer)


if __name__ == "__main__":
    unittest.main()
