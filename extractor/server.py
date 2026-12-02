"""Private document extraction HTTP service. Run python -B -m extractor.server."""

import hmac
import json
import os
import re
import signal
import subprocess
import sys
import threading
import time
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from .parse import KINDS, MAX_INPUT_BYTES, MAX_LOCATION_BYTES, MAX_PASSAGES, MAX_RESPONSE_BYTES, MAX_TEXT_BYTES, VERSION

CONNECTION_LIMIT = 4
SOCKET_TIMEOUT = 10
PARSE_TIMEOUT = 20


class RequestError(Exception):
    def __init__(self, status: HTTPStatus, message: str):
        super().__init__(message)
        self.status = status


def run_child(kind: str, data: bytes, timeout=PARSE_TIMEOUT, command=None) -> bytes:
    """The timeout destroys the parser and reaps it before accepting another job."""
    command = command or [sys.executable, "-B", "-m", "extractor.parse", kind]
    try:
        child = subprocess.Popen(command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    except OSError as error:
        raise RequestError(HTTPStatus.SERVICE_UNAVAILABLE, "parser unavailable") from error
    try:
        output, _ = child.communicate(input=data, timeout=timeout)
    except subprocess.TimeoutExpired as error:
        child.kill()
        child.communicate()
        raise RequestError(HTTPStatus.UNPROCESSABLE_ENTITY, "document parse limit exceeded") from error
    if child.returncode == 3:
        raise RequestError(HTTPStatus.SERVICE_UNAVAILABLE, "parser unavailable")
    if child.returncode:
        raise RequestError(HTTPStatus.UNPROCESSABLE_ENTITY, "unsupported document or parse limit exceeded")
    # Validate the private protocol even though the child is our own code.
    try:
        if len(output) > MAX_RESPONSE_BYTES:
            raise ValueError()
        result = json.loads(output.decode("utf-8"))
        if not isinstance(result, dict) or result.keys() != {"version", "passages"} or result["version"] != VERSION:
            raise ValueError()
        passages = result["passages"]
        if not isinstance(passages, list) or len(passages) > MAX_PASSAGES:
            raise ValueError()
        total = 0
        for passage in passages:
            if not isinstance(passage, dict) or passage.keys() != {"text", "location"}:
                raise ValueError()
            text, location = passage["text"], passage["location"]
            if not isinstance(text, str) or not text.strip() or not isinstance(location, str) or not location:
                raise ValueError()
            total += len(text.encode("utf-8")) + (1 if total else 0)
            if total > MAX_TEXT_BYTES or len(location.encode("utf-8")) > MAX_LOCATION_BYTES:
                raise ValueError()
    except (ValueError, UnicodeError, RecursionError, TypeError) as error:
        raise RequestError(HTTPStatus.SERVICE_UNAVAILABLE, "invalid parser response") from error
    return output


class ExtractorServer(ThreadingHTTPServer):
    request_queue_size = CONNECTION_LIMIT
    daemon_threads = True

    def __init__(self, address: tuple[str, int], token: str, runner=run_child):
        self.authorization = f"Bearer {token}".encode("ascii")
        self.runner = runner
        self.parsing = threading.Lock()
        self.connections = threading.BoundedSemaphore(CONNECTION_LIMIT)
        super().__init__(address, ExtractorHandler)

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
                    + f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body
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


class ExtractorHandler(BaseHTTPRequestHandler):
    server: ExtractorServer

    def do_GET(self):
        if not self.authorize():
            return
        if self.path != "/healthz":
            self.respond(HTTPStatus.NOT_FOUND, {"error": "unknown endpoint"})
            return
        self.respond(HTTPStatus.OK, {"ready": True, "version": VERSION})

    def do_POST(self):
        if not self.authorize():
            return
        if self.path not in {f"/v1/extract/{kind}" for kind in KINDS}:
            self.respond(HTTPStatus.UNPROCESSABLE_ENTITY, {"error": "unsupported format"})
            return
        if not self.server.parsing.acquire(blocking=False):
            self.respond(HTTPStatus.TOO_MANY_REQUESTS, {"error": "worker busy"})
            return
        try:
            data = self.read_document()
            body = self.server.runner(self.path.rsplit("/", 1)[1], data)
            self.respond(HTTPStatus.OK, body)
        except RequestError as error:
            self.respond(error.status, {"error": str(error)})
        except Exception:
            self.respond(HTTPStatus.SERVICE_UNAVAILABLE, {"error": "parser unavailable"})
        finally:
            self.server.parsing.release()

    def authorize(self) -> bool:
        headers = self.headers.get_all("Authorization", [])
        if len(headers) == 1 and hmac.compare_digest(headers[0].encode("latin-1"), self.server.authorization):
            return True
        self.respond(HTTPStatus.UNAUTHORIZED, {"error": "unauthorized"})
        return False

    def read_document(self) -> bytes:
        sizes = self.headers.get_all("Content-Length", [])
        if self.headers.get("Transfer-Encoding") is not None or len(sizes) != 1 or not re.fullmatch(r"[0-9]{1,10}", sizes[0]):
            raise RequestError(HTTPStatus.BAD_REQUEST, "expected a single content length")
        size = int(sizes[0])
        if not 1 <= size <= MAX_INPUT_BYTES:
            raise RequestError(HTTPStatus.UNPROCESSABLE_ENTITY, "document size limit exceeded")
        types = self.headers.get_all("Content-Type", [])
        if len(types) != 1 or self.headers.get_content_type() != "application/octet-stream":
            raise RequestError(HTTPStatus.UNSUPPORTED_MEDIA_TYPE, "expected application/octet-stream")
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
        return bytes(body)

    def respond(self, status: HTTPStatus, payload):
        body = payload if isinstance(payload, bytes) else json.dumps(payload, separators=(",", ":")).encode("utf-8")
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
        pass

    def log_error(self, format, *args):
        # Never log client-controlled targets or document content.
        super().log_error("extractor request failed")


def load_token() -> str:
    token_file = os.environ.get("ARCDOS_EXTRACT_TOKEN_FILE")
    if not token_file:
        raise ValueError("configure ARCDOS_EXTRACT_TOKEN_FILE")
    with Path(token_file).open("rb") as secret:
        contents = secret.read(259)
    if len(contents) > 258:
        raise ValueError("extractor token file is too large")
    token = contents.decode("ascii").strip()
    if not re.fullmatch(r"[A-Za-z0-9_-]{32,256}", token):
        raise ValueError("extractor token must contain 32 to 256 URL-safe characters")
    return token


def stop(_signum, _frame):
    raise KeyboardInterrupt


def main():
    token = load_token()
    host = os.environ.get("ARCDOS_EXTRACT_BIND_HOST", "127.0.0.1")
    port = int(os.environ.get("ARCDOS_EXTRACT_BIND_PORT", "8082"))
    if host not in {"127.0.0.1", "0.0.0.0"} or not 1 <= port <= 65535:
        raise ValueError("invalid extractor bind address")
    signal.signal(signal.SIGTERM, stop)
    with ExtractorServer((host, port), token) as server:
        print(f"ArcDOS extraction worker listening on {host}:{port}", flush=True)
        try:
            server.serve_forever()
        except KeyboardInterrupt:
            pass


if __name__ == "__main__":
    main()
