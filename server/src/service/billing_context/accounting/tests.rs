use super::*;
use crate::service::{
    bootstrap::TestAppStateBuilder,
    rating_context::accounting::tests::{card, target},
};
use cyder_database::TestDatabase;
use cyder_domain::{
    cost::accounting::AccountingMode,
    model::BillingScene,
    usage::observation::{UsageComponentIdentity, UsageComponentRole},
};
use std::{sync::Arc, time::Duration};

mod boundary;

#[tokio::test]
async fn diagnostic_price_time_boundary_distinguishes_no_card_and_unavailable() {
    use cyder_domain::cost::rating::DiagnosticCostParticipation;
    use std::sync::atomic::{AtomicI64, Ordering};

    let db = TestDatabase::new_sqlite_default("diagnostic-price-boundary.sqlite").await;
    let fx_at = chrono::Utc::now().timestamp_millis();
    let initial_at = fx_at + 10;
    let card_at = initial_at + 400;
    card(&db, "CNY", card_at).await;
    let fx = seed_fx(&db, fx_at).await;
    let clock = Arc::new(AtomicI64::new(initial_at));
    let state = TestAppStateBuilder::new(db.clone())
        .fx_clock({
            let clock = Arc::clone(&clock);
            Arc::new(move || clock.load(Ordering::Relaxed))
        })
        .build()
        .await;
    let catalog = state.catalog();
    let deadline = || Instant::now() + Duration::from_secs(2);
    let request = |mode, card| AccountingDispatchTarget {
        subject: AccountingSubject::Diagnostic,
        ..dispatch(mode, card)
    };
    let charged_mode = AccountingMode::WalletAndCost;
    let early =
        resolve_dispatch_accounting_context(&state, request(charged_mode, Some(100)), deadline())
            .await
            .unwrap();
    assert!(early.snapshot().credit.is_none());
    assert_eq!(early.frozen_fx(), fx);
    assert_eq!(early.snapshot().valid_until, Some(card_at));
    assert_eq!(
        early
            .snapshot()
            .request
            .primary()
            .diagnostic_participation(),
        Some(DiagnosticCostParticipation::NoEffectiveRateCard)
    );
    assert!(
        early
            .at_dispatch_boundary_with_clock(&catalog, initial_at, || initial_at)
            .await
            .unwrap()
            .snapshot
            .is_some()
    );
    assert!(
        early
            .at_dispatch_boundary_with_clock(&catalog, card_at, || card_at)
            .await
            .unwrap()
            .snapshot
            .is_none()
    );

    clock.store(card_at, Ordering::Relaxed);
    let current =
        resolve_dispatch_accounting_context(&state, request(charged_mode, Some(100)), deadline())
            .await
            .unwrap();
    assert_eq!(current.frozen_fx(), early.frozen_fx());
    assert_eq!(
        current
            .snapshot()
            .request
            .primary()
            .diagnostic_participation(),
        Some(DiagnosticCostParticipation::Calculate)
    );
    assert!(!current.snapshot().rating.requires_wallet());
    let waived =
        resolve_dispatch_accounting_context(&state, request(charged_mode, None), deadline())
            .await
            .unwrap();
    assert_eq!(
        waived
            .snapshot()
            .request
            .primary()
            .diagnostic_participation(),
        Some(DiagnosticCostParticipation::MissingBinding)
    );
    let disabled = resolve_dispatch_accounting_context_with_fx(
        &state,
        request(AccountingMode::WalletOnly, Some(100)),
        Instant::now(),
        Some(current.frozen_fx()),
    )
    .await
    .unwrap();
    assert_eq!(
        disabled
            .snapshot()
            .request
            .primary()
            .diagnostic_participation(),
        Some(DiagnosticCostParticipation::CostDisabled)
    );
    let timeout = resolve_dispatch_accounting_context_with_fx(
        &state,
        request(charged_mode, Some(100)),
        Instant::now(),
        Some(current.frozen_fx()),
    )
    .await
    .unwrap();
    assert_eq!(
        timeout
            .snapshot()
            .request
            .primary()
            .diagnostic_participation(),
        Some(DiagnosticCostParticipation::PriceUnavailable(
            PricingUnavailableReason::LookupTimeout
        ))
    );
    assert!(timeout.snapshot().request.primary().includes_cost());

    let no_profile =
        resolve_current_accounting_context(&state, request(charged_mode, Some(100)), deadline())
            .await;
    assert_eq!(
        no_profile.err().unwrap().kind,
        BillingPreflightFailureKind::InvalidRateCardBinding
    );
    clock.store(fx_at - 1, Ordering::Relaxed);
    let rolled_back = resolve_dispatch_accounting_context(
        &state,
        request(AccountingMode::WalletOnly, None),
        deadline(),
    )
    .await;
    assert_eq!(
        rolled_back.err().unwrap().kind,
        BillingPreflightFailureKind::FxIntegrity
    );
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

pub(super) fn dispatch(mode: AccountingMode, binding: Option<i64>) -> AccountingDispatchTarget {
    AccountingDispatchTarget {
        request_id: "00000000-0000-0000-0000-000000006601".into(),
        subject: AccountingSubject::ConsumerKey(2),
        components: vec![target(mode, binding)],
        known_price_facts: vec![],
    }
}

pub(super) async fn account(db: &TestDatabase, status: &str, balance: i64) -> i64 {
    let amount = balance.checked_mul(1_000_000).unwrap();
    db.execute_transactional_fixture_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(7,'accounting_owner','Accounting owner',TRUE,0,1,1,'user','$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture','00000000-0000-4000-8000-000000000001',1);
INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(2,7,'accounting',TRUE,0,1,1);
INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(3,2,'{}','synthetic-key',1);
INSERT INTO credit_account VALUES(7,'USD',{amount},0,0,1);
INSERT INTO credit_transaction(id,user_id,kind,amount_picos,created_at) SELECT 4,7,'OPENING_GRANT',{amount},1 WHERE {amount}>0;", "a".repeat(64))).await.unwrap();
    if status == "CLOSED" {
        db.execute_batch("DELETE FROM credit_account WHERE user_id=7")
            .await
            .unwrap();
    }
    7
}

#[tokio::test]
async fn non_wallet_modes_never_depend_on_missing_empty_closed_or_unavailable_wallets() {
    for (case, expected) in [
        (0, BillingPreflightFailureKind::CreditAccountMissing),
        (1, BillingPreflightFailureKind::CreditBalanceExhausted),
        (2, BillingPreflightFailureKind::CreditAccountMissing),
        (3, BillingPreflightFailureKind::CreditUnavailable),
    ] {
        let db = TestDatabase::new_sqlite_default("accounting-no-wallet.sqlite").await;
        card(&db, "CNY", 20).await;
        if case == 1 {
            account(&db, "OPEN", 0).await;
        }
        if case == 2 {
            account(&db, "CLOSED", 0).await;
        }
        if case == 3 {
            account(&db, "OPEN", 0).await;
        }
        seed_fx(&db, chrono::Utc::now().timestamp_millis()).await;
        let state = TestAppStateBuilder::new(db.clone())
            .fx_clock(Arc::new(|| 1_900_000_000_000))
            .build()
            .await;
        if case == 3 {
            db.execute_batch("DROP TABLE credit_account").await.unwrap();
        }
        for mode in [AccountingMode::ValuationOnly, AccountingMode::CostOnly] {
            let resolved = resolve_dispatch_accounting_context(
                &state,
                dispatch(mode, Some(100)),
                Instant::now() + Duration::from_secs(1),
            )
            .await
            .unwrap();
            assert!(resolved.snapshot().rating.components()[0].valuation_ready());
            assert_eq!(resolved.snapshot().credit, None);
            assert_eq!(resolved.snapshot().rating.account_currency(), None);
            assert!(resolved.snapshot().credit.is_none());
        }
        let rejected = resolve_dispatch_accounting_context(
            &state,
            dispatch(AccountingMode::WalletOnly, Some(100)),
            Instant::now() + Duration::from_secs(1),
        )
        .await;
        assert_eq!(rejected.err().expect("wallet must reject").kind, expected);
        assert!(state.evidence_writer().close_and_drain().await.completed);
    }
}

#[tokio::test]
async fn mixed_wallet_and_unpriced_tool_retains_owner_identity_without_reserving_balance() {
    let db = TestDatabase::new_sqlite_default("accounting-mixed-admission.sqlite").await;
    card(&db, "USD", 20).await;
    let account_id = account(&db, "OPEN", 100).await;
    let wallet_before = WalletRepository::get(&db, account_id).await.unwrap();
    seed_fx(&db, chrono::Utc::now().timestamp_millis()).await;
    let state = TestAppStateBuilder::new(db.clone())
        .fx_clock(Arc::new(|| 1_900_000_000_000))
        .build()
        .await;
    let mut request = dispatch(AccountingMode::WalletOnly, Some(100));
    let mut tool = target(AccountingMode::CostOnly, None);
    tool.identity = UsageComponentIdentity::new(
        2,
        UsageComponentRole::HostedImageTool,
        BillingScene::HostedImageTool,
        1,
        20,
        21,
        "tool",
        "native-tool",
    )
    .unwrap();
    tool.profile.model_id = 20;
    tool.profile.scene = BillingScene::HostedImageTool;
    tool.profile.profile_id = 40;
    tool.profile.profile_version_id = 41;
    request.components.push(tool);
    let resolved = resolve_dispatch_accounting_context(
        &state,
        request,
        Instant::now() + Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(resolved.snapshot().rating.components().len(), 2);
    assert_eq!(
        resolved.snapshot().rating.components()[1].pricing,
        ComponentPrice::Unavailable(PricingUnavailableReason::MissingBinding)
    );
    assert_eq!(
        WalletRepository::get(&db, account_id).await.unwrap(),
        wallet_before
    );
    let rejected = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::WalletAndCost, Some(999)),
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(
        rejected.err().unwrap().kind,
        BillingPreflightFailureKind::RateCardUnavailable
    );
    assert_eq!(
        WalletRepository::get(&db, account_id).await.unwrap(),
        wallet_before
    );
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

#[tokio::test]
async fn exhausted_price_budget_downgrades_non_wallet_valuation_but_never_wallet_admission() {
    let db = TestDatabase::new_sqlite_default("accounting-budget.sqlite").await;
    card(&db, "USD", 20).await;
    let fx = seed_fx(&db, chrono::Utc::now().timestamp_millis()).await;
    let state = TestAppStateBuilder::new(db)
        .fx_clock(Arc::new(|| 1_900_000_000_000))
        .build()
        .await;
    let resolved = resolve_dispatch_accounting_context_with_fx(
        &state,
        dispatch(AccountingMode::CostOnly, Some(100)),
        Instant::now(),
        Some(fx),
    )
    .await
    .unwrap();
    assert_eq!(
        resolved.snapshot().rating.components()[0].pricing,
        ComponentPrice::Unavailable(PricingUnavailableReason::LookupTimeout)
    );
    let deadline = Instant::now();
    let rejected = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::WalletOnly, Some(100)),
        deadline,
    )
    .await;
    assert_eq!(
        rejected.err().unwrap().kind,
        BillingPreflightFailureKind::LookupTimeout
    );
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

#[test]
fn readiness_only_requires_binding_when_wallet_policy_is_enabled() {
    for mode in AccountingMode::ALL {
        let profile = target(mode, None).profile;
        assert_eq!(
            project_model_accounting_readiness(Some(&profile)),
            if mode.requires_wallet() {
                ModelAccountingReadiness::MissingRateCardBinding
            } else {
                ModelAccountingReadiness::NonWallet
            }
        );
        let profile = target(mode, Some(100)).profile;
        assert_eq!(
            project_model_accounting_readiness(Some(&profile)),
            if mode.requires_wallet() {
                ModelAccountingReadiness::WalletReady
            } else {
                ModelAccountingReadiness::NonWallet
            }
        );
    }
    assert_eq!(
        project_model_accounting_readiness(None),
        ModelAccountingReadiness::MissingRateCardBinding
    );
}

pub(super) fn boundary_fx() -> FxRateFact {
    use cyder_domain::fx::{FxFactCandidate, FxRatio};
    FxRateFact::try_new(
        900,
        FxFactCandidate::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        1,
    )
    .unwrap()
}
pub(super) async fn seed_fx(db: &TestDatabase, at: i64) -> FxRateFact {
    use cyder_database::fx_rate::FxRateRepository as Fx;
    let state = Fx::control(db).await.unwrap();
    Fx::manual(db, state.pair(), boundary_fx().candidate().clone(), at)
        .await
        .unwrap()
        .state
        .current()
        .unwrap()
        .clone()
}
