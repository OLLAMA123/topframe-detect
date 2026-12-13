"""Local text and image inference shared by the menu bar, CLI and Chrome."""
import base64
import binascii
import io
import json
import math
import os
from pathlib import Path
import re
import select
import stat
import struct
import sys
from time import perf_counter

from normalize import normalize_text

MAX_TEXT = 24_000
MAX_IMAGE = 12 * 1024 * 1024
MAX_MESSAGE = 17 * 1024 * 1024
IDLE_SECONDS = 8
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
os.environ.setdefault("VECLIB_MAXIMUM_THREADS", "2")
IMAGE_SUFFIXES = {".jpg", ".jpeg", ".png", ".webp", ".tif", ".tiff", ".bmp"}
TEXT_SUFFIXES = {".txt", ".md"}
WORD = re.compile(r"[^\W\d_]+(?:['’][^\W\d_]+)?")
ENGLISH = set("a an and are as at be been but by can did do does for from had has have he her how i if in is it its my of on or our she so than that the their them there they this to was we were what when which who will with would you your".split())


class InvalidInput(ValueError):
    pass


def score_from_logit(logit):
    if not math.isfinite(logit):
        raise RuntimeError("Invalid model output")
    return 1 / (1 + math.exp(-max(-30, min(30, logit))))


def result(kind, verdict, evidence, score=None):
    return {"kind": kind, "verdict": verdict, "score": score, "evidence": evidence}


class Detector:
    def __init__(self, directory):
        self.directory = directory
        self.active_kind = None
        self.session = None
        self.tokenizer = None

    def model(self, kind):
        if self.active_kind == kind and self.session is not None:
            return self.session
        self.session = self.tokenizer = self.active_kind = None

        import onnxruntime as ort

        path = self.directory / (kind + ".onnx")
        if not path.is_file():
            raise InvalidInput("Model missing. Reinstall Top Frame Detect or run scripts/fetch_models.py.")
        options = ort.SessionOptions()
        options.intra_op_num_threads = min(2, os.cpu_count() or 1)
        options.inter_op_num_threads = 1
        options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
        options.add_session_config_entry("session.intra_op.allow_spinning", "0")
        options.enable_cpu_mem_arena = False
        options.enable_mem_pattern = False
        self.session = ort.InferenceSession(str(path), options, providers=["CPUExecutionProvider"])
        self.active_kind = kind
        return self.session

    def text(self, value):
        if not isinstance(value, str) or len(value) > MAX_TEXT:
            raise InvalidInput("Text limit is 24,000 characters.")
        value = normalize_text(value)
        words = WORD.findall(value)
        if len(words) < 35:
            return result("text", "uncertain", ["At least 35 words needed. Longer samples give better results."])
        if sum(word.lower() in ENGLISH for word in words) < max(4, len(words) // 12):
            return result("text", "uncertain", ["Text appears outside the model’s English prose coverage."])

        import numpy as np
        from tokenizers import Tokenizer

        session = self.model("text")
        if self.tokenizer is None:
            tokenizer_file = self.directory / "tokenizer.json"
            if not tokenizer_file.is_file():
                raise InvalidInput("Tokenizer missing. Reinstall Top Frame Detect.")
            self.tokenizer = Tokenizer.from_file(str(tokenizer_file))
            self.tokenizer.enable_truncation(max_length=512, stride=48)
        first = self.tokenizer.encode(value)
        encodings = [first, *first.overflowing]
        sampled = len(encodings) > 3
        if sampled:
            encodings = [encodings[0], encodings[len(encodings) // 2], encodings[-1]]
        scores = []
        for encoded in encodings:
            if len(encoded.ids) < 45 and scores:
                continue
            outputs = session.run(None, {
                "input_ids": np.asarray([encoded.ids], dtype=np.int64),
                "attention_mask": np.asarray([encoded.attention_mask], dtype=np.int64),
            })[0][0]
            scores.append(score_from_logit(float(outputs[1] - outputs[0])))
        score = sum(scores) / len(scores)
        evidence = [f"Ettin-150M INT8 · {len(scores)} passage{'s' if len(scores) != 1 else ''} scored"]
        if sampled:
            evidence.append("Sampled beginning, middle, and end.")
        label = "likely_ai" if min(scores) >= .80 else "low_signal" if max(scores) <= .20 else "uncertain"
        if len(words) < 75 and label != "uncertain":
            label = "uncertain"
            evidence.append("Short passage. Scan more text for a stronger signal.")
        elif max(scores) - min(scores) >= .55:
            evidence.append("Passage scores disagree.")
        return result("text", label, evidence, score)

    def image(self, data):
        if not isinstance(data, bytes) or not 0 < len(data) <= MAX_IMAGE:
            raise InvalidInput("Image limit is 12 MiB.")

        import numpy as np
        from PIL import Image, ImageOps, UnidentifiedImageError

        try:
            with Image.open(io.BytesIO(data)) as original:
                width, height = original.size
                if original.format not in {"JPEG", "PNG", "WEBP", "TIFF", "BMP"}:
                    raise InvalidInput("Use JPEG, PNG, WebP, TIFF or BMP.")
                if width * height > 30_000_000 or max(width, height) > 12_000:
                    raise InvalidInput("Image exceeds the 30-megapixel decode limit.")
                if getattr(original, "is_animated", False):
                    raise InvalidInput("Animated images are outside detector coverage.")
                if min(width, height) < 64 or max(width, height) > min(width, height) * 8:
                    return result("image", "uncertain", ["Image is too small or too narrow for a reliable pixel scan."])
                evidence, trusted = provenance(original, data, self.directory / "c2pa-trust.pem")
                if trusted:
                    return result("image", "declared_ai", evidence)
                image = ImageOps.exif_transpose(original)
                if "A" in image.getbands() or "transparency" in image.info:
                    rgba = image.convert("RGBA")
                    preview = rgba.getchannel("A").resize((80, 80), Image.Resampling.BOX)
                    if preview.histogram()[0] > 1280:
                        return result("image", "uncertain", evidence + ["Large transparent regions reduce detector reliability."])
                    background = Image.new("RGBA", rgba.size, "white")
                    image = Image.alpha_composite(background, rgba)
                image = image.convert("RGB")
        except (UnidentifiedImageError, Image.DecompressionBombError, OSError) as error:
            raise InvalidInput("Unreadable or unsupported image.") from error

        luma = np.asarray(image.convert("L").resize((96, 96), Image.Resampling.BILINEAR), dtype=np.float32)
        if float(luma.std()) < 2:
            return result("image", "uncertain", evidence + ["Image has too little variation for a pixel scan."])
        degraded = image_quality_limit(image)
        session = self.model("image")
        short = min(image.size)

        def logit(resize_side):
            source = image
            if resize_side != short:
                scale = resize_side / short
                size = tuple(round(dimension * scale) for dimension in image.size)
                source = image.resize(size, Image.Resampling.BILINEAR)
            left, top = ((dimension - 384) // 2 for dimension in source.size)
            pixels = np.asarray(source.crop((left, top, left + 384, top + 384)), dtype=np.float32)
            pixels /= 255
            pixels -= np.array([.485, .456, .406], dtype=np.float32)
            pixels /= np.array([.229, .224, .225], dtype=np.float32)
            tensor = np.ascontiguousarray(pixels.transpose(2, 0, 1)[None])
            return float(session.run(None, {"input": tensor})[0][0, 0])

        first = logit(440)
        score = score_from_logit(first + .2)
        label = "uncertain"
        evidence.append("Sieve · Community Forensics ViT-S")
        if .25 <= score <= .85 and short >= 128:
            second = logit(short if short >= 384 else 384)
            score = score_from_logit((first + second) / 2 + .2)
            evidence.append("Two image views checked.")
        if short < 128:
            evidence.append("Small thumbnail. Scan the original for a stronger signal.")
        elif degraded:
            evidence.append(degraded)
        elif score >= .80:
            label = "likely_ai"
        elif score <= .20:
            label = "low_signal"
        return result("image", label, evidence, score)

    def file(self, value):
        if not isinstance(value, str):
            raise InvalidInput("Missing file path.")
        path = Path(value)
        suffix = path.suffix.lower()
        if suffix not in TEXT_SUFFIXES | IMAGE_SUFFIXES:
            raise InvalidInput("Use a supported image, .txt or .md.")
        limit = MAX_TEXT * 4 if suffix in TEXT_SUFFIXES else MAX_IMAGE
        fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
        with os.fdopen(fd, "rb") as file:
            info = os.fstat(file.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > limit:
                raise InvalidInput("File is too large or is not a regular file.")
            data = file.read(limit + 1)
        if suffix in TEXT_SUFFIXES:
            try:
                return self.text(data.decode("utf-8-sig"))
            except UnicodeDecodeError as error:
                raise InvalidInput("Text file must use UTF-8.") from error
        return self.image(data)

    def handle(self, req, browser=False):
        started = perf_counter()
        if not isinstance(req, dict):
            raise InvalidInput("Invalid scan request.")
        kind, data = req.get("kind"), req.get("data")
        if kind == "text":
            response = self.text(data)
        elif kind == "image" and isinstance(data, str):
            if len(data) > (MAX_IMAGE + 2) // 3 * 4:
                raise InvalidInput("Image limit is 12 MiB.")
            response = self.image(base64.b64decode(data, validate=True))
        elif kind == "file" and not browser:
            response = self.file(data)
        else:
            raise InvalidInput("Unsupported scan type.")
        response["milliseconds"] = round((perf_counter() - started) * 1000)
        return response


def image_quality_limit(image):
    """Use native luma steps from a bounded, JPEG-grid-aligned centre patch."""
    import numpy as np

    width, height = image.size
    left = max(0, (width - 480) // 16 * 8)
    top = max(0, (height - 480) // 16 * 8)
    patch = image.crop((left, top, min(width, left + 480), min(height, top + 480)))
    values = np.asarray(patch.convert("L"), dtype=np.float32)
    dx = np.abs(np.diff(values, axis=1))
    dy = np.abs(np.diff(values, axis=0))
    diagonal = float(np.mean(np.abs(values[:, 2:] - values[:, :-2])))
    blockiness = (float(dx[:, 7::8].mean()) / (float(dx.mean()) + 1e-6) +
                  float(dy[7::8, :].mean()) / (float(dy.mean()) + 1e-6)) / 2
    if blockiness >= 1.8 or (diagonal > 2 and float(dx.mean()) / diagonal < .528):
        return "Heavy recompression or upscaling detected. Scan the original for a stronger signal."
    return None


def provenance(image, data, trust_list=None):
    evidence = []
    info = image.info
    xmp = info.get("XML:com.adobe.xmp", info.get("xmp", b""))
    if isinstance(xmp, str):
        xmp = xmp.encode()
    if image.format == "PNG" and any(
        key in info for key in ("parameters", "workflow", "sd-metadata", "novelai")
    ):
        evidence.append("Unsigned generator metadata in PNG.")
    elif isinstance(xmp, bytes) and b"trainedAlgorithmicMedia" in xmp:
        evidence.append("Unsigned generative source label in XMP.")

    if b"c2pa" not in data and b"jumb" not in data:
        return evidence, False
    import c2pa
    try:
        config = {
            "core": {"allowed_network_hosts": []},
            "verify": {"remote_manifest_fetch": False, "ocsp_fetch": False},
        }
        if trust_list is not None and trust_list.is_file():
            config["trust"] = {"trust_anchors": trust_list.read_text(encoding="utf-8")}
        with c2pa.Context.from_dict(config) as context:
            with c2pa.Reader(io.BytesIO(data), context=context) as reader:
                state = (reader.get_validation_state() or "").lower()
                manifest = reader.get_active_manifest() or {}
    except c2pa.C2paError:
        return evidence, False
    labels = {
        "http://cv.iptc.org/newscodes/digitalsourcetype/trainedAlgorithmicMedia",
        "http://cv.iptc.org/newscodes/digitalsourcetype/compositeWithTrainedAlgorithmicMedia",
    }
    declared = any(
        action.get("digitalSourceType") in labels
        for assertion in (manifest.get("assertions") or [])
        if isinstance(assertion, dict) and assertion.get("label", "").startswith("c2pa.actions") and isinstance(assertion.get("data"), dict)
        for action in (assertion["data"].get("actions") or [])
        if isinstance(action, dict)
    )
    if state == "trusted" and declared:
        return evidence + ["Trusted embedded Content Credentials declare generative AI use."], True
    if declared:
        evidence.append("Content Credentials contain a generative claim with unverified trust.")
    elif manifest:
        evidence.append("Embedded Content Credentials found.")
    return evidence, False


def reply(detector, request, browser=False):
    try:
        return detector.handle(request, browser)
    except InvalidInput as error:
        return {"error": str(error)}
    except (OSError, binascii.Error):
        return {"error": "Unable to read this input. Check its location or format."}
    except Exception:
        return {"error": "Local inference failed. Check the model installation or try another input."}


def read_exact(size):
    buffer = bytearray()
    while len(buffer) < size:
        chunk = os.read(0, min(size - len(buffer), 65536))
        if not chunk:
            return None
        buffer.extend(chunk)
    return buffer


def serve(detector, browser):
    # Native Messaging framing works for the app too. No listener or local server.
    while select.select([0], [], [], IDLE_SECONDS)[0]:
        header = read_exact(4)
        if not header:
            return
        size = struct.unpack("<I", header)[0]
        if not 0 < size <= MAX_MESSAGE:
            return
        payload = read_exact(size)
        if payload is None:
            return
        try:
            request = json.loads(payload)
        except (UnicodeError, ValueError, RecursionError):
            request = None
        output = json.dumps(reply(detector, request, browser), ensure_ascii=False).encode()
        sys.stdout.buffer.write(struct.pack("<I", len(output)) + output)
        sys.stdout.buffer.flush()


def main():
    args = sys.argv[1:]
    models = Path(os.environ.get("TOPFRAME_MODELS", Path(sys.executable).parent.parent / "models"))
    detector = Detector(models)
    if args == ["--desktop"]:
        serve(detector, False)
    elif args and all(arg.startswith(("chrome-extension://", "moz-extension://")) for arg in args[:1]):
        serve(detector, True)
    elif len(args) == 1 and args[0] == "--stdin":
        print(json.dumps(reply(detector, {"kind": "text", "data": sys.stdin.read(MAX_TEXT + 1)})))
    elif len(args) == 1 and not args[0].startswith("--"):
        print(json.dumps(reply(detector, {"kind": "file", "data": args[0]})))
    else:
        print("Usage: detector FILE | detector --stdin", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
