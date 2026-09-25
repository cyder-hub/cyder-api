"""Destructive SQL contract for R10.2 model, Logical, and pricing graphs."""
from __future__ import annotations

import argparse
import sqlite3

import r102_schema_contract as schema


def graph(backend: str) -> str:
    false = "FALSE" if backend == "postgres" else "0"
    true = "TRUE" if backend == "postgres" else "1"
    digest = "decode(repeat('00',32),'hex')" if backend == "postgres" else "zeroblob(32)"
    return f"""
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(1,11,'p1','P1',0,1,1);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(11,1,1,'P1',{true},'QUEUE',1,'OPENAI',1,'{{}}');
INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at) VALUES(2,21,'p2','P2',0,1,1);
INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) VALUES(21,2,1,'P2',{true},'QUEUE',1,'OPENAI',1,'{{}}');

INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(101,1,1001,'chat',0,1,1);
INSERT INTO model_version VALUES(1001,101,1,1,'chat','chat-native',{true},{true},NULL,1);
INSERT INTO model_version_capability VALUES(1001,'CONVERSATION');
INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(102,1,1002,'image',0,1,1);
INSERT INTO model_version VALUES(1002,102,1,1,'image','image-native',{true},{false},NULL,1);
INSERT INTO model_version_capability VALUES(1002,'HOSTED_IMAGE_TOOL');
INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(201,2,2001,'foreign',0,1,1);
INSERT INTO model_version VALUES(2001,201,2,1,'foreign','foreign-native',{true},{true},NULL,1);
INSERT INTO model_version_capability VALUES(2001,'HOSTED_IMAGE_TOOL');

INSERT INTO logical_model(id,current_version_id,current_public_name,description,revision,created_at,updated_at) VALUES(301,3001,'logical',NULL,0,1,1);
INSERT INTO logical_model_version VALUES(3001,301,1,'logical',101,{true},'ALLOW_ONLY',1);

INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,current_version_id,revision,created_at,updated_at) VALUES(401,'image-gen','Image generation',NULL,'IMAGE_GENERATION','USD',4001,0,1,1);
INSERT INTO rate_card_version VALUES(4001,401,1,1,2,{digest},NULL,NULL,1);
INSERT INTO rate_price_profile VALUES(4101,4001,'STANDARD',NULL,NULL,NULL,NULL,NULL,NULL);
INSERT INTO rate_price_band VALUES(4201,4101,0,0);
INSERT INTO rate_price_item VALUES(4301,4201,0,'USAGE','IMAGE','OUTPUT','IMAGE','NOT_APPLICABLE','FINAL_IMAGE','COMPONENT','SPEC_TABLE',NULL,1,NULL,1,NULL);
INSERT INTO rate_image_spec_price VALUES(4301,0,'1024x1024',1024,1024,NULL,NULL,NULL,NULL,2000000000);

INSERT INTO rate_card(id,name_key,name,description,billing_scene,currency_code,current_version_id,revision,created_at,updated_at) VALUES(402,'conversation','Conversation',NULL,'CONVERSATION','USD',4002,0,1,1);
INSERT INTO rate_card_version VALUES(4002,402,1,1,2,{digest},NULL,NULL,1);

INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(501,101,'CONVERSATION',5001,0,1,1);
INSERT INTO model_billing_profile_version VALUES(5001,501,101,1,'METERED',402,1);
INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(502,102,'HOSTED_IMAGE_TOOL',5002,0,1,1);
INSERT INTO model_billing_profile_version VALUES(5002,502,102,1,'FREE',NULL,1);
"""


CASES = [
    ("same_provider_default", "INSERT INTO model_version VALUES(1003,101,1,2,'chat2','chat2',TRUE,TRUE,102,2);", True),
    ("foreign_provider_default", "INSERT INTO model_version VALUES(1003,101,1,2,'chat2','chat2',TRUE,TRUE,201,2);", False),
    ("immutable_model_version", "UPDATE model_version SET public_name='mutated' WHERE id=1001;", False),
    ("immutable_capability", "DELETE FROM model_version_capability WHERE model_version_id=1001;", False),
    ("follow_target_has_rows", "INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(302,3002,'follow',0,1,1);INSERT INTO logical_model_version VALUES(3002,302,1,'follow',101,TRUE,'FOLLOW_TARGET',1);INSERT INTO logical_model_version_capability VALUES(3002,'CONVERSATION');", False),
    ("allow_only_noncontained", "INSERT INTO logical_model_version_capability VALUES(3001,'IMAGE_EDIT');", True),
    ("duplicate_spec_key", "INSERT INTO rate_image_spec_price VALUES(4301,1,'1024x1024',1024,1024,NULL,NULL,NULL,NULL,3);", False),
    ("billing_scene_mismatch", "INSERT INTO model_billing_profile_version VALUES(5003,502,102,2,'METERED',401,2);", False),
    ("free_retained_card_rejected", "INSERT INTO model_billing_profile_version VALUES(5004,502,102,2,'FREE',401,2);", False),
]


# The physical column retains old values for immutable history. New policies
# support either binding state; strict wallet admission belongs to runtime.
CASES += [
    (f"accounting_{mode}_{binding}",
     f"INSERT INTO model_billing_profile_version VALUES(5003,501,101,2,'{mode}',{binding},2);", True)
    for mode in ("VALUATION_ONLY", "WALLET_ONLY", "COST_ONLY", "WALLET_AND_COST")
    for binding in ("NULL", "402")
]
CASES += [
    ("accounting_unknown", "INSERT INTO model_billing_profile_version VALUES(5003,501,101,2,'UNCLASSIFIED',402,2);", False),
    ("accounting_scene_mismatch", "INSERT INTO model_billing_profile_version VALUES(5003,501,101,2,'COST_ONLY',401,2);", False),
    ("accounting_immutable", "INSERT INTO model_billing_profile_version VALUES(5003,501,101,2,'COST_ONLY',402,2);UPDATE model_billing_profile_version SET billing_mode='WALLET_ONLY' WHERE id=5003;", False),
]


def periodic_graph(backend: str) -> str:
    digest = "decode(repeat('11',32),'hex')" if backend == "postgres" else "X'" + "11" * 32 + "'"
    return f"""
INSERT INTO pricing_schedule(id,name_key,name,current_version_id,revision,created_at,updated_at)
VALUES(1,'shared-one','Shared one',NULL,0,1,1),(2,'shared-two','Shared two',NULL,0,1,1);
INSERT INTO pricing_schedule_version(id,schedule_id,version_no,effective_from,timezone,canonical_sha256,created_at)
VALUES(101,1,1,10,'Asia/Shanghai',{digest},1),(201,2,1,10,'Asia/Shanghai',{digest},1);
INSERT INTO pricing_schedule_rule(schedule_version_id,rule_key,name,day_kind)
VALUES(101,'workday','Workday','MONDAY_TO_FRIDAY'),(201,'foreign','Foreign','EVERY_DAY');
INSERT INTO pricing_schedule_interval(schedule_version_id,rule_key,start_minute,end_minute)
VALUES(101,'workday',540,720),(101,'workday',840,1080),(201,'foreign',0,1440);
INSERT INTO pricing_schedule_include_date VALUES(101,'2026-09-23','workday');
INSERT INTO pricing_schedule_exclude_date VALUES(101,'2026-09-23');
UPDATE pricing_schedule SET current_version_id=101 WHERE id=1;
UPDATE pricing_schedule SET current_version_id=201 WHERE id=2;
INSERT INTO rate_card(id,name_key,name,billing_scene,currency_code,current_version_id,revision,created_at,updated_at)
VALUES(501,'periodic-one','Periodic one','CONVERSATION','USD',5011,0,1,1),
      (502,'periodic-two','Periodic two','CONVERSATION','USD',5021,0,1,1);
INSERT INTO rate_card_version(id,rate_card_id,version_no,effective_from,pricing_schema_version,canonical_sha256,created_at)
VALUES(5011,501,1,10,3,{digest},1),(5021,502,1,10,3,{digest},1);
INSERT INTO rate_price_profile(id,rate_card_version_id,profile_kind,timezone)
VALUES(50111,5011,'PERIODIC_DEFAULT',NULL),(50112,5011,'PERIODIC_ALTERNATE',NULL);
INSERT INTO rate_card_schedule_ref VALUES(5011,501,1);
"""


DRAFT_VERSION_102 = "INSERT INTO pricing_schedule_version(id,schedule_id,version_no,effective_from,timezone,canonical_sha256,created_at) VALUES(102,1,2,20,'Asia/Shanghai',{digest},11);"

PERIODIC_CASES = [
    ("invalid_interval", DRAFT_VERSION_102 + "INSERT INTO pricing_schedule_rule VALUES(102,'draft','Draft','EVERY_DAY');INSERT INTO pricing_schedule_interval VALUES(102,'draft',1320,360);", False),
    ("invalid_day_kind", DRAFT_VERSION_102 + "INSERT INTO pricing_schedule_rule VALUES(102,'bad','Bad','CUSTOM_WEEKDAYS');", False),
    ("duplicate_include_date", DRAFT_VERSION_102 + "INSERT INTO pricing_schedule_rule VALUES(102,'draft','Draft','EVERY_DAY');INSERT INTO pricing_schedule_include_date VALUES(102,'2026-09-23','draft');INSERT INTO pricing_schedule_include_date VALUES(102,'2026-09-23','draft');", False),
    ("cross_version_include_rule", DRAFT_VERSION_102 + "INSERT INTO pricing_schedule_include_date VALUES(102,'2026-09-24','foreign');", False),
    ("published_rule_update", "UPDATE pricing_schedule_rule SET name='changed' WHERE schedule_version_id=101;", False),
    ("published_rule_insert", "INSERT INTO pricing_schedule_rule VALUES(101,'late','Late','EVERY_DAY');", False),
    ("published_interval_delete", "DELETE FROM pricing_schedule_interval WHERE schedule_version_id=101 AND start_minute=540;", False),
    ("version_content_update", "UPDATE pricing_schedule_version SET timezone='UTC' WHERE id=101;", False),
    ("future_cancellation_fields", "UPDATE pricing_schedule_version SET cancelled_at=5,cancellation_reason='reschedule' WHERE id=101;", True),
    ("cancelled_version_cannot_change_again", "UPDATE pricing_schedule_version SET cancelled_at=5,cancellation_reason='reschedule' WHERE id=101;UPDATE pricing_schedule_version SET cancelled_at=6 WHERE id=101;", False),
    ("current_pointer_cross_root", "UPDATE pricing_schedule SET current_version_id=201 WHERE id=1;", False),
    ("v2_schedule_reference", "INSERT INTO rate_card_schedule_ref VALUES(4002,402,1);", False),
    ("wrong_rate_card_owner", "INSERT INTO rate_card_schedule_ref VALUES(5021,501,2);", False),
    ("v3_legacy_timezone", "INSERT INTO rate_price_profile(id,rate_card_version_id,profile_kind,timezone) VALUES(50211,5021,'PERIODIC_DEFAULT','UTC');", False),
    ("v3_legacy_window", "INSERT INTO rate_schedule_window VALUES(50111,0,'EVERY_DAY',NULL,0,1440);", False),
]


def periodic_case_sql(backend: str, statement: str) -> str:
    digest = "decode(repeat('11',32),'hex')" if backend == "postgres" else "X'" + "11" * 32 + "'"
    return statement.replace("{digest}", digest)


def run_sqlite() -> int:
    for name, statement, valid in CASES:
        with sqlite3.connect(":memory:") as connection:
            connection.execute("PRAGMA foreign_keys=ON")
            connection.executescript(schema.ddl("sqlite"))
            connection.executescript("BEGIN;" + graph("sqlite") + "COMMIT;")
            try:
                connection.executescript("BEGIN;" + statement + "COMMIT;")
            except sqlite3.IntegrityError:
                connection.rollback()
                assert not valid, f"{name}: valid case rejected"
            else:
                assert valid, f"{name}: invalid case accepted"
            assert not list(connection.execute("PRAGMA foreign_key_check")), name
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=ON")
        connection.executescript(schema.ddl("sqlite"))
        connection.executescript("BEGIN;" + graph("sqlite") + "COMMIT;")
        changed = connection.execute("UPDATE model SET revision=1,updated_at=2 WHERE id=101 AND revision=0").rowcount
        stale = connection.execute("UPDATE model SET revision=2,updated_at=3 WHERE id=101 AND revision=0").rowcount
        assert (changed, stale) == (1, 0), "CAS claim"
        try:
            connection.executescript("BEGIN;INSERT INTO model_version VALUES(1004,101,1,2,'next','next',TRUE,TRUE,NULL,2);INSERT INTO model_version_capability VALUES(1004,'CONVERSATION');INSERT INTO model_version_capability VALUES(1004,'CONVERSATION');COMMIT;")
        except sqlite3.IntegrityError:
            connection.rollback()
        assert connection.execute("SELECT count(*) FROM model_version WHERE id=1004").fetchone()[0] == 0, "partial graph committed"
    for name, statement, valid in PERIODIC_CASES:
        with sqlite3.connect(":memory:") as connection:
            connection.execute("PRAGMA foreign_keys=ON")
            connection.executescript(schema.ddl("sqlite"))
            connection.executescript("BEGIN;" + graph("sqlite") + periodic_graph("sqlite") + "COMMIT;")
            assert connection.execute("SELECT COUNT(*) FROM pricing_schedule_include_date i JOIN pricing_schedule_exclude_date e ON e.schedule_version_id=i.schedule_version_id AND e.date=i.date").fetchone()[0] == 1
            try:
                connection.executescript("BEGIN;" + periodic_case_sql("sqlite", statement) + "COMMIT;")
            except sqlite3.IntegrityError:
                connection.rollback()
                assert not valid, f"{name}: valid case rejected"
            else:
                assert valid, f"{name}: invalid case accepted"
            assert not list(connection.execute("PRAGMA foreign_key_check")), name
    return len(CASES) + len(PERIODIC_CASES) + 2


def run_postgres(url: str | None, container: str) -> int:
    pg = schema.Postgres(url, container)
    for name, statement, valid in CASES:
        try:
            pg.owned(schema.ddl("postgres") + graph("postgres") + statement + "SET CONSTRAINTS ALL IMMEDIATE;", valid)
        except AssertionError as error:
            raise AssertionError(f"{name}: {error}") from error
    cas = pg.owned(schema.ddl("postgres") + graph("postgres") + "WITH first AS (UPDATE model SET revision=1,updated_at=2 WHERE id=101 AND revision=0 RETURNING 1), second AS (UPDATE model SET revision=2,updated_at=3 WHERE id=101 AND revision=0 RETURNING 1) SELECT (SELECT count(*) FROM first)||':'||(SELECT count(*) FROM second);")
    assert cas == "1:0", "CAS claim"
    failed = pg.run("BEGIN;CREATE SCHEMA r102_catalog_failure;SET LOCAL search_path TO r102_catalog_failure;" + schema.ddl("postgres") + graph("postgres") + "INSERT INTO model_version VALUES(1004,101,1,2,'next','next',TRUE,TRUE,NULL,2);INSERT INTO model_version_capability VALUES(1004,'CONVERSATION');INSERT INTO model_version_capability VALUES(1004,'CONVERSATION');COMMIT;")
    assert failed.returncode != 0
    assert pg.checked("SELECT count(*) FROM pg_namespace WHERE nspname='r102_catalog_failure';") == "0"
    periodic_setup = schema.ddl("postgres") + graph("postgres") + periodic_graph("postgres")
    assert pg.owned(periodic_setup + "SELECT COUNT(*) FROM pricing_schedule_include_date i JOIN pricing_schedule_exclude_date e ON e.schedule_version_id=i.schedule_version_id AND e.date=i.date;") == "1"
    for name, statement, valid in PERIODIC_CASES:
        try:
            pg.owned(periodic_setup + periodic_case_sql("postgres", statement) + "SET CONSTRAINTS ALL IMMEDIATE;", valid)
        except AssertionError as error:
            raise AssertionError(f"{name}: {error}") from error
    return len(CASES) + len(PERIODIC_CASES) + 3


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--backend", choices=("sqlite", "postgres"), required=True)
    parser.add_argument("--postgres-url")
    parser.add_argument("--postgres-container", default="cyder-r102-schema-pg")
    args = parser.parse_args()
    count = run_sqlite() if args.backend == "sqlite" else run_postgres(args.postgres_url, args.postgres_container)
    print(f"r102-catalog-contract backend={args.backend} cases={count} status=passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
