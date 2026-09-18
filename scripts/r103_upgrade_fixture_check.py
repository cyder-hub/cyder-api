#!/usr/bin/env python3
"""Validate literal R10.1 inputs on SQLite / guarded PG17, without live DDL."""

import argparse
import json
import sqlite3
from pathlib import Path

from r101_schema_contract import Postgres

ROOT = Path(__file__).resolve().parents[1] / "crates/database/tests/fixtures/r103_upgrade"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("sqlite", "postgres"), required=True)
    parser.add_argument("--postgres-url")
    parser.add_argument("--postgres-container", default="cyder-r101-target-postgres17")
    parser.add_argument("--apply-r103-increment", action="store_true", help="also apply the real increment and compare every old column")
    args = parser.parse_args()
    manifest = json.loads((ROOT / "manifest.json").read_text())
    layout = json.loads((ROOT / "r101_layout.json").read_text())
    increment_path = ROOT.parents[2] / "migrations" / (args.backend + "_channel") / "2026-09-18-090000_r103_channel_policy" / "up.sql"
    increment = increment_path.read_text() if args.apply_r103_increment else ""
    pg = Postgres(args.postgres_url, args.postgres_container) if args.backend == "postgres" else None
    for name, case in manifest["cases"].items():
        ddl = (ROOT / f"{args.backend}_r101.sql").read_text()
        data = (ROOT / f"{args.backend}_{name}.sql").read_text()
        if pg:
            # Retain ownership of the whole test schema and exercise deferred
            # constraints before rollback. Never reset the shared public schema.
            assert data.startswith("BEGIN;\n") and data.endswith("COMMIT;\n")
            data = data[len("BEGIN;\n") : -len("COMMIT;\n")]
            counts = [f"SELECT '{table}:'||count(*) FROM {table};" for table in case["row_counts"]]
            queries = [
                "SELECT 'envelope:'||encode(evidence_content_sha256,'hex') FROM request_record_detail;",
                "SELECT 'credit:'||available_amount_picos||':'||unknown_exposure_count FROM credit_balance_projection;",
            ]
            preservation = ""
            comparison = ""
            if increment:
                preservation = "CREATE TEMP TABLE r103_before(table_name TEXT, row_value TEXT) ON COMMIT DROP;"
                current_rows = []
                for table, entry in sorted(layout["tables"].items()):
                    columns = ",".join('"' + column + '"' for column in sorted(entry["columns"]))
                    row_query = f"SELECT '{table}'::text AS table_name,json_build_array({columns})::text AS row_value FROM \"{table}\""
                    preservation += "INSERT INTO r103_before " + row_query + ";"
                    current_rows.append(row_query)
                union = " UNION ALL ".join(current_rows)
                comparison = f"DO $r103_check$ BEGIN IF EXISTS ((SELECT * FROM r103_before EXCEPT ALL ({union})) UNION ALL (({union}) EXCEPT ALL SELECT * FROM r103_before)) THEN RAISE EXCEPTION 'R103 changed old column values'; END IF; END $r103_check$; SET CONSTRAINTS ALL IMMEDIATE;"
            actual = pg.owned(ddl + data + "SET CONSTRAINTS ALL IMMEDIATE;" + preservation + increment + comparison + "".join(counts + queries))
            expected = [f"{table}:{count}" for table, count in case["row_counts"].items()]
            expected += [f"envelope:{case['envelope_sha256']}", f"credit:979:{case['unknown_exposure_count']}"]
            assert actual.splitlines() == expected, f"{name}: frozen PG graph mismatch"
        else:
            with sqlite3.connect(":memory:") as connection:
                connection.execute("PRAGMA foreign_keys=ON")
                connection.executescript(ddl)
                connection.executescript(data)
                assert not connection.execute("PRAGMA foreign_key_check").fetchall()
                if increment:
                    def old_values():
                        rows = {}
                        for table, entry in sorted(layout["tables"].items()):
                            columns = sorted(entry["columns"])
                            expressions = ",".join('quote("' + column + '")' for column in columns)
                            ordering = ",".join('"' + column + '"' for column in columns)
                            rows[table] = connection.execute(f'SELECT {expressions} FROM "{table}" ORDER BY {ordering}').fetchall()
                        return rows
                    before = old_values()
                    connection.executescript("PRAGMA foreign_keys=OFF; BEGIN;" + increment + "COMMIT; PRAGMA foreign_keys=ON;")
                    assert not connection.execute("PRAGMA foreign_key_check").fetchall()
                    assert before == old_values(), f"{name}: R103 changed old column values"
                for table, count in case["row_counts"].items():
                    assert connection.execute(f"SELECT count(*) FROM {table}").fetchone()[0] == count
                assert connection.execute("SELECT lower(hex(evidence_content_sha256)) FROM request_record_detail").fetchone()[0] == case["envelope_sha256"]
                assert connection.execute("SELECT available_amount_picos,unknown_exposure_count FROM credit_balance_projection").fetchone() == (979, case["unknown_exposure_count"])
        print(f"r103-upgrade-fixture backend={args.backend} case={name} increment={bool(increment)} status=passed")


if __name__ == "__main__":
    main()
