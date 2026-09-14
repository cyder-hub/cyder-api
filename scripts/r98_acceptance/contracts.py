"""Fixed R9.8 workload, budget, and deadline contracts."""

from __future__ import annotations

import threading
import time
from dataclasses import dataclass
from typing import Callable


REPORT_SCHEMA = "cyder-r98-acceptance-v1"
RESOURCE_SCHEMA = "cyder-r98-resources-v1"
RUN_PREFIX = "cyder-r98-"
RESOURCE_PREFIX = "cyder-r98-"
HTTP_HARD_LIMIT = 2_000
CONCURRENCY_LEVELS = (1, 4, 16, 32)

HTTP_BUDGETS = {
    "initialization": 100,
    "non_streaming_ladder": 512,
    "streaming_ladder": 128,
    "projection_competition": 128,
    "large_slow_cancel": 64,
    "fault_recovery_shutdown": 200,
    "observation_reconciliation": 800,
}

if sum(HTTP_BUDGETS.values()) != 1_932:
    raise RuntimeError("R9.8 HTTP budget contract must total 1,932")


SCENARIO_CONTRACTS = {
    "normal_non_streaming": ("minimal-http", "full-http"),
    "normal_streaming": ("minimal-http", "full-http"),
    "projection_competition": ("service-sqlite", "service-postgres", "minimal-http", "full-http"),
    "evidence_artifact_db_saturation": ("rust-owner-tests",),
    "protocol_faults": ("rust-four-protocol", "minimal-http", "full-http"),
    "slow_cancel_large_response": ("rust-four-protocol", "minimal-http", "full-http"),
    "database_faults": ("rust-sqlite", "postgres-runtime", "full-http"),
    "redis_fault": ("full-http",),
    "artifact_faults": ("rust-owner-tests", "minimal-http", "full-http"),
    "temporary_reconciliation": ("rust-owner-tests", "minimal-http", "full-http"),
    "supervisor_exit": ("rust-owner-tests",),
    "graceful_shutdown": ("rust-fence-tests", "minimal-http", "full-http"),
    "forced_shutdown": ("rust-fence-tests", "minimal-http", "full-http"),
}


class ContractError(RuntimeError):
    """Raised when a fixed acceptance contract would be violated."""


class RequestBudget:
    """Thread-safe shared HTTP attempt counter with group and run limits."""

    def __init__(self) -> None:
        self._counts = {name: 0 for name in HTTP_BUDGETS}
        self._lock = threading.Lock()

    def consume(self, group: str, count: int = 1) -> int:
        if group not in HTTP_BUDGETS:
            raise ContractError(f"unknown HTTP budget group: {group}")
        if not isinstance(count, int) or isinstance(count, bool) or count <= 0:
            raise ContractError("HTTP budget consumption must be a positive integer")
        with self._lock:
            group_total = self._counts[group] + count
            run_total = sum(self._counts.values()) + count
            if group_total > HTTP_BUDGETS[group]:
                raise ContractError(
                    f"HTTP budget exhausted for {group}: {group_total}>{HTTP_BUDGETS[group]}"
                )
            if run_total > HTTP_HARD_LIMIT:
                raise ContractError(f"HTTP run budget exhausted: {run_total}>{HTTP_HARD_LIMIT}")
            self._counts[group] = group_total
            return run_total

    def snapshot(self) -> dict[str, object]:
        with self._lock:
            counts = dict(self._counts)
        return {
            "hard_limit": HTTP_HARD_LIMIT,
            "planned_limit": sum(HTTP_BUDGETS.values()),
            "used": sum(counts.values()),
            "groups": {
                name: {"limit": HTTP_BUDGETS[name], "used": counts[name]}
                for name in HTTP_BUDGETS
            },
        }


@dataclass
class Deadline:
    """Monotonic bounded-operation deadline with explicit cancellation."""

    timeout_seconds: float
    clock: Callable[[], float] = time.monotonic

    def __post_init__(self) -> None:
        if self.timeout_seconds <= 0:
            raise ContractError("deadline must be positive")
        self._started = self.clock()
        self._cancelled = threading.Event()

    def cancel(self) -> None:
        self._cancelled.set()

    @property
    def cancelled(self) -> bool:
        return self._cancelled.is_set()

    def remaining(self) -> float:
        return max(0.0, self.timeout_seconds - (self.clock() - self._started))

    def require_active(self) -> float:
        if self.cancelled:
            raise ContractError("operation cancelled")
        remaining = self.remaining()
        if remaining <= 0:
            raise ContractError("operation deadline exceeded")
        return remaining
