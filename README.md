# Top Frame Detect

A local detector for AI-generated text and images. The macOS menu bar app and portable Windows and Linux Workbench share an offline classifier. The graphite interface follows [Top Frame](https://github.com/OLLAMA123/top-frame).

[Download the latest release](https://github.com/OLLAMA123/topframe-detect/releases/latest) · [0.2 features](docs/features-0.2.md) · [Accuracy and performance](docs/benchmark-0.2.md)

## Install

| Platform | Package | Start |
| --- | --- | --- |
| macOS 14+ on Apple Silicon | macOS ARM64 ZIP | Extract and open **Top Frame Detect.app**. The ad-hoc signed app may need **Privacy & Security → Open Anyway**. |
| Windows x64 | Windows x64 ZIP | Extract and open **Start Top Frame Detect.cmd**, or start `worker/TopFrameDetect.exe` directly. The package is unsigned. |
| Linux x64 | Linux x64 tar.gz | Extract and run `./topframe-detect`. Built on Ubuntu 22.04. Requires a graphical session and standard X11/XWayland desktop libraries. |

Keep the extracted files together. The download includes pinned, verified ONNX models and the local runtime.

## Scan and review

- Paste English prose, choose a set of files, or scan a folder. The Workbench supports batch progress, cancellation, file history, CSV/JSON reports, and advanced settings. On Mac, choose **Open Workbench** from the menu bar or Sources.
- Choose **Quick** for one text passage and one image view, **Balanced** for adaptive sampling, **Detailed** for more passages and a second image view, **Cautious** for stricter flagging, or **Provenance only** to inspect image metadata and credentials.
- Scan JPEG, PNG, WebP, TIFF, BMP, AVIF, and GIF. Scan plain text, Markdown, logs, HTML, SRT/VTT captions, PDF text layers, DOCX, and EPUB. Text extraction has bounded file and content limits. Scanned PDFs need a text layer.
- Enable clipboard text or watched folders in Sources. The Mac menu bar keeps running when its dashboard closes. Minimize the portable Workbench to keep its watches active.
- For Chrome, Chromium, Edge, or Brave, use **Sources → Install Connector** in the Workbench. Open the browser extensions manager, enable Developer mode, and load the shown unpacked extension folder. Enable **Watch this site** in the popup. Settings let you cap and pause automatic checks.

## Coverage and privacy

Inference runs on this device. Chrome may refetch visible image URLs from their existing host. Some cross-origin images, frames, and internal pages are unavailable to browser scans. Automated scan sources start off. Workbench watches check direct folder children and cap each directory pass. Clipboard auto-scan on the portable Workbench handles readable text.

History is session-only by default. Saving local history and retaining filenames are distinct opt-ins. Results are estimates. Low signal indicates the model found little AI evidence. Paraphrasing, mixed authorship, compression, and unseen generators can change scores.

## Build

Requires Python 3.12 with Tk. The Mac build additionally needs Xcode command-line tools.

```sh
python -m pip install -r engine/requirements.txt pyinstaller==6.19.0
# macOS
PYTHON="$(command -v python)" ./scripts/build_app.sh
# Windows or Linux
python scripts/build_portable.py
```

Both build paths fetch and verify pinned models, then test the frozen detector. The GitHub workflow packages all three platforms in parallel. Tag builds publish only after every native package passes.

## CLI

Use `./topframe-detect` on Linux, `worker/TopFrameDetect.exe` on Windows, or the executable at `Top Frame Detect.app/Contents/Resources/worker/detector` on Mac.

```sh
topframe-detect photo.jpg
topframe-detect --folder ./documents --recursive --profile quick --ndjson --summary
topframe-detect --verify-models
```

See [third-party licenses](THIRD_PARTY.md) and [0.1 measurements](docs/benchmark.md) for provenance and historical data.
