"""Report animal types from the pinned OpenCV Zoo NanoDet model."""

from .image_embeddings import load_image


MODEL_FILE = "object_detection_nanodet_2022nov.onnx"
MODEL_VERSION = "animals-nanodet-v1"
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
        self.detect_pixels(np.zeros((416, 416, 3), dtype=np.uint8))

    def detect(self, data):
        rgb = load_image(data, 416, square=False)
        width, height = rgb.size
        pixels = self.np.zeros((416, 416, 3), dtype=self.np.uint8)
        x, y = (416 - width) // 2, (416 - height) // 2
        pixels[y:y + height, x:x + width] = self.np.asarray(rgb)
        return self.detect_pixels(pixels)

    def detect_pixels(self, rgb):
        normalized = (rgb.astype(self.np.float32) - self.mean) / self.std
        self.net.setInput(self.cv.dnn.blobFromImage(normalized))
        outputs = self.net.forward(self.outputs)
        scores = [output.reshape(-1, 80) for output in outputs if output.shape[-1] == 80]
        if not scores:
            raise ValueError("unexpected NanoDet classifier outputs")
        # Presence needs only the confident winning class at each candidate.
        # Multiple candidates for the same animal type collapse to one label.
        return animal_types(self.np.concatenate(scores))


def animal_types(scores):
    confident = scores[scores.max(axis=1) >= 0.45]
    return {ANIMAL_TYPES[index] for index in confident.argmax(axis=1) if index in ANIMAL_TYPES}
