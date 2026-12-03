use crate::support::{rows, snapshot};
use cyder_database::{
    TestDatabase,
    operation_audit::{
        OperationAuditCursor, OperationAuditFilters as Filters, OperationAuditRepository as Reads,
        OperationRecordRepository as Records, OperationRecordWriteError as WriteError,
        OperationRecordWriteFault,
    },
    runtime::DatabaseBackendKind,
};
use cyder_domain::{
    credit::AccountCurrency,
    operation_audit::{OperationActor, OperationReadScope, records::*},
    user::{UserIdentity, UserRole},
};
use std::collections::BTreeSet;

fn id(value: i64) -> EntityId {
    EntityId::new(value).unwrap()
}
fn scope(role: UserRole) -> OperationReadScope {
    OperationReadScope::from_verified_actor(
        OperationActor::from_verified_identity(UserIdentity::try_new(7, "operator").unwrap(), role)
            .unwrap(),
    )
}
fn context(value: i64, at: i64, kind: OperationKind, target: Option<i64>) -> RecordContext {
    RecordContext {
        id: id(value),
        occurred_at: at,
        actor_user_id: id(7),
        operation_kind: kind,
        target: RecordTarget {
            kind: kind.target_kind(),
            id: target.map(id),
        },
    }
}
fn provider_record(value: i64, at: i64, target: i64) -> OperationRecord {
    context(value, at, OperationKind::ProviderCreate, Some(target))
        .finish(SingleOutcome::Applied {
            changes: Changes {
                fields: vec![FieldChange::Name(ValueChange {
                    before: None,
                    after: Some("Provider".into()),
                })],
                ..Default::default()
            },
            post_commit_failure: None,
        })
        .unwrap()
        .unwrap()
}

async fn permission_counts_options_and_stable_paging(db: TestDatabase) {
    let admin = scope(UserRole::Admin);
    let manager = scope(UserRole::Manager);
    for value in 20000..20105 {
        Records::insert(&db, provider_record(value, 100, value))
            .await
            .unwrap();
    }
    // Actor and target are immutable IDs, independent of current entity existence.
    Records::insert(
        &db,
        context(30000, 200, OperationKind::UserCreate, Some(900))
            .finish(SingleOutcome::Failed(FailureReason::BusinessRejected))
            .unwrap()
            .unwrap(),
    )
    .await
    .unwrap();
    let mut all = BTreeSet::new();
    let mut cursor = None;
    for (expected_len, expected_first) in [(50, 20104), (50, 20054), (5, 20004)] {
        let page = Reads::list(&db, manager.clone(), Filters::default(), cursor, 50)
            .await
            .unwrap();
        assert_eq!(page.total, 105);
        assert_eq!(page.items.len(), expected_len);
        assert_eq!(page.items[0].id.get(), expected_first);
        for item in page.items {
            assert!(all.insert(item.id.get()));
            assert_eq!(item.actor_username, None);
            assert!(!item.target.available);
            assert_eq!(item.target.href, None);
        }
        cursor = page
            .next_cursor
            .map(|v| OperationAuditCursor::decode(&v).unwrap());
    }
    assert!(cursor.is_none());
    assert_eq!(all.len(), 105);
    assert_eq!(
        Reads::list(&db, admin.clone(), Filters::default(), None, 100)
            .await
            .unwrap()
            .total,
        106
    );
    assert!(
        Reads::detail(&db, manager.clone(), id(30000))
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        Reads::detail(&db, admin.clone(), id(30000))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        Reads::detail(&db, manager.clone(), id(20000))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        Reads::detail(&db, manager.clone(), id(99999))
            .await
            .unwrap()
            .is_none()
    );
    let options = Reads::options(&db, manager.clone(), Filters::default())
        .await
        .unwrap();
    assert_eq!(options.kinds, [OperationKind::ProviderCreate]);
    assert!(
        options
            .targets
            .iter()
            .all(|v| v.target.kind == TargetKind::Provider)
    );
    assert_eq!(options.results, [OperationResult::Success]);
    assert!(options.targets_truncated);
    let hidden = Filters {
        kind: Some(OperationKind::UserCreate),
        ..Default::default()
    };
    assert_eq!(
        Reads::list(&db, manager.clone(), hidden.clone(), None, 10)
            .await
            .unwrap()
            .total,
        0
    );
    assert!(
        Reads::options(&db, manager.clone(), hidden)
            .await
            .unwrap()
            .kinds
            .is_empty()
    );
    for filters in [
        Filters {
            from_ms: Some(100),
            to_ms: Some(101),
            actor_user_id: Some(7),
            kind: Some(OperationKind::ProviderCreate),
            target: Some(RecordTarget {
                kind: TargetKind::Provider,
                id: Some(id(20042)),
            }),
            result: Some(OperationResult::Success),
            ..Default::default()
        },
        Filters {
            from_ms: Some(100),
            to_ms: Some(101),
            target_kind: Some(TargetKind::Provider),
            target: Some(RecordTarget {
                kind: TargetKind::Provider,
                id: Some(id(20042)),
            }),
            ..Default::default()
        },
    ] {
        let page = Reads::list(&db, manager.clone(), filters, None, 10)
            .await
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.items[0].id, id(20042));
    }
    assert_eq!(
        Reads::list(
            &db,
            admin,
            Filters {
                from_ms: Some(101),
                to_ms: Some(200),
                ..Default::default()
            },
            None,
            10
        )
        .await
        .unwrap()
        .total,
        0
    );
    for limit in [0, 101] {
        assert!(
            Reads::list(&db, manager.clone(), Filters::default(), None, limit)
                .await
                .is_err()
        );
    }
    for filters in [
        Filters {
            from_ms: Some(-1),
            ..Default::default()
        },
        Filters {
            from_ms: Some(10),
            to_ms: Some(10),
            ..Default::default()
        },
        Filters {
            actor_user_id: Some(0),
            ..Default::default()
        },
        Filters {
            target: Some(RecordTarget {
                kind: TargetKind::Fx,
                id: Some(id(1)),
            }),
            ..Default::default()
        },
    ] {
        assert!(
            Reads::list(&db, manager.clone(), filters, None, 10)
                .await
                .is_err()
        );
    }
    assert!(OperationAuditCursor::decode("not-a-cursor").is_err());
    db.runtime().close_and_drain().await;
}

fn batch(value: i64, kind: OperationKind, unknown: bool) -> OperationRecord {
    let mut outcomes = vec![
        BatchItemOutcome::Applied {
            changes: Changes {
                fields: vec![FieldChange::PublicName(ValueChange {
                    before: None,
                    after: Some("model".into()),
                })],
                ..Default::default()
            },
            post_commit_failure: Some(PostCommitFailure::CacheSynchronizationFailed),
        },
        BatchItemOutcome::Noop,
        BatchItemOutcome::Failed {
            reason: FailureReason::Conflict,
        },
    ];
    if unknown {
        outcomes.push(BatchItemOutcome::Unknown {
            reason: UnknownReason::CommitUnconfirmed,
        });
    }
    context(
        value,
        value,
        kind,
        (kind == OperationKind::ModelImport).then_some(900),
    )
    .finish_batch(
        outcomes
            .into_iter()
            .enumerate()
            .map(|(index, outcome)| BatchItem {
                target: RecordTarget {
                    kind: TargetKind::PhysicalModel,
                    id: Some(id(100 + index as i64)),
                },
                unresolved_public_name: None,
                outcome,
            })
            .collect(),
    )
    .unwrap()
}

async fn batch_summaries_child_targets_and_unknown_associations(db: TestDatabase) {
    let reader = scope(UserRole::Manager);
    for (value, kind, unknown) in [
        (40001, OperationKind::ModelImport, true),
        (40002, OperationKind::ModelBatchUpdate, false),
    ] {
        Records::insert(&db, batch(value, kind, unknown))
            .await
            .unwrap();
    }
    Records::insert(
        &db,
        context(40003, 40003, OperationKind::ModelUpdate, Some(102))
            .finish(SingleOutcome::Unknown {
                reason: UnknownReason::CompletionLost,
            })
            .unwrap()
            .unwrap(),
    )
    .await
    .unwrap();
    let page = Reads::list(&db, reader.clone(), Filters::default(), None, 10)
        .await
        .unwrap();
    assert_eq!(page.total, 3);
    let partial = page.items.iter().find(|v| v.id == id(40002)).unwrap();
    assert_eq!(partial.result, OperationResult::Partial);
    assert_eq!(
        partial.batch_counts,
        Some(BatchCounts {
            modified: 1,
            noop: 1,
            failed: 1,
            unknown: 0
        })
    );
    assert_eq!(partial.post_commit_failure_count, 1);
    let unknown = page.items.iter().find(|v| v.id == id(40001)).unwrap();
    assert_eq!(unknown.result, OperationResult::Unknown);
    assert_eq!(
        unknown.batch_counts,
        Some(BatchCounts {
            modified: 1,
            noop: 1,
            failed: 1,
            unknown: 1
        })
    );
    assert_eq!(unknown.post_commit_failure_count, 1);
    // Both batch families and an ordinary root match the physical-model filter.
    let target = RecordTarget {
        kind: TargetKind::PhysicalModel,
        id: Some(id(102)),
    };
    assert_eq!(
        Reads::list(
            &db,
            reader.clone(),
            Filters {
                target: Some(target),
                ..Default::default()
            },
            None,
            10
        )
        .await
        .unwrap()
        .total,
        3
    );
    let absent = RecordTarget {
        kind: TargetKind::PhysicalModel,
        id: Some(id(999)),
    };
    assert_eq!(
        Reads::list(
            &db,
            reader.clone(),
            Filters {
                target: Some(absent),
                ..Default::default()
            },
            None,
            10
        )
        .await
        .unwrap()
        .total,
        0
    );
    let options = Reads::options(&db, reader.clone(), Filters::default())
        .await
        .unwrap();
    assert!(options.targets.iter().any(|v| v.target == target));
    for value in [40001, 40002] {
        let detail = Reads::detail(&db, reader.clone(), id(value))
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(
            detail.record.detail_json.content,
            RecordContent::Batch { .. }
        ));
        assert_eq!(
            detail
                .associations
                .iter()
                .filter(|v| v.target.kind == TargetKind::PhysicalModel)
                .count(),
            if value == 40001 { 4 } else { 3 }
        );
    }
    let detail = Reads::detail(&db, reader, id(40003))
        .await
        .unwrap()
        .unwrap();
    assert!(detail.associations.is_empty());
    assert_eq!(detail.record.header.target_id, Some(id(102)));
    assert!(matches!(
        detail.record.detail_json.content,
        RecordContent::Unknown { .. }
    ));
    let saved = rows(
        &db,
        "SELECT detail_json AS value FROM operation_audit ORDER BY id",
    );

    assert!(saved[0].contains("\"outcome\":{\"kind\":\"APPLIED\""));
    db.runtime().close_and_drain().await;
}

async fn append_only_uniqueness_restart_and_independent_failure(db: TestDatabase) {
    let mut jobs = Vec::new();
    for _ in 0..8 {
        let rt = db.runtime();
        jobs.push(tokio::spawn(async move {
            Records::insert(&rt, provider_record(90101, 100, 9001)).await
        }));
    }
    let mut inserted = 0;
    for job in jobs {
        match job.await.unwrap() {
            Ok(()) => inserted += 1,
            Err(error) => assert_eq!(error, WriteError::Storage),
        }
    }
    assert_eq!(inserted, 1);
    let before = snapshot(&db);
    assert_eq!(
        Records::insert(&db, provider_record(90101, 200, 9002)).await,
        Err(WriteError::Storage)
    );
    assert_eq!(
        Records::insert_with_test_fault(
            &db,
            provider_record(90102, 200, 9002),
            OperationRecordWriteFault::Serialization
        )
        .await,
        Err(WriteError::Serialization)
    );
    assert_eq!(snapshot(&db), before);
    for sql in [
        "UPDATE operation_audit SET occurred_at=0",
        "DELETE FROM operation_audit",
    ] {
        assert!(db.execute_batch(sql).await.is_err());
        assert_eq!(snapshot(&db), before);
    }
    for (value, at) in [(90201, 101), (90203, 100), (90202, 101)] {
        Records::insert(&db, provider_record(value, at, 9001))
            .await
            .unwrap();
    }
    let saved = snapshot(&db);
    drop(
        cyder_database::startup::StartupDatabaseConnection::establish_for_test(
            db.database_url(),
            std::time::Duration::from_secs(5),
        )
        .unwrap(),
    );
    assert_eq!(snapshot(&db), saved);
    let page = Reads::list(&db, scope(UserRole::Manager), Filters::default(), None, 10)
        .await
        .unwrap();
    assert_eq!(
        page.items.iter().map(|v| v.id.get()).collect::<Vec<_>>(),
        [90202, 90201, 90203, 90101]
    );
    db.runtime().close_and_drain().await;
}

async fn required_plan_grant_transaction_is_resolved_with_its_owner(db: TestDatabase) {
    use cyder_database::{
        credit_replenishment::{PlanRepository, PlanSave},
        user_auth::{CreateAuthenticatedUserInput, UserAuthRepository},
    };
    use cyder_domain::credit::{
        AccountCurrency, CreditReplenishmentInterval, CreditReplenishmentMode, ManagerAmountMicros,
        wallet::{CreditPlanRules, CreditTerms},
    };
    let mut grants = Vec::new();
    for username in ["first-owner", "second-owner"] {
        let user = UserAuthRepository::create_user(
            &db,
            CreateAuthenticatedUserInput {
                username: username.into(),
                nickname: "Plan owner".into(),
                currency: AccountCurrency::Usd,
                opening_balance: ManagerAmountMicros::try_new(0).unwrap(),
                password_verifier: "$argon2id$v=19$m=65536,t=3,p=4$fixture$fixture".into(),
                credential_epoch: uuid::Uuid::new_v4().to_string(),
                now_ms: 1_800_000_000_000,
            },
        )
        .await
        .unwrap();
        let saved = PlanRepository::save(
            &db,
            PlanSave {
                user_id: user.user_id,
                expected_revision: None,
                initial_enabled: Some(true),
                rules: CreditPlanRules::new(
                    CreditTerms::try_new(CreditReplenishmentMode::FixedGrant, 1_000_000, None)
                        .unwrap(),
                    CreditReplenishmentInterval::Daily,
                    chrono_tz::UTC,
                ),
                now: 1_800_000_000_001,
            },
        )
        .await
        .unwrap();
        grants.push((
            user.user_id,
            saved.cycle.unwrap().id(),
            saved.transaction_id.unwrap(),
        ));
    }
    let (owner, cycle, transaction) = grants[0];
    let (_, foreign_cycle, foreign_transaction) = grants[1];
    for (value, saved_cycle, saved_transaction, available) in [
        (50001, cycle, transaction, true),
        (50002, cycle, foreign_transaction, false),
        (50003, foreign_cycle, foreign_transaction, false),
        (50004, cycle, i64::MAX, false),
    ] {
        Records::insert(
            &db,
            context(
                value,
                1_800_000_000_002,
                OperationKind::UserPlanReplace,
                Some(owner),
            )
            .finish(SingleOutcome::Applied {
                changes: Changes {
                    financial: vec![FinancialReference::PlanGrant {
                        cycle_id: id(saved_cycle),
                        transaction_id: id(saved_transaction),
                    }],
                    ..Default::default()
                },
                post_commit_failure: None,
            })
            .unwrap()
            .unwrap(),
        )
        .await
        .unwrap();
        let detail = Reads::detail(&db, scope(UserRole::Admin), id(value))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(detail.associations.len(), 1);
        assert!(detail.record.header.target.available);
        assert_eq!(detail.associations[0].available, available);
        let encoded = serde_json::to_value(&detail.associations[0]).unwrap();
        assert_eq!(encoded["reference"]["kind"], "PLAN_GRANT");
        assert_eq!(
            encoded["reference"]["transaction_id"],
            saved_transaction.to_string()
        );
        // Manager cannot count, project or resolve a User's financial records.
        assert!(
            Reads::detail(&db, scope(UserRole::Manager), id(value))
                .await
                .unwrap()
                .is_none()
        );
    }
    db.runtime().close_and_drain().await;
}

async fn closed_native_details_and_permission_before_decode(db: TestDatabase) {
    let mut details = Vec::new();
    let mut legacy =
        serde_json::to_value(provider_record(60001, 100, 1).input().detail_json.clone()).unwrap();
    legacy["schema_version"] = serde_json::json!(1);
    details.push((60001, "PROVIDER_CREATE", "SUCCESS", "PROVIDER", legacy));
    details.push((60002,"REQUEST_PATCH_REPLACE","UNKNOWN","REQUEST_PATCH",serde_json::json!({"content":{"kind":"UNKNOWN","reason":"COMMIT_UNCONFIRMED","known_changes":{"fields":[]}}})));
    details.push((60003,"USER_PLAN_REPLACE","SUCCESS","USER_PLAN",serde_json::json!({"content":{"kind":"APPLIED","changes":{"financial":[{"kind":"PLAN_GRANT","cycle_id":"1","transaction_id":null}]}}})));
    details.push((
        60004,
        "USER_UPDATE",
        "FAILED",
        "USER",
        serde_json::json!({"content":{}}),
    ));
    for (value, kind, result, target, json) in details {
        let payload = json.to_string().replace('\'', "''");
        db.execute_batch(format!("INSERT INTO operation_audit VALUES({value},100,7,'{kind}','{result}','{target}',1,'{payload}')")).await.unwrap();
        assert!(matches!(Reads::detail(&db,scope(UserRole::Admin),id(value)).await,Err(cyder_database::operation_audit::OperationAuditRepositoryError::InvalidStoredEvidence)));
    }
    assert!(
        Reads::detail(&db, scope(UserRole::Manager), id(60004))
            .await
            .unwrap()
            .is_none()
    );
    let hidden = Filters {
        kind: Some(OperationKind::UserUpdate),
        ..Default::default()
    };
    assert_eq!(
        Reads::list(&db, scope(UserRole::Manager), hidden.clone(), None, 10)
            .await
            .unwrap()
            .total,
        0
    );
    assert!(
        Reads::options(&db, scope(UserRole::Manager), hidden)
            .await
            .unwrap()
            .kinds
            .is_empty()
    );
    db.runtime().close_and_drain().await;
}

async fn empty_base_has_no_fabricated_audit_and_restart_preserves_records(db: TestDatabase) {
    let empty = snapshot(&db);
    assert_eq!(empty["system_setting"].1.len(), 3);
    assert_eq!(empty["fx_rate_fact"].1.len(), 1);
    for (table, (_, values)) in &empty {
        if !matches!(table.as_str(), "system_setting" | "fx_rate_fact") {
            assert!(values.is_empty(), "no business seed in {table}");
        }
    }
    assert_eq!(
        rows(
            &db,
            "SELECT version AS value FROM __diesel_schema_migrations ORDER BY version"
        ),
        ["20261106000000", "20261203000000"]
    );
    if db.backend() == DatabaseBackendKind::Sqlite {
        assert_eq!(
            scalar(
                &db,
                "SELECT CAST(COUNT(*) AS TEXT) AS value FROM sqlite_master m JOIN pragma_foreign_key_list(m.name) fk WHERE m.type='table' AND NOT EXISTS (SELECT 1 FROM sqlite_master target WHERE target.type='table' AND target.name=fk.\"table\")"
            ),
            0
        );
    }
    start(&db).unwrap();
    assert_eq!(snapshot(&db), empty);
    Records::insert(&db, provider_record(900, 100, 9001))
        .await
        .unwrap();
    let saved = snapshot(&db);
    start(&db).unwrap();
    assert_eq!(snapshot(&db), saved);
    assert_eq!(
        scalar(
            &db,
            "SELECT CAST(COUNT(*) AS TEXT) AS value FROM operation_audit"
        ),
        1
    );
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
    sqlite_permission_counts_options_and_stable_paging,
    postgres_permission_counts_options_and_stable_paging,
    permission_counts_options_and_stable_paging
);
both!(
    sqlite_batch_summaries_child_targets_and_unknown_associations,
    postgres_batch_summaries_child_targets_and_unknown_associations,
    batch_summaries_child_targets_and_unknown_associations
);
both!(
    sqlite_append_only_uniqueness_restart_and_independent_failure,
    postgres_append_only_uniqueness_restart_and_independent_failure,
    append_only_uniqueness_restart_and_independent_failure
);
both!(
    sqlite_required_plan_grant_transaction_is_resolved_with_its_owner,
    postgres_required_plan_grant_transaction_is_resolved_with_its_owner,
    required_plan_grant_transaction_is_resolved_with_its_owner
);
both!(
    sqlite_closed_native_details_and_permission_before_decode,
    postgres_closed_native_details_and_permission_before_decode,
    closed_native_details_and_permission_before_decode
);
both!(
    sqlite_empty_base_and_restart_preserve_audit_contract,
    postgres_empty_base_and_restart_preserve_audit_contract,
    empty_base_has_no_fabricated_audit_and_restart_preserves_records
);

fn scalar(db: &TestDatabase, sql: &str) -> i64 {
    rows(db, sql)[0].parse().unwrap()
}
macro_rules! both_ref {
    ($sqlite:ident, $postgres:ident, $body:ident) => {
        #[tokio::test]
        async fn $sqlite() {
            let mut fixture = crate::bootstrap::Fixture::new(false);
            $body(&fixture.repository().await).await;
        }
        #[tokio::test]
        #[ignore = "requires owned isolated PostgreSQL test resource; run serially"]
        async fn $postgres() {
            let mut fixture = crate::bootstrap::Fixture::new(true);
            $body(&fixture.repository().await).await;
        }
    };
}
#[path = "audit/logical.rs"]
mod logical;
#[path = "audit/model.rs"]
mod model;
#[path = "audit/model_business.rs"]
mod model_business;
#[path = "audit/provider.rs"]
mod provider;

fn start(db: &TestDatabase) -> Result<(), String> {
    cyder_database::startup::StartupDatabaseConnection::establish_for_test(
        db.database_url(),
        std::time::Duration::from_secs(5),
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}
#[path = "audit/execution.rs"]
mod execution;
#[path = "audit/key_wallet.rs"]
mod key_wallet;
#[path = "audit/pricing.rs"]
mod pricing;
#[path = "audit/security.rs"]
mod security;

async fn atomic_contract(db: &TestDatabase) {
    use cyder_database::provider::ProviderRepository;
    provider::fail_audit(db, true).await;
    let original = ProviderRepository::create(db, &provider::provider(9001))
        .await
        .unwrap();
    assert_eq!(
        Records::insert(db, provider_record(90001, 100, original.id)).await,
        Err(WriteError::Storage)
    );
    assert_eq!(
        serde_json::to_value(
            ProviderRepository::get_by_id(db, original.id)
                .await
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    let mut second_input = provider::provider(9002);
    second_input.name = "Second Provider".into();
    model_business::fail_business(db, "provider_version", "INSERT", true).await;
    assert!(ProviderRepository::create(db, &second_input).await.is_err());
    assert_eq!(provider::count(db, "provider", "id=9002"), 0);
    assert_eq!(
        provider::count(db, "provider_version", "provider_id=9002"),
        0
    );
    model_business::fail_business(db, "provider_version", "INSERT", false).await;
    let second = ProviderRepository::create(db, &second_input).await.unwrap();
    assert_eq!(provider::count(db, "operation_audit", "1=1"), 0);
    provider::fail_audit(db, false).await;
    Records::insert(db, provider_record(90002, 101, second.id))
        .await
        .unwrap();
    assert_eq!(provider::count(db, "operation_audit", "1=1"), 1);
    assert_eq!(
        serde_json::to_value(
            ProviderRepository::get_by_id(db, original.id)
                .await
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    assert_eq!(
        serde_json::to_value(ProviderRepository::get_by_id(db, second.id).await.unwrap()).unwrap(),
        serde_json::to_value(&second).unwrap()
    );
    start(db).unwrap();
    assert_eq!(
        serde_json::to_value(
            ProviderRepository::get_by_id(db, original.id)
                .await
                .unwrap()
        )
        .unwrap(),
        serde_json::to_value(&original).unwrap()
    );
    db.runtime().close_and_drain().await;
}

both_ref!(
    sqlite_business_and_result_log_failures_are_independent,
    postgres_business_and_result_log_failures_are_independent,
    atomic_contract
);

#[path = "audit/append.rs"]
mod append;
