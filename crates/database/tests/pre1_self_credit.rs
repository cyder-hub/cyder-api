#[path = "fixtures/self_credit.rs"]
mod fixture;

use cyder_database::{
    TestDatabase,
    credit_replenishment::user::UserCreditReplenishmentRepository,
    user::{
        UserWalletAdjustmentInput, UserWalletRepository,
        self_credit::{
            UserSelfCreditPosition, UserSelfCreditReadBarrier, UserSelfCreditRepository,
        },
    },
};
use cyder_domain::{
    credit::{
        AccountCurrency, CreditAdjustmentOperation, CreditReplenishmentPlanPayload,
        ManagerAmountMicros,
    },
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode, CreditTransactionKind},
};
use std::{collections::HashSet, sync::Arc};

const PG_DATABASE: &str = "cyder_pre1_self_credit_test";
const NOW: i64 = 1_800_000_000_000;

async fn adjust(
    database: &TestDatabase,
    user: i64,
    operation: CreditAdjustmentOperation,
    micros: i64,
    at: i64,
) {
    UserWalletRepository::adjust(
        &database.runtime(),
        UserWalletAdjustmentInput {
            user_id: user,
            operation_id: uuid::Uuid::new_v4(),
            operation,
            amount: ManagerAmountMicros::try_new(micros).unwrap(),
            reason: "SECRET_ADMIN_REASON_DO_NOT_EXPOSE".into(),
            created_at: at,
        },
    )
    .await
    .unwrap();
}

fn fixed() -> CreditReplenishmentPlanPayload {
    CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::FixedGrant,
        interval: CreditReplenishmentInterval::Daily,
        grant_amount_micros: Some(100),
        cap_amount_micros: Some(1000),
        target_amount_micros: None,
    }
}
fn top_up() -> CreditReplenishmentPlanPayload {
    CreditReplenishmentPlanPayload {
        mode: CreditReplenishmentMode::TopUpTo,
        interval: CreditReplenishmentInterval::Monthly,
        grant_amount_micros: None,
        cap_amount_micros: None,
        target_amount_micros: Some(700),
    }
}

async fn ledger(database: &TestDatabase) {
    let (a, b) = fixture::users(database, NOW).await;
    adjust(
        database,
        a.user_id,
        CreditAdjustmentOperation::Add,
        20,
        NOW + 1,
    )
    .await;
    adjust(
        database,
        a.user_id,
        CreditAdjustmentOperation::Deduct,
        250,
        NOW + 2,
    )
    .await;
    let negative = UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
        .await
        .unwrap();
    assert_eq!(negative.balance_picos, -130_000_000);
    assert_eq!(negative.currency, AccountCurrency::Usd);
    assert!(negative.plan.is_none());
    adjust(
        database,
        a.user_id,
        CreditAdjustmentOperation::SetTo,
        50,
        NOW + 3,
    )
    .await;
    adjust(
        database,
        a.user_id,
        CreditAdjustmentOperation::SetTo,
        50,
        NOW + 4,
    )
    .await; // receipt only, zero delta
    let plan = UserCreditReplenishmentRepository::replace(
        &database.runtime(),
        a.account_id,
        0,
        fixed(),
        chrono_tz::UTC,
        NOW + 5,
    )
    .await
    .unwrap();
    assert!(plan.enable_cycle.is_none()); // FixedGrant funds at the stored due boundary.
    let due = plan.plan.next_scheduled_at.unwrap();
    assert!(matches!(
        UserCreditReplenishmentRepository::execute_due(
            &database.runtime(),
            plan.plan.id,
            due,
            false
        )
        .await
        .unwrap(),
        cyder_database::credit_replenishment::user::UserCycleOutcome::Applied { .. }
    ));
    fixture::debits(database, &a, &b, NOW + 86_400_000).await;
    let view = UserSelfCreditRepository::transactions(
        &database.runtime(),
        a.user_id,
        NOW + 86_400_001,
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(view.items.len(), 6); // opening, add, deduct, set actual delta, cycle and one nonzero debit
    assert_eq!(view.items[0].kind, CreditTransactionKind::CostDebit);
    assert_eq!(view.items[0].amount_picos, -1);
    assert_eq!(
        view.items[0].request_id.as_deref(),
        Some("00000000-0000-0000-0000-000000001001")
    );
    assert_eq!(view.items[0].created_at, NOW + 86_400_000); // received yesterday, posted today
    let kinds = view
        .items
        .iter()
        .map(|row| row.kind)
        .collect::<HashSet<_>>();
    assert_eq!(kinds.len(), 6);
    assert_eq!(
        view.items
            .iter()
            .find(|row| row.kind == CreditTransactionKind::ManualSet)
            .unwrap()
            .amount_picos,
        180_000_000
    );
    assert!(
        view.items
            .iter()
            .find(|row| row.kind == CreditTransactionKind::PeriodicGrant)
            .unwrap()
            .cycle
            .is_some()
    );
    assert!(view.items.iter().all(|row| row.amount_picos != 0));
    assert!(!format!("{view:?}").contains("SECRET_ADMIN"));
    let foreign = UserSelfCreditRepository::transactions(
        &database.runtime(),
        b.user_id,
        NOW + 86_400_001,
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(foreign.currency, AccountCurrency::Cny);
    assert!(
        foreign
            .items
            .iter()
            .all(|row| row.request_id.as_deref() != view.items[0].request_id.as_deref())
    );
    assert_eq!(
        UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
            .await
            .unwrap()
            .balance_picos,
        149_999_999
    );
}

async fn plans(database: &TestDatabase) {
    let (a, _) = fixture::users(database, NOW).await;
    let fixed_plan = UserCreditReplenishmentRepository::replace(
        &database.runtime(),
        a.account_id,
        0,
        fixed(),
        chrono_tz::Asia::Shanghai,
        NOW + 1,
    )
    .await
    .unwrap()
    .plan;
    let first = UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(first, fixed_plan); // reuses stored current version and next schedule, including timezone
    let next = UserCreditReplenishmentRepository::replace(
        &database.runtime(),
        a.account_id,
        first.revision,
        top_up(),
        chrono_tz::Asia::Shanghai,
        NOW + 2,
    )
    .await
    .unwrap()
    .plan;
    assert_eq!(
        UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
            .await
            .unwrap()
            .plan
            .unwrap(),
        next
    );
    assert_eq!(next.latest_version.mode, CreditReplenishmentMode::TopUpTo);
    assert!(next.latest_version.cap_amount_picos.is_none());
    let disabled = UserCreditReplenishmentRepository::disable(
        &database.runtime(),
        a.account_id,
        next.revision,
        NOW + 3,
    )
    .await
    .unwrap();
    let last = UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(last, disabled);
    assert!(!last.enabled);
    assert!(last.next_scheduled_at.is_none());
}

async fn snapshot(database: &TestDatabase) {
    let (a, _) = fixture::users(database, NOW).await;
    let barrier = UserSelfCreditReadBarrier::default();
    let gate = barrier.clone();
    let runtime = Arc::clone(&database.runtime());
    let read = tokio::spawn(async move {
        UserSelfCreditRepository::summary_with_barrier_for_test(&runtime, a.user_id, gate)
            .await
            .unwrap()
    });
    tokio::time::timeout(std::time::Duration::from_secs(5), barrier.entered())
        .await
        .unwrap();
    UserCreditReplenishmentRepository::replace(
        &database.runtime(),
        a.account_id,
        0,
        CreditReplenishmentPlanPayload {
            target_amount_micros: Some(200),
            ..top_up()
        },
        chrono_tz::UTC,
        NOW + 1,
    )
    .await
    .unwrap();
    barrier.release();
    let old = read.await.unwrap();
    assert_eq!(old.balance_picos, 100_000_000);
    assert!(old.plan.is_none());
    let new = UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
        .await
        .unwrap();
    assert_eq!(new.balance_picos, 200_000_000);
    assert!(new.plan.is_some());
}

async fn paging(database: &TestDatabase) {
    let (a, b) = fixture::users(database, NOW).await;
    for _ in 0..6 {
        adjust(
            database,
            a.user_id,
            CreditAdjustmentOperation::Add,
            1,
            NOW + 1,
        )
        .await;
    }
    let first =
        UserSelfCreditRepository::transactions(&database.runtime(), a.user_id, NOW + 2, None, 2)
            .await
            .unwrap();
    assert_eq!(first.items.len(), 2);
    adjust(
        database,
        a.user_id,
        CreditAdjustmentOperation::Add,
        2,
        NOW + 3,
    )
    .await;
    let mut seen = first.items.iter().map(|row| row.id).collect::<HashSet<_>>();
    let mut cursor = first.next;
    while let Some(position) = cursor {
        let page = UserSelfCreditRepository::transactions(
            &database.runtime(),
            a.user_id,
            NOW + 2,
            Some(position),
            2,
        )
        .await
        .unwrap();
        for row in &page.items {
            assert!(row.created_at <= NOW + 2);
            assert!(seen.insert(row.id));
        }
        cursor = page.next;
    }
    assert_eq!(seen.len(), 7);
    let foreign_position = first.next.unwrap();
    let other = UserSelfCreditRepository::transactions(
        &database.runtime(),
        b.user_id,
        NOW + 2,
        Some(foreign_position),
        100,
    )
    .await
    .unwrap();
    assert!(other.items.iter().all(|row| !seen.contains(&row.id)));
    assert_eq!(other.currency, AccountCurrency::Cny);
}

async fn empty_and_bounds(database: &TestDatabase) {
    let (a, b) = fixture::users(database, NOW).await;
    let value = UserSelfCreditRepository::summary(&database.runtime(), b.user_id)
        .await
        .unwrap();
    assert_eq!(value.balance_picos, 0);
    assert!(value.plan.is_none());
    assert!(
        UserSelfCreditRepository::transactions(&database.runtime(), b.user_id, NOW + 1, None, 50)
            .await
            .unwrap()
            .items
            .is_empty()
    );
    for limit in [0, 101] {
        assert!(
            UserSelfCreditRepository::transactions(
                &database.runtime(),
                a.user_id,
                NOW,
                None,
                limit
            )
            .await
            .is_err()
        );
    }
    assert!(
        UserSelfCreditRepository::transactions(
            &database.runtime(),
            a.user_id,
            NOW,
            Some(UserSelfCreditPosition {
                id: 1,
                created_at: NOW + 1
            }),
            50
        )
        .await
        .is_err()
    );
    assert!(
        UserSelfCreditRepository::summary(&database.runtime(), 0)
            .await
            .is_err()
    );
    assert!(
        UserSelfCreditRepository::summary(&database.runtime(), i64::MAX)
            .await
            .is_err()
    );
}

macro_rules! cases {
    ($sqlite:ident, $postgres:ident, $check:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let database =
                TestDatabase::new_sqlite_default(concat!(stringify!($sqlite), ".sqlite")).await;
            fixture::start(&database);
            $check(&database).await;
            database.runtime().close_and_drain().await;
        }
        #[tokio::test]
        #[ignore = "requires isolated PostgreSQL 17 cyder_pre1_self_credit_test"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL")
                .expect("explicit dedicated PostgreSQL URL");
            TestDatabase::reset_dedicated_postgres17_schema(&url, PG_DATABASE, "postgres");
            let database = TestDatabase::new_postgres(&url).await;
            fixture::start(&database);
            $check(&database).await;
            database.runtime().close_and_drain().await;
        }
    };
}
cases!(
    sqlite_actual_ledger_types_signed_delta_zero_and_day_boundary,
    postgres17_actual_ledger_types_signed_delta_zero_and_day_boundary,
    ledger
);
cases!(
    sqlite_current_two_plan_modes_and_disabled_schedule,
    postgres17_current_two_plan_modes_and_disabled_schedule,
    plans
);
cases!(
    sqlite_wallet_and_plan_share_concurrent_snapshot,
    postgres17_wallet_and_plan_share_concurrent_snapshot,
    snapshot
);
cases!(
    sqlite_keyset_stays_stable_across_new_deposit_and_foreign_cursor,
    postgres17_keyset_stays_stable_across_new_deposit_and_foreign_cursor,
    paging
);
cases!(
    sqlite_empty_zero_wallet_no_plan_and_invalid_bounds,
    postgres17_empty_zero_wallet_no_plan_and_invalid_bounds,
    empty_and_bounds
);
