# Benchmark

Measured on an Apple M3 Max with macOS 27.2.1. Values come from the pinned model pipeline in this repo. These are small, source-labeled checks, with one result per file or text sample.

| Sample | AI flags | False flags | Uncertain | Score AUROC |
| --- | ---: | ---: | ---: | ---: |
| MAGE test text · 80 total | 43 of 45 | 1 of 35 | 10 | 0.989 |
| OpenFake core test images · 64 total | 30 of 32 | 0 of 32 | 8 | 0.999 |

AUROC uses samples with a numeric score. Flags count verdicts of **Likely AI-generated** or **AI declared**. **Uncertain** cases are included in the denominators. The selected text was at least 75 words and sampled across dataset sources. The model was trained on the MAGE training split. OpenFake has been used by the upstream image model authors. These checks do not establish accuracy on unseen generators, mixed authorship, paraphrases, or everyday Mac traffic.

| Workload | First scan | Warm median | Warm p95 | Worker peak RSS |
| --- | ---: | ---: | ---: | ---: |
| Text | 445 ms | 151 ms | 626 ms | 567 MiB |
| Image | 385 ms | 260 ms | 621 ms | 510 MiB |

Cold figures include model initialization within the benchmark process. The benchmark measures process-wide peak RSS, including libraries and temporary allocations. The Apple Silicon release ran at **15.2 MB physical footprint** and **0.0% CPU** in one fresh menu-only idle sample, with no worker child. Worker memory is released when its process exits. Opening the dashboard adds UI memory.

## Reproduce

The row IDs and outcomes are in [benchmark-results.json](benchmark-results.json). Get those rows from the [MAGE test split](https://huggingface.co/datasets/yaful/MAGE) and the [OpenFake core test split](https://huggingface.co/datasets/ComplexDataLab/OpenFake). Assemble a JSON array with `row_idx`, `label`, and `text` for text. For images, supply `file` as a path relative to the JSON file. Run the checked-in model installer and benchmark:

```sh
.venv/bin/python scripts/fetch_models.py
.venv/bin/python scripts/benchmark.py text.json text
.venv/bin/python scripts/benchmark.py image.json image
```
