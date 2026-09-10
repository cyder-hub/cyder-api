#!/usr/bin/env python3
"""R9.9 build comparison: three isolated cold-target / warm-target checks.

Does not evict the OS page cache or touch the normal development target.
Run separately from capacity/tests to avoid self-induced load distortion.
"""

import json
import os
from pathlib import Path
import platform
import subprocess
import tempfile
import time


def main():
    root = Path(__file__).resolve().parent.parent
    environment = {
        "rustc": subprocess.check_output(["rustc", "-Vv"], text=True).strip(),
        "platform": platform.platform(),
        "cpu_count": os.cpu_count(),
        "profile": "dev",
        "os_page_cache": "uncontrolled; target cache state is reported separately",
        "rss_measurement": "Linux wait4 ru_maxrss for the Cargo process tree; maximum, not sum of concurrent RSS",
        "commit": subprocess.check_output(
            ["git", "rev-parse", "HEAD"], cwd=root, text=True
        ).strip(),
    }
    print(json.dumps({"environment": environment}), flush=True)
    for repetition in range(1, 4):
        with tempfile.TemporaryDirectory(prefix="cyder-r99-build-") as directory:
            target = Path(directory) / "target"
            for cache in ["cold-target", "warm-target"]:
                log = Path(directory) / "cargo.log"
                command = [
                    "cargo", "check", "--locked", "--workspace", "--all-targets",
                    "--target-dir", str(target),
                ]
                with log.open("w") as output:
                    started = time.monotonic()
                    child = subprocess.Popen(
                        command,
                        cwd=root, stdout=output, stderr=subprocess.STDOUT,
                    )
                    _, status, usage = os.wait4(child.pid, 0)
                    child.returncode = os.waitstatus_to_exitcode(status)
                    seconds = time.monotonic() - started
                if child.returncode:
                    # Compiler diagnostics only; no application configuration is loaded.
                    print(log.read_text(), flush=True)
                    raise SystemExit(child.returncode)
                print(json.dumps({
                    "repetition": repetition,
                    "target_cache": cache,
                    "elapsed_seconds": seconds,
                    "peak_rss_kib": usage.ru_maxrss,
                    "exit_code": child.returncode,
                }), flush=True)


if __name__ == "__main__":
    main()
