#[path = "fixtures/self_credit.rs"]
mod fixture;

use cyder_database::{
    TestDatabase,
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2, PlanToggleV2},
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
        ManagerAmountMicros, v2::CreditPlanInputV2,
    },
    enums::{CreditReplenishmentInterval, CreditReplenishmentMode, CreditTransactionKind},
};
use std::{collections::HashSet, sync::Arc};

const PG_DATABASE: &str = cyder_database::test_support::phase2_source28_postgres::DATABASE;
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

async fn save(
    database: &cyder_database::runtime::DatabaseRuntime,
    user: i64,
    expected: Option<i64>,
    payload: CreditReplenishmentPlanPayload,
    zone: chrono_tz::Tz,
    now: i64,
) -> cyder_database::credit_replenishment::v2::PlanMutationV2 {
    let rules = CreditPlanInputV2 {
        mode: payload.mode,
        interval: payload.interval,
        grant_amount_micros: payload.grant_amount_micros,
        cap_amount_micros: payload.cap_amount_micros,
        target_amount_micros: payload.target_amount_micros,
    }
    .validate(zone)
    .unwrap();
    Plans::save(
        database,
        PlanSaveV2 {
            user_id: user,
            expected_revision: expected,
            initial_enabled: expected.is_none().then_some(true),
            rules,
            now,
        },
    )
    .await
    .unwrap()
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
    let plan = save(database, a.user_id, None, fixed(), chrono_tz::UTC, NOW + 5).await;
    assert_eq!(plan.granted_amount_picos, 100_000_000);
    assert!(plan.cycle.is_some());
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
    let funding = UserSelfCreditRepository::changes(
        &database.runtime(),
        a.user_id,
        NOW + 86_400_001,
        None,
        2,
    )
    .await
    .unwrap();
    assert_eq!(funding.items.len(), 2);
    assert_eq!(funding.items[0].kind, CreditTransactionKind::PeriodicGrant);
    assert_eq!(funding.items[0].balance_before_picos, 50_000_000);
    assert_eq!(funding.items[0].balance_after_picos, 150_000_000);
    assert_eq!(funding.items[1].kind, CreditTransactionKind::ManualSet);
    assert_eq!(funding.items[1].balance_before_picos, -130_000_000);
    assert_eq!(funding.items[1].balance_after_picos, 50_000_000);
    let next_funding = UserSelfCreditRepository::changes(
        &database.runtime(),
        a.user_id,
        NOW + 86_400_001,
        funding.next,
        2,
    )
    .await
    .unwrap();
    assert_eq!(next_funding.items.len(), 2);
    assert!(next_funding.next.is_none());
    for item in funding.items.iter().chain(next_funding.items.iter()) {
        assert_eq!(
            item.balance_before_picos.checked_add(item.amount_picos),
            Some(item.balance_after_picos)
        );
        assert!(!matches!(
            item.kind,
            CreditTransactionKind::CostDebit | CreditTransactionKind::OpeningGrant
        ));
    }
    assert!(
        UserSelfCreditRepository::changes(
            &database.runtime(),
            b.user_id,
            NOW + 86_400_001,
            None,
            50
        )
        .await
        .unwrap()
        .items
        .is_empty()
    );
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
    let fixed_plan = save(
        &database.runtime(),
        a.user_id,
        None,
        fixed(),
        chrono_tz::Asia::Shanghai,
        NOW + 1,
    )
    .await
    .snapshot;
    let first = UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(first, fixed_plan); // reuses stored current version and next schedule, including timezone
    let next = save(
        &database.runtime(),
        a.user_id,
        Some(first.plan.revision()),
        top_up(),
        chrono_tz::Asia::Shanghai,
        NOW + 2,
    )
    .await
    .snapshot;
    assert_eq!(
        UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
            .await
            .unwrap()
            .plan
            .unwrap(),
        next
    );
    assert_eq!(
        next.version.rules().terms().mode(),
        CreditReplenishmentMode::TopUpTo
    );
    assert!(next.version.rules().terms().cap_amount_picos().is_none());
    let disabled = Plans::set_enabled(
        database,
        PlanToggleV2 {
            user_id: a.user_id,
            expected_revision: next.plan.revision(),
            enabled: false,
            server_timezone: chrono_tz::Asia::Shanghai,
            now: NOW + 3,
        },
    )
    .await
    .unwrap()
    .snapshot;
    let last = UserSelfCreditRepository::summary(&database.runtime(), a.user_id)
        .await
        .unwrap()
        .plan
        .unwrap();
    assert_eq!(last, disabled);
    assert!(!last.plan.enabled());
    assert!(last.plan.next_scheduled_at().is_none());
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
    save(
        &database.runtime(),
        a.user_id,
        None,
        CreditReplenishmentPlanPayload {
            target_amount_micros: Some(200),
            ..top_up()
        },
        chrono_tz::UTC,
        NOW + 1,
    )
    .await;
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
        #[ignore = "requires guarded dedicated phase2 PostgreSQL17"]
        async fn $postgres() {
            let url = std::env::var("CYDER_TEST_POSTGRES_URL")
                .expect("explicit dedicated PostgreSQL URL");
            cyder_database::test_support::phase2_source28_postgres::validate_url(&url).unwrap();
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

async fn independent_cycle_pages(database: &TestDatabase) {
    let (a, b) = fixture::users(database, NOW).await;
    let first = save(database, a.user_id, None, fixed(), chrono_tz::UTC, NOW + 1).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    for day in 0..4 {
        Plans::execute_due(database, a.user_id, chrono_tz::UTC, due + day * 86_400_000)
            .await
            .unwrap()
            .unwrap();
    }
    save(database, b.user_id, None, fixed(), chrono_tz::UTC, NOW + 2).await;
    let snapshot = due + 3 * 86_400_000 + 1;
    let first = UserSelfCreditRepository::cycles(database, a.user_id, snapshot, None, 2)
        .await
        .unwrap();
    assert_eq!(first.items.len(), 2);
    assert_eq!(first.currency, AccountCurrency::Usd);
    assert!(first.items.iter().all(|r| r.amount_picos == 100_000_000));
    let mut ids = first.items.iter().map(|r| r.id).collect::<HashSet<_>>();
    let foreign = UserSelfCreditRepository::cycles(database, b.user_id, snapshot, first.next, 100)
        .await
        .unwrap();
    assert_eq!(foreign.currency, AccountCurrency::Cny);
    assert!(foreign.items.iter().all(|r| !ids.contains(&r.id)));
    Plans::execute_due(database, a.user_id, chrono_tz::UTC, due + 4 * 86_400_000)
        .await
        .unwrap()
        .unwrap();
    let mut position = first.next;
    while let Some(cursor) = position {
        let page = UserSelfCreditRepository::cycles(database, a.user_id, snapshot, Some(cursor), 2)
            .await
            .unwrap();
        for row in page.items {
            assert!(row.executed_at <= snapshot);
            assert!(ids.insert(row.id));
            assert_eq!(row.cycle.ends_at - row.cycle.starts_at, 86_400_000);
        }
        position = page.next;
    }
    assert_eq!(ids.len(), 5);
    assert_eq!(
        UserSelfCreditRepository::cycles(database, a.user_id, due + 4 * 86_400_000, None, 100)
            .await
            .unwrap()
            .items
            .len(),
        6
    );
    for limit in [0, 101] {
        assert!(
            UserSelfCreditRepository::cycles(database, a.user_id, snapshot, None, limit)
                .await
                .is_err()
        );
    }
    assert!(
        UserSelfCreditRepository::cycles(
            database,
            a.user_id,
            snapshot,
            Some(
                cyder_database::user::self_credit::UserSelfCreditCyclePosition {
                    executed_at: snapshot + 1,
                    id: 1
                }
            ),
            2
        )
        .await
        .is_err()
    );
}
async fn historical_cycle_timezone_and_direct_current_version(database: &TestDatabase) {
    use chrono::TimeZone;
    let now = chrono::Utc
        .with_ymd_and_hms(2026, 3, 7, 17, 0, 0)
        .unwrap()
        .timestamp_millis();
    let (a, _) = fixture::users(database, now).await;
    let plan = save(
        database,
        a.user_id,
        None,
        fixed(),
        chrono_tz::America::New_York,
        now + 1,
    )
    .await;
    Plans::execute_due(
        database,
        a.user_id,
        chrono_tz::America::New_York,
        now + 86_400_000,
    )
    .await
    .unwrap()
    .unwrap();
    Plans::sync_timezone(database, a.user_id, chrono_tz::UTC, now + 86_400_000 + 1)
        .await
        .unwrap()
        .unwrap();
    let current = Plans::get(database, a.user_id).await.unwrap().unwrap();
    // A valid non-current immutable rule must not override the direct pointer.
    let unused = database.runtime().id_generator().generate_id();
    database.execute_batch(format!("INSERT INTO credit_replenishment_plan_version(id,user_id,mode,amount_picos,interval_kind,timezone,created_at) VALUES({unused},{},'TOP_UP_TO',999000000,'DAILY','Asia/Shanghai',{})",a.user_id,now+86_400_000+2)).await.unwrap();
    let summary = UserSelfCreditRepository::summary(database, a.user_id)
        .await
        .unwrap();
    assert_eq!(summary.plan.unwrap(), current);
    let cycles =
        UserSelfCreditRepository::cycles(database, a.user_id, now + 2 * 86_400_000, None, 100)
            .await
            .unwrap();
    assert_eq!(cycles.items.len(), 2);
    let latest = &cycles.items[0];
    assert_eq!(latest.cycle.timezone, "America/New_York");
    assert_eq!(
        latest.cycle.ends_at - latest.cycle.starts_at,
        23 * 3_600_000
    );
    assert_eq!(latest.amount_picos, 100_000_000);
    assert_eq!(
        plan.snapshot.version.rules().timezone(),
        chrono_tz::America::New_York
    );
}
async fn missing_cycle_ledger_is_integrity_error(database: &TestDatabase) {
    let (a, _) = fixture::users(database, NOW).await;
    let plan = save(database, a.user_id, None, fixed(), chrono_tz::UTC, NOW + 1).await;
    let due = plan.snapshot.plan.next_scheduled_at().unwrap();
    let window = plan.snapshot.version.rules().window_at(due).unwrap();
    database.execute_batch(format!("INSERT INTO credit_replenishment_cycle(id,user_id,plan_version_id,local_cycle_key,balance_before_picos,execution_reason,executed_at) VALUES(42,{},{},'{}',200000000,'SCHEDULED',{due})",a.user_id,plan.snapshot.version.id(),window.key)).await.unwrap();
    assert!(
        UserSelfCreditRepository::cycles(database, a.user_id, due, None, 100)
            .await
            .is_err()
    );
}
cases!(
    sqlite_independent_cycle_pages,
    postgres17_independent_cycle_pages,
    independent_cycle_pages
);
cases!(
    sqlite_historical_cycle_timezone_current_pointer,
    postgres17_historical_cycle_timezone_current_pointer,
    historical_cycle_timezone_and_direct_current_version
);
cases!(
    sqlite_missing_cycle_ledger_fails_closed,
    postgres17_missing_cycle_ledger_fails_closed,
    missing_cycle_ledger_is_integrity_error
);
