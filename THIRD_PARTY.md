# Third-party components

- [GPTTrace Ettin-150M v3 INT8](https://huggingface.co/nakas/gpttrace-ettin150-text-v3/tree/456c60ee2ef6736761d8eacfc9e73b004446f211), MIT. The tokenizer and detector weights come from that release. The accompanying normalization implementation is reproduced in `engine/normalize.py`. Copyright © 2026 GPTTrace. The MIT terms in LICENSE also apply to that component, with GPTTrace as copyright holder.
- [Sieve v0.14.0](https://github.com/Phineas1500/sieve-ai-image-detector/releases/tag/v0.14.0), MIT. The image model and published preprocessing parameters come from that release. Copyright © 2026 Sriram Kiron. The MIT terms in LICENSE also apply to that component, with Sriram Kiron as copyright holder. Sieve builds on [Community Forensics](https://github.com/jeongsoo-park/CommunityForensics) by Jeongsoo Park and Andrew Owens.
- [ONNX Runtime](https://github.com/microsoft/onnxruntime), [NumPy](https://numpy.org/), [Pillow](https://pillow.readthedocs.io/), [Hugging Face Tokenizers](https://github.com/huggingface/tokenizers), [C2PA Python](https://github.com/contentauth/c2pa-python), [CPython](https://www.python.org/), and [PyInstaller](https://pyinstaller.org/) are separately licensed. See the bundled runtime license notices.
- Visual design follows [Top Frame](https://github.com/OLLAMA123/top-frame). This app has an independent SwiftUI implementation.

- [C2PA Conformance Trust List](https://github.com/c2pa-org/conformance-public/blob/c68494b5954bcd19ec528d092377665ae9f62879/trust-list/C2PA-TRUST-LIST.pem), Coalition for Content Provenance and Authenticity, [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). The certificate bundle is distributed unmodified.

- [pypdf](https://github.com/py-pdf/pypdf) provides local PDF text extraction under BSD-3-Clause. The portable Workbench uses [Tcl/Tk](https://www.tcl-lang.org/) through Python tkinter.
