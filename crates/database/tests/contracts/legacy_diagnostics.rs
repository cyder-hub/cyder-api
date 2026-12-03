use cyder_database::{
    credit_account::WalletRepository,
    error::PersistenceError,
    operation_audit::OperationAuditRepository,
    query::{RequestCurrencyAmount, RequestQueryRepository},
    terminal::{
        TerminalPersistOutcome, TerminalRequestInput, TerminalStore, TerminalStoreError,
        TerminalWriteControl, TerminalWriteFault,
    },
    test_support::{fresh::Database, terminal, terminal_read::load_terminal},
    user::self_credit::UserSelfCreditRepository,
};
use cyder_domain::{
    cost::accounting::AccountingMode,
    cost::rating::{FrozenOwnerPricing, request::FrozenRequestPricing},
    credit::CreditTransactionKind,
    operation_audit::{
        OperationActor, OperationReadScope,
        records::{EntityId, OperationKind},
    },
    request_evidence::facts::{
        AccountingFlags, FactId, MoneyCurrency, Nonnegative, PricingStatus, RequestFactOwner,
        RequestSource, TerminalRecord, WalletSettlementStatus,
    },
    user::{UserIdentity, UserRole},
};

const CHARGED: &str = "00000000-0000-0000-0000-000000002329";
const STANDARD: &str = "00000000-0000-0000-0000-00000000232a";
const COST_ONLY: &str = "00000000-0000-0000-0000-00000000232b";
const DEBIT_ID: i64 = 163760552972288;
const DEBIT_AT: i64 = 1796219027509;

#[tokio::test]
async fn sqlite_legacy_diagnostic_upgrade_baseline() {
    assert_legacy_diagnostic_upgrade_baseline(false).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_legacy_diagnostic_upgrade_baseline() {
    assert_legacy_diagnostic_upgrade_baseline(true).await;
}

async fn assert_legacy_diagnostic_upgrade_baseline(postgres: bool) {
    let mut fixture = super::bootstrap::Fixture::new(postgres);
    fixture.db.install_registered_base();
    fixture.db.seed_legacy_diagnostics();
    let data = fixture.db.snapshot();
    assert_eq!(data.len(), 43);
    for (table, rows) in [
        ("request_record", 3),
        ("request_record_data", 3),
        ("request_record_tool", 1),
        ("request_artifact", 3),
        ("request_sensitive_content_summary", 1),
        ("credit_transaction", 2),
        ("operation_audit", 1),
    ] {
        assert_eq!(data[table].1.len(), rows, "{table}");
    }
    assert_eq!(
        fixture.db.text("SELECT max(version) || ':' || CAST(count(*) AS TEXT) AS value FROM __diesel_schema_migrations"),
        "20261106000000:1",
    );
    assert_eq!(
        fixture.db.text("SELECT setting_key || ':' || value_json || ':' || CAST(revision AS TEXT) || ':' || CAST(updated_at AS TEXT) AS value FROM system_setting WHERE setting_key='diagnostic.consumer_key_id'"),
        "diagnostic.consumer_key_id:50:2:71",
    );
    assert_eq!(
        fixture.db.text("SELECT CAST(id AS TEXT) || ':' || source || ':' || CAST(rate_numerator AS TEXT) || '/' || CAST(rate_denominator AS TEXT) || ':' || CAST(effective_at AS TEXT) AS value FROM fx_rate_fact WHERE id=500"),
        "500:MANUAL:7/1:1",
    );
    assert_eq!(
        fixture.db.text("SELECT CAST(id AS TEXT) || ':' || source || ':' || CAST(rate_numerator AS TEXT) || '/' || CAST(rate_denominator AS TEXT) || ':' || provider_date || ':' || CAST(effective_at AS TEXT) AS value FROM fx_rate_fact WHERE id=502"),
        "502:ECB:15/2:2026-12-01:4102444800000",
    );

    let runtime = fixture.connect_runtime().await;
    let wallet = WalletRepository::get(&runtime, 7).await.unwrap();
    assert_eq!(wallet.amounts().available(), 89);
    assert_eq!(wallet.amounts().consumed(), 11);
    assert_eq!((wallet.revision(), wallet.updated_at()), (1, DEBIT_AT));

    let ledger = UserSelfCreditRepository::transactions(&runtime, 7, i64::MAX, None, 10)
        .await
        .unwrap();
    assert_eq!(ledger.items.len(), 2);
    let debit = &ledger.items[0];
    assert_eq!(debit.kind, CreditTransactionKind::CostDebit);
    assert_eq!(
        (debit.id, debit.amount_picos, debit.created_at),
        (DEBIT_ID, -11, DEBIT_AT)
    );
    assert_eq!(debit.request_id, None);
    assert_eq!(
        fixture.db.text("SELECT r.request_id AS value FROM credit_transaction t JOIN request_record r ON r.record_id=t.request_record_id WHERE t.id=163760552972288 AND t.user_id=7"),
        CHARGED,
    );
    assert_eq!(ledger.items[1].amount_picos, 100);

    let charged = RequestQueryRepository::get_detail(&runtime, CHARGED.into())
        .await
        .unwrap();
    let record = &charged.summary.record;
    assert_eq!(record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(
        (
            record.record_id,
            record.user_id,
            record.api_key_id,
            record.api_key_credential_id,
            record.provider_credential_id
        ),
        (9001, 7, Some(50), Some(52), Some(3))
    );
    let p = &charged.summary.data;
    let tool = &charged.tools[0].summary;
    assert_eq!(
        (
            p.primary_amount_picos,
            p.primary_wallet_amount_picos,
            p.primary_usd_amount_picos
        ),
        (10, 10, 10)
    );
    assert_eq!(
        (
            tool.amount_picos,
            tool.wallet_amount_picos,
            tool.usd_amount_picos
        ),
        (7, 1, 1)
    );
    let amount = |currency, original: &str, usd: &str| RequestCurrencyAmount {
        currency,
        amount_picos: original.into(),
        usd_amount_picos: usd.into(),
    };
    let money = &charged.summary.totals.money;
    assert_eq!(
        money.cost,
        [
            amount(MoneyCurrency::Usd, "10", "10"),
            amount(MoneyCurrency::Cny, "7", "1"),
        ]
    );
    assert_eq!(money.pricing, money.cost);
    assert_eq!(money.wallet, [amount(MoneyCurrency::Usd, "11", "11")]);
    assert_eq!(charged.summary.totals.cost_status, PricingStatus::Rated);
    assert_eq!(
        charged.summary.totals.usage.known_output_images.as_deref(),
        Some("1")
    );
    assert_eq!(
        charged
            .history
            .primary
            .unwrap()
            .billing_profile_version_id
            .get(),
        31
    );
    assert_eq!(charged.history.fx[0].id(), 500);

    let standard = RequestQueryRepository::get_user_detail(&runtime, 7, STANDARD.into())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(standard.summary.record.request_source, "STANDARD");
    let cost_only = RequestQueryRepository::get_detail(&runtime, COST_ONLY.into())
        .await
        .unwrap();
    assert_eq!(cost_only.summary.record.request_source, "ADMIN_DIAGNOSTIC");
    assert_eq!(
        cost_only.summary.totals.money.cost,
        [amount(MoneyCurrency::Usd, "10", "10")]
    );
    assert!(cost_only.summary.totals.money.wallet.is_empty());

    let actor = OperationActor::from_verified_identity(
        UserIdentity::try_new(8, "legacy-admin").unwrap(),
        UserRole::Admin,
    )
    .unwrap();
    let audit = OperationAuditRepository::detail(
        &runtime,
        OperationReadScope::from_verified_actor(actor),
        EntityId::new(601).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(audit.record.header.actor_user_id.get(), 8);
    assert_eq!(
        audit.record.header.operation_kind,
        OperationKind::DiagnosticSettingsUpdate
    );
    assert_eq!(
        audit.record.header.target.target.kind,
        cyder_domain::operation_audit::records::TargetKind::DiagnosticSettings
    );
    assert!(audit.record.header.target.href.is_none());
    assert!(runtime.close_and_drain().await.completed);
    assert_eq!(fixture.db.snapshot(), data);
}

#[test]
fn sqlite_legacy_base_with_empty_fx_is_independent() {
    assert_empty_fx(false);
}

#[test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
fn postgres_legacy_base_with_empty_fx_is_independent() {
    assert_empty_fx(true);
}

fn assert_empty_fx(postgres: bool) {
    let mut fixture = super::bootstrap::Fixture::new(postgres);
    fixture.db.install_registered_base();
    let data = fixture.db.snapshot();
    assert!(data["fx_rate_fact"].1.is_empty());
    assert_eq!(data["system_setting"].1.len(), 4);
    assert!(data["request_record"].1.is_empty());
}

#[tokio::test]
async fn sqlite_terminal_writes_diagnostic_actor_and_rejects_consumer_facts() {
    assert_diagnostic_terminal(false).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_terminal_writes_diagnostic_actor_and_rejects_consumer_facts() {
    assert_diagnostic_terminal(true).await;
}

#[tokio::test]
async fn sqlite_terminal_diagnostic_participation_checks_original_mode() {
    assert_diagnostic_participation_checks_original_mode(false).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_terminal_diagnostic_participation_checks_original_mode() {
    assert_diagnostic_participation_checks_original_mode(true).await;
}

async fn assert_diagnostic_participation_checks_original_mode(postgres: bool) {
    use cyder_domain::cost::rating::PricingUnavailableReason;

    let mut fixture = super::bootstrap::Fixture::new(postgres);
    let db = fixture.repository().await;
    terminal::seed(&db, AccountingMode::CostOnly, false).await;
    db.execute_transactional_fixture_batch("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES
        (32,30,10,'COST_ONLY',NULL,2),
        (33,30,10,'WALLET_AND_COST',100,2),
        (34,30,10,'WALLET_ONLY',100,2),
        (35,30,10,'VALUATION_ONLY',100,2)").await.unwrap();

    for (record, profile, mode, unavailable, status) in [
        (
            9061,
            32,
            AccountingMode::CostOnly,
            Some(PricingUnavailableReason::MissingBinding),
            PricingStatus::NotBillable,
        ),
        (
            9062,
            33,
            AccountingMode::WalletAndCost,
            None,
            PricingStatus::Rated,
        ),
        (
            9063,
            34,
            AccountingMode::WalletOnly,
            None,
            PricingStatus::NotBillable,
        ),
        (
            9064,
            35,
            AccountingMode::ValuationOnly,
            None,
            PricingStatus::NotBillable,
        ),
        (
            9065,
            33,
            AccountingMode::WalletAndCost,
            Some(PricingUnavailableReason::LookupTimeout),
            PricingStatus::RatingFailed,
        ),
    ] {
        let base = terminal::input(record, AccountingMode::CostOnly, None);
        let mut graph = base.terminal().input().clone();
        graph.record.request_source = RequestSource::AdminDiagnostic;
        graph.record.api_key_id = None;
        graph.record.api_key_credential_id = None;
        let original = base.pricing().unwrap();
        let mut draft = original.primary().draft().clone();
        draft.billing_profile_version_id = FactId::try_new(profile).unwrap();
        draft.mode = mode;
        if unavailable.is_some() {
            draft.card = None;
        }
        let price = |owner| {
            FrozenRequestPricing::try_new(
                original.pricing_at(),
                owner,
                Default::default(),
                None,
                original.fx(),
            )
            .unwrap()
        };
        let input = |graph, owner| {
            terminal::rated_input(
                graph,
                terminal::token_observations(&base),
                Some(price(owner)),
            )
        };
        if record == 9062 {
            let mut wrong_mode = draft.clone();
            wrong_mode.mode = AccountingMode::CostOnly;
            let wrong_mode = FrozenOwnerPricing::try_for_diagnostic(wrong_mode, None).unwrap();
            assert!(matches!(
                TerminalStore::persist(&db, input(graph.clone(), wrong_mode)).await,
                Err(TerminalStoreError::HistoricalReference(
                    "billing profile owner/mode/scene"
                ))
            ));
            let mut false_free = draft.clone();
            false_free.card = None;
            let false_free = FrozenOwnerPricing::try_for_diagnostic(
                false_free,
                Some(PricingUnavailableReason::MissingBinding),
            )
            .unwrap();
            assert!(matches!(
                TerminalStore::persist(&db, input(graph.clone(), false_free)).await,
                Err(TerminalStoreError::HistoricalReference(
                    "diagnostic price binding"
                ))
            ));
            let wrong_subject = input(graph.clone(), original.primary().clone());
            assert!(matches!(
                TerminalStore::persist(&db, wrong_subject).await,
                Err(TerminalStoreError::InvalidInput)
            ));
        }
        let input = input(
            graph,
            FrozenOwnerPricing::try_for_diagnostic(draft, unavailable).unwrap(),
        );
        let TerminalPersistOutcome::Inserted(saved) =
            TerminalStore::persist(&db, input).await.unwrap()
        else {
            panic!("expected a newly persisted diagnostic");
        };
        assert!(saved.wallet.is_none());
        let detail = RequestQueryRepository::get_detail(&db, saved.request_id)
            .await
            .unwrap();
        assert_eq!(detail.history.primary.unwrap().accounting_mode, mode);
        assert_eq!(detail.summary.totals.cost_status, status);
        assert_eq!(
            detail.summary.totals.wallet_settlement_status,
            WalletSettlementStatus::NotRequired
        );
        assert_eq!(
            detail.summary.data.primary_amount_picos,
            if status == PricingStatus::Rated {
                10
            } else {
                0
            }
        );
    }
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM credit_transaction"),
        "0"
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

async fn assert_diagnostic_terminal(postgres: bool) {
    let mut fixture = super::bootstrap::Fixture::new(postgres);
    let db = fixture.repository().await;
    terminal::seed(&db, AccountingMode::CostOnly, false).await;
    fixture.db.execute(
        "INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision)
           SELECT 8,'diagnostic-manager','Diagnostic manager',TRUE,0,2,2,'manager',password_verifier,
                  '00000000-0000-4000-8000-000000000008',1 FROM users WHERE id=7",
    );
    let actor = FactId::try_new(8).unwrap();
    let base = terminal::input(9050, AccountingMode::CostOnly, None);
    let mut graph = base.terminal().input().clone();
    graph.record.user_id = actor;
    graph.record.request_source = RequestSource::AdminDiagnostic;
    graph.record.api_key_id = None;
    graph.record.api_key_credential_id = None;
    for change in [
        (|g| g.data.wallet_currency_code = Some(MoneyCurrency::Usd))
            as fn(&mut cyder_domain::request_evidence::facts::TerminalRecordInput),
        |g| g.data.primary_wallet_amount_picos = Nonnegative::try_new(1).unwrap(),
        |g| {
            g.data.accounting_flags =
                AccountingFlags::try_new(AccountingFlags::WALLET_REQUIRED).unwrap()
        },
        |g| {
            g.data.accounting_flags =
                AccountingFlags::try_new(AccountingFlags::WALLET_USD_INCLUDED).unwrap()
        },
        |g| g.data.primary_wallet_settlement_status = WalletSettlementStatus::Settled,
    ] {
        let mut bad = graph.clone();
        change(&mut bad);
        assert_eq!(
            TerminalRecord::try_new(bad).unwrap_err().field,
            "record.identity"
        );
    }
    let tool_input = terminal::input_with_tool(9050);
    let mut bad_tool = graph.clone();
    bad_tool.tools = tool_input.terminal().input().tools.clone();
    assert_eq!(
        TerminalRecord::try_new(bad_tool).unwrap_err().field,
        "record.identity"
    );
    let source_pricing = base.pricing().unwrap();
    let pricing = FrozenRequestPricing::try_new(
        source_pricing.pricing_at(),
        FrozenOwnerPricing::try_for_diagnostic(source_pricing.primary().draft().clone(), None)
            .unwrap(),
        Default::default(),
        None,
        source_pricing.fx(),
    )
    .unwrap();
    let build = |graph| {
        terminal::rated_input(
            graph,
            terminal::token_observations(&base),
            Some(pricing.clone()),
        )
    };
    let input = build(graph.clone());
    fixture.db.execute(
        "UPDATE users SET role='user',revision=revision+1,credential_revision=credential_revision+1,
             credential_epoch='00000000-0000-4000-8000-000000000009' WHERE id=8",
    );
    let deny_summary = TerminalRequestInput::new(
        input.terminal().clone(),
        input.rated().clone(),
        input.pricing().cloned().map(Box::new),
        Some(terminal::sensitive(9050)),
    );
    assert!(matches!(
        TerminalStore::persist(&db, deny_summary).await,
        Err(TerminalStoreError::InvalidInput)
    ));
    assert!(matches!(
        TerminalStore::persist_with_test_control(
            &db,
            input.clone(),
            TerminalWriteControl::with_fault(TerminalWriteFault::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreError::Persistence(
            PersistenceError::ResultChannelClosed
        )),
    ));
    let TerminalPersistOutcome::Existing(saved) =
        TerminalStore::persist(&db, input.clone()).await.unwrap()
    else {
        panic!("a lost commit reply must return the saved request");
    };
    assert_eq!(saved.record_id, 9050);
    assert!(saved.wallet.is_none());
    let stored = load_terminal(&db, &saved.request_id).await.unwrap();
    assert_eq!(stored, *input.terminal());
    assert_eq!(
        stored.input().record.owner().unwrap(),
        RequestFactOwner::DiagnosticActor { user_id: actor }
    );
    assert_eq!(stored.input().data.primary_amount_picos.get(), 10);
    assert!(stored.cost_debit_picos().is_none());
    assert_eq!(
        fixture
            .db
            .text("SELECT CAST(count(*) AS TEXT) AS value FROM credit_account"),
        "0",
    );

    let mut wrong_actor = graph;
    wrong_actor.record.user_id = FactId::try_new(7).unwrap();
    assert!(matches!(
        TerminalStore::persist(&db, build(wrong_actor)).await,
        Err(TerminalStoreError::OwnerMismatch)
    ));
    let standard = terminal::input(9051, AccountingMode::CostOnly, None);
    assert!(matches!(
        TerminalStore::persist(&db, standard.clone()).await.unwrap(),
        TerminalPersistOutcome::Inserted(_)
    ));
    let mut legacy_retry = standard.terminal().input().clone();
    legacy_retry.record.request_source = RequestSource::AdminDiagnostic;
    let legacy_retry = TerminalRequestInput::new(
        TerminalRecord::try_new(legacy_retry).unwrap(),
        standard.rated().clone(),
        standard.pricing().cloned().map(Box::new),
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, legacy_retry).await,
        Err(TerminalStoreError::OwnerMismatch)
    ));
    let before = fixture.db.snapshot();
    fixture.db.execute("BEGIN");
    fixture
        .db
        .execute("INSERT INTO credit_account VALUES(8,'USD',100,0,0,1)");
    for (source, key, credential) in [
        ("STANDARD", "NULL", "NULL"),
        ("ADMIN_DIAGNOSTIC", "50", "NULL"),
        ("ADMIN_DIAGNOSTIC", "NULL", "52"),
    ] {
        let sql = format!(
            "INSERT INTO request_record(record_id,request_id,user_id,api_key_id,api_key_credential_id,operation,downstream_protocol,status,visibility,upstream_outcome,actual_response_mode,received_at,persisted_at,total_duration_ms,request_source)
             VALUES(9060,'00000000-0000-0000-0000-000000002364',7,{key},{credential},'CONVERSATION','OPENAI','ERROR','not_visible','NOT_DISPATCHED','NOT_FORMED',100,110,10,'{source}')",
        );
        reject_reason(
            &mut fixture.db,
            &sql,
            "request_record_consumer_identity_check",
        );
    }
    reject_reason(
        &mut fixture.db,
        "INSERT INTO credit_transaction(id,user_id,kind,amount_picos,request_record_id,created_at) VALUES(9950,8,'COST_DEBIT',-1,9050,120)",
        "ledger source owner mismatch",
    );
    reject_reason(
        &mut fixture.db,
        &format!(
            "INSERT INTO request_sensitive_content_summary(request_record_id,summary_payload) VALUES(9050,'{{\"request_id\":\"{}\",\"user_id\":8}}')",
            saved.request_id
        ),
        "sensitive summary does not match request ownership",
    );
    fixture.db.check_foreign_keys();
    fixture.db.execute("ROLLBACK");
    assert_eq!(fixture.db.snapshot(), before);
    assert!(db.runtime().close_and_drain().await.completed);
}

fn reject_reason(db: &mut Database, sql: &str, reason: &str) {
    db.execute("SAVEPOINT invalid_diagnostic_identity");
    let result = db.try_execute(sql);
    db.execute("ROLLBACK TO SAVEPOINT invalid_diagnostic_identity; RELEASE SAVEPOINT invalid_diagnostic_identity");
    assert!(result.unwrap_err().to_string().contains(reason), "{sql}");
}

#[tokio::test]
async fn sqlite_mixed_diagnostics_read_isolation() {
    assert_mixed_diagnostics_read_isolation(false).await;
}

#[tokio::test]
#[ignore = "requires an owned loopback PostgreSQL test resource; run serially"]
async fn postgres_mixed_diagnostics_read_isolation() {
    assert_mixed_diagnostics_read_isolation(true).await;
}

async fn assert_mixed_diagnostics_read_isolation(postgres: bool) {
    use cyder_database::{
        query::RequestFilters,
        request_artifact::RequestArtifactRepository,
        statistics::{
            facts::{FactReadPlan, StatisticsFacts},
            *,
        },
    };
    use cyder_domain::{
        cost::{rate_card::CurrencyCode, rating::FrozenRateCard},
        enums::{ActualResponseMode, RequestRecordStatus, ResponseVisibility, UpstreamOutcome},
        model::BillingScene,
        request_evidence::RequestRecordId,
        statistics::{
            StatisticsRange, StatisticsTimezone, comparison::OperationsComparisonPlan,
            operations::*, quality::QualityFailureScope, self_statistics::*,
        },
        usage::{observation::*, owners::normalize_request_usage},
    };

    let mut fixture = super::bootstrap::Fixture::new(postgres);
    fixture.db.install_registered_base();
    fixture.db.seed_legacy_diagnostics();
    let db = fixture.repository().await;
    let runtime = db.runtime();
    let id = |id| FactId::try_new(id).unwrap();
    db.execute_transactional_fixture_batch("UPDATE users SET role='manager',revision=revision+1,credential_revision=credential_revision+1,credential_epoch='00000000-0000-4000-8000-000000000009' WHERE id=7;
        INSERT INTO model(id,provider_id,current_version_id,current_public_name,revision,created_at,updated_at) VALUES(30,1,31,'diagnostic-only',0,1,1);
        INSERT INTO model_version_capability(model_version_id,capability) VALUES(31,'CONVERSATION');
        INSERT INTO model_version(id,model_id,provider_id,public_name,upstream_model_name,is_enabled,direct_access_enabled,created_at) VALUES(31,30,1,'diagnostic-only','diagnostic-only-upstream',TRUE,TRUE,1);
        INSERT INTO model_billing_profile(id,model_id,billing_scene,current_version_id,revision,created_at,updated_at) VALUES(60,30,'CONVERSATION',61,0,1,1);
        INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES(61,60,30,'COST_ONLY',100,1);
        INSERT INTO pricing_adjustment(id,model_id,name,factor_permille,starts_at,ends_at,created_at) VALUES(700,30,'Known zero',0,2,300,1);").await.unwrap();

    let ordinary = terminal::input(9053, AccountingMode::WalletAndCost, None);
    let ordinary_id = ordinary
        .terminal()
        .input()
        .record
        .request_id
        .as_str()
        .to_owned();
    TerminalStore::persist(&db, ordinary).await.unwrap();

    let base = terminal::input(9054, AccountingMode::CostOnly, Some((700, 0)));
    let mut graph = base.terminal().input().clone();
    graph.record.request_source = RequestSource::AdminDiagnostic;
    graph.record.api_key_id = None;
    graph.record.api_key_credential_id = None;
    graph.record.model_id = Some(id(30));
    graph.record.model_version_id = Some(id(31));
    graph.record.received_at = 200;
    graph.record.persisted_at = 210;
    graph.artifacts[0].captured_at = 209;
    graph.artifacts[0].object_state_updated_at = 210;
    graph.data.detail_json.upstream_request_sent_at = Some(200);
    let system_id = graph.record.request_id.as_str().to_owned();
    let mut owner = base.pricing().unwrap().primary().draft().clone();
    owner.model_version_id = id(31);
    owner.billing_profile_version_id = id(61);
    let card = owner.card.as_ref().unwrap();
    owner.card = Some(
        FrozenRateCard::try_new(
            card.version_id(),
            card.currency(),
            card.pricing().clone(),
            1,
            None,
            200,
        )
        .unwrap(),
    );
    let identity = UsageComponentIdentity::new(
        1,
        UsageComponentRole::Primary,
        BillingScene::Conversation,
        1,
        30,
        31,
        "diagnostic-only",
        "diagnostic-only-upstream",
    )
    .unwrap();
    let mut observation =
        UsageComponentObservation::new(identity, UsageProducerProfile::OpenAiConversation).unwrap();
    for key in [TOKEN_INPUT_STANDARD, TOKEN_OUTPUT_STANDARD] {
        observation
            .observe_quantity(
                key,
                0,
                UsageQuantitySource::ProviderReported,
                UsageAccountingRole::Chargeable,
                UsageObservationSemantics::TerminalAbsolute,
            )
            .unwrap();
    }
    observation.observe_terminal();
    let mut observations = RequestUsageObservation::default();
    observations.add_component(observation).unwrap();
    let usage =
        normalize_request_usage(&observations.freeze(UsageFactFinality::Final).unwrap()).unwrap();
    let pricing = FrozenRequestPricing::try_new(
        200,
        FrozenOwnerPricing::try_for_diagnostic(owner, None).unwrap(),
        Default::default(),
        None,
        base.pricing().unwrap().fx(),
    )
    .unwrap();
    TerminalStore::persist(
        &db,
        terminal::rated_input(graph.clone(), usage, Some(pricing)),
    )
    .await
    .unwrap();

    graph.record.record_id = id(9055);
    graph.record.request_id =
        RequestRecordId::parse(uuid::Uuid::from_u128(9055).hyphenated().to_string()).unwrap();
    let stopped_id = graph.record.request_id.as_str().to_owned();
    graph.record.user_id = id(8);
    graph.record.status = RequestRecordStatus::Error;
    graph.record.upstream_outcome = UpstreamOutcome::NotDispatched;
    graph.record.actual_response_mode = ActualResponseMode::NotFormed;
    graph.record.visibility = ResponseVisibility::NotVisible;
    graph.record.upstream_http_status = None;
    graph.record.upstream_request_sent_after_ms = None;
    graph.record.provider_credential_id = None;
    graph.data.first_response_body_after_ms = None;
    graph.data.detail_json =
        serde_json::from_value(serde_json::json!({"terminal_stage":"PRE_DISPATCH"})).unwrap();
    graph.artifacts.clear();
    TerminalStore::persist(&db, terminal::rated_input(graph, Default::default(), None))
        .await
        .unwrap();

    let personal_filter = RequestFilters {
        personal_owner: Some(7),
        ..Default::default()
    };
    let personal =
        RequestQueryRepository::list_cursor(&runtime, personal_filter.clone(), 300, None, None, 1)
            .await
            .unwrap();
    assert_eq!(personal.total, 2);
    assert_eq!(personal.items[0].record.request_id, ordinary_id);
    assert!(personal.next.is_some());
    let diagnostic_filter = RequestFilters {
        request_source: Some("ADMIN_DIAGNOSTIC".into()),
        ..personal_filter
    };
    assert_eq!(
        RequestQueryRepository::list_numbered(&runtime, diagnostic_filter, 300, 1, 10)
            .await
            .unwrap()
            .total,
        0
    );
    for request in [CHARGED, COST_ONLY, &system_id, &stopped_id] {
        for user in [7, 8] {
            assert!(
                RequestQueryRepository::get_user_detail(&runtime, user, request.into())
                    .await
                    .unwrap()
                    .is_none()
            );
            assert!(
                RequestQueryRepository::get_user_request(&runtime, user, request.into())
                    .await
                    .unwrap()
                    .is_none()
            );
        }
    }
    assert!(
        RequestQueryRepository::get_user_detail(&runtime, 8, ordinary_id.clone())
            .await
            .unwrap()
            .is_none()
    );
    for (filter, total) in [
        (RequestFilters::default(), 6),
        (
            RequestFilters {
                request_source: Some("ADMIN_DIAGNOSTIC".into()),
                ..Default::default()
            },
            4,
        ),
        (
            RequestFilters {
                user_id: Some(7),
                ..Default::default()
            },
            4,
        ),
        (
            RequestFilters {
                api_key_id: Some(50),
                ..Default::default()
            },
            4,
        ),
    ] {
        assert_eq!(
            RequestQueryRepository::list_numbered(&runtime, filter, 300, 1, 10)
                .await
                .unwrap()
                .total,
            total
        );
    }

    let ledger = UserSelfCreditRepository::transactions(&runtime, 7, i64::MAX, None, 10)
        .await
        .unwrap();
    assert_eq!(ledger.items.len(), 3);
    let old = ledger.items.iter().find(|row| row.id == DEBIT_ID).unwrap();
    assert_eq!(
        (old.amount_picos, old.created_at, old.request_id.as_deref()),
        (-11, DEBIT_AT, None)
    );
    let new = ledger
        .items
        .iter()
        .find(|row| row.request_id.as_deref() == Some(ordinary_id.as_str()))
        .unwrap();
    assert_eq!(new.amount_picos, -10);
    let wallet = WalletRepository::get(&runtime, 7).await.unwrap();
    assert_eq!(
        (wallet.amounts().available(), wallet.amounts().consumed()),
        (79, 21)
    );

    let historic = RequestQueryRepository::get_detail(&runtime, CHARGED.into())
        .await
        .unwrap();
    assert_eq!(historic.summary.diagnostic_actor.unwrap().user_id, 7);
    assert_eq!(historic.summary.record.api_key_id, Some(50));
    assert_eq!(historic.summary.totals.wallet_amount_picos.get(), 11);
    let current = RequestQueryRepository::get_detail(&runtime, system_id.clone())
        .await
        .unwrap();
    assert_eq!(current.summary.diagnostic_actor.unwrap().user_id, 7);
    assert_eq!(current.summary.record.api_key_id, None);
    assert_eq!(current.summary.display.api_key_mask, None);
    assert_eq!(
        current.summary.display.provider_credential_mask.as_deref(),
        Some("synthetic-provider")
    );
    assert_eq!(current.summary.totals.cost_status, PricingStatus::Rated);
    assert_eq!(
        current.summary.totals.money.cost,
        [RequestCurrencyAmount {
            currency: MoneyCurrency::Usd,
            amount_picos: "0".into(),
            usd_amount_picos: "0".into()
        }]
    );
    assert_eq!(
        current.summary.totals.wallet_settlement_status,
        WalletSettlementStatus::NotRequired
    );
    for request in [CHARGED, &system_id] {
        assert_eq!(
            RequestArtifactRepository::get_record_context(&runtime, request)
                .await
                .unwrap()
                .artifacts
                .len(),
            1
        );
    }

    let range = StatisticsRange {
        start_ms: 0,
        end_ms: 300,
    };
    let dashboard = StatisticsRepository::management_facts_dashboard(&runtime, 0, 300)
        .await
        .unwrap();
    assert_eq!(dashboard.today.request_count, 6);
    assert_eq!(dashboard.provider_runtime[0].request_count, 5);
    assert_eq!(dashboard.provider_runtime[0].last_request_at, Some(200));
    for summary in [
        StatisticsRepository::personal_facts_today(&runtime, 7, range)
            .await
            .unwrap(),
        StatisticsRepository::personal_facts_lifetime(&runtime, 7, 300)
            .await
            .unwrap(),
    ] {
        assert_eq!(summary.requests.total().unwrap(), 2);
        assert_eq!(summary.wallet.known_debit_picos, 10);
    }
    let records_options =
        RequestQueryRepository::user_filter_options(&runtime, 7, "".into(), 10, 0)
            .await
            .unwrap();
    assert_eq!(
        records_options
            .items
            .iter()
            .map(|row| row.id)
            .collect::<Vec<_>>(),
        [10]
    );
    let personal_options = StatisticsRepository::personal_facts_history_options(
        &runtime,
        StatisticsSelfHistoryOptionsQuery {
            user_id: 7,
            from_ms: 0,
            to_ms: 300,
            kind: StatisticsSelfOptionKind::Physical,
            search: "".into(),
            page: StatisticsSelfPage {
                limit: 10,
                offset: 0,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(personal_options.items.len(), 1);
    assert_eq!(
        personal_options.items[0].identity,
        StatisticsSelfOptionIdentity::Physical(10)
    );
    let ranked = StatisticsRepository::personal_facts_models(
        &runtime,
        StatisticsSelfModelsQuery {
            scope: StatisticsSelfRangeQuery {
                user_id: 7,
                range,
                filters: Default::default(),
            },
            grouping: SelfStatisticsGrouping::Physical,
            order: SelfStatisticsModelOrder::Requests,
            page: StatisticsSelfPage {
                limit: 10,
                offset: 0,
            },
        },
    )
    .await
    .unwrap();
    assert_eq!(ranked.models.total, 1);
    assert_eq!(
        ranked.models.items[0].group,
        SelfStatisticsGroup::Physical(10)
    );

    let mut selection = OperationsSelection {
        view: OperationsView::Request,
        grouping: OperationsGrouping::Physical,
        money_metric: OperationsMoneyMetric::Cost,
        filters: OperationsFilters {
            source: Some(OperationsTrafficSource::FormalDiagnostic),
            provider_id: Some(1),
            ..Default::default()
        },
    };
    let page = StatisticsOperationsPage {
        limit: 10,
        offset: 0,
    };
    let operations = StatisticsRepository::operations_facts_snapshot(
        &runtime,
        StatisticsOperationsQuery {
            plan: OperationsComparisonPlan::for_custom(
                range,
                StatisticsTimezone::parse("UTC").unwrap(),
                300,
                selection,
            )
            .unwrap(),
            page,
            order: StatisticsOperationsOrder::Money,
            include_usage_details: false,
        },
    )
    .await
    .unwrap();
    let totals = &operations.current.totals.totals;
    assert_eq!(totals.requests.total().unwrap(), 4);
    assert_eq!(totals.cost.known_usd_picos, 21);
    assert_eq!(
        totals.cost.source_picos[&CurrencyCode::parse("USD").unwrap()],
        20
    );
    assert_eq!(
        totals.cost.source_picos[&CurrencyCode::parse("CNY").unwrap()],
        7
    );
    assert_eq!(totals.valuation.excluded_components, 1);
    assert_eq!(totals.cost.affected_requests, 1);
    let zero = operations
        .models
        .items
        .iter()
        .find(|item| item.group == OperationsGroup::Physical(30))
        .unwrap();
    assert_eq!(zero.current.totals.cost.known_source_components, 1);
    assert_eq!(
        zero.current.totals.cost.source_picos[&CurrencyCode::parse("USD").unwrap()],
        0
    );

    for (kind, expected) in [
        (StatisticsOperationsOptionKind::User, 7),
        (StatisticsOperationsOptionKind::Key, 50),
    ] {
        let options = StatisticsRepository::operations_facts_options(
            &runtime,
            StatisticsOperationsOptionsQuery {
                range,
                selection,
                kind,
                page,
                search: "".into(),
            },
        )
        .await
        .unwrap();
        assert_eq!(
            options.items.iter().map(|row| row.id).collect::<Vec<_>>(),
            [expected]
        );
    }
    selection.filters.user_id = Some(7);
    let counted = StatisticsFacts::fold(
        &runtime,
        FactReadPlan::ranges(selection, vec![range]).unwrap(),
        0,
        |count, facts| {
            assert_eq!(facts.request.dimensions.user.as_ref().unwrap().id, 7);
            *count += 1;
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(counted, 2);
    selection.filters.user_id = None;
    let counted = StatisticsFacts::fold(
        &runtime,
        FactReadPlan::ranges(selection, vec![range]).unwrap(),
        0,
        |count, facts| {
            if facts.request.dimensions.request_record_id >= 9054 {
                assert!(
                    facts.request.dimensions.user.is_none()
                        && facts.request.dimensions.api_key.is_none()
                );
                if facts.request.dimensions.request_record_id == 9055 {
                    assert_eq!(facts.failure.unwrap().scope, QualityFailureScope::Global);
                }
            }
            *count += 1;
            Ok(())
        },
    )
    .await
    .unwrap();
    assert_eq!(counted, 4);
    assert!(runtime.close_and_drain().await.completed);
}
