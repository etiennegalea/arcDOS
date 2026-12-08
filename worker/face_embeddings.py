"""Bounded YuNet detection and SFace embeddings for the private worker."""

from pathlib import Path

from .image_embeddings import load_image


class FaceEmbedder:
    dimensions = 128

    def __init__(self, path: Path, threads: int):
        import cv2
        import numpy as np

        self.cv = cv2
        self.np = np
        cv2.setNumThreads(threads)
        self.detector = cv2.FaceDetectorYN.create(
            str(path / "face_detection_yunet_2023mar.onnx"), "",
            (320, 320), 0.9, 0.3, 500,
        )
        self.recognizer = cv2.FaceRecognizerSF.create(
            str(path / "face_recognition_sface_2021dec.onnx"), "",
        )
        self.detector.detect(np.zeros((320, 320, 3), dtype=np.uint8))

    def embed_faces(self, data: bytes | bytearray) -> list[dict]:
        rgb = load_image(data, 1024, square=False)
        image = self.cv.cvtColor(self.np.asarray(rgb), self.cv.COLOR_RGB2BGR)
        width, height = rgb.size
        if min(width, height) < 28:
            return []
        self.detector.setInputSize((width, height))
        _, detected = self.detector.detect(image)
        if detected is None:
            return []
        faces = []
        for face in detected[:16]:
            x, y, w, h = face[:4]
            if min(w, h) < 28:
                continue
            bounds = self.np.clip([x / width, y / height, (x + w) / width, (y + h) / height], 0, 1)
            if bounds[2] <= bounds[0] or bounds[3] <= bounds[1]:
                continue
            aligned = self.recognizer.alignCrop(image, face)
            vector = self.recognizer.feature(aligned).reshape(-1)
            norm = self.np.linalg.norm(vector)
            if vector.size != self.dimensions or not self.np.isfinite(norm) or norm <= 0:
                raise ValueError("invalid face embedding")
            faces.append({"bounds": bounds.tolist(), "vector": (vector / norm).tolist()})
        return faces
