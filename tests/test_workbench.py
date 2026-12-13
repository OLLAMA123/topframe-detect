import csv
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile

from PIL import Image, PngImagePlugin
from pypdf import PdfWriter

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "engine"))
from detect import Detector, reply
from formats import extract
from options import Options
from workspace import PREFERENCES, eligible, export, folder_files, group_files, snapshot


def zip_bytes(files):
    blob = io.BytesIO()
    with ZipFile(blob, "w") as archive:
        for member, contents in files.items():
            archive.writestr(member, contents)
    return blob.getvalue()


class WorkbenchTests(unittest.TestCase):
    def test_profile_and_bounds(self):
        self.assertEqual(Options.parse({"profile": "quick"}).max_passages, 1)
        self.assertEqual(Options.parse({"profile": "detailed"}).image_views, "double")
        self.assertEqual(Options.parse({"threads": 500}).threads, 2)
        self.assertEqual(Options.parse({"text_threshold": .94}).text_threshold, .94)
        self.assertEqual(Options.parse({"text_threshold": float("inf")}).text_threshold, .8)
        self.assertEqual(Options.parse({"cache_entries": 0}).cache_entries, 0)

    def test_text_formats_strip_non_prose(self):
        self.assertEqual(extract("BOM test".encode("utf-16"), ".txt")[0], "BOM test")
        data = b"<p>Hello</p><script>keep out</script><p>world</p>"
        self.assertEqual(extract(data, ".html")[0].split(), ["Hello", "world"])
        cues = b"WEBVTT\n\n1\n00:00:01.000 --> 00:00:02.000\n<i>Hello there.</i>"
        self.assertEqual(extract(cues, ".vtt")[0].split(), ["Hello", "there."])
        markdown = b"[This one](https://example.com)\n```js\nconst secret = true;\n```"
        self.assertEqual(extract(markdown, ".md")[0].split(), ["This", "one"])

    def test_word_and_ebook_extract_in_order(self):
        word = zip_bytes({"word/document.xml": "<w:document xmlns:w='word'><w:p><w:t>Hello Word.</w:t></w:p></w:document>"})
        self.assertEqual(extract(word, ".docx")[0], "Hello Word.")
        epub = zip_bytes({
            "META-INF/container.xml": '<container><rootfiles><rootfile full-path="OPS/book.opf"/></rootfiles></container>',
            "OPS/book.opf": '<package><manifest><item id="a" href="a.html"/><item id="b" href="b.html"/></manifest><spine><itemref idref="b"/><itemref idref="a"/></spine></package>',
            "OPS/a.html": "<p>Second</p>", "OPS/b.html": "<p>First</p>",
        })
        self.assertEqual(extract(epub, ".epub")[0].split(), ["First", "Second"])

    def test_exports_redact_time_and_spreadsheet_formula_filename(self):
        with tempfile.TemporaryDirectory() as directory:
            destination = Path(directory) / "result.csv"
            export(destination, [{"at": "2026-12-12T00:00:00Z", "name": "=SUM(A1:A4)", "score": .75}], timestamps=False)
            with destination.open(encoding="utf-8") as source:
                row = next(csv.DictReader(source))
            self.assertNotIn("at", row)
            self.assertEqual(row["name"], "'=SUM(A1:A4)")

    def test_folder_discovery_filter_and_modality_grouping(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            nested = root / "inner"
            nested.mkdir()
            for item in [root / "a.png", root / "b.txt", root / "debug.log", nested / "c.pdf"]:
                item.write_text("file")
            prefs = {**PREFERENCES, "ignore_patterns": "*.log"}
            self.assertEqual([x.name for x in folder_files(root, prefs)], ["a.png", "b.txt"])
            self.assertEqual([x.name for x in group_files(folder_files(root, prefs, recursive=True))], ["b.txt", "c.pdf", "a.png"])
            self.assertFalse(eligible(".private.txt", prefs))
            self.assertEqual(len(snapshot([root], {**prefs, "watch_text": False})), 1)

    def test_cache_never_combines_different_profiles(self):
        detector = Detector(Path("."))
        request = {"kind": "text", "data": "short text"}
        self.assertNotIn("cached", reply(detector, request))
        self.assertTrue(reply(detector, request)["cached"])
        self.assertNotIn("cached", reply(detector, {**request, "options": {"profile": "quick"}}))
        self.assertNotIn("cached", reply(detector, {**request, "options": {"cache_entries": 0}}))
        self.assertFalse(detector.cache)

    def test_cli_ndjson(self):
        with tempfile.TemporaryDirectory() as directory:
            doc = Path(directory) / "item.txt"
            doc.write_text("short")
            proc = subprocess.run([sys.executable, str(ROOT / "engine/detect.py"), str(doc), "--ndjson", "--summary"],
                                  text=True, capture_output=True, check=True)
            self.assertEqual(json.loads(proc.stdout)["verdict"], "uncertain")
            self.assertEqual(json.loads(proc.stderr), {"uncertain": 1})

    def test_provenance_only_reads_metadata_even_on_small_image(self):
        with tempfile.TemporaryDirectory() as directory:
            filename = Path(directory) / "tiny.png"
            info = PngImagePlugin.PngInfo()
            info.add_text("parameters", "test provenance marker")
            Image.new("RGB", (24, 24), "red").save(filename, pnginfo=info)
            result = reply(Detector(Path(directory)), {"kind": "file", "data": str(filename),
                           "options": {"profile": "provenance"}})
            self.assertIn("Unsigned generator metadata in PNG.", result["evidence"])
            self.assertIsNone(result["score"])

    def test_document_validation_has_actionable_results(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "locked.pdf"
            pdf = PdfWriter()
            pdf.add_blank_page(width=100, height=100)
            pdf.encrypt("password")
            pdf.write(path)
            scan = Detector(Path(directory))
            res = reply(scan, {"kind": "file", "data": str(path)})
            self.assertIn("unlocked copy", res["error"])
            too_long = reply(scan, {"kind": "text", "data": "x" * 24_001})
            self.assertIn("24,000", too_long["error"])

    def test_provenance_only_skips_text_model(self):
        detector = Detector(Path("."))
        answer = reply(detector, {"kind": "text", "data": "Test", "options": {"profile": "provenance"}})
        self.assertEqual(answer["verdict"], "uncertain")
        self.assertIsNone(detector.session)


if __name__ == "__main__":
    unittest.main()
