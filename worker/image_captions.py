"""Local Florence-2 captioning using the pinned CPU ONNX export."""

import re
from pathlib import Path

from .image_embeddings import load_image

MODEL_ID = "florence-2-base-ft@c08885ed6e828ef96fa098377b8e028a166e6c4f:captions-q8-v1"
IMAGE_SIZE = 768
DETAILED_PROMPT = "Describe with a paragraph what is shown in the image."
REGION_PROMPT = "Locate the objects in the image, with their descriptions."
REGION = re.compile(r"([^<>]+?)\s*(?:<loc_\d+>\s*){4}")
PANTS_ALIAS = re.compile(r"\b(?:jeans|trousers)\b", re.IGNORECASE)


def searchable_description(caption: str, regions: str) -> str:
    parts = [" ".join(caption.split())]
    parts.extend(" ".join(match.group(1).split()) for match in REGION.finditer(regions))
    description = ". ".join(dict.fromkeys(part.rstrip(".") for part in parts if part))
    alias = "pants. " if PANTS_ALIAS.search(description) else ""
    return (alias + description).encode("utf-8")[:4096].decode("utf-8", errors="ignore")


class FlorenceCaptioner:
    model = MODEL_ID

    def __init__(self, path: Path, threads: int):
        import numpy as np
        import onnxruntime as ort
        from tokenizers import Tokenizer

        self.np = np
        self.mean = np.asarray([0.485, 0.456, 0.406], dtype=np.float32)
        self.std = np.asarray([0.229, 0.224, 0.225], dtype=np.float32)
        self.tokenizer = Tokenizer.from_file(str(path / "tokenizer.json"))
        self.bos = self.tokenizer.token_to_id("<s>")
        self.eos = self.tokenizer.token_to_id("</s>")
        if self.bos != 0 or self.eos != 2:
            raise ValueError("unexpected Florence-2 tokenizer")

        options = ort.SessionOptions()
        options.intra_op_num_threads = threads
        options.add_session_config_entry("session.intra_op.allow_spinning", "0")

        def session(name):
            return ort.InferenceSession(
                str(path / "onnx" / f"{name}_quantized.onnx"),
                sess_options=options, providers=["CPUExecutionProvider"],
            )

        self.vision = session("vision_encoder")
        self.tokens = session("embed_tokens")
        self.encoder = session("encoder_model")
        self.decoder = session("decoder_model_merged")
        self.empty_cache = {
            entry.name: np.zeros((1, entry.shape[1], 0, entry.shape[3]), dtype=np.float32)
            for entry in self.decoder.get_inputs() if entry.name.startswith("past_key_values.")
        }
        self.cache_outputs = ["logits"] + [
            "present." + key.removeprefix("past_key_values.") for key in self.empty_cache
        ]

    def caption(self, data: bytes | bytearray) -> str:
        image = load_image(data, IMAGE_SIZE, stretch=True)
        pixels = self.np.asarray(image, dtype=self.np.float32) / 255.0
        pixels = ((pixels - self.mean) / self.std).transpose(2, 0, 1)[None, ...]
        (visual,) = self.vision.run(["image_features"], {"pixel_values": pixels})
        detail = self._generate(visual, DETAILED_PROMPT, 96)
        regions = self._generate(visual, REGION_PROMPT, 144)
        return searchable_description(
            self.tokenizer.decode(detail), self.tokenizer.decode(regions, skip_special_tokens=False)
            .replace("<s>", "").replace("</s>", ""),
        )

    def _embed(self, tokens):
        (embeddings,) = self.tokens.run(
            ["inputs_embeds"], {"input_ids": self.np.asarray([tokens], dtype=self.np.int64)}
        )
        return embeddings

    def _generate(self, visual, prompt, limit):
        source = self.np.concatenate((visual, self._embed(self.tokenizer.encode(prompt).ids)), axis=1)
        mask = self.np.ones(source.shape[:2], dtype=self.np.int64)
        (encoded,) = self.encoder.run(
            ["last_hidden_state"], {"inputs_embeds": source, "attention_mask": mask}
        )
        cache = self.empty_cache.copy()
        token = self.eos
        output = []
        for step in range(limit):
            logits, *present = self.decoder.run(self.cache_outputs, {
                "inputs_embeds": self._embed([token]),
                "encoder_attention_mask": mask,
                "encoder_hidden_states": encoded,
                "use_cache_branch": self.np.asarray([step != 0]),
                **cache,
            })
            for key, value in zip(cache, present):
                # The cached branch returns only decoder keys on subsequent steps.
                if value.size:
                    cache[key] = value
            scores = logits[0, -1]
            if len(output) >= 2:
                # Match the checkpoint's no-repeat-trigram setting.
                for index in range(len(output) - 2):
                    if output[index:index + 2] == output[-2:]:
                        scores[output[index + 2]] = -self.np.inf
            token = self.bos if step == 0 else int(scores.argmax())
            if token == self.eos:
                break
            output.append(token)
        return output
