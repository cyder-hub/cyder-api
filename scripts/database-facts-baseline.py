#!/usr/bin/env python3
"""Reproduce the facts-only source inventory without opening any database.

Preserve pre-transition JSON as historical evidence; current output goes to a new path. Runtime
catalogs and all-column data digests come from the guarded facts_only_baseline
Rust test; this script intentionally records only source structure/references.
"""
import argparse
import hashlib
import json
from pathlib import Path
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent.parent
    test = (root / "crates/database/tests/facts_only_baseline.rs").read_text()
    removed = re.findall(r'"([a-z_]+)"', test.split("const REMOVED:", 1)[1].split("];", 1)[0])
    assert len(removed) == 29 and len(set(removed)) == 29
    historical = root / "task/evidence/database-facts-only"
    if any(args.output.resolve().is_relative_to((historical / name).resolve()) for name in ["baseline", "old-observation"]):
        parser.error("preserved historical evidence cannot be overwritten")
    schemas = {}
    for backend in ["sqlite", "postgres"]:
        source = (root / f"crates/database/src/schema/{backend}.rs").read_text()
        tables = {}
        for name, body in re.findall(r"diesel::table!\s*\{\s*(\w+)\s*\([^)]*\)\s*\{(.*?)\n\s*\}\s*\}", source, re.S):
            tables[name] = re.findall(r"^\s*(\w+)\s*->\s*([^,\n]+)", body, re.M)
        retained = {name: columns for name, columns in tables.items() if name not in removed}
        assert len(tables) in {85, 114} and len(retained) == 85
        if len(tables) == 85:
            assert not set(removed) & tables.keys()
        assert max(map(len, retained.values())) == 28
        schemas[backend] = {"table_count": len(tables), "retained_count": len(retained),
                            "retained_max_columns": 28, "tables": tables}
    references = {name: [] for name in removed + ["credit_balance_projection", "request_transform_segment_projection", "request_transform_issue_projection"]}
    for source_root in ["crates/database/src", "server/src", "front/src"]:
        for path in sorted((root / source_root).rglob("*")):
            if path.suffix not in {".rs", ".ts", ".vue"}:
                continue
            text = path.read_text()
            for name in references:
                if re.search(rf"\b{re.escape(name)}\b", text):
                    references[name].append(str(path.relative_to(root)))
    migrations = {}
    for backend in ["sqlite", "postgres"]:
        files = sorted((root / f"crates/database/migrations/{backend}_r102").glob("*/up.sql"))
        assert len(files) in {26, 27}
        migrations[backend] = [{"path": str(path.relative_to(root)),
                                "sha256": hashlib.sha256(path.read_bytes()).hexdigest()} for path in files]
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps({"format": 1, "schemas": schemas, "references": references,
                                     "migrations": migrations}, ensure_ascii=False, indent=2) + "\n")
    print(json.dumps({"tables": {name: value["table_count"] for name, value in schemas.items()}, "approved_drops": 29, "retained": 85,
                      "retained_max_columns": 28, "paired_migrations": {name: len(files) for name, files in migrations.items()}}))


if __name__ == "__main__":
    main()
