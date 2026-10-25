"""Frozen Source16 contract plus the complete ordered migration-file registry.

The checker creates only scratch SQLite databases or transaction-owned
PostgreSQL schemas. It never upgrades or writes a business database.
"""
from __future__ import annotations

import argparse
import json
import os
import pathlib
import shutil
import sqlite3
import subprocess
import tomllib
import urllib.parse
import uuid

ROOT = pathlib.Path(__file__).resolve().parents[1]
FIXTURE = ROOT / "crates/database/tests/fixtures/r102_schema/layout.json"
MARKER = "CREATE TABLE __diesel_schema_migrations (version VARCHAR(50) PRIMARY KEY NOT NULL, run_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP);"
# Frozen sixteen-step source contract. The User upgrade needs a generated
# Key→User map and is exercised through startup tests, not this raw DDL helper.
MIGRATIONS = [
    ("20260916090000", "2026-09-16-090000_r101_channel_baseline"),
    ("20260918090000", "2026-09-18-090000_r103_channel_policy"),
    ("20260919090000", "2026-09-19-090000_r102_image_capability"),
    ("20260920090000", "2026-09-20-090000_rate_card_root_binding"),
    ("20260920100000", "2026-09-20-100000_r106_r108_channels"),
    ("20260921090000", "2026-09-21-090000_r104_r107_channels"),
    ("20260921100000", "2026-09-21-100000_model_billing_profile_defaults"),
    ("20260921110000", "2026-09-21-110000_request_channel_snapshot_invariants"),
    ("20260922090000", "2026-09-22-090000_diagnostic_settings"),
    ("20260922100000", "2026-09-22-100000_request_diagnostic_context"),
    ("20260923100000", "2026-09-23-100000_diagnostic_template_v2"),
    ("20260923110000", "2026-09-23-110000_r105_r109_channels"),
    ("20260923120000", "2026-09-23-120000_periodic_pricing_transition"),
    ("20260924120000", "2026-09-24-120000_home_usage_accounting"),
    ("20260924130000", "2026-09-24-130000_usd_amount_kind"),
    ("20260924140000", "2026-09-24-140000_statistics_rollups"),
]


def migration_sql(backend: str, index: int) -> str:
    _, folder = MIGRATIONS[index]
    path = ROOT / "crates/database/migrations" / f"{backend}_r102" / folder / "up.sql"
    return path.read_text()


def ddl(backend: str) -> str:
    """Return the complete ordered DDL for scratch contract databases."""
    return "".join(migration_sql(backend, index) for index in range(len(MIGRATIONS)))


def validate_migration_files(backend: str) -> None:
    root = ROOT / "crates/database/migrations" / f"{backend}_r102"
    actual = sorted(path.name for path in root.iterdir() if path.is_dir())
    current_tails = [
        "2026-09-26-120000_user_foundation",
        "2026-09-28-120000_user_login",
        "2026-09-29-120000_user_console_phase2",
        "2026-09-30-120000_sensitive_content",
        "2026-10-01-120000_user_roles",
        "2026-10-01-130000_self_statistics",
        "2026-10-02-090000_operation_audit",
        "2026-10-03-100000_operations_statistics",
        "2026-10-04-090000_operations_notifications",
        "2026-10-08-100000_operations_statistics_summary",
        "2026-10-12-090000_facts_only_queries",
        "2026-10-14-120000_database_refactor_phase1",
        "2026-10-20-120000_database_refactor_phase2",
        "2026-10-22-120000_database_refactor_phase3",
    ]
    assert actual == [folder for _, folder in MIGRATIONS] + current_tails
    for folder in current_tails:
        assert (root / folder / "up.sql").is_file()
        guarded_down = folder in {
            "2026-10-14-120000_database_refactor_phase1",
            "2026-10-20-120000_database_refactor_phase2",
        }
        assert (root / folder / "down.sql").exists() is guarded_down
    for index, (_, folder) in enumerate(MIGRATIONS):
        assert (root / folder / "up.sql").is_file()
        assert (root / folder / "down.sql").is_file() is (index < 2)
    user_tail = root / "2026-09-26-120000_user_foundation"
    assert (user_tail / "up.sql").is_file()
    assert not (user_tail / "down.sql").exists()
    login_tail = root / "2026-09-28-120000_user_login"
    assert (login_tail / "up.sql").is_file()
    assert not (login_tail / "down.sql").exists()
    console_tail = root / "2026-09-29-120000_user_console_phase2"
    assert (console_tail / "up.sql").is_file()
    assert not (console_tail / "down.sql").exists()


def classify(versions: list[str]) -> int | None:
    expected = [version for version, _ in MIGRATIONS]
    return len(versions) if versions == expected[: len(versions)] else None


def expected_layout() -> dict:
    value = json.loads(FIXTURE.read_text())
    assert value["schema_contract_version"] == 1
    assert value["baseline"] == MIGRATIONS[-1][1]
    assert value["table_count"] == len(value["tables"]) == 86
    widths = [table["column_count"] for table in value["tables"].values()]
    assert value["column_count"] == sum(widths) == 893
    assert value["max_columns"] == max(widths) == 26
    assert max(widths) <= 32
    return value


def check_layout(rows: list[tuple[str, str]], backend: str) -> None:
    actual: dict[str, list[str]] = {}
    for table, column in rows:
        actual.setdefault(table, []).append(column)
    expected = expected_layout()["tables"]
    assert set(actual) == set(expected), f"{backend}: table whitelist differs"
    for table, spec in expected.items():
        assert actual[table] == spec["columns"], f"{backend}: {table} column order differs"
        assert len(actual[table]) <= 32, f"{backend}: {table} exceeds 32 columns"


def sqlite_apply(connection: sqlite3.Connection, start: int, stop: int = len(MIGRATIONS)) -> None:
    for index in range(start, stop):
        version, _ = MIGRATIONS[index]
        connection.executescript(migration_sql("sqlite", index))
        connection.execute(
            "INSERT INTO __diesel_schema_migrations(version) VALUES(?)", (version,)
        )
    connection.commit()


def sqlite_versions(connection: sqlite3.Connection) -> list[str]:
    return [
        row[0]
        for row in connection.execute(
            "SELECT version FROM __diesel_schema_migrations ORDER BY version"
        )
    ]


def run_sqlite() -> int:
    validate_migration_files("sqlite")
    cases = 0
    for prefix in range(len(MIGRATIONS) + 1):
        with sqlite3.connect(":memory:") as connection:
            connection.execute("PRAGMA foreign_keys=OFF")
            connection.executescript(MARKER)
            sqlite_apply(connection, 0, prefix)
            assert classify(sqlite_versions(connection)) == prefix
            sqlite_apply(connection, prefix)
            assert sqlite_versions(connection) == [version for version, _ in MIGRATIONS]
            rows = connection.execute(
                "SELECT m.name,p.name FROM sqlite_master m "
                "JOIN pragma_table_info(m.name) p "
                "WHERE m.type='table' AND m.name NOT GLOB 'sqlite_*' "
                "AND m.name <> '__diesel_schema_migrations' ORDER BY m.name,p.cid"
            ).fetchall()
            check_layout(rows, "sqlite")
            assert not list(connection.execute("PRAGMA foreign_key_check"))
            cases += 1
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.executescript(MARKER)
        usd_kind_index = next(
            index for index, (_, folder) in enumerate(MIGRATIONS)
            if folder == "2026-09-24-130000_usd_amount_kind"
        )
        sqlite_apply(connection, 0, usd_kind_index)
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.execute(
            "INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at) "
            "VALUES(901,2,'COMPLETE',11,X'010203',X'040506','LEGACY',12)"
        )
        connection.execute(
            "INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_numerator,fx_denominator,usd_amount_picos) "
            "VALUES(901,0,'USD',11,1,1,11)"
        )
        old_fact = connection.execute("SELECT * FROM cost_usd_fact").fetchone()
        old_component = connection.execute("SELECT * FROM cost_usd_component").fetchone()
        sqlite_apply(connection, usd_kind_index, usd_kind_index + 1)
        assert connection.execute("SELECT * FROM cost_usd_fact").fetchone() == old_fact + ("VALUATION",)
        assert connection.execute("SELECT * FROM cost_usd_component").fetchone() == old_component + ("VALUATION",)
        connection.execute(
            "INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind) "
            "VALUES(901,3,'COMPLETE',5,X'070809',X'0A0B0C','WALLET',13,'WALLET_DEBIT')"
        )
        assert connection.execute("SELECT COUNT(*) FROM cost_usd_fact WHERE request_record_id=901").fetchone()[0] == 2
        try:
            connection.execute("UPDATE cost_usd_fact SET usd_amount_picos=99 WHERE request_record_id=901")
        except sqlite3.IntegrityError:
            pass
        else:
            raise AssertionError("USD facts lost their immutability trigger")
        cases += 1
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.executescript(MARKER)
        billing_defaults_index = next(
            index
            for index, (_, folder) in enumerate(MIGRATIONS)
            if folder == "2026-09-21-100000_model_billing_profile_defaults"
        )
        sqlite_apply(connection, 0, billing_defaults_index)
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.executescript(
            """
            INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,deleted_at,created_at,updated_at)
            VALUES(10,1,11,'active',0,NULL,1,1),(20,1,21,'deleted',0,2,1,2);
            INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,default_image_tool_model_id,created_at)
            VALUES(11,10,1,1,'active','active',TRUE,TRUE,NULL,1),(21,20,1,1,'deleted','deleted',TRUE,TRUE,NULL,1);
            INSERT INTO model_version_capability(model_version_id,capability)
            VALUES(11,'CONVERSATION'),(11,'CONVERSATION_IMAGE_OUTPUT'),(11,'EMBEDDING'),(21,'RERANK');
            INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
            VALUES(30,10,'CONVERSATION',31,0,1,1);
            INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at)
            VALUES(31,30,10,1,'FREE',NULL,1);
            """
        )
        sqlite_apply(connection, billing_defaults_index, billing_defaults_index + 1)
        assert connection.execute(
            "SELECT p.billing_scene,v.billing_mode,v.rate_card_id "
            "FROM model_billing_profile p JOIN model_billing_profile_version v "
            "ON v.id=p.current_version_id WHERE p.model_id=10 ORDER BY p.billing_scene"
        ).fetchall() == [("CONVERSATION", "FREE", None), ("EMBEDDING", "FREE", None)]
        assert connection.execute(
            "SELECT COUNT(*) FROM model_billing_profile WHERE model_id=20"
        ).fetchone()[0] == 0
        cases += 1
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.executescript(MARKER)
        sqlite_apply(connection, 0)
        triggers = {
            row[0]
            for row in connection.execute(
                "SELECT name FROM sqlite_master WHERE type='trigger' "
                "AND tbl_name='request_channel_api_snapshot'"
            )
        }
        assert triggers == {
            "trg_request_channel_snapshot_matches_record",
            "trg_immutable_channel_snapshot_update",
            "trg_immutable_channel_snapshot_delete",
        }
        invalid_snapshot = (
            "INSERT INTO request_channel_api_snapshot("
            "request_record_id,provider_id,provider_version_id,channel_type,api_id,"
            "request_contract,rules_version,selection_reason,provider_credential_id,"
            "credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,"
            "actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes) "
            "VALUES(900,1,2,'OPENROUTER','chat_completions','CHAT_COMPLETIONS',5,"
            "'ONLY_LEGAL_API',3,'BEARER','sk','1234','POST','https://example.test/api/v1/chat/completions',0,48)"
        )
        try:
            connection.execute(invalid_snapshot)
            raise AssertionError("snapshot ownership trigger accepted an orphan")
        except sqlite3.IntegrityError as error:
            assert "does not match immutable request record" in str(error)
        connection.rollback()
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.execute("DROP TRIGGER trg_request_channel_snapshot_matches_record")
        connection.execute(invalid_snapshot)
        for statement in [
            "UPDATE request_channel_api_snapshot SET api_id='responses' WHERE request_record_id=900",
            "DELETE FROM request_channel_api_snapshot WHERE request_record_id=900",
        ]:
            try:
                connection.execute(statement)
                raise AssertionError("immutable snapshot trigger accepted a mutation")
            except sqlite3.IntegrityError as error:
                assert "request_channel_api_snapshot is immutable" in str(error)
        cases += 1
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=OFF")
        connection.executescript(MARKER)
        r105_index = next(index for index, (_, folder) in enumerate(MIGRATIONS)
                          if folder == "2026-09-23-110000_r105_r109_channels")
        sqlite_apply(connection, 0, r105_index)
        before_triggers = {
            row[0]: row[1]
            for row in connection.execute(
                "SELECT name,sql FROM sqlite_master WHERE type='trigger'"
            )
        }
        before_indexes = {
            row[0]: row[1]
            for row in connection.execute(
                "SELECT name,sql FROM sqlite_master WHERE type='index' AND sql IS NOT NULL"
            )
        }
        rebuilt = (
            "provider_version", "request_channel_api_snapshot",
            "request_diagnostic_context",
        )
        before_foreign_keys = {
            table: list(connection.execute(f"PRAGMA foreign_key_list({table})"))
            for table in rebuilt
        }
        before_unique_shapes = {
            table: sorted(
                tuple(row[2] for row in connection.execute(f"PRAGMA index_info({index[1]})"))
                for index in connection.execute(f"PRAGMA index_list({table})")
                if index[3] == "u"
            )
            for table in rebuilt
        }
        sqlite_apply(connection, r105_index, r105_index + 1)
        after_triggers = {
            row[0]: row[1]
            for row in connection.execute(
                "SELECT name,sql FROM sqlite_master WHERE type='trigger'"
            )
        }
        assert after_triggers == before_triggers, "retained trigger body changed"
        assert {
            row[0]: row[1]
            for row in connection.execute(
                "SELECT name,sql FROM sqlite_master WHERE type='index' AND sql IS NOT NULL"
            )
        } == before_indexes, "retained explicit index changed"
        for table in rebuilt:
            assert list(connection.execute(f"PRAGMA foreign_key_list({table})")) == before_foreign_keys[table]
            unique_shapes = sorted(
                tuple(row[2] for row in connection.execute(f"PRAGMA index_info({index[1]})"))
                for index in connection.execute(f"PRAGMA index_list({table})")
                if index[3] == "u"
            )
            assert unique_shapes == before_unique_shapes[table], f"{table}: unique key changed"
        assert not list(connection.execute("PRAGMA foreign_key_check"))
        cases += 1
    for versions in [
        [MIGRATIONS[1][0]],
        [MIGRATIONS[0][0], MIGRATIONS[2][0]],
        [MIGRATIONS[0][0], "99999999999999"],
    ]:
        assert classify(versions) is None
        cases += 1
    with sqlite3.connect(":memory:") as connection:
        connection.executescript(
            "CREATE TABLE unrelated_data(id INTEGER PRIMARY KEY, value TEXT);"
            "INSERT INTO unrelated_data VALUES(1, 'preserved');" + MARKER
        )
        sqlite_apply(connection, 0)
        assert connection.execute("SELECT value FROM unrelated_data").fetchone()[0] == "preserved"
        cases += 1
    assert not (
        ROOT
        / "crates/database/migrations/sqlite_r102"
        / MIGRATIONS[-1][1]
        / "down.sql"
    ).exists(), "the destructive R10.2 data transition must be irreversible"
    for _, folder in MIGRATIONS[2:]:
        assert not (
            ROOT / "crates/database/migrations/sqlite_r102" / folder / "down.sql"
        ).exists(), f"{folder} must follow the irreversible increment contract"
    cases += 1
    return cases


class Postgres:
    def __init__(self, url: str | None, container: str):
        options = ["-X", "-qAt", "-v", "ON_ERROR_STOP=1", "-v", "VERBOSITY=sqlstate"]
        self.env = os.environ.copy()
        if url:
            parsed = urllib.parse.urlsplit(url)
            assert parsed.scheme in ("postgres", "postgresql")
            assert parsed.hostname in ("localhost", "127.0.0.1", "::1")
            assert parsed.path in (
                "/cyder_schema_test",
                "/cyder_r102_schema",
                "/cyder_r105_r109_test",
                "/cyder_user_foundation_test",
                "/cyder_user_login_test",
                "/cyder_user_console_test",
            )
            assert not parsed.query and not parsed.fragment
            if shutil.which("psql"):
                self.command = [
                    "psql", *options, "-h", parsed.hostname,
                    "-p", str(parsed.port or 5432), "-U", parsed.username or "postgres",
                    "-d", parsed.path[1:],
                ]
                if parsed.password:
                    self.env["PGPASSWORD"] = urllib.parse.unquote(parsed.password)
            else:
                found = subprocess.run(
                    ["docker", "ps", "--filter", f"publish={parsed.port or 5432}", "--format", "{{.Names}}"],
                    text=True, capture_output=True, check=True,
                ).stdout.splitlines()
                assert len(found) == 1
                self.command = [
                    "docker", "exec", "-i", found[0], "psql", *options,
                    "-U", parsed.username or "postgres", "-d", parsed.path[1:],
                ]
        else:
            info = json.loads(
                subprocess.run(
                    ["docker", "inspect", container], text=True, capture_output=True, check=True
                ).stdout
            )[0]
            assert info["Config"]["Image"].startswith("postgres:17") and info["State"]["Running"]
            self.command = [
                "docker", "exec", "-i", container, "psql", *options,
                "-U", "postgres", "-d", "cyder_r102_schema",
            ]
        assert self.checked("SELECT current_setting('server_version_num')::int/10000;") == "17"

    def run(self, sql: str) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            self.command, input=sql, text=True, capture_output=True, env=self.env, timeout=60
        )

    def checked(self, sql: str) -> str:
        result = self.run(sql)
        assert result.returncode == 0, result.stderr[-1000:]
        return result.stdout.strip()

    def owned(self, sql: str, success: bool = True) -> str:
        schema = "r102_contract_" + uuid.uuid4().hex
        result = self.run(
            f"BEGIN;CREATE SCHEMA {schema};SET LOCAL search_path TO {schema};" + sql + "ROLLBACK;"
        )
        assert self.checked(f"SELECT count(*) FROM pg_namespace WHERE nspname='{schema}';") == "0"
        assert (result.returncode == 0) is success, result.stderr[-1000:]
        return result.stdout.strip()


def postgres_chain(start: int = 0, stop: int = len(MIGRATIONS)) -> str:
    chunks: list[str] = []
    for index in range(start, stop):
        version, _ = MIGRATIONS[index]
        chunks.extend(
            [migration_sql("postgres", index), f"INSERT INTO __diesel_schema_migrations(version) VALUES('{version}');"]
        )
    return "".join(chunks)


def run_postgres(url: str | None, container: str) -> int:
    validate_migration_files("postgres")
    pg = Postgres(url, container)
    cases = 0
    columns = (
        "SELECT table_name||'|'||column_name FROM information_schema.columns "
        "WHERE table_schema=current_schema() AND table_name<>'__diesel_schema_migrations' "
        "ORDER BY table_name,ordinal_position;"
    )
    for prefix in range(len(MIGRATIONS) + 1):
        sql = MARKER + postgres_chain(0, prefix) + postgres_chain(prefix)
        sql += "SELECT 'VERSION='||version FROM __diesel_schema_migrations ORDER BY version;" + columns
        lines = pg.owned(sql).splitlines()
        versions = [line.removeprefix("VERSION=") for line in lines if line.startswith("VERSION=")]
        assert versions == [version for version, _ in MIGRATIONS]
        rows = [tuple(line.split("|", 1)) for line in lines if "|" in line]
        check_layout(rows, "postgres")
        cases += 1
    for versions in [
        [MIGRATIONS[1][0]],
        [MIGRATIONS[0][0], MIGRATIONS[2][0]],
        [MIGRATIONS[0][0], "99999999999999"],
    ]:
        assert classify(versions) is None
        cases += 1
    output = pg.owned(
        "CREATE TABLE unrelated_data(id BIGINT PRIMARY KEY, value TEXT);"
        "INSERT INTO unrelated_data VALUES(1, 'preserved');"
        + MARKER
        + postgres_chain()
        + "SELECT value FROM unrelated_data;"
    )
    assert output == "preserved"
    cases += 1
    failed = pg.run(
        "BEGIN;CREATE SCHEMA r102_failure;SET LOCAL search_path TO r102_failure;"
        + MARKER
        + postgres_chain()
        + "SELECT * FROM deliberate_missing_relation;COMMIT;"
    )
    assert failed.returncode != 0
    assert pg.checked("SELECT count(*) FROM pg_namespace WHERE nspname='r102_failure';") == "0"
    cases += 1
    assert not (
        ROOT
        / "crates/database/migrations/postgres_r102"
        / MIGRATIONS[-1][1]
        / "down.sql"
    ).exists(), "the destructive R10.2 data transition must be irreversible"
    for _, folder in MIGRATIONS[2:]:
        assert not (
            ROOT / "crates/database/migrations/postgres_r102" / folder / "down.sql"
        ).exists(), f"{folder} must follow the irreversible increment contract"
    cases += 1
    return cases


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("sqlite", "postgres"), required=True)
    parser.add_argument("--postgres-url", default=os.environ.get("CYDER_TEST_POSTGRES_URL"))
    parser.add_argument("--postgres-container", default="cyder-r102-schema-pg")
    args = parser.parse_args()
    expected_layout()
    # Frozen Source16 is max26 and Current29 is max28; both use Diesel's
    # ordinary 32-column support, without the retired 64/128-column expansion.
    manifest = tomllib.loads((ROOT / "crates/database/Cargo.toml").read_text())
    assert not {"64-column-tables", "128-column-tables"}.intersection(
        manifest["dependencies"]["diesel"]["features"]
    )
    count = (
        run_sqlite()
        if args.backend == "sqlite"
        else run_postgres(args.postgres_url, args.postgres_container)
    )
    print(
        f"schema-contract backend={args.backend} chain=R10.1,R10.3,R10.2,rate-card-root-binding,R10.6-R10.8,R10.4-R10.7,billing-profile-defaults,request-channel-snapshot-invariants,diagnostic-settings,request-diagnostic-context,diagnostic-template-v2,R10.5-R10.9,periodic-pricing,home-usage-accounting,usd-amount-kind,statistics-rollups "
        f"tables=86 columns=893 max_columns=26 cases={count} status=passed"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
