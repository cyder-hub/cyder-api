#!/usr/bin/env python3
"""Frozen R9.7 historical deployment reproducer, not a current release smoke.

The normal entry point launches the checked minimal and/or full Compose layout,
exercises a migration source followed by a clean Portable Config target, and
optionally leaves only the target deployments plus local TLS fixtures running
for the browser acceptance task.  Reports are deliberately low sensitivity;
test credentials live only in mode-0600 files below the selected output tree.

This file intentionally invokes native ``docker`` commands.  ``rtk`` remains
the outer runner used by an agent/operator and is never embedded in project
automation.

Its R9.7 source and target branches intentionally retain the then-current
base_path, /ai/manager, old cookie/header, and Portable Config contracts.
The current step-18 User login release must use the task-16 browser/deployment
harness and current /app, /api, /ai routes instead. Do not run this script
against a current database or claim it validates the current release.
"""

from __future__ import annotations

import argparse
import base64
import contextlib
import gzip
import hashlib
import hmac
import http.client
import http.cookiejar
import http.server
import json
import os
import pathlib
import secrets
import shutil
import signal
import socket
import sqlite3
import ssl
import stat
import subprocess
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass, field
from typing import Any, Iterable, Mapping, Sequence


REPORT_SCHEMA = "cyder-r97-runtime-report-v1"
RESOURCE_SCHEMA = "cyder-r97-runtime-resources-v1"
BROWSER_SCHEMA = "cyder-r97-browser-environment-v1"
BASELINE_VERSION = "20260907090000"
R97_VERSION = "20260911090000"
PROJECT_PREFIX = "cyder-r97-runtime-"
DEFAULT_OUTPUT = "/tmp/cyder-r97-runtime"
MC_IMAGE = (
    "quay.io/minio/mc@sha256:"
    "a7fe349ef4bd8521fb8497f55c6042871b2ae640607cf99d9bede5e9bdf11727"
)

ROOT = pathlib.Path(__file__).resolve().parents[1]
SQLITE_BASELINE = ROOT / "crates/database/migrations/sqlite_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
POSTGRES_BASELINE = ROOT / "crates/database/migrations/postgres_clean/2026-09-07-090000_r99_terminal_baseline/up.sql"
RESOURCE_V1_FIXTURE = ROOT / "crates/database/tests/fixtures/r99_schema/r9_4_v1_package.hex"


class HarnessError(RuntimeError):
    pass


def ensure_private_file(path: pathlib.Path, data: bytes) -> None:
    path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    with path.open("wb") as handle:
        handle.write(data)
    path.chmod(0o600)


def write_private_json(path: pathlib.Path, value: Any) -> None:
    ensure_private_file(
        path,
        (json.dumps(value, indent=2, sort_keys=True, ensure_ascii=False) + "\n").encode(),
    )


def private_directory(path: pathlib.Path) -> None:
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    path.chmod(0o700)


def random_hex(bytes_count: int = 24) -> str:
    return secrets.token_hex(bytes_count)


def reserve_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return int(sock.getsockname()[1])


def is_within(path: pathlib.Path, parent: pathlib.Path) -> bool:
    try:
        path.resolve().relative_to(parent.resolve())
    except ValueError:
        return False
    return True


def proc_start_ticks(pid: int) -> str | None:
    try:
        fields = pathlib.Path(f"/proc/{pid}/stat").read_text().split()
    except (FileNotFoundError, PermissionError, ProcessLookupError):
        return None
    return fields[21] if len(fields) > 21 else None


def run_command(
    command: Sequence[str],
    *,
    cwd: pathlib.Path | None = None,
    input_bytes: bytes | None = None,
    timeout: int = 360,
    env: Mapping[str, str] | None = None,
    sensitive: Iterable[str] = (),
) -> subprocess.CompletedProcess[bytes]:
    merged_env = os.environ.copy()
    if env:
        merged_env.update(env)
    try:
        result = subprocess.run(
            list(command),
            cwd=cwd,
            input=input_bytes,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            timeout=timeout,
            env=merged_env,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise HarnessError(f"command execution failed: {command[0]}: {type(error).__name__}") from error
    if result.returncode != 0:
        output = result.stdout.decode(errors="replace")[-6000:]
        for secret in sensitive:
            if secret:
                output = output.replace(secret, "<redacted>")
        raise HarnessError(
            f"command failed with exit {result.returncode}: {command[0]}\n{output}"
        )
    return result


def inspect_image(image: str) -> dict[str, Any]:
    result = run_command(
        ["docker", "image", "inspect", image, "--format", "{{json .}}"], timeout=30
    )
    record = json.loads(result.stdout)
    return {
        "reference": image,
        "id": record["Id"],
        "repo_digests": sorted(record.get("RepoDigests") or []),
        "architecture": record.get("Architecture"),
        "os": record.get("Os"),
        "size": record.get("Size"),
    }


def source_identity(root: pathlib.Path = ROOT) -> dict[str, Any]:
    root = root.resolve()
    head = run_command(["git", "rev-parse", "HEAD"], cwd=root, timeout=30).stdout.strip().decode()
    diff = run_command(["git", "diff", "--binary", "HEAD"], cwd=root, timeout=30).stdout
    status = run_command(
        ["git", "status", "--porcelain=v1", "-z", "--untracked-files=all"],
        cwd=root,
        timeout=30,
    ).stdout
    untracked: list[tuple[str, str]] = []
    for entry in status.split(b"\0"):
        if not entry.startswith(b"?? "):
            continue
        relative = entry[3:].decode("utf-8", errors="strict")
        path = root / relative
        if not path.is_file() or path.is_symlink():
            raise HarnessError(f"source identity cannot hash untracked entry: {relative}")
        untracked.append((relative, hashlib.sha256(path.read_bytes()).hexdigest()))
    identity = hashlib.sha256()
    identity.update(b"tracked-diff\0")
    identity.update(diff)
    identity.update(b"\0status\0")
    identity.update(status)
    for relative, digest in sorted(untracked):
        identity.update(b"\0untracked\0")
        identity.update(relative.encode())
        identity.update(b"\0")
        identity.update(digest.encode())
    return {
        "head": head,
        "tracked_diff_sha256": hashlib.sha256(diff).hexdigest(),
        "worktree_sha256": identity.hexdigest(),
        "untracked_file_count": len(untracked),
    }


def totp_counter(now: float | None = None) -> int:
    return int((time.time() if now is None else now) // 30)


def totp_code(secret: str, counter: int | None = None) -> str:
    normalized = secret.strip().replace(" ", "").upper()
    padded = normalized + "=" * ((8 - len(normalized) % 8) % 8)
    key = base64.b32decode(padded, casefold=True)
    moving = (totp_counter() if counter is None else counter).to_bytes(8, "big")
    digest = hmac.new(key, moving, hashlib.sha1).digest()
    offset = digest[-1] & 0x0F
    number = int.from_bytes(digest[offset : offset + 4], "big") & 0x7FFFFFFF
    return f"{number % 1_000_000:06d}"


def wait_for_next_totp_step(previous_counter: int, timeout: int = 35) -> int:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        current = totp_counter()
        if current > previous_counter:
            return current
        time.sleep(0.2)
    raise HarnessError("TOTP clock did not advance within the bounded wait")


def multipart(fields: Sequence[tuple[str, str | None, bytes]]) -> tuple[bytes, str]:
    boundary = f"cyder-r97-{secrets.token_hex(12)}"
    chunks: list[bytes] = []
    for name, filename, value in fields:
        chunks.append(f"--{boundary}\r\n".encode())
        disposition = f'Content-Disposition: form-data; name="{name}"'
        if filename is not None:
            disposition += f'; filename="{filename}"'
        chunks.append((disposition + "\r\n").encode())
        if filename is not None:
            chunks.append(b"Content-Type: application/vnd.cyder.portable-config\r\n")
        chunks.append(b"\r\n")
        chunks.append(value)
        chunks.append(b"\r\n")
    chunks.append(f"--{boundary}--\r\n".encode())
    return b"".join(chunks), f"multipart/form-data; boundary={boundary}"


@dataclass
class HttpResponse:
    status: int
    headers: Mapping[str, str]
    body: bytes

    def json(self) -> Any:
        try:
            return json.loads(self.body)
        except json.JSONDecodeError as error:
            raise HarnessError(f"HTTP {self.status} response was not JSON") from error

    def header(self, name: str) -> str | None:
        expected = name.lower()
        return next(
            (value for key, value in self.headers.items() if key.lower() == expected),
            None,
        )


class ApiClient:
    def __init__(self, base_url: str, origin: str, ca_file: pathlib.Path):
        self.base_url = base_url.rstrip("/")
        self.origin = origin
        self.access_token: str | None = None
        self.cookie_jar = http.cookiejar.CookieJar()
        context = ssl.create_default_context(cafile=str(ca_file))
        self.opener = urllib.request.build_opener(
            urllib.request.HTTPCookieProcessor(self.cookie_jar),
            urllib.request.HTTPSHandler(context=context),
        )

    def request(
        self,
        method: str,
        path: str,
        *,
        json_body: Any | None = None,
        raw_body: bytes | None = None,
        content_type: str | None = None,
        headers: Mapping[str, str] | None = None,
        authenticated: bool = False,
        origin: str | None = None,
    ) -> HttpResponse:
        if json_body is not None and raw_body is not None:
            raise HarnessError("HTTP request cannot have both JSON and raw bodies")
        body = raw_body
        outgoing = {
            "Origin": self.origin if origin is None else origin,
            "Sec-Fetch-Site": "same-origin" if (origin is None or origin == self.origin) else "cross-site",
            "X-Cyder-Manager-Auth": "1",
        }
        if json_body is not None:
            body = json.dumps(json_body, separators=(",", ":")).encode()
            outgoing["Content-Type"] = "application/json"
        elif content_type is not None:
            outgoing["Content-Type"] = content_type
        if authenticated:
            if not self.access_token:
                raise HarnessError("authenticated request has no access token")
            outgoing["Authorization"] = f"Bearer {self.access_token}"
        if headers:
            outgoing.update(headers)
        request = urllib.request.Request(
            self.base_url + path,
            data=body,
            headers=outgoing,
            method=method,
        )
        try:
            with self.opener.open(request, timeout=30) as response:
                return HttpResponse(response.status, dict(response.headers.items()), response.read())
        except urllib.error.HTTPError as error:
            return HttpResponse(error.code, dict(error.headers.items()), error.read())
        except (urllib.error.URLError, TimeoutError, OSError) as error:
            reason = getattr(error, "reason", error)
            raise HarnessError(
                f"HTTP request failed for {method} {path}: {type(reason).__name__}: {reason}"
            ) from error

    def expect_json(
        self,
        method: str,
        path: str,
        *,
        expected: int = 200,
        **kwargs: Any,
    ) -> Any:
        response = self.request(method, path, **kwargs)
        if response.status != expected:
            value = response.json() if response.body.startswith((b"{", b"[")) else {}
            code = value.get("code") if isinstance(value, dict) else None
            raise HarnessError(f"{method} {path} returned HTTP {response.status}, code={code}")
        value = response.json()
        if not isinstance(value, dict) or value.get("code") != 0:
            raise HarnessError(f"{method} {path} did not return the success envelope")
        return value.get("data")


class FixtureState:
    def __init__(self, token: str, advertised_host: str, port: int):
        self.token = token
        self.advertised_host = advertised_host
        self.port = port
        self.lock = threading.Lock()
        self.upstream_requests = 0
        self.redirect_responses = 0
        self.redirect_capture_requests = 0
        self.authorization_present = 0
        self.paths: dict[str, int] = {}

    def observe(self, path: str, auth_present: bool) -> None:
        with self.lock:
            self.upstream_requests += 1
            self.authorization_present += int(auth_present)
            self.paths[path] = self.paths.get(path, 0) + 1

    def report(self) -> dict[str, Any]:
        with self.lock:
            return {
                "upstream_requests": self.upstream_requests,
                "redirect_responses": self.redirect_responses,
                "redirect_capture_requests": self.redirect_capture_requests,
                "authorization_present_count": self.authorization_present,
                "paths": dict(sorted(self.paths.items())),
            }


def upstream_handler(state: FixtureState) -> type[http.server.BaseHTTPRequestHandler]:
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, _format: str, *_args: Any) -> None:
            return

        def send_bytes(self, status: int, body: bytes, content_type: str) -> None:
            self.send_response(status)
            self.send_header("Content-Type", content_type)
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self) -> None:  # noqa: N802
            if self.path == f"/__status/{state.token}":
                self.send_bytes(200, json.dumps(state.report()).encode(), "application/json")
                return
            if self.path == f"/__redirect_capture/{state.token}":
                with state.lock:
                    state.redirect_capture_requests += 1
                self.send_bytes(204, b"", "text/plain")
                return
            self.send_bytes(404, b"not found", "text/plain")

        def do_POST(self) -> None:  # noqa: N802
            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length)
            expected = f"/{state.token}/v1/chat/completions"
            if urllib.parse.urlsplit(self.path).path != expected:
                self.send_bytes(404, b'{"error":"not found"}', "application/json")
                return
            state.observe("/v1/chat/completions", bool(self.headers.get("Authorization")))
            if b"R97_REDIRECT" in body:
                with state.lock:
                    state.redirect_responses += 1
                self.send_response(307)
                self.send_header(
                    "Location",
                    f"http://{state.advertised_host}:{state.port}/__redirect_capture/{state.token}",
                )
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
                return
            try:
                payload = json.loads(body)
            except json.JSONDecodeError:
                payload = {}
            if payload.get("stream") is True:
                events = [
                    {
                        "id": "chatcmpl-r97-stream",
                        "object": "chat.completion.chunk",
                        "created": 1_700_000_000,
                        "model": "r97-upstream-model",
                        "choices": [
                            {"index": 0, "delta": {"role": "assistant", "content": "runtime"}, "finish_reason": None}
                        ],
                    },
                    {
                        "id": "chatcmpl-r97-stream",
                        "object": "chat.completion.chunk",
                        "created": 1_700_000_000,
                        "model": "r97-upstream-model",
                        "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                        "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
                    },
                ]
                encoded = b"".join(
                    b"data: " + json.dumps(event, separators=(",", ":")).encode() + b"\n\n"
                    for event in events
                ) + b"data: [DONE]\n\n"
                self.send_bytes(200, encoded, "text/event-stream")
                return
            response = {
                "id": "chatcmpl-r97-runtime",
                "object": "chat.completion",
                "created": 1_700_000_000,
                "model": "r97-upstream-model",
                "choices": [
                    {
                        "index": 0,
                        "message": {"role": "assistant", "content": "r97-runtime-ok"},
                        "finish_reason": "stop",
                    }
                ],
                "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2},
            }
            self.send_bytes(
                200,
                json.dumps(response, separators=(",", ":")).encode(),
                "application/json",
            )

    return Handler


def proxy_handler(target_port: int) -> type[http.server.BaseHTTPRequestHandler]:
    hop_by_hop = {
        "connection",
        "keep-alive",
        "proxy-authenticate",
        "proxy-authorization",
        "te",
        "trailers",
        "transfer-encoding",
        "upgrade",
    }

    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, _format: str, *_args: Any) -> None:
            return

        def forward(self) -> None:
            length = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(length) if length else None
            headers = {
                name: value
                for name, value in self.headers.items()
                if name.lower() not in hop_by_hop | {"host", "content-length"}
            }
            headers["Host"] = f"127.0.0.1:{target_port}"
            if body is not None:
                headers["Content-Length"] = str(len(body))
            connection = http.client.HTTPConnection("127.0.0.1", target_port, timeout=30)
            try:
                connection.request(self.command, self.path, body=body, headers=headers)
                response = connection.getresponse()
                response_body = response.read()
                self.send_response(response.status, response.reason)
                for name, value in response.getheaders():
                    if name.lower() not in hop_by_hop | {"content-length"}:
                        self.send_header(name, value)
                self.send_header("Content-Length", str(len(response_body)))
                self.send_header("Connection", "close")
                self.end_headers()
                if response_body:
                    self.wfile.write(response_body)
            except OSError:
                self.send_response(502)
                self.send_header("Content-Length", "0")
                self.send_header("Connection", "close")
                self.end_headers()
            finally:
                connection.close()

        do_GET = forward
        do_POST = forward
        do_PUT = forward
        do_DELETE = forward
        do_OPTIONS = forward

    return Handler


def cross_origin_handler() -> type[http.server.BaseHTTPRequestHandler]:
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, _format: str, *_args: Any) -> None:
            return

        def do_GET(self) -> None:  # noqa: N802
            body = b"<!doctype html><meta charset=utf-8><title>R9.7 cross-origin fixture</title>"
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header(
                "Content-Security-Policy",
                "default-src 'self'; connect-src https://minimal.cyder-r97.test:* https://full.cyder-r97.test:*",
            )
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)

    return Handler


def serve_fixture(config_path: pathlib.Path) -> int:
    config = json.loads(config_path.read_text())
    cert = config["certificate"]
    key = config["private_key"]
    state = FixtureState(config["control_token"], "host.docker.internal", config["upstream_port"])
    servers: list[http.server.ThreadingHTTPServer] = []
    threads: list[threading.Thread] = []

    upstream = http.server.ThreadingHTTPServer(("0.0.0.0", config["upstream_port"]), upstream_handler(state))
    servers.append(upstream)
    for proxy in config["tls_proxies"]:
        server = http.server.ThreadingHTTPServer(
            ("127.0.0.1", proxy["listen_port"]), proxy_handler(proxy["target_port"])
        )
        context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
        context.load_cert_chain(certfile=cert, keyfile=key)
        server.socket = context.wrap_socket(server.socket, server_side=True)
        servers.append(server)
    cross = http.server.ThreadingHTTPServer(
        ("127.0.0.1", config["cross_origin_port"]), cross_origin_handler()
    )
    cross_context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    cross_context.load_cert_chain(certfile=cert, keyfile=key)
    cross.socket = cross_context.wrap_socket(cross.socket, server_side=True)
    servers.append(cross)

    stopping = threading.Event()

    def stop(_signum: int, _frame: Any) -> None:
        stopping.set()

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    for server in servers:
        thread = threading.Thread(target=server.serve_forever, daemon=True)
        thread.start()
        threads.append(thread)
    write_private_json(pathlib.Path(config["ready_file"]), {"ready": True, "pid": os.getpid()})
    while not stopping.wait(0.25):
        pass
    for server in servers:
        server.shutdown()
        server.server_close()
    for thread in threads:
        thread.join(timeout=5)
    return 0


@dataclass
class Instance:
    layout: str
    role: str
    project: str
    app_port: int
    origin: str
    browser_origin: str
    directory: pathlib.Path
    data_dir: pathlib.Path
    env_file: pathlib.Path
    override_file: pathlib.Path
    compose_file: pathlib.Path
    config_file: pathlib.Path
    secrets: dict[str, str]
    bucket: str | None = None

    def compose(self, *arguments: str, timeout: int = 360) -> subprocess.CompletedProcess[bytes]:
        return run_command(
            [
                "docker",
                "compose",
                "--project-name",
                self.project,
                "--env-file",
                str(self.env_file),
                "-f",
                str(self.compose_file),
                "-f",
                str(self.override_file),
                *arguments,
            ],
            cwd=self.directory,
            timeout=timeout,
            sensitive=self.secrets.values(),
        )


@dataclass
class RuntimeHarness:
    output_dir: pathlib.Path
    layouts: list[str]
    image: str
    keep_for_browser: bool
    run_id: str = field(default_factory=lambda: f"{int(time.time())}-{secrets.token_hex(4)}")
    known_secrets: list[str] = field(default_factory=list)
    resources: dict[str, Any] = field(default_factory=dict)
    report: dict[str, Any] = field(default_factory=dict)
    fixture_process: subprocess.Popen[bytes] | None = None
    fixture_log: Any | None = None
    fixture_config: dict[str, Any] = field(default_factory=dict)
    ca_cert: pathlib.Path | None = None
    legacy_package: pathlib.Path | None = None

    def initialize(self) -> None:
        if self.output_dir.exists():
            entries = list(self.output_dir.iterdir())
            if entries:
                raise HarnessError(
                    f"output directory is not empty; run --cleanup or choose another path: {self.output_dir}"
                )
        private_directory(self.output_dir)
        private_directory(self.output_dir / "work")
        private_directory(self.output_dir / "secrets")
        private_directory(self.output_dir / "evidence")
        image = inspect_image(self.image)
        if image["architecture"] != "amd64" or image["os"] != "linux":
            raise HarnessError("validation image must be linux/amd64")
        self.report = {
            "schema": REPORT_SCHEMA,
            "run_id": self.run_id,
            "started_at": int(time.time()),
            "source": source_identity(),
            "image": image,
            "layouts": {},
            "accepted_risks": ["MinIO OSS fixed deployment image findings remain explicitly accepted and unfixed"],
        }
        self.resources = {
            "schema": RESOURCE_SCHEMA,
            "run_id": self.run_id,
            "output_dir": str(self.output_dir.resolve()),
            "fixture": None,
            "compose_instances": [],
            "cleaned": False,
        }
        legacy_package = self.output_dir / "secrets" / "resource-v1-fixed.cyderpc"
        ensure_private_file(legacy_package, bytes.fromhex(RESOURCE_V1_FIXTURE.read_text().strip()))
        self.legacy_package = legacy_package
        write_private_json(self.output_dir / "resource-manifest.json", self.resources)

    def generate_certificate(self) -> tuple[pathlib.Path, pathlib.Path, str]:
        secret_dir = self.output_dir / "secrets" / "tls"
        private_directory(secret_dir)
        ca_key = secret_dir / "ca.key"
        ca_cert = secret_dir / "ca.crt"
        server_key = secret_dir / "server.key"
        server_csr = secret_dir / "server.csr"
        server_cert = secret_dir / "server.crt"
        ext = secret_dir / "server.ext"
        ensure_private_file(
            ext,
            b"basicConstraints=critical,CA:FALSE\n"
            b"keyUsage=critical,digitalSignature,keyEncipherment\n"
            b"subjectAltName=IP:127.0.0.1,DNS:localhost,DNS:minimal.cyder-r97.test,DNS:full.cyder-r97.test,DNS:origin.cyder-r97.test\n"
            b"extendedKeyUsage=serverAuth\n",
        )
        run_command(
            [
                "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
                "-days", "2", "-subj", "/CN=Cyder R9.7 Test CA",
                "-addext", "basicConstraints=critical,CA:TRUE",
                "-addext", "keyUsage=critical,keyCertSign,cRLSign",
                "-keyout", str(ca_key), "-out", str(ca_cert),
            ],
            timeout=60,
        )
        run_command(
            ["openssl", "req", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=127.0.0.1", "-keyout", str(server_key), "-out", str(server_csr)],
            timeout=60,
        )
        run_command(
            ["openssl", "x509", "-req", "-in", str(server_csr), "-CA", str(ca_cert), "-CAkey", str(ca_key), "-CAcreateserial", "-days", "2", "-extfile", str(ext), "-out", str(server_cert)],
            timeout=60,
        )
        public_pem = run_command(
            ["openssl", "x509", "-in", str(server_cert), "-pubkey", "-noout"], timeout=30
        ).stdout
        public_der = run_command(
            ["openssl", "pkey", "-pubin", "-outform", "DER"], input_bytes=public_pem, timeout=30
        ).stdout
        spki = base64.b64encode(hashlib.sha256(public_der).digest()).decode()
        for path in [ca_key, ca_cert, server_key, server_csr, server_cert, ext]:
            path.chmod(0o600)
        self.ca_cert = ca_cert
        return server_cert, server_key, spki

    def start_fixture(self, layout_ports: Mapping[str, tuple[int, int]]) -> dict[str, Any]:
        certificate, private_key, spki = self.generate_certificate()
        upstream_port = reserve_port()
        cross_origin_port = reserve_port()
        ready_file = self.output_dir / "work" / "fixture-ready.json"
        config_path = self.output_dir / "secrets" / "fixture-config.json"
        control_token = random_hex(24)
        self.known_secrets.append(control_token)
        config = {
            "certificate": str(certificate),
            "private_key": str(private_key),
            "control_token": control_token,
            "upstream_port": upstream_port,
            "cross_origin_port": cross_origin_port,
            "ready_file": str(ready_file),
            "tls_proxies": [
                {"label": layout, "target_port": ports[0], "listen_port": ports[1]}
                for layout, ports in layout_ports.items()
            ],
        }
        write_private_json(config_path, config)
        log_path = self.output_dir / "evidence" / "fixture.log"
        self.fixture_log = log_path.open("wb")
        log_path.chmod(0o600)
        self.fixture_process = subprocess.Popen(
            [sys.executable, str(pathlib.Path(__file__).resolve()), "--fixture-server", str(config_path)],
            stdout=self.fixture_log,
            stderr=subprocess.STDOUT,
            start_new_session=True,
        )
        deadline = time.monotonic() + 20
        while time.monotonic() < deadline:
            if ready_file.exists():
                break
            if self.fixture_process.poll() is not None:
                raise HarnessError("local TLS/upstream fixture exited before readiness")
            time.sleep(0.1)
        else:
            raise HarnessError("local TLS/upstream fixture readiness timed out")
        fixture = {
            "pid": self.fixture_process.pid,
            "pid_start_ticks": proc_start_ticks(self.fixture_process.pid),
            "config_path": str(config_path),
            "log_path": str(log_path),
            "upstream_port": upstream_port,
            "cross_origin_port": cross_origin_port,
            "ca_cert": str(self.ca_cert),
            "certificate": str(certificate),
            "certificate_spki_sha256": spki,
        }
        self.resources["fixture"] = fixture
        write_private_json(self.output_dir / "resource-manifest.json", self.resources)
        self.fixture_config = config
        return fixture

    def prepare_instance(
        self,
        layout: str,
        role: str,
        app_port: int,
        origin: str,
        browser_origin: str,
        baseline: bool,
    ) -> Instance:
        directory = self.output_dir / "work" / layout / role
        data_dir = directory / "data"
        for path in [directory, data_dir, data_dir / "config", data_dir / "db", data_dir / "artifacts"]:
            private_directory(path)
        config_file = data_dir / "config" / "config.yaml"
        env_file = directory / ".env"
        override_file = directory / "compose.r97.yaml"
        compose_file = ROOT / "deploy" / layout / "compose.yaml"
        suffix = f"{layout}-{role}-{self.run_id}".lower().replace("_", "-")
        project = (PROJECT_PREFIX + suffix)[:62].rstrip("-")
        values = {
            "jwt": base64.urlsafe_b64encode(secrets.token_bytes(48)).decode().rstrip("="),
            "encryption": random_hex(32),
            "manager_password": f"R97-{layout}-{role}-{random_hex(18)}",
            "provider_secret": f"r97-provider-{random_hex(18)}",
            "portable_passphrase": f"R97 portable {random_hex(20)}",
            "metrics_secret": f"r97-metrics-{random_hex(18)}",
        }
        bucket: str | None = None
        if layout == "full":
            values.update(
                {
                    "postgres": random_hex(24),
                    "redis": random_hex(24),
                    "minio": random_hex(24),
                }
            )
            bucket = f"cyder-r97-{secrets.token_hex(5)}"
        self.known_secrets.extend(values.values())
        db_url = "/data/cyder/db/cyder.sqlite"
        if layout == "full":
            db_url = (
                f"postgres://cyder-api:{values['postgres']}@postgres:5432/cyder-api"
            )
        config_lines = [
            "host: 0.0.0.0",
            "port: 8000",
            "base_path: /ai",
            f"jwt_secret: '{values['jwt']}'",
            f"db_url: '{db_url}'",
            "prometheus:",
            "  enabled: true",
            f"  secret: '{values['metrics_secret']}'",
            "request_artifact:",
            "  backend:",
        ]
        if layout == "minimal":
            config_lines.extend(
                [
                    "    type: LOCAL",
                    "    root: /data/cyder/artifacts",
                    "    min_free_bytes: 1",
                    "    min_free_percent: 1",
                    "cache:",
                    "  catalog:",
                    "    backend: memory",
                    "runtime_state:",
                    "  backend: memory",
                ]
            )
        else:
            config_lines.extend(
                [
                    "    type: S3",
                    "    endpoint_url: http://minio:9000",
                    "    region: us-east-1",
                    f"    bucket: '{bucket}'",
                    "    key_prefix: null",
                    "    access_key_id: cyder-api",
                    f"    secret_access_key: '{values['minio']}'",
                    "redis:",
                    f"  url: 'redis://default:{values['redis']}@redis:6379/0'",
                    "  pool_size: 5",
                    f"  key_prefix: 'r97:{self.run_id}:{layout}:{role}:'",
                    "cache:",
                    "  catalog:",
                    "    backend: redis",
                    "    redis:",
                    "      key_prefix: 'cache:'",
                    "runtime_state:",
                    "  backend: redis",
                    "  redis:",
                    "    key_prefix: 'runtime:'",
                    "  fallback_to_memory: false",
                ]
            )
        config_lines.extend(
            [
                "secret_encryption:",
                "  downstream_mode: recoverable",
                f"  encryption_key: '{values['encryption']}'",
                "shutdown:",
                "  request_grace_seconds: 10",
                "  force_cancel_grace_seconds: 5",
                "  total_timeout_seconds: 30",
            ]
        )
        ensure_private_file(config_file, ("\n".join(config_lines) + "\n").encode())
        env_lines = [
            f"COMPOSE_PROJECT_NAME={project}",
            f"CYDER_HTTP_PORT=127.0.0.1:{app_port}",
            f"CYDER_DATA_PATH={data_dir}",
            f"CYDER_USER={os.getuid()}:{os.getgid()}",
            "CYDER_RESTART_POLICY=no",
            "CYDER_STOP_GRACE_PERIOD=35s",
            f"CYDER_MANAGER_AUTH_BROWSER_ORIGIN={browser_origin}",
        ]
        if layout == "full":
            env_lines.extend(
                [
                    "POSTGRES_DB=cyder-api",
                    "POSTGRES_USER=cyder-api",
                    f"POSTGRES_PASSWORD={values['postgres']}",
                    f"REDIS_PASSWORD={values['redis']}",
                    "MINIO_ROOT_USER=cyder-api",
                    f"MINIO_ROOT_PASSWORD={values['minio']}",
                    f"MINIO_BUCKET={bucket}",
                    f"MC_IMAGE={MC_IMAGE}",
                ]
            )
        ensure_private_file(env_file, ("\n".join(env_lines) + "\n").encode())
        override = {
            "services": {
                "cyder-api": {
                    "image": self.image,
                    "extra_hosts": ["host.docker.internal:host-gateway"],
                }
            }
        }
        ensure_private_file(override_file, (json.dumps(override, indent=2) + "\n").encode())
        instance = Instance(
            layout=layout,
            role=role,
            project=project,
            app_port=app_port,
            origin=origin,
            browser_origin=browser_origin,
            directory=directory,
            data_dir=data_dir,
            env_file=env_file,
            override_file=override_file,
            compose_file=compose_file,
            config_file=config_file,
            secrets=values,
            bucket=bucket,
        )
        entry = {
            "layout": layout,
            "role": role,
            "project": project,
            "directory": str(directory),
            "compose_file": str(compose_file),
            "override_file": str(override_file),
            "env_file": str(env_file),
            "active": False,
        }
        self.resources["compose_instances"].append(entry)
        write_private_json(self.output_dir / "resource-manifest.json", self.resources)
        if baseline:
            if layout == "minimal":
                self.install_sqlite_baseline(instance)
        return instance

    def install_sqlite_baseline(self, instance: Instance) -> None:
        database = instance.data_dir / "db" / "cyder.sqlite"
        connection = sqlite3.connect(database)
        try:
            connection.executescript(SQLITE_BASELINE.read_text())
            connection.executescript(
                f"""
                CREATE TABLE __diesel_schema_migrations (
                    version VARCHAR(50) PRIMARY KEY NOT NULL,
                    run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
                );
                INSERT INTO __diesel_schema_migrations(version) VALUES ('{BASELINE_VERSION}');
                INSERT INTO portable_config_import_receipt VALUES
                    ('123e4567-e89b-42d3-a456-426614174091', X'{"01" * 32}', 1, 1, 1, 2, 1, '{{}}', X'{"11" * 32}'),
                    ('123e4567-e89b-42d3-a456-426614174092', X'{"02" * 32}', 1, 2, 1, 2, 1, '{{}}', X'{"22" * 32}');
                """
            )
            connection.commit()
        finally:
            connection.close()
        database.chmod(0o600)

    def install_postgres_baseline(self, instance: Instance) -> None:
        sql = POSTGRES_BASELINE.read_text() + f"""
        CREATE TABLE __diesel_schema_migrations (
            version VARCHAR(50) PRIMARY KEY NOT NULL,
            run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        INSERT INTO __diesel_schema_migrations(version) VALUES ('{BASELINE_VERSION}');
        INSERT INTO portable_config_import_receipt VALUES
            ('123e4567-e89b-42d3-a456-426614174091', decode('{"01" * 32}', 'hex'), 1, 1, 1, 2, 1, '{{}}', decode('{"11" * 32}', 'hex')),
            ('123e4567-e89b-42d3-a456-426614174092', decode('{"02" * 32}', 'hex'), 1, 2, 1, 2, 1, '{{}}', decode('{"22" * 32}', 'hex'));
        """
        run_command(
            [
                "docker",
                "compose",
                "--project-name",
                instance.project,
                "--env-file",
                str(instance.env_file),
                "-f",
                str(instance.compose_file),
                "-f",
                str(instance.override_file),
                "exec",
                "-T",
                "postgres",
                "psql",
                "-U",
                "cyder-api",
                "-d",
                "cyder-api",
                "-v",
                "ON_ERROR_STOP=1",
            ],
            cwd=instance.directory,
            input_bytes=sql.encode(),
            timeout=240,
            sensitive=instance.secrets.values(),
        )

    def create_bucket(self, instance: Instance) -> None:
        assert instance.layout == "full" and instance.bucket is not None
        network = f"{instance.project}_default"
        host = f"http://cyder-api:{instance.secrets['minio']}@minio:9000"
        run_command(
            [
                "docker",
                "run",
                "--rm",
                "--network",
                network,
                "--env",
                f"MC_HOST_cyder={host}",
                MC_IMAGE,
                "mb",
                "--ignore-existing",
                f"cyder/{instance.bucket}",
            ],
            timeout=120,
            sensitive=instance.secrets.values(),
        )

    def mark_active(self, instance: Instance, active: bool) -> None:
        for entry in self.resources["compose_instances"]:
            if entry["project"] == instance.project:
                entry["active"] = active
        write_private_json(self.output_dir / "resource-manifest.json", self.resources)

    def wait_container_healthy(self, instance: Instance, service: str, timeout: int = 180) -> None:
        container = instance.compose("ps", "-q", service, timeout=30).stdout.strip().decode()
        if not container:
            raise HarnessError(f"{instance.project}/{service} has no container")
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            raw = run_command(
                ["docker", "inspect", container, "--format", "{{json .State}}"], timeout=30
            ).stdout
            state = json.loads(raw)
            if state.get("Health", {}).get("Status") == "healthy":
                return
            if state.get("Status") in {"exited", "dead"}:
                raise HarnessError(f"{instance.project}/{service} exited before healthy")
            time.sleep(1)
        raise HarnessError(f"{instance.project}/{service} health timed out")

    def start_instance(self, instance: Instance, baseline: bool) -> None:
        instance.compose("config", "--quiet", timeout=60)
        run_command(
            [
                "docker",
                "run",
                "--rm",
                "--network",
                "none",
                "--read-only",
                "--user",
                f"{os.getuid()}:{os.getgid()}",
                "--mount",
                f"type=bind,src={instance.config_file},dst=/input/config.yaml,readonly",
                "--env",
                "CYDER_CONFIG_PATH=/input/config.yaml",
                self.image,
                "check",
                "config",
            ],
            timeout=90,
            sensitive=instance.secrets.values(),
        )
        if instance.layout == "full":
            instance.compose("up", "-d", "postgres", "redis", "minio", timeout=240)
            self.mark_active(instance, True)
            self.wait_container_healthy(instance, "postgres")
            self.wait_container_healthy(instance, "redis")
            if baseline:
                self.install_postgres_baseline(instance)
            self.create_bucket(instance)
            instance.compose("up", "-d", "cyder-api", timeout=240)
        else:
            instance.compose("up", "-d", "cyder-api", timeout=240)
            self.mark_active(instance, True)
        self.wait_container_healthy(instance, "cyder-api", timeout=300)

    def stop_instance(self, instance: Instance, remove: bool) -> None:
        with contextlib.suppress(HarnessError):
            if remove:
                instance.compose("down", "--volumes", "--remove-orphans", timeout=180)
                self.mark_active(instance, False)
            else:
                instance.compose("stop", "--timeout", "35", "cyder-api", timeout=90)

    def migration_projection(self, instance: Instance) -> dict[str, int]:
        query = (
            "SELECT "
            "(SELECT COUNT(*) FROM portable_config_import_receipt WHERE resource_schema_version=1),"
            "(SELECT COUNT(*) FROM portable_config_import_receipt WHERE resource_schema_version=2),"
            f"(SELECT COUNT(*) FROM __diesel_schema_migrations WHERE version='{R97_VERSION}')"
        )
        if instance.layout == "minimal":
            database = instance.data_dir / "db" / "cyder.sqlite"
            connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
            try:
                row = connection.execute(query).fetchone()
            finally:
                connection.close()
        else:
            result = instance.compose(
                "exec", "-T", "postgres", "psql", "-U", "cyder-api", "-d", "cyder-api", "-At", "-F", ",", "-c", query, timeout=60
            )
            row = tuple(int(value) for value in result.stdout.decode().strip().split(","))
        if row != (0, 1, 1):
            raise HarnessError(f"{instance.layout} mixed receipt migration projection was {row}")
        return {"v1_receipts": row[0], "v2_receipts": row[1], "r97_migration_rows": row[2]}

    def bootstrap_and_enroll(self, client: ApiClient, password: str) -> tuple[str, int]:
        status = client.expect_json("GET", "/ai/manager/api/auth/bootstrap/status")
        if status.get("state") != "uninitialized":
            raise HarnessError("fresh Manager target was not uninitialized")
        bootstrap = client.expect_json(
            "POST", "/ai/manager/api/auth/bootstrap", json_body={"password": password}
        )
        client.access_token = bootstrap["access_token"]
        setup = client.expect_json(
            "POST",
            "/ai/manager/api/auth/totp/enroll/start",
            json_body={"current_password": password},
            authenticated=True,
        )
        counter = totp_counter()
        confirmed = client.expect_json(
            "POST",
            "/ai/manager/api/auth/totp/enroll/confirm",
            json_body={"setup_challenge": setup["setup_challenge"], "totp_code": totp_code(setup["manual_secret"], counter)},
            authenticated=True,
        )
        client.access_token = confirmed["access_token"]
        return setup["manual_secret"], counter

    def create_configuration(self, client: ApiClient, instance: Instance) -> tuple[str, str]:
        upstream_base = (
            f"http://host.docker.internal:{self.fixture_config['upstream_port']}/"
            f"{self.fixture_config['control_token']}/v1"
        )
        provider = client.request(
            "POST",
            "/ai/manager/api/provider/bootstrap",
            json_body={
                "channel_type": "OPENAI_COMPATIBLE",
                "channel_config": {
                    "channel_type": "OPENAI_COMPATIBLE",
                    "config": {"base_url": upstream_base, "use_proxy": False, "generation_api_policy": {"default_api": "chat_completions", "disabled_apis": []}},
                },
                "credential": instance.secrets["provider_secret"],
                "credential_description": "R9.7 isolated runtime fixture",
                "name": f"R9.7 {instance.layout} provider",
                "provider_key": f"r97-{instance.layout}-provider",
                "perform_check": False,
            },
            authenticated=True,
        )
        if provider.status != 200:
            raise HarnessError(f"provider bootstrap failed: HTTP {provider.status}")
        if provider.header("Cache-Control") != "no-store":
            raise HarnessError("Manager provider mutation was not no-store")
        provider_id = provider.json()["data"]["provider"]["id"]
        model = client.request(
            "POST",
            "/ai/manager/api/model/",
            json_body={
                "provider_id": provider_id,
                "public_name": f"r97-{instance.layout}-model",
                "upstream_model_name": "r97-upstream-model",
                "capabilities": ["CONVERSATION"],
                "default_image_tool_model_id": None,
                "is_enabled": True,
                "direct_access_enabled": True,
                "billing_profiles": [
                    {
                        "scene": "CONVERSATION",
                        "mode": "FREE",
                        "rate_card_id": None,
                    }
                ],
            },
            authenticated=True,
        )
        if model.status != 200 or model.header("Cache-Control") != "no-store":
            raise HarnessError(f"Model create failed or cacheable: HTTP {model.status}")
        created = client.request(
            "POST",
            "/ai/manager/api/api_key",
            json_body={
                "name": f"r97-{instance.layout}-key",
                "description": "R9.7 runtime downstream key",
                "default_action": "ALLOW",
                "is_enabled": True,
                "expires_at": None,
                "rate_limit_rpm": 120,
                "max_concurrent_requests": 4,
                "quota_daily_requests": 1000,
                "quota_daily_tokens": 100000,
                "quota_monthly_tokens": 1000000,
                "acl_rules": None,
                "credit_account": {
                    "currency_code": "CNY",
                    "opening_balance_micros": 0,
                    "replenishment_plan": None,
                },
            },
            authenticated=True,
        )
        if created.status != 200 or created.header("Cache-Control") != "no-store":
            raise HarnessError(f"API key create failed or cacheable: HTTP {created.status}")
        data = created.json()["data"]
        api_key = data["reveal"]["api_key"]
        self.known_secrets.append(api_key)
        return api_key, f"r97-{instance.layout}-provider/r97-{instance.layout}-model"

    def proxy_request(
        self,
        base_url: str,
        method: str,
        path: str,
        body: Any,
        headers: Mapping[str, str],
        expected: int = 200,
    ) -> HttpResponse:
        context = ssl.create_default_context(cafile=str(self.ca_cert))
        opener = urllib.request.build_opener(urllib.request.HTTPSHandler(context=context))
        payload = json.dumps(body, separators=(",", ":")).encode()
        request = urllib.request.Request(
            base_url + path,
            data=payload,
            headers={"Content-Type": "application/json", **headers},
            method=method,
        )
        try:
            with opener.open(request, timeout=45) as response:
                result = HttpResponse(response.status, dict(response.headers.items()), response.read())
        except urllib.error.HTTPError as error:
            result = HttpResponse(error.code, dict(error.headers.items()), error.read())
        if result.status != expected:
            stable_code = None
            safe_message = None
            with contextlib.suppress(HarnessError, IndexError, KeyError, TypeError):
                payload = result.json()
                stable_code = payload.get("error", {}).get("code")
                safe_message = payload.get("error", {}).get("message")
                if stable_code is None:
                    stable_code = (
                        payload.get("error", {})
                        .get("details", [{}])[0]
                        .get("metadata", {})
                        .get("cyder_code")
                    )
            if isinstance(safe_message, str):
                for secret in self.known_secrets:
                    safe_message = safe_message.replace(secret, "<redacted>")
                safe_message = safe_message[:300]
            raise HarnessError(
                f"proxy request {urllib.parse.urlsplit(path).path} returned HTTP "
                f"{result.status}, expected {expected}, code={stable_code}, message={safe_message}"
            )
        return result

    def exercise_protocols(self, base_url: str, api_key: str, model: str) -> list[str]:
        cases = [
            (
                "/ai/openai/v1/chat/completions",
                {"model": model, "messages": [{"role": "user", "content": "openai runtime"}]},
                {"Authorization": f"Bearer {api_key}"},
            ),
            (
                "/ai/responses",
                {"model": model, "input": "responses runtime"},
                {"Authorization": f"Bearer {api_key}"},
            ),
            (
                "/ai/anthropic/v1/messages",
                {"model": model, "max_tokens": 16, "messages": [{"role": "user", "content": "anthropic runtime"}]},
                {"x-api-key": api_key, "anthropic-version": "2023-06-01"},
            ),
            (
                f"/ai/gemini/v1beta/models/{urllib.parse.quote(model, safe='')}:generateContent?key={urllib.parse.quote(api_key, safe='')}",
                {"contents": [{"role": "user", "parts": [{"text": "gemini runtime"}]}]},
                {},
            ),
        ]
        request_ids: list[str] = []
        for path, body, headers in cases:
            response = self.proxy_request(base_url, "POST", path, body, headers)
            request_id = response.header("X-Request-ID")
            if not request_id:
                raise HarnessError(f"proxy response for {path} omitted X-Request-ID")
            request_ids.append(request_id)
        stream = self.proxy_request(
            base_url,
            "POST",
            "/ai/openai/v1/chat/completions",
            {"model": model, "messages": [{"role": "user", "content": "stream runtime"}], "stream": True},
            {"Authorization": f"Bearer {api_key}"},
        )
        if b"data:" not in stream.body:
            raise HarnessError("short OpenAI stream did not return SSE data")
        stream_id = stream.header("X-Request-ID")
        if not stream_id:
            raise HarnessError("short stream omitted X-Request-ID")
        request_ids.append(stream_id)
        return request_ids

    def fixture_status(self) -> dict[str, Any]:
        url = (
            f"http://127.0.0.1:{self.fixture_config['upstream_port']}/__status/"
            f"{self.fixture_config['control_token']}"
        )
        with urllib.request.urlopen(url, timeout=10) as response:
            return json.load(response)

    def verify_redirect_boundary(self, base_url: str, api_key: str, model: str) -> None:
        before = self.fixture_status()
        response = self.proxy_request(
            base_url,
            "POST",
            "/ai/openai/v1/chat/completions",
            {"model": model, "messages": [{"role": "user", "content": "R97_REDIRECT"}]},
            {"Authorization": f"Bearer {api_key}"},
            expected=502,
        )
        if response.status != 502:
            raise HarnessError("redirect refusal did not use the gateway upstream error response")
        after = self.fixture_status()
        if after["redirect_responses"] != before["redirect_responses"] + 1:
            raise HarnessError("redirect fixture was not reached exactly once")
        if after["redirect_capture_requests"] != before["redirect_capture_requests"]:
            raise HarnessError("upstream redirect was followed and reached the credential capture target")

    def verify_artifact(self, client: ApiClient, request_id: str, model: str) -> dict[str, Any]:
        path = f"/ai/manager/api/request-records/{request_id}/artifacts"
        deadline = time.monotonic() + 20
        metadata: Any = None
        while time.monotonic() < deadline:
            response = client.request("GET", path, authenticated=True)
            if response.status == 200:
                metadata = response.json()["data"]
                break
            time.sleep(0.25)
        if metadata is None:
            raise HarnessError("Artifact metadata did not become readable")
        artifacts = metadata.get("artifacts") or []
        if len(artifacts) != 4 or any(item.get("object_state") != "PRESENT" for item in artifacts):
            raise HarnessError("expected four PRESENT Artifact stages")
        content_path = path + "/downstream-request/content"
        anonymous = ApiClient(client.base_url, client.origin, self.ca_cert).request(
            "GET", content_path
        )
        if anonymous.status != 401 or anonymous.header("Cache-Control") != "no-store":
            raise HarnessError("anonymous Artifact content was not rejected no-store")
        content = client.request(
            "GET",
            content_path,
            authenticated=True,
            headers={"Accept-Encoding": "gzip"},
        )
        if content.status != 200 or content.header("Cache-Control") != "no-store":
            raise HarnessError("authorized Artifact content was not successful no-store")
        try:
            plaintext = gzip.decompress(content.body)
        except OSError as error:
            raise HarnessError("Artifact content was not stored gzip") from error
        if model.encode() not in plaintext:
            raise HarnessError("Artifact content did not match the downstream request")
        serialized = json.dumps(metadata, separators=(",", ":"))
        for forbidden in ("object_key", "absolute_path", "secret_access_key", "credential"):
            if forbidden in serialized.lower():
                raise HarnessError(f"Artifact metadata exposed forbidden field {forbidden}")
        return {"request_id": request_id, "stages": len(artifacts), "content_bytes": len(plaintext)}

    def export_portable(self, client: ApiClient, instance: Instance) -> pathlib.Path:
        response = client.request(
            "POST",
            "/ai/manager/api/portable-config/export",
            json_body={"passphrase": instance.secrets["portable_passphrase"]},
            authenticated=True,
        )
        if response.status != 200 or response.header("Cache-Control") != "no-store":
            raise HarnessError(f"Portable export failed or cacheable: HTTP {response.status}")
        if not response.body.startswith(b"CYDERPC1"):
            raise HarnessError("Portable export did not return a V1 container")
        package = self.output_dir / "secrets" / f"{instance.layout}-portable.cyderpc"
        ensure_private_file(package, response.body)
        return package

    def import_portable(self, client: ApiClient, instance: Instance, package: pathlib.Path) -> dict[str, Any]:
        package_bytes = package.read_bytes()
        passphrase = instance.secrets["portable_passphrase"]
        # The source and target use the same per-layout passphrase only through this explicit handoff.
        preview_body, preview_type = multipart(
            [("file", "runtime.cyderpc", package_bytes), ("passphrase", None, passphrase.encode())]
        )
        preview = client.expect_json(
            "POST",
            "/ai/manager/api/portable-config/import/preview",
            raw_body=preview_body,
            content_type=preview_type,
            authenticated=True,
        )
        if preview.get("state") != "READY_TO_APPLY" or preview.get("configuration_target_eligibility") != "CLEAN":
            raise HarnessError("Portable preview did not recognize a clean target")
        fields = [
            ("file", "runtime.cyderpc", package_bytes),
            ("passphrase", None, passphrase.encode()),
            ("preview_contract_version", None, str(preview["preview_contract_version"]).encode()),
            ("manifest_id", None, preview["manifest_id"].encode()),
            ("package_digest", None, preview["package_digest"].encode()),
            ("plan_fingerprint", None, preview["plan_fingerprint"].encode()),
        ]
        apply_body, apply_type = multipart(fields)
        applied = client.expect_json(
            "POST",
            "/ai/manager/api/portable-config/import/apply",
            raw_body=apply_body,
            content_type=apply_type,
            authenticated=True,
        )
        if applied.get("outcome") != "APPLIED_RESTART_REQUIRED":
            raise HarnessError("Portable apply did not enter restart-required state")
        return {
            "preview_state": preview["state"],
            "target_eligibility": preview["configuration_target_eligibility"],
            "outcome": applied["outcome"],
        }

    def verify_runtime_surface(self, client: ApiClient, instance: Instance) -> dict[str, Any]:
        for path in ("/ai/health", "/ai/ready", "/ai/manager/ui"):
            response = client.request("GET", path)
            if response.status != 200:
                raise HarnessError(f"runtime surface {path} returned HTTP {response.status}")
        unauth_metrics = client.request("GET", "/metrics")
        auth_metrics = client.request(
            "GET",
            "/metrics",
            headers={"Authorization": f"Bearer {instance.secrets['metrics_secret']}"},
        )
        if unauth_metrics.status != 401 or auth_metrics.status != 200 or b"cyder_" not in auth_metrics.body:
            raise HarnessError("Prometheus dedicated Bearer boundary failed")
        container = instance.compose("ps", "-q", "cyder-api", timeout=30).stdout.strip().decode()
        inspect = json.loads(
            run_command(["docker", "inspect", container, "--format", "{{json .}}"], timeout=30).stdout
        )
        user = inspect["Config"].get("User")
        if not user or user.split(":", 1)[0] == "0":
            raise HarnessError("Cyder container is not configured with a numeric non-root user")
        if instance.layout == "full":
            for service in ("postgres", "redis", "minio"):
                dependency = instance.compose("ps", "-q", service, timeout=30).stdout.strip().decode()
                bindings = json.loads(
                    run_command(
                        ["docker", "inspect", dependency, "--format", "{{json .HostConfig.PortBindings}}"],
                        timeout=30,
                    ).stdout
                )
                if bindings:
                    raise HarnessError(f"full layout dependency {service} unexpectedly publishes a host port")
        config_mode = stat.S_IMODE(instance.config_file.stat().st_mode)
        dirs_private = all(
            stat.S_IMODE(path.stat().st_mode) & 0o077 == 0
            for path in [instance.data_dir, instance.data_dir / "config"]
        )
        if config_mode != 0o600 or not dirs_private:
            raise HarnessError("deployment Secret file/directory permissions are not private")
        return {"numeric_user": user, "config_mode": "0600", "dependency_ports_internal": True}

    def login_with_totp(
        self,
        instance: Instance,
        totp_secret: str,
        previous_counter: int,
    ) -> tuple[ApiClient, int]:
        client = ApiClient(instance.origin, instance.browser_origin, self.ca_cert)
        password_result = client.expect_json(
            "POST",
            "/ai/manager/api/auth/login/password",
            json_body={"password": instance.secrets["manager_password"]},
        )
        if password_result.get("state") != "totp_required":
            raise HarnessError("TOTP-enabled password login did not return a challenge")
        counter = wait_for_next_totp_step(previous_counter)
        access = client.expect_json(
            "POST",
            "/ai/manager/api/auth/login/totp",
            json_body={
                "login_challenge": password_result["login_challenge"],
                "totp_code": totp_code(totp_secret, counter),
            },
        )
        client.access_token = access["access_token"]
        return client, counter

    def verify_session_revoke(self, client: ApiClient) -> None:
        old_token = client.access_token
        logout = client.request(
            "POST", "/ai/manager/api/auth/logout", json_body={}, authenticated=True
        )
        if logout.status != 200:
            raise HarnessError("session logout failed")
        client.access_token = old_token
        rejected = client.request(
            "GET", "/ai/manager/api/system/overview", authenticated=True
        )
        if rejected.status != 401:
            raise HarnessError("revoked Manager session remained usable")

    def run_layout(self, layout: str, ports: tuple[int, int]) -> dict[str, Any]:
        app_port, tls_port = ports
        origin = f"https://127.0.0.1:{tls_port}"
        browser_origin = f"https://{layout}.cyder-r97.test:{tls_port}"
        cross_origin = f"https://origin.cyder-r97.test:{self.fixture_config['cross_origin_port']}"
        source = self.prepare_instance(
            layout, "source", app_port, origin, browser_origin, baseline=True
        )
        self.start_instance(source, baseline=True)
        source_client = ApiClient(origin, browser_origin, self.ca_cert)
        wrong_origin = source_client.request(
            "POST",
            "/ai/manager/api/auth/login/password",
            json_body={"password": "not-used"},
            origin=cross_origin,
        )
        if wrong_origin.status != 403 or any(
            name.lower() == "access-control-allow-origin" for name in wrong_origin.headers
        ):
            raise HarnessError("cross-origin Manager auth request was not rejected without CORS")
        migration = self.migration_projection(source)
        source_totp, _source_counter = self.bootstrap_and_enroll(
            source_client, source.secrets["manager_password"]
        )
        api_key, model = self.create_configuration(source_client, source)
        source_ids = self.exercise_protocols(origin, api_key, model)
        self.verify_redirect_boundary(origin, api_key, model)
        source_artifact = self.verify_artifact(source_client, source_ids[0], model)
        package = self.export_portable(source_client, source)
        package_passphrase = source.secrets["portable_passphrase"]
        self.stop_instance(source, remove=True)

        target = self.prepare_instance(
            layout, "target", app_port, origin, browser_origin, baseline=False
        )
        target.secrets["portable_passphrase"] = package_passphrase
        self.known_secrets.append(package_passphrase)
        self.start_instance(target, baseline=False)
        target_client = ApiClient(origin, browser_origin, self.ca_cert)
        target_totp, enrollment_counter = self.bootstrap_and_enroll(
            target_client, target.secrets["manager_password"]
        )
        imported = self.import_portable(target_client, target, package)
        target.compose("restart", "--timeout", "35", "cyder-api", timeout=120)
        self.wait_container_healthy(target, "cyder-api", timeout=300)
        expired_after_restart = target_client.request(
            "GET", "/ai/manager/api/system/overview", authenticated=True
        )
        if expired_after_restart.status != 401:
            raise HarnessError("pre-restart Manager access token unexpectedly survived restart")
        active_client, _login_counter = self.login_with_totp(
            target, target_totp, enrollment_counter
        )
        active_client.expect_json(
            "GET", "/ai/manager/api/portable-config/status", authenticated=True
        )
        request_ids = self.exercise_protocols(origin, api_key, model)
        self.verify_redirect_boundary(origin, api_key, model)
        artifact = self.verify_artifact(active_client, request_ids[0], model)
        runtime = self.verify_runtime_surface(active_client, target)
        records: dict[str, Any] = {}
        record_deadline = time.monotonic() + 20
        while time.monotonic() < record_deadline:
            records = active_client.expect_json(
                "GET", "/ai/manager/api/request-records?limit=20", authenticated=True
            )
            if len(records.get("items") or []) >= 6:
                break
            time.sleep(0.25)
        if len(records.get("items") or []) < 6:
            raise HarnessError("target RequestRecord page did not converge to all representative requests")
        status = active_client.expect_json(
            "GET", "/ai/manager/api/portable-config/status", authenticated=True
        )
        if status.get("activation_state") != "ACTIVE":
            raise HarnessError("Portable import was not active after restart")
        self.verify_session_revoke(active_client)
        # A bounded graceful stop/start verifies the product signal path without
        # changing the retained target identity.
        target.compose("stop", "--timeout", "35", "cyder-api", timeout=90)
        target.compose("start", "cyder-api", timeout=120)
        self.wait_container_healthy(target, "cyder-api", timeout=300)
        self.report["layouts"][layout] = {
            "migration": migration,
            "portable": imported | {"activation_state_after_restart": status["activation_state"]},
            "protocol_requests": 5,
            "redirect_followed": False,
            "source_artifact": source_artifact,
            "target_artifact": artifact,
            "request_record_count_lower_bound": len(records["items"]),
            "runtime": runtime,
            "manager": {
                "bootstrap": True,
                "totp_enabled": True,
                "password_totp_login": True,
                "single_session_revoked": True,
                "pre_restart_session_rejected": True,
            },
            "storage": "LOCAL" if layout == "minimal" else "S3",
        }
        self.stop_instance(target, remove=True)
        browser_target = self.prepare_instance(
            layout, "browser", app_port, origin, browser_origin, baseline=False
        )
        browser_target.secrets["portable_passphrase"] = package_passphrase
        self.start_instance(browser_target, baseline=False)
        browser_client = ApiClient(origin, browser_origin, self.ca_cert)
        browser_totp, _browser_counter = self.bootstrap_and_enroll(
            browser_client, browser_target.secrets["manager_password"]
        )
        browser = {
            "layout": layout,
            "base_url": browser_origin,
            "manager_ui_url": browser_origin + "/ai/manager/ui",
            "manager_password": browser_target.secrets["manager_password"],
            "totp_secret": browser_totp,
            "api_key": api_key,
            "model": model,
            "portable_package": str(package),
            "legacy_resource_v1_package": str(self.legacy_package),
            "portable_passphrase": package_passphrase,
            "project": browser_target.project,
        }
        return browser

    def assert_report_redacted(self) -> None:
        encoded = json.dumps(self.report, sort_keys=True)
        leaked = [secret for secret in self.known_secrets if secret and secret in encoded]
        if leaked:
            raise HarnessError("low-sensitivity runtime report contains a known test credential")

    def run(self) -> None:
        self.initialize()
        layout_ports = {layout: (reserve_port(), reserve_port()) for layout in self.layouts}
        fixture = self.start_fixture(layout_ports)
        browser_layouts = []
        try:
            for layout in self.layouts:
                browser_layouts.append(self.run_layout(layout, layout_ports[layout]))
            self.report["fixture"] = self.fixture_status()
            if self.report["fixture"]["redirect_capture_requests"] != 0:
                raise HarnessError("redirect capture endpoint received a request")
            self.report["finished_at"] = int(time.time())
            self.report["result"] = "passed"
            self.assert_report_redacted()
            write_private_json(self.output_dir / "runtime-report.json", self.report)
            if self.keep_for_browser:
                environment = {
                    "schema": BROWSER_SCHEMA,
                    "run_id": self.run_id,
                    "source": self.report["source"],
                    "image": self.report["image"],
                    "ca_certificate": fixture["ca_cert"],
                    "certificate_spki_sha256": fixture["certificate_spki_sha256"],
                    "cross_origin_url": f"https://origin.cyder-r97.test:{fixture['cross_origin_port']}",
                    "layouts": browser_layouts,
                }
                write_private_json(self.output_dir / "browser-environment.json", environment)
            else:
                cleanup_resources(self.output_dir, remove_sensitive=False)
        except BaseException:
            with contextlib.suppress(Exception):
                cleanup_resources(self.output_dir, remove_sensitive=False)
            raise
        finally:
            if self.fixture_log is not None:
                self.fixture_log.close()


def validate_cleanup_manifest(output_dir: pathlib.Path, manifest: dict[str, Any]) -> None:
    if manifest.get("schema") != RESOURCE_SCHEMA:
        raise HarnessError("cleanup refused an unknown resource manifest schema")
    if pathlib.Path(manifest.get("output_dir", "")).resolve() != output_dir.resolve():
        raise HarnessError("cleanup manifest output directory does not match the requested target")
    for entry in manifest.get("compose_instances", []):
        if not str(entry.get("project", "")).startswith(PROJECT_PREFIX):
            raise HarnessError("cleanup refused a Compose project outside the R9.7 namespace")
        for field_name in ("directory", "override_file", "env_file"):
            if not is_within(pathlib.Path(entry[field_name]), output_dir):
                raise HarnessError(f"cleanup refused out-of-tree {field_name}")


def cleanup_resources(output_dir: pathlib.Path, *, remove_sensitive: bool) -> None:
    manifest_path = output_dir / "resource-manifest.json"
    if not manifest_path.exists():
        if remove_sensitive:
            raise HarnessError(f"cleanup manifest is missing: {manifest_path}")
        return
    manifest = json.loads(manifest_path.read_text())
    validate_cleanup_manifest(output_dir, manifest)
    cleanup_failures: list[str] = []
    for entry in reversed(manifest.get("compose_instances", [])):
        if not entry.get("active"):
            continue
        directory = pathlib.Path(entry["directory"])
        if not directory.exists():
            cleanup_failures.append(str(entry["project"]))
            continue
        try:
            run_command(
                [
                    "docker",
                    "compose",
                    "--project-name",
                    entry["project"],
                    "--env-file",
                    entry["env_file"],
                    "-f",
                    entry["compose_file"],
                    "-f",
                    entry["override_file"],
                    "down",
                    "--volumes",
                    "--remove-orphans",
                ],
                cwd=directory,
                timeout=180,
            )
        except HarnessError:
            cleanup_failures.append(str(entry["project"]))
            continue
        entry["active"] = False
    fixture = manifest.get("fixture") or {}
    pid = fixture.get("pid")
    if isinstance(pid, int) and proc_start_ticks(pid) == fixture.get("pid_start_ticks"):
        try:
            command_line = pathlib.Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode()
        except (FileNotFoundError, PermissionError):
            command_line = ""
        if "--fixture-server" in command_line and fixture.get("config_path", "") in command_line:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(pid, signal.SIGTERM)
            deadline = time.monotonic() + 10
            while proc_start_ticks(pid) is not None and time.monotonic() < deadline:
                time.sleep(0.1)
    manifest["cleaned"] = not cleanup_failures
    timestamp = int(time.time())
    if cleanup_failures:
        manifest.pop("cleaned_at", None)
        manifest["cleanup_failed_at"] = timestamp
    else:
        manifest.pop("cleanup_failed_at", None)
        manifest["cleaned_at"] = timestamp
    write_private_json(manifest_path, manifest)
    if cleanup_failures:
        projects = ", ".join(sorted(cleanup_failures))
        raise HarnessError(
            f"cleanup incomplete for Compose projects: {projects}; retry with the preserved manifest"
        )
    if remove_sensitive:
        for child in (output_dir / "work", output_dir / "secrets"):
            if child.exists() and is_within(child, output_dir) and not child.is_symlink():
                shutil.rmtree(child)
        browser = output_dir / "browser-environment.json"
        if browser.exists() and not browser.is_symlink():
            browser.unlink()


def parse_args(argv: Sequence[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Run the isolated R9.7 deployment security acceptance")
    parser.add_argument("--layout", choices=("minimal", "full", "both"), default="both")
    parser.add_argument("--image")
    parser.add_argument("--output-dir", default=DEFAULT_OUTPUT)
    parser.add_argument("--keep-for-browser", action="store_true")
    parser.add_argument("--cleanup", action="store_true")
    parser.add_argument("--fixture-server", help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    if args.fixture_server:
        return args
    if args.cleanup:
        if args.image or args.keep_for_browser:
            parser.error("--cleanup cannot be combined with --image or --keep-for-browser")
    elif not args.image:
        parser.error("--image is required unless --cleanup is used")
    return args


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.fixture_server:
        return serve_fixture(pathlib.Path(args.fixture_server).resolve())
    output_dir = pathlib.Path(args.output_dir).expanduser().resolve()
    if output_dir == pathlib.Path("/") or output_dir == ROOT or is_within(ROOT, output_dir):
        raise HarnessError("output directory must be a dedicated path outside the repository")
    if args.cleanup:
        cleanup_resources(output_dir, remove_sensitive=True)
        print(f"R9.7 runtime resources cleaned: {output_dir}")
        return 0
    layouts = ["minimal", "full"] if args.layout == "both" else [args.layout]
    harness = RuntimeHarness(output_dir, layouts, args.image, args.keep_for_browser)
    harness.run()
    print(f"R9.7 runtime acceptance passed: {output_dir / 'runtime-report.json'}")
    if args.keep_for_browser:
        print(f"Browser environment retained: {output_dir / 'browser-environment.json'}")
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except HarnessError as error:
        print(f"R9.7 runtime acceptance failed: {error}", file=sys.stderr)
        raise SystemExit(1)
