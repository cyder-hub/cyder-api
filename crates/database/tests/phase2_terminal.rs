//! Native Current31 transaction behavior; all IDs and facts are owned fixtures.
use cyder_database::test_support::v24_terminal::{input, seed};
use cyder_database::{
    TestDatabase, catalog_v2::rate_card_json::v5::RateCardPricingRepositoryV5 as Cards,
    credit_account::v2::WalletRepositoryV2 as Wallets, terminal_v24::*,
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{ChargeTrigger, CurrencyCode, v2::PriceSelectorV2, v5::*},
        rating::{v22::*, v24::*},
    },
    fx::FxRatio,
    model::BillingScene,
    request_evidence::{v22::*, v23::*, v24::*, *},
    usage::{v2::*, v22::*},
};
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
use std::time::Duration;
async fn fresh_pg() -> TestDatabase {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").expect("owned phase2 PG17 URL");
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    TestDatabase::new_postgres(&url).await
}
fn id(n: i64) -> FactIdV22 {
    FactIdV22::try_new(n).unwrap()
}
#[derive(QueryableByName)]
struct Count {
    #[diesel(sql_type=BigInt)]
    count: i64,
}
fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    if db.database_url().starts_with("postgres") {
        diesel::sql_query(sql)
            .get_result::<Count>(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap()
            .count
    } else {
        diesel::sql_query(sql)
            .get_result::<Count>(
                &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
            )
            .unwrap()
            .count
    }
}
async fn atomic(db: TestDatabase) {
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let i = input(9001, AccountingMode::WalletAndCost, None);
    i.verify_first_write().unwrap();
    let original = Wallets::get(&db, 7).await.unwrap();
    for fault in [
        TerminalWriteFaultV24::AfterRoot,
        TerminalWriteFaultV24::AfterData,
        TerminalWriteFaultV24::AfterTool,
        TerminalWriteFaultV24::AfterArtifacts,
        TerminalWriteFaultV24::AfterAuxiliary,
        TerminalWriteFaultV24::AfterWallet,
        TerminalWriteFaultV24::AfterLedger,
    ] {
        assert!(
            matches!(
                TerminalStoreV24::persist_with_test_control(
                    &db,
                    i.clone(),
                    TerminalWriteControlV24::with_fault(fault)
                )
                .await,
                Err(TerminalStoreV24Error::InjectedFailure)
            ),
            "{fault:?}"
        );
        for table in [
            "request_record",
            "request_record_data",
            "request_record_tool",
            "request_artifact",
            "request_sensitive_content_summary",
        ] {
            assert_eq!(
                scalar(&db, &format!("SELECT COUNT(*) AS count FROM {table}")),
                0,
                "{fault:?} {table}"
            );
        }
        assert_eq!(
            scalar(
                &db,
                "SELECT COUNT(*) AS count FROM credit_transaction WHERE kind='COST_DEBIT'"
            ),
            0
        );
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), original);
    }
    let TerminalPersistOutcomeV24::Inserted(commit) =
        TerminalStoreV24::persist(&db, i.clone()).await.unwrap()
    else {
        panic!("first write")
    };
    assert_eq!(commit.persisted_at, 110);
    let stored =
        cyder_database::test_support::v24_terminal_read::load_terminal(&db, &commit.request_id)
            .await
            .unwrap();
    assert_eq!(stored.input().record.persisted_at, commit.persisted_at);
    assert_eq!(
        stored,
        *i.terminal(),
        "the committed immutable facts retain their preparation timestamp"
    );
    assert_eq!(stored.input().data.record_format_version, 24);
    assert_eq!(
        stored.input().record.request_source,
        RequestSourceV23::Standard
    );
    assert_eq!(
        stored.input().data.request_transform_status,
        TransformStatusV23::Unknown
    );
    assert_eq!(
        stored.input().data.response_transform_status,
        TransformStatusV23::Unknown
    );
    assert!(stored.input().data.diagnostic_json.is_none());
    assert_eq!(
        stored.input().data.billing_json,
        i.terminal().input().data.billing_json
    );
    assert_eq!(stored.input().artifacts, i.terminal().input().artifacts);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM request_sensitive_content_summary"
        ),
        1
    );
    let wallet = commit.wallet.unwrap();
    assert_eq!(wallet.amounts().available(), -5);
    assert_eq!(wallet.amounts().consumed(), 10);
    assert_eq!(wallet.revision(), 1);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id JOIN request_artifact a ON a.request_record_id=r.record_id WHERE d.primary_wallet_amount_picos=10 AND d.record_format_version=24"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE user_id=7 AND request_record_id=9001 AND amount_picos=-10 AND kind='COST_DEBIT'"
        ),
        1
    );
    // Reconciliation can change Artifact state after the immutable commit.
    // Retrying the request must not overwrite that independently owned state.
    let artifact_state_at = commit.persisted_at + 1;
    db.execute_batch(format!("UPDATE request_artifact SET object_state='MISSING',object_state_updated_at={artifact_state_at} WHERE request_record_id=9001")).await.unwrap();
    // A retried body may differ. Its two SQL identities return the committed result.
    let mut changed = i.terminal().input().clone();
    changed.record.requested_model_name = Some("different retry body".into());
    let retry = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(changed).unwrap(),
        i.rated().clone(),
        None,
        None,
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV24::Existing(_)
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM request_artifact WHERE request_record_id=9001 AND object_state='MISSING'"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT object_state_updated_at AS count FROM request_artifact WHERE request_record_id=9001"
        ),
        artifact_state_at
    );
    db.runtime().close_and_drain().await;
}
async fn lost_reply(db: TestDatabase) {
    seed(&db, AccountingMode::WalletOnly, true).await;
    let i = input(9010, AccountingMode::WalletOnly, None);
    assert!(matches!(
        TerminalStoreV24::persist_with_test_control(
            &db,
            i.clone(),
            TerminalWriteControlV24::with_fault(TerminalWriteFaultV24::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreV24Error::Persistence(
            cyder_database::error::PersistenceError::ResultChannelClosed
        ))
    ));
    let before = Wallets::get(&db, 7).await.unwrap();
    let TerminalPersistOutcomeV24::Existing(old) =
        TerminalStoreV24::persist(&db, i.clone()).await.unwrap()
    else {
        panic!("lost reply retry")
    };
    assert_eq!(old.wallet.unwrap(), before);
    let mut other = i.terminal().input().clone();
    other.record.record_id = id(9011);
    other.data.request_record_id = id(9011);
    for a in &mut other.artifacts {
        a.request_record_id = id(9011);
    }
    let conflict = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(other).unwrap(),
        i.rated().clone(),
        i.pricing().cloned().map(Box::new),
        None,
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, conflict).await,
        Err(TerminalStoreV24Error::IdempotencyConflict)
    ));
    let runtime = db.runtime();
    let mut tasks = vec![];
    for _ in 0..8 {
        let runtime = runtime.clone();
        let i = i.clone();
        tasks.push(tokio::spawn(async move {
            TerminalStoreV24::persist(&runtime, i).await
        }));
    }
    for t in tasks {
        assert!(matches!(
            t.await.unwrap().unwrap(),
            TerminalPersistOutcomeV24::Existing(_)
        ));
    }
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE request_record_id=9010"
        ),
        1
    );
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    db.runtime().close_and_drain().await;
}
async fn no_wallet(db: TestDatabase) {
    seed(&db, AccountingMode::CostOnly, false).await;
    let i = input(9020, AccountingMode::CostOnly, None);
    let TerminalPersistOutcomeV24::Inserted(c) =
        TerminalStoreV24::persist(&db, i.clone()).await.unwrap()
    else {
        panic!("first write")
    };
    assert!(c.wallet.is_none());
    let TerminalPersistOutcomeV24::Existing(c) = TerminalStoreV24::persist(&db, i).await.unwrap()
    else {
        panic!("retry")
    };
    assert!(c.wallet.is_none());
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_account WHERE user_id=7"
        ),
        0
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_atomic_rollback_and_exact_negative_debit() {
    atomic(TestDatabase::new_sqlite_default("terminal-atomic.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_native_committed_reply_loss_identity_conflict_and_concurrent_retries() {
    lost_reply(TestDatabase::new_sqlite_default("terminal-retry.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_native_non_wallet_commit_and_retry_do_not_require_a_wallet() {
    no_wallet(TestDatabase::new_sqlite_default("terminal-no-wallet.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_atomic_rollback_and_exact_negative_debit() {
    atomic(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_committed_reply_loss_identity_conflict_and_concurrent_retries() {
    lost_reply(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_non_wallet_commit_and_retry_do_not_require_a_wallet() {
    no_wallet(fresh_pg().await).await;
}

async fn adjustment_interleavings(db: TestDatabase) {
    use cyder_database::catalog_v2::{CatalogV2PersistenceError, CatalogV2Repository as Catalog};
    use cyder_domain::cost::rate_card::v2::PricingAdjustmentV2;
    seed(&db, AccountingMode::WalletAndCost, true).await;
    for id in [301, 300] {
        Catalog::insert_adjustment(
            &db,
            PricingAdjustmentV2 {
                id,
                model_id: 10,
                name: format!("Terminal {id}"),
                description: None,
                factor_ppm: 1_000_000,
                starts_at: 80,
                ends_at: 200,
                stopped_at: None,
                created_at: 1,
            },
        )
        .await
        .unwrap();
        if id == 301 {
            Catalog::delete_adjustment(&db, 301, 20).await.unwrap();
            assert!(matches!(
                TerminalStoreV24::persist(
                    &db,
                    input(9301, AccountingMode::WalletAndCost, Some((301, 1_000_000)))
                )
                .await,
                Err(TerminalStoreV24Error::HistoricalReference("adjustment"))
            ));
        }
    }
    let barrier = TerminalWriteBarrierV24::default();
    let runtime = db.runtime();
    let control = TerminalWriteControlV24::with_barrier(barrier.clone());
    let commit = tokio::spawn(async move {
        TerminalStoreV24::persist_with_test_control(
            &runtime,
            input(9300, AccountingMode::WalletAndCost, Some((300, 1_000_000))),
            control,
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(5), barrier.wait_until_locked())
        .await
        .unwrap();
    let runtime = db.runtime();
    let deletion = tokio::spawn(async move { Catalog::delete_adjustment(&runtime, 300, 20).await });
    // The barrier holds the actual common model lock. Release then await both
    // real operations; only their committed results establish the interleaving.
    barrier.release();
    assert!(matches!(
        commit.await.unwrap().unwrap(),
        TerminalPersistOutcomeV24::Inserted(_)
    ));
    assert!(matches!(
        deletion.await.unwrap(),
        Err(CatalogV2PersistenceError::InvalidBinding)
    ));
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM pricing_adjustment WHERE id=300"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM request_record WHERE record_id=9301"
        ),
        0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE request_record_id IN (9300,9301)"
        ),
        1
    );
    db.runtime().close_and_drain().await;
}
async fn reference_forgery(db: TestDatabase) {
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let original = Wallets::get(&db, 7).await.unwrap();
    // Recomputed money still fits the row contract, but the immutable stored
    // profile has another mode. First-write validation must reject the reference.
    assert!(matches!(
        TerminalStoreV24::persist(&db, input(9310, AccountingMode::WalletOnly, None)).await,
        Err(TerminalStoreV24Error::HistoricalReference(_))
    ));
    let value = input(9311, AccountingMode::WalletAndCost, None);
    let context = value.pricing().unwrap();
    let forged = FrozenRequestPricingV24::try_new(
        context.pricing_at(),
        context.primary().clone(),
        Default::default(),
        context.wallet_currency(),
        FrozenRequestFxV22::try_new(id(500), FxRatio::try_new(8, 1).unwrap(), 1).unwrap(),
    )
    .unwrap();
    // All three currencies are USD: billing_json has no FX use, but its frozen
    // gate fact must still match the committed 7/1 fact instead of accepting 8/1.
    assert!(value.terminal().input().data.billing_json.fx.is_empty());
    let forged = TerminalRequestInputV24::new(
        value.terminal().clone(),
        value.rated().clone(),
        Some(Box::new(forged)),
        None,
    );
    forged.verify_first_write().unwrap();
    assert!(matches!(
        TerminalStoreV24::persist(&db, forged).await,
        Err(TerminalStoreV24Error::HistoricalReference(
            "frozen FX fact/use"
        ))
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), original);
    assert_eq!(
        scalar(&db, "SELECT COUNT(*) AS count FROM request_record"),
        0
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_adjustment_delete_and_terminal_share_the_model_lock() {
    adjustment_interleavings(TestDatabase::new_sqlite_default("terminal-adjustment.sqlite").await)
        .await;
}
#[tokio::test]
async fn sqlite_native_first_write_rejects_forged_profile_and_same_currency_fx() {
    reference_forgery(TestDatabase::new_sqlite_default("terminal-forgery.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_adjustment_delete_and_terminal_share_the_model_lock() {
    adjustment_interleavings(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_first_write_rejects_forged_profile_and_same_currency_fx() {
    reference_forgery(fresh_pg().await).await;
}

async fn partial_and_zero(db: TestDatabase) {
    use cyder_database::catalog_v2::CatalogV2Repository as Catalog;
    use cyder_database::test_support::v24_terminal::input_with_output;
    use cyder_domain::cost::rate_card::v2::PricingAdjustmentV2;
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let partial = input_with_output(9400, AccountingMode::WalletAndCost, None, 1);
    assert_eq!(
        partial
            .terminal()
            .input()
            .data
            .primary_wallet_settlement_status,
        WalletSettlementStatusV22::PartiallySettled
    );
    assert_eq!(
        partial
            .terminal()
            .input()
            .data
            .primary_wallet_amount_picos
            .get(),
        10
    );
    TerminalStoreV24::persist(&db, partial.clone())
        .await
        .unwrap();
    TerminalStoreV24::persist(&db, partial).await.unwrap();
    let w = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(w.amounts().available(), -5);
    assert_eq!(w.amounts().consumed(), 10);
    assert_eq!(w.amounts().unknown_exposure_count(), 1);
    assert_eq!(w.revision(), 1);
    Catalog::insert_adjustment(
        &db,
        PricingAdjustmentV2 {
            id: 400,
            model_id: 10,
            name: "Zero factor".into(),
            description: None,
            factor_ppm: 0,
            starts_at: 1,
            ends_at: 200,
            stopped_at: None,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let partial_zero = input_with_output(9401, AccountingMode::WalletAndCost, Some((400, 0)), 1);
    assert_eq!(
        partial_zero
            .terminal()
            .input()
            .data
            .primary_wallet_amount_picos
            .get(),
        0
    );
    assert_eq!(
        partial_zero
            .terminal()
            .input()
            .data
            .primary_wallet_settlement_status,
        WalletSettlementStatusV22::PartiallySettled
    );
    TerminalStoreV24::persist(&db, partial_zero.clone())
        .await
        .unwrap();
    TerminalStoreV24::persist(&db, partial_zero).await.unwrap();
    let w = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(w.amounts().available(), -5);
    assert_eq!(w.amounts().consumed(), 10);
    assert_eq!(w.amounts().unknown_exposure_count(), 2);
    assert_eq!(w.revision(), 2);
    let zero = input(9402, AccountingMode::WalletAndCost, Some((400, 0)));
    assert_eq!(
        zero.terminal()
            .input()
            .data
            .primary_wallet_settlement_status,
        WalletSettlementStatusV22::Settled
    );
    TerminalStoreV24::persist(&db, zero).await.unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), w);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    let audited = Wallets::audit(&db, 7, chrono::Utc::now().timestamp_millis())
        .await
        .unwrap();
    assert!(!audited.changed);
    assert_eq!(audited.request_count, 3);
    // Scalar revisions are not inferred from ledger row counts. A known-zero
    // settlement needs no revision increment, even at the representable limit.
    db.execute_batch(format!(
        "UPDATE credit_account SET revision={} WHERE user_id=7",
        i64::MAX
    ))
    .await
    .unwrap();
    TerminalStoreV24::persist(
        &db,
        input(9403, AccountingMode::WalletAndCost, Some((400, 0))),
    )
    .await
    .unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap().revision(), i64::MAX);
    let before = Wallets::get(&db, 7).await.unwrap();
    assert!(matches!(
        TerminalStoreV24::persist(&db, input(9404, AccountingMode::WalletAndCost, None)).await,
        Err(TerminalStoreV24Error::Wallet(
            cyder_domain::credit::v2::CreditErrorV2::Overflow
        ))
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM request_record WHERE record_id=9404"
        ),
        0
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_partial_zero_exposure_once_and_revision_boundary() {
    partial_and_zero(TestDatabase::new_sqlite_default("terminal-partial-zero.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_partial_zero_exposure_once_and_revision_boundary() {
    partial_and_zero(fresh_pg().await).await;
}

async fn tool_atomic(db: TestDatabase) {
    use cyder_database::test_support::v24_terminal::{input_with_tool, seed_tool};
    seed(&db, AccountingMode::WalletAndCost, true).await;
    seed_tool(&db).await;
    let i = input_with_tool(9500);
    assert_eq!(i.cost_debit_picos(), Some(-11));
    let tool = i.terminal().input().tools.first().unwrap();
    assert_eq!(tool.model_version_id.unwrap().get(), 21);
    assert_eq!(tool.usd_amount_picos.get(), 1);
    let before = Wallets::get(&db, 7).await.unwrap();
    for fault in [
        TerminalWriteFaultV24::AfterTool,
        TerminalWriteFaultV24::AfterLedger,
    ] {
        assert!(matches!(
            TerminalStoreV24::persist_with_test_control(
                &db,
                i.clone(),
                TerminalWriteControlV24::with_fault(fault)
            )
            .await,
            Err(TerminalStoreV24Error::InjectedFailure)
        ));
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS count FROM request_record_tool"),
            0
        );
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS count FROM request_record"),
            0
        );
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    }
    TerminalStoreV24::persist(&db, i.clone()).await.unwrap();
    let stored = cyder_database::test_support::v24_terminal_read::load_terminal(
        &db,
        i.terminal().input().record.request_id.as_str(),
    )
    .await
    .unwrap();
    assert_eq!(stored.input().tools, i.terminal().input().tools);
    assert_eq!(
        stored.input().data.billing_json,
        i.terminal().input().data.billing_json
    );
    TerminalStoreV24::persist(&db, i).await.unwrap();
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM request_record_tool WHERE request_record_id=9500 AND model_version_id=21 AND usd_amount_picos=1 AND wallet_amount_picos=1 AND accounting_flags=7"
        ),
        1
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE request_record_id=9500 AND amount_picos=-11"
        ),
        1
    );
    let w = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(w.amounts().available(), -6);
    assert_eq!(w.amounts().consumed(), 11);
    assert_eq!(w.revision(), 1);
    assert!(
        !Wallets::audit(&db, 7, chrono::Utc::now().timestamp_millis())
            .await
            .unwrap()
            .changed
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_tool_shares_and_graph_rollback_without_a_second_debit() {
    tool_atomic(TestDatabase::new_sqlite_default("terminal-tool.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_tool_shares_and_graph_rollback_without_a_second_debit() {
    tool_atomic(fresh_pg().await).await;
}

async fn ownership_and_auxiliary(db: TestDatabase) {
    use cyder_database::test_support::v24_terminal::{seed_tool, sensitive};
    seed(&db, AccountingMode::WalletAndCost, true).await;
    seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'other-terminal','Other terminal',TRUE,0,1,1,'user',NULL,'00000000-0000-4000-8000-000000000008',0);
INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(60,8,'other-key',TRUE,0,1,1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(62,60,'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb','synthetic-other',1);
INSERT INTO logical_model(id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(550,551,'other-target',0,1,1),(552,553,'native-logical',0,1,1);
INSERT INTO logical_model_version(id,logical_model_id,public_name,target_model_id,is_enabled,capability_policy,created_at) VALUES(551,550,'other-target',20,TRUE,'FOLLOW_TARGET',1),(553,552,'native-logical',10,TRUE,'FOLLOW_TARGET',1);".to_owned()).await.unwrap();
    let value = input(9600, AccountingMode::WalletAndCost, None);
    let before = Wallets::get(&db, 7).await.unwrap();
    for invalid in 0..5 {
        let mut graph = value.terminal().input().clone();
        let mut summary = sensitive(9600);
        match invalid {
            0 => graph.record.api_key_credential_id = id(62),
            1 => graph.record.user_id = id(8),
            2 => {
                graph.record.logical_model_id = Some(id(550));
                graph.record.logical_model_version_id = Some(id(551));
            }
            3 => summary.payload = "{".into(),
            _ => {
                let mut wrong = summary.validate().unwrap().input().clone();
                wrong.user_id = 8;
                summary =
                    cyder_database::sensitive_content::PreparedSensitiveContentSummaryV1::try_new(
                        &cyder_domain::sensitive_content::SensitiveContentSummaryV1::try_new(wrong)
                            .unwrap(),
                    )
                    .unwrap();
            }
        }
        let forged = TerminalRequestInputV24::new(
            TerminalRecordV24::try_new(graph).unwrap(),
            value.rated().clone(),
            value.pricing().cloned().map(Box::new),
            Some(summary),
        );
        assert!(
            matches!(
                TerminalStoreV24::persist(&db, forged).await,
                Err(TerminalStoreV24Error::OwnerMismatch | TerminalStoreV24Error::InvalidInput)
            ),
            "invalid {invalid}"
        );
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS count FROM request_record"),
            0
        );
        assert_eq!(
            scalar(
                &db,
                "SELECT COUNT(*) AS count FROM request_sensitive_content_summary"
            ),
            0
        );
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    }
    // Disable/delete after admission never changes the captured target or owner.
    db.execute_transactional_fixture_batch("UPDATE users SET is_enabled=FALSE,revision=revision+1,credential_epoch='00000000-0000-4000-8000-000000000007' WHERE id=7; UPDATE api_key SET is_enabled=FALSE,revision=revision+1 WHERE id=50; UPDATE logical_model SET deleted_at=200,revision=revision+1 WHERE id=552;".to_owned()).await.unwrap();
    let mut graph = value.terminal().input().clone();
    graph.record.logical_model_id = Some(id(552));
    graph.record.logical_model_version_id = Some(id(553));
    graph.record.requested_model_name = Some("native-logical".into());
    let valid = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        value.rated().clone(),
        value.pricing().cloned().map(Box::new),
        Some(sensitive(9600)),
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, valid).await.unwrap(),
        TerminalPersistOutcomeV24::Inserted(_)
    ));
    assert_eq!(
        Wallets::get(&db, 7).await.unwrap().amounts().available(),
        -5
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_ownership_and_auxiliary_validation_preserve_admitted_disabled_identity() {
    ownership_and_auxiliary(TestDatabase::new_sqlite_default("terminal-ownership.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_ownership_and_auxiliary_validation_preserve_admitted_disabled_identity()
{
    ownership_and_auxiliary(fresh_pg().await).await;
}

async fn json_history_references(db: TestDatabase) {
    use cyder_database::{
        catalog_v2::CatalogV2Repository, pricing_schedule::PricingScheduleRepository,
        request_patch::RequestPatchVersionedWriter,
    };
    use cyder_domain::{
        channel::ApiRequestContractId,
        cost::{
            pricing_schedule::{v2::*, *},
            rate_card::v2::PricingAdjustmentV2,
        },
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::*,
    };
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let calendar = |start, end| {
        ValidatedPricingScheduleV1::try_new(PricingSchedulePayloadV1 {
            timezone: "UTC".into(),
            rules: vec![BaseRuleV1 {
                rule_key: "hours".into(),
                name: "Hours".into(),
                day_kind: BaseDayKindV1::EveryDay,
                intervals: vec![MinuteIntervalV1 {
                    start_minute: start,
                    end_minute: end,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        })
        .unwrap()
    };
    let make_schedule = |payload: ValidatedPricingScheduleV1| PricingScheduleVersionV2 {
        id: 601,
        schedule_id: 600,
        effective_from: 1,
        created_at: 1,
        cancelled_at: None,
        cancellation_reason: None,
        schema_version: 1,
        canonical_payload: payload.canonical().into(),
        payload_digest: payload.digest(),
    };
    let schedule = make_schedule(calendar(0, 1440));
    assert!(schedule.preview_at(100).unwrap().matched);
    PricingScheduleRepository::insert_with_initial_version(
        &db,
        PricingScheduleAggregateV2 {
            root: PricingScheduleRootV2 {
                id: 600,
                name: "Native terminal calendar".into(),
                description: None,
                revision: 0,
                created_at: 1,
                updated_at: 1,
                archived_at: None,
            },
            versions: vec![schedule.clone()],
        },
        1,
    )
    .await
    .unwrap();
    let band = PriceProfileV5 {
        tier_mode: TierModeV5::None,
        base: PriceBandV5 {
            min_basis_quantity: 0,
            items: vec![PriceItemV5 {
                selector: PriceSelectorV2::RequestCount,
                unit_price: UnitPriceV5::Flat { amount_picos: 10 },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    };
    let pricing = ValidatedPricingPayloadV5::try_new(
        BillingScene::Conversation,
        Some(600),
        PricingPayloadV5 {
            standard: None,
            scheduled: Some(ScheduledPricingV5 {
                default_profile: band.clone(),
                alternate_profile: band,
            }),
        },
    )
    .unwrap();
    Cards::insert_with_initial_version(
        &db,
        RateCardAggregateV5 {
            root: RateCardRootV5 {
                id: 102,
                name_key: "native scheduled".into(),
                name: "Native scheduled".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                archived_at: None,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersionV5 {
                id: 103,
                rate_card_id: 102,
                effective_from: 1,
                pricing_schema_version: 5,
                pricing_payload: pricing.canonical().into(),
                schedule_id: Some(600),
                payload_hash: pricing.digest(),
                cancelled_at: None,
                cancellation_reason: None,
                created_at: 1,
            }],
        },
        1,
    )
    .await
    .unwrap();
    db.execute_transactional_fixture_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(32,30,10,'WALLET_AND_COST',102,1); UPDATE model_billing_profile SET current_version_id=32,revision=revision+1 WHERE id=30;".to_owned()).await.unwrap();
    let rules = RequestPatchRulesPayload::from_inputs(&[RequestPatchRuleInput {
        placement: RequestPatchPlacement::Body,
        target: "/temperature".into(),
        operation: RequestPatchOperation::Set,
        value_json: Some(Some(serde_json::json!(1))),
        description: None,
    }])
    .unwrap();
    RequestPatchVersionedWriter::create(
        &db,
        VersionedRequestPatchVariant {
            root: RequestPatchVariantRoot {
                id: 700,
                provider_id: 1,
                model_id: Some(10),
                request_contract: ApiRequestContractId::ChatCompletions,
                current_version_id: 701,
                current_suffix: None,
                revision: 0,
                deleted_at: None,
                created_at: 1,
                updated_at: 1,
            },
            current: RequestPatchVariantVersion {
                id: 701,
                variant_id: 700,
                suffix: None,
                is_enabled: true,
                expose_in_models: false,
                rules_schema_version: 1,
                rules_payload: rules.canonical().into(),
                payload_hash: rules.digest(),
                created_at: 1,
            },
        },
    )
    .await
    .unwrap();
    CatalogV2Repository::insert_adjustment(
        &db,
        PricingAdjustmentV2 {
            id: 310,
            model_id: 10,
            name: "Actual factor".into(),
            description: None,
            factor_ppm: 2_000_000,
            starts_at: 80,
            ends_at: 200,
            stopped_at: None,
            created_at: 1,
        },
    )
    .await
    .unwrap();
    let original = input(9700, AccountingMode::WalletAndCost, None);
    let make = |wrong_calendar, ordinal, version_id, wrong_factor| {
        let selected = if wrong_calendar {
            make_schedule(calendar(60, 120))
        } else {
            schedule.clone()
        };
        let mut owner = original.pricing().unwrap().primary().draft().clone();
        owner.billing_profile_version_id = id(32);
        owner.card = Some(
            FrozenRateCardV5::try_new(
                id(103),
                MoneyCurrencyV22::Usd,
                pricing.clone(),
                1,
                Some(&selected),
                100,
            )
            .unwrap(),
        );
        if wrong_factor {
            owner.adjustment = Some(FrozenAdjustmentV22::try_new(id(310), 1_000_000).unwrap());
        }
        let context = FrozenRequestPricingV24::try_new(
            100,
            FrozenOwnerPricingV22::try_new(owner).unwrap(),
            Default::default(),
            Some(MoneyCurrencyV22::Usd),
            original.pricing().unwrap().fx(),
        )
        .unwrap();
        let rated = rate_request_v24(
            cyder_database::test_support::v24_terminal::normalized_usage(0, 0),
            Some(&context),
        )
        .unwrap();
        let mut graph = original.terminal().input().clone();
        graph.data = rated.request_data(
            graph.record.record_id,
            graph.data.first_response_body_after_ms,
            graph.data.first_token_after_ms,
            graph.data.detail_json.clone(),
        );
        graph.data.detail_json.patch = Some(PatchV22 {
            version_ids: vec![id(version_id)],
            planned_rules: Some(vec![PatchRuleReferenceV22 {
                version_id: id(version_id),
                rule_ordinal: ordinal,
            }]),
            result: PatchApplicationResultV22::Applied,
            evaluation_issue: None,
            overrides: vec![],
            conflicts: vec![],
            failed_rule: None,
        });
        let value = TerminalRequestInputV24::new(
            TerminalRecordV24::try_new(graph).unwrap(),
            rated,
            Some(Box::new(context)),
            None,
        );
        value.verify_first_write().unwrap();
        value
    };
    let before = Wallets::get(&db, 7).await.unwrap();
    // These inputs are independently self-consistent; the committed historical
    // rows must reject a forged match, absent version, ordinal or multiplier.
    for value in [
        make(true, 1, 701, false),
        make(false, 1, 702, false),
        make(false, 2, 701, false),
        make(false, 1, 701, true),
    ] {
        assert!(matches!(
            TerminalStoreV24::persist(&db, value).await,
            Err(TerminalStoreV24Error::HistoricalReference(_))
        ));
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS count FROM request_record"),
            0
        );
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    }
    let valid = make(false, 1, 701, false);
    TerminalStoreV24::persist(&db, valid.clone()).await.unwrap();
    let stored = cyder_database::test_support::v24_terminal_read::load_terminal(
        &db,
        valid.terminal().input().record.request_id.as_str(),
    )
    .await
    .unwrap();
    assert_eq!(&stored, valid.terminal());
    assert!(
        stored
            .input()
            .data
            .billing_json
            .schedule
            .as_ref()
            .unwrap()
            .matched
    );
    assert_eq!(
        stored
            .input()
            .data
            .billing_json
            .schedule
            .as_ref()
            .unwrap()
            .schedule_version_id
            .get(),
        601
    );
    assert_eq!(
        stored
            .input()
            .data
            .detail_json
            .patch
            .as_ref()
            .unwrap()
            .planned_rules
            .as_ref()
            .unwrap()[0]
            .rule_ordinal,
        1
    );
    assert_eq!(
        Wallets::get(&db, 7).await.unwrap().amounts().available(),
        -5
    );
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_calendar_patch_and_adjustment_references_are_verified_against_committed_history()
 {
    json_history_references(TestDatabase::new_sqlite_default("terminal-json-history.sqlite").await)
        .await;
}
#[tokio::test]
#[ignore = "requires owned phase2 PostgreSQL17 fixture"]
async fn postgres17_native_calendar_patch_and_adjustment_references_are_verified_against_committed_history()
 {
    json_history_references(fresh_pg().await).await;
}
