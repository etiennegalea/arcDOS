"""Private embedding service. Run with python -m worker.server."""

import hashlib
import hmac
import json
import os
import re
import signal
import sys
import threading
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Protocol

from .embeddings import OnnxEmbedder
from .face_embeddings import FaceEmbedder, FaceModelError
from .animal_detection import AnimalDetector, MAX_PETS, MODEL_FILE as ANIMAL_MODEL_FILE, MODEL_VERSION as ANIMAL_MODEL_VERSION
from .face_media import DOCUMENT_FORMATS, HEIF_FORMATS, VIDEO_FORMATS, embed_media, file_limit
from .image_embeddings import ClipEmbedder, ClipVisionEmbedder, ImageLimitExceeded, UnsupportedImage
from .image_captions import FlorenceCaptioner


MAX_BODY_BYTES = 256 * 1024
MAX_IMAGE_BYTES = 16 * 1024 * 1024
MAX_BATCH = 16
CONNECTION_LIMIT = 4
SOCKET_TIMEOUT = 5
DEFAULT_FACE_MODEL = "yunet-sface@48b10fa505aeb51fbd127fc60a5c660040e823b7:cpu-v1"
DEFAULT_IMAGE_MODEL = "clip-vit-base-patch32@07f731b0c5a8788359c7d34d35f248f341159dbb:quantized-v1"
FACE_PIPELINE_VERSION = "frames-v1"


class Embedder(Protocol):
    dimensions: int

    def embed(self, texts: list[str]) -> list[list[float]]: ...


class ImageEmbedder(Embedder, Protocol):
    def embed_image(self, data: bytes | bytearray) -> list[list[float]]: ...


class FaceEncoder(Protocol):
    dimensions: int

    def embed_faces(self, data: bytes | bytearray) -> list[dict]: ...


class RequestError(Exception):
    def __init__(self, status: HTTPStatus, message: str):
        super().__init__(message)
        self.status = status


class WorkerServer(ThreadingHTTPServer):
    request_queue_size = CONNECTION_LIMIT

    def __init__(
        self, address: tuple[str, int], token: str, model: str, embedder: Embedder,
        image: tuple[str, ImageEmbedder] | None = None,
        faces: tuple[str, FaceEncoder] | None = None,
        animals: AnimalDetector | None = None,
        captioner: FlorenceCaptioner | None = None,
        pet_encoder: ClipVisionEmbedder | None = None,
    ):
        self.authorization = f"Bearer {token}".encode("ascii")
        self.model = model
        self.embedder = embedder
        self.inference = threading.Lock()
        self.image = image
        self.image_inference = threading.Lock()
        self.faces = faces
        self.animals = animals
        self.pet_encoder = pet_encoder
        self.captioner = captioner
        self.caption_inference = threading.Lock()
        self.face_inference = threading.Lock()
        self.face_max_file_bytes = file_limit()
        self.connections = threading.BoundedSemaphore(CONNECTION_LIMIT)
        super().__init__(address, WorkerHandler)

    def get_request(self):
        request, address = super().get_request()
        request.settimeout(SOCKET_TIMEOUT)
        return request, address

    def process_request(self, request, address):
        if not self.connections.acquire(blocking=False):
            body = b'{"error":"worker busy"}'
            try:
                request.sendall(
                    b"HTTP/1.0 429 Too Many Requests\r\nConnection: close\r\n"
                    b"Content-Type: application/json\r\nCache-Control: no-store\r\n"
                    + f"Content-Length: {len(body)}\r\n\r\n".encode("ascii")
                    + body
                )
            except OSError:
                pass
            self.shutdown_request(request)
            return
        try:
            super().process_request(request, address)
        except BaseException:
            self.connections.release()
            raise

    def process_request_thread(self, request, address):
        try:
            super().process_request_thread(request, address)
        finally:
            self.connections.release()


class WorkerHandler(BaseHTTPRequestHandler):
    server: WorkerServer

    def do_GET(self):
        if not self.authorize():
            return
        if self.path != "/healthz":
            self.respond(HTTPStatus.NOT_FOUND, {"error": "unknown endpoint"})
            return
        health = {
            "ready": True,
            "embedding": {
                "model": self.server.model,
                "dimensions": self.server.embedder.dimensions,
            },
        }
        if self.server.image is not None:
            model, embedder = self.server.image
            health["image_embedding"] = {"model": model, "dimensions": embedder.dimensions}
        if self.server.captioner is not None:
            health["image_caption_model"] = self.server.captioner.model
        if self.server.faces is not None:
            model, detector = self.server.faces
            health["face_embedding"] = {"model": model, "dimensions": detector.dimensions}
            health["face_max_file_bytes"] = self.server.face_max_file_bytes
        self.respond(HTTPStatus.OK, health)

    def do_POST(self):
        if not self.authorize():
            return
        if self.path == "/v1/embed-faces":
            self.embed_faces()
            return
        if self.path == "/v1/caption-image" and self.server.captioner is not None:
            self.caption_image()
            return
        image_input = self.path == "/v1/embed-image"
        if self.path == "/v1/embed":
            model, embedder = self.server.model, self.server.embedder
            slot = self.server.inference
        elif self.path in {"/v1/embed-image", "/v1/embed-image-query"} and self.server.image:
            model, embedder = self.server.image
            slot = self.server.image_inference
        else:
            self.respond(HTTPStatus.NOT_FOUND, {"error": "unknown endpoint"})
            return
        try:
            if image_input:
                data = self.read_body(MAX_IMAGE_BYTES, "application/octet-stream")
                if not data:
                    raise RequestError(HTTPStatus.BAD_REQUEST, "expected image bytes")
            else:
                texts = self.read_texts()
        except RequestError as error:
            self.respond(error.status, {"error": str(error)})
            return
        if not slot.acquire(blocking=False):
            self.respond(HTTPStatus.TOO_MANY_REQUESTS, {"error": "worker busy"})
            return
        try:
            vectors = embedder.embed_image(data) if image_input else embedder.embed(texts)
        except UnsupportedImage:
            self.respond(HTTPStatus.UNPROCESSABLE_ENTITY, {"error": "unsupported or invalid image"})
        except Exception:
            self.log_message("embedding inference failed")
            self.respond(HTTPStatus.SERVICE_UNAVAILABLE, {"error": "embedding failed"})
        else:
            self.respond(HTTPStatus.OK, {"model": model, "vectors": vectors})
        finally:
            slot.release()

    def caption_image(self):
        if not self.server.caption_inference.acquire(blocking=False):
            self.respond(HTTPStatus.TOO_MANY_REQUESTS, {"error": "worker busy"})
            return
        try:
            data = self.read_body(MAX_IMAGE_BYTES, "application/octet-stream")
            if not data:
                raise RequestError(HTTPStatus.BAD_REQUEST, "expected image bytes")
            captioner = self.server.captioner
            result = {"model": captioner.model, "caption": captioner.caption(data)}
        except RequestError as error:
            self.respond(error.status, {"error": str(error)})
        except ImageLimitExceeded:
            self.respond(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, {"error": "image exceeds the pixel limit"})
        except UnsupportedImage:
            self.respond(HTTPStatus.UNPROCESSABLE_ENTITY, {"error": "unsupported or invalid raster image"})
        except Exception:
            self.log_message("image caption inference failed")
            self.respond(HTTPStatus.SERVICE_UNAVAILABLE, {"error": "caption inference failed"})
        else:
            self.respond(HTTPStatus.OK, result)
        finally:
            self.server.caption_inference.release()

    def embed_faces(self):
        if self.server.faces is None:
            self.respond(HTTPStatus.NOT_FOUND, {"error": "unknown endpoint"})
            return
        if not self.server.face_inference.acquire(blocking=False):
            self.respond(HTTPStatus.TOO_MANY_REQUESTS, {"error": "worker busy"})
            return
        try:
            data = self.read_body(self.server.face_max_file_bytes - 1, "application/octet-stream")
            if not data:
                raise RequestError(HTTPStatus.BAD_REQUEST, "expected file bytes")
            model, encoder = self.server.faces
            kind = self.headers.get("x-arcdos-file-extension", "jpg")
            result = {"model": model}
            animals = set()
            pets = []
            detect_animals = None
            if self.server.animals is not None:
                embed_pet = None
                if self.server.pet_encoder is not None:
                    def embed_pet(crop):
                        with self.server.image_inference:
                            return self.server.pet_encoder.embed_image(crop)

                def detect_animals(image, label):
                    types, detections = self.server.animals.detect(image, MAX_PETS - len(pets), embed_pet)
                    animals.update(types)
                    for pet in detections:
                        pet["source_label"] = label
                        pets.append(pet)
            if kind in DOCUMENT_FORMATS or kind in VIDEO_FORMATS or kind in HEIF_FORMATS:
                result["faces"] = embed_media(data, kind, encoder, detect_animals)
            else:
                result["faces"] = encoder.embed_faces(data)
                if detect_animals is not None:
                    detect_animals(data, "")
            if detect_animals is not None:
                result["animal_types"] = sorted(animals)
                result["pets"] = pets
            self.respond(HTTPStatus.OK, result)
        except RequestError as error:
            self.respond(error.status, {"error": str(error)})
        except UnsupportedImage:
            self.respond(HTTPStatus.UNPROCESSABLE_ENTITY, {"error": "unsupported or invalid file"})
        except Exception:
            self.log_message("face inference failed")
            self.respond(HTTPStatus.SERVICE_UNAVAILABLE, {"error": "face inference failed"})
        finally:
            self.server.face_inference.release()

    def authorize(self) -> bool:
        headers = self.headers.get_all("Authorization", [])
        if len(headers) == 1 and hmac.compare_digest(
            headers[0].encode("latin-1"), self.server.authorization
        ):
            return True
        self.respond(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
        return False

    def read_body(self, limit: int, content_type: str) -> bytearray:
        sizes = self.headers.get_all("Content-Length", [])
        if (
            self.headers.get("Transfer-Encoding") is not None
            or len(sizes) != 1
            or not re.fullmatch(r"[0-9]{1,10}", sizes[0])
        ):
            raise RequestError(HTTPStatus.BAD_REQUEST, "expected a single content length")
        size = int(sizes[0])
        if size > limit:
            raise RequestError(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, "request too large")
        if self.headers.get_content_type() != content_type:
            raise RequestError(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, f"expected {content_type}")

        body = bytearray()
        deadline = time.monotonic() + SOCKET_TIMEOUT
        while len(body) < size:
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                raise RequestError(HTTPStatus.REQUEST_TIMEOUT, "request body timed out")
            self.connection.settimeout(remaining)
            try:
                chunk = self.rfile.read1(size - len(body))
            except TimeoutError as error:
                raise RequestError(HTTPStatus.REQUEST_TIMEOUT, "request body timed out") from error
            finally:
                self.connection.settimeout(SOCKET_TIMEOUT)
            if not chunk:
                raise RequestError(HTTPStatus.BAD_REQUEST, "incomplete request body")
            body.extend(chunk)
        return body

    def read_texts(self) -> list[str]:
        body = self.read_body(MAX_BODY_BYTES, "application/json")
        try:
            payload = json.loads(body.decode("utf-8"))
            if isinstance(payload, dict) and payload.keys() == {"texts"}:
                texts = payload["texts"]
                if (
                    isinstance(texts, list)
                    and 1 <= len(texts) <= MAX_BATCH
                    and all(isinstance(text, str) and text.strip() for text in texts)
                ):
                    for text in texts:
                        text.encode("utf-8")
                    return texts
        except (UnicodeError, ValueError, RecursionError):
            pass
        raise RequestError(HTTPStatus.BAD_REQUEST, "expected 1 to 16 nonempty UTF-8 texts")

    def respond(self, status: HTTPStatus, payload: dict):
        body = json.dumps(payload, allow_nan=False, separators=(",", ":")).encode("utf-8")
        self.close_connection = True
        try:
            self.send_response_only(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)
        except OSError:
            pass

    def log_request(self, code="-", size="-"):
        # Keep client-controlled request targets and content out of logs.
        pass

    def log_error(self, format, *args):
        # The stdlib's protocol error messages may contain client-supplied values.
        super().log_error("worker request failed")


def load_token() -> str:
    token_file = os.environ.get("ARCDOS_AI_TOKEN_FILE")
    token = os.environ.get("ARCDOS_AI_TOKEN")
    if bool(token_file) == bool(token):
        raise ValueError("configure exactly one worker token source")
    if token_file:
        with Path(token_file).open("rb") as secret:
            contents = secret.read(259)
        if len(contents) > 258:
            raise ValueError("worker token file is too large")
        token = contents.decode("ascii").strip()
    if not re.fullmatch(r"[A-Za-z0-9_-]{32,256}", token):
        raise ValueError("worker token must contain 32 to 256 URL-safe characters")
    return token


def stop(_signum, _frame):
    raise KeyboardInterrupt


def main():
    token = load_token()
    model = os.environ["ARCDOS_AI_MODEL"]
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:@/-]{0,127}", model):
        raise ValueError("invalid embedding model identity")
    host = os.environ.get("ARCDOS_AI_BIND_HOST", "127.0.0.1")
    if host not in {"127.0.0.1", "0.0.0.0"}:
        raise ValueError("worker bind host must be loopback or a private container network")
    port = int(os.environ.get("ARCDOS_AI_BIND_PORT", "8081"))
    threads = int(os.environ.get("ARCDOS_AI_THREADS", "2"))
    if not 1 <= port <= 65535 or not 1 <= threads <= 8:
        raise ValueError("invalid worker port or thread count")
    model_path = Path(os.environ["ARCDOS_AI_MODEL_PATH"])
    tokenizer_path = Path(os.environ["ARCDOS_AI_TOKENIZER_PATH"])
    embedder = OnnxEmbedder(model_path, tokenizer_path, threads)
    image = None
    faces = None
    animals = None
    captioner = None
    pet_encoder = None
    if os.environ.get("ARCDOS_AI_IMAGE_SEARCH", "false") == "true":
        image_model = os.environ["ARCDOS_AI_IMAGE_MODEL"]
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:@/-]{0,127}", image_model):
            raise ValueError("invalid image model identity")
        image = (image_model, ClipEmbedder(Path(os.environ["ARCDOS_AI_IMAGE_MODEL_DIR"]), threads))
    if os.environ.get("ARCDOS_AI_IMAGE_CAPTIONS", "false") == "true":
        try:
            caption_path = Path(os.environ.get(
                "ARCDOS_AI_CAPTION_MODEL_DIR", model_path.parent.parent / "florence"
            ))
            captioner = FlorenceCaptioner(caption_path, threads)
        except Exception:
            print(
                "Image captions unavailable. Prepare the Florence-2 artifacts on the Docker host.",
                file=sys.stderr, flush=True,
            )
        else:
            print(f"Image caption model ready ({captioner.model})", flush=True)
    if os.environ.get("ARCDOS_AI_FACE_MATCHING", "true") == "true":
        face_model = f"{os.environ.get('ARCDOS_AI_FACE_MODEL', DEFAULT_FACE_MODEL)}:{FACE_PIPELINE_VERSION}"
        if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.:@/-]{0,127}", face_model):
            raise ValueError("invalid face model identity")
        try:
            face_path = Path(os.environ.get("ARCDOS_AI_FACE_MODEL_DIR", model_path.parent.parent / "faces"))
            encoder = FaceEmbedder(face_path, threads)
            try:
                animals = AnimalDetector(face_path / ANIMAL_MODEL_FILE)
            except Exception:
                print("Animal detection unavailable. Prepare the NanoDet model on the Docker host.", file=sys.stderr, flush=True)
            if animals is not None:
                face_model = f"{face_model}:{ANIMAL_MODEL_VERSION}"
                if image is not None:
                    pet_model, pet_encoder = image
                else:
                    pet_model = os.environ.get("ARCDOS_AI_IMAGE_MODEL", DEFAULT_IMAGE_MODEL)
                    pet_path = Path(os.environ.get(
                        "ARCDOS_AI_IMAGE_MODEL_DIR", model_path.parent.parent / "clip"
                    ))
                    try:
                        pet_encoder = ClipVisionEmbedder(pet_path, threads)
                    except Exception:
                        print("Pet matching unavailable. Prepare the CLIP vision artifact on the Docker host.", file=sys.stderr, flush=True)
                if pet_encoder is not None:
                    pet_model = hashlib.sha256(pet_model.encode("utf-8")).hexdigest()[:16]
                    face_model = f"{face_model}:pet-{pet_model}"
            faces = (face_model, encoder)
        except FaceModelError as error:
            print(
                f"Face matching unavailable: {error}. On the Docker host, run "
                "scripts/prepare-semantic-search.sh, "
                "check the model mount and permissions, then restart ai-worker.",
                file=sys.stderr, flush=True,
            )
    signal.signal(signal.SIGTERM, stop)
    with WorkerServer(
        (host, port), token, model, embedder, image, faces, animals, captioner=captioner, pet_encoder=pet_encoder
    ) as server:
        print(f"ArcDOS embedding worker listening on {host}:{port}", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
