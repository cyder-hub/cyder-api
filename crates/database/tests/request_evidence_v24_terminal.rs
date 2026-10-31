use cyder_database::{
    TestDatabase,
    credit_account::v2::WalletRepositoryV2 as Wallets,
    terminal_v24::*,
    test_support::{v24_terminal as fixture, v24_terminal_read::load_terminal},
};
use cyder_domain::{
    cost::{accounting::AccountingMode, rating::v24::*},
    request_evidence::{v22::*, v24::*},
};
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};

#[derive(QueryableByName)]
struct Number {
    #[diesel(sql_type=BigInt)]
    value: i64,
}
fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    if db.database_url().starts_with("postgres") {
        diesel::sql_query(sql)
            .get_result::<Number>(&mut diesel::PgConnection::establish(db.database_url()).unwrap())
            .unwrap()
            .value
    } else {
        diesel::sql_query(sql)
            .get_result::<Number>(
                &mut diesel::SqliteConnection::establish(db.database_url()).unwrap(),
            )
            .unwrap()
            .value
    }
}
async fn fresh_pg() -> TestDatabase {
    let url =
        std::env::var("CYDER_TEST_POSTGRES_URL").expect("dedicated V24 terminal PostgreSQL17 URL");
    TestDatabase::reset_dedicated_postgres17_schema(
        &url,
        "cyder_request_evidence_v24_terminal_test",
        "postgres",
    );
    TestDatabase::new_postgres(&url).await
}
async fn atomic(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    fixture::seed_tools(&db, 3).await;
    let input = fixture::input_with_tools(9001, AccountingMode::CostOnly, 3);
    input.verify_first_write().unwrap();
    assert_eq!(
        input
            .terminal()
            .input()
            .data
            .primary_wallet_amount_picos
            .get(),
        0
    );
    assert_eq!(input.cost_debit_picos(), Some(-3));
    let before = Wallets::get(&db, 7).await.unwrap();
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
                    input.clone(),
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
                scalar(&db, &format!("SELECT count(*) AS value FROM {table}")),
                0,
                "{fault:?} {table}"
            );
        }
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
        assert_eq!(
            scalar(
                &db,
                "SELECT count(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
            ),
            0
        );
    }
    let TerminalPersistOutcomeV24::Inserted(committed) =
        TerminalStoreV24::persist(&db, input.clone()).await.unwrap()
    else {
        panic!("insert");
    };
    assert_eq!(
        load_terminal(&db, &committed.request_id).await.unwrap(),
        *input.terminal()
    );
    let wallet = committed.wallet.unwrap();
    assert_eq!(wallet.amounts().available(), 2);
    assert_eq!(wallet.amounts().consumed(), 3);
    assert_eq!(
        wallet.amounts().unknown_exposure_count(),
        i64::from(input.unknown_exposure())
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) AS value FROM request_record_tool WHERE request_record_id=9001"
        ),
        3
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT' AND request_record_id=9001 AND amount_picos=-3"
        ),
        1
    );
    let audit = Wallets::audit(&db, 7, chrono::Utc::now().timestamp_millis() + 1000)
        .await
        .unwrap();
    assert!(!audit.changed);
    assert_eq!(audit.request_count, 1);
    let mut changed = input.terminal().input().clone();
    changed.record.requested_model_name = Some("different retry body".into());
    // Retry identities return the committed result before calculator/body checks.
    let retry = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(changed).unwrap(),
        input.rated().clone(),
        None,
        None,
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcomeV24::Existing(_)
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    db.execute_batch("UPDATE credit_account SET available_amount_picos=99,consumed_amount_picos=99,unknown_exposure_count=99 WHERE user_id=7").await.unwrap();
    let rebuild = Wallets::rebuild(&db, 7, chrono::Utc::now().timestamp_millis() + 1000)
        .await
        .unwrap();
    assert!(rebuild.changed);
    assert_eq!(rebuild.authoritative.amounts(), wallet.amounts());
    db.runtime().close_and_drain().await;
}
async fn retry_and_invalid(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let input = fixture::input(9002, AccountingMode::WalletAndCost, None);
    let mut graph = input.terminal().input().clone();
    graph.data.primary_amount_picos = NonnegativeV22::try_new(11).unwrap();
    let invalid = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        input.rated().clone(),
        input.pricing().cloned().map(Box::new),
        None,
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, invalid).await,
        Err(TerminalStoreV24Error::Pricing(_))
    ));
    assert_eq!(
        scalar(&db, "SELECT count(*) AS value FROM request_record"),
        0
    );
    assert!(matches!(
        TerminalStoreV24::persist_with_test_control(
            &db,
            input.clone(),
            TerminalWriteControlV24::with_fault(TerminalWriteFaultV24::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreV24Error::Persistence(_))
    ));
    let before = Wallets::get(&db, 7).await.unwrap();
    let mut tasks = vec![];
    for _ in 0..8 {
        let runtime = db.runtime();
        let input = input.clone();
        tasks.push(tokio::spawn(async move {
            TerminalStoreV24::persist(&runtime, input).await
        }));
    }
    for task in tasks {
        assert!(matches!(
            task.await.unwrap().unwrap(),
            TerminalPersistOutcomeV24::Existing(_)
        ));
    }
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) AS value FROM credit_transaction WHERE request_record_id=9002"
        ),
        1
    );
    let mut graph = input.terminal().input().clone();
    let id = FactIdV22::try_new(9003).unwrap();
    graph.record.record_id = id;
    graph.data.request_record_id = id;
    for a in &mut graph.artifacts {
        a.request_record_id = id;
    }
    let conflict = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        input.rated().clone(),
        None,
        None,
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, conflict).await,
        Err(TerminalStoreV24Error::IdempotencyConflict)
    ));
    db.runtime().close_and_drain().await;
}
async fn cross_provider(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    fixture::seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(4,5,'other-provider','Other',0,1,1); INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json) SELECT 5,4,is_enabled,credential_selection_mode,created_at,channel_type,config_structure_version,config_json FROM provider_version WHERE id=2; INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(80,4,81,'other-tool',0,1,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES(81,'HOSTED_IMAGE_TOOL'); INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(81,80,4,'other-tool','other-tool',TRUE,TRUE,1);  INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(90,80,'HOSTED_IMAGE_TOOL',91,0,1,1); INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(91,90,80,'WALLET_AND_COST',200,1)").await.unwrap();
    let base = fixture::input_with_tools(9004, AccountingMode::CostOnly, 1);
    let ctx = base.pricing().unwrap();
    let mut draft = ctx.tool(2).unwrap().draft().clone();
    draft.model_version_id = FactIdV22::try_new(81).unwrap();
    draft.billing_profile_version_id = FactIdV22::try_new(91).unwrap();
    let context = FrozenRequestPricingV24::try_new(
        ctx.pricing_at(),
        ctx.primary().clone(),
        [(2, FrozenOwnerPricingV22::try_new(draft).unwrap())].into(),
        ctx.wallet_currency(),
        ctx.fx(),
    )
    .unwrap();
    let mut rated = base.rated().clone();
    rated.tools[0].model_version_id = FactIdV22::try_new(81).unwrap();
    rated.tools[0].owner.billing.billing_profile_version_id = Some(FactIdV22::try_new(91).unwrap());
    let mut graph = base.terminal().input().clone();
    graph.tools = rated.tool_rows(graph.record.record_id);
    let input = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        rated,
        Some(Box::new(context)),
        None,
    );
    assert!(matches!(
        TerminalStoreV24::persist(&db, input).await,
        Err(TerminalStoreV24Error::HistoricalReference(_))
    ));
    assert_eq!(
        scalar(&db, "SELECT count(*) AS value FROM request_record"),
        0
    );
    db.runtime().close_and_drain().await;
}

async fn configured_tool_without_execution(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    fixture::seed_tool(&db).await;
    let configured = fixture::input_with_tools(9005, AccountingMode::CostOnly, 1);
    let context = configured.pricing().unwrap().clone();
    let rated = rate_request_v24(fixture::normalized_usage(0, 0), Some(&context)).unwrap();
    let mut graph = configured.terminal().input().clone();
    graph.data = rated.request_data(
        graph.record.record_id,
        Some(0),
        None,
        graph.data.detail_json.clone(),
    );
    graph.tools = rated.tool_rows(graph.record.record_id);
    let input = TerminalRequestInputV24::new(
        TerminalRecordV24::try_new(graph).unwrap(),
        rated,
        Some(Box::new(context)),
        None,
    );
    let before = Wallets::get(&db, 7).await.unwrap();
    for expected_existing in [false, true] {
        let outcome = TerminalStoreV24::persist(&db, input.clone()).await.unwrap();
        let commit = match outcome {
            TerminalPersistOutcomeV24::Inserted(commit) => {
                assert!(!expected_existing);
                commit
            }
            TerminalPersistOutcomeV24::Existing(commit) => {
                assert!(expected_existing);
                commit
            }
        };
        assert!(commit.wallet.is_none());
    }
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    assert_eq!(
        scalar(&db, "SELECT count(*) AS value FROM request_record_tool"),
        0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        0
    );
    db.runtime().close_and_drain().await;
}

async fn mixed_modes(db: TestDatabase) {
    use cyder_domain::{cost::rating::v22::FrozenOwnerPricingV22, statistics::v24::MoneyTotalsV24};
    fixture::seed(&db, AccountingMode::WalletOnly, true).await;
    fixture::seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(32,30,10,'VALUATION_ONLY',100,1),(42,40,20,'COST_ONLY',200,1); UPDATE model_billing_profile SET current_version_id=32,revision=revision+1 WHERE id=30; UPDATE model_billing_profile SET current_version_id=42,revision=revision+1 WHERE id=40").await.unwrap();
    let base = fixture::input_with_tools(9006, AccountingMode::WalletOnly, 1);
    for (record, mode) in [
        (9006, AccountingMode::WalletOnly),
        (9007, AccountingMode::ValuationOnly),
    ] {
        let ctx = base.pricing().unwrap();
        let mut primary = ctx.primary().draft().clone();
        primary.mode = mode;
        if mode == AccountingMode::ValuationOnly {
            primary.billing_profile_version_id = FactIdV22::try_new(32).unwrap();
        }
        let mut tool = ctx.tool(2).unwrap().draft().clone();
        tool.mode = AccountingMode::CostOnly;
        tool.billing_profile_version_id = FactIdV22::try_new(42).unwrap();
        let context = FrozenRequestPricingV24::try_new(
            ctx.pricing_at(),
            FrozenOwnerPricingV22::try_new(primary).unwrap(),
            [(2, FrozenOwnerPricingV22::try_new(tool).unwrap())].into(),
            mode.requires_wallet().then_some(MoneyCurrencyV22::Usd),
            ctx.fx(),
        )
        .unwrap();
        let rated = rate_request_v24(fixture::normalized_usage(0, 1), Some(&context)).unwrap();
        let source = fixture::input_with_tools(record, mode, 1);
        let mut graph = source.terminal().input().clone();
        graph.data = rated.request_data(
            graph.record.record_id,
            Some(0),
            None,
            graph.data.detail_json.clone(),
        );
        graph.tools = rated.tool_rows(graph.record.record_id);
        let mut totals = MoneyTotalsV24::default();
        totals.observe(graph.data.money()).unwrap();
        totals
            .observe(graph.tools[0].money(graph.data.wallet_currency_code))
            .unwrap();
        assert_eq!(totals.cost.len(), 1);
        assert_eq!(totals.cost[&MoneyCurrencyV22::Cny].original_picos, 7);
        assert_eq!(totals.cost[&MoneyCurrencyV22::Cny].usd_picos, 1);
        assert_eq!(graph.tools[0].wallet_amount_picos.get(), 0);
        assert_eq!(totals.wallet.is_empty(), !mode.requires_wallet());
        let input = TerminalRequestInputV24::new(
            TerminalRecordV24::try_new(graph).unwrap(),
            rated,
            Some(Box::new(context)),
            None,
        );
        TerminalStoreV24::persist(&db, input.clone()).await.unwrap();
        assert!(matches!(
            TerminalStoreV24::persist(&db, input).await.unwrap(),
            TerminalPersistOutcomeV24::Existing(_)
        ));
    }
    assert_eq!(Wallets::get(&db, 7).await.unwrap().amounts().consumed(), 10);
    assert_eq!(
        scalar(
            &db,
            "SELECT count(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    let audit = Wallets::audit(&db, 7, chrono::Utc::now().timestamp_millis() + 1000)
        .await
        .unwrap();
    assert!(!audit.changed);
    assert_eq!(audit.request_count, 2);
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_many_tool_atomicity_audit_rebuild_and_retry() {
    atomic(TestDatabase::new_sqlite_default("v24-atomic.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_zero_tool_lost_reply_concurrent_retry_and_invalid_money() {
    retry_and_invalid(TestDatabase::new_sqlite_default("v24-retry.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_cross_provider_tool_is_rejected_atomically() {
    cross_provider(TestDatabase::new_sqlite_default("v24-provider.sqlite").await).await;
}
#[tokio::test]
async fn sqlite_configured_tool_without_execution_has_no_debit_and_retries() {
    configured_tool_without_execution(
        TestDatabase::new_sqlite_default("v24-unused-tool.sqlite").await,
    )
    .await;
}
#[tokio::test]
async fn sqlite_wallet_only_primary_cost_only_tool_and_valuation_only_are_independent() {
    mixed_modes(TestDatabase::new_sqlite_default("v24-modes.sqlite").await).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 terminal database"]
async fn postgres17_many_tool_atomicity_audit_rebuild_and_retry() {
    atomic(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 terminal database"]
async fn postgres17_zero_tool_lost_reply_concurrent_retry_and_invalid_money() {
    retry_and_invalid(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 terminal database"]
async fn postgres17_cross_provider_tool_is_rejected_atomically() {
    cross_provider(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 terminal database"]
async fn postgres17_configured_tool_without_execution_has_no_debit_and_retries() {
    configured_tool_without_execution(fresh_pg().await).await;
}
#[tokio::test]
#[ignore = "dedicated loopback PostgreSQL17 V24 terminal database"]
async fn postgres17_wallet_only_primary_cost_only_tool_and_valuation_only_are_independent() {
    mixed_modes(fresh_pg().await).await;
}
