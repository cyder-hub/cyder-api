"""R10.2 V17 terminal graph and exactly-once credit SQL contract."""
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
    return 9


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
    return 8


def main()->int:
    p=argparse.ArgumentParser(description=__doc__);p.add_argument('--backend',choices=('sqlite','postgres'),required=True);p.add_argument('--postgres-url');p.add_argument('--postgres-container',default='cyder-r102-schema-pg');a=p.parse_args()
    count=run_sqlite() if a.backend=='sqlite' else run_postgres(a.postgres_url,a.postgres_container)
    print(f"r102-terminal-contract backend={a.backend} cases={count} status=passed");return 0

if __name__=='__main__':raise SystemExit(main())
