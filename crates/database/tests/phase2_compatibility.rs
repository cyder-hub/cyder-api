#[path = "phase2_compatibility/operations.rs"]
mod operations;
use cyder_database::{
    TestDatabase,
    credit_account::v2::{WalletAdjustmentInputV2, WalletRepositoryV2 as Wallets},
    credit_replenishment::v2::{PlanRepositoryV2 as Plans, PlanSaveV2},
    operation_audit::{
        DatabaseMutationAudit, DatabaseWalletAdjustmentAudit, OperationAuditFilters,
        OperationAuditRepository as Audit,
    },
    test_support::phase2_source28_postgres as pg,
};
use cyder_domain::{
    credit::{
        AccountCurrency, CreditAdjustmentOperation as Op, CreditReplenishmentInterval,
        CreditReplenishmentMode, ManagerAmountMicros,
        v2::{CreditPlanRulesV2, CreditTermsV2},
    },
    operation_audit::*,
    user::{UserIdentity, UserRole},
};
const NOW: i64 = 1_900_000_000_000;
fn actor(role: UserRole) -> OperationActor {
    OperationActor::from_verified_identity(
        UserIdentity::try_new(7, "audit_operator").unwrap(),
        role,
    )
    .unwrap()
}
fn scope(role: UserRole) -> OperationReadScope {
    OperationReadScope::from_verified_actor(actor(role))
}
fn root(
    id: i64,
    kind: OperationKind,
    target: OperationTarget,
    summary: AuditSummary,
) -> AuditedOperation {
    AuditedOperation::new(
        OperationId::new(id).unwrap(),
        actor(UserRole::Admin),
        kind,
        target,
        summary,
        NOW,
        None,
        OperationLinks::default(),
    )
    .unwrap()
}
async fn retained(db: &TestDatabase, root: AuditedOperation) {
    let stage = OperationStage::first(
        &root,
        OperationPhase::Committed,
        OperationResult::Committed,
        NOW,
        None,
    )
    .unwrap();
    use cyder_database::operation_audit::{OperationAuditRepositoryError, append_in_transaction};
    use diesel_async::{
        AsyncConnection, AsyncPgConnection, sync_connection_wrapper::SyncConnectionWrapper,
    };
    macro_rules! append {
        ($connection:expr) => {{
            let mut conn = $connection;
            conn.transaction::<_, OperationAuditRepositoryError, _>(async move |conn| {
                append_in_transaction(conn, &root, &stage).await
            })
            .await
            .unwrap();
        }};
    }
    match db.backend() {
        cyder_database::runtime::DatabaseBackendKind::Sqlite => append!(
            SyncConnectionWrapper::<diesel::SqliteConnection>::establish(db.database_url())
                .await
                .unwrap()
        ),
        cyder_database::runtime::DatabaseBackendKind::Postgres => append!(
            AsyncPgConnection::establish(db.database_url())
                .await
                .unwrap()
        ),
    };
}
fn wallet_audit(id: i64, input: &WalletAdjustmentInputV2) -> DatabaseWalletAdjustmentAudit {
    DatabaseWalletAdjustmentAudit::new(root(
        id,
        OperationKind::UserWalletAdjust,
        OperationTarget::UserWallet {
            user_id: input.user_id,
            id: None,
        },
        AuditSummary::Wallet {
            operation_id: input.operation_id,
            operation: input.operation,
            requested_amount_picos: input.amount.to_picos().unwrap(),
            amount_picos: 0,
            currency: AccountCurrency::Usd,
        },
    ))
    .unwrap()
}
async fn compatibility(db: TestDatabase) {
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(101,'audit_owner','Owner',TRUE,0,{NOW},{NOW},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO credit_account VALUES(101,'USD',0,0,0,0,{NOW});")).await.unwrap();
    let old_wallet = OperationTarget::UserWallet {
        user_id: 101,
        id: Some(901),
    };
    let old_plan = OperationTarget::UserPlan {
        user_id: 101,
        id: Some(902),
    };
    let old = root(
        1001,
        OperationKind::UserWalletAdjust,
        old_wallet.clone(),
        AuditSummary::Wallet {
            operation_id: uuid::Uuid::from_u128(1001),
            operation: Op::Add,
            requested_amount_picos: 5,
            amount_picos: 5,
            currency: AccountCurrency::Usd,
        },
    );
    let frozen = serde_json::to_vec(&old).unwrap();
    retained(&db, old.clone()).await;
    retained(
        &db,
        root(
            1002,
            OperationKind::UserPlanReplace,
            old_plan.clone(),
            AuditSummary::Plan { is_enabled: false },
        ),
    )
    .await;
    retained(
        &db,
        root(
            1003,
            OperationKind::FxManualRecord,
            OperationTarget::Fx {},
            AuditSummary::Fx {
                base_currency: Some(
                    cyder_domain::cost::rate_card::CurrencyCode::parse("EUR").unwrap(),
                ),
                quote_currency: Some(
                    cyder_domain::cost::rate_card::CurrencyCode::parse("JPY").unwrap(),
                ),
                rate_numerator: Some(161),
                rate_denominator: Some(1),
                automatic_enabled: None,
            },
        ),
    )
    .await;
    let input = WalletAdjustmentInputV2 {
        user_id: 101,
        operation_id: uuid::Uuid::from_u128(2001),
        operation: Op::Add,
        amount: ManagerAmountMicros::try_new(3).unwrap(),
        reason: "Actual adjustment".into(),
        created_at: NOW,
    };
    let first = Wallets::adjust_audited(&db, input.clone(), wallet_audit(2001, &input))
        .await
        .unwrap();
    assert_eq!(first.adjustment.applied_delta_picos, 3_000_000);
    let replay = Wallets::adjust_audited(&db, input.clone(), wallet_audit(2002, &input))
        .await
        .unwrap();
    assert!(!replay.adjustment.created && replay.committed_audit.is_none());
    let zero = WalletAdjustmentInputV2 {
        operation_id: uuid::Uuid::from_u128(2003),
        operation: Op::SetTo,
        ..input.clone()
    };
    let result = Wallets::adjust_audited(&db, zero.clone(), wallet_audit(2003, &zero))
        .await
        .unwrap();
    assert_eq!(result.adjustment.applied_delta_picos, 0);
    let replay = Wallets::adjust_audited(&db, zero.clone(), wallet_audit(2004, &zero))
        .await
        .unwrap();
    assert!(!replay.adjustment.created && replay.committed_audit.is_none());
    assert_eq!(replay.adjustment.receipt, result.adjustment.receipt);
    // An audit-ID conflict must undo both a new receipt and its ledger posting.
    let before = Wallets::get(&db, 101).await.unwrap();
    let failing = WalletAdjustmentInputV2 {
        operation_id: uuid::Uuid::from_u128(2999),
        ..input.clone()
    };
    assert!(
        Wallets::adjust_audited(&db, failing.clone(), wallet_audit(1001, &failing))
            .await
            .is_err()
    );
    assert_eq!(Wallets::get(&db, 101).await.unwrap(), before);
    let saved = Wallets::adjust_audited(&db, failing.clone(), wallet_audit(2999, &failing))
        .await
        .unwrap();
    assert!(
        saved.adjustment.created,
        "failed audit leaves no adjustment receipt"
    );
    assert_eq!(saved.adjustment.applied_delta_picos, 3_000_000);
    let plan = PlanSaveV2 {
        user_id: 101,
        expected_revision: None,
        initial_enabled: Some(false),
        rules: CreditPlanRulesV2::new(
            CreditTermsV2::try_new(CreditReplenishmentMode::FixedGrant, 1_000_000, None).unwrap(),
            CreditReplenishmentInterval::Daily,
            chrono_tz::UTC,
        ),
        now: NOW,
    };
    for (id, command) in [
        (3001, plan.clone()),
        (
            3002,
            PlanSaveV2 {
                expected_revision: Some(0),
                initial_enabled: None,
                rules: CreditPlanRulesV2::new(
                    CreditTermsV2::try_new(CreditReplenishmentMode::FixedGrant, 2_000_000, None)
                        .unwrap(),
                    CreditReplenishmentInterval::Daily,
                    chrono_tz::UTC,
                ),
                now: NOW + 1,
                ..plan
            },
        ),
    ] {
        let audit = DatabaseMutationAudit::new(
            AuditedOperation::new(
                OperationId::new(id).unwrap(),
                actor(UserRole::Admin),
                OperationKind::UserPlanReplace,
                OperationTarget::UserPlan {
                    user_id: 101,
                    id: None,
                },
                AuditSummary::Plan { is_enabled: false },
                command.now,
                None,
                OperationLinks::default(),
            )
            .unwrap(),
        )
        .unwrap();
        let saved = Plans::save_audited(&db, command, audit).await.unwrap();
        assert!(!saved.snapshot.plan.enabled());
        assert!(saved.cycle.is_none() && saved.granted_amount_picos == 0);
        assert!(matches!(
            saved.committed_audit.unwrap().operation().summary(),
            AuditSummary::Plan { is_enabled: false }
        ));
    }
    for (target, expected) in [
        (
            OperationTarget::UserWallet {
                user_id: 101,
                id: None,
            },
            4,
        ),
        (
            OperationTarget::UserPlan {
                user_id: 101,
                id: None,
            },
            3,
        ),
        (old_wallet.clone(), 1),
        (old_plan.clone(), 1),
        (
            OperationTarget::UserWallet {
                user_id: 102,
                id: None,
            },
            0,
        ),
    ] {
        let filters = OperationAuditFilters {
            target: Some(target.clone()),
            ..Default::default()
        };
        let mut page = Audit::list(&db, scope(UserRole::Admin), filters.clone(), None, 1)
            .await
            .unwrap();
        assert_eq!(page.total, expected);
        let mut ids = page.items.iter().map(|x| x.id).collect::<Vec<_>>();
        while let Some(next) = page.next_cursor {
            page = Audit::list(
                &db,
                scope(UserRole::Admin),
                filters.clone(),
                Some(cyder_database::operation_audit::OperationAuditCursor::decode(&next).unwrap()),
                1,
            )
            .await
            .unwrap();
            assert_eq!(page.total, expected);
            ids.extend(page.items.iter().map(|x| x.id));
        }
        assert_eq!(ids.len(), expected as usize);
        ids.sort_by_key(|x| x.get());
        ids.dedup();
        assert_eq!(ids.len(), expected as usize);
        let manager = Audit::list(&db, scope(UserRole::Manager), filters.clone(), None, 10)
            .await
            .unwrap();
        assert_eq!(manager.total, 0);
        assert!(
            Audit::options(&db, scope(UserRole::Manager), filters.clone())
                .await
                .unwrap()
                .targets
                .is_empty()
        );
        let options = Audit::options(&db, scope(UserRole::Admin), filters)
            .await
            .unwrap();
        for option in options.targets {
            assert_eq!(
                OperationAuditFilters::decode_target(&option.value).unwrap(),
                option.target
            );
            assert_eq!(option.target.user_id(), Some(101));
        }
    }
    for id in [2001, 2003, 2999, 3001, 3002] {
        let item = Audit::detail(&db, scope(UserRole::Admin), OperationId::new(id).unwrap())
            .await
            .unwrap()
            .unwrap()
            .record;
        assert!(
            serde_json::to_value(&item.target)
                .unwrap()
                .get("id")
                .is_none()
        );
        assert_eq!(item.target.user_id(), Some(101));
        assert!(
            Audit::detail(&db, scope(UserRole::Manager), item.id)
                .await
                .unwrap()
                .is_none()
        );
    }
    for id in [2002, 2004] {
        assert!(
            Audit::detail(&db, scope(UserRole::Admin), OperationId::new(id).unwrap())
                .await
                .unwrap()
                .is_none()
        );
    }
    let history = Audit::get(&db, OperationId::new(1001).unwrap(), scope(UserRole::Admin))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(history.operation, old);
    assert_eq!(serde_json::to_vec(&history.operation).unwrap(), frozen);
    let fx = Audit::detail(
        &db,
        scope(UserRole::Manager),
        OperationId::new(1003).unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    let json = serde_json::to_value(fx).unwrap();
    assert_eq!(json["record"]["summary"]["base_currency"], "EUR");
    assert_eq!(json["record"]["summary"]["quote_currency"], "JPY");
    let cleared = cyder_domain::request_evidence::RequestRecordId::parse(
        "df166ad4-d43d-4ae5-a0f9-a88edb7d494e",
    )
    .unwrap();
    let artifact = AuditedOperation::new(
        OperationId::new(4001).unwrap(),
        actor(UserRole::Manager),
        OperationKind::ArtifactRead,
        OperationTarget::RequestArtifact {
            request_id: cleared.clone(),
            artifact_kind: cyder_domain::request_evidence::ArtifactKindV4::UpstreamResponse,
        },
        AuditSummary::Access {},
        NOW,
        None,
        OperationLinks {
            parent_operation_id: None,
            request_id: Some(cleared.clone()),
        },
    )
    .unwrap();
    let started = OperationStage::first(
        &artifact,
        OperationPhase::ReadStarted,
        OperationResult::Accepted,
        NOW,
        None,
    )
    .unwrap();
    Audit::record_stage(&db, artifact, started).await.unwrap();
    assert!(matches!(
        cyder_database::request_artifact::v22::RequestArtifactRepositoryV22::get_record_context(
            &db,
            cleared.as_str()
        )
        .await,
        Err(cyder_database::error::PersistenceError::NotFound(None))
    ));
    let linked = Audit::list(
        &db,
        scope(UserRole::Manager),
        OperationAuditFilters {
            request_id: Some(cleared.clone()),
            ..Default::default()
        },
        None,
        10,
    )
    .await
    .unwrap();
    assert_eq!(linked.total, 1);
    assert_eq!(linked.items[0].links.request_id, Some(cleared));
    db.runtime().close_and_drain().await;
}
#[tokio::test]
async fn sqlite_native_and_retained_audit_targets_commits_filters_and_permissions() {
    compatibility(TestDatabase::new_sqlite_default("phase2-compatibility.sqlite").await).await;
}
#[tokio::test]
#[ignore = "requires owned isolated PostgreSQL17 phase2 fixture"]
async fn postgres17_native_and_retained_audit_targets_commits_filters_and_permissions() {
    let url = std::env::var("CYDER_TEST_POSTGRES_URL").unwrap();
    pg::validate_url(&url).unwrap();
    TestDatabase::reset_dedicated_postgres17_schema(&url, pg::DATABASE, "postgres");
    compatibility(TestDatabase::new_postgres(&url).await).await;
}
