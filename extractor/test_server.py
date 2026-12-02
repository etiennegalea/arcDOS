"""HTTP contract, process deadlines, authorization, and recovery tests."""

import http.client
import json
import os
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
from http import HTTPStatus
from pathlib import Path
from unittest.mock import patch

from .parse import MAX_INPUT_BYTES, VERSION
from .server import ExtractorServer, RequestError, load_token, run_child
from .test_parse import docx_fixture, pdf_fixture, xlsx_fixture

TOKEN = "synthetic-test-token-0123456789abcdef"


class ServerTests(unittest.TestCase):
    def setUp(self):
        self.server = ExtractorServer(("127.0.0.1", 0), TOKEN)
        self.thread = threading.Thread(target=self.server.serve_forever, daemon=True)
        self.thread.start()
        self.port = self.server.server_address[1]

    def tearDown(self):
        self.server.shutdown()
        self.server.server_close()
        self.thread.join()

    def request(self, method="POST", path="/v1/extract/pdf", body=None, headers=None):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=25)
        effective = {"Authorization": "Bearer " + TOKEN, "Content-Type": "application/octet-stream"}
        effective.update(headers or {})
        connection.request(method, path, body=body, headers=effective)
        response = connection.getresponse()
        payload = response.read()
        status = response.status
        self.assertEqual("no-store", response.getheader("Cache-Control"))
        self.assertEqual("close", response.getheader("Connection"))
        connection.close()
        return status, json.loads(payload)

    def raw(self, lines, body=b""):
        with socket.create_connection(("127.0.0.1", self.port), timeout=5) as connection:
            connection.sendall(("\r\n".join(lines) + "\r\n\r\n").encode("ascii") + body)
            response = http.client.HTTPResponse(connection)
            response.begin()
            response.read()
            return response.status

    def test_health_and_all_real_formats(self):
        status, health = self.request(method="GET", path="/healthz")
        self.assertEqual((200, VERSION), (status, health["version"]))
        for kind, body in [("pdf", pdf_fixture()), ("docx", docx_fixture()), ("xlsx", xlsx_fixture())]:
            with self.subTest(kind=kind):
                status, result = self.request(path="/v1/extract/" + kind, body=body)
                self.assertEqual(200, status, result)
                self.assertEqual(VERSION, result["version"])
                self.assertTrue(result["passages"])

    def test_auth_is_required_before_body_read_or_health(self):
        for method, path in [("GET", "/healthz"), ("POST", "/v1/extract/pdf")]:
            self.assertEqual(401, self.request(method, path, b"private", {"Authorization": "Bearer wrong"})[0])
        self.assertEqual(401, self.raw(["POST /v1/extract/pdf HTTP/1.1", "Host: localhost", "Content-Length: 100"]))
        self.assertEqual(401, self.raw(["GET /healthz HTTP/1.1", "Host: localhost", "Authorization: Bearer " + TOKEN, "Authorization: Bearer " + TOKEN]))

    def test_missing_duplicate_and_chunked_lengths(self):
        base = ["POST /v1/extract/pdf HTTP/1.1", "Host: localhost", "Authorization: Bearer " + TOKEN, "Content-Type: application/octet-stream"]
        for headers in [[], ["Content-Length: 1", "Content-Length: 1"], ["Transfer-Encoding: chunked", "Content-Length: 1"], ["Content-Length: -1"], ["Content-Length: 1,1"]]:
            with self.subTest(headers=headers):
                self.assertEqual(400, self.raw(base + headers))

    def test_empty_oversized_content_type_and_unsupported(self):
        self.assertEqual(422, self.request(body=b"")[0])
        self.assertEqual(422, self.request(body=b"", headers={"Content-Length": str(MAX_INPUT_BYTES + 1)})[0])
        self.assertEqual(415, self.request(body=b"x", headers={"Content-Type": "application/json"})[0])
        self.assertEqual(422, self.request(path="/v1/extract/xls", body=b"x")[0])
        self.assertEqual(422, self.request(body=b"broken")[0])
        self.assertEqual(200, self.request(body=pdf_fixture())[0])

    def test_busy_then_recovery(self):
        self.server.parsing.acquire()
        try:
            self.assertEqual(429, self.request(body=b"x")[0])
            self.assertEqual(200, self.request(method="GET", path="/healthz")[0])
        finally:
            self.server.parsing.release()
        self.assertEqual(200, self.request(body=pdf_fixture())[0])

    def test_timeout_and_unavailable_then_recovery(self):
        self.server.runner = lambda kind, data: run_child(kind, data, timeout=0.1, command=[sys.executable, "-c", "import time; time.sleep(60)"])
        start = time.monotonic()
        self.assertEqual(422, self.request(body=b"x")[0])
        self.assertLess(time.monotonic() - start, 3)
        self.server.runner = lambda kind, data: run_child(kind, data, command=[sys.executable, "-c", "raise SystemExit(3)"])
        self.assertEqual(503, self.request(body=b"x")[0])
        self.server.runner = run_child
        self.assertEqual(200, self.request(body=pdf_fixture())[0])

    def test_child_response_validation(self):
        for code in ["print('{}')", "print('{\"version\":\"extract-v1\",\"passages\":[{\"text\":\"x\",\"location\":1}]}')"]:
            with self.subTest(code=code), self.assertRaises(RequestError) as caught:
                run_child("pdf", b"x", command=[sys.executable, "-c", code])
            self.assertEqual(HTTPStatus.SERVICE_UNAVAILABLE, caught.exception.status)


class TokenTests(unittest.TestCase):
    def test_token_file_and_invalid_sources(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "token"
            path.write_text(TOKEN + "\n", encoding="ascii")
            with patch.dict(os.environ, {"ARCDOS_EXTRACT_TOKEN_FILE": str(path)}, clear=True):
                self.assertEqual(TOKEN, load_token())
            path.write_text("x" * 259, encoding="ascii")
            with patch.dict(os.environ, {"ARCDOS_EXTRACT_TOKEN_FILE": str(path)}, clear=True), self.assertRaises(ValueError):
                load_token()
            path.write_text("short", encoding="ascii")
            with patch.dict(os.environ, {"ARCDOS_EXTRACT_TOKEN_FILE": str(path)}, clear=True), self.assertRaises(ValueError):
                load_token()
        with patch.dict(os.environ, {}, clear=True), self.assertRaises(ValueError):
            load_token()

    @unittest.skipUnless(sys.platform == "linux", "Linux resource limits")
    def test_child_resource_limits(self):
        code = "from extractor.parse import constrain_process; constrain_process(); import resource,json; print(json.dumps([resource.getrlimit(resource.RLIMIT_AS),resource.getrlimit(resource.RLIMIT_CPU),resource.getrlimit(resource.RLIMIT_FSIZE)]))"
        limits = json.loads(subprocess.check_output([sys.executable, "-B", "-c", code], timeout=5))
        self.assertEqual([[512 * 1024 * 1024] * 2, [10, 10], [0, 0]], limits)


if __name__ == "__main__":
    unittest.main()
