use super::*;
use cyder_database::catalog::{
    CatalogPersistenceError, rate_card::RateCardPricingRepository as Cards,
};
use cyder_domain::cost::{
    rate_card::*,
    rating::{request::FrozenRequestPricing, *},
};
use std::time::Duration;

async fn prepared(
    db: &TestDatabase,
    card_id: i64,
    profile_version: i64,
    record: i64,
) -> (TerminalRequestInput, RateCardAggregate) {
    let base = fixture::input_with_tool(record);
    let old = base.pricing().unwrap();
    let mut tool = old.tool(2).unwrap().draft().clone();
    let payload = tool.card.as_ref().unwrap().pricing().clone();
    let card = RateCardAggregate {
        root: RateCardRoot {
            id: card_id,
            name_key: format!("tool card {card_id}"),
            name: format!("Tool card {card_id}"),
            description: None,
            scene: tool.scene,
            currency_code: CurrencyCode::parse("CNY").unwrap(),
            revision: 0,
            created_at: 1,
            updated_at: 1,
        },
        versions: vec![RateCardVersion {
            id: card_id + 1,
            rate_card_id: card_id,
            effective_from: 100,
            pricing_payload: payload.canonical().into(),
            schedule_id: None,
            cancelled_at: None,
            cancellation_reason: None,
            created_at: 1,
        }],
    };
    Cards::insert_with_initial_version(db, card.clone(), 1)
        .await
        .unwrap();
    db.execute_transactional_fixture_batch(format!("INSERT INTO model_billing_profile_version(id,profile_id,model_id,accounting_mode,rate_card_id,created_at) VALUES({profile_version},40,20,'WALLET_AND_COST',{card_id},1); UPDATE model_billing_profile SET current_version_id={profile_version},revision=revision+1,updated_at=updated_at+1 WHERE id=40")).await.unwrap();
    tool.billing_profile_version_id = FactId::try_new(profile_version).unwrap();
    tool.card = Some(
        FrozenRateCard::try_new(
            FactId::try_new(card_id + 1).unwrap(),
            MoneyCurrency::Cny,
            payload,
            100,
            None,
            100,
        )
        .unwrap(),
    );
    let context = FrozenRequestPricing::try_new(
        100,
        old.primary().clone(),
        [(2, FrozenOwnerPricing::try_new(tool).unwrap())].into(),
        old.wallet_currency(),
        old.fx(),
    )
    .unwrap();
    let input = fixture::rated_input(
        base.terminal().input().clone(),
        fixture::normalized_usage(0, 1),
        Some(context),
    );
    input.verify_first_write().unwrap();
    (input, card)
}

async fn actual_writer_and_cancellation_keep_both_commit_orders(db: TestDatabase) {
    fixture::seed(&db, AccountingMode::WalletAndCost, true).await;
    fixture::seed_tool(&db).await;
    let before = Wallets::get(&db, 7).await.unwrap();
    let (input, card) = prepared(&db, 300, 42, 9820).await;
    let gate = TerminalWriteBarrier::default();
    let rt = db.runtime();
    let control = TerminalWriteControl::with_reference_barrier(gate.clone());
    let writer =
        tokio::spawn(
            async move { TerminalStore::persist_with_test_control(&rt, input, control).await },
        );
    tokio::time::timeout(Duration::from_secs(5), gate.wait_until_locked())
        .await
        .unwrap();
    let rt = db.runtime();
    let cancellation = tokio::spawn(async move {
        Cards::cancel_version(
            &rt,
            300,
            card.plan_cancel(0, 301, 50, "Correct future".into())
                .unwrap(),
        )
        .await
    });
    tokio::time::sleep(Duration::from_millis(75)).await;
    let waited = !cancellation.is_finished();
    gate.release();
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), writer)
            .await
            .unwrap()
            .unwrap()
            .unwrap(),
        TerminalPersistOutcome::Inserted(_)
    ));
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(5), cancellation)
            .await
            .unwrap()
            .unwrap(),
        Err(CatalogPersistenceError::InvalidBinding)
    ));
    assert!(
        waited,
        "cancellation must wait for the actual Writer's price-root lock"
    );
    assert_eq!(Cards::get(&db, 300, 50).await.unwrap().root.revision, 0);
    assert_eq!(
        crate::support::rows(
            &db,
            "SELECT CAST(rate_card_version_id AS TEXT) AS value FROM request_record_tool WHERE request_record_id=9820"
        ),
        ["301"]
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record_data WHERE rate_card_version_id=301"
        ),
        0,
        "only the actual tool references this version"
    );
    let committed = Wallets::get(&db, 7).await.unwrap();
    assert_eq!(
        committed.amounts().available(),
        before.amounts().available() - 11
    );
    assert_eq!(
        committed.amounts().consumed(),
        before.amounts().consumed() + 11
    );

    // A configuration cancelled after freezing but before persistence cannot acquire a new reference.
    let (stale, card) = prepared(&db, 400, 43, 9821).await;
    Cards::cancel_version(
        &db,
        400,
        card.plan_cancel(0, 401, 50, "Cancel first".into()).unwrap(),
    )
    .await
    .unwrap();
    let snapshot = crate::support::snapshot(&db);
    assert!(matches!(
        TerminalStore::persist(&db, stale).await,
        Err(TerminalStoreError::HistoricalReference(_))
    ));
    assert_eq!(crate::support::snapshot(&db), snapshot);
    assert_eq!(Wallets::get(&db, 7).await.unwrap(), committed);
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM request_record WHERE record_id=9821"
        ),
        0
    );
    assert_eq!(
        scalar(
            &db,
            "SELECT COUNT(*) AS value FROM credit_transaction WHERE kind='COST_DEBIT'"
        ),
        1
    );
    assert!(db.runtime().close_and_drain().await.completed);
}

both!(
    sqlite_actual_writer_tool_price_cancellation_commit_orders,
    postgres_actual_writer_tool_price_cancellation_commit_orders,
    actual_writer_and_cancellation_keep_both_commit_orders
);
