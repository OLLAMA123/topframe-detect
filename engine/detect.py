"""Local text and image inference shared by the menu bar, CLI and Chrome."""
import base64
import binascii
from collections import OrderedDict
from hashlib import blake2b
import io
import json
import math
import os
from pathlib import Path
import re
from queue import Empty, Queue
import stat
import struct
import sys
from threading import Thread
from time import perf_counter

from formats import DocumentError, IMAGE_SUFFIXES, MAX_DOCUMENT, TEXT_SUFFIXES, extract
from normalize import normalize_text
from options import Options

MAX_TEXT = 24_000
MAX_IMAGE = 12 * 1024 * 1024
MAX_MESSAGE = 17 * 1024 * 1024
IDLE_SECONDS = 8
os.environ.setdefault("TOKENIZERS_PARALLELISM", "false")
os.environ.setdefault("VECLIB_MAXIMUM_THREADS", "2")
WORD = re.compile(r"[^\W\d_]+(?:['’][^\W\d_]+)?")
ENGLISH = set("a an and are as at be been but by can did do does for from had has have he her how i if in is it its my of on or our she so than that the their them there they this to was we were what when which who will with would you your".split())


class InvalidInput(ValueError):
    pass


def score_from_logit(logit):
    if not math.isfinite(logit):
        raise RuntimeError("Invalid model output")
    return 1 / (1 + math.exp(-max(-30, min(30, logit))))


def result(kind, verdict, evidence, score=None, **details):
    return {"kind": kind, "verdict": verdict, "score": score, "evidence": evidence, **details}


class Detector:
    def __init__(self, directory):
        self.directory = directory
        self.active_kind = None
        self.session = None
        self.tokenizer = None
        self.options = Options()
        self.cache = OrderedDict()
        self.model_threads = None

    def cached(self, category, data, scan):
        limit = self.options.cache_entries
        if not limit:
            self.cache.clear()
            return scan()
        content = data.encode("utf-8") if isinstance(data, str) else data
        key = (category, blake2b(content, digest_size=16).digest(), self.options)
        if key in self.cache:
            self.cache.move_to_end(key)
            return {**self.cache[key], "cached": True}
        answer = scan()
        self.cache[key] = answer
        while len(self.cache) > limit:
            self.cache.popitem(last=False)
        return answer.copy()

    def model(self, kind):
        if self.active_kind == kind and self.session is not None and self.model_threads == self.options.threads:
            return self.session
        self.session = self.tokenizer = self.active_kind = None

        import onnxruntime as ort

        path = self.directory / (kind + ".onnx")
        if not path.is_file():
            raise InvalidInput("Model missing. Reinstall Top Frame Detect or run scripts/fetch_models.py.")
        options = ort.SessionOptions()
        options.intra_op_num_threads = self.options.threads
        options.inter_op_num_threads = 1
        options.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
        options.add_session_config_entry("session.intra_op.allow_spinning", "0")
        options.enable_cpu_mem_arena = False
        options.enable_mem_pattern = False
        self.session = ort.InferenceSession(str(path), options, providers=["CPUExecutionProvider"])
        self.active_kind = kind
        self.model_threads = self.options.threads
        return self.session

    def text(self, value):
        if not isinstance(value, str) or len(value) > MAX_TEXT:
            raise InvalidInput("Text limit is 24,000 characters.")
        opts = self.options
        if opts.profile == "provenance":
            return result("text", "uncertain", ["Provenance-only mode applies to images."])
        value = normalize_text(value)
        if opts.strip_urls:
            value = re.sub(r"https?://[^\s]+", " ", value)
        if opts.strip_repeated_lines:
            value = "\n".join(dict.fromkeys(value.splitlines()))
        words = WORD.findall(value)
        if len(words) < opts.min_words:
            return result("text", "uncertain", [f"At least {opts.min_words} words needed."], word_count=len(words))
        if opts.english_only and sum(word.lower() in ENGLISH for word in words) < max(4, len(words) // 12):
            return result("text", "uncertain", ["Text appears outside the model’s English prose coverage."], word_count=len(words))

        import numpy as np
        from tokenizers import Tokenizer

        session = self.model("text")
        if self.tokenizer is None:
            tokenizer_file = self.directory / "tokenizer.json"
            if not tokenizer_file.is_file():
                raise InvalidInput("Tokenizer missing. Reinstall Top Frame Detect.")
            self.tokenizer = Tokenizer.from_file(str(tokenizer_file))
            self.tokenizer.enable_truncation(max_length=512, stride=48)
        sections = []
        if opts.profile == "detailed":
            parts = dict.fromkeys(section.strip() for section in re.split(r"\n\s*\n", value))
            sections = [section for section in parts if len(WORD.findall(section)) >= 75]
        samples = sections if len(sections) >= 2 else [value[:3_500] if opts.profile == "quick" else value]
        if len(samples) > opts.max_passages:
            samples = [samples[round(i * (len(samples) - 1) / max(1, opts.max_passages - 1))]
                       for i in range(opts.max_passages)]
        encodings = []
        for sample in samples:
            first = self.tokenizer.encode(sample)
            encodings.extend([first, *first.overflowing])
        eligible = [encoded for encoded in encodings if len(encoded.ids) >= 45] or encodings[:1]
        sampled = len(eligible) > opts.max_passages or (opts.profile == "quick" and len(value) > 3_500)
        if len(eligible) > opts.max_passages:
            if opts.max_passages == 1:
                eligible = eligible[:1]
            else:
                eligible = [eligible[round(i * (len(eligible) - 1) / (opts.max_passages - 1))]
                            for i in range(opts.max_passages)]
        scores = []
        for encoded in eligible:
            ids = np.asarray([encoded.ids], dtype=np.int64)
            output = session.run(None, {
                "input_ids": ids,
                "attention_mask": np.ones_like(ids),
            })[0][0]
            scores.append(score_from_logit(float(output[1] - output[0])))
        score = sum(scores) / len(scores)
        evidence = [f"Ettin-150M INT8 · {len(scores)} passage{'s' if len(scores) != 1 else ''} scored"]
        if sampled:
            evidence.append("Part of the document was sampled.")
        label = "likely_ai" if min(scores) >= opts.text_threshold else "low_signal" if max(scores) <= opts.low_threshold else "uncertain"
        if min(scores) <= opts.low_threshold and max(scores) >= opts.text_threshold:
            label = "mixed"
            evidence.append("Passages contain both high and low AI signals.")
        elif max(scores) - min(scores) >= opts.disagreement:
            label = "uncertain"
            evidence.append("Passage scores disagree.")
        if len(words) < max(opts.min_words, opts.verdict_words):
            label = "uncertain"
            evidence.append("Short passage. Scan more text for a stronger signal.")
        details = {"word_count": len(words), "sampled": sampled}
        if opts.report_passages:
            details["passages"] = [round(point, 5) for point in scores]
        return result("text", label, evidence, score, **details)

    def image(self, data):
        if not isinstance(data, bytes) or not 0 < len(data) <= MAX_IMAGE:
            raise InvalidInput("Image limit is 12 MiB.")

        opts = self.options
        from PIL import Image, ImageOps, UnidentifiedImageError

        try:
            with Image.open(io.BytesIO(data)) as original:
                width, height = original.size
                if original.format not in {"JPEG", "PNG", "WEBP", "TIFF", "BMP", "AVIF", "GIF"}:
                    raise InvalidInput("Use JPEG, PNG, WebP, TIFF, BMP, AVIF, or GIF.")
                evidence, trusted = provenance(original, data, self.directory / "c2pa-trust.pem") if opts.metadata or opts.profile == "provenance" else ([], False)
                if trusted:
                    return result("image", "declared_ai", evidence)
                if opts.profile == "provenance":
                    return result("image", "uncertain", evidence or ["No embedded generative provenance found."])
                if width * height > 30_000_000 or max(width, height) > 12_000:
                    raise InvalidInput("Image exceeds the 30-megapixel decode limit.")
                animated = getattr(original, "is_animated", False)
                if animated and not opts.allow_animated:
                    raise InvalidInput("Enable first-frame scanning to analyze an animated image.")
                if min(width, height) < 64 or max(width, height) > min(width, height) * 8:
                    return result("image", "uncertain", evidence + ["Image is too small or too narrow for a reliable pixel scan."])
                if animated:
                    evidence.append("First animation frame only.")
                orientation = original.getexif().get(274, 1)
                image = ImageOps.exif_transpose(original) if orientation in range(2, 9) else original
                if "A" in image.getbands() or "transparency" in image.info:
                    rgba = image.convert("RGBA")
                    preview = rgba.getchannel("A").resize((80, 80), Image.Resampling.BOX)
                    if preview.histogram()[0] > 1280:
                        return result("image", "uncertain", evidence + ["Large transparent regions reduce detector reliability."])
                    background = Image.new("RGBA", rgba.size, "white")
                    image = Image.alpha_composite(background, rgba)
                image = image.convert("RGB") if image.mode != "RGB" or image is original else image
        except (UnidentifiedImageError, Image.DecompressionBombError, OSError) as error:
            raise InvalidInput("Unreadable or unsupported image.") from error

        import numpy as np

        luma = np.asarray(image.resize((96, 96), Image.Resampling.BILINEAR).convert("L"), dtype=np.float32)
        if float(luma.std()) < 2:
            return result("image", "uncertain", evidence + ["Image has too little variation for a pixel scan."])
        degraded = image_quality_limit(image)
        session = self.model("image")
        short = min(image.size)

        def logit(resize_side):
            pixels = np.asarray(center_view(image, resize_side), dtype=np.float32)
            pixels /= 255
            pixels -= np.array([.485, .456, .406], dtype=np.float32)
            pixels /= np.array([.229, .224, .225], dtype=np.float32)
            tensor = np.ascontiguousarray(pixels.transpose(2, 0, 1)[None])
            return float(session.run(None, {"input": tensor})[0][0, 0])

        first = logit(440)
        score = score_from_logit(first + .2)
        views = [score]
        label = "uncertain"
        evidence.append("Sieve · Community Forensics ViT-S")
        if short >= opts.thumbnail_side and (opts.image_views == "double" or opts.image_views == "adaptive" and .25 <= score <= .85):
            second = logit(short if short >= 384 else 384)
            views.append(score_from_logit(second + .2))
            score = score_from_logit((first + second) / 2 + .2)
            evidence.append("Two image views checked.")
        if short < opts.thumbnail_side:
            evidence.append("Small thumbnail. Scan the original for a stronger signal.")
        elif degraded:
            evidence.append(degraded)
        elif max(views) - min(views) >= opts.disagreement:
            evidence.append("The image views disagree.")
        elif score >= opts.image_threshold:
            label = "likely_ai"
        elif score <= opts.low_threshold:
            label = "low_signal"
        return result("image", label, evidence, score, width=width, height=height, views=[round(value, 5) for value in views])

    def file(self, value):
        if not isinstance(value, str):
            raise InvalidInput("Missing file path.")
        path = Path(value)
        suffix = path.suffix.lower()
        if suffix not in TEXT_SUFFIXES | IMAGE_SUFFIXES:
            raise InvalidInput("Use a supported image, .txt or .md.")
        limit = MAX_DOCUMENT if suffix in TEXT_SUFFIXES else MAX_IMAGE
        if path.is_symlink():
            raise OSError("Symlinks are not scanned.")
        flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_NONBLOCK", 0) | getattr(os, "O_BINARY", 0)
        fd = os.open(path, flags)
        with os.fdopen(fd, "rb") as file:
            info = os.fstat(file.fileno())
            if not stat.S_ISREG(info.st_mode) or info.st_size > limit:
                raise InvalidInput("File is too large or is not a regular file.")
            data = file.read(limit + 1)
        if len(data) > limit:
            raise InvalidInput("File exceeds the extraction size limit.")
        if suffix in TEXT_SUFFIXES:
            def document():
                from zipfile import BadZipFile
                from xml.etree.ElementTree import ParseError
                try:
                    text, truncated = extract(data, suffix)
                except UnicodeError as error:
                    raise InvalidInput("Text file must use UTF-8 or BOM-marked UTF-16.") from error
                except DocumentError as error:
                    raise InvalidInput(str(error)) from error
                except (ValueError, KeyError, BadZipFile, ParseError, RecursionError) as error:
                    raise InvalidInput("Could not extract text from this document.") from error
                answer = self.text(text)
                answer["format"] = suffix[1:]
                if truncated:
                    answer["evidence"].append("Only the first part of this document was extracted.")
                return answer
            return self.cached(suffix, data, document)
        return self.cached("image", data, lambda: self.image(data))

    def handle(self, req, browser=False):
        started = perf_counter()
        if not isinstance(req, dict):
            raise InvalidInput("Invalid scan request.")
        kind, data = req.get("kind"), req.get("data")
        self.options = Options.parse(req.get("options"))
        if kind == "text":
            if not isinstance(data, str) or len(data) > MAX_TEXT:
                raise InvalidInput("Text limit is 24,000 characters.")
            response = self.cached("text", data, lambda: self.text(data))
        elif kind == "image" and isinstance(data, str):
            if len(data) > (MAX_IMAGE + 2) // 3 * 4:
                raise InvalidInput("Image limit is 12 MiB.")
            pixels = base64.b64decode(data, validate=True)
            response = self.cached("image", pixels, lambda: self.image(pixels))
        elif kind == "file" and not browser:
            response = self.file(data)
        else:
            raise InvalidInput("Unsupported scan type.")
        response = response.copy()
        response["profile"] = self.options.profile
        response["milliseconds"] = round((perf_counter() - started) * 1000)
        return response


def center_view(image, resize_side):
    from PIL import Image

    width, height = image.size
    short = min(width, height)
    scale = resize_side / short
    target_width, target_height = round(width * scale), round(height * scale)
    left, top = (target_width - 384) // 2, (target_height - 384) // 2
    if resize_side == short:
        return image.crop((left, top, left + 384, top + 384))
    # The central output grid maps to this source rectangle. Let Pillow
    # sample only that grid instead of allocating and resizing unused edges.
    dx, dy = width / target_width, height / target_height
    box = (left * dx, top * dy, (left + 384) * dx, (top + 384) * dy)
    return image.resize((384, 384), Image.Resampling.BILINEAR, box=box)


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
        chunk = sys.stdin.buffer.read1(min(size - len(buffer), 65536))
        if not chunk:
            return None
        buffer.extend(chunk)
    return buffer


def serve_windows(detector, browser):
    from windows_pipe import WindowsPipe

    pipes = WindowsPipe()
    while header := pipes.read(4, detector.options.idle_seconds):
        size = struct.unpack("<I", header)[0]
        if not 0 < size <= MAX_MESSAGE:
            return
        payload = pipes.read(size, 12)
        if payload is None:
            return
        try:
            pipes.write(frame_reply(detector, payload, browser))
        except OSError:
            return


def frame_reply(detector, payload, browser):
    try:
        request = json.loads(payload)
    except (UnicodeError, ValueError, RecursionError):
        request = None
    output = json.dumps(reply(detector, request, browser), ensure_ascii=False).encode()
    return struct.pack("<I", len(output)) + output


def serve(detector, browser):
    if os.name == "nt":
        serve_windows(detector, browser)
        return
    # Keep one bounded frame ready while inference runs.
    pending = Queue(maxsize=1)

    def read_frames():
        try:
            while header := read_exact(4):
                size = struct.unpack("<I", header)[0]
                if not 0 < size <= MAX_MESSAGE:
                    break
                payload = read_exact(size)
                if payload is None:
                    break
                pending.put(payload)
        except OSError:
            pass
        pending.put(None)

    Thread(target=read_frames, daemon=True, name="native-stdio").start()
    while True:
        try:
            payload = pending.get(timeout=detector.options.idle_seconds)
        except Empty:
            return
        if payload is None:
            return
        try:
            sys.stdout.buffer.write(frame_reply(detector, payload, browser))
            sys.stdout.buffer.flush()
        except BrokenPipeError:
            return


def model_directory():
    default = (Path(sys.executable).parent.parent if getattr(sys, "frozen", False) else
               Path(__file__).resolve().parent.parent) / "models"
    return Path(os.environ.get("TOPFRAME_MODELS", default))


def main():
    args = sys.argv[1:]
    if args == ["--desktop"]:
        serve(Detector(model_directory()), False)
    elif args and args[0].startswith(("chrome-extension://", "moz-extension://")):
        serve(Detector(model_directory()), True)
    else:
        from interface import main as cli
        return cli(args, model_directory())
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
