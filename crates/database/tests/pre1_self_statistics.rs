#[path = "pre1_self_statistics/read.rs"]
mod read;

#[path = "fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
mod baseline;
#[path = "fixtures/user_login_baseline/mod.rs"]
#[allow(dead_code)]
mod login;
#[path = "fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

use cyder_database::{
    CandidateFailure, TestDatabase,
    catalog_v2::CatalogV2Repository,
    query_v2::QueryV2Repository,
    runtime::DatabaseBackendKind,
    startup::StartupDatabaseConnection,
    statistics::{STATISTICS_SCHEMA_EPOCH, StatisticsIngestOutcome, StatisticsRepository},
    terminal_v19::TerminalRequestInputV19,
    terminal_v20::{TerminalRequestInputV20, TerminalStoreV20},
};
use cyder_domain::{
    credit::AccountCurrency,
    request_evidence::{
        v19::{EvidenceEnvelopeV19, EvidenceEnvelopeV19Input},
        v20::{EvidenceEnvelopeV20, EvidenceEnvelopeV20Input},
    },
    user::UserIdentity,
};
use diesel::{Connection, connection::SimpleConnection};
use std::time::Duration;

use baseline::accounting::snapshot::rows;

const PG_DATABASE: &str = "cyder_pre1_self_statistics_test";
const NOW: i64 = 1_800_000_000_000;
const VERIFIER: &str = "$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00";

fn start(database: &TestDatabase) -> Result<(), String> {
    StartupDatabaseConnection::establish_with_id_generator_and_currency(
        database.database_url(),
        Duration::from_secs(5),
        database.runtime().id_generator(),
        AccountCurrency::Usd,
    )
    .map(|_| ())
    .map_err(|error| error.to_string())
}

fn scalar(database: &TestDatabase, sql: &str) -> i64 {
    rows(database, sql)[0].parse().unwrap()
}

async fn install_21(
    database: &TestDatabase,
) -> (
    TerminalRequestInputV19,
    Vec<cyder_database::terminal_v18::TerminalRequestInputV18>,
) {
    let sources = baseline::seed(database).await;
    let graph = transition::v19::seed(database, &sources).await;
    assert!(transition::apply(database, false).unwrap());
    database
        .execute_batch(format!(
            "UPDATE manager_credential SET password_verifier='{VERIFIER}'"
        ))
        .await
        .unwrap();
    assert!(
        database
            .apply_candidate_user_login(AccountCurrency::Usd, NOW, CandidateFailure::None)
            .unwrap()
    );
    let assets = match database.backend() {
        DatabaseBackendKind::Sqlite => [
            (
                "20260929120000",
                include_str!(
                    "../migrations/sqlite_r102/2026-09-29-120000_user_console_phase2/up.sql"
                ),
            ),
            (
                "20260930120000",
                include_str!(
                    "../migrations/sqlite_r102/2026-09-30-120000_sensitive_content/up.sql"
                ),
            ),
            (
                "20261001120000",
                include_str!("../migrations/sqlite_r102/2026-10-01-120000_user_roles/up.sql"),
            ),
        ],
        DatabaseBackendKind::Postgres => [
            (
                "20260929120000",
                include_str!(
                    "../migrations/postgres_r102/2026-09-29-120000_user_console_phase2/up.sql"
                ),
            ),
            (
                "20260930120000",
                include_str!(
                    "../migrations/postgres_r102/2026-09-30-120000_sensitive_content/up.sql"
                ),
            ),
            (
                "20261001120000",
                include_str!("../migrations/postgres_r102/2026-10-01-120000_user_roles/up.sql"),
            ),
        ],
    };
    let sql = assets
        .iter()
        .map(|(version, sql)| {
            format!("{sql}\nINSERT INTO __diesel_schema_migrations(version) VALUES('{version}');")
        })
        .collect::<Vec<_>>()
        .join("\n");
    match database.backend() {
        DatabaseBackendKind::Sqlite => {
            let mut conn = diesel::SqliteConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!("PRAGMA foreign_keys=OFF; PRAGMA legacy_alter_table=ON; BEGIN IMMEDIATE; {sql} COMMIT; PRAGMA legacy_alter_table=OFF; PRAGMA foreign_keys=ON;")).unwrap();
            assert_eq!(
                scalar(
                    database,
                    "SELECT CAST(COUNT(*) AS TEXT) AS value FROM pragma_foreign_key_check"
                ),
                0
            );
        }
        DatabaseBackendKind::Postgres => {
            let mut conn = diesel::PgConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!("BEGIN; {sql} COMMIT;"))
                .unwrap();
        }
    }
    assert_eq!(baseline::markers(database).len(), 21);
    assert_eq!(
        database.statistics_schema_epoch(),
        1,
        "the pinned historical boundary remains epoch 1 until migration 22"
    );
    (graph, sources)
}

fn native(graph: TerminalRequestInputV19, database: &TestDatabase) -> TerminalRequestInputV20 {
    let identity=rows(database, "SELECT CAST(u.id AS TEXT)||':'||u.username AS value FROM users u JOIN api_key k ON k.user_id=u.id WHERE k.id=50")[0].clone();
    let (id, name) = identity.split_once(':').unwrap();
    let source = &graph.envelope;
    let envelope = EvidenceEnvelopeV20::try_new(EvidenceEnvelopeV20Input {
        user_identity: UserIdentity::try_new(id.parse::<i64>().unwrap(), name).unwrap(),
        graph: EvidenceEnvelopeV19Input {
            request_record: source.request_record().clone(),
            usage_fact: source.usage_fact().clone(),
            rating_context: source.rating_context().cloned(),
            cost_fact: source.cost_fact().cloned(),
            terminal_credit: source.terminal_credit().cloned(),
            diagnostics: source.diagnostics().to_vec(),
            artifact_initial_manifests: source.artifact_initial_manifests().to_vec(),
        },
    })
    .unwrap();
    TerminalRequestInputV20 {
        graph,
        envelope,
        sensitive_content_summary: None,
    }
}

async fn drain(database: &TestDatabase, batch: usize) {
    for tick in 0..100 {
        StatisticsRepository::scan_rebuild_batch(database, batch, NOW + tick)
            .await
            .unwrap();
        let work = StatisticsRepository::pending_items(database, batch)
            .await
            .unwrap();
        for item in &work {
            assert_ne!(
                StatisticsRepository::ingest_pending_item(database, item, NOW + tick)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Pending,
                "{item:?}"
            );
        }
        StatisticsRepository::complete_rebuild_if_drained(database, NOW + tick)
            .await
            .unwrap();
        let status = StatisticsRepository::projection_status(database)
            .await
            .unwrap();
        if status.rebuild_status == "COMPLETED" && status.pending_count == 0 {
            return;
        }
    }
    panic!("bounded statistics work did not drain");
}

fn source_snapshot(
    database: &TestDatabase,
) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    login::source_graph(database)
        .into_iter()
        .filter(|(table, _)| {
            !table.starts_with("statistics_")
                && !table.starts_with("operation_audit")
                && !table.starts_with("operations_")
        })
        .collect()
}

async fn assert_upgrade_and_rebuild(database: &TestDatabase) {
    let (retained, sources) = install_21(database).await;
    drain(database, 2).await;
    let old = StatisticsRepository::lifetime(database).await.unwrap();
    assert!(old.request_count > 0);
    let before = source_snapshot(database);
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    assert_eq!(STATISTICS_SCHEMA_EPOCH, 3);
    assert_eq!(database.statistics_schema_epoch(), 3);
    assert_eq!(baseline::markers(database).len(), 25);
    assert_eq!(
        baseline::markers(database).last().unwrap(),
        "20261004090000"
    );
    assert_eq!(source_snapshot(database), before);
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM statistics_ingest_state"
        ),
        0
    );
    assert_eq!(
        StatisticsRepository::lifetime(database)
            .await
            .unwrap()
            .request_count,
        0
    );
    assert_eq!(
        StatisticsRepository::projection_status(database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    assert!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM request_record WHERE evidence_schema_version=19 AND user_id>0 AND username_snapshot IS NULL"
        ) > 0
    );
    drain(database, 1).await;
    assert_eq!(StatisticsRepository::lifetime(database).await.unwrap(), old);
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(SUM(request_count) AS TEXT) AS value FROM statistics_self_day"
        ),
        old.request_count
    );
    for user in rows(
        database,
        "SELECT DISTINCT CAST(user_id AS TEXT) AS value FROM request_record",
    ) {
        let actual = scalar(
            database,
            &format!(
                "SELECT CAST(COALESCE(SUM(-t.amount_picos),0) AS TEXT) AS value FROM credit_transaction t JOIN request_record r ON r.record_id=t.request_record_id WHERE t.kind='COST_DEBIT' AND r.user_id={user}"
            ),
        );
        assert_eq!(
            scalar(
                database,
                &format!(
                    "SELECT CAST(COALESCE(SUM(wallet_debit_picos),0) AS TEXT) AS value FROM statistics_self_day WHERE user_id={user}"
                )
            ),
            actual
        );
    }
    assert_eq!(source_snapshot(database), before);
    // The production V20/terminal and immutable USD writers now publish epoch 3.
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let graph = transition::v19::input(
        sources
            .iter()
            .find(|source| source.record_id == 1004)
            .unwrap(),
        &profile,
        2002,
    );
    let receipt = native(graph, database);
    TerminalStoreV20::persist(database, receipt.clone())
        .await
        .unwrap();
    let marker = rows(
        database,
        "SELECT family||':'||amount_kind||':'||CAST(schema_epoch AS TEXT) AS value FROM statistics_ingest_state WHERE request_record_id=2002 ORDER BY family,amount_kind",
    );
    assert_eq!(
        marker,
        [
            "MONEY:VALUATION_SOURCE:3",
            "MONEY:WALLET_SOURCE:3",
            "REQUEST:NONE:3",
            "USAGE:NONE:3"
        ]
    );
    QueryV2Repository::ensure_usd_projection(database, 2002, NOW + 200)
        .await
        .unwrap();
    assert_eq!(
        rows(
            database,
            "SELECT amount_kind||':'||CAST(schema_epoch AS TEXT) AS value FROM statistics_ingest_state WHERE request_record_id=2002 AND amount_kind IN ('VALUATION_USD','WALLET_USD') ORDER BY amount_kind"
        ),
        ["VALUATION_USD:3", "WALLET_USD:3"]
    );
    let after_native = source_snapshot(database);
    drain(database, 2).await;
    let projected = rows(
        database,
        "SELECT CAST(request_count AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day ORDER BY user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,bucket_start_ms",
    );
    drain(database, 2).await;
    assert_eq!(
        rows(
            database,
            "SELECT CAST(request_count AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day ORDER BY user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,bucket_start_ms"
        ),
        projected
    );
    assert_eq!(source_snapshot(database), after_native);
    assert_eq!(
        StatisticsRepository::lifetime(database)
            .await
            .unwrap()
            .request_count,
        old.request_count + 1
    );
    let digest_sql = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "SELECT lower(hex(evidence_content_sha256)) AS value FROM request_record WHERE record_id=2001"
        }
        DatabaseBackendKind::Postgres => {
            "SELECT encode(evidence_content_sha256,'hex') AS value FROM request_record WHERE record_id=2001"
        }
    };
    assert_eq!(
        rows(database, digest_sql),
        [retained.envelope.content_digest().to_owned()]
    );
    database.runtime().close_and_drain().await;
}

fn projection_snapshot(
    database: &TestDatabase,
) -> std::collections::BTreeMap<String, (Vec<String>, Vec<String>)> {
    login::source_graph(database)
        .into_iter()
        .filter(|(table, _)| table.starts_with("statistics_"))
        .collect()
}

async fn fault(database: &TestDatabase, enabled: bool) {
    let sql = match (database.backend(), enabled) {
        (DatabaseBackendKind::Sqlite, true) => {
            "CREATE TRIGGER self_statistics_test_failure BEFORE INSERT ON statistics_self_day BEGIN SELECT RAISE(ABORT,'injected self day failure'); END;"
        }
        (DatabaseBackendKind::Sqlite, false) => "DROP TRIGGER self_statistics_test_failure;",
        (DatabaseBackendKind::Postgres, true) => {
            "CREATE FUNCTION self_statistics_test_failure() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN RAISE EXCEPTION 'injected self day failure'; END $$; CREATE TRIGGER self_statistics_test_failure BEFORE INSERT ON statistics_self_day FOR EACH ROW EXECUTE FUNCTION self_statistics_test_failure();"
        }
        (DatabaseBackendKind::Postgres, false) => {
            "DROP TRIGGER self_statistics_test_failure ON statistics_self_day; DROP FUNCTION self_statistics_test_failure();"
        }
    };
    database.execute_batch(sql).await.unwrap();
}

async fn assert_atomic_families_and_restart(database: &TestDatabase) {
    install_21(database).await;
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    StatisticsRepository::scan_rebuild_batch(database, 500, NOW)
        .await
        .unwrap();
    let before = projection_snapshot(database);
    let facts = source_snapshot(database);
    fault(database, true).await;
    for (family, amount_kind) in [
        ("REQUEST", "NONE"),
        ("USAGE", "NONE"),
        ("MONEY", "WALLET_SOURCE"),
    ] {
        let item = cyder_database::statistics::StatisticsPendingItem {
            request_record_id: 2001,
            family: family.into(),
            amount_kind: amount_kind.into(),
        };
        assert!(
            StatisticsRepository::ingest_pending_item(database, &item, NOW + 1)
                .await
                .is_err(),
            "{item:?}"
        );
        assert_eq!(
            projection_snapshot(database),
            before,
            "marker, old projections and both personal buckets must roll back for {item:?}"
        );
        assert_eq!(source_snapshot(database), facts);
    }
    fault(database, false).await;
    let (first, duplicate, usage, wallet) = tokio::join!(
        StatisticsRepository::ingest_request_participation(database, 2001, NOW + 2),
        StatisticsRepository::ingest_request_participation(database, 2001, NOW + 2),
        StatisticsRepository::ingest_usage(database, 2001, NOW + 2),
        StatisticsRepository::ingest_money_source(
            database,
            2001,
            cyder_database::statistics::StatisticsMoneyKind::WalletDebit,
            NOW + 2
        ),
    );
    let requests = [first.unwrap(), duplicate.unwrap()];
    assert_eq!(
        requests
            .iter()
            .filter(|result| **result == StatisticsIngestOutcome::Inserted)
            .count(),
        1
    );
    assert_eq!(
        requests
            .iter()
            .filter(|result| **result == StatisticsIngestOutcome::Existing)
            .count(),
        1
    );
    assert_eq!(usage.unwrap(), StatisticsIngestOutcome::Inserted);
    assert_eq!(wallet.unwrap(), StatisticsIngestOutcome::Inserted);
    drain(database, 1).await;
    let fully_projected = rows(
        database,
        "SELECT CAST(request_count AS TEXT)||':'||CAST(uncached_sum AS TEXT)||':'||CAST(output_sum AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day ORDER BY user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,bucket_start_ms",
    );
    let old = StatisticsRepository::lifetime(database).await.unwrap();
    StatisticsRepository::start_full_rebuild(database, NOW + 10)
        .await
        .unwrap();
    StatisticsRepository::scan_rebuild_batch(database, 1, NOW + 11)
        .await
        .unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    database.runtime().close_and_drain().await;
    let reopened = cyder_database::runtime::DatabaseRuntime::connect(
        database.database_url(),
        5,
        cyder_database::DatabaseIoConfig::default(),
        database.runtime().id_generator().clone(),
    )
    .await
    .unwrap();
    for tick in 0..100 {
        StatisticsRepository::scan_rebuild_batch(&reopened, 1, NOW + 20 + tick)
            .await
            .unwrap();
        for item in StatisticsRepository::pending_items(&reopened, 2)
            .await
            .unwrap()
        {
            assert_ne!(
                StatisticsRepository::ingest_pending_item(&reopened, &item, NOW + 20 + tick)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Pending
            );
        }
        StatisticsRepository::complete_rebuild_if_drained(&reopened, NOW + 20 + tick)
            .await
            .unwrap();
        let status = StatisticsRepository::projection_status(&reopened)
            .await
            .unwrap();
        if status.rebuild_status == "COMPLETED" && status.pending_count == 0 {
            break;
        }
        assert!(tick < 99, "restarted bounded scan did not complete");
    }
    assert_eq!(
        StatisticsRepository::lifetime(&reopened).await.unwrap(),
        old
    );
    assert_eq!(
        rows(
            database,
            "SELECT CAST(request_count AS TEXT)||':'||CAST(uncached_sum AS TEXT)||':'||CAST(output_sum AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day ORDER BY user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation,bucket_start_ms"
        ),
        fully_projected
    );
    assert_eq!(source_snapshot(database), facts);
    reopened.close_and_drain().await;
}

async fn assert_migration_rollback(database: &TestDatabase) {
    install_21(database).await;
    drain(database, 2).await;
    let sources = source_snapshot(database);
    let projections = projection_snapshot(database);
    database
        .execute_batch("CREATE TABLE statistics_self_day(bogus BIGINT)")
        .await
        .unwrap();
    assert!(start(database).is_err());
    assert_eq!(baseline::markers(database).len(), 21);
    assert_eq!(source_snapshot(database), sources);
    let after = projection_snapshot(database)
        .into_iter()
        .filter(|(table, _)| table != "statistics_self_day")
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(
        after, projections,
        "DDL, six old tables, lifetime and epoch must roll back together"
    );
    database
        .execute_batch("DROP TABLE statistics_self_day")
        .await
        .unwrap();
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    assert_eq!(database.statistics_schema_epoch(), 3);
    assert_eq!(
        StatisticsRepository::projection_status(database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    drain(database, 1).await;
    assert_eq!(source_snapshot(database), sources);
    database.runtime().close_and_drain().await;
}

fn undispatched_logical(
    mut graph: TerminalRequestInputV19,
    name: &str,
    version: i64,
) -> TerminalRequestInputV19 {
    use cyder_domain::{
        request_evidence::{
            v17::{EvidenceTerminalStageV17, EvidenceTerminalStatusV17},
            v19::EvidenceEnvelopeV19,
        },
        usage::v2::RequestUsageFact,
    };
    let mut record = graph.envelope.request_record().clone();
    record.execution = None;
    record.terminal.status = EvidenceTerminalStatusV17::Cancelled;
    record.terminal.stage = EvidenceTerminalStageV17::PreDispatch;
    record.terminal.downstream_formed = false;
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: record,
        usage_fact: RequestUsageFact::not_applicable(),
        rating_context: None,
        cost_fact: None,
        terminal_credit: None,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph.billing_profiles.clear();
    graph.channel = None;
    graph.logical_model_id = Some(9001);
    graph.logical_model_version_id = Some(version);
    graph.requested_model_namespace = "LOGICAL".into();
    graph.requested_model_name = name.into();
    graph.base_requested_model_name = Some(name.into());
    graph.visibility = "not_visible".into();
    graph.upstream_outcome = "NOT_DISPATCHED".into();
    graph.actual_response_mode = "NOT_FORMED".into();
    graph.upstream_http_status = None;
    graph.downstream_http_status = None;
    graph.upstream_request_sent_after_ms = None;
    graph.first_response_body_after_ms = None;
    graph.first_token_after_ms = None;
    graph.upstream_request_sent_at = None;
    graph.upstream_response_headers_after_ms = None;
    graph.upstream_first_body_chunk_after_ms = None;
    graph.max_upstream_response_idle_ms = None;
    graph.error_code = Some("REQUEST_CANCELLED".into());
    graph
}

async fn assert_frozen_logical_order_and_missing_primary(database: &TestDatabase) {
    let (_, sources) = install_21(database).await;
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    database.execute_batch("BEGIN; INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(9001,9002,'frozen-old',0,1,1); INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9002,9001,1,'frozen-old',10,TRUE,'FOLLOW_TARGET',1); COMMIT;").await.unwrap();
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let source = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let old = undispatched_logical(
        transition::v19::input(source, &profile, 4101),
        "frozen-old",
        9002,
    );
    TerminalStoreV20::persist(database, native(old, database))
        .await
        .unwrap();
    database.execute_batch("BEGIN; INSERT INTO logical_model_version(id,logical_model_id,version_no,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(9003,9001,2,'frozen-new',22,TRUE,'FOLLOW_TARGET',2); UPDATE logical_model SET current_version_id=9003,current_public_name='frozen-new',revision=revision+1,updated_at=2 WHERE id=9001; COMMIT;").await.unwrap();
    let new = undispatched_logical(
        transition::v19::input(source, &profile, 4102),
        "frozen-new",
        9003,
    );
    TerminalStoreV20::persist(database, native(new, database))
        .await
        .unwrap();
    let facts = source_snapshot(database);
    // Equal evidence time uses request ID, even if the newest request is ingested first.
    for id in [4102, 4101] {
        for (family, amount_kind) in [
            ("REQUEST", "NONE"),
            ("USAGE", "NONE"),
            ("MONEY", "WALLET_SOURCE"),
        ] {
            let item = cyder_database::statistics::StatisticsPendingItem {
                request_record_id: id,
                family: family.into(),
                amount_kind: amount_kind.into(),
            };
            assert_eq!(
                StatisticsRepository::ingest_pending_item(database, &item, NOW)
                    .await
                    .unwrap(),
                StatisticsIngestOutcome::Inserted
            );
        }
    }
    let expected = vec!["0:9001:LOGICAL:frozen-new:4102:2:2:0:0:2".to_owned()];
    let query = "SELECT CAST(primary_model_id AS TEXT)||':'||CAST(logical_model_id AS TEXT)||':'||call_kind||':'||logical_label||':'||CAST(label_request_record_id AS TEXT)||':'||CAST(request_count AS TEXT)||':'||CAST(cancelled_count AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day WHERE logical_model_id=9001";
    assert_eq!(
        rows(database, query),
        expected,
        "known Logical does not imply an executed current physical target or a known zero debit"
    );
    StatisticsRepository::start_full_rebuild(database, NOW + 10)
        .await
        .unwrap();
    drain(database, 1).await;
    assert_eq!(
        rows(database, query),
        expected,
        "rebuild label ordering must match reversed live ingest"
    );
    assert_eq!(source_snapshot(database), facts);
    // Unknown sentinel IDs cannot be confused with a real positive model.
    assert!(
        database
            .execute_batch(
                "UPDATE statistics_self_day SET primary_model_id=-1 WHERE logical_model_id=9001"
            )
            .await
            .is_err()
    );
    assert!(database.execute_batch("UPDATE statistics_self_day SET call_kind='PHYSICAL_DIRECT' WHERE logical_model_id=9001").await.is_err());
    database.runtime().close_and_drain().await;
}

async fn assert_empty_current(database: &TestDatabase) {
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    assert_eq!(baseline::markers(database).len(), 25);
    let before = StatisticsRepository::projection_status(database)
        .await
        .unwrap();
    assert_eq!(before.mode(), "BUILDING");
    assert_eq!(before.data_updated_at, None);
    let progress = StatisticsRepository::scan_rebuild_batch(database, 500, NOW)
        .await
        .unwrap();
    assert_eq!(progress.scanned, 0);
    assert!(progress.reached_upper_bound);
    assert_eq!(
        StatisticsRepository::projection_status(database)
            .await
            .unwrap()
            .mode(),
        "READY"
    );
    assert_eq!(
        StatisticsRepository::lifetime(database)
            .await
            .unwrap()
            .request_count,
        0
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM statistics_self_minute"
        ),
        0
    );
    database.runtime().close_and_drain().await;
}

fn rerate_usage(
    mut graph: TerminalRequestInputV19,
    card: &cyder_domain::cost::rating::v5::FrozenRateCardAny,
    input: Option<u64>,
    output: Option<u64>,
) -> TerminalRequestInputV19 {
    use cyder_domain::{
        cost::rating::v6::{
            FrozenComponentPricingV1, FrozenValuationPrice, RatingContextV5, rate_cost_fact_v6,
        },
        credit::settlement_v3::{CreditSettlementAccountV3, TerminalCreditSettlementDraftV3},
        usage::v2::{
            RequestUsageObservation, TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD,
            UsageAccountingRole, UsageComponentObservation, UsageFactFinality,
            UsageObservationSemantics, UsageProducerProfileV2, UsageQuantitySource,
            UsageUnknownReason,
        },
    };
    let original = graph.envelope.rating_context().unwrap();
    let mut components = original.components().to_vec();
    components[0].profile.profile_version_id = 8004;
    components[0].profile.rate_card_id = Some(9000);
    components[0].pricing = FrozenComponentPricingV1::Ready(FrozenValuationPrice {
        rate_card: card.clone(),
        adjustment: None,
        dispatch_price_issues: vec![],
    });
    let rating = RatingContextV5::try_new(
        original.request_id(),
        original.pricing_at(),
        original.account_currency().cloned(),
        components,
    )
    .unwrap();
    graph.billing_profiles[0].profile_version_id = 8004;
    let mut component = UsageComponentObservation::new(
        rating.components()[0].identity.clone(),
        UsageProducerProfileV2::OpenAiConversation,
    )
    .unwrap();
    for (key, quantity) in [
        (TOKEN_INPUT_STANDARD, input),
        (TOKEN_OUTPUT_STANDARD, output),
    ] {
        if let Some(quantity) = quantity {
            component
                .observe_quantity(
                    key,
                    quantity,
                    UsageQuantitySource::ProviderReported,
                    UsageAccountingRole::Chargeable,
                    UsageObservationSemantics::TerminalAbsolute,
                )
                .unwrap();
        } else {
            component
                .mark_unknown(
                    key,
                    UsageAccountingRole::Chargeable,
                    UsageUnknownReason::NotObserved,
                )
                .unwrap();
        }
    }
    component.observe_terminal();
    let mut observation = RequestUsageObservation::default();
    observation.add_component(component).unwrap();
    let usage = observation.freeze(UsageFactFinality::Final).unwrap();
    let cost = rate_cost_fact_v6(&usage, &rating).unwrap();
    let terminal = TerminalCreditSettlementDraftV3::from_cost_fact(
        &cost,
        &rating,
        Some(CreditSettlementAccountV3 {
            api_key_id: 50,
            credit_account_id: 70,
            account_currency: AccountCurrency::Usd,
        }),
    )
    .unwrap();
    graph.envelope = EvidenceEnvelopeV19::try_new(EvidenceEnvelopeV19Input {
        request_record: graph.envelope.request_record().clone(),
        usage_fact: usage,
        rating_context: Some(rating),
        cost_fact: Some(cost),
        terminal_credit: terminal,
        diagnostics: vec![],
        artifact_initial_manifests: vec![],
    })
    .unwrap();
    graph
}

async fn token_priced_card(
    database: &TestDatabase,
) -> cyder_domain::cost::rating::v5::FrozenRateCardAny {
    use cyder_domain::{
        cost::{
            rate_card::{
                CurrencyCode,
                v2::{
                    PriceBandV2, PriceItemV2, PriceProfileV2, PriceSelectorV2, PricingPayloadV2,
                    RateCardAggregateV2, RateCardRootV2, RateCardVersionV2, UnitPriceV2,
                    ValidatedPricingPayloadV2,
                },
            },
            rating::{v4::FrozenRateCardV2, v5::FrozenRateCardAny},
        },
        model::BillingScene,
        usage::v2::{TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD},
    };
    let currency = CurrencyCode::parse("USD").unwrap();
    let payload = ValidatedPricingPayloadV2::try_new(
        BillingScene::Conversation,
        PricingPayloadV2 {
            standard: Some(PriceProfileV2 {
                tier_basis: None,
                base: PriceBandV2 {
                    min_basis_quantity: 0,
                    items: [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD]
                        .into_iter()
                        .map(|key| PriceItemV2 {
                            selector: PriceSelectorV2::Usage { key },
                            unit_price: UnitPriceV2::Flat {
                                amount_picos: 1,
                                pricing_quantity: 1,
                            },
                            charge_trigger: None,
                        })
                        .collect(),
                },
                tiers: vec![],
            }),
            scheduled: None,
        },
    )
    .unwrap();
    CatalogV2Repository::insert_rate_card(
        database,
        RateCardAggregateV2 {
            root: RateCardRootV2 {
                id: 9000,
                name_key: "personal-zero-test".into(),
                name: "Personal zero test".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: currency.clone(),
                archived_at: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV2 {
                id: 9001,
                rate_card_id: 9000,
                version_no: 1,
                effective_from: 1,
                pricing_schema_version: 2,
                pricing_payload: payload.canonical().into(),
                payload_hash: payload.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    database.execute_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8004,42,22,3,'WALLET_AND_COST',9000,3)").await.unwrap();
    FrozenRateCardAny::V2(
        FrozenRateCardV2::try_new(
            9000,
            9001,
            1,
            1,
            currency,
            payload,
            BillingScene::Conversation,
        )
        .unwrap(),
    )
}

async fn assert_tools_and_zero_wallet(database: &TestDatabase) {
    let (_, sources) = install_21(database).await;
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    drain(database, 2).await;
    database.execute_batch("BEGIN; INSERT INTO model_billing_profile_version(id,profile_id,model_id,version_no,billing_mode,rate_card_id,created_at) VALUES(8002,30,10,2,'WALLET_AND_COST',100,2),(8003,40,20,2,'WALLET_AND_COST',600,2); COMMIT;").await.unwrap();
    let mixed = sources
        .iter()
        .find(|source| source.record_id == 1003)
        .unwrap();
    let scheduled = sources
        .iter()
        .find(|source| source.record_id == 1004)
        .unwrap();
    let before = scalar(
        database,
        "SELECT CAST(SUM(uncached_sum) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=10",
    );
    let before_count = scalar(
        database,
        "SELECT CAST(SUM(request_count) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=10",
    );
    let before_wallet = scalar(
        database,
        "SELECT CAST(SUM(wallet_debit_picos) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=10",
    );
    let graph = transition::v19::mixed_input(database, mixed, scheduled, 4200).await;
    TerminalStoreV20::persist(database, native(graph, database))
        .await
        .unwrap();
    QueryV2Repository::ensure_usd_projection(database, 4200, NOW)
        .await
        .unwrap();
    drain(database, 2).await;
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(SUM(uncached_sum) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=10"
        ) - before,
        12,
        "primary 10 + hosted-tool 2 leaf tokens belong to one primary row"
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(SUM(request_count) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=10"
        ) - before_count,
        1
    );
    let debit = scalar(
        database,
        "SELECT CAST(-amount_picos AS TEXT) AS value FROM credit_transaction WHERE request_record_id=4200 AND kind='COST_DEBIT'",
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(SUM(wallet_debit_picos) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=10"
        ) - before_wallet,
        debit
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=20"
        ),
        0,
        "a tool does not become a personal primary model"
    );
    let profile = CatalogV2Repository::get_accounting_profile(database, 42)
        .await
        .unwrap();
    let card = token_priced_card(database).await;
    for (id, input, output, expected_status, known, unknown, partial) in [
        (4201, Some(0), Some(0), "SETTLED", 1, 0, 0),
        (4202, Some(0), None, "UNSETTLED", 0, 1, 0),
        (4203, Some(10), None, "PARTIALLY_SETTLED", 1, 0, 1),
        (4204, None, None, "UNSETTLED", 0, 1, 0),
    ] {
        let read = |column| {
            scalar(
                database,
                &format!(
                    "SELECT CAST(SUM({column}) AS TEXT) AS value FROM statistics_self_day WHERE primary_model_id=22"
                ),
            )
        };
        let before = (
            read("wallet_debit_picos"),
            read("wallet_known_count"),
            read("wallet_unknown_count"),
            read("wallet_partial_count"),
        );
        let graph = rerate_usage(
            transition::v19::input(scheduled, &profile, id),
            &card,
            input,
            output,
        );
        TerminalStoreV20::persist(database, native(graph, database))
            .await
            .unwrap();
        assert_eq!(
            rows(
                database,
                &format!(
                    "SELECT status AS value FROM credit_settlement WHERE request_record_id={id}"
                )
            ),
            [expected_status]
        );
        let debit = scalar(
            database,
            &format!(
                "SELECT CAST(COALESCE(SUM(-amount_picos),0) AS TEXT) AS value FROM credit_transaction WHERE request_record_id={id} AND kind='COST_DEBIT'"
            ),
        );
        assert_eq!(debit, if id == 4203 { 10 } else { 0 });
        if debit == 0 {
            assert_eq!(
                scalar(
                    database,
                    &format!(
                        "SELECT CAST(COUNT(*) AS TEXT) AS value FROM credit_transaction WHERE request_record_id={id} AND kind='COST_DEBIT'"
                    )
                ),
                0
            );
        }
        QueryV2Repository::ensure_usd_projection(database, id, NOW)
            .await
            .unwrap();
        drain(database, 2).await;
        assert_eq!(
            (
                read("wallet_debit_picos") - before.0,
                read("wallet_known_count") - before.1,
                read("wallet_unknown_count") - before.2,
                read("wallet_partial_count") - before.3
            ),
            (debit, known, unknown, partial)
        );
    }
    let facts = source_snapshot(database);
    let projected = projection_snapshot(database);
    drain(database, 1).await;
    assert_eq!(projection_snapshot(database), projected);
    assert_eq!(source_snapshot(database), facts);
    database.runtime().close_and_drain().await;
}

async fn assert_untrusted_owner(database: &TestDatabase) {
    install_21(database).await;
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    drain(database, 2).await;
    // Simulate malformed retained evidence with a valid but contradictory User.
    // The reader must not repair it by guessing the current Key's owner.
    let unique_digest = match database.backend() {
        DatabaseBackendKind::Sqlite => {
            "X'4343434343434343434343434343434343434343434343434343434343434343'"
        }
        DatabaseBackendKind::Postgres => {
            "decode('4343434343434343434343434343434343434343434343434343434343434343','hex')"
        }
    };
    let malformed = format!(
        "INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,evidence_schema_version,evidence_content_sha256,canonical_request_sha256) SELECT 4301,'00000000-0000-0000-0000-000000004301',(SELECT user_id FROM api_key WHERE id=60),api_key_id,api_key_version_id,api_key_credential_id,operation,downstream_protocol,requested_model_name,requested_model_namespace,requested_model_variant,status,terminal_stage,visibility,received_at,persisted_at,total_duration_ms,17,evidence_content_sha256,{unique_digest} FROM request_record WHERE record_id=1001"
    );
    assert!(
        database.execute_batch(malformed.clone()).await.is_err(),
        "the normal Schema also rejects conflicting owners"
    );
    // Only this owned fixture connection bypasses FK checks to emulate corruption.
    // The runtime that verifies the evidence keeps its normal constraints.
    match database.backend() {
        DatabaseBackendKind::Sqlite => {
            let mut conn = diesel::SqliteConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!("PRAGMA foreign_keys=OFF; BEGIN IMMEDIATE; {malformed}; COMMIT; PRAGMA foreign_keys=ON;")).unwrap();
        }
        DatabaseBackendKind::Postgres => {
            let mut conn = diesel::PgConnection::establish(database.database_url()).unwrap();
            conn.batch_execute(&format!(
                "BEGIN; SET LOCAL session_replication_role=replica; {malformed}; COMMIT;"
            ))
            .unwrap();
        }
    }
    let facts = source_snapshot(database);
    let projected = projection_snapshot(database);
    let error = StatisticsRepository::ingest_request_participation(database, 4301, NOW)
        .await
        .unwrap_err();
    assert!(
        format!("{error:?}").contains("personal statistics integrity"),
        "{error:?}"
    );
    assert_eq!(
        scalar(
            database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM statistics_ingest_state WHERE request_record_id=4301"
        ),
        0
    );
    assert_eq!(projection_snapshot(database), projected);
    assert_eq!(source_snapshot(database), facts);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_tools_and_zero_wallet_preserve_whole_request_coverage() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-tools.sqlite").await;
    assert_tools_and_zero_wallet(&database).await;
}

#[tokio::test]
async fn sqlite_untrusted_owner_is_rejected_without_personal_assignment() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-owner.sqlite").await;
    assert_untrusted_owner(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_tools_and_zero_wallet_preserve_whole_request_coverage() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_tools_and_zero_wallet(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_untrusted_owner_is_rejected_without_personal_assignment() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_untrusted_owner(&database).await;
}

async fn assert_fingerprint_conflict(database: &TestDatabase) {
    install_21(database).await;
    start(database).unwrap();
    database.refresh_statistics_schema_boundary();
    drain(database, 2).await;
    let wrong = match database.backend() {
        DatabaseBackendKind::Sqlite => "X'00'",
        DatabaseBackendKind::Postgres => "decode('00','hex')",
    };
    database.execute_batch(format!("UPDATE statistics_ingest_state SET source_fingerprint={wrong} WHERE request_record_id=2001 AND family IN ('REQUEST','USAGE')")).await.unwrap();
    let before = projection_snapshot(database);
    let facts = source_snapshot(database);
    assert!(
        StatisticsRepository::ingest_request_participation(database, 2001, NOW + 1)
            .await
            .is_err()
    );
    assert!(
        StatisticsRepository::ingest_usage(database, 2001, NOW + 1)
            .await
            .is_err()
    );
    assert_eq!(projection_snapshot(database), before);
    assert_eq!(source_snapshot(database), facts);
    database.runtime().close_and_drain().await;
}

#[tokio::test]
async fn sqlite_empty_current_schema_builds_without_fabricating_history() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-empty.sqlite").await;
    assert_empty_current(&database).await;
}

#[tokio::test]
async fn sqlite_fingerprint_conflicts_never_double_count_personal_or_operator_metrics() {
    let database =
        TestDatabase::new_sqlite_default("pre1-self-statistics-fingerprint.sqlite").await;
    assert_fingerprint_conflict(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_empty_current_schema_builds_without_fabricating_history() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_empty_current(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_fingerprint_conflicts_never_double_count_personal_or_operator_metrics() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_fingerprint_conflict(&database).await;
}

#[tokio::test]
async fn sqlite_failed_epoch2_migration_rolls_back_ddl_projection_and_state() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-rollback.sqlite").await;
    assert_migration_rollback(&database).await;
}

#[tokio::test]
async fn sqlite_frozen_logical_labels_survive_rebinding_and_reverse_ingest() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-labels.sqlite").await;
    assert_frozen_logical_order_and_missing_primary(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_failed_epoch2_migration_rolls_back_ddl_projection_and_state() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_migration_rollback(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_frozen_logical_labels_survive_rebinding_and_reverse_ingest() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_frozen_logical_order_and_missing_primary(&database).await;
}

#[tokio::test]
async fn sqlite_families_are_atomic_idempotent_and_resume_after_restart() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-atomic.sqlite").await;
    assert_atomic_families_and_restart(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_families_are_atomic_idempotent_and_resume_after_restart() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_atomic_families_and_restart(&database).await;
}

#[tokio::test]
async fn sqlite_epoch2_upgrade_and_history_rebuild_preserve_financial_facts() {
    let database = TestDatabase::new_sqlite_default("pre1-self-statistics-upgrade.sqlite").await;
    assert_upgrade_and_rebuild(&database).await;
}

#[tokio::test]
#[ignore = "requires dedicated loopback PostgreSQL 17 cyder_pre1_self_statistics_test"]
async fn postgres17_epoch2_upgrade_and_history_rebuild_preserve_financial_facts() {
    let url = baseline::accounting::dedicated_postgres_url(PG_DATABASE);
    TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
    let database = TestDatabase::new_postgres(&url).await;
    assert_upgrade_and_rebuild(&database).await;
}
