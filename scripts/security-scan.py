#!/usr/bin/env python3
"""Run the bounded, redacted dependency, secret, and image scan matrix."""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.error
import urllib.parse
import urllib.request
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any, Iterable
from urllib.parse import urlsplit, urlunsplit

ROOT = Path(__file__).resolve().parents[1]
FINDINGS_EXIT = 10
TOOL_ERROR_EXIT = 20
MAX_TOOL_OUTPUT_BYTES = 128 * 1024 * 1024
MAX_TRIVY_DB_ENTRY_BYTES = 2 * 1024 * 1024 * 1024
TOOL_TIMEOUT_SECONDS = 3_600
TRIVY_OPERATION_TIMEOUT = "15m0s"

CARGO_AUDIT_VERSION = "0.22.2"
CARGO_AUDIT_CRATE_SHA256 = "700c2b240f7fd330c24b675fe429f73a5b676531fcc6300400b2b67f155ba12a"
GITLEAKS_IMAGE = "ghcr.io/gitleaks/gitleaks@sha256:aa036a2f4bdfe3cc3c55fa4326308efabb4a6be498c883c864fd1d0d5585438a"
TRIVY_IMAGE = "aquasec/trivy@sha256:62b1e65e8869bc4b4c6aa4fa2b21595256c7c2f6018a9d9ad61caf87187c1969"
TRIVY_DB_REPOSITORY = "ghcr.io/aquasecurity/trivy-db@sha256:5d73bc5f258d0fa72d417ca52e4692d80f99927b4c52e8dcb76b321d278e48eb"
TRIVY_DB_LAYER_MEDIA_TYPE = "application/vnd.aquasec.trivy.db.layer.v1.tar+gzip"
TRIVY_DB_DOWNLOAD_ATTEMPTS = 20
TRIVY_DB_READ_TIMEOUT_SECONDS = 60

REQUIRED_TARGETS = {
    "rust_lock",
    "npm_lock",
    "current_source_secrets",
    "git_history_secrets",
    "image_cyder",
    "image_postgres",
    "image_redis",
    "image_minio",
    "image_mc",
}


class ScanFailure(RuntimeError):
    """A scan input or tool failed; raw subprocess output is intentionally omitted."""


@dataclass(frozen=True)
class CommandResult:
    returncode: int
    stdout: str
    stderr: str


def run_command(
    argv: list[str],
    *,
    cwd: Path = ROOT,
    accepted: set[int] | None = None,
    timeout: int = TOOL_TIMEOUT_SECONDS,
    label: str | None = None,
) -> CommandResult:
    accepted = accepted or {0}
    safe_label = label or Path(argv[0]).name
    try:
        completed = subprocess.run(
            argv,
            cwd=cwd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            encoding="utf-8",
            errors="replace",
            timeout=timeout,
            check=False,
            env={**os.environ, "LC_ALL": "C", "LANG": "C"},
        )
    except (OSError, subprocess.TimeoutExpired) as error:
        raise ScanFailure(f"tool could not run: {safe_label}") from error
    if len(completed.stdout.encode()) > MAX_TOOL_OUTPUT_BYTES or len(completed.stderr.encode()) > MAX_TOOL_OUTPUT_BYTES:
        raise ScanFailure(f"tool output exceeded the bounded capture: {safe_label}")
    if completed.returncode not in accepted:
        raise ScanFailure(f"tool returned unexpected status {completed.returncode}: {safe_label}")
    return CommandResult(completed.returncode, completed.stdout, completed.stderr)


def parse_json(payload: str, label: str) -> Any:
    try:
        return json.loads(payload)
    except json.JSONDecodeError as error:
        raise ScanFailure(f"{label} did not produce valid JSON") from error


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def parse_pinned_oci_reference(reference: str) -> tuple[str, str, str]:
    match = re.fullmatch(
        r"([a-z0-9.-]+)/(?:([^@]+))@sha256:([0-9a-f]{64})",
        reference,
    )
    if not match:
        raise ScanFailure("OCI reference is not pinned by a canonical SHA-256 digest")
    registry, repository, digest = match.groups()
    if registry != "ghcr.io" or repository != "aquasecurity/trivy-db":
        raise ScanFailure("Trivy DB reference is outside the fixed registry namespace")
    return registry, repository, digest


def validate_trivy_db_manifest(payload: bytes, expected_digest: str) -> tuple[str, int]:
    if hashlib.sha256(payload).hexdigest() != expected_digest:
        raise ScanFailure("Trivy DB manifest digest does not match the pinned reference")
    manifest = parse_json(payload.decode("utf-8"), "Trivy DB OCI manifest")
    if not isinstance(manifest, dict) or manifest.get("schemaVersion") != 2:
        raise ScanFailure("Trivy DB OCI manifest has an unsupported schema")
    layers = manifest.get("layers")
    if not isinstance(layers, list) or len(layers) != 1 or not isinstance(layers[0], dict):
        raise ScanFailure("Trivy DB OCI manifest must contain exactly one layer")
    layer = layers[0]
    digest = str(layer.get("digest", ""))
    size = layer.get("size")
    if (
        layer.get("mediaType") != TRIVY_DB_LAYER_MEDIA_TYPE
        or not re.fullmatch(r"sha256:[0-9a-f]{64}", digest)
        or not isinstance(size, int)
        or size <= 0
        or size > MAX_TOOL_OUTPUT_BYTES
    ):
        raise ScanFailure("Trivy DB OCI layer identity is invalid")
    return digest.removeprefix("sha256:"), size


def registry_token(registry: str, repository: str) -> str:
    query = urllib.parse.urlencode(
        {"service": registry, "scope": f"repository:{repository}:pull"}
    )
    request = urllib.request.Request(
        f"https://{registry}/token?{query}",
        headers={"Accept": "application/json"},
    )
    try:
        with urllib.request.urlopen(request, timeout=TRIVY_DB_READ_TIMEOUT_SECONDS) as response:
            value = parse_json(response.read().decode("utf-8"), "OCI registry token")
    except (OSError, TimeoutError, urllib.error.URLError) as error:
        raise ScanFailure("fixed Trivy DB registry token request failed") from error
    token = value.get("token") if isinstance(value, dict) else None
    if not isinstance(token, str) or not token:
        raise ScanFailure("fixed Trivy DB registry token response was invalid")
    return token


def registry_bytes(url: str, token: str, accept: str) -> bytes:
    request = urllib.request.Request(
        url,
        headers={"Authorization": f"Bearer {token}", "Accept": accept},
    )
    try:
        with urllib.request.urlopen(request, timeout=TRIVY_DB_READ_TIMEOUT_SECONDS) as response:
            return response.read()
    except (OSError, TimeoutError, urllib.error.URLError) as error:
        raise ScanFailure("fixed Trivy DB manifest request failed") from error


def download_registry_blob(
    url: str,
    registry: str,
    repository: str,
    destination: Path,
    expected_size: int,
) -> None:
    destination.unlink(missing_ok=True)
    for attempt in range(1, TRIVY_DB_DOWNLOAD_ATTEMPTS + 1):
        offset = destination.stat().st_size if destination.exists() else 0
        if offset == expected_size:
            return
        if offset > expected_size:
            destination.unlink()
            offset = 0
        request = urllib.request.Request(
            url,
            headers={
                "Authorization": f"Bearer {registry_token(registry, repository)}",
                "Accept": "application/octet-stream",
                **({"Range": f"bytes={offset}-"} if offset else {}),
            },
        )
        try:
            with urllib.request.urlopen(request, timeout=TRIVY_DB_READ_TIMEOUT_SECONDS) as response:
                status = response.status
                content_range = response.headers.get("Content-Range", "")
                if offset and status == 206 and not content_range.startswith(
                    f"bytes {offset}-"
                ):
                    raise ScanFailure("Trivy DB registry returned a mismatched byte range")
                if offset and status != 206:
                    destination.unlink(missing_ok=True)
                    offset = 0
                mode = "ab" if offset and status == 206 else "wb"
                with destination.open(mode) as handle:
                    while True:
                        chunk = response.read(1024 * 1024)
                        if not chunk:
                            break
                        handle.write(chunk)
        except (OSError, TimeoutError, socket.timeout, urllib.error.URLError):
            if attempt == TRIVY_DB_DOWNLOAD_ATTEMPTS:
                break
            time.sleep(min(attempt, 5))
            continue
        if destination.stat().st_size == expected_size:
            return
    received = destination.stat().st_size if destination.exists() else 0
    raise ScanFailure(
        f"fixed Trivy DB layer download incomplete after bounded retries ({received}/{expected_size} bytes)"
    )


def extract_trivy_db_layer(layer_path: Path, cache_dir: Path) -> None:
    database_dir = cache_dir / "db"
    database_dir.mkdir(mode=0o700, parents=True)
    with tarfile.open(layer_path, "r:gz") as archive:
        members = archive.getmembers()
        names = {member.name.removeprefix("./") for member in members}
        if names != {"trivy.db", "metadata.json"}:
            raise ScanFailure("Trivy DB layer contains unexpected paths")
        for member in members:
            name = member.name.removeprefix("./")
            if not member.isfile() or member.size < 0 or member.size > MAX_TRIVY_DB_ENTRY_BYTES:
                raise ScanFailure("Trivy DB layer contains an unsafe entry")
            source = archive.extractfile(member)
            if source is None:
                raise ScanFailure("Trivy DB layer entry could not be read")
            destination = database_dir / name
            with destination.open("wb") as handle:
                shutil.copyfileobj(source, handle, length=1024 * 1024)
            destination.chmod(0o600)


def safe_registry_url(raw: str) -> str:
    parsed = urlsplit(raw.strip())
    if parsed.scheme not in {"http", "https"} or not parsed.hostname:
        raise ScanFailure("npm registry is not a safe HTTP(S) origin")
    port = f":{parsed.port}" if parsed.port else ""
    return urlunsplit((parsed.scheme, f"{parsed.hostname}{port}", parsed.path or "/", "", ""))


def assert_complete_targets(targets: Iterable[str]) -> None:
    actual = set(targets)
    if actual != REQUIRED_TARGETS:
        missing = sorted(REQUIRED_TARGETS - actual)
        unexpected = sorted(actual - REQUIRED_TARGETS)
        raise ScanFailure(f"scan target matrix mismatch; missing={missing}; unexpected={unexpected}")


def sanitize_gitleaks(payload: Any, scope: str) -> list[dict[str, Any]]:
    if payload in (None, ""):
        return []
    if not isinstance(payload, list):
        raise ScanFailure("Gitleaks report is not an array")
    findings = []
    for item in payload:
        if not isinstance(item, dict):
            raise ScanFailure("Gitleaks finding is not an object")
        file_name = str(item.get("File", ""))
        if file_name.startswith("/scan/"):
            file_name = file_name.removeprefix("/scan/")
        finding = {
            "scope": scope,
            "rule_id": str(item.get("RuleID", "unknown")),
            "file": file_name,
            "start_line": int(item.get("StartLine", 0) or 0),
        }
        if scope == "history":
            finding["commit"] = str(item.get("Commit", ""))
        findings.append(finding)
    return findings


def sanitize_cargo_audit(payload: Any) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    if not isinstance(payload, dict):
        raise ScanFailure("cargo audit report is not an object")
    findings: list[dict[str, Any]] = []
    vulnerabilities = payload.get("vulnerabilities", {})
    for item in vulnerabilities.get("list", []) if isinstance(vulnerabilities, dict) else []:
        if not isinstance(item, dict):
            raise ScanFailure("cargo audit vulnerability is not an object")
        advisory = item.get("advisory") or {}
        package = item.get("package") or {}
        versions = item.get("versions") or {}
        if not isinstance(advisory, dict) or not isinstance(package, dict) or not isinstance(versions, dict):
            raise ScanFailure("cargo audit vulnerability has an unexpected shape")
        findings.append({
            "kind": "vulnerability",
            "advisory_id": advisory.get("id"),
            "package": package.get("name"),
            "installed_version": package.get("version"),
            "title": advisory.get("title"),
            "url": advisory.get("url"),
            "informational": advisory.get("informational"),
            "patched_versions": versions.get("patched", []),
        })
    warnings = payload.get("warnings", {})
    if isinstance(warnings, dict):
        for category, items in warnings.items():
            for item in items if isinstance(items, list) else []:
                if not isinstance(item, dict):
                    raise ScanFailure("cargo audit warning is not an object")
                advisory = item.get("advisory") or {}
                package = item.get("package") or {}
                if not isinstance(advisory, dict) or not isinstance(package, dict):
                    raise ScanFailure("cargo audit warning has an unexpected shape")
                findings.append({
                    "kind": f"warning:{category}",
                    "advisory_id": advisory.get("id"),
                    "package": package.get("name"),
                    "installed_version": package.get("version"),
                    "title": advisory.get("title"),
                    "url": advisory.get("url"),
                })
    database = payload.get("database", {})
    metadata = {
        "advisory_count": database.get("advisory-count") if isinstance(database, dict) else None,
        "last_commit": database.get("last-commit") if isinstance(database, dict) else None,
        "last_updated": database.get("last-updated") if isinstance(database, dict) else None,
    }
    return findings, metadata


def sanitize_npm_audit(payload: Any) -> tuple[list[dict[str, Any]], dict[str, Any]]:
    if not isinstance(payload, dict):
        raise ScanFailure("npm audit report is not an object")
    if payload.get("error") is not None:
        raise ScanFailure("npm audit reported a tool error")
    if "vulnerabilities" not in payload:
        raise ScanFailure("npm audit report is missing vulnerabilities")
    if "metadata" not in payload or not isinstance(payload["metadata"], dict):
        raise ScanFailure("npm audit metadata is not an object")
    findings = []
    vulnerabilities = payload["vulnerabilities"]
    if not isinstance(vulnerabilities, dict):
        raise ScanFailure("npm audit vulnerabilities is not an object")
    for package_name, item in sorted(vulnerabilities.items()):
        if not isinstance(item, dict):
            continue
        advisory_ids = []
        for via in item.get("via", []):
            if isinstance(via, dict) and via.get("source") is not None:
                advisory_ids.append(str(via["source"]))
        findings.append({
            "package": package_name,
            "severity": item.get("severity", "unknown"),
            "is_direct": bool(item.get("isDirect", False)),
            "range": item.get("range"),
            "advisory_ids": sorted(advisory_ids),
            "fix_available": bool(item.get("fixAvailable")),
        })
    return findings, payload["metadata"]


def sanitize_trivy(payload: Any, target_name: str) -> list[dict[str, Any]]:
    if not isinstance(payload, dict):
        raise ScanFailure("Trivy report is not an object")
    findings = []
    for result in payload.get("Results") or []:
        if not isinstance(result, dict):
            continue
        result_target = result.get("Target")
        result_class = result.get("Class")
        result_type = result.get("Type")
        for item in result.get("Vulnerabilities") or []:
            findings.append({
                "target_name": target_name,
                "component": result_target,
                "class": result_class,
                "type": result_type,
                "vulnerability_id": item.get("VulnerabilityID"),
                "package": item.get("PkgName"),
                "installed_version": item.get("InstalledVersion"),
                "fixed_version": item.get("FixedVersion"),
                "severity": item.get("Severity", "UNKNOWN"),
                "title": item.get("Title"),
                "primary_url": item.get("PrimaryURL"),
            })
    return findings


def write_secure(path: Path, payload: str) -> None:
    path.write_text(payload, encoding="utf-8")
    path.chmod(0o600)


def load_optional_report(path: Path) -> Any:
    if not path.exists() or path.stat().st_size == 0:
        return []
    return parse_json(path.read_text(encoding="utf-8"), path.name)


def git_file_list(args: list[str]) -> list[str]:
    result = subprocess.run(
        ["git", "-C", str(ROOT), "ls-files", "-z", *args],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=False,
    )
    if result.returncode != 0:
        raise ScanFailure("git could not enumerate the current source snapshot")
    return [os.fsdecode(item) for item in result.stdout.split(b"\0") if item]


def copy_current_snapshot(destination: Path) -> dict[str, Any]:
    tracked = set(git_file_list(["--cached"]))
    untracked = set(git_file_list(["--others", "--exclude-standard"]))
    paths = sorted(tracked | untracked)
    digest = hashlib.sha256()
    copied = 0
    for relative in paths:
        source = ROOT / relative
        if not source.exists() and not source.is_symlink():
            continue
        resolved = source.resolve()
        if ROOT not in resolved.parents and resolved != ROOT:
            raise ScanFailure("current source snapshot contains an escaping symlink")
        target = destination / relative
        target.parent.mkdir(parents=True, exist_ok=True)
        if source.is_symlink():
            link = os.readlink(source)
            target.symlink_to(link)
            content = link.encode()
        else:
            shutil.copy2(source, target)
            content = source.read_bytes()
        encoded_path = relative.encode("utf-8", "surrogateescape")
        digest.update(len(encoded_path).to_bytes(8, "big"))
        digest.update(encoded_path)
        digest.update(len(content).to_bytes(8, "big"))
        digest.update(content)
        copied += 1
    return {
        "file_count": copied,
        "tracked_paths": len(tracked),
        "untracked_paths": len(untracked),
        "sha256": digest.hexdigest(),
    }


def compose_images(minio_image_id: str | None = None) -> dict[str, str]:
    if minio_image_id is not None and not re.fullmatch(r"sha256:[0-9a-f]{64}", minio_image_id):
        raise ScanFailure("the isolated MinIO override must be an immutable local image ID")
    content = (ROOT / "deploy/full/compose.yaml").read_text(encoding="utf-8")
    values = {}
    for name, variable in {
        "postgres": "POSTGRES_IMAGE",
        "redis": "REDIS_IMAGE",
        "minio": "MINIO_IMAGE",
        "mc": "MC_IMAGE",
    }.items():
        match = re.search(rf"\$\{{{variable}:-([^}}]+)\}}", content)
        if not match:
            raise ScanFailure(f"Compose default image is missing: {variable}")
        value = match.group(1)
        if not re.search(r"@sha256:[0-9a-f]{64}$", value):
            raise ScanFailure(f"Compose default image is not digest-pinned: {variable}")
        values[name] = minio_image_id if name == "minio" and minio_image_id else value
    return values


def docker_image_identity(docker: str, reference: str) -> dict[str, Any]:
    payload = parse_json(
        run_command(
            [docker, "image", "inspect", reference],
            label="docker image identity",
        ).stdout,
        "docker inspect",
    )
    if not isinstance(payload, list) or len(payload) != 1:
        raise ScanFailure("Docker image inspect returned an unexpected result")
    item = payload[0]
    return {
        "requested": reference,
        "image_id": item.get("Id"),
        "repo_digests": sorted(item.get("RepoDigests") or []),
        "platform": f"{item.get('Os')}/{item.get('Architecture')}",
    }


def verify_history(git: str) -> dict[str, Any]:
    shallow = run_command([git, "rev-parse", "--is-shallow-repository"]).stdout.strip()
    if shallow != "false":
        raise ScanFailure("Git history is shallow")
    run_command([git, "fsck", "--connectivity-only", "--no-dangling"])
    return {
        "head": run_command([git, "rev-parse", "HEAD"]).stdout.strip(),
        "reachable_commits": int(run_command([git, "rev-list", "--count", "HEAD"]).stdout.strip()),
        "shallow": False,
    }


def verify_cargo_audit_install(cargo: str) -> dict[str, Any]:
    version = run_command([cargo, "audit", "--version"]).stdout.strip()
    if CARGO_AUDIT_VERSION not in version:
        raise ScanFailure("cargo-audit version does not match the fixed validation version")
    crates = list((Path.home() / ".cargo/registry/cache").glob(f"*/cargo-audit-{CARGO_AUDIT_VERSION}.crate"))
    verified = [str(path) for path in crates if sha256_file(path) == CARGO_AUDIT_CRATE_SHA256]
    if not verified:
        raise ScanFailure("cargo-audit crate archive does not match the official registry checksum")
    binary = Path.home() / ".cargo/bin/cargo-audit"
    return {
        "version": version,
        "release_tag": f"cargo-audit/v{CARGO_AUDIT_VERSION}",
        "release_commit": "281452c",
        "crate_sha256": CARGO_AUDIT_CRATE_SHA256,
        "crate_checksum_verified": True,
        "local_binary_sha256": sha256_file(binary) if binary.is_file() else None,
    }


def docker_gitleaks(
    docker: str,
    source: Path,
    report_dir: Path,
    report_name: str,
    mode: str,
) -> tuple[int, list[dict[str, Any]]]:
    report_path = report_dir / report_name
    git_config = report_dir / "gitconfig"
    git_config.write_text("[safe]\n\tdirectory = /repo\n", encoding="utf-8")
    mount_source = f"{source}:{'/repo' if mode == 'git' else '/scan'}:ro"
    command = [
        docker, "run", "--rm",
        "-v", mount_source,
        "-v", f"{report_dir}:/out",
        "-v", f"{git_config}:/root/.gitconfig:ro",
        GITLEAKS_IMAGE,
        mode,
        "/repo" if mode == "git" else "/scan",
        "--redact=100", "--no-banner", "--report-format=json",
        "--report-path", f"/out/{report_name}", "--exit-code=1",
    ]
    if mode == "git":
        command.extend(["--log-opts=HEAD"])
    result = run_command(command, accepted={0, 1}, label=f"gitleaks {mode}")
    return result.returncode, sanitize_gitleaks(load_optional_report(report_path), "history" if mode == "git" else "current")


def docker_host_user_args() -> list[str]:
    try:
        socket_group = Path("/var/run/docker.sock").stat().st_gid
    except OSError as error:
        raise ScanFailure("Docker socket identity is unavailable") from error
    return ["--user", f"{os.getuid()}:{os.getgid()}", "--group-add", str(socket_group)]


def verify_gitleaks_canary(docker: str, parent: Path) -> None:
    canary_dir = parent / "canary"
    canary_report = parent / "canary-report"
    canary_dir.mkdir()
    canary_report.mkdir()
    secret = "-----BEGIN " + "OPENSSH PRIVATE KEY-----"
    fake_body = "b3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEdGVzdA=="
    (canary_dir / "canary.txt").write_text(
        f"{secret}\n{fake_body}\n-----END OPENSSH PRIVATE KEY-----\n",
        encoding="utf-8",
    )
    returncode, findings = docker_gitleaks(docker, canary_dir, canary_report, "canary.json", "dir")
    raw = (canary_report / "canary.json").read_text(encoding="utf-8")
    if returncode != 1:
        raise ScanFailure("Gitleaks canary was not detected")
    if not findings:
        raise ScanFailure("Gitleaks canary report had no bounded finding")
    if secret in raw:
        raise ScanFailure("Gitleaks canary report was not fully redacted")


def trivy_scan(
    docker: str,
    reference: str,
    target_name: str,
    raw_dir: Path,
    cache_dir: Path,
) -> tuple[int, list[dict[str, Any]]]:
    report_name = f"trivy-{target_name}.json"
    result = run_command([
        docker, "run", "--rm",
        *docker_host_user_args(),
        "-v", "/var/run/docker.sock:/var/run/docker.sock",
        "-v", f"{cache_dir}:/cache",
        "-v", f"{raw_dir}:/out",
        TRIVY_IMAGE,
        "--cache-dir", "/cache",
        "--timeout", TRIVY_OPERATION_TIMEOUT,
        "image", "--skip-db-update", "--scanners=vuln", "--format=json", "--output", f"/out/{report_name}",
        "--exit-code=10", reference,
    ], accepted={0, 10}, label=f"trivy image {target_name}")
    return result.returncode, sanitize_trivy(load_optional_report(raw_dir / report_name), target_name)


def download_trivy_db(_docker: str, cache_dir: Path) -> None:
    registry, repository, manifest_digest = parse_pinned_oci_reference(
        TRIVY_DB_REPOSITORY
    )
    token = registry_token(registry, repository)
    manifest_url = (
        f"https://{registry}/v2/{repository}/manifests/sha256:{manifest_digest}"
    )
    manifest = registry_bytes(
        manifest_url,
        token,
        "application/vnd.oci.image.manifest.v1+json",
    )
    layer_digest, layer_size = validate_trivy_db_manifest(manifest, manifest_digest)
    layer_path = cache_dir / "db.tar.gz.partial"
    download_registry_blob(
        f"https://{registry}/v2/{repository}/blobs/sha256:{layer_digest}",
        registry,
        repository,
        layer_path,
        layer_size,
    )
    if sha256_file(layer_path) != layer_digest:
        raise ScanFailure("Trivy DB layer digest does not match the pinned manifest")
    extract_trivy_db_layer(layer_path, cache_dir)
    layer_path.unlink()


def sanitize_trivy_version(payload: Any) -> dict[str, Any]:
    if not isinstance(payload, dict):
        raise ScanFailure("Trivy version report is not an object")
    database = payload.get("VulnerabilityDB")
    if not isinstance(database, dict):
        raise ScanFailure("Trivy vulnerability database metadata is missing")
    return {
        "version": int(database.get("Version", 0)),
        "updated_at": str(database.get("UpdatedAt", "")),
        "next_update": str(database.get("NextUpdate", "")),
        "downloaded_at": str(database.get("DownloadedAt", "")),
    }


def high_critical_count(findings: list[dict[str, Any]]) -> int:
    return sum(1 for finding in findings if str(finding.get("severity", "")).upper() in {"HIGH", "CRITICAL"})


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--image", required=True, help="locally built Cyder image tag or ID")
    parser.add_argument("--minio-image-id", help="scan this isolated fixture instead of the deployment MinIO; the report marks that default unscanned")
    parser.add_argument("--output-dir", required=True, type=Path)
    parser.add_argument("--cargo-bin", default="cargo")
    parser.add_argument("--npm-bin", default="npm")
    parser.add_argument("--git-bin", default="git")
    parser.add_argument("--docker-bin", default="docker")
    args = parser.parse_args(argv)
    images = compose_images(args.minio_image_id)

    os.umask(0o077)
    output_dir = args.output_dir.resolve()
    if output_dir.exists() and any(output_dir.iterdir()):
        raise ScanFailure("output directory must be absent or empty")
    output_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
    output_dir.chmod(0o700)

    history = verify_history(args.git_bin)
    cargo_identity = verify_cargo_audit_install(args.cargo_bin)
    gitleaks_version = run_command(
        [args.docker_bin, "run", "--rm", GITLEAKS_IMAGE, "version"],
        label="gitleaks version",
    ).stdout.strip()
    trivy_version = run_command(
        [args.docker_bin, "run", "--rm", TRIVY_IMAGE, "--version"],
        label="trivy version",
    ).stdout.strip()
    if "8.29.1" not in gitleaks_version or "0.74.0" not in trivy_version:
        raise ScanFailure("containerized scan tool version does not match the fixed digest")

    scan_results: dict[str, dict[str, Any]] = {}
    with tempfile.TemporaryDirectory(prefix="cyder-security-scan-") as temporary:
        temp = Path(temporary)
        snapshot_dir = temp / "snapshot"
        raw_dir = temp / "raw"
        cache_dir = temp / "trivy-cache"
        snapshot_dir.mkdir()
        raw_dir.mkdir()
        cache_dir.mkdir()
        print("scan_phase=database", flush=True)
        download_trivy_db(args.docker_bin, cache_dir)
        snapshot_identity = copy_current_snapshot(snapshot_dir)

        print("scan_phase=source_and_dependencies", flush=True)
        verify_gitleaks_canary(args.docker_bin, temp)

        cargo_result = run_command(
            [args.cargo_bin, "audit", "--json", "--file", str(ROOT / "Cargo.lock")],
            accepted={0, 1},
        )
        cargo_findings, cargo_db = sanitize_cargo_audit(parse_json(cargo_result.stdout, "cargo audit"))
        scan_results["rust_lock"] = {"findings": cargo_findings, "database": cargo_db}

        registry = safe_registry_url(run_command([args.npm_bin, "config", "get", "registry"], cwd=ROOT / "front").stdout)
        npm_result = run_command(
            [args.npm_bin, "audit", "--json", "--include=dev", "--package-lock-only"],
            cwd=ROOT / "front", accepted={0, 1},
        )
        npm_findings, npm_metadata = sanitize_npm_audit(parse_json(npm_result.stdout, "npm audit"))
        scan_results["npm_lock"] = {"findings": npm_findings, "metadata": npm_metadata, "registry": registry}

        _, current_findings = docker_gitleaks(args.docker_bin, snapshot_dir, raw_dir, "gitleaks-current.json", "dir")
        _, history_findings = docker_gitleaks(args.docker_bin, ROOT, raw_dir, "gitleaks-history.json", "git")
        scan_results["current_source_secrets"] = {"findings": current_findings}
        scan_results["git_history_secrets"] = {"findings": history_findings}

        image_references = {"cyder": args.image, **images}
        image_identities = {}
        for name, reference in image_references.items():
            print(f"scan_phase=image target={name}", flush=True)
            if name != "cyder" and not (name == "minio" and args.minio_image_id):
                run_command(
                    [args.docker_bin, "pull", reference],
                    label=f"docker pull {name}",
                )
            image_identities[name] = docker_image_identity(args.docker_bin, reference)
            _, findings = trivy_scan(args.docker_bin, reference, name, raw_dir, cache_dir)
            scan_results[f"image_{name}"] = {"findings": findings}

        trivy_db_raw = run_command([
            args.docker_bin, "run", "--rm",
            *docker_host_user_args(),
            "-v", f"{cache_dir}:/cache",
            TRIVY_IMAGE, "--cache-dir", "/cache", "version", "--format=json",
        ], label="trivy database identity").stdout
        trivy_db = {
            "repository": TRIVY_DB_REPOSITORY,
            "metadata": sanitize_trivy_version(parse_json(trivy_db_raw, "Trivy version")),
        }

    assert_complete_targets(scan_results)
    all_findings = [finding for result in scan_results.values() for finding in result["findings"]]
    image_findings = [
        finding
        for target, result in scan_results.items()
        if target.startswith("image_")
        for finding in result["findings"]
    ]
    findings_total = len(all_findings)
    report = {
        "generated_at": datetime.now(timezone.utc).isoformat(),
        "status": "completed_with_findings" if findings_total else "completed_no_findings",
        "exit_contract": {"no_findings": 0, "findings": FINDINGS_EXIT, "tool_or_input_error": TOOL_ERROR_EXIT},
        "source": {
            "git": history,
            "snapshot": snapshot_identity,
            "cargo_lock_sha256": sha256_file(ROOT / "Cargo.lock"),
            "npm_lock_sha256": sha256_file(ROOT / "front/package-lock.json"),
            "dockerfile_sha256": sha256_file(ROOT / "Dockerfile"),
            "compose_sha256": sha256_file(ROOT / "deploy/full/compose.yaml"),
        },
        "tools": {
            "cargo_audit": cargo_identity,
            "gitleaks": {"version": gitleaks_version, "image": docker_image_identity(args.docker_bin, GITLEAKS_IMAGE)},
            "trivy": {"version": trivy_version, "image": docker_image_identity(args.docker_bin, TRIVY_IMAGE), "database": trivy_db},
        },
        "images": image_identities,
        "minio_selection": {
            "mode": "isolated_fixture" if args.minio_image_id else "deployment_default",
            "deployment_default": compose_images()["minio"],
            "selected": images["minio"],
            "deployment_default_scanned": args.minio_image_id is None,
        },
        "summary": {
            "targets": len(scan_results),
            "findings": findings_total,
            "high_or_critical_image_findings": high_critical_count(image_findings),
        },
        "results": scan_results,
    }
    serialized = json.dumps(report, ensure_ascii=False, indent=2, sort_keys=True) + "\n"
    write_secure(output_dir / "report.json", serialized)
    summary_lines = [
        "Security scan completed",
        f"status={report['status']}",
        f"targets={len(scan_results)}",
        f"findings={findings_total}",
        f"high_or_critical_image_findings={report['summary']['high_or_critical_image_findings']}",
        "raw_secret_matches_or_source_lines=not_retained",
    ]
    write_secure(output_dir / "summary.txt", "\n".join(summary_lines) + "\n")
    print(" ".join(summary_lines[1:5]))
    return FINDINGS_EXIT if findings_total else 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except ScanFailure as error:
        print(f"security scan failed: {error}", file=sys.stderr)
        raise SystemExit(TOOL_ERROR_EXIT)
    except Exception as error:
        print(f"security scan failed: internal {type(error).__name__}", file=sys.stderr)
        raise SystemExit(TOOL_ERROR_EXIT)
