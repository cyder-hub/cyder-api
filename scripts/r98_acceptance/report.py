"""R9.8 low-sensitivity report skeleton and completeness verifier."""

from __future__ import annotations

import json
import pathlib
import re
from typing import Any, Iterable

from .contracts import (
    CONCURRENCY_LEVELS,
    HTTP_BUDGETS,
    HTTP_HARD_LIMIT,
    REPORT_SCHEMA,
    SCENARIO_CONTRACTS,
    ContractError,
    RequestBudget,
)
from .support import write_private_json


HEX40 = re.compile(r"^[0-9a-f]{40}$")
HEX64 = re.compile(r"^[0-9a-f]{64}$")
FORBIDDEN_KEYS = {
    "authorization",
    "cookie",
    "set_cookie",
    "password",
    "secret",
    "api_key",
    "access_token",
    "refresh_token",
    "database_url",
}


def incomplete_report(source: dict[str, Any], image: dict[str, Any], layouts: list[str]) -> dict[str, Any]:
    return {
        "schema": REPORT_SCHEMA,
        "final_status": "incomplete",
        "limitations": [
            "finite short-run evidence only",
            "no long-running soak was performed",
            "results do not establish system limits or other-host capacity",
        ],
        "environment": {"platform": "linux/amd64", "cyder_limits": {"cpus": 2.0, "memory_bytes": 4 * 1024**3}},
        "source": source,
        "image": image,
        "configuration": {"layouts": layouts, "production_defaults_preserved": True},
        "request_budget": {
            "scope": "per-layout",
            "layouts": {layout: RequestBudget().snapshot() for layout in layouts},
        },
        "backends": {layout: {"status": "pending"} for layout in layouts},
        "scenarios": {
            name: {
                "status": "pending",
                "required_layers": list(layers),
                "layers": {},
            }
            for name, layers in SCENARIO_CONTRACTS.items()
        },
        "samples": {},
        "test_executions": [],
        "failures": [],
        "missing": ["tasks 3-8 acceptance scenarios are not implemented yet"],
        "ignored_failures": [],
        "cleanup": {"status": "pending"},
    }


def write_report(run_dir: pathlib.Path, report: dict[str, Any]) -> None:
    assert_report_redacted(report)
    write_private_json(run_dir / "report.json", report)


def _walk(value: Any, path: str = "$") -> Iterable[tuple[str, str | None, Any]]:
    if isinstance(value, dict):
        for key, child in value.items():
            yield f"{path}.{key}", str(key), child
            yield from _walk(child, f"{path}.{key}")
    elif isinstance(value, list):
        for index, child in enumerate(value):
            yield from _walk(child, f"{path}[{index}]")


def assert_report_redacted(report: dict[str, Any], known_secrets: Iterable[str] = ()) -> None:
    serialized = json.dumps(report, sort_keys=True, ensure_ascii=False)
    for secret in known_secrets:
        if secret and secret in serialized:
            raise ContractError("report contains a known acceptance secret")
    for path, key, value in _walk(report):
        normalized = (key or "").lower().replace("-", "_")
        if normalized in FORBIDDEN_KEYS:
            raise ContractError(f"report contains forbidden sensitive field: {path}")
        if isinstance(value, str) and ("?" in value and "://" in value):
            raise ContractError(f"report contains a URL query: {path}")


def _require(condition: bool, message: str, errors: list[str]) -> None:
    if not condition:
        errors.append(message)


def validate_complete_report(report: dict[str, Any]) -> None:
    errors: list[str] = []
    _require(report.get("schema") == REPORT_SCHEMA, "unknown report schema", errors)
    _require(report.get("final_status") == "passed", "final status is not passed", errors)
    limitations = report.get("limitations")
    _require(isinstance(limitations, list) and len(limitations) >= 3, "short-run limitations are missing", errors)

    source = report.get("source") or {}
    _require(bool(HEX40.fullmatch(str(source.get("head", "")))), "source HEAD is unverifiable", errors)
    _require(bool(HEX64.fullmatch(str(source.get("worktree_sha256", "")))), "source worktree hash is unverifiable", errors)
    image = report.get("image") or {}
    image_id = str(image.get("id", ""))
    _require(image_id.startswith("sha256:") and bool(HEX64.fullmatch(image_id.removeprefix("sha256:"))), "image ID is unverifiable", errors)
    _require(bool(HEX64.fullmatch(str(image.get("binary_sha256", "")))), "image binary hash is missing", errors)
    _require(image.get("source_worktree_sha256") == source.get("worktree_sha256"), "image/source identity does not match", errors)
    build_verification = image.get("source_build_verification") or {}
    _require(
        build_verification.get("method") == "docker-build-current-context-id-match"
        and build_verification.get("matched") is True
        and build_verification.get("rebuilt_image_id") == image_id,
        "image was not verified against a current-source Docker build",
        errors,
    )

    backends = report.get("backends") or {}
    for layout in ("minimal", "full"):
        _require((backends.get(layout) or {}).get("status") == "passed", f"backend {layout} did not pass", errors)

    budget_report = report.get("request_budget") or {}
    _require(budget_report.get("scope") == "per-layout", "HTTP budget scope is invalid", errors)
    layout_budgets = budget_report.get("layouts") or {}
    for layout in ("minimal", "full"):
        budget = layout_budgets.get(layout) or {}
        groups = budget.get("groups") or {}
        used_sum = 0
        for name, limit in HTTP_BUDGETS.items():
            group = groups.get(name) or {}
            used = group.get("used")
            _require(group.get("limit") == limit, f"{layout} HTTP budget limit drifted for {name}", errors)
            _require(isinstance(used, int) and not isinstance(used, bool) and 0 <= used <= limit, f"{layout} HTTP budget invalid for {name}", errors)
            if isinstance(used, int) and not isinstance(used, bool):
                used_sum += used
        _require(budget.get("used") == used_sum and 0 < used_sum <= HTTP_HARD_LIMIT, f"{layout} HTTP budget total is invalid", errors)
        _require(budget.get("hard_limit") == HTTP_HARD_LIMIT, f"{layout} HTTP hard limit drifted", errors)

    scenarios = report.get("scenarios") or {}
    for name, required_layers in SCENARIO_CONTRACTS.items():
        scenario = scenarios.get(name) or {}
        _require(scenario.get("status") == "passed", f"scenario {name} did not pass", errors)
        layers = scenario.get("layers") or {}
        for layer in required_layers:
            _require((layers.get(layer) or {}).get("status") == "passed", f"scenario {name} layer {layer} missing", errors)
    for ladder in ("normal_non_streaming", "normal_streaming"):
        _require((scenarios.get(ladder) or {}).get("concurrency") == list(CONCURRENCY_LEVELS), f"scenario {ladder} concurrency coverage is incomplete", errors)

    samples = report.get("samples") or {}
    for layout in ("minimal", "full"):
        layout_samples = samples.get(layout) or {}
        for kind in ("docker", "process"):
            sample = layout_samples.get(kind) or {}
            _require(sample.get("interval_seconds") == 1, f"{layout} {kind} sample interval is invalid", errors)
            _require(isinstance(sample.get("count"), int) and sample.get("count", 0) > 0, f"{layout} {kind} samples are missing", errors)
            _require(isinstance(sample.get("missed"), int) and sample.get("missed", -1) >= 0, f"{layout} {kind} missed count is missing", errors)

    executions = report.get("test_executions")
    _require(isinstance(executions, list) and len(executions) > 0, "zero test executions recorded", errors)
    if isinstance(executions, list):
        for execution in executions:
            _require(execution.get("status") == "passed", "a required test execution did not pass", errors)
            _require(isinstance(execution.get("matched"), int) and execution.get("matched", 0) > 0, "a test execution matched zero tests", errors)

    for field in ("failures", "missing", "ignored_failures"):
        _require(report.get(field) == [], f"report contains {field}", errors)
    _require((report.get("cleanup") or {}).get("status") == "passed", "cleanup is incomplete", errors)
    try:
        assert_report_redacted(report)
    except ContractError as error:
        errors.append(str(error))
    if errors:
        raise ContractError("report verification failed:\n- " + "\n- ".join(errors))


def verify_report(run_dir: pathlib.Path) -> dict[str, Any]:
    report_path = run_dir.resolve() / "report.json"
    if not report_path.is_file() or report_path.is_symlink():
        raise ContractError(f"report is missing or unsafe: {report_path}")
    report = json.loads(report_path.read_text(encoding="utf-8"))
    validate_complete_report(report)
    return report
