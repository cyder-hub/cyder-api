"""Isolated minimal/full Compose instance preparation for R9.8."""

from __future__ import annotations

import base64
import http.client
import json
import os
import pathlib
import secrets
import time
from dataclasses import dataclass
from typing import Any

from .contracts import ContractError, RequestBudget
from .support import (
    HarnessError,
    ROOT,
    ensure_private_file,
    random_hex,
    reserve_port,
    run_command,
    write_private_json,
)


MC_IMAGE = "quay.io/minio/mc@sha256:a7fe349ef4bd8521fb8497f55c6042871b2ae640607cf99d9bede5e9bdf11727"


@dataclass
class AcceptanceInstance:
    layout: str
    run_id: str
    project: str
    image: str
    app_port: int
    directory: pathlib.Path
    data_dir: pathlib.Path
    compose_file: pathlib.Path
    override_file: pathlib.Path
    env_file: pathlib.Path
    config_file: pathlib.Path
    secrets: dict[str, str]
    bucket: str | None
    browser_origin: str
    manifest: dict[str, Any]
    manifest_path: pathlib.Path

    @property
    def origin(self) -> str:
        return f"http://127.0.0.1:{self.app_port}"

    @property
    def cyder_container(self) -> str:
        return f"{self.project}-cyder-api-1"

    def compose(self, *arguments: str, timeout: int = 360):
        return run_command(
            [
                "docker", "compose", "--project-name", self.project,
                "--env-file", str(self.env_file),
                "-f", str(self.compose_file), "-f", str(self.override_file),
                *arguments,
            ],
            cwd=self.directory,
            timeout=timeout,
            sensitive=self.secrets.values(),
        )

    def save_manifest(self) -> None:
        write_private_json(self.manifest_path, self.manifest)


def _mkdir(path: pathlib.Path) -> None:
    path.mkdir(mode=0o700, parents=True, exist_ok=True)
    path.chmod(0o700)


def prepare_instance(
    run_dir: pathlib.Path,
    run_id: str,
    layout: str,
    image: str,
    upstream_port: int,
    upstream_token: str,
    manifest: dict[str, Any],
) -> AcceptanceInstance:
    directory = run_dir / "work" / layout
    data_dir = directory / "data"
    for path in (directory, data_dir, data_dir / "config", data_dir / "db", data_dir / "artifacts"):
        _mkdir(path)
    project = f"cyder-r98-{run_id}-{layout}"
    app_port = reserve_port()
    browser_origin = f"https://{layout}.cyder-r98.test"
    config_file = data_dir / "config" / "config.yaml"
    env_file = directory / ".env"
    override_file = directory / "compose.r98.yaml"
    compose_file = ROOT / "deploy" / layout / "compose.yaml"
    values = {
        "jwt": base64.urlsafe_b64encode(secrets.token_bytes(48)).decode().rstrip("="),
        "encryption": random_hex(32),
        "manager_password": f"R98-{layout}-{random_hex(18)}",
        "provider_secret": f"r98-provider-{random_hex(18)}",
        "metrics_secret": f"r98-metrics-{random_hex(18)}",
    }
    bucket = None
    if layout == "full":
        values.update({"postgres": random_hex(24), "redis": random_hex(24), "minio": random_hex(24)})
        bucket = f"cyder-r98-{run_id}"
    db_url = "/data/cyder/db/cyder.sqlite"
    if layout == "full":
        db_url = f"postgres://cyder-api:{values['postgres']}@postgres:5432/cyder-api"
    lines = [
        "host: 0.0.0.0", "port: 8000", "base_path: /ai",
        f"jwt_secret: '{values['jwt']}'", f"db_url: '{db_url}'",
        "prometheus:", "  enabled: true", f"  secret: '{values['metrics_secret']}'",
        "request_artifact:", "  backend:",
    ]
    if layout == "minimal":
        lines.extend([
            "    type: LOCAL", "    root: /data/cyder/artifacts",
            "cache:", "  catalog:", "    backend: memory",
            "runtime_state:", "  backend: memory",
        ])
    else:
        lines.extend([
            "    type: S3", "    endpoint_url: http://minio:9000", "    region: us-east-1",
            f"    bucket: '{bucket}'", "    key_prefix: null", "    access_key_id: cyder-api",
            f"    secret_access_key: '{values['minio']}'",
            "redis:", f"  url: 'redis://default:{values['redis']}@redis:6379/0'", "  pool_size: 5",
            f"  key_prefix: 'r98:{run_id}:'",
            "cache:", "  catalog:", "    backend: redis", "    redis:", "      key_prefix: 'cache:'",
            "runtime_state:", "  backend: redis", "  redis:", "    key_prefix: 'runtime:'",
            "  fallback_to_memory: false",
        ])
    lines.extend([
        "secret_encryption:", "  downstream_mode: recoverable",
        f"  encryption_key: '{values['encryption']}'",
    ])
    ensure_private_file(config_file, ("\n".join(lines) + "\n").encode())
    env_lines = [
        f"COMPOSE_PROJECT_NAME={project}", f"CYDER_HTTP_PORT=127.0.0.1:{app_port}",
        f"CYDER_DATA_PATH={data_dir}", f"CYDER_USER={os.getuid()}:{os.getgid()}",
        "CYDER_RESTART_POLICY=no", "CYDER_STOP_GRACE_PERIOD=330s",
        f"CYDER_MANAGER_AUTH_BROWSER_ORIGIN={browser_origin}",
    ]
    if layout == "full":
        env_lines.extend([
            "POSTGRES_DB=cyder-api", "POSTGRES_USER=cyder-api", f"POSTGRES_PASSWORD={values['postgres']}",
            f"REDIS_PASSWORD={values['redis']}", "MINIO_ROOT_USER=cyder-api",
            f"MINIO_ROOT_PASSWORD={values['minio']}", f"MINIO_BUCKET={bucket}", f"MC_IMAGE={MC_IMAGE}",
        ])
    ensure_private_file(env_file, ("\n".join(env_lines) + "\n").encode())
    service_names = ["cyder-api"] if layout == "minimal" else ["postgres", "redis", "minio", "cyder-api"]
    services: dict[str, Any] = {}
    for service in service_names:
        services[service] = {
            "restart": "no",
            "labels": {"com.cyder.r98.run_id": run_id},
        }
    services["cyder-api"].update({
        "image": image,
        "extra_hosts": ["host.docker.internal:host-gateway"],
        "cpus": 2.0,
        "mem_limit": "4g",
        "memswap_limit": "4g",
        "healthcheck": {"disable": True},
    })
    override: dict[str, Any] = {
        "services": services,
        "networks": {"default": {"labels": {"com.cyder.r98.run_id": run_id}}},
    }
    if layout == "full":
        override["volumes"] = {
            name: {"labels": {"com.cyder.r98.run_id": run_id}}
            for name in ("postgres-data", "redis-data", "minio-data")
        }
    ensure_private_file(override_file, (json.dumps(override, indent=2) + "\n").encode())

    for service in service_names:
        manifest["containers"].append({"name": f"{project}-{service}-1", "run_id": run_id, "active": True})
    manifest["networks"].append({"name": f"{project}_default", "run_id": run_id, "active": True})
    if layout == "full":
        for volume in ("postgres-data", "redis-data", "minio-data"):
            manifest["volumes"].append({"name": f"{project}_{volume}", "run_id": run_id, "active": True})
    manifest_path = run_dir / "resource-manifest.json"
    write_private_json(manifest_path, manifest)
    return AcceptanceInstance(
        layout, run_id, project, image, app_port, directory, data_dir, compose_file,
        override_file, env_file, config_file, values, bucket, browser_origin, manifest, manifest_path,
    )


def wait_service_healthy(instance: AcceptanceInstance, service: str, timeout: int = 180) -> None:
    container = f"{instance.project}-{service}-1"
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        state = json.loads(run_command(["docker", "inspect", container, "--format", "{{json .State}}"], timeout=30).stdout)
        if state.get("Health", {}).get("Status") == "healthy":
            return
        if state.get("Status") in ("exited", "dead"):
            raise HarnessError(f"{container} exited before healthy")
        time.sleep(1)
    raise HarnessError(f"{container} health timed out")


def _create_bucket(instance: AcceptanceInstance) -> None:
    assert instance.bucket is not None
    name = f"cyder-r98-{instance.run_id}-mc"
    entry = {"name": name, "run_id": instance.run_id, "active": True}
    instance.manifest["containers"].append(entry)
    instance.save_manifest()
    host = f"http://cyder-api:{instance.secrets['minio']}@minio:9000"
    # Keep ownership until cleanup confirms that Docker removed the container.
    run_command(
        [
            "docker", "run", "--rm", "--name", name,
            "--label", f"com.cyder.r98.run_id={instance.run_id}",
            "--network", f"{instance.project}_default", "--env", f"MC_HOST_cyder={host}",
            MC_IMAGE, "mb", "--ignore-existing", f"cyder/{instance.bucket}",
        ],
        timeout=120,
        sensitive=instance.secrets.values(),
    )


def start_instance(instance: AcceptanceInstance, budget: RequestBudget) -> dict[str, Any]:
    instance.compose("config", "--quiet", timeout=60)
    check_name = f"cyder-r98-{instance.run_id}-config-check"
    check_entry = {"name": check_name, "run_id": instance.run_id, "active": True}
    instance.manifest["containers"].append(check_entry)
    instance.save_manifest()
    # Keep ownership until cleanup confirms that Docker removed the container.
    run_command(
        [
            "docker", "run", "--rm", "--name", check_name,
            "--label", f"com.cyder.r98.run_id={instance.run_id}",
            "--network", "none", "--read-only", "--user", f"{os.getuid()}:{os.getgid()}",
            "--mount", f"type=bind,src={instance.config_file},dst=/input/config.yaml,readonly",
            "--env", "CYDER_CONFIG_PATH=/input/config.yaml", instance.image, "check", "config",
        ],
        timeout=90,
        sensitive=instance.secrets.values(),
    )
    if instance.layout == "full":
        instance.compose("up", "-d", "postgres", "redis", "minio", timeout=240)
        wait_service_healthy(instance, "postgres")
        wait_service_healthy(instance, "redis")
        _create_bucket(instance)
    instance.compose("up", "-d", "cyder-api", timeout=240)
    deadline = time.monotonic() + 300
    last_error = None
    while time.monotonic() < deadline:
        budget.consume("initialization")
        connection = http.client.HTTPConnection("127.0.0.1", instance.app_port, timeout=5)
        try:
            connection.request("GET", "/ai/ready")
            response = connection.getresponse()
            response.read()
            if response.status == 200:
                break
            last_error = f"HTTP {response.status}"
        except OSError as error:
            last_error = type(error).__name__
        finally:
            connection.close()
        time.sleep(1)
    else:
        raise HarnessError(f"{instance.layout} readiness timed out: {last_error}")
    raw = json.loads(run_command(["docker", "inspect", instance.cyder_container, "--format", "{{json .HostConfig}}"], timeout=30).stdout)
    limits = {
        "nano_cpus": raw.get("NanoCpus"), "memory_bytes": raw.get("Memory"),
        "memory_swap_bytes": raw.get("MemorySwap"), "restart": (raw.get("RestartPolicy") or {}).get("Name"),
    }
    if limits != {"nano_cpus": 2_000_000_000, "memory_bytes": 4 * 1024**3, "memory_swap_bytes": 4 * 1024**3, "restart": "no"}:
        raise ContractError(f"Cyder container limits were not enforced: {limits}")
    return limits
