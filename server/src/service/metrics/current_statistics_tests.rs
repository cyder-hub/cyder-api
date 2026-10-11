//! Current-schema acceptance of the existing supervised Metrics worker.

#[path = "../../../../crates/database/tests/fixtures/user_foundation_baseline/mod.rs"]
#[allow(dead_code)]
pub(super) mod baseline;
#[path = "../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod transition;

use super::*;
use cyder_database::{TestDatabase, startup::StartupDatabaseConnection};
use cyder_domain::credit::AccountCurrency;

use baseline::accounting::snapshot::{finance, rows};

/// A bounded tick may defer work under parallel integration load. Exercise the
/// real worker until drained before asserting the complete historical view.
pub(crate) async fn drain_statistics_for_test(database: &TestDatabase, metrics: &MetricsService) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let tick = metrics.tick_statistics_worker().await;
        assert_eq!(tick.failed, 0, "{tick:?}");
        let status = StatisticsRepository::projection_status(database)
            .await
            .unwrap();
        if status.pending_count == 0 && status.mode() != "BUILDING" {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{status:?}");
        tokio::task::yield_now().await;
    }
}

pub(in crate::service) async fn current_test_database(name: &str) -> TestDatabase {
    let database = TestDatabase::new_sqlite_default(name).await;
    let sources = baseline::seed(&database).await;
    transition::v19::seed(&database, &sources).await;
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00'").await.unwrap();
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    database
}

#[tokio::test]
async fn epoch3_existing_worker_rebuilds_personal_history_and_drains_late_usd() {
    let database = TestDatabase::new_sqlite_default("metrics-personal-epoch3.sqlite").await;
    let sources = baseline::seed(&database).await;
    transition::v19::seed(&database, &sources).await;
    database.execute_batch("UPDATE manager_credential SET password_verifier='$argon2id$v=19$m=65536,t=3,p=4$cjEwM2ZpeHR1cmUtc2FsdA$lFnBotgnJ4vdftDBfxBvNZ1SjhkVqx2wmVIA2rXAI00'").await.unwrap();
    drop(
        StartupDatabaseConnection::establish_with_id_generator_and_currency(
            database.database_url(),
            std::time::Duration::from_secs(5),
            database.runtime().id_generator(),
            AccountCurrency::Usd,
        )
        .unwrap(),
    );
    database.refresh_statistics_schema_boundary();
    assert_eq!(database.statistics_schema_epoch(), 3);
    let original_facts = finance(&database);
    let metrics = MetricsService::new(database.runtime(), MetricsConfig::default());
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    drain_statistics_for_test(&database, &metrics).await;
    let lifetime = StatisticsRepository::lifetime(&database).await.unwrap();
    assert!(lifetime.request_count > 0);
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(SUM(request_count) AS TEXT) AS value FROM statistics_self_day"
        ),
        [lifetime.request_count.to_string()]
    );
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "LAGGING"
    );
    // Wallet SOURCE is already usable while the operator USD view is waiting.
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM statistics_ingest_state WHERE request_record_id=2001 AND family='MONEY' AND amount_kind='WALLET_SOURCE' AND schema_epoch=3 AND status='AWAITING_USD'"
        ),
        ["1"]
    );
    assert!(
        rows(
            &database,
            "SELECT CAST(SUM(wallet_debit_picos) AS TEXT) AS value FROM statistics_self_day"
        )[0]
        .parse::<i64>()
        .unwrap()
            > 0
    );
    assert_eq!(finance(&database), original_facts);
    QueryV2Repository::ensure_usd_projection(&database, 2001, 1_800_000_000_000)
        .await
        .unwrap();
    let with_usd = finance(&database);
    drain_statistics_for_test(&database, &metrics).await;
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "READY"
    );
    let personal = rows(
        &database,
        "SELECT CAST(request_count AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day ORDER BY bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation",
    );
    metrics.start_statistics_rebuild().await.unwrap();
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "BUILDING"
    );
    drain_statistics_for_test(&database, &metrics).await;
    assert_eq!(
        StatisticsRepository::projection_status(&database)
            .await
            .unwrap()
            .mode(),
        "READY"
    );
    assert_eq!(
        StatisticsRepository::lifetime(&database).await.unwrap(),
        lifetime
    );
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(request_count AS TEXT)||':'||CAST(wallet_debit_picos AS TEXT)||':'||CAST(wallet_known_count AS TEXT)||':'||CAST(wallet_unknown_count AS TEXT) AS value FROM statistics_self_day ORDER BY bucket_start_ms,user_id,api_key_id,primary_model_id,logical_model_id,call_kind,operation"
        ),
        personal
    );
    assert_eq!(finance(&database), with_usd);
    assert_eq!(
        rows(
            &database,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM statistics_ingest_state WHERE schema_epoch<>3"
        ),
        ["0"]
    );
    database.runtime().close_and_drain().await;
}
