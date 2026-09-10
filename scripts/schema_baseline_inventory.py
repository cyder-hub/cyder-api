#!/usr/bin/env python3
"""Record compiled Rust test names and frontend node:test file entry points.

Requires the baseline test binaries to have been built already. Does not build,
run test bodies, connect to databases or load application configuration.
"""

import argparse
import json
from pathlib import Path
import subprocess


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    inventory = {"rust_unit_tests": {}, "rust_integration_tests": {}, "frontend_test_files": []}
    for package in ["cyder-domain", "cyder-database", "cyder-api"]:
        crate = package.replace("-", "_")
        binaries = []
        for fingerprint in (root / "target/debug/.fingerprint").glob(
            f"{package}-*/test-lib-{crate}.json"
        ):
            suffix = fingerprint.parent.name.removeprefix(f"{package}-")
            binary = root / f"target/debug/deps/{crate}-{suffix}"
            if binary.is_file():
                binaries.append(binary)
        if not binaries:
            parser.error(f"build and run {package} baseline tests before inventory")
        binary = max(binaries, key=lambda item: item.stat().st_mtime_ns)
        output = subprocess.check_output([str(binary), "--list"], text=True, cwd=root)
        names = [line.removesuffix(": test") for line in output.splitlines() if line.endswith(": test")]
        if not names:
            raise RuntimeError(f"{package} compiled test inventory is empty")
        inventory["rust_unit_tests"][package] = {
            "binary": str(binary.relative_to(root)),
            "count": len(names),
            "names": names,
        }
        integration_binaries = {}
        for fingerprint in (root / "target/debug/.fingerprint").glob(
            f"{package}-*/test-integration-test-*.json"
        ):
            name = fingerprint.stem.removeprefix("test-integration-test-")
            suffix = fingerprint.parent.name.removeprefix(f"{package}-")
            binary = root / f"target/debug/deps/{name}-{suffix}"
            previous = integration_binaries.get(name)
            if binary.is_file() and (previous is None or binary.stat().st_mtime_ns > previous.stat().st_mtime_ns):
                integration_binaries[name] = binary
        for name, binary in sorted(integration_binaries.items()):
            output = subprocess.check_output([str(binary), "--list"], text=True, cwd=root)
            names = [line.removesuffix(": test") for line in output.splitlines() if line.endswith(": test")]
            if not names:
                raise RuntimeError(f"{package}/{name} compiled test inventory is empty")
            inventory["rust_integration_tests"][f"{package}/{name}"] = {
                "binary": str(binary.relative_to(root)), "count": len(names), "names": names,
            }
    inventory["frontend_test_files"] = [
        str(path.relative_to(root)) for path in sorted((root / "front/tests").rglob("*.test.mjs"))
    ]
    inventory["rust_integration_test_files"] = [
        str(path.relative_to(root))
        for directory in [root / "crates/database/tests", root / "server/tests"]
        for path in sorted(directory.glob("*.rs"))
    ]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    with args.output.open("x") as destination:
        json.dump(inventory, destination, indent=2, ensure_ascii=False)
        destination.write("\n")
    print(json.dumps({
        "rust_unit_tests": {name: value["count"] for name, value in inventory["rust_unit_tests"].items()},
        "frontend_files": len(inventory["frontend_test_files"]),
        "integration_files": len(inventory["rust_integration_test_files"]),
        "integration_tests": sum(item["count"] for item in inventory["rust_integration_tests"].values()),
    }))


if __name__ == "__main__":
    main()
