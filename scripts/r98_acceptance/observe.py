"""External one-second Docker/process sampling for an R9.8 Cyder container."""

from __future__ import annotations

import json
import pathlib
import re
import threading
import time
from typing import Any

from .support import run_command, write_private_json


SIZE_RE = re.compile(r"^([0-9.]+)([KMGTP]?i?B)$")


def parse_size(value: str) -> int:
    match = SIZE_RE.fullmatch(value.strip())
    if not match:
        raise ValueError(f"unsupported Docker size: {value}")
    number = float(match.group(1))
    unit = match.group(2)
    powers = {"B": 0, "KB": 1, "KiB": 1, "MB": 2, "MiB": 2, "GB": 3, "GiB": 3, "TB": 4, "TiB": 4, "PB": 5, "PiB": 5}
    base = 1024 if "i" in unit else 1000
    return int(number * base ** powers[unit])


def _proc_value(path: pathlib.Path, key: str) -> int | None:
    try:
        for line in path.read_text().splitlines():
            if line.startswith(key + ":"):
                fields = line.split()
                return int(fields[1]) * 1024
    except (FileNotFoundError, PermissionError, ValueError):
        return None
    return None


class ResourceSampler:
    def __init__(self, container: str, output: pathlib.Path) -> None:
        self.container = container
        self.output = output
        self.samples: list[dict[str, Any]] = []
        self.failures = 0
        self._stop = threading.Event()
        self._thread: threading.Thread | None = None

    def start(self) -> None:
        self._thread = threading.Thread(target=self._run, name="r98-resource-sampler", daemon=True)
        self._thread.start()

    def stop(self) -> dict[str, Any]:
        self._stop.set()
        if self._thread:
            self._thread.join(timeout=10)
        write_private_json(self.output, {"interval_seconds": 1, "missed": self.failures, "samples": self.samples})
        rss = [sample["rss_bytes"] for sample in self.samples if sample.get("rss_bytes") is not None]
        memory = [sample["docker_memory_bytes"] for sample in self.samples if sample.get("docker_memory_bytes") is not None]
        cpu = [sample["cpu_percent"] for sample in self.samples if sample.get("cpu_percent") is not None]
        fds = [sample["fd_count"] for sample in self.samples if sample.get("fd_count") is not None]
        return {
            "interval_seconds": 1,
            "count": len(self.samples),
            "missed": self.failures,
            "rss_max_bytes": max(rss, default=None),
            "docker_memory_max_bytes": max(memory, default=None),
            "cpu_sample_max_percent": max(cpu, default=None),
            "fd_max": max(fds, default=None),
        }

    def _run(self) -> None:
        next_sample = time.monotonic()
        while not self._stop.is_set():
            try:
                self.samples.append(self._sample())
            except Exception:
                self.failures += 1
            next_sample += 1
            self._stop.wait(max(0, next_sample - time.monotonic()))

    def _sample(self) -> dict[str, Any]:
        stats_raw = run_command(
            ["docker", "stats", "--no-stream", "--format", "{{json .}}", self.container],
            timeout=10,
        ).stdout
        stats = json.loads(stats_raw)
        memory_value = str(stats.get("MemUsage", "0B / 0B")).split("/", 1)[0].strip()
        cpu_text = str(stats.get("CPUPerc", "0%")).rstrip("%")
        pid = int(run_command(["docker", "inspect", self.container, "--format", "{{.State.Pid}}"], timeout=10).stdout)
        proc = pathlib.Path(f"/proc/{pid}")
        try:
            fd_count = len(list((proc / "fd").iterdir()))
        except (FileNotFoundError, PermissionError):
            fd_count = None
        return {
            "monotonic": time.monotonic(),
            "cpu_percent": float(cpu_text),
            "docker_memory_bytes": parse_size(memory_value),
            "rss_bytes": _proc_value(proc / "status", "VmRSS"),
            "fd_count": fd_count,
        }
