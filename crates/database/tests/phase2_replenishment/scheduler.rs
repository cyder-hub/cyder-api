use super::*;
use chrono::TimeZone;
use cyder_database::credit_account::v2::WalletAdjustmentInputV2;
use cyder_domain::credit::{CreditAdjustmentOperation as Op, ManagerAmountMicros};
fn base() -> i64 {
    chrono::Utc
        .with_ymd_and_hms(2031, 3, 18, 0, 30, 0)
        .unwrap()
        .timestamp_millis()
}
async fn adjust(
    db: &TestDatabase,
    user_id: i64,
    op: Op,
    micros: i64,
    now: i64,
) -> Result<
    cyder_database::credit_account::v2::WalletAdjustmentResultV2,
    cyder_database::credit_account::v2::WalletRepositoryErrorV2,
> {
    Wallets::adjust(
        db,
        WalletAdjustmentInputV2 {
            user_id,
            operation_id: uuid::Uuid::new_v4(),
            operation: op,
            amount: ManagerAmountMicros::try_new(micros).unwrap(),
            reason: "scheduler test".into(),
            created_at: now,
        },
    )
    .await
}
async fn started(
    db: &TestDatabase,
    user: i64,
    mode: Mode,
    cap: Option<i64>,
) -> cyder_database::credit_replenishment::v2::PlanMutationV2 {
    seed(db, user, 0, true).await;
    Plans::save(
        db,
        Save {
            rules: rules(mode, 10_000_000, cap, Interval::Daily),
            ..create(user, mode, true)
        },
    )
    .await
    .unwrap()
}
async fn due_matrix(db: TestDatabase) {
    let mut due = 0;
    for (user, mode, cap, balance, grant) in [
        (101, Mode::FixedGrant, None, 0, 10_000_000),
        (
            102,
            Mode::FixedGrant,
            Some(15_000_000),
            12_000_000,
            3_000_000,
        ),
        (103, Mode::FixedGrant, Some(5_000_000), 12_000_000, 0),
        (104, Mode::TopUpTo, None, 2_000_000, 8_000_000),
        (105, Mode::TopUpTo, None, 20_000_000, 0),
    ] {
        let first = started(&db, user, mode, cap).await;
        let at = first.snapshot.plan.next_scheduled_at().unwrap();
        due = at;
        adjust(&db, user, Op::SetTo, balance / 1_000_000, NOW + 2)
            .await
            .unwrap();
        let before = Wallets::get(&db, user).await.unwrap();
        let result = Plans::execute_due(&db, user, chrono_tz::UTC, at + 1)
            .await
            .unwrap()
            .unwrap();
        assert!(result.processed_current_cycle);
        assert!(!result.timezone_versioned);
        assert_eq!(result.mutation.granted_amount_picos, grant);
        assert_eq!(result.mutation.cycle.is_some(), grant > 0);
        assert_eq!(
            result.mutation.wallet.amounts().available(),
            balance + grant
        );
        assert_eq!(
            result.mutation.wallet.revision(),
            before.revision() + i64::from(grant > 0)
        );
        assert_eq!(result.mutation.snapshot.plan.revision(), 0);
        if let Some(c) = &result.mutation.cycle {
            assert_eq!(c.execution_reason(), CreditCycleReasonV2::Scheduled);
            assert_eq!(c.executed_at(), at + 1);
        }
        let repeat = Plans::execute_due(&db, user, chrono_tz::UTC, at + 1)
            .await
            .unwrap()
            .unwrap();
        assert!(!repeat.processed_current_cycle && !repeat.mutation.changed);
        assert_eq!(repeat.mutation.wallet, result.mutation.wallet);
    }
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 8);
    assert!(
        Plans::list_due(&db, due + 1, None, 100)
            .await
            .unwrap()
            .is_empty()
    );
    db.runtime().close_and_drain().await;
}
async fn delayed_edit_and_lost_result(db: TestDatabase) {
    let first = started(&db, 101, Mode::FixedGrant, None).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let now = due + 9 * 86_400_000 + 1;
    let edited = Plans::save(
        &db,
        Save {
            expected_revision: Some(0),
            initial_enabled: None,
            rules: rules(Mode::FixedGrant, 7_000_000, None, Interval::Daily),
            now: due + 4 * 86_400_000,
            ..create(101, Mode::FixedGrant, true)
        },
    )
    .await
    .unwrap();
    assert_eq!(edited.snapshot.plan.next_scheduled_at(), Some(due));
    // The commit receipt is deliberately lost. A retry must inspect the
    // durable key/schedule inside the same locked transaction, never regrant.
    drop(
        Plans::execute_due(&db, 101, chrono_tz::UTC, now)
            .await
            .unwrap(),
    );
    let retry = Plans::execute_due(&db, 101, chrono_tz::UTC, now + 1)
        .await
        .unwrap()
        .unwrap();
    assert!(!retry.processed_current_cycle);
    assert_eq!(retry.mutation.wallet.amounts().available(), 17_000_000);
    assert_eq!(retry.mutation.snapshot.plan.revision(), 1);
    assert_eq!(retry.mutation.snapshot.version, edited.snapshot.version);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 2);
    assert!(retry.mutation.snapshot.plan.next_scheduled_at().unwrap() > now);
    db.runtime().close_and_drain().await;
}
async fn timezone_disabled_and_backward(db: TestDatabase) {
    let at = base();
    for (user, user_enabled, plan_enabled) in
        [(101, true, true), (102, false, true), (103, true, false)]
    {
        seed(&db, user, 0, user_enabled).await;
        let first = Plans::save(
            &db,
            Save {
                now: at,
                ..create(user, Mode::FixedGrant, plan_enabled)
            },
        )
        .await
        .unwrap();
        let sync = Plans::sync_timezone(&db, user, chrono_tz::America::Los_Angeles, at + 1)
            .await
            .unwrap()
            .unwrap();
        assert!(sync.timezone_versioned);
        assert_eq!(sync.mutation.snapshot.plan.enabled(), plan_enabled);
        assert_eq!(sync.mutation.snapshot.plan.revision(), 1);
        assert!(sync.mutation.cycle.is_none());
        assert_eq!(sync.mutation.wallet, first.wallet);
        assert_eq!(
            sync.mutation.snapshot.plan.next_scheduled_at().is_some(),
            plan_enabled && user_enabled
        );
        if user == 101 {
            assert_eq!(
                sync.mutation.snapshot.plan.last_processed_cycle_key(),
                first.snapshot.plan.last_processed_cycle_key(),
                "westward shift cannot regress a same-type key"
            );
            let due = sync.mutation.snapshot.plan.next_scheduled_at().unwrap();
            let next = Plans::execute_due(&db, user, chrono_tz::America::Los_Angeles, due + 1)
                .await
                .unwrap()
                .unwrap();
            assert!(!next.processed_current_cycle);
            assert!(next.mutation.cycle.is_none());
            assert_eq!(next.mutation.wallet, first.wallet);
        }
        if user != 101 {
            let retry =
                Plans::sync_timezone(&db, user, chrono_tz::America::Los_Angeles, at + 2).await;

            let retry = retry.unwrap().unwrap();
            assert!(!retry.timezone_versioned);
            assert!(!retry.mutation.changed);
            assert_eq!(
                retry.mutation.snapshot.version,
                sync.mutation.snapshot.version
            );
        }
    }
    assert_eq!(count(&db, "credit_replenishment_plan_version").await, 6);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 1);
    db.runtime().close_and_drain().await;
}
async fn restore_checks_timezone_before_grant(db: TestDatabase) {
    for (user, mode) in [(101, Mode::FixedGrant), (102, Mode::TopUpTo)] {
        seed(&db, user, 0, false).await;
        Plans::save(
            &db,
            Save {
                now: base(),
                ..create(user, mode, true)
            },
        )
        .await
        .unwrap();
        cyder_database::user::UserRepository::update_in_timezone(
            &db,
            user,
            0,
            base() + 1,
            user_draft(true),
            chrono_tz::America::Los_Angeles,
        )
        .await
        .unwrap();
        let plan = Plans::get(&db, user).await.unwrap().unwrap();
        assert_eq!(
            plan.version.rules().timezone(),
            chrono_tz::America::Los_Angeles
        );
        assert_eq!(plan.plan.revision(), 1);
        assert_eq!(
            Wallets::get(&db, user).await.unwrap().amounts().available(),
            0
        );
        let due = plan.plan.next_scheduled_at().unwrap();
        let next = Plans::execute_due(&db, user, chrono_tz::America::Los_Angeles, due + 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(next.mutation.granted_amount_picos, 10_000_000);
    }
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 2);
    db.runtime().close_and_drain().await;
}
async fn edit_and_disable_races(db: TestDatabase) {
    let first = started(&db, 101, Mode::FixedGrant, None).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let barrier = Arc::new(Barrier::new(3));
    let edit = {
        let db = db.clone();
        let b = barrier.clone();
        tokio::spawn(async move {
            b.wait().await;
            Plans::save(
                &db,
                Save {
                    expected_revision: Some(0),
                    initial_enabled: None,
                    rules: rules(Mode::FixedGrant, 7_000_000, None, Interval::Daily),
                    now: due + 1,
                    ..create(101, Mode::FixedGrant, true)
                },
            )
            .await
        })
    };
    let run = {
        let db = db.clone();
        let b = barrier.clone();
        tokio::spawn(async move {
            b.wait().await;
            Plans::execute_due(&db, 101, chrono_tz::UTC, due + 1).await
        })
    };
    barrier.wait().await;
    edit.await.unwrap().unwrap();
    let executed = run.await.unwrap().unwrap().unwrap();
    assert!([7_000_000, 10_000_000].contains(&executed.mutation.granted_amount_picos));
    assert_eq!(
        Wallets::get(&db, 101).await.unwrap().amounts().available(),
        10_000_000 + executed.mutation.granted_amount_picos
    );
    assert_eq!(
        Plans::get(&db, 101).await.unwrap().unwrap().plan.revision(),
        1
    );
    let first = started(&db, 102, Mode::FixedGrant, None).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let barrier = Arc::new(Barrier::new(3));
    let disable = {
        let db = db.clone();
        let b = barrier.clone();
        tokio::spawn(async move {
            b.wait().await;
            cyder_database::user::UserRepository::update_in_timezone(
                &db,
                102,
                0,
                due + 1,
                user_draft(false),
                chrono_tz::UTC,
            )
            .await
        })
    };
    let run = {
        let db = db.clone();
        let b = barrier.clone();
        tokio::spawn(async move {
            b.wait().await;
            Plans::execute_due(&db, 102, chrono_tz::UTC, due + 1).await
        })
    };
    barrier.wait().await;
    disable.await.unwrap().unwrap();
    run.await.unwrap().unwrap();
    let plan = Plans::get(&db, 102).await.unwrap().unwrap();
    assert!(plan.plan.enabled());
    assert!(plan.plan.next_scheduled_at().is_none());
    assert!(
        [10_000_000, 20_000_000]
            .contains(&Wallets::get(&db, 102).await.unwrap().amounts().available())
    );
    db.runtime().close_and_drain().await;
}
async fn due_and_manual_adjustment_race(db: TestDatabase) {
    let first = started(&db, 101, Mode::FixedGrant, None).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let gate = Arc::new(Barrier::new(3));
    let grant = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            Plans::execute_due(&db, 101, chrono_tz::UTC, due + 1).await
        })
    };
    let manual = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            adjust(&db, 101, Op::Deduct, 2, due + 1).await
        })
    };
    gate.wait().await;
    grant.await.unwrap().unwrap();
    manual.await.unwrap().unwrap();
    let wallet = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(wallet.amounts().available(), 18_000_000);
    assert_eq!(wallet.revision(), 3);
    let proof = Wallets::rebuild(&db, 101, due + 2).await.unwrap();
    assert!(!proof.changed);
    db.runtime().close_and_drain().await;
}
async fn failure_retains_due_for_retry(db: TestDatabase) {
    let first = started(&db, 101, Mode::FixedGrant, None).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    let before = Wallets::get(&db, 101).await.unwrap();
    match db.backend(){
        cyder_database::runtime::DatabaseBackendKind::Sqlite=>db.execute_batch("CREATE TRIGGER test_fail_periodic BEFORE INSERT ON credit_transaction WHEN NEW.kind='PERIODIC_GRANT' BEGIN SELECT RAISE(ABORT,'synthetic periodic failure'); END;").await.unwrap(),
        cyder_database::runtime::DatabaseBackendKind::Postgres=>db.execute_batch("CREATE FUNCTION test_fail_periodic_fn() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN IF NEW.kind='PERIODIC_GRANT' THEN RAISE EXCEPTION 'synthetic periodic failure'; END IF; RETURN NEW; END $$; CREATE TRIGGER test_fail_periodic BEFORE INSERT ON credit_transaction FOR EACH ROW EXECUTE FUNCTION test_fail_periodic_fn();").await.unwrap(),
    }
    assert!(
        Plans::execute_due(&db, 101, chrono_tz::UTC, due + 1)
            .await
            .is_err()
    );
    assert_eq!(Plans::get(&db, 101).await.unwrap().unwrap(), first.snapshot);
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 1);
    match db.backend(){cyder_database::runtime::DatabaseBackendKind::Sqlite=>db.execute_batch("DROP TRIGGER test_fail_periodic;").await.unwrap(),cyder_database::runtime::DatabaseBackendKind::Postgres=>db.execute_batch("DROP TRIGGER test_fail_periodic ON credit_transaction; DROP FUNCTION test_fail_periodic_fn();").await.unwrap()}
    let retry = Plans::execute_due(&db, 101, chrono_tz::UTC, due + 2)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retry.mutation.granted_amount_picos, 10_000_000);
    assert_eq!(count(&db, "credit_replenishment_cycle").await, 2);
    db.runtime().close_and_drain().await;
}
async fn bounded_scans(db: TestDatabase) {
    // 105 disabled User roots plus three enabled roots; all plan roots remain
    // visible to timezone sync. Defensive stale due rows cannot starve SQL.
    let at = base();
    let mut sql = String::new();
    for index in 0..108 {
        let user = 1000 + index;
        let enabled = index >= 105;
        let version = 2000 + index;
        let due = at + if index == 107 { 1 } else { 0 };
        sql.push_str(&format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES({user},'scan-{user}','Scan',{enabled},0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES({user},'USD',0,0,0,0,{NOW}); INSERT INTO credit_replenishment_plan VALUES({user},{version},0,TRUE,NULL,{due},{NOW},{NOW}); INSERT INTO credit_replenishment_plan_version VALUES({version},{user},'FIXED_GRANT',1000000,NULL,'DAILY','UTC',{NOW});"));
    }
    db.execute_transactional_fixture_batch(sql).await.unwrap();
    let first = Plans::list_due(&db, at + 1, None, 1).await.unwrap();
    assert_eq!(first[0].user_id, 1105);
    let second = Plans::list_due(&db, at + 1, Some(first[0].into()), 1)
        .await
        .unwrap();
    assert_eq!(second[0].user_id, 1106);
    let third = Plans::list_due(&db, at + 1, Some(second[0].into()), 1)
        .await
        .unwrap();
    assert_eq!(third[0].user_id, 1107);
    assert!(
        Plans::list_due(&db, at + 1, Some(third[0].into()), 1)
            .await
            .unwrap()
            .is_empty()
    );
    let first = Plans::list_users(&db, None, 100).await.unwrap();
    assert_eq!(first.len(), 100);
    let second = Plans::list_users(&db, first.last().copied(), 100)
        .await
        .unwrap();
    assert_eq!(second.len(), 8);
    assert_eq!(Plans::last_user_id(&db).await.unwrap(), Some(1107));
    assert!(Plans::list_users(&db, None, 0).await.is_err());
    assert!(Plans::list_due(&db, at, None, 501).await.is_err());
    if db.backend() == cyder_database::runtime::DatabaseBackendKind::Sqlite {
        let plan=db.sqlite_query_plan(&format!("SELECT p.user_id,p.next_scheduled_at FROM credit_replenishment_plan p JOIN users u ON u.id=p.user_id WHERE p.enabled=TRUE AND u.is_enabled=TRUE AND p.next_scheduled_at<={at} AND (p.next_scheduled_at>0 OR (p.next_scheduled_at=0 AND p.user_id>0)) ORDER BY p.next_scheduled_at,p.user_id LIMIT 100"));
        assert!(
            plan.iter()
                .any(|s| s.contains("idx_phase2_credit_replenishment_plan_0")),
            "{plan:?}"
        );
        assert!(plan.iter().all(|s| !s.contains("TEMP B-TREE")), "{plan:?}");
    }
    db.runtime().close_and_drain().await;
}
both!(sqlite_due_matrix, postgres_due_matrix, due_matrix);
both!(
    sqlite_delayed_current_and_lost_result,
    postgres_delayed_current_and_lost_result,
    delayed_edit_and_lost_result
);
both!(
    sqlite_timezone_disabled_and_backward,
    postgres_timezone_disabled_and_backward,
    timezone_disabled_and_backward
);
both!(
    sqlite_restore_checks_timezone,
    postgres_restore_checks_timezone,
    restore_checks_timezone_before_grant
);
both!(
    sqlite_due_edit_disable_races,
    postgres_due_edit_disable_races,
    edit_and_disable_races
);
both!(
    sqlite_due_manual_race,
    postgres_due_manual_race,
    due_and_manual_adjustment_race
);
both!(
    sqlite_due_failure_retry,
    postgres_due_failure_retry,
    failure_retains_due_for_retry
);
both!(sqlite_bounded_scans, postgres_bounded_scans, bounded_scans);

async fn exact_boundary_and_dst_windows(db: TestDatabase) {
    for (user, at, hours) in [
        (
            101,
            chrono::Utc
                .with_ymd_and_hms(2031, 3, 9, 6, 0, 0)
                .unwrap()
                .timestamp_millis(),
            23,
        ),
        (
            102,
            chrono::Utc
                .with_ymd_and_hms(2031, 11, 2, 5, 30, 0)
                .unwrap()
                .timestamp_millis(),
            25,
        ),
    ] {
        seed(&db, user, 0, true).await;
        let rules = rules(Mode::FixedGrant, 1_000_000, None, Interval::Daily)
            .with_timezone(chrono_tz::America::New_York);
        let window = rules.window_at(at).unwrap();
        assert_eq!(window.next_at - window.starts_at, hours * 3_600_000);
        let first = Plans::save(
            &db,
            Save {
                now: at,
                rules,
                ..create(user, Mode::FixedGrant, true)
            },
        )
        .await
        .unwrap();
        let due = first.snapshot.plan.next_scheduled_at().unwrap();
        assert_eq!(due, window.next_at);
        let early = Plans::execute_due(&db, user, chrono_tz::America::New_York, due - 1)
            .await
            .unwrap()
            .unwrap();
        assert!(!early.processed_current_cycle && !early.mutation.changed);
        assert_eq!(early.mutation.snapshot, first.snapshot);
        let exact = Plans::execute_due(&db, user, chrono_tz::America::New_York, due)
            .await
            .unwrap()
            .unwrap();
        assert!(exact.processed_current_cycle);
        assert_eq!(exact.mutation.cycle.as_ref().unwrap().executed_at(), due);
        assert_eq!(exact.mutation.wallet.amounts().available(), 2_000_000);
        let before = Plans::get(&db, user).await.unwrap().unwrap();
        assert!(
            Plans::execute_due(&db, user, chrono_tz::America::New_York, due - 1)
                .await
                .is_err()
        );
        assert_eq!(Plans::get(&db, user).await.unwrap().unwrap(), before);
    }
    db.runtime().close_and_drain().await;
}
async fn admitted_request_adjustment_and_grant_share_wallet(db: TestDatabase) {
    use cyder_database::{
        terminal_v24::{TerminalPersistOutcomeV24, TerminalStoreV24, TerminalWriteControlV24},
        test_support::v24_terminal as fixture,
    };
    use cyder_domain::{
        cost::{
            accounting::AccountingMode,
            rate_card::v5::ValidatedPricingPayloadV5,
            rating::{
                v22::{FrozenOwnerPricingV22, FrozenRateCardV5},
                v24::FrozenRequestPricingV24,
            },
        },
        model::BillingScene,
        request_evidence::v22::{FactIdV22, MoneyCurrencyV22},
    };
    let first = started(&db, 101, Mode::FixedGrant, None).await;
    let due = first.snapshot.plan.next_scheduled_at().unwrap();
    db.execute_batch(format!("INSERT INTO api_key(id,user_id,name,is_enabled,revision,created_at,updated_at) VALUES(201,101,'admitted-request',TRUE,0,{NOW},{NOW}); INSERT INTO api_key_credential(id,api_key_id,api_key_hash,key_mask,created_at) VALUES(202,201,'{}','synthetic-key',{NOW});","b".repeat(64))).await.unwrap();
    let mode = AccountingMode::WalletAndCost;
    let payload = ValidatedPricingPayloadV5::try_new(BillingScene::Conversation, None,
        serde_json::from_value(serde_json::json!({"standard":{"tier_mode":"NONE","base":{"min_basis_quantity":0,"items":[{"selector":{"kind":"REQUEST_COUNT"},"unit_price":{"mode":"FLAT","amount_picos":3000000},"charge_trigger":"UPSTREAM_DISPATCHED"}]},"tiers":[]},"scheduled":null})).unwrap()).unwrap();
    fixture::seed_with_pricing(&db, mode, false, payload.clone()).await;
    let template = fixture::input(401, mode, None);
    let mut graph = template.terminal().input().clone();
    graph.artifacts.clear();
    graph.record.user_id = FactIdV22::try_new(101).unwrap();
    graph.record.api_key_id = FactIdV22::try_new(201).unwrap();
    graph.record.api_key_credential_id = FactIdV22::try_new(202).unwrap();
    graph.record.received_at = due;
    graph.record.persisted_at = due + 1;
    graph.record.total_duration_ms = 1;
    graph.data.detail_json.upstream_request_sent_at = Some(due);
    let context = template.pricing().unwrap();
    let mut owner = context.primary().draft().clone();
    owner.card = Some(
        FrozenRateCardV5::try_new(
            FactIdV22::try_new(101).unwrap(),
            MoneyCurrencyV22::Usd,
            payload,
            1,
            None,
            due,
        )
        .unwrap(),
    );
    let context = FrozenRequestPricingV24::try_new(
        due,
        FrozenOwnerPricingV22::try_new(owner).unwrap(),
        Default::default(),
        context.wallet_currency(),
        context.fx(),
    )
    .unwrap();
    let terminal =
        fixture::rated_input(graph, fixture::token_observations(&template), Some(context));
    terminal.verify_first_write().unwrap();
    assert_eq!(terminal.cost_debit_picos(), Some(-3_000_000));
    let gate = Arc::new(Barrier::new(4));
    let grant = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            Plans::execute_due(&db, 101, chrono_tz::UTC, due + 1).await
        })
    };
    let manual = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            adjust(&db, 101, Op::Deduct, 2, due + 1).await
        })
    };
    let request = {
        let db = db.clone();
        let gate = gate.clone();
        tokio::spawn(async move {
            gate.wait().await;
            TerminalStoreV24::persist_with_test_control(
                &db,
                terminal,
                TerminalWriteControlV24::with_now_ms(due + 1),
            )
            .await
        })
    };
    gate.wait().await;
    grant.await.unwrap().unwrap();
    manual.await.unwrap().unwrap();
    assert!(matches!(
        request.await.unwrap().unwrap(),
        TerminalPersistOutcomeV24::Inserted(_)
    ));
    let wallet = Wallets::get(&db, 101).await.unwrap();
    assert_eq!(wallet.amounts().available(), 15_000_000);
    assert_eq!(wallet.amounts().consumed(), 3_000_000);
    assert_eq!(wallet.revision(), 4);
    let proof = Wallets::rebuild(&db, 101, due + 2).await.unwrap();
    assert!(!proof.changed);
    assert_eq!(proof.request_count, 1);
    assert_eq!(proof.transaction_count, 4);
    db.runtime().close_and_drain().await;
}
both!(
    sqlite_boundary_dst,
    postgres_boundary_dst,
    exact_boundary_and_dst_windows
);
both!(
    sqlite_admitted_request_manual_grant,
    postgres_admitted_request_manual_grant,
    admitted_request_adjustment_and_grant_share_wallet
);
