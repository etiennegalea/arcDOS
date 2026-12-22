"""Bounded YuNet detection and SFace embeddings for the private worker."""

from pathlib import Path
import base64
from io import BytesIO

from .image_embeddings import load_image


class FaceModelError(Exception):
    pass


def _check_model_file(path: Path) -> None:
    if not path.is_file():
        raise FaceModelError(f"model file is missing or inaccessible at {path}")
    try:
        with path.open("rb") as artifact:
            if not artifact.read(1):
                raise FaceModelError(f"model file is empty at {path}")
    except OSError as error:
        raise FaceModelError(f"cannot read model file at {path}: {error.strerror}") from error


class FaceEmbedder:
    dimensions = 128

    def __init__(self, path: Path, threads: int):
        detector_path = path / "face_detection_yunet_2023mar.onnx"
        recognizer_path = path / "face_recognition_sface_2021dec.onnx"
        _check_model_file(detector_path)
        _check_model_file(recognizer_path)

        import cv2
        import numpy as np

        self.cv = cv2
        self.np = np
        cv2.setNumThreads(threads)
        try:
            self.detector = cv2.FaceDetectorYN.create(
                str(detector_path), "", (320, 320), 0.9, 0.3, 500,
            )
            self.detector.detect(np.zeros((320, 320, 3), dtype=np.uint8))
        except cv2.error as error:
            raise FaceModelError(f"OpenCV could not load or run the detector at {detector_path}") from error
        try:
            self.recognizer = cv2.FaceRecognizerSF.create(str(recognizer_path), "")
        except cv2.error as error:
            raise FaceModelError(f"OpenCV could not load the recognizer at {recognizer_path}") from error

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
            crop = rgb.crop((int(bounds[0] * width), int(bounds[1] * height), int(bounds[2] * width), int(bounds[3] * height)))
            crop.thumbnail((96, 96))
            thumbnail = BytesIO()
            crop.save(thumbnail, "JPEG", quality=80)
            faces.append({"bounds": bounds.tolist(), "vector": (vector / norm).tolist(),
                          "thumbnail": base64.b64encode(thumbnail.getvalue()).decode("ascii")})
        return faces
