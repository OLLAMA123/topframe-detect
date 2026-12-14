# Top Frame Detect 0.3

The detector is now one native Rust binary. It gives the same verdicts as 0.2 while starting faster and using about 30 % less memory. The browser extension now marks AI content directly on the page.

**On the page**
- AI-flagged images get a thin red outline. AI-flagged passages get a light red wavy underline, or a soft highlight if you prefer.
- Hover a marked image or passage to see the verdict, score and evidence.
- The toolbar badge counts the marks on the current tab.
- Right-click an image or a selection to scan it. Alt+Shift+T pauses or resumes automatic scans.
- **Watch every site** is a single switch, or keep watching site by site.

**Lighter**
- No Python runtime. The 0.2 packaged worker needed 688 MiB on the text benchmark. The 0.3 binary needs 467 MiB, and its first scan is 40 % faster. See the [benchmark](https://github.com/OLLAMA123/topframe-detect/blob/main/docs/benchmark-0.3.md).
- A new Workbench with the same Scan, Activity, Sources and Settings pages uses 0 % CPU when idle.
- Downloads are smaller: the macOS app shrinks from 336 MB to 261 MB.

**Install**
- **macOS Apple Silicon.** Extract the ZIP and open the app. The build is ad-hoc signed, so macOS may require Open Anyway on first launch.
- **Windows x64.** Extract the ZIP and open `topframe-detect.exe`. The executable is unsigned.
- **Linux x64.** Extract the archive and run `./topframe-detect`. Built on Ubuntu 22.04.

The browser connector moved to Chrome 105 or later. To update it, reload the unpacked extension. AVIF images are now checked for provenance only: convert them to PNG or JPEG for a pixel scan.
