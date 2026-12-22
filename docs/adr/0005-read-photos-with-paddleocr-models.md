# Read photos with PaddleOCR models

Receipt photos are read on the server with PaddleOCR's official PP-OCRv6 models, run through ONNX Runtime using the `oar-ocr` crate. This keeps receipts private and needs no Python. We rejected Tesseract, which struggles with creased and faded receipts, and `ocrs`, which describes itself as an early preview.

The models are not shipped with Corg. The Owner downloads them during initial setup, or later from settings.

## Consequences

- Setup can be finished without the models. Everything except reading photos works without them.
- Corg downloads a fixed version of the models and checks each file against a known checksum before using it.
- ONNX Runtime is a native library, so it has to be included for every platform we support.
- `oar-ocr` is before 1.0 and less widely used than our other main dependencies, so it stays behind a small internal interface. The fallback is to run the same models with the `ort` crate directly.
- The models return text and its position. Corg still has to work out which price belongs to which item, and every photo import Needs Review.
