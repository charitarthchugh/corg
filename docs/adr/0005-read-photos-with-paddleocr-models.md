# Read photos with PaddleOCR models

Receipt photos are read on the server with PaddleOCR's official PP-OCRv6 models, run through ONNX Runtime using the `ort` crate directly. This keeps receipts private and needs no Python. We rejected Tesseract, which struggles with creased and faded receipts, and `ocrs`, which describes itself as an early preview. We chose `ort` over `oar-ocr`, a ready-made wrapper for these models, because `ort` is much more widely used and leaves us with fewer dependencies, at the cost of writing the steps around the models ourselves.

The models are not shipped with Corg. The Owner downloads them during initial setup, or later from settings.

## Consequences

- Setup can be finished without the models. Everything except reading photos works without them.
- Corg downloads a fixed version of the models and checks each file against a known checksum before using it.
- ONNX Runtime is a native library, so it has to be included for every platform we support.
- Corg prepares images, turns detection output into text boxes, crops and straightens each line, and decodes the recognised characters. Mistakes here look like bad OCR, so this code is tested with the real models and can be compared with RapidOCR or `oar-ocr` running the same models.
- `ort` 2.0 is still a release candidate, so we pin an exact version and keep it behind a small internal interface.
- The models return text and its position. Corg still has to work out which price belongs to which item, and every photo import Needs Review.
