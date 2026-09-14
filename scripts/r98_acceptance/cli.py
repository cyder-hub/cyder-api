"""Command-line entry points for the bounded R9.8 acceptance."""

from __future__ import annotations

import argparse
import json
import pathlib
import sys
from typing import Sequence

from .contracts import ContractError
from .harness import run_http_acceptance
from .postgres import run_postgres_tests
from .report import verify_report
from .resources import cleanup_resources


def parse_args(argv: Sequence[str]) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Run bounded R9.8 capacity and fault acceptance")
    subparsers = parser.add_subparsers(dest="command", required=True)
    postgres = subparsers.add_parser("postgres-tests", help="run isolated destructive PG17 tests")
    postgres.add_argument("--run-parent", type=pathlib.Path, default=pathlib.Path("/tmp"), help=argparse.SUPPRESS)
    run = subparsers.add_parser("run", help="run the two-layout HTTP acceptance")
    run.add_argument("--layout", choices=("minimal", "full", "both"), default="both")
    run.add_argument("--image", required=True)
    run.add_argument("--run-parent", type=pathlib.Path, default=pathlib.Path("/tmp"), help=argparse.SUPPRESS)
    verify = subparsers.add_parser("verify-report", help="verify a completed report")
    verify.add_argument("run_dir", type=pathlib.Path)
    cleanup = subparsers.add_parser("cleanup", help="clean only resources owned by a run manifest")
    cleanup.add_argument("run_dir", type=pathlib.Path)
    return parser.parse_args(argv)


def main(argv: Sequence[str] | None = None) -> int:
    args = parse_args(sys.argv[1:] if argv is None else argv)
    if args.command == "postgres-tests":
        run_dir = run_postgres_tests(args.run_parent)
        print(f"RUN_DIR={run_dir}")
        print("R9.8 isolated PostgreSQL tests passed")
        return 0
    if args.command == "run":
        layouts = ["minimal", "full"] if args.layout == "both" else [args.layout]
        run_dir = run_http_acceptance(layouts, args.image, args.run_parent)
        print(f"RUN_DIR={run_dir}")
        report = json.loads((run_dir / "report.json").read_text(encoding="utf-8"))
        if report.get("final_status") == "passed":
            print("R9.8 bounded HTTP acceptance passed")
            return 0
        print("R9.8 HTTP acceptance is incomplete; use --layout both for the final run", file=sys.stderr)
        return 1
    if args.command == "verify-report":
        verify_report(args.run_dir)
        print(f"R9.8 report verified: {args.run_dir.resolve() / 'report.json'}")
        return 0
    if args.command == "cleanup":
        result = cleanup_resources(args.run_dir)
        print(f"R9.8 resources cleaned: {args.run_dir.resolve()}")
        print(f"cleanup_status={result['cleanup']['status']}")
        return 0
    raise ContractError("unknown R9.8 command")
