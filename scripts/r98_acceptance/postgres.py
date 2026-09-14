"""Isolated PostgreSQL 17 target for the R9.8 destructive smoke tests."""

from __future__ import annotations

import contextlib
import json
import pathlib
import secrets
import time
import urllib.parse
from typing import Any

from .contracts import ContractError
from .resources import cleanup_resources, create_run_directory, new_manifest
from .support import ROOT, ensure_private_file, run_command, write_private_json


POSTGRES_IMAGE = "postgres:17.11-alpine3.23@sha256:9ae4e8f8d0284836a505f0b2e825144e32e20499856e7dc5f7b99e19d10eedd6"
BASELINE_TEST = "r99_postgres_terminal_schema_contract"
TASK2_TEST = "service::r98_acceptance::r98_postgres_evidence_bursts_and_projection_competition_are_complete"
TASK5_TESTS = (
    (
        "cyder-database",
        "runtime::tests::postgres_runtime_transactions_timeouts_and_pool_recovery_are_preserved",
        "CYDER_R322_POSTGRES_SMOKE_URL",
        "runtime",
    ),
    (
        "cyder-api",
        "service::request_evidence::writer::tests::postgres_writer_concurrency_retry_recovery_and_metrics_contract",
        "CYDER_TEST_POSTGRES_URL",
        "writer",
    ),
    (
        "cyder-api",
        "proxy::direct_execution_regression::evidence_artifact::postgres::postgres_proxy_persists_request_record_by_canonical_id",
        "CYDER_TEST_POSTGRES_URL",
        "proxy-canonical",
    ),
    (
        "cyder-api",
        "proxy::direct_execution_regression::evidence_artifact::postgres::postgres_saturated_writer_preserves_four_protocol_response_contracts",
        "CYDER_TEST_POSTGRES_URL",
        "proxy-saturated",
    ),
)


def _wait_ready(container: str) -> None:
    deadline = time.monotonic() + 60
    while time.monotonic() < deadline:
        try:
            logs = run_command(["docker", "logs", container], timeout=10).stdout.decode(
                errors="replace"
            )
            if "PostgreSQL init process complete; ready for start up." not in logs:
                time.sleep(0.25)
                continue
            run_command(
                ["docker", "exec", container, "pg_isready", "-U", "postgres", "-d", "postgres"],
                timeout=10,
            )
            return
        except Exception:
            time.sleep(0.25)
    raise ContractError("isolated PostgreSQL 17 did not become ready within 60 seconds")


def _mapped_port(container: str) -> int:
    result = run_command(["docker", "port", container, "5432/tcp"], timeout=30)
    endpoint = result.stdout.decode().strip().splitlines()[0]
    port = endpoint.rsplit(":", 1)[-1]
    if not port.isdigit():
        raise ContractError("cannot determine isolated PostgreSQL loopback port")
    return int(port)


def _prepare_databases(container: str, password: str) -> None:
    sql = b"""
CREATE DATABASE cyder_schema_test OWNER postgres;
CREATE ROLE cyder_r322 LOGIN PASSWORD :'cyder_password';
CREATE DATABASE cyder_r322_async_boundary OWNER cyder_r322;
"""
    run_command(
        ["docker", "exec", "-i", container, "psql", "-v", "ON_ERROR_STOP=1", "--set", f"cyder_password={password}", "-U", "postgres", "-d", "postgres"],
        input_bytes=sql,
        timeout=30,
        sensitive=(password,),
    )


def _run_exact_test(
    *,
    package: str,
    test: str,
    env_name: str,
    database_url: str,
    log_name: str,
    run_dir: pathlib.Path,
    password: str,
) -> dict[str, Any]:
    output = run_command(
        [
            "cargo", "test", "--locked", "-p", package, "--lib", test,
            "--", "--ignored", "--exact", "--nocapture",
        ],
        cwd=ROOT,
        timeout=900,
        env={env_name: database_url},
        sensitive=(password, database_url),
    )
    ensure_private_file(run_dir / "raw" / f"task5-{log_name}.log", output.stdout)
    text = output.stdout.decode(errors="replace")
    if "1 passed" not in text or "0 tests" in text:
        raise ContractError(f"PostgreSQL task 5 test did not record one pass: {test}")
    return {"test": test, "target_env": env_name, "matched": 1, "status": "passed"}


def run_postgres_tests(parent: pathlib.Path = pathlib.Path("/tmp")) -> pathlib.Path:
    run_dir, run_id = create_run_directory(parent)
    manifest = new_manifest(run_dir, run_id, "postgres-tests")
    password = secrets.token_urlsafe(30)
    env_file = run_dir / "secrets" / "postgres.env"
    ensure_private_file(
        env_file,
        f"POSTGRES_PASSWORD={password}\nPOSTGRES_USER=postgres\nPOSTGRES_DB=postgres\n".encode(),
    )
    container = f"cyder-r98-{run_id}-pg"
    manifest["containers"].append({"name": container, "run_id": run_id, "active": False})
    write_private_json(run_dir / "resource-manifest.json", manifest)
    summary: dict[str, Any] = {
        "schema": "cyder-r98-postgres-tests-v1",
        "status": "running",
        "image": POSTGRES_IMAGE,
        "targets": [
            {"database": "cyder_schema_test", "user": "postgres"},
            {"database": "cyder_r322_async_boundary", "user": "cyder_r322"},
        ],
        "executions": [],
    }
    try:
        run_command(
            [
                "docker", "run", "--detach", "--name", container,
                "--label", f"com.cyder.r98.run_id={run_id}",
                "--restart", "no", "--env-file", str(env_file),
                "--publish", "127.0.0.1::5432", POSTGRES_IMAGE,
            ],
            timeout=60,
        )
        manifest["containers"][0]["active"] = True
        write_private_json(run_dir / "resource-manifest.json", manifest)
        _wait_ready(container)
        _prepare_databases(container, password)
        port = _mapped_port(container)
        encoded = urllib.parse.quote(password, safe="")
        schema_url = f"postgresql://postgres:{encoded}@127.0.0.1:{port}/cyder_schema_test"
        runtime_url = f"postgresql://cyder_r322:{encoded}@127.0.0.1:{port}/cyder_r322_async_boundary"
        output = run_command(
            ["cargo", "test", "--locked", "-p", "cyder-database", "--test", "r99_postgres", BASELINE_TEST, "--", "--ignored", "--exact", "--nocapture"],
            cwd=ROOT,
            timeout=600,
            env={
                "CYDER_TEST_POSTGRES_URL": schema_url,
                # schema_contract_check.py uses local psql when available and
                # otherwise executes psql in this exact owned container.
                "R99_POSTGRES_CONTAINER": container,
            },
            sensitive=(password, schema_url),
        )
        raw_path = run_dir / "raw" / "r99_postgres_terminal_schema_contract.log"
        ensure_private_file(raw_path, output.stdout)
        text = output.stdout.decode(errors="replace")
        if "1 passed" not in text or "0 tests" in text:
            raise ContractError("PostgreSQL schema smoke did not record exactly one passing test")
        summary["executions"].append({"test": BASELINE_TEST, "matched": 1, "status": "passed"})

        output = run_command(
            [
                "cargo", "test", "--locked", "-p", "cyder-api", "--lib", TASK2_TEST,
                "--", "--ignored", "--exact", "--nocapture",
            ],
            cwd=ROOT,
            timeout=900,
            env={"CYDER_TEST_POSTGRES_URL": schema_url},
            sensitive=(password, schema_url),
        )
        raw_path = run_dir / "raw" / "r98_postgres_evidence_competition.log"
        ensure_private_file(raw_path, output.stdout)
        text = output.stdout.decode(errors="replace")
        if "1 passed" not in text or "0 tests" in text:
            raise ContractError("PostgreSQL R9.8 Evidence competition did not record exactly one passing test")
        summary["executions"].append({"test": TASK2_TEST, "matched": 1, "status": "passed"})
        for package, test, env_name, log_name in TASK5_TESTS:
            summary["executions"].append(
                _run_exact_test(
                    package=package,
                    test=test,
                    env_name=env_name,
                    database_url=runtime_url if env_name == "CYDER_R322_POSTGRES_SMOKE_URL" else schema_url,
                    log_name=log_name,
                    run_dir=run_dir,
                    password=password,
                )
            )
        summary["status"] = "passed"
    except BaseException as error:
        summary["status"] = "failed"
        summary["error_category"] = type(error).__name__
        raise
    finally:
        with contextlib.suppress(Exception):
            logs = run_command(["docker", "logs", container], timeout=30).stdout
            ensure_private_file(run_dir / "raw" / "postgres-container.log", logs)
        write_private_json(run_dir / "postgres-tests.json", summary)
        try:
            cleaned = cleanup_resources(run_dir)
            summary["cleanup"] = cleaned["cleanup"]
            write_private_json(run_dir / "postgres-tests.json", summary)
        except Exception as cleanup_error:
            summary["cleanup"] = {"status": "failed", "error_category": type(cleanup_error).__name__}
            write_private_json(run_dir / "postgres-tests.json", summary)
            if summary["status"] == "passed":
                raise
    return run_dir
