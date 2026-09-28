// Ignored, isolated statistics load acceptance. This is intentionally absent
// from the ordinary unit-test path because its default fixture has 1M rows.

use std::time::Instant;

use chrono::{Datelike, TimeZone};
use cyder_database::{
    TestDatabase,
    statistics::{StatisticsBucketRange, StatisticsRepository},
};
use cyder_domain::statistics::{MoneyMetric, StatisticsFilters};
use diesel::{Connection, PgConnection, QueryableByName, RunQueryDsl, sql_types::Text};

const HISTORY_REQUESTS: i64 = 1_000_000;
const DAY_MS: i64 = 86_400_000;
const FIVE_MINUTE_MS: i64 = 300_000;
const RECORD_BASE: i64 = 200_000;

#[derive(Clone, Copy)]
pub(crate) enum Backend {
    Sqlite,
    Postgres,
}

#[derive(QueryableByName)]
struct PgPlanRow {
    #[diesel(sql_type = Text, column_name = "QUERY PLAN")]
    plan: String,
}

fn print_trend_query_plans(database: &TestDatabase, backend: Backend, start_ms: i64, end_ms: i64) {
    for table in [
        "statistics_request_minute",
        "statistics_usage_minute",
        "statistics_money_minute",
        "statistics_request_day",
        "statistics_usage_day",
        "statistics_money_day",
    ] {
        let query = format!(
            "WITH segments(bucket_index,start_ms,end_ms) AS (VALUES (0,{start_ms},{end_ms})) \
             SELECT s.bucket_index,COUNT(*) FROM segments s JOIN {table} r \
             ON r.bucket_start_ms>=s.start_ms AND r.bucket_start_ms<s.end_ms \
             WHERE r.scope_type='GLOBAL' AND r.scope_id=0 \
             AND r.bucket_start_ms>={start_ms} AND r.bucket_start_ms<{end_ms} \
             GROUP BY s.bucket_index"
        );
        let plan = match backend {
            Backend::Sqlite => database.sqlite_query_plan(&query),
            Backend::Postgres => {
                let mut connection = PgConnection::establish(database.database_url()).unwrap();
                diesel::sql_query(format!("EXPLAIN {query}"))
                    .load::<PgPlanRow>(&mut connection)
                    .unwrap()
                    .into_iter()
                    .map(|row| row.plan)
                    .collect()
            }
        };
        println!(
            "{{\"backend\":\"{}\",\"plan_table\":\"{table}\",\"plan\":{}}}",
            match backend {
                Backend::Sqlite => "sqlite",
                Backend::Postgres => "postgres17",
            },
            serde_json::to_string(&plan).unwrap()
        );
    }
}

fn print_quota_query_plan(database: &TestDatabase, backend: Backend, start_ms: i64, end_ms: i64) {
    for (name, predicate, index) in [
        (
            "api_key_quota",
            "r.api_key_id=8000 AND ",
            "idx_request_record_api_key_completed_at",
        ),
        (
            "api_key_quota_global",
            "",
            "idx_request_record_completed_at_api_key",
        ),
    ] {
        let query = format!(
            "SELECT r.api_key_id,COUNT(*) FROM request_record r JOIN request_usage_fact u ON u.request_record_id=r.record_id WHERE {predicate}r.received_at+r.total_duration_ms>={start_ms} AND r.received_at+r.total_duration_ms<{end_ms} GROUP BY r.api_key_id"
        );
        let plan = match backend {
            Backend::Sqlite => database.sqlite_query_plan(&query),
            Backend::Postgres => {
                let mut connection = PgConnection::establish(database.database_url()).unwrap();
                diesel::sql_query(format!("EXPLAIN {query}"))
                    .load::<PgPlanRow>(&mut connection)
                    .unwrap()
                    .into_iter()
                    .map(|row| row.plan)
                    .collect()
            }
        };
        println!(
            "{{\"backend\":\"{}\",\"plan_table\":\"{name}\",\"plan\":{}}}",
            match backend {
                Backend::Sqlite => "sqlite",
                Backend::Postgres => "postgres17",
            },
            serde_json::to_string(&plan).unwrap()
        );
        if std::env::var("CYDER_STATISTICS_PERF_COUNT").is_err() {
            assert!(
                plan.iter().any(|step| step.contains(index)),
                "quota query {name} must use its completed-at range index at one million rows"
            );
        }
    }
}

fn peak_resident_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("VmHWM:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

impl Backend {
    fn binary(self, text: &str) -> String {
        match self {
            Self::Sqlite => format!("CAST({text} AS BLOB)"),
            Self::Postgres => format!("convert_to({text},'UTF8')"),
        }
    }

    fn numbers(self, first: i64, last: i64) -> String {
        match self {
            Self::Sqlite => format!(
                "WITH RECURSIVE seq(n) AS (SELECT {first} UNION ALL SELECT n+1 FROM seq WHERE n<{last})"
            ),
            Self::Postgres => format!("WITH seq(n) AS (SELECT generate_series({first},{last}))"),
        }
    }
}

fn policy(number: &str) -> String {
    format!(
        "CASE (({number}-1)/50)%6 WHEN 0 THEN 'FREE' WHEN 1 THEN 'METERED' WHEN 2 THEN 'VALUATION_ONLY' WHEN 3 THEN 'WALLET_ONLY' WHEN 4 THEN 'COST_ONLY' ELSE 'WALLET_AND_COST' END"
    )
}

fn policy_signature(number: &str) -> String {
    format!(
        "CASE (({number}-1)/50)%6 WHEN 0 THEN 1 WHEN 1 THEN 2 WHEN 2 THEN 4 WHEN 3 THEN 8 WHEN 4 THEN 16 ELSE 32 END"
    )
}

async fn seed_resources(database: &TestDatabase, backend: Backend) {
    let providers = backend.numbers(0, 19);
    let models = backend.numbers(0, 99);
    let keys = backend.numbers(0, 99);
    let binary_one = backend.binary("'1'");
    let statement = format!(
        r#"
        BEGIN;
        {providers} INSERT INTO provider(id,current_version_id,provider_key,current_name,revision,created_at,updated_at)
            SELECT 1000+n,2000+n,'perf-provider-'||CAST(n AS TEXT),'Perf Provider '||CAST(n AS TEXT),0,1,1 FROM seq;
        {providers} INSERT INTO provider_version(id,provider_id,version_no,name,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json)
            SELECT 2000+n,1000+n,1,'Perf Provider '||CAST(n AS TEXT),TRUE,'QUEUE',1,'OPENAI',1,'{{}}' FROM seq;
        {providers} INSERT INTO provider_credential(id,provider_id,key_prefix,key_last4,secret_ciphertext,secret_nonce,secret_format_version,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,credential_form)
            SELECT 3000+n,1000+n,'perf','0000',{binary_one},{binary_one},1,'perf-fingerprint','perf-hmac',TRUE,1,1,'API_KEY' FROM seq;
        {models} INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at)
            SELECT 4000+n,1000+(n%20),5000+n,'Perf Model '||CAST(n AS TEXT),0,1,1 FROM seq;
        {models} INSERT INTO model_version(id,model_id,provider_id,version_no,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at)
            SELECT 5000+n,4000+n,1000+(n%20),1,'Perf Model '||CAST(n AS TEXT),'perf-upstream-'||CAST(n AS TEXT),TRUE,TRUE,1 FROM seq;
        {models} INSERT INTO model_version_capability(model_version_id,capability)
            SELECT 5000+n,'CONVERSATION' FROM seq;
        {models} INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at)
            SELECT 6000+n,4000+n,'CONVERSATION',7000+n,0,1,1 FROM seq;
        {models} INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,created_at)
            SELECT 7000+n,6000+n,4000+n,1,
                CASE n%4 WHEN 0 THEN 'VALUATION_ONLY' WHEN 1 THEN 'WALLET_ONLY' WHEN 2 THEN 'COST_ONLY' ELSE 'WALLET_AND_COST' END,1 FROM seq;
        {keys} INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at)
            SELECT 8000+n,9000+n,'Perf Key '||CAST(n AS TEXT),0,1,1 FROM seq;
        {keys} INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at)
            SELECT 9000+n,8000+n,1,'Perf Key '||CAST(n AS TEXT),TRUE,'ALLOW',1 FROM seq;
        {keys} INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at)
            SELECT 10000+n,8000+n,'perfhash-'||CAST(n AS TEXT),'perf','0000',1 FROM seq;
        COMMIT;
    "#
    );
    database.execute_batch(statement).await.unwrap();
}

async fn seed_requests(database: &TestDatabase, backend: Backend, count: i64, history_start: i64) {
    let span_per_request = 90 * DAY_MS / count;
    for first in (1..=count).step_by(50_000) {
        let last = (first + 49_999).min(count);
        let numbers = backend.numbers(first, last);
        let digest = backend.binary("CAST(n AS TEXT)");
        let canonical = backend.binary("'c'||CAST(n AS TEXT)");
        let request_id = "'10000000-0000-4000-8000-'||substr('000000000000'||CAST(n AS TEXT),length('000000000000'||CAST(n AS TEXT))-11,12)";
        let key = "((n-1)/100)%100";
        let model = "((n-1)/10)%100";
        let policy = policy("n");
        let statement = format!(
            r#"
            BEGIN;
            {numbers} INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,first_token_after_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
                SELECT {RECORD_BASE}+n,{request_id},8000+{key},9000+{key},10000+{key},
                    CASE ((n-1)/500)%6 WHEN 0 THEN 'CONVERSATION' WHEN 1 THEN 'EMBEDDING' WHEN 2 THEN 'RERANK' WHEN 3 THEN 'IMAGE_GENERATION' WHEN 4 THEN 'IMAGE_EDIT' ELSE 'COUNT_TOKENS' END,
                    CASE ((n-1)/1000)%4 WHEN 0 THEN 'OPENAI' WHEN 1 THEN 'RESPONSES' WHEN 2 THEN 'ANTHROPIC' ELSE 'GEMINI' END,
                    'Perf Model '||CAST({model} AS TEXT),'PHYSICAL','BASE',
                    CASE n%50 WHEN 0 THEN 'ERROR' WHEN 1 THEN 'CANCELLED' ELSE 'SUCCESS' END,
                    'DOWNSTREAM_DELIVERY','body_started',
                    {history_start}+CAST(n-1 AS BIGINT)*{span_per_request},{history_start}+CAST(n-1 AS BIGINT)*{span_per_request}+10,
                    100,CASE WHEN n%7=0 THEN NULL ELSE 50 END,
                    CASE WHEN ((n-1)/50)%6<2 THEN 17 ELSE 19 END,{digest},{canonical} FROM seq;
            {numbers} INSERT INTO request_usage_fact(request_record_id,schema_version,applicability,completeness,finality,request_count,known_token_lower_bound,producer_profile,created_at)
                SELECT {RECORD_BASE}+n,2,'APPLICABLE',CASE WHEN n%17=0 THEN 'PARTIAL' ELSE 'COMPLETE' END,
                    'FINAL',1,CASE WHEN n%17=0 THEN 0 ELSE 7 END,'OPENAI_CHAT',
                    {history_start}+CAST(n-1 AS BIGINT)*{span_per_request}+100 FROM seq;
            {numbers} INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
                SELECT {RECORD_BASE}+n,0,'PRIMARY','CONVERSATION',1000+({model}%20),2000+({model}%20),
                    4000+{model},5000+{model},'Perf Model '||CAST({model} AS TEXT),
                    'perf-upstream-'||CAST({model} AS TEXT),6000+{model},7000+{model},'OPENAI_CHAT','FINAL' FROM seq;
            {numbers} INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos)
                SELECT {RECORD_BASE}+n,0,CASE WHEN n%17=0 THEN 'UNRATED' ELSE 'RATED' END,{policy},'CONVERSATION',
                    CASE ((n-1)/500)%3 WHEN 0 THEN 'USD' WHEN 1 THEN 'EUR' ELSE 'CNY' END,
                    CASE WHEN n%17=0 THEN NULL ELSE 1000000000 END,
                    CASE WHEN n%17=0 THEN NULL ELSE 1000000000 END FROM seq;
            {numbers} INSERT INTO request_execution_component(request_record_id,component_ordinal,component_role,billing_scene,provider_id,provider_version_id,model_id,model_version_id,public_name,upstream_model_name,billing_profile_id,billing_profile_version_id,producer_profile,usage_finality)
                SELECT {RECORD_BASE}+n,1,'HOSTED_IMAGE_TOOL','CONVERSATION',1000+(({model}+1)%20),2000+(({model}+1)%20),
                    4000+(({model}+1)%100),5000+(({model}+1)%100),'Perf Model '||CAST(({model}+1)%100 AS TEXT),
                    'perf-upstream-'||CAST(({model}+1)%100 AS TEXT),6000+(({model}+1)%100),7000+(({model}+1)%100),'OPENAI_CHAT','FINAL'
                FROM seq WHERE n%50=0;
            {numbers} INSERT INTO cost_component(request_record_id,component_ordinal,status,billing_mode,billing_scene,currency_code,known_subtotal_picos,adjusted_subtotal_picos)
                SELECT {RECORD_BASE}+n,1,'RATED','COST_ONLY','CONVERSATION','EUR',250000000,250000000
                FROM seq WHERE n%50=0;
            COMMIT;
        "#
        );
        database.execute_batch(statement).await.unwrap();
        println!("seeded {last}/{count} terminal request rows");
    }
}

async fn seed_request_rollups(database: &TestDatabase, history_start: i64, now: i64) {
    for (table, bucket) in [
        ("statistics_request_minute", FIVE_MINUTE_MS),
        ("statistics_request_day", DAY_MS),
    ] {
        for (scope, id) in [
            ("GLOBAL", "CAST(0 AS BIGINT)"),
            ("PROVIDER", "e.provider_id"),
            ("MODEL", "e.model_id"),
        ] {
            let signature = format!(
                "({} | CASE WHEN (r.record_id-{RECORD_BASE})%50=0 THEN 16 ELSE 0 END)",
                policy_signature("r.record_id-200000")
            );
            let component_filter = if scope == "GLOBAL" {
                "AND e.component_ordinal=0"
            } else {
                ""
            };
            let statement = format!(
                r#"
                INSERT INTO {table}(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy_signature,
                    request_count,success_count,error_count,cancelled_count,duration_sum_ms,duration_count,ttft_sum_ms,ttft_count,scope_label,created_at,updated_at)
                SELECT (r.received_at/{bucket})*{bucket},'{scope}',{id},r.api_key_id,r.downstream_protocol,r.operation,{signature},
                    COUNT(*),SUM(CASE WHEN r.status='SUCCESS' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN r.status='ERROR' THEN 1 ELSE 0 END),SUM(CASE WHEN r.status='CANCELLED' THEN 1 ELSE 0 END),
                    SUM(r.total_duration_ms),COUNT(*),SUM(COALESCE(r.first_token_after_ms,0)),COUNT(r.first_token_after_ms),
                    MAX(e.public_name),{now},{now}
                FROM request_record r JOIN request_execution_component e ON e.request_record_id=r.record_id {component_filter}
                WHERE r.received_at>={history_start} AND r.record_id>{RECORD_BASE}
                GROUP BY (r.received_at/{bucket})*{bucket},{id},r.api_key_id,r.downstream_protocol,r.operation,{signature};
            "#
            );
            database.execute_batch(statement).await.unwrap();
        }
        println!("seeded {table}");
    }
    database.execute_batch(format!(r#"
        UPDATE statistics_lifetime SET request_count=(SELECT COUNT(*) FROM request_record WHERE record_id>{RECORD_BASE}),
            success_count=(SELECT COUNT(*) FROM request_record WHERE record_id>{RECORD_BASE} AND status='SUCCESS'),
            error_count=(SELECT COUNT(*) FROM request_record WHERE record_id>{RECORD_BASE} AND status='ERROR'),
            cancelled_count=(SELECT COUNT(*) FROM request_record WHERE record_id>{RECORD_BASE} AND status='CANCELLED'),
            updated_at={now} WHERE id=1;
        UPDATE statistics_rebuild_state SET status='COMPLETED',last_success_at={now},updated_at={now} WHERE id=1;
    "#)).await.unwrap();
}

async fn seed_usage_money_rollups(database: &TestDatabase, history_start: i64, now: i64) {
    let scopes = [
        ("GLOBAL", "CAST(0 AS BIGINT)"),
        ("PROVIDER", "e.provider_id"),
        ("MODEL", "e.model_id"),
    ];
    let policy = "c.billing_mode";
    let known = format!("CASE WHEN (r.record_id-{RECORD_BASE})%17=0 THEN 0 ELSE 1 END");
    let unknown = format!("CASE WHEN (r.record_id-{RECORD_BASE})%17=0 THEN 1 ELSE 0 END");
    let currency = "c.currency_code";
    for (scope, id) in scopes {
        let statement = format!(
            r#"
            INSERT INTO statistics_usage_minute(
                bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,
                uncached_sum,uncached_known_count,uncached_unknown_count,
                cache_write_sum,cache_write_known_count,cache_write_unknown_count,
                cache_read_sum,cache_read_known_count,cache_read_unknown_count,
                output_sum,output_known_count,output_unknown_count,
                cache_ratio_read_sum,cache_ratio_input_sum,cache_ratio_valid_count,created_at,updated_at)
            SELECT (r.received_at/{FIVE_MINUTE_MS})*{FIVE_MINUTE_MS},'{scope}',{id},r.api_key_id,r.downstream_protocol,r.operation,{policy},
                SUM(10*({known})),SUM({known}),SUM({unknown}),
                SUM(4*({known})),SUM({known}),SUM({unknown}),
                SUM(5*({known})),SUM({known}),SUM({unknown}),
                SUM(2*({known})),SUM({known}),SUM({unknown}),
                SUM(5*({known})),SUM(19*({known})),SUM({known}),{now},{now}
            FROM request_record r JOIN request_execution_component e ON e.request_record_id=r.record_id
                JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal
            WHERE r.received_at>={history_start} AND r.record_id>{RECORD_BASE}
            GROUP BY (r.received_at/{FIVE_MINUTE_MS})*{FIVE_MINUTE_MS},{id},r.api_key_id,r.downstream_protocol,r.operation,{policy};
        "#
        );
        database.execute_batch(statement).await.unwrap();
        println!("seeded statistics_usage_minute {scope}");
    }
    let usage_columns = [
        "uncached_sum",
        "uncached_known_count",
        "uncached_unknown_count",
        "cache_write_sum",
        "cache_write_known_count",
        "cache_write_unknown_count",
        "cache_read_sum",
        "cache_read_known_count",
        "cache_read_unknown_count",
        "output_sum",
        "output_known_count",
        "output_unknown_count",
        "cache_ratio_read_sum",
        "cache_ratio_input_sum",
        "cache_ratio_valid_count",
    ];
    let usage_column_names = usage_columns.join(",");
    let usage_sums = usage_columns
        .map(|column| format!("SUM({column})"))
        .join(",");
    database.execute_batch(format!(r#"
        INSERT INTO statistics_usage_day(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,{usage_column_names},created_at,updated_at)
        SELECT (bucket_start_ms/{DAY_MS})*{DAY_MS},scope_type,scope_id,api_key_id,protocol,operation,policy,{usage_sums},{now},{now}
        FROM statistics_usage_minute GROUP BY (bucket_start_ms/{DAY_MS})*{DAY_MS},scope_type,scope_id,api_key_id,protocol,operation,policy;
    "#)).await.unwrap();
    println!("seeded statistics_usage_day");

    for (scope, id) in scopes {
        for kind in ["VALUATION", "WALLET_DEBIT"] {
            let policy_filter = if kind == "WALLET_DEBIT" {
                format!("AND {policy} IN ('METERED','WALLET_ONLY','WALLET_AND_COST')")
            } else {
                String::new()
            };
            let amount_known = format!(
                "CASE WHEN {policy}='FREE' OR c.adjusted_subtotal_picos IS NULL THEN 0 ELSE 1 END"
            );
            let amount_unknown = format!(
                "CASE WHEN {policy}='FREE' OR c.adjusted_subtotal_picos IS NULL THEN 1 ELSE 0 END"
            );
            let usd_known =
                format!("CASE WHEN {amount_known}=1 AND {currency}<>'CNY' THEN 1 ELSE 0 END");
            let statement = format!(
                r#"
                INSERT INTO statistics_money_minute(
                    bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code,
                    source_known_picos,usd_known_picos,source_known_count,usd_known_count,
                    unknown_amount_count,missing_fx_count,unclassified_count,pending_projection_count,created_at,updated_at)
                SELECT (r.received_at/{FIVE_MINUTE_MS})*{FIVE_MINUTE_MS},'{scope}',{id},r.api_key_id,r.downstream_protocol,r.operation,
                    {policy},'{kind}',{currency},
                    SUM(CASE WHEN {amount_known}=0 THEN 0 ELSE c.adjusted_subtotal_picos END),
                    SUM(CASE WHEN {usd_known}=0 THEN 0 WHEN {currency}='USD' THEN c.adjusted_subtotal_picos ELSE c.adjusted_subtotal_picos/2 END),
                    SUM({amount_known}),SUM({usd_known}),SUM({amount_unknown}),
                    SUM(CASE WHEN {amount_known}=1 AND {currency}='CNY' THEN 1 ELSE 0 END),
                    SUM(CASE WHEN {policy} IN ('FREE','METERED') THEN 1 ELSE 0 END),0,{now},{now}
                FROM request_record r JOIN request_execution_component e ON e.request_record_id=r.record_id
                    JOIN cost_component c ON c.request_record_id=e.request_record_id AND c.component_ordinal=e.component_ordinal
                WHERE r.received_at>={history_start} AND r.record_id>{RECORD_BASE} {policy_filter}
                GROUP BY (r.received_at/{FIVE_MINUTE_MS})*{FIVE_MINUTE_MS},{id},r.api_key_id,r.downstream_protocol,r.operation,{policy},{currency};
            "#
            );
            database.execute_batch(statement).await.unwrap();
            println!("seeded statistics_money_minute {scope} {kind}");
        }
    }
    let money_columns = [
        "source_known_picos",
        "usd_known_picos",
        "source_known_count",
        "usd_known_count",
        "unknown_amount_count",
        "missing_fx_count",
        "unclassified_count",
        "pending_projection_count",
    ];
    let money_column_names = money_columns.join(",");
    let money_sums = money_columns
        .map(|column| format!("SUM({column})"))
        .join(",");
    database.execute_batch(format!(r#"
        INSERT INTO statistics_money_day(bucket_start_ms,scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code,{money_column_names},created_at,updated_at)
        SELECT (bucket_start_ms/{DAY_MS})*{DAY_MS},scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code,{money_sums},{now},{now}
        FROM statistics_money_minute
        GROUP BY (bucket_start_ms/{DAY_MS})*{DAY_MS},scope_type,scope_id,api_key_id,protocol,operation,policy,amount_kind,source_currency_code;
        UPDATE statistics_lifetime SET
            uncached_input_sum=(SELECT COALESCE(SUM(uncached_sum),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL'),
            cache_write_input_sum=(SELECT COALESCE(SUM(cache_write_sum),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL'),
            cache_read_input_sum=(SELECT COALESCE(SUM(cache_read_sum),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL'),
            output_sum=(SELECT COALESCE(SUM(output_sum),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL'),
            cache_ratio_read_sum=(SELECT COALESCE(SUM(cache_ratio_read_sum),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL'),
            cache_ratio_input_sum=(SELECT COALESCE(SUM(cache_ratio_input_sum),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL'),
            cache_ratio_valid_count=(SELECT COALESCE(SUM(cache_ratio_valid_count),0) FROM statistics_usage_minute WHERE scope_type='GLOBAL')
        WHERE id=1;
    "#)).await.unwrap();
    println!("seeded statistics_money_day and lifetime usage");
}

pub(crate) async fn seed_history(database: &TestDatabase, backend: Backend, count: i64, now: i64) {
    let history_start = now - 90 * DAY_MS;
    seed_resources(database, backend).await;
    seed_requests(database, backend, count, history_start).await;
    seed_request_rollups(database, history_start, now).await;
    seed_usage_money_rollups(database, history_start, now).await;
}

fn buckets(start: i64, end: i64, width: i64) -> Vec<StatisticsBucketRange> {
    let mut result = Vec::new();
    let mut cursor = start;
    while cursor < end {
        let next = cursor.saturating_add(width).min(end);
        result.push(StatisticsBucketRange {
            start_ms: cursor,
            end_ms: next,
        });
        cursor = next;
    }
    result
}

async fn run_fixture(backend: Backend) {
    let count = std::env::var("CYDER_STATISTICS_PERF_COUNT")
        .ok()
        .map(|value| value.parse::<i64>().unwrap())
        .unwrap_or(HISTORY_REQUESTS);
    assert!((1_000..=HISTORY_REQUESTS).contains(&count));
    let now = chrono::Utc::now().timestamp_millis();
    let database = match backend {
        Backend::Sqlite => TestDatabase::new_sqlite_default("statistics-performance.sqlite").await,
        Backend::Postgres => {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_home_usage_accounting_test",
                "postgres",
            );
            TestDatabase::new_postgres(&url).await
        }
    };
    seed_history(&database, backend, count, now).await;
    print_trend_query_plans(&database, backend, now / DAY_MS * DAY_MS, now);
    print_quota_query_plan(&database, backend, now / DAY_MS * DAY_MS, now);
    println!(
        "{{\"backend\":\"{}\",\"request_rows\":{count},\"peak_resident_kib\":{}}}",
        match backend {
            Backend::Sqlite => "sqlite",
            Backend::Postgres => "postgres17",
        },
        serde_json::to_string(&peak_resident_kib()).unwrap()
    );

    let today_start = now / DAY_MS * DAY_MS;
    let current_month = chrono::Utc
        .with_ymd_and_hms(
            chrono::Utc::now().year(),
            chrono::Utc::now().month(),
            1,
            0,
            0,
            0,
        )
        .single()
        .unwrap()
        .timestamp_millis();
    let previous_month = chrono::Utc
        .with_ymd_and_hms(
            if chrono::Utc::now().month() == 1 {
                chrono::Utc::now().year() - 1
            } else {
                chrono::Utc::now().year()
            },
            if chrono::Utc::now().month() == 1 {
                12
            } else {
                chrono::Utc::now().month() - 1
            },
            1,
            0,
            0,
            0,
        )
        .single()
        .unwrap()
        .timestamp_millis();
    let cases = [
        (
            "home",
            today_start,
            now,
            FIVE_MINUTE_MS,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
        ),
        (
            "thirty_day",
            today_start - 29 * DAY_MS,
            now,
            DAY_MS,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
        ),
        (
            "api_key_filtered",
            today_start - 29 * DAY_MS,
            now,
            DAY_MS,
            StatisticsFilters {
                api_key_id: Some(8007),
                ..Default::default()
            },
            MoneyMetric::Valuation,
        ),
        (
            "combination_filtered",
            today_start - 29 * DAY_MS,
            now,
            DAY_MS,
            StatisticsFilters {
                api_key_id: Some(8007),
                model_id: Some(4070),
                ..Default::default()
            },
            MoneyMetric::Valuation,
        ),
        (
            "last_month",
            previous_month,
            current_month,
            DAY_MS,
            StatisticsFilters::default(),
            MoneyMetric::Cost,
        ),
        (
            "wallet_multi_currency_ranks",
            today_start - 29 * DAY_MS,
            now,
            DAY_MS,
            StatisticsFilters::default(),
            MoneyMetric::WalletDebit,
        ),
    ];
    for (name, start, end, width, filters, metric) in cases {
        let display_buckets = buckets(start, end, width);
        for _ in 0..3 {
            StatisticsRepository::request_snapshot(
                &database,
                start,
                end,
                filters,
                metric,
                display_buckets.clone(),
                10,
            )
            .await
            .unwrap();
        }
        let mut samples = Vec::new();
        for _ in 0..20 {
            let started = Instant::now();
            let snapshot = StatisticsRepository::request_snapshot(
                &database,
                start,
                end,
                filters,
                metric,
                display_buckets.clone(),
                10,
            )
            .await
            .unwrap();
            assert_eq!(snapshot.request_trend.len(), display_buckets.len());
            if count == HISTORY_REQUESTS {
                if name == "wallet_multi_currency_ranks" {
                    assert!(
                        snapshot.money.len() >= 2,
                        "multi-currency money sample is missing"
                    );
                    assert!(
                        !snapshot.money_ranks.api_key.is_empty(),
                        "API KEY money ranks are missing"
                    );
                }
                if name == "combination_filtered" {
                    assert!(
                        snapshot.requests.total_count().unwrap() > 0,
                        "combination filter must match fixture rows"
                    );
                }
                if name == "thirty_day" {
                    assert!(
                        !snapshot.request_ranks.api_key_count.is_empty(),
                        "API KEY request ranks are missing"
                    );
                }
            }
            samples.push(started.elapsed().as_millis() as u64);
        }
        samples.sort_unstable();
        let p95 = samples[(samples.len() * 95).div_ceil(100) - 1];
        println!(
            "{{\"backend\":\"{}\",\"case\":\"{name}\",\"request_rows\":{count},\"p95_ms\":{p95},\"samples_ms\":{samples:?}}}",
            match backend {
                Backend::Sqlite => "sqlite",
                Backend::Postgres => "postgres17",
            }
        );
        if count == HISTORY_REQUESTS {
            assert!(
                p95 <= if name == "home" { 1_000 } else { 2_000 },
                "{name} database snapshot P95 exceeded task-19 API upper bound: {p95}ms"
            );
        }
    }
    database.runtime().close_and_drain().await;
}

async fn seed_user_read_ownership(database: &TestDatabase, backend: Backend) {
    let users = backend.numbers(0, 19);
    let generated = match backend {
        Backend::Sqlite => "VIRTUAL",
        Backend::Postgres => "STORED",
    };
    database.execute_batch(format!(r#"
        CREATE TABLE users(id BIGINT PRIMARY KEY,nickname TEXT NOT NULL,is_enabled BOOLEAN NOT NULL);
        {users} INSERT INTO users(id,nickname,is_enabled)
            SELECT 12000+n,'Perf User '||CAST(n AS TEXT),TRUE FROM seq;
        ALTER TABLE api_key ADD COLUMN user_id BIGINT GENERATED ALWAYS AS (12000+((id-8000)/5)) {generated};
        CREATE INDEX idx_api_key_user ON api_key(user_id,id);
        ALTER TABLE request_record ADD COLUMN user_id BIGINT GENERATED ALWAYS AS (12000+((api_key_id-8000)/5)) {generated};
        CREATE INDEX idx_request_record_user_received_at ON request_record(user_id,received_at,record_id);
    "#)).await.unwrap();
}

async fn run_user_fixture(backend: Backend) {
    let count = std::env::var("CYDER_STATISTICS_PERF_COUNT")
        .ok()
        .map(|value| value.parse::<i64>().unwrap())
        .unwrap_or(HISTORY_REQUESTS);
    assert!((1_000..=HISTORY_REQUESTS).contains(&count));
    let now = chrono::Utc::now().timestamp_millis();
    let database = match backend {
        Backend::Sqlite => {
            TestDatabase::new_sqlite_default("statistics-user-performance.sqlite").await
        }
        Backend::Postgres => {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_user_foundation_test",
                "postgres",
            );
            TestDatabase::new_postgres(&url).await
        }
    };
    seed_history(&database, backend, count, now).await;
    seed_user_read_ownership(&database, backend).await;
    let start = now / DAY_MS * DAY_MS - 29 * DAY_MS;
    let display_buckets = buckets(start, now, DAY_MS);
    let filters = StatisticsFilters {
        user_id: Some(12001),
        ..Default::default()
    };
    let raw_query = format!(
        "SELECT COUNT(*) FROM request_record r WHERE r.user_id=12001 AND r.received_at>={start} AND r.received_at<{now}"
    );
    let owner_query = "SELECT id FROM api_key WHERE user_id=12001";
    let plans = match backend {
        Backend::Sqlite => [
            database.sqlite_query_plan(&raw_query),
            database.sqlite_query_plan(owner_query),
        ],
        Backend::Postgres => {
            let mut connection = PgConnection::establish(database.database_url()).unwrap();
            [raw_query.as_str(), owner_query].map(|query| {
                diesel::sql_query(format!("EXPLAIN {query}"))
                    .load::<PgPlanRow>(&mut connection)
                    .unwrap()
                    .into_iter()
                    .map(|row| row.plan)
                    .collect()
            })
        }
    };
    println!(
        "{{\"user_read_plans\":{}}}",
        serde_json::to_string(&plans).unwrap()
    );
    if matches!(backend, Backend::Sqlite) {
        assert!(
            plans[0]
                .iter()
                .any(|step| step.contains("idx_request_record_user_received_at"))
        );
        assert!(
            plans[1]
                .iter()
                .any(|step| step.contains("idx_api_key_user"))
        );
    }
    for _ in 0..3 {
        StatisticsRepository::request_user_snapshot(
            &database,
            start,
            now,
            filters,
            MoneyMetric::Valuation,
            display_buckets.clone(),
            10,
        )
        .await
        .unwrap();
    }
    let mut samples = Vec::new();
    for _ in 0..20 {
        let started = Instant::now();
        let snapshot = StatisticsRepository::request_user_snapshot(
            &database,
            start,
            now,
            filters,
            MoneyMetric::Valuation,
            display_buckets.clone(),
            10,
        )
        .await
        .unwrap();
        assert_eq!(snapshot.request_trend.len(), display_buckets.len());
        assert_eq!(snapshot.user.as_ref().unwrap().resources.users, 20);
        assert!(
            snapshot
                .user
                .as_ref()
                .unwrap()
                .ranks
                .request_count
                .iter()
                .all(|rank| rank.user_id == 12001)
        );
        samples.push(started.elapsed().as_millis() as u64);
    }
    samples.sort_unstable();
    let p95 = samples[(samples.len() * 95).div_ceil(100) - 1];
    println!(
        "{{\"backend\":\"{}\",\"case\":\"user_filtered\",\"request_rows\":{count},\"p95_ms\":{p95},\"samples_ms\":{samples:?}}}",
        match backend {
            Backend::Sqlite => "sqlite",
            Backend::Postgres => "postgres17",
        }
    );
    if count == HISTORY_REQUESTS {
        assert!(
            p95 <= 2_000,
            "User snapshot P95 exceeded accepted database budget: {p95}ms"
        );
    }
    let mut global_samples = Vec::new();
    for _ in 0..3 {
        StatisticsRepository::request_user_snapshot(
            &database,
            start,
            now,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
            display_buckets.clone(),
            10,
        )
        .await
        .unwrap();
    }
    for _ in 0..20 {
        let started = Instant::now();
        let snapshot = StatisticsRepository::request_user_snapshot(
            &database,
            start,
            now,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
            display_buckets.clone(),
            10,
        )
        .await
        .unwrap();
        assert_eq!(snapshot.request_trend.len(), display_buckets.len());
        assert_eq!(snapshot.user.as_ref().unwrap().resources.users, 20);
        if count == HISTORY_REQUESTS {
            assert_eq!(
                snapshot.user.as_ref().unwrap().ranks.request_count.len(),
                10
            );
        }
        global_samples.push(started.elapsed().as_millis() as u64);
    }
    global_samples.sort_unstable();
    let global_p95 = global_samples[(global_samples.len() * 95).div_ceil(100) - 1];
    println!(
        "{{\"backend\":\"{}\",\"case\":\"user_global\",\"request_rows\":{count},\"p95_ms\":{global_p95},\"samples_ms\":{global_samples:?}}}",
        match backend {
            Backend::Sqlite => "sqlite",
            Backend::Postgres => "postgres17",
        }
    );
    if count == HISTORY_REQUESTS {
        assert!(
            global_p95 <= 2_000,
            "global User snapshot P95 exceeded accepted database budget: {global_p95}ms"
        );
    }
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "million-row SQLite capacity acceptance; run explicitly with --ignored --nocapture"]
async fn sqlite_statistics_million_history_snapshot_budget() {
    run_fixture(Backend::Sqlite).await;
}

#[tokio::test]
#[ignore = "guarded PostgreSQL 17 million-row capacity acceptance; run explicitly"]
async fn postgres17_statistics_million_history_snapshot_budget() {
    run_fixture(Backend::Postgres).await;
}

#[tokio::test]
#[ignore = "million-row User statistics capacity acceptance; run explicitly"]
async fn sqlite_user_statistics_million_history_snapshot_budget() {
    run_user_fixture(Backend::Sqlite).await;
}

#[tokio::test]
#[ignore = "dedicated PostgreSQL 17 million-row User statistics capacity acceptance"]
async fn postgres17_user_statistics_million_history_snapshot_budget() {
    run_user_fixture(Backend::Postgres).await;
}

async fn run_cold_rebuild_state(backend: Backend) {
    let database = match backend {
        Backend::Sqlite => TestDatabase::new_sqlite_default("statistics-cold-rebuild.sqlite").await,
        Backend::Postgres => {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
            TestDatabase::reset_dedicated_postgres17_schema(
                &url,
                "cyder_home_usage_accounting_test",
                "postgres",
            );
            TestDatabase::new_postgres(&url).await
        }
    };
    let now = chrono::Utc::now().timestamp_millis();
    seed_history(&database, backend, 1_000, now).await;
    let started = Instant::now();
    StatisticsRepository::start_full_rebuild(&database, now + 1)
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .rebuild_status,
        "IDLE"
    );
    let mut scanned = 0usize;
    for tick in 0..10 {
        let progress = StatisticsRepository::scan_rebuild_batch(&database, 500, now + 2 + tick)
            .await
            .unwrap();
        scanned += progress.scanned;
        assert_eq!(
            StatisticsRepository::projection_status(&database)
                .await
                .unwrap()
                .rebuild_status,
            "RUNNING"
        );
        let pending = StatisticsRepository::pending_items(&database, 5_000)
            .await
            .unwrap();
        for item in pending {
            StatisticsRepository::ingest_pending_item(&database, &item, now + 2 + tick)
                .await
                .unwrap();
        }
        if StatisticsRepository::complete_rebuild_if_drained(&database, now + 2 + tick)
            .await
            .unwrap()
        {
            break;
        }
    }
    assert_eq!(scanned, 1_000);
    let status = StatisticsRepository::projection_status(&database)
        .await
        .unwrap();
    assert_eq!(status.rebuild_status, "COMPLETED");
    assert_eq!(status.pending_count, 0);
    let snapshot = StatisticsRepository::request_snapshot(
        &database,
        now - 90 * DAY_MS,
        now + 1,
        StatisticsFilters::default(),
        MoneyMetric::Valuation,
        Vec::new(),
        10,
    )
    .await
    .unwrap();
    assert_eq!(snapshot.requests.total_count().unwrap(), 1_000);
    println!(
        "{{\"backend\":\"{}\",\"cold_rebuild_rows\":1000,\"scanned\":{scanned},\"elapsed_ms\":{}}}",
        match backend {
            Backend::Sqlite => "sqlite",
            Backend::Postgres => "postgres17",
        },
        started.elapsed().as_millis()
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "separate SQLite cold rebuild state acceptance, one thousand rows"]
async fn sqlite_statistics_cold_rebuild_state() {
    run_cold_rebuild_state(Backend::Sqlite).await;
}

#[tokio::test]
#[ignore = "separate guarded PostgreSQL 17 cold rebuild state acceptance"]
async fn postgres17_statistics_cold_rebuild_state() {
    run_cold_rebuild_state(Backend::Postgres).await;
}
