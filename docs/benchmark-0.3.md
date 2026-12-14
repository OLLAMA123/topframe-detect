# Top Frame Detect 0.3 evaluation

0.3 replaces the Python engine with one Rust binary. Models, thresholds and verdict rules are unchanged, so the goal was identical results with less CPU time, memory and disk. Measured on one Apple Silicon Mac against the 0.2 packaged worker, both using ONNX Runtime on the CPU.

## Results match 0.2

| Check | 0.2 (Python) | 0.3 (Rust) |
| --- | ---: | ---: |
| MAGE text rows: AI flagged | 43/45 | 43/45 |
| MAGE text rows: human flagged | 0/5 | 0/5 |
| Same verdict as 0.2, per row | — | 50/50 |
| Scored AUC | 0.996 | 0.996 |

Row IDs and scores are in [benchmark-0.3-results.json](benchmark-0.3-results.json). Mean absolute score difference against 0.2 is 0.006, from the newer ONNX Runtime build. Image preprocessing is a bit-exact port of Pillow's resampler: PNG scores match 0.2 exactly, and JPEG scores differ by up to about 0.01 because a different JPEG decoder rounds pixels slightly differently.

## Lighter

| Workload | 0.2 | 0.3 |
| --- | ---: | ---: |
| First text scan (worker start + model load) | 769 ms | 459 ms |
| Text scan, warm p95 over 50 rows | 979 ms | 786 ms |
| Peak memory, 50 text rows | 688 MiB | 467 MiB |
| Balanced mixed run (4 texts, 7 photos) | 4.44 s, 593 MiB | 3.84 s, 430 MiB |
| Detailed mixed run | 5.74 s, 701 MiB | 4.65 s, 429 MiB |
| Installed macOS app | 336 MB | 261 MB |
| Workbench idle | Python + Tk | 0.0 % CPU, ~100 MiB |

The worker keeps one model loaded at a time, disables the ONNX Runtime memory arena and thread spinning, and exits after a few idle seconds. The browser extension now scores only passages near the viewport, batches up to 12 per request, and caches each passage and image URL, so scrolling back costs nothing.

Rerun with `python scripts/benchmark.py ROWS.json text` (add `--worker PATH` to compare another build).
