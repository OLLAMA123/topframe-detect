# Top Frame Detect

A macOS menu-bar app for local AI-generated text and image detection. Built in Swift with the graphite panels, blue accent, and compact controls of [Top Frame](https://github.com/OLLAMA123/top-frame).

[Download for Apple Silicon](https://github.com/OLLAMA123/topframe-detect/releases/latest)

![Top Frame Detect dashboard showing a sample text verdict](docs/dashboard.png)

## Scan

- **Text** — paste English prose or open a UTF-8 TXT or Markdown file. Longer text gives the model more to work with.
- **Images** — drop or open a JPEG, PNG, WebP, TIFF, or BMP. The scanner checks image pixels and embedded provenance. A trusted generative claim has its own verdict.
- **Background** — enable clipboard monitoring or choose a folder in Sources. The menu-bar app keeps watching after its window closes. A new scan begins when a supported item changes.
- **Chrome** — choose **Sources → Set Up Chrome**, then load the highlighted **BrowserExtension** directory from `chrome://extensions` with Developer mode enabled. Turn on **Watch this site** in the extension popup. Scans follow visible webpage text and nearby images. Page and selection scans also run on demand.

## Install

Extract the ZIP, move **Top Frame Detect.app** to Applications, and open it. The release bundles both models and their runtime. Requires Apple Silicon and macOS 14 or later. The app is ad-hoc signed and has no Apple notarization. macOS may require **Privacy & Security → Open Anyway** after the first launch attempt.

## Coverage and privacy

- The clipboard and folder watches start off. The folder watch covers direct children and skips hidden files, placeholders, and symlinks. The clipboard watch skips entries marked private by their source app.
- Chrome accesses only allowed sites or the tab used for a manual scan. Some cross-origin CDN images, frames, and browser internal pages are inaccessible. Image scanning may refetch the original URL from its existing host. Text, image bytes, and scores are never sent to an inference service.
- Activity is session-only and stores verdicts, source kinds, and timings. If you turn on a watch, its setting is saved. Closing the dashboard releases its window while the menu-bar process remains available.
- The worker loads one model at a time, uses up to two CPU inference threads, and exits after eight idle seconds. It uses neither a GPU model process nor a local HTTP server.
- Results are estimates. Unsupported input, borderline scores, and disagreeing text passages can return **Uncertain**. **Low AI signal** means the classifier found little evidence. Files, browser pages, and the clipboard are the available sources.

See [benchmark results](docs/benchmark.md) and [model and license attribution](THIRD_PARTY.md).

## Build and test

Requires Xcode command-line tools and Python 3.12. A build fetches the pinned model assets once, verifies their SHA-256 checksums, and creates a standalone app and ZIP in `dist/`.

```sh
python3.12 -m venv .venv
.venv/bin/pip install -r engine/requirements.txt pyinstaller==6.19.0
./scripts/build_app.sh
TOPFRAME_MODELS="$PWD/models" .venv/bin/python -m unittest discover -s tests -v
```

The bundle also exposes a local CLI.

```sh
worker="dist/Top Frame Detect.app/Contents/Resources/worker/detector"
"$worker" photo.jpg
"$worker" --stdin < article.txt
```

The Chrome smoke test takes the worker and a local JPEG path. Install Playwright in a temporary test directory and set `PLAYWRIGHT_PATH` to that module. Set `CHROME_PATH` to Chrome for Testing, or use Playwright's installed Chromium.

```sh
node tests/browser_smoke.cjs "$worker" photo.jpg
```

When moving the app, rerun **Set Up Chrome** to update the local connector path. To remove Chrome integration, remove the extension and its `io.github.ollama123.topframe_detect.json` entry under the Chrome profile directory's `NativeMessagingHosts` folder.
