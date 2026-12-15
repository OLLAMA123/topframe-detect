# Top Frame Detect

A local detector for AI-generated text and images, written in Rust. The macOS menu bar app, the Windows and Linux Workbench, and the browser extension share one offline classifier. In the browser, AI images get a thin red outline and AI passages a light red underline. The graphite interface follows [Top Frame](https://github.com/OLLAMA123/top-frame).

[Download the latest release](https://github.com/OLLAMA123/topframe-detect/releases/latest) · [0.3 release notes](docs/release-0.3.0.md) · [Accuracy and performance](docs/benchmark-0.3.md)

## Install

| Platform | Package | Start |
| --- | --- | --- |
| macOS 14+ on Apple Silicon | macOS ARM64 ZIP | Extract and open **Top Frame Detect.app**. The ad-hoc signed app may need **Privacy & Security → Open Anyway**. |
| Windows x64 | Windows x64 ZIP | Extract and open `topframe-detect.exe`. The package is unsigned. |
| Linux x64 | Linux x64 tar.gz | Extract and run `./topframe-detect`. Built on Ubuntu 22.04. Requires a graphical session and standard X11/XWayland desktop libraries. |

Keep the extracted files together. From 0.3.1 the app updates itself from GitHub releases once a day, verifying each download's SHA-256 checksum. Turn this off in Workbench → Settings, or run `topframe-detect --update` to check by hand. The download includes pinned, verified ONNX models and Microsoft's ONNX Runtime library.

## Scan and review

- Paste English prose, choose a set of files, or scan a folder. The Workbench supports batch progress, cancellation, file history, CSV/JSON reports, and advanced settings. On Mac, choose **Open Workbench** from the menu bar or Sources.
- Choose **Quick** for one text passage and one image view, **Balanced** for adaptive sampling, **Detailed** for more passages and a second image view, **Cautious** for stricter flagging, or **Provenance only** to inspect image metadata and credentials.
- Scan JPEG, PNG, WebP, TIFF, BMP, and GIF. AVIF files get provenance checks only. Scan plain text, Markdown, logs, HTML, SRT/VTT captions, PDF text layers, DOCX, and EPUB. Text extraction has bounded file and content limits. Scanned PDFs need a text layer.
- Enable clipboard text or watched folders in Sources. The Mac menu bar keeps running when its dashboard closes. Minimize the portable Workbench to keep its watches active.
- For Chrome, Chromium, Edge, or Brave, use **Sources → Install Connector** in the Workbench. Open the browser extensions manager, enable Developer mode, and load the shown unpacked extension folder. Enable **Watch this site** or **Watch every site** in the popup. Watched pages get a red outline on AI images and a light wavy underline under AI passages (or a soft highlight, in settings). Hover a mark to see its score. The toolbar badge counts marks. Right-click an image or selection to scan it, and press Alt+Shift+T to pause. Requires Chrome 105 or later.

## Coverage and privacy

Inference runs on this device. The desktop app's only network request is the daily update check to github.com. The extension may refetch visible image URLs from their existing host. It scores passages of at least 75 words near the viewport. Images on other hosts need **Watch every site** unless those hosts allow cross-origin reads. Frames and internal pages are not scanned. Automated scan sources start off. Workbench watches check direct folder children and cap each directory pass. Clipboard auto-scan on the portable Workbench handles readable text.

History is session-only by default. Saving local history and retaining filenames are distinct opt-ins. Results are estimates. Low signal indicates the model found little AI evidence. Paraphrasing, mixed authorship, compression, and unseen generators can change scores.

## Build

Requires a stable Rust toolchain (1.88+) and Python 3 (standard library only) to fetch models. The Mac build also needs Xcode command-line tools.

```sh
cargo test
# macOS
./scripts/build_app.sh
# Windows or Linux
python scripts/build_portable.py
```

Both build paths fetch and verify pinned models and the ONNX Runtime library, then test the packaged binary. The GitHub workflow packages all three platforms in parallel. Tag builds publish only after every native package passes.

## CLI

Use `./topframe-detect` on Linux, `topframe-detect.exe` on Windows, or `Top Frame Detect.app/Contents/Resources/worker/detector` on Mac. With no arguments it opens the Workbench.

```sh
topframe-detect photo.jpg
topframe-detect --folder ./documents --recursive --profile quick --ndjson --summary
topframe-detect --verify-models
```

See [third-party licenses](THIRD_PARTY.md) and [0.1 measurements](docs/benchmark.md) for provenance and historical data.
