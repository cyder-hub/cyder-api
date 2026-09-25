"""Retained V17/V18 and current V19 terminal and credit SQL contracts."""
from __future__ import annotations

import argparse
import sqlite3

import r102_catalog_contract as catalog
import r102_schema_contract as schema


def auth_graph(backend: str) -> str:
    blob = "decode(repeat('00',32),'hex')" if backend == "postgres" else "zeroblob(32)"
    return f"""
INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(601,6001,'key',0,1,1);
INSERT INTO api_key_version VALUES(6001,601,1,'key',TRUE,NULL,'ALLOW',NULL,NULL,NULL,NULL,NULL,1);
INSERT INTO api_key_credential VALUES(6101,601,'hash','sk','last',NULL,NULL,NULL,NULL,1,NULL);
INSERT INTO credit_account VALUES(701,601,'CNY','OPEN',0,1,1,NULL);
INSERT INTO credit_balance_projection VALUES(701,0,100000,0,0,1);
INSERT INTO provider_credential VALUES(31,1,NULL,'pk','last',decode(repeat('00',8),'hex'),decode(repeat('00',24),'hex'),1,'fp','hmac',TRUE,NULL,1,1,'API_KEY');
""" if backend == "postgres" else f"""
INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(601,6001,'key',0,1,1);
INSERT INTO api_key_version VALUES(6001,601,1,'key',1,NULL,'ALLOW',NULL,NULL,NULL,NULL,NULL,1);
INSERT INTO api_key_credential VALUES(6101,601,'hash','sk','last',NULL,NULL,NULL,NULL,1,NULL);
INSERT INTO credit_account VALUES(701,601,'CNY','OPEN',0,1,1,NULL);
INSERT INTO credit_balance_projection VALUES(701,0,100000,0,0,1);
INSERT INTO provider_credential VALUES(31,1,NULL,'pk','last',zeroblob(8),zeroblob(24),1,'fp','hmac',1,NULL,1,1,'API_KEY');
"""


def request_graph(backend: str, record_id: int, request_id: str, digest_byte: str, amount: int, unknown: int = 0) -> str:
    blob = f"decode(repeat('{digest_byte}',32),'hex')" if backend == "postgres" else f"X'{digest_byte * 32}'"
    status = "'PARTIALLY_SETTLED'" if unknown else "'SETTLED'"
    return f"""
INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES({record_id},'{request_id}',601,6001,6101,'CONVERSATION','RESPONSES','chat','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',10,20,10,17,{blob},{blob});
INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode) VALUES({record_id},'RESPONSES_CREATE','SUCCEEDED','NON_STREAMING');
INSERT INTO request_channel_api_snapshot(request_record_id,provider_id,provider_version_id,channel_type,api_id,request_contract,rules_version,selection_reason,provider_credential_id,credential_form,credential_key_prefix,credential_key_last4,actual_upstream_method,actual_upstream_url,actual_upstream_url_truncated,actual_upstream_url_original_bytes)
VALUES({record_id},1,11,'OPENAI','responses','RESPONSES',3,'CONTRACT_MATCH',31,'API_KEY','pk','last','POST','https://example.invalid/v1/responses',FALSE,36);
INSERT INTO request_execution_component VALUES({record_id},0,'PRIMARY','CONVERSATION',1,11,101,1001,'chat','chat-native',501,5001,'RESPONSES_CONVERSATION','FINAL');
INSERT INTO request_execution_component VALUES({record_id},1,'HOSTED_IMAGE_TOOL','HOSTED_IMAGE_TOOL',1,11,102,1002,'image','image-native',502,5002,'HOSTED_IMAGE_TOOL','FINAL');
INSERT INTO request_usage_fact VALUES({record_id},2,'APPLICABLE','COMPLETE','FINAL',1,10,'RESPONSES_CONVERSATION',20);
INSERT INTO request_usage_quantity VALUES({record_id},0,0,'TOKEN','INPUT','TEXT','UNCACHED','STANDARD','COMPONENT','CHARGEABLE','KNOWN',10,'PROVIDER_REPORTED',NULL);
INSERT INTO request_image_result VALUES({record_id},1,0,'native:img-1','FINAL','PROVIDER_RESPONSE','TERMINAL',0,TRUE,{blob});
INSERT INTO request_image_spec VALUES({record_id},1,0,1024,'PROVIDER_REPORTED',1024,'PROVIDER_REPORTED',NULL,NULL,NULL,'openai','high','PROVIDER_REPORTED');
INSERT INTO cost_fact VALUES({record_id},4,'RATED',10,{blob},{blob},20);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile,adjustment_factor_ppm)
VALUES({record_id},0,'RATED','METERED','CONVERSATION','CNY',{amount},{amount},402,4002,'STANDARD',1000000);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,known_subtotal_picos,adjusted_subtotal_picos)
VALUES({record_id},1,'FREE','FREE','HOSTED_IMAGE_TOOL',0,0);
INSERT INTO cost_line VALUES({record_id},0,0,'USAGE','TOKEN','INPUT','TEXT','UNCACHED','STANDARD','COMPONENT',10,1,{amount//10},{amount},'FLAT',NULL);
INSERT INTO credit_settlement VALUES({record_id},2,601,701,{status},'CNY',{amount},{'TRUE' if unknown else 'FALSE'},NULL,20);
INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_kind,account_currency_code,converted_amount_picos)
VALUES({record_id},0,'CNY',{amount},'IDENTITY','CNY',{amount});
INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at) VALUES({record_id}+9000,701,'COST_DEBIT',-{amount},{record_id},20);
UPDATE credit_balance_projection SET revision=revision+1,available_amount_picos=available_amount_picos-{amount},consumed_amount_picos=consumed_amount_picos+{amount},unknown_exposure_count=unknown_exposure_count+{unknown},updated_at=20 WHERE credit_account_id=701;
"""


def periodic_request_graph(backend: str, include_ref: bool = False) -> str:
    digest = "decode(repeat('11',32),'hex')" if backend == "postgres" else "X'" + "11" * 32 + "'"
    request_digest = "decode(repeat('33',32),'hex')" if backend == "postgres" else "X'" + "33" * 32 + "'"
    matched = "TRUE" if backend == "postgres" else "1"
    ref = f"INSERT INTO cost_component_schedule_ref VALUES(901,0,501,5011,1,101,{digest},{matched});" if include_ref else ""
    return f"""
INSERT INTO model_billing_profile_version VALUES(5003,501,101,2,'METERED',501,2);
UPDATE model_billing_profile SET current_version_id=5003,revision=1,updated_at=2 WHERE id=501;
INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
VALUES(901,'req-periodic-901',601,6001,6101,'CONVERSATION','RESPONSES','chat','PHYSICAL','BASE','SUCCESS','DOWNSTREAM_DELIVERY','body_started',10,20,10,18,{request_digest},{request_digest});
INSERT INTO request_record_detail(request_record_id,downstream_route_id,upstream_outcome,actual_response_mode)
VALUES(901,'RESPONSES_CREATE','SUCCEEDED','NON_STREAMING');
INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
VALUES(901,0,'PRIMARY','CONVERSATION',1,11,101,1001,'chat','chat-native',501,5003,'RESPONSES_CONVERSATION','FINAL');
INSERT INTO request_usage_fact VALUES(901,2,'APPLICABLE','COMPLETE','FINAL',1,0,'RESPONSES_CONVERSATION',20);
INSERT INTO cost_fact VALUES(901,5,'RATED',10,{request_digest},{request_digest},20);
INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos,rate_card_id,rate_card_version_id,price_profile,adjustment_factor_ppm)
VALUES(901,0,'RATED','METERED','CONVERSATION','CNY',60,60,501,5011,'PERIODIC_ALTERNATE',1000000);
INSERT INTO cost_line VALUES(901,0,0,'REQUEST_COUNT',NULL,NULL,NULL,NULL,NULL,NULL,1,1,60,60,'FLAT',NULL);
{ref}
INSERT INTO credit_settlement VALUES(901,2,601,701,'SETTLED','CNY',60,FALSE,NULL,20);
INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,fx_kind,account_currency_code,converted_amount_picos)
VALUES(901,0,'CNY',60,'IDENTITY','CNY',60);
INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
VALUES(9901,701,'COST_DEBIT',-60,901,20);
UPDATE credit_balance_projection SET revision=revision+1,available_amount_picos=available_amount_picos-60,consumed_amount_picos=consumed_amount_picos+60,updated_at=20 WHERE credit_account_id=701;
"""


def periodic_ref_case(backend: str, *, schedule_id: int = 1, version_id: int = 101,
                      card_id: int = 501, card_version_id: int = 5011,
                      digest_byte: str = "11", record_id: int = 901) -> str:
    digest = f"decode(repeat('{digest_byte}',32),'hex')" if backend == "postgres" else f"X'{digest_byte * 32}'"
    matched = "TRUE" if backend == "postgres" else "1"
    return f"INSERT INTO cost_component_schedule_ref VALUES({record_id},0,{card_id},{card_version_id},{schedule_id},{version_id},{digest},{matched});"


def periodic_terminal_cases(backend: str) -> list[tuple[str, str, bool]]:
    return [
        ("wrong_schedule_root", periodic_ref_case(backend, schedule_id=2, version_id=201), False),
        ("wrong_schedule_version", periodic_ref_case(backend, version_id=201), False),
        ("wrong_schedule_digest", periodic_ref_case(backend, digest_byte="22"), False),
        ("wrong_cost_card_identity", periodic_ref_case(backend, card_id=502, card_version_id=5021), False),
        ("v2_card_cannot_have_schedule_ref", periodic_ref_case(backend, card_id=402, card_version_id=4002), False),
        ("cost_fact_schema_must_match_evidence", "INSERT INTO cost_fact VALUES(901,4,'RATED',10," + ("decode(repeat('44',32),'hex')" if backend == "postgres" else "X'" + "44" * 32 + "'") + "," + ("decode(repeat('44',32),'hex')" if backend == "postgres" else "X'" + "44" * 32 + "'") + ",20);", False),
        ("duplicate_schedule_ref", periodic_ref_case(backend), True),
        ("immutable_schedule_ref_update", "UPDATE cost_component_schedule_ref SET matched=FALSE WHERE request_record_id=901;", True),
        ("immutable_schedule_ref_delete", "DELETE FROM cost_component_schedule_ref WHERE request_record_id=901;", True),
    ]


def periodic_setup(backend: str, include_ref: bool = False) -> str:
    return schema.ddl(backend) + catalog.graph(backend) + catalog.periodic_graph(backend) + auth_graph(backend) + periodic_request_graph(backend, include_ref)


def accounting_request_graph(backend: str, mode: str, *, wallet: bool | None = None) -> str:
    sql = periodic_request_graph(backend, True)
    sql = sql.replace("'METERED'", f"'{mode}'").replace(",10,18,", ",10,19,")
    sql = sql.replace("INSERT INTO cost_fact VALUES(901,5,", "INSERT INTO cost_fact VALUES(901,6,")
    sql = sql.replace("INSERT INTO credit_settlement VALUES(901,2,", "INSERT INTO credit_settlement VALUES(901,3,")
    if wallet is None:
        wallet = mode in ("WALLET_ONLY", "WALLET_AND_COST")
    return sql if wallet else sql[:sql.index("INSERT INTO credit_settlement")]


def accounting_terminal_cases(backend: str) -> list[tuple[str, str, bool]]:
    cases = [(mode, accounting_request_graph(backend, mode), True)
             for mode in ("VALUATION_ONLY", "WALLET_ONLY", "COST_ONLY", "WALLET_AND_COST")]
    non_wallet = accounting_request_graph(backend, "COST_ONLY")
    wallet = accounting_request_graph(backend, "WALLET_ONLY")
    cases += [
        ("policy_mismatch", non_wallet.replace("'RATED','COST_ONLY'", "'RATED','VALUATION_ONLY'"), False),
        ("evidence_cost_version_mismatch", non_wallet.replace(",10,19,", ",10,18,"), False),
        ("settlement_version_mismatch", wallet.replace("credit_settlement VALUES(901,3,", "credit_settlement VALUES(901,2,"), False),
        ("non_wallet_debit", accounting_request_graph(backend, "COST_ONLY", wallet=True), False),
        ("immutable_v19_request", non_wallet + "UPDATE request_record SET received_at=9 WHERE record_id=901;", False),
        ("immutable_v6_cost", non_wallet + "DELETE FROM cost_fact WHERE request_record_id=901;", False),
        ("immutable_v3_settlement", wallet + "UPDATE credit_settlement SET converted_amount_picos=61 WHERE request_record_id=901;", False),
    ]
    return cases


def accounting_setup(backend: str) -> str:
    # Give this synthetic SQL fixture a consistent source/account currency;
    # real canonical/rating/receipt behavior is tested by accounting_terminal.
    return (schema.ddl(backend) + catalog.graph(backend).replace("'USD'", "'CNY'")
            + catalog.periodic_graph(backend).replace("'USD'", "'CNY'") + auth_graph(backend))


def run_sqlite() -> int:
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=ON")
        connection.executescript(schema.ddl("sqlite"))
        connection.executescript("BEGIN;" + catalog.graph("sqlite") + auth_graph("sqlite") + "COMMIT;")
        connection.executescript("BEGIN;" + request_graph("sqlite",801,"req-801","01",100,1) + "COMMIT;")
        assert connection.execute("SELECT available_amount_picos,consumed_amount_picos,unknown_exposure_count FROM credit_balance_projection").fetchone() == (99900,100,1)
        before = connection.total_changes
        existing = connection.execute("SELECT canonical_request_sha256 FROM request_record WHERE request_id='req-801'").fetchone()[0]
        assert existing == bytes.fromhex("01" * 32)
        assert connection.total_changes == before, "idempotent read changed target"
        for stage, marker in enumerate(("request_record_detail", "request_usage_fact", "cost_fact", "credit_settlement"), 1):
            sql = request_graph("sqlite", 810+stage, f"req-fail-{stage}", f"{stage+1:02x}", 10)
            sql = sql[:sql.index(f"INSERT INTO {marker}")] + "INSERT INTO deliberate_missing_relation VALUES(1);"
            try:
                connection.executescript("BEGIN;" + sql + "COMMIT;")
            except sqlite3.DatabaseError:
                connection.rollback()
            assert connection.execute("SELECT count(*) FROM request_record WHERE record_id=?",(810+stage,)).fetchone()[0] == 0
        connection.executescript("BEGIN;" + request_graph("sqlite",802,"req-802","06",200) + "COMMIT;")
        assert connection.execute("SELECT available_amount_picos,consumed_amount_picos,unknown_exposure_count FROM credit_balance_projection").fetchone() == (99700,300,1)
        try:
            connection.execute("INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at) VALUES(99999,701,'COST_DEBIT',-1,801,21)")
        except sqlite3.IntegrityError:
            pass
        else:
            raise AssertionError("duplicate debit accepted")
        assert not list(connection.execute("PRAGMA foreign_key_check"))
    with sqlite3.connect(":memory:") as connection:
        connection.execute("PRAGMA foreign_keys=ON")
        connection.executescript("BEGIN;" + periodic_setup("sqlite") + periodic_ref_case("sqlite") + "COMMIT;")
        assert connection.execute("SELECT available_amount_picos,consumed_amount_picos FROM credit_balance_projection").fetchone() == (99940,60)
        assert connection.execute("SELECT COUNT(*) FROM cost_component_schedule_ref WHERE request_record_id=901 AND matched=1").fetchone()[0] == 1
        assert not list(connection.execute("PRAGMA foreign_key_check"))
    cases = periodic_terminal_cases("sqlite")
    for name, statement, include_ref in cases:
        with sqlite3.connect(":memory:") as connection:
            connection.execute("PRAGMA foreign_keys=ON")
            connection.executescript("BEGIN;" + periodic_setup("sqlite", include_ref) + "COMMIT;")
            try:
                connection.executescript("BEGIN;" + statement + "COMMIT;")
            except sqlite3.IntegrityError:
                connection.rollback()
            else:
                raise AssertionError(f"{name}: invalid schedule fact accepted")
            assert not list(connection.execute("PRAGMA foreign_key_check")), name
    accounting_cases = accounting_terminal_cases("sqlite")
    for name, statement, valid in accounting_cases:
        with sqlite3.connect(":memory:") as connection:
            connection.execute("PRAGMA foreign_keys=ON")
            connection.executescript("BEGIN;" + accounting_setup("sqlite") + "COMMIT;")
            try:
                connection.executescript("BEGIN;" + statement + "COMMIT;")
            except sqlite3.IntegrityError:
                connection.rollback()
                assert not valid, f"{name}: valid V19 graph rejected"
            else:
                assert valid, f"{name}: invalid V19 graph accepted"
                expected_debit = 60 if name in ("WALLET_ONLY", "WALLET_AND_COST") else 0
                assert connection.execute("SELECT consumed_amount_picos FROM credit_balance_projection").fetchone()[0] == expected_debit
                assert connection.execute("SELECT COUNT(*) FROM cost_component_schedule_ref").fetchone()[0] == 1
            assert not list(connection.execute("PRAGMA foreign_key_check")), name
    return 10 + len(cases) + len(accounting_cases)


def run_postgres(url: str | None, container: str) -> int:
    pg=schema.Postgres(url,container)
    setup=schema.ddl("postgres")+catalog.graph("postgres")+auth_graph("postgres")
    result=pg.owned(setup+request_graph("postgres",801,"req-801","01",100,1)+"SELECT available_amount_picos||':'||consumed_amount_picos||':'||unknown_exposure_count FROM credit_balance_projection;")
    assert result=="99900:100:1"
    for stage,marker in enumerate(("request_record_detail","request_usage_fact","cost_fact","credit_settlement"),1):
        sql=request_graph("postgres",810+stage,f"req-fail-{stage}",f"{stage+1:02x}",10)
        sql=sql[:sql.index(f"INSERT INTO {marker}")]+"INSERT INTO deliberate_missing_relation VALUES(1);"
        pg.owned(setup+sql,False)
    result=pg.owned(setup+request_graph("postgres",801,"req-801","01",100,1)+request_graph("postgres",802,"req-802","06",200)+"SELECT available_amount_picos||':'||consumed_amount_picos||':'||unknown_exposure_count FROM credit_balance_projection;")
    assert result=="99700:300:1"
    pg.owned(setup+request_graph("postgres",801,"req-801","01",100,1)+"INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at) VALUES(99999,701,'COST_DEBIT',-1,801,21);",False)
    result = pg.owned(periodic_setup("postgres") + periodic_ref_case("postgres") + "SELECT available_amount_picos||':'||consumed_amount_picos||':'||(SELECT COUNT(*) FROM cost_component_schedule_ref WHERE request_record_id=901 AND matched) FROM credit_balance_projection;")
    assert result == "99940:60:1"
    cases = periodic_terminal_cases("postgres")
    for name, statement, include_ref in cases:
        try:
            pg.owned(periodic_setup("postgres", include_ref) + statement + "SET CONSTRAINTS ALL IMMEDIATE;", False)
        except AssertionError as error:
            raise AssertionError(f"{name}: {error}") from error
    accounting_cases = accounting_terminal_cases("postgres")
    for name, statement, valid in accounting_cases:
        try:
            result = pg.owned(accounting_setup("postgres") + statement + "SET CONSTRAINTS ALL IMMEDIATE;SELECT consumed_amount_picos||':'||(SELECT COUNT(*) FROM cost_component_schedule_ref) FROM credit_balance_projection;", valid)
            if valid:
                expected_debit = 60 if name in ("WALLET_ONLY", "WALLET_AND_COST") else 0
                assert result == f"{expected_debit}:1", name
        except AssertionError as error:
            raise AssertionError(f"{name}: {error}") from error
    return 9 + len(cases) + len(accounting_cases)


def main()->int:
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--backend',choices=('sqlite','postgres'),required=True);p.add_argument('--postgres-url');p.add_argument('--postgres-container',default='cyder-r102-schema-pg');a=p.parse_args()
    count=run_sqlite() if a.backend=='sqlite' else run_postgres(a.postgres_url,a.postgres_container)
    print(f"r102-terminal-contract backend={a.backend} cases={count} status=passed");return 0

if __name__=='__main__':raise SystemExit(main())
