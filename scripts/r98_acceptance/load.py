"""Bounded independent-connection HTTP load client and response validation."""

from __future__ import annotations

import concurrent.futures
import contextlib
import http.client
import json
import math
import socket
import threading
import time
import urllib.parse
from dataclasses import dataclass
from typing import Any, Iterable

from .contracts import CONCURRENCY_LEVELS, ContractError, Deadline, RequestBudget


PROTOCOLS = ("openai", "responses", "anthropic", "gemini")


@contextlib.contextmanager
def _deadline_connection(host: str, port: int, deadline: Deadline):
    connection = http.client.HTTPConnection(host, port, timeout=deadline.require_active())
    timer = None
    try:
        connection.connect()
        transport = connection.sock
        assert transport is not None

        def interrupt_read():
            # HTTPResponse can retain the socket after HTTPConnection drops it
            # (Connection: close). Shutdown also interrupts its buffered reader,
            # including trickled headers, chunk framing, and unterminated lines.
            with contextlib.suppress(OSError):
                transport.shutdown(socket.SHUT_RDWR)

        timer = threading.Timer(deadline.require_active(), interrupt_read)
        timer.daemon = True
        timer.start()
        yield connection, transport
        deadline.require_active()
    except (OSError, http.client.HTTPException):
        deadline.require_active()
        raise
    finally:
        if timer is not None:
            timer.cancel()
            timer.join()
        connection.close()


def _read_response(response, transport, deadline: Deadline, *, line=False, size=None):
    remaining = deadline.require_active()
    if response.isclosed():
        return b""
    transport.settimeout(remaining)
    data = response.readline() if line else response.read1(size or 64 * 1024)
    deadline.require_active()
    return data


def _read_all(response, transport, deadline: Deadline):
    chunks = []
    while chunk := _read_response(response, transport, deadline):
        chunks.append(chunk)
    return b"".join(chunks)


def assignment(ordinal: int, direct_model: str, logical_model: str) -> tuple[str, str]:
    protocol = PROTOCOLS[ordinal % len(PROTOCOLS)]
    model = direct_model if (ordinal // len(PROTOCOLS)) % 2 == 0 else logical_model
    return protocol, model


def nearest_rank(values: Iterable[float], percentile: float) -> float:
    ordered = sorted(values)
    if not ordered:
        raise ContractError("cannot calculate a percentile for zero samples")
    rank = max(1, math.ceil(percentile * len(ordered)))
    return ordered[rank - 1]


def latency_summary(values: list[float]) -> dict[str, float | int]:
    return {
        "samples": len(values),
        "p50_ms": round(nearest_rank(values, 0.50) * 1000, 3),
        "p95_ms": round(nearest_rank(values, 0.95) * 1000, 3),
        "p99_ms": round(nearest_rank(values, 0.99) * 1000, 3),
        "max_ms": round(max(values) * 1000, 3),
    }


def _request_shape(protocol: str, model: str, correlation: str, api_key: str, stream: bool) -> tuple[str, dict[str, str], dict[str, Any]]:
    headers = {"Content-Type": "application/json"}
    if protocol == "openai":
        path = "/ai/openai/v1/chat/completions"
        headers["Authorization"] = f"Bearer {api_key}"
        body = {"model": model, "messages": [{"role": "user", "content": correlation}], "stream": stream}
    elif protocol == "responses":
        path = "/ai/responses/v1/responses"
        headers["Authorization"] = f"Bearer {api_key}"
        body = {"model": model, "input": correlation, "stream": stream}
    elif protocol == "anthropic":
        path = "/ai/anthropic/v1/messages"
        headers.update({"x-api-key": api_key, "anthropic-version": "2023-06-01"})
        body = {"model": model, "max_tokens": 512, "messages": [{"role": "user", "content": correlation}], "stream": stream}
    elif protocol == "gemini":
        operation = "streamGenerateContent" if stream else "generateContent"
        suffix = "&alt=sse" if stream else ""
        path = f"/ai/gemini/v1beta/models/{urllib.parse.quote(model, safe='')}:{operation}?key={urllib.parse.quote(api_key, safe='')}{suffix}"
        body = {"contents": [{"role": "user", "parts": [{"text": correlation}]}]}
    else:
        raise ContractError(f"unknown downstream protocol: {protocol}")
    return path, headers, body


def _contains_large_text(value: Any) -> bool:
    if isinstance(value, str):
        return len(value) >= 4000 and set(value) == {"x"}
    if isinstance(value, dict):
        return any(_contains_large_text(child) for child in value.values())
    if isinstance(value, list):
        return any(_contains_large_text(child) for child in value)
    return False


def validate_non_stream(protocol: str, body: bytes) -> None:
    try:
        payload = json.loads(body)
    except json.JSONDecodeError as error:
        raise ContractError(f"{protocol} response was not JSON") from error
    if not _contains_large_text(payload):
        raise ContractError(f"{protocol} response did not preserve the controlled 4 KiB text")


def validate_stream(protocol: str, body: bytes) -> int:
    lines = body.splitlines()
    data = [line[5:].strip() for line in lines if line.startswith(b"data:")]
    json_events = []
    for raw in data:
        if raw == b"[DONE]":
            continue
        try:
            json_events.append(json.loads(raw))
        except json.JSONDecodeError as error:
            raise ContractError(f"{protocol} stream contained invalid JSON data") from error
    if not json_events:
        raise ContractError(f"{protocol} stream had no JSON events")
    lowered = body.lower()
    if protocol == "openai" and (not data or data[-1] != b"[DONE]"):
        raise ContractError("OpenAI stream omitted terminal [DONE]")
    if protocol == "responses" and b"response.completed" not in lowered:
        raise ContractError("Responses stream omitted response.completed")
    if protocol == "anthropic" and b"message_stop" not in lowered:
        raise ContractError("Anthropic stream omitted message_stop")
    if protocol == "gemini" and b"finishreason" not in lowered:
        raise ContractError("Gemini stream omitted finishReason")
    return len(json_events)


@dataclass
class RequestResult:
    correlation: str
    request_id: str
    protocol: str
    model_kind: str
    elapsed_seconds: float
    ttft_seconds: float
    status: int
    stream_events: int


def send_proxy(
    host: str,
    port: int,
    api_key: str,
    direct_model: str,
    logical_model: str,
    correlation: str,
    ordinal: int,
    stream: bool,
    budget: RequestBudget,
    budget_group: str,
    timeout_seconds: float,
) -> RequestResult:
    protocol, model = assignment(ordinal, direct_model, logical_model)
    path, headers, body = _request_shape(protocol, model, correlation, api_key, stream)
    payload = json.dumps(body, separators=(",", ":")).encode()
    budget.consume(budget_group)
    deadline = Deadline(timeout_seconds)
    started = time.monotonic()
    with _deadline_connection(host, port, deadline) as (connection, transport):
        connection.request("POST", path, body=payload, headers=headers)
        response = connection.getresponse()
        headers_at = time.monotonic()
        chunks: list[bytes] = []
        first_event_at: float | None = None
        if stream:
            while True:
                line = _read_response(response, transport, deadline, line=True)
                if not line:
                    break
                chunks.append(line)
                if first_event_at is None and line.startswith(b"data:") and line[5:].strip() not in (b"", b"[DONE]"):
                    first_event_at = time.monotonic()
        else:
            chunks.append(_read_all(response, transport, deadline))
        completed = time.monotonic()
        raw = b"".join(chunks)
        if response.status != 200:
            raise ContractError(f"{protocol} proxy request returned HTTP {response.status}")
        request_id = response.getheader("X-Request-ID")
        if not request_id:
            raise ContractError(f"{protocol} proxy response omitted X-Request-ID")
        events = validate_stream(protocol, raw) if stream else 0
        if not stream:
            validate_non_stream(protocol, raw)
        return RequestResult(
            correlation=correlation,
            request_id=request_id,
            protocol=protocol,
            model_kind="direct" if model == direct_model else "logical",
            elapsed_seconds=completed - started,
            ttft_seconds=(first_event_at or headers_at) - started,
            status=response.status,
            stream_events=events,
        )


def run_batch(
    *,
    host: str,
    port: int,
    api_key: str,
    direct_model: str,
    logical_model: str,
    correlations: list[str],
    stream: bool,
    concurrency: int,
    budget: RequestBudget,
    budget_group: str,
    timeout_seconds: float = 45,
) -> tuple[list[RequestResult], dict[str, Any]]:
    if concurrency not in CONCURRENCY_LEVELS:
        raise ContractError(f"unsupported R9.8 concurrency: {concurrency}")
    active = 0
    active_peak = 0
    lock = threading.Lock()

    def one(item: tuple[int, str]) -> RequestResult:
        nonlocal active, active_peak
        ordinal, correlation = item
        with lock:
            active += 1
            active_peak = max(active_peak, active)
        try:
            return send_proxy(
                host, port, api_key, direct_model, logical_model, correlation,
                ordinal, stream, budget, budget_group, timeout_seconds,
            )
        finally:
            with lock:
                active -= 1

    started = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(max_workers=concurrency) as executor:
        results = list(executor.map(one, enumerate(correlations)))
    duration = time.monotonic() - started
    elapsed = [result.elapsed_seconds for result in results]
    ttft = [result.ttft_seconds for result in results]
    return results, {
        "offered": len(correlations),
        "completed": len(results),
        "success": sum(result.status == 200 for result in results),
        "target_concurrency": concurrency,
        "client_active_peak": active_peak,
        "duration_seconds": round(duration, 3),
        "throughput_per_second": round(len(results) / duration, 3),
        "latency": latency_summary(elapsed),
        "ttft": latency_summary(ttft),
        "protocol_counts": {protocol: sum(result.protocol == protocol for result in results) for protocol in PROTOCOLS},
        "model_counts": {kind: sum(result.model_kind == kind for result in results) for kind in ("direct", "logical")},
    }


def _special_stream_request(
    *,
    host: str,
    port: int,
    api_key: str,
    direct_model: str,
    logical_model: str,
    correlation: str,
    ordinal: int,
    budget: RequestBudget,
    slow_read: bool,
) -> RequestResult:
    protocol, model = assignment(ordinal, direct_model, logical_model)
    path, headers, body = _request_shape(protocol, model, correlation, api_key, True)
    budget.consume("large_slow_cancel")
    started = time.monotonic()
    deadline = Deadline(15)
    with _deadline_connection(host, port, deadline) as (connection, transport):
        connection.request("POST", path, body=json.dumps(body, separators=(",", ":")).encode(), headers=headers)
        response = connection.getresponse()
        headers_at = time.monotonic()
        if response.status != 200:
            _read_all(response, transport, deadline)
            raise ContractError(f"{protocol} special stream returned HTTP {response.status}")
        request_id = response.getheader("X-Request-ID")
        if not request_id:
            raise ContractError(f"{protocol} special stream omitted X-Request-ID")
        chunks: list[bytes] = []
        first_event_at: float | None = None
        if slow_read:
            while True:
                chunk = _read_response(response, transport, deadline, size=4096)
                if not chunk:
                    break
                chunks.append(chunk)
                first_event_at = first_event_at or time.monotonic()
                time.sleep(0.01)
            events = validate_stream(protocol, b"".join(chunks))
        else:
            events = 0
            while True:
                line = _read_response(response, transport, deadline, line=True)
                if not line:
                    raise ContractError(f"{protocol} cancel fixture closed before its first event")
                if line.startswith(b"data:") and line[5:].strip():
                    first_event_at = time.monotonic()
                    events = 1
                    break
            response.close()
        completed = time.monotonic()
        return RequestResult(
            correlation=correlation,
            request_id=request_id,
            protocol=protocol,
            model_kind="direct" if model == direct_model else "logical",
            elapsed_seconds=completed - started,
            ttft_seconds=(first_event_at or headers_at) - started,
            status=response.status,
            stream_events=events,
        )


def run_special_stream_batch(
    *,
    host: str,
    port: int,
    api_key: str,
    direct_model: str,
    logical_model: str,
    correlations: list[str],
    budget: RequestBudget,
    slow_read: bool,
    ordinal_offset: int = 0,
) -> tuple[list[RequestResult], dict[str, Any]]:
    started = time.monotonic()
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as executor:
        futures = [
            executor.submit(
                _special_stream_request,
                host=host,
                port=port,
                api_key=api_key,
                direct_model=direct_model,
                logical_model=logical_model,
                correlation=correlation,
                ordinal=ordinal + ordinal_offset,
                budget=budget,
                slow_read=slow_read,
            )
            for ordinal, correlation in enumerate(correlations)
        ]
        results = [future.result(timeout=30) for future in futures]
    duration = time.monotonic() - started
    return results, {
        "offered": len(results),
        "completed": len(results),
        "success": sum(result.status == 200 for result in results),
        "target_concurrency": 4,
        "duration_seconds": round(duration, 3),
        "latency": latency_summary([result.elapsed_seconds for result in results]),
        "ttft": latency_summary([result.ttft_seconds for result in results]),
        "protocol_counts": {
            protocol: sum(result.protocol == protocol for result in results)
            for protocol in PROTOCOLS
        },
        "model_counts": {
            kind: sum(result.model_kind == kind for result in results)
            for kind in ("direct", "logical")
        },
    }


def _shutdown_stream_request(
    *,
    host: str,
    port: int,
    api_key: str,
    direct_model: str,
    logical_model: str,
    correlation: str,
    ordinal: int,
    budget: RequestBudget,
) -> dict[str, Any]:
    """Read a stream through process shutdown without requiring a clean terminal."""
    protocol, model = assignment(ordinal, direct_model, logical_model)
    path, headers, body = _request_shape(protocol, model, correlation, api_key, True)
    budget.consume("fault_recovery_shutdown")
    started = time.monotonic()
    deadline = Deadline(90)
    raw = bytearray()
    read_error: str | None = None
    with _deadline_connection(host, port, deadline) as (connection, transport):
        connection.request(
            "POST",
            path,
            body=json.dumps(body, separators=(",", ":")).encode(),
            headers=headers,
        )
        response = connection.getresponse()
        request_id = response.getheader("X-Request-ID")
        if response.status != 200 or not request_id:
            _read_all(response, transport, deadline)
            raise ContractError(
                f"{protocol} shutdown stream returned HTTP {response.status} or omitted X-Request-ID"
            )
        first_event = False
        try:
            while True:
                line = _read_response(response, transport, deadline, line=True)
                if not line:
                    break
                raw.extend(line)
                if line.startswith(b"data:") and line[5:].strip() not in (b"", b"[DONE]"):
                    first_event = True
        except (OSError, http.client.HTTPException) as error:
            read_error = type(error).__name__
        complete = False
        if raw:
            try:
                validate_stream(protocol, bytes(raw))
                complete = True
            except ContractError:
                pass
        return {
            "correlation": correlation,
            "request_id": request_id,
            "protocol": protocol,
            "model_kind": "direct" if model == direct_model else "logical",
            "status": response.status,
            "first_event": first_event,
            "complete": complete,
            "read_error": read_error,
            "body_bytes": len(raw),
            "elapsed_seconds": round(time.monotonic() - started, 3),
        }


def run_shutdown_stream_batch(
    *,
    host: str,
    port: int,
    api_key: str,
    direct_model: str,
    logical_model: str,
    correlations: list[str],
    budget: RequestBudget,
) -> list[dict[str, Any]]:
    """Run the fixed four-protocol stream set used by real signal scenarios."""
    if len(correlations) != 4:
        raise ContractError("shutdown stream batch must contain exactly four requests")
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as executor:
        futures = [
            executor.submit(
                _shutdown_stream_request,
                host=host,
                port=port,
                api_key=api_key,
                direct_model=direct_model,
                logical_model=logical_model,
                correlation=correlation,
                ordinal=ordinal,
                budget=budget,
            )
            for ordinal, correlation in enumerate(correlations)
        ]
        return [future.result(timeout=120) for future in futures]


def send_proxy_raw(
    *, host: str, port: int, api_key: str, direct_model: str, logical_model: str,
    correlation: str, ordinal: int, budget: RequestBudget,
) -> dict[str, Any]:
    protocol, model = assignment(ordinal, direct_model, logical_model)
    path, headers, body = _request_shape(protocol, model, correlation, api_key, False)
    budget.consume("fault_recovery_shutdown")
    deadline = Deadline(30)
    with _deadline_connection(host, port, deadline) as (connection, transport):
        connection.request("POST", path, body=json.dumps(body, separators=(",", ":")).encode(), headers=headers)
        response = connection.getresponse()
        payload = _read_all(response, transport, deadline)
        request_id = response.getheader("X-Request-ID")
        if not request_id:
            raise ContractError(f"{protocol} raw proxy response omitted X-Request-ID")
        try:
            parsed = json.loads(payload)
        except json.JSONDecodeError as error:
            raise ContractError(f"{protocol} raw proxy response was not JSON") from error
        return {
            "protocol": protocol, "model_kind": "direct" if model == direct_model else "logical",
            "status": response.status, "request_id": request_id,
            "body_is_object": isinstance(parsed, dict), "body_bytes": len(payload),
        }
