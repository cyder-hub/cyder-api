"""Task-oriented R9.8 acceptance orchestrator."""

from __future__ import annotations

import contextlib
import gzip
import hashlib
import http.client
import json
import os
import pathlib
import re
import sqlite3
import subprocess
import sys
import threading
import time
import urllib.parse
import urllib.request
from typing import Any

from .compose import AcceptanceInstance, prepare_instance, start_instance, wait_service_healthy
from .contracts import CONCURRENCY_LEVELS, ContractError, RequestBudget
from .load import (
    RequestResult,
    run_batch,
    run_shutdown_stream_batch,
    run_special_stream_batch,
    send_proxy_raw,
)
from .observe import ResourceSampler
from .postgres import run_postgres_tests
from .report import assert_report_redacted, incomplete_report, write_report
from .resources import assert_manifest_resource_owned, cleanup_resources, create_run_directory, new_manifest
from .support import (
    ApiClient,
    HarnessError,
    ROOT,
    ensure_private_file,
    inspect_image,
    random_hex,
    reserve_port,
    run_command,
    source_identity,
    totp_code,
    totp_counter,
    write_private_json,
)


CA_BUNDLE = pathlib.Path("/etc/ssl/certs/ca-certificates.crt")
TEST_RESULT_RE = re.compile(r"test result: ok\. (\d+) passed;")


def _run_test_execution(
    run_dir: pathlib.Path,
    name: str,
    command: list[str],
    timeout: int = 900,
) -> dict[str, Any]:
    result = run_command(command, cwd=ROOT, timeout=timeout)
    ensure_private_file(run_dir / "raw" / f"test-{name}.log", result.stdout)
    matched = sum(int(value) for value in TEST_RESULT_RE.findall(result.stdout.decode(errors="replace")))
    if matched <= 0:
        raise HarnessError(f"required test execution matched zero tests: {name}")
    return {"name": name, "matched": matched, "status": "passed"}


def _run_required_test_layers(run_dir: pathlib.Path) -> tuple[list[dict[str, Any]], dict[str, list[str]]]:
    specifications = (
        ("r98-default", ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "r98_"]),
        ("direct-execution", ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "proxy::direct_execution_regression"]),
        ("artifact-owner", ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "service::artifact"]),
        ("request-evidence-owner", ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "service::request_evidence"]),
        ("database-runtime", ["cargo", "test", "--locked", "-p", "cyder-database", "runtime::tests"]),
        ("lifecycle-owner", ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "service::lifecycle"]),
        ("controller-lifecycle", ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "controller::lifecycle"]),
        ("object-store", ["cargo", "test", "--locked", "-p", "cyder-object-store"]),
    )
    executions = [_run_test_execution(run_dir, name, command) for name, command in specifications]
    postgres_dir = run_postgres_tests(run_dir / "raw")
    postgres_summary = json.loads((postgres_dir / "postgres-tests.json").read_text(encoding="utf-8"))
    if postgres_summary.get("status") != "passed" or (postgres_summary.get("cleanup") or {}).get("status") != "passed":
        raise HarnessError("final isolated PostgreSQL test layer did not pass cleanup")
    for execution in postgres_summary.get("executions") or []:
        if execution.get("status") != "passed" or int(execution.get("matched", 0)) <= 0:
            raise HarnessError("final PostgreSQL test execution was incomplete")
        executions.append({
            "name": f"postgres:{execution['test']}",
            "matched": int(execution["matched"]),
            "status": "passed",
        })
    layers = {
        "service-sqlite": ["r98-default"],
        "service-postgres": [f"postgres:{execution['test']}" for execution in postgres_summary["executions"] if "r98_postgres_evidence" in execution["test"]],
        "rust-owner-tests": ["artifact-owner", "request-evidence-owner", "lifecycle-owner", "object-store"],
        "rust-four-protocol": ["direct-execution"],
        "rust-sqlite": ["database-runtime"],
        "postgres-runtime": [f"postgres:{execution['test']}" for execution in postgres_summary["executions"]],
        "rust-fence-tests": ["direct-execution", "lifecycle-owner", "controller-lifecycle"],
    }
    if any(not names for names in layers.values()):
        raise HarnessError("a required Rust/PostgreSQL evidence layer matched no execution")
    return executions, layers


class MetricsSampler:
    def __init__(self, instance: AcceptanceInstance, budget: RequestBudget) -> None:
        self.instance = instance
        self.budget = budget
        self.samples: list[dict[str, Any]] = []
        self.missed = 0
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    def start(self) -> None:
        self._thread = threading.Thread(target=self._run, name="r98-metrics-sampler", daemon=True)
        self._thread.start()

    def stop(self) -> dict[str, Any]:
        self._stop.set()
        if self._thread:
            self._thread.join(timeout=10)
        return {"interval_seconds": 5, "count": len(self.samples), "missed": self.missed, "last": self.samples[-1] if self.samples else None}

    def _run(self) -> None:
        while not self._stop.is_set():
            try:
                self.samples.append(scrape_metrics(self.instance, self.budget))
            except Exception:
                self.missed += 1
            self._stop.wait(5)


def _metric_sum(body: str, name: str, label: str | None = None) -> float:
    total = 0.0
    for line in body.splitlines():
        if not line.startswith(name + ("{" if "{" in line else " ")):
            continue
        if label is not None and label not in line.split(" ", 1)[0]:
            continue
        with contextlib.suppress(ValueError, IndexError):
            total += float(line.rsplit(" ", 1)[-1])
    return total


def _reason_values(body: str, name: str) -> dict[str, float]:
    result: dict[str, float] = {}
    prefix = name + "{reason=\""
    for line in body.splitlines():
        if not line.startswith(prefix):
            continue
        with contextlib.suppress(ValueError, IndexError):
            reason = line[len(prefix) :].split('"', 1)[0]
            result[reason] = float(line.rsplit(" ", 1)[-1])
    return result


def scrape_metrics(instance: AcceptanceInstance, budget: RequestBudget) -> dict[str, Any]:
    budget.consume("observation_reconciliation")
    connection = http.client.HTTPConnection("127.0.0.1", instance.app_port, timeout=10)
    try:
        connection.request("GET", "/metrics", headers={"Authorization": f"Bearer {instance.secrets['metrics_secret']}"})
        response = connection.getresponse()
        body = response.read().decode(errors="replace")
    finally:
        connection.close()
    if response.status != 200:
        raise HarnessError(f"metrics scrape returned HTTP {response.status}")
    required = [
        "cyder_api_proxy_requests_in_flight",
        "cyder_api_evidence_writer_queue_depth",
        "cyder_api_evidence_writer_buffered_bytes",
        "cyder_api_database_runtime_waiting",
        "cyder_api_supervised_task_state",
    ]
    missing = [name for name in required if name not in body]
    if missing:
        raise HarnessError(f"metrics scrape omitted required families: {missing}")
    return {
        "at_unix_ms": int(time.time() * 1000),
        "proxy_in_flight": _metric_sum(body, "cyder_api_proxy_requests_in_flight"),
        "evidence_queue_depth": _metric_sum(body, "cyder_api_evidence_writer_queue_depth"),
        "evidence_buffered_bytes": _metric_sum(body, "cyder_api_evidence_writer_buffered_bytes"),
        "database_waiting": _metric_sum(body, "cyder_api_database_runtime_waiting"),
        "evidence_conflicts": _metric_sum(body, "cyder_api_evidence_writer_conflicts_total"),
        "evidence_gaps": _metric_sum(body, "cyder_api_evidence_writer_gaps_total"),
        "evidence_gap_reasons": _reason_values(body, "cyder_api_evidence_writer_gaps_total"),
        "notification_failed": _metric_sum(body, "cyder_api_evidence_writer_notifications_total", 'outcome="failed"'),
        "artifact_queue_depth": _metric_sum(body, "cyder_api_artifact_writer_queue_depth"),
        "artifact_accepting": _metric_sum(body, "cyder_api_artifact_writer_accepting"),
        "artifact_reconciliation_passes": _metric_sum(body, "cyder_api_artifact_writer_reconciliation_passes_total"),
        "artifact_buffered_plaintext_bytes": _metric_sum(body, "cyder_api_artifact_writer_buffered_plaintext_bytes"),
        "artifact_buffered_s3_compressed_bytes": _metric_sum(body, "cyder_api_artifact_writer_buffered_s3_compressed_bytes"),
        "artifact_in_flight": _metric_sum(body, "cyder_api_artifact_writer_in_flight"),
        "artifact_active_stream_sessions": _metric_sum(body, "cyder_api_artifact_writer_active_stream_sessions"),
        "artifact_queued_stream_batches": _metric_sum(body, "cyder_api_artifact_writer_queued_stream_batches"),
        "artifact_disk_reserved_bytes": _metric_sum(body, "cyder_api_artifact_writer_disk_reserved_bytes"),
        "artifact_stream_disk_reserved_bytes": _metric_sum(body, "cyder_api_artifact_writer_stream_disk_reserved_bytes"),
        "artifact_failures": _metric_sum(body, "cyder_api_artifact_writer_failure_total"),
        "artifact_failure_reasons": _reason_values(body, "cyder_api_artifact_writer_failures_total"),
        "artifact_stream_partial_reasons": _reason_values(body, "cyder_api_artifact_writer_stream_partial_total"),
    }


def scrape_artifact_recovery(instance: AcceptanceInstance, budget: RequestBudget) -> dict[str, float]:
    budget.consume("observation_reconciliation")
    connection = http.client.HTTPConnection("127.0.0.1", instance.app_port, timeout=10)
    try:
        connection.request("GET", "/metrics", headers={"Authorization": f"Bearer {instance.secrets['metrics_secret']}"})
        response = connection.getresponse()
        body = response.read().decode(errors="replace")
    finally:
        connection.close()
    if response.status != 200:
        raise HarnessError(f"metrics recovery scrape returned HTTP {response.status}")
    return {
        "accepting": _metric_sum(body, "cyder_api_artifact_writer_accepting"),
        "passes": _metric_sum(body, "cyder_api_artifact_writer_reconciliation_passes_total"),
        "last_recovery": _metric_sum(body, "cyder_api_artifact_writer_last_recovery_timestamp_seconds"),
    }


class BudgetedManager:
    def __init__(self, instance: AcceptanceInstance, budget: RequestBudget) -> None:
        self.instance = instance
        self.budget = budget
        self.client = ApiClient(instance.origin, instance.browser_origin, CA_BUNDLE)

    def expect(self, method: str, path: str, **kwargs: Any) -> Any:
        self.budget.consume("initialization" if path.startswith("/ai/manager/api/auth") or "provider" in path or "api_key" in path or "logical_model" in path else "observation_reconciliation")
        cookies = [f"{cookie.name}={cookie.value}" for cookie in self.client.cookie_jar]
        if cookies:
            headers = dict(kwargs.get("headers") or {})
            headers["Cookie"] = "; ".join(cookies)
            kwargs["headers"] = headers
        return self.client.expect_json(method, path, **kwargs)

    def raw(self, method: str, path: str, **kwargs: Any) -> Any:
        self.budget.consume("observation_reconciliation")
        if kwargs.get("authenticated"):
            cookies = [f"{cookie.name}={cookie.value}" for cookie in self.client.cookie_jar]
            if cookies:
                headers = dict(kwargs.get("headers") or {})
                headers["Cookie"] = "; ".join(cookies)
                kwargs["headers"] = headers
        return self.client.request(method, path, **kwargs)

    def relogin(self, totp_secret: str) -> None:
        self.client = ApiClient(self.instance.origin, self.instance.browser_origin, CA_BUNDLE)
        password = self.expect(
            "POST", "/ai/manager/api/auth/login/password",
            json_body={"password": self.instance.secrets["manager_password"]},
        )
        if password.get("state") != "totp_required":
            raise HarnessError("Manager restart login did not require TOTP")
        access = self.expect(
            "POST", "/ai/manager/api/auth/login/totp",
            json_body={"login_challenge": password["login_challenge"], "totp_code": totp_code(totp_secret, totp_counter())},
        )
        self.client.access_token = access["access_token"]


def bootstrap_configuration(
    instance: AcceptanceInstance,
    budget: RequestBudget,
    upstream_port: int,
    upstream_token: str,
    known_secrets: list[str],
) -> tuple[BudgetedManager, str, str, str, str, str]:
    manager = BudgetedManager(instance, budget)
    status = manager.expect("GET", "/ai/manager/api/auth/bootstrap/status")
    if status.get("state") != "uninitialized":
        raise HarnessError("R9.8 target did not start from an empty Manager state")
    boot = manager.expect(
        "POST", "/ai/manager/api/auth/bootstrap",
        json_body={"password": instance.secrets["manager_password"]},
    )
    manager.client.access_token = boot["access_token"]
    enroll = manager.expect(
        "POST", "/ai/manager/api/auth/totp/enroll/start",
        json_body={"current_password": instance.secrets["manager_password"]}, authenticated=True,
    )
    confirmed = manager.expect(
        "POST", "/ai/manager/api/auth/totp/enroll/confirm",
        json_body={"setup_challenge": enroll["setup_challenge"], "totp_code": totp_code(enroll["manual_secret"], totp_counter())},
        authenticated=True,
    )
    manager.client.access_token = confirmed["access_token"]
    known_secrets.extend([enroll["manual_secret"], boot["access_token"], confirmed["access_token"]])
    direct_model = f"r98-{instance.layout}-provider/r98-{instance.layout}-model"
    provider = manager.expect(
        "POST", "/ai/manager/api/provider/bootstrap",
        json_body={
            "initial_source": {
                "profile_type": "OPENAI_COMPATIBLE",
                "base_url": f"http://host.docker.internal:{upstream_port}/{upstream_token}/v1",
                "use_proxy": False, "is_enabled": True, "is_default": True,
                "chat_completions_enabled": True, "embeddings_enabled": False, "rerank_enabled": False,
            },
            "credential_secret": instance.secrets["provider_secret"],
            "credential_description": "R9.8 isolated deterministic upstream",
            "public_name": f"r98-{instance.layout}-model",
            "name": f"R9.8 {instance.layout} provider", "key": f"r98-{instance.layout}-provider",
            "upstream_model_name": "r98-upstream-model", "model_kind": "CHAT",
            "billing_mode": "FREE", "save_and_test": False,
        },
        authenticated=True,
    )
    model_id = int(provider["created_model"]["id"])
    logical_model = f"r98-{instance.layout}-logical"
    manager.expect(
        "POST", "/ai/manager/api/logical_model",
        json_body={"public_name": logical_model, "description": "R9.8 direct/logical parity", "target_model_id": model_id, "is_enabled": True},
        authenticated=True,
    )
    created = manager.expect(
        "POST", "/ai/manager/api/api_key",
        json_body={
            "name": f"r98-{instance.layout}-capacity", "description": "R9.8 ungoverned capacity key",
            "default_action": "ALLOW", "is_enabled": True, "expires_at": None,
            "rate_limit_rpm": None, "max_concurrent_requests": None,
            "quota_daily_requests": None, "quota_daily_tokens": None, "quota_monthly_tokens": None,
            "acl_rules": None,
            "credit_account": {"currency_code": "CNY", "opening_balance_micros": 0, "replenishment_plan": None},
        },
        authenticated=True,
    )
    api_key = created["reveal"]["api_key"]
    known_secrets.append(api_key)
    governed = manager.expect(
        "POST", "/ai/manager/api/api_key",
        json_body={
            "name": f"r98-{instance.layout}-governed", "description": "R9.8 bounded rejection fixture",
            "default_action": "ALLOW", "is_enabled": True, "expires_at": None,
            "rate_limit_rpm": 4, "max_concurrent_requests": 1,
            "quota_daily_requests": 8, "quota_daily_tokens": 256, "quota_monthly_tokens": 512,
            "acl_rules": None,
            "credit_account": {"currency_code": "CNY", "opening_balance_micros": 0, "replenishment_plan": None},
        },
        authenticated=True,
    )
    governed_key = governed["reveal"]["api_key"]
    known_secrets.append(governed_key)
    return manager, api_key, governed_key, direct_model, logical_model, enroll["manual_secret"]


def fixture_status(port: int, token: str) -> dict[str, Any]:
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/__status/{token}", timeout=10) as response:
        return json.load(response)


def _record_results(run_dir: pathlib.Path, layout: str, name: str, results: list[RequestResult]) -> None:
    write_private_json(
        run_dir / "raw" / f"{layout}-{name}-requests.json",
        [result.__dict__ for result in results],
    )


def _assert_fixture_once(status: dict[str, Any], correlations: list[str], group: str, expected_peak: int) -> int:
    counts = status.get("correlations") or {}
    bad = [correlation for correlation in correlations if counts.get(correlation) != 1]
    if bad:
        raise HarnessError(f"upstream zero/once contract failed for {len(bad)} controlled requests")
    peak = int((status.get("group_max_in_flight") or {}).get(group, 0))
    if expected_peak > 1 and peak <= 1:
        raise HarnessError(f"upstream group {group} did not produce overlapping requests")
    return peak


def _run_ladder(
    instance: AcceptanceInstance,
    api_key: str,
    direct_model: str,
    logical_model: str,
    budget: RequestBudget,
    run_dir: pathlib.Path,
    run_id: str,
    upstream_port: int,
    upstream_token: str,
    stream: bool,
) -> tuple[list[str], list[dict[str, Any]]]:
    request_ids: list[str] = []
    summaries = []
    count = 32 if stream else 128
    budget_group = "streaming_ladder" if stream else "non_streaming_ladder"
    kind = "stream" if stream else "nonstream"
    for concurrency in CONCURRENCY_LEVELS:
        group = f"r98-{run_id}-{instance.layout}-{kind}-c{concurrency}"
        correlations = [f"{group}-{ordinal:04d}" for ordinal in range(count)]
        results, summary = run_batch(
            host="127.0.0.1", port=instance.app_port, api_key=api_key,
            direct_model=direct_model, logical_model=logical_model, correlations=correlations,
            stream=stream, concurrency=concurrency, budget=budget, budget_group=budget_group,
            timeout_seconds=30 if stream else 15,
        )
        status = fixture_status(upstream_port, upstream_token)
        summary["upstream_active_peak"] = _assert_fixture_once(status, correlations, group, concurrency)
        if summary["protocol_counts"] != {name: count // 4 for name in summary["protocol_counts"]}:
            raise HarnessError(f"{kind} protocol distribution drifted")
        if summary["model_counts"] != {"direct": count // 2, "logical": count // 2}:
            raise HarnessError(f"{kind} direct/logical distribution drifted")
        _record_results(run_dir, instance.layout, f"{kind}-c{concurrency}", results)
        request_ids.extend(result.request_id for result in results)
        summaries.append(summary)
        wait_for_resource_convergence(instance, budget)
    return request_ids, summaries


def _run_competition(
    instance: AcceptanceInstance,
    manager: BudgetedManager,
    api_key: str,
    direct_model: str,
    logical_model: str,
    budget: RequestBudget,
    run_dir: pathlib.Path,
    run_id: str,
    upstream_port: int,
    upstream_token: str,
) -> tuple[list[str], dict[str, Any]]:
    group = f"r98-{run_id}-{instance.layout}-competition"
    correlations = [f"{group}-{ordinal:04d}" for ordinal in range(128)]
    holder: dict[str, Any] = {}

    def load() -> None:
        holder["results"], holder["summary"] = run_batch(
            host="127.0.0.1", port=instance.app_port, api_key=api_key,
            direct_model=direct_model, logical_model=logical_model, correlations=correlations,
            stream=False, concurrency=32, budget=budget, budget_group="projection_competition",
            timeout_seconds=30,
        )

    thread = threading.Thread(target=load, name="r98-competition-load")
    thread.start()
    deadline = time.monotonic() + 30
    overlap_before = None
    while time.monotonic() < deadline:
        status = fixture_status(upstream_port, upstream_token)
        if status.get("in_flight", 0) > 0:
            overlap_before = int(status["in_flight"])
            break
        time.sleep(0.01)
    if overlap_before is None:
        raise HarnessError("competition load never reached the upstream")
    now = int(time.time() * 1000)
    repair = manager.expect(
        "POST", "/ai/manager/api/metrics/reconciliation/repair",
        json_body={"start_time": now - 300_000, "end_time": now + 30_000, "limit": 500, "dry_run": False},
        authenticated=True,
    )
    rebuild = manager.expect("POST", "/ai/manager/api/cost-analysis/rebuild", json_body={}, authenticated=True)
    thread.join(timeout=180)
    if thread.is_alive():
        raise HarnessError("competition load exceeded 180 seconds")
    results = holder.get("results")
    if not isinstance(results, list):
        raise HarnessError("competition load failed before producing results")
    status = fixture_status(upstream_port, upstream_token)
    summary = holder["summary"]
    summary.update({
        "upstream_active_peak": _assert_fixture_once(status, correlations, group, 32),
        "overlap_before_manager_operations": overlap_before,
        "metrics_repair_failed": repair["reconciliation"]["failed"],
        "analysis_rebuild_outcome": rebuild["outcome"],
    })
    if repair["reconciliation"]["failed"] != 0 or rebuild["outcome"] != "STARTED":
        raise HarnessError("competition Repair/rebuild did not start cleanly")
    _record_results(run_dir, instance.layout, "competition", results)
    wait_for_resource_convergence(instance, budget)
    return [result.request_id for result in results], summary


def _run_slow_cancel_large(
    instance: AcceptanceInstance,
    api_key: str,
    direct_model: str,
    logical_model: str,
    budget: RequestBudget,
    run_dir: pathlib.Path,
    run_id: str,
    upstream_port: int,
    upstream_token: str,
) -> tuple[list[str], dict[str, Any]]:
    large_group = f"r98-{run_id}-{instance.layout}-large"
    large_correlations = [f"{large_group}-{ordinal:04d}" for ordinal in range(8)]
    large, large_summary = run_batch(
        host="127.0.0.1", port=instance.app_port, api_key=api_key,
        direct_model=direct_model, logical_model=logical_model,
        correlations=large_correlations, stream=False, concurrency=4,
        budget=budget, budget_group="large_slow_cancel", timeout_seconds=30,
    )
    large_summary["upstream_active_peak"] = _assert_fixture_once(
        fixture_status(upstream_port, upstream_token), large_correlations, large_group, 4,
    )
    _record_results(run_dir, instance.layout, "large-response", large)
    wait_for_resource_convergence(instance, budget)

    request_ids = [result.request_id for result in large]
    all_results = list(large)
    cycles: list[dict[str, Any]] = []
    for cycle in range(3):
        slow_group = f"r98-{run_id}-{instance.layout}-slow-{cycle}"
        slow_correlations = [f"{slow_group}-{ordinal:04d}" for ordinal in range(4)]
        slow, slow_summary = run_special_stream_batch(
            host="127.0.0.1", port=instance.app_port, api_key=api_key,
            direct_model=direct_model, logical_model=logical_model,
            correlations=slow_correlations, budget=budget, slow_read=True,
            ordinal_offset=cycle * 4,
        )
        slow_summary["upstream_active_peak"] = _assert_fixture_once(
            fixture_status(upstream_port, upstream_token), slow_correlations, slow_group, 4,
        )
        _record_results(run_dir, instance.layout, f"slow-cycle-{cycle}", slow)
        wait_for_resource_convergence(instance, budget)

        before_disconnects = int(fixture_status(upstream_port, upstream_token)["client_disconnects"])
        cancel_group = f"r98-{run_id}-{instance.layout}-cancel-{cycle}"
        cancel_correlations = [f"{cancel_group}-{ordinal:04d}" for ordinal in range(4)]
        cancelled, cancel_summary = run_special_stream_batch(
            host="127.0.0.1", port=instance.app_port, api_key=api_key,
            direct_model=direct_model, logical_model=logical_model,
            correlations=cancel_correlations, budget=budget, slow_read=False,
            ordinal_offset=(cycle + 1) * 4,
        )
        deadline = time.monotonic() + 15
        status: dict[str, Any] = {}
        while time.monotonic() < deadline:
            status = fixture_status(upstream_port, upstream_token)
            if int(status["client_disconnects"]) >= before_disconnects + 4:
                break
            time.sleep(0.05)
        else:
            raise HarnessError(f"{instance.layout} cancel cycle {cycle} did not close four upstream sockets")
        cancel_summary["upstream_active_peak"] = _assert_fixture_once(
            status, cancel_correlations, cancel_group, 4,
        )
        cancel_summary["upstream_disconnects"] = int(status["client_disconnects"]) - before_disconnects
        _record_results(run_dir, instance.layout, f"cancel-cycle-{cycle}", cancelled)
        wait_for_resource_convergence(instance, budget)

        request_ids.extend(result.request_id for result in slow)
        request_ids.extend(result.request_id for result in cancelled)
        all_results.extend(slow)
        all_results.extend(cancelled)
        cycles.append({"cycle": cycle + 1, "slow_read": slow_summary, "cancel": cancel_summary})

    facts = wait_for_facts(instance, request_ids)
    if facts.get("status_counts") != {"CANCELLED": 12, "SUCCESS": 20}:
        raise HarnessError(f"{instance.layout} lifecycle terminal facts drifted: {facts.get('status_counts')}")
    if facts["artifact_failures"] != 0:
        raise HarnessError(f"{instance.layout} lifecycle Artifact failed: {facts['artifact_breakdown']}")
    if {kind: sum(result.model_kind == kind for result in all_results) for kind in ("direct", "logical")} != {"direct": 16, "logical": 16}:
        raise HarnessError(f"{instance.layout} lifecycle direct/logical distribution drifted")
    return request_ids, {"large_response": large_summary, "cycles": cycles, "facts": facts}


def _readiness_probe(instance: AcceptanceInstance, budget: RequestBudget) -> int:
    budget.consume("fault_recovery_shutdown")
    connection = http.client.HTTPConnection("127.0.0.1", instance.app_port, timeout=10)
    try:
        connection.request("GET", "/ai/ready")
        response = connection.getresponse()
        response.read()
        return response.status
    finally:
        connection.close()


def _run_postgres_stop_start(
    instance: AcceptanceInstance,
    api_key: str,
    direct_model: str,
    logical_model: str,
    budget: RequestBudget,
    run_dir: pathlib.Path,
    run_id: str,
    upstream_port: int,
    upstream_token: str,
) -> dict[str, Any]:
    if instance.layout != "full":
        raise HarnessError("PostgreSQL stop/start is restricted to the full layout")
    postgres = f"{instance.project}-postgres-1"
    assert_manifest_resource_owned(run_dir, "containers", postgres)
    before = scrape_metrics(instance, budget)
    baseline_gaps = before["evidence_gaps"]
    baseline_retry_exhausted = before["evidence_gap_reasons"].get("retry_exhausted", 0)

    run_command(["docker", "stop", "--time", "10", postgres], timeout=30)
    degraded_statuses: list[int] = []
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        status = _readiness_probe(instance, budget)
        degraded_statuses.append(status)
        if status == 503:
            break
        time.sleep(0.25)
    else:
        raise HarnessError("full readiness did not degrade after owned PostgreSQL stopped")

    lost_group = f"r98-{run_id}-{instance.layout}-db-lost"
    lost_correlations = [f"{lost_group}-0000"]
    lost, lost_summary = run_batch(
        host="127.0.0.1", port=instance.app_port, api_key=api_key,
        direct_model=direct_model, logical_model=logical_model,
        correlations=lost_correlations, stream=False, concurrency=1,
        budget=budget, budget_group="fault_recovery_shutdown", timeout_seconds=30,
    )
    _record_results(run_dir, instance.layout, "postgres-stopped", lost)
    lost_summary["upstream_active_peak"] = _assert_fixture_once(
        fixture_status(upstream_port, upstream_token), lost_correlations, lost_group, 1,
    )

    gap_snapshot: dict[str, Any] = {}
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline:
        gap_snapshot = scrape_metrics(instance, budget)
        if (
            gap_snapshot["evidence_gaps"] == baseline_gaps + 1
            and gap_snapshot["evidence_gap_reasons"].get("retry_exhausted", 0)
            == baseline_retry_exhausted + 1
            and gap_snapshot["evidence_queue_depth"] == 0
        ):
            break
        time.sleep(0.5)
    else:
        raise HarnessError(f"full Evidence gap did not converge while PostgreSQL was stopped: {gap_snapshot}")

    run_command(["docker", "start", postgres], timeout=60)
    wait_service_healthy(instance, "postgres")
    recovered_statuses: list[int] = []
    deadline = time.monotonic() + 120
    while time.monotonic() < deadline:
        status = _readiness_probe(instance, budget)
        recovered_statuses.append(status)
        if status == 200:
            break
        time.sleep(0.25)
    else:
        raise HarnessError("full readiness did not recover after owned PostgreSQL restarted")

    recovery_group = f"r98-{run_id}-{instance.layout}-db-recovery"
    recovery_correlations = [f"{recovery_group}-{ordinal:04d}" for ordinal in range(4)]
    recovered, recovery_summary = run_batch(
        host="127.0.0.1", port=instance.app_port, api_key=api_key,
        direct_model=direct_model, logical_model=logical_model,
        correlations=recovery_correlations, stream=False, concurrency=4,
        budget=budget, budget_group="fault_recovery_shutdown", timeout_seconds=30,
    )
    _record_results(run_dir, instance.layout, "postgres-recovered", recovered)
    recovery_summary["upstream_active_peak"] = _assert_fixture_once(
        fixture_status(upstream_port, upstream_token), recovery_correlations, recovery_group, 4,
    )
    recovery_facts = wait_for_facts(instance, [result.request_id for result in recovered])
    lost_facts = _sql_counts_postgres(instance, [lost[0].request_id])
    if any(lost_facts[key] != 0 for key in ("request_records", "usage_facts", "cost_facts", "artifacts")):
        raise HarnessError(f"full recovery fabricated facts for the prior Evidence gap: {lost_facts}")
    if recovery_facts["request_records"] != 4 or recovery_facts["artifact_failures"] != 0:
        raise HarnessError(f"full post-recovery facts were incomplete: {recovery_facts}")
    converged = wait_for_resource_convergence(instance, budget)
    if converged["evidence_gaps"] != baseline_gaps + 1:
        raise HarnessError("full Evidence gap count drifted after PostgreSQL recovery")
    return {
        "stopped_readiness_statuses": degraded_statuses,
        "stopped_request": lost_summary,
        "gap_reason": "retry_exhausted",
        "recovered_readiness_statuses": recovered_statuses,
        "recovered_request": recovery_summary,
        "recovered_facts": recovery_facts,
        "prior_gap_facts": lost_facts,
    }


def _wait_ready_status(instance: AcceptanceInstance, budget: RequestBudget, expected: int, timeout: int = 120) -> list[int]:
    statuses: list[int] = []
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            status = _readiness_probe(instance, budget)
        except OSError:
            status = 0
        statuses.append(status)
        if status == expected:
            return statuses
        time.sleep(0.25)
    raise HarnessError(f"{instance.layout} readiness did not reach HTTP {expected}: {statuses}")


def _run_redis_stop_start(
    instance: AcceptanceInstance, manager: BudgetedManager, governed_key: str,
    direct_model: str, logical_model: str, budget: RequestBudget,
    run_dir: pathlib.Path, run_id: str, upstream_port: int, upstream_token: str,
) -> dict[str, Any]:
    redis = f"{instance.project}-redis-1"
    assert_manifest_resource_owned(run_dir, "containers", redis)
    run_command(["docker", "stop", "--time", "10", redis], timeout=30)
    overview = manager.expect("GET", "/ai/manager/api/system/overview", authenticated=True)
    runtime_status = overview["runtime_state_backend"]
    if runtime_status.get("runtime_configured_backend") != "redis" or runtime_status.get("runtime_effective_backend") != "redis" or not runtime_status.get("last_error"):
        raise HarnessError(f"Redis outage was not exposed without fallback: {runtime_status}")
    group = f"r98-{run_id}-full-redis-fault"
    correlations = [f"{group}-{ordinal:04d}" for ordinal in range(4)]
    failed = [send_proxy_raw(host="127.0.0.1", port=instance.app_port, api_key=governed_key, direct_model=direct_model, logical_model=logical_model, correlation=value, ordinal=index, budget=budget) for index, value in enumerate(correlations)]
    if any(item["status"] < 500 for item in failed):
        raise HarnessError(f"Redis outage did not fail governed admission: {failed}")
    fixture = fixture_status(upstream_port, upstream_token)
    if any((fixture.get("correlations") or {}).get(value, 0) != 0 for value in correlations):
        raise HarnessError("Redis outage governed requests reached the upstream")
    run_command(["docker", "start", redis], timeout=60)
    wait_service_healthy(instance, "redis")
    recovery_group = f"r98-{run_id}-full-redis-recovery"
    recovery_correlations = [f"{recovery_group}-0000"]
    recovered, summary = run_batch(host="127.0.0.1", port=instance.app_port, api_key=governed_key, direct_model=direct_model, logical_model=logical_model, correlations=recovery_correlations, stream=False, concurrency=1, budget=budget, budget_group="fault_recovery_shutdown", timeout_seconds=30)
    summary["upstream_active_peak"] = _assert_fixture_once(fixture_status(upstream_port, upstream_token), recovery_correlations, recovery_group, 1)
    facts = wait_for_facts(instance, [item.request_id for item in recovered])
    fault_facts = _sql_counts_postgres(instance, [item["request_id"] for item in failed])
    if (
        facts["request_records"] != 1
        or facts["artifact_failures"] != 0
        or any(fault_facts[key] != 0 for key in ("request_records", "usage_facts", "cost_facts", "artifacts"))
    ):
        raise HarnessError(f"Redis fault/recovery facts drifted: fault={fault_facts}, recovery={facts}")
    return {"outage_runtime_status": runtime_status, "failed": failed, "fault_facts": fault_facts, "recovery": summary, "recovery_facts": facts}


def _set_local_artifact_directory_mode(instance: AcceptanceInstance, mode: int) -> None:
    root = instance.data_dir / "artifacts"
    if not root.resolve().is_relative_to(instance.directory.resolve()):
        raise HarnessError("local Artifact permission target escaped the owned run directory")
    directories = [root] + sorted((path for path in root.rglob("*") if path.is_dir()), reverse=True)
    for directory in directories:
        directory.chmod(mode)


def _wait_minio_live(container: str) -> None:
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        try:
            ip = run_command(
                ["docker", "inspect", container, "--format", "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}"],
                timeout=10,
            ).stdout.decode().strip()
            if ip:
                with urllib.request.urlopen(f"http://{ip}:9000/minio/health/live", timeout=2) as response:
                    if response.status == 200:
                        return
        except Exception:
            pass
        time.sleep(0.25)
    raise HarnessError(f"{container} MinIO live probe timed out")


def _enable_fault_recovery_reconciliation_interval(instance: AcceptanceInstance) -> None:
    content = instance.config_file.read_text(encoding="utf-8")
    marker = "request_artifact:\n  backend:"
    if marker not in content:
        raise HarnessError("Artifact config marker was unavailable for fault recovery restart")
    content = content.replace(
        marker,
        "request_artifact:\n  reconcile_interval_seconds: 60\n  backend:",
        1,
    )
    ensure_private_file(instance.config_file, content.encode())


def _run_artifact_stop_start(
    instance: AcceptanceInstance, manager: BudgetedManager, api_key: str,
    totp_secret: str,
    direct_model: str, logical_model: str, budget: RequestBudget,
    run_dir: pathlib.Path, run_id: str, upstream_port: int, upstream_token: str,
) -> dict[str, Any]:
    dependency = None
    if instance.layout == "full":
        dependency = f"{instance.project}-minio-1"
        assert_manifest_resource_owned(run_dir, "containers", dependency)
        run_command(["docker", "stop", "--time", "10", dependency], timeout=30)
    else:
        _set_local_artifact_directory_mode(instance, 0o500)
    group = f"r98-{run_id}-{instance.layout}-artifact-fault"
    correlations = [f"{group}-0000"]
    try:
        failed, failed_summary = run_batch(host="127.0.0.1", port=instance.app_port, api_key=api_key, direct_model=direct_model, logical_model=logical_model, correlations=correlations, stream=False, concurrency=1, budget=budget, budget_group="fault_recovery_shutdown", timeout_seconds=30)
        failed_summary["upstream_active_peak"] = _assert_fixture_once(fixture_status(upstream_port, upstream_token), correlations, group, 1)
        failed_facts = wait_for_facts(instance, [failed[0].request_id])
        if failed_facts["artifact_failures"] != 4:
            raise HarnessError(f"{instance.layout} Artifact outage did not persist four typed failures: {failed_facts}")
        degraded = scrape_metrics(instance, budget)
        if degraded["artifact_accepting"] != 0 or degraded["artifact_failures"] < 4:
            raise HarnessError(f"{instance.layout} Artifact outage was not observable: {degraded}")
    finally:
        if dependency is not None:
            run_command(["docker", "start", dependency], timeout=60)
            _wait_minio_live(dependency)
        else:
            _set_local_artifact_directory_mode(instance, 0o700)
    _enable_fault_recovery_reconciliation_interval(instance)
    run_command(["docker", "restart", "--time", "30", instance.cyder_container], timeout=90)
    ready = _wait_ready_status(instance, budget, 200)
    reconcile_snapshot: dict[str, Any] = {}
    deadline = time.monotonic() + 90
    while time.monotonic() < deadline:
        try:
            reconcile_snapshot = scrape_artifact_recovery(instance, budget)
        except (HarnessError, OSError):
            time.sleep(0.25)
            continue
        if reconcile_snapshot.get("accepting") == 1 and reconcile_snapshot.get("passes", 0) >= 1 and reconcile_snapshot.get("last_recovery", 0) > 0:
            break
        time.sleep(0.25)
    else:
        raise HarnessError(f"{instance.layout} Artifact reconciliation did not recover after restart: {reconcile_snapshot}")
    recovery_group = f"r98-{run_id}-{instance.layout}-artifact-recovery"
    recovery_correlations = [f"{recovery_group}-{ordinal:04d}" for ordinal in range(4)]
    recovered, recovery_summary = run_batch(host="127.0.0.1", port=instance.app_port, api_key=api_key, direct_model=direct_model, logical_model=logical_model, correlations=recovery_correlations, stream=False, concurrency=4, budget=budget, budget_group="fault_recovery_shutdown", timeout_seconds=30)
    recovery_summary["upstream_active_peak"] = _assert_fixture_once(fixture_status(upstream_port, upstream_token), recovery_correlations, recovery_group, 4)
    recovered_facts = wait_for_facts(instance, [item.request_id for item in recovered])
    failed_after = _sql_counts_sqlite(instance, [failed[0].request_id]) if instance.layout == "minimal" else _sql_counts_postgres(instance, [failed[0].request_id])
    if recovered_facts["artifact_failures"] != 0 or failed_after["artifact_failures"] != 4:
        raise HarnessError(f"{instance.layout} Artifact recovery rewrote immutable outcomes")
    request_id = recovered[0].request_id
    manager.relogin(totp_secret)
    metadata = manager.expect("GET", f"/ai/manager/api/request-records/{request_id}/artifacts", authenticated=True)
    artifact = next(item for item in metadata["artifacts"] if item["artifact_kind"] == "UPSTREAM_RESPONSE")
    response = manager.raw("GET", f"/ai/manager/api/request-records/{request_id}/artifacts/upstream-response/content", authenticated=True, headers={"Accept-Encoding": "gzip"})
    if response.status != 200 or response.header("Content-Encoding") != "gzip":
        raise HarnessError(f"{instance.layout} authenticated Artifact gzip readback failed")
    identity = gzip.decompress(response.body)
    if hashlib.sha256(identity).hexdigest() != artifact["content_sha256"] or hashlib.sha256(response.body).hexdigest() != artifact["object_sha256"]:
        raise HarnessError(f"{instance.layout} Artifact readback hash verification failed")
    return {"failed": failed_summary, "failed_facts": failed_after, "degraded": {"accepting": degraded["artifact_accepting"], "failure_reasons": degraded["artifact_failure_reasons"]}, "restart_readiness": ready, "fault_recovery_reconciliation_interval_seconds": 60, "reconciliation_recovery_at": reconcile_snapshot["last_recovery"], "recovery": recovery_summary, "recovery_facts": recovered_facts, "readback": {"encoding": "gzip", "identity_bytes": len(identity), "content_sha256_verified": True, "object_sha256_verified": True}}


def _docker_logs(instance: AcceptanceInstance) -> bytes:
    return run_command(
        ["docker", "logs", instance.cyder_container],
        timeout=30,
        sensitive=instance.secrets.values(),
    ).stdout


def _wait_fixture_group_active(
    upstream_port: int,
    upstream_token: str,
    group: str,
    expected: int,
) -> dict[str, Any]:
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline:
        status = fixture_status(upstream_port, upstream_token)
        if int((status.get("group_in_flight") or {}).get(group, 0)) >= expected:
            return status
        time.sleep(0.02)
    raise HarnessError(f"shutdown group {group} never reached {expected} upstream requests")


def _wait_log_event(instance: AcceptanceInstance, offset: int, event: str) -> bytes:
    deadline = time.monotonic() + 30
    latest = b""
    marker = f"event={event}".encode()
    while time.monotonic() < deadline:
        latest = _docker_logs(instance)[offset:]
        if marker in latest:
            return latest
        time.sleep(0.05)
    raise HarnessError(f"{instance.layout} did not log {event} after signal")


def _wait_container_exit(instance: AcceptanceInstance) -> tuple[int, float]:
    started = time.monotonic()
    deadline = started + 330
    while time.monotonic() < deadline:
        state = json.loads(
            run_command(
                ["docker", "inspect", instance.cyder_container, "--format", "{{json .State}}"],
                timeout=30,
            ).stdout
        )
        if state.get("Status") in ("exited", "dead"):
            return int(state.get("ExitCode", -1)), time.monotonic() - started
        time.sleep(0.1)
    raise HarnessError(f"{instance.layout} process exceeded the 330 second shutdown deadline")


def _shutdown_log_summary(logs: bytes, *, forced: bool) -> dict[str, Any]:
    text = logs.decode(errors="replace")
    phases = (
        "request_cleanup",
        "request_artifact_reconciler",
        "request_artifact_drain",
        "request_evidence_finalization",
        "request_record_drain",
        "cost_analysis_rebuild",
        "periodic_workers",
        "database_runtime",
    )
    if "event=startup.shutdown_signal_received" not in text:
        raise HarnessError("shutdown log omitted external signal receipt")
    if "event=startup.server_shutdown_complete" not in text:
        raise HarnessError("shutdown log omitted persistence completion")
    if "event=shutdown.drain_completed completed=true" not in text:
        raise HarnessError("shutdown drain did not complete")
    positions = []
    for phase in phases:
        started = text.find(f"event=persistence.shutdown_phase_started phase={phase}")
        completed = text.find(f"event=persistence.shutdown_phase_completed phase={phase}")
        if started < 0 or completed < started:
            raise HarnessError(f"shutdown phase {phase} did not complete in owner order")
        positions.append(started)
    if positions != sorted(positions):
        raise HarnessError("shutdown persistence phase order drifted")
    escalated = "event=shutdown.escalated" in text
    if escalated != forced:
        raise HarnessError(f"shutdown escalation observation drifted: forced={forced}, logged={escalated}")
    return {
        "signal_received": True,
        "escalated": escalated,
        "drain_completed": True,
        "persistence_phases": list(phases),
    }


def _run_protocol_faults(
    instance: AcceptanceInstance,
    governed_key: str,
    direct_model: str,
    logical_model: str,
    budget: RequestBudget,
    run_id: str,
    upstream_port: int,
    upstream_token: str,
) -> dict[str, Any]:
    group = f"r98-{run_id}-{instance.layout}-governed-429"
    correlations = [f"{group}-{ordinal:04d}" for ordinal in range(5)]
    results = [
        send_proxy_raw(
            host="127.0.0.1",
            port=instance.app_port,
            api_key=governed_key,
            direct_model=direct_model,
            logical_model=logical_model,
            correlation=correlation,
            ordinal=ordinal,
            budget=budget,
        )
        for ordinal, correlation in enumerate(correlations)
    ]
    statuses = [item["status"] for item in results]
    if statuses != [200, 200, 200, 200, 429]:
        raise HarnessError(f"{instance.layout} governed 429 sequence drifted: {statuses}")
    status = fixture_status(upstream_port, upstream_token)
    _assert_fixture_once(status, correlations[:4], group, 1)
    if (status.get("correlations") or {}).get(correlations[4], 0) != 0:
        raise HarnessError(f"{instance.layout} rate-limited request reached the upstream")
    accepted_ids = [item["request_id"] for item in results[:4]]
    accepted_facts = wait_for_facts(instance, accepted_ids)
    rejected_id = results[4]["request_id"]
    deadline = time.monotonic() + 180
    rejected_facts: dict[str, Any] = {}
    while time.monotonic() < deadline:
        rejected_facts = (
            _sql_counts_sqlite(instance, [rejected_id])
            if instance.layout == "minimal"
            else _sql_counts_postgres(instance, [rejected_id])
        )
        if rejected_facts.get("request_records") == 1:
            break
        time.sleep(0.25)
    if (
        rejected_facts.get("request_records") != 1
        or rejected_facts.get("distinct_request_ids") != 1
        or rejected_facts.get("status_counts") != {"ERROR": 1}
    ):
        raise HarnessError(f"{instance.layout} authenticated 429 rejection record drifted")
    return {
        "statuses": statuses,
        "accepted_facts": accepted_facts,
        "rejected_facts": rejected_facts,
        "upstream_calls": 4,
    }


def _wait_restart_ready(instance: AcceptanceInstance, budget: RequestBudget) -> list[int]:
    statuses: list[int] = []
    deadline = time.monotonic() + 300
    while time.monotonic() < deadline:
        budget.consume("fault_recovery_shutdown")
        connection = http.client.HTTPConnection("127.0.0.1", instance.app_port, timeout=5)
        try:
            connection.request("GET", "/ai/ready")
            response = connection.getresponse()
            response.read()
            statuses.append(response.status)
            if response.status == 200:
                return statuses
        except OSError:
            statuses.append(0)
        finally:
            connection.close()
        time.sleep(0.25)
    raise HarnessError(f"{instance.layout} did not become ready after natural shutdown restart")


def _run_shutdown_scenarios(
    instance: AcceptanceInstance,
    api_key: str,
    direct_model: str,
    logical_model: str,
    budget: RequestBudget,
    run_dir: pathlib.Path,
    run_id: str,
    upstream_port: int,
    upstream_token: str,
) -> tuple[dict[str, Any], dict[str, Any]]:
    def execute(kind: str, *, forced: bool) -> tuple[list[dict[str, Any]], list[str], int]:
        group = f"r98-{run_id}-{instance.layout}-shutdown-{kind}"
        suffix = "cancel" if forced else "grace"
        correlations = [f"{group}-{suffix}-{ordinal:04d}" for ordinal in range(4)]
        holder: dict[str, Any] = {}

        def load() -> None:
            try:
                holder["results"] = run_shutdown_stream_batch(
                    host="127.0.0.1",
                    port=instance.app_port,
                    api_key=api_key,
                    direct_model=direct_model,
                    logical_model=logical_model,
                    correlations=correlations,
                    budget=budget,
                )
            except Exception as error:
                holder["error"] = error

        log_offset = len(_docker_logs(instance))
        thread = threading.Thread(target=load, name=f"r98-{kind}-shutdown-load")
        thread.start()
        _wait_fixture_group_active(upstream_port, upstream_token, f"{group}-{suffix}", 4)
        assert_manifest_resource_owned(
            run_dir,
            "containers",
            instance.cyder_container,
        )
        run_command(["docker", "kill", "--signal", "TERM", instance.cyder_container], timeout=30)
        _wait_log_event(instance, log_offset, "shutdown.started")
        signal_count = 1
        if forced:
            run_command(["docker", "kill", "--signal", "TERM", instance.cyder_container], timeout=30)
            _wait_log_event(instance, log_offset, "shutdown.escalated")
            signal_count = 2
        thread.join(timeout=150)
        if thread.is_alive():
            raise HarnessError(f"{instance.layout} {kind} shutdown client did not terminate")
        if "error" in holder:
            raise HarnessError(
                f"{instance.layout} {kind} shutdown load failed: {type(holder['error']).__name__}"
            ) from holder["error"]
        return holder["results"], correlations, signal_count

    natural_started = time.monotonic()
    natural_results, natural_correlations, natural_signals = execute("natural", forced=False)
    natural_exit, natural_wait = _wait_container_exit(instance)
    natural_duration = time.monotonic() - natural_started
    natural_logs = _docker_logs(instance)
    natural_log_start = natural_logs.rfind(b"event=startup.shutdown_signal_received")
    natural_segment = natural_logs[natural_log_start:] if natural_log_start >= 0 else natural_logs
    natural_log = _shutdown_log_summary(natural_segment, forced=False)
    if natural_exit != 0 or not all(item["complete"] for item in natural_results):
        raise HarnessError(f"{instance.layout} natural shutdown did not complete streams with exit 0")
    natural_ids = [item["request_id"] for item in natural_results]
    natural_facts = wait_for_facts(instance, natural_ids)
    write_private_json(
        run_dir / "raw" / f"{instance.layout}-shutdown-natural-facts.json",
        natural_facts,
    )
    if natural_facts["status_counts"] != {"SUCCESS": 4} or natural_facts["artifact_failures"] != 0:
        raise HarnessError(f"{instance.layout} natural shutdown facts were incomplete")

    run_command(["docker", "start", instance.cyder_container], timeout=60)
    restart_readiness = _wait_restart_ready(instance, budget)

    forced_log_offset = len(_docker_logs(instance))
    forced_started = time.monotonic()
    forced_results, forced_correlations, forced_signals = execute("forced", forced=True)
    forced_exit, forced_wait = _wait_container_exit(instance)
    forced_duration = time.monotonic() - forced_started
    forced_logs = _docker_logs(instance)[forced_log_offset:]
    forced_log = _shutdown_log_summary(forced_logs, forced=True)
    if forced_exit != 0 or not all(item["first_event"] for item in forced_results):
        raise HarnessError(f"{instance.layout} forced shutdown did not preserve committed streams with exit 0")
    if any(item["complete"] for item in forced_results):
        raise HarnessError(f"{instance.layout} forced shutdown unexpectedly completed a hanging stream")
    forced_ids = [item["request_id"] for item in forced_results]
    forced_facts = wait_for_facts(instance, forced_ids)
    write_private_json(
        run_dir / "raw" / f"{instance.layout}-shutdown-forced-facts.json",
        forced_facts,
    )
    if forced_facts["status_counts"] != {"CANCELLED": 4} or forced_facts["artifact_failures"] != 0:
        raise HarnessError(f"{instance.layout} forced shutdown facts were not cancelled and preserved")
    partial = sum(
        item["count"]
        for item in forced_facts.get("artifact_breakdown") or []
        if item["capture_outcome"] == "PARTIAL" and item["object_state"] == "PRESENT"
    )
    if partial < 8:
        raise HarnessError(f"{instance.layout} forced shutdown did not persist response partial artifacts")
    status = fixture_status(upstream_port, upstream_token)
    _assert_fixture_once(status, natural_correlations, natural_correlations[0].rsplit("-", 1)[0], 4)
    _assert_fixture_once(status, forced_correlations, forced_correlations[0].rsplit("-", 1)[0], 4)
    write_private_json(run_dir / "raw" / f"{instance.layout}-shutdown-natural-requests.json", natural_results)
    write_private_json(run_dir / "raw" / f"{instance.layout}-shutdown-forced-requests.json", forced_results)
    return (
        {
            "signals": natural_signals,
            "exit_code": natural_exit,
            "duration_seconds": round(natural_duration, 3),
            "container_exit_wait_seconds": round(natural_wait, 3),
            "streams": natural_results,
            "facts": natural_facts,
            "logs": natural_log,
            "restart_readiness": restart_readiness,
        },
        {
            "signals": forced_signals,
            "exit_code": forced_exit,
            "duration_seconds": round(forced_duration, 3),
            "container_exit_wait_seconds": round(forced_wait, 3),
            "streams": forced_results,
            "facts": forced_facts,
            "logs": forced_log,
        },
    )


def _sql_counts_sqlite(instance: AcceptanceInstance, request_ids: list[str]) -> dict[str, Any]:
    database = instance.data_dir / "db" / "cyder.sqlite"
    connection = sqlite3.connect(f"file:{database}?mode=ro", uri=True)
    try:
        placeholders = ",".join("?" for _ in request_ids)
        records = connection.execute(
            f"SELECT record_id, request_id FROM request_record WHERE request_id IN ({placeholders})",
            request_ids,
        ).fetchall()
        record_ids = [row[0] for row in records]
        id_placeholders = ",".join("?" for _ in record_ids)
        def count(table: str, extra: str = "") -> int:
            return int(connection.execute(f"SELECT COUNT(*) FROM {table} WHERE request_record_id IN ({id_placeholders}) {extra}", record_ids).fetchone()[0])
        breakdown = connection.execute(
            f"SELECT capture_outcome, object_state, json_extract(manifest_payload, '$.manifest.failure_code'), COUNT(*) FROM request_artifact WHERE request_record_id IN ({id_placeholders}) GROUP BY 1,2,3 ORDER BY 1,2,3",
            record_ids,
        ).fetchall()
        statuses = connection.execute(
            f"SELECT status, COUNT(*) FROM request_record WHERE request_id IN ({placeholders}) GROUP BY status ORDER BY status",
            request_ids,
        ).fetchall()
        return {
            "request_records": len(records), "distinct_request_ids": len({row[1] for row in records}),
            "usage_facts": count("usage_fact"), "cost_facts": count("cost_fact"),
            "artifacts": count("request_artifact"),
            "artifact_failures": count("request_artifact", "AND (capture_outcome='FAILED' OR object_state<>'PRESENT')"),
            "artifact_breakdown": [
                {"capture_outcome": row[0], "object_state": row[1], "failure_code": row[2], "count": row[3]}
                for row in breakdown
            ],
            "status_counts": {row[0]: row[1] for row in statuses},
        }
    finally:
        connection.close()


def _sql_counts_postgres(instance: AcceptanceInstance, request_ids: list[str]) -> dict[str, Any]:
    values = ",".join(f"('{value}')" for value in request_ids)
    sql = f"""
WITH expected(request_id) AS (VALUES {values}), selected AS (
 SELECT r.record_id, r.request_id FROM request_record r JOIN expected e USING(request_id)
)
SELECT json_build_object(
 'request_records',(SELECT count(*) FROM selected),
 'distinct_request_ids',(SELECT count(DISTINCT request_id) FROM selected),
 'usage_facts',(SELECT count(*) FROM usage_fact u JOIN selected s USING(record_id)),
 'cost_facts',(SELECT count(*) FROM cost_fact c JOIN selected s ON c.request_record_id=s.record_id),
 'artifacts',(SELECT count(*) FROM request_artifact a JOIN selected s ON a.request_record_id=s.record_id),
 'artifact_failures',(SELECT count(*) FROM request_artifact a JOIN selected s ON a.request_record_id=s.record_id WHERE a.capture_outcome='FAILED' OR a.object_state<>'PRESENT'),
 'status_counts',(SELECT json_object_agg(grouped.status, grouped.count) FROM (SELECT r.status, count(*) FROM request_record r JOIN expected e USING(request_id) GROUP BY r.status) grouped),
 'artifact_breakdown',(SELECT json_agg(row_to_json(grouped)) FROM (SELECT a.capture_outcome, a.object_state, a.manifest_payload::json->'manifest'->>'failure_code' AS failure_code, count(*) FROM request_artifact a JOIN selected s ON a.request_record_id=s.record_id GROUP BY 1,2,3 ORDER BY 1,2,3) grouped)
);"""
    # usage_fact joins by request_record_id, not the parent alias.
    sql = sql.replace("usage_fact u JOIN selected s USING(record_id)", "usage_fact u JOIN selected s ON u.request_record_id=s.record_id")
    result = run_command(
        [
            "docker", "exec", "-i", f"{instance.project}-postgres-1",
            "psql", "-U", "cyder-api", "-d", "cyder-api", "-At", "-v", "ON_ERROR_STOP=1",
        ],
        input_bytes=sql.encode(), timeout=120, sensitive=instance.secrets.values(),
    )
    value = json.loads(result.stdout)
    return {
        key: int(item) if key not in ("artifact_breakdown", "status_counts") else item
        for key, item in value.items()
    }


def wait_for_facts(instance: AcceptanceInstance, request_ids: list[str]) -> dict[str, Any]:
    deadline = time.monotonic() + 180
    latest: dict[str, int] = {}
    while time.monotonic() < deadline:
        try:
            latest = _sql_counts_sqlite(instance, request_ids) if instance.layout == "minimal" else _sql_counts_postgres(instance, request_ids)
            expected = len(request_ids)
            if latest.get("request_records") == expected and latest.get("distinct_request_ids") == expected and latest.get("usage_facts") == expected and latest.get("cost_facts") == expected and latest.get("artifacts") == expected * 4:
                return latest
        except (sqlite3.Error, HarnessError, ValueError, json.JSONDecodeError):
            pass
        time.sleep(0.25)
    raise HarnessError(f"{instance.layout} facts did not converge: {latest}")


def wait_for_resource_convergence(instance: AcceptanceInstance, budget: RequestBudget) -> dict[str, Any]:
    deadline = time.monotonic() + 180
    keys = (
        "proxy_in_flight", "evidence_queue_depth", "evidence_buffered_bytes", "database_waiting",
        "artifact_queue_depth", "artifact_buffered_plaintext_bytes", "artifact_in_flight",
        "artifact_buffered_s3_compressed_bytes",
        "artifact_active_stream_sessions", "artifact_queued_stream_batches",
        "artifact_disk_reserved_bytes", "artifact_stream_disk_reserved_bytes",
    )
    latest: dict[str, Any] = {}
    while time.monotonic() < deadline:
        latest = scrape_metrics(instance, budget)
        if all(latest[key] == 0 for key in keys):
            if latest["artifact_failures"] != 0:
                raise HarnessError(
                    f"{instance.layout} Artifact Writer failed in a normal stage: "
                    f"{latest['artifact_failure_reasons']}"
                )
            return latest
        time.sleep(1)
    raise HarnessError(f"{instance.layout} logical resources did not converge: {latest}")


def _start_fixture(run_dir: pathlib.Path, run_id: str, manifest: dict[str, Any]) -> tuple[int, str, subprocess.Popen[bytes], Any]:
    port = reserve_port()
    token = random_hex(24)
    ready_file = run_dir / "work" / "fixture-ready.json"
    config_path = run_dir / "secrets" / "fixture.json"
    ensure_private_file(config_path, (json.dumps({"port": port, "token": token, "ready_file": str(ready_file)}) + "\n").encode())
    log = (run_dir / "raw" / "fixture.log").open("wb")
    (run_dir / "raw" / "fixture.log").chmod(0o600)
    process = subprocess.Popen(
        [sys.executable, "-m", "r98_acceptance.fixture", str(config_path)],
        cwd=ROOT / "scripts", stdout=log, stderr=subprocess.STDOUT, start_new_session=True,
    )
    marker = str(config_path)
    manifest["processes"].append({"pid": process.pid, "run_id": run_id, "command_marker": marker, "active": True})
    write_private_json(run_dir / "resource-manifest.json", manifest)
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        if ready_file.exists():
            return port, token, process, log
        if process.poll() is not None:
            raise HarnessError("R9.8 upstream fixture exited before readiness")
        time.sleep(0.1)
    raise HarnessError("R9.8 upstream fixture readiness timed out")


def _image_binary_hash(image: str, run_id: str, manifest: dict[str, Any], manifest_path: pathlib.Path) -> str:
    name = f"cyder-r98-{run_id}-image-probe"
    entry = {"name": name, "run_id": run_id, "active": True}
    manifest["containers"].append(entry)
    write_private_json(manifest_path, manifest)
    # The daemon may outlive an interrupted CLI; cleanup retains ownership.
    output = run_command(
        ["docker", "run", "--rm", "--name", name, "--label", f"com.cyder.r98.run_id={run_id}", "--entrypoint", "sha256sum", image, "/opt/cyder/bin/cyder-api"],
        timeout=60,
    ).stdout.decode().split()[0]
    if len(output) != 64:
        raise HarnessError("image binary SHA-256 was unavailable")
    return output


def _verify_current_source_image(image_id: str) -> dict[str, Any]:
    """Rebuild the current Docker context and require the supplied image ID."""
    result = run_command(
        ["docker", "build", "--platform", "linux/amd64", "--quiet", "."],
        cwd=ROOT,
        timeout=1_800,
    )
    candidates = re.findall(rb"sha256:[0-9a-f]{64}", result.stdout)
    if not candidates:
        raise HarnessError("current-source Docker build did not return an image ID")
    rebuilt_image_id = candidates[-1].decode()
    if rebuilt_image_id != image_id:
        raise HarnessError("supplied acceptance image does not match a current-source Docker build")
    return {
        "method": "docker-build-current-context-id-match",
        "rebuilt_image_id": rebuilt_image_id,
        "matched": True,
    }


def run_http_acceptance(layouts: list[str], image: str, parent: pathlib.Path) -> pathlib.Path:
    run_dir, run_id = create_run_directory(parent)
    manifest = new_manifest(run_dir, run_id, "http-acceptance")
    source = source_identity(ROOT)
    image_identity = inspect_image(image)
    if image_identity.get("architecture") != "amd64" or image_identity.get("os") != "linux":
        raise HarnessError("R9.8 image must be linux/amd64")
    report = incomplete_report(source, image_identity, layouts)
    report["run_id"] = run_id
    budget: RequestBudget | None = None
    known_secrets: list[str] = []
    fixture_process = None
    fixture_log = None
    failure: Exception | None = None
    instances: list[AcceptanceInstance] = []
    active_resource_samplers: list[tuple[str, ResourceSampler]] = []
    active_metrics_samplers: list[tuple[str, MetricsSampler]] = []
    test_layers: dict[str, list[str]] = {}
    try:
        image_identity["source_build_verification"] = _verify_current_source_image(image_identity["id"])
        image_identity["binary_sha256"] = _image_binary_hash(image, run_id, manifest, run_dir / "resource-manifest.json")
        image_identity["source_worktree_sha256"] = source["worktree_sha256"]
        if set(layouts) == {"minimal", "full"}:
            report["test_executions"], test_layers = _run_required_test_layers(run_dir)
        upstream_port, upstream_token, fixture_process, fixture_log = _start_fixture(run_dir, run_id, manifest)
        known_secrets.append(upstream_token)
        for layout in layouts:
            budget = RequestBudget()
            instance = prepare_instance(run_dir, run_id, layout, image, upstream_port, upstream_token, manifest)
            instances.append(instance)
            known_secrets.extend(instance.secrets.values())
            limits = start_instance(instance, budget)
            manager, api_key, governed_key, direct_model, logical_model, totp_secret = bootstrap_configuration(
                instance, budget, upstream_port, upstream_token, known_secrets,
            )
            sampler = ResourceSampler(instance.cyder_container, run_dir / "raw" / f"{layout}-resource-samples.json")
            metrics_sampler = MetricsSampler(instance, budget)
            sampler.start()
            metrics_sampler.start()
            active_resource_samplers.append((layout, sampler))
            active_metrics_samplers.append((layout, metrics_sampler))
            warm_group = f"r98-{run_id}-{layout}-warmup"
            warm_correlations = [f"{warm_group}-{ordinal:04d}" for ordinal in range(16)]
            warm, _ = run_batch(
                host="127.0.0.1", port=instance.app_port, api_key=api_key,
                direct_model=direct_model, logical_model=logical_model, correlations=warm_correlations,
                stream=False, concurrency=4, budget=budget, budget_group="initialization", timeout_seconds=15,
            )
            _assert_fixture_once(fixture_status(upstream_port, upstream_token), warm_correlations, warm_group, 4)
            wait_for_resource_convergence(instance, budget)
            nonstream_ids, nonstream = _run_ladder(
                instance, api_key, direct_model, logical_model, budget, run_dir, run_id,
                upstream_port, upstream_token, False,
            )
            stream_ids, stream = _run_ladder(
                instance, api_key, direct_model, logical_model, budget, run_dir, run_id,
                upstream_port, upstream_token, True,
            )
            lifecycle_ids, lifecycle = _run_slow_cancel_large(
                instance, api_key, direct_model, logical_model, budget, run_dir, run_id,
                upstream_port, upstream_token,
            )
            competition_ids, competition = _run_competition(
                instance, manager, api_key, direct_model, logical_model, budget, run_dir, run_id,
                upstream_port, upstream_token,
            )
            request_ids = [result.request_id for result in warm] + nonstream_ids + stream_ids + competition_ids
            if len(set(request_ids)) != len(request_ids):
                raise HarnessError("canonical Request IDs were not unique")
            facts = wait_for_facts(instance, request_ids)
            write_private_json(run_dir / "raw" / f"{layout}-fact-counts.json", facts)
            if facts["artifact_failures"] != 0:
                raise HarnessError(f"{layout} normal Artifact outcomes failed: {facts['artifact_breakdown']}")
            final_metrics = scrape_metrics(instance, budget)
            if any(final_metrics[key] != 0 for key in (
                "proxy_in_flight", "evidence_queue_depth", "evidence_buffered_bytes",
                "database_waiting", "evidence_conflicts", "evidence_gaps", "notification_failed",
            )):
                raise HarnessError(f"{layout} logical resources or normal Evidence failures did not converge: {final_metrics}")
            protocol_fault = _run_protocol_faults(
                instance,
                governed_key,
                direct_model,
                logical_model,
                budget,
                run_id,
                upstream_port,
                upstream_token,
            )
            database_fault = None
            if layout == "full":
                database_fault = _run_postgres_stop_start(
                    instance, api_key, direct_model, logical_model, budget, run_dir, run_id,
                    upstream_port, upstream_token,
                )
            redis_fault = None
            if layout == "full":
                redis_fault = _run_redis_stop_start(
                    instance, manager, governed_key, direct_model, logical_model, budget,
                    run_dir, run_id, upstream_port, upstream_token,
                )
            artifact_fault = _run_artifact_stop_start(
                instance, manager, api_key, totp_secret, direct_model, logical_model, budget,
                run_dir, run_id, upstream_port, upstream_token,
            )
            # The Artifact fact rows can become visible just before the S3 worker
            # releases its last plaintext/stream reservations.  A shutdown test
            # must begin from the specified converged healthy state, not compete
            # with the preceding fault-recovery writes.
            wait_for_resource_convergence(instance, budget)
            metrics_samples = metrics_sampler.stop()
            resource_samples = sampler.stop()
            active_metrics_samplers = [item for item in active_metrics_samplers if item[1] is not metrics_sampler]
            active_resource_samplers = [item for item in active_resource_samplers if item[1] is not sampler]
            if resource_samples["count"] == 0 or metrics_samples["count"] == 0:
                raise HarnessError(f"{layout} required sampling was empty")
            graceful_shutdown, forced_shutdown = _run_shutdown_scenarios(
                instance,
                api_key,
                direct_model,
                logical_model,
                budget,
                run_dir,
                run_id,
                upstream_port,
                upstream_token,
            )
            write_private_json(run_dir / "raw" / f"{layout}-request-ids.json", request_ids)
            report["samples"][layout] = {"docker": resource_samples, "process": resource_samples, "metrics": metrics_samples}
            report["backends"][layout] = {"status": "passed", "limits": limits, "facts": facts}
            report["request_budget"]["layouts"][layout] = budget.snapshot()
            for scenario, values in (("normal_non_streaming", nonstream), ("normal_streaming", stream)):
                report["scenarios"][scenario]["layers"][f"{layout}-http"] = {"status": "passed", "steps": values}
                report["scenarios"][scenario]["concurrency"] = list(CONCURRENCY_LEVELS)
            report["scenarios"]["projection_competition"]["layers"][f"{layout}-http"] = {"status": "passed", "result": competition}
            report["scenarios"]["slow_cancel_large_response"]["layers"][f"{layout}-http"] = {
                "status": "passed",
                "request_count": len(lifecycle_ids),
                "result": lifecycle,
            }
            report["scenarios"]["protocol_faults"]["layers"][f"{layout}-http"] = {
                "status": "passed",
                "result": protocol_fault,
            }
            if database_fault is not None:
                report["scenarios"]["database_faults"]["layers"]["full-http"] = {
                    "status": "passed",
                    "result": database_fault,
                }
            if redis_fault is not None:
                report["scenarios"]["redis_fault"]["layers"]["full-http"] = {
                    "status": "passed", "result": redis_fault,
                }
            report["scenarios"]["artifact_faults"]["layers"][f"{layout}-http"] = {
                "status": "passed", "result": artifact_fault,
            }
            report["scenarios"]["temporary_reconciliation"]["layers"][f"{layout}-http"] = {
                "status": "passed",
                "reconciliation_recovery_at": artifact_fault["reconciliation_recovery_at"],
            }
            report["scenarios"]["graceful_shutdown"]["layers"][f"{layout}-http"] = {
                "status": "passed",
                "result": graceful_shutdown,
            }
            report["scenarios"]["forced_shutdown"]["layers"][f"{layout}-http"] = {
                "status": "passed",
                "result": forced_shutdown,
            }
        if set(layouts) == {"minimal", "full"}:
            layer_scenarios = {
                "service-sqlite": ("projection_competition",),
                "service-postgres": ("projection_competition",),
                "rust-owner-tests": (
                    "evidence_artifact_db_saturation",
                    "artifact_faults",
                    "temporary_reconciliation",
                    "supervisor_exit",
                ),
                "rust-four-protocol": ("protocol_faults", "slow_cancel_large_response"),
                "rust-sqlite": ("database_faults",),
                "postgres-runtime": ("database_faults",),
                "rust-fence-tests": ("graceful_shutdown", "forced_shutdown"),
            }
            for layer, scenarios in layer_scenarios.items():
                if not test_layers.get(layer):
                    raise HarnessError(f"required final test layer was empty: {layer}")
                for scenario in scenarios:
                    report["scenarios"][scenario]["layers"][layer] = {
                        "status": "passed",
                        "executions": test_layers[layer],
                    }
            for name, scenario in report["scenarios"].items():
                missing_layers = [
                    layer
                    for layer in scenario["required_layers"]
                    if (scenario["layers"].get(layer) or {}).get("status") != "passed"
                ]
                if missing_layers:
                    raise HarnessError(f"final scenario {name} omitted layers: {missing_layers}")
                scenario["status"] = "passed"
            report["missing"] = []
            report["final_status"] = "passed"
        else:
            report["missing"] = ["task 8 requires one final --layout both execution"]
    except Exception as error:
        report["final_status"] = "failed"
        report["failures"].append({"category": type(error).__name__})
        if budget is not None and instances:
            report["request_budget"]["layouts"][instances[-1].layout] = budget.snapshot()
        failure = error
    finally:
        for layout, sampler in active_metrics_samplers:
            with contextlib.suppress(Exception):
                summary = sampler.stop()
                report["samples"].setdefault(layout, {})["metrics"] = summary
        for layout, sampler in active_resource_samplers:
            with contextlib.suppress(Exception):
                summary = sampler.stop()
                report["samples"].setdefault(layout, {})["docker"] = summary
                report["samples"].setdefault(layout, {})["process"] = summary
        for instance in instances:
            with contextlib.suppress(Exception):
                logs = run_command(["docker", "logs", instance.cyder_container], timeout=30, sensitive=instance.secrets.values()).stdout
                ensure_private_file(run_dir / "raw" / f"{instance.layout}-cyder.log", logs)
        try:
            cleaned = cleanup_resources(run_dir)
            report["cleanup"] = cleaned["cleanup"]
        except Exception as error:
            report["final_status"] = "failed"
            report["cleanup"] = {"status": "failed", "failures": [type(error).__name__]}
            report["failures"].append({"category": "cleanup_failed", "error_type": type(error).__name__})
            if failure is None:
                failure = error
        with contextlib.suppress(Exception):
            assert_report_redacted(report, known_secrets)
            write_report(run_dir, report)
        if fixture_log is not None:
            fixture_log.close()
    if failure is not None:
        raise HarnessError(f"{failure}; RUN_DIR={run_dir}") from failure
    return run_dir
