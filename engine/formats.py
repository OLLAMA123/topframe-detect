"""Bounded local document import. Archives are read in memory without extraction."""
from html.parser import HTMLParser
import io
from pathlib import PurePosixPath
import re
from zipfile import ZipFile
from xml.etree.ElementTree import fromstring

TEXT_SUFFIXES = {".txt", ".md", ".log", ".srt", ".vtt", ".html", ".htm", ".docx", ".epub", ".pdf"}
IMAGE_SUFFIXES = {".jpg", ".jpeg", ".png", ".webp", ".tif", ".tiff", ".bmp", ".avif", ".gif"}
MAX_DOCUMENT = 12 * 1024 * 1024
MAX_EXTRACTED = 24_000
TAG_FIELDS = {"a", "article", "br", "div", "h1", "h2", "h3", "h4", "li", "p", "section", "td", "tr"}
EXCLUDED = {"script", "style", "noscript", "svg", "head", "template"}


class DocumentError(ValueError):
    """A user-actionable document property, without parser internals."""


class HTMLText(HTMLParser):
    def __init__(self):
        super().__init__(convert_charrefs=True)
        self.parts = []
        self.hidden = []
        self.length = 0

    def handle_starttag(self, tag, attrs):
        if tag in EXCLUDED:
            self.hidden.append(tag)
        if tag in TAG_FIELDS and not self.hidden:
            self.handle_data("\n")

    def handle_endtag(self, tag):
        if self.hidden and self.hidden[-1] == tag:
            self.hidden.pop()
        if tag in TAG_FIELDS and not self.hidden:
            self.handle_data("\n")

    def handle_data(self, data):
        if not self.hidden and self.length < MAX_EXTRACTED * 2:
            part = data[:MAX_EXTRACTED * 2 - self.length]
            self.parts.append(part)
            self.length += len(part)


def decode_text(data):
    if data.startswith((b"\xff\xfe", b"\xfe\xff")):
        return data.decode("utf-16")
    return data.decode("utf-8-sig")


def html_text(data):
    parser = HTMLText()
    parser.feed(decode_text(data))
    parser.close()
    return "".join(parser.parts)


def zip_read(zipped, name):
    info = zipped.getinfo(name)
    if info.file_size > 2_000_000:
        raise ValueError("A document member exceeds the extraction limit.")
    with zipped.open(info) as source:
        return source.read(2_000_001)


def epub_text(zipped):
    package = fromstring(zip_read(zipped, "META-INF/container.xml"))
    item = package.find(".//{*}rootfile")
    if item is None or not item.get("full-path"):
        raise ValueError("EPUB reading order is unavailable.")
    base = PurePosixPath(item.attrib["full-path"])
    spine = fromstring(zip_read(zipped, str(base)))
    entries = {node.get("id"): node.get("href", "").split("#")[0] for node in spine.findall(".//{*}manifest/{*}item")}
    parts = []
    length = 0
    for node in spine.findall(".//{*}spine/{*}itemref")[:24]:
        href = entries.get(node.get("idref"))
        if not href:
            continue
        chapter = html_text(zip_read(zipped, str(base.parent / href)))
        parts.append(chapter)
        length += len(chapter)
        if length >= MAX_EXTRACTED:
            break
    return "\n".join(parts)


def extract(data, suffix):
    """Return extracted text and whether the bounded document sample was truncated."""
    if suffix in {".docx", ".epub"}:
        with ZipFile(io.BytesIO(data)) as zipped:
            if suffix == ".docx":
                root = fromstring(zip_read(zipped, "word/document.xml"))
                paragraphs = ("".join(x.text or "" for x in p.findall(".//{*}t")) for p in root.findall(".//{*}p"))
                text = "\n".join(paragraphs)
            else:
                text = epub_text(zipped)
    elif suffix == ".pdf":
        from pypdf import PdfReader
        from pypdf.errors import PyPdfError
        try:
            reader = PdfReader(io.BytesIO(data), strict=False)
            if reader.is_encrypted:
                raise DocumentError("Encrypted PDFs require an unlocked copy.")
            parts = []
            length = 0
            for page in reader.pages[:16]:
                part = (page.extract_text() or "")[:MAX_EXTRACTED + 1]
                parts.append(part)
                length += len(part)
                if length > MAX_EXTRACTED:
                    break
            text = "\n".join(parts)
        except PyPdfError as error:
            raise ValueError("This PDF could not be read.") from error
        if not text.strip():
            raise DocumentError("This PDF has no extractable text. Use a text-layer PDF.")
        return text[:MAX_EXTRACTED], len(text) > MAX_EXTRACTED or len(reader.pages) > 16
    elif suffix in {".html", ".htm"}:
        text = html_text(data)
    else:
        text = decode_text(data)
        if suffix in {".vtt", ".srt"}:
            text = "\n".join(line for line in text.splitlines() if "-->" not in line and not line.strip().isdigit()
                             and not line.startswith(("WEBVTT", "NOTE ", "STYLE", "REGION")))
            text = re.sub(r"</?(?:c|v|b|i|u|lang)(?:[ .][^>]*)?>", "", text)
        elif suffix == ".md":
            text = re.sub(r"`{3,}[^\n]*\n.*?\n`{3,}", "\n", text, flags=re.S)
            text = re.sub(r"!?(\[([^]\n]+)\])\([^)\n]+\)", r"\2", text)
    return text[:MAX_EXTRACTED], len(text) > MAX_EXTRACTED
