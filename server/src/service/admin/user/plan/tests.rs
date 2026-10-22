use super::*;
use crate::service::admin::model::audit_tests::actor as manager_actor;
use crate::service::runtime::credit::{CreditRuntimeService, MemoryCreditRuntimeStore};
use cyder_database::{
    TestDatabase, operation_audit::OperationAuditRepository, user_auth::AuthRequestContext,
};
use cyder_domain::{
    operation_audit::OperationReadScope,
    user::{UserOperation, UserRole, Username},
};
use serde_json::json;
fn admin_actor() -> VerifiedOperationActor {
    VerifiedOperationActor::from_test_context(
        &AuthRequestContext {
            user_id: 7,
            username: Username::parse("operator").unwrap(),
            nickname: "Operator".into(),
            role: UserRole::Admin,
            session_id: 8,
            credential_epoch: uuid::Uuid::new_v4().to_string(),
        },
        UserOperation::WalletManagement,
    )
    .unwrap()
}
async fn fixture(name: &str) -> (TestDatabase, UserAdminService) {
    let db = TestDatabase::new_sqlite_default(name).await;
    let runtime = db.runtime();
    let now = chrono::Utc::now().timestamp_millis() - 10;
    db.execute_batch(format!("INSERT INTO users(id,username,nickname,is_enabled,revision,created_at,updated_at,role,password_verifier,credential_epoch,credential_revision) VALUES(101,'native-plan','Plan',TRUE,0,{now},{now},'user',NULL,'00000000-0000-4000-8000-000000000001',0); INSERT INTO user_admission_policy VALUES(101,NULL,NULL,0,{now},{now}); INSERT INTO credit_account VALUES(101,'USD',0,0,0,0,{now});")).await.unwrap();
    let service = UserAdminService::new(
        runtime.clone(),
        Arc::new(CatalogService::new(runtime.clone(), true).await),
        Arc::new(UserGovernanceService::new_memory(runtime.clone())),
        Arc::new(CreditRuntimeService::new(
            runtime.clone(),
            Arc::new(MemoryCreditRuntimeStore::default()),
        )),
        Arc::new(SecretEncryptionService::from_config(
            &crate::config::SecretEncryptionConfig::default(),
        )),
        chrono_tz::UTC,
        Arc::new(OperationAuditService::new(runtime)),
    );
    (db, service)
}
fn save(enabled: bool) -> SaveUserPlanRequestV2 {
    serde_json::from_value(json!({"expected_revision":null,"initial_enabled":enabled,"plan":{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":10}})).unwrap()
}
#[tokio::test]
async fn native_plan_permission_and_current_view_contract() {
    let (db, service) = fixture("phase2-plan-service-contract.sqlite").await;
    let wrong = manager_actor(UserOperation::ProviderManagement);
    assert!(matches!(
        service
            .save_plan_audited(wrong.clone(), 101, save(false))
            .await,
        Err(UserAdminError::AuditUnavailable(_))
    ));
    assert!(service.get_plan(101).await.unwrap().is_none());
    let actor = admin_actor();
    let first = service
        .save_plan_audited(actor.clone(), 101, save(false))
        .await
        .unwrap();
    assert_eq!(first.user_id, 101);
    assert_eq!(first.revision, 0);
    assert!(!first.enabled);
    assert_eq!(first.amount_picos, "10000000");
    let version = first.current_version_id;
    assert!(
        matches!(
            service.set_plan_enabled_audited(wrong, 101, 0, false).await,
            Err(UserAdminError::AuditUnavailable(_))
        ),
        "a no-op still requires WalletManagement"
    );
    let on = service
        .set_plan_enabled_audited(actor.clone(), 101, 0, true)
        .await
        .unwrap();
    assert!(on.enabled);
    assert_eq!(on.current_version_id, version);
    assert_eq!(on.revision, 1);
    let mut edit = save(true);
    edit.expected_revision = Some(1);
    edit.initial_enabled = None;
    edit.plan.grant_amount_micros = Some(20);
    let saved = service
        .save_plan_audited(actor.clone(), 101, edit)
        .await
        .unwrap();
    assert!(saved.enabled);
    assert_eq!(saved.revision, 2);
    assert_ne!(saved.current_version_id, version);
    let off = service
        .set_plan_enabled_audited(actor.clone(), 101, 2, false)
        .await
        .unwrap();
    assert!(!off.enabled);
    assert_eq!(off.revision, 3);
    let mut edit = save(true);
    edit.expected_revision = Some(3);
    edit.initial_enabled = None;
    edit.plan.grant_amount_micros = Some(30);
    let saved = service
        .save_plan_audited(actor.clone(), 101, edit)
        .await
        .unwrap();
    assert!(!saved.enabled);
    assert_eq!(saved.revision, 4);
    let value = serde_json::to_value(saved).unwrap();
    for retired in [
        "id",
        "credit_account_id",
        "version_no",
        "schema_version",
        "effective_from",
        "version_id",
        "grant_amount_micros",
        "amount_sub_micro_nonzero",
    ] {
        assert!(value.get(retired).is_none(), "{retired}");
    }
    assert_eq!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&db, 101)
            .await
            .unwrap()
            .amounts()
            .available(),
        10_000_000,
        "configuration saves never post a difference"
    );
    let scope = OperationReadScope::from_verified_actor(actor.actor().clone());
    let records = OperationAuditRepository::list(&db, scope, Default::default(), None, 100)
        .await
        .unwrap();
    let committed = records
        .items
        .iter()
        .filter(|r| {
            r.stages
                .iter()
                .any(|s| s.phase() == OperationPhase::Committed)
        })
        .collect::<Vec<_>>();
    assert_eq!(committed.len(), 5);
    for (revision, enabled) in [(0, false), (1, true), (2, true), (3, false), (4, false)] {
        let item = committed
            .iter()
            .find(|r| r.revision == Some(revision))
            .unwrap();
        assert_eq!(
            item.target,
            OperationTarget::UserPlan {
                user_id: 101,
                id: None
            }
        );
        assert_eq!(
            serde_json::to_value(&item.summary).unwrap()["is_enabled"],
            json!(enabled)
        );
        assert!(
            item.stages
                .iter()
                .any(|s| s.phase() == OperationPhase::RuntimeSynchronized)
        );
    }
    let noop = service
        .set_plan_enabled_audited(actor.clone(), 101, 4, false)
        .await
        .unwrap();
    assert_eq!(noop.revision, 4);
    let after = OperationAuditRepository::list(
        &db,
        OperationReadScope::from_verified_actor(actor.actor().clone()),
        Default::default(),
        None,
        100,
    )
    .await
    .unwrap();
    assert_eq!(
        after
            .items
            .iter()
            .filter(|r| r
                .stages
                .iter()
                .any(|s| s.phase() == OperationPhase::Committed))
            .count(),
        5
    );
    db.runtime().close_and_drain().await;
}
#[test]
fn native_plan_closed_input_rejects_retired_fields_and_missing_cas() {
    let valid=serde_json::to_value(json!({"expected_revision":null,"initial_enabled":false,"plan":{"mode":"FIXED_GRANT","interval":"DAILY","grant_amount_micros":10}})).unwrap();
    for field in [
        "timezone",
        "effective_from",
        "enabled",
        "version_no",
        "account_id",
    ] {
        let mut value = valid.clone();
        value["plan"][field] = json!(1);
        assert!(
            serde_json::from_value::<SaveUserPlanRequestV2>(value).is_err(),
            "{field}"
        );
    }
    let mut missing = valid;
    missing.as_object_mut().unwrap().remove("expected_revision");
    assert!(serde_json::from_value::<SaveUserPlanRequestV2>(missing).is_err());
}

#[tokio::test]
async fn timezone_maintenance_commits_before_stale_editor_conflict_without_grant() {
    let (db, mut service) = fixture("phase2-plan-timezone-cas.sqlite").await;
    let actor = admin_actor();
    let first = service
        .save_plan_audited(actor.clone(), 101, save(true))
        .await
        .unwrap();
    let wallet = cyder_database::credit_account::v2::WalletRepositoryV2::get(&db, 101)
        .await
        .unwrap();
    service.timezone = chrono_tz::Asia::Shanghai;
    let mut edit = save(true);
    edit.expected_revision = Some(0);
    edit.initial_enabled = None;
    edit.plan.grant_amount_micros = Some(20);
    let failed = service
        .save_plan_audited(actor.clone(), 101, edit.clone())
        .await;
    assert!(matches!(
        failed,
        Err(UserAdminError::Plan(PlanRepositoryErrorV2::Domain(
            CreditErrorV2::Conflict
        )))
    ));
    let synchronized = service.get_plan(101).await.unwrap().unwrap();
    assert_eq!(synchronized.revision, 1);
    assert_eq!(synchronized.timezone, "Asia/Shanghai");
    assert_ne!(synchronized.current_version_id, first.current_version_id);
    assert_eq!(synchronized.amount_picos, "10000000");
    assert!(synchronized.enabled);
    assert_eq!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&db, 101)
            .await
            .unwrap(),
        wallet
    );
    edit.expected_revision = Some(1);
    let saved = service.save_plan_audited(actor, 101, edit).await.unwrap();
    assert_eq!(saved.revision, 2);
    assert_eq!(saved.amount_picos, "20000000");
    assert_eq!(
        cyder_database::credit_account::v2::WalletRepositoryV2::get(&db, 101)
            .await
            .unwrap(),
        wallet
    );
    db.runtime().close_and_drain().await;
}
