"""CLIP text and vision encoders, sharing one projected embedding space."""

from io import BytesIO
from pathlib import Path


class UnsupportedImage(ValueError):
    pass


class ImageLimitExceeded(UnsupportedImage):
    pass


def session_options(ort, threads):
    options = ort.SessionOptions()
    options.intra_op_num_threads = threads
    options.add_session_config_entry("session.intra_op.allow_spinning", "0")
    return options


class ClipVisionEmbedder:
    dimensions = 512
    image_size = 224

    def __init__(self, path: Path, threads: int):
        import numpy as np
        import onnxruntime as ort

        self.np = np
        self.mean = np.asarray([0.48145466, 0.4578275, 0.40821073], dtype=np.float32)
        self.std = np.asarray([0.26862954, 0.26130258, 0.27577711], dtype=np.float32)
        self.vision = ort.InferenceSession(
            str(path / "onnx/vision_model_quantized.onnx"),
            sess_options=session_options(ort, threads), providers=["CPUExecutionProvider"],
        )
        self._embed_pixels(np.zeros((1, 3, self.image_size, self.image_size), dtype=np.float32))

    def embed_image(self, data: bytes | bytearray) -> list[list[float]]:
        image = load_image(data, self.image_size)
        pixels = self.np.asarray(image, dtype=self.np.float32) / 255.0
        pixels = ((pixels - self.mean) / self.std).transpose(2, 0, 1)
        return self._embed_pixels(pixels[None, ...])

    def _embed_pixels(self, pixels) -> list[list[float]]:
        (vectors,) = self.vision.run(["image_embeds"], {"pixel_values": pixels})
        return self._normalized(vectors, 1)

    def _normalized(self, vectors, count: int) -> list[list[float]]:
        if vectors.shape != (count, self.dimensions):
            raise ValueError("unexpected CLIP output shape")
        norms = self.np.linalg.norm(vectors, axis=1, keepdims=True)
        if not self.np.isfinite(norms).all() or (norms == 0).any():
            raise ValueError("invalid CLIP output")
        return (vectors / norms).tolist()


class ClipEmbedder(ClipVisionEmbedder):
    def __init__(self, path: Path, threads: int):
        import onnxruntime as ort
        from tokenizers import Tokenizer

        super().__init__(path, threads)
        self.tokenizer = Tokenizer.from_file(str(path / "tokenizer.json"))
        pad_id = self.tokenizer.token_to_id("<|endoftext|>")
        if pad_id is None:
            raise ValueError("expected a CLIP tokenizer")
        self.tokenizer.enable_truncation(max_length=77)
        self.tokenizer.enable_padding(pad_id=pad_id, pad_token="<|endoftext|>")
        self.text = ort.InferenceSession(
            str(path / "onnx/text_model_quantized.onnx"),
            sess_options=session_options(ort, threads), providers=["CPUExecutionProvider"],
        )
        self.text_inputs = {item.name for item in self.text.get_inputs()}
        if self.text_inputs not in ({"input_ids"}, {"input_ids", "attention_mask"}):
            raise ValueError("unexpected CLIP text inputs")
        self.embed(["a photo of an orchard"])

    def embed(self, texts: list[str]) -> list[list[float]]:
        encoded = self.tokenizer.encode_batch(texts)
        inputs = {"input_ids": self.np.array([item.ids for item in encoded], dtype=self.np.int64)}
        if "attention_mask" in self.text_inputs:
            inputs["attention_mask"] = self.np.array(
                [item.attention_mask for item in encoded], dtype=self.np.int64
            )
        (vectors,) = self.text.run(["text_embeds"], inputs)
        return self._normalized(vectors, len(texts))


def load_image(data: bytes | bytearray, size: int, *, square: bool = True, stretch: bool = False):
    from PIL import Image, ImageOps

    formats = ["JPEG", "PNG", "WEBP", "GIF", "BMP", "TIFF", "AVIF"]
    try:
        with Image.open(BytesIO(data), formats=formats) as source:
            if source.width * source.height > 16_000_000:
                raise ImageLimitExceeded("image exceeds the pixel limit")
            rgb = ImageOps.exif_transpose(source).convert("RGB")
            if stretch:
                return rgb.resize((size, size), Image.Resampling.BICUBIC)
            if square:
                return ImageOps.fit(rgb, (size, size), method=Image.Resampling.BICUBIC)
            rgb.thumbnail((size, size), resample=Image.Resampling.BICUBIC)
            return rgb
    except Image.DecompressionBombError as error:
        raise ImageLimitExceeded("image exceeds the pixel limit") from error
    except ImageLimitExceeded:
        raise
    except (OSError, ValueError, SyntaxError, EOFError, OverflowError) as error:
        raise UnsupportedImage("unsupported or invalid raster image") from error
