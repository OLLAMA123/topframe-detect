# Top Frame Detect 0.2 evaluation

Measured on the same Apple Silicon Mac with the same 80 MAGE text samples and 64 OpenFake images as [0.1](benchmark.md). Models and sample labels were held fixed. Workflow latency and peak memory vary with the machine and input.

| Mode | AI text flags | False text flags | AI image flags | False image flags |
| --- | ---: | ---: | ---: | ---: |
| 0.1 | 43/45 | 1/35 | 30/32 | 0/32 |
| 0.2 Balanced | 43/45 | 1/35 | 30/32 | 0/32 |
| 0.2 Cautious text | 30/45 | 0/35 | — | — |
| 0.2 Quick image | — | — | 29/32 | 0/32 |

Cautious is a stricter policy with more abstentions. It caught fewer AI samples in this test. The sample covers selected test rows, not the general distribution of AI models or human writing. Image classifier results can change after cropping, compression, and editing.

## Mixed documents

Detailed mode identifies strong, contradictory passage scores. It marked 12/12 constructed mixed documents as mixed after detecting paragraph boundaries, versus 7/12 with the initial fixed-window implementation. The probe combined passages from the test split whose individual verdicts were already correct. Results do not estimate mixed-authorship accuracy in the wild.

## Performance

| Workload | 0.1 | 0.2 |
| --- | ---: | ---: |
| Repeated text, warm packaged worker median across 14 repeats | 113.1 ms | 0.066 ms |
| Balanced image median on 64 labeled inputs | 217 ms | 179 ms |
| Balanced image peak RSS on the same inputs | 508.6 MiB | 455.9 MiB |
| Balanced text median on 80 labeled inputs | 147 ms | 155 ms |
| Balanced text peak RSS on the same inputs | 541.8 MiB | 601.5 MiB |

Repeat timing includes local IPC and hits the new cache with unchanged options. It does not represent speed on unique inputs. Balanced image preprocessing resizes the central grid without allocating the unused borders. Text inference retains its original weights and can still require several hundred MiB while active. Profiles change sampling and the model worker can unload automatically.

Use the row IDs in [the 0.1 benchmark](benchmark-results.json) to rerun the same sample. The runner accepts `--profile balanced`, `--profile quick`, `--profile detailed`, or `--profile cautious`.
