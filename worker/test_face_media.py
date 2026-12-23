import io
import base64
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
from unittest.mock import Mock
import zipfile

from PIL import Image
from pypdf import PdfReader, PdfWriter

from .face_media import decode, embed_media, file_limit, run_frames
from .image_embeddings import UnsupportedImage
from .face_embeddings import FaceEmbedder


def picture():
    output = io.BytesIO()
    Image.new("RGB", (64, 64), "orange").save(output, "PNG")
    return output.getvalue()


def office(kind="docx"):
    required, prefix = {
        "docx": ("word/document.xml", "word/media/"),
        "xlsx": ("xl/workbook.xml", "xl/media/"),
        "pptx": ("ppt/presentation.xml", "ppt/media/"),
        "odt": ("mimetype", "Pictures/"),
    }[kind]
    output = io.BytesIO()
    with zipfile.ZipFile(output, "w") as archive:
        archive.writestr(required, "synthetic document")
        archive.writestr(prefix + "photo.png", picture())
    return output.getvalue()


class FaceMediaTest(unittest.TestCase):
    def test_decodes_heic_and_heif_inputs_to_an_inference_frame(self):
        from pillow_heif import from_pillow

        encoded = io.BytesIO()
        from_pillow(Image.new("RGB", (96, 64), "orange")).save(encoded)
        for kind in ("heic", "heif"):
            with self.subTest(kind=kind):
                [(image, label)] = run_frames(encoded.getvalue(), kind)
                self.assertEqual(label, "")
                with Image.open(io.BytesIO(image)) as decoded:
                    self.assertEqual(decoded.format, "JPEG")
                    self.assertEqual(decoded.size, (96, 64))

    def test_face_encoder_returns_a_small_jpeg_crop_without_model_artifacts(self):
        import numpy as np

        encoder = FaceEmbedder.__new__(FaceEmbedder)
        encoder.np = np
        encoder.cv = Mock()
        encoder.cv.cvtColor.side_effect = lambda pixels, _kind: pixels
        encoder.detector = Mock()
        encoder.detector.detect.return_value = (None, np.asarray([[8., 8., 32., 32.]]))
        encoder.recognizer = Mock()
        encoder.recognizer.feature.return_value = np.asarray([1.] + [0.] * 127)
        faces = encoder.embed_faces(picture())
        self.assertEqual(len(faces), 1)
        crop = base64.b64decode(faces[0]["thumbnail"], validate=True)
        self.assertLessEqual(len(crop), 16 * 1024)
        with Image.open(io.BytesIO(crop)) as decoded:
            self.assertEqual(decoded.format, "JPEG")
            self.assertEqual(decoded.size, (32, 32))

    def test_file_limit_defaults_to_100_decimal_mb_and_validates_overrides(self):
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(file_limit(), 100_000_000)
        for value in ("1", "12", "256"):
            with self.subTest(value=value), patch.dict(os.environ, {"ARCDOS_AI_FACE_MAX_FILE_MB": value}):
                self.assertEqual(file_limit(), int(value) * 1_000_000)
        for value in ("0", "257", "-1", "no", "1.5"):
            with self.subTest(value=value), patch.dict(os.environ, {"ARCDOS_AI_FACE_MAX_FILE_MB": value}):
                with self.assertRaises(ValueError):
                    file_limit()
        with patch.dict(os.environ, {"ARCDOS_AI_FACE_MAX_FILE_MB": "1"}):
            with self.assertRaises(UnsupportedImage):
                decode(b"x" * 1_000_000, "pdf")

    def test_extracts_office_images_in_a_child_without_models(self):
        for kind in ("docx", "xlsx", "pptx", "odt"):
            with self.subTest(kind=kind):
                frames = run_frames(office(kind), kind)
                self.assertEqual(len(frames), 1)
                image, label = frames[0]
                self.assertEqual(label, "Image 1")
                with Image.open(io.BytesIO(image)) as decoded:
                    self.assertEqual(decoded.size, (64, 64))

    def test_scans_pdf_images_and_rejects_encrypted_or_malformed_documents(self):
        pdf = io.BytesIO()
        Image.new("RGB", (64, 64), "orange").save(pdf, "PDF")
        frames = run_frames(pdf.getvalue(), "pdf")
        self.assertEqual(len(frames), 1)
        self.assertTrue(frames[0][1].startswith("Page 1"))
        writer = PdfWriter()
        writer.append(PdfReader(io.BytesIO(pdf.getvalue())))
        writer.encrypt("synthetic-password")
        encrypted = io.BytesIO()
        writer.write(encrypted)
        for content, kind in ((encrypted.getvalue(), "pdf"), (b"broken", "pdf"), (b"broken", "docx")):
            with self.subTest(kind=kind), self.assertRaises(UnsupportedImage):
                run_frames(content, kind)

    def test_samples_video_frames_and_deduplicates_repeated_faces(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "fixture.mp4"
            subprocess.run(
                ["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "color=c=orange:s=64x64:r=1",
                 "-t", "21", "-threads", "1", "-c:v", "mpeg4", str(path)], check=True,
            )
            data = path.read_bytes()
        frames = run_frames(data, "mp4")
        self.assertEqual(len(frames), 3)
        self.assertEqual([label for _, label in frames], ["Video 00:00:00", "Video 00:00:07", "Video 00:00:14"])

        class Encoder:
            def embed_faces(self, data):
                return [{"bounds": [.1, .2, .4, .6], "vector": [1.] + [0.] * 127}]

        with patch("worker.face_media.run_frames", return_value=frames):
            faces = embed_media(data, "mp4", Encoder())
        self.assertEqual(len(faces), 1)
        self.assertEqual(faces[0]["source_label"], "Video 00:00:00")

    def test_decoding_timeout_reaps_the_child_and_removes_temporary_files(self):
        with tempfile.TemporaryDirectory() as temporary, patch.dict(os.environ, {"TMPDIR": temporary}):
            # The decoder's scratch directory belongs to the parent even if the child is killed.
            with self.assertRaises(UnsupportedImage):
                run_frames(b"fixture", "pdf", timeout=.05, command=[sys.executable, "-c", "import time; time.sleep(20)"])
            self.assertEqual(list(Path(temporary).iterdir()), [])


if __name__ == "__main__":
    unittest.main()
