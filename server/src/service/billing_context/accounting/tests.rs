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
#[path = "../../../../../crates/database/tests/fixtures/user_foundation_transition/mod.rs"]
#[allow(dead_code)]
mod user_transition;

fn dispatch(mode: AccountingMode, binding: Option<i64>) -> AccountingDispatchTarget {
    AccountingDispatchTarget {
        request_id: "00000000-0000-0000-0000-000000006601".into(),
        api_key_id: 2,
        components: vec![target(mode, binding)],
        known_price_facts: vec![],
    }
}

async fn account(db: &TestDatabase, status: &str, balance: i64) {
    let hash = cyder_domain::api_key::hash_api_key("cyder-accounting-test");
    db.execute_batch(format!("BEGIN; INSERT INTO api_key(id,current_version_id,current_name,revision,created_at,updated_at) VALUES(2,3,'accounting',0,1,1); INSERT INTO api_key_version(id,api_key_id,version_no,name,is_enabled,default_action,created_at) VALUES(3,2,1,'accounting',TRUE,'ALLOW',1); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_prefix,key_last4,created_at) VALUES(6,2,'{hash}','cyder-acc','test',1); INSERT INTO credit_account(id,api_key_id,currency_code,status,revision,created_at,updated_at,closed_at) VALUES(4,2,'USD','{status}',0,1,1,CASE WHEN '{status}'='CLOSED' THEN 1 ELSE NULL END); INSERT INTO credit_balance_projection(credit_account_id,revision,available_amount_picos,consumed_amount_picos,unknown_exposure_count,updated_at) VALUES(4,0,{balance},0,0,1); INSERT INTO credit_transaction(id,credit_account_id,kind,amount_picos,created_at) SELECT 5,4,'OPENING_GRANT',{balance},1 WHERE {balance}>0; COMMIT;")).await.unwrap();
}

#[tokio::test]
async fn non_wallet_modes_never_depend_on_missing_empty_closed_or_unavailable_wallets() {
    for (case, expected) in [
        (0, BillingPreflightFailureKind::CreditAccountMissing),
        (1, BillingPreflightFailureKind::CreditBalanceExhausted),
        (2, BillingPreflightFailureKind::CreditAccountClosed),
        (3, BillingPreflightFailureKind::CreditUnavailable),
    ] {
        let db = TestDatabase::new_sqlite_default("accounting-no-wallet.sqlite").await;
        card(&db, "EUR", 20).await;
        if case == 1 {
            account(&db, "OPEN", 0).await;
        }
        if case == 2 {
            account(&db, "CLOSED", 100).await;
        }
        assert!(user_transition::apply(&db, false).unwrap());
        let state = create_test_app_state(db.clone()).await;
        if case == 3 {
            db.execute_batch("DROP TABLE credit_account").await.unwrap();
        }
        for mode in [AccountingMode::ValuationOnly, AccountingMode::CostOnly] {
            let mut resolved = resolve_dispatch_accounting_context(
                &state,
                dispatch(mode, Some(100)),
                100,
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
            100,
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
    account(&db, "OPEN", 100).await;
    assert!(user_transition::apply(&db, false).unwrap());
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
        100,
        Instant::now() + Duration::from_secs(1),
    )
    .await
    .unwrap();
    assert_eq!(resolved.snapshot().rating.components().len(), 2);
    assert_eq!(
        resolved.snapshot().rating.components()[1].pricing,
        FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::MissingBinding)
    );
    assert_eq!(state.credit_runtime().in_flight_count(4).await.unwrap(), 1);
    resolved.release_credit_lease().await;
    assert_eq!(state.credit_runtime().in_flight_count(4).await.unwrap(), 0);
    let rejected = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::WalletAndCost, Some(999)),
        100,
        Instant::now() + Duration::from_secs(1),
    )
    .await;
    assert_eq!(
        rejected.err().unwrap().kind,
        BillingPreflightFailureKind::RateCardUnavailable
    );
    assert_eq!(state.credit_runtime().in_flight_count(4).await.unwrap(), 0);
    assert!(state.evidence_writer().close_and_drain().await.completed);
}

#[tokio::test]
async fn exhausted_price_budget_downgrades_non_wallet_valuation_but_never_wallet_admission() {
    let db = TestDatabase::new_sqlite_default("accounting-budget.sqlite").await;
    card(&db, "USD", 20).await;
    let state = create_test_app_state(db).await;
    let resolved = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::CostOnly, Some(100)),
        100,
        Instant::now(),
    )
    .await
    .unwrap();
    assert_eq!(
        resolved.snapshot().rating.components()[0].pricing,
        FrozenComponentPricingV1::Unavailable(PricingUnavailableReason::LookupTimeout)
    );
    let deadline = Instant::now();
    let rejected = resolve_dispatch_accounting_context(
        &state,
        dispatch(AccountingMode::WalletOnly, Some(100)),
        100,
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
