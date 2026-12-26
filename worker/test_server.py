import http.client
import io
import json
import os
import tempfile
import threading
import unittest
from contextlib import closing, redirect_stderr, redirect_stdout
from pathlib import Path
from unittest.mock import Mock, patch

from .image_embeddings import ImageLimitExceeded, UnsupportedImage
from .image_captions import searchable_description
from .server import (
    CONNECTION_LIMIT, DEFAULT_FACE_MODEL, FACE_PIPELINE_VERSION, MAX_BATCH, MAX_BODY_BYTES, MAX_IMAGE_BYTES, WorkerServer, load_token, main,
)


TOKEN = "synthetic-worker-token-for-tests-only"
MODEL = "synthetic-model:v1"


class FakeEmbedder:
    dimensions = 2

    def __init__(self):
        self.calls = []

    def embed(self, texts):
        self.calls.append(texts)
        if texts == ["fail"]:
            raise ValueError("test failure")
        return [[1.0, 0.0] for _ in texts]

    def embed_image(self, body):
        if body != b"raster fixture":
            raise UnsupportedImage("invalid image")
        return [[0.0, 1.0]]


class WorkerTest(unittest.TestCase):
    def setUp(self):
        self.embedder = FakeEmbedder()
        self.server = WorkerServer(("127.0.0.1", 0), TOKEN, MODEL, self.embedder)
        self.addCleanup(self.server.server_close)
        thread = threading.Thread(target=self.server.serve_forever, kwargs={"poll_interval": 0.01})
        thread.start()
        self.addCleanup(thread.join)
        self.addCleanup(self.server.shutdown)

    def request(self, method, path, body=None, token=TOKEN, headers=None):
        request_headers = {"Content-Type": "application/json"}
        if token is not None:
            request_headers["Authorization"] = f"Bearer {token}"
        request_headers.update(headers or {})
        with closing(http.client.HTTPConnection("127.0.0.1", self.server.server_port, timeout=2)) as connection:
            connection.request(method, path, body=body, headers=request_headers)
            with connection.getresponse() as response:
                return response.status, json.loads(response.read())

    def embed(self, texts):
        return self.request("POST", "/v1/embed", body=json.dumps({"texts": texts}))

    def test_health_and_embedding_contract(self):
        self.assertEqual(
            self.request("GET", "/healthz"),
            (200, {"ready": True, "embedding": {"model": MODEL, "dimensions": 2}}),
        )
        self.assertEqual(
            self.embed(["hello", "ġurnata"]),
            (200, {"model": MODEL, "vectors": [[1.0, 0.0], [1.0, 0.0]]}),
        )
        self.assertEqual(self.embedder.calls, [["hello", "ġurnata"]])

    def test_authentication_precedes_inference(self):
        self.assertEqual(self.request("GET", "/healthz", token=None)[0], 401)
        self.assertEqual(
            self.request("POST", "/v1/embed", body=b'{"texts":["hi"]}', token="é")[0],
            401,
        )
        self.assertEqual(self.embedder.calls, [])

    def test_caption_endpoint_is_optional_authenticated_and_reports_model_version(self):
        path = "/v1/caption-image"
        binary = {"Content-Type": "application/octet-stream"}
        self.assertEqual(self.request("POST", path, b"photo fixture", headers=binary)[0], 404)
        captioner = Mock(model="caption:v1")
        captioner.caption.return_value = "A person wearing blue pants."
        self.server.captioner = captioner
        self.assertEqual(self.request("GET", "/healthz")[1]["image_caption_model"], "caption:v1")
        self.assertEqual(self.request("POST", path, b"photo fixture", token=None, headers=binary)[0], 401)
        with self.server.caption_inference:
            self.assertEqual(self.request("POST", path, b"photo fixture", headers=binary)[0], 429)
        self.assertEqual(self.request("POST", path, b"", headers={**binary, "Content-Length": str(MAX_IMAGE_BYTES + 1)})[0], 413)
        self.assertEqual(self.request("POST", path, b"photo fixture", headers=binary),
                         (200, {"model": "caption:v1", "caption": "A person wearing blue pants."}))
        captioner.caption.assert_called_once_with(b"photo fixture")
        for error, status in [(ImageLimitExceeded("too many pixels"), 413), (UnsupportedImage("corrupt"), 422)]:
            with self.subTest(status=status):
                captioner.caption.side_effect = error
                self.assertEqual(self.request("POST", path, b"photo fixture", headers=binary)[0], status)

    def test_caption_description_keeps_attributes_without_indexing_coordinates(self):
        labels = searchable_description(
            "A person wearing blue jeans.",
            "black glove on a hand<loc_1><loc_2><loc_3><loc_4>blue jeans<loc_5><loc_6><loc_7><loc_8>",
        )
        self.assertIn("blue jeans", labels)
        self.assertIn("pants", labels)
        self.assertIn("black glove on a hand", labels)
        self.assertNotIn("<loc_", labels)

    def test_rejects_invalid_or_oversized_requests(self):
        for texts in [[], [" "], ["\ud800"], [1], ["x"] * (MAX_BATCH + 1)]:
            with self.subTest(texts=texts):
                self.assertEqual(self.embed(texts)[0], 400)
        self.assertEqual(self.request("POST", "/v1/embed", body=b"\xff")[0], 400)
        self.assertEqual(
            self.request(
                "POST",
                "/v1/embed",
                body=b"",
                headers={"Content-Length": str(MAX_BODY_BYTES + 1)},
            )[0],
            413,
        )
        self.assertEqual(
            self.request("POST", "/v1/embed", body=b"", headers={"Transfer-Encoding": "chunked"})[0],
            400,
        )
        self.assertEqual(self.embedder.calls, [])

    def test_busy_worker_stays_healthy_and_recovers(self):
        with self.server.inference:
            self.assertEqual(self.embed(["waiting"])[0], 429)
            self.assertEqual(self.request("GET", "/healthz")[0], 200)
        self.assertEqual(self.embedder.calls, [])
        self.assertEqual(self.embed(["fail"])[0], 503)
        self.assertEqual(self.embed(["retry"])[0], 200)

    def test_connection_limit(self):
        for _ in range(CONNECTION_LIMIT):
            self.server.connections.acquire()
            self.addCleanup(self.server.connections.release)
        self.assertEqual(self.request("GET", "/healthz"), (429, {"error": "worker busy"}))

    def test_optional_image_and_query_encoders_share_the_advertised_model(self):
        path = "/v1/embed-image"
        binary = {"Content-Type": "application/octet-stream"}
        self.assertEqual(self.request("POST", path, b"raster fixture", headers=binary)[0], 404)
        self.server.image = ("pixels:v1", FakeEmbedder())
        health = self.request("GET", "/healthz")[1]
        self.assertEqual(health["image_embedding"], {"model": "pixels:v1", "dimensions": 2})
        self.assertEqual(self.request("POST", path, b"raster fixture", token=None, headers=binary)[0], 401)
        self.assertEqual(self.request("POST", path, b"raster fixture")[0], 415)
        self.assertEqual(self.request("POST", path, b"invalid raster", headers=binary)[0], 422)
        self.assertEqual(
            self.request("POST", path, b"", headers={**binary, "Content-Length": str(MAX_IMAGE_BYTES + 1)})[0],
            413,
        )
        self.assertEqual(
            self.request("POST", path, b"raster fixture", headers=binary),
            (200, {"model": "pixels:v1", "vectors": [[0.0, 1.0]]}),
        )
        self.assertEqual(
            self.request("POST", "/v1/embed-image-query", b'{"texts":["red sailboat"]}'),
            (200, {"model": "pixels:v1", "vectors": [[1.0, 0.0]]}),
        )

    def test_face_endpoint_requires_loaded_models_and_is_authenticated_and_bounded(self):
        class FakeFaces:
            dimensions = 128

            def embed_faces(self, data):
                if data != b"photo fixture":
                    raise UnsupportedImage("invalid image")
                return [{"bounds": [0.1, 0.2, 0.4, 0.6], "vector": [1.0] + [0.0] * 127}]

        path = "/v1/embed-faces"
        binary = {"Content-Type": "application/octet-stream"}
        self.assertEqual(self.request("POST", path, b"photo fixture", headers=binary)[0], 404)
        self.server.faces = ("faces:v1", FakeFaces())
        self.assertEqual(self.request("GET", "/healthz")[1]["face_embedding"], {"model": "faces:v1", "dimensions": 128})
        self.assertEqual(self.request("POST", path, b"photo fixture", token=None, headers=binary)[0], 401)
        self.assertEqual(self.request("POST", path, b"invalid raster", headers=binary)[0], 422)
        self.assertEqual(self.request("POST", path, b"", headers={**binary, "Content-Length": str(self.server.face_max_file_bytes)})[0], 413)
        with self.server.face_inference:
            self.assertEqual(self.request("POST", path, b"photo fixture", headers=binary)[0], 429)
        status, response = self.request("POST", path, b"photo fixture", headers=binary)
        self.assertEqual(status, 200)
        self.assertEqual(response["model"], "faces:v1")
        self.assertEqual(response["faces"][0]["bounds"], [0.1, 0.2, 0.4, 0.6])
        self.assertEqual(len(response["faces"][0]["vector"]), 128)
        self.assertNotIn("animal_types", response)
        self.server.animals = Mock()
        self.server.animals.detect.return_value = (
            {"dog", "cat"}, [{"animal_type": "dog", "vector": [], "bounds": [0.1, 0.1, 0.9, 0.9]}]
        )
        status, response = self.request("POST", path, b"photo fixture", headers=binary)
        self.assertEqual(status, 200)
        self.assertEqual(response["animal_types"], ["cat", "dog"])
        self.assertEqual(response["pets"][0]["animal_type"], "dog")
        self.assertEqual(response["pets"][0]["source_label"], "")
        self.server.animals.detect.assert_called_once_with(b"photo fixture", 8, None)

    def test_face_size_limit_is_exclusive_and_document_jobs_use_the_decoder(self):
        class FakeFaces:
            dimensions = 128
            def embed_faces(self, data):
                return []

        self.server.faces = ("faces:v1", FakeFaces())
        self.server.face_max_file_bytes = 12
        binary = {"Content-Type": "application/octet-stream", "x-arcdos-file-extension": "pdf"}
        with patch("worker.server.embed_media", return_value=[]) as decode:
            self.assertEqual(self.request("POST", "/v1/embed-faces", b"x" * 11, headers=binary)[0], 200)
            decode.assert_called_once()
            self.assertEqual(self.request("POST", "/v1/embed-faces", b"x" * 12, headers=binary)[0], 413)
            self.assertEqual(decode.call_count, 1)
        self.assertFalse(self.server.face_inference.locked())


class WorkerStartupTest(unittest.TestCase):
    def test_face_matching_defaults_on_and_can_be_explicitly_disabled(self):
        for enabled in (None, "true", "false"):
            with self.subTest(enabled=enabled), tempfile.TemporaryDirectory() as temporary:
                root = Path(temporary)
                env = {
                    "ARCDOS_AI_TOKEN": TOKEN,
                    "ARCDOS_AI_MODEL": MODEL,
                    "ARCDOS_AI_MODEL_PATH": str(root / "onnx/model.onnx"),
                    "ARCDOS_AI_TOKENIZER_PATH": str(root / "tokenizer.json"),
                }
                if enabled is not None:
                    env["ARCDOS_AI_FACE_MATCHING"] = enabled
                with (
                    patch.dict(os.environ, env, clear=True),
                    patch("worker.server.OnnxEmbedder", return_value=FakeEmbedder()) as text,
                    patch("worker.server.FaceEmbedder") as faces,
                    patch("worker.server.AnimalDetector") as animals,
                    patch("worker.server.ClipVisionEmbedder", side_effect=FileNotFoundError),
                    patch("worker.server.WorkerServer") as server,
                    patch("worker.server.signal.signal"),
                    redirect_stdout(io.StringIO()),
                ):
                    main()
                if enabled == "false":
                    faces.assert_not_called()
                    animals.assert_not_called()
                    expected = None
                else:
                    faces.assert_called_once_with(root / "faces", 2)
                    animals.assert_called_once_with(root / "faces/object_detection_nanodet_2022nov.onnx")
                    expected = (f"{DEFAULT_FACE_MODEL}:{FACE_PIPELINE_VERSION}:animals-nanodet-regions-v2", faces.return_value)
                server.assert_called_once_with(
                    ("127.0.0.1", 8081), TOKEN, MODEL, text.return_value, None, expected,
                    animals.return_value if expected else None,
                    captioner=None,
                    pet_encoder=None,
                )

    def test_bad_face_artifact_leaves_text_and_image_models_available(self):
        for detector, recognizer, bad_model in (
            (None, None, "face_detection_yunet_2023mar.onnx"),
            (b"detector", None, "face_recognition_sface_2021dec.onnx"),
            (b"detector", b"", "face_recognition_sface_2021dec.onnx"),
        ):
            with (
                self.subTest(detector=detector, recognizer=recognizer),
                tempfile.TemporaryDirectory() as temporary,
            ):
                path = Path(temporary)
                if detector is not None:
                    (path / "face_detection_yunet_2023mar.onnx").write_bytes(detector)
                if recognizer is not None:
                    (path / "face_recognition_sface_2021dec.onnx").write_bytes(recognizer)
                env = {
                    "ARCDOS_AI_TOKEN": TOKEN,
                    "ARCDOS_AI_MODEL": MODEL,
                    "ARCDOS_AI_MODEL_PATH": "unused.onnx",
                    "ARCDOS_AI_TOKENIZER_PATH": "unused.json",
                    "ARCDOS_AI_IMAGE_SEARCH": "true",
                    "ARCDOS_AI_IMAGE_MODEL": "pixels:v1",
                    "ARCDOS_AI_IMAGE_MODEL_DIR": temporary,
                    "ARCDOS_AI_FACE_MODEL": "faces:v1",
                    "ARCDOS_AI_FACE_MODEL_DIR": temporary,
                }
                with (
                    patch.dict(os.environ, env, clear=True),
                    patch("worker.server.OnnxEmbedder", return_value=FakeEmbedder()) as text,
                    patch("worker.server.ClipEmbedder", return_value=FakeEmbedder()) as image,
                    patch("worker.server.WorkerServer") as server,
                    patch("worker.server.signal.signal"),
                    redirect_stderr(io.StringIO()) as stderr,
                    redirect_stdout(io.StringIO()),
                ):
                    main()
                server.assert_called_once_with(
                    ("127.0.0.1", 8081), TOKEN, MODEL, text.return_value, ("pixels:v1", image.return_value), None, None,
                    captioner=None,
                    pet_encoder=None,
                )
                server.return_value.__enter__.return_value.serve_forever.assert_called_once_with()
                self.assertIn(f"{path / bad_model}", stderr.getvalue())
                self.assertIn("scripts/prepare-semantic-search.sh", stderr.getvalue())


class TokenTest(unittest.TestCase):
    def test_token_file_with_newline(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary) / "worker-token"
            path.write_bytes(f"{TOKEN}\r\n".encode("ascii"))
            with patch.dict(os.environ, {"ARCDOS_AI_TOKEN_FILE": str(path)}, clear=True):
                self.assertEqual(load_token(), TOKEN)

    def test_requires_one_strong_token_source(self):
        for env in [
            {},
            {"ARCDOS_AI_TOKEN": "short"},
            {"ARCDOS_AI_TOKEN": TOKEN, "ARCDOS_AI_TOKEN_FILE": "ignored"},
        ]:
            with self.subTest(env=env), patch.dict(os.environ, env, clear=True):
                with self.assertRaises(ValueError):
                    load_token()
