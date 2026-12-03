//! Native reference validation, wallet boundaries and transaction interleavings.
use cyder_database::test_support::terminal::{input, seed};
use cyder_database::{
    TestDatabase, catalog::rate_card::RateCardPricingRepository as Cards,
    credit_account::WalletRepository as Wallets, terminal::*,
};
use cyder_domain::{
    cost::{
        accounting::AccountingMode,
        rate_card::{ChargeTrigger, CurrencyCode, *},
        rating::{request::*, *},
    },
    fx::FxRatio,
    model::BillingScene,
    request_evidence::facts::*,
};
use diesel::{Connection, QueryableByName, RunQueryDsl, sql_types::BigInt};
use std::time::Duration;
fn id(n: i64) -> FactId {
    FactId::try_new(n).unwrap()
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
                    i.clone(),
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
    let TerminalPersistOutcome::Inserted(commit) =
        TerminalStore::persist(&db, i.clone()).await.unwrap()
    else {
        panic!("first write")
    };
    assert_eq!(commit.persisted_at, 110);
    let stored =
        cyder_database::test_support::terminal_read::load_terminal(&db, &commit.request_id)
            .await
            .unwrap();
    assert_eq!(stored.input().record.persisted_at, commit.persisted_at);
    assert_eq!(
        stored,
        *i.terminal(),
        "the committed immutable facts retain their preparation timestamp"
    );
    assert_eq!(
        stored.input().record.request_source,
        RequestSource::Standard
    );
    assert_eq!(
        stored.input().data.request_transform_status,
        TransformStatus::Unknown
    );
    assert_eq!(
        stored.input().data.response_transform_status,
        TransformStatus::Unknown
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
            "SELECT COUNT(*) AS count FROM request_record r JOIN request_record_data d ON d.request_record_id=r.record_id JOIN request_artifact a ON a.request_record_id=r.record_id WHERE d.primary_wallet_amount_picos=10"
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
    let retry = TerminalRequestInput::new(
        TerminalRecord::try_new(changed).unwrap(),
        i.rated().clone(),
        None,
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, retry).await.unwrap(),
        TerminalPersistOutcome::Existing(_)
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
        TerminalStore::persist_with_test_control(
            &db,
            i.clone(),
            TerminalWriteControl::with_fault(TerminalWriteFault::LostReplyAfterCommit)
        )
        .await,
        Err(TerminalStoreError::Persistence(
            cyder_database::error::PersistenceError::ResultChannelClosed
        ))
    ));
    let before = Wallets::get(&db, 7).await.unwrap();
    let TerminalPersistOutcome::Existing(old) =
        TerminalStore::persist(&db, i.clone()).await.unwrap()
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
    let conflict = TerminalRequestInput::new(
        TerminalRecord::try_new(other).unwrap(),
        i.rated().clone(),
        i.pricing().cloned().map(Box::new),
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, conflict).await,
        Err(TerminalStoreError::IdempotencyConflict)
    ));
    let runtime = db.runtime();
    let mut tasks = vec![];
    for _ in 0..8 {
        let runtime = runtime.clone();
        let i = i.clone();
        tasks.push(tokio::spawn(async move {
            TerminalStore::persist(&runtime, i).await
        }));
    }
    for t in tasks {
        assert!(matches!(
            t.await.unwrap().unwrap(),
            TerminalPersistOutcome::Existing(_)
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
    let TerminalPersistOutcome::Inserted(c) = TerminalStore::persist(&db, i.clone()).await.unwrap()
    else {
        panic!("first write")
    };
    assert!(c.wallet.is_none());
    let TerminalPersistOutcome::Existing(c) = TerminalStore::persist(&db, i).await.unwrap() else {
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

async fn adjustment_interleavings(db: TestDatabase) {
    use cyder_database::catalog::{CatalogPersistenceError, CatalogRepository as Catalog};
    use cyder_domain::cost::pricing_adjustment::PricingAdjustment;
    seed(&db, AccountingMode::WalletAndCost, true).await;
    for id in [301, 300] {
        Catalog::insert_adjustment(
            &db,
            PricingAdjustment {
                id,
                model_id: 10,
                name: format!("Terminal {id}"),
                description: None,
                factor_permille: 500,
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
                TerminalStore::persist(
                    &db,
                    input(9301, AccountingMode::WalletAndCost, Some((301, 500)))
                )
                .await,
                Err(TerminalStoreError::HistoricalReference("adjustment"))
            ));
        }
    }
    let barrier = TerminalWriteBarrier::default();
    let runtime = db.runtime();
    let control = TerminalWriteControl::with_barrier(barrier.clone());
    let commit = tokio::spawn(async move {
        TerminalStore::persist_with_test_control(
            &runtime,
            input(9300, AccountingMode::WalletAndCost, Some((300, 500))),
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
        TerminalPersistOutcome::Inserted(_)
    ));
    assert!(matches!(
        deletion.await.unwrap(),
        Err(CatalogPersistenceError::InvalidBinding)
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
    // Freeze before stopping at the identical pricing millisecond. A timestamp
    // alone cannot negate an already captured adjustment at that boundary.
    let frozen = input(9302, AccountingMode::WalletAndCost, Some((300, 500)));
    Catalog::stop_adjustment(&db, 300, 100).await.unwrap();
    let wallet_before = Wallets::get(&db, 7).await.unwrap();
    TerminalStore::persist(&db, frozen.clone()).await.unwrap();
    let detail = cyder_database::query::RequestQueryRepository::get_detail(
        &db,
        frozen
            .terminal()
            .input()
            .record
            .request_id
            .as_str()
            .to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(detail.summary.data.primary_amount_picos, 5);
    assert_eq!(detail.billing.adjustment_factor_permille, Some(500));
    assert_eq!(detail.billing.pricing_adjustment_id.unwrap().get(), 300);
    let wallet = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(
        wallet.amounts().available(),
        wallet_before.amounts().available() - 5
    );
    assert_eq!(
        wallet.amounts().consumed(),
        wallet_before.amounts().consumed() + 5
    );
    assert_eq!(wallet.revision(), wallet_before.revision() + 1);
    let committed = crate::support::snapshot(&db);
    assert!(matches!(
        TerminalStore::persist(&db, frozen).await.unwrap(),
        TerminalPersistOutcome::Existing(_)
    ));
    assert_eq!(crate::support::snapshot(&db), committed);
    cyder_database::test_support::terminal::seed_tool(&db).await;
    for (id, model_id, starts_at, ends_at) in
        [(302, 10, 300, 400), (303, 10, 1, 50), (305, 20, 80, 200)]
    {
        Catalog::insert_adjustment(
            &db,
            PricingAdjustment {
                id,
                model_id,
                name: format!("Forged terms {id}"),
                description: None,
                factor_permille: 500,
                starts_at,
                ends_at,
                stopped_at: None,
                created_at: 1,
            },
        )
        .await
        .unwrap();
    }
    let before = crate::support::snapshot(&db);
    for (index, (adjustment, factor)) in
        [(300, 600), (302, 500), (303, 500), (305, 500), (304, 500)]
            .into_iter()
            .enumerate()
    {
        let value = input(
            9310 + index as i64,
            AccountingMode::WalletAndCost,
            Some((adjustment, factor)),
        );
        value.verify_first_write().unwrap();
        assert!(
            matches!(
                TerminalStore::persist(&db, value).await,
                Err(TerminalStoreError::HistoricalReference(_))
            ),
            "adjustment {adjustment} factor {factor}"
        );
        assert_eq!(crate::support::snapshot(&db), before);
    }
    db.runtime().close_and_drain().await;
}
async fn reference_forgery(db: TestDatabase) {
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let original = Wallets::get(&db, 7).await.unwrap();
    // Recomputed money still fits the row contract, but the immutable stored
    // profile has another mode. First-write validation must reject the reference.
    assert!(matches!(
        TerminalStore::persist(&db, input(9310, AccountingMode::WalletOnly, None)).await,
        Err(TerminalStoreError::HistoricalReference(_))
    ));
    let value = input(9311, AccountingMode::WalletAndCost, None);
    let context = value.pricing().unwrap();
    // The captured gate fact is still checked even when every owner uses USD
    // and no FX use appears in saved billing. Check ratio, time and missing ID.
    assert!(value.terminal().input().data.billing_json.fx.is_empty());
    for (fact, numerator, effective_at) in [(500, 8, 1), (500, 7, 2), (599, 7, 1)] {
        let forged = FrozenRequestPricing::try_new(
            context.pricing_at(),
            context.primary().clone(),
            Default::default(),
            context.wallet_currency(),
            FrozenRequestFx::try_new(
                id(fact),
                FxRatio::try_new(numerator, 1).unwrap(),
                effective_at,
            )
            .unwrap(),
        )
        .unwrap();
        let forged = TerminalRequestInput::new(
            value.terminal().clone(),
            value.rated().clone(),
            Some(Box::new(forged)),
            None,
        );
        forged.verify_first_write().unwrap();
        let error = TerminalStore::persist(&db, forged).await.unwrap_err();
        let expected = if fact == 599 {
            "FX fact"
        } else {
            "frozen FX fact/use"
        };
        assert!(
            matches!(&error, TerminalStoreError::HistoricalReference(reason) if *reason == expected),
            "fact {fact}: {error:?}"
        );
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), original);
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS count FROM request_record"),
            0
        );
    }
    db.runtime().close_and_drain().await;
}

async fn partial_and_zero(db: TestDatabase) {
    use cyder_database::catalog::CatalogRepository as Catalog;
    use cyder_database::test_support::terminal::input_with_output;
    use cyder_domain::cost::pricing_adjustment::PricingAdjustment;
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let partial = input_with_output(9400, AccountingMode::WalletAndCost, None, 1);
    assert_eq!(
        partial
            .terminal()
            .input()
            .data
            .primary_wallet_settlement_status,
        WalletSettlementStatus::PartiallySettled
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
    TerminalStore::persist(&db, partial.clone()).await.unwrap();
    TerminalStore::persist(&db, partial).await.unwrap();
    let w = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(w.amounts().available(), -5);
    assert_eq!(w.amounts().consumed(), 10);
    assert_eq!(w.revision(), 1);
    Catalog::insert_adjustment(
        &db,
        PricingAdjustment {
            id: 400,
            model_id: 10,
            name: "Zero factor".into(),
            description: None,
            factor_permille: 0,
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
        WalletSettlementStatus::PartiallySettled
    );
    TerminalStore::persist(&db, partial_zero.clone())
        .await
        .unwrap();
    TerminalStore::persist(&db, partial_zero).await.unwrap();
    let w = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(w.amounts().available(), -5);
    assert_eq!(w.amounts().consumed(), 10);
    assert_eq!(
        w.revision(),
        1,
        "zero debit does not mutate the wallet even when settlement is partial"
    );
    let zero = input(9402, AccountingMode::WalletAndCost, Some((400, 0)));
    assert_eq!(
        zero.terminal()
            .input()
            .data
            .primary_wallet_settlement_status,
        WalletSettlementStatus::Settled
    );
    TerminalStore::persist(&db, zero).await.unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), w);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    // Unknown required pricing persists its status without inventing a debit,
    // a wallet mutation or the retired unknown-exposure counter.
    let base = input(9405, AccountingMode::WalletAndCost, None);
    let context = base.pricing().unwrap();
    let mut owner = context.primary().draft().clone();
    owner.card = None;
    let context = FrozenRequestPricing::try_new(
        100,
        cyder_domain::cost::rating::FrozenOwnerPricing::try_new(owner).unwrap(),
        Default::default(),
        Some(MoneyCurrency::Usd),
        context.fx(),
    )
    .unwrap();
    let unavailable = cyder_database::test_support::terminal::rated_input(
        base.terminal().input().clone(),
        cyder_database::test_support::terminal::normalized_usage(0, 0),
        Some(context),
    );
    assert_eq!(
        unavailable.terminal().input().data.primary_pricing_status,
        PricingStatus::Unrated
    );
    assert_eq!(
        unavailable
            .terminal()
            .input()
            .data
            .primary_wallet_settlement_status,
        WalletSettlementStatus::Unsettled
    );
    TerminalStore::persist(&db, unavailable.clone())
        .await
        .unwrap();
    assert!(matches!(
        TerminalStore::persist(&db, unavailable).await.unwrap(),
        TerminalPersistOutcome::Existing(_)
    ));
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), w);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS count FROM credit_transaction WHERE request_record_id=9405"
        ),
        0
    );
    // Scalar revisions are not inferred from ledger row counts. A known-zero
    // settlement needs no revision increment, even at the representable limit.
    db.execute_batch(format!(
        "UPDATE credit_account SET revision={} WHERE user_id=7",
        i64::MAX
    ))
    .await
    .unwrap();
    TerminalStore::persist(
        &db,
        input(9403, AccountingMode::WalletAndCost, Some((400, 0))),
    )
    .await
    .unwrap();
    assert_eq!(Wallets::get(&db, 7).await.unwrap().revision(), i64::MAX);
    let before = Wallets::get(&db, 7).await.unwrap();
    assert!(matches!(
        TerminalStore::persist(&db, input(9404, AccountingMode::WalletAndCost, None)).await,
        Err(TerminalStoreError::Wallet(
            cyder_domain::credit::wallet::CreditError::Overflow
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

async fn tool_atomic(db: TestDatabase) {
    use cyder_database::test_support::terminal::{input_with_tool, seed_tool};
    seed(&db, AccountingMode::WalletAndCost, true).await;
    seed_tool(&db).await;
    let i = input_with_tool(9500);
    assert_eq!(i.cost_debit_picos(), Some(-11));
    let tool = i.terminal().input().tools.first().unwrap();
    assert_eq!(tool.model_version_id.unwrap().get(), 21);
    assert_eq!(tool.usd_amount_picos.get(), 1);
    let before = Wallets::get(&db, 7).await.unwrap();
    for fault in [
        TerminalWriteFault::AfterTool,
        TerminalWriteFault::AfterLedger,
    ] {
        assert!(matches!(
            TerminalStore::persist_with_test_control(
                &db,
                i.clone(),
                TerminalWriteControl::with_fault(fault)
            )
            .await,
            Err(TerminalStoreError::InjectedFailure)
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
    TerminalStore::persist(&db, i.clone()).await.unwrap();
    let stored = cyder_database::test_support::terminal_read::load_terminal(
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
    TerminalStore::persist(&db, i).await.unwrap();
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
    db.runtime().close_and_drain().await;
}

async fn ownership_and_auxiliary(db: TestDatabase) {
    use cyder_database::test_support::terminal::{seed_tool, sensitive};
    seed(&db, AccountingMode::WalletAndCost, true).await;
    seed_tool(&db).await;
    db.execute_transactional_fixture_batch("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(8,'other-terminal','Other terminal',TRUE,0,1,1,'user','$argon2id$synthetic-terminal-verifier','00000000-0000-4000-8000-000000000008',1);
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
            0 => graph.record.api_key_credential_id = Some(id(62)),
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
                    cyder_database::sensitive_content::PreparedSensitiveContentSummary::try_new(
                        &cyder_domain::sensitive_content::SensitiveContentSummary::try_new(wrong)
                            .unwrap(),
                    )
                    .unwrap();
            }
        }
        let forged = TerminalRequestInput::new(
            TerminalRecord::try_new(graph).unwrap(),
            value.rated().clone(),
            value.pricing().cloned().map(Box::new),
            Some(summary),
        );
        assert!(
            matches!(
                TerminalStore::persist(&db, forged).await,
                Err(TerminalStoreError::OwnerMismatch | TerminalStoreError::InvalidInput)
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
    db.execute_transactional_fixture_batch("UPDATE users SET is_enabled=FALSE,revision=revision+1,credential_revision=credential_revision+1,credential_epoch='00000000-0000-4000-8000-000000000007' WHERE id=7;
        UPDATE api_key SET name='Current Key',is_enabled=FALSE,revoked_at=200,revision=revision+1,updated_at=200 WHERE id=50;
        UPDATE api_key_credential SET api_key_hash=NULL,revoked_at=200,secret_ciphertext=NULL,secret_nonce=NULL,secret_key_fingerprint=NULL WHERE id=52;
        INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(53,50,'replacement-key-generation','new-key-mask',200);
        INSERT INTO provider_credential(id,provider_id,credential_form,key_mask,secret_ciphertext,secret_nonce,secret_key_fingerprint,secret_hmac,is_enabled,created_at,updated_at,revision) SELECT 4,provider_id,credential_form,'new-provider-mask',secret_ciphertext,secret_nonce,secret_key_fingerprint,'replacement-provider-generation',TRUE,200,200,1 FROM provider_credential WHERE id=3;
        UPDATE provider_credential SET is_enabled=FALSE,deleted_at=200,secret_ciphertext=NULL,secret_nonce=NULL,secret_key_fingerprint=NULL,secret_hmac=NULL,revision=revision+1,updated_at=200 WHERE id=3;
        UPDATE provider SET name='Current Provider',deleted_at=200,revision=revision+1,updated_at=200 WHERE id=1;
        UPDATE logical_model SET deleted_at=200,revision=revision+1 WHERE id=552;".to_owned()).await.unwrap();
    let mut graph = value.terminal().input().clone();
    graph.record.logical_model_id = Some(id(552));
    graph.record.logical_model_version_id = Some(id(553));
    graph.record.requested_model_name = Some("native-logical".into());
    let valid = TerminalRequestInput::new(
        TerminalRecord::try_new(graph).unwrap(),
        value.rated().clone(),
        value.pricing().cloned().map(Box::new),
        Some(sensitive(9600)),
    );
    assert!(matches!(
        TerminalStore::persist(&db, valid.clone()).await.unwrap(),
        TerminalPersistOutcome::Inserted(_)
    ));
    assert_eq!(
        Wallets::get(&db, 7).await.unwrap().amounts().available(),
        -5
    );
    let detail = cyder_database::query::RequestQueryRepository::get_detail(
        &db,
        valid
            .terminal()
            .input()
            .record
            .request_id
            .as_str()
            .to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(detail.summary.record.api_key_credential_id, Some(52));
    assert_eq!(detail.summary.record.provider_credential_id, Some(3));
    assert_eq!(
        detail.summary.display.api_key_name.as_deref(),
        Some("Current Key")
    );
    assert_eq!(
        detail.summary.display.api_key_mask.as_deref(),
        Some("synthetic-key")
    );
    assert_eq!(
        detail.summary.display.provider_name.as_deref(),
        Some("Current Provider")
    );
    assert_eq!(
        detail.summary.display.provider_credential_mask.as_deref(),
        Some("synthetic-provider")
    );
    let mut changed = valid.terminal().input().clone();
    changed.record.api_key_credential_id = Some(id(53));
    let changed = TerminalRequestInput::new(
        TerminalRecord::try_new(changed).unwrap(),
        valid.rated().clone(),
        valid.pricing().cloned().map(Box::new),
        None,
    );
    assert!(matches!(
        TerminalStore::persist(&db, changed).await,
        Err(TerminalStoreError::OwnerMismatch)
    ));
    assert!(matches!(
        TerminalStore::persist(&db, valid).await.unwrap(),
        TerminalPersistOutcome::Existing(_)
    ));
    db.runtime().close_and_drain().await;
}

async fn json_history_references(db: TestDatabase) {
    use cyder_database::{
        catalog::CatalogRepository, pricing_schedule::PricingScheduleRepository,
        request_patch::RequestPatchVersionedWriter,
    };
    use cyder_domain::{
        channel::ApiRequestContractId,
        cost::{pricing_adjustment::PricingAdjustment, pricing_schedule::*},
        enums::{RequestPatchOperation, RequestPatchPlacement},
        request_patch::*,
    };
    seed(&db, AccountingMode::WalletAndCost, true).await;
    let calendar = |start, end| {
        ValidatedPricingSchedule::try_new(PricingSchedulePayload {
            timezone: "UTC".into(),
            rules: vec![BaseRule {
                rule_key: "hours".into(),
                name: "Hours".into(),
                day_kind: BaseDayKind::EveryDay,
                intervals: vec![MinuteInterval {
                    start_minute: start,
                    end_minute: end,
                }],
            }],
            include_dates: vec![],
            exclude_dates: vec![],
        })
        .unwrap()
    };
    let make_schedule = |payload: ValidatedPricingSchedule| PricingScheduleVersion {
        id: 601,
        schedule_id: 600,
        effective_from: 1,
        created_at: 1,
        cancelled_at: None,
        cancellation_reason: None,
        canonical_payload: payload.canonical().into(),
    };
    let schedule = make_schedule(calendar(0, 1440));
    assert!(schedule.preview_at(100).unwrap().matched);
    PricingScheduleRepository::insert_with_initial_version(
        &db,
        PricingScheduleAggregate {
            root: PricingScheduleRoot {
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
    let band = PriceProfile {
        tier_mode: TierMode::None,
        base: PriceBand {
            min_basis_quantity: 0,
            items: vec![PriceItem {
                selector: PriceSelector::RequestCount,
                unit_price: UnitPrice::Flat { amount_picos: 10 },
                charge_trigger: Some(ChargeTrigger::UpstreamDispatched),
            }],
        },
        tiers: vec![],
    };
    let mut alternate = band.clone();
    alternate.base.items[0].unit_price = UnitPrice::Flat { amount_picos: 20 };
    let pricing = ValidatedPricingPayload::try_new(
        BillingScene::Conversation,
        Some(600),
        PricingPayload {
            standard: None,
            scheduled: Some(ScheduledPricing {
                default_profile: band.clone(),
                alternate_profile: alternate,
            }),
        },
    )
    .unwrap();
    Cards::insert_with_initial_version(
        &db,
        RateCardAggregate {
            root: RateCardRoot {
                id: 102,
                name_key: "native scheduled".into(),
                name: "Native scheduled".into(),
                description: None,
                scene: BillingScene::Conversation,
                currency_code: CurrencyCode::parse("USD").unwrap(),
                revision: 0,
                created_at: 1,
                updated_at: 1,
            },
            versions: vec![RateCardVersion {
                id: 103,
                rate_card_id: 102,
                effective_from: 1,
                pricing_payload: pricing.canonical().into(),
                schedule_id: Some(600),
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
    let rules = RequestPatchRulesPayload::from_inputs(
        ApiRequestContractId::ChatCompletions,
        &[RequestPatchRuleInput {
            placement: RequestPatchPlacement::Body,
            target: "/temperature".into(),
            operation: RequestPatchOperation::Set,
            value_json: Some(Some(serde_json::json!(1))),
            description: None,
        }],
    )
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
                rules_payload: rules.canonical().into(),
                created_at: 1,
            },
        },
    )
    .await
    .unwrap();
    CatalogRepository::insert_adjustment(
        &db,
        PricingAdjustment {
            id: 310,
            model_id: 10,
            name: "Actual factor".into(),
            description: None,
            factor_permille: 2000,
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
            FrozenRateCard::try_new(
                id(103),
                MoneyCurrency::Usd,
                pricing.clone(),
                1,
                Some(&selected),
                100,
            )
            .unwrap(),
        );
        if wrong_factor {
            owner.adjustment = Some(FrozenAdjustment::try_new(id(310), 1000).unwrap());
        }
        let context = FrozenRequestPricing::try_new(
            100,
            FrozenOwnerPricing::try_new(owner).unwrap(),
            Default::default(),
            Some(MoneyCurrency::Usd),
            original.pricing().unwrap().fx(),
        )
        .unwrap();
        let rated = rate_request(
            cyder_database::test_support::terminal::normalized_usage(0, 0),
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
        graph.data.detail_json.patch = Some(PatchEvidence {
            version_ids: vec![id(version_id)],
            planned_rules: Some(vec![PatchRuleReference {
                version_id: id(version_id),
                rule_ordinal: ordinal,
            }]),
            result: PatchApplicationResult::Applied,
            evaluation_issue: None,
            overrides: vec![],
            conflicts: vec![],
            failed_rule: None,
        });
        let value = TerminalRequestInput::new(
            TerminalRecord::try_new(graph).unwrap(),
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
            TerminalStore::persist(&db, value).await,
            Err(TerminalStoreError::HistoricalReference(_))
        ));
        assert_eq!(
            scalar(&db, "SELECT COUNT(*) AS count FROM request_record"),
            0
        );
        assert_eq!(Wallets::get(&db, 7).await.unwrap(), before);
    }
    let valid = make(false, 1, 701, false);
    TerminalStore::persist(&db, valid.clone()).await.unwrap();
    let stored = cyder_database::test_support::terminal_read::load_terminal(
        &db,
        valid.terminal().input().record.request_id.as_str(),
    )
    .await
    .unwrap();
    assert_eq!(&stored, valid.terminal());
    assert_eq!(stored.input().data.primary_amount_picos.get(), 20);
    assert_eq!(
        stored
            .input()
            .data
            .billing_json
            .request_charge
            .as_ref()
            .unwrap()
            .unit_amount_picos
            .get(),
        20,
        "the saved matched calendar selects the alternate price, not the default10"
    );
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
        -15
    );
    db.runtime().close_and_drain().await;
}

both!(
    sqlite_atomic_rollback_and_exact_negative_debit,
    postgres_atomic_rollback_and_exact_negative_debit,
    atomic
);

both!(
    sqlite_committed_reply_loss_identity_conflict_and_concurrent_retries,
    postgres_committed_reply_loss_identity_conflict_and_concurrent_retries,
    lost_reply
);

both!(
    sqlite_non_wallet_commit_and_retry,
    postgres_non_wallet_commit_and_retry,
    no_wallet
);

both!(
    sqlite_adjustment_delete_and_terminal_share_model_lock,
    postgres_adjustment_delete_and_terminal_share_model_lock,
    adjustment_interleavings
);

both!(
    sqlite_forged_profile_and_frozen_fx_are_rejected,
    postgres_forged_profile_and_frozen_fx_are_rejected,
    reference_forgery
);

both!(
    sqlite_partial_zero_and_revision_boundaries,
    postgres_partial_zero_and_revision_boundaries,
    partial_and_zero
);

both!(
    sqlite_tool_shares_graph_rollback_and_single_debit,
    postgres_tool_shares_graph_rollback_and_single_debit,
    tool_atomic
);

both!(
    sqlite_owner_summary_validation_and_admitted_disabled_identity,
    postgres_owner_summary_validation_and_admitted_disabled_identity,
    ownership_and_auxiliary
);

both!(
    sqlite_calendar_patch_adjustment_history_is_verified,
    postgres_calendar_patch_adjustment_history_is_verified,
    json_history_references
);
