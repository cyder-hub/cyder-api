"""Private run directories and fail-closed owned-resource cleanup."""

from __future__ import annotations

import contextlib
import json
import os
import pathlib
import re
import secrets
import shutil
import signal
import tempfile
import time
from typing import Any, Callable

from .contracts import RESOURCE_PREFIX, RESOURCE_SCHEMA, RUN_PREFIX, ContractError
from .support import run_command, write_private_json


RUN_ID_RE = re.compile(r"^[0-9a-f]{12}$")


def is_within(path: pathlib.Path, parent: pathlib.Path) -> bool:
    try:
        path.resolve().relative_to(parent.resolve())
    except ValueError:
        return False
    return True


def create_run_directory(parent: pathlib.Path = pathlib.Path("/tmp")) -> tuple[pathlib.Path, str]:
    parent = parent.resolve()
    run_id = secrets.token_hex(6)
    path = pathlib.Path(tempfile.mkdtemp(prefix=f"{RUN_PREFIX}{run_id}-", dir=parent))
    path.chmod(0o700)
    for child in ("raw", "secrets", "work"):
        child_path = path / child
        child_path.mkdir(mode=0o700)
    return path.resolve(), run_id


def new_manifest(run_dir: pathlib.Path, run_id: str, purpose: str) -> dict[str, Any]:
    manifest = {
        "schema": RESOURCE_SCHEMA,
        "run_id": run_id,
        "run_dir": str(run_dir.resolve()),
        "purpose": purpose,
        "created_at_unix": int(time.time()),
        "cleaned": False,
        "containers": [],
        "networks": [],
        "volumes": [],
        "processes": [],
        "ephemeral_paths": [str(run_dir / "secrets"), str(run_dir / "work")],
        "cleanup": {"status": "pending", "removed": [], "missing": [], "failures": []},
    }
    write_private_json(run_dir / "resource-manifest.json", manifest)
    return manifest


def validate_manifest(run_dir: pathlib.Path, manifest: dict[str, Any]) -> None:
    resolved = run_dir.resolve()
    if manifest.get("schema") != RESOURCE_SCHEMA:
        raise ContractError("cleanup refused an unknown resource manifest schema")
    run_id = manifest.get("run_id")
    if not isinstance(run_id, str) or not RUN_ID_RE.fullmatch(run_id):
        raise ContractError("cleanup refused an invalid R9.8 run id")
    if pathlib.Path(str(manifest.get("run_dir", ""))).resolve() != resolved:
        raise ContractError("cleanup manifest run directory does not match the requested target")
    if not resolved.name.startswith(f"{RUN_PREFIX}{run_id}-"):
        raise ContractError("cleanup refused a run directory outside its R9.8 namespace")
    expected_prefix = f"{RESOURCE_PREFIX}{run_id}-"
    for kind in ("containers", "networks", "volumes"):
        for entry in manifest.get(kind, []):
            name = entry.get("name")
            if not isinstance(name, str) or not name.startswith(expected_prefix):
                raise ContractError(f"cleanup refused {kind[:-1]} outside its R9.8 namespace")
            if entry.get("run_id") != run_id:
                raise ContractError(f"cleanup refused {kind[:-1]} with mismatched ownership")
    for entry in manifest.get("processes", []):
        if entry.get("run_id") != run_id or not isinstance(entry.get("pid"), int):
            raise ContractError("cleanup refused a process with mismatched ownership")
        command_marker = entry.get("command_marker")
        if not isinstance(command_marker, str) or str(resolved) not in command_marker:
            raise ContractError("cleanup refused a process without a run-local command marker")
    for raw_path in manifest.get("ephemeral_paths", []):
        path = pathlib.Path(str(raw_path))
        if not is_within(path, resolved) or path == resolved or path.is_symlink():
            raise ContractError("cleanup refused an unsafe ephemeral path")


def _docker_owned(kind: str, name: str, run_id: str) -> bool | None:
    label_template = "{{json .Config.Labels}}" if kind == "container" else "{{json .Labels}}"
    try:
        result = run_command(
            ["docker", kind, "inspect", name, "--format", label_template],
            timeout=30,
        )
    except Exception as error:
        message = str(error).lower()
        if "no such" in message or "not found" in message:
            return None
        raise ContractError(
            f"cleanup could not verify ownership for {kind} {name}"
        ) from error
    labels = json.loads(result.stdout)
    return isinstance(labels, dict) and labels.get("com.cyder.r98.run_id") == run_id


def assert_manifest_resource_owned(
    run_dir: pathlib.Path,
    collection: str,
    name: str,
) -> None:
    run_dir = run_dir.resolve()
    manifest_path = run_dir / "resource-manifest.json"
    if not manifest_path.is_file() or manifest_path.is_symlink():
        raise ContractError(f"fault manifest is missing or unsafe: {manifest_path}")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    validate_manifest(run_dir, manifest)
    run_id = manifest["run_id"]
    kind = collection.removesuffix("s")
    if not any(
        item.get("name") == name and item.get("run_id") == run_id
        for item in manifest.get(collection, [])
    ):
        raise ContractError(f"fault target is not registered in the run manifest: {kind}:{name}")
    if _docker_owned(kind, name, run_id) is not True:
        raise ContractError(f"fault target ownership could not be verified: {kind}:{name}")


def cleanup_resources(
    run_dir: pathlib.Path,
    *,
    command_runner: Callable[..., Any] = run_command,
) -> dict[str, Any]:
    run_dir = run_dir.resolve()
    manifest_path = run_dir / "resource-manifest.json"
    if not manifest_path.is_file() or manifest_path.is_symlink():
        raise ContractError(f"cleanup manifest is missing or unsafe: {manifest_path}")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    validate_manifest(run_dir, manifest)
    if manifest.get("cleaned"):
        return manifest

    removed: list[str] = []
    missing: list[str] = []
    failures: list[str] = []
    run_id = manifest["run_id"]
    for entry in reversed(manifest.get("containers", [])):
        if not entry.get("active"):
            continue
        name = entry["name"]
        owned = _docker_owned("container", name, run_id) if command_runner is run_command else True
        if owned is None:
            entry["active"] = False
            missing.append(f"container:{name}")
            continue
        if not owned:
            raise ContractError(f"cleanup refused container whose live label does not match: {name}")
        try:
            command_runner(["docker", "container", "rm", "--force", name], timeout=60)
        except Exception:
            failures.append(f"container:{name}")
        else:
            entry["active"] = False
            removed.append(f"container:{name}")

    for kind in ("network", "volume"):
        entries = manifest[f"{kind}s"]
        for entry in reversed(entries):
            if not entry.get("active"):
                continue
            name = entry["name"]
            owned = _docker_owned(kind, name, run_id) if command_runner is run_command else True
            if owned is None:
                entry["active"] = False
                missing.append(f"{kind}:{name}")
                continue
            if not owned:
                raise ContractError(f"cleanup refused {kind} whose live label does not match: {name}")
            try:
                command_runner(["docker", kind, "rm", name], timeout=60)
            except Exception:
                failures.append(f"{kind}:{name}")
            else:
                entry["active"] = False
                removed.append(f"{kind}:{name}")

    for entry in manifest.get("processes", []):
        if not entry.get("active"):
            continue
        pid = entry["pid"]
        try:
            command_line = pathlib.Path(f"/proc/{pid}/cmdline").read_bytes().replace(b"\0", b" ").decode()
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            entry["active"] = False
            missing.append(f"process:{pid}")
            continue
        if entry["command_marker"] not in command_line:
            raise ContractError(f"cleanup refused process whose command marker does not match: {pid}")
        with contextlib.suppress(ProcessLookupError):
            os.killpg(pid, signal.SIGTERM)
        entry["active"] = False
        removed.append(f"process:{pid}")

    if not failures:
        for raw_path in manifest.get("ephemeral_paths", []):
            path = pathlib.Path(raw_path)
            if path.exists():
                shutil.rmtree(path)
                removed.append(f"path:{path.name}")
            else:
                missing.append(f"path:{path.name}")

    manifest["cleaned"] = not failures
    manifest["cleanup"] = {
        "status": "passed" if not failures else "failed",
        "removed": removed,
        "missing": missing,
        "failures": failures,
        "finished_at_unix": int(time.time()),
    }
    write_private_json(manifest_path, manifest)
    if failures:
        raise ContractError("cleanup incomplete; retry using the preserved resource manifest")
    return manifest
