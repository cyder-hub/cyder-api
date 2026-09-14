"""Narrow, controlled reuse of the R9.7 command and source helpers."""

from __future__ import annotations

import importlib.util
import pathlib
import sys
from typing import Any


ROOT = pathlib.Path(__file__).resolve().parents[2]
R97_SCRIPT = ROOT / "scripts" / "r97-security-runtime.py"


def _load_r97() -> Any:
    name = "_cyder_r97_runtime_support"
    existing = sys.modules.get(name)
    if existing is not None:
        return existing
    spec = importlib.util.spec_from_file_location(name, R97_SCRIPT)
    if spec is None or spec.loader is None:
        raise RuntimeError("cannot load the R9.7 runtime support module")
    module = importlib.util.module_from_spec(spec)
    sys.modules[name] = module
    spec.loader.exec_module(module)
    return module


_R97 = _load_r97()
HarnessError = _R97.HarnessError
ApiClient = _R97.ApiClient
ensure_private_file = _R97.ensure_private_file
inspect_image = _R97.inspect_image
random_hex = _R97.random_hex
reserve_port = _R97.reserve_port
run_command = _R97.run_command
source_identity = _R97.source_identity
totp_code = _R97.totp_code
totp_counter = _R97.totp_counter


def write_private_json(path: pathlib.Path, value: Any) -> None:
    _R97.write_private_json(path, value)


def private_directory(path: pathlib.Path) -> None:
    _R97.private_directory(path)
