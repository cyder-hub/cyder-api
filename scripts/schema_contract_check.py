#!/usr/bin/env python3
"""Run the frozen Source16 schema contract; current29 is covered by native migration tests."""
from __future__ import annotations

import sqlite3
import subprocess
import sys

from r102_schema_contract import main


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (AssertionError, OSError, ValueError, sqlite3.DatabaseError, subprocess.SubprocessError) as error:
        print(f"schema-contract failed: {error}", file=sys.stderr)
        raise SystemExit(1)
