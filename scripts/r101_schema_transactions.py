"""Retained native rollback/query gates, using only the dedicated R10.1 test graph.

These SQL sentinels are not canonical domain facts. Every failure gate first
proves that its setup reached the failing operation. PostgreSQL COMMIT-failure
gates use one psql session and one explicitly owned UUID schema, never public.
"""
from __future__ import annotations

import json
import re
import sqlite3
import uuid
from contextlib import closing

import r101_schema_contract as contract


QUOTA_QUERY = """SELECT api_key_id,window_kind,window_start,request_count,
known_token_lower_bound,token_usage_gap_count FROM api_key_quota_rollup
WHERE (window_kind='DAY' AND window_start=0) OR (window_kind='MONTH' AND window_start=0)
ORDER BY api_key_id,window_kind"""
METRICS_QUERY = """SELECT r.bucket_start_ms,r.scope_type,r.scope_id,r.request_count,u.usage_fact_count
FROM metric_request_rollup_minute r LEFT JOIN metric_usage_rollup_minute u
ON u.bucket_start_ms=r.bucket_start_ms AND u.scope_type=r.scope_type AND u.scope_id=r.scope_id
WHERE r.scope_type='GLOBAL' AND r.bucket_start_ms>=0 AND r.bucket_start_ms<120000
ORDER BY r.bucket_start_ms,r.scope_id"""
METRICS_ROW = "INSERT INTO metric_request_rollup_minute VALUES (0,'GLOBAL','global',NULL,NULL,NULL,1,1,0,0,0,0,0,0,1,1,1,1);"


def request_query() -> str:
    columns = list(contract.layout()["request_record"]["columns"])
    assert len(columns) == 31
    return "SELECT " + ",".join("r." + column for column in columns) + " FROM request_record r ORDER BY r.received_at DESC,r.record_id DESC LIMIT 51"


def query_cases() -> list[tuple]:
    return [
        ("request_list", "", request_query(), "idx_request_record_received_keyset"),
        ("quota_current_window", "INSERT INTO api_key_quota_rollup VALUES (61,'DAY',0,2,7,1),(61,'MONTH',0,3,11,1);", QUOTA_QUERY, "idx_api_key_quota_current_window"),
        ("metrics_left_join", METRICS_ROW, METRICS_QUERY, "idx_metric_request_scope_time"),
    ]


def empty_graph_assertion(tables: list[str], quota: bool = False) -> str:
    expressions = [f"(SELECT count(*) FROM {table} WHERE {'record_id' if table == 'request_record' else 'request_record_id'}=709)" for table in tables]
    if quota:
        expressions.append("(SELECT count(*) FROM api_key_quota_rollup WHERE api_key_id=61)")
    expressions.append("(SELECT revision FROM credit_balance_projection WHERE credit_account_id=501)")
    return "SELECT " + "||','||".join(f"CAST({expr} AS TEXT)" for expr in expressions)


def transaction_cases() -> list[dict]:
    cases = {case["name"]: case for case in contract.business_cases()}
    settled = cases["rated_same_currency_settlement_retains_fx_anchor"]["sql"]
    debit = """INSERT INTO credit_transaction VALUES (801,501,'COST_DEBIT',-7,NULL,709,NULL,31);
UPDATE credit_balance_projection SET revision=1,available_amount_picos=-7,consumed_amount_picos=7,updated_at=31 WHERE credit_account_id=501;"""
    artifact = "INSERT INTO request_artifact VALUES (709,'DOWNSTREAM_REQUEST','FAILED',NULL,'NOT_CREATED',31,NULL,4,'{}',{{BLOB32}});"
    # Complete current evidence/financial storage graph, without the retired
    # reported-cost table. Typed Writer/domain admission is tested separately.
    evidence = settled + debit + """
INSERT INTO request_diagnostic VALUES (709,2,'{}');
INSERT INTO usage_fact(request_record_id,schema_version,billability,completeness,finality,token_uncached_input_quantity,token_uncached_input_source,known_token_lower_bound) VALUES(709,1,1,0,1,7,1,7);
INSERT INTO cost_usd_fact VALUES(709,1,'COMPLETE','USD',7,22,{{BLOB32}},{{BLOB32_ALT}},NULL,NULL,NULL,NULL,1,1,NULL,NULL,NULL,7,'REALTIME',31);
INSERT INTO request_record_usd_initial VALUES(709,1,'{}',{{BLOB32}},31);
INSERT INTO api_key_quota_rollup VALUES(61,'DAY',0,1,7,0),(61,'MONTH',0,1,7,0);
""" + artifact
    financial_tables = ["request_record", "request_record_detail", "request_channel_api_snapshot", "cost_fact", "credit_settlement", "credit_transaction"]
    all_tables = financial_tables + ["request_diagnostic", "usage_fact", "cost_usd_fact", "request_record_usd_initial", "request_artifact"]
    return [
        dict(name="api_key_rotation_rollback", setup="""UPDATE api_key_credential SET api_key_hash=NULL,secret_ciphertext=NULL,secret_nonce=NULL,secret_format_version=NULL,secret_key_fingerprint=NULL,revoked_at=20 WHERE id=171;""",
             fail="INSERT INTO api_key_credential VALUES (172,61,'hash-c','ck-c','1003',NULL,NULL,NULL,NULL,20,NULL);",
             state="23505", assertion="SELECT count(*) FROM api_key_credential WHERE id=171 AND revoked_at IS NULL AND api_key_hash='hash-a'", expected="1"),
        dict(name="deferred_commit_connection_reuse", setup="INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,deleted_at,created_at,updated_at) VALUES(99,999,'deferred','Deferred',0,NULL,1,1);",
             fail="", state="23503", assertion="SELECT count(*) FROM provider WHERE id=99", expected="0", deferred=True),
        dict(name="quota_bigint_overflow_rollback", setup="UPDATE api_key SET description='overflow-marker' WHERE id=61; INSERT INTO api_key_quota_rollup VALUES(61,'DAY',0,9223372036854775807,0,0);",
             fail="UPDATE api_key_quota_rollup SET request_count=request_count+1 WHERE api_key_id=61 AND window_kind='DAY' AND window_start=0;",
             state="22003", assertion="SELECT CAST((SELECT count(*) FROM api_key WHERE id=61 AND description='overflow-marker') AS TEXT)||','||CAST((SELECT count(*) FROM api_key_quota_rollup WHERE api_key_id=61) AS TEXT)", expected="0,0"),
        dict(name="credit_settlement_graph_rollback", setup=settled + debit,
             fail="INSERT INTO credit_transaction VALUES(802,501,'COST_DEBIT',-6,NULL,709,NULL,31);",
             # Amount trigger can precede the per-request unique constraint.
             states=["23505", "P0001"], assertion=empty_graph_assertion(financial_tables), expected=",".join(["0"] * (len(financial_tables) + 1))),
        dict(name="evidence_whole_graph_rollback", setup=evidence, fail=artifact,
             state="23505", assertion=empty_graph_assertion(all_tables, quota=True), expected=",".join(["0"] * (len(all_tables) + 2))),
        dict(name="metrics_marker_rollup_overflow_rollback", setup="""INSERT INTO metric_ingested_request_record VALUES(701,40);
INSERT INTO metric_request_rollup_minute VALUES(0,'GLOBAL','global',NULL,NULL,NULL,9223372036854775807,9223372036854775807,0,0,0,0,0,0,0,0,40,40);""",
             fail="UPDATE metric_request_rollup_minute SET request_count=request_count+1,success_count=success_count+1;",
             state="22003", assertion="SELECT CAST((SELECT count(*) FROM metric_ingested_request_record) AS TEXT)||','||CAST((SELECT count(*) FROM metric_request_rollup_minute) AS TEXT)", expected="0,0"),
    ]


def sqlite_connection() -> sqlite3.Connection:
    connection = sqlite3.connect(":memory:")
    connection.executescript("PRAGMA foreign_keys=ON;" + contract.ddl("sqlite") + "BEGIN;"
                             + contract.render((contract.FIXTURE / "business_graph.sql").read_text(), "sqlite") + "COMMIT;")
    return connection


def run_sqlite() -> int:
    for case in transaction_cases():
        with closing(sqlite_connection()) as connection:
            # Setup errors must propagate: they are not the expected failure.
            connection.executescript("BEGIN;" + contract.render(case["setup"], "sqlite"))
            if not case.get("deferred"):
                assert not list(connection.execute("PRAGMA foreign_key_check")), case["name"]
            try:
                if case.get("deferred"):
                    connection.commit()
                else:
                    connection.execute(contract.render(case["fail"], "sqlite"))
            except sqlite3.IntegrityError as error:
                expected_codes = {
                    "api_key_rotation_rollback": {sqlite3.SQLITE_CONSTRAINT_PRIMARYKEY, sqlite3.SQLITE_CONSTRAINT_UNIQUE},
                    "deferred_commit_connection_reuse": {sqlite3.SQLITE_CONSTRAINT_FOREIGNKEY},
                    "quota_bigint_overflow_rollback": {sqlite3.SQLITE_CONSTRAINT_CHECK},
                    "credit_settlement_graph_rollback": {sqlite3.SQLITE_CONSTRAINT_TRIGGER, sqlite3.SQLITE_CONSTRAINT_UNIQUE},
                    "evidence_whole_graph_rollback": {sqlite3.SQLITE_CONSTRAINT_PRIMARYKEY, sqlite3.SQLITE_CONSTRAINT_UNIQUE},
                    "metrics_marker_rollup_overflow_rollback": {sqlite3.SQLITE_CONSTRAINT_CHECK},
                }
                assert error.sqlite_errorcode in expected_codes[case["name"]], f"{case['name']}: wrong SQLite failure: {error}"
                connection.rollback()
            else:
                raise AssertionError(f"{case['name']}: target failure did not occur")
            assert str(connection.execute(case["assertion"]).fetchone()[0]) == case["expected"], case["name"]
            assert connection.execute("SELECT 1").fetchone()[0] == 1, case["name"]
            assert not list(connection.execute("PRAGMA foreign_key_check")), case["name"]
    for name, setup, query, index in query_cases():
        with closing(sqlite_connection()) as connection:
            connection.executescript(setup)
            plan = "\n".join(row[3] for row in connection.execute("EXPLAIN QUERY PLAN " + query))
            assert index in plan, f"{name}: missing {index}: {plan}"
            rows = connection.execute(query).fetchall()
            if name == "request_list":
                assert len(rows) == 1 and len(rows[0]) == 31, name
            elif name == "quota_current_window":
                assert len(rows) == 2 and {row[1] for row in rows} == {"DAY", "MONTH"}, name
            else:
                assert len(rows) == 1 and len(rows[0]) == 5 and rows[0][3:] == (1, None), name
    return len(transaction_cases()) + len(query_cases())


def postgres_transaction(pg: contract.Postgres, case: dict) -> None:
    # COMMIT rejection must be exercised literally, then queried in the same
    # session. Its baseline must therefore precede the failed transaction.
    schema = "r101_transaction_" + uuid.uuid4().hex
    assert re.fullmatch(r"r101_transaction_[0-9a-f]{32}", schema)
    graph = contract.render((contract.FIXTURE / "business_graph.sql").read_text(), "postgres")
    setup = contract.render(case["setup"], "postgres")
    fail = contract.render(case["fail"], "postgres")
    immediate = "" if case.get("deferred") else "SET CONSTRAINTS ALL IMMEDIATE;"
    operation = "COMMIT;" if case.get("deferred") else fail
    sql = f"BEGIN;CREATE SCHEMA {schema};SET LOCAL search_path TO {schema};" + contract.ddl("postgres") + graph + "COMMIT;"
    sql += f"SET search_path TO {schema};BEGIN;" + setup + immediate + "SELECT 'SETUP_READY';\n"
    sql += "\\set ON_ERROR_STOP off\n" + operation + "\n\\echo FAILURE_STATE=:SQLSTATE\n"
    sql += "ROLLBACK;\n\\set ON_ERROR_STOP on\n" + case["assertion"] + ";SELECT 'SESSION_REUSED:'||1;"
    try:
        result = pg.run(sql)
        assert result.returncode == 0, f"{case['name']}: session aborted: {result.stderr[-500:]}"
        states = re.findall(r"ERROR:\s+(\w{5})\b", result.stderr)
        allowed = case.get("states", [case.get("state")])
        assert len(states) == 1 and states[0] in allowed, f"{case['name']}: wrong failure: {result.stderr[-500:]}"
        assert result.stdout.strip().splitlines() == ["SETUP_READY", "FAILURE_STATE=" + states[0], case["expected"], "SESSION_REUSED:1"], f"{case['name']}: {result.stdout}"
    finally:
        # Exact UUID-owned scratch namespace only, never an unresolved target.
        pg.checked(f"DROP SCHEMA IF EXISTS {schema} CASCADE;")
        assert pg.checked(f"SELECT count(*) FROM pg_catalog.pg_namespace WHERE nspname='{schema}';") == "0", "scratch transaction schema remained"


def run_postgres(url: str | None, container: str) -> int:
    pg = contract.Postgres(url, container)
    for case in transaction_cases():
        postgres_transaction(pg, case)
    graph = contract.render((contract.FIXTURE / "business_graph.sql").read_text(), "postgres")
    for name, setup, query, index in query_cases():
        output = pg.owned(contract.ddl("postgres") + graph + setup
                          + "SET CONSTRAINTS ALL IMMEDIATE;SET LOCAL enable_seqscan=off;EXPLAIN (FORMAT JSON,COSTS OFF) " + query
                          + ";SELECT row_to_json(q) FROM (" + query + ") q;")
        # EXPLAIN JSON spans multiple lines; split before the row JSON records.
        decoder = json.JSONDecoder()
        plan, offset = decoder.raw_decode(output)
        assert index in json.dumps(plan), f"{name}: missing index {index}"
        rows = [json.loads(line) for line in output[offset:].strip().splitlines()]
        if name == "request_list":
            assert len(rows) == 1 and len(rows[0]) == 31, name
        elif name == "quota_current_window":
            assert len(rows) == 2 and {row["window_kind"] for row in rows} == {"DAY", "MONTH"}, name
        else:
            assert len(rows) == 1 and len(rows[0]) == 5 and rows[0]["request_count"] == 1 and rows[0]["usage_fact_count"] is None, name
    return len(transaction_cases()) + len(query_cases())
