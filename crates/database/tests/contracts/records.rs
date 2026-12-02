use cyder_database::{
    TestDatabase,
    credit_account::WalletRepository as Wallets,
    terminal::*,
    test_support::{terminal as fixture, terminal_read::load_terminal},
};
use cyder_domain::{
    cost::{accounting::AccountingMode, rating::FrozenOwnerPricing, rating::request::*},
    request_evidence::facts::*,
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
        TerminalWriteFault::AfterRoot,
        TerminalWriteFault::AfterData,
        TerminalWriteFault::AfterTool,
        TerminalWriteFault::AfterArtifacts,
        TerminalWriteFault::AfterAuxiliary,
        TerminalWriteFault::AfterWallet,
        TerminalWriteFault::AfterLedger,
    ] {
        assert!(
            matches!(
                TerminalStore::persist_with_test_control(
                    &db,
                    input.clone(),
                    TerminalWriteControl::with_fault(fault)
                )
                .await,
                Err(TerminalStoreError::InjectedFailure)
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
    let TerminalPersistOutcome::Inserted(committed) =
        TerminalStore::persist(&db, input.clone()).await.unwrap()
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
    let mut changed = input.terminal().input().clone();
    changed.record.requested_model_name = Some("different retry body".into());
    // Retry identities return the committed result before calculator/body checks.
    let retry = TerminalRequestInput::new(
        TerminalRecord::try_new(changed).unwrap(),
        input.rated().clone(),
        None,
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcome::Existing(_)
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), wallet);
    db.runtime().close_and_drain().await;
}
async fn retry_and_invalid(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    let input = fixture::input(9002, AccountingMode::WalletAndCost, None);
    let mut graph = input.terminal().input().clone();
    graph.data.primary_amount_picos = Nonnegative::try_new(11).unwrap();
    let invalid = TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        input.rated().clone(),
        input.pricing().cloned().map(Box::new),
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, invalid).await,
        Err(TerminalStoreError::Pricing(_))
    ));
    assert_eq!(
        scalar(&db, "SELECT count(*) AS value FROM request_record"),
        0
    );
    assert!(matches!(
        TerminalStore::persist_with_test_control(
            &db,
            input.clone(),
            TerminalWriteControl::with_fault(TerminalWriteFault::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreError::Persistence(_))
    ));
    let before = Wallets::get(&db, 7).await.unwrap();
    let mut tasks = vec![];
    for _ in 0..8 {
        let runtime = db.runtime();
        let input = input.clone();
        tasks.push(tokio::spawn(async move {
            TerminalStore::persist(&runtime, input).await
        }));
    }
    for task in tasks {
        assert!(matches!(
            task.await.unwrap().unwrap(),
            TerminalPersistOutcome::Existing(_)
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
    let id = FactId::try_new(9003).unwrap();
    graph.record.record_id = id;
    graph.data.request_record_id = id;
    for a in &mut graph.artifacts {
        a.request_record_id = id;
    }
    let conflict = TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        input.rated().clone(),
        None,
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, conflict).await,
        Err(TerminalStoreError::IdempotencyConflict)
    ));
    db.runtime().close_and_drain().await;
}
async fn cross_provider(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::CostOnly, true).await;
    fixture::seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO provider(id,current_version_id,provider_key,name,revision,created_at,updated_at) VALUES(4,5,'other-provider','Other',0,1,1); INSERT INTO provider_version(id,provider_id,is_enabled,credential_selection_mode,created_at,channel_type,config_json) SELECT 5,4,is_enabled,credential_selection_mode,created_at,channel_type,config_json FROM provider_version WHERE id=2; INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(80,4,81,'other-tool',0,1,1); INSERT INTO model_version_capability(model_version_id,capability) VALUES(81,'HOSTED_IMAGE_TOOL'); INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(81,80,4,'other-tool','other-tool',TRUE,TRUE,1);  INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(90,80,'HOSTED_IMAGE_TOOL',91,0,1,1); INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(91,90,80,'WALLET_AND_COST',200,1)").await.unwrap();
    let base = fixture::input_with_tools(9004, AccountingMode::CostOnly, 1);
    let ctx = base.pricing().unwrap();
    let mut draft = ctx.tool(2).unwrap().draft().clone();
    draft.model_version_id = FactId::try_new(81).unwrap();
    draft.billing_profile_version_id = FactId::try_new(91).unwrap();
    let context = FrozenRequestPricing::try_new(
        ctx.pricing_at(),
        ctx.primary().clone(),
        [(2, FrozenOwnerPricing::try_new(draft).unwrap())].into(),
        ctx.wallet_currency(),
        ctx.fx(),
    )
    .unwrap();
    let mut rated = base.rated().clone();
    rated.tools[0].model_version_id = FactId::try_new(81).unwrap();
    rated.tools[0].owner.billing.billing_profile_version_id = Some(FactId::try_new(91).unwrap());
    let mut graph = base.terminal().input().clone();
    graph.tools = rated.tool_rows(graph.record.record_id);
    let input = TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        rated,
        Some(Box::new(context)),
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, input).await,
        Err(TerminalStoreError::HistoricalReference(_))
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
    let rated = rate_request(fixture::normalized_usage(0, 0), Some(&context)).unwrap();
    let mut graph = configured.terminal().input().clone();
    graph.data = rated.request_data(
        graph.record.record_id,
        Some(0),
        None,
        graph.data.detail_json.clone(),
    );
    graph.tools = rated.tool_rows(graph.record.record_id);
    let input = TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        rated,
        Some(Box::new(context)),
        None,
    );
    let before = Wallets::get(&db, 7).await.unwrap();
    for expected_existing in [false, true] {
        let outcome = TerminalStore::persist(&db, input.clone()).await.unwrap();
        let commit = match outcome {
            TerminalPersistOutcome::Inserted(commit) => {
                assert!(!expected_existing);
                commit
            }
            TerminalPersistOutcome::Existing(commit) => {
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
    use cyder_domain::{cost::rating::FrozenOwnerPricing, statistics::request::MoneyTotals};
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
            primary.billing_profile_version_id = FactId::try_new(32).unwrap();
        }
        let mut tool = ctx.tool(2).unwrap().draft().clone();
        tool.mode = AccountingMode::CostOnly;
        tool.billing_profile_version_id = FactId::try_new(42).unwrap();
        let context = FrozenRequestPricing::try_new(
            ctx.pricing_at(),
            FrozenOwnerPricing::try_new(primary).unwrap(),
            [(2, FrozenOwnerPricing::try_new(tool).unwrap())].into(),
            mode.requires_wallet().then_some(MoneyCurrency::Usd),
            ctx.fx(),
        )
        .unwrap();
        let rated = rate_request(fixture::normalized_usage(0, 1), Some(&context)).unwrap();
        let source = fixture::input_with_tools(record, mode, 1);
        let mut graph = source.terminal().input().clone();
        graph.data = rated.request_data(
            graph.record.record_id,
            Some(0),
            None,
            graph.data.detail_json.clone(),
        );
        graph.tools = rated.tool_rows(graph.record.record_id);
        let mut totals = MoneyTotals::default();
        totals.observe(graph.data.money()).unwrap();
        totals
            .observe(graph.tools[0].money(graph.data.wallet_currency_code))
            .unwrap();
        assert_eq!(totals.cost.len(), 1);
        assert_eq!(totals.cost[&MoneyCurrency::Cny].original_picos, 7);
        assert_eq!(totals.cost[&MoneyCurrency::Cny].usd_picos, 1);
        assert_eq!(graph.tools[0].wallet_amount_picos.get(), 0);
        assert_eq!(totals.wallet.is_empty(), !mode.requires_wallet());
        let input = TerminalRequestInput::new(
            TerminalRecord::try_new(graph).unwrap(),
            rated,
            Some(Box::new(context)),
            None,
        );
        TerminalStore::persist(&db, input.clone()).await.unwrap();
        assert!(matches!(
            TerminalStore::persist(&db, input).await.unwrap(),
            TerminalPersistOutcome::Existing(_)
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
    db.runtime().close_and_drain().await;
}

async fn zero_amounts_keep_four_ordinary_references_and_detail_assembles_them(db: TestDatabase) {
    use cyder_database::{catalog::CatalogRepository, query::RequestQueryRepository};
    use cyder_domain::cost::{pricing_adjustment::PricingAdjustment, rating::FrozenAdjustment};
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    for (value, model) in [(300, 10), (301, 20)] {
        CatalogRepository::insert_adjustment(
            &db,
            PricingAdjustment {
                id: value,
                model_id: model,
                name: format!("zero-{model}"),
                description: None,
                factor_permille: 0,
                starts_at: 50,
                ends_at: 200,
                stopped_at: None,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    }
    let base = fixture::input_with_tool(9008);
    let frozen = base.pricing().unwrap();
    let mut primary = frozen.primary().draft().clone();
    primary.adjustment = Some(FrozenAdjustment::try_new(FactId::try_new(300).unwrap(), 0).unwrap());
    let mut tool = frozen.tool(2).unwrap().draft().clone();
    tool.adjustment = Some(FrozenAdjustment::try_new(FactId::try_new(301).unwrap(), 0).unwrap());
    let context = FrozenRequestPricing::try_new(
        frozen.pricing_at(),
        FrozenOwnerPricing::try_new(primary).unwrap(),
        [(2, FrozenOwnerPricing::try_new(tool).unwrap())].into(),
        frozen.wallet_currency(),
        frozen.fx(),
    )
    .unwrap();
    let input = fixture::rated_input(
        base.terminal().input().clone(),
        fixture::normalized_usage(0, 1),
        Some(context),
    );
    assert_eq!(input.cost_debit_picos(), None);
    let before = Wallets::get(&db, 7).await.unwrap();
    TerminalStore::persist(&db, input.clone()).await.unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        0
    );
    assert_eq!(
        crate::support::rows(
            &db,
            "SELECT CAST(rate_card_version_id AS TEXT)||':'||CAST(pricing_adjustment_id AS TEXT) AS value FROM request_record_data WHERE request_record_id=9008"
        ),
        ["101:300"]
    );
    assert_eq!(
        crate::support::rows(
            &db,
            "SELECT CAST(rate_card_version_id AS TEXT)||':'||CAST(pricing_adjustment_id AS TEXT) AS value FROM request_record_tool WHERE request_record_id=9008"
        ),
        ["201:301"]
    );
    for table in ["request_record_data", "request_record_tool"] {
        let body = crate::support::rows(
            &db,
            &format!("SELECT billing_json AS value FROM {table} WHERE request_record_id=9008"),
        );
        assert_eq!(body.len(), 1);
        let value: serde_json::Value = serde_json::from_str(&body[0]).unwrap();
        assert!(value.get("rate_card_version_id").is_none());
        assert!(value.get("pricing_adjustment_id").is_none());
        assert_eq!(value["adjustment_factor_permille"], 0);
    }
    assert_eq!(
        load_terminal(&db, input.terminal().input().record.request_id.as_str())
            .await
            .unwrap(),
        *input.terminal()
    );
    let detail = RequestQueryRepository::get_detail(
        &db,
        input.terminal().input().record.request_id.as_str().into(),
    )
    .await
    .unwrap();
    assert_eq!(
        detail.billing.rate_card_version_id.map(FactId::get),
        Some(101)
    );
    assert_eq!(
        detail.billing.pricing_adjustment_id.map(FactId::get),
        Some(300)
    );
    assert_eq!(
        detail.tools[0]
            .billing
            .rate_card_version_id
            .map(FactId::get),
        Some(201)
    );
    assert_eq!(
        detail.tools[0]
            .billing
            .pricing_adjustment_id
            .map(FactId::get),
        Some(301)
    );
    let summary = serde_json::to_value(detail.summary).unwrap();
    assert!(summary.get("rate_card_version_id").is_none());
    assert!(summary.get("pricing_adjustment_id").is_none());
    db.runtime().close_and_drain().await;
}

macro_rules! both {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut fixture = crate::bootstrap::Fixture::new(false);
            $body(fixture.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut fixture = crate::bootstrap::Fixture::new(true);
            $body(fixture.repository().await).await;
        }
    };
}
both!(
    sqlite_many_tool_atomicity_and_retry,
    postgres_many_tool_atomicity_and_retry,
    atomic
);
both!(
    sqlite_lost_reply_concurrent_retry_and_invalid_money,
    postgres_lost_reply_concurrent_retry_and_invalid_money,
    retry_and_invalid
);
both!(
    sqlite_cross_provider_tool_is_rejected_atomically,
    postgres_cross_provider_tool_is_rejected_atomically,
    cross_provider
);
both!(
    sqlite_unexecuted_tool_has_no_row_or_debit,
    postgres_unexecuted_tool_has_no_row_or_debit,
    configured_tool_without_execution
);
both!(
    sqlite_independent_owner_accounting_modes,
    postgres_independent_owner_accounting_modes,
    mixed_modes
);
both!(
    sqlite_zero_amount_four_references_and_detail,
    postgres_zero_amount_four_references_and_detail,
    zero_amounts_keep_four_ordinary_references_and_detail_assembles_them
);

#[path = "records/references.rs"]
mod references;

#[path = "records/pricing_race.rs"]
mod pricing_race;

#[path = "records/lock_order.rs"]
mod lock_order;

#[path = "records/shared_wallet.rs"]
mod shared_wallet;
