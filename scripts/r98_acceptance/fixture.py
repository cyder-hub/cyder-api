"""Deterministic local OpenAI-compatible upstream used by R9.8."""

from __future__ import annotations

import http.server
import json
import os
import pathlib
import re
import signal
import sys
import threading
import time
import urllib.parse
from typing import Any

from .support import write_private_json


CORRELATION_RE = re.compile(r"r98-[a-z0-9-]{8,96}")


def find_correlation(value: Any) -> str | None:
    if isinstance(value, str):
        match = CORRELATION_RE.search(value)
        return match.group(0) if match else None
    if isinstance(value, dict):
        for child in value.values():
            found = find_correlation(child)
            if found:
                return found
    if isinstance(value, list):
        for child in value:
            found = find_correlation(child)
            if found:
                return found
    return None


class FixtureState:
    def __init__(self, token: str) -> None:
        self.token = token
        self.lock = threading.Lock()
        self.requests = 0
        self.in_flight = 0
        self.max_in_flight = 0
        self.stream_requests = 0
        self.client_disconnects = 0
        self.correlations: dict[str, int] = {}
        self.group_in_flight: dict[str, int] = {}
        self.group_max_in_flight: dict[str, int] = {}

    def started(self, correlation: str, stream: bool) -> None:
        with self.lock:
            self.requests += 1
            self.in_flight += 1
            self.max_in_flight = max(self.max_in_flight, self.in_flight)
            self.stream_requests += int(stream)
            self.correlations[correlation] = self.correlations.get(correlation, 0) + 1
            group = correlation.rsplit("-", 1)[0]
            self.group_in_flight[group] = self.group_in_flight.get(group, 0) + 1
            self.group_max_in_flight[group] = max(
                self.group_max_in_flight.get(group, 0), self.group_in_flight[group]
            )

    def finished(self, correlation: str) -> None:
        with self.lock:
            self.in_flight -= 1
            group = correlation.rsplit("-", 1)[0]
            self.group_in_flight[group] -= 1

    def disconnected(self) -> None:
        with self.lock:
            self.client_disconnects += 1

    def report(self) -> dict[str, Any]:
        with self.lock:
            return {
                "requests": self.requests,
                "in_flight": self.in_flight,
                "max_in_flight": self.max_in_flight,
                "stream_requests": self.stream_requests,
                "client_disconnects": self.client_disconnects,
                "correlations": dict(self.correlations),
                "group_in_flight": dict(self.group_in_flight),
                "group_max_in_flight": dict(self.group_max_in_flight),
            }


def handler(state: FixtureState) -> type[http.server.BaseHTTPRequestHandler]:
    class Handler(http.server.BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, _format: str, *_args: Any) -> None:
            return

        def send_json(self, status: int, value: Any) -> None:
            body = json.dumps(value, separators=(",", ":")).encode()
            self.send_response(status)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self) -> None:  # noqa: N802
            if self.path == f"/__status/{state.token}":
                self.send_json(200, state.report())
            elif self.path == f"/__ready/{state.token}":
                self.send_json(200, {"ready": True})
            else:
                self.send_json(404, {"error": "not found"})

        def do_POST(self) -> None:  # noqa: N802
            if urllib.parse.urlsplit(self.path).path != f"/{state.token}/v1/chat/completions":
                self.send_json(404, {"error": "not found"})
                return
            length = int(self.headers.get("Content-Length", "0"))
            try:
                payload = json.loads(self.rfile.read(length))
            except (json.JSONDecodeError, ValueError):
                self.send_json(400, {"error": "invalid request"})
                return
            correlation = find_correlation(payload)
            if not correlation:
                self.send_json(400, {"error": "missing controlled correlation"})
                return
            stream = payload.get("stream") is True
            state.started(correlation, stream)
            try:
                if stream:
                    if "-cancel-" in correlation:
                        self._hanging_response()
                    elif "-slow-" in correlation:
                        self._stream_response(delay_seconds=0.02, content_bytes=65_536)
                    else:
                        self._stream_response()
                else:
                    time.sleep(0.1)
                    content = "x" * (8 * 1024 * 1024) if "-large-" in correlation else "x" * 4096
                    self.send_json(
                        200,
                        {
                            "id": f"chatcmpl-{correlation}",
                            "object": "chat.completion",
                            "created": 1_700_000_000,
                            "model": "r98-upstream-model",
                            "choices": [{"index": 0, "message": {"role": "assistant", "content": content}, "finish_reason": "stop"}],
                            "usage": {"prompt_tokens": 11, "completion_tokens": 17, "total_tokens": 28},
                        },
                    )
            except (BrokenPipeError, ConnectionResetError):
                state.disconnected()
            finally:
                state.finished(correlation)

        def _stream_response(self, delay_seconds: float = 0.1, content_bytes: int = 8) -> None:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            for index in range(20):
                event = {
                    "id": "chatcmpl-r98-stream",
                    "object": "chat.completion.chunk",
                    "created": 1_700_000_000,
                    "model": "r98-upstream-model",
                    "choices": [{
                        "index": 0,
                        "delta": {"role": "assistant"} if index == 0 else {"content": "x" * content_bytes},
                        "finish_reason": "stop" if index == 19 else None,
                    }],
                }
                if index == 19:
                    event["usage"] = {"prompt_tokens": 11, "completion_tokens": 17, "total_tokens": 28}
                self.wfile.write(b"data: " + json.dumps(event, separators=(",", ":")).encode() + b"\n\n")
                self.wfile.flush()
                time.sleep(delay_seconds)
            self.wfile.write(b"data: [DONE]\n\n")
            self.wfile.flush()

        def _hanging_response(self) -> None:
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.send_header("Cache-Control", "no-store")
            self.send_header("Connection", "close")
            self.end_headers()
            first = {
                "id": "chatcmpl-r98-cancel",
                "object": "chat.completion.chunk",
                "created": 1_700_000_000,
                "model": "r98-upstream-model",
                "choices": [{"index": 0, "delta": {"role": "assistant"}, "finish_reason": None}],
            }
            content = {
                "id": "chatcmpl-r98-cancel",
                "object": "chat.completion.chunk",
                "created": 1_700_000_000,
                "model": "r98-upstream-model",
                "choices": [{"index": 0, "delta": {"content": "cancel-first"}, "finish_reason": None}],
            }
            for event in (first, content):
                self.wfile.write(
                    b"data: " + json.dumps(event, separators=(",", ":")).encode() + b"\n\n"
                )
            self.wfile.flush()
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline:
                time.sleep(0.1)
                self.wfile.write(b": r98-wait\n\n")
                self.wfile.flush()

    return Handler


def serve(config_path: pathlib.Path) -> int:
    config = json.loads(config_path.read_text(encoding="utf-8"))
    state = FixtureState(config["token"])
    server = http.server.ThreadingHTTPServer(("0.0.0.0", config["port"]), handler(state))
    server.daemon_threads = True
    stopping = threading.Event()

    def stop(_signum: int, _frame: Any) -> None:
        stopping.set()

    signal.signal(signal.SIGTERM, stop)
    signal.signal(signal.SIGINT, stop)
    thread = threading.Thread(target=server.serve_forever, daemon=True)
    thread.start()
    write_private_json(pathlib.Path(config["ready_file"]), {"pid": os.getpid(), "ready": True})
    while not stopping.wait(0.25):
        pass
    server.shutdown()
    server.server_close()
    thread.join(timeout=5)
    return 0


if __name__ == "__main__":
    raise SystemExit(serve(pathlib.Path(sys.argv[1]).resolve()))
