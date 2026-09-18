"""Independent native R10.1 storage contract; never connect to a business database.

SQL-only sentinels exercise storage constraints, not Evidence/Cost admission.
Actual Rust loader/repository tests remain separate verification gates.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import re
import shutil
import sqlite3
import subprocess
import sys
import urllib.parse
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "crates/database/tests/fixtures/channel_schema"
BOOTSTRAP = ROOT / "crates/database/src/bootstrap"
BASELINE = "2026-09-16-090000_r101_channel_baseline"
VERSION = "20260916090000"
POLICY_INCREMENT = "2026-09-18-090000_r103_channel_policy"
POLICY_VERSION = "20260918090000"
CURRENT_VERSIONS = [VERSION, POLICY_VERSION]
MARKER = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);"


def ddl(backend: str, direction: str = "up") -> str:
    folder = ROOT / f"crates/database/migrations/{backend}_channel"
    assert sorted(path.parent.name for path in folder.glob("*/up.sql")) == [BASELINE, POLICY_INCREMENT], "unexpected current migration chain"
    if direction == "up":
        return "\n".join((folder / name / "up.sql").read_text() for name in (BASELINE, POLICY_INCREMENT))
    assert direction == "down"
    # Native fixture cleanup only. Product R103 downgrade deliberately refuses
    # to erase current facts; no runtime command uses this scratch reset.
    cleanup = (folder / BASELINE / "down.sql").read_text()
    if backend == "postgres":
        cleanup += "DROP FUNCTION IF EXISTS r103_validate_provider_generation_policy();\nDROP FUNCTION IF EXISTS r103_validate_generation_snapshot_source();\nDROP FUNCTION IF EXISTS r103_validate_diagnostic_version_shape();\n"
    return cleanup


def render(sql: str, backend: str) -> str:
    sql = sql.replace("{{CLONE_REQUEST}}", clone_request_sql(709))
    sql = re.sub(r"\{\{CLONE_SNAPSHOT_(\d+)\}\}", lambda match: clone_snapshot_sql(int(match[1])), sql)
    for key, value in {
        "{{TRUE}}": "TRUE" if backend == "postgres" else "1",
        "{{FALSE}}": "FALSE" if backend == "postgres" else "0",
        "{{BLOB8}}": "decode(repeat('00',8),'hex')" if backend == "postgres" else "zeroblob(8)",
        "{{BLOB32}}": "decode(repeat('00',32),'hex')" if backend == "postgres" else "zeroblob(32)",
        "{{BLOB8_ALT}}": "decode(repeat('01',8),'hex')" if backend == "postgres" else "X'0101010101010101'",
        "{{BLOB32_ALT}}": "decode(repeat('01',32),'hex')" if backend == "postgres" else "X'" + "01" * 32 + "'",
        "{{BLOB24}}": "decode(repeat('00',24),'hex')" if backend == "postgres" else "zeroblob(24)",
        "{{ARTIFACT_OVERSIZE}}": "repeat('x',16385)" if backend == "postgres" else "printf('%.*c',16385,'x')",
        "{{DIAGNOSTIC_OVERSIZE}}": "repeat('x',262145)" if backend == "postgres" else "printf('%.*c',262145,'x')",
        "{{COST_DETAIL_OVERSIZE}}": "repeat('x',65537)" if backend == "postgres" else "printf('%.*c',65537,'x')",
    }.items():
        sql = sql.replace(key, value)
    assert "{{" not in sql, "unresolved SQL fixture placeholder"
    return sql


def clone_snapshot_sql(record_id: int) -> str:
    assert 0 < record_id < 10000
    columns = list(layout()["request_channel_api_snapshot"]["columns"])
    parent_fields = {"provider_id", "provider_version_id", "model_id", "model_version_id", "provider_credential_id"}
    expressions = ["c.record_id" if col == "request_record_id" else ("c." if col in parent_fields else "s.") + col for col in columns]
    return ("INSERT INTO request_channel_api_snapshot(" + ",".join(columns) + ") SELECT " + ",".join(expressions)
            + f" FROM request_channel_api_snapshot s JOIN request_record c ON c.record_id={record_id} WHERE s.request_record_id=701;")


def clone_request_sql(record_id: int) -> str:
    tables = layout()
    result = []
    for table in ("request_record", "request_record_detail"):
        columns = list(tables[table]["columns"])
        overrides = {"record_id": str(record_id), "request_record_id": str(record_id),
                     "request_id": f"'00000000-0000-0000-0000-{record_id:012}'", "channel_snapshot_record_id": str(record_id)}
        owner = "record_id" if table == "request_record" else "request_record_id"
        result.append("INSERT INTO " + table + "(" + ",".join(columns) + ") SELECT "
                      + ",".join(overrides.get(col, col) for col in columns) + f" FROM {table} WHERE {owner}=701;")
    return "\n".join(result) + clone_snapshot_sql(record_id)


def business_cases() -> list[dict]:
    data = json.loads((FIXTURE / "business_cases.json").read_text())
    assert data["schema_contract_version"] == 1
    assert [data[key] for key in ("historical_sql_cases", "retained", "replaced", "retired")] == [163, 148, 4, 11]
    assert len(data["inventory"]) == 163 and len(data["cases"]) == 148
    assert len({item["historical_case"] for item in data["inventory"]}) == 163
    names = {case["name"] for case in data["cases"]}
    assert len(names) == 148
    for item in data["inventory"]:
        if item["status"] == "retained":
            assert item["current_case"] in names
        elif item["status"] == "retired":
            assert item["reason"] and (item["historical_case"].startswith("portable_receipt_") or item["historical_case"].startswith("reported_cost_"))
        else:
            assert item["status"] == "replaced" and item["reason"]
            assert item["current_case"] in {case[0] for case in cases()}
    return data["cases"]


def layout() -> dict:
    expected = json.loads((FIXTURE / "layout.json").read_text())
    assert expected["schema_contract_version"] == 2 and expected["baseline"] == BASELINE and expected["increments"] == [POLICY_INCREMENT]
    widths = [len(table["columns"]) for table in expected["tables"].values()]
    assert [len(widths), sum(widths), max(widths)] == [50, 595, 31]
    assert [expected[k] for k in ("table_count", "column_count", "max_columns")] == [50, 595, 31]
    return expected["tables"]


def check_columns(rows: list[dict], backend: str) -> None:
    actual = {}
    for row in rows:
        actual.setdefault(row["table"], []).append(row)
    expected = layout()
    assert set(actual) == set(expected), "current table whitelist differs"
    types = ({"Int8": "INTEGER", "Int4": "INTEGER", "Int2": "INTEGER", "Bool": "BOOLEAN", "Text": "TEXT", "Binary": "BLOB"}
             if backend == "sqlite" else
             {"Int8": "int8", "Int4": "int4", "Int2": "int2", "Bool": "bool", "Text": "text", "Binary": "bytea"})
    for table, spec in expected.items():
        columns = actual[table]
        assert [col["name"] for col in columns] == list(spec["columns"]), f"{table}: column order"
        keys = sorted((col for col in columns if col["pk"]), key=lambda col: col["pk"])
        assert [col["name"] for col in keys] == spec["primary_key"], f"{table}: primary key"
        for col in columns:
            kind = spec["columns"][col["name"]]
            nullable = kind.startswith("Nullable<")
            base = kind[9:-1] if nullable else kind
            assert col["type"] == types[base], f"{table}.{col['name']}: type"
            assert bool(col["nullable"]) == nullable, f"{table}.{col['name']}: nullability"


def catalog_digest(objects: list[dict], backend: str) -> str:
    assert len(objects) <= 2048, "catalog object budget"
    total = 0
    for obj in objects:
        assert len(obj["definition"].encode()) <= 65536, "catalog definition budget"
        total += sum(len(obj[key].encode()) for key in ("kind", "name", "definition"))
        if backend == "sqlite" and obj["kind"] == "table" and obj["name"] == "__diesel_schema_migrations":
            obj["definition"] = "".join(obj["definition"].split())
    assert total <= 1048576, "catalog byte budget"
    objects.sort(key=lambda obj: (obj["kind"], obj["name"]))
    material = json.dumps({"format_version": 1, "objects": objects}, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(material.encode()).hexdigest()


def classification(digest: str, versions: list[str], manifest: dict) -> str:
    if not versions and digest in (manifest["empty_sha256"], manifest["marker_sha256"]):
        return "empty"
    if digest == manifest["current_sha256"] and versions == CURRENT_VERSIONS:
        return "current"
    if digest == manifest["channel_baseline_sha256"] and versions == [VERSION]:
        return "channel-baseline"
    for legacy in manifest["legacy"]:
        if digest == legacy["sha256"] and versions == legacy["versions"]:
            return "legacy-complete" if len(legacy["versions"]) == 5 else "legacy-refused"
    return "unknown-refused"


def cases() -> list[tuple[str, str, bool]]:
    record = (FIXTURE / "dispatched_record.sql").read_text()
    result = [("current_dispatch_snapshot", record, True)]
    for name, before, after in [
        ("rules_version", "'RESPONSES', 1", "'RESPONSES', 2"),
        ("wrong_api_contract", "'OPENAI', 'responses', 'RESPONSES'", "'OPENAI', 'chat_completions', 'RESPONSES'"),
        ("wrong_protocol_reason", "'CHANNEL_DEFAULT'", "'PROTOCOL_MATCH'"),
        ("wrong_patch_provider", '"provider_id":1', '"provider_id":6'),
        ("wrong_patch_model", '"model_id":2', '"model_id":7'),
        ("wrong_patch_contract", '"request_contract":"RESPONSES"', '"request_contract":"CHAT_COMPLETIONS"'),
        ("nonexecutable_patch", '"executable":true', '"executable":false'),
        ("conflicting_patch", '"has_conflicts":false', '"has_conflicts":true'),
        ("missing_method", "{{BLOB32}}, 'POST'", "{{BLOB32}}, NULL"),
    ]:
        assert record.count(before) == 1, name
        result.append((name, record.replace(before, after), False))
    result += [
        ("invalid_snapshot_digest_storage", record.replace("{{BLOB32}}, 'POST'", "'bad', 'POST'"), False),
        ("missing_frozen_snapshot", record[:record.index("INSERT INTO request_channel_api_snapshot")], False),
        ("immutable_snapshot_update", record + "UPDATE request_channel_api_snapshot SET rules_version=1;", False),
        ("immutable_snapshot_delete", record + "DELETE FROM request_channel_api_snapshot;", False),
        ("foreign_provider_current", "UPDATE provider SET current_version_id=66,revision=1,updated_at=1 WHERE id=1;", False),
        ("foreign_model_current", "UPDATE model SET current_version_id=77,revision=1,updated_at=1 WHERE id=2;", False),
    ]
    for name, channel, structure, config in [
        ("unknown_channel", "UNKNOWN", 1, "{}"),
        ("unknown_config_version", "OPENAI", 2, "{}"),
        ("invalid_config_json", "OPENAI", 1, "not-json"),
        ("nonobject_config_json", "OPENAI", 1, "[]"),
    ]:
        sql = f"INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,channel_type,config_structure_version,config_json,created_at) VALUES(12,1,2,'new',{{{{TRUE}}}},'QUEUE','{channel}',{structure},'{config}',1);"
        result.append((name, sql, False))
    delta = "INSERT INTO metric_request_rollup_minute VALUES(0,'PROVIDER_API','1:OPENAI:responses','frozen',1000,100,1,1,0,0,0,0,0,0,1,1,1010,1010);"
    result += [("provider_api_metrics", record + delta, True),
               ("retired_source_metrics", record + delta.replace("'PROVIDER_API'", "'SOURCE'"), False),
               ("misaligned_metrics", record + delta.replace("VALUES(0,", "VALUES(1,"), False),
               ("outcome_partition", record + delta.replace(",1,1,0,0,0,0", ",1,1,1,0,0,0"), False)]
    detail = "INSERT INTO request_record_detail(request_record_id,evidence_schema_version,evidence_content_sha256,downstream_route_id,upstream_outcome,actual_response_mode,upstream_request_sent_at) VALUES(100,15,{{BLOB32}},'OPENAI_CHAT_COMPLETIONS','SUCCEEDED','NON_STREAMING',1001);"
    result += [("current_detail", record + detail, True),
               ("retired_detail", record + detail.replace("VALUES(100,15,", "VALUES(100,14,"), False),
               ("current_timeline_storage", record + "INSERT INTO request_diagnostic VALUES(100,2,'{}');", True),
               ("retired_timeline_storage", record + "INSERT INTO request_diagnostic VALUES(100,1,'{}');", False)]
    import r103_schema_cases
    return result + r103_schema_cases.cases(sys.modules[__name__])


def admission_cases(backend: str) -> list[tuple[str, str, list[str], str]]:
    current = ddl(backend) + MARKER
    result = [
        ("empty", "", [], "empty"),
        ("marker_only", MARKER, [], "empty"),
        ("current", current, CURRENT_VERSIONS, "current"),
        ("current_unregistered", current, [], "unknown-refused"),
        ("current_wrong_registration", current, ["20260907090000"], "unknown-refused"),
        ("current_extra_registration", current, CURRENT_VERSIONS + ["99999999999999"], "unknown-refused"),
        ("unknown_table", "CREATE TABLE unknown_relation(id INTEGER);", [], "unknown-refused"),
        ("unknown_view", "CREATE VIEW unknown_view AS SELECT 1 AS id;", [], "unknown-refused"),
        ("marker_view", "CREATE VIEW __diesel_schema_migrations AS SELECT 'x' AS version;", [], "unknown-refused"),
        ("changed_current", current + "CREATE INDEX extra_current_index ON provider(provider_key);", [VERSION], "unknown-refused"),
    ]
    # Historical chains are rejection fixtures only, never a runtime source.
    legacy_paths = sorted((ROOT / f"crates/database/migrations/{backend}_clean").glob("*/up.sql"))
    manifest = json.loads((BOOTSTRAP / f"{backend}_fingerprints.json").read_text())
    assert len(legacy_paths) == len(manifest["legacy"]) == 5
    for index, legacy in enumerate(manifest["legacy"]):
        sql = "\n".join(path.read_text() for path in legacy_paths[:index + 1]) + MARKER
        result.append((f"legacy_prefix_{index + 1}", sql, legacy["versions"], "legacy-complete" if index == 4 else "legacy-refused"))
    baseline = (ROOT / f"crates/database/migrations/{backend}_channel/{BASELINE}/up.sql").read_text() + MARKER
    result += [("baseline", baseline, [VERSION], "channel-baseline"),
               ("baseline_forged_increment", baseline, CURRENT_VERSIONS, "unknown-refused"),
               ("current_missing_increment", current, [VERSION], "unknown-refused")]
    return result


def run_sqlite() -> int:
    manifest = json.loads((BOOTSTRAP / "sqlite_fingerprints.json").read_text())
    query = (BOOTSTRAP / "sqlite_catalog.sql").read_text()
    for name, sql, versions, expected in admission_cases("sqlite"):
        with sqlite3.connect(":memory:") as connection:
            connection.row_factory = sqlite3.Row
            connection.executescript(sql)
            for version in versions:
                connection.execute("INSERT INTO __diesel_schema_migrations(version) VALUES(?)", (version,))
            objects = [dict(row) for row in connection.execute(query)]
            digest = catalog_digest(objects, "sqlite")
            known = digest in (manifest["empty_sha256"], manifest["marker_sha256"], manifest["current_sha256"], manifest["channel_baseline_sha256"]) or any(digest == legacy["sha256"] for legacy in manifest["legacy"])
            marker = any(obj["kind"] == "table" and obj["name"] == "__diesel_schema_migrations" for obj in objects)
            actual_versions = [row[0] for row in connection.execute("SELECT version FROM __diesel_schema_migrations ORDER BY version")] if known and marker else []
            assert classification(digest, actual_versions, manifest) == expected, name
    for name, sql, valid in cases():
        with sqlite3.connect(":memory:") as connection:
            connection.execute("PRAGMA foreign_keys=ON")
            connection.executescript(ddl("sqlite"))
            graph = render((FIXTURE / "config_graph.sql").read_text(), "sqlite")
            try:
                connection.executescript("BEGIN;" + graph + render(sql, "sqlite") + "COMMIT;")
            except sqlite3.IntegrityError:
                assert not valid, f"{name}: legal case rejected"
                connection.rollback()
            else:
                assert valid, f"{name}: illegal case accepted"
            assert not list(connection.execute("PRAGMA foreign_key_check")), name
    with sqlite3.connect(":memory:") as connection:
        connection.row_factory = sqlite3.Row
        connection.executescript(ddl("sqlite"))
        rows = [dict(row) for row in connection.execute("SELECT m.name AS [table],p.name,p.type,CASE WHEN p.[notnull]=1 OR p.pk>0 THEN 0 ELSE 1 END AS nullable,p.pk FROM sqlite_master m JOIN pragma_table_info(m.name) p WHERE m.type='table' AND m.name NOT GLOB 'sqlite_*' ORDER BY m.name,p.cid")]
        check_columns(rows, "sqlite")
        connection.executescript(ddl("sqlite", "down"))
        assert not list(connection.execute("SELECT name FROM sqlite_master WHERE name NOT GLOB 'sqlite_*'")), "rollback left owned objects"
    return len(cases()) + len(admission_cases("sqlite")) + 2


def run_sqlite_business_cases() -> int:
    graph = render((FIXTURE / "business_graph.sql").read_text(), "sqlite")
    for case in business_cases():
        with sqlite3.connect(":memory:") as connection:
            connection.executescript("PRAGMA foreign_keys=ON;" + ddl("sqlite"))
            try:
                connection.executescript("BEGIN;" + graph + render(case["sql"], "sqlite") + "COMMIT;")
            except sqlite3.IntegrityError:
                assert not case["valid"], f"{case['name']}: valid business case rejected"
                connection.rollback()
            else:
                assert case["valid"], f"{case['name']}: invalid business case accepted"
                if "assertion_sql" in case:
                    value = connection.execute(case["assertion_sql"]).fetchone()[0]
                    assert str(value) == case["assertion_value"], f"{case['name']}: assertion {value}"
            assert not list(connection.execute("PRAGMA foreign_key_check")), case["name"]
    return len(business_cases())


class Postgres:
    def __init__(self, url: str | None, container: str):
        self.env = os.environ.copy()
        options = ["-X", "-qAt", "-v", "ON_ERROR_STOP=1", "-v", "VERBOSITY=sqlstate"]
        if url:
            parsed = urllib.parse.urlsplit(url)
            assert parsed.scheme in ("postgres", "postgresql") and parsed.hostname in ("localhost", "127.0.0.1", "::1"), "PG requires one explicit loopback host"
            assert parsed.path == "/cyder_schema_test" and parsed.username == "postgres" and not parsed.query and not parsed.fragment, "PG requires the dedicated database/role without option overrides"
            if shutil.which("psql"):
                self.command = ["psql", *options, "-h", parsed.hostname, "-p", str(parsed.port or 5432), "-U", "postgres", "-d", "cyder_schema_test"]
                if parsed.password:
                    self.env["PGPASSWORD"] = urllib.parse.unquote(parsed.password)
            else:
                # CI/dev hosts may intentionally carry no PostgreSQL client.
                # In that case, resolve the exact loopback-published PG17
                # container for this URL; never silently use the default name
                # or a different database than Rust repository tests use.
                listing = subprocess.run(
                    ["docker", "ps", "--format", "{{.ID}}"],
                    text=True,
                    capture_output=True,
                    check=True,
                )
                matches = []
                for candidate in listing.stdout.splitlines():
                    inspected = subprocess.run(
                        ["docker", "inspect", candidate],
                        text=True,
                        capture_output=True,
                        check=True,
                    )
                    info = json.loads(inspected.stdout)[0]
                    ports = info["NetworkSettings"]["Ports"].get("5432/tcp") or []
                    if (
                        info["Config"]["Image"] == "postgres:17"
                        and info["State"]["Running"] is True
                        and any(
                            entry["HostIp"] in ("127.0.0.1", "::1")
                            and int(entry["HostPort"]) == (parsed.port or 5432)
                            for entry in ports
                        )
                    ):
                        matches.append(info["Id"])
                assert len(matches) == 1, "PG URL must resolve to exactly one loopback-published PostgreSQL 17 container when psql is unavailable"
                self.command = ["docker", "exec", "-i", matches[0], "psql", *options, "-U", "postgres", "-d", "cyder_schema_test"]
        else:
            inspected = subprocess.run(["docker", "inspect", container], text=True, capture_output=True, check=True)
            info = json.loads(inspected.stdout)[0]
            assert info["Config"]["Image"] == "postgres:17", "PG container must be PostgreSQL 17"
            ports = info["NetworkSettings"]["Ports"]["5432/tcp"]
            assert ports and all(port["HostIp"] in ("127.0.0.1", "::1") for port in ports), "PG container must only bind loopback"
            self.command = ["docker", "exec", "-i", container, "psql", *options, "-U", "postgres", "-d", "cyder_schema_test"]
        identity = self.checked("SELECT current_database()||':'||current_user||':'||(current_setting('server_version_num')::int/10000)||':'||current_setting('server_encoding');")
        assert identity == "cyder_schema_test:postgres:17:UTF8", "unexpected dedicated PG identity"

    def run(self, sql: str):
        return subprocess.run(self.command, input=sql, text=True, capture_output=True, env=self.env, timeout=30)

    def checked(self, sql: str) -> str:
        result = self.run(sql)
        assert result.returncode == 0, "native PG statement failed: " + result.stderr[-500:]
        return result.stdout.strip()

    def owned(self, sql: str, valid: bool = True) -> str:
        schema = "r101_contract_" + uuid.uuid4().hex
        result = self.run(f"BEGIN;CREATE SCHEMA {schema};SET LOCAL search_path TO {schema};" + sql + "ROLLBACK;")
        assert self.checked(f"SELECT count(*) FROM pg_catalog.pg_namespace WHERE nspname='{schema}';") == "0", "owned PG schema did not roll back"
        if valid:
            assert result.returncode == 0, "legal PG case rejected: " + result.stderr[-500:]
        else:
            assert result.returncode != 0 and re.search(r"ERROR:\s+(?:23\w{3}|22003|22P02|P0001)\b", result.stderr), "illegal PG case must fail a constraint/value boundary, not malformed SQL: " + result.stderr[-300:]
        return result.stdout.strip()


def run_postgres(url: str | None, container: str) -> int:
    pg = Postgres(url, container)
    manifest = json.loads((BOOTSTRAP / "postgres_fingerprints.json").read_text())
    catalog = (BOOTSTRAP / "postgres_catalog.sql").read_text().strip().removesuffix(";")
    for name, sql, versions, expected in admission_cases("postgres"):
        registration = "".join(f"INSERT INTO __diesel_schema_migrations(version) VALUES('{version}');" for version in versions)
        # Fixture-owned marker tables only; never SELECT an unknown marker view.
        read_versions = "SELECT 'VERSION='||to_json(version)::text FROM __diesel_schema_migrations ORDER BY version;" if MARKER in sql else ""
        output = pg.owned(sql + registration + f"SELECT row_to_json(c) FROM ({catalog}) c;" + read_versions)
        lines = output.splitlines()
        objects = [json.loads(line) for line in lines if not line.startswith("VERSION=")]
        digest = catalog_digest(objects, "postgres")
        known = digest in (manifest["empty_sha256"], manifest["marker_sha256"], manifest["current_sha256"], manifest["channel_baseline_sha256"]) or any(digest == legacy["sha256"] for legacy in manifest["legacy"])
        actual_versions = [json.loads(line[8:]) for line in lines if line.startswith("VERSION=")] if known else []
        assert classification(digest, actual_versions, manifest) == expected, name
    for name, sql, valid in cases():
        graph = render((FIXTURE / "config_graph.sql").read_text(), "postgres")
        try:
            pg.owned(ddl("postgres") + graph + render(sql, "postgres") + "SET CONSTRAINTS ALL IMMEDIATE;", valid)
        except AssertionError as error:
            raise AssertionError(f"{name}: {error}") from error
    columns = """SELECT json_build_object('table',c.table_name,'name',c.column_name,'type',c.udt_name,'nullable',CASE WHEN c.is_nullable='YES' THEN 1 ELSE 0 END,'pk',COALESCE(k.position,0))
    FROM information_schema.columns c LEFT JOIN (SELECT t.relname,a.attname,u.ordinality::int AS position FROM pg_constraint f JOIN pg_class t ON t.oid=f.conrelid JOIN LATERAL unnest(f.conkey) WITH ORDINALITY u(attnum,ordinality) ON TRUE JOIN pg_attribute a ON a.attrelid=t.oid AND a.attnum=u.attnum WHERE f.contype='p' AND f.connamespace=current_schema()::regnamespace) k ON k.relname=c.table_name AND k.attname=c.column_name
    WHERE c.table_schema=current_schema() ORDER BY c.table_name,c.ordinal_position;"""
    output = pg.owned(ddl("postgres") + columns)
    check_columns([json.loads(line) for line in output.splitlines()], "postgres")
    count = pg.owned(ddl("postgres") + ddl("postgres", "down") + "SELECT count(*) FROM pg_class WHERE relnamespace=current_schema()::regnamespace;")
    assert count == "0", "down migration left owned PG relations"
    return len(cases()) + len(admission_cases("postgres")) + 2


def run_postgres_business_cases(url: str | None, container: str) -> int:
    pg = Postgres(url, container)
    graph = render((FIXTURE / "business_graph.sql").read_text(), "postgres")
    for case in business_cases():
        assertion = case.get("assertion_sql", "") if case["valid"] else ""
        try:
            output = pg.owned(ddl("postgres") + graph + render(case["sql"], "postgres")
                              + "SET CONSTRAINTS ALL IMMEDIATE;" + assertion, case["valid"])
            if assertion:
                assert output == case["assertion_value"], f"assertion {output}"
        except AssertionError as error:
            raise AssertionError(f"{case['name']}: {error}") from error
    return len(business_cases())


def main() -> int:
    # Imported only for the CLI: transaction gates import these shared native
    # helpers, without a second package/module identity or entrypoint recursion.
    import r101_schema_transactions as transactions
    import r101_schema_sources as sources

    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("sqlite", "postgres"), required=True)
    parser.add_argument("--postgres-url", default=os.environ.get("CYDER_TEST_POSTGRES_URL"))
    parser.add_argument("--postgres-container", default="cyder-r101-target-postgres17")
    args = parser.parse_args()
    layout()
    sources.check()
    if args.backend == "sqlite":
        count = run_sqlite() + run_sqlite_business_cases() + transactions.run_sqlite()
    else:
        count = (run_postgres(args.postgres_url, args.postgres_container)
                 + run_postgres_business_cases(args.postgres_url, args.postgres_container)
                 + transactions.run_postgres(args.postgres_url, args.postgres_container))
    assert count == 292, "incomplete current native storage matrix"
    print(f"schema-contract backend={args.backend} baseline=R10.1+R10.3 tables=50 columns=595 max_columns=31 cases={count} status=passed")
    return 0
