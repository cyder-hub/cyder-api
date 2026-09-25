use cyder_database::{
    TestDatabase,
    query_v2::QueryV2Repository,
    statistics::{StatisticsIngestOutcome, StatisticsMoneyKind, StatisticsRepository},
};
use cyder_domain::{
    enums::{DownstreamProtocol, RequestOperation},
    statistics::{
        CostFilter, MoneyMetric, StatisticsFilters, StatisticsTimezone, TimeField, WalletFilter,
    },
};
use diesel::{Connection, QueryableByName, RunQueryDsl, SqliteConnection, sql_types::BigInt};

#[derive(QueryableByName)]
struct FactScalar {
    #[diesel(sql_type = BigInt)]
    value: i64,
}

fn sqlite_fact_scalar(database: &TestDatabase, query: &str) -> i64 {
    let mut connection = SqliteConnection::establish(database.database_url()).unwrap();
    diesel::sql_query(query)
        .get_result::<FactScalar>(&mut connection)
        .unwrap()
        .value
}

const FIXTURE_SQL: &str = include_str!("fixtures/r102_query_v2.sql");

#[tokio::test]
async fn request_participation_is_once_per_scope_and_lifetime_survives_reingest() {
    let database = TestDatabase::new_sqlite_default("statistics-request-scope.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    assert_eq!(
        StatisticsRepository::ingest_request_participation(&database, 1001, 121000)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    assert_eq!(
        StatisticsRepository::ingest_request_participation(&database, 1001, 121001)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Existing
    );
    assert_eq!(
        StatisticsRepository::ingest_usage(&database, 1001, 121000)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    assert_eq!(
        StatisticsRepository::ingest_usage(&database, 1001, 121001)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Existing
    );
    let minute = StatisticsRepository::request_rollups(&database, 120000, 180000, false)
        .await
        .unwrap();
    assert_eq!(
        minute
            .iter()
            .filter(|row| row.scope_type == "GLOBAL")
            .count(),
        1
    );
    let provider = minute
        .iter()
        .find(|row| row.scope_type == "PROVIDER" && row.scope_id == 1)
        .unwrap();
    assert_eq!(
        provider.request_count, 1,
        "two components of the same provider are one request"
    );
    assert_eq!(provider.ttft_sum_ms, 6);
    assert_eq!(provider.ttft_count, 1);
    assert_eq!(
        provider.request_count,
        sqlite_fact_scalar(
            &database,
            "SELECT COUNT(DISTINCT r.record_id) AS value FROM request_record r JOIN request_execution_component e ON e.request_record_id=r.record_id WHERE e.provider_id=1 AND r.received_at>=120000 AND r.received_at<180000"
        )
    );
    assert_eq!(provider.scope_label, "Provider");
    database
        .execute_batch("UPDATE provider SET current_name='Renamed Provider' WHERE id=1")
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::request_rollups_filtered(
            &database,
            120000,
            180000,
            false,
            StatisticsFilters {
                provider_id: Some(1),
                ..Default::default()
            }
        )
        .await
        .unwrap()[0]
            .scope_label,
        "Provider"
    );
    database
        .execute_batch(
            "UPDATE provider SET deleted_at=121100 WHERE id=1;
        UPDATE model SET deleted_at=121100 WHERE id=10",
        )
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::request_rollups_filtered(
            &database,
            120000,
            180000,
            false,
            StatisticsFilters {
                model_id: Some(10),
                ..Default::default()
            }
        )
        .await
        .unwrap()[0]
            .request_count,
        1
    );
    assert_eq!(
        minute
            .iter()
            .filter(|row| row.scope_type == "MODEL")
            .count(),
        2
    );
    assert_eq!(
        StatisticsRepository::request_rollups(&database, 0, 86_400_000, true)
            .await
            .unwrap()
            .len(),
        4
    );
    for request_id in [1002, 1003] {
        assert_eq!(
            StatisticsRepository::ingest_request_participation(&database, request_id, 121000)
                .await
                .unwrap(),
            StatisticsIngestOutcome::Inserted
        );
    }
    let lifetime = StatisticsRepository::lifetime(&database).await.unwrap();
    assert_eq!(
        (
            lifetime.request_count,
            lifetime.success_count,
            lifetime.error_count,
            lifetime.cancelled_count
        ),
        (3, 1, 1, 1)
    );
    assert_eq!(lifetime.uncached_input_sum, 10);
    assert_eq!(lifetime.cache_read_input_sum, 0);
    let exact = StatisticsRepository::request_exact_totals(
        &database,
        118500,
        120001,
        StatisticsFilters::default(),
    )
    .await
    .unwrap();
    assert_eq!(
        (
            exact.success_count,
            exact.error_count,
            exact.cancelled_count
        ),
        (1, 1, 0)
    );
    assert_eq!(exact.duration_ms.sum, 30);
    assert_eq!(exact.ttft_ms.sum, 6);
    let identity = StatisticsFilters {
        api_key_id: Some(50),
        protocol: Some(DownstreamProtocol::Openai),
        operation: Some(RequestOperation::Conversation),
        ..Default::default()
    };
    assert_eq!(
        StatisticsRepository::request_exact_totals(&database, 120000, 120001, identity)
            .await
            .unwrap()
            .success_count,
        1
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            120000,
            120001,
            StatisticsFilters {
                api_key_id: Some(51),
                ..identity
            }
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        0
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            0,
            86_400_000,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        3
    );
    let wallet_legacy = StatisticsFilters {
        provider_id: Some(1),
        wallet: WalletFilter::Debit,
        cost: CostFilter::Unclassified,
        ..Default::default()
    };
    assert_eq!(
        StatisticsRepository::request_rollups_filtered(&database, 0, 180000, false, wallet_legacy)
            .await
            .unwrap()
            .iter()
            .map(|row| row.request_count)
            .sum::<i64>(),
        2
    );
    assert!(
        StatisticsRepository::request_rollups_filtered(
            &database,
            0,
            180000,
            false,
            StatisticsFilters {
                provider_id: Some(1),
                cost: CostFilter::Included,
                ..Default::default()
            }
        )
        .await
        .unwrap()
        .is_empty()
    );
    let usage = StatisticsRepository::usage_rollups_filtered(
        &database,
        120000,
        180000,
        false,
        wallet_legacy,
    )
    .await
    .unwrap();
    assert_eq!(usage.len(), 1);
    assert_eq!(usage[0].uncached_sum, 10);
    assert_eq!(
        usage[0].uncached_sum,
        sqlite_fact_scalar(
            &database,
            "SELECT COALESCE(SUM(q.quantity),0) AS value FROM request_usage_quantity q JOIN request_execution_component e ON e.request_record_id=q.request_record_id AND e.component_ordinal=q.component_ordinal JOIN request_record r ON r.record_id=q.request_record_id WHERE e.provider_id=1 AND r.received_at>=120000 AND r.received_at<180000 AND q.measure='TOKEN' AND q.modality='TEXT' AND q.cache_kind='UNCACHED' AND q.purpose='STANDARD' AND q.accounting_role='BILLABLE_LEAF'"
        )
    );
    assert_eq!(
        StatisticsRepository::usage_exact_totals(&database, 119000, 120001, wallet_legacy)
            .await
            .unwrap()
            .uncached_input
            .known_sum,
        10
    );
    assert_eq!(
        StatisticsRepository::usage_exact_totals(&database, 120001, 180000, wallet_legacy)
            .await
            .unwrap()
            .uncached_input
            .known_sum,
        0
    );
    assert_eq!(
        StatisticsRepository::usage_exact_totals(
            &database,
            0,
            86_400_000,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .uncached_input
        .known_sum,
        10
    );
    let day = StatisticsRepository::request_rollups(&database, 0, 86_400_000, true)
        .await
        .unwrap();
    assert_eq!(
        day.iter()
            .filter(|row| row.scope_type == "GLOBAL")
            .map(|row| row.request_count)
            .sum::<i64>(),
        3
    );
    assert!(day.iter().any(|row| row.scope_type == "GLOBAL"
        && row.policy_signature == 0
        && row.cancelled_count == 1));
    assert!(database.execute_batch("UPDATE statistics_request_minute SET request_count=request_count+9223372036854775807 WHERE scope_type='GLOBAL'").await.is_err());
    assert!(database.execute_batch("UPDATE statistics_usage_minute SET uncached_sum=uncached_sum+9223372036854775807 WHERE scope_type='GLOBAL'").await.is_err());
    database.execute_batch("INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,first_response_body_after_ms,first_token_after_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
        VALUES(1004,'00000000-0000-0000-0000-000000001004',50,51,52,'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','SUCCESS','PRE_DISPATCH','not_visible',60000,259200000,3,NULL,NULL,17,X'04',X'14')").await.unwrap();
    assert_eq!(
        StatisticsRepository::ingest_request_participation(&database, 1004, 259200001)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database)
            .await
            .unwrap()
            .request_count,
        4
    );
    database.execute_batch("INSERT INTO request_record(record_id,request_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256)
        VALUES
        (1005,'00000000-0000-0000-0000-000000001005',50,51,52,'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','SUCCESS','PRE_DISPATCH','not_visible',86399000,86460000,1,17,X'05',X'15'),
        (1006,'00000000-0000-0000-0000-000000001006',50,51,52,'CONVERSATION','OPENAI','primary','PHYSICAL','BASE','SUCCESS','PRE_DISPATCH','not_visible',86401000,259200000,1,17,X'06',X'16')").await.unwrap();
    assert_eq!(
        StatisticsRepository::ingest_request_participation(&database, 1005, 86460001)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            0,
            86_400_000,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        5,
        "the 23:59 arrival changes the previous UTC day after 00:01 persistence"
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            86_400_000,
            172_800_000,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        0,
        "the 00:01 persistence must not count as a request received today"
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database)
            .await
            .unwrap()
            .request_count,
        5
    );
    assert_eq!(
        StatisticsRepository::request_rollups(&database, 0, 86_400_000, true)
            .await
            .unwrap()
            .iter()
            .filter(|row| row.scope_type == "GLOBAL")
            .map(|row| row.request_count)
            .sum::<i64>(),
        5
    );
    assert!(
        StatisticsRepository::request_rollups(&database, 86_400_000, 172_800_000, true)
            .await
            .unwrap()
            .iter()
            .all(|row| row.scope_type != "GLOBAL")
    );
    StatisticsRepository::ingest_request_participation(&database, 1006, 259200002)
        .await
        .unwrap();
    let timezone = StatisticsTimezone::parse("Asia/Shanghai").unwrap();
    let local_start = timezone
        .resolve_local("1970-01-02T00:00:00", None, TimeField::Start)
        .unwrap();
    let local_end = timezone
        .resolve_local("1970-01-03T00:00:00", None, TimeField::End)
        .unwrap();
    assert_eq!((local_start, local_end), (57_600_000, 144_000_000));
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            local_start,
            local_end,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        2
    );
    assert_eq!(
        StatisticsRepository::request_rollups_filtered(
            &database,
            0,
            86_400_000,
            true,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.request_count)
        .sum::<i64>(),
        5
    );
    assert_eq!(
        StatisticsRepository::request_rollups_filtered(
            &database,
            86_400_000,
            172_800_000,
            true,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.request_count)
        .sum::<i64>(),
        1
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            0,
            86_400_000,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .total_count()
        .unwrap(),
        5
    );
    let request_plan = database.sqlite_query_plan("SELECT request_count FROM statistics_request_minute WHERE scope_type='GLOBAL' AND scope_id=0 AND bucket_start_ms>=0 AND bucket_start_ms<86400000");
    assert!(
        request_plan
            .iter()
            .any(|item| item.contains("idx_statistics_request_minute_scope_time")),
        "{request_plan:?}"
    );
    let key_plan = database.sqlite_query_plan("SELECT request_count FROM statistics_request_minute WHERE scope_type='GLOBAL' AND scope_id=0 AND api_key_id=50 AND bucket_start_ms>=0 AND bucket_start_ms<86400000");
    assert!(
        key_plan
            .iter()
            .any(|item| item.contains("idx_statistics_request_minute_scope_key_time")),
        "{key_plan:?}"
    );
    let usage_plan = database.sqlite_query_plan("SELECT uncached_sum FROM statistics_usage_day WHERE scope_type='GLOBAL' AND scope_id=0 AND bucket_start_ms>=0 AND bucket_start_ms<86400000");
    assert!(
        usage_plan
            .iter()
            .any(|item| item.contains("idx_statistics_usage_day_scope_time")),
        "{usage_plan:?}"
    );
    let money_plan = database.sqlite_query_plan("SELECT usd_known_picos FROM statistics_money_minute WHERE scope_type='GLOBAL' AND scope_id=0 AND bucket_start_ms>=0 AND bucket_start_ms<86400000");
    assert!(
        money_plan
            .iter()
            .any(|item| item.contains("idx_statistics_money_minute_scope_time")),
        "{money_plan:?}"
    );
    let partial_plan = database.sqlite_query_plan(
        "SELECT record_id FROM request_record WHERE received_at>=119000 AND received_at<120001",
    );
    assert!(
        partial_plan
            .iter()
            .any(|item| item.contains("idx_request_record_received")),
        "{partial_plan:?}"
    );
    database.runtime().close_and_drain().await;
}

const WALLET_SQL: &str = "BEGIN;
    INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
    VALUES(70,50,'USD','OPEN',0,1,1);
    INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
    VALUES(1001,2,50,70,'SETTLED','USD',50,FALSE,120010);
    INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
    VALUES(1001,0,'USD',100,'USD',50);
    INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,request_record_id,created_at)
    VALUES(71,70,'COST_DEBIT',-50,1001,120010);
    COMMIT;";

#[tokio::test]
async fn retained_free_v2_zero_is_unknown_in_new_money_rollups() {
    let database = TestDatabase::new_sqlite_default("statistics-retained-free.sqlite").await;
    database
        .execute_batch(FIXTURE_SQL.replace(
            "(1001,0,'RATED','METERED','CONVERSATION','USD',100,100)",
            "(1001,0,'NOT_BILLABLE','FREE','CONVERSATION','USD',0,0)",
        ))
        .await
        .unwrap();
    StatisticsRepository::ingest_request_participation(&database, 1001, 121000)
        .await
        .unwrap();
    StatisticsRepository::ingest_usage(&database, 1001, 121000)
        .await
        .unwrap();
    for wallet in [WalletFilter::Debit, WalletFilter::NoDebit] {
        let matched = StatisticsRepository::request_rollups_filtered(
            &database,
            120000,
            180000,
            false,
            StatisticsFilters {
                provider_id: Some(1),
                wallet,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(matched.iter().map(|row| row.request_count).sum::<i64>(), 1);
    }
    let debit_usage = StatisticsRepository::usage_rollups_filtered(
        &database,
        120000,
        180000,
        false,
        StatisticsFilters {
            wallet: WalletFilter::Debit,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert!(debit_usage.iter().all(|row| row.uncached_sum == 0));
    let free_usage = StatisticsRepository::usage_rollups_filtered(
        &database,
        120000,
        180000,
        false,
        StatisticsFilters {
            wallet: WalletFilter::NoDebit,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(
        free_usage.iter().map(|row| row.uncached_sum).sum::<i64>(),
        10
    );
    database.execute_batch("INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind)
        VALUES(1001,2,'PARTIAL',NULL,X'40',X'41','LEGACY',120010,'VALUATION');
        INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,amount_kind)
        VALUES(1001,0,'USD',0,0,'VALUATION'),(1001,1,'EUR',NULL,NULL,'VALUATION');").await.unwrap();
    StatisticsRepository::ingest_money_source(
        &database,
        1001,
        StatisticsMoneyKind::Valuation,
        121000,
    )
    .await
    .unwrap();
    StatisticsRepository::ingest_money_usd(&database, 1001, StatisticsMoneyKind::Valuation, 121001)
        .await
        .unwrap();
    let filters = StatisticsFilters {
        model_id: Some(10),
        ..Default::default()
    };
    let rows = StatisticsRepository::money_rollups_filtered(
        &database,
        120000,
        180000,
        false,
        filters,
        StatisticsMoneyKind::Valuation,
    )
    .await
    .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        (
            rows[0].source_known_count,
            rows[0].usd_known_count,
            rows[0].unknown_amount_count
        ),
        (0, 0, 1)
    );
    let exact = StatisticsRepository::money_exact_totals(
        &database,
        120000,
        120001,
        filters,
        MoneyMetric::Valuation,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            exact["USD"].source_known_count,
            exact["USD"].usd_known_count,
            exact["USD"].unknown_amount_count
        ),
        (0, 0, 1)
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn settled_zero_wallet_without_debit_is_known_zero_and_requires_no_fx() {
    let database = TestDatabase::new_sqlite_default("statistics-zero-wallet.sqlite").await;
    database.execute_batch(FIXTURE_SQL).await.unwrap();
    database.execute_batch("INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at)
        VALUES(70,50,'EUR','OPEN',0,1,1);
        INSERT INTO credit_settlement(request_record_id,schema_version,api_key_id,credit_account_id,status,account_currency_code,converted_amount_picos,unknown_exposure_added,created_at)
        VALUES(1001,2,50,70,'SETTLED','EUR',0,FALSE,120010);
        INSERT INTO credit_settlement_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,account_currency_code,converted_amount_picos)
        VALUES(1001,0,'USD',100,'EUR',0);
    ").await.unwrap();
    QueryV2Repository::ensure_usd_projection(&database, 1001, 121000)
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::ingest_money_source(
            &database,
            1001,
            StatisticsMoneyKind::WalletDebit,
            121001
        )
        .await
        .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    assert_eq!(
        StatisticsRepository::ingest_money_usd(
            &database,
            1001,
            StatisticsMoneyKind::WalletDebit,
            121002
        )
        .await
        .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    let wallet = StatisticsRepository::money_exact_totals(
        &database,
        120000,
        120001,
        StatisticsFilters::default(),
        MoneyMetric::WalletDebit,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            wallet["EUR"].source_known_count,
            wallet["EUR"].usd_known_count
        ),
        (1, 1)
    );
    assert_eq!(
        (
            wallet["EUR"].source_known_picos,
            wallet["EUR"].usd_known_picos,
            wallet["EUR"].missing_fx_count
        ),
        (0, 0, 0)
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn source_and_independent_usd_arrivals_converge_without_double_counting() {
    for usd_first in [false, true] {
        let database = TestDatabase::new_sqlite_default(if usd_first {
            "statistics-usd-first.sqlite"
        } else {
            "statistics-source-first.sqlite"
        })
        .await;
        database.execute_batch(FIXTURE_SQL).await.unwrap();
        assert_eq!(
            StatisticsRepository::ingest_money_source(
                &database,
                1001,
                StatisticsMoneyKind::WalletDebit,
                121000
            )
            .await
            .unwrap(),
            StatisticsIngestOutcome::Pending
        );
        database.execute_batch(WALLET_SQL).await.unwrap();
        if usd_first {
            QueryV2Repository::ensure_usd_projection(&database, 1001, 121001)
                .await
                .unwrap();
        }
        for kind in [
            StatisticsMoneyKind::Valuation,
            StatisticsMoneyKind::WalletDebit,
        ] {
            if usd_first {
                assert_eq!(
                    StatisticsRepository::ingest_money_usd(&database, 1001, kind, 121002)
                        .await
                        .unwrap(),
                    StatisticsIngestOutcome::Inserted
                );
            }
            assert_eq!(
                StatisticsRepository::ingest_money_source(&database, 1001, kind, 121003)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Inserted
            );
        }
        if !usd_first {
            let before = StatisticsRepository::money_rollups(&database, 120000, 180000, false)
                .await
                .unwrap();
            assert_eq!(
                before
                    .iter()
                    .filter(|row| row.scope_type == "GLOBAL")
                    .map(|row| row.pending_projection_count)
                    .sum::<i64>(),
                3
            );
            QueryV2Repository::ensure_usd_projection(&database, 1001, 121004)
                .await
                .unwrap();
            for kind in [
                StatisticsMoneyKind::Valuation,
                StatisticsMoneyKind::WalletDebit,
            ] {
                assert_eq!(
                    StatisticsRepository::ingest_money_usd(&database, 1001, kind, 121005)
                        .await
                        .unwrap_or_else(|error| panic!("{kind:?}: {error:?}")),
                    StatisticsIngestOutcome::Inserted
                );
            }
        }
        for kind in [
            StatisticsMoneyKind::Valuation,
            StatisticsMoneyKind::WalletDebit,
        ] {
            assert_eq!(
                StatisticsRepository::ingest_money_source(&database, 1001, kind, 121006)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Existing
            );
            assert_eq!(
                StatisticsRepository::ingest_money_usd(&database, 1001, kind, 121006)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Existing
            );
        }
        let rows = StatisticsRepository::money_rollups(&database, 120000, 180000, false)
            .await
            .unwrap();
        let global = rows
            .iter()
            .filter(|row| row.scope_type == "GLOBAL")
            .collect::<Vec<_>>();
        assert_eq!(global.len(), 3);
        assert_eq!(
            global
                .iter()
                .map(|row| row.pending_projection_count)
                .sum::<i64>(),
            0
        );
        let valuation_usd = global
            .iter()
            .find(|row| row.amount_kind == "VALUATION" && row.source_currency_code == "USD")
            .unwrap();
        assert_eq!(
            (
                valuation_usd.source_known_picos,
                valuation_usd.usd_known_picos
            ),
            (100, 100)
        );
        let valuation_eur = global
            .iter()
            .find(|row| row.amount_kind == "VALUATION" && row.source_currency_code == "EUR")
            .unwrap();
        assert_eq!(valuation_eur.unknown_amount_count, 1);
        assert_eq!(valuation_eur.usd_known_count, 0);
        let wallet = global
            .iter()
            .find(|row| row.amount_kind == "WALLET_DEBIT")
            .unwrap();
        assert_eq!(
            (wallet.source_known_picos, wallet.usd_known_picos),
            (50, 50)
        );
        let exact_valuation = StatisticsRepository::money_exact_totals(
            &database,
            120000,
            120001,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
        )
        .await
        .unwrap();
        assert_eq!(exact_valuation["USD"].usd_known_picos, 100);
        assert_eq!(exact_valuation["EUR"].unknown_amount_count, 1);
        assert_eq!(
            exact_valuation["USD"].source_known_picos as i64,
            sqlite_fact_scalar(
                &database,
                "SELECT COALESCE(SUM(c.adjusted_subtotal_picos),0) AS value FROM cost_component c JOIN request_execution_component e ON e.request_record_id=c.request_record_id AND e.component_ordinal=c.component_ordinal WHERE c.request_record_id=1001 AND e.model_id=10"
            )
        );
        assert_eq!(
            exact_valuation["USD"].usd_known_picos as i64,
            sqlite_fact_scalar(
                &database,
                "SELECT COALESCE(SUM(u.usd_amount_picos),0) AS value FROM cost_usd_component u JOIN request_execution_component e ON e.request_record_id=u.request_record_id AND e.component_ordinal=u.component_ordinal WHERE u.request_record_id=1001 AND u.amount_kind='VALUATION' AND e.model_id=10"
            )
        );
        let exact_wallet = StatisticsRepository::money_exact_totals(
            &database,
            120000,
            120001,
            StatisticsFilters::default(),
            MoneyMetric::WalletDebit,
        )
        .await
        .unwrap();
        assert_eq!(exact_wallet["USD"].usd_known_picos, 50);
        assert_eq!(
            exact_wallet["USD"].source_known_picos as i64,
            sqlite_fact_scalar(
                &database,
                "SELECT -amount_picos AS value FROM credit_transaction WHERE request_record_id=1001 AND kind='COST_DEBIT'"
            )
        );
        assert_eq!(
            exact_wallet["USD"].usd_known_picos as i64,
            sqlite_fact_scalar(
                &database,
                "SELECT COALESCE(SUM(usd_amount_picos),0) AS value FROM cost_usd_component WHERE request_record_id=1001 AND amount_kind='WALLET_DEBIT'"
            )
        );
        let historical_cost = StatisticsRepository::money_exact_totals(
            &database,
            0,
            86_400_000,
            StatisticsFilters::default(),
            MoneyMetric::Cost,
        )
        .await
        .unwrap();
        assert_eq!(
            historical_cost
                .values()
                .map(|row| row.unclassified_count)
                .sum::<u64>(),
            2
        );
        assert_eq!(
            historical_cost
                .values()
                .map(|row| row.usd_known_picos)
                .sum::<i128>(),
            0
        );
        let wallet_filtered = StatisticsRepository::money_rollups_filtered(
            &database,
            120000,
            180000,
            false,
            StatisticsFilters {
                provider_id: Some(1),
                wallet: WalletFilter::Debit,
                cost: CostFilter::Unclassified,
                ..Default::default()
            },
            StatisticsMoneyKind::WalletDebit,
        )
        .await
        .unwrap();
        assert_eq!(wallet_filtered.len(), 1);
        assert_eq!(wallet_filtered[0].usd_known_picos, 50);
        assert!(
            StatisticsRepository::money_rollups_filtered(
                &database,
                120000,
                180000,
                false,
                StatisticsFilters {
                    cost: CostFilter::Included,
                    ..Default::default()
                },
                StatisticsMoneyKind::Valuation,
            )
            .await
            .unwrap()
            .is_empty()
        );
        assert_eq!(
            StatisticsRepository::money_rollups(&database, 0, 86_400_000, true)
                .await
                .unwrap()
                .len(),
            rows.len()
        );
        assert!(database.execute_batch("UPDATE statistics_money_minute SET source_known_picos=source_known_picos+9223372036854775807 WHERE scope_type='GLOBAL' AND amount_kind='WALLET_DEBIT'").await.is_err());
        StatisticsRepository::ingest_money_source(
            &database,
            1002,
            StatisticsMoneyKind::Valuation,
            121010,
        )
        .await
        .unwrap();
        QueryV2Repository::ensure_usd_projection(&database, 1002, 121011)
            .await
            .unwrap();
        StatisticsRepository::ingest_money_usd(
            &database,
            1002,
            StatisticsMoneyKind::Valuation,
            121012,
        )
        .await
        .unwrap();
        let missing_fx = StatisticsRepository::money_exact_totals(
            &database,
            119000,
            119001,
            StatisticsFilters::default(),
            MoneyMetric::Valuation,
        )
        .await
        .unwrap();
        assert_eq!(
            (
                missing_fx["EUR"].source_known_picos,
                missing_fx["EUR"].missing_fx_count,
                missing_fx["EUR"].usd_known_count
            ),
            (200, 1, 0)
        );
        database.runtime().close_and_drain().await;
    }
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_statistics_rollups_match_retained_facts_and_usd_arrival() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_home_usage_accounting_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    database
        .execute_batch(FIXTURE_SQL.replace("X'", "'\\x"))
        .await
        .unwrap();
    database.execute_batch(WALLET_SQL).await.unwrap();
    assert_eq!(
        StatisticsRepository::ingest_request_participation(&database, 1001, 121000)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    assert_eq!(
        StatisticsRepository::ingest_usage(&database, 1001, 121000)
            .await
            .unwrap(),
        StatisticsIngestOutcome::Inserted
    );
    for kind in [
        StatisticsMoneyKind::Valuation,
        StatisticsMoneyKind::WalletDebit,
    ] {
        assert_eq!(
            StatisticsRepository::ingest_money_source(&database, 1001, kind, 121000)
                .await
                .unwrap(),
            StatisticsIngestOutcome::Inserted
        );
    }
    QueryV2Repository::ensure_usd_projection(&database, 1001, 121001)
        .await
        .unwrap();
    for kind in [
        StatisticsMoneyKind::Valuation,
        StatisticsMoneyKind::WalletDebit,
    ] {
        assert_eq!(
            StatisticsRepository::ingest_money_usd(&database, 1001, kind, 121002)
                .await
                .unwrap(),
            StatisticsIngestOutcome::Inserted
        );
    }
    let requests = StatisticsRepository::request_rollups_filtered(
        &database,
        120000,
        180000,
        false,
        StatisticsFilters::default(),
    )
    .await
    .unwrap();
    assert_eq!(requests.iter().map(|row| row.request_count).sum::<i64>(), 1);
    let usage = StatisticsRepository::usage_rollups_filtered(
        &database,
        120000,
        180000,
        false,
        StatisticsFilters::default(),
    )
    .await
    .unwrap();
    assert_eq!(usage.iter().map(|row| row.uncached_sum).sum::<i64>(), 10);
    let money = StatisticsRepository::money_rollups(&database, 120000, 180000, false)
        .await
        .unwrap();
    let global = money
        .iter()
        .filter(|row| row.scope_type == "GLOBAL")
        .collect::<Vec<_>>();
    assert_eq!(
        global
            .iter()
            .map(|row| row.pending_projection_count)
            .sum::<i64>(),
        0
    );
    assert_eq!(
        global
            .iter()
            .filter(|row| row.amount_kind == "VALUATION")
            .map(|row| row.usd_known_picos)
            .sum::<i64>(),
        100
    );
    assert_eq!(
        global
            .iter()
            .filter(|row| row.amount_kind == "WALLET_DEBIT")
            .map(|row| row.usd_known_picos)
            .sum::<i64>(),
        50
    );
    assert_eq!(
        StatisticsRepository::request_exact_totals(
            &database,
            120000,
            120001,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .success_count,
        1
    );
    assert_eq!(
        StatisticsRepository::usage_exact_totals(
            &database,
            120000,
            120001,
            StatisticsFilters::default()
        )
        .await
        .unwrap()
        .uncached_input
        .known_sum,
        10
    );
    assert_eq!(
        StatisticsRepository::money_exact_totals(
            &database,
            120000,
            120001,
            StatisticsFilters::default(),
            MoneyMetric::WalletDebit
        )
        .await
        .unwrap()["USD"]
            .usd_known_picos,
        50
    );
    database.runtime().close_and_drain().await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 CYDER_TEST_POSTGRES_URL database"]
async fn postgres17_retained_free_v2_zero_stays_unknown() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated PostgreSQL URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_home_usage_accounting_test",
        "postgres",
    );
    let database = TestDatabase::new_postgres(&url).await;
    database
        .execute_batch(
            FIXTURE_SQL
                .replace(
                    "(1001,0,'RATED','METERED','CONVERSATION','USD',100,100)",
                    "(1001,0,'NOT_BILLABLE','FREE','CONVERSATION','USD',0,0)",
                )
                .replace("X'", "'\\x"),
        )
        .await
        .unwrap();
    database.execute_batch("INSERT INTO cost_usd_fact(request_record_id,schema_version,source_coverage,usd_amount_picos,input_fingerprint,canonical_sha256,capture_source,created_at,amount_kind)
        VALUES(1001,2,'PARTIAL',NULL,decode('40','hex'),decode('41','hex'),'LEGACY',120010,'VALUATION');
        INSERT INTO cost_usd_component(request_record_id,component_ordinal,source_currency_code,source_amount_picos,usd_amount_picos,amount_kind)
        VALUES(1001,0,'USD',0,0,'VALUATION'),(1001,1,'EUR',NULL,NULL,'VALUATION');").await.unwrap();
    StatisticsRepository::ingest_money_source(
        &database,
        1001,
        StatisticsMoneyKind::Valuation,
        121000,
    )
    .await
    .unwrap();
    StatisticsRepository::ingest_money_usd(&database, 1001, StatisticsMoneyKind::Valuation, 121001)
        .await
        .unwrap();
    let result = StatisticsRepository::money_exact_totals(
        &database,
        120000,
        120001,
        StatisticsFilters {
            model_id: Some(10),
            ..Default::default()
        },
        MoneyMetric::Valuation,
    )
    .await
    .unwrap();
    assert_eq!(
        (
            result["USD"].source_known_count,
            result["USD"].usd_known_count,
            result["USD"].unknown_amount_count
        ),
        (0, 0, 1)
    );
    database.runtime().close_and_drain().await;
}
