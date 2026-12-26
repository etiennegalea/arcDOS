"""Detect animal regions using the pinned OpenCV Zoo NanoDet model."""

import base64
from io import BytesIO

from .image_embeddings import load_image


MODEL_FILE = "object_detection_nanodet_2022nov.onnx"
MODEL_VERSION = "animals-nanodet-regions-v2"
MAX_PETS = 8
INPUT_SIZE = 416
STRIDES = (8, 16, 32)
ANIMAL_TYPES = {
    14: "bird", 15: "cat", 16: "dog", 17: "horse", 18: "sheep",
    19: "cow", 20: "elephant", 21: "bear", 22: "zebra", 23: "giraffe",
}


class AnimalDetector:
    def __init__(self, path):
        import cv2
        import numpy as np

        self.cv = cv2
        self.np = np
        self.net = cv2.dnn.readNetFromONNX(str(path))
        self.outputs = self.net.getUnconnectedOutLayersNames()
        self.mean = np.array([103.53, 116.28, 123.675], dtype=np.float32)
        self.std = np.array([57.375, 57.12, 58.395], dtype=np.float32)
        self.detect_pixels(np.zeros((INPUT_SIZE, INPUT_SIZE, 3), dtype=np.uint8))

    def detect(self, data, limit, embed=None):
        image = load_image(data, INPUT_SIZE, square=False)
        width, height = image.size
        pixels = self.np.zeros((INPUT_SIZE, INPUT_SIZE, 3), dtype=self.np.uint8)
        x, y = (INPUT_SIZE - width) // 2, (INPUT_SIZE - height) // 2
        pixels[y:y + height, x:x + width] = self.np.asarray(image)
        regions = self.detect_pixels(pixels)
        detections = []
        for (left, top, right, bottom), kind in regions:
            if len(detections) >= limit:
                break
            left, right = max(0, left - x), min(width, right - x)
            top, bottom = max(0, top - y), min(height, bottom - y)
            if right - left < 8 or bottom - top < 8:
                continue
            crop = image.crop((left, top, right, bottom))
            encoded = BytesIO()
            crop.save(encoded, "JPEG", quality=90)
            vector = embed(encoded.getvalue())[0] if embed is not None else []
            crop.thumbnail((96, 96))
            thumbnail = BytesIO()
            crop.save(thumbnail, "JPEG", quality=80)
            detections.append({
                "bounds": [left / width, top / height, right / width, bottom / height],
                "animal_type": kind, "vector": vector,
                "thumbnail": base64.b64encode(thumbnail.getvalue()).decode("ascii"),
            })
        return {kind for _, kind in regions}, detections

    def detect_pixels(self, rgb):
        normalized = (rgb.astype(self.np.float32) - self.mean) / self.std
        self.net.setInput(self.cv.dnn.blobFromImage(normalized))
        candidates = animal_regions(self.np, self.net.forward(self.outputs))
        if not candidates:
            return []
        boxes, scores, kinds = zip(*candidates)
        indices = self.cv.dnn.NMSBoxes(list(boxes), list(scores), 0.44, 0.55)
        regions = []
        for index in indices:
            left, top, width, height = boxes[index]
            regions.append(((left, top, left + width, top + height), kinds[index]))
        return regions


def animal_regions(np, outputs):
    # The export predicts four distributions over eight distances, in stride units.
    heads = {output.shape[-1]: {} for output in outputs}
    for output in outputs:
        channels = output.shape[-1]
        rows = output.reshape(-1, channels)
        heads[channels][len(rows)] = rows
    result = []
    for stride in STRIDES:
        grid = INPUT_SIZE // stride
        scores = heads.get(80, {}).get(grid * grid)
        box_logits = heads.get(32, {}).get(grid * grid)
        if scores is None or box_logits is None:
            raise ValueError("unexpected NanoDet detector outputs")
        classes = scores.argmax(axis=1)
        confidence = scores.max(axis=1)
        for index in np.flatnonzero(confidence >= 0.45):
            kind = ANIMAL_TYPES.get(classes[index])
            if kind is None:
                continue
            logits = box_logits[index].reshape(4, 8)
            weights = np.exp(logits - logits.max(axis=1, keepdims=True))
            distances = ((weights @ np.arange(8)) / weights.sum(axis=1)) * stride
            row, column = divmod(int(index), grid)
            cx, cy = (column + 0.5) * stride - 0.5, (row + 0.5) * stride - 0.5
            left, top, right, bottom = np.clip(
                [cx - distances[0], cy - distances[1], cx + distances[2], cy + distances[3]],
                0, INPUT_SIZE,
            ).round().astype(int).tolist()
            if left < right and top < bottom:
                result.append(((left, top, right - left, bottom - top), float(confidence[index]), kind))
    return result
