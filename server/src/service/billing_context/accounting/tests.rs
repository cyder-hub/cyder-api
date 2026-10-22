use super::*;
use crate::service::{
    app_state::create_test_app_state,
    rating_context::accounting::tests::{card, target},
};
use cyder_database::TestDatabase;
use cyder_domain::{
    cost::accounting::AccountingMode,
    model::BillingScene,
    usage::v2::{UsageComponentIdentity, UsageComponentRole},
};
use std::time::Duration;

mod boundary;

pub(super) fn dispatch(mode: AccountingMode, binding: Option<i64>) -> AccountingDispatchTarget {
    AccountingDispatchTarget {
        request_id: "00000000-0000-0000-0000-000000006601".into(),
        api_key_id: 2,
        components: vec![target(mode, binding)],
        known_price_facts: vec![],
    }
}

pub(super) async fn account(db: &TestDatabase, status: &str, balance: i64) -> i64 {
    use cyder_database::{
        api_key::ApiKeyIssuance,
        user::{CreateUserInput, CreateUserKeyInput, UserKeyRepository, UserRepository},
    };
    use cyder_domain::credit::{AccountCurrency, ManagerAmountMicros};
    let owner = UserRepository::create_with_account(
        db,
        CreateUserInput {
            username: "accounting_owner".into(),
            nickname: "Accounting owner".into(),
            currency: AccountCurrency::Usd,
            opening_balance: ManagerAmountMicros::try_new(balance).unwrap(),
            created_at: 1,
        },
    )
    .await
    .unwrap();
    UserKeyRepository::issue(
        db,
        CreateUserKeyInput {
            user_id: owner.user.id(),
            name: "accounting".into(),
            description: None,
            is_enabled: true,
            expires_at: None,
            created_at: 1,
        },
        &ApiKeyIssuance::new(2, "cyder-accounting-test", None),
    )
    .await
    .unwrap();
    if status == "CLOSED" {
        db.execute_batch(format!(
            "DELETE FROM credit_account WHERE user_id={}",
            owner.wallet.user_id()
        ))
        .await
        .unwrap();
    }
    owner.wallet.user_id()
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
        let state = create_test_app_state(db.clone()).await;
        if case == 3 {
            db.execute_batch("DROP TABLE credit_account").await.unwrap();
        }
        for mode in [AccountingMode::ValuationOnly, AccountingMode::CostOnly] {
            let mut resolved = resolve_dispatch_accounting_context(
                &state,
                dispatch(mode, Some(100)),
                1_900_000_000_000,
                Instant::now() + Duration::from_secs(1),
            )
            .await
            .unwrap();
            assert!(resolved.snapshot().rating.components()[0].valuation_ready());
            assert_eq!(resolved.snapshot().credit, None);
            assert_eq!(resolved.snapshot().rating.account_currency(), None);
            assert!(resolved.take_credit_lease().is_none());
        }
        let rejected = resolve_dispatch_accounting_context(
            &state,
            dispatch(AccountingMode::WalletOnly, Some(100)),
            1_900_000_000_000,
            Instant::now() + Duration::from_secs(1),
        )
        .await;
        assert_eq!(rejected.err().expect("wallet must reject").kind, expected);
        assert!(state.evidence_writer().close_and_drain().await.completed);
    }
}

#[tokio::test]
async fn mixed_wallet_and_unpriced_tool_keeps_the_wallet_lease_and_releases_on_price_failure() {
    let db = TestDatabase::new_sqlite_default("accounting-mixed-admission.sqlite").await;
    card(&db, "USD", 20).await;
    let account_id = account(&db, "OPEN", 100).await;
    seed_fx(&db, chrono::Utc::now().timestamp_millis()).await;
    let state = create_test_app_state(db.clone()).await;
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
    let mut resolved = resolve_dispatch_accounting_context(
        &state,
        request,
        1_900_000_000_000,
        Instant::now() + Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(resolved.snapshot().rating.components().len(), 2);
    assert_eq!(
        resolved.snapshot().rating.components()[1].pricing,
        ComponentPriceV22::Unavailable(PricingUnavailableReason::MissingBinding)
    );
    assert_eq!(
        state
            .credit_runtime()
            .in_flight_count(account_id)
            .await
            .unwrap(),
        1
    );
    resolved.release_credit_lease().await;
    assert_eq!(
        state
            .credit_runtime()
            .in_flight_count(account_id)
            .await
            .unwrap(),
        0
    );
    let rejected = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::WalletAndCost, Some(999)),
        1_900_000_000_000,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(
        rejected.err().unwrap().kind,
        BillingPreflightFailureKind::RateCardUnavailable
    );
    assert_eq!(
        state
            .credit_runtime()
            .in_flight_count(account_id)
            .await
            .unwrap(),
        0
    );
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

#[tokio::test]
async fn exhausted_price_budget_downgrades_non_wallet_valuation_but_never_wallet_admission() {
    let db = TestDatabase::new_sqlite_default("accounting-budget.sqlite").await;
    card(&db, "USD", 20).await;
    let fx = seed_fx(&db, chrono::Utc::now().timestamp_millis()).await;
    let state = create_test_app_state(db).await;
    let resolved = resolve_dispatch_accounting_context_with_fx(
        &state,
        dispatch(AccountingMode::CostOnly, Some(100)),
        1_900_000_000_000,
        Instant::now(),
        Some(fx),
    )
    .await
    .unwrap();
    assert_eq!(
        resolved.snapshot().rating.components()[0].pricing,
        ComponentPriceV22::Unavailable(PricingUnavailableReason::LookupTimeout)
    );
    let deadline = Instant::now();
    let rejected = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::WalletOnly, Some(100)),
        1_900_000_000_000,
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

pub(super) fn boundary_fx() -> FxRateFactV2 {
    use cyder_domain::fx::{FxRatio, v2::FxFactCandidateV2};
    FxRateFactV2::try_new(
        900,
        FxFactCandidateV2::manual(FxRatio::try_new(7, 1).unwrap(), None).unwrap(),
        1,
    )
    .unwrap()
}
pub(super) async fn seed_fx(db: &TestDatabase, at: i64) -> FxRateFactV2 {
    use cyder_database::fx_rate::v2::FxRateRepositoryV2 as Fx;
    let state = Fx::control(db).await.unwrap();
    Fx::manual(db, state.pair(), boundary_fx().candidate().clone(), at)
        .await
        .unwrap()
        .state
        .current()
        .unwrap()
        .clone()
}
