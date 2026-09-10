#!/usr/bin/env python3
"""Run R9.9 measurements sequentially and retain unfiltered, synthetic test evidence."""

import argparse
import datetime
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("suite", choices=["database", "pipeline", "build", "all"])
    parser.add_argument("--output-dir", type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    if args.suite != "build" and "CYDER_TEST_POSTGRES_URL" not in os.environ:
        parser.error("CYDER_TEST_POSTGRES_URL must name the dedicated PG17 cyder_schema_test database")
    args.output_dir.mkdir(parents=True, exist_ok=True)
    commands = {
        "database": ["cargo", "test", "--locked", "-p", "cyder-database", "--test", "r99_capacity", "--", "--ignored", "--nocapture"],
        "pipeline": ["cargo", "test", "--locked", "-p", "cyder-api", "--lib", "service::r99_capacity::r99_capacity_pipeline", "--", "--ignored", "--nocapture", "--exact"],
        "build": [sys.executable, "scripts/schema_baseline_build.py"],
    }
    suites = list(commands) if args.suite == "all" else [args.suite]
    for suite in suites:
        log = args.output_dir / f"{suite}.log"
        # Do not overwrite a previous measurement or accidentally run concurrently
        # against another process's output. Use a new explicit output directory.
        with log.open("x") as destination:
            started = time.monotonic()
            print(f"R99_RUN starting={suite} log={log}", flush=True)
            passed = 0
            with subprocess.Popen(
                commands[suite], cwd=root, stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT, text=True,
            ) as child:
                for line in child.stdout:
                    destination.write(line)
                    destination.flush()
                    match = re.search(r"test result: ok\. (\d+) passed", line)
                    if match:
                        passed += int(match[1])
                    if line.startswith(("R99_", "test result:", "{")):
                        print(line, end="", flush=True)
                code = child.wait()
            report = {
                "suite": suite,
                "completed_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
                "elapsed_seconds": time.monotonic() - started,
                "exit_code": code,
                "passed": passed if suite != "build" else None,
                "command": commands[suite],
            }
            (args.output_dir / f"{suite}.json").write_text(json.dumps(report, indent=2) + "\n")
            print(json.dumps(report), flush=True)
            if code or (suite != "build" and passed != 1):
                raise SystemExit(code or 1)


if __name__ == "__main__":
    main()
