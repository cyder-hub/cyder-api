#!/usr/bin/env python3
"""R9.8 bounded capacity and fault acceptance entry point."""

from __future__ import annotations

import pathlib
import sys


SCRIPT_DIR = pathlib.Path(__file__).resolve().parent
if str(SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(SCRIPT_DIR))

from r98_acceptance.cli import main  # noqa: E402
from r98_acceptance.contracts import ContractError  # noqa: E402
from r98_acceptance.support import HarnessError  # noqa: E402


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (ContractError, HarnessError) as error:
        print(f"R9.8 acceptance failed: {error}", file=sys.stderr)
        raise SystemExit(1)
